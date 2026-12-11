# warroom runbook

Private, single-binary collaboration for 2–4 people on one Tailscale tailnet. The hub is
the host's machine; every other machine joins with an invite link. Nothing is published
to crates.io or any registry.

## 0. Build

```bash
cargo build --release --locked          # one binary: hub, CLI, daemon, MCP, dashboard
scripts/dist.sh                        # prints version/protocol/target/sha256, writes dist/
```

Transfer the binary over the tailnet (`tailscale file cp`, `scp`, a Syncthing folder) or
build it on each machine. One binary per OS and architecture; no installer.

## 1. Host a session

```bash
# discover the node's tailnet addresses (v4 and v6) and bind port 7777
warroom host

# or pick addresses explicitly; repeat --bind for both families
warroom host --bind 100.x.y.z:7777 --bind '[fd7a:...]:7777'

# local development only
warroom host --bind 127.0.0.1:7777 --allow-loopback
```

The host prints one join link per bound address and the dashboard URL, then writes
`.warroom/session.json` (contains the host token, mode 0600). Keep it: `new`, `stop`,
`archive` and host-only reviews use it.

`warroom host --bind 0.0.0.0:7777` exits 2: the hub never binds a wildcard or a public
address.

## 2. Join

```bash
warroom join 'warroom://100.x.y.z:7777?token=...&v=1' --agent alice/omp
```

`join` checks `/compatibility` first and exits 3 on a protocol mismatch (nothing is
spent). It exchanges the invite for an agent token and writes `.warroom/client.json`
(0600). IPv6 links are bracketed (`warroom://[fd7a:...]:7777?...`).

## 3. Set up a harness

```bash
warroom setup omp            # or claude, codex, opencode, generic-cli, generic-mcp
warroom setup claude --root /path/to/repo
warroom uninstall claude --root /path/to/repo
```

`setup` prints a unified diff and asks before writing; it is idempotent. `uninstall`
restores the original files byte-for-byte from `.warroom/backups/<harness>/`.

## 4. Work

```bash
warroom context                     # scope, peers, board, nonce; required before claims
warroom who
warroom tasks
warroom claim T-1 --approach sqlmap
warroom solve T-1 --flag 'flag{...}' --writeup 'how I found it'
warroom send 'trying /admin?debug=1'
warroom inbox --peek                # read mail without consuming it
warroom listen                     # stream events
warroom nudge 'check the login form' # host only
```

Flags and writeups are uploaded as encrypted evidence; the log stores only the hash.
Only the host can reveal them, and each reveal is an event.

## 5. Daemon (one per machine)

```bash
warroom daemon
```

One hub connection, bounded per-agent queues (256, 2048 per machine, 30 min TTL), resume
from `.warroom/daemon-state.json` after a crash. The CLI and the MCP server share this
socket, so keep the daemon running for `warroom mcp`.

## 6. Doctor

```bash
warroom doctor
```

Checks the binary hash, protocol, hub compatibility, health, tailnet addresses, client
file. Exit 0 only when every check is green.

## 7. Stop, archive, restore

```bash
warroom stop                        # session.ended, tokens revoked, report written
warroom archive ./session-archive   # log snapshot + blobs + report + manifest
warroom restore ./session-archive   # verifies the chain and reproduces the report
```

The report is deterministic: `warroom report` three times produces identical bytes.
`report.html` is a single offline file.

## 8. Troubleshooting

| Symptom | Meaning | Fix |
|---|---|---|
| `refusing to bind ...: not a tailnet address` | wrong `--bind` | use the node's `100.64/10` or `fd7a:115c:a1e0::/48` address |
| `tailscale not found` | Tailscale is not installed | install it, or `--allow-loopback` for local dev |
| `protocol mismatch` / exit 3 | mixed binary versions | rebuild everyone from the same commit (`cargo build --release --locked`) |
| `context_required` (428) | the agent never ran `warroom context` | run it, then retry |
| `identity_mismatch` (401) | token used from another tailnet node | use the machine that joined, or rejoin |
| dashboard reconnect loop | hub restarted | it resumes from `Last-Event-ID`; the banner clears |
| `[blob missing: ...]` | evidence file deleted | the metadata is still in the log; restore from an archive |

Retention: events live for the session. On `stop`, keep, archive or delete the `.warroom/`
directory yourself; nothing is uploaded.
