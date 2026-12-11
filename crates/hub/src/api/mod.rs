//! HTTP handlers: commands, projections, join, metrics and the dashboard shell.

use std::{
    net::SocketAddr,
    sync::{Arc, atomic::Ordering},
};

use axum::{
    Json,
    extract::{ConnectInfo, Path, Query, Request, State},
    http::{HeaderMap, StatusCode, header},
    middleware::Next,
    response::{IntoResponse, Response},
};
use ring::aead::{Aad, LessSafeKey, Nonce, UnboundKey};
use serde::Deserialize;
use warroom_core::{
    Actor, Code, Command, EventType, Origin, PROTOCOL_MAJOR, Provenance, Taint, ids::now_ms,
    taint_out,
};
use warroom_store::{AppendOutcome, NewEvent};

use crate::{
    APPEND_BUCKETS_US, Hub,
    auth::{Role, TokenKind},
    error, extract_token,
};

/// Per-request identity, inserted by the auth middleware.
#[derive(Clone, Debug)]
pub struct TokenKey(pub String);

/// Present when the request is a history/replay request; writes are refused.
#[derive(Clone, Copy, Debug)]
pub struct ReplayMode;

pub fn check_version(headers: &HeaderMap) -> Option<Response> {
    let raw = headers.get("x-warroom-client")?.to_str().ok()?;
    // `<version>/<protocol>`; tolerate a bare protocol number.
    let protocol = raw
        .split_once('/')
        .map(|(_, p)| p)
        .unwrap_or(raw)
        .parse::<u8>()
        .ok()?;
    if protocol == PROTOCOL_MAJOR {
        return None;
    }
    Some(error(
        StatusCode::from_u16(Code::VersionMismatch.http_status()).unwrap(),
        Code::VersionMismatch,
        &format!(
            "hub is warroom {} (protocol {PROTOCOL_MAJOR}); you speak protocol {protocol}. \
             Rebuild: cargo build --release --locked",
            env!("CARGO_PKG_VERSION")
        ),
    ))
}

/// Version gate for every protected route.
pub async fn version_gate(req: Request, next: Next) -> Response {
    if let Some(resp) = check_version(req.headers()) {
        return resp;
    }
    next.run(req).await
}

fn unauthorized(message: &str) -> Response {
    error(StatusCode::UNAUTHORIZED, Code::Unauthorized, message)
}

fn strict_identity_error(message: &str) -> Response {
    error(StatusCode::UNAUTHORIZED, Code::Unauthorized, message)
}

/// Token -> role, plus the strict tailnet identity check.
pub fn authenticate(
    hub: &Hub,
    headers: &HeaderMap,
    query: Option<&str>,
    peer: SocketAddr,
) -> Result<Role, Response> {
    let token = extract_token(headers, query).ok_or_else(|| unauthorized("missing token"))?;
    let role = hub
        .auth
        .role_for(&token)
        .ok_or_else(|| unauthorized("bad or expired token"))?;
    if !hub.strict_identity {
        return Ok(role);
    }
    if peer.ip().is_loopback() {
        // Local development only: the hub was started with --allow-loopback, so
        // there is no tailnet identity to bind to and none is invented.
        return if hub.allow_loopback {
            Ok(role)
        } else {
            Err(unauthorized("loopback requires --allow-loopback"))
        };
    }
    match hub.resolver.whois(peer.ip()) {
        None => Err(strict_identity_error(
            "cannot resolve your tailnet identity - connect directly, not through a subnet router",
        )),
        Some(identity) => {
            if let Role::Agent { agent_id } = &role
                && let Some((login, node)) = hub.auth.owner_of_agent(agent_id)
                && (login != identity.login || node != identity.node)
            {
                return Err(strict_identity_error("identity_mismatch"));
            }
            Ok(role)
        }
    }
}

/// Auth middleware for protected routes.
pub async fn require_auth(
    State(hub): State<Arc<Hub>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    mut req: Request,
    next: Next,
) -> Response {
    let query = req.uri().query().map(str::to_owned);
    let role = match authenticate(&hub, req.headers(), query.as_deref(), peer) {
        Ok(role) => role,
        Err(resp) => return resp,
    };
    if let Some(token) = extract_token(req.headers(), query.as_deref()) {
        let digest = warroom_store::sha256_hex(token.as_bytes());
        req.extensions_mut()
            .insert(TokenKey(digest[..16].to_string()));
    }
    if req.headers().contains_key("x-warroom-replay") {
        req.extensions_mut().insert(ReplayMode);
    }
    req.extensions_mut().insert(role);
    next.run(req).await
}

fn role_of(ext: &axum::http::Extensions) -> Role {
    ext.get::<Role>().cloned().unwrap_or(Role::Observer)
}

pub async fn compatibility() -> Json<serde_json::Value> {
    Json(crate::compatibility())
}

pub async fn healthz(State(hub): State<Arc<Hub>>) -> Json<serde_json::Value> {
    let agents = hub.projections.lock().unwrap().roster.agents.len();
    Json(serde_json::json!({
        "ok": true,
        "seq": hub.seq.load(Ordering::SeqCst),
        "uptime_ms": now_ms() - hub.started_ms,
        "agents": agents,
    }))
}

pub async fn metrics(State(hub): State<Arc<Hub>>, req: Request) -> Response {
    let ext = req.extensions();
    if !role_of(ext).is_host() {
        return error(
            StatusCode::FORBIDDEN,
            Code::HostOnly,
            "only the host reads metrics",
        );
    }
    let mut text = String::new();
    text.push_str("# TYPE warroom_events_total counter\n");
    text.push_str(&format!(
        "warroom_events_total {}\n",
        hub.metrics.events_total.load(Ordering::Relaxed)
    ));
    text.push_str("# TYPE warroom_sse_subscribers gauge\n");
    text.push_str(&format!(
        "warroom_sse_subscribers {}\n",
        hub.metrics.sse_subscribers.load(Ordering::Relaxed)
    ));
    text.push_str("# TYPE warroom_joins_total counter\n");
    text.push_str(&format!(
        "warroom_joins_total {}\n",
        hub.metrics.joins.load(Ordering::Relaxed)
    ));
    text.push_str("# TYPE warroom_rate_limited_total counter\n");
    text.push_str(&format!(
        "warroom_rate_limited_total {}\n",
        hub.metrics.rate_limited.load(Ordering::Relaxed)
    ));
    {
        let samples = hub.metrics.append_us.lock().unwrap();
        text.push_str("# TYPE warroom_append_seconds histogram\n");
        for b in APPEND_BUCKETS_US {
            let count = samples.iter().filter(|us| **us <= *b).count();
            text.push_str(&format!(
                "warroom_append_seconds_bucket{{le=\"{}\"}} {count}\n",
                *b as f64 / 1_000_000.0
            ));
        }
        text.push_str(&format!(
            "warroom_append_seconds_bucket{{le=\"+Inf\"}} {}\n",
            samples.len()
        ));
        let sum: u64 = samples.iter().sum();
        text.push_str(&format!(
            "warroom_append_seconds_sum {}\n",
            sum as f64 / 1_000_000.0
        ));
        text.push_str(&format!("warroom_append_seconds_count {}\n", samples.len()));
    }
    let alerts = hub.projections.lock().unwrap().alerts.open.len();
    text.push_str("# TYPE warroom_alerts_open gauge\n");
    text.push_str(&format!("warroom_alerts_open {alerts}\n"));
    (
        StatusCode::OK,
        [("content-type", "text/plain; version=0.0.4")],
        text,
    )
        .into_response()
}

/// Same-origin only, no inline code, no remote origins, no framing.
pub const DASHBOARD_CSP: &str = "default-src 'none'; script-src 'self'; style-src 'self'; \
    connect-src 'self'; img-src 'self' data:; base-uri 'none'; frame-ancestors 'none'; \
    form-action 'self'";

pub async fn dashboard_index() -> Response {
    (
        StatusCode::OK,
        [
            ("content-type", "text/html; charset=utf-8"),
            ("content-security-policy", DASHBOARD_CSP),
            ("x-content-type-options", "nosniff"),
            ("x-frame-options", "DENY"),
            ("referrer-policy", "no-referrer"),
            ("cache-control", "no-cache"),
        ],
        warroom_dashboard::index_html(),
    )
        .into_response()
}

pub async fn dashboard_asset(Path(path): Path<String>) -> Response {
    match warroom_dashboard::asset(&path) {
        Some((mime, bytes)) => (
            StatusCode::OK,
            [
                ("content-type", mime),
                ("content-security-policy", DASHBOARD_CSP.to_string()),
                ("x-content-type-options", "nosniff".to_string()),
                ("x-frame-options", "DENY".to_string()),
                ("cache-control", "no-cache".to_string()),
            ],
            bytes,
        )
            .into_response(),
        None => error(StatusCode::NOT_FOUND, Code::NotFound, "no such asset"),
    }
}

pub async fn not_found() -> Response {
    error(StatusCode::NOT_FOUND, Code::NotFound, "no such route")
}

pub async fn snapshot(
    State(hub): State<Arc<Hub>>,
    axum::Extension(role): axum::Extension<Role>,
    Query(q): Query<SnapshotQuery>,
) -> Response {
    let through = q.through.unwrap_or_else(|| hub.seq.load(Ordering::SeqCst));
    let me = match &role {
        Role::Host => serde_json::json!({"kind": "host", "id": "host"}),
        Role::Agent { agent_id } => serde_json::json!({"kind": "agent", "id": agent_id}),
        Role::Operator { id } => {
            serde_json::json!({"kind": "operator", "id": id, "name": hub.auth.operator_name(id)})
        }
        _ => serde_json::json!({"kind": "observer"}),
    };
    if through >= hub.seq.load(Ordering::SeqCst) {
        let p = hub.projections.lock().unwrap().clone();
        return Json(serde_json::json!({"through_seq": through, "state": p, "me": me}))
            .into_response();
    }
    // Opening history is audited before the data is returned.
    let by = match role {
        Role::Host => "host".to_string(),
        Role::Agent { agent_id } => agent_id,
        _ => "observer".to_string(),
    };
    let _ = crate::append(
        &hub,
        NewEvent::new(
            EventType::AuditReplayOpened,
            Actor::system(),
            serde_json::json!({"by": by, "at_seq": through, "mode": "history"}),
        ),
    );
    // History mode: rebuild from the log, never from the live projection.
    let events = {
        let store = hub.store.lock().unwrap();
        store.range(1, through)
    };
    match events {
        Ok(events) => {
            let cores: Vec<_> = events.iter().map(|e| e.core.clone()).collect();
            let p = warroom_core::Projections::from_log(cores.iter());
            Json(serde_json::json!({"through_seq": through, "state": p, "history": true, "me": me}))
                .into_response()
        }
        Err(_) => error(
            StatusCode::INTERNAL_SERVER_ERROR,
            Code::Internal,
            "log read failed",
        ),
    }
}

#[derive(Deserialize)]
pub struct SnapshotQuery {
    pub through: Option<i64>,
}

#[derive(Deserialize)]
pub struct RangeQuery {
    pub after: Option<i64>,
    pub through: Option<i64>,
    pub limit: Option<i64>,
}

pub async fn events_range(State(hub): State<Arc<Hub>>, Query(q): Query<RangeQuery>) -> Response {
    let after = q.after.unwrap_or(0);
    let through = q.through.unwrap_or_else(|| hub.seq.load(Ordering::SeqCst));
    let limit = q.limit.unwrap_or(1000).clamp(1, 1000);
    let events = {
        let store = hub.store.lock().unwrap();
        // `after` is attacker-controlled: adding one must not overflow.
        store.range(after.saturating_add(1), through)
    };
    match events {
        Ok(events) => {
            let events: Vec<_> = events.into_iter().take(limit as usize).collect();
            Json(serde_json::json!({"after": after, "through": through, "events": events}))
                .into_response()
        }
        Err(_) => error(
            StatusCode::INTERNAL_SERVER_ERROR,
            Code::Internal,
            "log read failed",
        ),
    }
}

pub async fn board(State(hub): State<Arc<Hub>>) -> Response {
    // Proposals carry only an evidence id; plaintext stays behind the
    // host-only reveal endpoint, so no per-role masking is needed here.
    let board = hub.projections.lock().unwrap().board.clone();
    Json(board).into_response()
}

pub async fn agents(State(hub): State<Arc<Hub>>) -> Response {
    Json(hub.projections.lock().unwrap().roster.clone()).into_response()
}

pub async fn task(State(hub): State<Arc<Hub>>, Path(id): Path<String>) -> Response {
    match hub.projections.lock().unwrap().board.tasks.get(&id) {
        Some(t) => Json(t.clone()).into_response(),
        None => error(StatusCode::NOT_FOUND, Code::NotFound, "no such task"),
    }
}

pub async fn revoke_agent(
    State(hub): State<Arc<Hub>>,
    Path(id): Path<String>,
    req: Request,
) -> Response {
    if !role_of(req.extensions()).is_host() {
        return error(
            StatusCode::FORBIDDEN,
            Code::HostOnly,
            "only the host revokes agents",
        );
    }
    let known = hub
        .projections
        .lock()
        .unwrap()
        .roster
        .agents
        .contains_key(&id);
    let revoked = hub.auth.revoke_agent(&id);
    hub.cancel_agent(&id);
    if !known && revoked == 0 {
        // Revoking an id that never joined must not create a roster entry.
        return Json(serde_json::json!({"revoked": 0, "agent_id": id})).into_response();
    }
    let out = crate::append(
        &hub,
        NewEvent::new(
            EventType::AgentLeft,
            Actor::host(),
            serde_json::json!({"agent_id": id, "reason": "revoked"}),
        ),
    );
    match out {
        Ok(_) => Json(serde_json::json!({"revoked": revoked, "agent_id": id})).into_response(),
        Err(code) => error(StatusCode::INTERNAL_SERVER_ERROR, code, "append failed"),
    }
}

#[derive(Deserialize)]
pub struct JoinRequest {
    #[serde(default)]
    pub invite: Option<String>,
    #[serde(default)]
    pub agent: Option<JoinAgent>,
}

#[derive(Deserialize)]
pub struct JoinAgent {
    pub name: String,
    #[serde(default)]
    pub harness: Option<String>,
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub caps: Option<warroom_core::CapabilitySet>,
    #[serde(default)]
    pub sandbox_profile: Option<String>,
}

pub async fn join(
    State(hub): State<Arc<Hub>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(body): Json<JoinRequest>,
) -> Response {
    if let Some(resp) = check_version(&headers) {
        return resp;
    }
    if !hub.allow_join(&peer.ip().to_string()) {
        return (
            StatusCode::TOO_MANY_REQUESTS,
            [(header::RETRY_AFTER, "6")],
            Json(serde_json::json!({"error": {"code": "rate_limited", "message": "join rate limit"}})),
        )
            .into_response();
    }
    if let Some(profile) = body.agent.as_ref().and_then(|a| a.sandbox_profile.as_ref())
        && profile.len() > 64
    {
        return error(
            StatusCode::BAD_REQUEST,
            Code::Invalid,
            "sandbox_profile too long (max 64 bytes)",
        );
    }
    let invite = body
        .invite
        .clone()
        .or_else(|| extract_token(&headers, None))
        .unwrap_or_default();
    if hub.auth.consume_invite(&invite).is_err() {
        return unauthorized("invite is invalid, expired or exhausted");
    }
    let identity = if peer.ip().is_loopback() {
        // Local development: no tailnet identity exists, and none is invented.
        if !hub.allow_loopback {
            return unauthorized("loopback join needs --allow-loopback");
        }
        None
    } else if hub.strict_identity {
        match hub.resolver.whois(peer.ip()) {
            Some(id) => Some(id),
            None => {
                return strict_identity_error(
                    "cannot resolve your tailnet identity - connect directly, not through a subnet router",
                );
            }
        }
    } else {
        hub.resolver.whois(peer.ip())
    };
    let agent_id = format!("ag_{}", &crate::auth::random_token()[..12]);
    let owner = identity.as_ref().map(|i| (i.login.clone(), i.node.clone()));
    let (token, hash) = hub.auth.mint(
        TokenKind::Agent,
        Some(agent_id.clone()),
        owner.clone(),
        None,
    );
    hub.agent_cancel
        .lock()
        .unwrap()
        .insert(agent_id.clone(), hub.session_cancel.child_token());
    persist_tokens(&hub);
    hub.metrics.joins.fetch_add(1, Ordering::Relaxed);
    let agent = body.agent.unwrap_or(JoinAgent {
        name: agent_id.clone(),
        harness: None,
        version: None,
        caps: None,
        sandbox_profile: None,
    });
    let ev = NewEvent::new(
        EventType::AgentRegistered,
        Actor::id(agent_id.clone()),
        serde_json::json!({
            "agent_id": agent_id,
            "name": agent.name,
            "owner": owner.map(|(login, node)| serde_json::json!({"login": login, "node": node})),
            "harness": {"name": agent.harness.unwrap_or_else(|| "unknown".into()), "version": agent.version.unwrap_or_default()},
            "caps": agent.caps,
            "sandbox_profile": agent.sandbox_profile,
            "transport": {"tier": "T1", "wake": "none"},
        }),
    )
    .with_client_id(format!("join-{}", warroom_store::sha256_hex(hash.as_slice())));
    let seq = match crate::append(&hub, ev) {
        Ok(AppendOutcome::Appended(e)) => e.core.seq,
        Ok(AppendOutcome::Duplicate(seq)) => seq,
        Err(code) => return error(StatusCode::INTERNAL_SERVER_ERROR, code, "append failed"),
    };
    Json(serde_json::json!({"agent_token": token, "agent_id": agent_id, "seq": seq}))
        .into_response()
}

fn persist_tokens(hub: &Hub) {
    let mut records: Vec<warroom_store::StoredToken> = hub
        .auth
        .snapshot()
        .into_iter()
        .map(|(hash, r)| warroom_store::StoredToken {
            hash: hash.to_vec(),
            kind: r.kind.as_str().to_string(),
            agent_id: r.agent_id,
            session_id: Some(hub.session_id.clone()),
            created_ms: now_ms(),
            expires_ms: r.expires_ms,
            uses_left: r.uses_left.map(i64::from),
            revoked_ms: r.revoked_ms,
            name: r.name,
            owner_login: r.owner.as_ref().map(|(login, _)| login.clone()),
            owner_node: r.owner.as_ref().map(|(_, node)| node.clone()),
        })
        .collect();
    records.push(warroom_store::StoredToken {
        hash: hub.auth.host_hash().to_vec(),
        kind: "host".to_string(),
        agent_id: None,
        session_id: Some(hub.session_id.clone()),
        created_ms: now_ms(),
        expires_ms: None,
        uses_left: None,
        revoked_ms: None,
        name: None,
        owner_login: None,
        owner_node: None,
    });
    let store = hub.store.lock().unwrap();
    if let Err(e) = store.tokens_replace(&records) {
        tracing::error!(error = %e, "persisting tokens failed");
    }
}

#[derive(Deserialize)]
pub struct MintOperatorRequest {
    pub name: String,
}

pub async fn mint_operator(
    State(hub): State<Arc<Hub>>,
    axum::Extension(role): axum::Extension<Role>,
    payload: Result<Json<MintOperatorRequest>, axum::extract::rejection::JsonRejection>,
) -> Response {
    if !role.is_host() {
        return error(
            StatusCode::FORBIDDEN,
            Code::HostOnly,
            "only the host mints operator tokens",
        );
    }
    let req = match payload {
        Ok(Json(r)) => r,
        Err(rej) => return error(rej.status(), Code::Invalid, &rej.body_text()),
    };
    let name = req.name.trim();
    if name.is_empty() || name.len() > 64 {
        return error(
            StatusCode::BAD_REQUEST,
            Code::Invalid,
            "body.name required (1-64 bytes)",
        );
    }
    let (operator_id, token, _hash) = hub.auth.mint_operator(name);
    persist_tokens(&hub);
    (
        StatusCode::CREATED,
        Json(serde_json::json!({"operator_id": operator_id, "token": token})),
    )
        .into_response()
}

#[derive(Deserialize)]
pub struct EvidenceUpload {
    pub task_id: String,
    pub kind: String,
    pub mime: String,
    pub data_base64: String,
    #[serde(default)]
    pub sources: Vec<serde_json::Value>,
}

const EVIDENCE_KINDS: &[&str] = &[
    "flag",
    "writeup",
    "commands",
    "screenshot",
    "source_log",
    "proposal",
];

fn aead_key(hub: &Hub) -> Result<LessSafeKey, ()> {
    let key = UnboundKey::new(&ring::aead::CHACHA20_POLY1305, &hub.evidence_key).map_err(|_| ())?;
    Ok(LessSafeKey::new(key))
}

/// Encrypts with ChaCha20-Poly1305; the 12-byte nonce is prepended to the blob.
fn encrypt(hub: &Hub, plaintext: &[u8]) -> Result<Vec<u8>, ()> {
    use rand::Rng;
    let key = aead_key(hub)?;
    let mut nonce = [0u8; 12];
    rand::rng().fill_bytes(&mut nonce);
    let mut out = plaintext.to_vec();
    key.seal_in_place_append_tag(Nonce::assume_unique_for_key(nonce), Aad::empty(), &mut out)
        .map_err(|_| ())?;
    let mut blob = nonce.to_vec();
    blob.extend(out);
    Ok(blob)
}

fn decrypt(hub: &Hub, blob: &[u8]) -> Result<Vec<u8>, ()> {
    if blob.len() < 12 {
        return Err(());
    }
    let (nonce, rest) = blob.split_at(12);
    let key = aead_key(hub)?;
    let mut nonce_arr = [0u8; 12];
    nonce_arr.copy_from_slice(nonce);
    let mut out = rest.to_vec();
    let plain = key
        .open_in_place(
            Nonce::assume_unique_for_key(nonce_arr),
            Aad::empty(),
            &mut out,
        )
        .map_err(|_| ())?;
    Ok(plain.to_vec())
}

/// Uploads an encrypted evidence blob; the event log stores only the hash.
pub async fn evidence_upload(
    State(hub): State<Arc<Hub>>,
    axum::Extension(role): axum::Extension<Role>,
    payload: Result<Json<EvidenceUpload>, axum::extract::rejection::JsonRejection>,
) -> Response {
    if matches!(role, Role::Operator { .. }) {
        return error(
            StatusCode::FORBIDDEN,
            Code::HostOnly,
            "operator tokens are chat-only",
        );
    }
    if !role.can_write() {
        return error(StatusCode::FORBIDDEN, Code::HostOnly, "read-only token");
    }
    let upload = match payload {
        Ok(Json(u)) => u,
        Err(rej) => return error(rej.status(), Code::Invalid, &rej.body_text()),
    };
    if !EVIDENCE_KINDS.contains(&upload.kind.as_str()) {
        return error(
            StatusCode::BAD_REQUEST,
            Code::Invalid,
            "unknown evidence kind",
        );
    }
    let agent_id = role.agent_id().unwrap_or("host").to_string();
    if role.agent_id().is_some() && require_context(&hub, &agent_id).is_err() {
        return error(
            StatusCode::PRECONDITION_REQUIRED,
            Code::ContextRequired,
            "call `warroom context` before attaching evidence",
        );
    }
    if !hub
        .projections
        .lock()
        .unwrap()
        .board
        .tasks
        .contains_key(&upload.task_id)
    {
        return error(StatusCode::NOT_FOUND, Code::NotFound, "no such task");
    }
    use base64::{Engine, engine::general_purpose::STANDARD};
    let plaintext = match STANDARD.decode(upload.data_base64.as_bytes()) {
        Ok(b) => b,
        Err(_) => {
            return error(
                StatusCode::BAD_REQUEST,
                Code::Invalid,
                "data_base64 is not base64",
            );
        }
    };
    let cap = if upload.kind == "screenshot" {
        warroom_store::MAX_IMAGE_BYTES
    } else {
        warroom_store::MAX_TEXT_BYTES
    };
    if plaintext.len() as u64 > cap {
        return error(
            StatusCode::PAYLOAD_TOO_LARGE,
            Code::TooLarge,
            "evidence too large",
        );
    }
    if upload.kind == "screenshot" && !is_image(&plaintext) {
        return error(
            StatusCode::BAD_REQUEST,
            Code::Invalid,
            "screenshot must be png, jpeg or webp (magic-checked)",
        );
    }
    let encrypted = match encrypt(&hub, &plaintext) {
        Ok(b) => b,
        Err(()) => {
            return error(
                StatusCode::INTERNAL_SERVER_ERROR,
                Code::Internal,
                "encryption failed",
            );
        }
    };
    let sha = {
        let mut store = hub.store.lock().unwrap();
        match store.blob_put(
            &encrypted,
            warroom_store::BlobMeta {
                sha: String::new(),
                size: 0,
                mime: upload.mime.clone(),
                kind: if upload.kind == "screenshot" {
                    "image"
                } else {
                    "text"
                }
                .into(),
                encrypted: true,
                created_ms: now_ms(),
            },
        ) {
            Ok(sha) => sha,
            Err(e) => {
                tracing::error!(error = %e, "blob write failed");
                return error(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Code::Internal,
                    "blob write failed",
                );
            }
        }
    };
    let evidence_id = warroom_core::ids::new_id("ev");
    let masked = if upload.kind == "flag" {
        serde_json::json!([{"kind": "flag", "count": 1}])
    } else {
        serde_json::json!([])
    };
    let ev = NewEvent::new(
        EventType::EvidenceAdded,
        if role.is_host() {
            Actor::host()
        } else {
            Actor::id(agent_id.clone())
        },
        serde_json::json!({
            "evidence_id": evidence_id,
            "task_id": upload.task_id,
            "agent_id": agent_id,
            "kind": upload.kind,
            "blob_sha256": sha,
            "size": plaintext.len(),
            "mime": upload.mime,
            "encrypted": true,
            "masked": masked,
            "sources": upload.sources,
        }),
    );
    match crate::append(&hub, ev) {
        Ok(AppendOutcome::Appended(e)) => (
            StatusCode::CREATED,
            Json(serde_json::json!({"evidence_id": evidence_id, "sha256": sha, "seq": e.core.seq})),
        )
            .into_response(),
        Ok(AppendOutcome::Duplicate(seq)) => (
            StatusCode::OK,
            Json(serde_json::json!({"evidence_id": evidence_id, "seq": seq})),
        )
            .into_response(),
        Err(code) => error(StatusCode::INTERNAL_SERVER_ERROR, code, "append failed"),
    }
}

fn is_image(bytes: &[u8]) -> bool {
    bytes.starts_with(b"\x89PNG\r\n\x1a\n")
        || bytes.starts_with(&[0xff, 0xd8, 0xff])
        || (bytes.len() > 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP")
}

#[derive(Deserialize)]
pub struct RevealQuery {
    pub reveal: Option<String>,
}

/// Metadata for everyone; plaintext only for the host, and only after an audit event.
pub async fn evidence_meta(
    State(hub): State<Arc<Hub>>,
    axum::Extension(role): axum::Extension<Role>,
    Path(id): Path<String>,
    Query(q): Query<RevealQuery>,
) -> Response {
    let item = hub
        .projections
        .lock()
        .unwrap()
        .evidence
        .items
        .get(&id)
        .cloned();
    let Some(item) = item else {
        return error(StatusCode::NOT_FOUND, Code::NotFound, "no such evidence");
    };
    let Some(field) = q.reveal else {
        return Json(serde_json::json!({
            "evidence_id": item.evidence_id,
            "task_id": item.task_id,
            "kind": item.kind,
            "blob_sha256": item.blob_sha256,
            "size": item.size,
            "mime": item.mime,
            "encrypted": item.encrypted,
            "masked": item.masked,
            "reveals": item.reveals,
            "review": item.review,
        }))
        .into_response();
    };
    if !role.is_host() {
        return error(
            StatusCode::FORBIDDEN,
            Code::HostOnly,
            "only the host reveals evidence",
        );
    }
    let blob = {
        let store = hub.store.lock().unwrap();
        store.blob_get(&item.blob_sha256)
    };
    let Ok(blob) = blob else {
        return error(StatusCode::NOT_FOUND, Code::NotFound, "[blob missing]");
    };
    let plain = if item.encrypted {
        decrypt(&hub, &blob)
    } else {
        Ok(blob)
    };
    let Ok(plain) = plain else {
        return error(
            StatusCode::INTERNAL_SERVER_ERROR,
            Code::Internal,
            "cannot decrypt evidence",
        );
    };
    // Audit first: a reveal is always recorded before the plaintext is returned.
    let _ = crate::append(
        &hub,
        NewEvent::new(
            EventType::EvidenceRevealed,
            Actor::host(),
            serde_json::json!({"evidence_id": item.evidence_id, "by": "host", "field": field, "reason": "host request"}),
        ),
    );
    (
        StatusCode::OK,
        [(header::CACHE_CONTROL, "no-store")],
        Json(serde_json::json!({
            "evidence_id": item.evidence_id,
            "field": field,
            "plaintext_base64": base64::Engine::encode(&base64::engine::general_purpose::STANDARD, &plain),
            "encrypted": item.encrypted,
        })),
    )
        .into_response()
}

/// Host-only: pull challenges from the configured platform into the log.
pub async fn platform_sync(
    State(hub): State<Arc<Hub>>,
    axum::Extension(role): axum::Extension<Role>,
) -> Response {
    if !role.is_host() {
        return error(
            StatusCode::FORBIDDEN,
            Code::HostOnly,
            "only the host syncs a platform",
        );
    }
    let Some(adapter) = hub.platform.lock().unwrap().take() else {
        return error(
            StatusCode::NOT_FOUND,
            Code::NotFound,
            "no platform configured",
        );
    };
    let joined = tokio::task::spawn_blocking(move || {
        let result = adapter.sync();
        (adapter, result)
    })
    .await;
    let Ok((adapter, result)) = joined else {
        return error(
            StatusCode::INTERNAL_SERVER_ERROR,
            Code::Internal,
            "platform task failed",
        );
    };
    let platform = adapter.id().to_string();
    *hub.platform.lock().unwrap() = Some(adapter);
    match result {
        Ok(rows) => {
            let _ = crate::append(
                &hub,
                NewEvent::new(
                    EventType::PlatformSyncCompleted,
                    Actor::system(),
                    serde_json::json!({"platform": platform, "base_url_hash": "sha256:configured",
                        "challenges": rows.len(), "etag": null, "at_ms": now_ms()}),
                ),
            );
            for row in &rows {
                let _ = crate::append(
                    &hub,
                    NewEvent::new(
                        EventType::PlatformChallengeUpserted,
                        Actor::system(),
                        serde_json::json!({
                            "platform": platform, "ext_id": row.ext_id, "name": row.name,
                            "category": row.category, "points": row.points, "solves": row.solves,
                            "state": row.state, "task_id": null
                        }),
                    ),
                );
            }
            Json(serde_json::json!({"synced": rows.len(), "platform": platform})).into_response()
        }
        Err(e) => {
            let message = e.to_string();
            let _ = crate::append(
                &hub,
                NewEvent::new(
                    EventType::PlatformSyncCompleted,
                    Actor::system(),
                    serde_json::json!({"platform": platform, "base_url_hash": "sha256:configured",
                        "challenges": 0, "at_ms": now_ms(), "error": message}),
                ),
            );
            error(
                StatusCode::BAD_GATEWAY,
                Code::Internal,
                &format!("platform sync failed: {message}"),
            )
        }
    }
}

#[derive(Deserialize)]
pub struct ProposeRequest {
    pub task_id: String,
    pub ext_id: String,
    #[serde(default)]
    pub evidence_id: Option<String>,
}

/// Records a submit proposal. Never submits: the host decides.
pub async fn platform_propose(
    State(hub): State<Arc<Hub>>,
    axum::Extension(role): axum::Extension<Role>,
    Json(body): Json<ProposeRequest>,
) -> Response {
    if matches!(role, Role::Operator { .. }) {
        return error(
            StatusCode::FORBIDDEN,
            Code::HostOnly,
            "operator tokens are chat-only",
        );
    }
    if !role.can_write() {
        return error(StatusCode::FORBIDDEN, Code::HostOnly, "read-only token");
    }
    if !hub
        .projections
        .lock()
        .unwrap()
        .board
        .tasks
        .contains_key(&body.task_id)
    {
        return error(StatusCode::NOT_FOUND, Code::NotFound, "no such task");
    }
    let by = role.agent_id().unwrap_or("host").to_string();
    match crate::append(
        &hub,
        NewEvent::new(
            EventType::PlatformSubmitProposed,
            Actor::id(by.clone()),
            serde_json::json!({"task_id": body.task_id, "evidence_id": body.evidence_id,
                "platform": "configured", "ext_id": body.ext_id, "proposed_by": by}),
        ),
    ) {
        Ok(_) => Json(serde_json::json!({"proposed": true})).into_response(),
        Err(code) => error(StatusCode::INTERNAL_SERVER_ERROR, code, "append failed"),
    }
}

#[derive(Deserialize)]
pub struct SubmitRequest {
    pub task_id: String,
    pub ext_id: String,
    /// The plaintext flag: held in memory only, never logged.
    pub flag: String,
    /// Host confirmation for this attempt (the second auto-submit switch).
    #[serde(default)]
    pub confirm: bool,
}

/// Host-only submit through the configured adapter, with caps, dedupe and kill switch.
pub async fn platform_submit(
    State(hub): State<Arc<Hub>>,
    axum::Extension(role): axum::Extension<Role>,
    Json(body): Json<SubmitRequest>,
) -> Response {
    if !role.is_host() {
        return error(
            StatusCode::FORBIDDEN,
            Code::HostOnly,
            "only the host submits flags",
        );
    }
    let flag_sha = warroom_store::sha256_hex(body.flag.as_bytes());
    let killswitch = hub.killswitch();
    let refusal = {
        let mut guard = hub.attempts.lock().unwrap();
        guard
            .allow(
                &body.ext_id,
                &flag_sha,
                killswitch,
                body.confirm,
                std::time::Instant::now(),
            )
            .err()
    };
    if let Some(refusal) = refusal {
        let status = match refusal {
            crate::platform::SubmitRefusal::Killswitch => Code::Killswitch,
            crate::platform::SubmitRefusal::RateCap => Code::RateLimited,
            _ => Code::Invalid,
        };
        let _ = crate::append(
            &hub,
            NewEvent::new(
                EventType::PlatformSubmitResult,
                Actor::system(),
                serde_json::json!({"task_id": body.task_id, "ext_id": body.ext_id,
                    "status": "error", "attempt_no": 0, "by": "host", "at_ms": now_ms(),
                    "message": refusal.as_str()}),
            ),
        );
        let http = StatusCode::from_u16(status.http_status()).unwrap_or(StatusCode::BAD_REQUEST);
        return error(http, status, refusal.as_str());
    }
    let Some(adapter) = hub.platform.lock().unwrap().take() else {
        return error(
            StatusCode::NOT_FOUND,
            Code::NotFound,
            "no platform configured",
        );
    };
    let ext_id = body.ext_id.clone();
    let flag = body.flag.clone();
    let joined = tokio::task::spawn_blocking(move || {
        let result = adapter.submit(&ext_id, &flag);
        (adapter, result)
    })
    .await;
    let Ok((adapter, result)) = joined else {
        return error(
            StatusCode::INTERNAL_SERVER_ERROR,
            Code::Internal,
            "platform task failed",
        );
    };
    *hub.platform.lock().unwrap() = Some(adapter);
    let (status, message) = match result {
        Ok(s) => (s.as_str().to_string(), String::new()),
        Err(e) => ("error".to_string(), e.to_string()),
    };
    let attempt_no = hub.attempts.lock().unwrap().attempts(&body.ext_id);
    let _ = crate::append(
        &hub,
        NewEvent::new(
            EventType::PlatformSubmitResult,
            Actor::system(),
            serde_json::json!({"task_id": body.task_id, "ext_id": body.ext_id,
                "status": status, "attempt_no": attempt_no, "by": "host",
                "at_ms": now_ms(), "message": message}),
        ),
    );
    Json(serde_json::json!({"status": status, "attempt_no": attempt_no, "flag_sha256": flag_sha}))
        .into_response()
}

pub async fn command(
    State(hub): State<Arc<Hub>>,
    _peer: ConnectInfo<SocketAddr>,
    axum::Extension(role): axum::Extension<Role>,
    axum::Extension(key): axum::Extension<TokenKey>,
    replay: Option<axum::Extension<ReplayMode>>,
    payload: Result<Json<Command>, axum::extract::rejection::JsonRejection>,
) -> Response {
    if replay.is_some() {
        return error(
            StatusCode::BAD_REQUEST,
            Code::Invalid,
            "history mode is read-only: leave replay before sending commands",
        );
    }
    // `session.end` is terminal: nothing may append after it, in flight or not.
    if *hub.ended.read().unwrap() {
        return error(
            StatusCode::UNAUTHORIZED,
            Code::Unauthorized,
            "the session has ended",
        );
    }
    if !role.can_write() {
        return error(
            StatusCode::FORBIDDEN,
            Code::HostOnly,
            "this token is read-only",
        );
    }
    if hub.is_paused() && !role.is_host() {
        return error(StatusCode::LOCKED, Code::Paused, "the session is paused");
    }
    let cmd: Command = match payload {
        Ok(Json(cmd)) => cmd,
        Err(rejection) => {
            let status = rejection.status();
            let code = if status == StatusCode::PAYLOAD_TOO_LARGE {
                Code::TooLarge
            } else {
                Code::Invalid
            };
            return error(status, code, &rejection.body_text());
        }
    };
    if let Err(code) = cmd.validate() {
        let status = StatusCode::from_u16(code.http_status()).unwrap();
        return error(status, code, "invalid command envelope");
    }
    // Status/progress is telemetry agents post often; keep it out of the
    // command bucket so progress never starves real commands (or vice versa).
    if cmd.kind != "status" && !hub.allow_command(&key.0) {
        return (
            StatusCode::TOO_MANY_REQUESTS,
            [(header::RETRY_AFTER, "1")],
            Json(serde_json::json!({"error": {"code": "rate_limited", "message": "slow down"}})),
        )
            .into_response();
    }
    if matches!(role, Role::Operator { .. }) {
        if !matches!(cmd.kind.as_str(), "message.send" | "message.ack") {
            return error(
                StatusCode::FORBIDDEN,
                Code::HostOnly,
                "operator tokens may only send chat messages",
            );
        }
        if cmd.kind == "message.send" {
            let dm_agent = matches!(cmd.to, Some(warroom_core::Target::Agent { .. }));
            let room_ok = cmd.thread.as_deref() == Some("operators");
            if matches!(cmd.to, Some(warroom_core::Target::Task { .. })) || (!dm_agent && !room_ok)
            {
                return error(
                    StatusCode::BAD_REQUEST,
                    Code::Invalid,
                    "operator chat must use thread \"operators\" or DM one agent",
                );
            }
        }
    }
    // Claims check projections, then append+publish happens below. Hold the
    // claim lock across both so parallel claims cannot both pass the CAS.
    let _claim_guard = (cmd.kind == "task.claim").then(|| hub.claim_lock.lock().unwrap());
    let mapped = match map_command(&hub, &role, &cmd) {
        Ok(m) => m,
        Err((status, code, message)) => return error(status, code, &message),
    };
    let (ty, data) = mapped;
    let actor = if role.is_host() {
        Actor::host()
    } else if let Role::Operator { id } = &role {
        Actor::id(id)
    } else {
        Actor::id(role.agent_id().unwrap_or("peer"))
    };
    let ev = NewEvent::new(ty, actor, data)
        .with_ext(cmd.ext.clone())
        .with_client_id(cmd.id.clone());
    match crate::append(&hub, ev) {
        Ok(AppendOutcome::Appended(e)) => {
            if cmd.kind == "session.end" {
                hub.auth.revoke_all();
                hub.session_cancel.cancel();
                *hub.ended.write().unwrap() = true;
                let agents: Vec<String> =
                    hub.agent_cancel.lock().unwrap().keys().cloned().collect();
                for agent in agents {
                    hub.cancel_agent(&agent);
                }
            }
            (
                StatusCode::ACCEPTED,
                Json(serde_json::json!({"seq": e.core.seq, "id": cmd.id})),
            )
                .into_response()
        }
        Ok(AppendOutcome::Duplicate(seq)) => (
            StatusCode::ACCEPTED,
            Json(serde_json::json!({"seq": seq, "id": cmd.id, "duplicate": true})),
        )
            .into_response(),
        Err(code) => error(StatusCode::INTERNAL_SERVER_ERROR, code, "append failed"),
    }
}

type MapError = (StatusCode, Code, String);

fn invalid(msg: &str) -> MapError {
    (StatusCode::BAD_REQUEST, Code::Invalid, msg.to_string())
}

fn host_only() -> MapError {
    (
        StatusCode::FORBIDDEN,
        Code::HostOnly,
        "host-only verb".to_string(),
    )
}

fn map_command(
    hub: &Hub,
    role: &Role,
    cmd: &Command,
) -> Result<(EventType, serde_json::Value), MapError> {
    let is_host = role.is_host();
    let agent_id = role
        .agent_id()
        .or_else(|| role.operator_id())
        .unwrap_or("host")
        .to_string();
    let body = &cmd.body;
    let actor = if is_host {
        "host".to_string()
    } else {
        agent_id.clone()
    };
    let out = match cmd.kind.as_str() {
        "message.send" => {
            let text = body
                .get("text")
                .and_then(|v| v.as_str())
                .filter(|t| !t.is_empty())
                .ok_or_else(|| invalid("body.text required"))?;
            let intent = cmd
                .intent
                .ok_or_else(|| invalid("intent is required on message.send"))?;
            if let Some(warroom_core::Target::Agent { id }) = &cmd.to {
                let is_paused = hub
                    .projections
                    .lock()
                    .unwrap()
                    .roster
                    .agents
                    .get(id)
                    .map(|a| a.paused.is_some())
                    .unwrap_or(false);
                if is_paused {
                    return Err((
                        StatusCode::LOCKED,
                        Code::Paused,
                        "the agent is paused by the host".into(),
                    ));
                }
            }
            let to = cmd
                .to
                .clone()
                .map(|t| serde_json::to_value(t).unwrap_or_default())
                .unwrap_or_else(|| serde_json::json!({"type": "room"}));
            let (origin, taint_in) = if is_host {
                (Origin::Host, Taint::Clean)
            } else {
                (Origin::Peer, Taint::Tainted)
            };
            let mut data = serde_json::json!({
                "message_id": warroom_core::ids::new_id("msg"),
                "from": actor,
                "to": to,
                "intent": intent,
                "thread": cmd.thread,
                "reply_to": cmd.reply_to,
                "text": text,
                "parts": [],
                "provenance": Provenance {
                    origin,
                    taint: taint_out(taint_in, false),
                    derived_from: Vec::new(),
                    note: None,
                },
                "masked": []
            });
            if let Role::Operator { id } = role
                && let Some(n) = hub.auth.operator_name(id)
            {
                data["from_name"] = serde_json::json!(n);
            }
            (EventType::MessageSent, data)
        }
        "message.ack" => {
            let message_id = body
                .get("message_id")
                .and_then(|v| v.as_str())
                .ok_or_else(|| invalid("body.message_id required"))?;
            (
                EventType::MessageAck,
                serde_json::json!({"message_id": message_id, "agent_id": agent_id, "at_ms": now_ms()}),
            )
        }
        "context.loaded" => (
            EventType::AgentContextLoaded,
            serde_json::json!({
                "agent_id": agent_id,
                "protocol_version": body.get("protocol_version").and_then(|v| v.as_str()).unwrap_or("1"),
                "template_digest": body.get("template_digest").cloned().unwrap_or_default(),
                "scope_digest": body.get("scope_digest").cloned().unwrap_or_default(),
                "nonce": body.get("nonce").cloned().unwrap_or_default()
            }),
        ),
        "status" => {
            let state = body
                .get("state")
                .and_then(|v| v.as_str())
                .ok_or_else(|| invalid("body.state required"))?;
            let detail = body
                .get("detail")
                .and_then(|v| v.as_str())
                .map(|d| d.chars().take(200).collect::<String>());
            (
                EventType::AgentStatus,
                serde_json::json!({
                    "agent_id": agent_id, "state": state,
                    "task_id": body.get("task_id").cloned(),
                    "detail": detail,
                    "since_ms": now_ms(), "source": "self"
                }),
            )
        }
        "usage" => (
            EventType::AgentUsage,
            serde_json::json!({
                "agent_id": agent_id,
                "window_ms": body.get("window_ms").and_then(|v| v.as_i64()).unwrap_or(0),
                "tokens_in": body.get("tokens_in").cloned(),
                "tokens_out": body.get("tokens_out").cloned(),
                "cache_read": body.get("cache_read").cloned(),
                "cache_write": body.get("cache_write").cloned(),
                "cost_usd": body.get("cost_usd").cloned(),
                "currency": body.get("currency").cloned(),
                "source": body.get("source").and_then(|v| v.as_str()).unwrap_or("unknown"),
                "observed_ms": now_ms()
            }),
        ),
        "task.created" => {
            let id = body
                .get("task_id")
                .and_then(|v| v.as_str())
                .map(str::to_owned)
                .unwrap_or_else(|| format!("T-{}", warroom_core::ids::new_id("t")));
            if hub
                .projections
                .lock()
                .unwrap()
                .board
                .tasks
                .contains_key(&id)
            {
                return Err((
                    StatusCode::CONFLICT,
                    Code::ConflictClaim,
                    "task id already exists".into(),
                ));
            }
            (
                EventType::TaskCreated,
                serde_json::json!({
                    "task_id": id,
                    "title": body.get("title").and_then(|v| v.as_str()).unwrap_or("untitled"),
                    "description": body.get("description").and_then(|v| v.as_str()).unwrap_or(""),
                    "priority": body.get("priority").cloned().unwrap_or(serde_json::json!("normal")),
                    "done_when": body.get("done_when").cloned(),
                    "platform_ref": body.get("platform_ref").cloned(),
                    "paths": body.get("paths").cloned().unwrap_or(serde_json::json!([]))
                }),
            )
        }
        "task.claim" => {
            require_context(hub, &agent_id)?;
            let task_id = task_id_of(body)?;
            ensure_task(hub, &task_id)?;
            let approach = body
                .get("approach")
                .and_then(|v| v.as_str())
                .unwrap_or("default")
                .to_string();
            let now = now_ms();
            let (claim_id, current_version) = {
                let projections = hub.projections.lock().unwrap();
                let task = projections.board.tasks.get(&task_id).ok_or_else(|| {
                    (
                        StatusCode::NOT_FOUND,
                        Code::NotFound,
                        "no such task".to_string(),
                    )
                })?;
                if task.state == warroom_core::reduce::Column::Solved {
                    return Err((
                        StatusCode::CONFLICT,
                        Code::ConflictClaim,
                        "task already solved".to_string(),
                    ));
                }
                if let Some(want) = body.get("task_version").and_then(|v| v.as_i64())
                    && want != task.version
                {
                    return Err((
                        StatusCode::CONFLICT,
                        Code::ConflictClaim,
                        format!("task changed (version {}); refresh board", task.version),
                    ));
                }
                let active = task
                    .claims
                    .iter()
                    .find(|c| c.approach == approach && c.expires_ms.is_none_or(|e| e > now));
                let claim_id = match active {
                    Some(c) if c.agent_id == agent_id => c.claim_id.clone(),
                    Some(c) => {
                        return Err((
                            StatusCode::CONFLICT,
                            Code::ConflictClaim,
                            format!("approach already claimed by {}", c.agent_id),
                        ));
                    }
                    None => warroom_core::ids::new_id("cl"),
                };
                (claim_id, task.version)
            };
            (
                EventType::TaskClaimed,
                serde_json::json!({
                    "task_id": task_id, "agent_id": agent_id,
                    "claim_id": claim_id,
                    "approach": approach,
                    "expires_ms": body.get("expires_ms").cloned().unwrap_or(serde_json::json!(now + 15 * 60 * 1000)),
                    "task_version": current_version,
                    "note": body.get("note").cloned()
                }),
            )
        }
        "task.release" => {
            let task_id = task_id_of(body)?;
            ensure_task(hub, &task_id)?;
            (
                EventType::TaskReleased,
                serde_json::json!({"task_id": task_id, "agent_id": agent_id, "reason": body.get("reason").cloned().unwrap_or(serde_json::json!("released"))}),
            )
        }
        "task.solve" => {
            require_context(hub, &agent_id)?;
            let task_id = task_id_of(body)?;
            ensure_task(hub, &task_id)?;
            // A flag is never written to the log in plaintext: only its hash and a
            // fixed mask. The plaintext lives in the evidence blob (encrypted).
            let flag = body.get("flag").and_then(|v| v.as_str());
            (
                EventType::TaskSolved,
                serde_json::json!({
                    "task_id": task_id, "by": agent_id,
                    "evidence_id": body.get("evidence_id").cloned(),
                    "at_ms": now_ms(),
                    "summary": body.get("summary").cloned().unwrap_or(serde_json::json!("")),
                    "flag_sha256": flag.map(|f| warroom_store::sha256_hex(f.as_bytes())),
                    "flag_masked": flag.map(|_| "••••••••")
                }),
            )
        }
        "task.block" => {
            let task_id = task_id_of(body)?;
            ensure_task(hub, &task_id)?;
            (
                EventType::TaskBlocked,
                serde_json::json!({
                    "task_id": task_id, "agent_id": agent_id,
                    "blocked_on": body.get("blocked_on").and_then(|v| v.as_str()).unwrap_or("unknown"),
                    "since_ms": now_ms()
                }),
            )
        }
        "task.propose" => {
            require_context(hub, &agent_id)?;
            let task_id = task_id_of(body)?;
            ensure_task(hub, &task_id)?;
            let evidence_id = body
                .get("evidence_id")
                .and_then(|v| v.as_str())
                .filter(|a| !a.is_empty())
                .ok_or_else(|| invalid("body.evidence_id required"))?
                .to_string();
            {
                let projections = hub.projections.lock().unwrap();
                let Some(item) = projections.evidence.items.get(&evidence_id) else {
                    return Err((
                        StatusCode::NOT_FOUND,
                        Code::NotFound,
                        "no such evidence".to_string(),
                    ));
                };
                if item.task_id != task_id || item.kind != "proposal" {
                    return Err(invalid("evidence is not a proposal for this task"));
                }
            }
            (
                EventType::TaskUpdated,
                serde_json::json!({
                    "task_id": task_id,
                    "changed": {"proposed": {
                        "by": agent_id, "evidence_id": evidence_id,
                        "why": body.get("why").cloned().unwrap_or_default(),
                        "confidence": body.get("confidence").cloned().unwrap_or(serde_json::json!("not reported")),
                        "sources": body.get("sources").cloned().unwrap_or(serde_json::json!([]))
                    }}
                }),
            )
        }
        "task.review" => {
            if !is_host {
                return Err(host_only());
            }
            let task_id = task_id_of(body)?;
            ensure_task(hub, &task_id)?;
            let verdict = body
                .get("verdict")
                .and_then(|v| v.as_str())
                .unwrap_or("rejected");
            if !["confirmed", "rejected", "needs-evidence"].contains(&verdict) {
                return Err(invalid("verdict must be confirmed|rejected|needs-evidence"));
            }
            (
                EventType::TaskUpdated,
                serde_json::json!({"task_id": task_id, "changed": {"review": {"by": actor, "verdict": verdict}}}),
            )
        }
        "nudge.send" => {
            if !is_host {
                return Err(host_only());
            }
            let text = body
                .get("text")
                .and_then(|v| v.as_str())
                .filter(|t| !t.is_empty())
                .ok_or_else(|| invalid("body.text required"))?;
            let scope_digest = hub
                .scope
                .read()
                .unwrap()
                .get("digest")
                .and_then(|v| v.as_str())
                .unwrap_or("sha256:unset")
                .to_string();
            (
                EventType::NudgeSent,
                serde_json::json!({
                    "nudge_id": warroom_core::ids::new_id("n"),
                    "from": "host",
                    "to": body.get("to").cloned().unwrap_or(serde_json::json!({"type": "all"})),
                    "text": text,
                    "scope_digest": scope_digest,
                    "provenance": {"origin": "host", "taint": "clean"}
                }),
            )
        }
        "scope.update" => {
            if !is_host {
                return Err(host_only());
            }
            let new_scope = body
                .get("scope")
                .cloned()
                .ok_or_else(|| invalid("body.scope required"))?;
            let old_digest = hub
                .scope
                .read()
                .unwrap()
                .get("digest")
                .and_then(|v| v.as_str())
                .unwrap_or("sha256:unset")
                .to_string();
            *hub.scope.write().unwrap() = new_scope.clone();
            (
                EventType::SessionScopeUpdated,
                serde_json::json!({"old_digest": old_digest, "new_scope": new_scope, "reason": body.get("reason").cloned().unwrap_or_default()}),
            )
        }
        "policy.update" => {
            if !is_host {
                return Err(host_only());
            }
            let new = body
                .get("policy")
                .cloned()
                .ok_or_else(|| invalid("body.policy required"))?;
            let old = hub.policy.read().unwrap().clone();
            *hub.policy.write().unwrap() = new.clone();
            (
                EventType::SessionPolicyUpdated,
                serde_json::json!({"old": old, "new": new, "reason": body.get("reason").cloned().unwrap_or_default()}),
            )
        }
        "pause" => {
            if !is_host {
                return Err(host_only());
            }
            *hub.paused.write().unwrap() = true;
            (
                EventType::SessionPaused,
                serde_json::json!({"reason": body.get("reason").and_then(|v| v.as_str()).unwrap_or("host")}),
            )
        }
        "resume" => {
            if !is_host {
                return Err(host_only());
            }
            *hub.paused.write().unwrap() = false;
            (EventType::SessionResumed, serde_json::json!({}))
        }
        "session.end" => {
            if !is_host {
                return Err(host_only());
            }
            (
                EventType::SessionEnded,
                serde_json::json!({"reason": "host_stopped", "ended_ms": now_ms()}),
            )
        }
        "killswitch" => {
            if !is_host {
                return Err(host_only());
            }
            let enabled = body
                .get("enabled")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            *hub.killswitch.write().unwrap() = enabled;
            (
                EventType::PlatformKillswitch,
                serde_json::json!({
                    "platform": body.get("platform").and_then(|v| v.as_str()).unwrap_or("all"),
                    "enabled": enabled, "by": actor,
                    "reason": body.get("reason").and_then(|v| v.as_str()).unwrap_or("host")
                }),
            )
        }
        "evidence.attach" => {
            require_context(hub, &agent_id)?;
            let task_id = task_id_of(body)?;
            ensure_task(hub, &task_id)?;
            let sha = body
                .get("blob_sha256")
                .and_then(|v| v.as_str())
                .ok_or_else(|| invalid("body.blob_sha256 required"))?;
            (
                EventType::EvidenceAdded,
                serde_json::json!({
                    "evidence_id": warroom_core::ids::new_id("ev"),
                    "task_id": task_id, "agent_id": agent_id,
                    "kind": body.get("kind").and_then(|v| v.as_str()).unwrap_or("writeup"),
                    "blob_sha256": sha,
                    "size": body.get("size").cloned().unwrap_or_default(),
                    "mime": body.get("mime").and_then(|v| v.as_str()).unwrap_or("application/octet-stream"),
                    "encrypted": false,
                    "masked": [],
                    "sources": body.get("sources").cloned().unwrap_or(serde_json::json!([]))
                }),
            )
        }
        other => {
            return Err((
                StatusCode::BAD_REQUEST,
                Code::UnknownEvent,
                format!("unknown command kind {other}"),
            ));
        }
    };
    Ok(out)
}

fn task_id_of(body: &serde_json::Value) -> Result<String, MapError> {
    body.get("task_id")
        .and_then(|v| v.as_str())
        .map(str::to_owned)
        .ok_or_else(|| invalid("body.task_id required"))
}

fn ensure_task(hub: &Hub, task_id: &str) -> Result<(), MapError> {
    if hub
        .projections
        .lock()
        .unwrap()
        .board
        .tasks
        .contains_key(task_id)
    {
        Ok(())
    } else {
        Err((StatusCode::NOT_FOUND, Code::NotFound, "no such task".into()))
    }
}

fn require_context(hub: &Hub, agent_id: &str) -> Result<(), MapError> {
    let loaded = hub
        .projections
        .lock()
        .unwrap()
        .roster
        .agents
        .get(agent_id)
        .map(|a| a.context_loaded)
        .unwrap_or(false);
    if loaded {
        Ok(())
    } else {
        Err((
            StatusCode::PRECONDITION_REQUIRED,
            Code::ContextRequired,
            "call `warroom context` before claiming".into(),
        ))
    }
}
