# Roadmap

State (2026-12-05): phone probed over adb + fastboot without root (`../NOTES.md`). Nothing written yet.
Target stack, bottom-up: BROM → preloader → LK (stock, untouched) → **stock 3.10 kernel** → **our PID 1
(= the app)**. No Android userspace, `system` partition unused. Later: our own trimmed kernel.

## 0. Safety net first (before any write)

- [ ] Get a **full read-only backup** of every partition incl. preloader, nvram, proinfo, protect1/2, seccfg, lk.
      Options, in order of preference:
  1. **mtkclient** (BROM/preloader mode, `0e8d:0003`/`0e8d:2000`): `mtk rl backup/`. MT6752 **is supported**
         (2026-12-05: `brom_config.py` has hwcode 0x6752, payload `mt6752_payload.bin`). Cloned to
         `/data/x5/mtkclient` (commit f591dcf); deps not installed yet (`uv sync` there — needs the user's OK).
         Host setup (user, sudo): `sudo cp /data/x5/mtkclient/Setup/Linux/52-mtk.rules /etc/udev/rules.d/ &&
         sudo udevadm control -R` (0e8d → 0666), and keep ModemManager off the preloader port.
         Enter BROM/preloader: phone off, hold Vol Up (or Vol Down) while plugging in USB; else test points.
  2. SP Flash Tool readback with the Blade A450 `MT6752_Android_scatter.txt` (verify offsets vs `/proc/emmc`).
  3. Root (Dirty COW) and `dd` from `/dev/block/mmcblk0*` (not preloader; `mmcblk0boot0` if exposed).
- [ ] Prove BROM/preloader access can **write** back (e.g. rewrite `boot` with its own backup) — that is the
      firmware recovery path, like heimdall/download mode on the J2.

## 1. Can we boot our own image?

- [ ] (2026-12-05) Seeing pixels needs this step: fb0 writes from the adb shell are accepted but invisible
      while Android runs (see NOTES.md).
- [ ] Unpack stock `boot.img` (MTK header on kernel + ramdisk: `88 16 88 58` + "KERNEL"/"ROOTFS" 512-byte
      headers — `bootimg.py` from the J2 needs an MTK-header option). Check whether the image carries a signature.
- [ ] `fastboot boot` a **repacked stock** image (RAM only) → does LK accept it?
- [ ] `fastboot boot` an image with **our ramdisk** (busybox shell + the J2-style serial/USB setup).
- [ ] If LK rejects unsigned images: unlock `seccfg` with mtkclient (backup first), or write boot via BROM
      and see whether LK verifies boot at all on this build.
- [ ] Learn what LK puts on the kernel cmdline (`androidboot.mode`, charger mode, `lcm` name) — read
      `/proc/cmdline` from our ramdisk.

## 2. Bring-up on our init (port of the J2 init)

- [ ] Framebuffer: `mtkfb` 480×854 xRGB, check channel order and whether a pan (`FBIOPAN_DISPLAY`) is
      needed to update (J2 panel was command-mode). MTK display may need `/dev/mtk_disp_mgr` or the
      bootloader logo hand-off — find out.
- [ ] Touch (MT protocol A → parse `SYN_MT_REPORT` frames), keys, backlight, vibrator (not found yet:
      check `/sys/class/timed_output` from root).
- [ ] USB gadget with adb-less serial (acm) or our own shell, like `fcsh.py` on the J2.
- [ ] Charger mode (`off-mode-charge 1`): what boots when plugged in while off.
- [ ] Power off / RTC / battery reading.

## 2b. The app (plan of 2026-12-05)

- [x] Slower, time-based spin (0.25 rad/s).
- [x] Step 1: question text + two answer cards over the 3D stage (`app/`, renderer split into `brain3d/`).
- [x] Step 2: touch (confirmed by hand); Power = early-suspend screen off/on (confirmed with simulated key events).
- [x] Step 3: FSRS flow + store on intsd (pickStep port, unit-tested; state reloaded after app restart: 7 cards).
- [x] Step 4: our image in `boot` (ROOTFS) and recovery via `scripts/deploy.py`; boots straight into the app. Cold boot confirmed; charger boot → charging screen (app/src/charger.rs).

## 3. Bloat removal

- With our own PID 1, all of Android userspace (146 system packages, Taiwan Mobile apps, MTK daemons) never
  starts. Optional: wipe `system`/`userdata`/`cache` to reuse the space; keep `nvram` etc. untouched.
- Deeper: build the kernel ourselves without modem/Wi-Fi/BT/camera/sensor drivers. Source: look for ZTE's
  release for Blade A450 / Blade V2 Lite (`ausshine6752_lwt_cu`), opensource.ztedevice.com.
- Deepest (risky, only with proven BROM recovery): custom LK / skip LK.

## Decisions

- App (decided 2026-12-05): theadoc brain-atlas, dual-choice only — two buttons, random distractor, no intros/facts, FSRS, spinning 3D model (software-rendered, see NOTES.md).
