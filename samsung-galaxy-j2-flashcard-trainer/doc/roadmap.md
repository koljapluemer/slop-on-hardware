# Roadmap / open work

State (2026-12-01): the flashcard app runs as PID 1 from the `KERNEL` (boot) partition on the stock
Samsung 3.10 kernel; RECOVERY holds a fallback copy. Hardware facts and workflow: `../NOTES.md`.

## 1. Power management

Decided 2026-12-01: build around **full power-off** instead of deep sleep (details in `../NOTES.md`).
Done: `/init poweroff`; app powers off on a 1.5 s Power hold, or after 10 min with the screen off (battery
only). Short press still toggles the screen. Off on USB / charger plugged into an off phone → charger
mode (no touch) → our charging screen (`init/src/charger.rs`): battery + cards due; Power starts the app,
unplugging powers off.

- [ ] Verify on battery: Power hold → off; screen off for 10 min → off; state intact after power-on.
- [ ] Measure drain while off over a few days, and current while screen-off with our wakelock held.
- [ ] Verify the charging screen on a real charger: plug into an off phone, unplug → off.
- [ ] Do the capacitive Back/Recents keys work in charger mode? (Could allow a keys-only review mode.)
- [ ] Optional: a "powering off" screen and a "low battery → power off" guard.
- Dropped: deep-sleep verification, wake sources, wakelock hunting (`powertest.sh` kept for reference).

## 2. Make it a real device

- [x] Move from RECOVERY to the `KERNEL` (boot) partition so a normal power-on starts the app
      (2026-12-01; `deploy.py` now defaults to KERNEL, RECOVERY keeps a fallback copy).
- [ ] Optional: reformat `userdata` (p27) as ext4 for our own use (see 5.); SYSTEM can stay as is.
- [ ] Replace the boot-stage test pattern with a quiet splash (or nothing).
- [x] Boot time: app/USB setup off the critical path, dlmalloc for faster font parsing (first frame
      ~2.8 → 2.29 s after kernel start). See NOTES.md "Boot time".
- [ ] Boot time: self-built kernel without Wi-Fi/BT/modem/audio/sensor drivers (kernel init is 1.97 s).
- [ ] Clock: on-device "set date/time" UI when the RTC is invalid; auto-set on every deploy.
- [ ] Optional: disable the root serial shell in a "release" build.

## 3. App features / UX

- [ ] Undo last answer (Back key is free).
- [ ] Haptic tick on button press (`/sys/class/timed_output/vibrator/enable` — check it exists).
- [ ] Verify the guest-mode touch-key LED actually lights (EV_LED write); otherwise drop it.
- [x] Decks from SD, edited on the PC (`~/vault/flashcards`, `scripts/sync.py`, 2026-12-09); CJK
      fonts subset by sync. Card text is a Markdown subset (`init/src/md.rs`).
- [x] Cards are theadoc-core cards in `~/vault/cards`, reviews theadoc-core learning events (2026-12-11); decks are
      tags; fallback faces for any character (2026-12-09).
- [ ] Flag a card for editing from the phone (a `flag` event in the log; the PC lists them).
- [ ] Pinyin tone colouring; per-deck statistics / review history view from `logs/*.jsonl`.
- [ ] Brightness setting; dim instead of off before the idle timeout.
- [ ] Better error UX: show a crash screen instead of freezing (panic hook currently just logs).

## 4. Scheduler

- [ ] Optimise FSRS parameters from `logs/*.jsonl` (offline, e.g. with the `fsrs` Python package) and
      ship them in a config file on SD.
- [ ] Interval fuzz, configurable desired retention, a proper learning-step phase for new cards.

## 5. Storage robustness

- [ ] The SD slot is flaky. Fallback store on internal eMMC (`userdata`, p27 — reformat as ext4 once
      Android is gone) and/or mirror state to both.
- [x] No state file to corrupt: state is replayed from append-only logs (a torn last line is
      skipped), and every sync copies the phone's log to the PC, so the vault is the backup.

## 6. Going deeper (optional, for fun)

- [ ] Build the kernel ourselves from Samsung's open-source release for SM-J200H (GCC 4.8-era tree);
      trim drivers, add devtmpfs, maybe a simple DRM-less splash.
- [ ] Bare-metal experiment: replace the kernel in `boot.img` with our own binary drawing into the
      framebuffer the bootloader leaves initialised; volume keys via GPIO.
- [ ] Explore the Spreadtrum ROM download mode (`1782:4d00`) as a last-resort firmware recovery path.

## Tooling debt

- [ ] `vendor/` busybox is a prebuilt download (`scripts/fetch-busybox.sh`, SHA-256 pinned); consider
      building it from source.
- [ ] `fcsh.py` is line-oriented; an interactive mode (or `picocom`) for human use.
- [ ] Host-side UI preview could render all decks/states into one contact sheet automatically.
