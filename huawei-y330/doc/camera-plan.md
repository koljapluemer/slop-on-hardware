# Camera bring-up plan — Huawei Y330-U01 photo-gallery appliance

**Status:** Stage 0 done (2026-12-06): sensor identified (**Samsung S5K5CAGX**, see §3), kernel
headers found. Stage 1 is blocked on running code with camera privileges (see §5). No code written yet.

This document is self-contained: it has everything needed to start the camera work without
reading any other file. It describes how to capture a photo from the device's built-in camera
while the device runs **our own single-purpose application as PID 1**, with the stock Android
userspace not started. The rest of the appliance (display, touch, storage, slideshow, JPEG
encoding) is already understood and is not the subject here.

## 1. What we are building

An old Huawei Y330-U01 phone is being repurposed into a **wall-mounted photo gallery for a
makerspace**. It hangs on the wall and shows a rotating gallery of photos. A person can lift it
off the wall, photograph a project they are working on, annotate the picture on-screen, and put
it back; the new picture then joins the random rotation.

We own the device outright and are free to replace its software. The chosen architecture —
matching two sibling devices in this repo (`samsung-galaxy-j2-flashcard-trainer/`,
`taiwan-mobile/`) — is a **custom Linux application running as PID 1 on the stock kernel**, with
no Android framework running. Everything the appliance needs we drive directly from the kernel.

The only subsystem that is non-trivial under this architecture is the camera, because on this
MediaTek platform the camera control code lives in vendor userspace libraries rather than behind
a standard kernel video interface. This plan covers getting a photo out of it.

## 2. Hardware facts (verified over adb/fastboot, 2026-12-06)

| | |
|---|---|
| Model | HUAWEI Y330-U01, product `HUAWEI72_WE_JB3`, build `Y330-U01 V100R001C00B133` |
| SoC | MediaTek **MT6572**, ARMv7 (`armeabi-v7a`), MTK `ALPS.JB3.MP.V1.37` |
| Kernel | Linux **3.4.5**, 32-bit, SMP PREEMPT, gcc 4.6. No `/proc/config.gz` |
| Android (stock) | 4.2.2 (API 17) — present but we do not start it |
| RAM | **479 MB total** (budget carefully: decode images on demand, downscale for the wall view) |
| Display | `/dev/graphics/fb0` (mtkfb), 480×800, 32 bpp, stride 1920, 3 buffers |
| Backlight | `/sys/class/leds/lcd-backlight/brightness`, 0–255 |
| Touch | `mtk-tpd` (event3), MT protocol A, 0–480 / 0–800 px |
| Keys | `mtk-kpd` (event0): POWER, VOL±, HOME, etc. |
| Storage | internal `usrdata` = `mmcblk0p8`, ext4, ~2.3 GB (photos + annotations live here) |
| microSD | real slot on second controller `mtk-msdc.1` → appears as `mmcblk1` when a card is in |
| Filesystems in kernel | ext4, vfat, fuse (so a FAT32 SD mounts directly; no exfat) |

### Writing our image to the device

The bootloader is a minimal MediaTek LK that only supports a reduced fastboot command set (no
image upload via fastboot on this build). Images are written instead through the SoC's built-in
download mode (BROM/preloader) using the standard MediaTek flashing tools (SP Flash Tool, or the
open-source `mtkclient`). Entry: power off, hold a volume key while connecting USB; the port
enumerates as `0e8d:xxxx`. Our targets are the `bootimg` and `recovery` partitions; always read a
full backup of every partition first. This is the same proven write/restore path used for the
sibling MT6752 device in `taiwan-mobile/`.

## 3. Camera subsystem — what the recon found

### Kernel interface (already present, no Android needed)
Character devices exist at boot, owned by `system:camera`:

| node | major | role |
|---|---|---|
| `/dev/kd_camera_hw` | 234 | sensor power, clock, reset, I2C to the sensor; sensor selection |
| `/dev/camera-isp` | 233 | ISP: register read/write, buffer control, IRQ wait |
| `/dev/camera-pipemgr` | 231 | capture pipeline manager |
| `/dev/kd_camera_flashlight` | 245 | flash LED (not needed for this appliance) |
| `/dev/dummy_cam_cal` | 240 | calibration EEPROM stub |

There is **no V4L2** (`/dev/video*` does not exist); control is via these MediaTek char devices.

### The sensor is a YUV sensor — this is the key simplification
The vendor libraries reference exactly two sensor drivers, both of the **YUV** family:

- `SENSOR_DRVNAME_OV2685_YUV` (OmniVision OV2685, 2 MP)
- `SENSOR_DRVNAME_HI258_MIPI_YUV` (Hynix HI-258, 2 MP)

A YUV sensor contains its **own small ISP and runs its own auto-exposure and auto-white-balance**.
It outputs already-processed YUV frames. Consequence: **we do not need to reimplement MediaTek's
3A/ISP tuning.** The platform ISP's job for a YUV sensor is mostly to receive frames and move them
to memory; the library strings confirm a sensor **bypass scenario** (`configSensor(byPassDelay,
byPassScenario, …)`, `SENSOR_CMD_GET_RAW_INFO`, `SensorHalImp::getRawInfo`). That turns a very hard
problem (full ISP pipeline) into a modest one (power the sensor, start streaming, copy a frame).

**Fitted sensor (Stage 0, 2026-12-06): Samsung S5K5CAGX** (3 MP YUV, sensor ID `0x05CA`, driver
`s5k5cagxyuv`). `libcameracustom.so` actually lists four YUV drivers (S5K5CAGX, MT9D113 MIPI,
HI-258 MIPI, OV2685), not two. The camera HAL logs `Main sensor resolution, Preview: 1020/765,
Full: 2040/1530`, and the MTK S5K5CAGX kernel driver defines full size as `(2048-8)×(1536-6)` =
2040×1530 and preview as half that. The other three are 1600×1200 parts. Consistent evidence:
stock photos are 2048×1536 (`picture-size-values=640x480,1600x960,2048x1536`); the HAL sets the
interface with `setCSI2Config` (MIPI), MCLK 26 MHz; pass-1 preview buffers are 1558560 B =
1020×764×2 (YUV422). Fixed focus (`focus-mode-values=infinity`). The sensor-search log line itself
was not captured: the probe runs once in mediaserver at boot, before adbd attaches, and the ring
buffer had already wrapped. Re-confirm with `KDIMGSENSORIOC_X_SET_DRIVER` / `GETINFO` in Stage 1.

**The sensor register tables are in the kernel, not in userspace.** On MTK, YUV sensor drivers
(`s5k5cagx_Sensor.c`, with its init/preview/capture tables) are compiled into the kernel and run from
`kd_camera_hw` ioctls. Userspace only selects the driver and asks for a scenario
(`KDIMGSENSORIOC_X_SET_DRIVER` → `T_OPEN` → `X_CONTROL(scenario)` → `X_FEATURECONCTROL`). So
Approach B does **not** need tables pulled out of `libcameracustom.so`; that library holds only
HAL-side feature/tuning tables.

### The vendor driver library is largely self-contained
`libcamdrv.so` (95 KB) is the low-level driver. Its shared-library dependencies are only logging
and MediaTek buffer plumbing — **no binder, no Android runtime, no property service**:

```
libstlport  liblog  libcutils  libm4u  libbwc  libcam.utils
libion  libaed  libcameracustom  libcam_camera_exif  libmatv_cust  libc/libm/libstdc++
```

Buffers are allocated through **ION** (`/dev/ion`, `ION_IOC_CUSTOM`) and mapped through the
**M4U** IOMMU (`libm4u`). The sensor register sequences live in `libcameracustom.so`. The ISP
ioctl vocabulary seen in the binary: `ISP_IOC_READ_REG`, `ISP_IOC_WRITE_REG`, `ISP_IOC_WAIT_IRQ`,
`ISP_IOC_CLEAR_IRQ`, `ISP_IOC_READ_IRQ`, `ISP_IOC_BUFFER_CTRL`, `ISP_IOC_RESET`, `ISP_IOC_HOLD_REG`,
`ISP_IOC_REF_CNT_CTRL`, `ISP_IOC_DUMP_REG`.

The Android-facing module `camera.default.so` sits *above* `libcamdrv` and does pull in the
Android camera service stack (`libcamera_client`, `libcam.client`, `libcam.camadapter`, …) — we
ignore that whole upper layer.

Copies of the relevant libraries were pulled to `../probe/20261206/cam-libs/` for offline
analysis (vendor binaries; kept local, not committed).

## 4. Two implementation approaches

### Approach A — reuse the vendor driver library from our own process (recommended first)
Load `libcamdrv.so` and its dependency closure into our PID-1 application and call its
sensor/driver entry points directly, bypassing the entire Android camera service. We reuse
MediaTek's own sensor power-up and register sequences (the hardest part to get right) but drive
them from our process.

- Pros: fastest route to a first photo; no need to transcribe sensor register tables.
- Cons: carries a handful of vendor `.so` files in our image; need to satisfy their symbol needs
  (provide or stub `libcutils`/`liblog`; supply working `libion`/`libm4u` against our kernel).
- Risk: the driver API is a C++ ABI (mangled `NSCam…` / `SensorHalImp` symbols) and undocumented;
  we reconstruct the call sequence from the binary and from the MediaTek kernel source.

### Approach B — talk to the kernel directly (optional, later; zero vendor blobs)
Open `/dev/kd_camera_hw` to power and select the sensor, push the sensor's I2C init sequence
(extracted from `libcameracustom.so`), configure `/dev/camera-isp` for pass-through, allocate an
ION buffer, start streaming, and copy out one YUV frame.

- Pros: no vendor userspace at all; fully ours; smallest image.
- Cons: more reverse-engineering — must extract the sensor init tables and match the ISP ioctl
  struct layouts exactly against the kernel.
- This is the clean end-state; reach it by migrating from Approach A once capture works.

Either way, once we hold a YUV frame we **encode JPEG ourselves** with a library we ship
(`libjpeg` / mozjpeg, built for `armeabi-v7a`), and write the file to `usrdata` or the SD card.

## 5. Staged steps

**Stage 0 — identify the sensor and read the kernel source (no device writes)**
- [x] Confirm which sensor is fitted → **S5K5CAGX** (§3). `dmesg` is not readable as shell
      (`dmesg_restrict=1`); identified from the HAL's logged resolution instead.
- [x] Kernel headers. No Y330-U01 source package found yet (Huawei's portal
      consumer.huawei.com/en/opensource; fallback is mobile@huawei.com). Used a public **MT6572 ALPS
      JB3** tree instead: github.com/ChiefzReloaded/MTK_mt6572_kernel_master @ `d973fed`. It is the
      same reference design: board `cci72_we_jb3` vs. our product `HUAWEI72_WE_JB3`. Copies of
      `kd_imgsensor*.h`, `camera_isp.h`, `camera_pipe_mgr.h`, `ion_drv.h`, `kd_camera_hw.[ch]` and
      `s5k5cagx_Sensor.[ch]` are in `../probe/20261206/kernel-ref/` (local, not committed).
      **Caveat:** Huawei may have changed structs or sensor tables. Check ioctl numbers/sizes against
      our own kernel (extract `zImage` from the `bootimg` backup and look at the handlers) before
      trusting them.
- [x] ~~Extract sensor init tables from `libcameracustom.so`~~: not needed. They live in the
      kernel driver (§3).

**Stage 1 — minimal capture path, proven on a running stock system first**

> **Blocker (2026-12-06):** the original idea of running the test from `adb shell` does not work.
> `/dev/kd_camera_hw` is `crw-rw---- system:camera`, `/dev/ion` and `/dev/M4U_device` are root-owned,
> and adb shell is uid 2000 with no `camera` group. Code needs root or `system/camera` to touch
> the camera. The way in is our own boot image: once the BROM write path works (roadmap §0/§1), a
> stock `bootimg` whose ramdisk `init.rc` also starts our test binary as root gives "stock Android
> running + our test with privileges". That is the Stage 1 harness. So roadmap §0 (BROM backup +
> write-back proof) comes first.
- [ ] Build a tiny standalone ARM test program (not PID 1 yet) that runs from `adb shell` on the
      stock system and, via Approach A, opens the sensor through `libcamdrv` and grabs one frame to
      a file. Running it alongside stock Android first lets us lean on the vendor libs being present
      and compare against known-good behaviour.
- [ ] Dump the raw YUV frame, convert on the host, and eyeball it. Goal: a recognisable image.
      Image quality only has to be "good enough for a makerspace wall", not perfect.

**Stage 2 — capture under our own init**
- [ ] Bring the proven capture path into our PID-1 application image, shipping the required vendor
      `.so` files (Approach A) or the direct-ioctl implementation (Approach B).
- [ ] Verify ION/M4U buffer allocation works against our kernel outside Android (these drivers are
      in-kernel, so they should; confirm permissions and any init ordering the vendor libs assume).
- [ ] Encode the frame to JPEG with our bundled encoder; write it to `usrdata`/SD.

**Stage 3 — appliance integration**
- [ ] Wire capture to a touch button in the gallery UI; add on-screen annotation (draw + a simple
      on-screen keyboard we render to `fb0`).
- [ ] Persist photos + annotations to `mmcblk0p8` (ext4) and/or SD (`mmcblk1p1`, vfat).
- [ ] Random slideshow from the saved set; decode on demand and downscale for 480×800 to respect
      the 479 MB RAM budget.
- [ ] Wall-mounted power behaviour: it is always plugged in, so handle continuous charging, screen
      dimming / periodic off to avoid burn-in, and wake on touch (reuse the screen-off/wakelock
      findings from `taiwan-mobile/`).

## 6. Open questions to resolve as we go
- ~~Exact fitted sensor~~ → S5K5CAGX, 2040×1530 full / 1020×765 preview, YUV422 over MIPI. Still to
  confirm: the exact YUV byte order (UYVY vs YUYV) and whether the Huawei kernel tables differ.
- Whether `libcamdrv` can initialise the sensor with the ISP in pure bypass (simplest) or whether a
  minimal ISP configuration is still required for a YUV sensor on this platform.
- The C++ call sequence into `libcamdrv` (which object to construct, open/config/start/dequeue
  order) — reconstruct from the binary's exported symbols and the kernel source.
- ION buffer sizing and whether M4U mapping is mandatory for the ISP write path on MT6572.

## 7. References in this repo
- `../NOTES.md` — full hardware survey and the device-write (download-mode) procedure.
- `../doc/roadmap.md` — overall device roadmap.
- `../../taiwan-mobile/` — sibling MT6752 device: proven download-mode write/restore, boot image
  packing (`scripts/bootimg.py`), screen-off/wakelock handling, PID-1 init pattern.
- `../../samsung-galaxy-j2-flashcard-trainer/` — original PID-1 single-purpose-app recipe.
- `../probe/20261206/cam-libs/` — local copies of the vendor camera libraries for analysis.
