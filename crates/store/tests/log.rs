//! Store invariants: gap-free seq, snapshot consistency, idempotency, chain integrity,
//! and crash safety (a `kill -9`ed writer leaves a fully present or absent last event).

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant},
};

use warroom_core::{Actor, EventType};
use warroom_store::{AppendOutcome, NewEvent, Store, event_hash};

static NEXT_DIR: AtomicU64 = AtomicU64::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!(
            "warroom-store-test-{}-{}",
            std::process::id(),
            NEXT_DIR.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        TempDir(dir)
    }
    fn db(&self) -> PathBuf {
        self.0.join("events.db")
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Deterministic xorshift, so a failing interleaving is reproducible from its seed.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

fn ev(text: &str) -> NewEvent {
    NewEvent::new(
        EventType::MessageSent,
        Actor::id("agent_a"),
        serde_json::json!({"text": text}),
    )
}

fn append(store: &mut Store, text: &str) -> i64 {
    match store.append(ev(text)).unwrap() {
        AppendOutcome::Appended(e) => e.core.seq,
        AppendOutcome::Duplicate(seq) => seq,
    }
}

/// A stand-in projection: counts events per type. Snapshots must equal this replay.
fn reduce(store: &Store, through: i64) -> BTreeMap<String, i64> {
    let mut out = BTreeMap::new();
    for e in store.range(1, through).unwrap() {
        *out.entry(e.core.ty.as_str().to_string()).or_insert(0) += 1;
    }
    out
}

#[test]
fn seq_is_strictly_increasing_and_gap_free_across_restarts() {
    let dir = TempDir::new();
    let mut rng = Rng(0x5eed_1234_abcd_9876);
    let mut expected = 1;
    for _round in 0..12 {
        let mut store = Store::open(&dir.db()).unwrap();
        let before = store.max_seq().unwrap();
        assert_eq!(
            before,
            expected - 1,
            "restart must preserve the high-water mark"
        );
        for _ in 0..(1 + rng.below(20)) {
            let seq = append(&mut store, "hello");
            assert_eq!(seq, expected);
            expected += 1;
        }
        let all = store.after(0, 10_000).unwrap();
        let seqs: Vec<i64> = all.iter().map(|e| e.core.seq).collect();
        let want: Vec<i64> = (1..expected).collect();
        assert_eq!(seqs, want);
    }
}

#[test]
fn snapshot_equals_replay_for_random_points() {
    let dir = TempDir::new();
    let mut store = Store::open(&dir.db()).unwrap();
    let mut rng = Rng(42);
    for i in 0..200 {
        append(&mut store, &format!("m{i}"));
    }
    let max = store.max_seq().unwrap();
    for _ in 0..20 {
        let n = 1 + rng.below(max as u64) as i64;
        let state = serde_json::to_value(reduce(&store, n)).unwrap();
        store.snapshot_put(n, &state).unwrap();
        let (seq, loaded) = store.snapshot_nearest(n).unwrap().unwrap();
        assert_eq!(seq, n);
        assert_eq!(loaded, state);
        assert_eq!(
            loaded,
            serde_json::to_value(reduce(&store, n)).unwrap(),
            "snapshot at {n} must equal a full replay"
        );
    }
}

#[test]
fn retrying_client_id_returns_original_seq_and_appends_nothing() {
    let dir = TempDir::new();
    let mut store = Store::open(&dir.db()).unwrap();
    let first = store.append(ev("once").with_client_id("client-1")).unwrap();
    let seq = match first {
        AppendOutcome::Appended(e) => e.core.seq,
        _ => panic!("first append must be new"),
    };
    let len = store.len().unwrap();
    for _ in 0..5 {
        match store.append(ev("once").with_client_id("client-1")).unwrap() {
            AppendOutcome::Duplicate(s) => assert_eq!(s, seq),
            AppendOutcome::Appended(_) => panic!("retry must not append"),
        }
    }
    assert_eq!(store.len().unwrap(), len);
    // A different actor with the same client id is a different request.
    let other = NewEvent::new(
        EventType::MessageSent,
        Actor::id("agent_b"),
        serde_json::json!({"text": "once"}),
    )
    .with_client_id("client-1");
    assert!(matches!(
        store.append(other).unwrap(),
        AppendOutcome::Appended(_)
    ));
}

#[test]
fn tampering_with_data_json_breaks_the_chain_at_that_seq() {
    let dir = TempDir::new();
    let mut store = Store::open(&dir.db()).unwrap();
    for i in 0..10 {
        append(&mut store, &format!("m{i}"));
    }
    assert_eq!(store.verify_chain().unwrap(), 10);
    drop(store);

    let conn = rusqlite::Connection::open(dir.db()).unwrap();
    conn.execute_batch("DROP TRIGGER events_no_update;")
        .unwrap();
    conn.execute(
        "UPDATE events SET data_json = replace(data_json, 'm4', 'mX') WHERE seq = 5",
        [],
    )
    .unwrap();
    drop(conn);

    let store = Store::open(&dir.db()).unwrap();
    let err = store.verify_chain().unwrap_err().to_string();
    assert!(err.contains("seq 5"), "got: {err}");
}

#[test]
fn kill_9_mid_write_leaves_a_complete_or_absent_last_event() {
    let dir = TempDir::new();
    {
        let mut store = Store::open(&dir.db()).unwrap();
        append(&mut store, "before");
    }
    let exe = std::env::current_exe().unwrap();
    let mut child = Command::new(exe)
        .args(["--exact", "child_append_kill9", "--nocapture"])
        .env("WARROOM_KILL9_DB", dir.db())
        .spawn()
        .unwrap();
    std::thread::sleep(Duration::from_millis(400));
    child.kill().unwrap(); // SIGKILL on Unix
    let _ = child.wait();

    let store = Store::open(&dir.db()).unwrap();
    let verified = store.verify_chain().unwrap();
    let all = store.after(0, 1_000_000).unwrap();
    assert_eq!(verified, all.len() as u64);
    assert!(!all.is_empty());
    // Every returned event parsed completely: no torn JSON, no hole before max.
    let seqs: Vec<i64> = all.iter().map(|e| e.core.seq).collect();
    assert_eq!(seqs, (1..=all.len() as i64).collect::<Vec<_>>());
}

/// Not a real test: the child half of the crash test. Appends until killed.
#[test]
fn child_append_kill9() {
    let Some(db) = std::env::var_os("WARROOM_KILL9_DB") else {
        return;
    };
    let mut store = Store::open(Path::new(&db)).unwrap();
    let mut i = 0u64;
    loop {
        store
            .append(ev(&format!("child-{i}-{}", "x".repeat(200))))
            .unwrap();
        i += 1;
    }
}

#[test]
fn verify_chain_over_100k_events_is_fast() {
    let dir = TempDir::new();
    let mut conn = rusqlite::Connection::open(dir.db()).unwrap();
    warroom_store::migrations::apply(&mut conn).unwrap();
    conn.execute_batch("BEGIN IMMEDIATE;").unwrap();
    let mut prev = vec![0u8; 32];
    for seq in 1..=100_000i64 {
        let ts_ms = 1_700_000_000_000 + seq;
        let data = format!(r#"{{"text":"event {seq}"}}"#);
        let hash = event_hash(&prev, seq, ts_ms, "message.sent", &data);
        conn.execute(
            "INSERT INTO events (seq, ts_ms, type, schema_v, actor_id, data_json, ext_json, prev_hash, hash)
             VALUES (?, ?, 'message.sent', 1, 'agent_a', ?, '{}', ?, ?)",
            rusqlite::params![seq, ts_ms, data, prev, hash],
        )
        .unwrap();
        prev = hash;
    }
    conn.execute_batch("COMMIT;").unwrap();
    drop(conn);

    let store = Store::open(&dir.db()).unwrap();
    let started = Instant::now();
    let verified = store.verify_chain().unwrap();
    let elapsed = started.elapsed();
    assert_eq!(verified, 100_000);
    assert!(
        elapsed < Duration::from_secs(2),
        "verify_chain took {elapsed:?}"
    );
}

#[test]
fn blob_store_is_content_addressed_and_private() {
    let dir = TempDir::new();
    let mut store = Store::open(&dir.db()).unwrap();
    store.set_data_dir(dir.0.join("data"));
    let meta = warroom_store::BlobMeta {
        sha: String::new(),
        size: 0,
        mime: "text/plain".into(),
        kind: "text".into(),
        encrypted: false,
        created_ms: 1,
    };
    let sha = store.blob_put(b"flag{hello}", meta).unwrap();
    assert_eq!(sha.len(), 64);
    // Same bytes, same address; the file is written once.
    let sha2 = store
        .blob_put(
            b"flag{hello}",
            warroom_store::BlobMeta {
                sha: String::new(),
                size: 0,
                mime: "text/plain".into(),
                kind: "text".into(),
                encrypted: false,
                created_ms: 2,
            },
        )
        .unwrap();
    assert_eq!(sha, sha2);
    assert_eq!(store.blob_get(&sha).unwrap(), b"flag{hello}");
    let m = store.blob_meta(&sha).unwrap().unwrap();
    assert_eq!(m.size, 11);
    assert_eq!(
        m.created_ms, 1,
        "metadata of an existing blob is not rewritten"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let path = dir
            .0
            .join("data/sessions/default/blobs")
            .join(&sha[..2])
            .join(&sha);
        let mode = std::fs::metadata(path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    assert!(store.blob_get("00").is_err(), "malformed hash is rejected");
}

#[test]
fn second_open_is_rejected_until_first_store_drops() {
    let dir = TempDir::new();
    let db = dir.db();
    let first = Store::open(&db).unwrap();
    let err = Store::open(&db).err().unwrap();
    assert!(
        err.to_string()
            .contains("database is locked by another warroom hub"),
        "unexpected error: {err:#}"
    );
    drop(first);
    let _second = Store::open(&db).unwrap();
}
