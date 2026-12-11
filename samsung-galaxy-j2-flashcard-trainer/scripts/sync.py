#!/usr/bin/env python3
"""Sync flashcards between the vault (theadoc-core cards) and the phone's SD card over USB serial.

  .venv/bin/python scripts/sync.py            # decks, fonts and other devices' reviews to the phone, its reviews back
  .venv/bin/python scripts/sync.py --check    # only check the cards (no phone needed)

The vault is theadoc's plain-file copy (theadoc-core doc/folder.md):
  cards/<uuid>.json              theadoc-core cards; a deck is a tag, cards without tags go to "Cards"
  learningEvents/<uuid>.json     theadoc-core learning events; a review is about `card:<id>`, score -2/-1/1/2
  flashcards/j2.json             this device's deck looks, {"<tag>": {"native": ..., "accent": "#RRGGBB"}}
  flashcards/j2.jsonl            the PC's copy of the phone's own log (not a record: not .json)
The phone's SD card keeps its own format: decks/*.json (one per tag), logs/j2.jsonl (its reviews,
append-only) and logs/theadoc.jsonl (everyone else's reviews, written here). Steps:
  1. read the cards; a character no font can draw is a warning, not an error
  2. the phone's new log lines become learning events (ids from the line's sha256, so a rerun
     writes the same records); the PC's copy of the log goes to the phone if the phone is behind
  3. subset the CJK fonts and fallback faces (system fonts) to the decks' characters
  4. push changed decks, theadoc.jsonl and fonts; remove what is gone
  5. set the phone's clock; reboot it if the app is running (it reads decks at startup).
     In charger mode it stays put: the new decks load when you start the app.
(Needs fonttools + pyserial: python3 -m venv .venv && .venv/bin/pip install fonttools pyserial)
"""
import argparse, hashlib, json, os, re, subprocess, sys, tempfile, time
sys.path.insert(0, os.path.dirname(__file__))

REPO = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
PHONE = "/mnt/sd/flashcards"
DEVICE = "j2"
SOURCE = "j2/cards"  # the source of the learning events this device records
DEVICE_LOG = "j2.jsonl"
THEADOC_LOG = "theadoc.jsonl"
CJK_SRC = "/usr/share/fonts/opentype/noto/NotoSansCJK-{}.ttc"  # face 2 = SC
CJK_OUT = {"Regular": "NotoSansSC-Regular.otf", "Bold": "NotoSansSC-Bold.otf"}
FALLBACK = "Fallback-"  # fonts/Fallback-NN.font: extra faces, tried in name order (gfx.rs `face`)
MAX_FALLBACKS = 8
UUID_RE = re.compile(r"^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$")
EARLIEST_MS = 1735689600000  # 2025-01-01: reviews before it have a broken clock behind them
# The phone's log rates 1 again, 2 hard, 3 good, 4 easy; learning events score -2, -1, 1, 2.
SCORES = {1: -2, 2: -1, 3: 1, 4: 2}
RATINGS = {score: r for r, score in SCORES.items()}
UNTAGGED = "Cards"


def die(msg):
    sys.exit(f"sync: {msg}")


def is_arabic(c):
    o = ord(c)
    return 0x0600 <= o <= 0x06FF or 0xFB50 <= o <= 0xFDFF or 0xFE70 <= o <= 0xFEFF


def is_cjk(c):
    return ord(c) >= 0x2E80


def is_record(name):
    return name.endswith(".json") and not name.startswith(".") and ".sync-conflict-" not in name


def write_atomic(path, data):
    d, n = os.path.split(path)
    tmp = os.path.join(d, f".{n}.tmp")
    with open(tmp, "wb") as f:
        f.write(data if isinstance(data, bytes) else data.encode("utf-8"))
    os.replace(tmp, path)


def md5(b):
    return hashlib.md5(b).hexdigest()


# ---- 1. cards -> decks ----------------------------------------------------------
def load_cards(vault):
    """The vault's cards, and warnings for the files that aren't usable cards."""
    cdir = os.path.join(vault, "cards")
    names = sorted(n for n in os.listdir(cdir) if is_record(n)) if os.path.isdir(cdir) else []
    cards, warnings = [], []
    for n in names:
        try:
            c = json.load(open(os.path.join(cdir, n), encoding="utf-8"))
        except (ValueError, OSError):
            warnings.append(f"cards/{n}: not valid JSON, skipped")
            continue
        ok = (isinstance(c, dict) and c.get("kind") == "card" and c.get("id") == n[:-len(".json")]
              and UUID_RE.match(n[:-len(".json")])
              and all(isinstance(c.get(k), str) and c[k].strip() for k in ("front", "back"))
              and all(isinstance(t, str) for t in c.get("tags", [])))
        if not ok:
            warnings.append(f"cards/{n}: not a card (kind, id = file name, front, back), skipped")
            continue
        cards.append(c)
    return cards, warnings


def load_looks(vault):
    path = os.path.join(vault, "flashcards", f"{DEVICE}.json")
    try:
        looks = json.load(open(path, encoding="utf-8"))
    except (OSError, ValueError):
        return {}
    return looks if isinstance(looks, dict) else {}


def deck_file(tag):
    """A file name for a tag's deck; its stem is the deck's key on the phone."""
    slug = re.sub(r"[^A-Za-z0-9_-]+", "-", tag).strip("-").lower() or "deck"
    if slug != tag:
        slug += "-" + hashlib.sha256(tag.encode()).hexdigest()[:6]
    return slug + ".json"


def build_decks(cards, looks):
    """{file name: deck}: one deck per tag, suspended cards left out, cards in id order."""
    by_tag = {}
    for c in sorted(cards, key=lambda c: c["id"]):
        if c.get("suspended"):
            continue
        for tag in c.get("tags") or [UNTAGGED]:
            by_tag.setdefault(tag, []).append({"id": c["id"], "front": c["front"], "back": c["back"]})
    decks = {}
    for tag, items in sorted(by_tag.items()):
        deck = {"name": tag}
        look = looks.get(tag) if isinstance(looks.get(tag), dict) else {}
        if isinstance(look.get("native"), str):
            deck["native"] = look["native"]
        if isinstance(look.get("accent"), str) and re.fullmatch(r"#[0-9A-Fa-f]{6}", look["accent"]):
            deck["accent"] = look["accent"]
        deck["cards"] = items
        decks[deck_file(tag)] = deck
    return decks


def deck_json(d):
    """Deck file layout: header fields indented, one card per line (readable diffs)."""
    head = {k: v for k, v in d.items() if k != "cards"}
    lines = ",\n".join("    " + json.dumps(c, ensure_ascii=False) for c in d["cards"])
    head_s = json.dumps(head, ensure_ascii=False, indent=2)
    body = (head_s[:-2] + ",\n" if head else "{\n") + '  "cards": [\n' + lines + "\n  ]\n}\n"
    assert json.loads(body) == d
    return body


def deck_texts(decks):
    return [t for d in decks.values() for t in [d["name"], d.get("native", "")]
            + [c[k] for c in d["cards"] for k in ("front", "back")]]


def missing_glyphs(decks, drawable):
    """Warnings for characters `drawable` says no face on the phone has."""
    out = []
    for n, d in decks.items():
        bad = sorted({ch for t in deck_texts({n: d}) for ch in t if not ch.isspace() and not drawable(ch)})
        if bad:
            out.append(f"deck {d['name']}: no font has " + ", ".join(f"U+{ord(ch):04X}" for ch in bad)
                       + " (drawn as boxes)")
    return out


# ---- 2. reviews ------------------------------------------------------------------
def event_id(line):
    """A UUIDv4-shaped id from sha256 of a log line (bytes, without the newline)."""
    b = bytearray(hashlib.sha256(b"j2-log:" + line).digest()[:16])
    b[6] = b[6] & 0x0F | 0x40
    b[8] = b[8] & 0x3F | 0x80
    h = b.hex()
    return f"{h[:8]}-{h[8:12]}-{h[12:16]}-{h[16:20]}-{h[20:]}"


def phone_events(log, source=SOURCE):
    """Learning events for the review lines of a phone log (complete lines only).

    Returns (records, dropped): `dropped` counts lines that aren't reviews, have a date before
    2025, or don't name a card by UUID."""
    records, dropped = [], 0
    for line in log.split(b"\n")[:-1]:  # the last piece is empty or a torn line
        try:
            e = json.loads(line)
            t, card, r = e["t"], e["card"], e["r"]
            if e.get("ev") != "review" or not isinstance(t, int) or r not in SCORES or not isinstance(card, str):
                raise ValueError
        except (ValueError, KeyError, TypeError):
            dropped += 1
            continue
        if t * 1000 < EARLIEST_MS or not UUID_RE.match(card):
            dropped += 1
            continue
        id = event_id(line)
        records.append((id, {"kind": "learningEvent", "id": id, "at": t * 1000,
                             "about": [{"ref": "card:" + card}], "score": SCORES[r], "source": source}))
    return records, dropped


def write_events(vault, records):
    """Write the learning events that aren't there yet; returns how many were new."""
    pdir = os.path.join(vault, "learningEvents")
    os.makedirs(pdir, exist_ok=True)
    new = 0
    for id, value in records:
        path = os.path.join(pdir, id + ".json")
        if not os.path.exists(path):
            write_atomic(path, json.dumps(value, indent=2, ensure_ascii=False) + "\n")
            new += 1
    return new


def theadoc_log(vault):
    """Every other source's card reviews as a phone log (bytes), oldest first."""
    pdir = os.path.join(vault, "learningEvents")
    events = []
    for n in sorted(os.listdir(pdir)) if os.path.isdir(pdir) else []:
        if not is_record(n):
            continue
        try:
            v = json.load(open(os.path.join(pdir, n), encoding="utf-8"))
            at, score, about, source = v["at"], v.get("score"), v["about"], v["source"]
            refs = [item["ref"] for item in about]
        except (ValueError, OSError, KeyError, TypeError):
            continue
        if source == SOURCE or not isinstance(at, int) or at < EARLIEST_MS or score not in RATINGS:
            continue
        for ref in refs:
            if isinstance(ref, str) and ref.startswith("card:"):
                events.append((at, ref[len("card:"):], RATINGS[score]))
    lines = [json.dumps({"t": at // 1000, "ev": "review", "card": card, "r": r}, separators=(",", ":"))
             for at, card, r in sorted(events)]
    return "".join(l + "\n" for l in lines).encode()


# ---- 3. fonts --------------------------------------------------------------------
def bundled_drawable():
    """`drawable(c)` for the faces built into the phone plus the CJK face."""
    from fontTools.ttLib import TTFont, TTCollection
    latin = TTFont(os.path.join(REPO, "init/assets/fonts/NotoSans-Regular.ttf")).getBestCmap()
    arabic = TTFont(os.path.join(REPO, "init/assets/fonts/NotoNaskhArabic-Regular.ttf")).getBestCmap()
    cjk = TTCollection(CJK_SRC.format("Regular")).fonts[2].getBestCmap() if os.path.exists(CJK_SRC.format("Regular")) else {}

    def drawable(c):  # the CJK subset only takes CJK characters (`is_cjk`); fallbacks do the rest
        return ord(c) in arabic if is_arabic(c) else ord(c) in latin or (is_cjk(c) and ord(c) in cjk)
    return drawable


def system_font_for(c):
    """(file, index) of an outline system font that has `c`, preferring Noto, or None."""
    for style in (":style=Regular", ""):
        try:
            out = subprocess.run(["fc-list", f":charset={ord(c):x}:color=false{style}", "file", "index"],
                                 capture_output=True, text=True, timeout=20).stdout
        except (OSError, subprocess.TimeoutExpired):
            return None
        found = []
        for l in out.splitlines():
            m = re.match(r"(.+?): :index=(\d+)", l.strip())
            if m and m[1].lower().endswith((".ttf", ".otf", ".ttc")):
                found.append((m[1], int(m[2])))
        if found:
            name = lambda f: os.path.basename(f[0]).lower()
            return sorted(found, key=lambda f: ("noto" not in name(f), "dejavu" not in name(f),
                                                "regular" not in name(f) and "-" in name(f), f))[0]
    return None


def plan_fallbacks(chars, font_for=system_font_for):
    """[(file, index, chars)] covering as many of `chars` as fonts allow, most chars first."""
    groups = {}
    for c in sorted(chars):
        f = font_for(c)
        if f:
            groups.setdefault(f, []).append(c)
    ordered = sorted(groups.items(), key=lambda g: (-len(g[1]), g[0]))[:MAX_FALLBACKS]
    return [(f, i, "".join(cs)) for (f, i), cs in ordered]


def subset(src, index, text, out):
    pyftsubset = os.path.join(REPO, ".venv/bin/pyftsubset")
    subprocess.run([pyftsubset, src, f"--font-number={index}", "--text=" + text, f"--output-file={out}"],
                   check=True, capture_output=True)
    return open(out, "rb").read()


def with_fallbacks(decks, drawable):
    """The fallback fonts for the decks' undrawable characters, and `drawable` including them."""
    missing = {ch for t in deck_texts(decks) for ch in t if not ch.isspace() and not drawable(ch)}
    plan = plan_fallbacks(missing)
    covered = {ch for _, _, chars in plan for ch in chars}
    return plan, lambda c: drawable(c) or c in covered


def build_fonts(decks, drawable):
    """{file name: bytes} for the phone's fonts dir, and warnings for what stays undrawable."""
    texts = deck_texts(decks)
    plan, drawable_now = with_fallbacks(decks, drawable)
    files = {}
    cjk = "".join(sorted({ch for t in texts for ch in t if is_cjk(ch)}))
    with tempfile.TemporaryDirectory() as tmp:
        if os.path.exists(CJK_SRC.format("Regular")):
            for w, name in CJK_OUT.items():
                files[name] = subset(CJK_SRC.format(w), 2, cjk, os.path.join(tmp, name))
        for i, (src, index, chars) in enumerate(plan):
            name = f"{FALLBACK}{i:02}.font"  # TrueType or CFF: fontdue reads both
            files[name] = subset(src, index, chars, os.path.join(tmp, name))
    return files, missing_glyphs(decks, drawable_now)


# ---- the phone -------------------------------------------------------------------
class SerialPhone:
    """The phone's flashcards folder over fcinit's USB serial shell."""

    def __init__(self, port):
        from fcsh import open_port
        self.s = open_port(port)

    def run(self, cmd):
        from fcsh import run
        return run(self.s, cmd)

    def pull(self, rel):
        from fcsh import pull
        return pull(self.s, f"{PHONE}/{rel}")

    def push(self, rel, data):
        from fcsh import push
        push(self.s, f"{PHONE}/{rel}", data)

    def md5s(self, sub):
        st, out = self.run(f"md5sum {PHONE}/{sub}/* 2>/dev/null")
        res = {}
        for l in out.splitlines():
            parts = l.split()
            if len(parts) == 2 and len(parts[0]) == 32:
                res[os.path.basename(parts[1])] = parts[0]
        return res

    def rm(self, rel):
        self.run(f"rm -f '{PHONE}/{rel}'")


def sync_logs(vault, phone, say=print):
    """Step 2: the phone's new reviews into the vault; the phone gets the PC's copy if behind."""
    ddir = os.path.join(vault, "flashcards")
    os.makedirs(ddir, exist_ok=True)
    phone_log = phone.pull(f"logs/{DEVICE_LOG}") or b""
    phone_log = phone_log[: phone_log.rfind(b"\n") + 1]  # complete lines only: it may be mid-append
    pc_path = os.path.join(ddir, DEVICE_LOG)
    pc_log = open(pc_path, "rb").read() if os.path.exists(pc_path) else b""
    if phone_log.startswith(pc_log):
        fresh = phone_log[len(pc_log):]
        records, dropped = phone_events(fresh)
        new = write_events(vault, records)  # before the copy: a crash in between redoes the same ids
        if fresh:
            write_atomic(pc_path, phone_log)
        say(f"log: {new} new reviews from the phone" + (f", {dropped} lines skipped" if dropped else ""))
    elif pc_log.startswith(phone_log):
        # the phone is behind (fresh SD card, or restored): give it the full history
        phone.push(f"logs/{DEVICE_LOG}", pc_log)
        say(f"log: the phone had {phone_log.count(b'\n')} of {pc_log.count(b'\n')} reviews; pushed the PC's copy")
    else:
        # diverged (e.g. two SD cards in use): import the phone's reviews, keep its log beside ours
        records, dropped = phone_events(phone_log)
        new = write_events(vault, records)
        side = os.path.join(ddir, f"j2-{time.strftime('%Y%m%dT%H%M%SZ', time.gmtime())}.jsonl")
        write_atomic(side, phone_log)
        say(f"WARNING: the phone's log doesn't match the PC's copy; imported {new} new reviews and saved "
            f"it as {side}. Merge the two by hand into {DEVICE_LOG} if the phone should keep both.")


def push_folder(phone, sub, files, keep=lambda n: False, say=print):
    """Make the phone's `sub` hold exactly `files` ({name: bytes}) plus what `keep` spares."""
    have = phone.md5s(sub)
    pushed = [n for n, data in files.items() if have.get(n) != md5(data)]
    for n in pushed:
        phone.push(f"{sub}/{n}", files[n])
    gone = [n for n in have if n not in files and not keep(n)]
    for n in gone:
        phone.rm(f"{sub}/{n}")
    say(f"{sub}: {len(pushed)} pushed, {len(gone)} removed, {len(files) - len(pushed)} unchanged")


def sync(vault, phone, fonts=None, say=print):
    """Steps 1-4 against `phone` (SerialPhone, or a folder in tests). `fonts(decks)` returns
    ({name: bytes}, warnings); None leaves the phone's fonts alone."""
    cards, warnings = load_cards(vault)
    if not cards:
        die(f"no cards in {vault}/cards" + (" (old decks found: run scripts/migrate-cards.py first)"
                                            if os.path.isdir(os.path.join(vault, "flashcards", "decks")) else ""))
    decks = build_decks(cards, load_looks(vault))
    sync_logs(vault, phone, say)
    if fonts:
        files, font_warnings = fonts(decks)
        warnings += font_warnings
        push_folder(phone, "fonts", files, say=say)
    push_folder(phone, "decks", {n: deck_json(d).encode() for n, d in decks.items()}, say=say)
    push_folder(phone, "logs", {THEADOC_LOG: theadoc_log(vault)}, keep=lambda n: n == DEVICE_LOG, say=say)
    for w in warnings:
        say("warning: " + w)
    return decks


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("--vault", default=os.path.expanduser("~/vault"))
    ap.add_argument("--port", default="/dev/ttyACM0")
    ap.add_argument("--check", action="store_true", help="only check the cards")
    a = ap.parse_args()

    cards, warnings = load_cards(a.vault)
    decks = build_decks(cards, load_looks(a.vault))
    print(f"cards: {len(cards)} in {len(decks)} decks")
    if a.check:
        plan, drawable = with_fallbacks(decks, bundled_drawable())
        print(f"fonts: {len(plan)} fallback faces from system fonts")
        for w in warnings + missing_glyphs(decks, drawable):
            print("warning: " + w)
        return

    try:
        phone = SerialPhone(a.port)
    except Exception as e:
        die(f"can't open {a.port}: {e} (phone connected and running fcinit?)")
    st, out = phone.run("grep -c ' /mnt/sd ' /proc/mounts; grep -o androidboot.mode=charger /proc/cmdline")
    if not out.split() or out.split()[0] == "0":
        die("the phone's SD card isn't mounted")
    charger = "androidboot.mode=charger" in out
    phone.run(f"mkdir -p {PHONE}/decks {PHONE}/logs {PHONE}/fonts")
    drawable = bundled_drawable()
    sync(a.vault, phone, fonts=lambda decks: build_fonts(decks, drawable))

    # 5. clock, reload
    phone.run(f"date -u -s @{int(time.time())} >/dev/null && hwclock -w -u && sync")
    if charger:
        print("done (phone in charger mode: press Power to start the app with the new decks)")
    else:
        phone.s.write(b"/init reboot\n")
        print("done, rebooting the phone to load the new decks")


if __name__ == "__main__":
    main()
