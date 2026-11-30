#!/usr/bin/env bash
# Build build/recovery-fcinit.img: stock kernel + dt, ramdisk = our /init + busybox.
set -euo pipefail
cd "$(dirname "$0")/.."

[ -f vendor/busybox-dl/busybox-armv7l ] || scripts/fetch-busybox.sh
(cd init && cargo build --release)
BIN=init/target/armv7-unknown-linux-musleabihf/release/fcinit

STOCK=work/stock-recovery
[ -d "$STOCK" ] || python3 -I scripts/bootimg.py unpack firmware/stock/recovery.img "$STOCK"

W=work/fcinit-recovery
rm -rf "$W"
mkdir -p "$W"/ramdisk/{bin,dev,proc,sys,tmp,mnt/sd}
cp "$STOCK"/{header.bin,kernel,second,dt.img} "$W"/
install -m 0755 "$BIN" "$W"/ramdisk/init
install -m 0755 vendor/busybox-dl/busybox-armv7l "$W"/ramdisk/bin/busybox

# Device nodes can't be created without root, so declare them in the manifest.
# The kernel opens /dev/console for PID 1 before exec; Rust's runtime wants fds 0-2.
cat > "$W"/ramdisk.json <<'EOF'
[
 {"name": "dev", "mode": 16877, "nlink": 2},
 {"name": "dev/console", "mode": 8576, "rdevmajor": 5, "rdevminor": 1},
 {"name": "dev/null", "mode": 8630, "rdevmajor": 1, "rdevminor": 3}
]
EOF

python3 -I scripts/bootimg.py repack "$W" build/recovery-fcinit.img

SIZE=$(stat -c%s build/recovery-fcinit.img)
LIMIT=$((16 * 1024 * 1024))   # RECOVERY partition (mmcblk0p21)
[ "$SIZE" -le "$LIMIT" ] || { echo "image too large: $SIZE > $LIMIT"; exit 1; }
echo "image $SIZE / $LIMIT bytes"
