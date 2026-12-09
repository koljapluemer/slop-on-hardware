# MacBook Pro 13" mid 2009 (A1278, MacBookPro5,5)

Goal: a dedicated note-taking machine. Apple's EFI firmware loads a minimal Linux kernel
directly (EFI stub), which runs one app that draws straight to the display (DRM/KMS) and
shows plaintext notes, with a zettelkasten-style graph view later. Optimised for boot
time and battery life. Where this is heading (own kernel, internal SSD, Syncthing): [PLAN.md](PLAN.md).

(First thought to be a 2010 model; the inventory showed it is the 2009 one.)

## Hardware (from `collect-info.sh`, 2026-12-07)

| Part | What | Linux status |
|---|---|---|
| Firmware | Apple EFI 64-bit, `MBP55.88Z.00AC.B03.0906151708`, no firmware password | EFI-stub boot works (Arch live booted from a FAT32 stick) |
| CPU | Core 2 Duo P8700, 2.53 GHz, 2 cores | `acpi-cpufreq` 0.8–2.53 GHz, `intel_idle` C1–C3 |
| RAM | 2 × 2 GiB DDR3-1333 (Hynix) | 3.6 GiB usable (256 MiB goes to the GPU) |
| GPU | Nvidia GeForce 9400M (MCP79 chipset graphics) | `nouveau` works; `simpledrm` before it; LVDS panel 1280×800; `nv_backlight` 0–100 |
| Disk | Intel X25-M G2 80 GB SSD, SATA 3 Gb/s | SMART passes; 74 % wear left; 50 reallocated sectors; firmware 2CV102HD (Intel lists an update) |
| Wi-Fi | Broadcom BCM4322 | `b43` loads but needs `ucode16_mimo.fw` (b43-fwcutter), or use `broadcom-wl` |
| Ethernet | MCP79 gigabit | `forcedeth`, works out of the box |
| Input | Apple keyboard/trackpad (ISO), IR receiver | `usbhid` + `bcm5974` |
| Other | keyboard backlight `smc::kbd_backlight`, fan + sensors via `applesmc`, iSight (`uvcvideo`), SD reader, Bluetooth BCM2046, FireWire 800, DVD drive | |
| Sleep | `mem_sleep: s2idle [deep]` | S3 offered; lid wakeup enabled; not tested yet |

Internal disk still holds a macOS install (`Clean`, HFS+) and `Recovery HD`.

## Problems found

- **Battery is worn out:** 1444 of 4400 mAh design (32 %), 357 cycles, read 8.78 V and 0 %
  while "Full" on the charger. Needs a new A1322 battery before battery-life work means anything.
- **Clock resets:** the RTC read 2001-01-01 at boot (systemd moved it forward to the ISO's
  build date). The OS must set the time over the network, or notes get wrong timestamps.
- The live system took ~90 s to boot, mostly copying the 1 GB root image to RAM over
  USB 2.0. That says nothing about the final system.

## Running the inventory again

Arch Linux ISO contents copied onto one FAT32 partition (GPT, label `ARCH_202612`) together
with `collect-info.sh`. Arch finds its files by the `boot/<date>.uuid` marker, so no `dd`
is needed and the stick stays writable. Ventoy and Rufus sticks froze at the boot picker.
The live system copies itself to RAM and unmounts the stick, so on the Mac:

    mkdir -p /mnt/s && mount /dev/disk/by-label/ARCH_202612 /mnt/s
    bash /mnt/s/collect-info.sh          # unplugged for the power sample; --flash for an EFI backup

## notes (first shot)

`notes/`: a static Rust program (musl, like the other devices' apps) that draws plain-text notes
on an amber page straight to `/dev/fb0` (Literata Regular 30 px, Bytesized labels,
Pixelarticons, fontdue for glyphs,
GPOS kerning via ttf-parser). Notes are one file each in `vault/notes/` on the internal SSD's ext4
partition labelled `notes` (`<uuid>.json`, theadoc-core notes of which the editor only changes `text`), and only there: without that partition
the app starts with no folder. It saves about 1 s after you
stop typing (fsync, then rename) and never writes an empty new note. It follows changes other
programs make to the folder (inotify): the list updates, the open note reloads, and if the note
changed on disk while you had unsaved typing, the other version is kept as a
`.sync-conflict-` copy. A file that can't be read is never opened, so it is never autosaved
over. `cargo test` covers keys, the folder and the conflict handling;
`notes --shot out.ppm PATH [QUERY]` renders a note or the full-screen search view without a framebuffer.
Use a directory as PATH to preview search results.

`vault/` is the synced folder, with one subfolder per type of record: `notes/` (theadoc-core note JSON)
and `todos/` (JSON, one record per file, checked against `todos/schema.json` on every write).

## The installed system

`kernel/build.sh` builds the whole system as one file, `kernel/out/BOOTX64.EFI`: Linux 7.3.6
with every driver built in (no modules; list in `kernel/modules.txt`, tweaks in
`kernel/notes.fragment`, result kept as `kernel/notes.config`), the b43 firmware, and an
initramfs with notes, busybox and `notes/init`. Apple's firmware loads it from the SSD's EFI
partition: no boot loader, no menu.

    kernel/build.sh --install           # stick mounted: copies BOOTX64.EFI and install-ssd.sh to notes-boot/

On the Mac, boot the stick (hold Option), pick Arch (hold Space), then:

    mkdir -p /mnt/s && mount /dev/disk/by-label/ARCH_202612 /mnt/s
    bash /mnt/s/notes-boot/install-ssd.sh

The first run erases macOS and Recovery HD (after you type `erase macos`), keeps the EFI
partition, makes the rest ext4 `notes`, moves the stick's notes and PIN to `vault/notes/` there (the stick keeps
a renamed copy, `notes-moved-to-ssd-<utc>`, that nothing opens) and installs the kernel. Later
runs only replace the kernel. Needs flex, bison, libelf-dev and libssl-dev to build.

### Sync

The installer also sets up Syncthing on the SSD (`/data/sys`): it makes the Mac's identity on
the Mac (the key never leaves it) and asks for a login for Syncthing's settings page and the
country for the Wi-Fi rules.

**Settings (Ctrl+O, private mode only):** the Wi-Fi networks in range and the saved ones, with
the address of Syncthing's settings page on top. Enter joins (a password prompt for new
networks), Ctrl+D then Enter forgets, Esc goes back. Only the key derived from a password is
stored (PBKDF2, as WPA2 does), never the password. The network joined last is preferred when
several saved ones are in range. WPA2 and open networks only: no WPA3 (the static
wpa_supplicant lacks the crypto), no enterprise, no sign-in pages.

Partners are added on Syncthing's own settings page, `https://macbook:8384` (or the Mac's IP)
from a browser on the same network: no settings UI in notes. Pairing an Android phone
(Syncthing-Fork): on that page, Add Remote Device, pick the phone from the nearby list, tick
`vault`, save; then accept the two prompts in the phone app.

At boot the Mac joins Wi-Fi (or Ethernet), sets the clock over NTP and only then starts
Syncthing (the RTC starts in 2001, and Syncthing settles conflicts by file time). Discovery is
local-network only: no global discovery, relays or NAT, so partners sync when they share a
network with the Mac. On power off the Mac rescans and waits up to 10 s until one connected
partner has everything. `.notes-pin` and temp files are never synced.

The stick stays the rescue disk: its "notes" entry (`cd notes && ./build.sh --install`) boots
Arch's kernel into the same init, which opens the SSD's notes.

Keys: arrows, fn+arrows (Home/End/PgUp/PgDn), Ctrl+P or Esc opens full-text search, Ctrl+N starts a blank draft from either screen,
Ctrl+S save, Ctrl+O settings (Wi-Fi), Ctrl+Q or the power button: save + power off (sync, unmount, then off; holding the button 4 s is a hard cut), Alt+Backspace / Ctrl+W delete word. In search, type immediately, use arrows to select a passage, and press Enter to open it. Esc returns
to the draft. Ctrl+D then Enter deletes the selected note. US layout. The boot menu is hidden: to reach the Arch entry,
hold Space right after the chime. If Notes exits with an error, the boot environment displays an error and powers off. The "Arch Linux install medium" entry is still in the boot menu.

**Views.** Notes shows one view at a time in the text column; the rail at the left edge has
an icon per view, with a ring on the current one. The editor (its list on Esc included) is the
first view; vibe-coded views from the PC follow (see below). Ctrl+Up / Ctrl+Down go to the previous / next view
(wrapping around), Ctrl+1 … Ctrl+9 and Ctrl+0 jump to the first ten; holding Ctrl shows those
digits beside the icons. There is no limit on the number of views: the rail scrolls when they
don't fit. The console sends nothing usable for these keys, so while Notes runs it rebinds them
in the kernel keymap (to unused function-key strings) and puts the old bindings back on exit.

**Vibe-coded views** are WebAssembly modules that arrive in `/data/views/<name>/`
(`manifest.json` + `view.wasm`) over Syncthing and show up on the rail without a reboot; a
changed `view.wasm` is reloaded. Notes runs them with wasmi and gives them the house fonts,
rectangles, Pixelarticons icons by name, a text-input field, and the records of a type in the
vault; no network, no other files. A view that runs too long or crashes is stopped, Notes goes
back to the editor and says so. Every write goes through the type's `schema.json` (a small
JSON Schema subset, `notes/src/schema.rs`), so a buggy view can't corrupt records. The
first one is **todos** (`views/todos`): Ctrl+N adds, Space ticks off, Enter edits the title,
Ctrl+D or fn+Backspace then Enter deletes; overdue ones and conflict copies are marked.
Notes themselves are a type too (`notes`, host API 2; since API 4 each record is a
theadoc-core note `{"kind":"note","id","text",…}`, and a view that writes one keeps the fields it doesn't know), so views can read and write them like the editor does. For big types, API 3 adds
`ids` (just the ids) and `read` (one record) next to `list` (everything at once). **inbox** (`views/inbox`) uses
that to port imported text (`vault/inbox/*.json`, `{"content": ...}`) into notes: the item on
the left, the note you write from it on the right, saved on every keystroke; Ctrl+N another
note from the same item, Ctrl+S done (the item leaves the inbox), Ctrl+P postpone, Ctrl+D then
Enter delete the item.

Writing one, on the PC: a crate in `views/` using `views/sdk` (no_std Rust, the API is
documented there and in `notes/src/wasm.rs`), plus a `manifest.json` (`name`, `icon` as a
Pixelarticons name or an `icon.mask` beside it, optional `order` on the rail, `api`: the host API it needs, 1–3).

    views/build.sh                       # all views into ~/notes-views (VIEWS_OUT), Send Only to the Mac
    notes --shot out.ppm --view ~/notes-views/todos VAULT   # render one headless

`~/notes-views` is Syncthing folder `views`: Send Only on the PC, shared with the Mac only; on
the Mac it's `/data/views`, Receive Only. The installer adds it to the Mac's Syncthing config
(also on a Mac installed before); then share it from the PC and accept it once on the Mac's
settings page. The installer also puts `vault/todos/schema.json` in place if it's missing.

On the first Notes boot with storage mounted, enter and confirm a four-digit PIN. Enter
that PIN on subsequent boots. After three incorrect attempts, entry pauses for 10 seconds.

Hold **Ctrl** to reveal keyboard shortcuts in private mode. In demo mode, shortcut hints
are visible by default.

Press **Ctrl+G** from a note or search to save pending private edits and open a fresh demo
notebook. Guests can open, edit, create, and delete notes with the usual shortcuts. Press
**Ctrl+G** again and enter the PIN to return to your notes. Press **Esc** at that prompt to
keep the current demo open. Demo edits are discarded when you return to your notes or
power off.

The PIN controls access in Notes. The notes on the SSD are plaintext and can be read from
another operating system.
