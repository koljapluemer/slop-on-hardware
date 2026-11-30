#!/bin/sh
# Power spike: unplug USB (script waits for it), leave the phone alone, then press a key.
# Log: /mnt/sd/powertest.log, kernel log: /mnt/sd/powertest.dmesg
L=/mnt/sd/powertest.log
B=/sys/class/power_supply/battery
snap() {
  echo "$1 wall=$(date +%s) up=$(cut -d' ' -f1 /proc/uptime) cap=$(cat $B/capacity)% \
mV=$(cat $B/voltage_now) cur=$(cat $B/current_now) avg=$(cat $B/current_avg) \
status=$(cat $B/status) src=$(cat $B/batt_charging_source) wc=$(cat /sys/power/wakeup_count)" >> $L
}
: > $L
snap start
# wait (max 10 min) until neither USB nor AC power is present, then 5 s more
i=0; while [ $i -lt 600 ] && [ "$(cat /sys/class/power_supply/usb/online)$(cat /sys/class/power_supply/ac/online)" != 00 ]; do sleep 1; i=$((i+1)); done
sleep 5
snap before-mem
# fb early-suspend handshake: ack the "stop drawing" request, block until awake again
(cat /sys/power/wait_for_fb_sleep; cat /sys/power/wait_for_fb_wake) > /dev/null &
echo mem > /sys/power/state
snap screen-off
dd if=/dev/input/event1 of=/dev/null bs=16 count=1 2>/dev/null   # blocks until a key event
snap key
echo on > /sys/power/state
sleep 1
echo 0,0 > /sys/class/graphics/fb0/pan   # panel only refreshes on pan
sleep 1
snap screen-on
dmesg > /mnt/sd/powertest.dmesg
sync
