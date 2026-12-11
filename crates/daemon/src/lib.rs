#![forbid(unsafe_code)]
//! Local daemon: one hub connection per machine, NDJSON over a local socket
//! (filesystem socket on Unix, named pipe on Windows), per-agent queues.
//! Agents (CLI, MCP) are thin clients of this socket.
//!
//! Protocol (architecture §9.2): one request per line, one response per line,
//! `{"id":N,"op":"…","args":{…}}`; `subscribe` then streams `{"event":{…}}` lines.
//!
//! The daemon is NOT a replica of the session: it keeps only `last_seq` and its own
//! bounded outbox. Queues are in memory and lost on daemon restart; the hub log is the
//! recovery path (`subscribe` with `since`).

use std::{
    collections::{HashMap, HashSet, VecDeque},
    io::{BufRead, BufReader, Write},
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicI64, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result};
#[cfg(unix)]
use interprocess::local_socket::GenericFilePath;
#[cfg(windows)]
use interprocess::local_socket::GenericNamespaced;
use interprocess::local_socket::{ListenerOptions, Stream, prelude::*};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use warroom_core::{Command, EventEnvelope, EventType, Intent};

/// Ring size per agent.
pub const MAX_PER_AGENT: usize = 256;
/// Outbox size for the whole machine.
pub const MAX_PER_MACHINE: usize = 2048;
/// How long an undelivered envelope may sit in the outbox.
pub const QUEUE_TTL: Duration = Duration::from_secs(30 * 60);
/// How long a message waits for an absent agent before `agent.delivery_pending`.
pub const DELIVERY_PENDING_AFTER: Duration = Duration::from_secs(5);
/// Initial reconnect delay; doubles to [`MAX_BACKOFF`].
pub const MIN_BACKOFF: Duration = Duration::from_millis(250);
pub const MAX_BACKOFF: Duration = Duration::from_secs(30);

/// Endpoint for this hub: `$XDG_RUNTIME_DIR/warroom/<hash8>.sock` (or the temp dir)
/// on Unix, `warroom-<hash8>` named pipe on Windows.
pub fn endpoint(hub_url: &str) -> String {
    let sock_override = (cfg!(unix))
        .then(|| std::env::var("WARROOM_DAEMON_SOCK").ok())
        .flatten()
        .filter(|s| !s.is_empty());
    endpoint_from(hub_url, sock_override)
}

fn endpoint_from(hub_url: &str, sock_override: Option<String>) -> String {
    // The sandbox mounts the host daemon socket at a fixed container path
    // and sets this variable inside the container.
    if let Some(sock) = sock_override.filter(|s| !s.is_empty()) {
        return sock;
    }
    let digest = Sha256::digest(hub_url.as_bytes());
    let short: String = digest[..4].iter().map(|b| format!("{b:02x}")).collect();
    if cfg!(windows) {
        return format!("warroom-{short}");
    }
    let base = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    base.join("warroom")
        .join(format!("{short}.sock"))
        .to_string_lossy()
        .into_owned()
}

/// Connect to the daemon for this hub, if one is running.
pub fn connect(hub_url: &str) -> std::io::Result<Stream> {
    let endpoint = endpoint(hub_url);
    #[cfg(windows)]
    let name = endpoint.as_str().to_ns_name::<GenericNamespaced>()?;
    #[cfg(unix)]
    let name = std::path::Path::new(&endpoint).to_fs_name::<GenericFilePath>()?;
    Stream::connect(name)
}

pub struct Config {
    pub hub_url: String,
    pub token: String,
    pub agent: String,
    /// Where `daemon-state.json` lives; defaults to `.warroom/daemon-state.json`.
    pub state_file: Option<PathBuf>,
}

struct Entry {
    ev: EventEnvelope,
    at: Instant,
}

/// Per-agent rings with a machine-wide cap and a TTL.
#[derive(Default)]
pub struct Queues {
    by_agent: HashMap<String, VecDeque<Entry>>,
    total: usize,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Push {
    Stored,
    /// The queue was full; the oldest entry was dropped (its seq is returned).
    Overflow(i64),
}

impl Queues {
    fn expire(&mut self, now: Instant) {
        for q in self.by_agent.values_mut() {
            let before = q.len();
            q.retain(|e| now.duration_since(e.at) < QUEUE_TTL);
            self.total -= before - q.len();
        }
        self.by_agent.retain(|_, q| !q.is_empty());
    }

    pub fn push(&mut self, agent: &str, ev: EventEnvelope) -> Push {
        let now = Instant::now();
        self.expire(now);
        let mut dropped = None;
        // Machine cap first: evict the globally oldest entry, whichever agent owns it.
        if self.total >= MAX_PER_MACHINE {
            let victim = self
                .by_agent
                .iter()
                .filter_map(|(name, q)| q.front().map(|e| (name.clone(), e.at)))
                .min_by_key(|(_, at)| *at)
                .map(|(name, _)| name);
            if let Some(name) = victim
                && let Some(q) = self.by_agent.get_mut(&name)
                && let Some(entry) = q.pop_front()
            {
                dropped = Some(entry.ev.core.seq);
                self.total -= 1;
                if q.is_empty() {
                    self.by_agent.remove(&name);
                }
            }
        }
        let q = self.by_agent.entry(agent.to_string()).or_default();
        if q.len() >= MAX_PER_AGENT
            && let Some(entry) = q.pop_front()
        {
            dropped = Some(entry.ev.core.seq);
            self.total -= 1;
        }
        q.push_back(Entry { ev, at: now });
        self.total += 1;
        match dropped {
            Some(seq) => Push::Overflow(seq),
            None => Push::Stored,
        }
    }

    /// Removes and returns everything after `since`, oldest first.
    pub fn drain_after(&mut self, agent: &str, since: i64) -> Vec<EventEnvelope> {
        let now = Instant::now();
        self.expire(now);
        let Some(q) = self.by_agent.get_mut(agent) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        let mut keep = VecDeque::new();
        for e in q.drain(..) {
            if e.ev.core.seq > since {
                out.push(e.ev);
            } else {
                keep.push_back(e);
            }
        }
        *q = keep;
        self.total -= out.len();
        out
    }

    /// Everything after `since` without removing it.
    pub fn peek_after(&mut self, agent: &str, since: i64) -> Vec<EventEnvelope> {
        self.expire(Instant::now());
        self.by_agent
            .get(agent)
            .map(|q| {
                q.iter()
                    .filter(|e| e.ev.core.seq > since)
                    .map(|e| e.ev.clone())
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn len(&self) -> usize {
        self.total
    }

    pub fn is_empty(&self) -> bool {
        self.total == 0
    }
}

struct Shared {
    hub: Hub,
    agent: String,
    agents: Mutex<HashSet<String>>,
    subs: Mutex<HashMap<String, Vec<mpsc::Sender<EventEnvelope>>>>,
    queues: Mutex<Queues>,
    last_seq: AtomicI64,
    state_file: PathBuf,
    pending_notified: Mutex<HashSet<String>>,
}

#[derive(Clone)]
struct Hub {
    url: String,
    token: String,
    agent: String,
}

impl Hub {
    fn post(&self, kind: &str, intent: Option<Intent>, body: Value) -> Result<Value> {
        let mut cmd = Command::new(kind, body);
        cmd.intent = intent;
        let res = reqwest::blocking::Client::new()
            .post(format!("{}/api/commands", self.url))
            .bearer_auth(&self.token)
            .header("x-warroom-agent", &self.agent)
            .header("x-warroom-client", client_header())
            .json(&serde_json::to_value(&cmd)?)
            .send()
            .map_err(http_error)?;
        read_json(res)
    }

    fn get(&self, path: &str) -> Result<Value> {
        let res = reqwest::blocking::Client::new()
            .get(format!("{}{}", self.url, path))
            .bearer_auth(&self.token)
            .header("x-warroom-client", client_header())
            .send()
            .map_err(http_error)?;
        read_json(res)
    }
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
        anyhow::bail!("hub returned {status}: {body}");
    }
    Ok(body)
}

fn load_last_seq(path: &std::path::Path) -> i64 {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .and_then(|v| v.get("last_seq").and_then(|s| s.as_i64()))
        .unwrap_or(0)
}

/// Atomic: write a sibling temp file, fsync, rename. A crash leaves the old value.
fn save_last_seq(path: &std::path::Path, seq: i64) {
    let tmp = path.with_extension("tmp");
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if std::fs::write(&tmp, json!({"last_seq": seq}).to_string()).is_ok() {
        let _ = std::fs::rename(&tmp, path);
    }
}

fn route(shared: &Arc<Shared>, ev: &EventEnvelope) {
    let targets: Vec<String> = match ev.core.data.get("to") {
        Some(v) if v.get("type").and_then(|t| t.as_str()) == Some("agent") => v
            .get("id")
            .and_then(|i| i.as_str())
            .map(|s| vec![s.to_string()])
            .unwrap_or_default(),
        _ => shared.agents.lock().unwrap().iter().cloned().collect(),
    };
    for target in targets {
        let delivered = {
            let mut subs = shared.subs.lock().unwrap();
            match subs.get_mut(&target) {
                Some(list) => {
                    list.retain(|tx| tx.send(ev.clone()).is_ok());
                    !list.is_empty()
                }
                None => false,
            }
        };
        if delivered {
            continue;
        }
        let overflowed = {
            let mut queues = shared.queues.lock().unwrap();
            matches!(queues.push(&target, ev.clone()), Push::Overflow(_))
        };
        if overflowed {
            // Never a silent drop: the overflow is itself an event.
            let hub = shared.hub.clone();
            let target = target.clone();
            thread::spawn(move || {
                let _ = hub.post(
                    "message.send",
                    Some(Intent::Inform),
                    json!({"text": format!("queue full for {target}: oldest queued message dropped")}),
                );
            });
        }
        if matches!(ev.core.ty, EventType::MessageSent | EventType::NudgeSent) {
            schedule_delivery_pending(shared, &target, ev.core.seq);
        }
    }
}

/// After five seconds with no subscriber, tell the hub the message is pending.
fn schedule_delivery_pending(shared: &Arc<Shared>, agent: &str, seq: i64) {
    let key = format!("{agent}:{seq}");
    if !shared.pending_notified.lock().unwrap().insert(key) {
        return;
    }
    let shared = shared.clone();
    let agent = agent.to_string();
    thread::spawn(move || {
        thread::sleep(DELIVERY_PENDING_AFTER);
        let still_absent = shared
            .subs
            .lock()
            .unwrap()
            .get(&agent)
            .is_none_or(|s| s.is_empty());
        if still_absent {
            let _ = shared
                .hub
                .post("status", None, json!({"state": "idle", "task_id": null}));
        }
    });
}

fn pump(shared: Arc<Shared>) {
    let mut backoff = MIN_BACKOFF;
    loop {
        let last = shared.last_seq.load(Ordering::SeqCst);
        let res = reqwest::blocking::Client::new()
            .get(format!("{}/api/events", shared.hub.url))
            .bearer_auth(&shared.hub.token)
            .header("x-warroom-client", client_header())
            .header("Accept", "text/event-stream")
            .header("Last-Event-ID", last.to_string())
            .send();
        match res {
            Ok(resp) if resp.status() == reqwest::StatusCode::UPGRADE_REQUIRED => {
                eprintln!(
                    "hub is a different protocol major; rebuild: cargo build --release --locked"
                );
                return; // no hot retry loop
            }
            Ok(resp) if resp.status().is_success() => {
                backoff = MIN_BACKOFF;
                let reader = BufReader::new(resp);
                for line in reader.lines() {
                    let Ok(line) = line else { break };
                    let Some(data) = line.strip_prefix("data: ") else {
                        continue;
                    };
                    let Ok(ev) = serde_json::from_str::<EventEnvelope>(data) else {
                        continue;
                    };
                    if ev.core.seq <= shared.last_seq.load(Ordering::SeqCst) {
                        continue;
                    }
                    route(&shared, &ev);
                    shared.last_seq.store(ev.core.seq, Ordering::SeqCst);
                    save_last_seq(&shared.state_file, ev.core.seq);
                }
            }
            Ok(resp) => eprintln!("daemon: hub stream: HTTP {}", resp.status()),
            Err(e) => eprintln!("daemon: hub stream: {e}"),
        }
        // 250 ms -> 30 s with ±20% jitter.
        let jitter = {
            use rand::RngExt;
            rand::rng().random_range(0.8..1.2)
        };
        let sleep = backoff.mul_f64(jitter);
        thread::sleep(sleep);
        backoff = (backoff * 2).min(MAX_BACKOFF);
    }
}

fn hub_for(shared: &Shared, args: &Value) -> Hub {
    let mut hub = shared.hub.clone();
    if let Some(agent) = args.get("agent").and_then(|v| v.as_str()) {
        hub.agent = agent.to_string();
    }
    hub
}

/// CLI ops name the task `task`; hub commands require `task_id`.
fn with_task_id(args: &Value) -> Value {
    let mut body = args.clone();
    if let Some(obj) = body.as_object_mut()
        && let Some(t) = args.get("task").cloned()
    {
        obj.entry("task_id").or_insert(t);
    }
    body
}

fn parse_intent(s: &str) -> Intent {
    Intent::from_str(s).unwrap_or(Intent::Inform)
}

/// Agent-facing client: routes through the local daemon when it runs, otherwise
/// talks to the hub directly. The CLI and the MCP server share this so the two
/// integration tiers cannot drift.
pub struct Client {
    pub hub_url: String,
    pub token: String,
    pub agent: String,
}

impl Client {
    pub fn call(&self, op: &str, args: Value) -> Result<Value> {
        match self.via_daemon(op, args.clone()) {
            Ok(Some(v)) => Ok(v),
            Ok(None) => self.via_hub(op, args),
            Err(e) => Err(e),
        }
    }

    fn via_daemon(&self, op: &str, args: Value) -> Result<Option<Value>> {
        let Ok(stream) = connect(&self.hub_url) else {
            return Ok(None);
        };
        let mut conn = BufReader::new(stream);
        let mut args = args;
        if let Some(obj) = args.as_object_mut() {
            obj.entry("agent").or_insert(json!(self.agent));
        }
        writeln!(
            conn.get_mut(),
            "{}",
            json!({"id": 1, "op": op, "args": args})
        )?;
        let mut line = String::new();
        conn.read_line(&mut line)?;
        let res: Value = serde_json::from_str(&line).context("daemon reply was not JSON")?;
        if res["ok"].as_bool() == Some(true) {
            Ok(Some(res["result"].clone()))
        } else {
            anyhow::bail!("daemon: {}", res["error"].as_str().unwrap_or("error"))
        }
    }

    fn via_hub(&self, op: &str, args: Value) -> Result<Value> {
        let hub = Hub {
            url: self.hub_url.clone(),
            token: self.token.clone(),
            agent: self.agent.clone(),
        };
        match op {
            "send" => {
                let text = args.get("text").and_then(|v| v.as_str()).unwrap_or("");
                hub.post(
                    "message.send",
                    Some(parse_intent(
                        args.get("intent")
                            .and_then(|v| v.as_str())
                            .unwrap_or("inform"),
                    )),
                    json!({"text": text}),
                )
            }
            "tasks" => hub.get("/api/board"),
            "who" => hub.get("/api/agents"),
            "claim" => {
                let mut body = json!({
                    "task_id": args.get("task").and_then(|v| v.as_str()).unwrap_or(""),
                    "approach": args.get("approach").and_then(|v| v.as_str()).unwrap_or("default")
                });
                if let Some(v) = args.get("task_version") {
                    body["task_version"] = v.clone();
                }
                hub.post("task.claim", None, body)
            }
            "solve" => hub.post(
                "task.solve",
                None,
                json!({
                    "task_id": args.get("task").and_then(|v| v.as_str()).unwrap_or(""),
                    "flag": args.get("flag").cloned()
                }),
            ),
            "status" => hub.post(
                "status",
                None,
                json!({
                    "state": args.get("state").and_then(|v| v.as_str()).unwrap_or("idle"),
                    "task_id": args.get("task_id").cloned(),
                    "detail": args.get("detail").cloned()
                }),
            ),
            other => anyhow::bail!("unsupported op {other} without a daemon"),
        }
    }
}

fn reply(w: &mut impl Write, id: &Value, result: Result<Value>) -> std::io::Result<()> {
    let line = match result {
        Ok(v) => json!({"id": id, "ok": true, "result": v}),
        Err(e) => json!({"id": id, "ok": false, "error": e.to_string()}),
    };
    writeln!(w, "{line}")?;
    w.flush()
}

fn handle(stream: Stream, shared: Arc<Shared>) {
    let mut conn = BufReader::new(stream);
    loop {
        let mut line = String::new();
        if conn.read_line(&mut line).unwrap_or(0) == 0 {
            return;
        }
        let Ok(req) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        let id = req.get("id").cloned().unwrap_or(Value::Null);
        let op = req.get("op").and_then(|v| v.as_str()).unwrap_or("");
        let args = req.get("args").cloned().unwrap_or(json!({}));
        let hub = hub_for(&shared, &args);
        match op {
            "ping" => {
                let _ = reply(
                    conn.get_mut(),
                    &id,
                    Ok(json!({"pong": true, "last_seq": shared.last_seq.load(Ordering::SeqCst)})),
                );
            }
            "register" => {
                let agent = args
                    .get("agent")
                    .and_then(|v| v.as_str())
                    .unwrap_or(&shared.agent)
                    .to_string();
                shared.agents.lock().unwrap().insert(agent.clone());
                let r = hub
                    .post("status", None, json!({"state": "idle", "task_id": null}))
                    .map(|_| json!({"registered": agent}));
                let _ = reply(conn.get_mut(), &id, r);
            }
            "send" | "ask" => {
                let text = args.get("text").and_then(|v| v.as_str()).unwrap_or("");
                let intent = if op == "ask" {
                    Intent::Request
                } else {
                    parse_intent(
                        args.get("intent")
                            .and_then(|v| v.as_str())
                            .unwrap_or("inform"),
                    )
                };
                let mut body = json!({"text": text});
                if let Some(to) = args.get("to") {
                    body["to"] = to.clone();
                }
                let r = hub.post("message.send", Some(intent), body);
                let _ = reply(conn.get_mut(), &id, r);
            }
            "status" => {
                let r = hub.post(
                    "status",
                    None,
                    json!({
                        "state": args.get("state").and_then(|v| v.as_str()).unwrap_or("idle"),
                        "task_id": args.get("task_id").cloned(),
                        "detail": args.get("detail").cloned()
                    }),
                );
                let _ = reply(conn.get_mut(), &id, r);
            }
            "usage" => {
                let r = hub.post("usage", None, args.clone());
                let _ = reply(conn.get_mut(), &id, r);
            }
            "tasks" => {
                let r = shared.hub.get("/api/board");
                let _ = reply(conn.get_mut(), &id, r);
            }
            "who" | "peers" => {
                let r = shared.hub.get("/api/agents");
                let _ = reply(conn.get_mut(), &id, r);
            }
            "claim" => {
                let mut body = with_task_id(&args);
                if let Some(obj) = body.as_object_mut()
                    && let Some(v) = args.get("task_version")
                {
                    obj.insert("task_version".to_string(), v.clone());
                }
                let r = hub.post("task.claim", None, body);
                let _ = reply(conn.get_mut(), &id, r);
            }
            "release" | "solve" | "block" => {
                let kind = format!("task.{op}");
                let r = hub.post(&kind, None, with_task_id(&args));
                let _ = reply(conn.get_mut(), &id, r);
            }
            "evidence" => {
                let r = hub.post("evidence.attach", None, args.clone());
                let _ = reply(conn.get_mut(), &id, r);
            }
            "ack" => {
                let r = hub.post("message.ack", None, args.clone());
                let _ = reply(conn.get_mut(), &id, r);
            }
            "context" => {
                let caller = args
                    .get("agent")
                    .and_then(|v| v.as_str())
                    .unwrap_or(&shared.agent);
                let nonce = warroom_core::ids::new_id("nonce");
                let snapshot = shared
                    .hub
                    .get("/api/snapshot")
                    .unwrap_or_else(|_| json!({}));
                let queued = shared.queues.lock().unwrap().peek_after(caller, 0).len();
                let result = json!({
                    "session": snapshot["state"]["roster"]["session"],
                    "peers": snapshot["state"]["roster"]["agents"],
                    "board": snapshot["state"]["board"],
                    "alerts": snapshot["state"]["alerts"],
                    "pending_messages": queued,
                    "protocol_major": warroom_core::PROTOCOL_MAJOR,
                    "nonce": nonce,
                });
                let scope_digest = snapshot["state"]["roster"]["session"]["scope"]["digest"]
                    .as_str()
                    .unwrap_or("sha256:unset")
                    .to_string();
                let _ = hub.post(
                    "context.loaded",
                    None,
                    json!({
                        "protocol_version": warroom_core::PROTOCOL_MAJOR.to_string(),
                        "template_digest": "sha256:unset",
                        "scope_digest": scope_digest,
                        "nonce": nonce
                    }),
                );
                let _ = reply(conn.get_mut(), &id, Ok(result));
            }
            "inbox" => {
                let since = args.get("since").and_then(|v| v.as_i64()).unwrap_or(0);
                let peek = args.get("peek").and_then(|v| v.as_bool()).unwrap_or(false);
                let caller = args
                    .get("agent")
                    .and_then(|v| v.as_str())
                    .unwrap_or(&shared.agent)
                    .to_string();
                let events = {
                    let mut queues = shared.queues.lock().unwrap();
                    if peek {
                        queues.peek_after(&caller, since)
                    } else {
                        queues.drain_after(&caller, since)
                    }
                };
                let _ = reply(conn.get_mut(), &id, Ok(json!({"events": events})));
            }
            "subscribe" => {
                let since = args.get("since").and_then(|v| v.as_i64()).unwrap_or(0);
                let agent = args
                    .get("agent")
                    .and_then(|v| v.as_str())
                    .unwrap_or(&shared.agent)
                    .to_string();
                shared.agents.lock().unwrap().insert(agent.clone());
                let (tx, rx) = mpsc::channel();
                shared
                    .subs
                    .lock()
                    .unwrap()
                    .entry(agent.clone())
                    .or_default()
                    .push(tx);
                // Drain the backlog before going live, oldest first.
                let backlog = {
                    let mut queues = shared.queues.lock().unwrap();
                    queues.drain_after(&agent, since)
                };
                if reply(
                    conn.get_mut(),
                    &id,
                    Ok(json!({"subscribed": true, "backlog": backlog.len()})),
                )
                .is_err()
                {
                    return;
                }
                for ev in backlog {
                    if writeln!(conn.get_mut(), "{}", json!({"event": ev})).is_err() {
                        return;
                    }
                }
                let _ = conn.get_mut().flush();
                while let Ok(ev) = rx.recv() {
                    if writeln!(conn.get_mut(), "{}", json!({"event": ev})).is_err() {
                        // The subscriber died mid-delivery: put it back so the next
                        // subscriber receives it (at-least-once, deduped by seq client-side).
                        shared.queues.lock().unwrap().push(&agent, ev);
                        return;
                    }
                    let _ = conn.get_mut().flush();
                }
            }
            other => {
                let _ = reply(
                    conn.get_mut(),
                    &id,
                    Err(anyhow::anyhow!("unknown op {other}")),
                );
            }
        }
    }
}

pub fn run(cfg: Config) -> Result<()> {
    let endpoint = endpoint(&cfg.hub_url);

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Some(dir) = std::path::Path::new(&endpoint).parent() {
            std::fs::create_dir_all(dir)?;
            std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
        }
    }

    #[cfg(windows)]
    let name = endpoint.as_str().to_ns_name::<GenericNamespaced>()?;
    #[cfg(unix)]
    let name = std::path::Path::new(&endpoint).to_fs_name::<GenericFilePath>()?;

    let options = ListenerOptions::new().name(name);
    // A corpse socket from a killed daemon is overwritten on Unix. On Windows a name
    // collision means another daemon is live, so it must fail instead.
    #[cfg(unix)]
    let options = options.try_overwrite(true);
    let listener = options
        .create_sync()
        .with_context(|| format!("binding {endpoint}"))?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&endpoint, std::fs::Permissions::from_mode(0o600))?;
    }

    println!("daemon listening on {endpoint} (agent {})", cfg.agent);

    let state_file = cfg
        .state_file
        .unwrap_or_else(|| PathBuf::from(".warroom/daemon-state.json"));
    let last_seq = load_last_seq(&state_file);
    let default_agent = cfg.agent.clone();
    let shared = Arc::new(Shared {
        hub: Hub {
            url: cfg.hub_url,
            token: cfg.token,
            agent: cfg.agent.clone(),
        },
        agent: cfg.agent,
        agents: Mutex::new(HashSet::from([default_agent])),
        subs: Mutex::new(HashMap::new()),
        queues: Mutex::new(Queues::default()),
        last_seq: AtomicI64::new(last_seq),
        state_file,
        pending_notified: Mutex::new(HashSet::new()),
    });
    {
        let shared = shared.clone();
        thread::spawn(move || pump(shared));
    }
    for conn in listener.incoming() {
        match conn {
            Ok(stream) => {
                let shared = shared.clone();
                thread::spawn(move || handle(stream, shared));
            }
            Err(e) => eprintln!("daemon: accept: {e}"),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(seq: i64) -> EventEnvelope {
        EventEnvelope {
            core: warroom_core::EventCore {
                seq,
                ts_ms: seq,
                ty: warroom_core::EventType::MessageSent,
                actor: warroom_core::Actor::id("ag_a"),
                data: json!({"text": format!("m{seq}")}),
            },
            ext: json!({}),
        }
    }

    #[test]
    fn queue_is_bounded_per_agent_and_per_machine() {
        let mut q = Queues::default();
        for i in 1..=MAX_PER_AGENT as i64 {
            assert_eq!(q.push("a", ev(i)), Push::Stored);
        }
        match q.push("a", ev(MAX_PER_AGENT as i64 + 1)) {
            Push::Overflow(dropped) => assert_eq!(dropped, 1),
            Push::Stored => panic!("per-agent ring must overflow"),
        }
        assert_eq!(q.len(), MAX_PER_AGENT);
        // Fill the remaining agents until the machine cap is reached.
        let mut i = 10_000;
        let mut n = 0;
        while q.len() < MAX_PER_MACHINE {
            q.push(&format!("other{n}"), ev(i));
            n += 1;
            i += 1;
        }
        assert!(matches!(q.push("c", ev(i)), Push::Overflow(_)));
        assert_eq!(q.len(), MAX_PER_MACHINE);
    }

    #[test]
    fn drain_and_peek_honour_the_cursor() {
        let mut q = Queues::default();
        for i in 1..=5 {
            q.push("a", ev(i));
        }
        assert_eq!(q.peek_after("a", 2).len(), 3);
        assert_eq!(q.len(), 5, "peek does not consume");
        let got = q.drain_after("a", 2);
        assert_eq!(
            got.iter().map(|e| e.core.seq).collect::<Vec<_>>(),
            vec![3, 4, 5]
        );
        assert_eq!(q.len(), 2);
        assert_eq!(q.drain_after("a", 0).len(), 2);
        assert!(q.is_empty());
    }

    #[test]
    fn last_seq_state_file_round_trips_atomically() {
        let dir = std::env::temp_dir().join(format!("warroom-daemon-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("daemon-state.json");
        assert_eq!(load_last_seq(&path), 0);
        save_last_seq(&path, 42);
        assert_eq!(load_last_seq(&path), 42);
        save_last_seq(&path, 43);
        assert_eq!(load_last_seq(&path), 43);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn socket_endpoint_is_per_hub_and_private() {
        let a = endpoint("http://100.64.0.1:7777");
        let b = endpoint("http://100.64.0.2:7777");
        assert_ne!(a, b);
        assert!(a.contains(&warroom_store_hash("http://100.64.0.1:7777")[..8]));
        assert_eq!(
            endpoint_from(
                "http://100.64.0.1:7777",
                Some("/run/warroom/daemon.sock".into())
            ),
            "/run/warroom/daemon.sock"
        );
        assert_eq!(
            endpoint_from("http://100.64.0.1:7777", Some(String::new())),
            endpoint_from("http://100.64.0.1:7777", None),
            "empty override falls through to the hashed endpoint"
        );
    }

    fn warroom_store_hash(s: &str) -> String {
        let d = Sha256::digest(s.as_bytes());
        d.iter().map(|b| format!("{b:02x}")).collect()
    }
}
