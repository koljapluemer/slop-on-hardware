#!/bin/bash
# usage: go.sh [app] [libc_server args...]   (own pinmap/keymap from the NAND dump)
cd "$(dirname "$0")/../work/fpdoom-run"; app=${1:-retris}; shift
R=../spreadtrum_flash
while lsusb | grep -q '1782:'; do sleep 0.5; done; echo "phone gone $(date +%T), waiting for * + replug"
$R/spd_dump --wait 300 fdl t117_fdl1_rel.bin 0x6200 fdl usb_t117/$app.bin 0x801M || exit 1
cd workdir && timeout 600 stdbuf -oL -eL ../libc_server -- --bright 50 --spi_mode 3 --lcd 0x009305 --bl_extra rgbw=0x16 "$@" $app
