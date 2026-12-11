//! Platform integration (F3): CTFd sync/submit, import, manual and custom modes.
//!
//! Safety rules, enforced here and not by prompts:
//! - propose -> confirm is the default; auto-submit needs two switches;
//! - 5 attempts per challenge and 20 per minute, deduped on `(challenge, sha256(flag))`;
//! - the CTFd token is host-only and never logged;
//! - the kill switch stops every submit before the adapter is called.

mod ctfd;

use std::{
    collections::{HashMap, HashSet, VecDeque},
    path::PathBuf,
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};

pub use ctfd::Ctfd;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlatformMode {
    Ctfd,
    Import,
    Manual,
    Custom,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteChallenge {
    pub ext_id: String,
    pub name: String,
    pub category: String,
    pub points: i64,
    pub solves: Option<i64>,
    pub state: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SubmitStatus {
    Correct,
    Incorrect,
    AlreadySolved,
    Paused,
    Ratelimited,
    AuthenticationRequired,
    Error,
}

impl SubmitStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            SubmitStatus::Correct => "correct",
            SubmitStatus::Incorrect => "incorrect",
            SubmitStatus::AlreadySolved => "already_solved",
            SubmitStatus::Paused => "paused",
            SubmitStatus::Ratelimited => "ratelimited",
            SubmitStatus::AuthenticationRequired => "authentication_required",
            SubmitStatus::Error => "error",
        }
    }
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum PlatformError {
    #[error("this mode never submits")]
    NoSubmit,
    #[error("http: {0}")]
    Http(String),
    #[error("bad response: {0}")]
    BadResponse(String),
    #[error("authentication required")]
    AuthenticationRequired,
}

/// Host-side platform configuration, built once at startup.
#[derive(Clone)]
pub enum PlatformConfig {
    Ctfd { base_url: String, token: String },
    Import { source: ImportSource },
    Manual,
    Custom { hook: PathBuf },
}

impl PlatformConfig {
    pub fn build(&self) -> Box<dyn PlatformAdapter> {
        match self {
            PlatformConfig::Ctfd { base_url, token } => {
                Box::new(Ctfd::new(base_url.clone(), token.clone()))
            }
            PlatformConfig::Import { source } => Box::new(Import {
                source: source.clone(),
            }),
            PlatformConfig::Manual => Box::new(Manual),
            PlatformConfig::Custom { hook } => Box::new(Custom { hook: hook.clone() }),
        }
    }
}

/// A platform adapter. `submit` is only implemented by modes that may submit.
pub trait PlatformAdapter: Send + Sync {
    fn id(&self) -> &'static str;
    fn mode(&self) -> PlatformMode;
    fn sync(&self) -> Result<Vec<RemoteChallenge>, PlatformError>;
    fn submit(&self, ext_id: &str, flag: &str) -> Result<SubmitStatus, PlatformError>;
}

/// Import mode: challenges come from a URL or a JSON file and nothing is ever submitted.
pub struct Import {
    pub source: ImportSource,
}

#[derive(Debug, Clone)]
pub enum ImportSource {
    Url(String),
    File(PathBuf),
}

impl PlatformAdapter for Import {
    fn id(&self) -> &'static str {
        "import"
    }
    fn mode(&self) -> PlatformMode {
        PlatformMode::Import
    }
    fn sync(&self) -> Result<Vec<RemoteChallenge>, PlatformError> {
        let raw = match &self.source {
            ImportSource::Url(url) => reqwest::blocking::Client::new()
                .get(url)
                .send()
                .map_err(|e| PlatformError::Http(e.to_string()))?
                .error_for_status()
                .map_err(|e| PlatformError::Http(e.to_string()))?
                .text()
                .map_err(|e| PlatformError::Http(e.to_string()))?,
            ImportSource::File(path) => std::fs::read_to_string(path)
                .map_err(|e| PlatformError::BadResponse(e.to_string()))?,
        };
        parse_challenges(&raw)
    }
    fn submit(&self, _ext_id: &str, _flag: &str) -> Result<SubmitStatus, PlatformError> {
        Err(PlatformError::NoSubmit)
    }
}

/// Manual mode: the host types challenges in; nothing is fetched or submitted.
pub struct Manual;

impl PlatformAdapter for Manual {
    fn id(&self) -> &'static str {
        "manual"
    }
    fn mode(&self) -> PlatformMode {
        PlatformMode::Manual
    }
    fn sync(&self) -> Result<Vec<RemoteChallenge>, PlatformError> {
        Ok(Vec::new())
    }
    fn submit(&self, _ext_id: &str, _flag: &str) -> Result<SubmitStatus, PlatformError> {
        Err(PlatformError::NoSubmit)
    }
}

/// Custom mode: the host's own hook runs the submit; the hub only asks.
pub struct Custom {
    pub hook: PathBuf,
}

impl PlatformAdapter for Custom {
    fn id(&self) -> &'static str {
        "custom"
    }
    fn mode(&self) -> PlatformMode {
        PlatformMode::Custom
    }
    fn sync(&self) -> Result<Vec<RemoteChallenge>, PlatformError> {
        Ok(Vec::new())
    }
    /// Runs `<hook> <ext_id>` with the flag on stdin, never on argv.
    fn submit(&self, ext_id: &str, flag: &str) -> Result<SubmitStatus, PlatformError> {
        use std::io::Write;
        let mut child = std::process::Command::new(&self.hook)
            .arg(ext_id)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .map_err(|e| PlatformError::Http(e.to_string()))?;
        if let Some(mut stdin) = child.stdin.take() {
            stdin
                .write_all(flag.as_bytes())
                .map_err(|e| PlatformError::Http(e.to_string()))?;
        }
        let out = child
            .wait_with_output()
            .map_err(|e| PlatformError::Http(e.to_string()))?;
        let text = String::from_utf8_lossy(&out.stdout);
        Ok(parse_status(text.trim()))
    }
}

fn parse_status(s: &str) -> SubmitStatus {
    match s {
        "correct" => SubmitStatus::Correct,
        "incorrect" => SubmitStatus::Incorrect,
        "already_solved" => SubmitStatus::AlreadySolved,
        "paused" => SubmitStatus::Paused,
        "ratelimited" => SubmitStatus::Ratelimited,
        "authentication_required" => SubmitStatus::AuthenticationRequired,
        _ => SubmitStatus::Error,
    }
}

fn parse_challenges(raw: &str) -> Result<Vec<RemoteChallenge>, PlatformError> {
    #[derive(Deserialize)]
    struct Row {
        id: serde_json::Value,
        name: String,
        #[serde(default)]
        category: String,
        #[serde(default)]
        value: i64,
        #[serde(default)]
        solves: Option<i64>,
        #[serde(default)]
        state: String,
    }
    let v: serde_json::Value =
        serde_json::from_str(raw).map_err(|e| PlatformError::BadResponse(e.to_string()))?;
    let rows = v
        .get("data")
        .cloned()
        .unwrap_or(v.clone())
        .as_array()
        .cloned()
        .ok_or_else(|| PlatformError::BadResponse("expected an array of challenges".into()))?;
    rows.into_iter()
        .map(|r| {
            let row: Row =
                serde_json::from_value(r).map_err(|e| PlatformError::BadResponse(e.to_string()))?;
            Ok(RemoteChallenge {
                ext_id: match row.id {
                    serde_json::Value::String(s) => s,
                    other => other.to_string(),
                },
                name: row.name,
                category: row.category,
                points: row.value,
                solves: row.solves,
                state: if row.state.is_empty() {
                    "visible".into()
                } else {
                    row.state
                },
            })
        })
        .collect()
}

/// Why a submit was refused before reaching the platform.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubmitRefusal {
    Killswitch,
    AttemptCap,
    RateCap,
    Duplicate,
    NotConfirmed,
}

impl SubmitRefusal {
    pub fn as_str(self) -> &'static str {
        match self {
            SubmitRefusal::Killswitch => "killswitch",
            SubmitRefusal::AttemptCap => "attempt_cap",
            SubmitRefusal::RateCap => "rate_cap",
            SubmitRefusal::Duplicate => "duplicate",
            SubmitRefusal::NotConfirmed => "not_confirmed",
        }
    }
}

pub const MAX_ATTEMPTS_PER_CHALLENGE: u32 = 5;
pub const MAX_ATTEMPTS_PER_MINUTE: usize = 20;

/// Enforces the caps, dedupe and the kill switch. Pure apart from the clock.
#[derive(Debug, Default)]
pub struct AttemptGuard {
    per_challenge: HashMap<String, u32>,
    seen: HashSet<(String, String)>,
    window: VecDeque<Instant>,
}

impl AttemptGuard {
    /// `flag_sha256` is the hash, never the flag.
    pub fn allow(
        &mut self,
        challenge: &str,
        flag_sha256: &str,
        killswitch: bool,
        confirmed: bool,
        now: Instant,
    ) -> Result<(), SubmitRefusal> {
        if killswitch {
            return Err(SubmitRefusal::Killswitch);
        }
        if !confirmed {
            return Err(SubmitRefusal::NotConfirmed);
        }
        if !self
            .seen
            .insert((challenge.to_string(), flag_sha256.to_string()))
        {
            return Err(SubmitRefusal::Duplicate);
        }
        let attempts = self.per_challenge.entry(challenge.to_string()).or_insert(0);
        if *attempts >= MAX_ATTEMPTS_PER_CHALLENGE {
            return Err(SubmitRefusal::AttemptCap);
        }
        while self
            .window
            .front()
            .is_some_and(|t| now.duration_since(*t) > Duration::from_secs(60))
        {
            self.window.pop_front();
        }
        if self.window.len() >= MAX_ATTEMPTS_PER_MINUTE {
            return Err(SubmitRefusal::RateCap);
        }
        *attempts += 1;
        self.window.push_back(now);
        Ok(())
    }

    pub fn attempts(&self, challenge: &str) -> u32 {
        self.per_challenge.get(challenge).copied().unwrap_or(0)
    }
}

/// Auto-submit needs both switches: the platform's `auto_submit` and the host's
/// explicit confirmation for this attempt.
pub fn may_auto_submit(policy_auto: bool, host_confirmed: bool) -> bool {
    policy_auto && host_confirmed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn caps_dedupe_and_killswitch() {
        let mut g = AttemptGuard::default();
        let now = Instant::now();
        for i in 0..MAX_ATTEMPTS_PER_CHALLENGE {
            assert_eq!(g.allow("C-1", &format!("h{i}"), false, true, now), Ok(()));
        }
        assert_eq!(
            g.allow("C-1", "h-new", false, true, now),
            Err(SubmitRefusal::AttemptCap)
        );
        // A duplicate flag never reaches the platform.
        let mut g = AttemptGuard::default();
        assert_eq!(g.allow("C-2", "same", false, true, now), Ok(()));
        assert_eq!(
            g.allow("C-2", "same", false, true, now),
            Err(SubmitRefusal::Duplicate)
        );
        // Kill switch wins over everything.
        assert_eq!(
            g.allow("C-3", "x", true, true, now),
            Err(SubmitRefusal::Killswitch)
        );
        // Unconfirmed is refused.
        assert_eq!(
            g.allow("C-4", "x", false, false, now),
            Err(SubmitRefusal::NotConfirmed)
        );
    }

    #[test]
    fn minute_window_rate_cap() {
        let mut g = AttemptGuard::default();
        let now = Instant::now();
        for i in 0..MAX_ATTEMPTS_PER_MINUTE {
            assert_eq!(
                g.allow(&format!("C-{i}"), &format!("h{i}"), false, true, now),
                Ok(())
            );
        }
        assert_eq!(
            g.allow("C-late", "late", false, true, now),
            Err(SubmitRefusal::RateCap)
        );
        // A minute later the window is empty again.
        let later = now + Duration::from_secs(61);
        assert_eq!(g.allow("C-late", "late2", false, true, later), Ok(()));
    }

    #[test]
    fn auto_submit_needs_two_switches() {
        assert!(!may_auto_submit(false, true));
        assert!(!may_auto_submit(true, false));
        assert!(may_auto_submit(true, true));
    }

    #[test]
    fn import_parses_ctfd_shaped_json_and_never_submits() {
        let dir = std::env::temp_dir().join(format!("warroom-import-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("challenges.json");
        std::fs::write(
            &path,
            r#"{"success":true,"data":[{"id":7,"name":"SQL 101","category":"web","value":100,"solves":3,"state":"visible"}]}"#,
        )
        .unwrap();
        let adapter = Import {
            source: ImportSource::File(path),
        };
        let rows = adapter.sync().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].ext_id, "7");
        assert_eq!(rows[0].points, 100);
        assert_eq!(adapter.submit("7", "flag{x}"), Err(PlatformError::NoSubmit));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
