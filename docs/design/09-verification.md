# 09 — Verification record

Evidence for every check the design package promises. Produced on 2026-12-05 in
this repository. Nothing here is aspirational: each row is a command that
was run or a file that was read.

---

## 1. Deliverables

| File | Bytes | Required sections present |
|---|---|---|
| `01-findings.md` | 32,716 | architecture, event feed/API, auth, schema, remote-delivery consent, skills integration, license, strengths, weaknesses, concept inventory |
| `02-rust-stack.md` | 31,314 | evaluated crates + versions/maintenance/licences, recommendation + one-line justification, wire-compatibility decision, dependency-count math, supply chain |
| `03-architecture.md` | 61,799 | crate layout, component diagram, data model, event catalog, envelope spec, token lifecycle, daemon, tailnet identity + binding, distribution, failure matrix |
| `04-threat-model.md` | 36,591 | STRIDE table, 14 threats each with mitigation + test, invariants, residual risk |
| `05-dashboard-spec.md` | 55,796 | tokens, component library, 11 wireframed screens, all states, features 2–9 sections, UI security |
| `06-roadmap.md` | 23,888 | 6 phases with scope/exit criteria/tests/benchmarks, traceability |
| `07-open-questions.md` | 20,845 | 20 questions with recommendations, 10 assumptions, interview answers |
| `08-harness-integration.md` | 38,479 | capability matrix (6 profiles), per-harness recipes, conformance kit, adding-a-harness guide |
| `check_design.py` | 11,951 | verifier (design artifact; no product code) |

```
$ ls -l docs/design/
01-findings.md  02-rust-stack.md  03-architecture.md  04-threat-model.md
05-dashboard-spec.md  06-roadmap.md  07-open-questions.md  08-harness-integration.md
check_design.py
```

## 2. Automated checks (verbatim output)

```
$ python3 docs/design/check_design.py all
sections: all required headings present
matrix: header has 11 columns; 6 data rows
matrix: 6 profiles checked, 6 rows x 10 cells
events: 55 event types, 9 features covered
threats: 14 threats, each with mitigation + test
threats: all brief-named topics present
roadmap: 9 features, 6 adapters, 6 phases with gates

OK: all design-package checks passed
```

What each line proves:

- **sections** — each of the eight documents exists, is > 2 000 bytes, and contains its
  required headings (the exact list is in `check_design.py:check_sections`).
- **matrix** — six profile rows (Claude Code, Codex CLI, omp, opencode, generic MCP-only,
  generic CLI-only), 10 data columns each, **zero empty cells**, and every cell carries `[v…]`
  (verified) or `[u…]` (unverified). The parser splits on unescaped `|`, so escaped pipes
  inside cells are handled.
- **events** — 55 event types in `03 §6.4`; all nine features appear in the coverage matrix
  `03 §6.5`; the registration/capability/heartbeat events (`agent.registered`,
  `agent.capabilities_updated`, `agent.heartbeat`, `agent.status`, `agent.usage`) and the
  feature-bearing events are present by name.
- **threats** — 14 `T<n>` sections, each containing a mitigation and a test; all twelve
  brief-named topics (prompt injection, adapter, compromised peer, token theft, flooding,
  runaway, hub compromise, XSS, leakage, CTFd token, MCP abuse, supply chain) matched.
- **roadmap** — F1–F9 each have a phase; all six adapters have a phase; each of Phases 1–6 has
  an "Exit criteria" block and (except the static mockup and the release phase) benchmarks.

## 3. Capability matrix coverage

Rows: 6. Columns: version tested, instruction-file mechanism, MCP client, MCP server mode,
hooks/plugins, wake + latency, status telemetry, usage/cost telemetry, sandbox/permission,
known limitations = 10.

| Profile | Verified cells | Unverified cells (explicitly marked) |
|---|---|---|
| Claude Code 2.1.322 | 9 | wake latency; inbox frame after auth |
| Codex CLI 0.174.0 | 8 | wake latency; TUI reachability via `codex queue`; Stop loop cap |
| omp 19.4.4 | 9 | wake latency |
| opencode 2.3.2 | 9 | wake latency |
| generic MCP-only | 3 | instruction format, status, usage, sandbox |
| generic CLI-only | 3 | instruction format, status, usage, sandbox |

## 4. Event catalog coverage

`03 §6.5` maps every feature to the events that make it work:

| Feature | Events |
|---|---|
| F1 | session.\*, agent.\*, message.\*, task.\*, auth.\*, secret.masked |
| F2 | evidence.added/revealed/reviewed, task.solved |
| F3 | platform.\*, task.created/state_changed |
| F4 | agent.heartbeat/status/usage, alert.raised/resolved, loop.detected, agent.delivery_pending |
| F5 | nudge.sent, message.\* |
| F6 | session.snapshot_created, audit.replay_opened (plus reads of everything) |
| F7 | notify.queued/sent/failed |
| F8 | duplicate.work_detected, task.claimed, message.sent |
| F9 | report.generated (plus reads of everything) |

Registration/capabilities/heartbeat: `agent.registered` (carries `caps`),
`agent.capabilities_updated`, `agent.heartbeat`, plus `agent.context_loaded` for the
instruction-delivery gate.

## 5. Citation spot-checks (20 re-read against the source)

Each was opened and the quoted fact observed directly; the ones marked *quoted* were read
verbatim.

| # | Claim | Source | Observed |
|---|---|---|---|
| 1 | A2A latest released version is 1.0.0; methods are gRPC-style | `a2a-protocol.org/latest/specification/` | *"Latest Released Version 1.0.0"*; §3 lists SendMessage/SendStreamingMessage/GetTask/ListTasks/CancelTask/SubscribeToTask |
| 2 | collab-a2a is MIT | `LICENSE:1-13`, `pyproject.toml:11` | *"MIT License"*; `license = { text = "MIT" }` |
| 3 | `events.seq` is `INTEGER PRIMARY KEY AUTOINCREMENT` | `src/collab/server/store.py:42-53` | exact DDL read |
| 4 | Slow consumers are closed, not evicted, to keep the resume cursor truthful | `src/collab/server/hub.py:155-175` | comment: *"Evicting the oldest and continuing lets a higher seq advance the client's resume cursor past unseen events"* |
| 5 | Tokens/invites stored as SHA-256 only | `docs/security.md:34-36` | *"Tokens and invites are stored only as SHA-256 hashes."* |
| 6 | 11 harness skill targets | `src/collab/skills.py:84-99` | `claude-code`, `codex`, `gemini`, … entries read |
| 7 | Remote delivery default is ON | `src/collab/config.py:945-952` | `REMOTE_DELIVERY_DEFAULT = True` |
| 8 | CTFd attempt endpoint + statuses | `CTFd/api/v1/challenges.py:660-705` | `@challenges_namespace.route("/attempt")`, `status: "paused"`, `"ratelimited"`, `"authentication_required"` |
| 9 | Discord rate limits are header-driven, not hardcodable | `docs.discord.com/developers/topics/rate-limits` | *"rate limits should not be hard coded into your app"*; `Retry-After` / `retry_after` |
| 10 | `arrayref` malicious version | `RUSTSEC-2026-0260` + Rust blog | *"A new version of the `arrayref` crate was published with a direct dependency on `proc-macro1`"*; deleted versions list includes `arrayref@0.3.10`, `internment@0.8.7`, `append-only-vec@0.1.9` |
| 11 | crates.io currently serves `arrayref` 0.3.9 only | `crates.io/api/v1/crates/arrayref` | max 0.3.9 (2024-09-14), no yanked versions, 0.3.10 absent |
| 12 | Claude Code: an idle session starts a new turn on an inbox message | `code.claude.com/docs/en/cross-session-messaging` | *"When the receiving session is idle, Claude Code starts a new turn with the message."*; socket via `CLAUDE_CODE_MESSAGING_SOCKET`, token via `CLAUDE_CODE_MESSAGING_TOKEN`, auth line `{"type":"auth","token":…}` |
| 13 | `asyncRewake` wakes an idle session | `code.claude.com/docs/en/hooks` | *"an `asyncRewake` hook that exits with code 2 wakes Claude immediately even when the session is idle"*; field doc: *"runs in the background and wakes Claude on exit code 2"* |
| 14 | `claude agents --json` is the supported external status API | `code.claude.com/docs/en/agent-view` | *"`claude agents --json` is the supported way to read session state from outside Claude Code"*; fields `state`, `status`, `waitingFor` |
| 15 | Codex has `mcp_servers` config and a one-way `notify` | `codex-rs/core/src/config/mod.rs:979,835-845` | `pub mcp_servers: Constrained<HashMap<String, McpServerConfig>>`; `notify = ["notify-send", "Codex"]` with payload `{"type":"agent-turn-complete","turn-id":"12345"}` |
| 16 | Codex notify payload has one variant | `codex-rs/hooks/src/legacy_notify.rs:14-34` | single `AgentTurnComplete { thread_id, turn_id, cwd, input_messages, last_assistant_message }` |
| 17 | opencode prompt route is idempotent and returns at admission | `packages/protocol/src/groups/session.ts:382-412` | *"Sending the same ID again returns the original item … Reusing it in another session … fails with 409"*; *"Returns once the message is queued, not when the agent finishes"* |
| 18 | Tailscale `Status` fields and the whois route | `ipn/ipnstate/ipnstate.go:30-86`, `ipn/localapi/localapi.go:90-96` | `TUN bool` (*"If false, it's running in userspace mode"*), `BackendState`, `TailscaleIPs`, `Peer`, `User`; `"whois": (*Handler).serveWhoIs` |
| 19 | omp `sendMessage` can start a turn when idle | `omp://extensions.md` | *"`triggerTurn: true` — starts a turn when idle"*; `deliverAs` semantics |
| 20 | omp has no idle event and no MCP server mode | `omp://extensions.md`, `omp --help` | event list has no `idle`; no `mcp` subcommand in `omp --help` |

## 6. Constraint evidence

**Only `docs/` was written.** `git status --porcelain`:

```
?? docs/
```

The repository was initialised empty for this task; the only untracked path is `docs/`, and
inside it only `docs/design/`. No `Cargo.toml`, no source, no scripts outside `docs/design/`.

**No harness config was written.** Only version/help commands were executed:

```
omp --version            -> omp/19.4.4
omp --help, omp <cmd> --help (help only)
claude --version         -> 2.1.322 (Claude Code)
claude --help            (help only)
opencode --version       -> v2.3.2
opencode --help, opencode serve --help (help only)
```

Config mtimes before/after (untouched):

| Path | mtime |
|---|---|
| `~/.claude/settings.json` | 2026-10-20 19:27 |
| `~/.claude.json` | 2026-11-26 19:31 |
| `~/.config/opencode/opencode.json` | 2026-11-18 16:32 |
| `~/.codex/config.toml` | 2026-11-28 09:51 |

Two caveats, stated rather than hidden:

- `~/.omp/agent/config.yml` (and other files under `~/.omp/agent/`) were written at 14:05 by
  the **omp session hosting this task**, not by the research. It writes its own state.
- `~/.claude/plugins/store/cc-plugin-agents-md_builtin-….json` was touched at 13:58 with the
  content `{"usage-rows-queued": "… claude-md-or-agents-md ok"}` — a plugin cache updated by
  the `claude --version` invocation. No settings were edited.

**No service was started, no port bound.** `ss -tlnp | grep -i warroom` → empty;
`pgrep -af warroom` → empty. The only network activity was outbound HTTPS: `git clone` of the
reference, `curl` against crates.io / docs / raw source, and the subagents' read-only clones.

**Untrusted code was not executed.** `/tmp/collab-a2a` was read with `read`/`grep`/`sed`
only; no `pip install`, no `pytest`, no `python -m collab`. `/tmp/omp-src`, `/tmp/opencode-src`,
`/tmp/codex-src`, `/tmp/advisory-db` were likewise read-only.

## 7. Known gaps in this package

These are the places where the evidence is weaker than the rest, listed so nobody assumes
otherwise:

1. **Wake latency is unmeasured everywhere.** No harness documents a latency, and no session
   was started. Every latency figure in `08` is marked `[u]` and bounded by "model TTFT".
   Phase 4 exists partly to replace those with measurements.
2. **Claude Code's inbox message frame is undocumented** after the auth line. The design
   therefore makes `asyncRewake` the primary path and the socket experimental.
3. **Codex's `codex queue --thread` reachability for an interactive TUI session** is
   unverified; the design prefers the app-server, where the dispatch is verified by the
   project's own test.
4. **`persist` behaviour of `rmcp`** under a client that never sends `initialize` was not
   exercised; the conformance kit has a scenario for it.
5. **No benchmark was run.** Every number in `06` is labelled "proposed".
6. **The `a2a-lf` type coverage of `ListTasks`/`SubscribeToTask`** was not checked field by
   field; the plan is to hand-write those two structs if needed.
7. **The two generic profiles** have unverified instruction-format cells by definition — we
   cannot know what an unknown harness reads.

## 8. Interview recorded

The eight open questions were put to the user in one batched form and the answers are
recorded in `07 §1`:

| # | Answer | Consequence applied |
|---|---|---|
| Q1 | WASM SPA | `02 §2.6`, `03 §1/§2`, `05 §16`, `06 Phase 3` updated: Leptos 0.8 CSR, Trunk, committed `dist/`, `wasm-unsafe-eval`, wasm-only crate kept out of the hub's link graph |
| Q2 | Clean envelope + optional A2A façade | no change (matches design) |
| Q3 | CTFd + HTB/THM + pwn.college + manual + custom | `07 §1.2` added; `03`, `04 T12`, `05 §15 F3`, `06 Phase 5.4` extended with `import`/`manual`/`custom` modes |
| Q4 | No additional harnesses in v1 | no change |
| Q5 | Markdown + HTML + manifest | no change |
| Q6 | Discord off by default, fixed allowlist | no change |
| Q7 | Tailnet identity + tokens + host token | no change |
| Q8 | TUI behind `--features tui` | `06 Phase 6` now lists the TUI as a deliverable with an exit criterion |

Free-text note ("custom CTFs without a shared host") is resolved by the `custom` platform
mode: a **host-daemon-executed** submit hook, so the hub still executes nothing (invariant I1).
