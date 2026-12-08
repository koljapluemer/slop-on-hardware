#!/bin/bash
# isolate: own-built runtime vs app. One replug per attempt, 45 s each.
cd "$(dirname "$0")/../work/fpdoom-run"; R=../spreadtrum_flash
run() {
  echo "=== attempt $1: $2 $(date +%T)"
  while lsusb | grep -q '1782:'; do sleep 0.5; done
  $R/spd_dump --wait 300 fdl t117_fdl1_rel.bin 0x6200 fdl usb_t117/$2.bin 0x801M || { echo "load failed"; return; }
  (cd workdir && timeout 120 stdbuf -oL -eL ../libc_server -- --bright 50 --spi_mode 3 --lcd 0x009305 --bl_extra rgbw=0x16 $3)
  echo "=== end attempt $1 $(date +%T)"
}
run 1 retris retris
run 2 mathtrain mathtrain
