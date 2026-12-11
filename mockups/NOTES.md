# Mockup notes — `dashboard.html`

Phase 1 static mockup of the warroom dashboard, built from `docs/design/05-dashboard-spec.md`.
One file, no build step, no backend, no network, no persistence.

**View it live:** `http://127.0.0.1:8788/dashboard.html` (a throwaway
`python3 -m http.server 8788 --directory mockups` is running locally; refresh after edits).
Screenshots: `http://127.0.0.1:8788/screenshots/`.

```
open mockups/dashboard.html          # macOS
xdg-open mockups/dashboard.html      # Linux
```

It starts in **dark** (per your note); the header switch still offers system / light / dark.
`?dev=0` hides the developer panel for clean screenshots; `?theme=light`,
`?view=board|alerts|history|report|settings|landing`, `?data=empty|loading|disconnected|error|history`,
`?sel=agent:ag_5c08`, `?tab=evidence` are the deep links used by the capture script.

---

## 1. What is in the synthetic data

| Thing | Count / value |
|---|---|
| Session | `picoctf-2026`, profile `ctf`, host `alice`, 2h 14m, seq 10 230 |
| Agents | 4 on 4 harnesses: `omp 19.4.4`, `claude-code 2.1.322`, `codex 0.174.0`, `opencode 2.3.2` |
| Agent states | working (alice), idle + delivery pending (bob), stuck (carol), offline (dan) |
| Spend | $3.07 known across 3 agents; **1 agent reports `unknown`** (carol) |
| Tasks | 14 across all five columns (2 open, 3 claimed, 1 in progress, 1 blocked, 7 solved) |
| Profiles | web, pwn, rev, crypto, forensics, misc, osint |
| Feed events | 96, all nine kinds, all six provenance origins |
| Threads | 27 rows with reply threads (1–2 replies each) |
| Alerts | 5: stuck (hard), loop, spend, duplicate-work, CTFd sync failure |
| Evidence | masked flag, writeup, commands, screenshot placeholder, OSINT source log (T-3) |
| Hostile samples | `<script>…</script>`, `<img onerror=…>`, `javascript:` link — rendered as text |
| Replay | "as of seq 9 600": 2 solved, 4/4 connected, carol stuck 4m, 0 alerts yet |

Status as of a replay point is derived from the same events the feed shows, so scrubbing
cannot display a state that contradicts the log above it.

## 2. Verification evidence

| Check | Result |
|---|---|
| `wc -c -l` | 2 052 lines · 133 028 bytes, single file |
| `grep -c innerHTML` | **0** |
| `grep -cE 'localStorage\|sessionStorage'` | **0** |
| `grep -cE '(src\|href)="(https?:)?//'` | **0** |
| `grep -cE '\bfetch\(\|XMLHttpRequest\|new WebSocket\|new EventSource'` | 1 — **inside a string literal** (the hostile sample), never executed; the network capture below is the proof |
| `grep -cE '<[^>]+ on[a-z]+='` | 2 — both are **string literals** (the hostile sample and the note explaining it); DOM check below is the proof |
| `grep -c 'url('` | 1 — inside a comment |
| DOM: elements with `on*` attributes | **0** (`document.querySelectorAll('*')` filtered) |
| DOM: `img, iframe, object, embed, link[rel=stylesheet]` | **0** |
| Network: `page.on('request')` non-`file:` requests | **0** |
| Console / page errors | **0** (the CSP `frame-ancestors` meta warning was removed by dropping that directive from the meta policy) |
| Component coverage | **52/52** `data-c` components found across 14 view/state combinations, **0 missing** |
| Interaction suite | **28/28** pass (reveal/hide, modal focus + Esc + focus return, `j`/`k`, tab arrows, all five dev states, skip link, all six status words, form-control contrast) |
| Contrast — token pairs | **0 failures** (light + dark, 8 foregrounds × 3 backgrounds + accent pair) |
| Contrast — computed DOM audit | **0 failures** (every text node, effective background, large/small rule, 5 views × 2 themes) |
| Non-text contrast | form-control borders ≥ 3:1 in both themes (WCAG 1.4.11) |
| Screenshots | 20 required (5 views × 2 themes × 2 widths) + 8 extra, in `mockups/screenshots/` |

Reproduce:

```bash
grep -c innerHTML mockups/dashboard.html
python3 mockups/verify.py            # contrast + component coverage + interaction + network
```

(`verify.py` is the consolidated form of the throwaway scripts used during the build; it
prints the same table above.)

## 3. Keyboard walk-through (tab order, desktop)

| # | Focus | Notes |
|---|---|---|
| 1 | Skip to activity | appears on focus, jumps to the feed |
| 2 | Scope chip | opens the scope text |
| 3 | Theme select | system / light / dark |
| 4 | Agents | toggles the roster (drawer below 1024 px) |
| 5 | Nudge | host-only composer |
| 6–11 | Live · Board · Alerts (5) · History · Report · Settings | `aria-current="page"` on the active one |
| 12–15 | Agent cards | Enter opens the agent inspector |
| 16–20 | Board ribbon columns | Enter jumps to the full board |
| 21–24 | Origin · Agent · Type · Search | filters |
| 25 | Feed row (roving) | only the selected row is tabbable; `j`/`k` or ↑/↓ move, Enter opens |
| 26 | Inspector tab (roving) | ←/→ switch Message/Task/Agent/Evidence and select |
| … | Panel actions | Reply, Nudge, Copy JSON, Open raw, Reveal, Pause |

`Esc` closes the composer, then the drawer; `?` opens the shortcut sheet. Focus rings are
`2px solid var(--accent)` with a 2 px offset everywhere, and `:focus-visible` only.

## 4. Decisions the spec did not cover — questions for you

Each is implemented one way in the mockup; tell me if you want the other.

**Q1. Feed order.** The spec's wireframe reads newest-first, but its principle says "append,
never prepend". The mockup is **newest-first** with the selected row highlighted.
*Recommendation: newest-first + a "follow" toggle that pins to the top.*

**Q2. Delivery chips in the feed.** Every agent message used to carry a green `delivered`
chip; it made the feed look like a status board. The mockup shows chips only for `pending`
and `failed`, and shows `delivered` in the inspector.
*Recommendation: keep it this way.*

**Q3. Status column placement.** The roster reads `● working 4m   alice/omp` (status first,
aligned column) rather than name-first.
*Recommendation: status first — it is the thing you scan.*

**Q4. Capability badges on the roster card.** The card shows tier + wake + usage and `+3`;
the full set of eight lives in the agent inspector.
*Recommendation: keep the overflow behind the inspector.*

**Q5. Board shape.** A compact ribbon (counts + one card per column) on the live view, and a
full five-column `/board` route. The ribbon is what you see while reading the feed.
*Recommendation: keep both; the ribbon is the glance, the board is the work.*

**Q6. Mobile filters.** Below 600 px the agent and type filters are hidden, leaving origin +
search; a filter sheet would be needed for parity.
*Recommendation: build the sheet in Phase 3 rather than in the mockup.*

**Q7. Dark by default.** The mockup now boots in dark regardless of the OS setting, with
light still one click away. Do you want light maintained as a first-class theme, or is
"dark + system" enough?
*Recommendation: keep both; dark is the default.*

**Q8. `unknown` and `paused`.** Four agents cover working/idle/stuck/offline; `unknown` and
`paused` appear in each agent's status timeline (bob: unknown; dan: paused → unknown →
offline) instead of occupying roster rows.
*Recommendation: fine for v1; add a fifth demo agent only if you want all six visible at once.*

**Q9. Token change for AA.** `--fg-subtle` was darkened from `#71717A` to `#6B6B74` because
subtle text sits on `--surface-2` (selected rows, chips) where 4.35:1 failed AA. On white it
is still 5.29:1, matching the spec's 5.3:1 claim.
*Recommendation: accept the 6/255 change in the spec's token table.*

**Q10. Input borders.** `--border-strong` (`#D4D4D8`, 1.6:1) is the input border. WCAG 1.4.11
asks for 3:1 on UI component boundaries. **Adopted:** a new token `--control-border`
(`#8A8A93` light / `#6B6B74` dark, ≥3.4:1) is used by every form control; `--border-strong`
stays for chips and buttons, which carry text labels.

**Q11. Thread glyph.** The spec's `↳ 2 replies` reads like "4 replies" at 10.5 px in the
system font, so the mockup uses plain `2 replies` with a `title`.
*Recommendation: drop the glyph from the design spec.*

**Q12. Report preview.** 40 fixed lines in a scrollable `<pre>`, regenerated from the same
synthetic data as the session.
*Recommendation: keep the fixed 40-line preview; the full document is a download.*

## 4b. Dark palette v2 (review feedback)

The first dark palette (`#FAFAFA` text on `#09090B`) read as grey-on-black: primary text was
technically 18:1, but the *secondary* text — timestamps, harness names, meta — is what fills
most of the screen, and at `#A1A1AA`/`#8A8A93` it sat too close to the ground. The revised
palette takes the unixporn convention: a slightly blue-black ground, a periwinkle-tinted
foreground, and a wider ladder between primary/secondary/tertiary:

| Role | Before | After | Ratio on bg |
|---|---|---|---|
| ground | `#09090B` | `#0B0B10` | — |
| primary | `#FAFAFA` | `#E6E6F0` | 15.8:1 |
| secondary | `#A1A1AA` | `#B4B4C2` | 9.5:1 |
| tertiary | `#8A8A93` | `#9494A6` | 6.6:1 |
| accent | `#93C5FD` | `#7AA2F7` | 7.8:1 |
| success / warning / danger / info | `#4ADE80` / `#FBBF24` / `#F87171` / `#67E8F9` | `#9ECE6A` / `#E0AF68` / `#F7768E` / `#7DCFFF` | 10.7 / 9.8 / 7.4 / 11.3 |

The design doc's dark token table now carries these values.

## 5. Deviations from the spec that are deliberate

| Spec | Mockup | Why |
|---|---|---|
| Theme persisted in `localStorage` | not persisted (in-memory only) | this task forbids storage; the real build can persist |
| Static frontend (spec §2.6) | plain DOM, no framework | Phase 1 is a mockup; the wasm build is Phase 3 (Q1 answer) |
| `↳` thread glyph | `N replies` | legibility at 10.5 px (Q11) |
| `--fg-subtle` `#71717A` | `#6B6B74` | AA on `--surface-2` (Q9) |
| Disconnected state dims the UI | no dimming | dimming drops text below AA; the banner and status bar carry the state |
| "Alerts (2)" static | computed from the visible seq | consistency in replay |

## 6. Files

```
mockups/dashboard.html                  the mockup (single file)
mockups/verify.py                       contrast + coverage + interaction + network checks
mockups/screenshots/                    20 required captures + 8 extra
  main-{light,dark}-{desktop,phone}.png
  stuck-*, solved-*, replay-*, disconnected-*
  extra-{board,alerts,report,settings,landing,empty,loading,error,devtools}-light-desktop.png
```

## 7. Answers from the design review

_recorded after the review; see the table below_

| # | Question | Answer |
|---|---|---|
| Q1 | Feed order | **Newest first**, with a follow-on-top toggle. Current behaviour. |
| Q7 | Dark default / light theme | **Dark by default, light kept as a first-class theme.** Current behaviour. |
| Q9 | `--fg-subtle` token change | **Accepted** — `#6B6B74` in the spec's token table (5.29:1 on white, 4.76:1 on surface-2). |
| Q10 | Input border contrast | **Bumped** — new `--control-border` token at ≥3.4:1 for all form controls; `--border-strong` stays for chips/buttons. Implemented. |
| Q11 | Thread glyph | **Plain "2 replies"** — the `↳` is dropped from the spec. |
| Q6 | Mobile filter sheet | **Keep origin + search only below 600 px**; no sheet in v1. |
