# Style: warroom "Factory"

How to make anything in this repo look like it belongs: dashboards, reports,
CLI chrome, docs pages, mockups. The shipped implementation is
`crates/dashboard-ui/dist/styles.css` + `app.js`; the visual canvas is
`taste/warroom-factory/index.html` (palette, fonts, type scale, signature
halftone, and every element at real size). Values below are copied from the
code, not eyeballed — when they disagree, the CSS wins and this file is stale.

Provenance: palette values adapted from the herdr-factory theme ("Factory":
a warm near-black desk for agents, a dot-matrix dusk). Values only; no herdr
code, assets, or fonts. Regenerating the dither is described under
[The dusk](#the-dusk-halftone).

## Feels

Warm near-black, dense and factual. Colour is rationed: one orange for the
thing you can do or the thing that is live, three quiet status colours, and
warm greys for everything else. The orange halftone dusk sits behind the
whole page; translucent dark panels float over it. Identifiers are mono;
prose is sans. Nothing bounces, glows, or casts a shadow except the one
edge tab.

## Tokens — lift whole

```css
:root{
  --bg:#050505; --surface:#0e0e0e; --surface-2:#121212;
  --border:#1f1f1f; --border-strong:#2e2e2e; --control-border:#2e2e2e;
  --fg:#f2f2f2; --fg-muted:#a49d9a; --fg-subtle:#918b86;
  --accent:#ee6018; --accent-fg:#0a0a0a;
  --success:#8fd18f; --warning:#d8b64a; --danger:#e2695a; --info:#7aa7d6;
  --font-sans:ui-sans-serif,-apple-system,"Segoe UI",Roboto,"Helvetica Neue",Arial,sans-serif;
  --font-mono:ui-monospace,SFMono-Regular,"SF Mono",Menlo,Consolas,"Liberation Mono",monospace;
  --t-xs:12px; --t-sm:13px; --t-base:14px; --t-md:16px; --t-lg:20px; --t-mono:12.5px;
  --s-1:4px; --s-2:8px; --s-3:12px; --s-4:16px; --s-5:24px;
  --r-sm:6px; --r-md:10px; --r-full:999px;
  --m-fast:120ms cubic-bezier(.2,0,0,1);
}
```

Canvas names for the same values (in `taste/warroom-factory/index.html`):
`--taste-ground`, `--taste-dusk`, `--taste-surface`, `--taste-ink`,
`--taste-ink-soft`, `--taste-line`, `--taste-accent`, `--taste-accent-ink`,
`--taste-sans`, `--taste-mono`, `--taste-radius`, `--taste-ease`.

| Role | Value | Use |
| --- | --- | --- |
| ground | `#050505` | canvas behind everything |
| dusk base | `#070605` | halftone field ground |
| surface | `#0e0e0e` | panels, cards (at 78–82% over the dusk) |
| surface-2 | `#121212` | selected rows, hover fills |
| hairline | `#1f1f1f` | panel/card borders |
| line-strong | `#2e2e2e` | control borders, badges |
| ink / muted / dim | `#f2f2f2` / `#a49d9a` / `#918b86` | text tiers, never pure white |
| accent | `#ee6018` | primary action, live state, focus ring — nothing else |
| accent-ink | `#0a0a0a` | text on accent |
| status | `#8fd18f` `#d8b64a` `#e2695a` `#7aa7d6` | done / working / blocked / info dots only |

## The dusk (halftone)

The signature. A 2400×1400 PNG: 12px square grid of round dots over
`#070605`. Each dot's radius (0.10–0.44 of pitch) and colour (ramp
`#1b0d07 → #6f280c → #c84911 → #e8661c → #ff8a38 → #ffc07f`) follow a light
field of soft Gaussian blobs — a plume rising from the bottom-right,
a lobe sweeping the middle, a faint glow top-left — with the centre
quieted 45% so content sits there, a +0.09 floor so texture survives in
the dark, and a stable ±2 grain so it dithers instead of banding.

Applied whole-page, behind translucent panels:

```css
body { background:#070605 url(halftone.png) center/cover no-repeat fixed; }
```

Regenerate after any change (needs Pillow):

```
python3 scripts/halftone.py   # writes crates/dashboard-ui/dist/halftone.png
```

Rules for dither use: it is the only picture/gradient-like surface in the
system. Never recolour it, never put a second gradient over it, never
tile it at small sizes. Text over the bright plume needs a card behind it
(the landing token card does this).

## Themes

Same grayscale/warm grounds, same dusk field — only the accent and the
halftone ramp change. Grounds, ink tiers, status colours, type and shape
never change per theme. Selected in Settings (`#theme-picker`), applied as
`data-theme` on `<html>`, persisted in `localStorage` (`warroom.theme`).

| Theme | Accent | Text on accent | Halftone |
| --- | --- | --- | --- |
| Factory (default) | `#ee6018` | `#0a0a0a` | `halftone.png` |
| Fern | `#74a57f` | `#0a0a0a` | `halftone-fern.png` |
| Glacier | `#b9d6f2` | `#0a0a0a` | `halftone-glacier.png` |
| Ember | `#f24333` | `#f2f2f2` | `halftone-ember.png` |
| Slate | `#4a4e69` | `#f2f2f2` | `halftone-slate.png` |
| Rosé | `#db7f8e` | `#0a0a0a` | `halftone-rose.png` |
| Abyss | `#004643` | `#f2f2f2` | `halftone-abyss.png` |
| Matcha | `#88d498` | `#0a0a0a` | `halftone-matcha.png` |

Each ramp keeps the factory luminance shape (six stops at light
0/.40/.72/.90/.97/1.00); the .97 stop is the accent and 1.00 its pale
tint, so even Slate's plume peaks luminous. Regenerate all:
`python3 scripts/halftone.py --all` (factory output is byte-stable).

Adding a theme: (1) ramp in `THEMES` in `scripts/halftone.py` + generate,
(2) `[data-theme="<name>"]` accent/fg + halftone overrides in `styles.css`,
(3) `<option>` in `#theme-picker`, (4) name in `THEMES` in `app.js`,
(5) a row in the dashboard `named_themes_ship_accents_and_halftones` test.

## Type

- Sans: system stack, body 14px/1.45 (`--t-base`), small 13px, caption 12px.
- Headings: 600 weight, 16px (`--t-md`) section heads, 20px (`--t-lg`) h1,
  tracking −0.01em. Titles inside cards 500/13px. Never above 600.
- Mono: 12.5px, tabular numbers, for every identifier and quantity —
  agent ids, seq, byte counts, hashes, ports, timelines. If it is an id
  or a number, it is mono.
- Labels: 10.5px uppercase, letter-spacing +0.06em, dim ink
  (sidebar section labels, column heads, stat keys).
- Line length is set by the layout, not justified or centred. Body text
  is left-aligned, always.

## Space, shape, lines

- Spacing scale 4/8/12/16/24 (`--s-1…5`). Page gutter 10px; panel padding
  16px; card padding 8–12px; list rows 28–30px tall.
- Radius: 6px controls, 10px panels/cards/chat bubbles/send button is
  999px (round), badges/pills 999px. Nothing between 6 and 10, nothing
  above 10 except pills.
- Borders are 1px hairlines (`#1f1f1f` panels, `#2e2e2e` controls).
  No outer shadows on dark, except the Chat pull-tab's
  `-3px 0 10px rgb(0 0 0/.35)` edge shadow.
- Panels are `color-mix(in srgb, var(--surface) 78–82%, transparent)` so
  the dusk ghosts through. Solid surface only for small elements (cards,
  badges) sitting on panels.

## Components

Canonical implementations: `styles.css` (all classes) and `app.js`
(`el()` builder — every dynamic string via `textContent`, no HTML sinks).

- **Panel** — surface at ~80%, 1px `#1f1f1f`, radius 10, padding 16.
- **Card (task)** — solid ground, hairline, radius 10, padding 8/12;
  title 500/13px; meta row mono dim with badges.
- **Badge** — 999px pill, 1px `#2e2e2e`, 11px, muted ink, 0 6px padding.
  `.accent` variant: border+ink accent (context loaded, claims). The
  sandbox mark is a badge: `🔒 docker:mem2048m,cpu2,pids256`.
- **Buttons** — base: 1px `#2e2e2e`, radius 6, 13px/500, ground bg;
  hover = border+text turn accent (never a fill change), 120ms.
  Primary: accent fill, `#0a0a0a` ink, hover brightens 6%.
  Ghost: no border, muted ink, hover surface-2. Round send: 32px accent
  circle, `↑`. Focus: 2px accent outline, offset 2px.
- **Inputs** — ground bg, 1px `#2e2e2e`, radius 6 (composer pills 10),
  6–8px padding; focus ring accent 2px. Chat composer is a pill input +
  round send, on a top hairline.
- **Status dots** — 6–8px circles: working `#d8b64a` pulsing opacity
  .35→1 over 1.3s ease-in-out; done `#8fd18f`, blocked `#e2695a`, idle
  `#8a8380` flat, offline at 40% opacity. Colour is the status; the word
  is also in text (and `.sr-only` for screen readers) — never colour alone.
- **Chat pull-tab** — the one signature control: fixed vertical tab on
  the right edge (3px accent spine, grip of stacked currentColor bars,
  vertical mono `CHAT` label, unread pill). Drag left opens, drag right
  closes, click/Enter toggles; open state parks it on the panel's edge.
  (`#operators-toggle` id kept for wiring; visible name is Chat.)
- **Statusbar** — 26px mono strip on `#050505` at 82%: live dot, agent
  count, usage, seq. No buttons live here any more.
- **Scrollbars** — thin (8px), themed thumb `#2e2e2e` → accent on hover,
  arrows removed (`::-webkit-scrollbar-button{display:none}`), plus
  `scrollbar-width:thin`. The page itself must not scroll sideways:
  grid tracks use `minmax(0,1fr)`, containers `overflow-x:hidden`.
  A native white scrollbar is a bug, not a detail.
- **Sidebar rail** — 268px → 76px at the toggle; labels hide, initials
  and dots remain. Sidebar is surface at 80% over the dusk.

## Motion

Almost none. Colour/border transitions 120ms `cubic-bezier(.2,0,0,1)`.
The working dot pulse (1.3s) and the pull-tab slide (180ms) are the only
loops/moves. No hover lifts, no parallax, no entrance choreography.
Everything motion-shaped dies under reduced motion:

```css
@media (prefers-reduced-motion: reduce){
  *,*::before,*::after{animation:none!important;transition:none!important}
}
```

## A11y floor (not optional on new surfaces)

- `.sr-only` utility for status text that sighted users get from dots.
- `:focus-visible` accent outline on every interactive element.
- Skip link to `#main`; `role="log"` + `aria-live` on chat; `aria-expanded`
  kept in sync on toggles (`aria-controls` where there is a panel).
- Touch targets ≥32px for icon buttons; text never the only carrier of
  state (dot + word).

## Do / Don't

- Do ration orange: one accent element per view region, or it stops
  meaning "act / live".
- Do put facts in mono and claims in sans.
- Do let the dusk show: translucent panels, dark gaps. Solid black
  rectangles kill the signature.
- Don't add gradients (the halftone is the gradient), drop shadows,
  glassmorphism, or rounded-above-10 panels.
- Don't use pure white (`#fff`), cool greys, or blue/purple accents —
  every neutral here is warm.
- Don't invent a second accent for links; links are ink, hover accent.
- Don't centre body copy; headlines sit left with the column.

## Adding something new

1. Lift the token block above (or `--taste-*` from the canvas) verbatim.
2. Copy the nearest existing component's CSS from `styles.css` and change
   content, not values — new spacing/radii/heights come from the scales.
3. Check it against `taste/warroom-factory/`: build the piece in the
   canvas first if it is a new kind of element, then lift it.
4. `node --check` JS, run dashboard tests (`cargo test -p warroom-dashboard`)
   — they pin asset presence, no-dangerous-sinks, and the a11y floor.

Prompt for agents: *use the taste in `taste/warroom-factory` (values in its
`:root`, rules in its header) plus `docs/STYLE.md` to build …*
