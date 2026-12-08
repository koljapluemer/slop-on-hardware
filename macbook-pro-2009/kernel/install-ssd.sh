#!/usr/bin/env bash
# Install notes on the MacBook's internal SSD. Run from the Arch live system on the stick:
#
#   mkdir -p /mnt/s && mount /dev/disk/by-label/ARCH_202612 /mnt/s
#   bash /mnt/s/notes-boot/install-ssd.sh
#
# First run: keeps partition 1 (the 200 MB EFI partition), deletes macOS and Recovery HD,
# makes the rest one ext4 partition labelled "notes", moves the stick's notes (and PIN) there,
# puts the kernel at EFI/BOOT/BOOTX64.EFI and adds a firmware boot entry for it.
# Later runs (a "notes" partition exists): only the kernel is replaced; nothing is erased.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
stick=$(dirname "$here")
disk=/dev/sda
esp=${disk}1
data=${disk}2
die() { echo "install-ssd: $*" >&2; exit 1; }

[ -f "$here/BOOTX64.EFI" ] || die "no BOOTX64.EFI next to this script"
lsblk -dno MODEL "$disk" | grep -q 'INTEL SSDSA2M080' || die "$disk is not the Mac's Intel SSD"
[ "$(lsblk -no PARTTYPE "$esp")" = c12a7328-f81f-11d2-ba4b-00a0c93ec93b ] || die "$esp is not an EFI partition"
lsblk -o NAME,SIZE,FSTYPE,LABEL,PARTTYPENAME "$disk"

if [ "$(lsblk -no LABEL "$data" 2>/dev/null)" = notes ] && [ "$(lsblk -no FSTYPE "$data")" = ext4 ]; then
    echo "notes is installed already: replacing the kernel only"
else
    echo
    echo "This ERASES macOS and Recovery HD on $disk (everything but the EFI partition)."
    read -r -p 'Type "erase macos" to go on: ' answer
    [ "$answer" = "erase macos" ] || die "nothing changed"
    umount "${disk}"[23] 2>/dev/null || true
    n=$(sgdisk -p "$disk" | awk '/^ +[0-9]+ /{print $1}')
    for p in $n; do [ "$p" = 1 ] || sgdisk -d "$p" "$disk" >/dev/null; done
    sgdisk -n 2:0:0 -t 2:8300 -c 2:notes "$disk" >/dev/null
    partx -u "$disk"
    udevadm settle
    mkfs.ext4 -q -F -L notes -m 0 "$data"
    mkdir -p /mnt/notes
    mount "$data" /mnt/notes
    mkdir -p /mnt/notes/notes
    # the stick's notes move to the SSD. The stick keeps a renamed copy that nothing opens, so
    # it can't be mistaken for the live notes later.
    if [ -d "$stick/notes" ]; then
        cp -r --preserve=timestamps "$stick/notes/." /mnt/notes/notes/
        echo "copied $(ls -A /mnt/notes/notes | wc -l) files from the stick"
        sync
        mv "$stick/notes" "$stick/notes-moved-to-ssd-$(date -u +%Y%m%d%H%M)"
    fi
    umount /mnt/notes
fi

mkdir -p /mnt/esp
mount "$esp" /mnt/esp
mkdir -p /mnt/esp/EFI/BOOT
cp "$here/BOOTX64.EFI" /mnt/esp/EFI/BOOT/BOOTX64.EFI.new
sync
mv /mnt/esp/EFI/BOOT/BOOTX64.EFI.new /mnt/esp/EFI/BOOT/BOOTX64.EFI
umount /mnt/esp

# Apple's firmware may ignore this; without it, it finds EFI/BOOT/BOOTX64.EFI by searching
if ! efibootmgr | grep -q '\* notes\s'; then
    efibootmgr -q -c -d "$disk" -p 1 -L notes -l '\EFI\BOOT\BOOTX64.EFI' || echo "no firmware boot entry (fine)"
fi
sync
echo "done: take the stick out and reboot"
