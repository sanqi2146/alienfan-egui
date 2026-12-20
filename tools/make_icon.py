# -*- coding: utf-8 -*-
"""Build the app icon: a clean vector redraw of the Dell G-series emblem.

The G is reconstructed geometrically (no photo tracing / no perspective skew):
  * outer left side = semicircle, stroke thickness t
  * top bar, bottom bar
  * inward crossbar on the right + lower-right block
Colours: dark-grey rounded square background, purple G (#A868FF).
Outputs:
  assets/icon.png      512x512 master
  assets/icon.ico      multi-size Windows icon (16..256)
  assets/icon_128.rgba raw RGBA for egui::IconData (no runtime decoder)
"""
import os
from PIL import Image, ImageDraw

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
OUT_DIR = os.path.join(ROOT, "assets")

BG_TOP = (48, 50, 57, 255)
BG_BOTTOM = (32, 34, 39, 255)
BORDER = (66, 69, 78, 255)
PURPLE = (168, 104, 255, 255)   # #A868FF

MASTER = 512
SS = 1024                     # pixels per emblem height unit (supersampling)

# Emblem geometry in units of height H=1.0 (width = 1.6H)
W = 1.6
T = 0.26                        # stroke thickness
MID_TOP, MID_BOT = 0.37, 0.60   # inner crossbar vertical range
MID_LEFT = 0.90                 # crossbar starts here (points left)
BLOCK_LEFT = 1.33               # lower-right block left edge
GAP_CORNER = 0.065              # outer right corner radius
BAR_CORNER = 0.035              # inner crossbar corner radius


def _s(v):
    return int(round(v * SS))


def emblem_mask(target_w: int, target_h: int) -> Image.Image:
    """Return an antialiased alpha mask of the redrawn G at target size."""
    cw, ch = _s(W), _s(1.0)
    canvas = Image.new("L", (cw, ch), 0)

    # Left semicircular stroke: outer circle minus inner circle, clipped to x<=0.5
    ring = Image.new("L", (cw, ch), 0)
    d = ImageDraw.Draw(ring)
    d.ellipse((_s(0), _s(0), _s(1.0), _s(1.0)), fill=255)
    d.ellipse((_s(T), _s(T), _s(1.0 - T), _s(1.0 - T)), fill=0)
    half = Image.new("L", (cw, ch), 0)
    ImageDraw.Draw(half).rectangle((0, 0, _s(0.5), ch), fill=255)
    # ring AND half
    ring = Image.composite(ring, Image.new("L", (cw, ch), 0), half)
    canvas = Image.composite(ring, canvas, ring)

    def add_round_rect(x0, y0, x1, y1, r_tl, r_tr, r_br, r_bl):
        """Union a rounded rectangle (individual corner radii) into canvas."""
        layer = Image.new("L", (cw, ch), 0)
        dr = ImageDraw.Draw(layer)
        rr = max(r_tl, r_tr, r_br, r_bl)
        # draw four corners as pieslices + central cross
        if rr > 0:
            dr.rectangle((_s(x0 + r_tl), _s(y0), _s(x1 - r_tr), _s(y0 + max(r_tl, r_tr))), fill=255)
            dr.rectangle((_s(x0 + r_bl), _s(y1 - max(r_bl, r_br)), _s(x1 - r_br), _s(y1)), fill=255)
            dr.rectangle((_s(x0), _s(y0 + r_tl), _s(x0 + max(r_tl, r_bl)), _s(y1 - r_bl)), fill=255)
            dr.rectangle((_s(x1 - max(r_tr, r_br)), _s(y0 + r_tr), _s(x1), _s(y1 - r_br)), fill=255)
            dr.rectangle((_s(x0 + r_tl), _s(y0 + r_tl), _s(x1 - r_tr), _s(y1 - r_br)), fill=255)
            # corner circles
            for cx, cy, r in [(_s(x0 + r_tl), _s(y0 + r_tl), _s(r_tl)),
                              (_s(x1 - r_tr), _s(y0 + r_tr), _s(r_tr)),
                              (_s(x1 - r_br), _s(y1 - r_br), _s(r_br)),
                              (_s(x0 + r_bl), _s(y1 - r_bl), _s(r_bl))]:
                if r > 0:
                    dr.ellipse((cx - r, cy - r, cx + r, cy + r), fill=255)
        else:
            dr.rectangle((_s(x0), _s(y0), _s(x1), _s(y1)), fill=255)
        nonlocal canvas
        canvas = Image.composite(layer, canvas, layer)

    # Top bar: square where it meets the left arc, rounded right end.
    add_round_rect(0.5, 0.0, W, T, 0, GAP_CORNER, BAR_CORNER, 0)
    # Bottom bar: square at left, rounded bottom-right.
    add_round_rect(0.5, 1.0 - T, W, 1.0, 0, 0, GAP_CORNER, 0)
    # Inner crossbar: rounded left end.
    add_round_rect(MID_LEFT, MID_TOP, W, MID_BOT, BAR_CORNER, BAR_CORNER, BAR_CORNER, BAR_CORNER)
    # Lower-right block joining crossbar to the bottom bar.
    add_round_rect(BLOCK_LEFT, MID_TOP, W, 1.0, 0, BAR_CORNER, GAP_CORNER, 0)

    canvas = canvas.resize((target_w, target_h), Image.LANCZOS)
    return canvas


def rounded_bg(size: int) -> Image.Image:
    grad = Image.new("RGBA", (1, size), (0, 0, 0, 0))
    px = grad.load()
    for y in range(size):
        t = y / (size - 1)
        px[0, y] = tuple(int(BG_TOP[i] * (1 - t) + BG_BOTTOM[i] * t) for i in range(3)) + (255,)
    grad = grad.resize((size, size))
    mask = Image.new("L", (size, size), 0)
    d = ImageDraw.Draw(mask)
    radius = int(size * 0.18)
    d.rounded_rectangle((0, 0, size - 1, size - 1), radius=radius, fill=255)
    out = Image.new("RGBA", (size, size), (0, 0, 0, 0))
    out.paste(grad, (0, 0), mask)
    bd = ImageDraw.Draw(out)
    bw = max(2, size // 256)
    bd.rounded_rectangle((bw // 2, bw // 2, size - 1 - bw // 2, size - 1 - bw // 2),
                         radius=radius - bw // 2, outline=BORDER, width=bw)
    return out


def main() -> None:
    os.makedirs(OUT_DIR, exist_ok=True)
    bg = rounded_bg(MASTER)

    target_w = int(MASTER * 0.80)
    target_h = round(target_w / W)
    m = emblem_mask(target_w, target_h)
    layer = Image.new("RGBA", (target_w, target_h), PURPLE)
    x = (MASTER - target_w) // 2
    y = (MASTER - target_h) // 2
    bg.paste(layer, (x, y), m)

    bg.save(os.path.join(OUT_DIR, "icon.png"))
    sizes = [16, 24, 32, 48, 64, 128, 256]
    bg.save(os.path.join(OUT_DIR, "icon.ico"), format="ICO", sizes=[(s, s) for s in sizes])
    small = bg.resize((128, 128), Image.LANCZOS)
    with open(os.path.join(OUT_DIR, "icon_128.rgba"), "wb") as f:
        f.write(small.tobytes())
    print("wrote assets/icon.png, assets/icon.ico, assets/icon_128.rgba")


if __name__ == "__main__":
    main()
