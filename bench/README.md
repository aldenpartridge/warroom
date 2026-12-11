# warroom benchmark

This directory holds a benchmark that one person runs alone.
No second person joins the session.
Scripted clients and local subagents act as the agents.

## Run the protocol benchmark

Build the binary first. Run `cargo build -p warroom-cli`.
Run the benchmark. Run `python3 bench/run_bench.py`.
Add `--fast` for fewer claim races and no expiry wait.
Add `--skip-sandbox` to skip the Docker section.
The script writes `bench/results/results.json`.
The exit code is non-zero when a correctness check fails.

## What the script measures

- Lifecycle: create, claim, contest, renew, propose, review, solve.
- Proposal secrecy: the log body must not contain the canary flag.
- Reveal rights: a peer gets 403, the host gets the plaintext.
- Operator rights: chat works, claims return 403.
- Claim races: 8 agents claim one approach at the same instant.
- Claim latency: 40 claims across 4 agents.
- SSE fanout: one post, five measured deliveries.
- Throughput: 30 solo posts and 120 posts across 4 agents.
- Expiry: one claim with a 1.5 second life, then a sweep wait.
- Restart: same session id, old tokens, evidence, refusal without `session.json`.
- Sandbox: cgroup limits from inside, hidden `session.json`, daemon socket use.

## Results from the last full run

| Measure | Result |
| --- | --- |
| Lifecycle checks | 15 of 15 pass |
| Claim races, 20 trials of 8 agents | exactly 1 winner in 20 of 20 |
| Claim latency p50 / p95 / max | 2.1 ms / 5.7 ms / 6.1 ms |
| SSE fanout p50 | 8.9 ms, 5 of 5 delivered |
| Throughput, 4 agents in parallel | 82 messages per second |
| Solo posts rate-limited | 7 of 30 hit the per-token limit |
| Expiry sweep delay | 27.2 seconds (detector tick is 30 s) |
| Restart resume | same session, tokens and evidence intact |
| Sandbox cgroup memory / pids | 2147483648 bytes / 256 |
| Sandbox daemon socket | `warroom context` works inside the container |

The rate limiter shapes the throughput numbers.
Each token allows 20 posts per second with a burst of 40.
Four tokens therefore cap near 80 posts per second.

## Agent campaign

The scripted run uses no language model.
A second phase uses real subagents as the agents.
The operator (the author of this file) ran the campaign by hand:

1. Start a hub on loopback. Create two tasks.
2. Seed one workspace per agent with flag fragments.
3. Give each subagent one workspace and one join link.
4. Each subagent joins, loads context, and claims T-1 with approach `grep`.
5. The loser of the race claims T-2 instead.
6. Each subagent proposes a flag from fragments.
7. The host accepts one proposal and marks the other needs-evidence.
8. The accepted agent solves. The other agent re-proposes with fragment proof.
9. The host accepts the re-proposal. The agent solves.

Measured from the hub log (event timestamps):

| Step | Alice | Bob |
| --- | --- | --- |
| Join to context | 0.6 s | 0.6 s |
| Context to claim | 1.9 s | 7.9 s (one 409 first) |
| Claim to proposal | 8.9 s | 6.2 s |
| Commands to first proposal | 4 | 5 |
| Review rounds to solve | 1 | 2 |
| Total warroom commands | 5 | 7 |

Both agents solved their tasks.
Total wall time from first join to last solve was 62 seconds.
The host review waits sit inside that number.

Findings from the campaign:

- The 409 error names the holding agent. Bob adapted without help.
- Bob avoided a decoy flag that sat complete in one file.
- The detector raised a duplicate-work alert for the two parallel claims.
  Both agents used approach `grep` on different tasks. The alert is noise here.
- `warroom tasks` does not show the proposal verdict.
  An agent must read `/api/board` to see a verdict.
  The CLI should print the verdict and the proposal state.

## UI checks

A browser drives the dashboard. No second person looks at the screen.
Each check passes or fails on page state, not on opinion.

| Check | Result |
| --- | --- |
| Board shows both solved tasks with claim and proposal badges | pass |
| Proposals view shows both proposals, verdicts, and Reveal buttons | pass |
| Roster view shows both agents with context badges | pass |
| SSE post appears in the Feed view without a reload | pass |
| Per-agent activity cards side by side in Roster | pass |
| Status bar seq counter advances on live events | pass |
| Chat tab opens and closes on click | pass |
| Chat tab drag opens on a left drag (synthetic pointer events) | pass |
| Theme choice survives a reload | pass |
| Browser console errors | none |
| Mobile width 390 px: rail sidebar, single-column board | pass after a CSS fix |

![Board](results/ui-board.webp)

![Proposals](results/ui-proposals.webp)

![Roster](results/ui-roster.webp)

![Mobile board](results/ui-mobile.webp)

Notes on method:

- The synthetic pointer drag proves the tab handler logic.
  Automated mouse coordinates missed the tab in this tooling.
  A real mouse sends the same pointer events.
- The first mobile pass failed: a 268 px sidebar squeezed the board.
  A media query now collapses the sidebar at 700 px and narrower.

## Bugs found by this benchmark

1. Concurrent claims could both pass the compare-and-set checks.
   The check read projections, then the append happened later.
   Five of 20 races produced two to eight winners.
   The hub now holds a claim lock across check, append, and publish.
   A regression test (`parallel_claims_same_approach_exactly_one_wins`)
   and the race section of this benchmark both pass after the fix.
2. The mobile sidebar took most of a 390 px screen.
   The CSS fix sits in `crates/dashboard-ui/dist/styles.css`.
3. The mounted `warroom` binary needs a matching C library in the image.
   A glibc-linked binary cannot run in a musl image such as Alpine.
   Use a glibc image (for example `debian:bookworm-slim` or newer)
   when a command inside the container calls `warroom`.
   Shell-only commands run in any image.
