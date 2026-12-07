# MacBook Pro 13" mid 2010 (A1278, MacBookPro7,1)

Goal: a dedicated note-taking machine. Apple's EFI firmware loads a minimal Linux kernel
directly (EFI stub), which runs one app that draws straight to the display (DRM/KMS) and
shows plaintext notes, with a zettelkasten-style graph view later. Optimised for boot
time and battery life.

Hardware: Core 2 Duo, Nvidia GeForce 320M (nouveau), Broadcom Wi-Fi, 64-bit Apple EFI
(no coreboot port). No firmware password is set. The disk holds no data we need.

## Step 1: inventory and baseline (current)

Boot a live Linux from USB (hold ⌥ Option at power-on), then:

    sudo bash collect-info.sh            # add --flash to also back up the EFI flash

Run it **on battery** to get the idle power baseline. The ethernet port works without
firmware, so `apt`/`dnf install smartmontools powertop flashrom` can fill in the missing tools.

Boot notes:
- A Ventoy stick froze at the boot picker after selection (Ventoy's EFI loader is known
  to hang on pre-2013 Apple EFI). A Fedora/Ubuntu ISO written directly with `dd` or
  Fedora Media Writer is the reliable way to boot in EFI mode.
- Working stick: Arch Linux 2026.12.01 ISO contents copied onto one FAT32 partition
  (GPT, label `ARCH_202612`) together with `collect-info.sh`. Arch finds its files by the
  `boot/<date>.uuid` marker, so no `dd` is needed and the stick stays writable. The live
  system copies itself to RAM and unmounts the stick (no `/run/archiso/bootmnt`), so on the Mac:
  `mkdir -p /mnt/s && mount /dev/disk/by-label/ARCH_202612 /mnt/s && bash /mnt/s/collect-info.sh`.
