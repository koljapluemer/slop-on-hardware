# Roadmap: HTC One X+ (enrc2b)

The goal is custom software as close to the hardware as possible, on a lean stack. It
should be fast, easy on the battery and quick to boot. The makerspace photo gallery is one
target; apps that need no camera are just as valuable. Planned stack, from the bottom:
**HBOOT (stock, untouched) → kernel 3.1.10 from `boot` → our PID 1, which is the app**,
the same pattern as the Galaxy J2 and Y330. There is no Android userspace.

## Device

| | |
|---|---|
| Model | HTC One X+, `enrc2b_u`, modelid PM3511000, Tegra 3 (AP37), 1 GiB RAM, 64 GB eMMC |
| CID | `O2___102` (O2 Germany); original firmware 1.17.206.1, which O2 never released publicly |
| Bootloader | HBOOT 1.35.0000, **UNLOCKED**, **S-ON**, radio 3.1204.168.32 |
| Installed (2026-12-09) | CarbonROM 5.1.1 (`carbon_enrc2b-userdebug 5.1.1 LMY48Y`, 2016-01-10) installed by a previous owner. Android hung on the boot animation |
| Kernel in `boot` | `3.1.10-g535135e`, built 2016-01-10, LZMA zImage, **embedded config** (`IKCFG`) |
| Recovery | **TWRP 2.5.0.0** flashed 2026-12-09; the stock recovery was not saved |

## Findings (2026-12-09)

- **`fastboot boot` does not work on HBOOT 1.35.** It accepts the image ("Booting OKAY"),
  then hangs on the white HTC logo with no USB. This happened with TWRP 3.0.2, TWRP 2.5.0.0
  and the backed-up Carbon `boot`, which boots fine from flash. Every test build has to be
  flashed with `fastboot flash boot`; restore from `mmcblk0p4.bin`.
- **USB:** the HBOOT menu does not enumerate reliably (`error -71/-110`). Select
  **FASTBOOT** first; it enumerates as `0bb4:0fff`. If nothing appears, reseat the plug.
- **Leaving the bootloader:** hold power and volume-down until the menu appears. The
  "Fast boot" setting in Android can skip the bootloader.
- **Wiped:** `userdata` was formatted with `make_ext4fs -l 60460875776` (16 KiB footer
  kept), and so was `cache`. Before the wipe, `userdata` held no DCIM folder. The 2 files
  in `Pictures` were copied to the owner's machine.

## Backup

`/data/enrc2b/backup/20261209-twrp/` (outside the repo) holds every partition except
`userdata` (p14), plus the unpartitioned eMMC head (sectors 0–28671, which holds the
BCT/HBOOT) and tail (from sector 122093568, which holds the GPT at sector 122097663).
All 20 images except `cache` match MD5 sums computed on the phone (`phone.md5`);
`SHA256SUMS` covers all of them. TWRP images are in `/data/enrc2b/twrp/`, checked against
twrp.me's SHA-256 sums.

Partitions (name → p#): WLN 1, WDM 2, RCA 3, **LNX (boot) 4**, **SOS (recovery) 5**,
PG1–3 6–8, SIF 9, SP1 10, RV1 11, APP (system) 12, CAC (cache) 13, UDA (userdata) 14,
DUM 15, MSC 16, RFS 17, DLG 18, PDT 19, LKM 20.

## Next

1. **First boot of our own PID 1** (`bringup/`): `build-boot.py` puts the Carbon kernel and
   a ramdisk with `init` (busybox script), busybox and `rebootto` into an image. The init
   draws alternating static and black for about 60 s, logs to `/cache/witness/` (`log.txt`,
   `inventory.txt`, `dmesg.txt`), then reboots to recovery so TWRP can read the log.
   `rebootto` is freestanding (no libc), because static glibc refuses kernels older than 3.2.
2. Framebuffer drawing, touch input, backlight and blanking, then the app.

## Kernel drivers (from the embedded config, `/data/enrc2b/kernel/config-carbon-3.1.10`)

Screen `FB_TEGRA`/`TEGRA_DC` (fb0); touch Synaptics 3k (evdev); backlight `BACKLIGHT_TEGRA_PWM`;
battery and charger TPS80032 plus `HTC_BATT_CORE`; cpufreq with all governors (default
`performance`); suspend and wakelocks; light sensors ISL29028/LTR558; accelerometer, compass
and gyro (MPU3050). Camera: `TEGRA_CAMERA` with OV8838 (rear), S5K6A1GX03 (front), AD5823
focus and rawchip. These are NVIDIA control interfaces for the closed camera HAL, not V4L2
capture. **A USB webcam would work: `USB_VIDEO_CLASS=y` with `USB_TEGRA_OTG`/`USB_OTG_HOST`.**
USB gadget: Android composite (adb, serial, RNDIS, ECM, mass storage). No `DEVTMPFS`: PID 1
runs `mdev -s`.
