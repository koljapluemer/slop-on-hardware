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

## First boot of our own PID 1: it works (2026-12-09 18:18, `witness1`)

`witness1.img` (sha256 `6a1bd51d…`) flashed to `boot`. The full cycle ran: PID 1 started
**4.23 s after kernel start**, wrote the inventory, drew to fb0 and rebooted into TWRP by
itself after 112 s. The trace is in `/data/enrc2b/witness1/witness/`.

- **Display:** `tegra_fb` 720×1280, 32 bpp, stride 2880, virtual 720×2560 (2 pages). fb1
  exists (HDMI/MHL). Backlight `/sys/class/backlight/tegra-pwm-bl`, 0–255.
- **Input:** `synaptics-rmi-touchscreen` = event3, `gpio-keys` (power and volume) = event2,
  light sensor = event4, proximity = event5. dmesg shows `Failed to obtain touchpad IRQ 169
  (-16)` and a periodic "touch watchdog". Whether touch delivers events is untested.
- **LEDs:** amber, green, button-backlight, flashlight. Good for status signals.
- **Battery:** TPS80032, health Good. With the kernel alone, power_supply shows placeholder
  values (66 %, 4000 mV, `Not charging`, usb online 0). Charging is solved by witness 2 (below).
- **CPU:** 51 MHz – 1.7 GHz, default governor `performance`; reached 64 °C under the
  drawing loop. PID 1 should pick `ondemand`/`powersave`.
- Drawing full-screen noise with busybox `cat` is slow: one 15-cycle loop took 108 s, not 60.

## Charging without Android: it works (2026-12-09 18:23, `witness2`)

HTC runs the charging algorithm in userspace: `/system/bin/htcbatt` (from Carbon's
`system`, started by `init.tegra3-common.rc`) talks to `/dev/htc_batt` and
`/dev/tps80032_gauge` through ioctls. The binary is **statically linked (88 KiB)**, so our
PID 1 can start it as a child. `/system/etc/hl{dm,tof,trd}.bin` are bundled too; whether
they are needed is untested. It runs without Android properties or `/data` (tmpfs), and
prints nothing.

Result (`/data/enrc2b/witness2/witness/samples.txt`): 30 s baseline without htcbatt was
frozen at the placeholders. **10 s after htcbatt started, the battery reported `Charging`
with usb=1**, real gauge values: 89→90 %, 4161→4228 mV, **+275 mA** from the laptop port,
temperature 36→33 °C. Kernel: `chg_src=1, chg_en=1`. htcbatt stayed alive for the whole
4 min. The ondemand governor works.

## Carbon boots again, and the camera works (2026-12-09 18:46)

**Why Carbon hung on its boot animation:** `RFS` (p17, 6 MiB, the modem's file area, `/rfs`
in `fstab.enrc2b`) was all zeros, so it had no filesystem. `fs_mgr_mount_all` returned 255,
and Lollipop init then never starts class `main` (zygote, mediaserver). This was not
caused by our wipe; the phone hung the same way before. **Fix:** `make_ext4fs
/dev/block/mmcblk0p17`. Carbon then reached `sys.boot_completed=1` in about 3.5 min, which
includes the first-boot dexopt.

**Debug boot image** (`/data/enrc2b/kernel/carbon-adb2.img`, currently flashed): Carbon's
kernel and ramdisk with `default.prop` changed to `ro.adb.secure=0`, `ro.secure=0` and
`persist.sys.usb.config=mtp,adb`. That gives root adb with no keys and no setup. **Lesson:
never put a cmdline in the boot image header.** HBOOT then uses it *instead of* its own
(mem=, tegra_fbmem=, …), and the kernel hangs on the white logo (`carbon-adb.img` with
`androidboot.selinux=permissive`).

**Camera check 1 passed.** The camera service sees 2 cameras (back at 90°, front at 270°).
Camera2 took 8 MP JPEGs (2448×3264). A covered-lens photo came out black; the owner then took
two photos that "work very well". So the sensor, rawchip, NVIDIA blobs and JPEG encoder are
fine.

While the camera is open, mediaserver holds `/dev/ov8838`, `ad5823`, `rawchip0`,
`tegra_camera`, `nvhost-vi`, `nvhost-ctrl`, `nvhost-gr2d/gr3d`, `nvmap`,
`tegra_avpchannel`, `tegra_rpc` (4) and `tegra_sema` (53), plus `binder`, `ashmem` and
`__properties__`. It maps 136 libraries (35 MiB, list in `camera-mediaserver-libs.txt`),
many of them for media playback. The camera-only set will be smaller.

## Camera check 2 passed: the HAL opens the camera under our PID 1 (2026-12-09 19:20)

`witness9`: `camprobe` (`camera/`, NDK, runs on Carbon's bionic from the mounted `system`)
loaded `camera.tegra.so`, listed the cameras, opened camera 0, read its parameters
(6435 bytes vs 6442 under Android), and released and closed it. rc=0, **1.8 s** from
dlopen to close. Needed, found one blocker per run (witness 3–9):

| Need | Why | Solution |
|---|---|---|
| Carbon `system` | HAL, NVIDIA libraries, bionic, firmware | `mount -o ro /dev/mmcblk0p12 /system` |
| Android properties | the CM wrapper finds `camera.vendor.tegra.so` via `ro.hardware`/`ro.board.platform`; the HAL reads `ro.product.*` | 128 KiB snapshot of Carbon's `/dev/__properties__` (`carbon-properties.bin`), copied to our `/dev` |
| AVP firmware | nvmm boots the AVP coprocessor: `nvavp_os_0ff00000.bin`, `nvavp_vid_ucode.bin` | busybox mdev did not deliver it (timeouts, then a crash); own loader in `init` (`fwload`, reads `FIRMWARE=` from the request's `uevent`) |
| servicemanager | libbinder's `defaultServiceManager()` pings handle 0 forever without one | start `/system/bin/servicemanager` (standalone) |
| no `sensorservice` | `ASDSensorListener` (scene detection) uses `SensorManager`, which waits for `sensorservice` (in system_server) | `libsensorshim.so` via `LD_PRELOAD`: constructor no-op, `getDefaultSensor`/`createEventQueue` → NULL; the HAL logs and skips ASD |
| no SurfaceFlinger | HTC's `libposteffect.so` asks `SurfaceComposerClient` for the display size | the shim answers `getBuiltInDisplay` (NULL) and `getDisplayInfo` (720×1280) |

Still open: the HAL then asks for `nvcpl` (NVIDIA control panel) 7 times; the lookup fails
quickly and is harmless. Under our PID 1 the HAL reports **3 cameras** with
orientation 0 and odd `device_version` values, while Android showed 2 (90°/270°).
That's probably from a missing property or a config file; look at it in check 3.
Diagnostic: `CAMSHIM_BINDER_LOG=1` makes the shim log every binder transaction
(target, code, strings), which is how SurfaceFlinger and `nvcpl` were found. Also: strace of
the HAL hung uninterruptibly once (witness 5); timeouts use SIGKILL now.

## Camera check 3 passed: 8 MP JPEG under our own PID 1 (2026-12-09 19:25)

`witness10`: `camshot` (`camera/camshot.c`) follows CameraService's HAL1 sequence:
set_callbacks (own `get_memory`), largest `picture-size`, preview window, `start_preview`,
3 s for AE, `take_picture`, `CAMERA_MSG_COMPRESSED_IMAGE` → file.
- **`set_preview_window(NULL)` is refused** (-22), and `take_picture` then fails (-16).
- **Own `preview_stream_ops` with Tegra gralloc buffers works:** `gralloc.tegra.so`
  `gpu0` allocates 3× 1280×720 YV12 (usage 0x2200|SW_READ). Preview ran at ~26 fps (78
  frames in 3 s). `take_picture` → **JPEG 3264×2448, 1.52 MB, 0.3 s after the call**. The
  whole run took 4.8 s from start to close. The test photo was dark and unfocused (phone lying
  on its back), but a real optical image. `auto_focus` is not called yet.
- The preview frames sit in our gralloc buffers (YV12). Showing a live preview on fb0 means
  lock + YV12→RGB conversion + scaling, or hiding the preview.

**The gallery idea is feasible on this phone.** Camera stack while taking a photo:
our PID 1 → servicemanager + camshot (bionic, LD_PRELOAD shim) on Carbon's read-only
`system`. No zygote, mediaserver, system_server or SurfaceFlinger.

## Touch works under our own PID 1; userdata mounts (2026-12-09, `witness11`)

`witness11` (sha256 `fe06f465…`): 60 s window (white screen + green LED) recording raw
`event3`/`event2`, then a userdata write/read test. Trace in `/data/enrc2b/witness11/witness/`.
- **Touch delivers events.** IRQ 393 (`synaptics-3200`) counted 1 → 167; `event3` gave
  133 events: 8 taps and a swipe, protocol B style (`ABS_MT_TRACKING_ID` per touch, -1 on
  release, no `MT_SLOT` with one finger), plus `MT_X/MT_Y`, `MT_TOUCH_MAJOR`,
  `MT_WIDTH_MAJOR`, `MT_PRESSURE`. Moves report about every 8.5 ms (~117 Hz). The dmesg line
  `Failed to obtain touchpad IRQ 169` is harmless: the sysfs setup claims the GPIO a second
  time after the driver already holds it. The "touch watchdog" line every 7.5 s is harmless too.
- **Coordinates:** `/sys/android_touch/layout` = `0 1100 0 1770`, so screen pixel =
  x·720/1100, y·1280/1770. The swipe at y ≈ 1820–1835 lies **below the screen, on the
  capacitive back/home/recent bar**: that strip arrives as ordinary touches with y > 1770,
  which gives the app three free buttons.
- **Keys (`event2`):** no events, and the volume and power IRQ counters stayed at 0.
  Not yet known whether the keys were pressed in the window.
- **userdata (p14):** mounts as ext4, 1 MiB written, caches dropped, read back, md5 matches.
  55 GiB free. Use it for the gallery's photos (`/gallery`).

## Gallery app, step 1: Rust PID 1 runs, adb works (2026-12-09, `gallery1`)

`gallery/` is the app (Rust, musl static, adapted from the J2's `fcinit`); built with
`bringup/build-boot.py STOCK OUT --init gallery/target/armv7-unknown-linux-musleabihf/release/gallery
--add /data/enrc2b/carbon-ramdisk/sbin/adbd:sbin/adbd --add /data/enrc2b/camera/carbon-properties.bin:etc/properties.bin`.
- **HBOOT passes `console=none`,** so PID 1 starts without fds 0–2. Rust's runtime then
  opens `/dev/null` and aborts if it can't: PID 1 dies and the phone reboot-loops on the
  white logo. The ramdisk now carries `dev/null`.
- **adb:** Carbon's static `/sbin/adbd` runs under our PID 1 with the properties snapshot
  (`ro.secure=0`, `ro.adb.secure=0`): root shell, push/pull, no keys. HTC's kernel switches
  the gadget only through `/sys/devices/platform/android_usb/usb_function_switch`
  (bitmask, `3` = mass_storage + adb); writing `android0/functions` has no effect.
  `adb shell` needs `devpts` on `/dev/pts`.
- **Redeploy without touching the phone:** `adb exec-out /init reboot bootloader` →
  `fastboot flash boot` → `fastboot reboot`.
- fb0: 2 pages, red at bit 0 (R, G, B bars confirmed by eye). Touch maps to screen pixels;
  the key bar reads back, home, recents in thirds, left to right (confirmed by eye).
- **Clock:** the RTC (`rtc_tps80031`) read 2011-01-05. `date -u -s …; hwclock -u -w` was
  accepted, and the time survived a reboot. Survival across a power-off is untested.

## Makerspace gallery

The phone starts in a shuffled 15-second slideshow. The top-right controls toggle the interval
between 15 and 4 seconds, skip to the next photo, and open the rear-camera viewfinder. Home also
opens the viewfinder. Review the shot, optionally add a caption of up to
80 characters, and save it to show it immediately in the gallery. Tap a photo for deletion
and to advance through the other photos. Deletion is immediate for the first 10 minutes
from capture, then requires PIN `4321`. Deleted photos and captions are recoverable from
`/mnt/userdata/gallery/deleted/`. The slideshow resumes after two idle minutes in capture,
caption, review or PIN entry. Unsaved drafts are discarded on return to the slideshow.
Hold Power for two seconds and release at the prompt to shut down. Power starts the phone
again, and the boot image opens the slideshow directly.

Build a wall image with `sh gallery/build-image.sh gallery/target/gallery-wall.img`.
Append `--debug-adb` to build an image with root ADB for local setup and loading photos.
The wall image disables USB data. The build uses the Carbon assets under `/data/enrc2b`
(`ENRC2B_ASSETS` overrides that path) and leaves the installed Carbon system and userdata
partitions in place when flashed to `boot`.
The caption editor uses LVGL's keyboard and text-area widgets. Its first build needs CMake,
Ninja, and access to the pinned source archives. Cross-compiling also needs Clang and Make.

To load past projects from a debug boot, push JPEGs with distinct filenames into
`/mnt/userdata/gallery/` and reboot. The gallery adopts them at startup. Use JPEGs
already rotated upright. Use `adb exec-out /init reboot bootloader`, then
`fastboot flash boot gallery/target/gallery-wall.img` and `fastboot reboot` to switch
to the wall image after setup.

## Next

Test loop (`bringup/`): `build-boot.py STOCK OUT` → `fastboot flash boot OUT` →
`fastboot reboot` → the init logs to `/cache/witness/` and reboots to recovery itself →
`adb pull /cache/witness`. `rebootto` is freestanding (no libc), because static glibc
refuses kernels older than 3.2.

1. **Charging, long run:** a wall charger (AC detection, current), charge-full behaviour,
   and htcbatt over hours. Unplug/replug handling.
2. **Keys:** confirm volume/power on event2 (witness11 saw none).
3. **Camera:** check orientation and rear-lens clearance in the final mount.

## Kernel drivers (from the embedded config, `/data/enrc2b/kernel/config-carbon-3.1.10`)

Screen `FB_TEGRA`/`TEGRA_DC` (fb0); touch Synaptics 3k (evdev); backlight `BACKLIGHT_TEGRA_PWM`;
battery and charger TPS80032 plus `HTC_BATT_CORE`; cpufreq with all governors (default
`performance`); suspend and wakelocks; light sensors ISL29028/LTR558; accelerometer, compass
and gyro (MPU3050). Camera: `TEGRA_CAMERA` with OV8838 (rear), S5K6A1GX03 (front), AD5823
focus and rawchip. These are NVIDIA control interfaces for the closed camera HAL, not V4L2
capture. **A USB webcam would work: `USB_VIDEO_CLASS=y` with `USB_TEGRA_OTG`/`USB_OTG_HOST`.**
USB gadget: Android composite (adb, serial, RNDIS, ECM, mass storage). No `DEVTMPFS`: PID 1
runs `mdev -s`.
