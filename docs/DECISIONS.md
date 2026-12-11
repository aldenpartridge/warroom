# Implementation decisions

Durable record of where the implementation departs from `docs/design/` or the
milestone plan, and why. Everything here is a consequence of the build environment
(no network, no wasm/Node toolchain) or of keeping one behaviour per concept.

## Environment constraints

There is no crates.io access in this environment and no wasm target or Node
toolchain. Dependencies therefore come from the local cargo cache, and a few
design-pinned crates were not present.

| Design pin | Used instead | Consequence |
|---|---|---|
| `leptos` 0.8 + `wasm-bindgen` + Trunk | static HTML/CSS/JS in `crates/dashboard-ui/dist`, embedded with `rust-embed` | the dashboard is the design's documented runner-up; no wasm, no `'wasm-unsafe-eval'` in the CSP |
| `reqwest` 0.13.5 | `reqwest` 0.12.28 (`blocking` enabled for the CLI/daemon) | same API surface for our calls; the daemon pump reads the SSE body through `BufReader` |
| `chacha20poly1305` (XChaCha20) | `ring` ChaCha20-Poly1305 (96-bit nonce, random per blob, prepended) | same AEAD family and guarantees; the nonce is stored with the ciphertext |
| `image` | magic-byte validation for png/jpeg/webp | EXIF stripping and pixel re-encoding are **not** done; screenshots are stored encrypted as-is |
| `pulldown-cmark` + `ammonia` | escape-first renderer in `warroom-dashboard` | input is escaped before any formatting; only renderer-generated tags can appear (tested) |
| `if-addrs` | `/proc/net/*` on Linux, `tailscale ip` elsewhere | discovery still prefers `tailscale status --json` |
| `fs4` | `interprocess` file locking primitives | no extra crate |
| `tokio-rusqlite` | `Mutex<Store>` with one connection | the single-writer invariant is explicit, not hidden in a pool |
| `humantime` | clap default values / explicit millisecond fields | no duration parsing surprises |
| `proptest`, `insta`, `tempfile`, `divan` | deterministic hand-rolled PRNG tests and golden fixtures in `crates/core/tests/fixtures` | same invariants (gap-free seq, snapshot == replay, ext invariance), no floating versions |

## Protocol and behaviour choices

- `EventCore` is owned (`seq: i64`, `Value` data), not borrowed. Reducers take
  `&EventCore`; `ext` is still absent from the type, so the compile-time rule holds.
- The skeleton's `task.flag_proposed` / `task.flag_reviewed` are not in the design's
  event catalog. They map onto `task.updated` with `changed.proposed` / `changed.review`.
- A flag never enters the log in plaintext: `task.solved` records `flag_sha256` and a
  fixed mask, and the plaintext lives only in an encrypted evidence blob.
- `warroom ask` returns the message id; the waiter is client-side (subscribe and match
  `reply_to`) rather than a blocking server RPC, matching the design's stateless hub.
- Conformance runs 10 offline scenarios (protocol, capabilities, adapter lifecycle,
  ext invariance) and 10 live HTTP scenarios. The design's 16 adapter scenarios are
  partly covered by the CLI end-to-end test instead.
- There is no A2A façade (`a2a-lf` was unavailable; it is optional and off by default
  in the design).
- The dashboard is tested at the Rust level (embedded assets, MIME, CSP, markdown
  safety). Playwright, axe and the Trunk reproducibility check need a browser and
  Node, which are not available here.
- CI covers 5 OSes in the workflow file, but only Linux x86_64 was built and tested
  in this environment.
