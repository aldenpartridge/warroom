//! Hub integration tests: auth matrix, join exhaustion, revocation, SSE resume from
//! every seq, explicit reset on an unknown cursor, rate limiting, body limits, version
//! gate, and dual-stack reachability of one hub.

use std::{
    net::SocketAddr,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use futures_util::StreamExt;
use serde_json::{Value, json};
use warroom_core::{Actor, EventType, Projections};
use warroom_hub::{Config, Hub, auth::Auth, router};
use warroom_store::{NewEvent, Store};

static NEXT_DIR: AtomicU64 = AtomicU64::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!(
            "warroom-hub-test-{}-{}",
            std::process::id(),
            NEXT_DIR.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        TempDir(dir)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const HOST: &str = "host-token-for-tests";
const INVITE: &str = "invite-token-for-tests";

struct TestHub {
    addr: SocketAddr,
    hub: Arc<Hub>,
    client: reqwest::Client,
    _dir: TempDir,
}

async fn start(invite_uses: u32, events: usize) -> TestHub {
    let dir = TempDir::new();
    let mut store = Store::open(&dir.0.join("events.db")).unwrap();
    store
        .append(NewEvent::new(
            EventType::SessionCreated,
            Actor::host(),
            json!({"session_id": "s_test", "scope": {"digest": "sha256:test"}, "policy": {}, "protocol_major": 1, "hub_version": "0.1.0", "started_ms": 0}),
        ))
        .unwrap();
    let cfg = Config {
        binds: vec![],
        db: dir.0.join("events.db"),
        host_token: HOST.into(),
        invite_token: INVITE.into(),
        invite_uses,
        session_id: "s_test".into(),
        scope: json!({"digest": "sha256:test"}),
        policy: json!({}),
        strict_identity: false,
        allow_loopback: true,
        session_ms: 10 * 60 * 1000,
        platform: None,
        resume: false,
        evidence_key: None,
    };
    let auth = Auth::new(HOST, INVITE, invite_uses, cfg.session_ms);
    let projections = {
        let events = store.after(0, 1_000_000).unwrap();
        let mut p = Projections::default();
        for e in &events {
            p.apply(&e.core);
        }
        p
    };
    let seq = store.max_seq().unwrap();
    let hub = Arc::new(Hub::new(store, &cfg, auth, projections, seq));
    for i in 0..events {
        warroom_hub::append(
            &hub,
            NewEvent::new(
                EventType::MessageSent,
                Actor::id("ag_seed"),
                json!({"text": format!("seed {i}")}),
            ),
        )
        .unwrap();
    }
    let app = router(hub.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(
            listener,
            app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await
        .unwrap();
    });
    TestHub {
        addr,
        hub,
        client: reqwest::Client::new(),
        _dir: dir,
    }
}

impl TestHub {
    fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.addr)
    }
    fn dashboard_token(&self) -> String {
        self.hub
            .auth
            .mint(warroom_hub::auth::TokenKind::Dashboard, None, None, None)
            .0
    }
    async fn join(&self) -> (String, String) {
        let res = self
            .client
            .post(self.url("/join"))
            .json(&json!({"invite": INVITE, "agent": {"name": "test-agent", "harness": "generic"}}))
            .send()
            .await
            .unwrap();
        assert_eq!(res.status(), 200, "join failed");
        let v: Value = res.json().await.unwrap();
        (
            v["agent_token"].as_str().unwrap().to_string(),
            v["agent_id"].as_str().unwrap().to_string(),
        )
    }
    async fn get(&self, path: &str, token: &str) -> reqwest::Response {
        self.client
            .get(self.url(path))
            .bearer_auth(token)
            .send()
            .await
            .unwrap()
    }
    async fn post(&self, body: Value, token: &str) -> reqwest::Response {
        self.client
            .post(self.url("/api/commands"))
            .bearer_auth(token)
            .json(&body)
            .send()
            .await
            .unwrap()
    }
}

fn envelope(kind: &str, body: Value) -> Value {
    json!({"v": 1, "id": format!("cmd-{}", warroom_core::ids::new_id("t")), "kind": kind, "body": body, "ext": {}})
}

fn message(text: &str) -> Value {
    let mut e = envelope("message.send", json!({"text": text}));
    e["intent"] = json!("inform");
    e
}

#[tokio::test]
async fn auth_matrix_over_roles_and_verbs() {
    let h = start(8, 0).await;
    let (agent_token, agent_id) = h.join().await;
    let dashboard = h.dashboard_token();

    // Host: write, host-only verbs, metrics, revoke.
    assert_eq!(h.post(message("hi"), HOST).await.status(), 202);
    assert_eq!(
        h.post(envelope("nudge.send", json!({"text": "focus"})), HOST)
            .await
            .status(),
        202
    );
    assert_eq!(h.get("/metrics", HOST).await.status(), 200);
    // Agent: write, but no host-only verb and no metrics.
    assert_eq!(
        h.post(message("hi from agent"), &agent_token)
            .await
            .status(),
        202
    );
    let nudge = h
        .post(envelope("nudge.send", json!({"text": "x"})), &agent_token)
        .await;
    assert_eq!(nudge.status(), 403);
    assert_eq!(h.get("/metrics", &agent_token).await.status(), 403);
    // Read-only roles: board yes, write no.
    for token in [&dashboard, INVITE] {
        assert_eq!(h.get("/api/board", token).await.status(), 200);
        assert_eq!(h.post(message("nope"), token).await.status(), 403);
        assert_eq!(h.get("/metrics", token).await.status(), 403);
    }
    // Revocation is host-only.
    let path = format!("/api/agents/{agent_id}");
    let res = h
        .client
        .delete(h.url(&path))
        .bearer_auth(&agent_token)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 403);
    let res = h
        .client
        .delete(h.url(&path))
        .bearer_auth(HOST)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 200);
    // The revoked token no longer authenticates.
    assert_eq!(h.get("/api/board", &agent_token).await.status(), 401);
    let roster: Value = h.get("/api/agents", HOST).await.json().await.unwrap();
    assert!(
        roster["agents"][&agent_id]["left_ms"].is_number(),
        "revocation appends agent.left: {roster}"
    );
}

#[tokio::test]
async fn join_is_exhausted_after_its_uses() {
    let h = start(2, 0).await;
    h.join().await;
    h.join().await;
    let res = h
        .client
        .post(h.url("/join"))
        .json(&json!({"invite": INVITE}))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 401);
    let v: Value = res.json().await.unwrap();
    assert_eq!(v["error"]["code"], "unauthorized");
}

#[tokio::test]
async fn version_mismatch_is_426_with_a_rebuild_message() {
    let h = start(8, 0).await;
    let res = h
        .client
        .get(h.url("/api/board"))
        .bearer_auth(HOST)
        .header("x-warroom-client", "0.1.0/2")
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 426);
    let v: Value = res.json().await.unwrap();
    assert_eq!(v["error"]["code"], "version_mismatch");
    assert!(v["error"]["message"].as_str().unwrap().contains("Rebuild"));
    // A matching protocol passes.
    let res = h
        .client
        .get(h.url("/api/board"))
        .bearer_auth(HOST)
        .header("x-warroom-client", "0.1.0/1")
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 200);
}

#[tokio::test]
async fn oversized_body_is_413() {
    let h = start(8, 0).await;
    let huge = "x".repeat(7 * 1024 * 1024);
    let res = h.post(message(&huge), HOST).await;
    assert_eq!(res.status(), 413);
}

#[tokio::test]
async fn command_rate_limit_returns_429() {
    let h = start(8, 0).await;
    let began = std::time::Instant::now();
    let statuses: Vec<u16> =
        futures_util::future::join_all((0..60).map(|i| h.post(message(&format!("m{i}")), HOST)))
            .await
            .into_iter()
            .map(|res| res.status().as_u16())
            .collect();
    let elapsed = began.elapsed().as_secs_f64();
    let accepted = statuses.iter().filter(|s| **s == 202).count();
    let rejected = statuses.iter().filter(|s| **s == 429).count();
    assert_eq!(accepted + rejected, 60, "{statuses:?}");
    // The bucket starts full (burst 40) and refills at 20/s; exact burst arithmetic
    // is unit-tested in the hub crate. Here: at least the burst passes and never
    // more than burst + refill.
    assert!(accepted >= 40, "burst is 40, accepted {accepted}");
    assert!(
        accepted as f64 <= 40.0 + elapsed * 20.0 + 1.0,
        "accepted {accepted} in {elapsed}s exceeds burst + refill"
    );
    // The join bucket (10/min) is slow enough to assert the 429 exactly: ten bad
    // joins are refused for their invite, the rest for the rate.
    let mut joins = Vec::new();
    for _ in 0..12 {
        joins.push(
            h.client
                .post(h.url("/join"))
                .json(&json!({"invite": "not-an-invite"}))
                .send()
                .await
                .unwrap()
                .status()
                .as_u16(),
        );
    }
    assert_eq!(joins[..10], [401; 10], "{joins:?}");
    assert_eq!(joins[10..], [429, 429], "{joins:?}");
}

/// Reads exactly `count` envelope ids from an SSE response, then drops it.
async fn read_ids(res: reqwest::Response, count: usize) -> Vec<i64> {
    let mut ids = Vec::new();
    if count == 0 {
        return ids;
    }
    let mut stream = res.bytes_stream();
    let mut buf = String::new();
    while ids.len() < count {
        let Some(chunk) = stream.next().await else {
            break;
        };
        buf.push_str(&String::from_utf8_lossy(&chunk.unwrap()));
        while let Some(pos) = buf.find('\n') {
            let line = buf[..pos].trim_end_matches('\r').to_string();
            buf.drain(..pos + 1);
            if let Some(id) = line.strip_prefix("id: ") {
                ids.push(id.parse().unwrap());
            }
        }
    }
    ids
}

#[tokio::test]
async fn sse_resumes_exactly_from_every_seq() {
    let h = start(8, 200).await;
    let max = h.hub.seq.load(Ordering::SeqCst);
    assert_eq!(max, 201, "session.created + 200 seeds");
    for last in 1..=max {
        let res = h
            .client
            .get(h.url("/api/events"))
            .bearer_auth(HOST)
            .header("Last-Event-ID", last.to_string())
            .send()
            .await
            .unwrap();
        assert_eq!(res.status(), 200);
        let expected: Vec<i64> = (last + 1..=max).collect();
        let got = read_ids(res, expected.len()).await;
        assert_eq!(got, expected, "resume from {last}");
    }
    // Fresh connect (no cursor) tails live events only — no backlog replay.
    let res = h
        .client
        .get(h.url("/api/events"))
        .bearer_auth(HOST)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 200);
    let mut stream = res.bytes_stream();
    let first = tokio::time::timeout(std::time::Duration::from_secs(2), stream.next())
        .await
        .expect("ready frame arrives")
        .expect("chunk")
        .unwrap();
    let text = String::from_utf8_lossy(&first);
    assert!(text.contains("event: ready"), "{text}");
    assert!(
        !text.contains("id: "),
        "no backlog on fresh connect: {text}"
    );
}

#[tokio::test]
async fn unknown_cursor_yields_explicit_reset() {
    let h = start(8, 5).await;
    let res = h
        .client
        .get(h.url("/api/events"))
        .bearer_auth(HOST)
        .header("Last-Event-ID", "999999")
        .send()
        .await
        .unwrap();
    let mut stream = res.bytes_stream();
    let mut buf = String::new();
    let mut saw_reset = None;
    while saw_reset.is_none() {
        let Some(chunk) = stream.next().await else {
            break;
        };
        buf.push_str(&String::from_utf8_lossy(&chunk.unwrap()));
        if let Some(pos) = buf.find("event: stream.reset") {
            let rest = &buf[pos..];
            if let Some(dpos) = rest.find("data: ") {
                let tail = &rest[dpos + 6..];
                if let Some(nl) = tail.find('\n') {
                    saw_reset = Some(tail[..nl].to_string());
                }
            }
        }
    }
    let data: Value = serde_json::from_str(&saw_reset.expect("stream.reset frame")).unwrap();
    assert_eq!(data["oldest_seq"], 1);
    assert_eq!(data["snapshot_seq"], 6);
}

#[tokio::test]
async fn ipv4_and_ipv6_clients_reach_one_hub() {
    let h = start(8, 3).await;
    let app = router(h.hub.clone());
    let v6 = match tokio::net::TcpListener::bind("[::1]:0").await {
        Ok(l) => l,
        Err(_) => return, // no IPv6 loopback in this environment
    };
    let addr6 = v6.local_addr().unwrap();
    let app6 = app.clone();
    tokio::spawn(async move {
        axum::serve(v6, app6.into_make_service_with_connect_info::<SocketAddr>())
            .await
            .unwrap();
    });
    let v4 = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr4 = v4.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(v4, app.into_make_service_with_connect_info::<SocketAddr>())
            .await
            .unwrap();
    });
    let c = reqwest::Client::new();
    let a: Value = c
        .get(format!("http://{addr4}/healthz"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let b: Value = c
        .get(format!("http://{addr6}/healthz"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(a["seq"], b["seq"], "both families see the same session");
    assert_eq!(a["seq"], 4);
}

#[tokio::test]
async fn keep_alive_and_stream_cap() {
    let h = start(8, 0).await;
    // Four concurrent streams for one token are allowed, the fifth is 429.
    let mut held = Vec::new();
    for _ in 0..warroom_hub::MAX_SSE_PER_TOKEN {
        let res = h
            .client
            .get(h.url("/api/events"))
            .bearer_auth(HOST)
            .send()
            .await
            .unwrap();
        assert_eq!(res.status(), 200);
        held.push(res);
    }
    let res = h
        .client
        .get(h.url("/api/events"))
        .bearer_auth(HOST)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 429);
    drop(held);
    // After the streams are dropped the slot is free again (the guard is exact).
    tokio::time::sleep(Duration::from_millis(50)).await;
    let res = h
        .client
        .get(h.url("/api/events"))
        .bearer_auth(HOST)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 200);
}

#[tokio::test]
async fn history_mode_is_read_only_and_audited() {
    let h = start(8, 5).await;
    // A write carrying the replay marker is refused.
    let res = h
        .client
        .post(h.url("/api/commands"))
        .bearer_auth(HOST)
        .header("x-warroom-replay", "3")
        .json(&message("should not land"))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 400);
    // Reading history appends an audit event.
    let before = h.hub.seq.load(Ordering::SeqCst);
    let snap: Value = h
        .get("/api/snapshot?through=2", HOST)
        .await
        .json()
        .await
        .unwrap();
    assert_eq!(snap["through_seq"], 2);
    assert_eq!(snap["history"], true);
    let after = h.hub.seq.load(Ordering::SeqCst);
    assert_eq!(after, before + 1, "audit.replay_opened is appended");
    let last: Value = h
        .get("/api/events/range?after=6&through=7", HOST)
        .await
        .json()
        .await
        .unwrap();
    assert_eq!(last["events"][0]["type"], "audit.replay_opened");
}

#[tokio::test]
async fn extreme_range_cursor_does_not_panic_or_poison_the_store() {
    let h = start(8, 0).await;
    let res = h
        .get("/api/events/range?after=9223372036854775807", HOST)
        .await;
    assert_eq!(res.status(), 200);
    let v: Value = res.json().await.unwrap();
    assert_eq!(v["events"].as_array().unwrap().len(), 0);
    // The store mutex must still be usable after the extreme cursor.
    let res = h.get("/api/board", HOST).await;
    assert_eq!(res.status(), 200);
}

#[tokio::test]
async fn dashboard_is_served_with_a_strict_csp() {
    let h = start(8, 0).await;
    let res = h.client.get(h.url("/")).send().await.unwrap();
    assert_eq!(res.status(), 200);
    let csp = res
        .headers()
        .get("content-security-policy")
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    assert!(csp.contains("script-src 'self'"), "{csp}");
    assert!(!csp.contains("unsafe-inline"), "{csp}");
    let body = res.text().await.unwrap();
    assert!(body.contains("warroom"));
    let js = h.client.get(h.url("/assets/app.js")).send().await.unwrap();
    assert_eq!(js.status(), 200);
    assert!(
        js.headers()
            .get("content-type")
            .unwrap()
            .to_str()
            .unwrap()
            .contains("javascript")
    );
    // Path traversal never reaches an embedded asset.
    let bad = h
        .client
        .get(h.url("/assets/../Cargo.toml"))
        .send()
        .await
        .unwrap();
    assert_eq!(bad.status(), 404);
}

#[tokio::test]
async fn killswitch_blocks_a_platform_submit_before_the_adapter() {
    let h = start(8, 0).await;
    assert_eq!(
        h.post(
            envelope("killswitch", json!({"platform": "ctfd", "enabled": true})),
            HOST
        )
        .await
        .status(),
        202
    );
    let res = h
        .client
        .post(h.url("/api/platform/submit"))
        .bearer_auth(HOST)
        .json(&json!({"task_id": "T-1", "ext_id": "7", "flag": "flag{x}", "confirm": true}))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 423);
    let v: Value = res.json().await.unwrap();
    assert_eq!(v["error"]["code"], "killswitch");
    // An agent can never reach the platform endpoints.
    let res = h
        .client
        .post(h.url("/api/platform/sync"))
        .bearer_auth(INVITE)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 403);
}

#[tokio::test]
async fn evidence_is_encrypted_and_reveal_is_host_only() {
    let h = start(8, 0).await;
    let (agent, _agent_id) = h.join().await;
    // Context is required before attaching evidence.
    assert_eq!(
        h.post(
            envelope("context.loaded", json!({"protocol_version": "1"})),
            &agent
        )
        .await
        .status(),
        202
    );
    assert_eq!(
        h.post(
            envelope("task.created", json!({"task_id": "T-1", "title": "flag"})),
            HOST
        )
        .await
        .status(),
        202
    );
    // 1. The flag is uploaded as base64 and encrypted at rest.
    let res = h
        .client
        .post(h.url("/api/evidence"))
        .bearer_auth(&agent)
        .json(&json!({
            "task_id": "T-1",
            "kind": "flag",
            "mime": "text/plain",
            "data_base64": "ZmxhZ3tzZWNyZXR9",
            "sources": [{"url": "https://chal.example"}]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 201);
    let body: Value = res.json().await.unwrap();
    let evidence_id = body["evidence_id"].as_str().unwrap().to_string();
    let sha = body["sha256"].as_str().unwrap().to_string();
    // The stored blob is ciphertext: the plaintext is not on disk.
    let blob = h.hub.store.lock().unwrap().blob_get(&sha).unwrap();
    assert!(!String::from_utf8_lossy(&blob).contains("flag{secret}"));
    // Nor is it in any API projection.
    let snap: Value = h.get("/api/snapshot", HOST).await.json().await.unwrap();
    assert!(
        !snap.to_string().contains("flag{secret}"),
        "the log never carries plaintext"
    );
    assert_eq!(
        snap["state"]["evidence"]["items"][&evidence_id]["kind"],
        "flag"
    );

    // 2. Metadata is readable by a peer; the plaintext is not.
    let meta: Value = h
        .get(&format!("/api/evidence/{evidence_id}"), &agent)
        .await
        .json()
        .await
        .unwrap();
    assert!(meta.get("plaintext_base64").is_none());
    let denied = h
        .get(&format!("/api/evidence/{evidence_id}?reveal=flag"), &agent)
        .await;
    assert_eq!(denied.status(), 403);

    // 3. The host reveals it, and the reveal is audited first.
    let before = h.hub.seq.load(Ordering::SeqCst);
    let revealed: Value = h
        .get(&format!("/api/evidence/{evidence_id}?reveal=flag"), HOST)
        .await
        .json()
        .await
        .unwrap();
    let plain = String::from_utf8(
        base64::Engine::decode(
            &base64::engine::general_purpose::STANDARD,
            revealed["plaintext_base64"].as_str().unwrap(),
        )
        .unwrap(),
    )
    .unwrap();
    assert_eq!(plain, "flag{secret}");
    assert_eq!(h.hub.seq.load(Ordering::SeqCst), before + 1);
    let last: Value = h
        .get(
            &format!("/api/events/range?after={before}&through={}", before + 1),
            HOST,
        )
        .await
        .json()
        .await
        .unwrap();
    assert_eq!(last["events"][0]["type"], "evidence.revealed");
}

#[tokio::test]
async fn evidence_rejects_unknown_kinds_and_bad_images() {
    let h = start(8, 0).await;
    let (agent, _) = h.join().await;
    h.post(envelope("context.loaded", json!({})), &agent).await;
    h.post(
        envelope("task.created", json!({"task_id": "T-1", "title": "x"})),
        HOST,
    )
    .await;
    for body in [
        json!({"task_id": "T-1", "kind": "malware", "mime": "x", "data_base64": "aGk="}),
        json!({"task_id": "T-1", "kind": "screenshot", "mime": "image/png", "data_base64": "aGk="}),
        json!({"task_id": "T-1", "kind": "flag", "mime": "text/plain", "data_base64": "%%%"}),
        json!({"task_id": "T-404", "kind": "flag", "mime": "text/plain", "data_base64": "aGk="}),
    ] {
        let res = h
            .client
            .post(h.url("/api/evidence"))
            .bearer_auth(&agent)
            .json(&body)
            .send()
            .await
            .unwrap();
        assert!(res.status().is_client_error(), "{body} -> {}", res.status());
    }
}

#[tokio::test]
async fn operator_token_chats_room_only() {
    let h = start(8, 0).await;
    let (agent_token, agent_id) = h.join().await;

    // Host mints a named operator token.
    let res = h
        .client
        .post(h.url("/api/operators"))
        .bearer_auth(HOST)
        .json(&json!({"name": "alice-op"}))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 201);
    let minted: Value = res.json().await.unwrap();
    let operator_id = minted["operator_id"].as_str().unwrap().to_string();
    assert!(operator_id.starts_with("op_"), "{operator_id}");
    let operator_token = minted["token"].as_str().unwrap().to_string();
    assert!(!operator_token.is_empty());

    // Mint validation and non-host minters.
    let res = h
        .client
        .post(h.url("/api/operators"))
        .bearer_auth(HOST)
        .json(&json!({"name": ""}))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 400);
    let res = h
        .client
        .post(h.url("/api/operators"))
        .bearer_auth(HOST)
        .json(&json!({"name": "a".repeat(65)}))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 400);
    let res = h
        .client
        .post(h.url("/api/operators"))
        .bearer_auth(&agent_token)
        .json(&json!({"name": "bob"}))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 403);
    let res = h
        .client
        .post(h.url("/api/operators"))
        .json(&json!({"name": "bob"}))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 401);

    // Operator chat in the operators thread works and carries from_name.
    let mut chat = message("hello operators");
    chat["thread"] = json!("operators");
    assert_eq!(h.post(chat, &operator_token).await.status(), 202);
    let range: Value = h
        .get("/api/events/range?after=0", HOST)
        .await
        .json()
        .await
        .unwrap();
    let ev = range["events"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["type"] == "message.sent" && e["data"]["text"] == "hello operators")
        .expect("operator message event");
    assert_eq!(ev["data"]["from"], operator_id.as_str());
    assert_eq!(ev["data"]["from_name"], "alice-op");
    assert_eq!(ev["data"]["thread"], "operators");

    // Operator may not use non-chat verbs.
    assert_eq!(
        h.post(
            envelope("task.claim", json!({"task_id": "T-1"})),
            &operator_token
        )
        .await
        .status(),
        403
    );
    assert_eq!(
        h.post(
            envelope("nudge.send", json!({"text": "x"})),
            &operator_token
        )
        .await
        .status(),
        403
    );

    // Operator chat outside the operators thread is refused.
    let mut wrong = message("wrong room");
    wrong["thread"] = json!("room");
    assert_eq!(h.post(wrong, &operator_token).await.status(), 400);

    // Operator may DM one agent directly (no operators thread needed).
    let mut dm = message("status?");
    dm["to"] = json!({"type": "agent", "id": agent_id.as_str()});
    assert_eq!(h.post(dm, &operator_token).await.status(), 202);

    // Snapshot identifies the caller for the dashboard.
    let snap: Value = h
        .get("/api/snapshot", &operator_token)
        .await
        .json()
        .await
        .unwrap();
    assert_eq!(snap["me"]["kind"], "operator");
    assert_eq!(snap["me"]["id"], operator_id.as_str());
    assert_eq!(snap["me"]["name"], "alice-op");

    // Operator can read the board.
    assert_eq!(h.get("/api/board", &operator_token).await.status(), 200);

    // But cannot reveal evidence, and cannot upload it either.
    assert_eq!(
        h.post(
            envelope("task.created", json!({"task_id": "T-1", "title": "flag"})),
            HOST
        )
        .await
        .status(),
        202
    );
    let res = h
        .client
        .post(h.url("/api/evidence"))
        .bearer_auth(HOST)
        .json(&json!({"task_id": "T-1", "kind": "flag", "mime": "text/plain", "data_base64": "ZmxhZ3tzZWNyZXR9"}))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 201);
    let uploaded: Value = res.json().await.unwrap();
    let evidence_id = uploaded["evidence_id"].as_str().unwrap().to_string();
    let denied = h
        .get(
            &format!("/api/evidence/{evidence_id}?reveal=flag"),
            &operator_token,
        )
        .await;
    assert_eq!(denied.status(), 403);
    let up = h
        .client
        .post(h.url("/api/evidence"))
        .bearer_auth(&operator_token)
        .json(
            &json!({"task_id": "T-1", "kind": "flag", "mime": "text/plain", "data_base64": "aGk="}),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(up.status(), 403);
}

#[tokio::test]
async fn resume_restores_tokens_and_evidence_key() {
    use warroom_hub::auth::Role;
    let dir = TempDir::new();
    let db = dir.0.join("events.db");
    let key = warroom_hub::auth::hash_token("warroom-evidence-v1:host-token-for-tests");
    let make_cfg = |resume: bool, host: &str| Config {
        binds: vec![],
        db: db.clone(),
        host_token: host.into(),
        invite_token: INVITE.into(),
        invite_uses: 8,
        session_id: "s_test".into(),
        scope: json!({"digest": "sha256:test"}),
        policy: json!({}),
        strict_identity: false,
        allow_loopback: true,
        session_ms: 10 * 60 * 1000,
        platform: None,
        resume,
        evidence_key: Some(key),
    };
    let (agent_token, agent_id, operator_token, operator_id, evidence_id) = {
        let mut store = Store::open(&db).unwrap();
        store
            .append(NewEvent::new(
                EventType::SessionCreated,
                Actor::host(),
                json!({"session_id": "s_test", "scope": {"digest": "sha256:test"}, "policy": {}, "protocol_major": 1, "hub_version": "0.1.0", "started_ms": 0}),
            ))
            .unwrap();
        store
            .session_put(
                "s_test",
                &json!({"digest": "sha256:test"}),
                &json!({}),
                1,
                "0.1.0",
            )
            .unwrap();
        let cfg = make_cfg(false, HOST);
        let auth = warroom_hub::build_auth(&store, &cfg).unwrap();
        let projections = {
            let events = store.after(0, 1_000_000).unwrap();
            let mut p = Projections::default();
            for e in &events {
                p.apply(&e.core);
            }
            p
        };
        let seq = store.max_seq().unwrap();
        let hub = Arc::new(Hub::new(store, &cfg, auth, projections, seq));
        let app = router(hub.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = tokio::spawn(async move {
            axum::serve(
                listener,
                app.into_make_service_with_connect_info::<SocketAddr>(),
            )
            .await
            .unwrap();
        });
        let client = reqwest::Client::new();
        let url = |p: &str| format!("http://{addr}{p}");
        let joined: Value = client
            .post(url("/join"))
            .json(&json!({"invite": INVITE, "agent": {"name": "test-agent", "harness": "generic"}}))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let agent_token = joined["agent_token"].as_str().unwrap().to_string();
        let agent_id = joined["agent_id"].as_str().unwrap().to_string();
        let ctx = client
            .post(url("/api/commands"))
            .bearer_auth(&agent_token)
            .json(&envelope(
                "context.loaded",
                json!({"protocol_version": "1"}),
            ))
            .send()
            .await
            .unwrap();
        assert_eq!(ctx.status(), 202);
        let task = client
            .post(url("/api/commands"))
            .bearer_auth(HOST)
            .json(&envelope(
                "task.created",
                json!({"task_id": "T-1", "title": "flag"}),
            ))
            .send()
            .await
            .unwrap();
        assert_eq!(task.status(), 202);
        let op: Value = client
            .post(url("/api/operators"))
            .bearer_auth(HOST)
            .json(&json!({"name": "alice-op"}))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let operator_token = op["token"].as_str().unwrap().to_string();
        let operator_id = op["operator_id"].as_str().unwrap().to_string();
        let up: Value = client
            .post(url("/api/evidence"))
            .bearer_auth(HOST)
            .json(&json!({
                "task_id": "T-1",
                "kind": "flag",
                "mime": "text/plain",
                "data_base64": base64::Engine::encode(
                    &base64::engine::general_purpose::STANDARD,
                    b"flag{resume-canary}"
                ),
                "sources": []
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let evidence_id = up["evidence_id"].as_str().unwrap().to_string();
        handle.abort();
        let _ = handle.await;
        (
            agent_token,
            agent_id,
            operator_token,
            operator_id,
            evidence_id,
        )
    };
    // hub2 resumes the same log: tokens and the evidence key survive restart.
    let store2 = Store::open(&db).unwrap();
    let cfg2 = make_cfg(true, HOST);
    let auth2 = warroom_hub::build_auth(&store2, &cfg2).unwrap();
    assert_eq!(
        auth2.role_for(&agent_token),
        Some(Role::Agent {
            agent_id: agent_id.clone()
        })
    );
    assert_eq!(
        auth2.role_for(&operator_token),
        Some(Role::Operator {
            id: operator_id.clone()
        })
    );
    assert_eq!(auth2.role_for(HOST), Some(Role::Host));
    let cfg_wrong = make_cfg(true, "wrong-host-token");
    let err = warroom_hub::build_auth(&store2, &cfg_wrong).err().unwrap();
    assert!(
        err.to_string().contains("refusing to resume"),
        "unexpected error: {err:#}"
    );
    let projections2 = {
        let events = store2.after(0, 1_000_000).unwrap();
        let mut p = Projections::default();
        for e in &events {
            p.apply(&e.core);
        }
        p
    };
    let seq2 = store2.max_seq().unwrap();
    let hub2 = Arc::new(Hub::new(store2, &cfg2, auth2, projections2, seq2));
    let app2 = router(hub2);
    let listener2 = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr2 = listener2.local_addr().unwrap();
    let handle2 = tokio::spawn(async move {
        axum::serve(
            listener2,
            app2.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await
        .unwrap();
    });
    let revealed: Value = reqwest::Client::new()
        .get(format!(
            "http://{addr2}/api/evidence/{evidence_id}?reveal=flag"
        ))
        .bearer_auth(HOST)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let plain = String::from_utf8(
        base64::Engine::decode(
            &base64::engine::general_purpose::STANDARD,
            revealed["plaintext_base64"].as_str().unwrap(),
        )
        .unwrap(),
    )
    .unwrap();
    assert_eq!(plain, "flag{resume-canary}");
    handle2.abort();
    let _ = handle2.await;
}

#[tokio::test]
async fn proposal_answer_never_touches_the_log_in_plaintext() {
    let h = start(8, 0).await;
    let (agent, _agent_id) = h.join().await;
    assert_eq!(
        h.post(envelope("context.loaded", json!({})), &agent)
            .await
            .status(),
        202
    );
    assert_eq!(
        h.post(
            envelope("task.created", json!({"task_id": "T-1", "title": "flag"})),
            HOST
        )
        .await
        .status(),
        202
    );
    let up = h
        .client
        .post(h.url("/api/evidence"))
        .bearer_auth(&agent)
        .json(&json!({
            "task_id": "T-1",
            "kind": "proposal",
            "mime": "text/plain",
            "data_base64": base64::Engine::encode(
                &base64::engine::general_purpose::STANDARD,
                b"flag{canary-secret}"
            ),
            "sources": []
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(up.status(), 201);
    let evidence_id = up.json::<Value>().await.unwrap()["evidence_id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(
        h.post(
            envelope(
                "task.propose",
                json!({"task_id": "T-1", "evidence_id": evidence_id, "why": "because", "confidence": "high"})
            ),
            &agent
        )
        .await
        .status(),
        202
    );
    let range = h.get("/api/events/range?after=0", HOST).await;
    let range_body = range.text().await.unwrap();
    assert!(
        !range_body.contains("canary-secret"),
        "proposal plaintext leaked into the log: {range_body}"
    );
    let snap: Value = h.get("/api/snapshot", HOST).await.json().await.unwrap();
    let proposed = &snap["state"]["board"]["tasks"]["T-1"]["proposed"];
    assert_eq!(proposed["evidence_id"], evidence_id.as_str());
    assert!(
        proposed.get("answer").is_none(),
        "no plaintext answer field: {proposed}"
    );
    let (peer, _peer_id) = h.join().await;
    assert_eq!(
        h.get(&format!("/api/evidence/{evidence_id}?reveal=flag"), &peer)
            .await
            .status(),
        403
    );
    let revealed: Value = h
        .get(&format!("/api/evidence/{evidence_id}?reveal=flag"), HOST)
        .await
        .json()
        .await
        .unwrap();
    let plain = String::from_utf8(
        base64::Engine::decode(
            &base64::engine::general_purpose::STANDARD,
            revealed["plaintext_base64"].as_str().unwrap(),
        )
        .unwrap(),
    )
    .unwrap();
    assert_eq!(plain, "flag{canary-secret}");
    assert_eq!(
        h.post(
            envelope(
                "task.review",
                json!({"task_id": "T-1", "verdict": "confirmed"})
            ),
            HOST
        )
        .await
        .status(),
        202
    );
    let snap: Value = h.get("/api/snapshot", HOST).await.json().await.unwrap();
    let proposed = &snap["state"]["board"]["tasks"]["T-1"]["proposed"];
    assert_eq!(proposed["verdict"], "confirmed");
    assert_eq!(proposed["evidence_id"], evidence_id.as_str());
}

#[tokio::test]
async fn claim_cas_conflict_renewal_and_expiry_sweep() {
    let h = start(8, 0).await;
    let (a, a_id) = h.join().await;
    let (b, _b_id) = h.join().await;
    for token in [&a, &b] {
        assert_eq!(
            h.post(envelope("context.loaded", json!({})), token)
                .await
                .status(),
            202
        );
    }
    assert_eq!(
        h.post(
            envelope("task.created", json!({"task_id": "T-1", "title": "x"})),
            HOST
        )
        .await
        .status(),
        202
    );
    let claim = |approach: &'static str| {
        envelope(
            "task.claim",
            json!({"task_id": "T-1", "approach": approach}),
        )
    };
    assert_eq!(h.post(claim("x"), &a).await.status(), 202);
    let snap: Value = h.get("/api/snapshot", HOST).await.json().await.unwrap();
    let claims = &snap["state"]["board"]["tasks"]["T-1"]["claims"];
    let x_claim_id = claims[0]["claim_id"].as_str().unwrap().to_string();
    // Same approach by another agent: 409 naming the holder.
    let conflict = h.post(claim("x"), &b).await;
    assert_eq!(conflict.status(), 409);
    assert!(conflict.text().await.unwrap().contains(&a_id));
    assert_eq!(h.post(claim("y"), &b).await.status(), 202);
    // Stale CAS version: 409.
    let stale = h
        .post(
            envelope(
                "task.claim",
                json!({"task_id": "T-1", "approach": "y", "task_version": 999}),
            ),
            &b,
        )
        .await;
    assert_eq!(stale.status(), 409);
    assert!(stale.text().await.unwrap().contains("task changed"));
    // Renewal reuses the claim id; no duplicate claim rows.
    assert_eq!(h.post(claim("x"), &a).await.status(), 202);
    let snap: Value = h.get("/api/snapshot", HOST).await.json().await.unwrap();
    let claims = snap["state"]["board"]["tasks"]["T-1"]["claims"]
        .as_array()
        .unwrap();
    assert_eq!(claims.len(), 2);
    assert!(
        claims
            .iter()
            .any(|c| c["claim_id"] == x_claim_id && c["approach"] == "x")
    );
    // A claim already past expiry is swept into task.claim_expired.
    assert_eq!(
        h.post(
            envelope(
                "task.claim",
                json!({"task_id": "T-1", "approach": "z", "expires_ms": 1})
            ),
            &a
        )
        .await
        .status(),
        202
    );
    assert!(warroom_hub::sweep_claim_expiry(&h.hub) >= 1);
    let snap: Value = h.get("/api/snapshot", HOST).await.json().await.unwrap();
    let claims = snap["state"]["board"]["tasks"]["T-1"]["claims"]
        .as_array()
        .unwrap();
    assert!(
        claims.iter().all(|c| c["approach"] != "z"),
        "expired claim swept: {claims:?}"
    );
    let range = h
        .get("/api/events/range?after=0", HOST)
        .await
        .text()
        .await
        .unwrap();
    assert!(
        range.contains("task.claim_expired"),
        "expiry in feed: {range}"
    );
    // Solved tasks refuse new claims.
    assert_eq!(
        h.post(
            envelope(
                "task.solve",
                json!({"task_id": "T-1", "flag": "flag{done}"})
            ),
            &a
        )
        .await
        .status(),
        202
    );
    let late = h.post(claim("w"), &b).await;
    assert_eq!(late.status(), 409);
    assert!(late.text().await.unwrap().contains("task already solved"));
}

#[tokio::test]
async fn parallel_claims_same_approach_exactly_one_wins() {
    let h = start(16, 0).await;
    let mut agents = Vec::new();
    for _ in 0..8 {
        let (token, _id) = h.join().await;
        assert_eq!(
            h.post(envelope("context.loaded", json!({})), &token)
                .await
                .status(),
            202
        );
        agents.push(token);
    }
    assert_eq!(
        h.post(
            envelope("task.created", json!({"task_id": "T-1", "title": "race"})),
            HOST
        )
        .await
        .status(),
        202
    );
    let attempts = agents.iter().map(|token| {
        h.post(
            envelope("task.claim", json!({"task_id": "T-1", "approach": "race"})),
            token,
        )
    });
    let results = futures_util::future::join_all(attempts).await;
    let wins = results.iter().filter(|r| r.status() == 202).count();
    assert_eq!(wins, 1, "exactly one parallel claim may win, got {wins}");
    let snap: Value = h.get("/api/snapshot", HOST).await.json().await.unwrap();
    assert_eq!(
        snap["state"]["board"]["tasks"]["T-1"]["claims"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

#[tokio::test]
async fn status_detail_reaches_roster() {
    let h = start(8, 0).await;
    let (agent, agent_id) = h.join().await;
    let res = h
        .post(
            envelope(
                "status",
                json!({"state": "working", "detail": "scanning /admin routes"}),
            ),
            &agent,
        )
        .await;
    assert_eq!(res.status(), 202);
    let snap: Value = h.get("/api/snapshot", HOST).await.json().await.unwrap();
    let a = &snap["state"]["roster"]["agents"][&agent_id];
    assert_eq!(a["status"], "working");
    assert_eq!(a["status_detail"], "scanning /admin routes");
}

#[tokio::test]
async fn join_records_sandbox_profile_in_roster() {
    let h = start(8, 0).await;
    let joined: Value = h
        .client
        .post(h.url("/join"))
        .json(&json!({
            "invite": INVITE,
            "agent": {"name": "sandboxed", "harness": "generic", "sandbox_profile": "docker"}
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let agent_id = joined["agent_id"].as_str().unwrap();
    let snap: Value = h.get("/api/snapshot", HOST).await.json().await.unwrap();
    assert_eq!(
        snap["state"]["roster"]["agents"][agent_id]["sandbox_profile"],
        "docker"
    );
    // No profile: null in the roster.
    let (_plain, plain_id) = h.join().await;
    let snap: Value = h.get("/api/snapshot", HOST).await.json().await.unwrap();
    assert!(
        snap["state"]["roster"]["agents"][&plain_id]["sandbox_profile"].is_null(),
        "unsandboxed join records no profile"
    );
    // Overlong profile: rejected before the invite is spent.
    let long = "x".repeat(65);
    let res = h
        .client
        .post(h.url("/join"))
        .json(&json!({
            "invite": INVITE,
            "agent": {"name": "too-long", "sandbox_profile": long}
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 400);
    assert!(
        res.text()
            .await
            .unwrap()
            .contains("sandbox_profile too long")
    );
}
