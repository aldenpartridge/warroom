# Adversarial audit

Independent verification of the `warroom` workspace in this repository. Nothing from a
previous session was trusted: there is no `docs/STATUS.md` in the tree and no git history
(the repository has no commits), so every claim below was re-established from the code,
the docs and a fresh run.

## Method and environment

- Rust 1.95.0 / cargo 1.95.0 on `x86_64-unknown-linux-gnu`; debug binary
  `target/debug/warroom` plus `target/debug/warroom-conformance`.
- Six parallel subagents (protocol fuzzing, state machine, dashboard/HTTP, storage,
  static security review, end-to-end against `docs/runbook.md`), each working in its own
  `/tmp/audit/<area>/` directory on its own port. The parent then re-ran the material
  findings itself; the "Source" column says who observed what:
  - **me** – re-run by the parent during this audit (exact command shown);
  - **code** – read directly in the source (file:line);
  - **sub** – observed by a subagent with recorded evidence in `/tmp/audit/<area>/`
    (not re-run by the parent).
- Ports 18100/18300/18400/18500 and neighbours are held by sandbox services
  (`hermes` python), not by warroom; they are not leftovers from this audit.
- Pre-existing stale artifacts `host6.pid` (dead PID 1073742183) and `token5.txt` were left
  untouched. A dead `hub.pid` left in the repo root during this audit was removed.

## Headline

| Verdict | Rows in the tables below |
|---|---|
| VERIFIED | 52 |
| BROKEN (claim vs reality), of which fixed during this audit | 37, of which 7 |
| UNVERIFIED (could not be established here) | 2 |

Counts are table rows, not independent bugs: a few findings appear in more than one
section. The exact numbers are less important than the pattern: the shipped behaviour
works, and most broken rows are enforcement promises the design makes and the code does
not keep.

The build is healthy: `cargo build --workspace`, `cargo build --release --locked`,
`cargo fmt --check` (clean), `cargo clippy --workspace --all-targets` (0 warnings) and
`cargo test --workspace --no-fail-fast` (**73 passed, 0 failed**) all pass *after* the
fixes below. Offline and live conformance both pass 10/10 scenarios.

The product is a solid, well-factored log-centric hub. The gaps are concentrated where
the design promises *enforcement* that the code does not perform (claim exclusivity,
claim expiry, proposal projection/masking, session termination), and where process state
is lost on restart (tokens, evidence key).

---

## 1. Build, quality gates, conformance

| Claim | Verdict | Evidence / Source |
|---|---|---|
| `cargo build --workspace` succeeds | VERIFIED | `Finished dev profile … in 3.80s` (me) |
| `cargo build --release --locked` succeeds (runbook §0) | VERIFIED | `Finished release profile … in 37.48s` (me) |
| `cargo test --workspace` passes | VERIFIED after fix | 73 passed / 0 failed (me). Before the fix the hub's `command_rate_limit_returns_429` failed (see F-18). |
| `cargo fmt --check` is clean | VERIFIED | exit 0 (me, after formatting the new code) |
| `cargo clippy --workspace --all-targets` has no warnings | VERIFIED | 0 `warning:`/`error:` lines (me) |
| Workspace forbids `unsafe` | VERIFIED | `unsafe_code = "forbid"` (`Cargo.toml`), `#![forbid(unsafe_code)]` on the lib crates; no `unsafe` block in `crates/` (code) |
| Conformance: 10 offline scenarios (DECISIONS.md) | VERIFIED | `warroom conformance` → `10/10 scenarios passed` (me) |
| Conformance: 10 live HTTP scenarios (DECISIONS.md) | VERIFIED | `warroom-conformance --hub http://127.0.0.1:18990 --host-token … --invite-token …` → `10/10 scenarios passed` (me) |
| Design package self-check (`docs/design/09-verification.md`) | VERIFIED with drift | `python3 docs/design/check_design.py all` → `OK`; it now reports **56** event types where `09-verification.md:37` records 55 (me) |

---

## 2. Protocol and parser fuzzing

Area evidence: `/tmp/audit/protocol/` (`probe.py`, `results-*.tsv`, `hub.log`, `sse_crlf.txt`).

| Claim / probe | Verdict | Evidence / Source |
|---|---|---|
| Malformed/truncated/empty/wrong-type JSON, unknown `kind`, bad `v`, duplicate keys, trailing garbage → clean 4xx, no panic | VERIFIED | 400/422/426 with `{"error":{…}}`; hub alive after every batch (sub) |
| Deep nesting (100 000 arrays, 50 000 objects) → clean 400, no stack overflow | VERIFIED | `400 recursion limit exceeded` (sub) |
| Oversized text/body/ext/id and 9 MB raw body → 413/400 | VERIFIED | `413 too_large`; 9 MB → `DefaultBodyLimit` 413 (`crates/hub/src/lib.rs`, router layer) (sub) |
| NUL bytes, invalid UTF-8, lone surrogates, RTL/zero-width/emoji ids | VERIFIED | invalid encodings 400; valid unicode accepted (sub) |
| CRLF/SSE injection in message text (`\r\nid: 999\r\nevent: …`) | VERIFIED | stored JSON-escaped; no injected `id: 999` frame (sub) |
| Actor/prefix spoofing (envelope `actor`, body `from`, `agent_id` = host) | VERIFIED | stored actor and `data.from` are always the authenticated agent id; forged fields dropped (sub) |
| Auth header variants (wrong, prefix, duplicated, 1 MB, cookie/query precedence) | VERIFIED | 401/431 as appropriate; exact digest match only (`crates/hub/src/auth.rs` `role_for`) (sub) |
| `Last-Event-ID` abuse (negative, i64 min/max, non-numeric, invalid UTF-8) | VERIFIED with notes | reset for out-of-range; non-numeric is silently treated as 0 (full replay) rather than `stream.reset` (sub) |
| SSE stream cap 4/token, 5th → 429, slot freed on close | VERIFIED | `MAX_SSE_PER_TOKEN = 4` (`crates/hub/src/lib.rs`); observed 429 then 200 after close (sub) |
| HTTP parser abuse (NUL/CRLF in path, conflicting Content-Length, huge headers) → 4xx, no smuggling | VERIFIED | 400/414/431 (sub) |
| **`GET /api/events/range?after=9223372036854775807` must not panic** | **BROKEN, fixed** | Before: `attempt to add with overflow` at `crates/hub/src/api/mod.rs:320`; the panic poisoned the store `Mutex`, after which every command/SSE/range request panicked while `/healthz` still said `ok:true` (reproduced by me: curl empty reply, then a valid command also empty reply). Fixed with `after.saturating_add(1)` (`mod.rs:324`) and regression test `extreme_range_cursor_does_not_panic_or_poison_the_store`; re-verified: range returns `{"events":[]}` and a following command returns `{"id":"x2","seq":3}` (me) |
| `/join` field sizes are bounded | BROKEN | A 1 MB `agent.name` with a valid invite returns 200 and is stored in `agent.registered`/roster; `caps` is stored as arbitrary JSON. The `MAX_*` limits in `crates/core/src/envelope.rs` apply only to commands, not to `/join` (`crates/hub/src/api/mod.rs` `join`) (sub) |
| Memory is bounded by the 8 MB body limit | VERIFIED with note | A 5.7 MB body of 350k small keys raised RSS 77 → 195 MB high-water (retained by the allocator), plateaus rather than growing linearly (sub) |

---

## 3. Server state machine and concurrency

| Claim / probe | Verdict | Evidence / Source |
|---|---|---|
| Invite with 1 use left, concurrent joins → exactly one succeeds | VERIFIED | 3 parallel joins: `200 401 401`, one token; 8 parallel joins with an 8-use invite: 8 distinct tokens (sub) |
| Duplicate agent *names* are rejected | BROKEN (no such rule) | Two parallel joins as `bob/claude` both return 200 with different `ag_…` ids; identities are ids (`crates/core/src/reduce/roster.rs:84-87`), so this is an observation, not corruption (sub) |
| **Claiming the same approach twice is refused `409 conflict_claim`; the append is compare-and-set on `task.version`** (design `03-architecture.md:221-223`) | **BROKEN** | `task.claim` (`crates/hub/src/api/mod.rs` `map_command`) reads `task_version` but never checks it and never looks at existing claims; both parallel claims returned 202 and the board holds two `sqlmap` claims of the same task. `crates/core/src/reduce/board.rs` `TaskClaimed` just pushes (code; sub) |
| A solved task stops accepting claims and closes its claims | BROKEN | `TaskSolved` does not clear `claims`, and `TaskClaimed` has no `Column::Solved` check (`crates/core/src/reduce/board.rs`). Observed: claim after solve → 202, board `state:solved, claims:[A, D]` (sub) |
| Claims expire (`claim.ttl`, `task.claim_expired` emitted by the hub) | BROKEN | `TaskClaimExpired` exists only as a reducer arm; no code emits it (`grep TaskClaimExpired crates/` → only `core/src/event.rs` and `reduce/board.rs`). Claims live forever (code) |
| `task.propose` / `task.review` are visible on the board | BROKEN | `Board::apply` `TaskUpdated` handles only `title`, `description`, `priority`, `paths` (`crates/core/src/reduce/board.rs`), so `changed.proposed` / `changed.review` are dropped. Verified by me: after `warroom propose T-2 …`, `/api/board`, `/api/snapshot` and `/api/tasks/T-2` all return `"proposed": null`, even for the host |
| Pause blocks every write | BROKEN | Pause is checked only in the `/api/commands` handler (`crates/hub/src/api/mod.rs`, `command`). `/api/evidence` upload returned 201 while paused, and `/api/platform/*` is equally unguarded (sub; code) |
| **`session.end` is terminal** (design `03-architecture.md:716,1062`: "Ended --> [*]: tokens revoked, SSE closed") | **BROKEN, fixed** | `hub.ended` was set but never read (`crates/hub/src/lib.rs`), the host token was untouched by `revoke_all` (`crates/hub/src/auth.rs`), and only agent SSE streams were cancelled. Host could `task.created` after end and `stop` twice (sub). Fixed: `Auth::host_revoked` (host token dies on `revoke_all`), a command-handler guard on `hub.ended`, and `Hub::session_cancel` closing every SSE stream. Re-verified by me: after `warroom stop`, SSE emits `event: closed`, host token → 401, `warroom new` → 401, second `stop` → 401 |
| Revoking an unknown agent does not create roster state | **BROKEN, fixed** | `DELETE /api/agents/<arbitrary>` appended `agent.left`, and the roster reducer creates the unknown agent (`crates/core/src/reduce/roster.rs` `AgentLeft` → `self.agent(&id)`). Fixed in `crates/hub/src/api/mod.rs` `revoke_agent`: no event when the id is neither known nor holding a token (code; hub tests pass) |
| 100 half-written request bodies / 30 killed SSE clients leak nothing | VERIFIED | fd count 13 before and after, subscriber gauge 0, no panic (sub) |
| 300 parallel sends on one token are rate-limited per token | VERIFIED | 42 accepted / 258 `429`, metric `rate_limited 258`; two agents get independent buckets (sub) |
| 150 parallel commands + 120 status appends: no deadlock, monotonic seq | VERIFIED | max latency 0.050 s; `/healthz` seq equals max event seq (sub) |
| Post-restart replay equals live state after races | VERIFIED | board/snapshot bit-identical before vs after restart (sub) |

---

## 4. Dashboard and HTTP surface

| Claim / probe | Verdict | Evidence / Source |
|---|---|---|
| Every static asset loads with the right type | VERIFIED | `/` 200 html 4763 B; `/assets/styles.css` 200 css 8331 B; `/assets/app.js` 200 js 16647 B; bodies identical to `crates/dashboard-ui/dist` (sub) |
| Path traversal on `/assets/{*path}` never escapes the embedded set | VERIFIED | `..`, `%2e%2e%2f`, backslashes, null bytes, absolute paths, double encoding → 404 JSON; guard in `crates/dashboard/src/lib.rs` (sub; code) |
| No auth → 401 on all 14 protected routes; agent on host-only routes → 403 | VERIFIED | 401 `unauthorized` 14/14; `/metrics`, platform, evidence reveal → 403 `host_only` (sub) |
| Documented API shapes match the dashboard JS | VERIFIED | snapshot/board/agents/tasks/range/evidence shapes checked against `app.js` (sub) |
| `/healthz` and `/compatibility` leak nothing | VERIFIED | exactly the documented fields, no token/path/state (sub) |
| Version gate: wrong `x-warroom-client` → 426 | VERIFIED | `426 version_mismatch`, control `0.1.0/1` → 200 (sub; hub test) |
| Oversized command body → 413 | VERIFIED | 9 MB → `413 too_large` (sub; hub test) |
| CSP matches the design (`docs/design/05-dashboard-spec.md:885`) | **BROKEN, fixed** | `form-action 'self'` was missing from `DASHBOARD_CSP` (`crates/hub/src/api/mod.rs:221-223`) and `X-Frame-Options: DENY` was not sent. Both added (`mod.rs:223,232,248`); hub tests pass |
| Malformed JSON / query / path rejections use the JSON error envelope | BROKEN (minor) | `/api/commands` and `/api/evidence` return the JSON envelope, but `/join`, `/api/platform/*`, `Query<T>` and `Path<String>` routes return axum's `text/plain` rejection (`Failed to parse the request body as JSON…`). Still a clean 4xx with no stack trace (sub) |
| JSON API responses are not cached | BROKEN (minor) | No `Cache-Control` on `/api/*`, `/metrics` or errors; only the SSE stream (`no-cache`) and evidence reveal (`no-store`) set one (sub) |
| Dashboard cookie + CSRF design (`05-dashboard-spec.md:886`) | BROKEN (not implemented) | No `Set-Cookie` anywhere; `wr_session` cookie parsing is dead code (`crates/hub/src/lib.rs`). A POST with an evil `Origin` and cookie auth is accepted (`202`), because there is no Origin check and no CSRF token. Not recorded in `docs/DECISIONS.md` (sub; code) |
| Bearer token is header-only, never in a URL (design/auth.rs comment) | BROKEN | `warroom host` prints `?token=`, `join` prints a dashboard URL with the agent token, `watch` opens one, and the dashboard's `EventSource` uses `/api/events?token=` (`crates/dashboard-ui/dist/app.js`). The hub accepts query tokens (`crates/hub/src/lib.rs`), and the default `TraceLayer` logs request URIs (sub; code) |
| Route names match the design | UNVERIFIED / doc drift | Design documents `/api/v1/...` plus `/events`, `/snapshot`, … (`03-architecture.md:563-590`); the implementation serves `/api/...` and root `/metrics`. Not recorded in `docs/DECISIONS.md` (sub) |
| Negative `?through=-5` / `?after=-5` are rejected | BROKEN (minor) | Accepted silently; `?through=-5` returns 200 with `through_seq:-5` (sub) |

---

## 5. Storage and persistence

| Claim / probe | Verdict | Evidence / Source |
|---|---|---|
| Events are durable and seq continues across a clean restart | VERIFIED | SIGTERM, restart on the same DB: 12 events, next `new` → seq 13, board/messages/roster intact, SSE resumes from `Last-Event-ID` (sub) |
| SIGKILL mid-write recovers | VERIFIED | `integrity_check` ok, every acknowledged seq present, no gaps (sub) |
| Truncated DB / flipped header / DB is a directory / corrupt JSON state files → clear error, no panic | VERIFIED | exit 1 with `database disk image is malformed`, `file is not a database`, `unable to open database file`, serde errors (sub) |
| Partial page corruption / deleted WAL / zeroed DB are detected | BROKEN (silent) | Starts cleanly and silently loses events (or starts a fresh empty DB); no startup integrity check (sub) |
| **Tokens survive a restart** | **BROKEN** | Verified by me with `/tmp/audit/restart.sh`: after restarting `warroom host` on the same DB, old agent and host tokens both return 401. `tokens_load` (`crates/store/src/lib.rs`) and `Auth::insert_hashed` exist but are never called; `Auth::new` only knows the newly minted tokens (me) |
| **Encrypted evidence survives a restart** | **BROKEN** | Verified by me: `?reveal=flag` before restart → `plaintext_base64:"ZmxhZ3tyZXN0YXJ0fQ=="`; after restart with the new host token → `500 {"code":"internal","message":"cannot decrypt evidence"}`. The AEAD key is 32 random bytes per process (`crates/hub/src/lib.rs` `Hub::new`) and is never persisted (me) |
| Two hubs on one DB are refused | BROKEN | Two hubs on one SQLite file both serve; the log stays consistent, but each has a stale `seq`/projection view and live SSE on one silently skips events written by the other (no cross-process lock). Verified by the storage subagent, not re-run by me |
| Read-only dir / ENOSPC surface as errors, not panics | VERIFIED | `attempt to write a readonly database`, `database or disk is full`; runtime append → `500 append failed`, hub stays alive, next send after the fault has no gap (sub) |

---

## 6. Security review

| Claim / probe | Verdict | Evidence / Source |
|---|---|---|
| Reducers never see `ext` (I2) | VERIFIED | no `.ext` in `crates/core/src/reduce`; `EventCore` has no `ext` field (code) |
| Tokens are stored/compared as SHA-256 digests, constant-time | VERIFIED | `crates/hub/src/auth.rs` `role_for` uses `subtle::ConstantTimeEq`; `tokens` table stores digests (code) |
| Blob paths cannot traverse | VERIFIED | `Store::blob_path` requires 64 hex chars (`crates/store/src/lib.rs`) (code) |
| The event log is append-only | VERIFIED | UPDATE/DELETE triggers in `crates/store/src/migrations.rs` (code) |
| Host-only verbs are gated | VERIFIED | metrics, revoke, evidence reveal, platform sync/submit, `task.review`/`nudge`/`scope`/`policy`/`pause`/`session.end`/`killswitch` (code) |
| Daemon requires a per-agent token in `hello` + `SO_PEERCRED` (threat model) | BROKEN | Neither exists: `args["agent"]` overrides the identity, so any same-uid process can drain another agent's mailbox, subscribe to its traffic or send as it (`crates/daemon/src/lib.rs`). Bounded by the 0600 socket (code) |
| Daemon subscriber queues are bounded | BROKEN | `mpsc::channel()` is unbounded and the 256/2048 caps do not apply to it; thread-per-connection with no read limit (code) |
| `uninstall` cannot be made to write/delete arbitrary files | **BROKEN, fixed** | A repo-supplied `.warroom/backups/claude/manifest.json` naming an absolute `path`/`backup` made `warroom uninstall` overwrite any file (reproduced by me: `victim.txt` became `PAYLOAD FROM REPO`, then the manifest dir was deleted). Fixed: `inside(root, path)` confinement for both fields and an `UnsafeManifest` error (`crates/adapters/src/setup.rs:405,428`); regression test `uninstall_refuses_a_manifest_that_points_outside_the_root`; re-verified: exit 1, victim unchanged |
| SSE replay is bounded per stream | BROKEN (DoS) | Each stream eagerly loads up to 100 000 full envelopes from the log (`crates/hub/src/sse.rs` `store.after(from, 100_000)`), ×4 streams per token; with 64 KiB messages this is multi-GB per stream (code) |
| Read endpoints do bounded work | BROKEN (DoS) | `/api/snapshot?through=…` re-reduces the whole log under the store mutex and appends an `audit.replay_opened` event per request; `/api/events/range` materialises the whole range before applying `limit`; GETs have no rate limit (`crates/hub/src/api/mod.rs`) (code) |
| **A proposal's flag never enters the log in plaintext** (`04-threat-model.md:405`: "flags never enter it (blob + hash only)") | **BROKEN** | Verified by me: after `warroom propose T-2 'FLAG{super-secret-proposal}'`, an observer (invite token) sees the plaintext once in `/api/events/range`. `task.solve` does the right thing (`flag_sha256` + mask); `task.propose` stores `changed.proposed.answer` verbatim (`crates/hub/src/api/mod.rs` `task.propose`) |
| Non-host roles cannot read a proposal's answer | BROKEN | `/api/board` masks `proposed.answer`, but `/api/snapshot` and `/api/tasks/{id}` return the raw projection with no role check (`crates/hub/src/api/mod.rs`) (code) |
| The host token cannot be used from a peer node / after the session ends | BROKEN (half fixed) | After the session ends it is now revoked (fixed). Tailnet identity binding still applies only to `Role::Agent`, so a leaked host token works from any node (code) |
| Evidence key lifecycle | BROKEN | Per-process random key, not derived from the host token, never zeroized, lost on restart → evidence unreadable after restart (also §5) (code; verified by me) |
| Dependency advisories are clean | UNVERIFIED | `cargo audit` / `cargo deny` are not installed here; `Cargo.lock` contains none of the banned crates in `deny.toml`, but patch-level RustSec status could not be checked |
| Discord payload allowlist / no remote assets / markdown escaped | VERIFIED | unit tests plus `crates/dashboard` escaping tests |

---

## 7. End-to-end against `docs/runbook.md`

| Documented step | Verdict | Evidence / Source |
|---|---|---|
| `warroom host` prints join links + dashboard URL, writes `.warroom/session.json` 0600 | VERIFIED | observed; `stat -c %a` → `600` (sub; me) |
| `warroom host --bind 0.0.0.0:7777` exits 2 | VERIFIED | exit 2, `refusing to bind 0.0.0.0:7777: wildcard addresses are never allowed…` (sub) |
| `join` checks `/compatibility` first and exits 3 on a mismatch without spending the invite | VERIFIED | `v=2` link → exit 3; same invite then joins with `v=1` (sub) |
| `who`, `tasks`, `new`, `claim`, `solve`, `send`, `listen`, `doctor` | VERIFIED | observed outputs (sub) |
| `context` prints the configured scope | **BROKEN, fixed** | `warroom host` wrote `{"profile":"ctf","text": scope}` while `context` and `report` read `scope["statement"]` (`crates/cli/src/main.rs:665,824`, `crates/hub/src/report.rs`). Now the writer uses `statement`; re-verified in a live `session.created` event: `"scope":{"profile":"ctf","statement":"authorized targets only"}` |
| `warroom inbox --peek` (runbook §4) | BROKEN | `error: unrecognized subcommand 'inbox'`. The daemon implements an `inbox` op (`crates/daemon/src/lib.rs`) and the adapter instructions tell agents to poll it (`crates/adapters/assets/protocol.md`, `crates/adapters/src/generic.rs`), but no CLI subcommand exists (sub; code) |
| `warroom nudge '…'` (runbook §4, host only) | BROKEN | `unrecognized subcommand 'nudge'`; nudge exists only in the feature-gated TUI (`nudge.send`) (sub; code) |
| `stop` ends the session, revokes every token, prints the report path | **BROKEN, fixed** | Host token and session stayed alive after `stop`; fixed as in §3 and re-verified by me (401 afterwards, SSE `closed`) |
| `report` is deterministic (3 runs, identical bytes) | VERIFIED | three runs `diff -r` identical; same md/html/manifest hashes (sub) |
| `report.html` is a single offline file | VERIFIED | no external `src`/`href` (sub) |
| `archive` then `restore` verifies the chain and reproduces the report | VERIFIED | `chain verified (11) · report reproduced byte-for-byte` (sub) |
| `warroom replay FROM TO` prints `[FROM, TO]` (CLI help) | BROKEN (minor) | The API is `?after=&through=` and the CLI passes `from` as `after`, so `replay 1 11` prints seq 2–11. Fix is either the help text or `from - 1` (a UX decision, left open) |
| `report --revealed` includes host-revealed fields | BROKEN (minor) | It lists the reveal audit events but not the revealed plaintext (sub) |
| `join --agent alice/omp` means name alice / harness omp | BROKEN (doc) | The parser treats the first segment as the harness (`crates/cli/src/main.rs`), so the roster shows harness "alice", name "omp". The runbook example and the code disagree; which is intended is an open question |
| A failed `host` bind leaves no state | BROKEN (minor) | `.warroom/session.json` and `events.db` are written before the listener binds (`crates/cli/src/main.rs`), so a port clash leaves a token file for a hub that never started (observed by me twice) |
| Dashboard URL serves | VERIFIED | 200 `text/html` (sub) |

---

## Fixes applied during this audit

All are minimal and covered by a test or a re-run:

1. `crates/hub/tests/hub.rs` – `command_rate_limit_returns_429` was timing-dependent (asserted exactly 40/20, but the bucket refills during 60 sequential requests: observed 57/3, 55/5, 60/0). Rewritten to assert the invariant (≥ burst, ≤ burst + rate×elapsed) and to assert the 429 exactly on the slow join bucket (10/min). `Bucket::take` now takes an `Instant`, with a deterministic unit test of burst/refill/cap.
2. `crates/hub/src/api/mod.rs` – range cursor `after.saturating_add(1)`; regression test `extreme_range_cursor_does_not_panic_or_poison_the_store`.
3. `crates/hub/src/api/mod.rs` – CSP gains `form-action 'self'`; `X-Frame-Options: DENY` on the dashboard and its assets.
4. `crates/hub/src/api/mod.rs` – `revoke_agent` no longer appends `agent.left` for an unknown id.
5. `crates/hub/src/auth.rs` – `host_revoked` flag; `revoke_all()` (called on `session.end`) now revokes the host token too; unit test `ending_the_session_revokes_the_host_token_too`.
6. `crates/hub/src/api/mod.rs`, `sse.rs`, `lib.rs` – `session.end` is terminal for commands, and `Hub::session_cancel` closes every SSE stream (agent tokens are children of it).
7. `crates/cli/src/main.rs` – `write_private` creates token files with mode 0600 from the first byte (was write-then-chmod).
8. `crates/cli/src/main.rs` – `host` writes the scope as `statement` (was `text`), matching `context`, `report` and the design.
9. `crates/adapters/src/setup.rs` – `uninstall` refuses manifest entries outside `--root` (`UnsafeManifest`), with a regression test; this closes a repo-controlled arbitrary file overwrite/delete.

Final state: `cargo fmt --check` clean, clippy 0 warnings, `cargo test --workspace` 73 passed / 0 failed.

## Open questions (need a design decision, not guessed)

1. **Proposal lifecycle.** `task.propose` writes plaintext into the log and the projection never applies it, so the dashboard Proposals view is always empty while `/api/snapshot` would leak it if the projection were fixed. Should proposals be hash+mask+encrypted blob like flags, and which endpoint may show the answer to the host?
2. **Claim semantics.** Should the designed compare-and-set on `task.version` and the `409 conflict_claim` for a duplicate approach be implemented, and should claims expire (`task.claim_expired`) as designed? A solved task currently keeps claims and accepts new ones.
3. **Restart semantics.** Is a hub restart on the same DB meant to resume the session? If yes, tokens must be reloaded (`tokens_load` exists) and the evidence key persisted (or derived from the host token); if no, starting on an existing log should be refused rather than silently minting a new session.
4. **Missing CLI verbs.** Are `warroom inbox` and `warroom nudge` planned (they are documented and referenced by adapter instructions), or should the docs be corrected?
5. **`session.end` protocol code.** The terminal-session guard currently reuses `401 unauthorized`; a dedicated code would be a protocol change.
6. **Bind-failure ordering.** Should `host` bind before writing `session.json` (and delete it on failure), or is the current best-effort file acceptable?
7. **Replay range.** `replay FROM TO` is documented inclusive but implemented as `(FROM, TO]`.
8. **`join --agent`.** Is the segment order `harness/name` or `name/harness`?
9. **Two hubs on one DB.** Should `Store::open` take an exclusive cross-process lock (the `interprocess` crate is already a dependency)?
10. **Dashboard CSRF/cookie design** and the `/api` vs `/api/v1` route drift are documented in the design but not implemented and not recorded in `docs/DECISIONS.md`.

## Unverified here

- RustSec advisories (`cargo audit` / `cargo deny` are not installed; no network).
- Behaviour on macOS/Windows (only Linux x86_64 exists in this environment), despite the CI matrix claim.
- Playwright/axe/browser-based dashboard checks (no browser automation in this environment); the dashboard was checked over HTTP plus static analysis.
- The exact OOM point for the SSE replay amplification (code-confirmed, not exhausted to OOM).
