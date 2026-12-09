#!/bin/sh
set -eu

if [ "$#" -lt 1 ] || [ "$#" -gt 2 ] || { [ "$#" -eq 2 ] && [ "$2" != "--debug-adb" ]; }; then
    echo "Usage: $0 OUT.img [--debug-adb]" >&2
    exit 2
fi

dir=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
assets=${ENRC2B_ASSETS:-/data/enrc2b}
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT

OUT="$work" "$dir/../camera/build.sh"
(cd "$dir" && cargo build --locked --release --target armv7-unknown-linux-musleabihf)

out=$1
if [ "$#" -eq 2 ]; then
    set -- --add "$assets/carbon-ramdisk/sbin/adbd:sbin/adbd"
else
    set --
fi
python3 "$dir/../bringup/build-boot.py" "${STOCK_BOOT:-$assets/kernel/carbon-adb2.img}" "$out" \
    --rebootto "$assets/kernel/rebootto" \
    --init "$dir/target/armv7-unknown-linux-musleabihf/release/gallery" \
    --add "$assets/camera/carbon-properties.bin:etc/properties.bin" \
    --add "$dir/lvgl/LICENCE.lvgl.txt:usr/share/licenses/lvgl/LICENCE.txt" \
    --add "$work/camshot:bin/camshot" \
    --add "$work/libsensorshim.so:bin/libsensorshim.so" "$@"
