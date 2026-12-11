//! Schema migrations, applied in order and tracked with SQLite's `user_version`.

use anyhow::Result;
use rusqlite::Connection;
use rusqlite_migration::{M, Migrations};

/// Version 1: the durable log, its projections, tokens, idempotency, blobs and outbox.
const V1: &str = r#"
CREATE TABLE session (
  id             TEXT PRIMARY KEY,
  created_ms     INTEGER NOT NULL,
  ended_ms       INTEGER,
  scope_json     TEXT NOT NULL,
  policy_json    TEXT NOT NULL,
  protocol_major INTEGER NOT NULL,
  hub_version    TEXT NOT NULL
);

CREATE TABLE events (
  seq        INTEGER PRIMARY KEY AUTOINCREMENT,
  ts_ms      INTEGER NOT NULL,
  type       TEXT NOT NULL,
  schema_v   INTEGER NOT NULL DEFAULT 1,
  actor_id   TEXT,
  data_json  TEXT NOT NULL,
  ext_json   TEXT NOT NULL DEFAULT '{}',
  prev_hash  BLOB NOT NULL,
  hash       BLOB NOT NULL
);

CREATE TRIGGER events_no_update BEFORE UPDATE ON events
  BEGIN SELECT RAISE(ABORT, 'events are append-only'); END;
CREATE TRIGGER events_no_delete BEFORE DELETE ON events
  BEGIN SELECT RAISE(ABORT, 'events are append-only'); END;

CREATE INDEX events_type_ts ON events(type, ts_ms);
CREATE INDEX events_actor   ON events(actor_id, seq);

CREATE TABLE snapshots (
  seq        INTEGER PRIMARY KEY,
  schema_v   INTEGER NOT NULL,
  state_json TEXT NOT NULL,
  created_ms INTEGER NOT NULL
);

CREATE TABLE agents (
  id TEXT PRIMARY KEY,
  owner_login TEXT,
  owner_node TEXT,
  harness TEXT,
  harness_version TEXT,
  model TEXT,
  sandbox_profile TEXT,
  caps_json TEXT,
  status TEXT,
  status_since_ms INTEGER,
  context_loaded INTEGER NOT NULL DEFAULT 0,
  token_hash BLOB,
  joined_ms INTEGER,
  left_ms INTEGER
);

CREATE TABLE tokens (
  hash BLOB PRIMARY KEY,
  kind TEXT NOT NULL,
  agent_id TEXT,
  session_id TEXT,
  created_ms INTEGER NOT NULL,
  expires_ms INTEGER,
  uses_left INTEGER,
  revoked_ms INTEGER
);

CREATE TABLE idempotency (
  agent_id TEXT NOT NULL,
  client_id TEXT NOT NULL,
  seq INTEGER NOT NULL,
  created_ms INTEGER NOT NULL,
  PRIMARY KEY (agent_id, client_id)
) WITHOUT ROWID;

CREATE TABLE blobs (
  sha TEXT PRIMARY KEY,
  size INTEGER NOT NULL,
  mime TEXT NOT NULL,
  kind TEXT NOT NULL,
  encrypted INTEGER NOT NULL DEFAULT 0,
  created_ms INTEGER NOT NULL
);

CREATE TABLE platform_attempts (
  challenge_key TEXT NOT NULL,
  flag_sha256   TEXT NOT NULL,
  attempts      INTEGER NOT NULL DEFAULT 0,
  last_ms       INTEGER,
  PRIMARY KEY (challenge_key, flag_sha256)
);

CREATE TABLE notify_outbox (
  id       INTEGER PRIMARY KEY AUTOINCREMENT,
  seq      INTEGER NOT NULL,
  class    TEXT NOT NULL,
  payload_json TEXT NOT NULL,
  created_ms INTEGER NOT NULL,
  sent_ms  INTEGER
);
"#;

const V2: &str = "ALTER TABLE tokens ADD COLUMN name TEXT;";

const V3: &str = "ALTER TABLE tokens ADD COLUMN owner_login TEXT; ALTER TABLE tokens ADD COLUMN owner_node TEXT;";

pub fn apply(conn: &mut Connection) -> Result<()> {
    let migrations = Migrations::new(vec![M::up(V1), M::up(V2), M::up(V3)]);
    migrations.to_latest(conn)?;
    Ok(())
}
