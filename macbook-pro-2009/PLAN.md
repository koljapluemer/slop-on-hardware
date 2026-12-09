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

- One note per file, `<uuid>.json`, a theadoc-core note `{"kind":"note","id","text",…}` (since
  2026-12-09; before that `YYYYMMDDHHMM.md`, converted once by `tools/migrate-notes.py`). Title =
  `title` if present, else the first line of `text`. The editor changes only `text` and keeps
  every other field, so the file can also live in theadoc's plain-file copy of the Olymp base.
  No renames: names never change, so links and sync stay simple.
- Esc toggles the list (newest first), Ctrl+N new note, list Enter opens, fn+Backspace + Enter
  deletes (also how merged conflict copies go away).
- Temp file is `.NAME.tmp`; the list ignores dotfiles (Syncthing uses `.syncthing.*`).
- inotify on the folder; no polling: the loop sleeps until a key, a folder change, or a due
  autosave. Open note reloads on change when saved; with unsaved typing, the disk version is
  renamed to `NAME.sync-conflict-<utc>-mac.json` before ours is written. Without that, Syncthing
  would treat our write as a newer version of theirs and silently drop their edit.
- Conflict copies (ours and Syncthing's) are marked in the list; merging is by hand.

## Vault: one folder per type (done: notes, todos)

Decided 2026-12-08. The synced folder is `/data/vault` (Syncthing folder id `vault`), with one
subfolder per type of record:

    vault/.stignore                  .notes-pin and .*.tmp, at any depth
    vault/notes/<uuid>.json          theadoc-core notes; the schema only checks kind and id
    vault/todos/schema.json          one schema per folder: a small JSON Schema subset
    vault/todos/YYYYMMDDHHMM.json    (types, required, enum, date) the host can check itself
                                     one record per file, same id and conflict rules as notes

One record per file keeps Syncthing conflicts per record. The host checks every write against
the folder's schema, so a buggy view can't corrupt records; views must show conflict copies.
No migration: the data so far is demo data. A Mac installed before this has `/data/notes` and a
Syncthing config for folder `notes`: delete both (and `sys/syncthing-home`), create an empty
`/data/vault`, then rerun the installer. Done on the Mac 2026-12-08; `vault` syncs with the PC.

## Views: a host with a rail (done: rail, WASM views, todos; chat view planned)

notes is a host for views, any number of them. A rail of their icons (24 × 24 Pixelarticons
masks) sits at the left edge of the screen, outside the 740 px text column; a ring marks the
current view, and the rail scrolls when the icons don't fit. Ctrl+Up / Ctrl+Down step through
all views (wrapping); Ctrl+1…9, Ctrl+0 jump to the first ten (the keyboard's limit, not the
host's); holding Ctrl shows those digits. The console can't send these keys, so notes rebinds
them in the kernel keymap while it runs. The PIN prompt hides the rail. Order: the editor, the
built-ins, then synced views by an optional `order` in their manifest, then by name.

- Built-in views (native Rust, one `View` trait in `notes/src/view.rs`: draw on the canvas,
  take a key, react to a folder change, autosave timer, flush before leaving): the editor
  (first, Esc still opens its list) and the Claude chat.
- Search stays a host overlay (Ctrl+P) over every view, not a slot; later it searches all
  types and opens a result in the view that owns its type.
- Vibe-coded views are WASM modules run by `wasmi` with fuel metering (a runaway view is
  stopped, the host goes back to the editor). Host API: text in the house fonts, rects, icons,
  a text-input widget, keys in; `list/read/write` records of a type. No network, no files
  outside the vault. A view is `views/<name>/manifest.json` (`name`, `icon` by Pixelarticons
  name or an `icon.mask` beside it, optional `order`, `api` version) plus `view.wasm`. The host refuses
  views that need a newer API.
- Delivery: `/data/views` is a second Syncthing folder, Send Only on the PC, Receive Only on the
  Mac, shared with the PC only. inotify loads new views live; fsWatcherDelayS 1. Optional:
  ed25519 signatures with the public key in BOOTX64.EFI.
- In guest mode views read the demo notebook; the chat view is hidden.
- Dev loop on the PC: the host builds for x86_64 Linux, `notes --shot` renders a view headless.
- Built 2026-12-08 (host API 1, `notes/src/wasm.rs`): fuel 50 M per call, 16 MiB memory. Views
  pull results with `take` (no `alloc` export). The canvas is lent to the view only for the
  length of a call. The host also refuses a `notes` type and `schema` as an id. Icons by name:
  all 1036 Pixelarticons packed at 1 bit per pixel (`assets/icons.bin`, 75 KB). notes grew from
  1.25 to 2.8 MB (wasmi + serde_json), +410 KB compressed. Views are Rust (`views/sdk`, no_std,
  dlmalloc, serde_json); `todos.wasm` is 68 KB. Ed25519 signatures not done (still optional).

## Claude chat view (planned)

A built-in view for asking Claude, on the PC, for new views. The view connects over SSH
(static dropbear client on the Mac) to the PC, finding it through Syncthing's REST API (its
connections list the PC's address). The Mac's key is pinned in the PC's `authorized_keys` to a
forced command, `claude-relay`: a small program that runs Claude Code in its streaming JSON
mode inside the views repo, with edits allowed and only a few commands (build, copy into
`views/`). The view draws the conversation itself (Literata on amber), streams the answer, and
Esc interrupts. Permission prompts: answered in the view if Claude Code's interface for that
allows it, else denied by policy. Check the exact flags when building the relay. Rejected: a
mailbox over Syncthing (slow, no streaming) and a full terminal (a VT emulator and a monospace
font with box drawing, key clashes, and a general shell on the PC).

## Sync: Syncthing (works on the Mac)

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
- Tested 2026-12-08 on the installed system: the Mac pairs from its settings page, `vault`
  syncs both ways with the PC over Wi-Fi.

## Network

- Ethernet: `forcedeth`, `udhcpc`, then `ntpd -q` (the RTC resets to 2001) before Syncthing.
- Wi-Fi: built-in BCM4322 (14e4:432b, core rev 16, N-PHY rev 4, radio 2056 rev 3) works with
  **b43** + firmware 784.2 from wl 6.30.163.46 (tested 2026-12-08, Arch live, kernel 7.3.6):
  5 GHz WPA2-PSK, 54 Mbit/s legacy rates (b43 does no 802.11n), ~2 MB/s download, 600/600 pings
  to the gateway over 10 min (avg 1.5 ms, max 14 ms), no b43 errors. Plenty for text; `wl` not
  needed. In the installed system (built-in b43, static `wpa_supplicant`, networks joined on
  the Ctrl+O page) it works too, tested 2026-12-08, with NTP and Syncthing on top.
- Battery: bring Wi-Fi up only around syncs if idle Wi-Fi costs much.

## Order

1. ~~Wi-Fi feasibility~~ — done, b43 works (`tools/get-b43-firmware.sh`, `tools/wifi-test.sh`).
2. ~~Notes as a folder~~ — done; now `vault/notes/` (see Vault).
3. ~~Custom kernel + internal SSD install~~ — done, boots cleanly (`kernel/`).
4. ~~NTP + Syncthing~~ — done, works on the Mac (over Wi-Fi). Ethernet is built but not tried.
5. ~~Wi-Fi in the real system~~ — done.
6. Flush-before-poweroff; updates over the network; battery tuning (needs a new battery to
   mean anything: the current one is at 32 % of design).

7. ~~Views, step 1: `View` trait out of `Ed`, the rail, the editor as the first view~~ — done
   (no fixed number of views; Ctrl+Up/Down, Ctrl+digit).
8. ~~Views, step 2: wasmi runtime, host API, manifests, icons by name~~ — done.
9. ~~Views, step 3: first structured type (`todos` + schema) and its view, `views/` synced~~ —
   done in code and tests; not yet tried on the Mac.
10. Claude chat view and `claude-relay` on the PC.

Open: nouveau (backlight control, GPU power) vs the firmware framebuffer only. Measure.
