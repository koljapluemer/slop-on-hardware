"""sync.py and migrate-cards.py on a synthetic vault, with a folder standing in for the phone.

    uv run --with pytest pytest scripts/tests
"""
import hashlib, importlib.util, json, os, sys
from pathlib import Path

import pytest

SCRIPTS = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(SCRIPTS))
import sync  # noqa: E402

spec = importlib.util.spec_from_file_location("migrate_cards", SCRIPTS / "migrate-cards.py")
migrate_cards = importlib.util.module_from_spec(spec)
spec.loader.exec_module(migrate_cards)

A = "11111111-1111-4111-8111-111111111111"
B = "22222222-2222-4222-8222-222222222222"
C = "33333333-3333-4333-8333-333333333333"
T = 1765000000  # 2025-12-06, seconds


class DirPhone:
    """The phone's flashcards folder as a local directory."""

    def __init__(self, root):
        self.root = Path(root)

    def pull(self, rel):
        p = self.root / rel
        return p.read_bytes() if p.exists() else None

    def push(self, rel, data):
        (self.root / rel).parent.mkdir(parents=True, exist_ok=True)
        (self.root / rel).write_bytes(data)

    def md5s(self, sub):
        d = self.root / sub
        return {p.name: hashlib.md5(p.read_bytes()).hexdigest() for p in d.iterdir()} if d.is_dir() else {}

    def rm(self, rel):
        (self.root / rel).unlink(missing_ok=True)


def card(id, front="f", back="b", **more):
    return {"kind": "card", "id": id, "front": front, "back": back, **more}


def write(path, value):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(value) if not isinstance(value, str) else value)


def line(t, card, r=3, ev="review"):
    return json.dumps({"t": t, "ev": ev, "card": card, "r": r}, separators=(",", ":")).encode() + b"\n"


@pytest.fixture
def vault(tmp_path):
    v = tmp_path / "vault"
    write(v / "cards" / f"{A}.json", card(A, tags=["Spanish"]))
    write(v / "cards" / f"{B}.json", card(B, tags=["Spanish", "Verbs"]))
    write(v / "cards" / f"{C}.json", card(C, suspended=True, tags=["Spanish"]))
    write(v / "flashcards" / "j2.json", {"Spanish": {"native": "Español", "accent": "#12A594"}})
    return v


@pytest.fixture
def phone(tmp_path):
    return DirPhone(tmp_path / "phone")


def run(vault, phone, fonts=None):
    said = []
    decks = sync.sync(str(vault), phone, fonts=fonts, say=said.append)
    return decks, said


def test_decks_are_tags_without_suspended_cards(vault, phone):
    untagged = "44444444-4444-4444-8444-444444444444"
    write(vault / "cards" / f"{untagged}.json", card(untagged))
    decks, _ = run(vault, phone)
    by_name = {d["name"]: d for d in decks.values()}
    assert sorted(by_name) == ["Cards", "Spanish", "Verbs"]
    assert [c["id"] for c in by_name["Spanish"]["cards"]] == [A, B]
    assert by_name["Spanish"]["native"] == "Español" and by_name["Spanish"]["accent"] == "#12A594"
    assert "native" not in by_name["Verbs"]
    on_phone = {p.name: json.loads(p.read_text()) for p in (phone.root / "decks").iterdir()}
    assert sorted(d["name"] for d in on_phone.values()) == ["Cards", "Spanish", "Verbs"]


def test_bad_cards_are_skipped_with_a_warning(vault, phone):
    write(vault / "cards" / "broken.json", "{ nope")
    write(vault / "cards" / f"{'5' * 8}-5555-4555-8555-555555555555.json", card("other-id"))
    decks, said = run(vault, phone)
    assert sum(len(d["cards"]) for d in decks.values()) == 3
    assert len([s for s in said if s.startswith("warning:")]) == 2


def test_deck_files_for_odd_tags_differ():
    assert sync.deck_file("Spanish") != sync.deck_file("spanish")
    assert sync.deck_file("日本語").endswith(".json") and "/" not in sync.deck_file("a/b")


def test_phone_reviews_become_learning_events_once(vault, phone):
    log = line(T, A, 3) + line(T + 60, B, 1)
    phone.push("logs/j2.jsonl", log + b'{"t":17650')  # a torn last line is left for next time
    run(vault, phone)
    files = sorted((vault / "learningEvents").iterdir())
    assert len(files) == 2
    values = sorted((json.loads(p.read_text()) for p in files), key=lambda v: v["at"])
    assert values[0] == {"kind": "learningEvent", "id": values[0]["id"], "at": T * 1000,
                         "about": [{"ref": "card:" + A}], "score": 1, "source": "j2/cards"}
    assert values[1]["score"] == -2
    assert all(v["id"] + ".json" == p.name for v, p in zip(sorted(values, key=lambda v: v["id"]), files))
    assert (vault / "flashcards" / "j2.jsonl").read_bytes() == log
    # the same log again changes nothing; a new line adds one record
    run(vault, phone)
    assert len(list((vault / "learningEvents").iterdir())) == 2
    phone.push("logs/j2.jsonl", log + line(T + 120, A, 4))
    run(vault, phone)
    assert len(list((vault / "learningEvents").iterdir())) == 3


def test_reviews_before_2025_and_flags_are_dropped(vault, phone):
    phone.push("logs/j2.jsonl", line(1000, A) + line(T, A, ev="flag") + line(T, A))
    run(vault, phone)
    assert len(list((vault / "learningEvents").iterdir())) == 1


def test_phone_behind_gets_the_pcs_copy(vault, phone):
    log = line(T, A) + line(T + 1, B)
    write(vault / "flashcards" / "j2.jsonl", log.decode())
    phone.push("logs/j2.jsonl", line(T, A))
    run(vault, phone)
    assert phone.pull("logs/j2.jsonl") == log


def test_theadoc_log_leaves_out_the_phones_own_reviews(vault, phone):
    phone.push("logs/j2.jsonl", line(T, A))
    mac = {"kind": "learningEvent", "id": "x", "at": (T + 5) * 1000, "about": [{"ref": "card:" + B}], "score": 2,
           "source": "theadoc-desktop/cards"}
    own = {**mac, "source": "j2/cards"}
    unscored = {"kind": "learningEvent", "id": "y", "at": (T + 6) * 1000, "about": [{"ref": "card:" + B}],
                "source": "theadoc/world-map"}
    old = {**mac, "at": 5000}
    write(vault / "learningEvents" / "66666666-6666-4666-8666-666666666666.json", mac)
    write(vault / "learningEvents" / "77777777-7777-4777-8777-777777777777.json", old)
    write(vault / "learningEvents" / "88888888-8888-4888-8888-888888888888.json", own)
    write(vault / "learningEvents" / "99999999-9999-4999-8999-999999999999.json", unscored)
    phone.push("logs/stale.jsonl", b"")
    run(vault, phone)
    assert phone.pull("logs/theadoc.jsonl") == line(T + 5, B, 4)
    assert sorted(os.listdir(phone.root / "logs")) == ["j2.jsonl", "theadoc.jsonl"]


def test_removed_tags_remove_decks(vault, phone):
    run(vault, phone)
    (vault / "cards" / f"{B}.json").unlink()
    _, said = run(vault, phone)
    assert len(os.listdir(phone.root / "decks")) == 1
    assert "decks: 1 pushed, 1 removed, 0 unchanged" in said


def test_an_empty_vault_stops_before_touching_the_phone(tmp_path, phone):
    (tmp_path / "empty" / "flashcards" / "decks").mkdir(parents=True)
    with pytest.raises(SystemExit, match="migrate-cards"):
        sync.sync(str(tmp_path / "empty"), phone)
    assert not phone.root.exists()


def test_missing_glyphs_are_warnings(vault, phone):
    write(vault / "cards" / f"{A}.json", card(A, front="★ star", tags=["Spanish"]))
    fonts = lambda decks: ({}, sync.missing_glyphs(decks, lambda c: c != "★"))
    decks, said = run(vault, phone, fonts=fonts)
    assert any("U+2605" in s for s in said if s.startswith("warning:"))
    assert len(os.listdir(phone.root / "decks")) == 2  # the sync went on


def test_fallback_plan_groups_by_font():
    fonts = {"★": ("/f/Symbols.ttf", 0), "☆": ("/f/Symbols.ttf", 0), "∑": ("/f/Math.otf", 0), "?": None}
    plan = sync.plan_fallbacks(set(fonts), font_for=fonts.get)
    assert plan == [("/f/Symbols.ttf", 0, "★☆"), ("/f/Math.otf", 0, "∑")]


def test_migration(tmp_path, phone):
    v = tmp_path / "vault"
    old = v / "flashcards"
    write(old / "decks" / "es.json", {"name": "Spanish", "native": "Español", "cards": [
        {"id": "abcd1234", "front": "hola", "back": "hello"},
        {"id": "zzzz9999", "front": "adiós", "back": "bye", "suspended": True},
        {"front": "nuevo", "back": "new"}]})
    log = line(T, "abcd1234") + line(1000, "abcd1234") + line(T + 1, "gone0000")
    write(old / "logs" / "j2.jsonl", log.decode())
    write(old / "logs" / "mac.jsonl", line(T + 2, "zzzz9999", 2).decode())
    phone.push("logs/j2.jsonl", log)

    dry = migrate_cards.migrate(str(v), phone)
    assert dry["cards"] == 3 and dry["suspended"] == 1 and dry["reviews"] == 2
    assert (old / "decks").exists() and not (v / "cards").exists()

    counts = migrate_cards.migrate(str(v), phone, apply=True)
    assert counts["reviews written"] == 2
    cards = [json.loads(p.read_text()) for p in (v / "cards").iterdir()]
    assert len(cards) == 3 and all(c["tags"] == ["Spanish"] for c in cards)
    assert all(sync.UUID_RE.match(c["id"]) for c in cards)
    assert json.loads((old / "j2.json").read_text()) == {"Spanish": {"native": "Español"}}
    assert not (old / "decks").exists() and not (old / "logs").exists()
    assert phone.pull("logs/j2.jsonl") == (old / "j2.jsonl").read_bytes()
    sources = sorted(json.loads(p.read_text())["source"] for p in (v / "learningEvents").iterdir())
    assert sources == ["j2/cards", "mac/cards"]

    # the next sync sees nothing new from the phone, and gives it the Mac's review
    _, said = run(v, phone)
    assert "log: 0 new reviews from the phone" in said
    assert phone.pull("logs/theadoc.jsonl").count(b"\n") == 1


def test_migration_refuses_a_phone_log_that_differs(tmp_path, phone):
    v = tmp_path / "vault"
    write(v / "flashcards" / "decks" / "es.json", {"name": "Spanish", "cards": []})
    write(v / "flashcards" / "logs" / "j2.jsonl", line(T, "abcd1234").decode())
    phone.push("logs/j2.jsonl", line(T, "abcd1234") + line(T + 1, "abcd1234"))
    with pytest.raises(SystemExit, match="differ"):
        migrate_cards.migrate(str(v), phone, apply=True)
