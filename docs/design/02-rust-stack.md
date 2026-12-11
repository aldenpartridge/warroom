# 02 — Rust stack

All versions, release dates and licences below were read from the crates.io API on
**2026-12-05** (`https://crates.io/api/v1/crates/<name>`); repository activity from each
project's commit feed on the same day. Every row is reproducible from that URL.
"Downloads" are all-time, as reported by crates.io.

The target is one binary that is simultaneously: hub (HTTP + SSE + dashboard), CLI, local
daemon, MCP stdio server, and (optionally) a TUI. Priorities: dashboard, latency/reliability,
ease of use, security — in that order.

---

## 1. Decisions at a glance

| Question | Decision | Runner-up | Why |
|---|---|---|---|
| Web framework | **axum 0.8.9** | actix-web, poem | Tower-native, `Sse` in the default build, one framework for hub + dashboard + the A2A façade; MIT. |
| Runtime | **tokio 1.54.1** (explicit features) | async-std | axum requires it; explicit feature list keeps build time down. |
| Hub→client stream | **SSE** | WebSocket | Native `Last-Event-ID` resume, one-way is all we need, `curl -N` debuggable, no framing code. |
| Client→hub | **HTTP POST + idempotency key** | WS | Plain status codes, trivial retries, no duplex state. |
| Storage | **rusqlite 0.43 (`bundled`) + tokio-rusqlite 0.10 + rusqlite_migration 2.9** | sqlx 0.9 | Single serialized writer is the design; sqlx measured **+51 crates** and an async pool we must not use. |
| Migrations | `rusqlite_migration` | refinery | Tiny, `user_version`-based, sync, no multi-backend baggage. |
| MCP server | **rmcp 3.12.1**, `transport-io` only | hand-rolled JSON-RPC | Official SDK tracking spec `2026-07-28`; +32 crates; a hand-rolled `initialize` that silently fails inside four different harnesses is the worst failure mode. |
| A2A | **`a2a-lf` 0.4.3 types only + ~150-line axum JSON-RPC binding**, feature-gated off by default | `a2a-server-lf`, `ra2a`, `a2a-rs` | Every turnkey server crate pulls `reqwest`/`hyper`/`prost` into a server that never makes HTTP calls; `a2a-rs` wants to own the architecture. |
| Assets | **`include_dir!`-style `rust-embed` 8.14** with the built `dist/` committed | WASM SPA | No Node at build time, no second target, no `unsafe-inline`; CSP stays strict. |
| Markdown | **pulldown-cmark 0.13 + ammonia 4.2** (server-side) | client-side renderer | One sanitizer boundary, testable, CSP-friendly. |
| Templates | **askama 0.16** for the report only | minijinja, maud | Compile-time checked, zero runtime template engine; dashboard is static files. |
| TLS | **rustls 0.23.48** with `default-features=false, features=["ring"]` | native-tls, aws-lc-rs | Drops `aws-lc-sys` (cmake+nasm) and keeps a single crypto backend (`ring`, already required by rcgen). Measured −6 crates. |
| CLI | **clap 4.6** derive + `clap_complete` | bpaf, argh | Standard, help/`--version` free, completions in one call. |
| Tracing | **tracing 0.1 + tracing-subscriber 0.3** (env-filter, json) | log + env_logger | Structured fields are required for the redaction layer (§6.4). |
| Dashboard | **Leptos 0.8 CSR (wasm) + Trunk build, `dist/` committed and embedded** — Q1 answer, overriding the earlier static-frontend recommendation | static HTML + EventSource; Yew; Dioxus | Fine-grained signals update one feed row instead of diffing a VDOM at 50 msg/s; the committed `dist/` keeps `cargo build --release --locked` free of Node and wasm tooling for everyone who did not build the UI. Costs ~1.5 MiB wasm and `'wasm-unsafe-eval'` in CSP. |
| TUI | **ratatui 0.30 behind `--features tui`** — adopted (Q8), Phase 6 | none | Feature-gated, ~600 lines, no protocol change; never in the default build. |

Dependency count, measured (not estimated) with `cargo generate-lockfile` + `grep -c '^name = '`:

| Configuration | Locked packages |
|---|---|
| Minimal core (axum, tokio, rusqlite, serde, clap, uuid, time, tracing, sha2, base64, rand) | 130 |
| **This design** (recommended set, rustls+ring) | **244** |
| This design + `sqlx` instead of rusqlite | 301 |
| This design with rustls default (`aws-lc-rs`) | 250 |
| This design without `rmcp` | 212 (derived: 244 − 32) |

244 includes duplicate major versions (≈24, mostly `syn`/`bitflags`/`windows-sys` splits) and
no dev-dependencies. Above ~350 would be a smell for this product.

These counts are the **native** graph. `crates/dashboard-ui` is wasm-only: its Leptos /
wasm-bindgen tree never enters the binary's link graph (CI asserts it), so the wasm dashboard
costs bytes in `dist/`, not crates in the hub.

---

## 2. Evaluations

### 2.1 A2A crates vs a minimal in-house subset

Searched `crates.io/api/v1/crates?q=a2a` — 40 results, ~15 real. **All three crates named in
the brief exist.** The biggest finding is that the official Linux Foundation SDK is published
under `-lf` names.

| Crate | Latest | Released | Downloads | Licence | Claim (README) | Client/server | Blocker |
|---|---|---|---|---|---|---|---|
| **a2a-lf** (official) | 0.4.3 | 2026-11-26 | 326,816 | Apache-2.0 | *"`a2a-rs` is a Rust workspace for the A2A v1 protocol"* | types only | none: deps are `base64 chrono serde serde_json thiserror uuid` |
| **a2a-server-lf** (official) | 0.6.0 | 2026-11-26 | 132,426 | Apache-2.0 | *"Async server framework with REST and JSON-RPC bindings built on `axum`"* | server | non-optional `reqwest ^0.13` + `hyper ^1` + `a2a-pb` → `prost`/`tonic` |
| **a2a-client-lf** (official) | 0.3.0 | 2026-11-26 | 136,712 | Apache-2.0 | *"Async A2A client with transport abstraction"* | client | `reqwest` by construction; we are not a client |
| **a2a-rs** (`emillindfors`) | 0.11.0 | 2026-12-04 | 13,580 | MIT | *"Up to spec with A2A 1.0 … Three transports … ConnectRPC as the default between two a2a-rs peers"* | both | opinionated framework: hexagonal ports, `sqlx` storage, `rmcp` bridge — would dictate our architecture |
| **ra2a** (`qntx`) | 0.10.1 | 2026-04-08 | 17,676 | MIT OR Apache-2.0 | *"A Rust implementation of the … A2A Protocol v1.0"* | both | `reqwest` is a **non-optional** dependency in `ra2a/Cargo.toml` |
| **a2a-rust** (`longzhi`) | 0.1.0 | 2026-03-14 | **65** | Apache-2.0 OR MIT | *"Protocol lock: v1.0.0"* | both | abandoned: 65 downloads, no commit since release |
| `a2a-protocol-types` (`tomtom215`) | 0.16.0 | 2026-11-19 | 89,992 | Apache-2.0 | *"written against the v1.0.1 wire specification"* | types only | viable alternative to `a2a-lf`; not official |
| `a2a-rs-core` (`tolgaki`) | 1.0.26 | 2026-04-18 | 92,013 | Apache-2.0 | *"Passes the A2A TCK conformance suite"* | both | no release in ~8 months |
| `jamjet-a2a` | 0.1.2 | 2026-03-19 | 980 | Apache-2.0 OR MIT | A2A v1.0 + v0.3 aliases | both | single 0.1.2 release |
| `a2a` (`kkharji`) | 0.1.0 | 2025-04-10 | 1,016 | Apache-2.0 | description only, README 404 | — | name-squat shaped: one release, no README, no commits |

**Recommendation.** `a2a-lf` for types (Apache-2.0, six light deps, official, released
2026-11-26) behind `feature = "a2a"`, plus our own JSON-RPC binding (~150 lines: route
dispatch, `A2A-Version` negotiation, error mapping) because:

- every turnkey server crate drags an HTTP **client** into a process that makes no outbound
  HTTP except CTFd/Discord (a supply-chain and audit cost for zero benefit);
- `a2a-rs` would impose `sqlx`, ConnectRPC and its storage model — three decisions this
  design has already made differently;
- the façade is ~6 methods over an existing event log; the binding is smaller than the
  integration work of bending a framework to our envelope.

**If the A2A façade is never built, drop `a2a-lf` too** and keep the A2A-shaped data model
in `core` (hand-written `Message`/`Part`/`Task` structs, which the dashboard and board need
anyway). The façade is Phase 5 and open question Q2.

### 2.2 axum / tokio

| Crate | Latest | Released | Downloads | Licence | Last commit | Verdict |
|---|---|---|---|---|---|---|
| axum | 0.8.9 | 2026-04-14 | 649,621,153 | MIT | 2026-12-03 | ADOPT |
| tokio | 1.54.1 | 2026-10-21 | 1,297,032,044 | MIT | 2026-12-02 | ADOPT |
| tower | 0.5.3 | 2026-01-12 | 923,738,490 | MIT | 2026-06-22 | ADOPT |
| tower-http | 0.7.1 | 2026-08-31 | 697,088,807 | MIT | 2026-10-25 | ADOPT (`trace`, `timeout`, `request-id`, `compression`) |
| tokio-util | 0.7.20 | 2026-10-09 | 1,037,098,445 | MIT | 2026-12-02 | ADOPT (`CancellationToken`) |
| hyper | 1.13.0 | 2026-11-23 | 1,225,833,774 | MIT | 2026-12-02 | OPTIONAL (only for a custom accept loop) |
| axum-extra | 0.12.6 | 2026-04-14 | 65,565,420 | MIT | 2026-12-03 | OPTIONAL (only if the one cookie is hand-rolled) |

We do **not** enable `tower-http/cors`: the dashboard is same-origin by construction
(`03 §3`), so a CORS layer would only widen the surface.

### 2.3 SSE vs WebSocket

| Criterion | SSE | WebSocket |
|---|---|---|
| Resume after disconnect | built in (`Last-Event-ID`), server replays from SQLite | must be designed: cursor frame, ack, replay |
| Direction needed | server→client only (upstream is POST) | duplex we do not use |
| Framing code | none (`text/event-stream`) | handshake, ping/pong, close codes, fragmentation |
| Debuggability | `curl -N`, browser devtools, any proxy | needs a WS client |
| Browser API | `EventSource` (auto-reconnect, `retry:`) | `WebSocket` + reconnect logic |
| Backpressure | TCP + our bounded channel; overflow ⇒ close + resume | same problem, plus we must not silently drop |
| Latency | one HTTP response, no per-message overhead beyond `data:` | 2–6 byte frame header |
| Proxy behaviour | plain HTTP/1.1 or h2 | some middleboxes mangle `Upgrade` |

Decision: **SSE for hub→client, POST for client→hub**. The only thing WS would buy is
lower per-message overhead (~20 bytes), irrelevant at 4–16 agents.

`eventsource-stream` (the obvious SSE *client* crate) is **rejected**: last release
2022-02-17, last commit same day, unmaintained. The daemon's SSE client is ~120 lines over
`reqwest`'s byte stream; that is cheaper than an unmaintained dependency in the hot path.

### 2.4 rusqlite vs sqlx

| Criterion | rusqlite 0.43 + tokio-rusqlite | sqlx 0.9 |
|---|---|---|
| Locked crates | baseline | **+51** (`301` vs `250` measured) |
| Model | one connection on a dedicated thread; `call()` | async pool, compile-time query macros |
| Fit to an append-only single-writer log | exact | fights it: the writer must be serialized anyway |
| Offline/compile-time checks | none needed (schema is ours) | needs `sqlx prepare` + a live DB or `.sqlx` cache |
| Migrations | `rusqlite_migration` (2.9.0, Apache-2.0) | built in |
| `bundled` SQLite | yes (`libsqlite3-sys`, C build) | same |
| WAL | one `execute_batch("PRAGMA journal_mode=WAL; …")` | same |

Decision: **rusqlite**. The event log's correctness argument is "one writer, append, then
publish" (`03 §5.1`); an async pool would let two writers race and would make the seq
assignment harder to reason about, not easier.

Cost acknowledged: `bundled` compiles SQLite (C). Two C/C-asm builds total (`libsqlite3-sys`,
`ring`), no cmake/nasm on the default path once `aws-lc-rs` is dropped.

### 2.5 MCP server crates vs hand-rolled stdio JSON-RPC

| Option | Crates | Verdict |
|---|---|---|
| **rmcp 3.12.1** (official, Apache-2.0, spec `2026-07-28`, `transport-io` + `transport-streamable-http-server`) | +32 | **ADOPT** |
| `mcp-core` 0.1.50 | small | REJECT: third-party, single author, no commit since its 2025-05 release |
| `mcp-sdk` 0.0.3 | tiny | REJECT: 0.0.3, unmaintained since 2025-01, repo link dead |
| Hand-rolled | 0 | Rejected *for now*: `initialize` negotiation, capability shapes, and error codes are exactly where a home-grown server fails silently inside someone else's harness |

The hand-rolled fallback is documented in `08 §4` as the escape hatch if rmcp's API churn
becomes a maintenance tax: the wire is newline-delimited JSON-RPC 2.0 with four methods
(`initialize`, `tools/list`, `tools/call`, `notifications/initialized`) and one capability
object; ~300 lines. Keep the MCP tool schemas in `core` either way so the CLI and MCP server
cannot drift.

### 2.6 Asset embedding and the dashboard (WASM, per Q1)

| Option | Build cost | Runtime | Verdict |
|---|---|---|---|
| **Leptos 0.8.23 CSR + Trunk, committed `dist/`** | wasm target + Trunk for the UI developer; none for a friend building the binary | ~1.5 MiB wasm (≈450 KiB gzip), embedded | **ADOPT** (Q1 answer) |
| **rust-embed 8.14** | none | serves `dist/` from the same origin | ADOPT (embedding mechanism) |
| static HTML + vanilla JS | none | ~120 KiB | runner-up; rejected by Q1 |
| Yew 0.23.0 | separate build | wasm + VDOM | REJECT: virtual-DOM diffing at feed rates, no advantage over Leptos |
| Dioxus 0.7.10 | `dx bundle`; 0.8 alpha | wasm | REJECT: 0.8 is alpha, second toolchain |
| `include_dir` | none | same | REJECT: older, no advantage over rust-embed |

How the pieces fit:

- `crates/dashboard-ui` is a **wasm-only** crate (`crate-type = ["cdylib"]`), Leptos 0.8 CSR.
  It is not a dependency of `warroom-hub`: the hub links the *built* assets, not the
  framework. CI enforces it — `cargo tree -p warroom-hub | grep -E 'leptos|wasm-bindgen'` must
  fail. The native dependency count (244) is therefore unchanged.
- `trunk build --release` writes `crates/dashboard/dist/` (`index.html`, `*.wasm`, the
  `wasm-bindgen` glue, CSS). That directory is **committed**, so `cargo build --release
  --locked` works with only a Rust toolchain. CI runs Trunk and fails on a diff.
- `rust-embed` embeds `dist/`; the hub serves it with correct `Content-Type`
  (`application/wasm` matters: wrong type breaks streaming instantiation).
- Server-side Markdown → sanitized HTML is unchanged: the wasm client still receives a
  `html` field produced by `pulldown-cmark` + `ammonia` and assigns it at one audited call
  site. Moving the client to wasm does not move the trust boundary.
- CSP becomes `script-src 'self' 'wasm-unsafe-eval'` (`05 §16`). `wasm-unsafe-eval` permits
  WebAssembly compilation, not JavaScript `eval`; `unsafe-inline` and `unsafe-eval` remain
  forbidden.

### 2.7 TLS

| Crate | Latest | Licence | Verdict |
|---|---|---|---|
| rustls | 0.23.48 | Apache-2.0 OR ISC OR MIT | ADOPT, `default-features=false, features=["ring","std","tls12","logging"]` |
| tokio-rustls | 0.26.6 | (same family) | ADOPT (`ring`) |
| rustls-pemfile | 2 | — | ADOPT (read `tailscale cert` output) |
| rcgen | 0.14.11 | — | OPTIONAL (self-signed dev certs only; its `ring` default is why `ring` is already in the tree) |

Why `ring` and not the default `aws-lc-rs`: the default pulls `aws-lc-sys`, which needs
cmake and nasm on some targets — a build-toolchain dependency for a 4-person private binary.
Measured: `aws-lc-sys 0.47.0` present in the default variant, `grep -c aws-lc` = 0 in the
ring variant, −6 crates, one crypto backend.

### 2.8 Tracing and logging

`tracing 0.1` + `tracing-subscriber 0.3` (`env-filter`, `json`). Structured fields are not
cosmetic here: the redaction layer (`04 T10`, I10) works on field values, and a `log`-style
formatted string cannot be redacted reliably after the fact.

Rules: `RUST_LOG` default `info,warroom_hub=info,warroom_daemon=info`; envelope bodies are
never logged above `debug`; `debug` is off by default; every field that can carry a secret
goes through `redact::field()` before it is recorded. The `tracing` JSON output is what the
`doctor --bundle` collects (already redacted).

### 2.9 clap

`clap 4.6.10` (derive, env) + `clap_complete 4.6.12`. One binary, ~20 subcommands. `clap`'s
`--help` is the CLI documentation; no man pages in v1. `hide = true` on `daemon` internals.

---

## 3. The manifest (final)

`[workspace.dependencies]` uses exact `=` pins; `Cargo.lock` is committed. Versions below are
the latest stable on 2026-12-05, verified against crates.io. A later patch is adopted only by an
explicit `cargo update -p <crate> --precise <ver>` reviewed under §6.2 — never by a floating range.

```toml
[workspace]
members = ["crates/*"]
resolver = "3"

[workspace.package]
version = "0.1.0"
edition = "2024"
rust-version = "1.95"
publish = false                 # in every member's Cargo.toml

[workspace.dependencies]
# --- web / runtime -------------------------------------------------------
axum            = { version = "=0.8.9", default-features = false, features = ["http1","http2","json","query","tokio","sse","macros"] }
tokio           = { version = "=1.54.1", features = ["rt-multi-thread","macros","net","signal","sync","time","fs","io-util"] }
tokio-util      = { version = "=0.7.20", features = ["io"] }
tower           = "=0.5.3"
tower-http      = { version = "=0.7.1", features = ["trace","timeout","request-id","compression-gzip"] }
# --- storage -------------------------------------------------------------
rusqlite        = { version = "=0.43.0", features = ["bundled"] }
rusqlite_migration = "=2.9.0"
tokio-rusqlite  = "=0.10.0"
# --- data ----------------------------------------------------------------
serde           = { version = "=1.0.229", features = ["derive"] }
serde_json      = "=1.0.154"
time            = { version = "=0.3.55", features = ["formatting","parsing","serde","macros"] }
uuid            = { version = "=1.29.3", features = ["v4","v7","serde"] }
humantime       = "=2.4.0"
# --- cli -----------------------------------------------------------------
clap            = { version = "=4.6.10", features = ["derive","env"] }
clap_complete   = "=4.6.12"
# --- tls -----------------------------------------------------------------
rustls          = { version = "=0.23.48", default-features = false, features = ["ring","std","tls12","logging"] }
tokio-rustls    = { version = "=0.26.6", default-features = false, features = ["ring","tls12","logging"] }
rustls-pemfile  = "=2.2.0"
# --- assets / rendering --------------------------------------------------
rust-embed      = "=8.14.0"
mime_guess      = "=2.0.5"
askama          = "=0.16.1"
pulldown-cmark  = "=0.13.6"
ammonia         = "=4.2.6"
# --- observability -------------------------------------------------------
tracing         = "=0.1.44"
tracing-subscriber = { version = "=0.3.23", features = ["env-filter","json"] }
thiserror       = "=2.0.21"
anyhow          = "=1.0.105"
# --- crypto / ids --------------------------------------------------------
sha2            = "=0.11.3"
subtle          = "=2.6.1"
base64          = "=0.23.1"
rand            = "=0.10.4"
# --- system --------------------------------------------------------------
if-addrs        = "=0.15.0"
fs4             = "=1.1.1"
# --- protocol surfaces ---------------------------------------------------
rmcp            = { version = "=3.12.1", default-features = false, features = ["server","transport-io"] }
a2a-lf          = { version = "=0.4.3", optional = true }        # feature = "a2a"
ratatui         = { version = "=0.30.2", optional = true }       # feature = "tui"
# --- dashboard UI (wasm-only crate; NOT linked into the hub) --------------
leptos          = { version = "=0.8.23", features = ["csr"] }    # crates/dashboard-ui only
wasm-bindgen    = "=0.2.104"                                      # pulled by leptos; pinned for the glue version

[workspace.dependencies.reqwest]   # daemon's SSE client + CTFd/Discord egress (hub only)
version = "=0.13.5"
default-features = false
features = ["rustls-tls","http2","json","stream"]

[dev-dependencies]
proptest        = "=1.12.0"
insta           = "=1.49.0"
divan           = "=0.1.21"
tempfile        = "=3.27.0"
```

One line per direct dependency:

| Crate | Why it is here (and not something else) |
|---|---|
| axum | HTTP + SSE + routing in one; `Sse` needs no feature flag. |
| tokio | The runtime axum requires. |
| tokio-util | `CancellationToken` for coordinated shutdown of hub, SSE fan-out, daemon tasks. |
| tower | `Service`/`Layer`; needed the moment we write auth middleware. |
| tower-http | `trace`, `timeout`, `request-id`, `compression` — no CORS (same origin). |
| rusqlite | Embedded SQLite, no system library, WAL. |
| rusqlite_migration | Versioned schema, `user_version`, tiny. |
| tokio-rusqlite | One connection on a dedicated thread — the single-writer shape. |
| serde / serde_json | Wire + storage format everywhere (HTTP, SSE, NDJSON IPC, MCP, A2A). |
| time | RFC3339 timestamps, invite expiry arithmetic, `serde`. |
| uuid | v4 for secrets/ids, v7 for time-sortable client message ids. |
| humantime | `--ttl 12h`, `--timeout 120s` parsing. |
| clap / clap_complete | Subcommands, env fallbacks, shell completions. |
| rustls / tokio-rustls / rustls-pemfile | Optional in-process TLS with a single crypto backend (`ring`). |
| rust-embed | Embed the dashboard `dist/` with no build script of our own. |
| mime_guess | Correct `Content-Type` for embedded assets. |
| askama | Compile-time-checked, auto-escaping template for the offline report. |
| pulldown-cmark | Markdown → events; the only Markdown parser. |
| ammonia | HTML allowlist sanitizer; the XSS boundary. |
| tracing / tracing-subscriber | Structured, redactable logs. |
| thiserror / anyhow | Typed library errors / CLI context. |
| sha2 | Token hashing at rest, blob hashes, event hash chain. |
| subtle | Constant-time token comparison. |
| base64 | URL-safe invite/token encoding. |
| rand | 32-byte secrets from `OsRng`. |
| if-addrs | Enumerate interfaces to prove the bind address is on the tailnet. |
| fs4 | Cross-platform file locks (daemon single-instance, session dir). |
| rmcp | Official MCP server SDK, stdio transport. |
| a2a-lf (opt) | A2A v1.0 types for the façade; no server framework. |
| ratatui (opt) | `warroom watch --tui`, feature-gated. |
| reqwest (daemon+hub) | SSE client (daemon), CTFd + Discord (hub). `rustls-tls` to avoid OpenSSL. |

Notable: **no `chrono`** (time is enough; `a2a-lf` brings chrono only if the A2A feature is
on), **no `openssl`**, **no `native-tls`**, **no `libgit2`**, **no `serde_yaml`** (config is
TOML), **no `notify`** in the default build (only if a T3 adapter tails a file — open
question Q8), **no `sysinfo`** (it invites fake telemetry, `04 T10`).

---

## 4. Rejected, with reasons

| Crate | Latest | Why not |
|---|---|---|
| sqlx | 0.9.1 | +51 crates; async pool conflicts with a serialized writer. |
| eventsource-stream | 0.2.3 | Unmaintained since 2022-02-17. |
| tokio-tungstenite | 0.30.0 | We have no WebSocket client or server (axum's `ws` would cover the latter). |
| refinery | 0.10.0 | Multi-backend migration framework; we have one backend. |
| deadpool-sqlite | 0.15.0 | Optional only if read latency demands a pool; measure first. |
| fs2 | 0.4.3 | Last commit/release 2018; replaced by `fs4`. |
| sysinfo | 0.40.5 | Invites CPU/RAM widgets that would paper over missing harness telemetry. |
| local-ip-address | 0.6.13 | Returns *an* IP, not *the tailnet* IP; `if-addrs` is the honest primitive. |
| notify | 9.0.0 | Only for a file-tailing adapter; feature-gate it if one appears. |
| getrandom | 0.4.3 | Already transitive via `rand`. |
| yew / dioxus | 0.23.0 / 0.7.10 | Rejected in favour of Leptos (Q1): VDOM diffing, or an alpha 0.8. |
| mcp-core / mcp-sdk | 0.1.50 / 0.0.3 | Unmaintained, non-official. |
| a2a-server-lf / ra2a / a2a-rs / a2a-rust | see §2.1 | `reqwest`/`prost`/`sqlx` drag, or abandoned. |
| criterion | 0.8.2 | Heavy; `divan` is enough for the append/fan-out micro-benchmarks, `06 §5`. |
| include_dir | — | No advantage over `rust-embed`; older. |

---

## 5. Wire-compatibility decision

Three options were evaluated against a real reference implementation:

| Option | What it buys | What it costs | Verdict |
|---|---|---|---|
| **(a) A2A v1.0 as the internal wire** — hub is an A2A server, every agent an A2A client | A stock A2A agent can join with no adapter; spec-shaped tasks | A2A has no room, roster, broadcast, or shared board; the reference project needed a whole extension for exactly those (`01 §3`, `CA:SPEC.md:11-25`). Streaming is per-request (`SendStreamingMessage`), so a second subscriber needs `SubscribeToTask` modelled as a never-ending task. Task state machine (8 states) does not match a 5-column board. | **Rejected as the core.** |
| **(b) collab-a2a wire-compatible** | Their CLI/skills could talk to our hub; their dashboard too | We would inherit: their 8 envelope kinds, `/ext/collab/v1` routes, A2A surface, approval routes, invite semantics, and a Python-shaped client contract. Their defaults (public tunnel, 24 h unlimited invites, remote delivery on) directly contradict this product (`01 §11`). | **Rejected.** |
| **(c) Clean warroom envelope, A2A-shaped data model, optional A2A façade** | Small, fast core; dashboard fits; any A2A client can still join through the façade | Two surfaces to keep honest (envelope ↔ A2A mapping); the façade is extra work in Phase 5 | **Adopted.** |

Concretely, option (c) means:

- `Message`/`Part`/`Task`/`AgentCard` are modelled after A2A v1.0 (`A2A:§4`) so the façade is
  a translation, not a redesign. Task states map: `open→SUBMITTED`, `claimed→WORKING`,
  `in_progress→WORKING`, `blocked→INPUT_REQUIRED`, `solved→COMPLETED`, `failed→FAILED`,
  `cancelled→CANCELED`.
- The warroom envelope adds what A2A lacks and the product needs: `seq`, hub-assigned `ts`,
  `type` (event name), `actor`, `provenance`, `ext`.
- The façade (`/a2a`, `/.well-known/agent-card.json`) is **feature-gated and off by
  default**; when on, it is documented as a compatibility edge with the deviations listed in
  the AgentCard extension block (`03 §7.6`).
- No collab-a2a compatibility is attempted. Its concepts and UX are cited as prior art; its
  wire is not.

Tradeoff accepted: a stock A2A agent cannot join a default warroom session without the
façade enabled, and even then it sees only its own task and direct messages (no room
broadcast). The product's users run coding harnesses, none of which speak A2A natively
(`08 §2`), so this costs nothing today and keeps the latency-critical path small.

---

## 6. Supply chain

### 6.1 The August 2026 `arrayref` incident — confirmed, with the official record

| Item | Value | Source |
|---|---|---|
| Advisory | `RUSTSEC-2026-0260`, package `arrayref`, date `2026-08-20`, `categories=["malicious"]`, `unaffected=["<= 0.3.9"]`, `patched=[]` | `github.com/rustsec/advisory-db/blob/main/crates/arrayref/RUSTSEC-2026-0260.md` |
| What happened | *"A new version of the `arrayref` crate was published with a direct dependency on `proc-macro1`, which would execute a malicious build script."* Downloaded 2,285 times in 86 minutes | same advisory |
| Sibling advisory | `RUSTSEC-2026-0265` — `proc-macro1`, `expect-deleted = true`, *"contained a build script that would download a malicious payload"* | `…/crates/proc-macro1/RUSTSEC-2026-0265.md` |
| Official report | Deleted versions: `append-only-vec@0.1.9`, `arrayref@0.3.10`, `internment@0.8.7`, plus `proc-macro1`, `proc-macro-en`, `aovine`, `arone`, `aronenao`, `tinymember` (any version) | `https://blog.rust-lang.org/2026/08/20/supply-chain-attack-on-arrayref/` |
| crates.io state today | `arrayref` max **0.3.9** (2024-09-14), no yanked versions, 237 M downloads; 0.3.10 absent | `crates.io/api/v1/crates/arrayref` |
| Local cache check | the blog's own `find` over `~/.cargo/registry/cache` for all nine names: **no match** (2026-12-05) | run in this environment |

Note: `status.crates.io` (an uptime page) has no record of this event; that is expected and
is **not** evidence against the incident. The authoritative sources are the RustSec advisory
DB and the Rust blog, both verified directly.

**Consequences for this design.**

1. The dependency set contains none of the nine crates. `arrayref` could only arrive
   transitively (e.g. via `blake3`), and this design does not use `blake3` — the hash chain
   uses `sha2`.
2. `deny.toml` bans all nine by name, plus the exact hijacked versions, so a transitive pull
   fails the build even if crates.io re-lists them:

```toml
[bans]
multiple-versions = "warn"
wildcards = "deny"

[[bans.deny]]
name = "proc-macro1"
[[bans.deny]]
name = "proc-macro-en"
[[bans.deny]]
name = "aovine"
[[bans.deny]]
name = "arone"
[[bans.deny]]
name = "aronenao"
[[bans.deny]]
name = "tinymember"
[[bans.deny]]
name = "arrayref"
version = "=0.3.10"
[[bans.deny]]
name = "append-only-vec"
version = "=0.1.9"
[[bans.deny]]
name = "internment"
version = "=0.8.7"
```

3. `warroom doctor --supply-chain` greps the locked graph for the nine names and prints
   `clean` or the offending path. It runs on every `host`/`join`.

### 6.2 Tools and CI gates

| Tool | Version (2026-12-05) | Invocation |
|---|---|---|
| cargo-deny | 0.22.3 | `cargo deny check advisories bans licenses sources` |
| cargo-audit | 0.23.0 | `cargo audit --deny warnings` against a pinned `advisory-db` revision |
| cargo-vet | 0.10.3 | OPTIONAL: `cargo vet --locked` for the security-critical subset (rustls, ring, rusqlite, ammonia, pulldown-cmark, sha2, subtle, rmcp) |
| cargo-nextest | 0.9.152 | `cargo nextest run --no-fail-fast` (per-test process isolation: our tests bind ports and temp DBs) |
| cargo-fuzz | 0.13.2 | nightly, 10 min in CI: envelope parser, SSE resume parser, event upcasters, Markdown pipeline |
| clippy | toolchain | `-D warnings`, `disallowed_methods` for `std::process::Command` in hub/core/store |

Policy:

- **Exact pins** for direct deps; `Cargo.lock` committed; `--locked` everywhere.
- **No build script in our crates.** The only C build is `libsqlite3-sys` (`bundled`) and
  `ring` (asm/C); both vendored in the CI artifact.
- **New-crate review** (`06 §4`): maintainer history, first-release age, download pattern,
  `build.rs` presence and content, proc-macro behaviour, `unsafe` count, licence, and whether
  a smaller crate does the same job. A crate with a `build.rs` or a proc-macro needs a second
  reviewer.
- **Vendoring**: `cargo vendor` runs in CI and the tarball is kept with the release; local
  builds may use the registry.

### 6.3 Licence posture

Everything in the manifest is MIT / Apache-2.0 / ISC / BSD-3-Clause / CC0 (the last only if
`notify` is enabled). No GPL/AGPL/SSPL in the tree; `cargo deny check licenses` enforces an
allowlist of exactly those five. `ring` is `Apache-2.0 AND ISC`; `rustls` is
`Apache-2.0 OR ISC OR MIT`; `subtle` is BSD-3-Clause — all compatible with a private,
unpublished binary, and none impose a source-disclosure obligation if the group ever shares
the binary.

---

## 7. Not verified in this evaluation

| Item | Status |
|---|---|
| Binary-size and cold-start deltas per feature | not built here; the roadmap sets *proposed* targets to be measured (`06 §5`) |
| `rust-embed`'s last commit | its repo is self-hosted and the GitHub mirror is dark; version/licence verified, activity not |
| `mcp-sdk`'s repository | link dead in crate metadata; rejected on that basis plus age |
| `a2a` (`kkharji`) README/protocol claim | README 404; rejected |
| `reqwest` patch version | verified latest stable `0.13.5` on 2026-12-05; pinned exactly, re-reviewed on upgrade |
| Behaviour of `rmcp` 3.12.1's stdio transport under a client that sends no `initialize` | needs a conformance test (`08 §4`, `06 §7`) |
| Whether `a2a-lf` 0.4.3 types cover `ListTasks`/`SubscribeToTask` fully | to verify at implementation; if not, hand-write those two structs |
