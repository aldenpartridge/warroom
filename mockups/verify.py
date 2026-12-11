#!/usr/bin/env python3
"""Verification harness for the warroom dashboard mockup.

Checks, in one run:
  1. zero console errors and zero remote requests
  2. component coverage: every data-c component the design calls for
  3. security: no on* attributes, no img/iframe/object/embed/link, hostile samples as text
  4. contrast: every rendered text node against its effective background (WCAG AA)
  5. interaction: reveal/hide, modal focus + Esc, feed j/k, tab arrows, dev states, skip link

Usage:  python3 mockups/verify.py [--screenshots]
Requires: playwright (chromium). No network, no server: the page is opened from file://.
"""

from __future__ import annotations

import pathlib
import sys

from playwright.sync_api import sync_playwright

ROOT = pathlib.Path(__file__).resolve().parent
URL = (ROOT / "dashboard.html").as_uri()
SHOTS = ROOT / "screenshots"

COMPONENTS = """
header session-name scope-chip host uptime agents-connected tailnet hub-latency
roster agent-card capability-badges status-pill spend-cell stats
board-ribbon board-column task-card solved-evidence dup-warning
feed feed-row provenance-chip thread-strip delivery-state filter-bar
inspector inspector-tabs panel evidence flag-masked reveal evidence-shot source-log
alerts alert-row nudge replay-bar scrubber play speed jump history-banner
report report-preview report-manifest settings landing empty-state loading-skeleton
disconnected-banner error-panel devtools
""".split()

COMBOS = [
    ("live", "live", ""),
    ("live", "empty", ""),
    ("live", "loading", ""),
    ("live", "disconnected", ""),
    ("live", "error", ""),
    ("history", "history", ""),
    ("board", "live", ""),
    ("alerts", "live", ""),
    ("report", "live", ""),
    ("settings", "live", ""),
    ("landing", "live", ""),
    ("live", "live", "&sel=agent:ag_5c08&tab=agent"),
    ("live", "live", "&sel=task:T-1&tab=evidence"),
    ("live", "live", "&sel=task:T-3&tab=evidence"),
]

CONTRAST_JS = """() => {
  function lum(rgb){
    const c = rgb.map(v => { v /= 255; return v <= 0.04045 ? v / 12.92 : Math.pow((v + 0.055) / 1.055, 2.4); });
    return 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
  }
  function ratio(a, b){ const L1 = Math.max(lum(a), lum(b)), L2 = Math.min(lum(a), lum(b)); return (L1 + 0.05) / (L2 + 0.05); }
  function parse(s){ const m = s.match(/[\\d.]+/g); return m ? m.slice(0, 3).map(Number) : null; }
  function bgOf(el){
    let n = el;
    while (n && n !== document.documentElement) {
      const c = getComputedStyle(n).backgroundColor;
      if (c && c !== 'rgba(0, 0, 0, 0)' && c !== 'transparent') return parse(c);
      n = n.parentElement;
    }
    return parse(getComputedStyle(document.body).backgroundColor) || [255, 255, 255];
  }
  const out = [], seen = new Set();
  for (const el of document.querySelectorAll('body *')) {
    let hasText = false;
    for (const n of el.childNodes) if (n.nodeType === 3 && n.textContent.trim()) hasText = true;
    if (!hasText) continue;
    const cs = getComputedStyle(el);
    if (cs.visibility === 'hidden' || cs.display === 'none' || cs.opacity === '0') continue;
    const fg = parse(cs.color), bg = bgOf(el);
    if (!fg || !bg) continue;
    const size = parseFloat(cs.fontSize), weight = parseInt(cs.fontWeight) || 400;
    const need = (size >= 24 || (size >= 18.66 && weight >= 700)) ? 3 : 4.5;
    const r = ratio(fg, bg);
    const key = cs.color + '|' + bg.join(',') + '|' + Math.round(size) + '|' + weight;
    if (r < need && !seen.has(key)) {
      seen.add(key);
      out.push({ text: (el.textContent || '').trim().slice(0, 40), cls: el.className || el.tagName,
                 fg: cs.color, bg: 'rgb(' + bg.join(', ') + ')', ratio: Math.round(r * 100) / 100, need });
    }
  }
  return out;
}"""

failures: list[str] = []


def check(cond: bool, msg: str) -> None:
    print(("PASS  " if cond else "FAIL  ") + msg)
    if not cond:
        failures.append(msg)


def main() -> int:
    shots = "--screenshots" in sys.argv
    with sync_playwright() as p:
        browser = p.chromium.launch()

        # ---- coverage, security, network, console -------------------------
        page = browser.new_page(viewport={"width": 1440, "height": 900})
        errors: list[str] = []
        remote: list[str] = []
        page.on("pageerror", lambda e: errors.append(str(e)))
        page.on("console", lambda m: errors.append(f"{m.type}: {m.text}") if m.type == "error" else None)
        page.on("request", lambda r: remote.append(r.url) if not r.url.startswith("file:") else None)

        seen: set[str] = set()
        for view, data, extra in COMBOS:
            page.goto(f"{URL}?view={view}&data={data}{extra}&dev=0")
            page.wait_for_timeout(120)
            seen.update(page.evaluate(
                "Array.from(document.querySelectorAll('[data-c]')).map(e => e.getAttribute('data-c'))"))

        missing = [c for c in COMPONENTS if c not in seen]
        check(not missing, f"component coverage: {len(COMPONENTS) - len(missing)}/{len(COMPONENTS)}"
                           + (f" (missing {missing})" if missing else ""))
        check(not errors, f"no console/page errors ({len(errors)})")
        check(not remote, f"no remote requests ({len(remote)})")

        page.goto(f"{URL}?dev=0")
        page.wait_for_timeout(150)
        check(page.evaluate("document.querySelectorAll('body *').length > 0 && "
                            "Array.from(document.querySelectorAll('body *')).every(e => "
                            "Array.from(e.attributes).every(a => !a.name.startsWith('on')))"),
              "no on* attributes on any element")
        check(page.evaluate("document.querySelectorAll('img,iframe,object,embed,link[rel=stylesheet]').length") == 0,
              "no img/iframe/object/embed/stylesheet elements")
        check(page.evaluate("document.querySelector('.feed').textContent.includes('<script>alert(\"warroom\")')"),
              "hostile <script> sample present as literal text")
        feed_html = page.evaluate("document.querySelector('.feed').innerHTML")
        check("<script>alert" not in feed_html, "hostile sample did not become markup")
        words = page.inner_text("body")
        check(all(w in words for w in ("working", "idle", "offline", "stuck")),
              "four live status words rendered")
        page.goto(f"{URL}?dev=0&sel=agent:ag_2b91&tab=agent")
        check("unknown" in page.inner_text("[data-c=status-timeline]"), "timeline shows unknown")
        page.goto(f"{URL}?dev=0&sel=agent:ag_9d02&tab=agent")
        check("paused" in page.inner_text("[data-c=status-timeline]"), "timeline shows paused")

        # ---- contrast ------------------------------------------------------
        contrast_failures = 0
        for theme in ("light", "dark"):
            for view in ("live", "board", "alerts", "report", "settings"):
                page.goto(f"{URL}?view={view}&data=live&theme={theme}&dev=0")
                page.wait_for_timeout(120)
                for f in page.evaluate(CONTRAST_JS):
                    contrast_failures += 1
                    print(f"      {theme}/{view}: {f['ratio']} < {f['need']}  {f['text']!r} ({f['cls']})")
        check(contrast_failures == 0, f"contrast AA on every rendered text node ({contrast_failures} failures)")

        # ---- non-text contrast: form control boundaries (WCAG 1.4.11) ------
        bad_borders = 0
        for theme in ("light", "dark"):
            page.goto(f"{URL}?theme={theme}&dev=0")
            page.wait_for_timeout(80)
            res = page.evaluate("""() => {
              function lum(rgb){ const c=rgb.map(v=>{v/=255;return v<=0.04045?v/12.92:Math.pow((v+0.055)/1.055,2.4)});
                return 0.2126*c[0]+0.7152*c[1]+0.0722*c[2]; }
              function parse(s){ const m=s.match(/[\\d.]+/g); return m?m.slice(0,3).map(Number):null; }
              const inp=document.querySelector('.filters input[type=search]');
              const cs=getComputedStyle(inp);
              const fg=parse(cs.borderTopColor), bg=parse(cs.backgroundColor);
              const L1=Math.max(lum(fg),lum(bg)), L2=Math.min(lum(fg),lum(bg));
              return { ratio:(L1+0.05)/(L2+0.05), border:cs.borderTopColor };
            }""")
            if res["ratio"] < 3:
                bad_borders += 1
                print(f"      {theme}: input border {res['border']} ratio {res['ratio']:.2f}")
        check(bad_borders == 0, "form control boundaries >= 3:1 (WCAG 1.4.11)")

        # ---- interactions --------------------------------------------------
        page.goto(f"{URL}?dev=0")
        page.wait_for_timeout(120)
        page.keyboard.press("Tab")
        check(page.evaluate("document.activeElement.className") == "skip", "first Tab reaches the skip link")

        page.goto(f"{URL}?dev=0&sel=task:T-1&tab=evidence")
        page.wait_for_timeout(120)
        before = page.inner_text("[data-c=flag-masked]")
        page.click("[data-c=reveal]")
        after = page.inner_text("[data-c=flag-masked]")
        check("•" in before and "•" not in after and "flag{" in after, "reveal swaps the masked flag")
        check("evidence.revealed" in page.inner_text("body"), "reveal says it is audited")
        page.click("[data-c=reveal]")
        check("•" in page.inner_text("[data-c=flag-masked]"), "hide restores the mask")

        page.goto(f"{URL}?dev=0")
        page.wait_for_timeout(120)
        page.focus("[data-act=nudge]")
        page.click("[data-act=nudge]")
        page.wait_for_timeout(100)
        check(page.locator("[role=dialog]").count() == 1, "nudge dialog opens")
        check(page.evaluate("document.activeElement.tagName") == "TEXTAREA", "focus lands in the nudge textarea")
        page.keyboard.press("Escape")
        page.wait_for_timeout(80)
        check(page.locator("[role=dialog]").count() == 0, "Escape closes the dialog")
        check(page.evaluate("document.activeElement.getAttribute('data-act')") == "nudge", "focus returns to the opener")

        page.goto(f"{URL}?dev=0")
        page.wait_for_timeout(120)
        page.locator(".row-btn").first.focus()
        first_id = page.evaluate("document.activeElement.closest('.row').dataset.id")
        page.keyboard.press("j")
        page.wait_for_timeout(80)
        second_id = page.evaluate("document.activeElement.closest('.row').dataset.id")
        check(first_id != second_id, "j moves focus to the next row")
        check(page.evaluate("document.activeElement.closest('.row').getAttribute('aria-current')") == "true",
              "focused row becomes the selection")

        page.click('[data-act=agent][data-id="ag_7f3a"]')
        page.wait_for_timeout(100)
        page.focus(".tab[aria-selected=true]")
        t1 = page.evaluate("document.activeElement.dataset.tab")
        page.keyboard.press("ArrowRight")
        page.wait_for_timeout(80)
        check(page.evaluate("document.activeElement.dataset.tab") != t1 and
              page.evaluate("document.activeElement.getAttribute('aria-selected')") == "true",
              "ArrowRight moves and selects the next tab")

        page.goto(f"{URL}?dev=1")
        page.wait_for_timeout(120)
        for state, marker in (("empty", "empty-state"), ("loading", "loading-skeleton"),
                              ("error", "error-panel"), ("disconnected", "disconnected-banner")):
            page.click(f'[data-act=dev-data][data-v={state}]')
            page.wait_for_timeout(80)
            check(page.locator(f"[data-c={marker}]").count() > 0, f"dev switcher: {state} state renders")
        page.click("[data-act=dev-data][data-v=history]")
        page.wait_for_timeout(80)
        check(page.locator("[data-c=replay-bar]").count() > 0 and page.locator("[data-c=history-banner]").count() > 0,
              "dev switcher: history renders the replay bar and banner")

        # ---- screenshots ---------------------------------------------------
        if shots:
            SHOTS.mkdir(exist_ok=True)
            views = {
                "main": "view=live&data=live",
                "stuck": "view=live&data=live&sel=agent:ag_5c08&tab=agent",
                "solved": "view=live&data=live&sel=task:T-1&tab=evidence",
                "replay": "view=history&data=history&seq=9600",
                "disconnected": "view=live&data=disconnected",
            }
            for theme in ("light", "dark"):
                for size, (w, h) in {"desktop": (1440, 900), "phone": (390, 844)}.items():
                    pg = browser.new_page(viewport={"width": w, "height": h})
                    for name, q in views.items():
                        insp = "&insp=1" if size == "phone" and name in ("stuck", "solved") else ""
                        pg.goto(f"{URL}?{q}&theme={theme}&dev=0{insp}")
                        pg.wait_for_timeout(200)
                        pg.screenshot(path=str(SHOTS / f"{name}-{theme}-{size}.png"))
                    pg.close()
            print(f"      wrote screenshots to {SHOTS}")

        browser.close()

    print()
    if failures:
        print(f"FAIL ({len(failures)})")
        for f in failures:
            print("  - " + f)
        return 1
    print("OK: mockup checks passed")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
