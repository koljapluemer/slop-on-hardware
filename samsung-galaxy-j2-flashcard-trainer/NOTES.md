# expensive-flashcard — hardware notes

Samsung Galaxy J2 (2015), **SM-J200H**, codename `j23g`, running our own PID 1 (`init/`, Rust)
on top of Samsung's stock Linux 3.10 kernel, booted from the KERNEL (boot) partition since 2026-12-01
(Android no longer boots; SYSTEM/userdata are untouched but unused). RECOVERY holds a fallback copy.
The PID 1 also *is* the flashcard app. Roadmap: `doc/roadmap.md`.

## Device facts (verified)

| | |
|---|---|
| SoC | Spreadtrum **SC7730SE** (platform `sc8830`), 4× Cortex-A7, NEON, idiv → target `armv7-unknown-linux-musleabihf` |
| Kernel | `3.10.65-803547`, stock from firmware `J200HXXU0AOJ3` (phone shipped with `J200HXXU0AOIB`) |
| Bootloader | rev 0 (`U0`). Accepts **unsigned** boot/recovery images (tested). Download mode: FRP LOCK OFF, OEM unlock on, no KNOX line |
| Display | `/dev/fb0` `sprdfb`, 540×960, 32 bpp, 3 buffers (virt 540×2880). **Quirks:** `fix.line_length` = 0 (use 2160); reported R/B offsets are wrong — real layout is **R in low byte** (`0x00BBGGRR`). Brightness: `/sys/class/backlight/panel/brightness` |
| Touch | `sec_touchscreen` (MT protocol B, slots), coords already in pixels 0–539 / 0–959 |
| Keys | `sci-keypad`: VOLDOWN 0x72, VOLUP 0x73, POWER 0x74, HOME 0xac. `sec_touchkey`: BACK 0x9e, recents 0xfe (has LEDs) |
| USB gadget | `/sys/class/android_usb/android0`, functions: dm acm adb ffs mtp ptp mass_storage rndis audio_source accessory |
| Charging | Works with no Android userspace (kernel `sec-battery`/SM5701) |
| RTC | `sprd_rtc` `/dev/rtc0`; survives reboots and a brief battery knock-out; was found at 2012-01-01 once after a longer removal. App shows "clock not set" if year < 2025 |
| SD | `mmc1` → `mmcblk1p1` vfat. Slot is flaky — needed reseating once |
| SELinux | inactive under our init (no policy loaded) |
| Spreadtrum ROM download mode | appeared on USB as `1782:4d00` during one power-on — potential last-resort firmware recovery path |

## Power management

**Decision (2026-12-01): the "off" state is a full power-off, not deep sleep.** Cold boot is fast
(kernel → first frame in ~2.3 s, plus ~2–2.5 s of bootloader; see Boot time), off-drain is near zero, and power-on
is done by the PMIC, so wake sources/wakelocks don't matter. Screen-off (early-suspend, below) is only
the short-pause state; the app holds wakelock `fcinit` meanwhile so its power-off countdown keeps running.

- `/init poweroff` (or the app): sync, unmount SD, `reboot(LINUX_REBOOT_CMD_POWER_OFF)`.
- **Unplugged:** verified — stays off; the RTC keeps time; Power (or Vol Up + Home + Power) boots again.
- **USB/charger connected:** the phone does *not* stay off — the PMIC powers it up again (~20 s) and the
  bootloader starts `KERNEL` in **charger mode** (`androidboot.mode=charger`; same when a charger is
  plugged into an off phone). In charger mode the kernel **does not load the touchscreen driver**
  (`bt532_ts_probe: Do not load driver due to : lpm 1`). A plain `reboot` from there comes back in
  normal mode. (Before KERNEL was ours, it came back in recovery instead.) Our init detects this and
  shows a charging screen (`init/src/charger.rs`); Power → reboot to normal mode, unplug → power off.

### Early-suspend (screen off)

- `echo mem > /sys/power/state` → early-suspend handlers (panel, touch, touchkeys off); the kernel then
  deep-sleeps whenever no wakelock is held. With USB/charger connected it never deep-sleeps.
  `echo on > /sys/power/state` → late-resume.
- **Handshake:** read `/sys/power/wait_for_fb_sleep`, then read `wait_for_fb_wake` (this read acks the
  stop-drawing request, else the kernel waits 1 s) — it returns when the display is back.
- **Panel is command-mode:** after resume (or any write to fb memory) nothing shows until a pan
  (`FBIOPAN_DISPLAY`, or `echo 0,0 > /sys/class/graphics/fb0/pan`). Redraw after wake.
- **tc300k touchkey driver hangs in late_resume if nobody has its input device open** → wedges the
  early-suspend workqueue forever (kworker in D state, only a reboot helps). Init holds all
  `/dev/input/event*` open.
- Verified: screen off on battery power (~200 mA before suspend). Never verified (and no longer needed):
  that it reaches deep sleep and that the power key wakes it. Tooling: `tools/powertest.sh`.

## Partitions

Flash only **`KERNEL`** (p20, `boot.img`) and **`RECOVERY`** (p21, `recovery.img`).
**Never write** `SBOOT`/`SBOOT2` (bootloader), `efs`, `*nv*`, `prodnv`, `MODEM*`, `*DSP`, `PERSISTENT`, `PARAM`.
Backups of all partitions except SYSTEM/userdata/CACHE: `firmware/backup/` (+ `MD5SUMS`), copy on SD `/backup/`.
Stock firmware: `firmware/stock/` (AOJ3, TMC). Kernel, dt and cmdline are identical in stock boot.img and
recovery.img, so one image works in both slots.

## Workflow

```
scripts/build-recovery.sh                     # cargo build + pack build/recovery-fcinit.img
scripts/deploy.py build/recovery-fcinit.img   # over serial: push, verify, dd to KERNEL, reboot
scripts/deploy.py --part RECOVERY build/...   # refresh the fallback slot once a build is known good
scripts/fcsh.py 'dmesg | tail'                # run a command in the phone's root shell (/dev/ttyACM0)
.venv/bin/python scripts/sync.py             # ~/vault cards/progress <-> SD card, sets the clock, reboots the app
.venv/bin/python scripts/sync.py --check     # only check the cards and fonts
scripts/backup.py                             # partition backup
```

Fallback if the KERNEL build is broken: boot recovery (Vol Up + Home + Power) — it holds a known-good
copy with the serial shell — and redeploy. If that is broken too: download mode (Vol Down + Home + Power,
Vol Up), then `heimdall flash --KERNEL <img> --no-reboot` (or `--RECOVERY`), pull battery, power on.
Restore Android: `heimdall flash --KERNEL firmware/backup/KERNEL.img` (or stock `boot.img`).

Inside the phone shell: `/init reboot download|recovery`, busybox applets in `/bin`.
Set the clock from the PC: `scripts/fcsh.py "date -u -s @$(date +%s) && hwclock -w -u"` (sync does this too).

## Data on the SD card

`/mnt/sd/flashcards/`: `decks/*.json` (one per tag of the vault's `cards/`, looks from
`~/vault/flashcards/j2.json`) and `logs/*.jsonl`. The app appends only to `logs/j2.jsonl` (the PC keeps
a copy as `~/vault/flashcards/j2.jsonl` and turns each review into `progress/cards/<uuid>.json`);
`logs/theadoc.jsonl` holds every other device's reviews, and the app rebuilds card state from all logs
at startup. `fonts/NotoSansSC-*.otf` are CJK subsets made by `sync.py` for the decks' characters (only
Latin and Arabic are embedded); `fonts/Fallback-NN.font` are subsets of system fonts for any other
character, tried in order before a box is drawn. Old 8-character-id decks were converted once by
`scripts/migrate-cards.py` (2026-12). `language` = deck last shown. The USB shell also works in charger mode, which is
the safe time to sync (nothing is studying). The TSV state from before 2026-12-09 was ported once and
is kept in `~/vault/flashcards/.port-backup-20261209/`.
UI previews on the PC (no phone needed): see `preview` test in `init/src/app.rs`.

Host: ModemManager must ignore `04e8:6860` (`/etc/udev/rules.d/99-fcinit-mm-ignore.rules`).

## Init boot stages (screen colour below the R|G|B test stripes, shown briefly before the app)

blue = framebuffer ok. USB gadget setup runs in the background; its result is only in dmesg.

## Boot time (measured 2026-12-01, normal mode)

| Phase | Time | Notes |
|---|---|---|
| Power → kernel start (SBOOT) | ~2–2.5 s | wall clock vs. uptime, ±1 s. Off limits (never flash SBOOT). |
| Kernel init → PID 1 | 1.97 s | Stock drivers (USB core ~220 ms, SM5701/touchkey ~310 ms, SD/eMMC/Wi-Fi SDIO, audio …). |
| PID 1 → framebuffer | ~130 ms | Mostly the panel driver on FBIOBLANK unblank. |
| App build (fonts, decks, SD) | ~240 ms | Runs on a thread during fb bring-up; fontdue parsing the 6 fonts dominates. Measured 2026-12-09 with 1,949 reviews replayed. |
| First frame | 2.29 s after kernel start | Was ~2.8 s with serial USB/app setup and musl malloc. |

- The bootloader **replaces** the boot.img cmdline (`/proc/cmdline` has `console=null loglevel=0 …`,
  not our `console=ttyS1`), so cmdline tweaks (`quiet`, `lpj=`, `initcall_debug`) can't be used.
- `/init bench [faces]` (from the shell, e.g. a copy in /tmp) times `App::new` and the first renders;
  `faces` adds per-font serial parse times.
- Allocator: dlmalloc instead of musl's malloc halves font parsing (450 → 205 ms serial). Parsing faces
  on parallel threads was *slower* with either allocator (lock contention), so it is serial again.
- Remaining lever: a self-built kernel with unused drivers removed (Samsung open-source SM-J200H tree).
