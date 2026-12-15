#!/usr/bin/env python3
"""Regenerate assets/quack.ico and assets/quack-icon-64.rgba from brand/logo/quack-mark.svg.

Needs ImageMagick (`convert`) and Pillow. Run from anywhere:
    python3 crates/quack-overlay/assets/make_icon.py
The .ico is embedded in quack-overlay.exe by build.rs; the .rgba (64x64, straight
RGBA bytes) is the window icon on every platform.
"""
import io, pathlib, struct, subprocess
from PIL import Image

here = pathlib.Path(__file__).resolve().parent
svg = here.parents[2] / "brand" / "logo" / "quack-mark.svg"
SIZES = [16, 24, 32, 48, 64, 256]


def render(n):
    png = subprocess.run(
        ["convert", "-background", "none", "-density", str(max(96, n * 6)), str(svg), "-resize", f"{n}x{n}", "-depth", "8", "PNG32:-"],
        check=True, capture_output=True,
    ).stdout
    return Image.open(io.BytesIO(png)).convert("RGBA")


images = {n: render(n) for n in SIZES}
blobs = []
for n in SIZES:
    buf = io.BytesIO()
    images[n].save(buf, "PNG", optimize=True)
    blobs.append(buf.getvalue())
out = struct.pack("<HHH", 0, 1, len(SIZES))
offset = 6 + 16 * len(SIZES)
for n, blob in zip(SIZES, blobs):
    out += struct.pack("<BBBBHHII", n % 256, n % 256, 0, 0, 1, 32, len(blob), offset)
    offset += len(blob)
(here / "quack.ico").write_bytes(out + b"".join(blobs))
(here / "quack-icon-64.rgba").write_bytes(images[64].tobytes())
print("wrote quack.ico", sum(len(b) for b in blobs) + 6 + 16 * len(SIZES), "bytes")
