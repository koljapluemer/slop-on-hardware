#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.11"
# ///
"""One-off: turn vault/notes/*.md into theadoc-core notes, vault/notes/<uuid>.json.

    uv run tools/migrate-notes.py [VAULT]           dry run (default VAULT: ~/vault)
    uv run tools/migrate-notes.py [VAULT] --apply   convert

Each `NAME.md` becomes `<uuid>.json` = {"kind": "note", "id": uuid, "text": <the file>}, with the
file's mtime kept so the list order stays. The UUID is derived from NAME, so a rerun after an
interruption writes the same files. A Syncthing conflict copy `NAME.sync-conflict-X.md` becomes
`<uuid of NAME>.sync-conflict-X.json`, still a conflict copy of the same note. The .md file is
removed only after its JSON file is written. Prints counts only, never note text or names.
"""
import hashlib
import json
import os
import re
import sys
from pathlib import Path

CONFLICT = ".sync-conflict-"


def uuid_for(name):
    """A UUIDv4-shaped id taken from sha256 of the old file name."""
    b = bytearray(hashlib.sha256(("notes-md:" + name).encode()).digest()[:16])
    b[6] = b[6] & 0x0F | 0x40
    b[8] = b[8] & 0x3F | 0x80
    h = b.hex()
    return f"{h[:8]}-{h[8:12]}-{h[12:16]}-{h[16:20]}-{h[20:]}"


def plan(notes):
    """[(source .md, target .json, note value)] for every visible .md file in `notes`."""
    out = []
    for path in sorted(notes.iterdir()):
        name = path.name
        if name.startswith(".") or not name.endswith(".md") or not path.is_file():
            continue
        stem = name[:-len(".md")]
        base, sep, tail = stem.partition(CONFLICT)
        id = uuid_for(base)
        target = notes / (f"{id}{CONFLICT}{tail}.json" if sep else f"{id}.json")
        text = path.read_text(encoding="utf-8")
        out.append((path, target, {"kind": "note", "id": id, "text": text}))
    return out


def write(source, target, value):
    tmp = target.with_name("." + target.name + ".tmp")
    with open(tmp, "w", encoding="utf-8") as f:
        f.write(json.dumps(value, indent=2, ensure_ascii=False) + "\n")
        f.flush()
        os.fsync(f.fileno())
    st = source.stat()
    os.utime(tmp, ns=(st.st_atime_ns, st.st_mtime_ns))
    os.replace(tmp, target)
    source.unlink()


def migrate(vault, apply):
    notes = Path(vault) / "notes"
    if not notes.is_dir():
        raise SystemExit("no notes folder in the vault")
    steps = plan(notes)
    clashes = [t for _, t, _ in steps if t.exists()]
    old_ids = {s.name[:-len(".md")] for s, _, _ in steps if CONFLICT not in s.name}
    linking = sum(1 for _, _, v in steps
                  if any(i in old_ids for i in re.findall(r"\b\d{12}(?:-\d+)?\b", v["text"])))
    counts = {
        "notes": sum(1 for s, _, _ in steps if CONFLICT not in s.name),
        "conflict copies": sum(1 for s, _, _ in steps if CONFLICT in s.name),
        "already present (overwritten with the same content)": len(clashes),
        "notes mentioning an old note id (links stay as text)": linking,
        "json notes already there": sum(1 for p in notes.glob("*.json") if not p.name.startswith(".")),
    }
    if apply:
        for source, target, value in steps:
            write(source, target, value)
    return counts


def main(argv):
    apply = "--apply" in argv
    args = [a for a in argv if a != "--apply"]
    vault = Path(args[0]).expanduser() if args else Path.home() / "vault"
    counts = migrate(vault, apply)
    for what, n in counts.items():
        print(f"{n:6}  {what}")
    print("converted." if apply else "dry run: nothing changed; add --apply to convert.")


if __name__ == "__main__":
    main(sys.argv[1:])
