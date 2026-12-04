# Bodo Replacement — makerspace parts finder (iPad 2)

Kiosk app for the makerspace's cabinet wall: search for a part (German or English; values such
as `4k7`, `4,7 kΩ` and `100nF` work too), and see which drawer of which cabinet it is in. You
can also tap any drawer on the wall to see what is in it. Draws straight to `/dev/fb0` and reads the touchscreen
itself. It returns to the start screen after 90 s without a touch.

- **Home** returns to the start screen and clears the current search (and wakes the screen).
- **Power**, pressed briefly, puts the screen to sleep (backlight off, touches ignored; Linux
  keeps running) and wakes it again on the start screen. Held for 1 s it opens the shutdown
  dialog. Tap **Ausschalten** to shut down the iPad or **Abbrechen** to keep working.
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

- Booting into Linux without the laptop (see `../doc/roadmap.md` §4).
- Cabinets in one wall column are assumed to stack top to bottom in the order
  of `cabinets.json`, as on the prototype's board page.

## Start Bodo when Linux boots

With a built Cascadia k93 checkout and an exported `data/board.tsv`, assemble a
separate kiosk bundle from this directory:

```sh
./tools/build-kiosk.sh /data/ipad/Project-Cascadia /tmp/bodo-k93-bundle.bin
```

The bundle includes the ARM executable with the cabinet data embedded. Cascadia
keeps its USB console and SSH, waits for the display and touchscreen, then starts
Bodo in place of its on-screen keyboard and local console. If Bodo exits, Linux
retries after five seconds. The runtime log is `/tmp/workshop.log` on the iPad.
The output includes the device-specific Cascadia overlay and should be kept private.

This is Linux-side autostart. The transition from an ordinary iOS restart to
Linux is still open, as is testing the kiosk bundle on the iPad.

To install that bundle for the laptop-free boot test, first boot the iPad into
iOS and connect it over USB:

```sh
./tools/install-kiosk.sh install /data/ipad/Project-Cascadia /tmp/bodo-k93-bundle.bin
```

The installer stages the selected bundle separately from Cascadia's default
USB build. It copies the boot files to the iOS System partition. Once it
finishes, unplug USB, run `linux` as root from the iPad's iOS terminal, and
press Home if the display stays dark. A wake without pressing Home and a
handoff on ordinary restart still need verification.

### Starting Linux from an iOS restart

`tools/build-wake.sh OUT_DIR` builds the two iOS helpers into `OUT_DIR`: `bodo-wake`
(schedules a PMU wake, standing in for the Home press after kloader) and `bodo-escape`
(watches the volume buttons). It uses clang, an ARMv7-capable cctools linker (`IOS_LD`) and
`ldid` (`LDID`). With the iPad in iOS and `iproxy 2222:22` running:

```sh
IOS_LD=… LDID=… tools/build-wake.sh /tmp/bodo-ios
tools/install-autoboot.sh install /tmp/bodo-ios     # or: uninstall
```

This installs `tools/bodo-autoboot` and its LaunchDaemon `tools/org.bodo.autoboot.plist`.
`/usr/local/cascadia/bodo-linux` does the handoff once by hand.

On each iOS boot the job starts as soon as launchd loads it. It waits for the HID event system
(backboardd), then gives **6 seconds to press a volume button**. Holding one from power-on and
letting go also counts. If nobody presses, it schedules the wake and runs `linux`.
To stay in iOS on every boot, create `/var/mobile/.bodo-stay-in-ios`. If the button
watch cannot start, the job falls back to the old 60 s wait for that file. Log:
`/var/log/bodo-autoboot.log`.
