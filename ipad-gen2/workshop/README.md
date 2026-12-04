# Bodo Replacement — makerspace parts finder (iPad 2)

Kiosk app for the makerspace's cabinet wall: search for a part (German or English; values such
as `4k7`, `4,7 kΩ` and `100nF` work too), and see which drawer of which cabinet it is in. You
can also tap any drawer on the wall to see what is in it. Draws straight to `/dev/fb0` and reads the touchscreen
itself. It returns to the start screen after 90 s without a touch.

- **Home** returns to the start screen and clears the current search.
- **Power** opens the shutdown dialog. Tap **Ausschalten** to shut down the iPad or
  **Abbrechen** to keep working.
- The header shows the battery percentage and whether it is charging. It refreshes every five seconds.

- **Typing**: on-screen QWERTZ keyboard with a number row and Ω/µ, a result list ordered by
  relevance with the place of each part, and a small wall with every hit lit.
- **Browsing**: the drawer's label, English name and synonyms; its cabinet close up with all labels;
  the whole wall (columns A, B, C) with the drawer marked. ◀ ▶ steps through the hits.

## Data (not in the repo)

The board comes from the prototype in `~/SCRIPTS/157_workshop_overview` (photos → LLM reading →
hand fixes → enrichment). Export what its board page shows:

```sh
tools/export.py [PROTOTYPE_DIR]      # writes data/board.tsv (gitignored)
```

With the prototype's `4_wall.py` run (a flattened photo of the wall, `data/wall/` there), the export
also writes `data/wall.rgb` (gitignored, ~1 MB raw RGB) and each cabinet's place on it; the wall is
then drawn as that photo, with hits shown undimmed and framed on the real drawers. Until every
cabinet is placed (export says which are not), the wall stays drawn as boxes.

`build.rs` embeds `data/board.tsv`, or the made-up `data/example.tsv` when that is missing (with a
build warning), so a fresh clone still builds. Re-export and rebuild after editing the board.

## Build and run

```sh
./run.sh            # build, copy to the iPad over the USB link, stop fbkeyboard and p105-keys, start
```

Linux must be booted on the iPad (see `../NOTES.md`). The app runs from `/tmp` (RAM root) and is
gone after a reboot. The side switch still selects whether the volume buttons adjust sound or backlight.

- Host previews of all screens: `PREVIEW_DIR=/some/dir cargo test --release --target x86_64-unknown-linux-gnu -- --ignored previews`
  (writes `.ppm` files).
- Render timing on the device: `/tmp/workshop --bench`. On the A5 a full frame takes 12–16 ms;
  the first frame appears about 100 ms after start.
- Fonts: Noto Sans subset with Greek (Ω), `tools/make-fonts.sh`.

## Not done yet

- Starting at boot without the laptop (see `../doc/roadmap.md` §4). For now it is `run.sh` after each boot.
- Cabinets in one wall column are assumed to stack top to bottom in the order
  of `cabinets.json`, as on the prototype's board page.
