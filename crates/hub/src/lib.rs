#![forbid(unsafe_code)]
//! Hub: authenticated REST + SSE over the append-only log, and the embedded dashboard.
//!
//! Trust boundary (architecture §10): the hub binds a tailnet address only, every
//! request is authenticated by a hashed token, and `whois` supplies identity for the
//! `(login, node)` binding, never for granting access.

pub mod alerts;
pub mod api;
pub mod auth;
pub mod discord;
pub mod platform;
pub mod report;
pub mod sse;
pub mod tailnet;

use std::{
    collections::HashMap,
    net::SocketAddr,
    path::PathBuf,
    sync::{
        Arc, Mutex, RwLock,
        atomic::{AtomicI64, AtomicU64},
    },
    time::Instant,
};

use anyhow::{Context, Result, bail};
use axum::{
    Router,
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Json, Response},
    routing::{any, delete, get, post},
};
use tokio::sync::broadcast;
use tokio_util::sync::CancellationToken;
use warroom_core::{
    Code, ErrorBody, EventEnvelope, EventType, PROTOCOL_MAJOR, Projections, ids::now_ms,
};
use warroom_store::Store;

use crate::auth::{Auth, Role};

pub struct Config {
    pub binds: Vec<SocketAddr>,
    pub db: PathBuf,
    pub host_token: String,
    pub invite_token: String,
    pub invite_uses: u32,
    pub session_id: String,
    pub scope: serde_json::Value,
    pub policy: serde_json::Value,
    pub strict_identity: bool,
    pub allow_loopback: bool,
    pub session_ms: i64,
    /// Optional CTFd/import/manual/custom integration (F3).
    pub platform: Option<platform::PlatformConfig>,
    /// Resume the session already in the log instead of minting a new one.
    pub resume: bool,
    /// Fixed evidence key (derived from the host token on resume); None = random.
    pub evidence_key: Option<[u8; 32]>,
}

impl Config {
    pub fn new(
        binds: Vec<SocketAddr>,
        db: PathBuf,
        session_id: String,
        scope: serde_json::Value,
    ) -> Self {
        let host_token = auth::random_token();
        let invite_token = auth::random_token();
        Self {
            binds,
            db,
            host_token,
            invite_token,
            invite_uses: 8,
            session_id,
            scope,
            policy: serde_json::json!({"auto_submit": false, "allow_roaming": false}),
            strict_identity: true,
            allow_loopback: false,
            session_ms: 12 * 60 * 60 * 1000,
            platform: None,
            resume: false,
            evidence_key: None,
        }
    }
}

/// One token bucket: sustained `rate` per second with `burst` capacity.
pub struct Bucket {
    tokens: f64,
    last: Instant,
    rate: f64,
    burst: f64,
}

impl Bucket {
    fn new(rate: f64, burst: f64) -> Self {
        Self {
            tokens: burst,
            last: Instant::now(),
            rate,
            burst,
        }
    }
    /// Takes one token as of `now`; the clock is a parameter so the burst and
    /// refill arithmetic is testable without sleeping.
    fn take(&mut self, now: Instant) -> bool {
        self.tokens =
            (self.tokens + now.duration_since(self.last).as_secs_f64() * self.rate).min(self.burst);
        self.last = now;
        if self.tokens >= 1.0 {
            self.tokens -= 1.0;
            true
        } else {
            false
        }
    }
}

#[cfg(test)]
mod bucket_tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn bucket_serves_the_burst_then_refills_at_the_rate_and_caps() {
        let base = Instant::now();
        let mut b = Bucket::new(20.0, 40.0);
        b.last = base;
        for i in 0..40 {
            assert!(b.take(base), "burst take {i}");
        }
        assert!(!b.take(base), "empty right after the burst");
        assert!(
            !b.take(base + Duration::from_millis(49)),
            "less than one token"
        );
        assert!(
            b.take(base + Duration::from_millis(50)),
            "one token at 20/s"
        );
        assert!(!b.take(base + Duration::from_millis(50)));
        for i in 0..40 {
            assert!(b.take(base + Duration::from_secs(100)), "refill {i}");
        }
        assert!(
            !b.take(base + Duration::from_secs(100)),
            "capped at the burst"
        );
    }
}

#[derive(Default)]
pub struct Metrics {
    pub events_total: AtomicU64,
    pub sse_subscribers: AtomicI64,
    /// Append latency histogram in microseconds, fixed buckets.
    pub append_us: Mutex<Vec<u64>>,
    pub joins: AtomicU64,
    pub rate_limited: AtomicU64,
}

pub const APPEND_BUCKETS_US: &[u64] = &[100, 250, 500, 1_000, 2_500, 5_000, 10_000, 50_000];

pub struct Hub {
    pub store: Mutex<Store>,
    pub tx: broadcast::Sender<EventEnvelope>,
    pub auth: Auth,
    pub seq: AtomicI64,
    pub session_id: String,
    pub scope: RwLock<serde_json::Value>,
    pub policy: RwLock<serde_json::Value>,
    pub started_ms: i64,
    pub projections: Mutex<Projections>,
    /// Serializes claim check + append + publish so concurrent claims
    /// cannot both pass the compare-and-set checks.
    pub claim_lock: Mutex<()>,
    pub subscribers: Mutex<HashMap<String, usize>>,
    pub agent_cancel: Mutex<HashMap<String, CancellationToken>>,
    pub command_buckets: Mutex<HashMap<String, Bucket>>,
    pub join_buckets: Mutex<HashMap<String, Bucket>>,
    pub metrics: Metrics,
    pub strict_identity: bool,
    pub allow_loopback: bool,
    pub resolver: tailnet::Resolver,
    pub paused: RwLock<bool>,
    pub killswitch: RwLock<bool>,
    pub ended: RwLock<bool>,
    /// Cancelled when the session ends: closes every SSE stream, not just agents'.
    pub session_cancel: CancellationToken,
    /// Per-session evidence key, host memory only: never written to the log or disk.
    pub evidence_key: [u8; 32],
    /// Configured platform adapter (host-only token lives inside it).
    pub platform: Mutex<Option<Box<dyn platform::PlatformAdapter>>>,
    pub attempts: Mutex<platform::AttemptGuard>,
}

/// Max concurrent SSE streams per token.
pub const MAX_SSE_PER_TOKEN: usize = 4;

impl Hub {
    pub fn new(store: Store, cfg: &Config, auth: Auth, projections: Projections, seq: i64) -> Self {
        let (tx, _) = broadcast::channel(1024);
        Self {
            store: Mutex::new(store),
            tx,
            auth,
            seq: AtomicI64::new(seq),
            session_id: cfg.session_id.clone(),
            scope: RwLock::new(cfg.scope.clone()),
            policy: RwLock::new(cfg.policy.clone()),
            started_ms: now_ms(),
            projections: Mutex::new(projections),
            claim_lock: Mutex::new(()),
            subscribers: Mutex::new(HashMap::new()),
            agent_cancel: Mutex::new(HashMap::new()),
            command_buckets: Mutex::new(HashMap::new()),
            join_buckets: Mutex::new(HashMap::new()),
            metrics: Metrics::default(),
            strict_identity: cfg.strict_identity,
            allow_loopback: cfg.allow_loopback,
            resolver: tailnet::Resolver::new(),
            paused: RwLock::new(false),
            killswitch: RwLock::new(false),
            ended: RwLock::new(false),
            session_cancel: CancellationToken::new(),
            evidence_key: cfg.evidence_key.unwrap_or_else(|| {
                use rand::Rng;
                let mut k = [0u8; 32];
                rand::rng().fill_bytes(&mut k);
                k
            }),
            platform: Mutex::new(cfg.platform.as_ref().map(|p| p.build())),
            attempts: Mutex::new(platform::AttemptGuard::default()),
        }
    }

    pub fn is_paused(&self) -> bool {
        *self.paused.read().unwrap()
    }

    pub fn killswitch(&self) -> bool {
        *self.killswitch.read().unwrap()
    }

    /// Per-agent rate limit: 20/s, burst 40.
    pub fn allow_command(&self, key: &str) -> bool {
        let mut buckets = self.command_buckets.lock().unwrap();
        let bucket = buckets
            .entry(key.to_string())
            .or_insert_with(|| Bucket::new(20.0, 40.0));
        let ok = bucket.take(Instant::now());
        if !ok {
            self.metrics
                .rate_limited
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
        ok
    }

    /// Join rate limit: 10/min per IP.
    pub fn allow_join(&self, key: &str) -> bool {
        let mut buckets = self.join_buckets.lock().unwrap();
        let bucket = buckets
            .entry(key.to_string())
            .or_insert_with(|| Bucket::new(10.0 / 60.0, 10.0));
        bucket.take(Instant::now())
    }

    pub fn cancel_agent(&self, agent_id: &str) {
        if let Some(token) = self.agent_cancel.lock().unwrap().remove(agent_id) {
            token.cancel();
        }
    }
}

pub fn error(status: StatusCode, code: Code, message: &str) -> Response {
    (
        status,
        Json(serde_json::json!({"error": ErrorBody::new(code, message)})),
    )
        .into_response()
}

pub fn role_of(ext: &axum::http::Extensions) -> Option<Role> {
    ext.get::<Role>().cloned()
}

/// Extracts a token from `Authorization: Bearer`, `?token=`, or the dashboard cookie.
pub fn extract_token(headers: &HeaderMap, query: Option<&str>) -> Option<String> {
    if let Some(v) = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
    {
        return Some(v.to_string());
    }
    if let Some(q) = query {
        for pair in q.split('&') {
            if let Some(v) = pair.strip_prefix("token=") {
                return Some(percent_decode(v));
            }
        }
    }
    let cookies = headers.get(header::COOKIE)?.to_str().ok()?;
    for cookie in cookies.split(';') {
        if let Some(v) = cookie.trim().strip_prefix("wr_session=") {
            return Some(v.to_string());
        }
    }
    None
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' if i + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("");
                match u8::from_str_radix(hex, 16) {
                    Ok(b) => {
                        out.push(b);
                        i += 3;
                    }
                    Err(_) => {
                        out.push(bytes[i]);
                        i += 1;
                    }
                }
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Applies an event to the in-memory projections and fans it out, in that order.
pub fn publish(hub: &Hub, ev: &EventEnvelope) {
    {
        let mut p = hub.projections.lock().unwrap();
        p.apply(&ev.core);
    }
    hub.seq
        .store(ev.core.seq, std::sync::atomic::Ordering::SeqCst);
    hub.metrics
        .events_total
        .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let _ = hub.tx.send(ev.clone());
}

/// Appends through the store and publishes only after the commit is durable.
pub fn append(
    hub: &Hub,
    ev: warroom_store::NewEvent,
) -> Result<warroom_store::AppendOutcome, Code> {
    let started = Instant::now();
    let outcome = {
        let mut store = hub.store.lock().unwrap();
        store.append(ev).map_err(|e| {
            tracing::error!(error = %e, "append failed");
            Code::Internal
        })?
    };
    let us = started.elapsed().as_micros() as u64;
    hub.metrics.append_us.lock().unwrap().push(us);
    if let warroom_store::AppendOutcome::Appended(env) = &outcome {
        publish(hub, env);
    }
    Ok(outcome)
}

/// The compatibility document every client checks before spending an invite.
pub fn compatibility() -> serde_json::Value {
    serde_json::json!({
        "protocol_major": PROTOCOL_MAJOR,
        "version": env!("CARGO_PKG_VERSION"),
        "min_client": "0.1.0",
        "features": ["sse", "evidence", "replay", "report"]
    })
}

/// Builds auth for a fresh hub, or reloads every persisted token digest when
/// resuming. The host row (and the cfg host token) must agree, else refuse.
pub fn build_auth(store: &Store, cfg: &Config) -> Result<Auth> {
    use crate::auth::{TokenKind, TokenRecord};
    let mut auth = Auth::new(
        &cfg.host_token,
        &cfg.invite_token,
        cfg.invite_uses,
        cfg.session_ms,
    );
    if !cfg.resume {
        return Ok(auth);
    }
    for row in store.tokens_load()? {
        if row.kind == "host" {
            if row.hash.len() == 32 {
                let mut hash = [0u8; 32];
                hash.copy_from_slice(&row.hash);
                auth.set_host_hash(hash);
            }
            continue;
        }
        let Some(kind) = TokenKind::from_str(&row.kind) else {
            continue;
        };
        if row.hash.len() != 32 {
            continue;
        }
        let mut hash = [0u8; 32];
        hash.copy_from_slice(&row.hash);
        let owner = match (row.owner_login, row.owner_node) {
            (Some(login), Some(node)) => Some((login, node)),
            _ => None,
        };
        auth.insert_hashed(
            hash,
            TokenRecord {
                kind,
                agent_id: row.agent_id,
                name: row.name,
                owner,
                expires_ms: row.expires_ms,
                uses_left: row.uses_left.and_then(|v| u32::try_from(v).ok()),
                revoked_ms: row.revoked_ms,
            },
        );
    }
    if auth.host_hash() != auth::hash_token(&cfg.host_token) {
        bail!("host token does not match database; refusing to resume");
    }
    Ok(auth)
}

pub async fn serve(cfg: Config) -> Result<()> {
    let binds = tailnet::bind_addresses(&cfg.binds, cfg.allow_loopback)
        .map_err(|e| anyhow::anyhow!("{e}"))?;
    let mut store = Store::open(&cfg.db)?;
    let resuming = store.max_seq()? > 0;
    if resuming && !cfg.resume {
        bail!(
            "database already contains a session; refusing to mint a new one over it (restore .warroom/session.json to resume)"
        );
    }
    if !cfg.resume && store.max_seq()? == 0 {
        store.append(warroom_store::NewEvent::new(
            EventType::SessionCreated,
            warroom_core::Actor::host(),
            serde_json::json!({
                "session_id": cfg.session_id,
                "host_agent_id": "host",
                "scope": cfg.scope,
                "policy": cfg.policy,
                "protocol_major": PROTOCOL_MAJOR,
                "hub_version": env!("CARGO_PKG_VERSION"),
                "started_ms": now_ms(),
            }),
        ))?;
    }
    if !cfg.resume {
        store.session_put(
            &cfg.session_id,
            &cfg.scope,
            &cfg.policy,
            PROTOCOL_MAJOR as i64,
            env!("CARGO_PKG_VERSION"),
        )?;
    }
    let seq = store.max_seq()?;
    let projections = {
        let events = store.after(0, 1_000_000)?;
        let mut p = Projections::default();
        for e in &events {
            p.apply(&e.core);
        }
        p
    };
    let auth = build_auth(&store, &cfg)?;
    let hub = Arc::new(Hub::new(store, &cfg, auth, projections, seq));
    spawn_detector(hub.clone());
    let app = router(hub);

    // One listener per bound address: IPv4 and IPv6 are separate sockets, never a
    // v4-mapped guess whose default differs per OS.
    let mut handles = Vec::new();
    for addr in binds {
        let listener = tokio::net::TcpListener::bind(addr)
            .await
            .with_context(|| format!("binding {addr}"))?;
        let actual = listener.local_addr()?;
        if actual.ip().is_unspecified() {
            anyhow::bail!("refusing to serve on wildcard address {actual}");
        }
        let app = app.clone();
        handles.push(tokio::spawn(async move {
            axum::serve(
                listener,
                app.into_make_service_with_connect_info::<SocketAddr>(),
            )
            .await
        }));
    }
    for h in handles {
        h.await??;
    }
    Ok(())
}

/// Appends `task.claim_expired` for every claim past its expiry on an unsolved
/// task. Idempotent per claim via the event client_id. Returns appends made.
pub fn sweep_claim_expiry(hub: &Hub) -> usize {
    let now = now_ms();
    let expired: Vec<(String, String, String)> = {
        let projections = hub.projections.lock().unwrap();
        let mut out = Vec::new();
        for (task_id, task) in &projections.board.tasks {
            if task.state == warroom_core::reduce::Column::Solved {
                continue;
            }
            for claim in &task.claims {
                if claim.expires_ms.is_some_and(|exp| exp < now) {
                    out.push((
                        task_id.clone(),
                        claim.claim_id.clone(),
                        claim.agent_id.clone(),
                    ));
                }
            }
        }
        out
    };
    let mut appended = 0;
    for (task_id, claim_id, agent_id) in expired {
        let ev = warroom_store::NewEvent::new(
            EventType::TaskClaimExpired,
            warroom_core::Actor::host(),
            serde_json::json!({"task_id": task_id, "claim_id": claim_id, "agent_id": agent_id}),
        )
        .with_client_id(format!("claim-expired-{claim_id}"));
        if matches!(
            append(hub, ev),
            Ok(warroom_store::AppendOutcome::Appended(_))
        ) {
            appended += 1;
        }
    }
    appended
}

/// Runs the alert/duplicate detector every 30 s against the durable log.
fn spawn_detector(hub: Arc<Hub>) {
    tokio::spawn(async move {
        let mut detector = alerts::Detector::new(alerts::DetectorConfig::default());
        let discord = std::sync::Arc::new(discord::Discord::from_env_or_file(
            &std::path::PathBuf::from(".warroom/discord-webhook"),
        ));
        let mut cursor = 0i64;
        let mut tick = tokio::time::interval(std::time::Duration::from_secs(30));
        tick.tick().await; // the first tick is immediate; skip it
        loop {
            tick.tick().await;
            let events = {
                let store = hub.store.lock().unwrap();
                store.after(cursor, 10_000).unwrap_or_default()
            };
            for e in &events {
                detector.observe(&e.core);
                cursor = e.core.seq;
            }
            sweep_claim_expiry(&hub);
            let projections = hub.projections.lock().unwrap().clone();
            for detection in detector.evaluate(&projections, now_ms()) {
                let (ty, data) = match detection {
                    alerts::Detection::AlertRaised {
                        alert_id,
                        kind,
                        severity,
                        subject,
                        evidence,
                        explain,
                    } => (
                        EventType::AlertRaised,
                        serde_json::json!({"alert_id": alert_id, "kind": kind, "severity": severity,
                            "subject": subject, "evidence": evidence, "explain": explain}),
                    ),
                    alerts::Detection::AlertResolved {
                        alert_id,
                        resolution,
                    } => (
                        EventType::AlertResolved,
                        serde_json::json!({"alert_id": alert_id, "by": "system", "resolution": resolution}),
                    ),
                    alerts::Detection::LoopDetected {
                        agents,
                        window_ms,
                        messages,
                        similarity,
                        sample_seqs,
                    } => (
                        EventType::LoopDetected,
                        serde_json::json!({"agents": agents, "window_ms": window_ms,
                            "messages": messages, "similarity": similarity, "sample_seqs": sample_seqs}),
                    ),
                    alerts::Detection::DuplicateWork {
                        agents,
                        tasks,
                        features,
                        score,
                        explain,
                    } => (
                        EventType::DuplicateWorkDetected,
                        serde_json::json!({"agents": agents, "tasks": tasks, "features": features,
                            "score": score, "explain": explain}),
                    ),
                    alerts::Detection::AgentPaused { agent_id, reason } => (
                        EventType::AgentPaused,
                        serde_json::json!({"agent_id": agent_id, "by": "system", "reason": reason,
                            "effective": "delivery_stopped"}),
                    ),
                };
                let is_alert = ty == EventType::AlertRaised;
                let alert_text = data
                    .get("explain")
                    .and_then(|v| v.as_str())
                    .unwrap_or("alert")
                    .to_string();
                let _ = append(
                    &hub,
                    warroom_store::NewEvent::new(ty, warroom_core::Actor::system(), data),
                );
                if is_alert && discord.enabled_for("alert") {
                    // Off by default; when on, the queueing and the outcome are events.
                    let _ = append(
                        &hub,
                        warroom_store::NewEvent::new(
                            EventType::NotifyQueued,
                            warroom_core::Actor::system(),
                            serde_json::json!({"channel": "discord", "class": "alert",
                                "dedupe_key": warroom_store::sha256_hex(alert_text.as_bytes())}),
                        ),
                    );
                    let hub = hub.clone();
                    let discord = discord.clone();
                    tokio::task::spawn_blocking(move || {
                        let payload = discord::Discord::payload("alert", &alert_text);
                        let (ty, data) = match discord.post(&payload, 2) {
                            discord::PostOutcome::Sent { status, latency_ms } => (
                                EventType::NotifySent,
                                serde_json::json!({"channel": "discord", "class": "alert",
                                    "status_code": status, "latency_ms": latency_ms}),
                            ),
                            discord::PostOutcome::Failed {
                                status,
                                error,
                                retry_after_ms,
                            } => (
                                EventType::NotifyFailed,
                                serde_json::json!({"channel": "discord", "class": "alert",
                                    "status_code": status, "error_class": error, "retry_in_ms": retry_after_ms}),
                            ),
                        };
                        let _ = append(
                            &hub,
                            warroom_store::NewEvent::new(ty, warroom_core::Actor::system(), data),
                        );
                    });
                }
            }
        }
    });
}

/// The full HTTP surface. `serve` binds it; tests drive it directly.
pub fn router(hub: Arc<Hub>) -> Router {
    let protected = Router::new()
        .route("/metrics", get(api::metrics))
        .route("/api/events", get(sse::events))
        .route("/api/events/range", get(api::events_range))
        .route("/api/evidence", post(api::evidence_upload))
        .route("/api/operators", post(api::mint_operator))
        .route("/api/evidence/{id}", get(api::evidence_meta))
        .route("/api/platform/sync", post(api::platform_sync))
        .route("/api/platform/propose", post(api::platform_propose))
        .route("/api/platform/submit", post(api::platform_submit))
        .route("/api/snapshot", get(api::snapshot))
        .route("/api/board", get(api::board))
        .route("/api/agents", get(api::agents))
        .route("/api/tasks/{id}", get(api::task))
        .route("/api/agents/{id}", delete(api::revoke_agent))
        .route("/api/commands", post(api::command))
        .route_layer(axum::middleware::from_fn_with_state(
            hub.clone(),
            api::require_auth,
        ))
        .route_layer(axum::middleware::from_fn(api::version_gate));
    Router::new()
        .route("/", get(api::dashboard_index))
        .route("/assets/{*path}", get(api::dashboard_asset))
        .route("/compatibility", get(api::compatibility))
        .route("/healthz", get(api::healthz))
        .route("/join", post(api::join))
        .merge(protected)
        .route("/{*path}", any(api::not_found))
        .with_state(hub)
        .layer(axum::extract::DefaultBodyLimit::max(8 * 1024 * 1024))
        .layer(tower_http::trace::TraceLayer::new_for_http())
}
