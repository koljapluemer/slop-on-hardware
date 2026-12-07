#!/bin/bash
# Build mathtrain.bin inside the fpdoom tree in ../../work/fpdoom (gitignored).
set -e
here="$(cd "$(dirname "$0")" && pwd)"
fp="$here/../../work/fpdoom"
mkdir -p "$fp/mathtrain"
cp "$here"/main.c "$here"/glue.c "$here"/Makefile "$fp/mathtrain/"
make -C "$fp/mathtrain" T117=1 TOOLCHAIN=/usr/bin/arm-linux-gnueabi "$@"
cp "$fp/mathtrain/mathtrain.bin" "$here/../../work/fpdoom-run/usb_t117/"
