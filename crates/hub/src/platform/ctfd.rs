//! CTFd adapter: read challenges, submit attempts. The token is host-only.

use std::time::Duration;

use serde_json::{Value, json};

use super::{
    PlatformAdapter, PlatformError, PlatformMode, RemoteChallenge, SubmitStatus, parse_challenges,
    parse_status,
};

pub struct Ctfd {
    pub base_url: String,
    /// CTFd API token. Never logged, never put in an event.
    pub token: String,
    pub timeout: Duration,
}

impl Ctfd {
    pub fn new(base_url: impl Into<String>, token: impl Into<String>) -> Self {
        Self {
            base_url: base_url.into().trim_end_matches('/').to_string(),
            token: token.into(),
            timeout: Duration::from_secs(15),
        }
    }

    fn client(&self) -> reqwest::blocking::Client {
        reqwest::blocking::Client::builder()
            .timeout(self.timeout)
            .build()
            .unwrap_or_default()
    }

    fn get(&self, path: &str) -> Result<Value, PlatformError> {
        let res = self
            .client()
            .get(format!("{}{}", self.base_url, path))
            .header("Authorization", format!("Token {}", self.token))
            .header("Accept", "application/json")
            .send()
            .map_err(|e| PlatformError::Http(e.to_string()))?;
        classify(res)
    }

    fn post(&self, path: &str, body: &Value) -> Result<Value, PlatformError> {
        let res = self
            .client()
            .post(format!("{}{}", self.base_url, path))
            .header("Authorization", format!("Token {}", self.token))
            .header("Accept", "application/json")
            .json(body)
            .send()
            .map_err(|e| PlatformError::Http(e.to_string()))?;
        classify(res)
    }
}

fn classify(res: reqwest::blocking::Response) -> Result<Value, PlatformError> {
    let status = res.status();
    if status.as_u16() == 401 || status.as_u16() == 403 {
        return Err(PlatformError::AuthenticationRequired);
    }
    if status.as_u16() == 429 {
        return Ok(json!({"success": false, "data": {"status": "ratelimited"}}));
    }
    let body: Value = res
        .json()
        .map_err(|e| PlatformError::BadResponse(e.to_string()))?;
    if !status.is_success() {
        return Err(PlatformError::Http(format!("HTTP {status}: {body}")));
    }
    Ok(body)
}

impl PlatformAdapter for Ctfd {
    fn id(&self) -> &'static str {
        "ctfd"
    }

    fn mode(&self) -> PlatformMode {
        PlatformMode::Ctfd
    }

    fn sync(&self) -> Result<Vec<RemoteChallenge>, PlatformError> {
        let v = self.get("/api/v1/challenges")?;
        parse_challenges(&v.to_string())
    }

    fn submit(&self, ext_id: &str, flag: &str) -> Result<SubmitStatus, PlatformError> {
        // CTFd wants a numeric challenge id; a non-numeric one is a bug upstream.
        let challenge_id: i64 = ext_id
            .parse()
            .map_err(|_| PlatformError::BadResponse("CTFd challenge id must be numeric".into()))?;
        let v = self.post(
            "/api/v1/challenges/attempt",
            &json!({"challenge_id": challenge_id, "submission": flag}),
        )?;
        let status = v
            .get("data")
            .and_then(|d| d.get("status"))
            .and_then(|s| s.as_str())
            .unwrap_or("error");
        Ok(parse_status(status))
    }
}
