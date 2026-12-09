#!/usr/bin/env python3
"""Sync flashcards between the PC (~/vault/flashcards) and the phone's SD card over USB serial.

  .venv/bin/python scripts/sync.py            # check decks, pull the phone's log, push decks/fonts/logs
  .venv/bin/python scripts/sync.py --check    # only check the decks (no phone needed)

The PC owns the decks (decks/*.json, edit them by hand); the phone owns its review
log (logs/j2.jsonl). Format: ~/vault/flashcards/README.md. Steps:
  1. check the decks; give new cards an ID (rewrites that deck file)
  2. copy the phone's logs/j2.jsonl to the PC (it only ever grows), or the PC's copy to
     the phone if the phone is behind (fresh SD card)
  3. subset the CJK fonts to the decks' characters
  4. push changed decks, fonts and the other devices' logs; remove the ones deleted on the PC
  5. set the phone's clock; reboot it if the app is running (it reads decks at startup).
     In charger mode it stays put: the new decks load when you start the app.
(Needs fonttools + pyserial: python3 -m venv .venv && .venv/bin/pip install fonttools pyserial)
"""
import argparse, hashlib, json, os, re, secrets, subprocess, sys, tempfile, time
sys.path.insert(0, os.path.dirname(__file__))
from fontTools.ttLib import TTFont, TTCollection

REPO = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
PHONE = "/mnt/sd/flashcards"
DEVICE_LOG = "j2.jsonl"
CJK_SRC = "/usr/share/fonts/opentype/noto/NotoSansCJK-{}.ttc"  # face 2 = SC
CJK_OUT = {"Regular": "NotoSansSC-Regular.otf", "Bold": "NotoSansSC-Bold.otf"}
ID_RE = re.compile(r"^[a-z0-9]{8}$")


def die(msg):
    sys.exit(f"sync: {msg}")


def is_arabic(c):
    o = ord(c)
    return 0x0600 <= o <= 0x06FF or 0xFB50 <= o <= 0xFDFF or 0xFE70 <= o <= 0xFEFF


def is_cjk(c):
    return ord(c) >= 0x2E80


def deck_json(d):
    """Deck file layout: header fields indented, one card per line (readable diffs)."""
    head = {k: v for k, v in d.items() if k != "cards"}
    lines = ",\n".join("    " + json.dumps(c, ensure_ascii=False) for c in d["cards"])
    head_s = json.dumps(head, ensure_ascii=False, indent=2)
    body = (head_s[:-2] + ",\n" if head else "{\n") + '  "cards": [\n' + lines + "\n  ]\n}\n"
    assert json.loads(body) == d
    return body


def write_atomic(path, text):
    d, n = os.path.split(path)
    tmp = os.path.join(d, f".{n}.tmp")
    with open(tmp, "w", encoding="utf-8") as f:
        f.write(text)
    os.replace(tmp, path)


# ---- 1. check -----------------------------------------------------------------
def check_decks(vault):
    ddir = os.path.join(vault, "decks")
    names = sorted(n for n in os.listdir(ddir) if n.endswith(".json") and not n.startswith("."))
    if not names:
        die(f"no decks in {ddir}")
    # glyph coverage, the same way the phone picks a face (gfx.rs `face`)
    latin = TTFont(os.path.join(REPO, "init/assets/fonts/NotoSans-Regular.ttf")).getBestCmap()
    arabic = TTFont(os.path.join(REPO, "init/assets/fonts/NotoNaskhArabic-Regular.ttf")).getBestCmap()
    cjk = TTCollection(CJK_SRC.format("Regular")).fonts[2].getBestCmap()

    def drawable(c):
        o = ord(c)
        if c.isspace():
            return True
        if is_arabic(c):
            return o in arabic
        return o in latin or o in cjk

    decks, errors, seen = {}, [], {}
    for n in names:
        path = os.path.join(ddir, n)
        try:
            d = json.load(open(path, encoding="utf-8"))
        except (ValueError, OSError) as e:
            errors.append(f"{n}: not valid JSON: {e}")
            continue
        if not isinstance(d, dict) or not isinstance(d.get("name"), str) or not isinstance(d.get("cards"), list):
            errors.append(f"{n}: needs an object with \"name\" (text) and \"cards\" (list)")
            continue
        for k in ("native", "accent"):
            if k in d and not isinstance(d[k], str):
                errors.append(f"{n}: \"{k}\" must be text")
        if isinstance(d.get("accent"), str) and not re.fullmatch(r"#[0-9A-Fa-f]{6}", d["accent"]):
            errors.append(f"{n}: accent {d['accent']!r} is not #RRGGBB")
        texts = [("name", d["name"]), ("native", d.get("native", ""))]
        for i, c in enumerate(d["cards"]):
            where = f"{n} card {i + 1}"
            if not isinstance(c, dict):
                errors.append(f"{where}: not an object")
                continue
            for k in ("front", "back"):
                if not isinstance(c.get(k), str) or not c[k].strip():
                    errors.append(f"{where}: \"{k}\" missing or empty")
            if "id" in c:
                if not isinstance(c["id"], str) or not ID_RE.match(c["id"]):
                    errors.append(f"{where}: id {c['id']!r} must be 8 characters a-z/0-9 (or leave it out)")
                elif c["id"] in seen:
                    errors.append(f"{where}: id {c['id']} also used in {seen[c['id']]}")
                else:
                    seen[c["id"]] = where
            if "suspended" in c and not isinstance(c["suspended"], bool):
                errors.append(f"{where}: \"suspended\" must be true or false")
            label = (c.get("front") or "").split("\n")[0][:30] if isinstance(c.get("front"), str) else ""
            texts += [(f"card {i + 1} ({label})", c.get(k)) for k in ("front", "back") if isinstance(c.get(k), str)]
        for where, t in texts:
            bad = sorted({ch for ch in t if not drawable(ch)})
            if bad:
                errors.append(f"{n} {where}: no font has " + ", ".join(f"{ch!r} U+{ord(ch):04X}" for ch in bad))
        decks[n] = d
    if errors:
        die("deck problems, nothing synced:\n  " + "\n  ".join(errors))
    # give new cards an ID
    for n, d in decks.items():
        new = [c for c in d["cards"] if "id" not in c]
        for c in new:
            while True:
                i = "".join(secrets.choice("abcdefghijklmnopqrstuvwxyz0123456789") for _ in range(8))
                if i not in seen:
                    break
            seen[i] = n
            # id first, so it reads like the other cards
            c_items = list(c.items())
            c.clear()
            c.update([("id", i)] + c_items)
        if new:
            write_atomic(os.path.join(ddir, n), deck_json(d))
            print(f"{n}: gave {len(new)} new card(s) an ID")
    return decks


# ---- phone helpers ------------------------------------------------------------
def remote_md5s(s, run, sub):
    st, out = run(s, f"md5sum {PHONE}/{sub}/* 2>/dev/null")
    res = {}
    for l in out.splitlines():
        parts = l.split()
        if len(parts) == 2 and len(parts[0]) == 32:
            res[os.path.basename(parts[1])] = parts[0]
    return res


def md5(b):
    return hashlib.md5(b).hexdigest()


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("--vault", default=os.path.expanduser("~/vault/flashcards"))
    ap.add_argument("--port", default="/dev/ttyACM0")
    ap.add_argument("--check", action="store_true", help="only check the decks")
    a = ap.parse_args()

    decks = check_decks(a.vault)
    n_cards = sum(len(d["cards"]) for d in decks.values())
    print(f"decks ok: {len(decks)} decks, {n_cards} cards")
    if a.check:
        return

    from fcsh import open_port, pull, push, run
    try:
        s = open_port(a.port)
    except Exception as e:
        die(f"can't open {a.port}: {e} (phone connected and running fcinit?)")
    st, out = run(s, "grep -c ' /mnt/sd ' /proc/mounts; grep -o androidboot.mode=charger /proc/cmdline")
    if not out.split() or out.split()[0] == "0":
        die("the phone's SD card isn't mounted")
    charger = "androidboot.mode=charger" in out
    run(s, f"mkdir -p {PHONE}/decks {PHONE}/logs {PHONE}/fonts")

    # 2. the phone's own log: whichever side has more of it wins; it only ever grows
    logs = os.path.join(a.vault, "logs")
    os.makedirs(logs, exist_ok=True)
    phone_log = pull(s, f"{PHONE}/logs/{DEVICE_LOG}") or b""
    phone_log = phone_log[: phone_log.rfind(b"\n") + 1]  # complete lines only: it may be mid-append
    pc_path = os.path.join(logs, DEVICE_LOG)
    pc_log = open(pc_path, "rb").read() if os.path.exists(pc_path) else b""
    if phone_log.startswith(pc_log):
        if len(phone_log) > len(pc_log):
            with open(pc_path + ".tmp", "wb") as f:
                f.write(phone_log)
            os.replace(pc_path + ".tmp", pc_path)
        print(f"log: {phone_log[len(pc_log):].count(b'\n')} new reviews from the phone")
    elif pc_log.startswith(phone_log):
        # the phone is behind (fresh SD card, or restored): give it the full history
        push(s, f"{PHONE}/logs/{DEVICE_LOG}", pc_log)
        print(f"log: the phone had {phone_log.count(b'\n')} of {pc_log.count(b'\n')} reviews; pushed the PC's copy")
    else:
        # diverged (e.g. two SD cards in use): keep both, drop nothing
        side = os.path.join(logs, f"j2-{time.strftime('%Y%m%dT%H%M%SZ', time.gmtime())}.jsonl")
        open(side, "wb").write(phone_log)
        print(f"WARNING: the phone's log doesn't match the PC's copy; saved it as {side}. "
              "Both are replayed: merge them by hand into j2.jsonl if they overlap.")

    # 3. fonts: CJK subset to the decks' characters
    chars = sorted({ch for d in decks.values() for t in [d["name"], d.get("native", "")]
                    + [c[k] for c in d["cards"] for k in ("front", "back")] for ch in t if is_cjk(ch)})
    have = remote_md5s(s, run, "fonts")
    pyftsubset = os.path.join(REPO, ".venv/bin/pyftsubset")
    with tempfile.TemporaryDirectory() as tmp:
        for w, out_name in CJK_OUT.items():
            dst = os.path.join(tmp, out_name)
            subprocess.run([pyftsubset, CJK_SRC.format(w), "--font-number=2", "--text=" + "".join(chars),
                            f"--output-file={dst}"], check=True)
            data = open(dst, "rb").read()
            if have.get(out_name) != md5(data):
                push(s, f"{PHONE}/fonts/{out_name}", data)
                print(f"fonts: pushed {out_name} ({len(data) // 1024} KiB, {len(chars)} characters)")

    # 4. decks and the other devices' logs
    have = remote_md5s(s, run, "decks")
    changed = 0
    for n in decks:
        data = open(os.path.join(a.vault, "decks", n), "rb").read()
        if have.get(n) != md5(data):
            push(s, f"{PHONE}/decks/{n}", data)
            changed += 1
    gone = [n for n in have if n not in decks]
    for n in gone:
        run(s, f"rm -f '{PHONE}/decks/{n}'")
    print(f"decks: {changed} pushed, {len(gone)} removed, {len(decks) - changed} unchanged")
    have = remote_md5s(s, run, "logs")
    others = [n for n in sorted(os.listdir(logs)) if n.endswith(".jsonl") and n != DEVICE_LOG and not n.startswith(".")]
    for n in others:
        data = open(os.path.join(logs, n), "rb").read()
        if have.get(n) != md5(data):
            push(s, f"{PHONE}/logs/{n}", data)
            print(f"logs: pushed {n}")
    for n in have:
        if n != DEVICE_LOG and n not in others:
            run(s, f"rm -f '{PHONE}/logs/{n}'")
            print(f"logs: removed {n} (gone from the PC)")

    # 5. clock, reload
    run(s, f"date -u -s @{int(time.time())} >/dev/null && hwclock -w -u && sync")
    if charger:
        print("done (phone in charger mode: press Power to start the app with the new decks)")
    else:
        s.write(b"/init reboot\n")
        print("done, rebooting the phone to load the new decks")


if __name__ == "__main__":
    main()
