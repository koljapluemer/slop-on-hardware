#!/usr/bin/env python3
"""One-off: old J2 decks and review logs in ~/vault/flashcards -> theadoc-core cards and learning events.

  .venv/bin/python scripts/migrate-cards.py              dry run, phone attached (counts only)
  .venv/bin/python scripts/migrate-cards.py --apply      convert
  .venv/bin/python scripts/migrate-cards.py --no-phone   dry run without the phone

Run it right after a normal sync with the old sync.py, so the phone's log and the PC's copy match:
it refuses otherwise. It
  1. writes each card of flashcards/decks/*.json as cards/<uuid>.json, tagged with its deck's
     name (the UUID comes from the old 8-character id, so a rerun gives the same files); the
     decks' `native` and `accent` go to flashcards/j2.json
  2. rewrites the logs with the new card ids: logs/j2.jsonl becomes flashcards/j2.jsonl, the
     phone gets the same file, and every review line of every log becomes learningEvents/<uuid>.json
     (source `<log name>/cards`)
     (reviews dated before 2025 are dropped)
  3. removes flashcards/decks and flashcards/logs.
The next sync.py run then pushes the new decks. --apply needs the phone: its log must get the
new ids too, or its review history would point at cards it no longer has.
Prints counts only, never card text.
"""
import argparse, hashlib, json, os, shutil, sys
sys.path.insert(0, os.path.dirname(__file__))
from sync import DEVICE, DEVICE_LOG, is_record, phone_events, write_atomic, write_events


def uuid_for(text):
    b = bytearray(hashlib.sha256(text.encode()).digest()[:16])
    b[6] = b[6] & 0x0F | 0x40
    b[8] = b[8] & 0x3F | 0x80
    h = b.hex()
    return f"{h[:8]}-{h[8:12]}-{h[12:16]}-{h[16:20]}-{h[20:]}"


def convert_decks(old):
    """(cards, looks, ids): new card records, deck looks by tag, old id -> UUID."""
    cards, looks, ids = [], {}, {}
    ddir = os.path.join(old, "decks")
    for n in sorted(os.listdir(ddir)):
        if not is_record(n):
            continue
        d = json.load(open(os.path.join(ddir, n), encoding="utf-8"))
        tag = d["name"]
        look = {k: d[k] for k in ("native", "accent") if isinstance(d.get(k), str)}
        if look:
            looks[tag] = look
        for i, c in enumerate(d["cards"]):
            old_id = c.get("id")
            id = uuid_for("j2-card:" + old_id) if old_id else uuid_for(f"j2-unsynced:{n}:{i}:{c['front']}")
            if old_id:
                ids[old_id] = id
            card = {"kind": "card", "id": id, "front": c["front"], "back": c["back"], "tags": [tag]}
            if c.get("suspended") is True:
                card["suspended"] = True
            cards.append(card)
    return cards, looks, ids


def convert_log(data, ids):
    """The log with card ids replaced; lines for unknown cards and torn lines are kept as they are."""
    out = []
    for line in data.split(b"\n"):
        try:
            e = json.loads(line)
            if isinstance(e, dict) and e.get("card") in ids:
                e["card"] = ids[e["card"]]
                line = json.dumps(e, separators=(",", ":"), ensure_ascii=False).encode()
        except ValueError:
            pass
        out.append(line)
    return b"\n".join(out)


def migrate(vault, phone=None, apply=False):
    old = os.path.join(vault, "flashcards")
    if not os.path.isdir(os.path.join(old, "decks")):
        sys.exit("migrate-cards: no flashcards/decks in the vault (already migrated?)")
    cards, looks, ids = convert_decks(old)
    ldir = os.path.join(old, "logs")
    logs = {n: open(os.path.join(ldir, n), "rb").read() for n in sorted(os.listdir(ldir))
            if n.endswith(".jsonl") and not n.startswith(".")} if os.path.isdir(ldir) else {}
    own = logs.get(DEVICE_LOG, b"")
    if phone is not None:
        on_phone = phone.pull(f"logs/{DEVICE_LOG}") or b""
        if on_phone[: on_phone.rfind(b"\n") + 1] != own[: own.rfind(b"\n") + 1]:
            sys.exit("migrate-cards: the phone's log and the PC's copy differ; run the old sync.py first")
    converted = {n: convert_log(data, ids) for n, data in logs.items()}
    records, dropped = [], 0
    for n, data in converted.items():
        r, d = phone_events(data, source=n[:-len(".jsonl")] + "/cards")
        records += r
        dropped += d
    existing = os.listdir(os.path.join(vault, "cards")) if os.path.isdir(os.path.join(vault, "cards")) else []
    counts = {
        "cards": len(cards),
        "suspended": sum(1 for c in cards if c.get("suspended")),
        "decks (tags)": len({c["tags"][0] for c in cards}),
        "cards already in vault/cards": sum(1 for c in cards if c["id"] + ".json" in existing),
        "logs": len(logs),
        "reviews": len(records),
        "log lines dropped (not a review, before 2025, or unknown card)": dropped,
    }
    if apply:
        cdir = os.path.join(vault, "cards")
        os.makedirs(cdir, exist_ok=True)
        for c in cards:
            write_atomic(os.path.join(cdir, c["id"] + ".json"), json.dumps(c, indent=2, ensure_ascii=False) + "\n")
        looks_path = os.path.join(old, f"{DEVICE}.json")
        current = json.load(open(looks_path, encoding="utf-8")) if os.path.exists(looks_path) else {}
        write_atomic(looks_path, json.dumps({**looks, **current}, indent=2, ensure_ascii=False) + "\n")
        counts["reviews written"] = write_events(vault, records)
        phone.push(f"logs/{DEVICE_LOG}", converted.get(DEVICE_LOG, b""))
        write_atomic(os.path.join(old, DEVICE_LOG), converted.get(DEVICE_LOG, b""))
        shutil.rmtree(os.path.join(old, "decks"))
        if os.path.isdir(ldir):
            shutil.rmtree(ldir)
    return counts


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("--vault", default=os.path.expanduser("~/vault"))
    ap.add_argument("--port", default="/dev/ttyACM0")
    ap.add_argument("--apply", action="store_true")
    ap.add_argument("--no-phone", action="store_true")
    a = ap.parse_args()
    if a.apply and a.no_phone:
        sys.exit("migrate-cards: --apply needs the phone attached")
    phone = None
    if not a.no_phone:
        from sync import SerialPhone
        phone = SerialPhone(a.port)
    for what, n in migrate(a.vault, phone, a.apply).items():
        print(f"{n:7}  {what}")
    print("converted; now run sync.py." if a.apply else "dry run: nothing changed; add --apply to convert.")


if __name__ == "__main__":
    main()
