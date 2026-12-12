"""Draws the YOMDE icon: a page with a tag tied to it. Writes every size the exe, the package and
Linux need. Drawn at eight times the size and scaled down for clean edges.

Run from the repository root: python tools/generate-icon.py
"""
import os

from PIL import Image, ImageDraw

ASSETS = os.path.join(os.path.dirname(__file__), "..", "assets")
S = 8
PAGE = (250, 250, 247, 255)
INK = (28, 30, 36, 255)
TAG = (232, 89, 12, 255)


def draw(size):
    n = size * S
    img = Image.new("RGBA", (n, n), (0, 0, 0, 0))
    d = ImageDraw.Draw(img)
    u = n / 32
    stroke = max(int(u * (1.6 if size > 32 else 2.2)), S)
    fold = 8 * u
    x0, y0, x1, y1 = 6 * u, 2.5 * u, 24 * u, 29.5 * u
    outline = [(x0, y0), (x1 - fold, y0), (x1, y0 + fold), (x1, y1), (x0, y1)]
    d.polygon(outline, fill=PAGE)
    d.line(outline + [outline[0]], fill=INK, width=stroke, joint="curve")
    d.line([(x1 - fold, y0), (x1 - fold, y0 + fold), (x1, y0 + fold)], fill=INK, width=stroke, joint="curve")
    if size > 32:
        for i, w in enumerate((10, 8, 10)):
            y = (12 + i * 4) * u
            d.line([(x0 + 3.5 * u, y), (x0 + (3.5 + w) * u, y)], fill=INK, width=stroke)
    # The tag: a pointed label over the lower right corner.
    tx, ty, th, tw = 15 * u, 19 * u, 9 * u, 15 * u
    tag = [(tx, ty + th / 2), (tx + 4 * u, ty), (tx + tw, ty), (tx + tw, ty + th), (tx + 4 * u, ty + th)]
    d.polygon(tag, fill=TAG)
    d.line(tag + [tag[0]], fill=INK, width=stroke, joint="curve")
    r = 1.3 * u
    cx, cy = tx + 4.5 * u, ty + th / 2
    d.ellipse([cx - r, cy - r, cx + r, cy + r], fill=PAGE, outline=INK, width=max(stroke // 2, S))
    return img.resize((size, size), Image.LANCZOS)


def main():
    os.makedirs(ASSETS, exist_ok=True)
    draw(256).save(os.path.join(ASSETS, "icon-256.png"))
    sizes = [16, 24, 32, 48, 64, 128, 256]
    draw(256).save(os.path.join(ASSETS, "yomde.ico"), sizes=[(s, s) for s in sizes], append_images=[draw(s) for s in sizes])
    pkg = os.path.join(os.path.dirname(__file__), "..", "packaging", "Assets")
    os.makedirs(pkg, exist_ok=True)
    for name, size in (("Square44x44Logo.png", 44), ("Square150x150Logo.png", 150), ("StoreLogo.png", 50)):
        draw(size).save(os.path.join(pkg, name))


if __name__ == "__main__":
    main()
