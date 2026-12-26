#!/usr/bin/env python3
"""Draw the app's icon: a page linked to a card with its green source bar.

Needs Pillow. The results are kept in the repository, so this only has to run
again to change the icon.
"""
import pathlib
from PIL import Image, ImageDraw

BIG = 1024
TEAL, WHITE, GREEN, LINE = (0, 110, 120), (255, 255, 255), (38, 201, 64), (150, 196, 200)
folder = pathlib.Path(__file__).parent.parent / "crates/app/assets"


def draw(small):
    im = Image.new("RGBA", (BIG, BIG))
    d = ImageDraw.Draw(im)
    d.rounded_rectangle((24, 24, 1000, 1000), 200, fill=TEAL)
    # Fine lines would only blur the smallest sizes.
    if not small:
        d.rounded_rectangle((150, 170, 470, 854), 36, fill=LINE)
        for y in range(260, 800, 105):
            d.rounded_rectangle((205, y, 415, y + 36), 18, fill=TEAL)
    x0, y0, x1, y1 = (170, 230, 854, 794) if small else (360, 330, 874, 694)
    bar = 210 if small else 150
    d.rounded_rectangle((x0, y0, x1, y1), 44, fill=WHITE)
    d.rounded_rectangle((x0, y0, x0 + bar, y1), 44, fill=GREEN)
    d.rectangle((x0 + bar - 50, y0, x0 + bar, y1), fill=GREEN)
    cx, cy, k = x0 + bar / 2 - 4, (y0 + y1) / 2, 62 if small else 46
    d.polygon([(cx - k, cy), (cx + k * 0.8, cy - k * 1.3), (cx + k * 0.8, cy + k * 1.3)], fill=WHITE)
    rows = 2 if small else 3
    thick = 80 if small else 40
    gap = (y1 - y0) / (rows + 1)
    for i in range(rows):
        y = y0 + gap * (i + 1) - thick / 2
        end = x1 - (190 if i == rows - 1 else 70)
        d.rounded_rectangle((x0 + bar + 60, y, end, y + thick), thick / 2, fill=TEAL)
    return im


sizes = [16, 20, 24, 32, 40, 48, 64, 128, 256]
pictures = [draw(s < 40).resize((s, s), Image.LANCZOS) for s in sizes]
pictures[-1].save(folder / "icon.png", optimize=True)
pictures[-1].save(folder / "icon.ico", sizes=[(s, s) for s in sizes], append_images=pictures[:-1])
