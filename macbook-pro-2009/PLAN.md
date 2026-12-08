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

## Notes as a folder (done, see README)

- One note per file, `YYYYMMDDHHMM.md` (UTC zettelkasten id, `-2` if taken), title = first line.
  No slug in the name and no renames: names never change, so links and sync stay simple.
- Esc toggles the list (newest first), Ctrl+N new note, list Enter opens, fn+Backspace + Enter
  deletes (also how merged conflict copies go away).
- Temp file is `.NAME.tmp`; the list ignores dotfiles (Syncthing uses `.syncthing.*`).
- inotify on the folder; no polling: the loop sleeps until a key, a folder change, or a due
  autosave. Open note reloads on change when saved; with unsaved typing, the disk version is
  renamed to `NAME.sync-conflict-<utc>-mac.md` before ours is written. Without that, Syncthing
  would treat our write as a newer version of theirs and silently drop their edit.
- Conflict copies (ours and Syncthing's) are marked in the list; merging is by hand.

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
- Wi-Fi: built-in BCM4322 (14e4:432b, core rev 16, N-PHY rev 4, radio 2056 rev 3) works with
  **b43** + firmware 784.2 from wl 6.30.163.46 (tested 2026-12-08, Arch live, kernel 7.3.6):
  5 GHz WPA2-PSK, 54 Mbit/s legacy rates (b43 does no 802.11n), ~2 MB/s download, 600/600 pings
  to the gateway over 10 min (avg 1.5 ms, max 14 ms), no b43 errors. Plenty for text; `wl` not
  needed. The real system needs b43, bcma/ssb, mac80211, cfg80211, the firmware and a
  `wpa_supplicant`.
- Battery: bring Wi-Fi up only around syncs if idle Wi-Fi costs much.

## Order

1. ~~Wi-Fi feasibility~~ — done, b43 works (`tools/get-b43-firmware.sh`, `tools/wifi-test.sh`).
2. ~~Notes as a folder~~ — done; first boot moves the stick's `notes.txt` into `notes/`.
3. ~~Custom kernel + internal SSD install~~ — done, boots cleanly (`kernel/`).
4./5. Wi-Fi + Ethernet + NTP + Syncthing — built, not yet tried on the Mac.
4. Ethernet + NTP + Syncthing. Do this close to step 3: between them the notes live on one
   aging disk.
5. Wi-Fi in the real system.
6. Flush-before-poweroff; updates over the network; battery tuning (needs a new battery to
   mean anything: the current one is at 32 % of design).

Open: nouveau (backlight control, GPU power) vs the firmware framebuffer only. Measure.
