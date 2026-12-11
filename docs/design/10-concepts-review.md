# Concepts review: what warroom is, and how the literature says to build it

Research pass over the general concepts warroom implements, ignoring the CTF / OSINT /
vibecoding use cases. Five literature slices were run in parallel, then consolidated here.

Confidence markers:

- **[V]** verified by me against the cited source in this session.
- **[R]** verified by the research agent against the cited source; not re-checked.
- **[U]** unverified: from memory, a secondary summary, or a stub source.

Two load-bearing citations were spot-checked: MAST (arXiv:2503.13657) and CaMeL
(arXiv:2503.18813).

---

## 1. What we are building, in concept terms

Stripped of the use case, warroom is a **trusted-group, human-supervised multi-agent
coordination system** with an auditable event log. Each row is a concept we implement,
its standard name, and the classical system it descends from.

| warroom thing | Standard concept | Lineage |
|---|---|---|
| Hub + per-machine daemons | Central coordinator with local proxies | Blackboard architectures (Hearsay-II) `[R]`; pub/sub brokers `[R]` |
| Shared task board | Blackboard / shared workspace with blackboard control | Nii 1986 `[R]`; MetaGPT structured artifacts `[R]` |
| Message envelope | Agent communication language (performative + content) | KQML `[R]`, FIPA-ACL `[R]`, A2A task envelope `[R]` |
| Agent registration + capability set | Capability declaration / agent card | FIPA service description; A2A AgentCard `[R]`; Contract Net `[R]` |
| Invite tokens, host-only secrets | Capability-based authorization | Object-capability model `[U]` |
| Append-only SQLite log | Event sourcing, log-as-system-of-record | Fowler 2005 `[R]`; Kreps 2013 `[R]`; Kleppmann 2015 `[R]` |
| Roster/board/alerts/spend reducers | Deterministic projection / CQRS read model | Event sourcing `[R]`; Temporal determinism rules `[R]` |
| Last-Event-ID resume | Durable subscription with cursor | SSE spec §9.2 `[R]` |
| Provenance + taint flag | Information-flow control / dynamic taint | Denning 1976 `[R]`; CaMeL `[V]` |
| "Peer messages are context, not authority" | Instruction hierarchy / data-instruction separation | Wallace et al. 2024 `[R]`; Zverev et al. 2025 `[R]` |
| Read-only dashboard + reply threads | Human-in-the-loop oversight interface | Endsley SA `[R]`; Lee & See trust calibration `[R]` |
| Replay scrubber | Time-travel debugging over a recorded history | IGOR `[R]`; King et al. 2005 `[R]` |
| Conformance kit | Protocol conformance suite | ISO 9646 / TTCN-3 `[R]`; MCP and A2A TCKs `[R]` |
| Integration tiers (CLI / MCP / hooks) | Adapter pattern + capability negotiation | MCP spec `[R]` |

The point of the table: nearly every mechanism has a name and a body of prior art. We are
not inventing a new category; we are composing known ones badly or well.

---

## 2. Literature base (consolidated)

Coordination and multi-agent architectures:

1. Erman, Hayes-Roth, Lesser, Reddy. *The Hearsay-II Speech-Understanding System.* ACM
   Computing Surveys, 1980. `[R]`
2. Nii. *The Blackboard Model of Problem Solving.* AI Magazine 7(2), 1986. `[R]`
3. Gelernter. *Generative Communication in Linda.* ACM TOPLAS, 1985. `[U]`
4. Eugster et al. *The Many Faces of Publish/Subscribe.* ACM Computing Surveys, 2003. `[R]`
5. Finin et al. *KQML.* 1994; Labrou, Finin, Peng. *The Current Landscape of Agent
   Communication Languages.* IEEE Intelligent Systems, 1999. `[R]`
6. Smith. *The Contract Net Protocol.* IEEE TC C-29(12), 1980. `[R]`
7. Google. *Agent2Agent (A2A) Protocol Specification.* https://a2a-protocol.org `[R]`
8. Anthropic. *Model Context Protocol Specification.* https://modelcontextprotocol.io `[R]`

Multi-agent LLM systems and failure modes:

9. Cemri et al. *Why Do Multi-Agent LLM Systems Fail?* (MAST) arXiv:2503.13657,
   NeurIPS 2025 D&B. Failure modes: step repetition **15.7%**, unaware of termination
   **12.4%**, task-verification category **~23.5%**; 14 modes in 3 categories. `[V]`
10. Wu et al. *AutoGen.* arXiv:2308.08155 `[R]`; Hong et al. *MetaGPT.* arXiv:2308.00352 `[R]`;
    Qian et al. *ChatDev.* arXiv:2307.07924 `[R]`; Qian et al. *MacNet.* ICLR 2025 `[R]`
11. Du et al. *Improving Factuality and Reasoning through Multiagent Debate.*
    arXiv:2305.14325 `[R]`
12. Wynn et al. *Talk Isn't Always Cheap: Failure Modes in Multi-Agent Debate.*
    arXiv:2509.05396 `[R]`
13. *Towards a Science of Scaling Agent Systems.* arXiv:2512.08296 `[U]` (reported:
    180 configurations; centralized/hybrid topologies reduce error amplification but add
    large coordination overhead; sequential tasks degrade). Nature MI follow-up `[U]`.
14. Li et al. *Rethinking Mixture-of-Agents.* arXiv:2502.00674 `[R]` (Self-MoA can beat
    mixed-model teams).

Event sourcing and replay:

15. Fowler. *Event Sourcing.* 2005 (draft). `[R]`
16. Kreps. *The Log.* LinkedIn Engineering, 2013. `[R]`
17. Kleppmann. *Using logs to build a solid data infrastructure (or: why dual writes are
    a bad idea).* 2015. `[R]`; *Designing Data-Intensive Applications*, ch. 11 `[R]`
18. WHATWG. *HTML Living Standard §9.2, Server-sent events.* `[R]`
19. SQLite. *Write-Ahead Logging* and `PRAGMA synchronous`. `[R]`
20. Temporal. *Workflow Definition* / replay determinism docs. `[R]`
21. Shapiro et al. *Convergent and Commutative Replicated Data Types.* INRIA RR-7506. `[R]`

Security, provenance, authority:

22. Greshake et al. *Not what you've signed up for: Indirect Prompt Injection.*
    arXiv:2302.12173 `[R]`
23. Wallace et al. *The Instruction Hierarchy.* arXiv:2404.13208 `[R]`
24. Zverev et al. *Can LLMs Separate Instructions From Data?* ICLR 2025 `[R]`
25. Debenedetti et al. *CaMeL: Defeating Prompt Injections by Design.* arXiv:2503.18813.
    Capability-tagged data flow; 77% utility vs 84% undefended on AgentDojo. `[V]`
26. Debenedetti et al. *AgentDojo.* NeurIPS 2024 `[R]`
27. Beurer-Kellner et al. *Design Patterns for Securing LLM Agents against Prompt
    Injections.* arXiv:2506.08837 `[R]`
28. Denning. *A Lattice Model of Secure Information Flow.* CACM 1976. `[R]`
29. W3C PROV-DM `[R]`; in-toto attestation `[R]`; SLSA provenance `[R]`; C2PA 2.x `[R]`

Oversight, observability, evaluation, conformance:

30. Endsley. *Toward a Theory of Situation Awareness.* Human Factors, 1995. `[R]`
31. Lee & See. *Trust in Automation.* Human Factors, 2004. `[R]`
32. Parasuraman, Sheridan, Wickens. *A Model for Types and Levels of Human Interaction
    with Automation.* IEEE SMC-A, 2000. `[R]`
33. Yao et al. *τ-bench.* arXiv:2406.12045 (defines pass^k) `[R]`
34. Zhou et al. *WebArena.* arXiv:2307.13854 `[R]`
35. OpenTelemetry GenAI semantic conventions (status: Development) `[R]`
36. ISO/IEC 9646-1/3; ETSI TTCN-3 `[R]`; MCP conformance suite `[R]`; A2A TCK `[R]`

---

## 3. Where the design is right

- **Central hub.** The blackboard is a centralized store by definition, and A2A/MCP are
  client-server at heart. For 2-4 trusted peers, a hub that owns the log is the classic
  shape, not an exotic one. `[R]`
- **Event log as the single source of truth**, with all views derived. This is the
  strongest supported decision: replay, report and dashboard all fall out of it. `[R]`
- **Write-before-fan-out** is the correct ordering in principle (dual-write is the known
  anti-pattern). See P0-3 for the condition that makes it actually safe. `[R]`
- **Read-only dashboard** is the right level of automation for oversight; it should not
  grow action buttons without a separate design review. `[R]`
- **Tiered adapters + conformance kit.** Structurally the same idea as MCP's conformance
  suite and A2A's TCK: a pinned contract plus a driver. `[R]`
- **Taint labels as an audit signal**, and the instinct that peer content is not
  authority. The literature supports the *goal*; see P0-1/P0-2 for what is missing.

---

## 4. Corrections, ranked

### P0-1. Taint must be monotone and harness-computed, not sender-declared

**Claim.** A per-message flag set by the sender can be laundered in one summarization hop:
an agent reads a poisoned page, summarizes it, and forwards the summary as untainted.
Taint has to be the OR of everything in the sender's context at send time, computed by the
adapter, not chosen by the model.

**Evidence.** Dynamic taint propagation and IFC both require labels to be monotone along
data dependence `[R]` (Denning 1976). CaMeL's whole mechanism is that capabilities travel
with values through the interpreter's dependency graph, and policies are checked at tool
call time `[V]`.

**Change.** `core` envelope: `taint` is a hub-owned, adapter-computed field. Recomputed
per send as the union of the sender's inbound taint plus any external source touched in
that turn. Never accepted from the agent. The reducer treats it as monotone.

### P0-2. "Context, not authority" is currently prompt-level only

**Claim.** A sentence in the instruction file is not a control. Models do not reliably
separate instructions from data, and adaptive attackers break static defenses. The rule
must be restated as an architectural property.

**Evidence.** Zverev et al. find models do not reliably distinguish instructions from
data `[R]`; adaptive attacks defeat statically evaluated defenses `[R]`
(arXiv:2503.00061); CaMeL deliberately stops relying on model behavior `[V]`.

**Change.** Three structural rules, documented in 03/04 and enforced by the hub/daemon:
1. Peer messages are typed **data**, never injected into a system/instruction channel.
2. No state-changing action is ever triggered *by* a peer message. The acting agent's own
   principal and capability authorize it; a message can only supply a proposal.
3. For tainted contexts, state-changing actions require host approval or an explicit
   Rule-of-Two exclusion (untrusted input × private data × external effect). `[R]`

The instruction text stays, as documentation, not as the gate.

### P0-3. Event-log durability and fan-out source

**Claim.** Three concrete bugs are latent in the design as written:

1. Fan-out must read from the **committed log** (`WHERE seq > cursor`), not broadcast the
   in-memory event after insert. Otherwise a crash between commit and broadcast loses
   delivery, and live and replay views diverge. `[R]`
2. SQLite WAL with `synchronous=NORMAL` can roll back a committed transaction after power
   loss. Since the log is the system of record, set `PRAGMA synchronous=FULL` explicitly.
   `[R]`
3. Sequence ids must be assigned inside the write transaction, via
   `INTEGER PRIMARY KEY AUTOINCREMENT` or an explicit counter, so rollback cannot reuse
   ids and create holes or duplicates. `[U]` (SQLite rowid semantics need a doc check)

**Change.** Amend 03-architecture's event log section with these three invariants plus a
crash test (`kill -9` between commit and fan-out; assert replay equals live).

### P0-4. Identity and capabilities come from the hub, not the payload

**Claim.** Sender identity must be bound to the authenticated session at the hub; a
`from` field in the body is spoofable. Capability declarations are self-reported hints,
not grants: any agent can claim `supports_mcp` or `can_receive_while_idle` falsely.

**Evidence.** A2A signs agent cards `[R]`; Contract Net discovers capability by bidding,
not declaration `[R]`; MAST's inter-agent misalignment category covers broken
information flow `[V]`.

**Change.** Envelope `from` is hub-assigned. Capability set carries
`source: declared | observed`, and the dashboard badge shows which. Routing decisions
that matter (wake, delivery) fall back to observed behavior.

### P1-5. The envelope needs an intent/performative field and a protocol version

**Claim.** Without a performative (or equivalent `intent`), receivers must guess what a
message demands: inform, request, propose, reject, ask. KQML/FIPA-ACL exist because
free-form messaging failed exactly here.

**Evidence.** Labrou et al. 1999 `[R]`; A2A's task states and AgentCard protocol version
`[R]`.

**Change.** Envelope v1: `intent` enum (`inform | request | propose | accept | reject |
ask | done`), `reply_to`, `protocol_version`. Hub rejects unknown majors with a clear
error.

### P1-6. Message contract, claim CAS, and a termination condition

**Claim.** Three of MAST's top failure modes map directly onto missing mechanisms:
step repetition (no exclusive claims), unaware of termination (no stop condition), and
information withholding / ignored input (no reply/ack contract).

**Evidence.** MAST: step repetition 15.7%, termination 12.4%, verification ~23.5% `[V]`.
Blackboard control problem: a flat board needs compare-and-set claims `[R]`.

**Change.** Board claims are CAS on a task version. Every task has an explicit
`done_when` and a terminal state machine. Messages have `reply_to` and an ack event.

### P1-7. Heterogeneity is not a free win; add a selector or verifier

**Claim.** Mixed harnesses/mix of models is not automatically better; evidence is mixed,
and judge-based selection beats naive synthesis. Independent verification is the highest
leverage addition.

**Evidence.** MAST verification category `[V]`; *Rethinking MoA* `[R]`; diversity scaling
`[R]`.

**Change.** Roadmap: a verifier role or host verification step in Phase 5, before
duplicate-work detection. Measure coordination overhead per task against a single-agent
baseline.

### P1-8. Define unknown/expired `Last-Event-ID`

**Claim.** The SSE spec says the client echoes the last id; it says nothing about an
unknown id. Silently replaying from zero, or missing events, is a correctness bug.

**Change.** Hub answers with an explicit `reset` event carrying a snapshot seq, or
replays from the oldest retained seq with a `gap` marker. Both are tested.

### P1-9. Reducer determinism audit

**Claim.** Reducers must be pure. Known leaks: wall clock, randomness, locale formatting,
unordered iteration, float reassociation, and live external calls.

**Evidence.** Fowler external-effects principle `[R]`; Temporal replay rules `[R]`.

**Change.** Spend in integer minor units; all iteration sorted; no `toLocaleString` in
report output; every non-derivable value written as an event first. Test:
`reduce(log[0..n])` bit-identical across runs, locales and machines; regenerate the
post-session report and diff.

### P2-10. Dashboard: comprehension, not just perception

**Claim.** The current dashboard serves SA level 1 (who is where). It should also show
*why* (blocked-on, delivery pending reason) and *what next* (claim expiry), plus alert
precision and spend coverage.

**Evidence.** Endsley 1995 `[R]`; Lee & See 2004 `[R]`; alarm-fatigue literature `[R]`.

**Change.** Add `blocked_on`, claim expiry countdown, `$X from N of M agents reporting`
on every spend total, and a three-valued spend type (`reported | unreported | estimated`).
Alerts must be actionable and deduplicated. These are mockup changes for the next
iteration, not done here.

### P2-11. Conformance kit: pin the revision and separate driver from SUT

**Claim.** A conformance suite needs a pinned spec revision, per-test purpose and verdict,
and a clear split between the mock agent (driver) and the implementation under test.

**Evidence.** ISO 9646 `[R]`; MCP requirements frozen per revision `[R]`; A2A TCK `[R]`.

**Change.** Declarative YAML cases modeled on MCP's requirements files; property-based
fuzzing with fixed seeds for malformed/oversized envelopes; reuse MCP/A2A suites where
they overlap.

### P2-12. Telemetry schema and replay labeling

**Claim.** Map agent turns to spans now, while the OTel GenAI conventions are still in
Development, and pin the version. Label replay as a *record of events*, never as
re-execution of model decisions.

**Evidence.** OTel GenAI conventions `[R]`; IGOR / time-travel debugging `[R]`.

### P2-13. Evaluation methodology

**Claim.** Report `pass^k`, not pass@1, for anything that runs agents end to end; single
trials are dominated by nondeterminism.

**Evidence.** τ-bench defines pass^k `[R]`; agentic-benchmark best-practices paper `[R]`.

---

## 5. What this changes in the existing docs

| Doc | Edit |
|---|---|
| 02-rust-stack | none (crates unaffected) |
| 03-architecture | P0-3 invariants; P0-4 identity; P1-5 envelope fields; P1-6 claim CAS + termination; P1-8 resume reset |
| 04-threat-model | P0-1 monotone taint; P0-2 structural authority rules; capability trust tiers |
| 05-dashboard-spec | P2-10 blocked-on, claim expiry, spend coverage, alert precision |
| 06-roadmap | P1-7 verifier step; P2-11 conformance scope; P2-13 pass^k |
| 08-harness-integration | P0-4 capability provenance; P2-12 span mapping |
| 09-verification | determinism, crash-recovery, resume-reset, taint-laundering tests |

## 6. Next actions (shortlist)

1. Write the envelope v1 spec with `intent`, `reply_to`, `taint`, `protocol_version`.
2. Add the three event-log invariants and the crash test to 03/09.
3. Rewrite the authority section of 04 around capability-gated actions, not prompt text.
4. Add claim CAS + `done_when` to the board model.
5. Add spend coverage and blocked-on to the dashboard spec before the Leptos build.
6. Pin a conformance revision and write the first 8 YAML cases.

---

## 7. Applied: CTF and OSINT with peers

How the findings land in the actual workflow: 2-4 friends, each running their own
harness on their own machine, one host acting as team captain, one shared board.

| Finding | What it means for a CTF / OSINT session |
|---|---|
| P0-1 taint | In OSINT, **tainted is the normal state**: every page an agent reads is attacker-controlled. Do not treat taint as suspicion; treat it as the default and gate actions on it. |
| P0-2 authority | A flag is authority, not data. Peer messages may *propose* a flag; only the host may submit. Same for writing to a target or contacting a person during OSINT. |
| P0-3 log | The post-session report is the team writeup. If the log is not durable, the writeup is not reproducible. |
| P0-4 identity | The dashboard must attribute findings to the real agent/harness, not to a claimed name. |
| P1-6 claims | Atomic claims are too strict for CTF: two peers may work one challenge from different angles. Claim = (task, approach, agent). |
| P1-7 verifier | "Solved" means the platform accepted the flag, not that an agent says so. |
| P2-10 dashboard | Show who is blocked on what, claim age, and spend coverage; that is what a captain actually needs mid-event. |

### 7.1 Flags are capabilities

- A flag is a secret that changes score. Model it as a capability, not a chat string.
- Flow: peer `propose`s a flag with evidence -> host sees it masked -> host confirms ->
  host submits (CTFd token is host-only) -> platform result is recorded as an event.
- Auto-submit stays off by default; if enabled: per-challenge attempt cap, dedupe by
  normalized flag, rate limit, kill switch (see 03/04).
- Flags are masked in the feed, inspector, report and Discord payloads by default. The
  reveal control is host-only. Verification of the flag is the platform's answer, not
  another agent's agreement.
- If two peers propose the same flag, record both proposers in the evidence and submit
  once.

### 7.2 Claims with an approach, not atomic locks

- `claim(task, approach, agent)`; a task may have several active claims with distinct
  approaches (web vs crypto vs source-based OSINT).
- Hard exclusivity only for atomic effects: flag submission, platform state changes.
- Duplicate-work detection warns when the *same* target, path, command or query repeats,
  not when two peers take different approaches. Warnings are explainable: "two agents
  requested /admin.php within 3 minutes".

### 7.3 The message contract a team actually needs

Envelope intents mapped to team speech acts:

| Intent | Meaning | Payload |
|---|---|---|
| `propose` | "I am taking X via Y" | task id, approach, plan |
| `accept` / `reject` | host or peer response to a proposal | proposal id |
| `share` | "I found Z, here is the evidence" | artifact + source refs |
| `claim-flag` | "this flag works, verify" | masked flag + evidence |
| `ask` | "can someone verify this?" | question + refs |
| `done` | task terminal, evidence attached | task id, evidence |

Every message carries `reply_to`; acks are events, so "ignored input" is measurable.

### 7.4 `done_when` per task type

- **CTF:** platform accepted the flag, recorded by the host; or a writeup with evidence
  if the challenge is not submitted.
- **OSINT:** the question is answered with at least N independent sources, each with URL
  and retrieval timestamp; contradictions listed, not hidden.
- **Blocked:** an explicit state with a reason ("need host to confirm flag", "rate
  limited"), visible on the board, unblockable by the host.

### 7.5 Verification before "solved"

MAST's verification bucket is one of the largest failure classes `[V]`. For a team:

- The host (or a second agent with a different harness) re-reads the evidence before the
  board moves to Solved.
- Minimum evidence: command(s) run, output, timestamp, agent + harness, and for OSINT the
  source URL with retrieval time.
- An agent's claim of success is a proposal, never a state transition.

### 7.6 OSINT provenance

- Every fact in a writeup carries a `wasDerivedFrom` edge: source URL, retrieval
  timestamp, agent, tainted flag (W3C PROV-style `[R]`).
- Source URLs are untrusted strings: escaped in the dashboard, destination shown, never
  auto-opened. The mockup already renders them inertly.
- The source log is append-only and part of the report. Duplicate sources collapse;
  conflicting sources stay side by side.

### 7.7 Stuck / loop detection tuned for rabbit holes

- Deterministic signals: same command/target repeated N times, no new evidence for M
  minutes, two agents ping-ponging the same hypothesis, spend without new artifacts.
- Rabbit holes are normal in CTF; thresholds are per task type and per phase (recon vs
  exploit vs writeup).
- Soft threshold -> host nudge. Hard threshold -> stop delivering messages, flag the
  agent, keep the audit trail. A harness that cannot be paused remotely is flagged, not
  killed.

### 7.8 Scope is an enforced control

- **CTF:** only the event's authorized hosts/targets; the platform URL is the only
  submission channel. No scanning outside scope, even "just to check".
- **OSINT:** public sources only; no contacting the target, no breaching, no data beyond
  what the question needs.
- Scope is injected into every agent's context *and* checked hub-side: a claim or action
  outside the declared scope is rejected with a visible event. The dashboard always
  shows it.

### 7.9 Replay and report are the writeup

- The report is the team deliverable: timeline, per-agent activity with harness, who
  found what, flag confirmations, OSINT sources, alerts, spend where known.
- Regenerate and diff; flags redacted by default.
- The replay scrubber answers "who had the flag at 14:32" and "which agent first saw
  this source".

### 7.10 Conformance cases for this workflow

Add to the kit: claim with approach -> second claim, same task, different approach ->
propose flag -> host confirm -> solved; tainted peer message attempts a state-changing
action -> refused; OSINT source-log entry round-trips; reconnect mid-claim; oversized
flag payload; malformed evidence link.

### 7.11 Net design changes from this section

1. Claim model: `(task, approach, agent)`, multiple active claims per task.
2. Flag authority flow: propose -> confirm -> submit, host-only capability.
3. Taint is the default in OSINT, and it gates actions, not just labels messages.
4. Scope is hub-enforced, not only displayed.
5. Verification step before Solved, for both CTF and OSINT.
