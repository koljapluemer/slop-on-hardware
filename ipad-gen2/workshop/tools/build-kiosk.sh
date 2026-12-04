#!/usr/bin/env bash
# Build a separate Linux bundle using an existing Cascadia k93 build.
set -euo pipefail
umask 077

if [[ $# != 2 ]]; then
    echo "Usage: $0 CASCADIA_CHECKOUT OUTPUT_BUNDLE" >&2
    exit 2
fi
cascadia=$(realpath -- "$1")/devices/a5
bundle=$(realpath -m -- "$2")
workshop=$(cd -- "$(dirname -- "$0")/.." && pwd)

if [[ $(cat "$cascadia/output/board") != k93 ]]; then
    echo "Build Cascadia for k93 before assembling Bodo." >&2
    exit 1
fi
if [[ "$bundle" == "$cascadia/output/"* ]]; then
    echo "Choose an output path outside Cascadia's output directory." >&2
    exit 1
fi
if [[ ! -s "$workshop/data/board.tsv" ]]; then
    echo "Export the cabinet data before building the kiosk bundle." >&2
    exit 1
fi

(cd "$workshop" && cargo build --release --locked)
overlay=$(mktemp -d)
trap 'rm -rf -- "$overlay"' EXIT
cp -a -- "$cascadia/build/overlay/." "$overlay/"
# Dropbear rejects keys when the overlay makes /root group-writable.
if [[ -d "$overlay/root" ]]; then
    chmod go-w "$overlay/root"
fi
install -Dm755 "$workshop/target/armv7-unknown-linux-musleabihf/release/workshop" "$overlay/usr/local/bin/workshop"
install -Dm755 "$workshop/tools/bodo-start" "$overlay/usr/local/bin/bodo-start"
install -Dm755 "$cascadia/initramfs/sbin/p105-stage2" "$overlay/sbin/p105-stage2"
patch --batch --forward --fuzz=0 "$overlay/sbin/p105-stage2" "$workshop/tools/bodo-stage2.patch"
sh -n "$overlay/sbin/p105-stage2"

python3 "$cascadia/scripts/assemble.py" "$cascadia/output/linux-boot.bin" \
    "$cascadia/output/zImage-dtb" "$overlay" "$bundle"
