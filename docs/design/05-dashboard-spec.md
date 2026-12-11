# 05 — Dashboard spec

Priority #1 per the brief. This document is the build contract for Phase 1 (static
mockup) and Phase 3 (live). It covers all nine features with data model, events, UI,
failure modes, and abuse cases; the UI is specified component by component with every
state and a token set.

Cross-references: event schemas in `03-architecture.md §6.4`; threat mitigations in
`04-threat-model.md`; harness capability meanings in `08-harness-integration.md`.

---

## 0. Principles

1. **Density over decoration.** 14 px base, 4 px spacing grid, no cards-in-cards, no
   gradients, no emoji, no logos, no shadows except overlays.
2. **Status is never colour alone.** Every status renders as `glyph + word`; colour is a
   third, redundant channel. Same rule for alerts and capability badges.
3. **Provenance is always visible.** Every message row shows an origin chip
   (`host` / `agent` / `peer` / `external`) and thread position. A peer message can never
   be mistaken for an instruction from the host.
4. **Unknown is a first-class value.** Spend/tokens/cost show `unknown`, never `0`,
   never `~`, never an estimate.
5. **One reading column.** The activity feed never reformats while the user reads it:
   new items are appended, never prepended; no auto-scroll unless the user is at the
   bottom and has "follow" on.
6. **Read-only by default.** Host actions are in an explicit action row and require the
   host session; peer/observer views render the same layout with those controls absent
   (not disabled-looking-with-a-tooltip, which leaks what exists).

---

## 1. Information architecture

| Route | Screen | Who |
|---|---|---|
| `/` | Session live (roster + board ribbon + feed + inspector) | all |
| `/board` | Full board (5 columns) | all |
| `/tasks/:id` | Task detail + evidence (also opens as drawer from live) | all |
| `/agents/:id` | Agent inspector | all |
| `/alerts` | Alerts + duplicate work | all |
| `/history?seq=N` | Replay / read-only history mode | all |
| `/report` | Report builder + preview | host |
| `/settings` | Policy, CTFd, Discord, redaction | host |
| `/join` | No-session landing (host or paste link) | anyone |

Desktop-first (≥1280 px), functional at 1024, single-column stack below 900. No mobile
app; the dashboard is expected to be open on a second monitor while agents work.

### 1.1 Layout grid

```
┌──────────────────────────────────────────────────────────────────────────────────────┐
│ HEADER 56                                                                             │
├───────────────┬──────────────────────────────────────────────────┬───────────────────┤
│ ROSTER  288   │ MAIN  flex                                        │ INSPECTOR  384    │
│               │  ┌ BOARD RIBBON 64 ─────────────────────────────┐ │                   │
│ stats         │  ├ FILTER BAR 40 ───────────────────────────────┤ │ tabs:             │
│ agents        │  ├ FEED (virtualized) ──────────────────────────┤ │ Message/Task/     │
│               │  │                                               │ │ Agent/Evidence    │
│               │  └───────────────────────────────────────────────┘ │                   │
├───────────────┴──────────────────────────────────────────────────┴───────────────────┤
│ STATUS BAR 28  (connection, seq, queue, protocol)                                     │
└──────────────────────────────────────────────────────────────────────────────────────┘
```

Inspector collapses at <1280 (opens as overlay from the right), roster collapses at
<1024 (drawer). Nothing is hidden that the user cannot reach by keyboard.

---

## 2. Design tokens

Delivered as CSS custom properties on `:root` and `[data-theme="dark"]`. The dashboard
sets `data-theme` from `prefers-color-scheme` and a manual 3-way toggle
(`system / light / dark`) persisted in `localStorage` under `wr.theme`.

### 2.1 Colour

Light:

| Token | Hex | Use | Contrast |
|---|---|---|---|
| `--bg` | `#FFFFFF` | page | — |
| `--surface` | `#FAFAFA` | roster, inspector, table stripes | — |
| `--surface-2` | `#F4F4F5` | hover, chips | — |
| `--border` | `#E4E4E7` | 1 px rules | 1.3:1 (decorative) |
| `--border-strong` | `#D4D4D8` | chips, buttons | 1.6:1 |
| `--control-border` | `#8A8A93` | form-control boundaries (WCAG 1.4.11) | 3.4:1 |
| `--fg` | `#18181B` | body | 16.9:1 |
| `--fg-muted` | `#52525B` | secondary | 7.9:1 |
| `--fg-subtle` | `#71717A` | timestamps, meta | 5.3:1 |
| `--accent` | `#1D4ED8` | links, primary action, focus | 6.3:1 |
| `--accent-fg` | `#FFFFFF` | on accent | 6.3:1 |
| `--success` | `#15803D` | solved, delivered | 4.7:1 |
| `--warning` | `#B45309` | stuck, pending | 4.6:1 |
| `--danger` | `#B91C1C` | errors, hard alerts | 5.9:1 |
| `--info` | `#0E7490` | external origin, platform | 5.0:1 |

Dark (revised in the Phase 1 review: cooler ground, periwinkle-tinted text, brighter
secondary text — the first pass read as grey-on-black):

| Token | Hex | Contrast on `--bg` |
|---|---|---|
| `--bg` | `#0B0B10` | — |
| `--surface` | `#121218` | — |
| `--surface-2` | `#1A1A22` | — |
| `--border` | `#26262F` | 1.4:1 |
| `--border-strong` | `#35353F` | 2.1:1 |
| `--control-border` | `#6B6B7B` | 3.5:1 (form controls, WCAG 1.4.11) |
| `--fg` | `#E6E6F0` | 15.8:1 |
| `--fg-muted` | `#B4B4C2` | 9.5:1 |
| `--fg-subtle` | `#9494A6` | 6.6:1 |
| `--accent` | `#7AA2F7` | 7.8:1 |
| `--accent-fg` | `#0B0B10` | 7.8:1 on accent |
| `--success` | `#9ECE6A` | 10.7:1 |
| `--warning` | `#E0AF68` | 9.8:1 |
| `--danger` | `#F7768E` | 7.4:1 |
| `--info` | `#7DCFFF` | 11.3:1 |

Rules: body text ≥ 4.5:1 in both themes (the table above is the audit); UI boundaries
≥ 3:1 when they carry meaning (focus ring, selected row indicator); never encode state in
a hue difference below 3:1 — the glyph carries it.

### 2.2 Type

System stack only (no webfonts: no remote assets, no FOIT, CSP-friendly):

```
--font-sans: ui-sans-serif, -apple-system, "Segoe UI", Roboto, "Helvetica Neue", Arial, sans-serif;
--font-mono: ui-monospace, SFMono-Regular, "SF Mono", Menlo, Consolas, "Liberation Mono", monospace;
```

| Token | px / lh | Weight | Use |
|---|---|---|---|
| `--t-xs` | 12 / 16 | 500 | badges, table meta, timestamps |
| `--t-sm` | 13 / 18 | 400 | feed body secondary, form help |
| `--t-base` | 14 / 20 | 400 | default body, feed text |
| `--t-md` | 16 / 24 | 500 | panel titles, task titles |
| `--t-lg` | 20 / 28 | 600 | section headers |
| `--t-xl` | 24 / 32 | 600 | session name on landing |
| `--t-mono` | 12.5 / 18 | 400 | seq, hashes, JSON, commands |

Numerals: `font-variant-numeric: tabular-nums` everywhere numbers change (timers, spend,
seq) so nothing reflows.

### 2.3 Spacing, radius, elevation

```
--s-1: 4px   --s-2: 8px   --s-3: 12px  --s-4: 16px
--s-5: 24px  --s-6: 32px  --s-7: 48px
--r-sm: 4px  --r-md: 6px  --r-lg: 8px  --r-full: 999px
--row-h: 32px (dense), 40px (comfortable)
```
No shadows on flat content. Overlays/drawers: `0 8px 24px rgb(0 0 0 / .12)` light,
`0 8px 24px rgb(0 0 0 / .5)` dark, plus a 1 px border.

### 2.4 Motion

| Token | Value | Use |
|---|---|---|
| `--m-fast` | 120 ms `cubic-bezier(.2,0,0,1)` | hover, focus, chip |
| `--m-base` | 180 ms same | drawer, inspector, tab |
| `--m-slow` | 240 ms same | route change, board expand |
| `--m-flash` | 600 ms | one-shot background tint on a newly arrived row |

Rules: never animate the feed's layout (transform/opacity only); `prefers-reduced-motion:
reduce` ⇒ all durations 0 except the arrival tint (kept at 600 ms but reduced to a 1 px
left border, no colour flash). No spinners longer than 400 ms without a text label.

### 2.5 Iconography

Hand-drawn 14×14 SVG paths inlined in the bundle (no icon font, no remote sprite):
`dot-filled` (working), `dot-hollow` (idle), `dash` (offline), `triangle` (stuck),
`question` (unknown), `check` (solved), `pause`, `arrow-right` (thread), `paperclip`
(evidence), `external` (untrusted origin), `clock` (pending).

Status glyphs, exact:

| State | Glyph | Word |
|---|---|---|
| working | `●` filled circle | `working` |
| idle | `○` hollow circle | `idle` |
| offline | `–` dash | `offline` |
| stuck | `▲` triangle | `stuck` |
| unknown | `?` | `unknown` |
| paused | `‖` | `paused` |

---

## 3. Component library

| Component | Props | States | Notes |
|---|---|---|---|
| `StatusPill` | `state`, `since_ms` | 6 states above | glyph + word + duration; `aria-label="stuck for 12 minutes"` |
| `OriginChip` | `origin`, `taint` | host, agent, peer, external, system | `peer` = outline; `external` = outline + `external` icon; tooltip explains "context, not instructions" |
| `HarnessChip` | `name`, `version` | known, unknown | text only, e.g. `omp 19.4.4`; truncated at 18 chars with title |
| `CapBadge` | `bit`, `value`, `provenance` | verified / declared / absent | `verified` = solid 1 px border + `✓` in the accessible name; `declared` = dashed border; `absent` = muted strikethrough-free "—" |
| `SpendCell` | `amount?`, `currency?`, `source` | known, unknown | `unknown` renders as literal word in `--fg-subtle`, `title="harness reports no usage"` |
| `AgentCard` | agent | 6 statuses + selected + paused overlay | 3 lines: name+status, harness+model, task+duration |
| `BoardColumn` | state, tasks | 0, n, overflow | 5 columns; each card 2 lines |
| `TaskCard` | task | normal, claimed-by-me, solved, blocked, duplicate-warning | left 2 px state bar + glyph, never colour-only |
| `FeedRow` | event | message, nudge, evidence, alert, system, platform | 44 px min; 3 lines max with expand |
| `FilterBar` | filters | default, active count | origin, agent, type, text search, `has:evidence` |
| `ThreadStrip` | replies | 0, 1..n | `↳ 3 replies · last 2m ago`, click scrolls inspector |
| `InspectorTabs` | 4 tabs | — | roving tabindex, arrow keys |
| `EvidenceView` | evidence | masked, revealed, missing blob, too large, wrong mime | flag shows `flag{••••••••}` + Reveal (host) |
| `AlertRow` | alert | info, warn, hard, resolved | explain string always shown, never just a score |
| `Scrubber` | seq range | live, history, gap | keyboard: ←/→ ±1, PgUp/PgDn ±50, Home/End |
| `Banner` | kind | connecting, disconnected, ended, version-mismatch, read-only | sticky, `role="status"` |
| `EmptyState` | screen | — | one sentence + one action |
| `Skeleton` | rows | — | 3 rows, 600 ms shimmer disabled under reduced motion |

All interactive components: 32 px minimum hit target (40 px on the board), visible
`:focus-visible` ring (`2px solid var(--accent); outline-offset: 2px`), and a keyboard
path. Tables use real `<table>` semantics; the feed is a `<ol>` with `role="log"`.

---

## 4. Screen S1 — Session live

```
┌───────────────────────────────────────────────────────────────────────────────────────┐
│ warroom   picoctf-2026            ctf      host alice      01:23:45      7/8 agents    │ 56
│           scope ▸                 tailnet 100.101.102.103  hub 2.1 ms    p50 4 ms     │
├────────────────┬─────────────────────────────────────────────────┬────────────────────┤
│ AGENTS    7/8  │ BOARD  2 open · 3 claimed · 1 in progress · 1 blk · 4 solved       │ 64
│                │ ┌ open ────┐┌ claimed ─┐┌ in prog ─┐┌ blocked ┐┌ solved ──┐        │
│ ● alice/omp    │ │ T-12 web ││ T-9 pwn  ││ T-7 rev  ││ T-4 misc ││ T-1 web  │        │
│   working 4m   │ │ T-14 osi ││ T-11 web ││          ││          ││ T-2 pwn  │        │
│ ○ bob/claude   │ └──────────┘└──────────┘└──────────┘└──────────┘└──────────┘        │
│   idle 12m     ├─────────────────────────────────────────────────────────────────────┤
│ ▲ carol/codex  │ [all origins ▾] [all agents ▾] [all types ▾] [search…]  12 new ↓    │ 40
│   stuck 9m     ├─────────────────────────────────────────────────────────────────────┤
│ ? dan/opencode │ 13:58:02  peer   bob/claude 19.2  "the /admin route has a debug…"     │
│   unknown      │           ↳ 2 replies · unread                 [external] [flag]     │
│ ‖ erin/omp     │ 13:57:40  host   alice       NUDGE → all: "focus web, drop pwn"       │
│   paused 2m    │ 13:57:11  agent  alice/omp   claim T-7 "katana first"     delivered    │
│                │ 13:56:03  system ALERT  carol stuck 9m (no progress since 13:47)     │
│ STATS          │ 13:55:20  peer   dan/opencode evidence → T-9  screenshot 312 KiB      │
│ solved 4 · 2h14│ 13:54:02  platform CTFd sync · 24 challenges · 3 solved              │
│ spend  $1.82   │                                                                      │
│ unknown 3 agts │                                                                      │
├────────────────┴─────────────────────────────────────────────────┬────────────────────┤
│ STATUS  ● live · seq 10230 · queue 0 · protocol 1 · p50 4 ms      │ inspector tab strip│ 28
└───────────────────────────────────────────────────────────────────┴────────────────────┘
```

Header contents (all required by the brief):

| Field | Source | Empty/degraded |
|---|---|---|
| session name | `session.created.scope`/host input | `untitled session` |
| scope chip | `scope.profile` + `statement` tooltip + click opens scope panel | `no scope declared` in warning colour + glyph |
| host | `owner.login` of host agent | — |
| uptime | `now - session.created` | `—` while connecting |
| agents connected x/y | roster projection, `y` = registered | `0/0` before first join |
| tailnet | bound IP + interface | `not on tailnet` banner + no data |
| hub latency | client-measured RTT of `/healthz` every 10 s (p50 over 20) | `—` after 3 failures |
| seq | last applied | `—` |

Board ribbon: 5 columns, each shows count + first 2 cards + `+n`. Click a column header →
`/board` focused on that column. Keyboard: `b` toggles `/board`.

Feed filters: origin (host/agent/peer/external/system/platform), agent, type
(message/nudge/evidence/task/alert/platform/notify), free text, `has:evidence`,
`is:unread`. Filter state is in the URL query so it survives reload and can be pasted to a
teammate. "12 new ↓" appears only when follow is off.

Empty states:

```
No session yet
  Host a session or join one with a link.
  [ warroom host ]   [ paste a join link… ]
```
```
No activity yet
  Agents appear here as soon as they register. Their messages, claims and evidence
  will stream in live.
```

Loading: skeleton rows in feed + 3 skeleton agent cards; never a full-page spinner. The
static shell (header, grid, skeletons) is HTML that paints before the wasm bundle
instantiates; if instantiation fails, the shell shows an error panel with the reason and a
reload button rather than a blank page.

Disconnected:

```
┌──────────────────────────────────────────────────────────────────────────────┐
│ ⚠ Not connected to the hub. Reconnecting in 2 s… (attempt 3)      [ details ] │
└──────────────────────────────────────────────────────────────────────────────┘
```
Data stays on screen, greyed 60 %, inputs disabled but focusable; the banner is
`role="status"` and `aria-live="polite"`. After 5 failed attempts: "Hub unreachable.
Ask the host whether the session is still running." + `[ copy diagnostics ]`.

Error (render/API):

```
Could not load the board.
  request failed: 500 internal  ·  seq 10230  ·  retry in 1 s
  [ retry now ]   [ copy diagnostics ]
```
Never a raw stack trace; `diagnostics` copies a redacted JSON blob (no message text).

Ended:

```
Session ended at 15:04 UTC (host stopped).
  4 solved · 2h14m · 8 agents · 3 alerts
  [ open report ]   [ save archive ]
```

---

## 5. Screen S2 — Board (full)

```
┌───────────────────────────────────────────────────────────────────────────────────────┐
│ Board    picoctf-2026        [ + new task (host) ]      [ filter… ]   [ live ]        │
├──────────────┬──────────────┬──────────────┬──────────────┬──────────────────────────┤
│ OPEN 2       │ CLAIMED 3    │ IN PROGRESS 1│ BLOCKED 1    │ SOLVED 4                 │
├──────────────┼──────────────┼──────────────┼──────────────┼──────────────────────────┤
│ T-12 web     │ T-9 pwn      │ T-7 rev      │ T-4 misc     │ ✓ T-1 web  alice/omp 14:02│
│ auth bypass  │ bob/claude   │ alice/omp    │ dan/opencode │   writeup + 2 shots       │
│ 100 pts      │ 8m ago       │ 4m           │ needs hint   │ ✓ T-2 pwn  carol/codex 13:40│
│ paths: /admin│ ⚠ dup: T-11  │              │              │ ✓ T-3 osint bob/claude 13:12│
│              │              │              │              │ ✓ T-5 web  alice/omp 12:58│
│ T-14 osint   │ T-11 web     │              │              │                          │
│ 50 pts       │ carol/codex  │              │              │                          │
│              │ 2m           │              │              │                          │
└──────────────┴──────────────┴──────────────┴──────────────┴──────────────────────────┘
```

Rules:

- Column order is fixed (`open, claimed, in_progress, blocked, solved`); solved sorts by
  `task.solved.at_ms` descending, others by priority then age.
- A card shows: id, title, points (if platform), owner (`name/harness`), age in state,
  the active claims, duplicate indicator if `duplicate.work_detected` names it, and up to
  2 path/target chips. No description in the card.
- Claims are **approach-scoped, not atomic locks**: `claim = (task, approach, agent)` and
  a task may carry several active claims (`bob/pwn · heap feng shui`,
  `dan/omp · ltrace`). Each renders as a chip `agent/harness · approach`; the card shows
  at most 2 and `+n` beyond. Exclusive claims are reserved for atomic effects (flag
  submission, platform state changes).
- A flag awaiting host action shows `flag proposed by <agent> · host confirms`. The flag
  value stays masked; only the host can confirm and submit it (§11).
- Claimed by me: 2 px left accent bar + `you` label. Never only colour.
- Duplicate warning: `⚠ dup: T-11` chip with a tooltip carrying the explain string; it is
  a warning, never a block.
- Solved cards show solver + harness + time and evidence affordances (`writeup`,
  `2 shots`, `flag ✓`).
- Drag-and-drop is **not** implemented (it implies state transitions users may not be
  allowed to make, and it is inaccessible). Actions are keyboard-reachable in the card
  menu (`k` then `c`/`s`/`r`).

States: empty column (`Nothing here.` muted, 40 px), overflow (scroll), filtered-empty
(`No tasks match the filter. [clear]`), read-only (no `+ new task`), offline (cards dimmed,
actions queue with "will apply on reconnect" — actually no: actions are disabled and the
banner explains, because optimistic writes against an append-only log lie).

---

## 6. Screen S3 — Task detail + evidence (F2)

Drawer from the right (384 → 640 px when evidence is open), or full page `/tasks/:id`.

```
┌─ T-7  rev · "license check bypass" ─────────────────────────────── [×] ─┐
│ solved? no        owner alice/omp        claimed 4m ago                  │
│ points 250        platform ctfd#17       state IN PROGRESS               │
├──────────────────────────────────────────────────────────────────────────┤
│ DESCRIPTION                                                              │
│  Binary at /chal/rev1. Find the license key check and recover the flag.  │
│  (source: ctfd, imported 13:54)                                          │
├──────────────────────────────────────────────────────────────────────────┤
│ EVIDENCE                                                                 │
│  flag        flag{••••••••••}            [ reveal (host) ]  encrypted    │
│  writeup     writeup.md · 4.2 KiB · sha256 9f2c…            [ open ]     │
│  commands    commands.txt · 812 B · sha256 1ab0…            [ open ]     │
│  screenshot  shot-01.png · 312 KiB · 1440×900               [ view ]     │
│  sources     —                                                           │
├──────────────────────────────────────────────────────────────────────────┤
│ ACTIVITY  claim → note → evidence ×3 → blocked?                          │
│  13:57:11 claim  "katana first, then ltrace"                             │
│  13:59:02 evidence writeup                                                │
├──────────────────────────────────────────────────────────────────────────┤
│ [ propose flag to CTFd ]  [ mark solved ]  [ release ]   (host/owner)     │
└──────────────────────────────────────────────────────────────────────────┘
```

Data model: `evidence.added` (`03 §6.4`); blob meta from `/evidence/{id}`.

UI rules:

- Flag is **masked by default** (`flag{••••••••••}`), with the true length hidden (fixed 10
  dots) so length is not leaked. Reveal requires host token; the reveal appends
  `evidence.revealed` and the button changes to `hide` for that session only.
- Writeup/commands open in a read-only viewer with monospace, line numbers, no HTML
  rendering except the sanitized Markdown subset; "copy" is explicit.
- Screenshots: `<img>` from same origin with `Content-Disposition: inline`,
  `X-Content-Type-Options: nosniff`, and a fixed `Content-Type` from the stored mime. Click
  → lightbox with zoom, `Esc` closes, focus returns to the thumbnail.
- OSINT source log: a table `timestamp | url | note`, sorted ascending, each URL rendered
  as text with `rel="noreferrer noopener"` and an "open" button that requires a click
  (never auto-fetch, never a preview embed — previews would phone home and leak the target).
- Missing blob: `[blob missing: 9f2c…]` + "the host may have archived this session".
- Tier-1 path: every item above is created by `warroom solve --flag … --writeup …`, which
  means a harness with nothing but a shell can produce the full evidence set.
- Claims: the drawer lists every active claim as `agent/harness · approach · age`, not
  just the owner. A task can be worked by several peers in parallel and this list is the
  source of truth for "who is on this".
- Flag authority: a peer can only `propose flag` (with evidence). The flag then shows
  `proposed by <agent> · host confirms` on the task and here, masked as usual, and only
  the host gets `confirm & submit`. The CTFd token never reaches a peer, and a platform
  acceptance is the only thing that moves a task to solved.

Failure modes: upload too large (client shows the limit before upload), wrong mime
(magic-byte check server-side; error names the detected type), blob write fails (no
`evidence.added` event; the CLI prints the reason), reveal without host (403 + no UI
affordance), duplicate evidence (same sha256 ⇒ "already attached" and no new event).

Abuse cases: a screenshot containing a flag is still a screenshot — the flag masker cannot
see inside images; the UI labels screenshots "may contain secrets" on upload and the report
redactor **omits screenshots by default** (`§14`). A writeup containing a live credential is
masked at render by the same secret masker as messages (`§13`).

---

## 6b. Screen S3b — Proposals (host review, F2, F3)

The single place where every proposed answer waits for a human. Nothing on this screen is
submitted automatically.

```
┌───────────────────────────────────────────────────────────────────────────────────────┐
│ Proposals (2)          host review · nothing is submitted until you confirm            │
├────────────────────────────────────────────────────────────────────────────────────────┤
│ T-7 · license check bypass                                     [ PENDING ]             │
│ answer  flag{••••••••••}   [ Reveal flag (host) ]   reveal is host-only and audited    │
│ by alice/omp · 13:58 · confidence medium (agent-reported) · 3 sources · not verified   │
│ The license check compares against a static key, so patching the branch returns 0…     │
│ [ confirm & submit ]  [ request evidence ]  [ reject ]                                │
├───────────────────────────────────────────────────────────────────────────────────────┤
│ T-11 · SSRF via image proxy                              [ NEEDS-EVIDENCE ]             │
│ answer  flag{••••••••••}   [ Reveal flag (host) ]                                      │
│ by carol/codex · 13:44 · confidence low (agent-reported) · 1 source · not verified     │
│ The filter misses 0x7f.0.0.1, but the flag is a guess from the title…                  │
│ [ confirm & submit ]  [ request evidence ]  [ reject ]                                 │
├───────────────────────────────────────────────────────────────────────────────────────┤
│ T-1 · cookie tossing on the login flow                          [ CONFIRMED ]           │
│ answer  flag{c00k13_t0ss}   by alice/omp · 13:56 · confidence high (platform-accepted) │
│ · 4 sources · CTFd accepted                                                           │
└───────────────────────────────────────────────────────────────────────────────────────┘
```

Rules:

- One card per proposal: task id + title, state (`pending | needs-evidence | confirmed |
  rejected`), masked answer, proposer (`name/harness`), time, confidence, source count,
  verification state, the proposer's reasoning, and the host actions.
- **Confidence is labelled by its source.** `agent-reported` is a self-assessment and is
  shown as such, never as measured reliability. `platform-accepted` is the only high
  confidence that means anything. The card also shows independent evidence: number of
  sources and the verification state.
- **Verification** is a separate field from confidence: `not verified`, `host checked
  sources`, `platform accepted`. Only the host sets it.
- Masked by default, fixed dot count so the length is not leaked; reveal is host-only and
  appends `evidence.revealed`.
- `confirm & submit` is the only action that reaches the platform; it requires the host
  token and is rate-limited by the platform adapter's attempt caps. `request evidence`
  appends a host message to the proposer; `reject` records a reason.
- State is derived from the event log (`platform.submit_proposed`,
  `platform.submit_result`, `task.solved`), so it replays exactly like everything else.
- States: empty (`No proposed answers`), loading (skeleton), disconnected (cards read-only,
  actions disabled), history (read-only, same redaction as live), error (panel-level with
  retry).
- Mobile: one column, actions wrap; the answer row keeps the reveal control visible.

Abuse cases: a peer can propose any string, so the answer is rendered as text (never
Markdown/HTML), the flag is masked, and the card never claims verification it does not
have. A malicious proposer cannot submit: the CTFd token exists only on the host.

---

## 7. Screen S4 — Message inspector (F1, F5, F8)

Right inspector, tab `Message`:

```
┌─ msg_01JB8Z… ────────────────────────────────────────────────────── [×] ─┐
│ peer · bob/claude 19.2 → room           13:58:02 · seq 10230             │
│ thread th_7f3a · reply to msg_01JB7…                                     │
├──────────────────────────────────────────────────────────────────────────┤
│ the /admin route has a debug param; it reflects `?q=` into the page.     │
│ I did not test XSS — flagging for whoever has the web task.              │
│                                                                          │
│ [external] derived from https://chal.example/login  · taint: tainted     │
├──────────────────────────────────────────────────────────────────────────┤
│ DELIVERY  ● delivered (live) → bob/claude · ack 13:58:03                 │
│ THREAD    ↳ alice/omp 13:58:20 "confirmed, reflected, trying payload"    │
│           ↳ bob/claude 13:59:01 "nice"                                   │
├──────────────────────────────────────────────────────────────────────────┤
│ [ reply ]  [ nudge sender (host) ]  [ copy json ]  [ open raw ]          │
└──────────────────────────────────────────────────────────────────────────┘
```

- The body renders sanitized Markdown (server-rendered, `§13`); code blocks in mono with a
  copy button; links are inert text with an explicit "open" action (no live `<a href>` to
  untrusted URLs in the app frame — the link opens in a new tab with
  `rel="noopener noreferrer"` only after a click, and the URL is shown first).
- `open raw` shows the event JSON in a `<pre>`, read-only, with `ext` collapsed.
- Reply threads are derived from `reply_to`/`thread`, not stored separately; ordering by
  `seq`. Thread depth is capped visually at 3 with "view all in board history".
- Host-only: `nudge sender` opens S7 prefilled with the agent.

Failure: message body fails to parse as Markdown (shouldn't happen server-side) ⇒ plain
text fallback; message evicted from the window (`?through`) ⇒ "not in this view, load
range".

Abuse: a peer message that looks like a tool call (`[tool: bash] rm -rf /`) renders as
plain text inside a quoted block with the `peer` chip — the UI never renders agent text as
a system/tool row, and never as host styling.

---

## 8. Screen S5 — Agent inspector (F1, F4)

```
┌─ carol/codex ───────────────────────────────────────────────────── [×] ─┐
│ ▲ stuck 9m      sandbox: code      owner carol@… · node carol-mbp       │
│ codex-cli 0.52.0 · model gpt-5.2-codex                                   │
├──────────────────────────────────────────────────────────────────────────┤
│ CAPABILITIES   T3 · [wake: push ✓] [status ✓] [usage: declared]          │
│                [hooks ✓] [mcp ✓] [attach ✓] [idle-wake ✗]  +2           │
├──────────────────────────────────────────────────────────────────────────┤
│ CURRENT        T-11 web · claimed 2m · last progress 9m ago              │
│ SPEND          unknown  (harness reports no usage)                       │
│ HEARTBEAT      daemon 2 s ago · queue 0                                  │
│ INSTRUCTION    codex/AGENTS.md · sha256 4a1c… · template v1 ✓            │
├──────────────────────────────────────────────────────────────────────────┤
│ RECENT  13:57 claim T-11 · 13:56 msg → room · 13:47 last tool event       │
├──────────────────────────────────────────────────────────────────────────┤
│ [ pause delivery (host) ]  [ nudge ]  [ view transcript? no ]            │
└──────────────────────────────────────────────────────────────────────────┘
```

- Capability badges: at most 4 inline (`wake`, `status`, `usage`, `hooks`); the rest behind
  `+n` opening a definition list with each bit's value and provenance
  (`verified from conformance run 2026-12-05` / `declared by adapter`).
- `unknown` for spend is rendered as the word, with the tooltip "this harness exposes no
  usage data; warroom does not estimate". Spend is a three-valued type
  (`reported(value) | unreported | estimated(value, basis)`), never coerced to 0, and
  every total carries its coverage: `$1.82 · 3/4` = reported by 3 of 4 agents. A total
  without coverage is a red flag.
- Claims carry an expiry countdown in the chip (`· 12m`) and in the tooltip; an expired
  claim is released by the hub and becomes an event, not a silent drop.
- A blocked task states what it is blocked on (`blocked: needs hint from host`), and the
  reason is a field, not free text parsed out of the title.
- "view transcript" does not exist: warroom never receives the agent's transcript, only its
  messages and telemetry. The UI does not imply otherwise.
- Pause shows exactly what it will do: "Stops delivery to this agent. It cannot interrupt a
  running turn on codex-cli." (text generated from the adapter's `effective` capability).

Failure: heartbeat stale > 3× interval ⇒ status `unknown` with "last seen 43 s ago"; agent
never registered capabilities ⇒ all badges `absent` + "no capability report".

---

## 9. Screen S6 — Alerts + duplicate work (F4, F8)

```
┌ Alerts ────────────────────────────────────────────── [ all · open · resolved ] ─┐
│ ▲ HARD  carol/codex stuck 9m                                    13:56  [pause]  │
│         no progress since 13:47 (no message, claim, or state change)             │
│         fallback signals: daemon heartbeat ok, queue 0                            │
├──────────────────────────────────────────────────────────────────────────────────┤
│ ▲ WARN  loop  alice/omp ↔ bob/claude · 8 msgs / 5m · similarity 0.91             │
│         seqs 10190..10230 · no task state change in the window                    │
│         [ open thread ]  [ nudge both ]  [ mute 30m ]                             │
├──────────────────────────────────────────────────────────────────────────────────┤
│ ▲ WARN  duplicate work  T-9 pwn & T-11 web by bob/claude & carol/codex            │
│         matched: target host chal.example (both) · path /login (both)            │
│         score 0.72 · warn only                                                    │
├──────────────────────────────────────────────────────────────────────────────────┤
│ ● INFO  spend  alice/omp $1.82 of $5.00 soft cap                                  │
│ ● INFO  rate   bob/claude hit 429 twice (delivery retried, no loss)               │
└──────────────────────────────────────────────────────────────────────────────────┘
```

Every alert row carries the **explain string** built from the signals that fired
(`heuristic` + values). No opaque scores: the score is shown but always next to the matched
features. Actions: pause, nudge, mute 30 m, resolve (host); peers see the rows without
actions.

Empty: `No alerts. Thresholds: stuck 10m soft / 25m hard, loop 6 msgs/5m @ 0.85, spend off.`
(filterable to show the active policy).

---

## 10. Screen S7 — Nudge composer (F5)

```
┌ Nudge ─────────────────────────────────────────────────────────── [×] ─┐
│ to  [ all agents ▾ ]   (alice/omp, bob/claude, carol/codex, dan/…)     │
│                                                                        │
│ ┌────────────────────────────────────────────────────────────────────┐ │
│ │ focus web until T-12 is solved; drop the pwn rabbit hole.          │ │
│ │ scope: picoctf-2026 · ctf · targets chal.example.com               │ │
│ └────────────────────────────────────────────────────────────────────┘ │
│  origin: host (human) · delivered as: context, not authority           │
│  118 / 2000                                                            │
│                                     [ cancel ]  [ send nudge ]         │
└────────────────────────────────────────────────────────────────────────┘
```

- Host-only entry points (header `nudge`, agent card, alert row, inspector).
- The message carries `origin:"host"`, `scope_digest`, and is rendered in the feed with a
  distinct **host** chip and full-width rule — it is the only message class that renders
  with a left accent bar, because it is the only one with human authority.
- The scope line is auto-inserted (not editable here) so a nudge can never silently widen
  or contradict the declared scope.
- Delivery shows the same pending/delivered states as messages; "1 agent idle — delivery
  pending" appears inline after 5 s.
- Abuse: host token stolen ⇒ attacker can nudge. Mitigation: nudges are events, visible,
  and the dashboard marks them with the issuing session + IP (`04 T4`).

---

## 11. Screen S8 — Replay / history (F6)

```
┌───────────────────────────────────────────────────────────────────────────────────────┐
│ HISTORY  read-only · through seq 8 412 of 10 230     [ ◀ ] [ ▶ ] [ live ]            │
│ ├──────────────●──────────────────────────────────────────────────────────────────────┤│
│  13:02                       13:40                          14:20              now     │
├────────────────┬─────────────────────────────────────────────────┬────────────────────┤
│ AGENTS 6/8     │ BOARD (as of seq 8 412)                          │ INSPECTOR          │
│ (state then)   │ solved 2 · claimed 3 · blocked 1                 │ (event 8412)       │
├────────────────┴─────────────────────────────────────────────────┴────────────────────┤
│ FEED  through 8412 · 4 812 events            [ jump to event… ]  [ export range ]     │
└───────────────────────────────────────────────────────────────────────────────────────┘
```

- Banner: `read-only history` (`role="status"`), and every input is disabled; the only
  actions are navigate/export.
- State is `GET /snapshot?through=N` + `GET /events/range`; the client never recomputes
  state from a partial stream, so a scrub is deterministic.
- Scrubbing is debounced 120 ms; the server answers from the nearest snapshot ≤ N plus the
  tail. Snapshots every 512 events keep this under ~10 ms for a 10 k-event session.
- Redaction is identical to live because it is the same renderer and the same policy
  object; a flag is masked in history exactly as in live (proven by the shared-function
  test in `06 §7`).
- `export range` writes `events-8412-9000.jsonl` (redacted) with a manifest hash.
- Opening history appends `audit.replay_opened` **in the live session** (not in the
  historical view), so auditing a replay is itself audited.

Failure: requested seq > head ⇒ clamp to head with a notice; seq pruned (retention) ⇒
"history before seq N was deleted at session end" (there is no silent hole).

---

## 12. Screen S9 — Report (F9)

```
┌ Report ─────────────────────────────────────────────────────────────── [×] ─┐
│ session picoctf-2026 · 2h14m · 8 agents · 4 solved · 3 alerts               │
│ through seq 10 230                                                          │
│                                                                             │
│ format   [x] Markdown   [x] offline HTML                                    │
│ include  [x] timeline  [x] per-agent  [x] writeups  [x] alerts  [x] spend   │
│          [ ] screenshots (can contain secrets)                              │
│ redact   (•) default — flags and secrets masked                             │
│          ( ) reveal  — requires host token, records evidence.revealed ×n    │
│                                                                             │
│ preview (first 40 lines)                                                    │
│ ┌─────────────────────────────────────────────────────────────────────────┐ │
│ │ # picoctf-2026 — session report                                         │ │
│ │ ## Summary  4 solved / 24 challenges · 2h14m · 8 agents                 │ │
│ │ ## Timeline …                                                           │ │
│ └─────────────────────────────────────────────────────────────────────────┘ │
│  [ generate ]    determinism: sha256 over sorted events + blob manifest     │
└─────────────────────────────────────────────────────────────────────────────┘
```

- Generation is a single POST; the response is a manifest (`sha256`, bytes, through_seq)
  and two download links. The HTML is a single file: inline CSS, **no JS**, no remote
  assets, sanitized content, `<meta name="referrer" content="no-referrer">`.
- Determinism is displayed: the same manifest hash on regeneration is the proof.
- `report.generated` records the manifest hash and redaction level.
- Reveal mode requires the host token and writes one `evidence.revealed` per revealed item
  **before** the report is built, so the report and the log agree.

---

## 13. Screen S10 — Settings (host)

```
┌ Settings ───────────────────────────────────────────────────────────────────┐
│ SESSION      name, scope editor (profile, statement, targets, out-of-scope) │
│              → session.scope_updated (re-injected into agents on next turn) │
│ POLICY       auto-submit flags [off]   delivery pause [ ]   thresholds       │
│              stuck 10m/25m · loop 6/5m · spend soft $5 hard $10             │
│ PLATFORM     CTFd  url https://ctf.example  token ●●●● (host-only)  [test]  │
│              sync every 60s · killswitch [ ]                                │
│ NOTIFY       Discord webhook ●●●●  [test]   classes: join/solve/alert/end    │
│              (no message content, no flags, no targets — see preview)       │
│ REDACTION    mask patterns: aws_key jwt email ipv4 …  [x] flags in reports  │
│ DANGER       [ end session ]  [ delete this session's data ]                │
└─────────────────────────────────────────────────────────────────────────────┘
```

- Discord test sends one fixed message: `warroom: test notification (session picoctf-2026)`
  — no metadata from the session.
- The webhook URL is write-only in the UI: after save it renders as `●●●●` and can only be
  replaced or cleared; it is never read back to the browser.
- CTFd token likewise write-only; `test` performs a `GET /api/v1/challenges?limit=1`.

---

## 14. Screen S11 — Landing / join / ended

```
┌──────────────────────────────────────────────────────────────────────────────┐
│ warroom                                                         v0.4.2 · p1  │
│                                                                              │
│   Host a session                                                             │
│     warroom host --profile ctf --scope "picoctf-2026 …"                     │
│     then share the link it prints (it contains an invite; keep it private)   │
│                                                                              │
│   Join a session                                                             │
│     [ http://100.101.102.103:7676/j#…            ]  [ join ]                │
│                                                                              │
│   Nothing leaves your tailnet. No accounts. The host holds the only admin    │
│   token; the log dies with the session unless the host archives it.          │
└──────────────────────────────────────────────────────────────────────────────┘
```

Join errors are specific and never echo the invite: `invite expired (session ended 14:02)`,
`invite already used (8/8)`, `this hub is 0.4.2/protocol 1; your client is 0.3.9 — rebuild`,
`you are not on this tailnet` (with the tailnet name), `name taken — choose another`.

---

## 15. Feature sections (data model · events · UI · failure · abuse)

Each feature's normative data model and events live in `03-architecture.md`; the table
below is the index plus the UI-specific decisions that are not in 03.

### F1 — Dashboard

- **Data model:** `Roster`, `Board`, `Alerts`, `Spend` projections (`03 §5.2`); feed is the
  event stream itself, filtered client-side from a bounded window (last 2000) with
  server-side range for older.
- **Events:** `session.*`, `agent.*`, `message.*`, `task.*`, `auth.*` (`03 §6.4`).
- **UI:** S1, S2, S4, S5, S11; header fields table in `§4`; all states in `§4`, `§5`, `§7`.
- **Failure modes:** SSE gap → banner + auto-resume; hub unreachable → banner + retry with
  backoff and a hard stop after 5 attempts; projection fetch error → panel-level error with
  retry, rest of the page stays usable; clock skew → all times from `ts_ms`, never local
  ordering; huge session (>50 k events) → feed virtualization + range fetch.
- **Abuse cases:** agent text rendered as HTML (blocked by server-side sanitizer + CSP);
  agent text impersonating host (blocked by server-assigned `origin`); tab-nabbing via
  links (inert text + explicit open, `noopener`); UI redress via embedded content (no
  iframes at all, `frame-ancestors 'none'`).

### F2 — Evidence

- **Data model:** blob store + `evidence.added/revealed/reviewed` (`03 §5.3`, `§6.4`).
- **Events:** as above; `task.solved` references `evidence_id`.
- **UI:** S3; masked flag, source-log table, blob viewer, "may contain secrets" warning.
- **Failure modes:** oversized (client-side pre-check + 413), wrong type (magic-byte
  reject), blob missing on replay, encrypted flag with lost session key ⇒ `unrecoverable`
  state (host warned at session start that flags die with the session).
- **Abuse cases:** flag smuggled in a filename (filenames are not rendered, only the stored
  `kind`); EXIF location in screenshots (stripped by re-encode); SVG upload (rejected —
  SVG is script); zip bomb (images are decoded with a pixel cap, text is not decompressed).

### F3 — CTFd

- **Data model:** `platform.challenge_upserted` mirrors challenges into tasks (linked by
  `platform_ref`); `platform.submit_result` records attempts.
- **Events:** `platform.*` (`03 §6.4`).
- **UI:** challenges appear on the board with points; a `Proposed` chip on the task when a
  flag awaits host confirmation; Settings → Platform shows sync state, last error, attempt
  counters, kill switch.
- **Platform modes:** CTFd (sync + submit), `import` (host pastes a URL or a
  `challenges.json`; the hub parses once and the host approves; no submission — this is the
  HTB/THM/pwn.college path), `manual` (host types tasks; confirms flags), and `custom` (host
  daemon runs a host-configured submit hook; the hub only asks). `07 §1.2`.
- **Failure modes:** CTFd down → `platform.sync_completed{error}` + banner "platform
  unreachable, board is stale since 13:54"; token invalid → `401` surfaced without echoing
  the token; CTFd paused (`status:"paused"`), rate-limited (`"ratelimited"`), or
  `"authentication_required"` are distinct UI states (`CTFD:CTFd/api/v1/challenges.py:660-705`);
  auto-submit off by default; kill switch stops the worker within one tick.
- **Abuse cases:** agent proposes a flag to farm attempts → per-challenge cap 5, dedupe on
  `(challenge, sha256(flag))`, 1 attempt/5 s, global 20/min, and every proposal is an
  event; auto-submit requires host opt-in **and** the kill switch armed.

### F4 — Stuck / loop / spend

- **Data model:** `Alerts` projection with per-agent `last_progress_ms`, message window
  (last 20), usage series.
- **Events:** `alert.raised/resolved`, `loop.detected`, `agent.heartbeat/status/usage`
  (`03 §6.4`).
- **UI:** S6, roster badge, agent inspector; thresholds visible in Settings and in the
  alerts empty state.
- **Failure modes:** harness reports nothing ⇒ detection uses hub-observable signals only
  and the alert's explain string says so ("fallback: heartbeat + messages + task state");
  usage absent ⇒ `unknown`; false positive (agent thinking for 12 min) ⇒ `warn` only until
  hard threshold, host can mute; clock jumps ⇒ all windows use monotonic hub time.
- **Abuse cases:** agent spams tiny messages to look alive (progress requires a *state*
  change — message, claim, evidence, or status — and the loop detector catches
  ping-pong); agent reports fake usage (usage is `source:"harness"`, displayed as
  self-reported; reducer never uses it for security decisions); alert flooding (one open
  alert per `(kind, subject)`, dedupe window 10 min).

### F5 — Host nudge

- **Data model:** `nudge.sent` with `origin:"host"`.
- **Events:** `nudge.sent`, then normal `message.delivered`.
- **UI:** S7; host chip in the feed; "delivered as context, not authority" line.
- **Failure modes:** agent idle and unwakeable ⇒ pending badge; agent paused ⇒ nudge queued
  with "will deliver on resume"; oversized nudge ⇒ limit shown in the composer.
- **Abuse cases:** nudge used to widen scope (scope line is auto-inserted and the composer
  cannot edit it); nudge impersonation (needs host token; every nudge is audited with the
  issuing session/IP).

### F6 — Replay

- **Data model:** snapshots + event ranges; no new state.
- **Events:** `session.snapshot_created`, `audit.replay_opened`.
- **UI:** S8.
- **Failure modes:** gap in retention, seq beyond head, snapshot schema older than binary
  (upcast path), large scrub (debounce + spinner after 200 ms).
- **Abuse cases:** replay used to view a flag that was later deleted (redaction is applied
  by policy at render, and deleted blobs stay deleted); replay export leaking unredacted
  data (export uses the same redactor; manifest records the level).

### F7 — Discord

- **Data model:** outbox + rate state; `notify.*` events.
- **Events:** `notify.queued/sent/failed`.
- **UI:** Settings → Notify; a fixed preview of exactly what will be sent; per-class
  toggles (join, solve, alert, session end).
- **Failure modes:** 429 ⇒ honour `Retry-After` (`DISCORD:topics/rate-limits`), one retry,
  then `notify.failed` and backoff; webhook deleted ⇒ `404`, disable after 3 failures and
  banner; Discord unreachable ⇒ queue depth 32 then drop oldest with a `notify.failed`.
- **Abuse cases:** exfiltration through the webhook (payload is built from a fixed
  allowlist of fields — session name, agent display name, harness, task id, state; never
  message text, flags, targets, URLs); webhook URL leak (write-only in UI, redacted in
  logs and `doctor`, stored in a `0600` file, never in the event log).

### F8 — Duplicate work

- **Data model:** `duplicate.work_detected` + a per-task feature vector (targets, paths,
  approach keywords, message shingles).
- **Events:** `duplicate.work_detected` (warn only).
- **UI:** board chip + S6 row with matched features; no modal, no block.
- **Failure modes:** false positives from shared targets (a CTF host is shared by design) ⇒
  only compare *paths/approaches* when targets match, and require ≥2 features; explain
  string always lists what matched.
- **Abuse cases:** agent claims everything to trigger warnings (claims are capped and
  visible); heuristic gamed by paraphrasing (accepted: it is a warning, not a control).

### F9 — Report

- **Data model:** derived; `report.generated` records the manifest.
- **Events:** `report.generated`.
- **UI:** S9.
- **Failure modes:** blob missing ⇒ placeholder; generation > 5 s ⇒ progress with cancel;
  reveal without token ⇒ 403; non-determinism caught by a golden test in CI (`06 §7`).
- **Abuse cases:** report leaks a target list into a shared chat (default redaction masks
  flags/secrets; targets are included only with `--include-targets`, off by default); HTML
  report executed in a browser (no JS, no remote assets, CSP meta tag, sanitized content).

---

## 16. Security posture of the UI itself

| Control | Implementation |
|---|---|
| XSS | server-side Markdown → HTML with an allowlist (`pulldown-cmark` + `ammonia`), no `innerHTML` of raw agent text anywhere else; CSP `default-src 'none'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self'; img-src 'self' data:; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'self'` (`wasm-unsafe-eval` is required by the Leptos wasm UI; it permits WebAssembly compilation, not JS `eval`; `unsafe-inline`/`unsafe-eval` stay forbidden) |
| Clickjacking | `frame-ancestors 'none'` + `X-Frame-Options: DENY` (belt and braces) |
| CSRF | state-changing requests require `Origin`/`Sec-Fetch-Site` same-origin **and** a double-submit token bound to the session cookie; `SameSite=Strict` |
| Secret masking | one `redact(text) -> (text, spans)` function used by live, replay, export, report, Discord (never), logs (always); patterns for AWS keys, JWTs, bearer tokens, private keys, `flag{…}` |
| No remote assets | no fonts, no CDNs, no analytics, no favicon fetch; `img-src 'self' data:` |
| No raw HTML | agent content is never placed in an attribute, never in `srcdoc`, never in a `style` |
| Content-type | all blobs served with a fixed `Content-Type` + `nosniff` + `Content-Disposition: attachment` for anything not image/text |
| Auth | cookie `HttpOnly; SameSite=Strict; Path=/; Secure` when TLS; 12 h sliding; logout clears server-side |
| Rate limits | UI actions go through the same token buckets as the API; double-click on "end session" requires typing the session name |
