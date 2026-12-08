#!/usr/bin/env bash
# Build notes and a tiny initramfs that boots the Arch ISO kernel on the stick straight into it.
#
#   ./build.sh                 build out/notes and out/initramfs-notes.img (needs the stick mounted)
#   ./build.sh --install       also copy it to the stick and make it the default boot entry
#
# STICK defaults to the udisks mount point of the ARCH_202612 stick; FONT picks the built-in .ttf
# (default Literata Regular). Needs `rustup target add x86_64-unknown-linux-musl`.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
stick=${STICK:-/run/media/$USER/ARCH_202612}
busybox=${BUSYBOX:-/usr/bin/busybox}   # must be static
out=$here/out
mkdir -p "$out"

cargo build --release --manifest-path "$here/Cargo.toml"
cp "$here/target/x86_64-unknown-linux-musl/release/notes" "$out/notes"

work=$(mktemp -d)
trap 'chmod -R u+w "$work"; rm -rf -- "$work"' EXIT

# kernel modules matching the stick's kernel, taken from its root image
mods="hid-apple usb-storage uas fat vfat nls_iso8859-1 nls_utf8"
unsquashfs -q -n -d "$work/sfs" "$stick/arch/x86_64/airootfs.sfs" usr/lib/modules >/dev/null
kver=$(ls "$work/sfs/usr/lib/modules")
cmp -s "$work/sfs/usr/lib/modules/$kver/vmlinuz" "$stick/arch/boot/x86_64/vmlinuz-linux" \
    || { echo "kernel on the stick does not match its modules" >&2; exit 1; }

root=$work/root
mkdir -p "$root"/{bin,lib/modules,proc,sys,dev,data}
for m in $mods; do
    ko=$(find "$work/sfs/usr/lib/modules/$kver" -name "$m.ko.zst")
    zstd -q -d "$ko" -o "$root/lib/modules/$m.ko"
done
cp "$busybox" "$root/bin/busybox"
cp "$out/notes" "$root/bin/notes"
install -m 755 "$here/init" "$root/init"
(cd "$root" && find . | cpio -o -H newc --quiet | gzip -9) >"$out/initramfs-notes.img"
echo "built $out/initramfs-notes.img for $kver ($(du -h "$out/initramfs-notes.img" | cut -f1))"

[ "${1:-}" = --install ] || exit 0
# /notes holds the notes themselves now; the boot image lives in /notes-boot
mkdir -p "$stick/notes-boot"
cp "$out/initramfs-notes.img" "$stick/notes-boot/initramfs-notes.img"
cat >"$stick/loader/entries/00-notes.conf" <<EOF
title    notes
sort-key 00
linux    /arch/boot/x86_64/vmlinuz-linux
initrd   /notes-boot/initramfs-notes.img
options  quiet loglevel=3 vt.global_cursor_default=0 consoleblank=0
EOF
sed -i -e 's/^default .*/default 00-notes.conf/' -e 's/^timeout .*/timeout menu-hidden/' "$stick/loader/loader.conf"
rm -f "$stick/notes/initramfs-notes.img"   # where versions before the notes folder put it
sync
echo "installed to $stick; notes is now the default boot entry"
