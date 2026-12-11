#![forbid(unsafe_code)]
//! Append-only SQLite event log. The log is the system of record: every append is
//! committed before the hub fans it out, and every projection is derived from it.
//!
//! Durability shape (architecture §5.1): one writer, `BEGIN IMMEDIATE`, seq assigned
//! inside the transaction, hash chained to the previous row, then COMMIT. Readers only
//! ever see committed rows, so a published event is always durable.

pub mod migrations;

use std::{
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use warroom_core::{Actor, EventCore, EventEnvelope, EventType, ids::now_ms};

/// Bytes in a SHA-256 digest.
pub const HASH_LEN: usize = 32;
pub const MAX_IMAGE_BYTES: u64 = 5 * 1024 * 1024;
pub const MAX_TEXT_BYTES: u64 = 1024 * 1024;
pub const MAX_SESSION_BYTES: u64 = 500 * 1024 * 1024;

/// One event to append. `client_id` makes the append idempotent per actor.
#[derive(Debug, Clone)]
pub struct NewEvent {
    pub ty: EventType,
    pub actor: Actor,
    pub data: serde_json::Value,
    pub ext: serde_json::Value,
    pub client_id: Option<String>,
}

impl NewEvent {
    pub fn new(ty: EventType, actor: Actor, data: serde_json::Value) -> Self {
        Self {
            ty,
            actor,
            data,
            ext: serde_json::Value::Object(Default::default()),
            client_id: None,
        }
    }

    pub fn with_ext(mut self, ext: serde_json::Value) -> Self {
        self.ext = ext;
        self
    }

    pub fn with_client_id(mut self, client_id: impl Into<String>) -> Self {
        self.client_id = Some(client_id.into());
        self
    }
}

/// Result of an append: a new durable event, or the seq of an earlier one with the
/// same `client_id` (a retry is a no-op, never a second event).
#[derive(Debug, Clone)]
pub enum AppendOutcome {
    Appended(EventEnvelope),
    Duplicate(i64),
}

/// Evidence metadata; the bytes live in the content-addressed blob file.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BlobMeta {
    pub sha: String,
    pub size: u64,
    pub mime: String,
    pub kind: String,
    pub encrypted: bool,
    pub created_ms: i64,
}

pub struct Store {
    conn: Connection,
    data_dir: PathBuf,
    // Dedicated connection holding BEGIN EXCLUSIVE on `<db>.lock` for the Store
    // lifetime: a second hub on the same log fails fast instead of orphaning it.
    _lock: Option<Connection>,
}

impl Store {
    /// Opens (creating if needed) the log at `path`. Blobs live under the same
    /// directory's `sessions/` tree unless [`Store::set_data_dir`] moves them.
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(dir) = path.parent()
            && !dir.as_os_str().is_empty()
        {
            fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
        }
        let lock = if path.as_os_str() == ":memory:" {
            None
        } else {
            let mut lock_os = path.as_os_str().to_os_string();
            lock_os.push(".lock");
            let lock_path = PathBuf::from(lock_os);
            let lock_conn = Connection::open(&lock_path)
                .with_context(|| format!("creating lock file {}", lock_path.display()))?;
            lock_conn
                .execute_batch("BEGIN EXCLUSIVE")
                .map_err(|e| anyhow::anyhow!("database is locked by another warroom hub: {e}"))?;
            Some(lock_conn)
        };
        let mut conn = Connection::open(path)?;
        configure(&conn)?;
        migrations::apply(&mut conn)?;
        let data_dir = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."))
            .to_path_buf();
        Ok(Self {
            conn,
            data_dir,
            _lock: lock,
        })
    }

    /// Opens an existing log read-only, without taking the writer lock.
    /// For concurrent readers (archive) while a hub owns the log.
    pub fn open_readonly(path: &Path) -> Result<Self> {
        let conn = Connection::open_with_flags(
            path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        conn.busy_timeout(std::time::Duration::from_millis(5000))?;
        let data_dir = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."))
            .to_path_buf();
        Ok(Self {
            conn,
            data_dir,
            _lock: None,
        })
    }

    /// Opens an in-memory log (tests and the conformance suite).
    pub fn open_in_memory() -> Result<Self> {
        let mut conn = Connection::open_in_memory()?;
        configure(&conn)?;
        migrations::apply(&mut conn)?;
        Ok(Self {
            conn,
            data_dir: std::env::temp_dir().join("warroom-memory"),
            _lock: None,
        })
    }

    pub fn set_data_dir(&mut self, dir: impl Into<PathBuf>) {
        self.data_dir = dir.into();
    }

    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    /// Appends one event atomically. Idempotent per `(actor, client_id)`.
    pub fn append(&mut self, ev: NewEvent) -> Result<AppendOutcome> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let actor = ev.actor.as_str().to_string();
        if let Some(client_id) = &ev.client_id {
            let existing: Option<i64> = tx
                .query_row(
                    "SELECT seq FROM idempotency WHERE agent_id = ? AND client_id = ?",
                    params![actor, client_id],
                    |r| r.get(0),
                )
                .optional()?;
            if let Some(seq) = existing {
                return Ok(AppendOutcome::Duplicate(seq));
            }
        }

        let ts_ms = now_ms();
        let prev_hash: Vec<u8> = tx
            .query_row(
                "SELECT hash FROM events ORDER BY seq DESC LIMIT 1",
                [],
                |r| r.get(0),
            )
            .optional()?
            .unwrap_or_else(|| vec![0u8; HASH_LEN]);
        if prev_hash.len() != HASH_LEN {
            bail!("corrupt log: previous hash is not {HASH_LEN} bytes");
        }
        let seq: i64 = tx.query_row("SELECT coalesce(max(seq), 0) + 1 FROM events", [], |r| {
            r.get(0)
        })?;
        let data_json = serde_json::to_string(&ev.data)?;
        let ext_json = serde_json::to_string(&ev.ext)?;
        let hash = event_hash(&prev_hash, seq, ts_ms, ev.ty.as_str(), &data_json);

        tx.execute(
            "INSERT INTO events (seq, ts_ms, type, schema_v, actor_id, data_json, ext_json, prev_hash, hash)
             VALUES (?, ?, ?, 1, ?, ?, ?, ?, ?)",
            params![seq, ts_ms, ev.ty.as_str(), actor, data_json, ext_json, prev_hash, hash],
        )?;
        if let Some(client_id) = &ev.client_id {
            tx.execute(
                "INSERT INTO idempotency (agent_id, client_id, seq, created_ms) VALUES (?, ?, ?, ?)",
                params![actor, client_id, seq, ts_ms],
            )?;
        }
        tx.commit()?;
        Ok(AppendOutcome::Appended(EventEnvelope {
            core: EventCore {
                seq,
                ts_ms,
                ty: ev.ty,
                actor: ev.actor,
                data: ev.data,
            },
            ext: ev.ext,
        }))
    }

    /// Events with `seq > after`, oldest first, bounded.
    pub fn after(&self, after: i64, limit: usize) -> Result<Vec<EventEnvelope>> {
        let mut stmt = self.conn.prepare(
            "SELECT seq, ts_ms, type, actor_id, data_json, ext_json FROM events
             WHERE seq > ? ORDER BY seq LIMIT ?",
        )?;
        let rows = stmt.query_map(params![after, limit as i64], row_to_envelope)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    /// Events with `from <= seq <= to`, oldest first.
    pub fn range(&self, from: i64, to: i64) -> Result<Vec<EventEnvelope>> {
        let mut stmt = self.conn.prepare(
            "SELECT seq, ts_ms, type, actor_id, data_json, ext_json FROM events
             WHERE seq >= ? AND seq <= ? ORDER BY seq",
        )?;
        let rows = stmt.query_map(params![from, to], row_to_envelope)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn max_seq(&self) -> Result<i64> {
        Ok(self
            .conn
            .query_row("SELECT coalesce(max(seq), 0) FROM events", [], |r| r.get(0))?)
    }

    pub fn len(&self) -> Result<i64> {
        Ok(self
            .conn
            .query_row("SELECT count(*) FROM events", [], |r| r.get(0))?)
    }

    pub fn is_empty(&self) -> Result<bool> {
        Ok(self.len()? == 0)
    }

    /// Recomputes every hash and every link. Returns the number of verified events.
    pub fn verify_chain(&self) -> Result<u64> {
        let mut stmt = self.conn.prepare(
            "SELECT seq, ts_ms, type, data_json, prev_hash, hash FROM events ORDER BY seq",
        )?;
        let mut rows = stmt.query([])?;
        let mut expected_prev = vec![0u8; HASH_LEN];
        let mut count = 0u64;
        while let Some(row) = rows.next()? {
            let seq: i64 = row.get(0)?;
            let ts_ms: i64 = row.get(1)?;
            let ty: String = row.get(2)?;
            let data_json: String = row.get(3)?;
            let prev_hash: Vec<u8> = row.get(4)?;
            let hash: Vec<u8> = row.get(5)?;
            if prev_hash != expected_prev {
                bail!("hash chain broken at seq {seq}: prev_hash does not link");
            }
            let computed = event_hash(&prev_hash, seq, ts_ms, &ty, &data_json);
            if computed != hash {
                bail!("hash mismatch at seq {seq}: content was modified");
            }
            expected_prev = hash;
            count += 1;
        }
        Ok(count)
    }

    pub fn snapshot_put(&self, seq: i64, state: &serde_json::Value) -> Result<()> {
        self.conn.execute(
            "INSERT INTO snapshots (seq, schema_v, state_json, created_ms) VALUES (?, 1, ?, ?)
             ON CONFLICT(seq) DO UPDATE SET state_json = excluded.state_json",
            params![seq, serde_json::to_string(state)?, now_ms()],
        )?;
        Ok(())
    }

    /// The newest snapshot at or before `seq`.
    pub fn snapshot_nearest(&self, seq: i64) -> Result<Option<(i64, serde_json::Value)>> {
        let row = self
            .conn
            .query_row(
                "SELECT seq, state_json FROM snapshots WHERE seq <= ? ORDER BY seq DESC LIMIT 1",
                params![seq],
                |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)),
            )
            .optional()?;
        row.map(|(seq, json)| Ok((seq, serde_json::from_str(&json)?)))
            .transpose()
    }

    pub fn snapshot_load(&self, seq: i64) -> Result<Option<serde_json::Value>> {
        let json: Option<String> = self
            .conn
            .query_row(
                "SELECT state_json FROM snapshots WHERE seq = ?",
                params![seq],
                |r| r.get(0),
            )
            .optional()?;
        json.map(|j| serde_json::from_str(&j).map_err(Into::into))
            .transpose()
    }

    // --- blob store (evidence) -------------------------------------------

    fn session_id(&self) -> Result<String> {
        Ok(self
            .conn
            .query_row("SELECT id FROM session LIMIT 1", [], |r| r.get(0))
            .optional()?
            .unwrap_or_else(|| "default".to_string()))
    }

    fn blob_path(&self, sha: &str) -> Result<PathBuf> {
        if sha.len() != 64 || !sha.bytes().all(|b| b.is_ascii_hexdigit()) {
            bail!("invalid blob hash");
        }
        Ok(self
            .data_dir
            .join("sessions")
            .join(self.session_id()?)
            .join("blobs")
            .join(&sha[..2])
            .join(sha))
    }

    /// Stores bytes content-addressed and records their metadata. Returns the hash.
    pub fn blob_put(&mut self, bytes: &[u8], meta: BlobMeta) -> Result<String> {
        let sha = sha256_hex(bytes);
        let cap = if meta.kind == "image" {
            MAX_IMAGE_BYTES
        } else {
            MAX_TEXT_BYTES
        };
        if bytes.len() as u64 > cap {
            bail!("evidence too large: {} bytes (cap {cap})", bytes.len());
        }
        let total: i64 =
            self.conn
                .query_row("SELECT coalesce(sum(size), 0) FROM blobs", [], |r| r.get(0))?;
        if total as u64 + bytes.len() as u64 > MAX_SESSION_BYTES {
            bail!("session evidence cap reached ({MAX_SESSION_BYTES} bytes)");
        }
        let path = self.blob_path(&sha)?;
        if !path.exists() {
            let dir = path.parent().context("blob path has no parent")?;
            fs::create_dir_all(dir)?;
            restrict_dir(dir)?;
            let tmp = path.with_extension("tmp");
            {
                let mut f = OpenOptions::new()
                    .create(true)
                    .truncate(true)
                    .write(true)
                    .open(&tmp)?;
                restrict_file(&tmp)?;
                f.write_all(bytes)?;
                f.sync_all()?;
            }
            fs::rename(&tmp, &path)?;
        }
        let meta = BlobMeta {
            sha: sha.clone(),
            size: bytes.len() as u64,
            created_ms: meta.created_ms,
            ..meta
        };
        self.conn.execute(
            "INSERT INTO blobs (sha, size, mime, kind, encrypted, created_ms)
             VALUES (?, ?, ?, ?, ?, ?)
             ON CONFLICT(sha) DO NOTHING",
            params![
                meta.sha,
                meta.size as i64,
                meta.mime,
                meta.kind,
                meta.encrypted as i64,
                meta.created_ms
            ],
        )?;
        Ok(sha)
    }

    pub fn blob_get(&self, sha: &str) -> Result<Vec<u8>> {
        Ok(fs::read(self.blob_path(sha)?)?)
    }

    pub fn blob_meta(&self, sha: &str) -> Result<Option<BlobMeta>> {
        let row = self
            .conn
            .query_row(
                "SELECT sha, size, mime, kind, encrypted, created_ms FROM blobs WHERE sha = ?",
                params![sha],
                |r| {
                    Ok(BlobMeta {
                        sha: r.get(0)?,
                        size: r.get::<_, i64>(1)? as u64,
                        mime: r.get(2)?,
                        kind: r.get(3)?,
                        encrypted: r.get::<_, i64>(4)? != 0,
                        created_ms: r.get(5)?,
                    })
                },
            )
            .optional()?;
        Ok(row)
    }
}

fn configure(conn: &Connection) -> Result<()> {
    conn.pragma_update(None, "journal_mode", "WAL")?;
    // The log IS the system of record. NORMAL can lose a committed txn on power loss.
    conn.pragma_update(None, "synchronous", "FULL")?;
    conn.pragma_update(None, "foreign_keys", "ON")?;
    conn.busy_timeout(std::time::Duration::from_millis(5000))?;
    Ok(())
}

fn row_to_envelope(row: &rusqlite::Row<'_>) -> rusqlite::Result<EventEnvelope> {
    let ty: String = row.get(2)?;
    let actor: String = row.get(3)?;
    let data: String = row.get(4)?;
    let ext: String = row.get(5)?;
    let ty = EventType::from_str(&ty).ok_or_else(|| {
        rusqlite::Error::FromSqlConversionFailure(
            2,
            rusqlite::types::Type::Text,
            format!("unknown event type {ty}").into(),
        )
    })?;
    Ok(EventEnvelope {
        core: EventCore {
            seq: row.get(0)?,
            ts_ms: row.get(1)?,
            ty,
            actor: Actor::from_stored(&actor),
            data: serde_json::from_str(&data).map_err(|e| {
                rusqlite::Error::FromSqlConversionFailure(
                    4,
                    rusqlite::types::Type::Text,
                    Box::new(e),
                )
            })?,
        },
        ext: serde_json::from_str(&ext).map_err(|e| {
            rusqlite::Error::FromSqlConversionFailure(5, rusqlite::types::Type::Text, Box::new(e))
        })?,
    })
}

/// `sha256(prev_hash || seq_be || ts_ms_be || type || data_json)`.
pub fn event_hash(prev_hash: &[u8], seq: i64, ts_ms: i64, ty: &str, data_json: &str) -> Vec<u8> {
    let mut h = Sha256::new();
    h.update(prev_hash);
    h.update(seq.to_be_bytes());
    h.update(ts_ms.to_be_bytes());
    h.update(ty.as_bytes());
    h.update(data_json.as_bytes());
    h.finalize().to_vec()
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for b in digest {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

/// Per-OS default data directory: `WARROOM_DATA_DIR` wins when set.
pub fn data_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("WARROOM_DATA_DIR") {
        return PathBuf::from(dir);
    }
    if cfg!(target_os = "windows") {
        std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."))
            .join("warroom")
    } else if cfg!(target_os = "macos") {
        home().join("Library/Application Support/warroom")
    } else {
        std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home().join(".local/share"))
            .join("warroom")
    }
}

fn home() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

#[cfg(unix)]
fn restrict_dir(path: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
    Ok(())
}

#[cfg(not(unix))]
fn restrict_dir(_path: &Path) -> Result<()> {
    Ok(())
}

#[cfg(unix)]
fn restrict_file(path: &Path) -> Result<()> {
    use std::{fs::File, os::unix::fs::PermissionsExt};
    File::open(path)?.set_permissions(fs::Permissions::from_mode(0o600))?;
    Ok(())
}

#[cfg(not(unix))]
fn restrict_file(_path: &Path) -> Result<()> {
    Ok(())
}

impl Store {
    /// Records (or refreshes) the single session row.
    pub fn session_put(
        &self,
        id: &str,
        scope: &serde_json::Value,
        policy: &serde_json::Value,
        protocol_major: i64,
        hub_version: &str,
    ) -> Result<()> {
        self.conn.execute(
            "INSERT INTO session (id, created_ms, scope_json, policy_json, protocol_major, hub_version)
             VALUES (?, ?, ?, ?, ?, ?)
             ON CONFLICT(id) DO UPDATE SET
               scope_json = excluded.scope_json,
               policy_json = excluded.policy_json,
               protocol_major = excluded.protocol_major,
               hub_version = excluded.hub_version",
            params![
                id,
                now_ms(),
                serde_json::to_string(scope)?,
                serde_json::to_string(policy)?,
                protocol_major,
                hub_version
            ],
        )?;
        Ok(())
    }

    /// Reads the single session row: `(id, scope, policy)` with JSON parsed.
    pub fn session_get(&self) -> Result<Option<(String, serde_json::Value, serde_json::Value)>> {
        let row = self
            .conn
            .query_row(
                "SELECT id, scope_json, policy_json FROM session LIMIT 1",
                [],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                    ))
                },
            )
            .optional()?;
        row.map(|(id, scope, policy)| {
            Ok((
                id,
                serde_json::from_str(&scope)?,
                serde_json::from_str(&policy)?,
            ))
        })
        .transpose()
    }
}

impl Store {
    /// Writes a consistent copy of the database to `path` (SQLite `VACUUM INTO`).
    pub fn backup_to(&self, path: &Path) -> Result<()> {
        self.conn
            .execute("VACUUM INTO ?1", params![path.to_string_lossy()])?;
        Ok(())
    }

    /// Smallest retained seq, or 0 for an empty log.
    pub fn min_seq(&self) -> Result<i64> {
        Ok(self
            .conn
            .query_row("SELECT coalesce(min(seq), 0) FROM events", [], |r| r.get(0))?)
    }

    /// Replaces the token table with `tokens` (digests only, never raw secrets).
    pub fn tokens_replace(&self, tokens: &[StoredToken]) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        tx.execute("DELETE FROM tokens", [])?;
        for t in tokens {
            tx.execute(
                "INSERT INTO tokens (hash, kind, agent_id, session_id, created_ms, expires_ms, uses_left, revoked_ms, name, owner_login, owner_node)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
                params![
                    t.hash, t.kind, t.agent_id, t.session_id, t.created_ms,
                    t.expires_ms, t.uses_left, t.revoked_ms, t.name,
                    t.owner_login, t.owner_node
                ],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn tokens_load(&self) -> Result<Vec<StoredToken>> {
        let mut stmt = self.conn.prepare(
            "SELECT hash, kind, agent_id, session_id, created_ms, expires_ms, uses_left, revoked_ms, name, owner_login, owner_node FROM tokens",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(StoredToken {
                hash: r.get(0)?,
                kind: r.get(1)?,
                agent_id: r.get(2)?,
                session_id: r.get(3)?,
                created_ms: r.get(4)?,
                expires_ms: r.get(5)?,
                uses_left: r.get(6)?,
                revoked_ms: r.get(7)?,
                name: r.get(8)?,
                owner_login: r.get(9)?,
                owner_node: r.get(10)?,
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }
}

/// One token row: a SHA-256 digest plus non-secret metadata.
#[derive(Debug, Clone)]
pub struct StoredToken {
    pub hash: Vec<u8>,
    pub kind: String,
    pub agent_id: Option<String>,
    pub name: Option<String>,
    pub session_id: Option<String>,
    pub created_ms: i64,
    pub expires_ms: Option<i64>,
    pub uses_left: Option<i64>,
    pub revoked_ms: Option<i64>,
    pub owner_login: Option<String>,
    pub owner_node: Option<String>,
}
