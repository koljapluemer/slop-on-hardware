---
name: notes-view
description: Vibe-code a view for the MacBook Pro 2009 notes OS (a WASM module on the rail) — make a new one or change one in macbook-pro-2009/views/, check it headless with a screenshot, and ship it to the Mac over Syncthing. Use when the user asks for a new view, a change to a view (todos, …), or a new record type for views.
---

# Vibe-code a notes view

Views are Rust crates in `macbook-pro-2009/views/`, built for `wasm32-unknown-unknown` against
`views/sdk` (host API 1). `views/build.sh` puts them in `~/notes-views`, which Syncthing sends to
the Mac (`/data/views`); notes there loads new and changed views live. Read these before
writing code — they are the whole contract:

- `views/sdk/src/lib.rs` — every host call, key codes, `View` trait, `export_view!`
- `views/todos/src/lib.rs` — the reference view: copy its structure and look
- `notes/src/schema.rs` (top comment) — the JSON Schema subset the host accepts

## 1. Pin down the view

If the request leaves the record type or the keys open, pick sensible ones from the
conventions below and say so; ask only if the data model is genuinely unclear.

## 2. Scaffold (new view)

- `views/<name>/Cargo.toml`: copy `views/todos/Cargo.toml`, change `name`. Crate name =
  folder name = manifest name (build.sh relies on it).
- `views/<name>/manifest.json`: `{"name": "<name>", "icon": "<pixelarticon>", "order": N, "api": 1}`.
  The icon must be a line in `notes/assets/icons.names` (grep it). `order`: todos is 10; pick
  the next free ten unless told otherwise.
- Add `"<name>"` to `members` in `views/Cargo.toml`.
- `src/lib.rs`: `#![no_std]`, `extern crate alloc;`, a struct implementing `view_sdk::View`,
  `view_sdk::export_view!(T);` at the end.

## 3. Record types

A view stores data only as records: `vault/<type>/<id>.json`, one per file, written through
`sdk::write` and checked against `vault/<type>/schema.json`. No schema, no writes.

- Existing type: read its `schema.json` in the PC's vault and stay within it.
- New type: write `schema.json` in the subset (`type`, `properties`, `required`, `enum`,
  `items`, `format: "date"`, `additionalProperties`; plus `title`/`description`). Use
  `"additionalProperties": false`. Put it in the PC's vault — it syncs to the Mac. Find the
  vault path with
  `grep -o '<folder id="vault"[^>]*path="[^"]*"' ~/.local/state/syncthing/config.xml`
  (currently `~/vault`). Also keep a copy in the view's folder as `schema.json` for the record.
- Type names: `[a-z0-9_-]+`. `notes` is the editor's notes: records `{"content": text}` = `ID.md`, built-in schema, needs `"api": 2` in the manifest.
- Big types (an inbox of thousands): `list` hands over every record and parsing it runs the
  view out of fuel. Use `sdk::ids` and `sdk::read` one record at a time (`"api": 3`).
- Show conflict copies (`Record.conflict`), prefixed "Conflict copy · ", and let the user
  delete them — merging is by hand. Records whose `record` is `Null` are unreadable files: show,
  don't crash.

## 4. Conventions (look and keys)

- Draw in column coordinates; `column_width()` (≤ 740) × `column_height()`. Text at a baseline;
  rows like todos (`ROW` 56, icon at `base - 21`, text at x 36). Ink only: one colour.
- Selected row: a 4 px rule above it (`rect(0, base - 34, w, 4)`). Hints and markers with
  `label` in CAPITALS; the shortcut row only when `render(shortcuts)` is true, at
  `column_height() + 20`. Messages at `label(0, -20, …)`.
- Keys: Up/Down/PgUp/PgDn/Home/End move, Ctrl+N new, Enter open/edit/confirm, Esc cancel,
  Ctrl+D or fn+Backspace (`key::DELETE`) then Enter deletes, Space toggles. Ctrl+Up/Down,
  Ctrl+digits, Ctrl+Q/G/O stay with the host.
- Text entry: `input_set` + `input_focus(true)`; the host edits the field; read it with
  `input_get` on Enter, `input_focus(false)` after. One field per view.
- Re-list in `changed()` (Syncthing may change things any time); keep the selection by id.
- No timers, no network, no files: it redraws on a key or a vault change only. Every call has
  a fuel budget (50 M instructions) — no unbounded loops; a panic or runaway stops the view.
- `serde_json::Value` (re-exported as `view_sdk::Value`, `json!`) for records. Keep
  dependencies to the SDK; the module should stay well under ~200 KB.

## 5. Build and look (loop until it looks right)

```
cd macbook-pro-2009/views && ./build.sh <name>
cd ../notes && cargo run -q -- --shot /tmp/claude-shot/<name>.ppm --view ~/notes-views/<name> <VAULT>
python3 -c "from PIL import Image; Image.open('/tmp/claude-shot/<name>.ppm').save('/tmp/claude-shot/<name>.png')"
```

(use the session's scratchpad instead of `/tmp/claude-shot` when one is given; `mkdir -p` it.)
Read the PNG and look at it. A crash prints `<name> stopped: …`. For an empty state, shoot
against a scratch vault with only the schema; for a full one, against a scratch vault with
sample records — don't write test records into the real vault.

`build.sh <name>` also ships it: as soon as it runs, Syncthing sends the view to the Mac. So
only run it once the view compiles and the shot looks right, and say that the Mac now has it.

## 6. Keys, if they matter

For behaviour beyond a screenshot, copy `todos_by_keys` in `notes/src/session.rs` (an ignored
test that types at the real module through `Session`) for the new view and run it with its
env var. Delete or keep it as the user prefers.

## 7. Finish

Commit the view (and schema copy) in `macbook-pro-2009/views/`. Tell the user: what the view
does, its keys, its rail position (Ctrl+digit), the type it writes, and whether a new
`schema.json` went into the vault.
