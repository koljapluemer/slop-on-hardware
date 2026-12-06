# Huawei Ascend Y330-U01 — hardware notes

Goal: one custom single-purpose app straight on the firmware (same recipe as
`../samsung-galaxy-j2-flashcard-trainer/` and `../taiwan-mobile/`), Android userspace never started.
Roadmap: `doc/roadmap.md`. Raw probe output: `probe/<date>/`.

## Bring-up survey (verified 2026-12-06, adb + fastboot, no root)

App purpose: a wall-mounted **photo-gallery appliance for a makerspace** (rotating gallery; lift it
off the wall, photograph a project, annotate, it joins the rotation). Camera + storage matter more
than usual — see `doc/camera-plan.md`.

**How we write our image:** the stock LK bootloader only offers a reduced fastboot command set (no
image upload via fastboot on this build), so images go on through the SoC's download mode
(BROM/preloader) with the standard MediaTek flashing tools (SP Flash Tool or `mtkclient`) — the same
read/write/restore path proven on the MT6752 device in `../taiwan-mobile/`. Targets: `bootimg`,
`recovery`. The old stack helps us: Android 4.2.2 / kernel 3.4.5 with **no SELinux**, so our PID-1
init runs unconstrained.
- **Download mode, first contact (2026-12-06)** with `/data/x5/mtkclient` (f591dcf, `uv run python mtk.py …`):
  the phone powered off with USB plugged in, no keys → **preloader** `0e8d:2000`, caught every time. Target
  config `0x0`: **SBC, SLA, DAA, mem read/write auth all off**.
  **But the stock (Huawei) preloader rejects mtkclient's bundled DA** (`MTK_AllInOne_DA_mt6590.bin`):
  `DA_IMAGE_SIG_VERIFY_FAIL (0x2001)`. `--crash` / `mtk.py crash` could not crash the preloader into BROM
  either. Holding a volume key while plugging in **still gives the preloader**, not BROM `0e8d:0003`
  (Vol Up, Vol Down and both together all tried, 2026-12-06 → BROM is not reachable by keys on this board). Holding a key at a normal power-on
  instead enters LK fastboot.
  After any mtkclient session the phone **hangs on a dead preloader port** (mtkclient disables the
  watchdog; Power does nothing) → **pull the battery** to reset.
  Options: a MediaTek-signed DA (SP Flash Tool's `MTK_AllInOne_DA.bin`, via `--loader`), or a BROM
  test point on the board.
- Superseded note: confirm the download-mode port enumerates (`0e8d:xxxx`, phone off + hold a volume key
  while plugging in) and that the flashing tool talks to it. First step before any write.

## Device facts

| | |
|---|---|
| Model | **HUAWEI Y330-U01** (Ascend Y330), codename `hwY330-U01`, product `HUAWEI72_WE_JB3`, build `Y330-U01 V100R001C00B133` |
| SoC | MediaTek **MT6572** (`ro.hardware=mt6572`, chip_ver S01), ARMv7 `armeabi-v7a` (+`armeabi`). MTK `ALPS.JB3.MP.V1.37` |
| Kernel | `3.4.5 #1 SMP PREEMPT Thu Aug 14 2014`, gcc 4.6. No `/proc/config.gz` |
| Android | **4.2.2** (API 17), `user` build, `release-keys`. **No SELinux** (predates it: no `getenforce`, no enforce node) |
| Security | `ro.secure=1`, `ro.debuggable=0`. adb shell = uid 2000 (shell), no `su` anywhere. `kptr_restrict=2`, `dmesg_restrict=1` |
| Display | `/dev/graphics/fb0` **mtkfb**, **480×800**, 32 bpp, stride 1920, virtual 480×2400 (3 buffers) |
| Backlight | `/sys/class/leds/lcd-backlight/brightness` 0–255 |
| Touch | **mtk-tpd** (event3), coords in px 0–480 / 0–800, **MT protocol A** (`ABS_MT_TRACKING_ID` max 0, no SLOT) — like the X5. Also BTN_TOUCH + capacitive MENU/BACK/HOMEPAGE. `mtk-tpd-kpd` (event4) = the cap keys |
| Keys | **mtk-kpd** (event0): HOME, VOLUMEDOWN, VOLUMEUP, **POWER**, MENU, BACK, CAMERA, SEND, + dpad. `ACCDET` (event1) = headset media keys |
| USB gadget | normal `12d1:1038` (mass_storage,adb); fastboot reports product `mt6572v1_phone` |
| adb | authorized for this PC. Toolbox is minimal (no `getenforce`/`wm`/`basename`/`which`) → push busybox for a real survey |

## Camera (Stage 0, 2026-12-06): details in `doc/camera-plan.md`

- Main camera = **Samsung S5K5CAGX** 3 MP YUV (2040×1530 full, 1020×765 preview, MIPI, MCLK 26 MHz,
  fixed focus). Stock app saves 2048×1536 JPEGs to `/sdcard/DCIM/Camera`.
- Camera nodes need `system:camera` (kd_camera_hw 0660) or root (ion, M4U_device) → nothing camera-side
  runs from adb shell. Test code needs our own boot image.
- `/proc/driver/camsensor` (world-readable) returns uninitialised kernel memory: harmless, just noise.
- Sensor init tables are in the kernel driver, so no userspace tables are needed.

## Partitions (`/proc/dumchar_info`, legacy MTK dumchar — all mapped to `mmcblk0` by offset, type 2/EMMC)

No GPT `by-name`. Sizes from fastboot `getvar all`.

| name | size | notes |
|---|---|---|
| preloader | 20 MB | eMMC boot area (`/dev/misc-sd`). **Never write** except via BROM |
| mbr / ebr1 / ebr2 | 512 KB ea | partition table |
| pro_info | 3 MB | **never write** (factory info) |
| nvram | 5 MB | **never write** (IMEI, calibration). Back up first |
| protect_f / protect_s | 10 MB ea | **never write** (modem NV) |
| seccfg | 128 KB | lock state |
| uboot | 384 KB | bootloader / LK (fastboot lives here). **Never write** unless BROM recovery proven |
| **bootimg** | 8 MB | our target |
| **recovery** | 16 MB | fallback slot |
| sec_ro | 6 MB | |
| misc | 512 KB | BCB (boot-mode messages) |
| uart_log | 6 MB | |
| logo | 3 MB | boot logo — could become our splash |
| expdb | 10 MB | crash dumps |
| android | 1 GB | system (`mmcblk0p5`) — unused once we boot our init |
| cust | 192 MB | `mmcblk0p6` |
| cache | 126 MB | `mmcblk0p7` |
| usrdata | ~2.3 GB | `mmcblk0p8`, ext4 — could hold our app's data |
| bmtpool | 21 MB | bad-block management. **Never write** |

## Bootloader / fastboot (2026-12-06)

- `adb reboot bootloader` → MTK LK fastboot, screen "**FASTBOOT&RESCUE MODE**". `fastboot devices` works
  (`mt6572v1_phone`), `getvar all` OK (`version 0.5`, `kernel lk`, `product HUAWEI72_WE_JB3`).
- **Locked, and no way out over USB:** `getvar` has no `unlocked`/`secure`/`max-download-size`.
  `fastboot oem unlock` **hangs with no response** (LK doesn't implement it). `fastboot continue` →
  **`FAILED (remote: 'not support on security')`**. `fastboot reboot` did not leave fastboot either.
  → to exit the bootloader, **power-cycle physically** (hold Power ~10 s, or pull the battery) then boot
  normally. (2026-12-06: `fastboot reboot`/`continue` both failed; battery pull → clean boot to Android.)
- Expect `fastboot flash`/`boot` to be refused too (not tested, to avoid thrashing). ⇒ don't rely on
  fastboot; use the BROM path.

## Next steps

1. Confirm BROM port + mtkclient handshake (phone off, hold vol key, plug in). Read back a backup first.
2. Full read-only probe with busybox pushed (adapt `../taiwan-mobile/scripts/probe.sh`).
3. Build a `bootimg` with our init (reuse J2/X5 recipe); write via mtkclient; keep stock `bootimg`/`recovery`
   backups. Remember Android may rebuild recovery on normal boot (check `/system/etc/install-recovery.sh`).
