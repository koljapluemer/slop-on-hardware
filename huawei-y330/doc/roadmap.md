# Roadmap

State (2026-12-06): phone probed over adb + fastboot without root (`../NOTES.md`). Nothing written yet.
Quick jailbreakability check done — verdict: **very jailbreakable, via MTK BROM, not fastboot** (locked LK,
no `oem unlock`, `continue` → "not support on security"). Target stack, bottom-up: BROM → preloader → LK
(stock, untouched) → **stock 3.4 kernel** → **our PID 1 (= the app)**. No Android userspace, `android`
(system) partition unused. No SELinux to fight.

## 0. Safety net first (before any write)

- [ ] Confirm the phone enters **BROM/preloader** mode: phone off, hold a volume key while plugging in USB;
      expect `0e8d:0003` (BROM) or `0e8d:2000` (preloader). Set the mtk udev rule + keep ModemManager off.
- [ ] Check **mtkclient supports MT6572** (hwcode 0x6572) before relying on it; otherwise SP Flash Tool with
      an MT6572 scatter whose offsets match `/proc/dumchar_info`.
- [ ] Full **read-only backup** of every partition incl. preloader, nvram, pro_info, protect_f/s, seccfg, uboot.
- [ ] Prove the BROM path can **write** back (rewrite `bootimg` with its own backup) — the unbrick path.

## 1. Can we boot our own image?

- [ ] Unpack stock `bootimg` (MTK header on kernel + ramdisk, as on the J2/X5). Check for a signature.
- [ ] Do not expect `fastboot boot`/`flash` to work (LK is locked, `continue` refused). Plan on BROM writes.
- [ ] Write a `bootimg` with our ramdisk via BROM; see whether LK verifies boot on this build.
- [ ] Read what LK puts on the kernel cmdline from our ramdisk.

## 2. Bring-up on our init (port of the J2 / X5 init)

- [ ] Framebuffer: `mtkfb` **480×800** 32bpp (stride 1920, 3 buffers). Check channel order and whether a
      pan (`FBIOPAN_DISPLAY`) is needed; MTK display may need the bootloader logo hand-off.
- [ ] Touch: `mtk-tpd` **MT protocol A** (parse `SYN_MT_REPORT` frames, no SLOT), px 0–480 / 0–800.
- [ ] Keys: `mtk-kpd` (event0) has real POWER + VOL +/-; cap MENU/BACK/HOMEPAGE on `mtk-tpd-kpd`.
- [ ] Backlight: `/sys/class/leds/lcd-backlight/brightness` 0–255.
- [ ] Screen-off / suspend handshake (reuse the X5 earlysuspend + wakelock + fb-sleep findings).

## Notes

- Recovery may be rebuilt by Android on normal boot (`/system/etc/install-recovery.sh`) — as on the X5.
  Keep Android from running between writes.
