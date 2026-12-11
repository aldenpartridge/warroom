#![forbid(unsafe_code)]

mod sandbox;
#[cfg(feature = "tui")]
mod tui;
use std::{
    fs,
    io::BufRead,
    net::SocketAddr,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

const SESSION_FILE: &str = ".warroom/session.json";
const CLIENT_FILE: &str = ".warroom/client.json";

#[derive(Parser)]
#[command(
    name = "warroom",
    version,
    about = "Private multi-agent collaboration over Tailscale"
)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

/// Arguments for `warroom run` (boxed in `Cmd::Run`: the variant is wide).
#[derive(clap::Args)]
struct RunArgs {
    /// Sandbox backend; only `docker` in this release.
    #[arg(long)]
    sandbox: String,
    /// Container image (e.g. alpine:latest, debian:bookworm-slim).
    #[arg(long)]
    image: Option<String>,
    /// Agent name for the container (default: agent).
    #[arg(long)]
    name: Option<String>,
    /// Host workspace mounted at /workspace (default: cwd).
    #[arg(long)]
    workspace: Option<PathBuf>,
    #[arg(long, default_value = "2048m")]
    memory: String,
    #[arg(long, default_value = "2")]
    cpus: String,
    #[arg(long, default_value = "256")]
    pids: String,
    #[arg(long, default_value = "512m")]
    shm: String,
    #[arg(long, default_value = "512m")]
    tmp: String,
    #[arg(long, default_value = "warroom-sbx")]
    network: String,
    #[arg(long, default_value = "172.31.250.0/24")]
    subnet: String,
    /// Container user as uid:gid (default on Unix: your uid:gid).
    #[arg(long)]
    user: Option<String>,
    /// Keep the container after the command exits.
    #[arg(long)]
    keep: bool,
    /// Mount this warroom binary at /usr/local/bin/warroom (--with-warroom-bin=false to skip).
    #[arg(long, default_value_t = true)]
    with_warroom_bin: bool,
    /// Run in a git worktree for this task (.warroom/worktrees/<task>).
    #[arg(long)]
    task: Option<String>,
    #[arg(trailing_var_arg = true, required = true)]
    cmd: Vec<String>,
}

#[derive(Subcommand)]
enum Cmd {
    /// Start a hub for this session (prints a join link).
    Host {
        /// Address to listen on; repeat for IPv4 and IPv6 (e.g. --bind 100.64.0.1:7777 --bind [fd7a::1]:7777).
        /// Default: every tailnet address this node has, on port 7777.
        #[arg(long)]
        bind: Vec<SocketAddr>,
        #[arg(long, default_value = ".warroom/events.db")]
        db: PathBuf,
        /// Scope shown to every agent and on the dashboard.
        #[arg(long, default_value = "authorized targets only")]
        scope: String,
        /// Permit a loopback bind for local development (never for a real session).
        #[arg(long)]
        allow_loopback: bool,
        /// CTFd base URL; the API token is read from WARROOM_CTFD_TOKEN, never argv.
        #[arg(long)]
        ctfd_url: Option<String>,
    },
    /// Save a join link as this machine's client config.
    Join {
        link: String,
        #[arg(long, default_value = "peer/cli")]
        agent: String,
        /// Sandbox profile recorded at join (shown in the dashboard roster).
        #[arg(long, env = "WARROOM_SANDBOX_PROFILE")]
        sandbox_profile: Option<String>,
    },
    /// Run a command for an agent inside a per-agent Docker sandbox holding
    /// only its workspace, client config, daemon socket and the warroom binary.
    Run {
        #[command(flatten)]
        args: Box<RunArgs>,
    },
    /// Send a message to the room.
    Send {
        text: String,
        #[arg(long, default_value = "inform")]
        intent: String,
    },
    /// Ask the room a question (a request-intent message) and print its id.
    Ask {
        text: String,
        #[arg(long, default_value = "120")]
        timeout: u64,
    },
    /// Release a claimed task.
    Release {
        task: String,
        #[arg(long, default_value = "released")]
        reason: String,
    },
    /// List peers and their harnesses.
    Who,
    /// Print what an agent needs before acting: scope, peers, board, nonce.
    Context,
    /// Report this agent's state to the hub.
    Status {
        #[arg(default_value = "idle")]
        state: String,
        #[arg(long)]
        task: Option<String>,
        /// Free-text detail shown on the agent activity timeline.
        #[arg(long)]
        detail: Option<String>,
    },
    /// Post a progress update: what you are doing right now.
    Progress {
        /// Short text for the activity timeline, e.g. "scanning /admin routes".
        text: String,
        #[arg(long)]
        task: Option<String>,
    },
    /// End the session (host token) and revoke every token.
    Stop,
    /// Mint an operator (human chat) token and print its dashboard link (host machine only).
    Operator { name: String },
    /// Install warroom into a harness's instruction and MCP config.
    Setup {
        harness: String,
        #[arg(long, default_value = ".")]
        root: PathBuf,
        #[arg(long)]
        force: bool,
        #[arg(long)]
        yes: bool,
    },
    /// Restore a harness's files to their pre-setup bytes.
    Uninstall {
        harness: String,
        #[arg(long, default_value = ".")]
        root: PathBuf,
        #[arg(long)]
        yes: bool,
    },
    /// Run the conformance suite next to this binary.
    Conformance {
        #[arg(trailing_var_arg = true)]
        args: Vec<String>,
    },
    /// Build a deterministic report (Markdown + HTML + manifest).
    Report {
        /// Directory to write report.md, report.html and manifest.json into.
        #[arg(long)]
        out: Option<PathBuf>,
        /// Include host-revealed fields.
        #[arg(long)]
        revealed: bool,
    },
    /// Print events in `from..=to` inclusive (both ends).
    Replay { from: i64, to: i64 },
    /// CTFd / challenge-platform actions.
    Platform {
        #[command(subcommand)]
        cmd: PlatformCmd,
    },
    /// Copy the session log, blobs and report into a directory.
    Archive {
        dir: PathBuf,
        #[arg(long, default_value = ".warroom/events.db")]
        db: PathBuf,
    },
    /// Verify an archive and reproduce its report byte-for-byte.
    Restore { dir: PathBuf },
    /// Stream events until interrupted.
    Listen,
    /// Print the task board.
    Tasks,
    /// Create a task (host machine only).
    New {
        title: String,
        /// Explicit task id (default: generated).
        #[arg(long)]
        id: Option<String>,
    },
    /// Claim a task with an approach.
    Claim {
        task: String,
        #[arg(long, default_value = "default")]
        approach: String,
    },
    /// Solve a task, optionally attaching encrypted flag/writeup evidence.
    Solve {
        task: String,
        #[arg(long)]
        flag: Option<String>,
        #[arg(long)]
        writeup: Option<String>,
        /// Screenshot or log file to attach as evidence.
        #[arg(long)]
        evidence: Option<PathBuf>,
    },
    /// Propose a flag or answer for host review (never submits).
    Propose {
        task: String,
        /// File holding the proposed answer (`flag{...}`); `-` reads stdin.
        /// Uploaded as encrypted evidence; the log only stores its id.
        #[arg(long)]
        answer_file: PathBuf,
        #[arg(long)]
        why: Option<String>,
        #[arg(long, default_value = "not reported")]
        confidence: String,
        /// Source URL; repeatable.
        #[arg(long = "source")]
        sources: Vec<String>,
    },
    /// Host review of a proposal: confirmed | rejected | needs-evidence.
    Review {
        task: String,
        #[arg(long, default_value = "confirmed")]
        verdict: String,
    },
    /// Print (and open) the dashboard URL.
    Watch,
    /// Check the hub connection and version.
    Doctor,
    /// Run the local daemon: one hub connection shared by every agent on this machine.
    Daemon,
    /// MCP server over stdio (Tier 2) for any harness with MCP support.
    Mcp,
    /// Full-screen watch: roster, feed and board (build with --features tui).
    #[cfg(feature = "tui")]
    Tui,
}

#[derive(Subcommand)]
enum PlatformCmd {
    /// Pull challenges from the configured platform (host).
    Sync,
    /// Propose a flag for host review (never submits).
    Propose {
        task: String,
        ext_id: String,
        #[arg(long)]
        evidence: Option<String>,
    },
    /// Submit a flag through the platform (host, explicit confirmation).
    Submit {
        task: String,
        ext_id: String,
        flag: String,
        #[arg(long)]
        confirm: bool,
    },
}

#[derive(Serialize, Deserialize)]
struct SessionFile {
    hub_url: String,
    host_token: String,
    invite_token: String,
    session_id: String,
    protocol_major: u8,
}

#[derive(Serialize, Deserialize)]
struct ClientFile {
    hub_url: String,
    token: String,
    agent: String,
    protocol_major: u8,
}

fn random_token() -> String {
    use rand::Rng;
    let mut bytes = [0u8; 24];
    rand::rng().fill_bytes(&mut bytes);
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn write_private(path: &Path, contents: &str) -> Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    #[cfg(unix)]
    {
        use std::{
            io::Write,
            os::unix::fs::{OpenOptionsExt, PermissionsExt},
        };
        // Create the file 0600 from the first byte: a token must never be
        // readable by others, not even between write and chmod.
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(path)?;
        file.write_all(contents.as_bytes())?;
        // mode() only applies at creation; fix a pre-existing file too.
        fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    }
    #[cfg(not(unix))]
    fs::write(path, contents)?;
    Ok(())
}

fn client_cfg() -> Result<ClientFile> {
    let raw = fs::read_to_string(CLIENT_FILE).with_context(|| {
        format!("no client config at {CLIENT_FILE}; run `warroom join <link>` first")
    })?;
    let cfg: ClientFile = serde_json::from_str(&raw)?;
    if let Some(reason) = warroom_core::version::incompatible(cfg.protocol_major) {
        bail!(reason);
    }
    Ok(cfg)
}

fn client_header() -> String {
    format!(
        "{}/{}",
        env!("CARGO_PKG_VERSION"),
        warroom_core::PROTOCOL_MAJOR
    )
}

fn http_error(e: reqwest::Error) -> anyhow::Error {
    anyhow::anyhow!("hub request failed: {e}")
}

fn read_json(res: reqwest::blocking::Response) -> Result<Value> {
    let status = res.status();
    let body: Value = res.json().unwrap_or_else(|_| json!({}));
    if !status.is_success() {
        bail!("hub returned {status}: {body}");
    }
    Ok(body)
}

fn post(
    cfg: &ClientFile,
    kind: &str,
    intent: Option<&str>,
    body: Value,
    to: Option<Value>,
) -> Result<Value> {
    let mut cmd = json!({
        "v": 1,
        "id": warroom_core::ids::new_id("cmd"),
        "kind": kind,
        "body": body,
        "ext": {}
    });
    if let Some(i) = intent {
        cmd["intent"] = json!(i);
    }
    if let Some(t) = to {
        cmd["to"] = t;
    }
    let res = reqwest::blocking::Client::new()
        .post(format!("{}/api/commands", cfg.hub_url))
        .bearer_auth(&cfg.token)
        .header("x-warroom-agent", &cfg.agent)
        .header("x-warroom-client", client_header())
        .json(&cmd)
        .send()
        .map_err(http_error)?;
    read_json(res)
}

fn get_json(cfg: &ClientFile, path: &str) -> Result<Value> {
    let res = reqwest::blocking::Client::new()
        .get(format!("{}{}", cfg.hub_url, path))
        .bearer_auth(&cfg.token)
        .header("x-warroom-client", client_header())
        .send()
        .map_err(http_error)?;
    read_json(res)
}

fn post_json(cfg: &ClientFile, path: &str, body: Value) -> Result<Value> {
    let res = reqwest::blocking::Client::new()
        .post(format!("{}{}", cfg.hub_url, path))
        .bearer_auth(&cfg.token)
        .header("x-warroom-client", client_header())
        .json(&body)
        .send()
        .map_err(http_error)?;
    read_json(res)
}

/// Copies a consistent snapshot of the log plus blobs and the report.
fn archive(dir: &Path, db: &Path) -> Result<()> {
    fs::create_dir_all(dir)?;
    let store = warroom_store::Store::open_readonly(db)?;
    let target = dir.join("events.db");
    if target.exists() {
        fs::remove_file(&target)?;
    }
    store.backup_to(&target)?;
    let data_dir = db.parent().unwrap_or(Path::new("."));
    copy_tree(&data_dir.join("sessions"), &dir.join("sessions"))?;
    let events = store.after(0, 1_000_000)?;
    let cores: Vec<_> = events.iter().map(|e| e.core.clone()).collect();
    let projections = warroom_core::Projections::from_log(cores.iter());
    let report = warroom_hub::report::build(&warroom_hub::report::ReportInput {
        projections: &projections,
        events: &events,
        through_seq: store.max_seq()?,
        redaction: warroom_hub::report::Redaction::Default,
    });
    write_report_files(dir, &report)?;
    let manifest = json!({
        "session_id": projections.roster.session.as_ref().map(|s| s.session_id.clone()).unwrap_or_default(),
        "through_seq": store.max_seq()?,
        "events": events.len(),
        "db_sha256": sha256_hex(&fs::read(&target)?),
        "report_manifest": report.manifest,
    });
    fs::write(
        dir.join("archive.json"),
        serde_json::to_string_pretty(&manifest)?,
    )?;
    println!("archived {} event(s) to {}", events.len(), dir.display());
    Ok(())
}

fn copy_tree(from: &Path, to: &Path) -> Result<()> {
    if !from.exists() {
        return Ok(());
    }
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let src = entry.path();
        let dst = to.join(entry.file_name());
        if src.is_dir() {
            fs::create_dir_all(&dst)?;
            copy_tree(&src, &dst)?;
        } else {
            if let Some(parent) = dst.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::copy(&src, &dst)?;
        }
    }
    Ok(())
}

/// Re-derives the report from the archived log and compares it byte-for-byte.
fn restore(dir: &Path) -> Result<()> {
    let archived_db = dir.join("events.db");
    if !archived_db.exists() {
        bail!("{} has no events.db", dir.display());
    }
    let work = Path::new(".warroom/restored.db");
    if let Some(parent) = work.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::copy(&archived_db, work)?;
    let store = warroom_store::Store::open(work)?;
    let verified = store.verify_chain()?;
    let events = store.after(0, 1_000_000)?;
    let cores: Vec<_> = events.iter().map(|e| e.core.clone()).collect();
    let projections = warroom_core::Projections::from_log(cores.iter());
    let report = warroom_hub::report::build(&warroom_hub::report::ReportInput {
        projections: &projections,
        events: &events,
        through_seq: store.max_seq()?,
        redaction: warroom_hub::report::Redaction::Default,
    });
    let archived_md = fs::read_to_string(dir.join("report.md"))?;
    if report.markdown != archived_md {
        bail!("regenerated report differs from the archive");
    }
    let archived_manifest: Value =
        serde_json::from_str(&fs::read_to_string(dir.join("manifest.json"))?)?;
    if archived_manifest["outputs"]["markdown_sha256"]
        != report.manifest["outputs"]["markdown_sha256"]
        || archived_manifest["outputs"]["html_sha256"] != report.manifest["outputs"]["html_sha256"]
    {
        bail!("manifest hashes differ after restore");
    }
    println!(
        "restored · {} events · chain verified ({verified}) · report reproduced byte-for-byte",
        events.len()
    );
    Ok(())
}

fn host_cfg() -> Result<ClientFile> {
    let raw = fs::read_to_string(SESSION_FILE).with_context(|| {
        format!("no host session at {SESSION_FILE}; run `warroom host` on this machine")
    })?;
    let session: SessionFile = serde_json::from_str(&raw)?;
    Ok(ClientFile {
        hub_url: session.hub_url,
        token: session.host_token,
        agent: "host".into(),
        protocol_major: session.protocol_major,
    })
}

fn agent_client(cfg: &ClientFile) -> warroom_daemon::Client {
    warroom_daemon::Client {
        hub_url: cfg.hub_url.clone(),
        token: cfg.token.clone(),
        agent: cfg.agent.clone(),
    }
}

/// Stream events from the daemon until interrupted.
fn subscribe_daemon(since: i64) -> Result<()> {
    use std::io::{BufRead, BufReader, Write};
    let cfg = client_cfg()?;
    let stream = warroom_daemon::connect(&cfg.hub_url)
        .with_context(|| format!("no daemon at {}", warroom_daemon::endpoint(&cfg.hub_url)))?;
    let mut conn = BufReader::new(stream);
    writeln!(
        conn.get_mut(),
        "{}",
        json!({"id": 1, "op": "subscribe", "args": {"since": since}})
    )?;
    let mut line = String::new();
    while conn.read_line(&mut line)? > 0 {
        let v: Value = serde_json::from_str(&line).unwrap_or(json!({}));
        if let Some(ev) = v.get("event") {
            println!(
                "#{:<6} {:<22} {:<16} {}",
                ev["seq"],
                ev["type"].as_str().unwrap_or(""),
                ev["actor"].as_str().unwrap_or(""),
                ev["data"]["text"].as_str().unwrap_or("")
            );
        } else if v["ok"].as_bool() == Some(false) {
            bail!("daemon: {}", v["error"].as_str().unwrap_or("error"));
        }
        line.clear();
    }
    Ok(())
}

fn open_url(url: &str) {
    #[cfg(target_os = "linux")]
    let (cmd, args): (&str, &[&str]) = ("xdg-open", &[url]);
    #[cfg(target_os = "macos")]
    let (cmd, args): (&str, &[&str]) = ("open", &[url]);
    #[cfg(target_os = "windows")]
    let (cmd, args): (&str, &[&str]) = ("cmd", &["/C", "start", "", url]);
    let _ = std::process::Command::new(cmd).args(args).spawn();
}

fn evidence_kind(path: &Path, bytes: &[u8]) -> (&'static str, &'static str) {
    let image = bytes.starts_with(b"\x89PNG\r\n\x1a\n")
        || bytes.starts_with(&[0xff, 0xd8, 0xff])
        || (bytes.len() > 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP");
    if image {
        ("screenshot", "image/png")
    } else if path.extension().and_then(|e| e.to_str()) == Some("md") {
        ("writeup", "text/markdown")
    } else {
        ("source_log", "text/plain")
    }
}

/// Uploads one encrypted evidence blob and returns its evidence id.
fn upload_evidence(
    cfg: &ClientFile,
    task: &str,
    kind: &str,
    mime: &str,
    bytes: &[u8],
) -> Result<String> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let res = reqwest::blocking::Client::new()
        .post(format!("{}/api/evidence", cfg.hub_url))
        .bearer_auth(&cfg.token)
        .header("x-warroom-client", client_header())
        .json(&json!({
            "task_id": task,
            "kind": kind,
            "mime": mime,
            "data_base64": STANDARD.encode(bytes),
            "sources": []
        }))
        .send()
        .map_err(http_error)?;
    let out = read_json(res)?;
    out["evidence_id"]
        .as_str()
        .map(str::to_owned)
        .context("hub did not return an evidence id")
}

fn confirm(prompt: &str) -> Result<bool> {
    use std::io::Write;
    print!("{prompt}");
    std::io::stdout().flush()?;
    let mut line = String::new();
    std::io::stdin().read_line(&mut line)?;
    Ok(matches!(
        line.trim().to_ascii_lowercase().as_str(),
        "y" | "yes"
    ))
}

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Rebuilds the report from the hub's snapshot and event range.
fn build_report(
    cfg: &ClientFile,
    redaction: warroom_hub::report::Redaction,
) -> Result<warroom_hub::report::ReportOutput> {
    let snap = get_json(cfg, "/api/snapshot")?;
    let through = snap["through_seq"].as_i64().unwrap_or(0);
    let events = get_json(
        cfg,
        &format!("/api/events/range?after=0&through={through}&limit=1000"),
    )?;
    let projections: warroom_core::Projections = serde_json::from_value(snap["state"].clone())?;
    let events: Vec<warroom_core::EventEnvelope> =
        serde_json::from_value(events["events"].clone())?;
    Ok(warroom_hub::report::build(
        &warroom_hub::report::ReportInput {
            projections: &projections,
            events: &events,
            through_seq: through,
            redaction,
        },
    ))
}

fn write_report_files(dir: &Path, report: &warroom_hub::report::ReportOutput) -> Result<()> {
    fs::create_dir_all(dir)?;
    fs::write(dir.join("report.md"), &report.markdown)?;
    fs::write(dir.join("report.html"), &report.html)?;
    fs::write(
        dir.join("manifest.json"),
        serde_json::to_string_pretty(&report.manifest)?,
    )?;
    Ok(())
}

fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .with_target(false)
        .init();
    match Cli::parse().cmd {
        Cmd::Host {
            bind,
            db,
            scope,
            allow_loopback,
            ctfd_url,
        } => {
            let binds = if bind.is_empty() {
                const PORT: u16 = 7777;
                match warroom_hub::tailnet::discover() {
                    Ok(ips) => ips
                        .into_iter()
                        .map(|ip| SocketAddr::new(ip, PORT))
                        .collect(),
                    Err(reason) => {
                        eprintln!("{reason}");
                        std::process::exit(1);
                    }
                }
            } else {
                bind
            };
            let binds = match warroom_hub::tailnet::bind_addresses(&binds, allow_loopback) {
                Ok(b) => b,
                Err(reason) => {
                    eprintln!("{reason}");
                    let fatal = matches!(
                        reason,
                        warroom_hub::tailnet::BindError::NotTailnet(_)
                            | warroom_hub::tailnet::BindError::Unspecified(_)
                    );
                    std::process::exit(if fatal { 2 } else { 1 });
                }
            };
            // Peek before minting anything; the scoped store drops (releasing
            // the exclusive lock) before `serve` reopens the same log.
            let (max_seq, session_row, host_row_hash) = {
                let store = warroom_store::Store::open(&db)?;
                let host_hash = store
                    .tokens_load()?
                    .iter()
                    .find(|t| t.kind == "host")
                    .map(|t| t.hash.clone());
                (store.max_seq()?, store.session_get()?, host_hash)
            };
            let (
                host_token,
                invite_token,
                session_id,
                scope_value,
                policy_value,
                resume,
                wrote_fresh,
            ) = if max_seq > 0 {
                let raw = match fs::read_to_string(SESSION_FILE) {
                    Ok(raw) => raw,
                    Err(_) => {
                        eprintln!(
                            "no host session at {SESSION_FILE}; cannot resume existing log (restore it from backup or use a different --db)"
                        );
                        std::process::exit(2);
                    }
                };
                let mut session: SessionFile = serde_json::from_str(&raw)?;
                if let Some(expected) = &host_row_hash
                    && warroom_hub::auth::hash_token(&session.host_token).to_vec() != *expected
                {
                    eprintln!(
                        "host token in {SESSION_FILE} does not match the database; refusing to resume"
                    );
                    std::process::exit(2);
                }
                let Some((db_session_id, db_scope, db_policy)) = session_row else {
                    bail!(
                        "database already contains a session but no session row; refusing to resume"
                    );
                };
                if db_scope != json!({"profile": "ctf", "statement": scope}) {
                    eprintln!(
                        "warning: --scope ignored on resume; using the scope stored in the database"
                    );
                }
                session.hub_url = format!("http://{}", binds[0]);
                session.session_id = db_session_id.clone();
                write_private(
                    Path::new(SESSION_FILE),
                    &serde_json::to_string_pretty(&session)?,
                )?;
                (
                    session.host_token.clone(),
                    session.invite_token.clone(),
                    db_session_id,
                    db_scope,
                    db_policy,
                    true,
                    false,
                )
            } else {
                let host_token = random_token();
                let invite_token = random_token();
                let session_id = warroom_core::ids::new_id("s");
                let session = SessionFile {
                    hub_url: format!("http://{}", binds[0]),
                    host_token: host_token.clone(),
                    invite_token: invite_token.clone(),
                    session_id: session_id.clone(),
                    protocol_major: warroom_core::PROTOCOL_MAJOR,
                };
                write_private(
                    Path::new(SESSION_FILE),
                    &serde_json::to_string_pretty(&session)?,
                )?;
                (
                    host_token,
                    invite_token,
                    session_id,
                    json!({"profile": "ctf", "statement": scope}),
                    json!({"auto_submit": false, "allow_roaming": false}),
                    false,
                    true,
                )
            };
            println!(
                "warroom v{} · session {session_id}",
                env!("CARGO_PKG_VERSION")
            );
            for b in &binds {
                println!(
                    "join link: warroom://{b}?token={invite_token}&v={}",
                    warroom_core::PROTOCOL_MAJOR
                );
                println!("dashboard: http://{b}/?token={invite_token}");
            }
            let mut hub_cfg = warroom_hub::Config::new(binds, db, session_id, scope_value);
            hub_cfg.policy = policy_value;
            hub_cfg.host_token = host_token.clone();
            hub_cfg.invite_token = invite_token;
            hub_cfg.allow_loopback = allow_loopback;
            hub_cfg.resume = resume;
            hub_cfg.evidence_key = Some(warroom_hub::auth::hash_token(&format!(
                "warroom-evidence-v1:{host_token}"
            )));
            if let Some(url) = ctfd_url {
                let token =
                    std::env::var("WARROOM_CTFD_TOKEN").context("WARROOM_CTFD_TOKEN is not set")?;
                hub_cfg.platform = Some(warroom_hub::platform::PlatformConfig::Ctfd {
                    base_url: url,
                    token,
                });
            }
            // Only `host` needs the async runtime; every other command uses the
            // blocking HTTP client, which must not run inside a runtime.
            let result = tokio::runtime::Runtime::new()?.block_on(warroom_hub::serve(hub_cfg));
            if let Err(e) = result {
                if wrote_fresh {
                    let _ = fs::remove_file(SESSION_FILE);
                }
                return Err(e);
            }
        }
        Cmd::Join {
            link,
            agent,
            sandbox_profile,
        } => {
            let rest = link
                .strip_prefix("warroom://")
                .with_context(|| "expected a warroom:// join link")?;
            let (addr, query) = rest.split_once('?').unwrap_or((rest, ""));
            let mut invite = None;
            let mut major = warroom_core::PROTOCOL_MAJOR;
            for pair in query.split('&').filter(|p| !p.is_empty()) {
                let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
                match k {
                    "token" => invite = Some(v.to_string()),
                    "v" => major = v.parse().unwrap_or(0),
                    _ => {}
                }
            }
            let invite = invite.context("join link has no token")?;
            if let Some(reason) = warroom_core::version::incompatible(major) {
                eprintln!("{reason}");
                std::process::exit(3);
            }
            let hub_url = format!("http://{addr}");
            let client = reqwest::blocking::Client::new();
            // Check compatibility before spending the invite.
            let compat: Value = client
                .get(format!("{hub_url}/compatibility"))
                .header("x-warroom-client", client_header())
                .send()?
                .error_for_status()?
                .json()?;
            let hub_major = compat["protocol_major"].as_u64().unwrap_or(0) as u8;
            if let Some(reason) = warroom_core::version::incompatible(hub_major) {
                eprintln!("{reason}");
                eprintln!("Rebuild:  cargo build --release --locked");
                std::process::exit(3);
            }
            let (harness, name) = agent
                .split_once('/')
                .map(|(h, n)| (h.to_string(), n.to_string()))
                .unwrap_or_else(|| ("cli".into(), agent.clone()));
            let mut agent_obj = json!({"name": name, "harness": harness});
            if let Some(profile) = &sandbox_profile {
                agent_obj["sandbox_profile"] = json!(profile);
            }
            let res = client
                .post(format!("{hub_url}/join"))
                .header("x-warroom-client", client_header())
                .json(&json!({
                    "invite": invite,
                    "agent": agent_obj
                }))
                .send()?;
            let status = res.status();
            let body: Value = res.json().unwrap_or_else(|_| json!({}));
            if !status.is_success() {
                bail!("join failed ({status}): {body}");
            }
            let cfg = ClientFile {
                hub_url,
                token: body["agent_token"]
                    .as_str()
                    .context("hub did not return an agent token")?
                    .to_string(),
                agent: body["agent_id"].as_str().unwrap_or(&agent).to_string(),
                protocol_major: hub_major,
            };
            write_private(Path::new(CLIENT_FILE), &serde_json::to_string_pretty(&cfg)?)?;
            println!("joined {} as {}", cfg.hub_url, cfg.agent);
            println!("dashboard: {}/?token={}", cfg.hub_url, cfg.token);
        }
        Cmd::Send { text, intent } => {
            let cfg = client_cfg()?;
            let out = agent_client(&cfg).call("send", json!({ "text": text, "intent": intent }))?;
            println!("sent · seq {}", out["seq"]);
        }
        Cmd::Ask { text, timeout } => {
            let cfg = client_cfg()?;
            let out =
                agent_client(&cfg).call("ask", json!({ "text": text, "timeout": timeout }))?;
            println!(
                "asked · seq {} · the answer arrives as mail (`warroom listen`)",
                out["seq"]
            );
        }
        Cmd::Release { task, reason } => {
            let cfg = client_cfg()?;
            let out =
                agent_client(&cfg).call("release", json!({ "task": task, "reason": reason }))?;
            println!("released · seq {}", out["seq"]);
        }
        Cmd::Who => {
            let cfg = client_cfg()?;
            let roster = agent_client(&cfg).call("who", json!({}))?;
            for (id, a) in roster["agents"].as_object().cloned().unwrap_or_default() {
                println!(
                    "{:<12} {:<24} {:<10} {}",
                    id,
                    a["name"].as_str().unwrap_or(""),
                    a["status"].as_str().unwrap_or(""),
                    a["harness"].as_str().unwrap_or("unknown")
                );
            }
        }
        Cmd::Context => {
            let cfg = client_cfg()?;
            let out = match agent_client(&cfg).call("context", json!({})) {
                Ok(v) => v,
                Err(_) => {
                    // No daemon: build the same view from the hub, and record that this
                    // agent loaded context so the claim gate opens.
                    let snap = get_json(&cfg, "/api/snapshot")?;
                    let nonce = warroom_core::ids::new_id("nonce");
                    let scope_digest = snap["state"]["roster"]["session"]["scope"]["digest"]
                        .as_str()
                        .unwrap_or("sha256:unset")
                        .to_string();
                    let recorded = post(
                        &cfg,
                        "context.loaded",
                        None,
                        json!({
                            "protocol_version": warroom_core::PROTOCOL_MAJOR.to_string(),
                            "template_digest": "sha256:unset",
                            "scope_digest": scope_digest,
                            "nonce": nonce
                        }),
                        None,
                    );
                    if recorded.is_err() {
                        eprintln!(
                            "warning: could not record context_loaded; claims may be refused"
                        );
                    }
                    json!({
                        "session": snap["state"]["roster"]["session"],
                        "peers": snap["state"]["roster"]["agents"],
                        "board": snap["state"]["board"],
                        "protocol_major": warroom_core::PROTOCOL_MAJOR,
                        "nonce": nonce
                    })
                }
            };
            println!("warroom context (protocol {})", out["protocol_major"]);
            println!("nonce   {}", out["nonce"].as_str().unwrap_or(""));
            let session = &out["session"];
            println!(
                "scope   {}",
                session["scope"]["statement"].as_str().unwrap_or("(none)")
            );
            let targets = session["scope"]["targets"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            if !targets.is_empty() {
                println!(
                    "targets {}",
                    targets
                        .iter()
                        .filter_map(|t| t.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                );
            }
            println!("peers");
            for (id, a) in out["peers"].as_object().cloned().unwrap_or_default() {
                println!(
                    "  {:<12} {:<10} {}",
                    id,
                    a["status"].as_str().unwrap_or(""),
                    a["harness"].as_str().unwrap_or("unknown")
                );
            }
            let tasks = out["board"]["tasks"]
                .as_object()
                .cloned()
                .unwrap_or_default();
            println!("board   {} task(s)", tasks.len());
            for (id, t) in tasks {
                println!(
                    "  {:<8} {:<10} {}",
                    id,
                    t["state"].as_str().unwrap_or(""),
                    t["title"].as_str().unwrap_or("")
                );
            }
            println!("Post progress as you work: warroom progress \"<current step>\"");
        }
        Cmd::Status {
            state,
            task,
            detail,
        } => {
            let cfg = client_cfg()?;
            let out = agent_client(&cfg).call(
                "status",
                json!({ "state": state, "task_id": task, "detail": detail }),
            )?;
            println!("status · seq {}", out["seq"]);
        }
        Cmd::Progress { text, task } => {
            let cfg = client_cfg()?;
            let out = agent_client(&cfg).call(
                "status",
                json!({ "state": "working", "task_id": task, "detail": text }),
            )?;
            println!("progress · seq {}", out["seq"]);
        }
        Cmd::Stop => {
            let raw = fs::read_to_string(SESSION_FILE).with_context(|| {
                format!("no host session at {SESSION_FILE}; run `warroom host` on this machine")
            })?;
            let session: SessionFile = serde_json::from_str(&raw)?;
            let cfg = ClientFile {
                hub_url: session.hub_url.clone(),
                token: session.host_token.clone(),
                agent: "host".into(),
                protocol_major: session.protocol_major,
            };
            let report_path = Path::new(".warroom/report.md");
            if let Ok(report) = build_report(&cfg, warroom_hub::report::Redaction::Default) {
                write_report_files(Path::new(".warroom"), &report)?;
            }
            let out = post(&cfg, "session.end", None, json!({}), None)?;
            println!("session ended · seq {}", out["seq"]);
            if report_path.exists() {
                println!("report  {}", report_path.display());
            }
        }
        Cmd::Operator { name } => {
            let raw = fs::read_to_string(SESSION_FILE).with_context(|| {
                format!("no host session at {SESSION_FILE}; run `warroom host` on this machine")
            })?;
            let session: SessionFile = serde_json::from_str(&raw)?;
            let cfg = ClientFile {
                hub_url: session.hub_url.clone(),
                token: session.host_token.clone(),
                agent: "host".into(),
                protocol_major: session.protocol_major,
            };
            let out = post_json(&cfg, "/api/operators", json!({"name": name}))?;
            println!(
                "operator {}",
                out["operator_id"].as_str().unwrap_or_default()
            );
            println!(
                "{}/?token={}",
                cfg.hub_url,
                out["token"].as_str().unwrap_or_default()
            );
        }
        Cmd::Setup {
            harness,
            root,
            force,
            yes,
        } => {
            let binary = std::env::current_exe()?
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| "warroom".into());
            let opts = warroom_adapters::SetupOpts {
                root,
                harness,
                force,
                binary,
            };
            let plan = warroom_adapters::plan(&opts)?;
            if plan.is_empty() {
                println!("already set up for {}", opts.harness);
                return Ok(());
            }
            print!("{}", plan.diff());
            if !yes && !confirm("Apply? [y/N] ")? {
                println!("nothing written");
                return Ok(());
            }
            let files = warroom_adapters::apply(&plan)?;
            for f in &files {
                let contents = fs::read_to_string(f)?;
                let digest = sha256_hex(contents.as_bytes());
                println!("wrote {} · sha256:{digest}", f.display());
            }
        }
        Cmd::Uninstall { harness, root, yes } => {
            if !yes && !confirm("Restore the original files? [y/N] ")? {
                println!("nothing restored");
                return Ok(());
            }
            let restored = warroom_adapters::uninstall(&harness, &root)?;
            if restored.is_empty() {
                println!("nothing to uninstall for {harness}");
            }
            for f in restored {
                println!("restored {}", f.display());
            }
        }
        Cmd::Conformance { args } => {
            let exe = std::env::current_exe()?
                .parent()
                .map(|p| {
                    p.join(format!(
                        "warroom-conformance{}",
                        std::env::consts::EXE_SUFFIX
                    ))
                })
                .context("cannot locate the conformance binary")?;
            let status = std::process::Command::new(&exe).args(&args).status()?;
            std::process::exit(status.code().unwrap_or(1));
        }
        Cmd::Report { out, revealed } => {
            let cfg = client_cfg()?;
            let redaction = if revealed {
                warroom_hub::report::Redaction::Revealed
            } else {
                warroom_hub::report::Redaction::Default
            };
            let report = build_report(&cfg, redaction)?;
            match out {
                Some(dir) => {
                    write_report_files(&dir, &report)?;
                    println!("{}/report.md", dir.display());
                    println!("{}/report.html", dir.display());
                    println!("{}/manifest.json", dir.display());
                }
                None => print!("{}", report.markdown),
            }
        }
        Cmd::Platform { cmd } => match cmd {
            PlatformCmd::Sync => {
                let cfg = host_cfg()?;
                let res = reqwest::blocking::Client::new()
                    .post(format!("{}/api/platform/sync", cfg.hub_url))
                    .bearer_auth(&cfg.token)
                    .header("x-warroom-client", client_header())
                    .send()
                    .map_err(http_error)?;
                let out = read_json(res)?;
                println!("synced {} challenge(s)", out["synced"]);
            }
            PlatformCmd::Propose {
                task,
                ext_id,
                evidence,
            } => {
                let cfg = client_cfg()?;
                let res = reqwest::blocking::Client::new()
                    .post(format!("{}/api/platform/propose", cfg.hub_url))
                    .bearer_auth(&cfg.token)
                    .header("x-warroom-client", client_header())
                    .json(&json!({"task_id": task, "ext_id": ext_id, "evidence_id": evidence}))
                    .send()
                    .map_err(http_error)?;
                let out = read_json(res)?;
                println!("proposed · {}", out["proposed"]);
            }
            PlatformCmd::Submit {
                task,
                ext_id,
                flag,
                confirm,
            } => {
                let cfg = host_cfg()?;
                let res = reqwest::blocking::Client::new()
                    .post(format!("{}/api/platform/submit", cfg.hub_url))
                    .bearer_auth(&cfg.token)
                    .header("x-warroom-client", client_header())
                    .json(&json!({"task_id": task, "ext_id": ext_id, "flag": flag, "confirm": confirm}))
                    .send()
                    .map_err(http_error)?;
                let out = read_json(res)?;
                println!("submit · {}", out["status"]);
            }
        },
        Cmd::Archive { dir, db } => {
            archive(&dir, &db)?;
        }
        Cmd::Restore { dir } => {
            restore(&dir)?;
        }
        Cmd::Replay { from, to } => {
            let cfg = client_cfg()?;
            let out = get_json(
                &cfg,
                &format!(
                    "/api/events/range?after={}&through={to}",
                    from.saturating_sub(1)
                ),
            )?;
            for ev in out["events"].as_array().cloned().unwrap_or_default() {
                println!(
                    "#{:<6} {:<24} {:<12} {}",
                    ev["seq"],
                    ev["type"].as_str().unwrap_or(""),
                    ev["actor"].as_str().unwrap_or(""),
                    ev["data"]["text"].as_str().unwrap_or("")
                );
            }
        }
        Cmd::Tasks => {
            let cfg = client_cfg()?;
            let board = agent_client(&cfg).call("tasks", json!({}))?;
            let tasks = board["tasks"].as_object().cloned().unwrap_or_default();
            if tasks.is_empty() {
                println!("No tasks yet. The host creates them with `warroom new <title>`.");
            }
            for (id, t) in tasks {
                let claims: Vec<String> = t["claims"]
                    .as_array()
                    .map(|cs| {
                        cs.iter()
                            .map(|c| {
                                format!(
                                    "{}·{}",
                                    c["agent_id"].as_str().unwrap_or("?"),
                                    c["approach"].as_str().unwrap_or("")
                                )
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                println!(
                    "{:<8} {:<10} {:<40} {}",
                    id,
                    t["state"].as_str().unwrap_or(""),
                    t["title"].as_str().unwrap_or(""),
                    claims.join(", ")
                );
            }
        }
        Cmd::New { title, id } => {
            let raw = fs::read_to_string(SESSION_FILE).with_context(|| {
                format!("no host session at {SESSION_FILE}; run `warroom host` on this machine")
            })?;
            let session: SessionFile = serde_json::from_str(&raw)?;
            let cfg = ClientFile {
                hub_url: session.hub_url,
                token: session.host_token,
                agent: "host".into(),
                protocol_major: session.protocol_major,
            };
            let mut body = json!({ "title": title, "done_when": "host verifies evidence" });
            if let Some(id) = id {
                body["task_id"] = json!(id);
            }
            let out = post(&cfg, "task.created", None, body, None)?;
            println!("created · seq {}", out["seq"]);
        }
        Cmd::Claim { task, approach } => {
            let cfg = client_cfg()?;
            let mut args = json!({ "task": task, "approach": approach });
            // CAS: claim against the board version we just saw. A failed fetch
            // falls back to the pre-CAS path (no task_version sent).
            if let Ok(board) = get_json(&cfg, "/api/board")
                && let Some(v) = board["tasks"][task.as_str()]["version"].as_i64()
            {
                args["task_version"] = json!(v);
            }
            let out = agent_client(&cfg).call("claim", args)?;
            println!("claimed · seq {}", out["seq"]);
        }
        Cmd::Solve {
            task,
            flag,
            writeup,
            evidence,
        } => {
            let cfg = client_cfg()?;
            let mut evidence_id = None;
            if let Some(flag) = &flag {
                evidence_id = Some(upload_evidence(
                    &cfg,
                    &task,
                    "flag",
                    "text/plain",
                    flag.as_bytes(),
                )?);
            }
            if let Some(writeup) = &writeup {
                evidence_id = Some(upload_evidence(
                    &cfg,
                    &task,
                    "writeup",
                    "text/markdown",
                    writeup.as_bytes(),
                )?);
            }
            if let Some(path) = &evidence {
                let bytes =
                    fs::read(path).with_context(|| format!("reading {}", path.display()))?;
                let (kind, mime) = evidence_kind(path, &bytes);
                evidence_id = Some(upload_evidence(&cfg, &task, kind, mime, &bytes)?);
            }
            let out = agent_client(&cfg).call(
                "solve",
                json!({ "task": task, "flag": flag, "evidence_id": evidence_id }),
            )?;
            println!("solved · seq {}", out["seq"]);
        }
        Cmd::Propose {
            task,
            answer_file,
            why,
            confidence,
            sources,
        } => {
            let cfg = client_cfg()?;
            let bytes = if answer_file.as_os_str() == "-" {
                use std::io::Read;
                let mut buf = Vec::new();
                std::io::stdin()
                    .read_to_end(&mut buf)
                    .context("reading --answer-file -")?;
                buf
            } else {
                fs::read(&answer_file)
                    .with_context(|| format!("reading --answer-file {}", answer_file.display()))?
            };
            let evidence_id = upload_evidence(&cfg, &task, "proposal", "text/plain", &bytes)?;
            let out = post(
                &cfg,
                "task.propose",
                None,
                json!({
                    "task_id": task, "evidence_id": evidence_id, "why": why,
                    "confidence": confidence, "sources": sources
                }),
                None,
            )?;
            println!("proposed · seq {}", out["seq"]);
        }
        Cmd::Review { task, verdict } => {
            let raw = fs::read_to_string(SESSION_FILE).with_context(|| {
                format!("no host session at {SESSION_FILE}; run this on the host machine")
            })?;
            let session: SessionFile = serde_json::from_str(&raw)?;
            let cfg = ClientFile {
                hub_url: session.hub_url,
                token: session.host_token,
                agent: "host".into(),
                protocol_major: session.protocol_major,
            };
            let out = post(
                &cfg,
                "task.review",
                None,
                json!({ "task_id": task, "verdict": verdict }),
                None,
            )?;
            println!("reviewed · seq {}", out["seq"]);
        }
        Cmd::Listen => {
            if subscribe_daemon(0).is_ok() {
                return Ok(());
            }
            let cfg = client_cfg()?;
            let res = reqwest::blocking::Client::new()
                .get(format!("{}/api/events", cfg.hub_url))
                .bearer_auth(&cfg.token)
                .header("x-warroom-client", client_header())
                .send()
                .map_err(http_error)?;
            for line in std::io::BufReader::new(res).lines() {
                let line = line?;
                if let Some(data) = line.strip_prefix("data: ") {
                    let ev: Value = serde_json::from_str(data).unwrap_or(json!({ "raw": data }));
                    println!(
                        "#{:<6} {:<22} {:<16} {}",
                        ev["seq"],
                        ev["type"].as_str().unwrap_or(""),
                        ev["actor"].as_str().unwrap_or(""),
                        ev["data"]["text"].as_str().unwrap_or("")
                    );
                }
            }
        }
        Cmd::Watch => {
            let cfg = client_cfg()?;
            let url = format!("{}/?token={}", cfg.hub_url, cfg.token);
            println!("{url}");
            open_url(&url);
        }
        Cmd::Daemon => {
            let cfg = client_cfg()?;
            warroom_daemon::run(warroom_daemon::Config {
                hub_url: cfg.hub_url,
                token: cfg.token,
                agent: cfg.agent,
                state_file: None,
            })?;
        }
        #[cfg(feature = "tui")]
        Cmd::Tui => {
            tui::run()?;
        }
        Cmd::Mcp => {
            let cfg = client_cfg()?;
            warroom_mcp::serve(cfg.hub_url, cfg.token, cfg.agent)?;
        }
        Cmd::Run { args } => {
            let RunArgs {
                sandbox,
                image,
                name,
                workspace,
                memory,
                cpus,
                pids,
                shm,
                tmp,
                network,
                subnet,
                user,
                keep,
                with_warroom_bin,
                task,
                cmd,
            } = *args;
            if sandbox != "docker" {
                eprintln!("unsupported sandbox backend: {sandbox} (only docker in this release)");
                std::process::exit(2);
            }
            let Some(image) = image else {
                eprintln!(
                    "--image is required for --sandbox docker (e.g. alpine:latest, debian:bookworm-slim, ubuntu:24.04)"
                );
                std::process::exit(2);
            };
            let name = name.unwrap_or_else(|| "agent".to_string());
            let workspace = workspace.unwrap_or_else(|| PathBuf::from("."));
            let user = match user {
                Some(u) => u,
                None => {
                    #[cfg(unix)]
                    {
                        let id_of = |flag: &str| -> Option<String> {
                            let out = std::process::Command::new("id").arg(flag).output().ok()?;
                            let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
                            (!text.is_empty() && out.status.success()).then_some(text)
                        };
                        match (id_of("-u"), id_of("-g")) {
                            (Some(uid), Some(gid)) => format!("{uid}:{gid}"),
                            _ => {
                                eprintln!("--user uid:gid required (could not probe id -u/-g)");
                                std::process::exit(2);
                            }
                        }
                    }
                    #[cfg(not(unix))]
                    {
                        eprintln!("--user uid:gid required on this platform");
                        std::process::exit(2);
                    }
                }
            };
            let cfg = client_cfg().ok();
            let daemon_socket = cfg
                .as_ref()
                .map(|c| PathBuf::from(warroom_daemon::endpoint(&c.hub_url)));
            let spec = sandbox::RunSpec {
                image,
                name,
                workspace: workspace.clone(),
                client_file: workspace.join(CLIENT_FILE),
                daemon_socket,
                warroom_bin: with_warroom_bin
                    .then(|| std::env::current_exe().unwrap_or_else(|_| PathBuf::from("warroom"))),
                user,
                memory,
                cpus,
                pids,
                shm,
                tmp,
                network,
                subnet,
                task,
                keep,
                cmd,
            };
            match sandbox::run(spec) {
                Ok(code) => std::process::exit(code),
                Err(e) => {
                    eprintln!("{e:#}");
                    std::process::exit(2);
                }
            }
        }
        Cmd::Doctor => {
            let cfg = client_cfg()?;
            let mut failures = 0;
            let exe = std::env::current_exe()?;
            let bytes = fs::read(&exe)?;
            println!("binary   {} · sha256:{}", exe.display(), sha256_hex(&bytes));
            println!("protocol {}", warroom_core::PROTOCOL_MAJOR);
            let compat: Value = reqwest::blocking::Client::new()
                .get(format!("{}/compatibility", cfg.hub_url))
                .header("x-warroom-client", client_header())
                .send()
                .and_then(|r| r.error_for_status())
                .and_then(|r| r.json())
                .unwrap_or_else(|e| {
                    failures += 1;
                    println!("hub      unreachable: {e}");
                    json!({})
                });
            if !compat.is_null() {
                let hub_major = compat["protocol_major"].as_u64().unwrap_or(0) as u8;
                println!(
                    "hub      {} · protocol {hub_major} · version {}",
                    cfg.hub_url, compat["version"]
                );
                if let Some(reason) = warroom_core::version::incompatible(hub_major) {
                    failures += 1;
                    println!("         {reason}");
                }
            }
            match get_json(&cfg, "/healthz") {
                Ok(health) => println!("health   {}", serde_json::to_string(&health)?),
                Err(e) => {
                    failures += 1;
                    println!("health   failed: {e}");
                }
            }
            match warroom_hub::tailnet::discover() {
                Ok(ips) => {
                    let v4: Vec<_> = ips.iter().filter(|i| i.is_ipv4()).collect();
                    let v6: Vec<_> = ips.iter().filter(|i| i.is_ipv6()).collect();
                    println!("tailnet  v4 {v4:?} · v6 {v6:?}");
                }
                Err(e) => println!("tailnet  {e} (fine for local dev)"),
            }
            match fs::metadata(CLIENT_FILE) {
                Ok(m) => println!("client   {} · {} bytes", CLIENT_FILE, m.len()),
                Err(_) => {
                    failures += 1;
                    println!("client   missing {CLIENT_FILE}");
                }
            }
            let docker_version = std::process::Command::new("docker")
                .args(["version", "--format", "{{.Server.Version}}"])
                .output();
            match &docker_version {
                Ok(out) if out.status.success() => {
                    println!("docker   {}", String::from_utf8_lossy(&out.stdout).trim());
                }
                _ => {
                    // Docker is optional sandbox tooling, not hub health.
                    println!("docker: not reachable (sandbox unavailable)");
                }
            }
            if let Ok(image) = std::env::var("WARROOM_SANDBOX_IMAGE") {
                let present = std::process::Command::new("docker")
                    .args(["image", "inspect", &image])
                    .output()
                    .is_ok_and(|o| o.status.success());
                if present {
                    println!("sandbox image {image}: present");
                } else {
                    failures += 1;
                    println!("sandbox image {image}: missing");
                }
            }
            let network_present = std::process::Command::new("docker")
                .args(["network", "inspect", "warroom-sbx"])
                .output()
                .is_ok_and(|o| o.status.success());
            if !network_present {
                println!(
                    "sandbox network warroom-sbx: will be created on first run (not a failure)"
                );
            }
            if failures == 0 {
                println!("ok");
            } else {
                eprintln!("{failures} check(s) failed");
                std::process::exit(1);
            }
        }
    }
    Ok(())
}
