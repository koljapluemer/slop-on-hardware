#!/usr/bin/env bash
# Download the prebuilt static ARMv7 busybox (same pinned binary as the J2), used by probe.sh.
set -euo pipefail
cd "$(dirname "$0")/.."
OUT=vendor/busybox-armv7l
SHA=cd04052b8b6885f75f50b2a280bfcbf849d8710c8e61d369c533acf307eda064
mkdir -p vendor
[ -f "$OUT" ] || curl -fsSL -o "$OUT" https://busybox.net/downloads/binaries/1.31.0-defconfig-multiarch-musl/busybox-armv7l
echo "$SHA  $OUT" | sha256sum -c -
