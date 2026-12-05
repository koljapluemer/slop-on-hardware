#!/usr/bin/env bash
# Build build/x5init-{boot,recovery}.img: stock kernel (from the mtkclient backup) + our ramdisk:
#   /init (x5init), /bin/busybox, /bin/app (x5brain), /brain.bin (BRX2 atlas)
# LK checks the ramdisk's MTK header name per slot ("partition name error"): ROOTFS in boot,
# RECOVERY in recovery — hence one image per slot.
set -euo pipefail
cd "$(dirname "$0")/.."

STOCK_IMG=${STOCK_IMG:-/data/x5/backup/boot.bin}
[ -f vendor/busybox-armv7l ] || scripts/fetch-busybox.sh
[ -f work/brain.bin ] || uv run scripts/pack-atlas.py "${DATASETS:-$HOME/GITHUB/theadoc/theadoc/src/datasets}" work/brain.bin --shell 0.3
(cd init && cargo build --release -q)
(cd app && cargo build --release -q)

STOCK=work/stock-boot
[ -d "$STOCK" ] || python3 -I scripts/bootimg.py unpack "$STOCK_IMG" "$STOCK"

W=work/x5init-boot
rm -rf "$W"
mkdir -p "$W"/ramdisk/{bin,dev,proc,sys,tmp,mnt}
cp "$STOCK"/{header.bin,kernel,ramdisk.name} "$W"/
install -m 0755 init/target/armv7-unknown-linux-musleabihf/release/x5init "$W"/ramdisk/init
install -m 0755 vendor/busybox-armv7l "$W"/ramdisk/bin/busybox
install -m 0755 app/target/armv7-unknown-linux-musleabihf/release/app "$W"/ramdisk/bin/app
install -m 0644 work/brain.bin "$W"/ramdisk/brain.bin

# Device nodes can't be created without root, so declare them in the manifest.
# The kernel opens /dev/console for PID 1 before exec.
cat > "$W"/ramdisk.json <<'EOF'
[
 {"name": "dev", "mode": 16877, "nlink": 2, "uid": 0, "gid": 0, "mtime": 0},
 {"name": "dev/console", "mode": 8576, "rdevmajor": 5, "rdevminor": 1, "uid": 0, "gid": 0, "mtime": 0, "nlink": 1},
 {"name": "dev/null", "mode": 8630, "rdevmajor": 1, "rdevminor": 3, "uid": 0, "gid": 0, "mtime": 0, "nlink": 1}
]
EOF

mkdir -p build
rm -f build/x5init.img
LIMIT=$((16 * 1024 * 1024))   # boot / recovery partitions
for slot in boot recovery; do
	if [ $slot = boot ]; then echo ROOTFS; else echo RECOVERY; fi > "$W"/ramdisk.name
	python3 -I scripts/bootimg.py repack "$W" build/x5init-$slot.img
	SIZE=$(stat -c%s build/x5init-$slot.img)
	[ "$SIZE" -le "$LIMIT" ] || { echo "image too large: $SIZE > $LIMIT"; exit 1; }
done
