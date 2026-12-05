#!/usr/bin/env bash
# Read-only survey of the phone over adb (no root needed). Changes nothing on the phone
# except a busybox copy in /data/local/tmp (if vendor/busybox-armv7l exists).
#
#   scripts/probe.sh            -> probe/<timestamp>/*.txt
#
# Each command's output goes to its own file so diffs between runs stay readable.
set -uo pipefail
cd "$(dirname "$0")/.."
out="probe/$(date +%Y%m%d-%H%M%S)"
mkdir -p "$out"

adb get-state >/dev/null 2>&1 || { echo "no adb device"; exit 1; }

# sh -c on the phone; stderr kept, CRs from adb's pty stripped.
p() { local name="$1"; shift; printf '$ %s\n' "$*" >"$out/$name.txt"; adb shell "$*" 2>&1 | tr -d '\r' >>"$out/$name.txt"; }

BB=""
[ -f vendor/busybox-armv7l ] || scripts/fetch-busybox.sh
if [ -f vendor/busybox-armv7l ]; then
	adb push vendor/busybox-armv7l /data/local/tmp/busybox >/dev/null && adb shell chmod 755 /data/local/tmp/busybox
	BB=/data/local/tmp/busybox
fi

# --- identity / build
p getprop        getprop
p version        cat /proc/version
p cmdline        cat /proc/cmdline
p cpuinfo        cat /proc/cpuinfo
p meminfo        cat /proc/meminfo
p selinux        'getenforce; cat /sys/fs/selinux/enforce; ls -Z /dev | grep -iE "cmdq|mtk|graphics|input"'
p id             id

# --- storage / partitions
p partitions     cat /proc/partitions
p emmc           'cat /proc/emmc 2>/dev/null; cat /proc/dumchar_info 2>/dev/null'
p by-name        'ls -l /dev/block/platform/*/by-name/ 2>/dev/null; ls -l /dev/block/platform/*/*/by-name/ 2>/dev/null; ls -l /dev/block/by-name 2>/dev/null'
p blockdevs      'ls -l /dev/block/'
p mounts         cat /proc/mounts
p df             df
p fstab          'ls -l /; cat /fstab.* 2>/dev/null'
p init-rc-list   'ls -l /*.rc'

# --- kernel / drivers
p modules        'lsmod; cat /proc/modules'
p config         'ls -l /proc/config.gz'
p filesystems    cat /proc/filesystems
p misc           cat /proc/misc
p devices        cat /proc/devices
p dev            'ls -l /dev /dev/graphics /dev/input'
p dmesg          dmesg
p last_kmsg      'cat /proc/last_kmsg 2>/dev/null | tail -200'
p interrupts     cat /proc/interrupts

# --- display
p fb             'for f in /sys/class/graphics/fb0/*; do echo "== $f"; cat $f 2>/dev/null; done'
p display        'dumpsys display; wm size; wm density'
p backlight      'ls -l /sys/class/leds/ /sys/class/backlight/ 2>/dev/null; for f in /sys/class/leds/lcd-backlight/*; do echo "== $f"; cat $f 2>/dev/null; done'

# --- input
p getevent       'getevent -pl'
p input-devices  cat /proc/bus/input/devices

# --- power / battery / usb
p battery        'dumpsys battery; for f in /sys/class/power_supply/*/uevent; do echo "== $f"; cat $f; done'
p power          'cat /sys/power/state /sys/power/wake_lock 2>/dev/null; ls /sys/power'
p usb            'ls /sys/class/android_usb/android0/ 2>/dev/null; for f in functions enable idVendor idProduct; do echo "$f=$(cat /sys/class/android_usb/android0/$f)"; done; cat /sys/class/android_usb/android0/f_*/../functions 2>/dev/null; ls /sys/class/android_usb/'
p rtc            'ls -l /dev/rtc* /sys/class/rtc/; cat /sys/class/rtc/rtc0/name /sys/class/rtc/rtc0/since_epoch 2>/dev/null'
p vibrator       'ls -l /sys/class/timed_output/ 2>/dev/null'

# --- userspace bloat inventory
p packages       'pm list packages -f -s; echo ---3rd; pm list packages -f -3'
p ps             ps
p services       'service list'
p system-ls      'ls -lR /system/app /system/priv-app /system/vendor/app 2>/dev/null'

# --- root-surface hints (read-only: only lists nodes and their permissions)
p root-surface   'ls -l /dev/mtk_cmdq /dev/ion /dev/binder /dev/ashmem /dev/mali* /dev/exm0 /dev/camera-isp /dev/MTK_SMI /dev/mtk_disp /dev/M4U_device /dev/kgsl* 2>&1; cat /proc/sys/kernel/kptr_restrict /proc/sys/kernel/dmesg_restrict; ls -l /system/xbin/ | grep -iE "su$|busybox"'

if [ -n "$BB" ]; then
	p bb-uname   "$BB uname -a"
	p bb-blkid   "$BB blkid 2>&1; $BB fdisk -l /dev/block/mmcblk0 2>&1"
fi

echo "wrote $out/ ($(ls "$out" | wc -l) files)"
