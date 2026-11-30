# Roadmap / open work

State at end of session 1 (2026-11-30): the flashcard app runs as PID 1 from the RECOVERY
partition on the stock Samsung 3.10 kernel. Hardware facts and workflow: `../NOTES.md`.

## 1. Power management — finish the spike (highest priority)

The app already uses our best guess (Power key toggles early-suspend, auto screen-off after 90 s idle),
but deep sleep was never confirmed — the unplugged test was interrupted by a battery knock-out.

- [ ] Unplugged, screen off for ≥10 min, then Power: does it wake? Use `tools/powertest.sh` (logs to SD)
      or simply check `/proc/uptime` vs. wall clock afterwards (uptime stops during deep sleep).
- [ ] Which keys are wake sources? (Power certainly should be; Vol/Home maybe.) If Power does *not*
      wake reliably, investigate `/sys/power/wake_lock`, the keypad driver's wakeup flags, and whether
      the input event is consumed before the kernel re-suspends (evdev wakelock).
- [ ] Measure drain: battery % / `voltage_now` before and after a night in sleep. Target: days, not hours.
- [ ] Check what keeps the device awake when unplugged (`pm_print` lists active wakelocks every 30 s;
      `/sys/kernel/debug/wakeup_sources` after mounting debugfs).
- [ ] Charger boot (LPM): plugging a charger into a powered-off phone boots `KERNEL` with
      `androidboot.mode=charger`. Decide what our init should show (battery screen? just the app?).

## 2. Make it a real device

- [ ] Move from RECOVERY to the `KERNEL` (boot) partition so a normal power-on starts the app
      (no key combo). Android is then gone; recovery stays as the dev/fallback slot.
      `deploy.py --part KERNEL` already exists; download mode remains the safety net.
- [ ] Replace the boot-stage test pattern with a quiet splash (or nothing).
- [ ] Clock: on-device "set date/time" UI when the RTC is invalid; auto-set on every deploy.
- [ ] Optional: disable the root serial shell in a "release" build.

## 3. App features / UX

- [ ] Undo last answer (Back key is free).
- [ ] Haptic tick on button press (`/sys/class/timed_output/vibrator/enable` — check it exists).
- [ ] Verify the guest-mode touch-key LED actually lights (EV_LED write); otherwise drop it.
- [ ] Load extra decks from SD (`flashcards/decks/*.tsv`). Needs a CJK font with full coverage
      on the SD card (the embedded one is subset to the built-in decks' characters).
- [ ] Pinyin tone colouring; per-deck statistics / review history view from `reviews.log`.
- [ ] Brightness setting; dim instead of off before the idle timeout.
- [ ] Better error UX: show a crash screen instead of freezing (panic hook currently just logs).

## 4. Scheduler

- [ ] Optimise FSRS parameters from `reviews.log` (offline, e.g. with the `fsrs` Python package) and
      ship them in a config file on SD.
- [ ] Interval fuzz, configurable desired retention, a proper learning-step phase for new cards.

## 5. Storage robustness

- [ ] The SD slot is flaky. Fallback store on internal eMMC (`userdata`, p27 — reformat as ext4 once
      Android is gone) and/or mirror state to both.
- [ ] Recover from a corrupt/partial state file (keep the previous file as `.bak`).

## 6. Going deeper (optional, for fun)

- [ ] Build the kernel ourselves from Samsung's open-source release for SM-J200H (GCC 4.8-era tree);
      trim drivers, add devtmpfs, maybe a simple DRM-less splash.
- [ ] Bare-metal experiment: replace the kernel in `boot.img` with our own binary drawing into the
      framebuffer the bootloader leaves initialised; volume keys via GPIO.
- [ ] Explore the Spreadtrum ROM download mode (`1782:4d00`) as a last-resort unbrick path.

## Tooling debt

- [ ] `vendor/` busybox is a prebuilt download (`scripts/fetch-busybox.sh`, SHA-256 pinned); consider
      building it from source.
- [ ] `fcsh.py` is line-oriented; an interactive mode (or `picocom`) for human use.
- [ ] Host-side UI preview could render all decks/states into one contact sheet automatically.
