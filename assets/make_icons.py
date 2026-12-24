"""Draws the tray icons. Run from the repo root: python assets/make_icons.py assets

Needs: pip install cairocffi pillow
"""
import sys, cairocffi as cairo
from PIL import Image
SIZES = [16, 20, 24, 32, 48, 256]
COLORS = {"on": (0x2F/255, 0x6F/255, 0xED/255), "off": (0x8A/255, 0x8F/255, 0x98/255)}

def rrect(c, x, y, w, h, r):
    c.new_sub_path()
    c.arc(x + w - r, y + r, r, -1.5708, 0); c.arc(x + w - r, y + h - r, r, 0, 1.5708)
    c.arc(x + r, y + h - r, r, 1.5708, 3.1416); c.arc(x + r, y + r, r, 3.1416, 4.7124)
    c.close_path()

def draw(size, color):
    surf = cairo.ImageSurface(cairo.FORMAT_ARGB32, size, size)
    c = cairo.Context(surf)
    c.scale(size / 16, size / 16)  # design on a 16-unit grid
    rrect(c, 0.5, 0.5, 15, 15, 3.2); c.set_source_rgb(*color); c.fill()
    c.set_source_rgb(1, 1, 1)
    # two shelf boards
    for y in (7, 12.5):
        c.rectangle(2.5, y, 11, 1.25); c.fill()
    # items on the shelves: books and a box
    c.set_source_rgba(1, 1, 1, 0.92)
    for x, top, w, base in [(3.5, 3, 1.6, 7), (5.6, 3.8, 1.6, 7), (8.6, 4.6, 3.2, 7),
                            (3.5, 9.3, 3.0, 12.5), (7.4, 8.6, 1.6, 12.5), (9.5, 9.6, 2.3, 12.5)]:
        c.rectangle(x, top, w, base - top); c.fill()
    return Image.frombuffer("RGBA", (size, size), bytes(surf.get_data()), "raw", "BGRA", 0, 1)

for name, color in COLORS.items():
    imgs = [draw(s, color) for s in SIZES]
    imgs[-1].save(f"{sys.argv[1]}/shelves-{name}.ico", format="ICO",
                  sizes=[(s, s) for s in SIZES], append_images=imgs[:-1])
