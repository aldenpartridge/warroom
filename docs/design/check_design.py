#!/usr/bin/env python3
"""Design-package verifier for warroom.

Checks the contracts the design package promises:
  matrix   - capability matrix has 6 profiles and no empty cells
  events   - event catalog covers F1..F9 plus registration/capability/heartbeat
  threats  - every T<n> threat has a mitigation and a test
  roadmap  - every feature and every adapter is placed in a phase
  sections - each required document has its required headings

Exit 0 on success, 1 on any failure. No third-party dependencies.

Usage:  python3 docs/design/check_design.py [matrix|events|threats|roadmap|sections|all]
"""

from __future__ import annotations

import re
import sys
from pathlib import Path

DOCS = Path(__file__).resolve().parent

FEATURES = [f"F{i}" for i in range(1, 10)]
PROFILES = [
    "Claude Code",
    "Codex CLI",
    "omp",
    "opencode",
    "generic MCP-only",
    "generic CLI-only",
]
ADAPTERS = ["omp", "Claude Code", "Codex", "opencode", "generic-cli", "generic-mcp"]

failures: list[str] = []


def fail(msg: str) -> None:
    failures.append(msg)


def read(name: str) -> str:
    path = DOCS / name
    if not path.is_file():
        fail(f"missing document: {name}")
        return ""
    return path.read_text(encoding="utf-8")


def split_row(line: str) -> list[str]:
    """Split a markdown table row on unescaped pipes."""
    placeholder = "\x00"
    line = line.replace("\\|", placeholder)
    line = line.strip()
    if line.startswith("|"):
        line = line[1:]
    if line.endswith("|"):
        line = line[:-1]
    return [c.replace(placeholder, "|").strip() for c in line.split("|")]


def table_after(text: str, heading_re: str) -> list[list[str]]:
    """Return the rows of the first markdown table after a heading match."""
    m = re.search(heading_re, text, re.MULTILINE)
    if not m:
        return []
    rest = text[m.end():]
    rows: list[list[str]] = []
    for line in rest.splitlines():
        if line.strip().startswith("|"):
            rows.append(split_row(line))
        elif rows:
            break
        elif line.strip() and not line.strip().startswith("#"):
            # allow a blank/prose gap before the table starts only briefly
            continue
    return rows


def check_matrix() -> None:
    text = read("08-harness-integration.md")
    if not text:
        return
    # Locate the capability matrix: the table whose header contains "Instruction-file mechanism"
    lines = text.splitlines()
    start = None
    for i, line in enumerate(lines):
        if "Instruction-file mechanism" in line and line.strip().startswith("|"):
            start = i
            break
    if start is None:
        fail("matrix: header row not found")
        return

    header = split_row(lines[start])
    rows: list[list[str]] = []
    for line in lines[start + 1:]:
        if not line.strip().startswith("|"):
            break
        rows.append(split_row(line))
    if len(rows) < 2:
        fail("matrix: no data rows")
        return

    data = [r for r in rows if not all(re.fullmatch(r":?-{2,}:?", c or "") for c in r)]
    print(f"matrix: header has {len(header)} columns; {len(data)} data rows")

    # The first column is the row label, so data rows must match the header width.
    expected = len(header)
    for r in data:
        if len(r) != expected:
            fail(f"matrix: row {r[0]!r} has {len(r)} cells, expected {expected}")

    found: dict[str, int] = {}
    for r in data:
        label = r[0]
        for profile in PROFILES:
            if profile.lower() in label.lower():
                found[profile] = found.get(profile, 0) + 1
    for profile in PROFILES:
        if profile not in found:
            fail(f"matrix: missing profile row {profile!r}")
        elif found[profile] > 1:
            fail(f"matrix: duplicate profile row {profile!r}")

    # No empty cells (after removing the label column).
    for r in data:
        label = r[0]
        for j, cell in enumerate(r[1:], start=1):
            if not cell.strip():
                fail(f"matrix: empty cell in row {label!r}, column {header[j]!r}")

    # Every cell must be marked verified or explicitly unverified.
    for r in data:
        label = r[0]
        for j, cell in enumerate(r[1:], start=1):
            if cell.strip() and not (("[v" in cell) or ("[u" in cell)):
                fail(
                    f"matrix: cell not marked verified/unverified in row {label!r}, "
                    f"column {header[j]!r}: {cell[:60]!r}"
                )
    print(f"matrix: {len(PROFILES)} profiles checked, {len(data)} rows x {expected - 1} cells")


def check_events() -> None:
    text = read("03-architecture.md")
    if not text:
        return
    # 1. the coverage matrix must mention every feature
    cov = table_after(text, r"^### 6\.5 .*$")
    if not cov:
        fail("events: coverage matrix (6.5) not found")
        return
    body = "\n".join("|".join(r) for r in cov)
    for f in FEATURES:
        if not re.search(rf"\b{f}\b", body):
            fail(f"events: feature {f} missing from the coverage matrix")

    # 2. registration / capability / heartbeat events must exist in the catalog
    catalog = table_after(text, r"^### 6\.4 .*$")
    if not catalog:
        fail("events: event catalog (6.4) not found")
        return
    names = {r[0].strip("`") for r in catalog if r and r[0]}
    for required in (
        "agent.registered",
        "agent.capabilities_updated",
        "agent.heartbeat",
        "agent.status",
        "agent.usage",
        "task.solved",
        "evidence.added",
        "platform.submit_result",
        "alert.raised",
        "nudge.sent",
        "loop.detected",
        "duplicate.work_detected",
        "notify.sent",
        "report.generated",
        "audit.replay_opened",
    ):
        if required not in names:
            fail(f"events: required event {required!r} missing from the catalog")
    print(f"events: {len(names)} event types, {len(FEATURES)} features covered")


def check_threats() -> None:
    text = read("04-threat-model.md")
    if not text:
        return
    sections = re.split(r"^### (T\d+) — ", text, flags=re.MULTILINE)
    # sections: [pre, id, body, id, body, ...]
    ids = sections[1::2]
    bodies = sections[2::2]
    if not ids:
        fail("threats: no threat sections found")
        return
    for tid, body in zip(ids, bodies):
        if "**Mitigation" not in body and "Mitigation (" not in body:
            fail(f"threats: {tid} has no mitigation")
        if "**Test" not in body and "Test.**" not in body:
            fail(f"threats: {tid} has no test")
    required = 14
    if len(ids) < required:
        fail(f"threats: expected >= {required} threats, found {len(ids)}")
    print(f"threats: {len(ids)} threats, each with mitigation + test")
    # the named threats from the brief must be present by keyword
    for kw in (
        "prompt injection",
        "adapter",
        "compromised peer",
        "token theft",
        "flooding",
        "runaway",
        "hub compromise",
        "XSS",
        "leakage",
        "CTFd token",
        "MCP tool abuse",
        "supply chain",
    ):
        if kw.lower() not in text.lower():
            fail(f"threats: required topic {kw!r} not found")
    print("threats: all brief-named topics present")


def check_roadmap() -> None:
    text = read("06-roadmap.md")
    if not text:
        return
    # Features table under 6.1
    feats = table_after(text, r"^### 6\.1 .*$")
    if not feats:
        fail("roadmap: feature traceability table missing")
    else:
        placed = {r[0].split()[0] for r in feats if len(r) >= 2 and r[0] and r[1]}
        for f in FEATURES:
            if f not in placed:
                fail(f"roadmap: feature {f} has no phase")
        body = "\n".join("|".join(r) for r in feats)
        phases = re.findall(r"\|\s*(?:[0-9]+(?:\.[0-9]+)?)\s*\|", body)
        if len(phases) < len(FEATURES):
            fail("roadmap: fewer phases than features")
    # Adapters table under 6.2
    ads = table_after(text, r"^### 6\.2 .*$")
    if not ads:
        fail("roadmap: adapter traceability table missing")
    else:
        body = "\n".join("|".join(r) for r in ads)
        for a in ADAPTERS:
            if a.lower() not in body.lower():
                fail(f"roadmap: adapter {a!r} has no phase")
    # Each phase must have exit criteria
    for phase in ("Phase 1", "Phase 2", "Phase 3", "Phase 4", "Phase 5", "Phase 6"):
        m = re.search(rf"^## {phase} — .*$", text, re.MULTILINE)
        if not m:
            fail(f"roadmap: {phase} section missing")
            continue
        nxt = re.search(r"^## Phase ", text[m.end():], re.MULTILINE)
        chunk = text[m.end(): m.end() + (nxt.start() if nxt else len(text))]
        if "Exit criteria" not in chunk:
            fail(f"roadmap: {phase} has no exit criteria")
        if "Benchmark" not in chunk and phase not in ("Phase 1", "Phase 6"):
            fail(f"roadmap: {phase} has no benchmarks")
    print(f"roadmap: {len(FEATURES)} features, {len(ADAPTERS)} adapters, 6 phases with gates")


def check_sections() -> None:
    required = {
        "01-findings.md": [
            "## 2. Architecture",
            "## 3. Event feed and API",
            "## 4. Auth and identity",
            "## 5. Remote delivery consent",
            "## 6. State storage",
            "## 7. How its skills integrate",
            "## 8. Waking and telemetry",
            "## 9. CLI surface",
            "## 10. Strengths",
            "## 11. Weaknesses",
        ],
        "02-rust-stack.md": [
            "## 1. Decisions at a glance",
            "## 2. Evaluations",
            "## 3. The manifest",
            "## 5. Wire-compatibility decision",
            "## 6. Supply chain",
        ],
        "03-architecture.md": [
            "## 2. Workspace and crate layout",
            "## 5. Data model",
            "## 6. Event catalog",
            "## 7. Protocol and envelope spec",
            "## 8. Session and token lifecycle",
            "## 9. Local daemon",
            "## 10. Tailnet identity and binding",
            "## 12. Distribution",
            "## 13. Failure handling",
        ],
        "04-threat-model.md": ["## 3. Security invariants", "## 4. STRIDE table"],
        "05-dashboard-spec.md": [
            "## 2. Design tokens",
            "## 4. Screen S1",
            "## 15. Feature sections",
            "## 16. Security posture",
        ],
        "06-roadmap.md": ["## Phase 1", "## Phase 4", "## Phase 5", "## 6. Traceability"],
        "07-open-questions.md": ["## 2. Questions"],
        "08-harness-integration.md": [
            "## 2. Capability matrix",
            "## 3. Per-harness recipes",
            "## 4. The conformance kit",
            "## 5. Adding a new harness",
        ],
    }
    for name, headings in required.items():
        text = read(name)
        if not text:
            continue
        if len(text) < 2000:
            fail(f"sections: {name} looks empty ({len(text)} bytes)")
        for h in headings:
            if h not in text:
                fail(f"sections: {name} missing heading {h!r}")
    print("sections: all required headings present")


def main() -> int:
    what = sys.argv[1] if len(sys.argv) > 1 else "all"
    checks = {
        "sections": check_sections,
        "matrix": check_matrix,
        "events": check_events,
        "threats": check_threats,
        "roadmap": check_roadmap,
    }
    todo = list(checks.values()) if what == "all" else [checks.get(what, lambda: fail(f"unknown check {what!r}"))]
    for fn in todo:
        fn()
    print()
    if failures:
        print(f"FAIL ({len(failures)})")
        for f in failures:
            print(f"  - {f}")
        return 1
    print("OK: all design-package checks passed")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
