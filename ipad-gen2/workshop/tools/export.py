#!/usr/bin/env python3
"""Export the makerspace board from the prototype into data/board.tsv (gitignored).

Usage: tools/export.py [PROTOTYPE_DIR]   (default: ~/SCRIPTS/157_workshop_overview)

Uses the prototype's own merge (readings + hand overrides + enrichment), so
whatever its board page shows is what the iPad shows. Format, tab-separated:
  U  column  unit_id  cabinet|other  rows  cols  note
  C  unit_id  row  col  rowspan  colspan  color  label  english  syn1|syn2|…
"""

import sys
from pathlib import Path

proto = Path(sys.argv[1] if len(sys.argv) > 1 else Path.home() / "SCRIPTS/157_workshop_overview").resolve()
sys.path.insert(0, str(proto))
from board import merged_board  # noqa: E402

out = Path(__file__).resolve().parent.parent / "data" / "board.tsv"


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
out.parent.mkdir(exist_ok=True)
out.write_text("\n".join(lines) + "\n")
print(f"{out}: {len(units)} units, {n} drawers")
