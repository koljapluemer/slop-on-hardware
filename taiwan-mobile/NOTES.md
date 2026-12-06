# ZTE Amazing X5 (Taiwan Mobile) — hardware notes

Goal: one custom single-purpose app as PID 1 on the stock kernel (same recipe as
`../samsung-galaxy-j2-flashcard-trainer/`), Android userspace never started. Later, optionally, a
self-built trimmed kernel. Roadmap: `doc/roadmap.md`. Raw probe output: `probe/<date>/` (`scripts/probe.sh`).

## Device facts (verified 2026-12-05, from adb/fastboot without root)

| | |
|---|---|
| Model | ZTE **Amazing X5**, codename `P632T31`, brand TWM (Taiwan Mobile), build `TWM_TW_AmazingX5_V1.0.4` |
| Board / ODM build | LK product `AUSSHINE6752_LWT_CU`; `ro.product.board=MT6732`. Same platform as **ZTE Blade A450** (`ausshine6752_lwt_cu-user 4.4.4`) and likely Blade V2 Lite (web, unverified) |
| SoC | MediaTek **MT6752**, 8× Cortex-A53 (`CPU part 0xd03`) running **AArch32**; NEON, vfpv4, idiv → same Rust target as the J2: `armv7-unknown-linux-musleabihf` |
| Kernel | `3.10.48 #2 SMP PREEMPT Thu Dec 3 21:49:34 CST 2015`, 32-bit, gcc 4.8. No `/proc/config.gz` |
| Android | 4.4.4 (API 19), MTK `ALPS.KK2.MP13.V1.1`, SELinux **Enforcing**, `ro.secure=1`, `ro.debuggable=0`, no su |
| RAM | 907 MB (`MemTotal 929080 kB`) |
| Display | `/dev/graphics/fb0` **`mtkfb`**, 480×854, 32 bpp, stride 1920, virtual 480×2562 (3 buffers). Mali GPU `/dev/mali0` (unused by us) |
| Backlight | `/sys/class/leds/lcd-backlight/brightness` 0–255 |
| Touch | `mtk-tpd` (event5), coords in pixels 0–480 / 0–854, **MT protocol A** (no `ABS_MT_SLOT`; `TRACKING_ID` max 0) — unlike the J2. Also reports BTN_TOUCH + MENU/BACK/HOMEPAGE for the capacitive keys |
| Keys | `mtk-kpd` (event0): HOME, END (likely Power), VOLUMEDOWN, VOLUMEUP — confirm Power with `getevent -l`. `mtk-tpd-kpd` (event6): MENU, BACK, HOMEPAGE |
| Other input | `m_alsps_input` (light/proximity), `m_acc_input` (accelerometer), `ACCDET` (headset), `hwmdata` |
| Battery | `/sys/class/power_supply/battery` (MTK charger; `BATT_VOL`, `CHARGERVOLTAGE` …) |
| USB gadget | `/sys/class/android_usb/android0`, Android IDs `19d2:0306` (mtp,adb). Fastboot `0bb4:0c01` |
| adb | `ro.adb.secure=1`, already authorized for this PC. Shell toolbox is minimal (no head/tail/uname) → `scripts/probe.sh` pushes busybox to `/data/local/tmp` |
| eMMC | `mmcblk0`, ~7.6 GB, MBR-style MTK layout (`/proc/emmc`), table below |

## Partitions (`/proc/emmc`, fastboot `getvar all`)

| p | name | size | notes |
|---|---|---|---|
| — | preloader | 256 KB | eMMC boot area, not in the user area. **Never write** |
| 1 | proinfo | 3 MB | **never write** (factory info) |
| 2 | nvram | 5 MB | **never write** (IMEI, calibration). Back up first |
| 3/4 | protect1/2 | 10 MB each | **never write** (modem NV backup) |
| 5 | seccfg | 256 KB | lock state. Only via a known tool (mtkclient), after backup |
| 6 | lk | 384 KB | bootloader (fastboot lives here). **Never write** unless BROM recovery is proven |
| 7 | **boot** | 16 MB | our target |
| 8 | **recovery** | 16 MB | fallback slot |
| 9 | secro | 6 MB | |
| 10 | para | 512 KB | = `misc` (boot-mode messages) |
| 11 | logo | 8 MB | boot logo — could become our splash |
| 12 | expdb | 10 MB | crash dumps |
| 13/14 | tee1/tee2 | 5 MB | TrustZone |
| 15 | metadata | 33 MB | |
| 16 | system | 1.5 GB | Android — unused once we boot our init |
| 17 | cache | 112 MB | |
| 18 | userdata | 800 MB | ext4 — could hold our app's data |
| 19 | intsd | 4.5 GB | FAT "internal SD" |
| 20 | flashinfo | 16 MB | |

## Bootloader / fastboot (2026-12-05)

- `adb reboot bootloader` → LK fastboot, `fastboot devices` works, `getvar all` OK (`version 0.5`,
  `kernel lk`, `off-mode-charge 1`). `getvar unlocked` / `secure` are **empty**; `fastboot oem *`
  → `unknown command` (no `oem unlock`/`device-info` in this LK).
- **No `fastboot boot`** (upload OK, then `FAILED (remote: 'unknown command')`), and **`fastboot flash`
  refuses**: `partition 'recovery' not support flash` (2026-12-05). `getvar max-download-size` is empty.
- `fastboot reboot-recovery` works (enters recovery). ⇒ write images with mtkclient, enter via fastboot.
- **Android restores stock recovery on every normal boot**: `/system/etc/install-recovery.sh` checks the
  recovery partition's SHA-1 and rebuilds it from `boot` + `/system/recovery-from-boot.p` if it differs
  (2026-12-05: our first recovery write was undone by one accidental normal boot → "No command" screen).
  So nothing custom in recovery survives a normal boot; Android must not run in between.
- LK honours the misc BCB: `para` (= misc) starting with `boot-recovery` makes every power-on boot
  recovery (`mboot_recovery_load_misc`). `para` is zero for its first 128 KB; LK env (`ENV_v1`,
  `off-mode-charge=1`) lives at 128 KB. `/data/x5/para-boot-recovery.bin` = backup + that string.
  Undo: write back `/data/x5/backup/para.bin`.
- mtkclient writes are exact (2026-12-05: recovery written, read back, identical) → verified firmware recovery path:
  `uv run python mtk.py w <part>[,<part>] <file>[,<file>]` with the phone off, plugged in without keys.
- `fastboot reboot` returns to Android.

## Root / flash-access surface

- `/dev/mtk_cmdq` is `system:system 0640` → **mtk-su (CVE-2020-0069) not reachable from adb shell**
  (it would need a system-uid foothold). `/proc/mtk_cmdq` exists, root-only-ish (0644 root).
- Kernel built Dec 2015 → predates **Dirty COW (CVE-2016-5195, Oct 2016)**; almost certainly vulnerable.
  With SELinux enforcing, Dirty COW in `u:r:shell:s0` can still overwrite read-only files (e.g. in
  /system), which is enough for classic KitKat-era root chains, or simply to read partitions via a
  root-run binary. Not tried.
- `kptr_restrict=2`, `dmesg_restrict=1`, `/proc/cmdline` unreadable as shell.
- **BootROM (BROM) / preloader USB mode** (MTK `0e8d:0003` / `0e8d:2000`): the usual route to read/write any
  partition regardless of locks, via `mtkclient` or SP Flash Tool + scatter (Blade A450 scatter should match).
  Not yet tried; mtkclient's MT6752 support is unconfirmed (web search found nothing explicit).

## mtkclient / security config (2026-12-05)

`/data/x5/mtkclient` (f591dcf; run as `uv run python mtk.py …` — the `mtk` entry point is broken upstream:
`mtkclient.mtk` doesn't exist). Udev rule `52-mtk.rules` installed.

- First contact (Vol Up held while plugging in, phone off): caught in **preloader** mode, `0e8d:2000`.
  HW code `0x6752`, subcode `0x8a00`, HW ver `0xca01`, SW ver `0x1`, target config `0x0`:
  **SBC (secure boot) off, SLA off, DAA off, no root cert, no mem read/write auth** → "Device is unprotected".
  ⇒ the boot chain doesn't enforce signatures; unsigned boot.img should boot, and BROM needs no exploit.
- Legacy DA (`MTK_DA_V5.bin`) stage 1 synced, eMMC info read, then **"Device disconnected" at
  "Setting stage 2 config"**; the phone continued to LK's "Select Boot Mode" menu (Vol Up = boot menu).
  Retry **with no key held** (plain power-on via USB): works — stage 2 up, eMMC 7.8 GB (`ua 0x1d2000000`),
  boot1/boot2 4 MB each, RPMB 512 KB, RAM 1 GB; partition table read. The Vol-Up attempt failed probably
  because of the held key (unconfirmed).
- **Full backup** in `/data/x5/backup/` (all partitions except userdata/intsd/cache, plus preloader from
  boot1; `SHA256SUMS`), outside the repo (nvram/proinfo hold IMEI/calibration). `seccfg` is all zeros.
- After an mtkclient session the phone stays in preloader mode (`0e8d:2000`) until Power is held ~10 s.
  Android's cold boot then takes ~160 s to `sys.boot_completed` (normal for this phone).

## Boot image format (2026-12-05)

Android v0 header, page 2048, kernel `0x40008000`, ramdisk `0x44000000`, tags `0x4e000000`, cmdline
`bootopt=64S3,32S1,32S1` (LK: start the kernel in 32-bit mode), name `1449152840`. Kernel and ramdisk
each have a 512-byte MTK header (`88 16 88 58`, size, name `KERNEL` / `ROOTFS` / `RECOVERY`, 0xFF pad).
zImage 6.1 MB; gzip newc cpio ramdisk. No signature, no second stage, no dt. `scripts/bootimg.py`
unpack + repack reproduces stock boot and recovery byte for byte (`selftest`).

## Web research (2026-12-05)

- Nothing published for the Amazing X5 itself (no TWRP, no root guide).
- `ausshine6752_lwt_cu` = ZTE Blade A450 (4.4.4) firmware/scatter (needrom, GSM-Forum logs); 4PDA has a
  Blade V2 Lite thread with a `preloader_ausshine6752_lwt_cu` file and MTK kernel-building threads
  mentioning `ausshine6752_lwt_cmcc_cu` → ZTE kernel source for this board may exist (check
  opensource.ztedevice.com for Blade A450 / V2 Lite).
- mtk-su's published chip list doesn't include MT6752 — moot here anyway (see above).

## 3D brain feasibility (2026-12-05)

App target: port the dual-choice flow of theadoc's brain-atlas view (two buttons, random distractor,
no introductions/facts, FSRS) with its spinning 3D model. GPU route (Mali-T760, `libGLES_mali.so`)
would need Android's userspace → **software rasterizer in Rust** instead: `brainbench/`.

- Data: `scripts/pack-atlas.py` (uv script) packs theadoc's `mesh.bin` + `regions.json` into
  `work/brain-0.3.bin` (2.9 MB); the cortex/cerebellum glass shell decimated to 30 % (130k → 40k
  triangles), visually identical at 480 px. Other regions stay full resolution.
- Look reproduced: fresnel glass shell (additive, depth-tested, no depth write), anchors solid, target
  orange, three.js-style sRGB/linear lighting. Winding: front faces are `--front -1` in screen space.
- Measured on the phone **with Android running, only CPUs 0–3 online** (MTK hotplug), 1.29 GHz:

  | shell | threads | transform | bin | raster | total | fps |
  |---|---|---|---|---|---|---|
  | full (130k) | 1 | 14 ms | 9 ms | 103 ms | 126 ms | 7.9 |
  | full | 8 | 9 ms | 8 ms | 42 ms | 59 ms | 16.9 |
  | 30 % (40k) | 1 | 6 ms | 4 ms | 75 ms | 84 ms | 12.0 |
  | 30 % | 8 | 5 ms | 4 ms | 34 ms | 43 ms | 23.4 |

  Raster is fill-bound: ~580k glass pixels/frame (6× overdraw from the folded cortex). Headroom left:
  all 8 cores online under our init, half-resolution glass, or a lower frame rate (the web spin is
  0.03 rad/s, so ~10 fps already looks continuous).
- fb0 from the adb shell: open/mmap/`FBIOPAN_DISPLAY` all succeed (`graphics` group), `mtkfb` var info
  `r0 g8 b16 a24` (R in the low byte, like the J2), copy 3.7 ms/frame — but **nothing appears on screen
  while Android runs**: the home screen stays and works normally (MTK composes via the display
  manager/overlays, not fb0 scan-out). Seeing our pixels needs our own init (SurfaceFlinger stopped), or
  root to `stop` Android. Open: does fb0 scan out at all once nobody else drives `mtk_disp_mgr`?

## First boots of our own image (2026-12-05, `build/x5init.img` in RECOVERY + misc BCB)

- Result: **boot loop, period 24.5 s** (preloader `0e8d:2000` → TWM logo → black → reset), never blue.
- Stock `init.mt6752.rc` / `init.charging.rc` start the MTK watchdog kicker with
  `write /proc/wdk "0 20 30"`. Added to x5init → **still the same 24.5 s loop**, so either /init isn't
  reached or something else resets.
- `/proc/last_kmsg` (ram console) is readable as the adb shell user, but is empty/missing when the
  previous "boot" was an mtkclient session. Diagnosis plan: x5init clears the `boot-recovery` BCB as its
  first act (one-shot test boot) and logs each stage to kmsg; the next reset then boots Android, whose
  last_kmsg shows our boot. If it keeps looping into our image, /init is never reached.
- **Likely cause: wrong ramdisk name for the slot.** LK prints `[%s] %s partition name error` and checks
  the MTK header names: `KERNEL` + `ROOTFS` in boot, `KERNEL` + `RECOVERY` in recovery (stock recovery
  uses `RECOVERY`). Our recovery image carried `ROOTFS` (copied from stock boot), so LK most likely
  refused it before the kernel. `build-boot.sh` now builds `x5init-boot.img` (ROOTFS) and
  `x5init-recovery.img` (RECOVERY); `flash-recovery.sh` refuses an image with the wrong name.

## Own PID 1 runs (2026-12-05, x5init-recovery.img in RECOVERY + misc BCB)

**Works:** with the ramdisk named `RECOVERY`, LK boots the stock kernel with our ramdisk. Blue screen,
USB gadget `04e8:6860` "x5init" → `/dev/ttyACM0` root shell (`../samsung-galaxy-j2-flashcard-trainer/
scripts/fcsh.py` works as is), `/proc/wdk "0 20 30"` starts the `wdtk-N` kicker threads (no more
resets). The one-shot BCB clear ran, so a reset now boots Android.

- fb node under our init is `/dev/fb0` (Android's ueventd makes `/dev/graphics/fb0`) → brainbench
  couldn't open it at first (SIGABRT loop); now tries both. **fb0 scans out without SurfaceFlinger**:
  the spinning brain is visible. Pan with `FBIOPAN_DISPLAY` works; 3 pages (virt 480×2562).
- Flashing seen: two renderers at once (bench runs during the looping one) and single-buffered writes;
  brainbench now draws into the off-screen page and pans to it.
- MTK hotplug (`/proc/hps/`): `num_limit_power_serv` = 4, `num_base_perf_serv` = 1; single values
  rejected (EINVAL), two values accepted (`"4 4"`) but cores 4–7 still stay offline. Online: 0–3 under
  load. Max 1.287 GHz (`scaling_available_frequencies` 1287000 … 468000), governor `interactive`.
- Bare-system bench (30 % shell, `--fb`, 4 cores): ~19 fps, show (copy to fb) 11–14 ms — slower than the
  3.7 ms measured under Android; to look at (uncached fb mapping?).
- Serial upload: `fcsh.put` (base64 lines) took 2.5 min for 300 KB; `scripts/x5push.py` sends raw bytes
  (tty raw + `head -c`), 1 MB in 0.7 s, md5-checked. Iterate by pushing binaries to the running system.

## The app: x5brain (2026-12-05)

- Crates: `brain3d/` (renderer library: BRX2 atlas, per-question scene, orbit camera, 8-thread
  raster, double-buffered fb0), `brainbench/` (thin benchmark on it), `app/` (binary `app`, x5brain:
  UI, input, FSRS, store). x5init runs `/tmp/app` if present, else `/bin/app`, and restarts it 2 s
  after it exits. Dev loop: `scripts/x5push.py app/target/.../app /tmp/app --mode 755`, then
  `kill $(pidof app)` from the shell.
- Atlas `BRX2` (`scripts/pack-atlas.py <theadoc>/src/datasets work/brain.bin --shell 0.3`):
  2.7 MB, 76,848 vertices, 146k triangles; per region label, category, kind, curriculum order
  (theadoc `lesson.mjs` rules on `brain-lessons/curriculum.yml`), parts per side, composite
  members, best view (dir, up, hemi, fade).
- Scene per question = web `viewer.mjs` `show()`: target opaque orange, anchors translucent,
  cortex/cerebellum glass minus `fade`; one-hemisphere views drop the other side. Camera orbits from
  the view's direction about the superior axis at 0.25 rad/s (top/bottom views tilted to ≤55°).
- Input: `mtk-tpd` gives BTN_TOUCH + ABS_MT_POSITION_X/Y in screen pixels (plus TOUCH_MAJOR/MINOR,
  TRACKING_ID, ABS_X/Y/PRESSURE); BTN_TOUCH framing is enough. `mtk-kpd` key bitmap (32-bit words):
  HOME 102, END 107, VOLDOWN 114, VOLUP 115, **POWER 116**, MENU 139, BACK 158, 211, 212, 231.
- Store: intsd (`mmcblk0p19`, FAT32, OEM "android") mounted vfat at `/mnt/data`;
  `x5brain/state.tsv` + `reviews.log`. Kernel has vfat, ext2/3/4.
- Clock: the RTC came up at 2015-01-01 under our init. Set once from the PC:
  `date -u -s @<epoch> && hwclock -w -u` (busybox, `/dev/rtc0`). Status line says "clock not set" before 2026.
- Battery: `/sys/class/power_supply/battery/capacity`; it charges on USB under our init (status Charging, ~670 mA).
- First run on the phone: atlas + fonts load in 190 ms; app at ~30 % CPU (20 fps cap).
- Screen off: `mtkfb` rejects FB_BLANK (sysfs `blank` → EINVAL) and backlight 0 only dims the panel
  (PWM duty stays 21). The 3.10 kernel still has Android **earlysuspend**: `echo mem >
  /sys/power/state` runs the ES handlers (tpd_suspend, stop_drawing, mtkfb_early_suspend → LCM off),
  `echo on` the late-resume ones. Hold a wakelock (`echo x5brain > /sys/power/wake_lock`) so the CPU
  and the USB shell stay up. stop_drawing waits 1 s unless userspace does the handshake: a thread
  reads `wait_for_fb_sleep`, then `wait_for_fb_wake` (= "stopped drawing"; blocks until resume).
- Testing keys from the shell: writing `struct input_event`s to `/dev/input/event0` injects them
  (Power press/release files in `/tmp`), so key paths can be checked without touching the phone.
- Confirmed by hand (2026-12-05): touch answers, no flashing with double buffering, progress saved
  to intsd (state.tsv + reviews.log).

## Our image in `boot` (2026-12-05)

- `scripts/deploy.py boot|recovery [IMG] [--reboot]`: x5push the image, `dd` it to p7/p8 from the
  x5init shell (checks PARTNAME and the slot's ramdisk name), read-back md5. ~3 s per slot, no mtkclient.
- Written: recovery first (fallback), then boot, both `build/x5init-*.img` with the app.
  `para` was already zero (x5init cleared the BCB), so LK boots `boot` normally; the phone came up in
  ~9 s straight into the app; progress and the RTC time survived the reboot.
- Android no longer runs, so nothing restores stock recovery any more. Back to Android:
  `cd /data/x5/mtkclient && uv run python mtk.py w boot,recovery /data/x5/backup/boot.bin,/data/x5/backup/recovery.bin`
  (phone off, plugged in with no key held).
- Still to check: cold power-on, and what LK does when plugged in while off (charger mode;
  `/proc/cmdline` had no `androidboot.mode` on a normal boot, `boot_reason=4` after a reboot).
- Charger boot: with the phone off, plugging in any power makes LK boot `boot` with
  `boot_reason=1` and `/sys/class/BOOT/BOOT/boot/boot_mode` = 8 (KERNEL_POWER_OFF_CHARGING; 9 = low
  battery). No `androidboot.mode` on the cmdline (unlike the J2). Touch is loaded in this mode too.
  The app shows a keys-only charging screen (`app/src/charger.rs`): battery, cards due; dark after
  15 s, any key wakes, Power on a lit screen = reboot into the app, unplug = power off. A reboot
  with USB connected boots normally (`boot_reason=4`, boot_mode 0).
