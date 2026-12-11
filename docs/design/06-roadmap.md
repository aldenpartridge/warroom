# 06 — Roadmap

Six phases. Each has a scope, exit criteria (binary, checkable), tests, and benchmarks
with **proposed** targets — every number below is a hypothesis to be measured in that
phase, not a promise. A phase does not start until the previous phase's exit criteria are
green in CI on Linux, macOS and Windows.

Sizes are relative (`S` ≈ a weekend, `M` ≈ a week of evenings, `L` ≈ several weeks); they are
not commitments.

| Phase | Theme | Size | Ships |
|---|---|---|---|
| 0 | Design package (this) | S | docs only — no code |
| 1 | Static mockup for design approval | S | `mockups/` HTML, synthetic data, every screen |
| 2 | Hub + daemon + CLI | L | `warroom host/join/send/ask/tasks/claim/solve/listen/doctor` |
| 3 | Live dashboard | L | the real UI on real events |
| 4 | Universal integration + conformance + adapters | L | T1/T2 for all, T3 in order: omp → Claude → Codex → opencode |
| 5 | Features 2–9 | L | evidence, CTFd, detection, nudge, replay, report, duplicate, Discord |
| 6 | Hardening + release to the group | M | signed-off binary, archive, runbook |

---

## Phase 0 — Design package (complete when approved)

**Scope.** `docs/design/01…08`, no implementation code. The only artifacts are Markdown.

**Exit criteria.**

- All eight documents exist with every required section (verification script in §7).
- ≥ 12 citations spot-checked against their sources, recorded in `09-verification.md`.
- The capability matrix has no empty cells; the event catalog covers F1–F9 plus
  registration/capability/heartbeat; the threat model pairs every threat with a test; the
  roadmap places every feature and every adapter.
- The open questions are answered by the user and recorded in `07`.
- `git status` shows only `docs/design/` changes; no harness config was modified; no service
  was started.

**Tests.** The verification script (`§7`) plus a human read-through.

---

## Phase 1 — Static mockup (design approval gate)

**Scope.** A static, no-build HTML/CSS/JS mockup under `mockups/`, opened from the filesystem,
with **synthetic data** for a mixed-harness roster. This is a *design artifact*, deliberately
not the Leptos app: it exists to settle layout, states and tokens before any Rust is written.
The shipped UI is rebuilt in Leptos in Phase 3 from the same markup and tokens.

- 8 agents: 2× omp, 2× Claude Code, 2× Codex, 1× opencode, 1× generic-CLI (so every
  capability combination appears: idle-wake yes/no, usage known/unknown, hooks yes/no).
- 5 board columns, 14 tasks, 4 solved with evidence, 1 flag masked, 1 duplicate warning.
- 3 alerts: one stuck, one loop, one spend.
- A nudge, a thread with 3 replies, a `delivery pending` message, one `unknown` spend.
- All states: empty (no session), loading skeleton, disconnected banner, error panel,
  session-ended, read-only history mode.
- Light + dark, keyboard navigation, skip link, focus rings.

**Exit criteria.**

- Every screen in `05 §4`–`§14` exists as a route in the mockup.
- The design tokens in `05 §2` are the only colours/type sizes used (a grep proves it).
- `axe-core` (run in a headless browser, offline copy) reports **0 violations** on every
  screen in both themes.
- No remote assets: a test fails on any `http(s)://` in `src`/`href`/`url()`.
- Status is never conveyed by colour alone: a manual audit row per state in `01`… actually
  per screen, recorded in `mockups/AUDIT.md`.
- The user approves (this is the gate; nothing in Phase 2 starts before it).

**Tests.** Static checks (grep for tokens/assets), axe run, a Playwright script that
tabs through every screen and asserts focus order, and a screenshot diff per theme.

**Benchmarks.** None (static). Measure and record: mockup weight ≤ 120 KiB total, first
paint < 100 ms from `file://`.

---

## Phase 2 — Hub core + daemon + CLI

**Scope.**

- `crates/core`: envelope, event catalog + schemas, reducers (`roster`, `board`, `alerts`,
  `spend`, `evidence`), ids, limits, error codes, version constants.
- `crates/store`: SQLite WAL, append path, hash chain, snapshots, blob store, replay ranges,
  append-only triggers.
- `crates/hub`: axum server, tailnet bind + refusal, join/token lifecycle, SSE with
  `Last-Event-ID`, POST envelopes with idempotency, projection endpoints, `/healthz`,
  `/metrics`, auth middleware, host-only verbs.
- `crates/daemon`: Unix socket/named pipe, NDJSON, per-agent queues, hub client with resume
  persistence, adapter host (no adapters yet).
- `crates/cli`: `host`, `join`, `watch` (plain tail), `send`, `ask`, `listen`, `tasks`,
  `claim`, `release`, `solve`, `who`, `context`, `status`, `doctor`, `stop`.
- No dashboard yet (a JSON-only `/` returning a placeholder).

**Exit criteria.**

- `warroom host` on a tailnet node binds only the tailnet IP; `--bind 0.0.0.0` exits 2.
- Two daemons on two machines exchange 1 000 messages with **zero loss and zero duplicates**
  across three forced reconnects.
- `kill -9` the hub mid-append, restart: the last event is either fully present or absent;
  `doctor --verify-log` passes; `seq` continues.
- The event log rejects `UPDATE`/`DELETE`; the hash chain verifies over 100 k events.
- Token hashing: after a full session, no raw token appears in any file under the data dir
  (grep test).
- `warroom ask` times out cleanly and records `message.failed{expired}`.
- The CI dependency check proves `warroom-hub` does not link `warroom-adapters`.

**Tests.**

| Kind | What |
|---|---|
| unit | envelope validation, seq assignment, idempotency table, hash chain, snapshot round-trip, reducer determinism |
| integration | two-daemon message exchange; join/leave/revoke; SSE resume; rate limits; 413/422 paths |
| property (proptest) | seq monotonic + gap-free under arbitrary append/restart interleavings; replay(snapshot + tail) == replay(from 0); idempotent retry returns the same seq |
| fuzz (cargo-fuzz, nightly) | envelope JSON parser, SSE `Last-Event-ID` parser, event upcasters |
| chaos | `kill -9` hub and daemon at 200 random points; assert no torn event, no duplicate delivery |
| a11y/UI | none yet |

**Benchmarks (proposed, measured here).**

| Metric | Proposed target | Method |
|---|---|---|
| append throughput | ≥ 5 000 events/s (`synchronous=NORMAL`), ≥ 1 500/s (`FULL`) | 100 k synthetic envelopes, single writer |
| fan-out p50/p99 (loopback, 8 subscribers) | ≤ 3 ms / ≤ 12 ms | timestamp at append, at socket write |
| fan-out p50/p99 (tailnet, same region) | ≤ 25 ms / ≤ 80 ms | two machines, 10 k messages |
| cold start to listening | ≤ 150 ms warm FS, ≤ 400 ms cold | hyperfine, release build |
| idle RSS (hub / daemon) | ≤ 40 MiB / ≤ 25 MiB | `/proc/self/status` sampler |
| loaded RSS (8 agents, 100 k events) | ≤ 120 MiB | same |
| binary size (linux-musl, stripped) | ≤ 22 MiB | `ls -l` |
| reconnect + replay 10 k events | ≤ 300 ms | client timer from reconnect to last seq |

---

## Phase 3 — Live dashboard

**Scope.** All screens from `05` against real projections and the SSE stream: header, roster,
board ribbon + `/board`, feed with filters, inspector (message/task/agent/evidence),
alerts, nudge, replay/history, settings, landing/join/ended. The UI is the **Leptos 0.8 CSR
wasm app** of `crates/dashboard-ui` (Q1 answer), built with `trunk build --release`, with the
output committed under `crates/dashboard/dist/` and embedded via `rust-embed`. Server-side
Markdown → sanitized HTML is unchanged. Light/dark, keyboard, WCAG AA.

**Exit criteria.**

- Every screen from Phase 1 is live and matches the approved mockup (screenshot diff ≤ 2 %
  per screen, reviewed).
- `trunk build --release` from the committed sources reproduces `crates/dashboard/dist/`
  byte-for-byte; CI fails on a diff (the committed artifact stays honest).
- The wasm bundle instantiates and paints the first feed row in ≤ 400 ms on the tailnet; a
  forced instantiation failure shows the error panel, not a blank page.
- `cargo tree -p warroom-hub | grep -E 'leptos|wasm-bindgen'` is empty (the framework never
  enters the native binary).
- Dashboard actions are impossible without the right role: peer sees no host controls;
  observer sees no composer; a peer POST to `/nudge` is `403`.
- XSS corpus (60 payloads) renders inert; a headless run makes **zero cross-origin
  requests**; CSP has no `unsafe-inline`.
- The feed stays at 60 fps while 50 messages/s arrive (no layout thrash; only the arrival
  tint animates).
- `prefers-reduced-motion` removes all transitions; the axe run is still 0 violations.
- A 100 k-event session opens and scrubs with no >200 ms main-thread block.

**Tests.** snapshot tests (insta) for every component state; Playwright flows (join, claim,
solve, nudge, scrub, reveal flag); the XSS corpus; axe; a load test with a synthetic feed.

**Benchmarks (proposed).**

| Metric | Proposed target |
|---|---|
| first contentful paint (tailnet) | ≤ 250 ms |
| wasm bundle (`dashboard_bg.wasm`) | ≤ 1.6 MiB raw, ≤ 500 KiB gzip |
| JS glue + CSS | ≤ 60 KiB raw, ≤ 15 KiB gzip |
| interaction latency (filter, open inspector) | ≤ 50 ms p95 |
| scrub to a snapshot at seq N (100 k events) | ≤ 120 ms p95 |
| memory, 4 h open session | ≤ 180 MiB tab RSS |

---

## Phase 4 — Universal integration, conformance kit, adapters

Order is deliberate: **T1 → T2 → conformance → adapters**, because every adapter reuses the
CLI and MCP surfaces and is validated by the kit.

### 4.1 T1: CLI + instruction files

**Scope.** `warroom setup` skeleton (plan → diff → confirm → write → verify), the marker
block, `warroom context` with the nonce gate, `warroom doctor` harness checks, and the
`generic-cli` profile.

**Exit criteria.** A fresh repo + a plain shell agent can: call `context`, see the scope,
list peers, claim, send, solve with evidence, and appear correctly in the dashboard —
with `can_receive_while_idle=false` shown honestly. `setup` twice is a no-op; `uninstall`
restores the file byte-for-byte.

### 4.2 T2: `warroom mcp`

**Scope.** rmcp stdio server exposing the unprivileged operations; tool schemas generated
from the same definitions as the CLI.

**Exit criteria.** `initialize`/`tools/list`/`tools/call` pass the kit for all four harness
clients (each one is driven by a mock client in the kit, plus one live smoke test per
harness). No privileged tool exists. A 1 MiB argument is refused with a message the model
can read. The server exits cleanly when the daemon disappears.

### 4.3 Conformance kit

**Scope.** The 16 scenarios of `08 §4`, offline mode first, `--live` second; report JSON;
`verified` capability ingestion.

**Exit criteria.** The kit passes against the mock agent and the mock hub; it fails
deliberately when a scenario is broken (a self-test with a `BrokenAdapter`); the report is
deterministic (same fixtures ⇒ same JSON except timestamps).

### 4.4 Adapters, in order

Each adapter has the same exit bar plus its own.

| Order | Adapter | Why here | Adapter-specific exit criteria |
|---|---|---|---|
| 1 | **omp** | We run inside it; the extension API is the richest (in-process wake + per-turn usage); it validates the T3 contract end-to-end | extension loaded via `--trusted-extension`; a message wakes an idle session in ≤ 1.5 s p50; `turn_end` usage appears in the dashboard; no polling |
| 2 | **Claude Code** | Largest install base; `asyncRewake` is documented and needs no settings change | `Stop`+`SessionStart` watcher wakes an idle session; `PostToolUse` injects mid-turn; `claude agents --json` drives status; cost from the statusline wrapper or `unknown` |
| 3 | **Codex** | Hook surface exists but wake requires the app-server; more moving parts | app-server `thread/queue/add` wakes an idle thread; `Stop` hook continuation works as fallback; tokens from `tokenUsage`, cost `unknown` |
| 4 | **opencode** | HTTP wake is strong, but the shared-service discovery + Basic auth add setup steps | `POST /session/{id}/prompt` wakes; durable log drives status/usage; a second server is detected and refused |
| 5 | **generic-mcp / generic-cli** | Regression floor for "any other harness" | both pass the kit with honest `false` capabilities |

**Phase 4 exit criteria (all adapters).**

- All four adapters + two generic profiles pass the offline kit; each passes `--live` once
  on a scratch repo, report committed under `crates/conformance/reports/`.
- A **mixed-harness session** (one machine omp + Claude, another Codex + opencode) runs a
  20-minute scripted CTF-style exercise: 10 tasks, 6 solved with evidence, 2 nudges, 0 lost
  messages, every agent's status correct within 5 s.
- Killing any one harness mid-turn leaves the session consistent and the dashboard shows
  `offline` + queued mail; restarting it delivers the queue exactly once.
- Each adapter declares its capabilities, and the dashboard shows verified vs declared
  correctly for all six rows.

**Tests.** Kit scenarios; a per-adapter recorded-payload fixture suite; live smoke tests in
CI only on Linux (the other OSes run offline fixtures); a "harness upgrade" test that replays
the previous version's fixtures and reports which mappings changed.

**Benchmarks (proposed).**

| Metric | Proposed target |
|---|---|
| message → agent awareness, omp (idle) | p50 ≤ 1.5 s, p99 ≤ 4 s |
| … Claude Code (asyncRewake, idle) | p50 ≤ 3 s, p99 ≤ 8 s |
| … Claude Code (PostToolUse, mid-turn) | ≤ 1 tool call |
| … Codex (app-server, idle) | p50 ≤ 2 s, p99 ≤ 5 s |
| … opencode (HTTP, idle) | p50 ≤ 1.5 s, p99 ≤ 4 s |
| … generic CLI (queued) | next turn; **correctness** target: delivered exactly once, `delivery_pending` visible within 5 s |
| setup duration (per harness, warm) | ≤ 2 s + user reading time |
| conformance run (offline, 16 scenarios) | ≤ 20 s |

---

## Phase 5 — Features 2–9, in dependency order

The order is forced by data dependencies: detection needs only the log (so it comes first);
evidence needs blobs; CTFd needs evidence; replay needs snapshots (Phase 2) but is only worth
building when reducers are stable; the report needs replay's determinism; Discord is last
because it consumes everything and must never block anything.

### 5.1 F4 — Stuck / loop / spend detection

**Scope.** `alert.raised/resolved`, `loop.detected`, `agent.usage` ingestion, thresholds,
auto-pause of delivery, the alerts screen.

**Exit criteria.** A scripted stuck agent alerts at the soft threshold, not before; a
ping-pong pair produces exactly one loop alert; a session with no usage data shows `unknown`
everywhere and never a number; auto-pause stops delivery and the queue is preserved.

**Tests.** Deterministic clock injection; the loop corpus (12 pairs, 6 true / 6 false);
property test: alert ids are unique and idempotent per `(kind, subject)`.

### 5.2 F2 — Evidence

**Scope.** Blob store, encryption for flags, `evidence.added/revealed/reviewed`, the evidence
viewer, the Tier-1 `solve --flag/--writeup/--evidence` path.

**Exit criteria.** A flag never appears in the event log, the report, or any log line;
reveal requires the host token and appends `evidence.revealed`; a 5 MiB PNG is accepted and
an SVG renamed `.png` is rejected; a missing blob renders a stable placeholder.

**Tests.** Type sniffing corpus (20 files); EXIF stripping; encryption round-trip; the
redaction fuzz corpus of `04 T10`.

### 5.3 F5 — Host nudge

**Scope.** `nudge.sent`, the composer, delivery states.

**Exit criteria.** Nudge is host-only (peer `403`); the scope line is auto-inserted and not
editable; nudge to an unwakeable agent shows `delivery pending`; a nudge cannot change the
scope digest.

### 5.4 F3 — CTFd

**Scope.** `PlatformAdapter` trait with four modes — `ctfd` (sync + submit), `import` (URL or
`challenges.json`; no submit), `manual` (host-typed tasks), `custom` (host daemon runs a
host-configured submit hook; the hub only asks) — plus challenge sync, propose/confirm,
optional auto-submit behind two switches, kill switch, attempt ledger (`07 §1.2`).

**Exit criteria.** Against a mock CTFd: propose/confirm sends exactly one attempt; dedupe on
`(challenge, flag hash)`; 6th attempt on one challenge refused locally; `paused` /
`ratelimited` / `authentication_required` stop the worker; kill switch stops within one tick;
the token appears in no event, report, or log.

**Tests.** The mock CTFd matrix (5 statuses × 4 policies); a property test that the attempt
counter never exceeds the cap under concurrent proposals.

### 5.5 F8 — Duplicate-work detection

**Scope.** Feature extraction (targets, paths, approach shingles), `duplicate.work_detected`,
board chip + alert row with the explain string.

**Exit criteria.** ≥ 2 matched features required; the explain string names them; 10 labelled
pairs produce 0 false positives on the "shared CTF host" case; warn-only (no blocking);
the score is shown next to the features, never alone.

### 5.6 F6 — Replay / history mode

**Scope.** `GET /snapshot?through`, range replay, the scrubber, read-only mode,
`audit.replay_opened`, identical redaction.

**Exit criteria.** Scrubbing to any seq reconstructs exactly the state the reducers had at
that seq (property test over 100 random seqs); history is read-only in the UI and the API
(`POST` rejected); a flag is masked in history identically to live (shared-function test);
opening history is itself audited in the live session.

### 5.7 F9 — Report

**Scope.** Markdown + single-file HTML, manifest, determinism, redaction levels, reveal
flow.

**Exit criteria.** Regenerating from the same log + blobs is byte-identical (golden test,
3 runs); the HTML has no JS and no remote assets; reveal appends `evidence.revealed` before
building; a missing blob yields a stable placeholder; the manifest hash matches the
`report.generated` event.

### 5.8 F7 — Discord notifications

**Scope.** Webhook secret handling, fixed payload allowlist, header-driven rate limiting,
`notify.*` events, per-class toggles, a test button.

**Exit criteria.** The payload schema is exactly the allowlist (golden file +
`additionalProperties:false`); 12 000 generated secrets never appear in a payload; a 429
honours `Retry-After` and retries once; the webhook URL is never returned to the browser
after save; the feature is off by default.

### Phase 5 exit criteria (whole phase)

- Every feature's section in `05 §15` has a passing acceptance test named after it.
- A 90-minute full-dress session exercises all nine features and produces a report whose
  manifest verifies.
- No feature regressed Phase 2–4 benchmarks by > 15 %.

**Benchmarks (proposed).**

| Metric | Proposed target | Where |
|---|---|---|
| alert evaluation (8 agents, 10 k events) | ≤ 5 ms per append, ≤ 50 ms on a 5 s tick | 5.1 |
| blob write 5 MiB PNG (hash + encrypt + fsync) | ≤ 60 ms p95 | 5.2 |
| CTFd sync (24 challenges) | ≤ 800 ms p95 against a local mock | 5.4 |
| duplicate-work scan over 100 tasks | ≤ 20 ms per new claim | 5.5 |
| snapshot load at seq N (100 k events) | ≤ 120 ms p95 | 5.6 |
| report generation (10 k events, 20 blobs) | ≤ 500 ms p95, byte-identical across 3 runs | 5.7 |
| Discord delivery (1 embed, 429-free) | ≤ 300 ms p95; 0 payloads over the allowlist | 5.8 |

---

## Phase 6 — Hardening and release to the group

**Scope.** `dist.sh`, checksums, the version-gate UX, an archive/restore path, a one-page
runbook, the **feature-gated ratatui TUI** (`--features tui`: roster, feed, board, no writes
except nudge), and a dry run with all four friends.

**Exit criteria.**

- Three OS binaries built from a clean checkout with `--locked`, each printing a sha256;
  a join from each OS succeeds against a hub on a fourth.
- A version-mismatched client fails with the exact rebuild message and spends no invite.
- Archive → delete → restore reproduces the report byte-for-byte.
- `doctor` is green on all four machines (tailnet, whois, serve-config clean, digests, log
  chain, supply chain).
- The TUI (feature-gated) shows the same roster/feed/board state as the dashboard within 1 s
  and can send a host nudge; the default build does not contain it.
- The group completes one real session without a host intervention that requires a terminal.

---

## 6. Traceability

### 6.1 Features → phase

| Feature | Phase | Gate |
|---|---|---|
| F1 Dashboard | 3 | Phase 3 exit |
| F2 Evidence | 5.2 | flag never in log; reveal audited |
| F3 CTFd | 5.4 | propose/confirm + caps + kill switch |
| F4 Stuck/loop/spend | 5.1 | `unknown` never estimated |
| F5 Nudge | 5.3 | host-only + scope line |
| F6 Replay | 5.6 | state equality at any seq |
| F7 Discord | 5.8 | fixed payload; off by default |
| F8 Duplicate work | 5.5 | explainable, warn-only |
| F9 Report | 5.7 | byte-deterministic |

### 6.2 Harness adapters → phase

| Adapter | Phase | Gate |
|---|---|---|
| generic-cli | 4.1 | kit offline |
| generic-mcp | 4.2/4.5 | kit offline |
| omp | 4.4 #1 | idle wake ≤ 1.5 s p50 |
| Claude Code | 4.4 #2 | asyncRewake wake + `agents --json` status |
| Codex | 4.4 #3 | app-server queue wake |
| opencode | 4.4 #4 | HTTP prompt wake + durable log |

### 6.3 Benchmarks → phase measured

| Benchmark | Measured in |
|---|---|
| append throughput, fan-out loopback, cold start, idle/loaded RSS, binary size | 2 |
| FCP, bundle size, interaction latency, scrub latency, tab memory | 3 |
| message→awareness per harness, setup duration, conformance duration | 4 |
| report generation time, alert evaluation cost | 5 |
| cross-OS join, archive/restore | 6 |

---

## 7. Verification of this design package

Run from the repo root; every command must succeed.

```bash
# 1. all eight documents exist and are non-empty
for f in 01-findings 02-rust-stack 03-architecture 04-threat-model \
         05-dashboard-spec 06-roadmap 07-open-questions 08-harness-integration; do
  test -s "docs/design/$f.md" || { echo "MISSING $f"; exit 1; }
done

# 2. required sections present (one grep per deliverable's contract)
grep -q '^## 2. Architecture'            docs/design/01-findings.md
grep -q '^## 2. Evaluations'             docs/design/02-rust-stack.md
grep -q '^## 6. Event catalog'           docs/design/03-architecture.md
grep -q '^## 4. STRIDE table'            docs/design/04-threat-model.md
grep -q '^## 15. Feature sections'       docs/design/05-dashboard-spec.md
grep -q '^## Phase 5'                    docs/design/06-roadmap.md
grep -q '^## 2. Capability matrix'       docs/design/08-harness-integration.md

# 3. capability matrix: 6 profiles, no empty cells
python3 docs/design/check_design.py matrix

# 4. event catalog covers F1..F9 + registration/capability/heartbeat
python3 docs/design/check_design.py events

# 5. threats: every Tn has a Mitigation and a Test
python3 docs/design/check_design.py threats

# 6. roadmap: every feature and adapter has a phase
python3 docs/design/check_design.py roadmap

# 7. no implementation outside docs/
git status --porcelain | grep -v '^.. docs/design/' && exit 1 || true
```

`docs/design/check_design.py` is a ~150-line checker committed with the package (it is a design
artifact, not product code). It parses the Markdown tables and fails on: a matrix cell that
is empty, a feature missing from the event coverage matrix, a threat without both a
mitigation and a test, a feature or adapter without a phase.

**Citations.** Twelve are spot-checked in the session that produced this package, by
re-reading the cited source: `CA:SPEC.md:159-166`, `CA:src/collab/server/store.py:43-44`,
`CA:src/collab/server/hub.py:155-175`, `CA:docs/security.md:34-36`,
`CA:src/collab/skills.py:84-96`, `CA:pyproject.toml:11`, the A2A 1.0 method list, the CTFd
attempt handler, the Discord rate-limit page, the arrayref advisory + blog, the Claude
cross-session-messaging page (idle wake), and the Tailscale whois response shape.
