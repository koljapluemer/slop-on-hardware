# Plan: notes as the whole OS, synced to other devices

Decided 2026-12-08. Priorities: lean stack, boot time, battery life. No hardware changes
(no card swaps). The Arch ISO on the stick was only for the inventory; it is a parts bin, not
the target.

## Target system

- **Linux as a hardware layer only.** Bare EFI (app as an EFI program) was rejected: no Wi-Fi
  driver for the BCM4322 and no power management (no C-states, no cpufreq, no sleep) in the
  firmware.
- **One custom kernel**, everything built in, no modules: start from Arch's 7.3.6 config +
  the live system's `lsmod`, `make localyesconfig`, then prune (no Bluetooth, iSight, FireWire,
  DVD, sound). b43 firmware via `CONFIG_EXTRA_FIRMWARE`, initramfs embedded
  (`CONFIG_INITRAMFS_SOURCE`), EFI stub. Result: one `EFI/BOOT/BOOTX64.EFI` that Apple's
  firmware loads directly. No boot loader, no menu.
- **Userland:** notes (static Rust), static `wpa_supplicant`, `syncthing`, busybox for rescue.
  Homegrown via `build.sh`, not Buildroot/Alpine (those stay sources of parts if needed).
- **Storage on the internal SSD**, not the stick: wipe macOS, GPT with a ~100 MB ESP (FAT32,
  kernel) and the rest ext4 (`/notes`, Syncthing state). ext4 avoids FAT's 2 s mtimes,
  forbidden filename characters and case folding. `ahci` and `ext4` are already built into
  Arch's kernel. The X25-M has 50 reallocated sectors and 74 % wear: sync is also the backup.
- **The stick becomes the installer / rescue disk** (Option-key boot), never the source of
  truth. Later: updates pushed over the network.

## Notes as a folder

- `/notes/*.md`, one note per file, title on the first line. File name gets a stable id prefix
  (`202612081430 slug.md`) so zettelkasten links survive retitling; no automatic renames.
- List view (newest first), new-note key, Enter opens.
- Own temp file becomes `.name.tmp`; the list ignores dotfiles (Syncthing uses `.syncthing.*`).
- Reload the open note when its mtime changes (poll ~1 s). The buffer is nearly always saved
  (autosave after 1 s), so the reload is silent; if both sides changed, save ours and let
  Syncthing write the conflict copy.
- `*.sync-conflict-*` files show up marked in the list; merging is by hand.

## Sync: Syncthing

Chosen over git (needs an online remote, no phone story), a custom protocol (conflicts are the
hard part), Unison (no phone), Bluetooth (OBEX isn't sync; PAN needs BlueZ + D-Bus just to get
what Wi-Fi gives). Android: Syncthing-Fork. iOS: SyncUp (third party, foreground only).

- Mac config: local discovery on; global discovery, relays, NAT, usage reporting off. FS
  watcher on, full rescan hourly.
- Peer-to-peer: two devices must be online together. An always-on peer (desktop, Pi, NAS)
  makes it seamless.
- On Ctrl+Q, init waits (≤ 10 s) for Syncthing's REST API to report peers in sync, then
  powers off.
- Optional: the desktop auto-commits the synced folder to git for history.

## Network

- Ethernet: `forcedeth`, `udhcpc`, then `ntpd -q` (the RTC resets to 2001) before Syncthing.
- Wi-Fi: built-in BCM4322 (14e4:432b, core rev 16, N-PHY rev 4, radio 2056 rev 3). The ISO has
  no `wl`; b43 is the first try. The inventory showed b43 failing only on missing
  `b43/ucode16_mimo.fw`. kernel.org lists this ID as "partially" supported. Fallback: build
  Broadcom's `wl` for our kernel.
- Battery: bring Wi-Fi up only around syncs if idle Wi-Fi costs much.

## Order

1. **Wi-Fi feasibility** — `tools/get-b43-firmware.sh` cuts the firmware (on the stick as
   `b43/`), `tools/wifi-test.sh` (also on the stick) loads it in the Arch live system, connects,
   and logs a 30 s download + 10 min ping to the stick. Decides b43 vs `wl`.
2. Notes as a folder (independent of everything else).
3. Custom kernel + internal SSD install; stick turns into installer.
4. Ethernet + NTP + Syncthing. Do this close to step 3: between them the notes live on one
   aging disk.
5. Wi-Fi in the real system.
6. Flush-before-poweroff; updates over the network; battery tuning (needs a new battery to
   mean anything: the current one is at 32 % of design).

Open: nouveau (backlight control, GPU power) vs the firmware framebuffer only. Measure.
