#!/usr/bin/env python3
"""Paint the dashboard's dithered dusk background, dot by dot.

Same field as herdr-factory's home halftone (2400x1400, 12px dot pitch):
dot radius and colour follow a light field of soft blobs over a warm
near-black, with a quiet centre and a stable +/-2 grain so the field
dithers instead of banding. Themes share the field and the grayscale
grounds; only the colour ramp (and the UI accent) changes.

Regenerate: python3 scripts/halftone.py [--theme NAME | --all]
Default writes crates/dashboard-ui/dist/halftone.png (factory/orange).
Other themes write halftone-<name>.png beside it.
"""

import math
from pathlib import Path

from PIL import Image, ImageDraw

WIDTH, HEIGHT = 2400, 1400
PITCH = 12
BACKGROUND = "#070605"

LIGHT_STOPS = [0.00, 0.40, 0.72, 0.90, 0.97, 1.00]

# Theme ramps at LIGHT_STOPS. The 0.97 stop is the theme accent; 1.00 is
# its pale tint, so the plume peak stays luminous even for dark accents.
THEMES = {
    "factory": ["#1b0d07", "#6f280c", "#c84911", "#e8661c", "#ff8a38", "#ffc07f"],
    "fern": ["#0c130e", "#2c4634", "#4e7a5e", "#628f6e", "#74a57f", "#bcd8c1"],
    "glacier": ["#0a1118", "#33465e", "#67809f", "#93b4d4", "#b9d6f2", "#eaf4fe"],
    "ember": ["#160807", "#631510", "#ad2618", "#dd3a2a", "#f24333", "#ffab9e"],
    "rose": ["#140809", "#57262f", "#94404f", "#c26172", "#db7f8e", "#f3c3cb"],
    "abyss": ["#010a09", "#022926", "#03332e", "#043f3a", "#004643", "#8fc7bd"],
    "matcha": ["#0b140d", "#2c4f35", "#55855f", "#74b381", "#88d498", "#d9f2de"],
    "slate": ["#0b0c12", "#22242f", "#33364a", "#454963", "#4a4e69", "#9ea2bc"],
}


def stops(theme):
    return [(light, tuple(bytes.fromhex(c[1:]))) for light, c in zip(LIGHT_STOPS, THEMES[theme])]


SMALL, LARGE = 0.10, 0.44


def blob(x, y, cx, cy, sx, sy):
    return math.exp(-(((x - cx) / sx) ** 2 + ((y - cy) / sy) ** 2))


def light(x, y):
    value = (
        0.95 * blob(x, y, 1.02, 1.06, 0.28, 0.36)
        + 0.30 * blob(x, y, 0.92, 0.44, 0.50, 0.60)
        + 0.60 * blob(x, y, 0.96, 0.48, 0.14, 0.48)
        + 0.55 * blob(x, y, 0.68, 0.80, 0.31, 0.24)
        + 0.18 * blob(x, y, 0.55, 0.55, 0.22, 0.16)
        + 0.16 * blob(x, y, 0.80, 0.24, 0.10, 0.14)
        + 0.12 * blob(x, y, 0.62, 0.40, 0.09, 0.10)
        + 0.22 * blob(x, y, 0.06, 0.02, 0.16, 0.10)
    )
    value *= 1 - 0.45 * blob(x, y, 0.50, 0.46, 0.24, 0.24)
    value = max(0.0, min(1.0, value))
    return value + 0.09


def mix(a, b, t):
    return tuple(round(a[i] + (b[i] - a[i]) * t) for i in range(3))


def colour_of(value, stop_list):
    for (low, a), (high, b) in zip(stop_list, stop_list[1:]):
        if value <= high:
            return mix(a, b, 0 if high == low else (value - low) / (high - low))
    return stop_list[-1][1]


def grain(cx, cy):
    return (((cx * 7 + cy * 13) % 5) - 2)


def paint(theme):
    stop_list = stops(theme)
    image = Image.new("RGB", (WIDTH, HEIGHT), BACKGROUND)
    draw = ImageDraw.Draw(image)
    for row in range(HEIGHT // PITCH):
        y = (row + 0.5) * PITCH
        for col in range(WIDTH // PITCH):
            x = (col + 0.5) * PITCH
            value = light(x / WIDTH, y / HEIGHT) + grain(col, row) * 0.014
            if value <= 0.045:
                continue
            colour = colour_of(min(0.985, value), stop_list)
            radius = max(0.9, (SMALL + (LARGE - SMALL) * value**1.2) * PITCH)
            radius *= 1 + grain(row, col) * 0.02
            draw.ellipse((x - radius, y - radius, x + radius, y + radius), fill=colour)
    name = "halftone.png" if theme == "factory" else f"halftone-{theme}.png"
    output = Path(__file__).resolve().parent.parent / "crates/dashboard-ui/dist" / name
    image.save(output, optimize=True)
    print(f"wrote {output} {image.size} {output.stat().st_size} bytes")


def main():
    import sys

    args = sys.argv[1:]
    if "--all" in args:
        for theme in THEMES:
            paint(theme)
    elif "--theme" in args:
        theme = args[args.index("--theme") + 1]
        if theme not in THEMES:
            raise SystemExit(f"unknown theme {theme} (have: {', '.join(THEMES)})")
        paint(theme)
    else:
        paint("factory")


if __name__ == "__main__":
    main()
