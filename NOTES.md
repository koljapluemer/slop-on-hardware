# expensive-flashcard — hardware notes

Samsung Galaxy J2 (2015), **SM-J200H**, codename `j23g`, running our own PID 1 (`init/`, Rust)
on top of Samsung's stock Linux 3.10 kernel, booted from the RECOVERY partition.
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
| Spreadtrum ROM download mode | appeared on USB as `1782:4d00` during one power-on — potential last-resort unbrick path |

## Power management

**Decision (2026-12-01): the "off" state is a full power-off, not deep sleep.** Cold boot is fast
(kernel → "app up" in ~2.7 s, ~2 s more for the bootloader by eye), off-drain is near zero, and power-on
is done by the PMIC, so wake sources/wakelocks don't matter. Screen-off (early-suspend, below) is only
the short-pause state; the app holds wakelock `fcinit` meanwhile so its power-off countdown keeps running.

- `/init poweroff` (or the app): sync, unmount SD, `reboot(LINUX_REBOOT_CMD_POWER_OFF)`.
- **Unplugged:** verified — stays off; the RTC keeps time; Power (or Vol Up + Home + Power) boots again.
- **USB/charger connected:** the phone does *not* stay off — it is back up ~20 s later (it came up in
  recovery again, `bootmode=2`, not charger mode). So the app never powers off while on external power.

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
Stock firmware: `firmware/stock/` (AOJ3, TMC). Note stock Android restores stock recovery when it boots.

## Workflow

```
scripts/build-recovery.sh                     # cargo build + pack build/recovery-fcinit.img
scripts/deploy.py build/recovery-fcinit.img   # over serial: push, verify, dd to RECOVERY, reboot to recovery
scripts/fcsh.py 'dmesg | tail'                # run a command in the phone's root shell (/dev/ttyACM0)
scripts/backup.py                             # partition backup
```

Fallback if our init is broken: download mode (Vol Down + Home + Power, Vol Up), then
`heimdall flash --RECOVERY <img> --no-reboot`, pull battery, boot recovery (Vol Up + Home + Power).
Restore stock recovery: same with `firmware/stock/recovery.img`.

Inside the phone shell: `/init reboot download|recovery`, busybox applets in `/bin`.
Set the clock from the PC: `scripts/fcsh.py "date -u -s @$(date +%s) && hwclock -w -u"`.
UI previews on the PC (no phone needed): see `preview` test in `init/src/app.rs`.

Host: ModemManager must ignore `04e8:6860` (`/etc/udev/rules.d/99-fcinit-mm-ignore.rules`).

## Init boot stages (screen colour below the R|G|B test stripes, shown briefly before the app)

blue = framebuffer ok · yellow = USB gadget configured · red = USB setup failed
