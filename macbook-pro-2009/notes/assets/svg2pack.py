#!/usr/bin/env python3
"""Pack every Pixelarticons SVG in a folder into icons.bin and icons.names, for icons by name.

    python3 svg2pack.py PIXELARTICONS/svg

icons.names lists the names (file name without .svg), one per line, sorted bytewise; icons.bin
holds their masks in the same order, 72 bytes each: 24 rows of 24 bits, most significant first.
"""
import os
import sys

from svg2mask import mask

src = sys.argv[1]
names = sorted(f[:-4] for f in os.listdir(src) if f.endswith(".svg"))
here = os.path.dirname(os.path.abspath(__file__))
with open(os.path.join(here, "icons.bin"), "wb") as out:
    for name in names:
        m = mask(os.path.join(src, name + ".svg"))
        out.write(bytes(
            sum(128 >> b for b in range(8) if m[i + b]) for i in range(0, 576, 8)
        ))
with open(os.path.join(here, "icons.names"), "w") as out:
    out.write("".join(n + "\n" for n in names))
print(f"packed {len(names)} icons")
