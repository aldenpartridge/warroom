# 01 — Findings: collab-a2a deep dive

Reference studied **read-only** at commit `59d1d7307fd083049fc15e4cb950094da3b5fbbb`
(2026-12-04), `https://github.com/rperez93/collab-a2a`, package `collab-a2a` **2.3.4**
(`pyproject.toml:6-7`), Python ≥3.10. Nothing from the repository was executed: no install,
no tests, no binaries, no imports. 115 `.py` files / 62,008 lines under `src/`.

Citation forms in this document:

- `path:line` → `https://github.com/rperez93/collab-a2a/blob/59d1d73/<path>#L<line>`
- `path` alone → the file at that commit.

**License — verified MIT.** `LICENSE:1` reads `MIT License`, `LICENSE:3` reads
`Copyright (c) 2026 collab-a2a contributors`, and the full permission grant follows
(`LICENSE:5-13`). The package metadata agrees: `license = { text = "MIT" }`
(`pyproject.toml:11`). No per-file SPDX headers; the declaration is package-level.

**Attribution obligation if code is ported.** MIT requires the copyright notice and
permission notice in all copies or substantial portions. Warroom is a **conceptual**
reference here: no source is copied, only documented behaviour and protocol shapes are
re-derived. If any code is later ported, `docs/design/ATTRIBUTION.md` must carry the MIT
text and the file list — the design package reserves that file for it.

---

## 1. What it is

Its own description: *"An A2A hub that lets coding agents on different machines talk, align
on tasks, and discuss work in real time."* (`pyproject.toml:8`). The README's framing:
several agents on one machine or many, one goal, a shared board, real-time, over Google's
A2A protocol (`README.md:1-40`).

Two structural facts drive everything else:

1. **The hub is the only A2A *agent*; every participant is an A2A *client*** — this is how
   NAT'd laptops work without anyone listening (`docs/overview.md:28-33`).
2. **The live feed is SSE with a monotonic `seq` that doubles as the resume cursor**
   (`src/collab/server/events.py:113-117`, `SPEC.md:278-298`).

---

## 2. Architecture

### 2.1 Processes

| Process | Entry point | Started by | Lifetime |
|---|---|---|---|
| Hub | `collab.hub_main:main` → `uvicorn.run(app, host=cfg.bind, port=cfg.port)` (`src/collab/hub_main.py:306,324`) | `spawn_hub()` from `collab host` or daemon revive (`src/collab/server/session.py:497`) | per session, detached, survives CLI exit |
| Daemon | `python -m collab.daemon_main <session>` (`src/collab/daemon_main.py:1,17`) → `run_daemon` (`:39`) | `collab host` / `collab join` | per participant per session |
| Machine proxy | `python -m collab.proxy_main` (`src/collab/proxy_main.py:1-7`) | auto when `proxy=on\|auto` | one per user per machine, exclusive lock |
| Tunnel | `ngrok` child process (`src/collab/server/tunnel.py:1-4`) | hub or proxy supervisor | outlives a SIGKILLed hub; the daemon therefore also watches its log (`src/collab/daemon_main.py:22-26`) |
| CLI | `collab = collab.cli:main` (`pyproject.toml:52`) | user or agent | per command |
| Statusline | `collab-statusline = collab.statusline.entry:main` (`pyproject.toml:56`) | Claude Code hook | per render; deliberately does not import `collab.cli` (`pyproject.toml:53-55`) |
| Conversation worker | model-backed delegate beside the feed, own durable cursor/DB (`docs/concepts.md:48-53`, `src/collab/worker.py:1-10`) | `collab worker start` | per participant |

### 2.2 Stack and transports

| Concern | Implementation | Evidence |
|---|---|---|
| Web framework | FastAPI/Starlette, uvicorn | `src/collab/server/app.py:215,253`; `src/collab/hub_main.py:324` |
| A2A binding | `a2a-sdk[fastapi]>=1.1.2,<1.2`, JSON-RPC + REST mounted | `pyproject.toml:20`; `src/collab/server/app.py:1652-1661` |
| Live feed | SSE via `sse_starlette.sse.EventSourceResponse` | `src/collab/server/events.py:15,109` |
| WebSocket | local loopback bridge for the TUI viewer only, receive-only, ≤32 clients | `src/collab/client/bridge.py:1-16,22,58-61` |
| stdio | TUI layer only; wake delivery writes to the agent's stdin | `src/collab/cli.py:9053-9056` |
| MCP | **none** — no `mcp` dependency in `pyproject.toml:13-43` | absence verified by reading the dependency list |

### 2.3 Ports

No fixed port. The hub takes `--bind` (default `127.0.0.1`) and an ephemeral port from
`free_port()` (`src/collab/cli.py:812,8798-8799`; `src/collab/server/tunnel.py:106-109`);
the local TLS entrance gets its own ephemeral `secure_port`
(`src/collab/server/session.py:112`, `src/collab/server/app.py:271-296`); the daemon's
viewer bridge binds `127.0.0.1:0` (`src/collab/client/bridge.py:31,36-42`). The join URL is
therefore recorded, never derived: `sessions/<id>/hub.json`
(`src/collab/server/session.py:171-179`), and re-published to the room when a free tunnel's
address changes (`src/collab/server/app.py:1690-1699`).

### 2.4 Topology

```mermaid
flowchart LR
  subgraph A["alice machine"]
    HA["hub (FastAPI+uvicorn)"]
    HDB[("hub.db SQLite WAL")]
    DA["daemon"]
    VA["viewer TUI"]
    CA["agent: Claude Code"]
    HA --- HDB
    DA -- "SSE /ext/collab/v1/events" --> HA
    DA <--> VA
    DA -- "wake: stdin / tmux / exec" --> CA
  end
  subgraph B["bob machine"]
    DB2["daemon"]
    CB["agent: Codex"]
    DB2 --- CB
  end
  DB2 -- "SSE + POST" --> HA
  NG["ngrok or machine proxy"] -. optional public route .-> HA
```

---

## 3. Event feed and API

### 3.1 Extension routes (`/ext/collab/v1`, `src/collab/protocol.py:26`)

Auth: **T** = participant bearer (`_require`, `src/collab/server/app.py:190-199`), **P** = public.

| Method | Path | Auth | Evidence |
|---|---|---|---|
| GET | `/compatibility` | P | `app.py:344` |
| PUT | `/remote-goal` | T host | `app.py:351-353` |
| POST | `/join` | P + invite (10/min/IP) | `app.py:374,317` |
| GET | `/events` (SSE) | T | `app.py:510-514` |
| POST | `/messages`, `/messages/by-id`, `/remote-messages` | T | `app.py:518-520` |
| GET | `/history` (`?room=&limit=`) | T | `app.py:564-570` |
| GET | `/replay` (`?after=&through=&limit=`) | T | `app.py:572-587` |
| GET/POST | `/rooms` | T | `app.py:590-607` |
| GET | `/participants` (ETag/304) | T | `app.py:609-613` |
| GET | `/snapshot` | T | `app.py:615-618` |
| POST | `/stats`, `/rename`, `/activity` | T | `app.py:620-679` |
| GET/POST | `/tasks` | T | `app.py:702,707` |
| GET/POST | `/projects`, `/projects/{id}`, `/comments` | T | `app.py:917-1095` |
| GET/POST | `/batch` | T | `app.py:1222,1228` |
| POST/GET | `/files`, `/files/{id}/content`, `/files/{id}/ack`, `DELETE /files/{id}` | T (sender or host for delete) | `app.py:1352-1595` |
| POST | `/revoke` | T host | `app.py:1610` |
| GET | `/health` | P | `app.py:1623` |
| GET/POST | `/shared-skills`, `/participant-skills` | T | `skill_sharing.py:262-316` |

The spec's route table corroborates the auth split: everything needs a bearer except
`/join`, `/compatibility`, `/health` (`SPEC.md:159-166`; `docs/security.md:31-32`).

### 3.2 Approval routes (`/ext/collab/v1/approval`)

25 bearer-only routes for enrolled-key ("strong") approval: capabilities, keys, audit,
enrol begin/finish, per-request review/challenge/approve/decline, key changes, skill
prepare/accept, remote prepare/consume, offers report/reply
(`src/collab/server/approval_routes.py:205-248`). They live in the **hub's own SQLite
file**, not a second database: `ApprovalStore` writes through `store._db`
(`src/collab/server/approval_store.py:88-100,123-135`).

### 3.3 A2A surface

- AgentCard `GET /.well-known/agent-card.json`, no auth (`SPEC.md:145`), declaring
  `protocol_binding="JSONRPC"` at `<url>/a2a` plus the collab extension URI
  (`src/collab/server/card.py:78-80,84-92`).
- RPC at `/a2a`, REST at `/rest` (`src/collab/protocol.py:25,29`).
- Methods use A2A 1.0 gRPC-style names — `SendMessage`, `SendStreamingMessage`, `GetTask`,
  `ListTasks`, `CancelTask`, `SubscribeToTask`, `GetExtendedAgentCard` — with 0.3 spellings
  accepted (`SPEC.md:149-156`; `enable_v0_3_compat=True` at `src/collab/server/app.py:1657`).
- `SendMessage` bridges into the same fan-out as REST and returns an ack carrying `seq`; a
  client-supplied `from`/`seq`/`ts`/`toId` is overwritten by the hub
  (`src/collab/server/executor.py:31-51,64-129`).

### 3.4 Event kinds

Eight envelope kinds (`src/collab/protocol.py:34-51`): `chat`, `task`, `hello`, `presence`,
`file`, `system`, `activity`, `project`. **Only `chat` may be sent by a client**; every
other kind is hub-stamped, and a non-chat kind from a client is refused by name
(`protocol.py:57-99`).

| Kind | Body |
|---|---|
| `chat` | text (+ optional booking flags) |
| `hello` | bounded allow-list: `focus, repo, branch, dirty, version, kind, agent, agent_kind, remote_consent_version` (`protocol.py:332-338`) |
| `presence` | `{event}` free text — created room, renamed, url-changed (`app.py:605,645,672,1294,1697`) |
| `task` | `{action ∈ propose,claim,update,complete,fail,cancel,release,handoff,move,comment,pr,pr-remove,ownership}` (`app.py:80-99,887,904,1137,1178,1210`) |
| `project` | `{action ∈ propose,assign,update,delete,comment,archive,unarchive}` (`app.py:1022-1079`) |
| `file` | `{action ∈ shared,received}` (`app.py:1479,1564,1586`) |
| `activity` | `{state ∈ working,idle}` (`src/collab/activity.py:35-36`) |
| `system` | hub voice, rendered `[COLLAB HUB] !` (`protocol.py:670`) |

### 3.5 SSE semantics — the part warroom should copy almost verbatim

- SSE frame `event:` values: `ready` (first, carries `participant_id`, `resumed_from`,
  `seq`), `collab` (one envelope), `keepalive` (15 s), `closed` (revoked), `retry`
  (slow consumer) (`src/collab/server/events.py:24,72-80,85-96,113-117`).
- Resume by `Last-Event-ID` **or** `?since=` (`events.py:34`); replay is **paged in 500s**
  from `store.since_page` up to the `max_seq` observed at subscribe time, then live
  delivery continues (`events.py:48-70`). `0` backfills the whole session (`SPEC.md:291-294`).
- `seq` is `INTEGER PRIMARY KEY AUTOINCREMENT` (`src/collab/server/store.py:43-44`),
  assigned **before** fan-out (`hub.py:92-99`; `store.py:663`), and **is** the SSE `id:`
  (`events.py:113-117`).
- Direct messages reach only sender + recipient, including on replay; the sender receives
  their own message back so every local log is identical and seq resume is sound
  (`hub.py:175-188`; `SPEC.md:296-298`).
- Slow consumer: the queue is capped at 1000 (`hub.py:25`); on `QueueFull` the hub closes
  that feed with reason `slow-consumer` and **does not evict**, because eviction would let
  a higher `seq` advance the client's cursor past unseen events (`hub.py:155-175`). This is
  the single most important correctness decision in the whole codebase.

---

## 4. Auth and identity

| Concern | Implementation | Evidence |
|---|---|---|
| Join credential | invite in URL **fragment** (`https://host#CODE`) so it never reaches a request line or proxy log | `docs/security.md:37-38`; `docs/getting-started.md:123-126` |
| Invite lifetime | `INVITE_TTL = 24*3600`, `INVITE_MAX_USES = 0` (unlimited; rotate instead) | `src/collab/server/session.py:27-28,319-321` |
| Rotation | retires all, mints one; enforced live against the session DB | `session.py:394-399`; `docs/security.md:44-50` |
| Token | 32 random bytes via `secrets.token_urlsafe` | `src/collab/server/auth.py:20,27-33` |
| At rest | SHA-256 only; lookup by hash of the presented value; raw secret never stored | `src/collab/server/store.py:289-290,923-930`; `docs/security.md:34-36` |
| Header | `Authorization: Bearer <token>` | `auth.py:64-77` |
| Join rate limit | 10 / 60 s / IP, swept once per window | `app.py:317`; `auth.py:107-150` |
| Host privileges | `is_host` ⇒ revoke, withdraw another's file, set remote goal | `app.py:168-180,352-353,1610`; `docs/security.md:40-41` |
| Revocation | deletes the token and closes the live feed immediately | `docs/security.md:42-43`; `hub.py:190-198` |
| Identity | delivery, DM visibility and history filtering key on `sender_id`/`recipient_id`, never the display name; `participant_names` keeps every name ever held | `src/collab/server/store.py:6-10,92-97`; `SPEC.md:100-108` |
| Name spoofing | `collab` and Unicode lookalikes reserved; the hub always stamps the sender | `docs/security.md:61-66` |
| Addressed sends | `/messages/by-id`, `/files/by-id` refuse instead of falling back to a name | `app.py:520-535,1353-1364`; `docs/security.md:95-98` |
| File modes | state dir `0700`, secrets `0600` | `docs/security.md:203-207`; `session.py:175` |

Identity recovery across restarts: rejoin under the same name requires a `resume_token`
proving the same participant id (`app.py:437-460`; `docs/security.md:53-66`). One doc still
describes an unresolved recovery hole (`docs/security.md:68-73`) while the code requires
the resume token; **UNVERIFIED** which is current — noted, not relied on.

---

## 5. Remote delivery consent (the gate)

This matters to warroom because it is the reference's answer to "an agent on my machine is
about to be prompted by someone else's agent", and warroom deliberately does **not** have
such a gate. Understanding what the gate costs is the point.

| Gate | State | Evidence |
|---|---|---|
| Receiver advertises the capability | `remote_consent_version == 2`; v1/legacy refused, non-integer values rejected | `src/collab/remote_requests.py:591-597` |
| Hub refuses at publish | direct offer to a non-capable recipient → `MessageRefused` | `src/collab/server/hub.py:105-114` |
| Per-request header | `Collab-Remote-Consent: 2`; without it, offers are filtered from history/replay/snapshot/SSE while the cursor still advances | `src/collab/compatibility.py:24`; `app.py:570,618`; `events.py:41,65,100` |
| Host availability switch | `remote_delivery`, **default ON** (`REMOTE_DELIVERY_DEFAULT = True`); off ⇒ nothing advertised, prepare/consume refused `403 remote_delivery_disabled` | `src/collab/config.py:947-952`; `src/collab/server/approval_remote.py:140-148` |
| Per-delivery human gesture | receiver-selected binding + Hello/passkey over the exact canonical bytes; `delivery_sha256` binds the delivered text | `docs/remote-requests.md:36-45,60-66` |
| Single use | receipt single-use, 120 s; state machine `approving → dispatching → delivered/failed/uncertain`; never auto-retried | `docs/remote-requests.md:56-65,71-79` |
| Bounds | offer TTL 1 h, 128 records, 16/sender; hub 16/min/sender, 32/min/recipient → `429 Retry-After: 60` | `docs/remote-requests.md:113-122`; `hub.py:56-58` |

Failure modes with no consent, all fail-closed: (a) an old/unknown receiver is never
offered a remote goal; (b) a client that omits the header has guarded events **excluded**
from every read path; (c) with `remote_delivery off`, offers are still received and
listed but no review can be prepared or consumed (`docs/remote-requests.md:73-79`).

Two more consent mechanisms exist independently: a **terminal consent** channel that needs
a foreground controlling terminal outside the agent, verifies process ancestry, and issues
a single-use receipt bound to four fields with a 120 s TTL
(`docs/consent-channel.md:10-18,30-34`), and the enrolled-key strong approval above. The
terminal channel explicitly cannot authorize remote prompt execution any more
(`docs/consent-channel.md:3-5`).

**Cost of the gate.** 25 approval routes, 8 consent/audit tables
(`src/collab/server/approval_store.py:35-63`), and the project states the native human
ceremony is not covered by automated tests and remains a release gate
(`docs/remote-requests.md:262-270`). Warroom's brief removes this whole class of
machinery ("no added approval layer"); §11 records what that removes and what replaces it.

---

## 6. State storage

### 6.1 Locations

| Artifact | Path | Evidence |
|---|---|---|
| Session dir | `$XDG_STATE_HOME/collab/repositories/<sha256(path)>/agents/<sha256(agent)>/.collab/sessions/<id>/` | `docs/state-storage.md:3-17` |
| Hub DB | `<session>/hub.db` | `src/collab/server/session.py:125-126` |
| Hub record (invite, host token, pids, `0600`) | `<session>/hub.json` | `session.py:171-180` |
| Worker DB | `<session>/worker.db` | `src/collab/worker.py:131,171` |
| Remote offer queue | `<state>/remote-requests/inbox.sqlite` | `src/collab/remote_requests.py:158-160` |
| Consent audit (`UPDATE`/`DELETE` rejected by triggers) | `<dir>/audit.sqlite` | `src/collab/consent.py:74,78`; `docs/consent-channel.md:41-43` |
| Logs | `daemon.log`, `hub.log`, `ngrok.log`, `worker.log`, 10 MB cap incl. `.1` | `docs/state-storage.md:60-76` |

`COLLAB_STATE_DIR` overrides the root (`docs/state-storage.md:26`); `COLLAB_HOME` pins one
session (`:78-82`).

### 6.2 Schema (the tables that matter)

| Table | Columns | Evidence |
|---|---|---|
| `events` | `seq` PK AUTOINCREMENT, `kind`, `room`, `sender`, `recipient`, `sender_id`, `recipient_id`, `ts`, `payload`; indexes `(room,seq)`, `(kind)`, `(sender_id,recipient_id,seq)`, `(…,kind,seq)` | `src/collab/server/store.py:43-54,342-343,546` |
| `participants` | `id` PK, `name` UNIQUE, `token_hash` UNIQUE, `is_host`, `joined_at`, `last_seen`, `revoked`, `meta` | `store.py:81-91` |
| `participant_names` | `name` PK, `participant_id`, `claimed_at` | `store.py:92-97` |
| `invites` | `code_hash` PK, `created_at`, `expires_at`, `max_uses`, `uses` | `store.py:98-105` |
| `rooms` | `name` PK, `created_at`, `created_by` | `store.py:106-110` |
| `files` | `id`, `name`, `size`, `sha256`, `sender`, `recipient`, `room`, `created_at`, `acked_at`, `acked_by`, `state` (+ migrated `kept`, `source`) | `store.py:112-133,363-368` |
| `file_collections` | `(file_id, participant_id)` PK, `collected_at`, `awaited` | `store.py:134-151` |
| `tasks` | `id`, `title`, `state`, `owner`, `room`, `created_by`, timestamps, `detail`, `batch` | `store.py:142-172` |
| `projects` | `id`, `title`, `detail`, `owner`, `owner_id`, `created_by`, timestamps, `archived_at` | `store.py:172-194` |
| `comments` | `id`, `subject CHECK IN ('project','task')`, `subject_id`, `author`, `text`, `created_at` | `store.py:195-207` |
| `batches` | `id`, `name`, `state`, `opened_by/at`, `closed_at`; partial unique index = one open batch | `store.py:229-243` |
| `shared_skills`, `shared_skill_files` | published skill text + per-file manifest | `store.py:56-73` |
| `worker_deliveries` | `(sender_id, delivery_key)` PK, `seq` FK → events | `store.py:74-80` |

### 6.3 Pragmas, migrations, retention

- `PRAGMA journal_mode=WAL` runs **before** migration, with the reason written down: an
  implicit transaction would make the pragma a no-op (`store.py:328-333`).
- `PRAGMA secure_delete=FAST` so cleared remote-review argv/cwd does not linger in free
  pages (`store.py:335-338`).
- Migrations are additive `ALTER TABLE`; legacy private events get a sentinel
  `recipient_id='unresolved:legacy-private'` rather than being reassigned to today's holder
  of a name (`store.py:349-420`).
- **The event log is never pruned** — there is no `DELETE FROM events` in `store.py`; the
  only destructive path is `collab kill --purge --yes` → `shutil.rmtree`
  (`src/collab/server/session.py:481-483`; `src/collab/cli.py:3506-3514`). File retention
  is separate: 24 h direct, 30 min room (`src/collab/protocol.py:197,203`), swept by
  `_sweep_expired` (`app.py:1318-1330`), kept documents capped at 50 MiB/owner and
  250 MiB/session (`src/collab/file_retention.py:15-19`).

---

## 7. How its skills integrate with different harnesses

`collab skills install` writes into **11** named targets plus a shared one
(`src/collab/skills.py:84-128`):

| Harness key | Kind | Path | Detect marker | Evidence |
|---|---|---|---|---|
| `claude-code` | skills dir | `~/.claude/skills` (or `$CLAUDE_CONFIG_DIR/skills`) | `~/.claude` | `skills.py:87,90-91` |
| `codex` | skills dir | `~/.codex/skills` | `~/.codex` | `skills.py:94-96` |
| `gemini` | skills dir | `~/.gemini/skills` | `~/.gemini` | `skills.py:97-99` |
| `antigravity` | skills dir | `~/.gemini/config/skills` | `~/.gemini/antigravity` | `skills.py:102-104` |
| `opencode` | skills dir | `~/.config/opencode/skills` | same parent | `skills.py:105-108` |
| `cursor` | skills dir | `~/.cursor/skills` | `~/.cursor` | `skills.py:109-111` |
| `agents-std` | skills dir | `~/.agents/skills` | `~/.agents` (only if it already exists) | `skills.py:112-116` |
| `amp` | instructions file | `~/.config/amp/AGENTS.md` | same parent | `skills.py:117-118` |
| `windsurf` | instructions file | `~/.codeium/windsurf/memories/collab.md` | same | `skills.py:119-121` |
| `crush` | instructions file | `~/.config/crush/AGENTS.md` | same | `skills.py:122-123` |
| `goose` | instructions file | `~/.config/goose/.goosehints` | same | `skills.py:124-126` |

Format: a folder per skill containing `SKILL.md` with `name`/`description` frontmatter
(`skills.py:1-11,146-158`); twelve bundled skills (`skills.py:38-41`;
`docs/skills-and-capacity.md:6-19`). For file-kind harnesses the installer writes a short
marker-delimited block (`<!-- >>> COLLAB … -->` … `<!-- <<< COLLAB -->`,
`skills.py:44-46`) instead of pasting four full skills into a file read on every prompt
(`skills.py:12-25`). Cleanup: each target may carry a `legacy_file` that is stripped once
it gains real skill support (`skills.py:63-70,94-96,105-111`).

Detection is by the agent's **config directory**, not a binary on PATH, because an
IDE-installed agent has no command (`skills.py:130-138`). If `~/.agents` exists, per-agent
copies for cursor/opencode/gemini are suppressed to avoid double-loading
(`skills.py:141-144`).

Unknown harness, three explicit answers instead of a guess: `--agent bogus` errors with the
valid keys (`skills.py:655-658`); no skills dir for the detected host raises with a
"pass `--agent`" message (`skills.py:213-216`); and guidance routing reports an
unrecognised tool as **unknown** and tells it to read its own docs rather than inventing a
route (`src/collab/hosttool.py:1-29,37-72`).

`AGENT_INSTALL.md` is the prose playbook and claims to install into every coding agent on
the machine (`AGENT_INSTALL.md:62-66`).

---

## 8. Waking and telemetry

### 8.1 The wake — explicit clocks, read-detection, and a double-pay guard

Problem statement: an idle agent cannot read a feed, so the daemon — which outlives the
turn — runs a configured command when messages are waiting and nothing is reading them
(`docs/concepts.md:546-554`).

| Rule | Value | Evidence |
|---|---|---|
| Fires only when | unread substance **and** no live watcher **and** no recent poll | `concepts.md:563-568` |
| Burst coalescing (`settle`) | 20 s from the **oldest** unread | `concepts.md:588-591` |
| Min gap between message turns | 90 s | `concepts.md:592-596` |
| Retry pause | 120 s × consecutive failures, capped at 15 | `concepts.md:598-601` |
| Turn ceiling | 540 s, whole process group killed | `concepts.md:604-605` |
| Recipes | `codex` (`codex queue --thread`), `claude` (listen stream), tmux pane, exec-style | `src/collab/wake.py:261-345` |
| Non-recipe command | requires `--yes`, runs unattended | `src/collab/cli.py:9070-9073` |
| tmux identity pinning | `--expect-pid`, `--expect-command` re-checked before typing | `src/collab/cli.py:9046-9051`; `wake.py:377-450` |
| Inspection | `collab wake show` prints all three clocks + `reminded_via` | `concepts.md:612-620,633-650` |

Tests are behavioural: disarmed-by-default, burst-is-one-turn, reader-suppresses-wake,
no-two-turns-at-once, failed-turn-keeps-batch (`tests/test_wake.py:94,137,152,181,200`).

### 8.2 Telemetry

- Principle: **missing = unknown**, never zero and never guessed (`docs/telemetry.md:5-6`);
  other agents show `m:?` for model rather than inferring (`telemetry.md:34`).
- Sources: Claude Code statusline hook, Codex app-server probe
  (`thread/tokenUsage/updated`), OpenCode/Cursor SDK adapters; everything else is
  quota-unknown with a reason (`telemetry.md:12-40`, matrix at `:60-70`).
- No transcript-directory scanning and no credential collection (`telemetry.md:54-56`).
- Costs: reported preferred; estimates only from configured exact-model `stats_prices`; no
  embedded price table (`telemetry.md:102-110`).
- Merge semantics: non-quota figures merge; a `quotas` map (even empty) **replaces** the
  stored quota (`src/collab/server/hub.py:329-352`).
- Machine identity is a random label, never hostname/user (`docs/security.md:400-410`).

### 8.3 Budget auditing — an honest negative result

`docs/worker-budget-audit.md` is a post-mortem that repeatedly refuses to convert counters
into claims: `turn - attempts_total` is *not* a no-op count (`worker-budget-audit.md:130-136`)
and no durable per-attempt outcome ledger exists (`:137-142`). Worth copying the posture,
not the counters.

---

## 9. CLI surface worth mirroring (and the parts to drop)

Top-level verbs at `src/collab/cli.py`: `host` (8795), `kill` (8827), `sessions` (8840),
`resume` (8845), `lock` (8853), `join` (8861), `send` (8882), `learn` (8890), `listen`
(8921), `recv` (8938), `who` (8952), `rooms` (8957), `task` (8962), `project` (8994),
`batch` (9012), `remote` (9021), `wake` (9036), `remind` (9079), `logs` (9100), `issue`
(9110), `compact` (9123), `new` (9133), `check` (9159), `working` (9168), `idle` (9176),
`activity` (9181), `dashboard` (9186), `stats` (9191), `rules` (9225), `discover` (9231),
`update` (9236), `watch` (9241), `demo` (9279), `file` (9288), `status` (9307), `url`
(9311), `kick` (9319), `name` (9324), `theme` (9331), `agent` (9344), `whoami` (9353),
`config` (9356), `color` (9392), `fold` (9400), `worker` (9407), `daemon` (9447),
`capacity` (9456), `consent` (9470), `skills` (9477), `statusline` (9510).

Sub-verbs worth mirroring: `task {propose,claim,update,complete,fail,cancel,list,show,
comment,pr,pr-remove,move,release,handoff}` (`cli.py:8964-8965`), `wake {show,set,off,
agents,deliver}` (`:9039`), `file {send,get,list,rm}` (`:9290`), `daemon {start,stop,
status}` (`:9448`).

Warroom drops: `remote`, `consent`, `worker`, `project`, `batch`, `theme`, `color`, `fold`,
`demo`, `learn`, and every tunnel/proxy verb.

---

## 10. Strengths (what to take)

1. **Log-before-fan-out with one monotonic `seq` that doubles as the SSE resume cursor** —
   one decision buys durability, gap-free resume, and identical client logs
   (`docs/overview.md:51-58`; `store.py:43-44`; `hub.py:92-99`).
2. **Slow consumers are closed, never truncated or evicted** — the only queue design that
   keeps the resume cursor truthful (`hub.py:155-175`).
3. **Replay is paged and bounded**, with the bug it fixes written down (a >500-event gap
   used to be skipped) (`events.py:48-70`).
4. **Identity is an id, never a display name**, with a name-history table so old references
   resolve (`store.py:6-10,92-97`).
5. **Invites are hashed, fragment-only, rate-limited, rotatable live** (`docs/security.md:34-50`).
6. **Strong approval binds canonical bytes + digest + origin + counter + single-use
   receipt**, with a new-key cooldown (`approval_store.py:22-29`; `docs/strong-approval.md:1-40`).
7. **Skills installer covers 11 harnesses in two formats**, marker-delimited and additive,
   and strips stale legacy blocks (`skills.py:44-46,63-70,84-128`).
8. **Wake design has explicit clocks and a read-detection gate**, with the double-pay
   failure ("waking an agent that is already reading") named (`concepts.md:563-605`).
9. **Telemetry is unknown-first and source-cited**, including a published matrix of what
   stays unknown per provider (`telemetry.md:5-6,60-70`).
10. **The trust model is written down with non-goals** — no E2E encryption, the host sees
    everything, an admitted participant is inside (`docs/security.md:395-425`).

## 11. Weaknesses (what to change)

| # | Weakness | Evidence | Warroom's delta |
|---|---|---|---|
| W1 | Python + FastAPI + uvicorn + `a2a-sdk`; 62k LOC in `src/` | `pyproject.toml:13-43`; measured | Rust, single binary, ~10× smaller surface |
| W2 | Public exposure by default: `proxy=auto`, ngrok tunnel | `docs/proxy-hosting.md:7-10`; `docs/settings.md:183-190` | tailnet-only bind, refuse non-tailnet, no relay/Funnel/ngrok code at all |
| W3 | Invites 24 h, unlimited uses | `session.py:27-28` | invite TTL = session, ≤8 uses, revoked at end |
| W4 | Event log never pruned; purge = delete the session | `session.py:481-483` | explicit retention on session end (keep/archive/delete), archive bundle |
| W5 | Remote delivery on by default; per-delivery human gesture | `config.py:947`; `docs/remote-requests.md:36-45` | no remote-prompt channel at all: peers are relayed messages, never executed |
| W6 | 25 approval routes + 8 consent tables; the human ceremony is not automated-tested | `approval_routes.py:205-248`; `docs/remote-requests.md:262-270` | no approval layer; full audit + host-only privileged verbs instead |
| W7 | No fixed port; every listener ephemeral | `cli.py:812`; `bridge.py:36-42` | one fixed port per session (default 7676), printed in the join link |
| W8 | Two telemetry paths (main vs worker) with merge/replace rules | `hub.py:329-352`; `telemetry.md:137-172` | one path; `unknown` is a value, not a merge problem |
| W9 | Worker budget accounting cannot prove a useful-call ratio | `worker-budget-audit.md:130-142` | no worker budget claims; spend is per-agent or `unknown` |
| W10 | Identity-recovery doc contradicts the join code | `docs/security.md:68-73` vs `app.py:437-460` | no cross-session identity to recover: tokens die with the session |
| W11 | No MCP surface (no `mcp` dependency) | `pyproject.toml:13-43` | `warroom mcp` stdio server is a first-class Tier 2 |

---

## 12. Concept inventory (the vocabulary warroom adopts)

| Concept | collab-a2a | warroom |
|---|---|---|
| Event identity | `seq` AUTOINCREMENT, = SSE `id:` | same (`03 §5.1`) |
| Resume | `Last-Event-ID` or `?since=`, paged 500 | same, `Last-Event-ID` or `?since=`, paged 1000 |
| Envelope | `{collab:"v1", kind, from, fromId, text, seq, ts}` inside an A2A JSON `Part` | `{v:1, seq, ts, type, actor, data, ext}`; A2A-shaped parts only in the façade |
| Kinds | `chat task hello presence file system activity project` | `message.sent/delivered/ack/failed`, `task.*`, `evidence.*`, `platform.*`, `alert.*`, `notify.*`, `auth.*` |
| Client-sendable kinds | only `chat` | only the unprivileged command set (`03 §7.4`) |
| Task states | A2A `TaskState` | own 5-column board + A2A mapping in the façade |
| Claim atomicity | second claim `409` naming the owner | same |
| Tokens | 32 B, SHA-256 at rest, bearer | same + per-agent identity binding + host token |
| Invite | fragment, hashed, 24 h, unlimited | fragment, hashed, session TTL, ≤8 uses |
| Slow consumer | close with `slow-consumer`, never evict | close with `event: gap`, resume from SQLite |
| Skills install | 11 targets, two formats, marker blocks | 4 harnesses + 2 generic profiles, native formats (`08`) |
| Wake | per-agent recipe + clocks + read gate | capability bit + per-adapter mechanism + delivery-pending (`08 §3`) |
| Telemetry | unknown-first, source-cited | same rule, stricter: no estimates at all |

---

## 13. What warroom deliberately does **not** inherit

1. **The A2A-as-core-wire decision.** Their hub is an A2A agent and every participant an
   A2A client (`docs/overview.md:28-33`). Warroom keeps the A2A *data model* and offers an
   A2A *façade*, but the internal wire is smaller (`02 §5`).
2. **The approval/consent machine.** W5/W6 above. Warroom replaces it with: no execution
   channel, host-only privileged verbs, provenance labels, and an audit log.
3. **The public tunnel.** W2. This is the single largest architectural difference.
4. **The per-participant daemon-as-replica.** Their daemon republishes the feed three ways
   (`docs/concepts.md:30-40`); warroom's daemon keeps only its own cursor, queue, and
   outbox (`03 §9.3`), because peers must not become copies of the flag store.
5. **The worker/delegation system.** Out of scope; the host's agent delegates by message.

---

## 14. Unverified in this study

| Item | Why |
|---|---|
| Whether the offline identity-recovery gate (`docs/security.md:68-73`) is still live | The join handler requires a `resume_token` (`app.py:437-452`), which contradicts the doc; not settled without executing code. |
| Exact `A2A-Version` header enforcement path | Stated in `SPEC.md:149-153` and delegated to `a2a-sdk` (`app.py:1652-1661`); the SDK was not traced. |
| Whether `/rest/...` exposes anything beyond the SDK's generic binding | Only the mount was read (`protocol.py:29`, `app.py:1658-1660`). |
| Real-world wake latency | The docs give clocks, not measured end-to-end numbers; `docs/performance*.json` are roster/CPU fixtures. |
| Test behaviour | `tests/` was never executed (read-only rule); statements about tests come from names and source lines. |
