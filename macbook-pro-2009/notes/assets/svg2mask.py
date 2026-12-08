#!/usr/bin/env python3
"""Rasterize a Pixelarticons SVG into a 24 x 24 mask (row-major bytes, 0 or 255).

    python3 svg2mask.py ICON.svg > ICON.mask

Pixelarticons paths are axis-aligned on the 24 px grid (M/H/V/L/Z, absolute and relative),
so a pixel is ink when its centre is inside the paths (nonzero winding).
"""
import re
import sys


def polygons(d):
    polys, poly = [], []
    x = y = sx = sy = 0.0
    tokens = re.findall(r"[MmHhVvLlZz]|-?\d*\.?\d+", d)
    i, cmd = 0, None
    while i < len(tokens):
        if tokens[i].isalpha():
            cmd = tokens[i]
            i += 1
            if cmd in "Zz":
                if poly:
                    polys.append(poly)
                poly = []
                x, y = sx, sy
                continue
        n = 2 if cmd in "MmLl" else 1
        args = [float(t) for t in tokens[i:i + n]]
        i += n
        rel = cmd.islower()
        if cmd in "Mm":
            if poly:
                polys.append(poly)
            x, y = (x + args[0], y + args[1]) if rel else args
            sx, sy = x, y
            poly = [(x, y)]
            cmd = "l" if rel else "L"  # further pairs are line-tos
            continue
        if cmd in "Ll":
            x, y = (x + args[0], y + args[1]) if rel else args
        elif cmd in "Hh":
            x = x + args[0] if rel else args[0]
        elif cmd in "Vv":
            y = y + args[0] if rel else args[0]
        poly.append((x, y))
    if poly:
        polys.append(poly)
    return polys


def winding(polys, px, py):
    w = 0
    for poly in polys:
        for (x0, y0), (x1, y1) in zip(poly, poly[1:] + poly[:1]):
            if (y0 <= py) != (y1 <= py):
                x = x0 + (py - y0) * (x1 - x0) / (y1 - y0)
                if x > px:
                    w += 1 if y1 > y0 else -1
    return w


def mask(path):
    svg = open(path).read()
    polys = [p for d in re.findall(r'\sd="([^"]*)"', svg) for p in polygons(d)]
    return bytes(255 if winding(polys, x + 0.5, y + 0.5) else 0 for y in range(24) for x in range(24))


if __name__ == "__main__":
    sys.stdout.buffer.write(mask(sys.argv[1]))
