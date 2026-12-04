#!/usr/bin/env python3
"""Export the makerspace board from the prototype into data/board.tsv (gitignored).

Usage: tools/export.py [PROTOTYPE_DIR]   (default: ~/SCRIPTS/157_workshop_overview)

Uses the prototype's own merge (readings + hand overrides + enrichment), so
whatever its board page shows is what the iPad shows. Format, tab-separated:
  U  column  unit_id  cabinet|other  rows  cols  note
  C  unit_id  row  col  rowspan  colspan  color  label  english  syn1|syn2|…
  I  width  height                      (only with a wall photo)
  P  unit_id  x  y  w  h                 drawer grid of a cabinet in that photo, pixels

The wall photo (the prototype's 4_wall.py, data/wall/) goes to data/wall.rgb
(gitignored): raw RGB, scaled to fit the big wall's area on the iPad.
"""

import sys
from pathlib import Path

proto = Path(sys.argv[1] if len(sys.argv) > 1 else Path.home() / "SCRIPTS/157_workshop_overview").resolve()
sys.path.insert(0, str(proto))
from board import merged_board  # noqa: E402

data = Path(__file__).resolve().parent.parent / "data"
out = data / "board.tsv"
rgb = data / "wall.rgb"
WALL_BOX = (544, 646)  # the big wall's area in app.rs (browsing mode), pixels


def clean(s: str) -> str:
    return " ".join(str(s).replace("\t", " ").split())


b = merged_board()
lines = []
units = set()
for col in b["cabinets"]["columns"]:
    for u in col["units"]:
        units.add(u["id"])
        lines.append("\t".join(["U", col["id"], u["id"], u["kind"], str(u["rows"]), str(u["cols"]), clean(u.get("note", ""))]))
cells = sorted(b["cells"].values(), key=lambda c: (c["cabinet"], c["row"], c["col"]))
n = 0
for c in cells:
    if c["cabinet"] not in units:
        continue
    syn = "|".join(clean(s) for s in c.get("synonyms") or [] if clean(s))
    lines.append("\t".join(["C", c["cabinet"], str(c["row"]), str(c["col"]), str(c["rowspan"]), str(c["colspan"]),
                            c.get("label_color") or "none", clean(c["label"]), clean(c.get("en") or ""), syn]))
    n += 1

wall_json = proto / "data" / "wall" / "wall.json"
rgb.unlink(missing_ok=True)
if wall_json.exists():
    import json
    from PIL import Image

    wall = json.loads(wall_json.read_text())
    im = Image.open(wall_json.parent / wall["image"]).convert("RGB")
    k = min(WALL_BOX[0] / im.width, WALL_BOX[1] / im.height)
    im = im.resize((round(im.width * k), round(im.height * k)), Image.LANCZOS)
    rgb.write_bytes(im.tobytes())
    lines.append(f"I\t{im.width}\t{im.height}")
    for uid, u in wall["units"].items():
        if uid in units:
            lines.append("\t".join(["P", uid] + [f"{v * k:.1f}" for v in u["rect"]]))
    cabinets = {u["id"] for col in b["cabinets"]["columns"] for u in col["units"]
                if u["kind"] == "cabinet" and u["rows"] > 0 and u["cols"] > 0}
    unplaced = sorted(cabinets - set(wall["units"]))
    print(f"{rgb}: wall photo {im.width}x{im.height}, {len(cabinets) - len(unplaced)}/{len(cabinets)} cabinets placed")
    if unplaced:
        print(f"  not on the photo: {', '.join(unplaced)} -> the iPad keeps the drawn wall until all are (4_wall.py)")

out.parent.mkdir(exist_ok=True)
out.write_text("\n".join(lines) + "\n")
print(f"{out}: {len(units)} units, {n} drawers")
