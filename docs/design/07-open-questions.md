# 07 — Open questions, assumptions, and decisions

Everything here is unresolved *by design*: either it is a product judgement only the group
can make, or it depends on facts we cannot know from the outside (which CTF platform they
play, which harnesses they will add). Each item has a **recommended default** so the build
can proceed without blocking, and a note on what changes if the answer differs.

§1 records the answers from the design interview. §2 is the question list. §3 lists the
assumptions the whole package rests on — if one of those is false, the affected documents
say so explicitly.

---

## 1. Interview answers (recorded 2026-12-05)

| # | Question | Answer | Effect on the design |
|---|---|---|---|
| Q1 | Dashboard stack | **WASM SPA** | **Overrides the recommendation.** The dashboard becomes a Leptos 0.8 CSR app (`crates/dashboard-ui`), built with Trunk, with the built `dist/` (wasm + JS glue + CSS) committed and embedded, so `cargo build --release --locked` still needs no Node. CSP gains `'wasm-unsafe-eval'`. See §1.1. |
| Q2 | Wire compatibility | **Clean envelope + optional A2A façade** | Matches the recommendation. A2A façade stays feature-gated and off by default (`03 §7.6`). |
| Q3 | CTF platforms | **CTFd, HTB/THM (read-only), pwn.college, manual, plus custom CTFs without a shared host** | Extends the platform layer: CTFd submit, manual confirm, import-only adapters, and a **host-executed submit hook** for custom platforms. See §1.2. |
| Q4 | Additional harnesses | **None for v1** | Matches the recommendation. `08 §5` is the path when that changes. |
| Q5 | Report format | **Markdown + offline HTML + manifest** | Matches. No PDF, no JSON bundle. |
| Q6 | Discord scope | **Off by default, four classes, fixed metadata allowlist** | Matches. `05 §13`, `04 T10`. |
| Q7 | Auth approach | **Tailnet identity + hashed bearer tokens + host token** | Matches. No passkey step-up. |
| Q8 | ratatui TUI | **Yes, behind `--features tui`** | Moved into Phase 6 as a real deliverable (not "if you miss it"), feature-gated, ~600 lines, no protocol change. |

Free-text note: *"We also play in a lot of CTFs that don't have a shared host like CTFd, it
might be some custom thing. so add support for stuff like that somehow."* → §1.2.

### 1.1 Dashboard: WASM SPA (Q1 overridden)

The recommendation was a static frontend; the answer is WASM. Concretely:

- **Framework: Leptos 0.8.23, CSR only** (`leptos = { version = "=0.8.23", features = ["csr"] }`).
  Chosen over Yew because Leptos' fine-grained signals update one row of the feed instead of
  diffing a virtual DOM at 50 msg/s, and over Dioxus because 0.8 is still alpha. No SSR, no
  hydration, no server-side rendering of the shell — the shell stays static HTML.
- **Build: Trunk** (`trunk build --release`), producing `dist/` with `index.html`,
  `*.wasm`, the `wasm-bindgen` JS glue and CSS. The output is **committed** so a friend with
  only a Rust toolchain can `cargo build --release --locked`; CI rebuilds it and fails on a
  diff, which is what keeps the committed artifact honest.
- **Embedding unchanged:** `rust-embed` serves `dist/` from the same origin. No CDN, no
  remote assets.
- **CSP:** `script-src 'self' 'wasm-unsafe-eval'`. `wasm-unsafe-eval` is required to
  instantiate WebAssembly; it permits wasm compilation, **not** JavaScript `eval`. The rest
  of the policy is unchanged (`default-src 'none'`, no inline scripts, `connect-src 'self'`).
- **Cost:** ~1.5 MiB wasm (≈450 KiB gzipped) in the binary, plus a `wasm32-unknown-unknown`
  target and Trunk in the developer toolchain — not in the friend's build path.
- **What does not change:** server-side Markdown → sanitized HTML (`05 §16`), the SSE
  transport, the JSON API, the design tokens, all screens.

Affected: `02 §1/§2.6/§3`, `03 §1/§2`, `05 §16`, `06 Phase 3`.

### 1.2 Custom and non-CTFd platforms (from the note)

Four platform modes, one trait:

| Mode | Sync challenges | Submit flags | Used for |
|---|---|---|---|
| `ctfd` | `GET /api/v1/challenges` | `POST /api/v1/challenges/attempt` | any CTFd instance |
| `import` | host pastes a URL or a `challenges.json`; the hub fetches/parses it once, host approves | none — host confirms manually | HTB/THM campaign pages, pwn.college, a CTF with no API |
| `manual` | host types/edits tasks on the board | none | ad-hoc, offline, "some custom thing" |
| `custom` | host supplies a `challenges.json` (documented schema) | **host-executed submit hook**: the host daemon runs a command the *host* configured, with `{challenge, flag}` on stdin, and reports `{status}` back | a bespoke CTF with an unknown API |

The `custom` hook is deliberately **not** in the hub: I1 says the hub cannot execute
anything. The host's **daemon** owns the command (configured in the host's own file, path
pinned, `0600`), the hub can only *request* a submission for a task, and the daemon applies
the same caps as CTFd (dedupe, 5/challenge, 20/min) plus its own `enabled` flag. Every
request and result is an event, so the audit trail is identical to CTFd's. If the host
prefers no automation at all, the dashboard shows a **copy-submit-command** button instead.

`import` never submits: it exists so a non-API CTF still gets a board, claims, and evidence,
with the host confirming flags by hand in the dashboard (`05 §12`). This is the mode for
HTB/THM (their rules forbid automated submission) and pwn.college.

Threat note: a compromised hub can ask the host daemon to submit flags. Impact is bounded —
wrong submissions, not code execution — and the daemon's per-challenge caps, dedupe and
`enabled` flag still apply (`04 T12`).

## 2. Questions

### Q1 — Dashboard stack: static frontend or WASM SPA?

**Answered: WASM SPA** (Leptos 0.8 CSR) — the recommendation below is **overridden**; see §1.1.

- **Options.** (a) Static HTML + ~200 lines of vanilla TS/JS + `EventSource`, committed
  `dist/`, embedded with `rust-embed`; (b) Leptos/Dioxus/Yew CSR/WASM SPA; (c) server-rendered
  HTML with htmx.
- **Original recommendation: (a)** — overridden by the answer above. Its reasoning was:
  `cargo build --release --locked` is the whole build (no Node,
  no wasm target), the CSP stays `script-src 'self'` with no `unsafe-eval`, and the binary
  grows by ~120 KiB instead of ~1.5 MiB. The dashboard is a read-mostly event feed with five
  panels; a reactive framework buys nothing at this size.
- **If you pick (b):** add a `wasm32-unknown-unknown` target + Trunk/wasm-bindgen to the
  toolchain, accept `unsafe-inline` styles or a nonce, and add ~1.5 MiB to the binary. Phase 3
  grows by roughly one phase-size. `05` §2/§16 would need a CSP rewrite.
- **Decision phase:** 1 (mockup) / 3 (live).

### Q2 — Wire compatibility: A2A façade, collab-a2a compatibility, or neither?

**Answered: clean envelope + optional A2A façade** — matches the recommendation.

- **Options.** (a) Clean warroom envelope + optional A2A v1.0 façade (feature-gated, off by
  default); (b) A2A v1.0 as the core wire; (c) collab-a2a wire-compatible.
- **Recommended default: (a).** A2A has no room/roster/broadcast/board — the reference project
  needed an extension for exactly those (`01 §3`), and a pure A2A client can only ever see its
  own task. (b) taxes the latency path for a capability no current harness uses; (c) imports
  defaults that contradict the product (public tunnel, 24 h unlimited invites).
- **If you pick (b):** Phase 2 doubles (SSE fan-out becomes a task-per-subscriber model), and
  the dashboard's feed becomes a projection over `TaskStatusUpdateEvent`s.
- **If you want (c):** we would need a compatibility shim translating 8 envelope kinds and
  ~48 routes; not recommended.
- **Decision phase:** 2 (before the protocol is frozen). Changing later is a protocol major.

### Q3 — Which CTF platforms do we actually play?

**Answered: CTFd, HTB/THM, pwn.college, manual, plus custom CTFs** — see §1.2 for the four platform modes.

- **Options.** CTFd only (the vast majority of CTFs, including all rCTF→CTFd migrations);
  rCTF (own API); HackTheBox / TryHackMe (no public submission API for teams); pwn.college;
  custom.
- **Recommended default: CTFd only in v1**, behind the `PlatformAdapter` trait, with a
  read-only "manual board" mode for everything else (challenges pasted in by the host, flags
  confirmed by the host, no submission).
- **Why:** CTFd has a documented, stable JSON API with a per-team token
  (`CTFD:CTFd/api/v1/challenges.py:660-705`); rCTF would be a second adapter with its own
  auth model; HTB/THM have no team-submission API and their ToS forbids automation.
- **If you play rCTF:** add `crates/hub/src/platform/rctf.rs` in Phase 5.4; the trait already
  fits (sync + submit + outcome), the work is auth + mapping (~1 day).
- **Decision phase:** 5.4.

### Q4 — Which additional harnesses beyond the four?

**Answered: none for v1** — matches the recommendation.

- **Options.** Cursor, Gemini CLI, Amp, Crush, Goose, Aider, Cline, GitHub Copilot CLI,
  Continue, Zed's agent, none.
- **Recommended default: none in v1.** Add per demand, in this order if asked: **Gemini CLI**
  (skills dir at `~/.gemini/skills`, per the reference's install table — `01 §7`), **Cursor**
  (`~/.cursor/skills`), then **Amp/Crush/Goose** (instruction files only, so T1-only).
- **Why:** every adapter is a maintenance contract with a harness that ships weekly. The
  conformance kit makes adding one cheap (~1–3 days), but each also needs a live test matrix.
- **Effect:** the capability matrix gains a row; no core change (enforced by CI).
- **Decision phase:** 4.5 / post-v1.

### Q5 — Report format

**Answered: Markdown + offline HTML + manifest** — matches the recommendation.

- **Options.** (a) Markdown + single-file offline HTML (no JS); (b) also PDF; (c) also a JSON
  bundle for tooling.
- **Recommended default: (a), plus a machine-readable `manifest.json`.** The HTML is the
  shareable artifact, Markdown is the editable one, the manifest is the determinism proof.
  PDF means a rendering engine (headless browser or a PDF crate) — a large dependency for a
  cosmetic gain, and it breaks byte-determinism across platforms.
- **If you want PDF:** render the HTML with the OS's print-to-PDF in a documented manual step;
  do not add a PDF crate.
- **Decision phase:** 5.7.

### Q6 — Discord scope

**Answered: off by default, four classes, fixed allowlist** — matches the recommendation.

- **Options.** (a) Off by default; four classes (agent joined, task solved, alert raised,
  session ended); fixed metadata allowlist, no message content/flags/targets; (b) on by
  default; (c) more events (every message); (d) no Discord at all.
- **Recommended default: (a).** Discord is a third-party metadata leak: the session name,
  agent display names, task ids and event classes leave the tailnet. It must be opt-in, and
  the payload must never carry content.
- **If you want (c):** refuse — per-message notification is both a leak and a rate-limit
  problem, and the dashboard already does it better.
- **Decision phase:** 5.8 (last feature, deliberately).

### Q7 — Auth approach

**Answered: tailnet identity + hashed bearer tokens + host token** — matches the recommendation.

- **Options.** (a) Tailnet identity (whois) for display + short-lived hashed bearer tokens for
  authority, host token for privileged verbs; (b) add passkey/WebAuthn "strong approval" for
  privileged actions (as the reference does); (c) tailnet identity only, no tokens.
- **Recommended default: (a).** (c) fails on shared machines and on the host's own loopback
  daemon; (b) is ~25 routes and 8 tables of machinery (`01 §5`) for a 2–4 person trusted
  group, and the reference's own docs say the human ceremony is not covered by automated
  tests. The audit log plus host-only verbs is the guardrail this product promises.
- **If you want (b):** add it in Phase 6 as a step-up for `scope.update` and
  `evidence.reveal` only; the token model stays underneath.
- **Decision phase:** 2 (token model), 6 (step-up if any).

### Q8 — Ship a ratatui TUI?

**Answered: yes, behind `--features tui`** — Phase 6 deliverable.

- **Options.** (a) No; `warroom watch` is a plain line tail (+ `--json`), the dashboard is the
  UI; (b) yes, `--features tui` with a roster + feed + board.
- **Recommended default: (a) for v1, (b) behind a feature flag in Phase 6 if you miss it.**
  The dashboard is priority #1 and a TUI is a second UI to keep in sync; `ratatui 0.30` is one
  optional dependency and ~600 lines when wanted.
- **Effect:** `05` and `06` would gain a "TUI parity" section; no effect on the protocol.
- **Decision phase:** 6.

### Q9 — Evidence encryption default

- **Recommended default: on** (`--encrypt-evidence`), flags encrypted with
  `ring::aead::CHACHA20_POLY1305` under a session key held only in host memory, so a stolen
  blob directory or an archived tarball does not reveal flags. Cost: flags are unrecoverable
  after the host process exits (the report/archive is the durable copy). If losing them is
  worse than a disk-theft risk for your group, turn it off.
- **Decision phase:** 5.2.

### Q10 — Session retention default

- **Recommended default: ask at `warroom stop`** with `keep | archive | delete`, and no
  silent default. `archive` writes `session.tar.zst` (events, blobs, report, manifest) and
  deletes the live DB. Never auto-delete without a prompt; never auto-keep forever (the log
  grows unbounded — a weakness the reference has, `01 §11 W4`).
- **Decision phase:** 2 (mechanism), 6 (default policy).

### Q11 — Auto-submit to CTFd

- **Recommended default: off.** Propose/confirm only. Auto-submit requires **two** switches
  (policy flag + kill switch armed), still capped at 5 attempts/challenge and 20/min. This is
  a deliberate friction: a wrong automated submission can lock a challenge for the team.
- **Decision phase:** 5.4.

### Q12 — One session per host process, or several?

- **Recommended default: one session per `warroom host` process**, one port, one data dir.
  Multiple concurrent sessions on one machine would need a port allocator and a
  session-selector UI, and the group has one CTF at a time.
- **If you need two:** run two processes with different `--port`/`--data-dir`; the daemon
  already keys sessions by id.
- **Decision phase:** 2.

### Q13 — TLS on by default?

- **Recommended default: off** (plain HTTP over WireGuard), with `--tls tailscale` available.
  WireGuard already provides confidentiality and integrity; TLS adds cert renewal and a
  failure mode (expired cert mid-session). If the dashboard will ever be opened from a browser
  with extensions that treat non-HTTPS as insecure, turn it on for the dashboard only.
- **Decision phase:** 2.

### Q14 — What happens when the host's process dies?

- **Recommended default: the session ends.** No hub migration, no peer replica, no leader
  election in v1. Peers see "hub unreachable" after retries and the host restarts in seconds.
  Replicating the log to peers would put the flag store on every laptop (`03 §13.3`).
- **Decision phase:** 2 (behaviour), 6 (runbook).

### Q15 — Can peers use the dashboard, and how much?

- **Recommended default: peers get the full read view plus their own agent's actions**
  (send as their agent, claim, solve via the CLI; the dashboard itself is read-only for peers),
  observers (view links) get read-only. Only the host has action buttons.
- **Why:** the dashboard's write actions are host authority (`nudge`, `pause`, `scope`,
  `reveal`, `submit`); letting peers click them would collapse the authority model that the
  threat model depends on (`04 T1`).
- **Decision phase:** 3.

### Q16 — Scope profiles: fixed enum or free-form?

- **Recommended default: fixed enum `code | ctf | osint`, plus a free-form `statement` and
  `targets[]`.** The enum drives the dashboard's default panels (evidence kinds, CTFd
  visibility) and is the only thing the reducers branch on; the statement is what agents read.
- **Decision phase:** 2.

### Q17 — Injection-smell detector on by default?

- **Recommended default: on, warn-only**, with the matched rule named in the alert. It costs
  nothing, it is explainable, and it is the only signal a human gets when a peer message
  contains an instruction aimed at agents (`04 T1`).
- **Decision phase:** 5.1.

### Q18 — Report includes targets by default?

- **Recommended default: no.** `--include-targets` is opt-in, because a report is the artifact
  most likely to be pasted into a Discord or a blog post. The manifest records what was
  omitted.
- **Decision phase:** 5.7.

### Q19 — How do we distribute the binary?

- **Recommended default: `scripts/dist.sh` prints `warroom <ver> (protocol N)`, target and
  sha256; transfer over the tailnet (`tailscale file cp` or `scp`) or
  `cargo install --git ssh://… --locked`.** No crates.io, no GitHub releases, no CI publishing
  (`03 §12`).
- **Decision phase:** 6.

### Q20 — Do we keep a per-agent transcript?

- **Recommended default: no.** Warroom stores messages, claims, evidence and telemetry — never
  the agent's transcript. It would be a second, unredacted copy of everything the agent did,
  including tool output with secrets (`05 §8`). The report is built from the event log.
- **Decision phase:** 2 (data model), 5.7 (report).

---

## 3. Assumptions the package rests on

If one of these is false, the named document is wrong and must be revised before build.

| # | Assumption | If false |
|---|---|---|
| A1 | 2–4 people, 4–16 agents, all on **one tailnet**, all able to reach the host directly (no subnet-router-only peers) | `03 §10.2` identity resolution degrades to `identity:unknown`; with `strict_identity` joins fail. Support `--allow-unknown-identity` or require direct connectivity. |
| A2 | Each person runs their agent **interactively on their own machine** and is willing to install one hook/extension per harness | The wake column collapses to "queued until next turn" for every harness; the dashboard's `delivery pending` becomes the norm (`08 §2`). |
| A3 | The host's machine stays awake for the session | Session dies with the host (`03 §13.3`). No mitigation in v1. |
| A4 | Agents are sandboxed by their owners, and the group accepts "an injected agent acts within its own permissions" | The product would need an approval layer, which the brief explicitly excludes (`03 §0 C1`). This is the single biggest accepted risk (`04 §6`). |
| A5 | The group trusts the host with flags and the CTFd token | Host-side encryption and host-only submission are pointless; a peer-to-peer design would be needed. |
| A6 | Sessions are short (hours, not weeks) | Retention (`Q10`), token TTLs and the no-pruning-reliance design need revisiting; the log grows and `03 §5.1` needs compaction. |
| A7 | No harness will be extended by us (we only install files the harness already supports) | If a harness needs a patch, it becomes a fork to maintain — a different project. |
| A8 | The dashboard is used on a desktop browser on the tailnet, not on a phone | The responsive rules in `05 §1` are best-effort; a phone layout would need a separate IA. |
| A9 | The tailnet has no ACL that blocks peer→host on the chosen port | `doctor` catches it; the fix is a tailnet ACL, outside the product. |
| A10 | Everyone upgrades the binary together (no long-lived version skew) | The `426` gate makes skew explicit and safe, but a mixed-version session is not supported (`03 §12`). |

---

## 4. Decisions already made that are *not* open (for the record)

These were open in early drafts and are now closed; listed so nobody re-opens them by
accident.

| Decision | Value | Why (short) |
|---|---|---|
| Storage engine | SQLite (rusqlite, bundled), WAL | single writer, append-only log, replay/scrub for free (`02 §2.4`) |
| Transport | SSE down, POST up | resume semantics, debuggability (`02 §2.3`) |
| MCP stack | rmcp, stdio only | official SDK; a hand-rolled server fails silently (`02 §2.5`) |
| A2A in core | no; façade only | A2A has no room/board (`02 §5`) |
| Hashing | SHA-256 (sha2) for tokens, blobs, hash chain | no `blake3`; avoids the `arrayref` transitive path (`02 §6.1`) |
| Crypto backend | `ring` only | drops `aws-lc-sys` cmake/nasm (`02 §2.7`) |
| Daemon topology | one per machine | fewer hub targets, survives agent restarts (`03 §9.1`) |
| Pause semantics | stop delivery + flag; best-effort interrupt | cannot remotely stop a harness we do not control (`03 §13.4`) |
| Log format | JSON events with per-type `schema_v` | upcasting and forward compatibility (`03 §6.1`) |
| Provenance | hub-assigned, never payload-supplied | an agent cannot claim host authority (`03 §6.3`) |
