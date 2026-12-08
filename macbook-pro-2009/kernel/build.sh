#!/usr/bin/env bash
# Build the whole system as one file: kernel + notes + busybox + init, no modules, EFI stub.
#
#   kernel/build.sh              build out/BOOTX64.EFI
#   kernel/build.sh --install    also copy it, Syncthing and install-ssd.sh to the stick (notes-boot/)
#
# The kernel config starts from Arch's (read out of the stick's kernel), keeps only the drivers in
# modules.txt (built in), then notes.fragment. The result is kept as notes.config, so later builds
# need neither the stick nor Arch; delete notes.config to derive it again.
# Needs: gcc make bc flex bison libelf-dev libssl-dev, docker (build-userland.sh), and the musl
# Rust target for notes.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
stick=${STICK:-/run/media/$USER/ARCH_202612}
ver=7.3.6
sha256=8183d475a76a0faffa92d6cd500af421f589dfd0300a0f1060bb875e11d45723
regdb=wireless-regdb-2026.09.03
regdb_sha256=b22e0901227b820cd1c280abe681a15b773a5103a5e10dc442e94ebb34cbf58d
st=syncthing-linux-amd64-v1.29.5   # same version as the PC's
st_sha256=b05cb12f6f58309612194cf1126b5ac090525e2c40e6bd64cc59b347dccbe441
out=$here/out
src=$out/linux-$ver
mkdir -p "$out"

if [ ! -d "$src" ]; then
    tar=$out/linux-$ver.tar.xz
    [ -f "$tar" ] || curl -fL --connect-timeout 15 -o "$tar" "https://cdn.kernel.org/pub/linux/kernel/v7.x/linux-$ver.tar.xz"
    echo "$sha256  $tar" | sha256sum -c --quiet
    tar -xf "$tar" -C "$out"
fi

# b43 firmware for the BCM4322 (not redistributable, so not in git)
fw=$out/firmware
if [ ! -f "$fw/b43/ucode16_mimo.fw" ]; then
    if [ -d "$stick/b43" ]; then mkdir -p "$fw/b43" && cp "$stick"/b43/*.fw "$fw/b43/"
    else "$here/../tools/get-b43-firmware.sh" "$fw"; fi
fi

# the country rules for Wi-Fi, signed (the kernel checks the signature)
mkdir -p "$fw"
if [ ! -f "$fw/regulatory.db.p7s" ]; then
    [ -f "$out/$regdb.tar.xz" ] || curl -fL --connect-timeout 15 -o "$out/$regdb.tar.xz" \
        "https://cdn.kernel.org/pub/software/network/wireless-regdb/$regdb.tar.xz"
    echo "$regdb_sha256  $out/$regdb.tar.xz" | sha256sum -c --quiet
    tar -xJf "$out/$regdb.tar.xz" -C "$fw" --strip-components=1 "$regdb/regulatory.db" "$regdb/regulatory.db.p7s"
fi

# Syncthing lives on the SSD (install-ssd.sh puts it there), not in the image
if [ ! -x "$out/$st/syncthing" ]; then
    [ -f "$out/$st.tar.gz" ] || curl -fL --connect-timeout 15 -o "$out/$st.tar.gz" \
        "https://github.com/syncthing/syncthing/releases/download/${st##*-}/$st.tar.gz"
    echo "$st_sha256  $out/$st.tar.gz" | sha256sum -c --quiet
    tar -xzf "$out/$st.tar.gz" -C "$out"
fi

[ -x "$out/userland/curl" ] || "$here/build-userland.sh"

# initramfs: init, notes, busybox, wpa_supplicant, curl, the DHCP script
cargo build --release --target x86_64-unknown-linux-musl --manifest-path "$here/../notes/Cargo.toml"   # explicit: .cargo/config.toml is read from the cwd
root=$out/root
rm -rf "$root"
mkdir -p "$root"/{bin,proc,sys,dev,data}
cp -r "$here/rootfs/." "$root/"
cp "$out/userland/busybox" "$out/userland/wpa_supplicant" "$out/userland/curl" "$root/bin/"
cp "$here/../notes/target/x86_64-unknown-linux-musl/release/notes" "$root/bin/notes"
install -m 755 "$here/../notes/init" "$root/init"
(cd "$root" && find . | cpio -o -H newc -R 0:0 --quiet) >"$out/initramfs.cpio"

cd "$src"
if [ ! -f "$here/notes.config" ]; then
    scripts/extract-ikconfig "$stick/arch/boot/x86_64/vmlinuz-linux" >.config
    make olddefconfig >/dev/null
    make LSMOD="$here/modules.txt" localyesconfig >/dev/null
    scripts/kconfig/merge_config.sh -m .config "$here/notes.fragment" >/dev/null
    make olddefconfig >/dev/null
    scripts/config --set-str INITRAMFS_SOURCE "" --set-str EXTRA_FIRMWARE_DIR ""
    cp .config "$here/notes.config"
else
    cp "$here/notes.config" .config
fi
# machine-specific paths stay out of notes.config
scripts/config --set-str INITRAMFS_SOURCE "$out/initramfs.cpio" --set-str EXTRA_FIRMWARE_DIR "$fw"
make olddefconfig >/dev/null
if grep -q '=m$' .config; then echo "modules left in the config:" >&2; grep '=m$' .config >&2; exit 1; fi
make -j"$(nproc)" bzImage
cp arch/x86/boot/bzImage "$out/BOOTX64.EFI"
echo "built $out/BOOTX64.EFI ($(du -h "$out/BOOTX64.EFI" | cut -f1))"

[ "${1:-}" = --install ] || exit 0
mkdir -p "$stick/notes-boot"
cp "$out/BOOTX64.EFI" "$stick/notes-boot/BOOTX64.EFI"
cp "$out/$st/syncthing" "$stick/notes-boot/syncthing"
rm -f "$stick/notes-boot/pc-device-id.txt"   # from the version that paired with one PC
install -m 755 "$here/install-ssd.sh" "$stick/notes-boot/install-ssd.sh"
cp "$here/../notes/assets/todos.schema.json" "$stick/notes-boot/todos.schema.json"
sync
echo "copied to $stick/notes-boot; on the Mac (Arch from the stick): bash /mnt/s/notes-boot/install-ssd.sh"
