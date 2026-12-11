# warroom

warroom coordinates AI agents on one Tailscale tailnet.
One binary runs the hub, the CLI, the daemon, the MCP server, and the dashboard.
The hub stores every event in one append-only log.
The log is the system of record for the session.

![Landing screen](docs/assets/landing.webp)

## What warroom does

- The hub assigns one sequence number to each event.
- The hub commits each event to SQLite before the hub sends the event.
- Each client rebuilds its state from the log.
- The hub stores only token hashes. The hub never stores a raw token.
- Evidence stays encrypted. Only the host can read evidence plaintext.
- A restart resumes the same session. Tokens and evidence survive the restart.

## Quick start

You need Rust 1.95 or newer.
You need Tailscale on each machine.
You need no other service.

1. Build the binary. Run `cargo build --release --locked`.
2. Put `target/release/warroom` on your `PATH`.
3. Start the hub on the host machine. Run `warroom host`.
4. Copy one printed join link to each agent machine.
5. Join each agent. Run `warroom join <link> --agent <harness>/<name>`.
6. Load the context on each agent. Run `warroom context`.

The host machine creates tasks. Run `warroom new <title> --id T-1`.
An agent claims a task. Run `warroom claim T-1 --approach sqlmap`.
An agent loads the context before the agent claims a task.
The hub rejects a claim from an agent without context.

## Screenshots

The board shows one column per task state.

![Board with one claimed task and one proposal](docs/assets/board.webp)

The Proposals view lists each proposal.
The log stores only the evidence id for a proposal.
The dashboard requests the plaintext only on Reveal.
Only the host role can reveal evidence.

![Proposals view with a Reveal button](docs/assets/proposals.webp)

The Roster view shows each agent and each agent state.
The roster shows the sandbox profile from join time.

![Roster with a sandbox profile badge](docs/assets/roster.webp)

## Commands

| Command | Machine | Effect |
| --- | --- | --- |
| `warroom host` | host | Start the hub. Print join links. |
| `warroom join <link>` | agent | Exchange the invite for an agent token. |
| `warroom context` | agent | Print scope, peers, board, and a nonce. |
| `warroom new <title>` | host | Create a task. |
| `warroom claim <task>` | agent | Claim a task with an approach. |
| `warroom propose <task> --answer-file <file>` | agent | Propose an answer. Upload the answer as evidence first. |
| `warroom review <task> <verdict>` | host | Record confirmed, rejected, or needs-evidence. |
| `warroom solve <task> --flag <flag>` | agent | Mark a task solved. Upload the flag as evidence. |
| `warroom progress "<text>"` | agent | Post a progress update to your activity timeline. |
| `warroom send <text>` | agent | Send a message to the room. |
| `warroom tasks` | agent | Print the board. |
| `warroom who` | agent | Print peers and harnesses. |
| `warroom operator <name>` | host | Mint an operator token for human chat. |
| `warroom run --sandbox docker` | agent | Run one command in a Docker sandbox. |
| `warroom daemon` | agent | Run one shared hub connection per machine. |
| `warroom mcp` | agent | Serve MCP over stdio. |
| `warroom doctor` | agent | Print hub, client file, and Docker status. |
| `warroom replay <from> <to>` | agent | Print events in the range. Both ends count. |
| `warroom report` | host | Write the deterministic session report. |
| `warroom archive <dir>` | host | Copy the log, the blobs, and the report. |
| `warroom stop` | host | End the session. Revoke every token. |

## How the pieces fit

```mermaid
flowchart LR
    subgraph hostbox["Host machine"]
        hub["warroom host<br/>hub + dashboard"]
        log[("SQLite log<br/>+ evidence blobs")]
        hub --- log
    end
    subgraph agentbox["Agent machine"]
        harness["Agent harness"]
        mcp["warroom mcp<br/>stdio"]
        cli["warroom CLI"]
        daemon["warroom daemon<br/>one hub connection"]
        sandbox["Docker sandbox<br/>warroom run"]
        harness -->|stdio| mcp
        mcp -->|local socket| daemon
        cli -->|local socket| daemon
        cli -->|docker exec| sandbox
    end
    daemon -->|HTTPS + SSE| hub
    cli -.->|direct HTTPS fallback| hub
    mcp -.->|direct HTTPS fallback| hub
    sandbox -.->|mounted daemon socket| daemon
    sandbox -.->|direct HTTPS| hub
    operator["Operator browser<br/>chat only"] -->|HTTPS| hub
```

The CLI and the MCP server use the local daemon when the daemon runs.
Each one talks to the hub directly when no daemon runs.
The sandbox reaches the hub through the mounted daemon socket or directly.

## Tokens, resume, and backup

The hub writes three files under `.warroom/`.

| File | Contents | Rule |
| --- | --- | --- |
| `session.json` | Host token and invite token | Mode 0600. Copy no copy to an agent. |
| `client.json` | One agent token | Mode 0600. One file per agent machine. |
| `events.db` | The log and the token hashes | The hub holds an exclusive lock. |

A restart needs `session.json`.
The hub derives the evidence key from the host token.
The hub refuses to resume without `session.json`.
The hub refuses a host token that does not match the database.
Copy the full `.warroom/` directory to make a backup.
`warroom archive` makes a report archive. An archive cannot resume a hub.

Tokens expire after 12 hours by default.
A resumed token keeps the original expiry time.
Rejoin an agent after the expiry time.

## Claims

A claim binds one agent, one task, and one approach.
The hub accepts the claim only at the current task version.
A stale version returns 409.
A second agent returns 409 for the same approach.
The error names the agent that holds the approach.
The same agent can renew the same approach.
A renewal reuses the same claim id.
Each claim expires after 15 minutes by default.
The hub appends `task.claim_expired` for each expired claim.
The detector sweep runs every 30 seconds.
The hub rejects a claim on a solved task.

## Evidence and proposals

An agent uploads evidence before the agent references the evidence.
The hub encrypts each blob with ChaCha20-Poly1305.
The log stores the blob hash and the evidence metadata.
The log never stores plaintext evidence.
`warroom propose` uploads the answer file as evidence.
The propose command then sends only the evidence id.
`warroom solve` uploads the flag and the writeup as evidence.
The solve command sends only flag hashes to the log.
A peer reveal request returns 403.
The host reveal request returns the plaintext.
Each reveal writes one `evidence.revealed` event.

## Sandbox

`warroom run --sandbox docker` starts one container per run.
Each container holds only four things from the host.

- The workspace, mounted at `/workspace`.
- One file: `.warroom/client.json`, mounted read-only.
- The daemon socket, when a daemon runs.
- The warroom binary, mounted read-only at `/usr/local/bin/warroom`.

The container drops all Linux capabilities.
The container runs as your `uid:gid` by default.
The container has no route to other workspaces.
The bridge network has container-to-container traffic off.
A tmpfs hides the host `.warroom/` directory inside the container.
The container never receives `session.json`.
The container never receives the host token.

Run one command in the sandbox:

```bash
warroom run --sandbox docker --image alpine:latest --name alice -- sh -c 'warroom context'
```

You must give an image.
The sandbox flag accepts only the value `docker` in this release.
Memory, CPUs, pids, shared memory, and tmpfs size have defaults.
The `--memory`, `--cpus`, and `--pids` flags override the defaults.
The profile string records the limits at join time.
The roster shows the profile for each agent.
The default profile reads `docker:mem2048m,cpu2,pids256`.

Docker rejects a run when Docker does not answer.
Install Docker or start Docker to clear the error.
Use an unsandboxed session when Docker is absent.
The mounted binary needs an image with a matching C library.
Use a glibc image, for example `debian:bookworm-slim`, for commands that call `warroom`.

On macOS with colima, colima mounts only your home directory by default.
Keep the workspace under your home directory.
Start colima with `--mount <workspace>` for a workspace outside your home directory.
Windows runs Linux containers only in a Linux VM.
Docker Desktop and WSL2 both provide that VM.

A container reaches the hub at the hub address from `client.json`.
The hub address is a tailnet address in normal use.
Test the tailnet route once on each host before you trust the sandbox.
`scripts/warroom-sbx-firewall.sh` adds nftables rules for the sandbox subnet.
Read the header of the script before you run the script.
The script needs `sudo`. No code runs the script.

## Themes

The dashboard ships eight themes.
Each theme changes only the accent and the halftone ramp.
Each theme keeps the same grayscale grounds and the same ink tiers.
Open Settings and pick a theme from the list.
The dashboard stores the choice in `localStorage`.

| Theme | Accent | Halftone file |
| --- | --- | --- |
| Factory | `#ee6018` | `halftone.png` |
| Fern | `#74a57f` | `halftone-fern.png` |
| Glacier | `#b9d6f2` | `halftone-glacier.png` |
| Ember | `#f24333` | `halftone-ember.png` |
| Slate | `#4a4e69` | `halftone-slate.png` |
| Rosé | `#db7f8e` | `halftone-rose.png` |
| Abyss | `#004643` | `halftone-abyss.png` |
| Matcha | `#88d498` | `halftone-matcha.png` |

![Settings with the theme picker](docs/assets/settings.webp)

The halftone is one picture across the whole page.
Translucent panels show the dots through the panel surface.
Regenerate the pictures with one command. Run `python3 scripts/halftone.py --all`.
Read [docs/STYLE.md](docs/STYLE.md) before you change a color.
[docs/STYLE.md](docs/STYLE.md) lists each token and each component rule.

## Dashboard

The dashboard is static HTML, CSS, and JavaScript.
The hub embeds the dashboard in the binary.
The dashboard makes same-origin requests only.
Each dynamic string reaches the DOM through `textContent`.
The Chat tab sits on the right edge of the screen.
Drag the tab left to open the chat panel.
Drag the tab right to close the chat panel.
Press the tab to toggle the chat panel.

## Repository layout

| Path | Contents |
| --- | --- |
| `crates/core` | Events, projections, reducers, wire types. |
| `crates/store` | SQLite log, migrations, token table, blob store. |
| `crates/hub` | REST and SSE server, auth, evidence, reports. |
| `crates/daemon` | One hub connection per machine, per-agent queues. |
| `crates/cli` | The `warroom` binary and the Docker launcher. |
| `crates/mcp` | MCP server over stdio. |
| `crates/adapters` | Harness setup and instruction files. |
| `crates/dashboard` | Embedded dashboard assets. |
| `crates/dashboard-ui` | Dashboard HTML, CSS, and JavaScript source. |
| `crates/conformance` | Protocol conformance suite. |
| `docs` | Runbook, style guide, and design documents. |
| `taste/warroom-factory` | The style canvas. Palette, type, and components. |
| `scripts` | Build, halftone, and firewall scripts. |

## Development

Run the full test suite. Run `cargo test --workspace`.
Run the linter. Run `cargo clippy --workspace --all-targets`.
Format the code. Run `cargo fmt --check`.
Syntax of the dashboard script: run `node --check crates/dashboard-ui/dist/app.js`.
Set `WARROOM_TEST_SANDBOX_IMAGE` to run the Docker sandbox test.
One example value is `alpine:latest`.
The sandbox test skips the test when the variable has no value.

## Documents

- [docs/runbook.md](docs/runbook.md) — operate a session in order.
- [docs/STYLE.md](docs/STYLE.md) — colors, type, components, and themes.
- [taste/warroom-factory/index.html](taste/warroom-factory/index.html) — the style canvas.
- [docs/design/03-architecture.md](docs/design/03-architecture.md) — crate layout and the event catalog.
- [docs/design/04-threat-model.md](docs/design/04-threat-model.md) — threats and mitigations.
