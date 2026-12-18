#!/usr/bin/env python3
"""Draws the Agent Room app icon and menu bar icon (needs Pillow).

Usage: python3 scripts/make-icons.py
Writes app/src-tauri/icons/source.png (1024x1024, input for `npx tauri icon`)
and app/src-tauri/icons/tray.png (36x36 black-on-transparent template image).

The mark is a room (a rounded frame open at the bottom, like a doorway seen
from above) with two agents inside, joined by a line: two PCs' agents
working in one room. Colours follow the app's accent (#2b62c9).
"""
from pathlib import Path

from PIL import Image, ImageDraw, ImageFilter

ICONS = Path(__file__).resolve().parent.parent / "app" / "src-tauri" / "icons"
SS = 4  # supersampling factor


def lerp(a, b, t):
    return tuple(round(x + (y - x) * t) for x, y in zip(a, b))


def draw_mark(d: ImageDraw.ImageDraw, cx: float, cy: float, s: float, fill, link_ratio: float = 0.05):
    """The room + two agents, centred on (cx, cy); s = room width."""
    w = s
    h = s * 0.80
    stroke = s * 0.085
    r = s * 0.16
    left, top = cx - w / 2, cy - h / 2
    right, bottom = cx + w / 2, cy + h / 2
    d.rounded_rectangle([left, top, right, bottom], radius=r, outline=fill, width=round(stroke))
    # Doorway: a gap in the bottom edge.
    gap = w * 0.30
    d.rectangle([cx - gap / 2, bottom - stroke - 1, cx + gap / 2, bottom + 1], fill=(0, 0, 0, 0))
    # Two agents and the link between them.
    ay = cy - h * 0.06
    ar = s * 0.105
    dx = w * 0.22
    link = s * link_ratio
    d.rectangle([cx - dx, ay - link / 2, cx + dx, ay + link / 2], fill=fill)
    for x in (cx - dx, cx + dx):
        d.ellipse([x - ar, ay - ar, x + ar, ay + ar], fill=fill)


def app_icon() -> Image.Image:
    n = 1024 * SS
    img = Image.new("RGBA", (n, n), (0, 0, 0, 0))
    # macOS icon grid: 824px body with 100px margins, ~185px corner radius.
    m, body, rad = 100 * SS, 824 * SS, 185 * SS

    shadow = Image.new("RGBA", (n, n), (0, 0, 0, 0))
    ImageDraw.Draw(shadow).rounded_rectangle([m, m + 12 * SS, m + body, m + body + 12 * SS], radius=rad, fill=(0, 0, 0, 70))
    shadow = shadow.filter(ImageFilter.GaussianBlur(14 * SS))
    img.alpha_composite(shadow)

    top, bottom = (66, 122, 222), (34, 84, 178)
    grad = Image.new("RGBA", (n, n))
    gd = ImageDraw.Draw(grad)
    for y in range(m, m + body):
        gd.line([(0, y), (n, y)], fill=lerp(top, bottom, (y - m) / body) + (255,))
    mask = Image.new("L", (n, n), 0)
    ImageDraw.Draw(mask).rounded_rectangle([m, m, m + body, m + body], radius=rad, fill=255)
    img.paste(grad, (0, 0), mask)

    mark = Image.new("RGBA", (n, n), (0, 0, 0, 0))
    draw_mark(ImageDraw.Draw(mark), n / 2, n / 2 + 8 * SS, 520 * SS, (255, 255, 255, 255))
    img.alpha_composite(mark)
    return img.resize((1024, 1024), Image.LANCZOS)


def tray_icon() -> Image.Image:
    px = 36
    n = px * SS * 2
    img = Image.new("RGBA", (n, n), (0, 0, 0, 0))
    draw_mark(ImageDraw.Draw(img), n / 2, n / 2, n * 0.90, (0, 0, 0, 255), link_ratio=0.075)
    return img.resize((px, px), Image.LANCZOS)


if __name__ == "__main__":
    app_icon().save(ICONS / "source.png")
    tray_icon().save(ICONS / "tray.png")
    print("wrote", ICONS / "source.png", "and", ICONS / "tray.png")
