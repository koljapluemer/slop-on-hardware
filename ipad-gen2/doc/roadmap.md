# Roadmap / open work

State (2026-12-04): Linux 6.12 boots from jailbroken iOS 8.4.1 into RAM; `hello/` draws and takes touch.
Facts and workflow: `../NOTES.md`.

## 1. Own the screen and the buttons

- [ ] Stop `fbkeyboard` and `p105-keys` (or start our app in their place from `p105-stage2`), then read
      the real gpio-keys codes for Home, Hold, volume up/down and the side switch.
- [ ] Decide what the app keeps from Cascadia's stage 2 (USB gadget + dropbear for development,
      Wi-Fi, backlight/volume handling) and what it replaces. Long-term: app as PID 1 like on the J2.

## 2. Port the flashcard app

- [ ] Share code with `../samsung-galaxy-j2-flashcard-trainer/init` instead of copying: the J2-specific
      parts are the 540×960 layout constants (`gfx.rs` W/H, `app.rs`), the R/B-swapped pixel format,
      input device names (`sec_touchscreen`, `sci-keypad`), the Android USB gadget, charger mode, the
      backlight path and SD-card storage.
- [ ] Layout for 1024×768 landscape (or rotate to portrait 768×1024).
- [ ] Touch: scale 0..4096 to pixels (ranges via `EVIOCGABS`, as `hello/` does).
- [ ] Note: J2 `gfx.rs` reads `fix.line_length` at byte offset 48; on 32-bit ARM it is at **44**
      (48 is `mmio_start`). The J2 "line_length = 0" quirk may be this misread — check on the J2.

## 3. Keep the review history

No storage of its own under Linux yet. Options:
- [ ] iOS's partition from Linux (Cascadia's `linux -w` route remounts System read-only before
      kloader so Linux may write it) — investigate.
- [ ] Linux on the iPad's NAND, as Cascadia does on the iPad mini (needs the flash type: raw NAND
      vs PPN; Cascadia supports PPN only).
- [ ] Interim: sync state over the USB link or Wi-Fi to the laptop.

## 4. Boot without the laptop

- [ ] Cascadia's `tools/k93-pcless.sh install`: puts the bundle on iOS's System partition and a
      `linux` command; boots Linux from iOS in ~30 s with no computer (Home press needed after
      the dark screen).
- [x] Interim: LaunchDaemon + scheduled PMU wake + kloader (`workshop/tools/bodo-autoboot`), ~2 min of iOS per boot.
- [ ] Skip iOS entirely: DRA v6 untethered iBoot exploit → our patched 8.4.1 iBoot → `upgrade` from System. Plan: `autoboot.md`.
