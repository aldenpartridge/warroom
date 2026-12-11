//! Daemon integration: two subscribers on one daemon both receive a room message.

use std::{
    io::{BufRead, BufReader, Write},
    net::SocketAddr,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    time::Duration,
};

use serde_json::{Value, json};
use warroom_core::{Actor, EventType, Projections};
use warroom_hub::{Config, Hub, auth::Auth, router};
use warroom_store::{NewEvent, Store};

use interprocess::{TryClone, local_socket::prelude::*};

static NEXT_DIR: AtomicU64 = AtomicU64::new(0);
const HOST: &str = "host-token-daemon-test";

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!(
            "warroom-daemon-it-{}-{}",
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

async fn start_hub(dir: &TempDir) -> (SocketAddr, Arc<Hub>) {
    let mut store = Store::open(&dir.0.join("events.db")).unwrap();
    store
        .append(NewEvent::new(
            EventType::SessionCreated,
            Actor::host(),
            json!({"session_id": "s_daemon", "scope": {"digest": "sha256:t"}, "policy": {}, "protocol_major": 1, "hub_version": "0.1.0", "started_ms": 0}),
        ))
        .unwrap();
    let cfg = Config {
        binds: vec![],
        db: dir.0.join("events.db"),
        host_token: HOST.into(),
        invite_token: "invite".into(),
        invite_uses: 8,
        session_id: "s_daemon".into(),
        scope: json!({"digest": "sha256:t"}),
        policy: json!({}),
        strict_identity: false,
        allow_loopback: true,
        session_ms: 10 * 60 * 1000,
        platform: None,
        resume: false,
        evidence_key: None,
    };
    let auth = Auth::new(HOST, "invite", 8, cfg.session_ms);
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
    tokio::spawn(async move {
        axum::serve(
            listener,
            app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await
        .unwrap();
    });
    (addr, hub)
}

/// A daemon client that reads lines on a background thread with a timeout.
struct LineClient {
    stream: interprocess::local_socket::Stream,
    rx: mpsc::Receiver<String>,
}

impl LineClient {
    fn connect(endpoint: &str) -> Self {
        #[cfg(windows)]
        let name = endpoint
            .to_ns_name::<interprocess::local_socket::GenericNamespaced>()
            .unwrap();
        #[cfg(unix)]
        let name = std::path::Path::new(endpoint)
            .to_fs_name::<interprocess::local_socket::GenericFilePath>()
            .unwrap();
        let stream = interprocess::local_socket::Stream::connect(name).unwrap();
        let reader = BufReader::new(stream.try_clone().unwrap());
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            for line in reader.lines() {
                match line {
                    Ok(line) => {
                        if tx.send(line).is_err() {
                            break;
                        }
                    }
                    Err(_) => break,
                }
            }
        });
        Self { stream, rx }
    }

    fn send(&mut self, v: Value) {
        writeln!(self.stream, "{v}").unwrap();
        self.stream.flush().unwrap();
    }

    fn next_line(&self) -> Option<String> {
        self.rx.recv_timeout(Duration::from_secs(5)).ok()
    }
}

async fn wait_for_daemon(endpoint: &str) {
    for _ in 0..100 {
        if warroom_daemon::connect(&format!("http://{endpoint}")).is_ok() {
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!("daemon did not start at {endpoint}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_subscribers_receive_one_room_message() {
    let dir = TempDir::new();
    let (addr, hub) = start_hub(&dir).await;
    let hub_url = format!("http://{addr}");
    let state = dir.0.join("daemon-state.json");
    let daemon_cfg = warroom_daemon::Config {
        hub_url: hub_url.clone(),
        token: HOST.into(),
        agent: "daemon".into(),
        state_file: Some(state),
    };
    std::thread::spawn(move || {
        let _ = warroom_daemon::run(daemon_cfg);
    });
    wait_for_daemon(&addr.to_string()).await;
    let endpoint = warroom_daemon::endpoint(&hub_url);

    let mut one = LineClient::connect(&endpoint);
    one.send(json!({"id": 1, "op": "subscribe", "args": {"since": 0, "agent": "ag_one"}}));
    assert!(one.next_line().unwrap().contains("\"subscribed\""));
    let mut two = LineClient::connect(&endpoint);
    two.send(json!({"id": 1, "op": "subscribe", "args": {"since": 0, "agent": "ag_two"}}));
    assert!(two.next_line().unwrap().contains("\"subscribed\""));

    warroom_hub::append(
        &hub,
        NewEvent::new(
            EventType::MessageSent,
            Actor::id("ag_x"),
            json!({"text": "room hello", "to": {"type": "room"}}),
        ),
    )
    .unwrap();

    for c in [&one, &two] {
        let line = c.next_line().expect("subscriber receives the room message");
        assert!(line.contains("room hello"), "{line}");
    }

    // The inbox drain is per-agent and cursor-based: reading does not lose earlier mail.
    let mut inbox = LineClient::connect(&endpoint);
    inbox.send(json!({"id": 9, "op": "inbox", "args": {"since": 0, "agent": "ag_one"}}));
    let line = inbox.next_line().unwrap();
    assert!(line.contains("\"ok\":true"), "{line}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn claim_via_daemon_socket_maps_task_arg() {
    let dir = TempDir::new();
    let (addr, hub) = start_hub(&dir).await;
    let hub_url = format!("http://{addr}");
    let agent_id = "ag_daemon_claim";
    let (token, _hash) = hub.auth.mint(
        warroom_hub::auth::TokenKind::Agent,
        Some(agent_id.to_string()),
        None,
        None,
    );
    warroom_hub::append(
        &hub,
        NewEvent::new(
            EventType::TaskCreated,
            Actor::host(),
            json!({"task_id": "T-9", "title": "claim via socket"}),
        ),
    )
    .unwrap();
    warroom_hub::append(
        &hub,
        NewEvent::new(
            EventType::AgentContextLoaded,
            Actor::id(agent_id),
            json!({"agent_id": agent_id}),
        ),
    )
    .unwrap();
    let daemon_cfg = warroom_daemon::Config {
        hub_url: hub_url.clone(),
        token,
        agent: agent_id.to_string(),
        state_file: Some(dir.0.join("daemon-claim-state.json")),
    };
    std::thread::spawn(move || {
        let _ = warroom_daemon::run(daemon_cfg);
    });
    wait_for_daemon(&addr.to_string()).await;
    let endpoint = warroom_daemon::endpoint(&hub_url);
    let mut client = LineClient::connect(&endpoint);
    client.send(json!({"id": 1, "op": "claim", "args": {"task": "T-9", "approach": "socket"}}));
    let line = client.next_line().expect("claim reply");
    assert!(line.contains("\"ok\":true"), "{line}");
}
