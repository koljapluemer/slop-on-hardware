#!/usr/bin/env bash
# Collect hardware and software facts about the Jumper EZbook, from the Mint install on it.
# Read-only: changes nothing on the laptop. Writes a folder next to this script.
#
#   sudo bash /media/$USER/<stick>/collect-info.sh
#
# Runs without sudo too, but then misses dmidecode, dmesg, libinput and some logs.
# Wi-Fi network names, saved connections and MAC addresses are left out or masked.

set -u
here="$(cd "$(dirname "$0")" && pwd)"
out="$here/ezbook-info-$(date +%Y%m%d-%H%M%S)"
mkdir -p "$out"
report="$out/report.txt"

mask() { sed -E 's/([0-9a-fA-F]{2}:){5}[0-9a-fA-F]{2}/xx:xx:xx:xx:xx:xx/g'; }

section() { printf '\n\n===== %s =====\n' "$1" >>"$report"; }

# run "title" cmd args...  -> output into the report; missing tools are noted, not fatal
run() {
	local title="$1"; shift
	section "$title"
	printf '$ %s\n' "$*" >>"$report"
	if ! command -v "$1" >/dev/null 2>&1; then
		echo "(not installed: $1)" >>"$report"; return
	fi
	timeout 20 "$@" 2>&1 | mask >>"$report"
}

# sh "title" 'shell snippet'
sh() {
	section "$1"
	timeout 20 bash -c "$2" 2>&1 | mask >>"$report"
}

# raw "file" cmd args...  -> long output into its own file
raw() {
	local file="$1"; shift
	command -v "$1" >/dev/null 2>&1 || return
	timeout 30 "$@" 2>&1 | mask >"$out/$file"
}

echo "Collecting into $out ..."
[ "$(id -u)" -eq 0 ] || echo "Note: not running as root, some sections will be thin. Better: sudo bash $0"

{
	echo "EZbook info report, $(date -Is)"
	echo "root: $([ "$(id -u)" -eq 0 ] && echo yes || echo no)"
} >"$report"

# --- identity and firmware ---
sh "DMI (model, board, BIOS)" 'cd /sys/class/dmi/id && for f in sys_vendor product_name product_version board_vendor board_name board_version bios_vendor bios_version bios_date chassis_type; do printf "%-15s %s\n" "$f" "$(cat $f 2>/dev/null)"; done'
sh "UEFI or BIOS boot, UEFI bitness" '[ -d /sys/firmware/efi ] && echo "UEFI, firmware is $(cat /sys/firmware/efi/fw_platform_size)-bit" || echo "legacy BIOS boot"'
run "Secure Boot" mokutil --sb-state
run "EFI boot entries" efibootmgr -v
run "Memory modules" dmidecode -t memory
sh "ACPI tables" 'ls /sys/firmware/acpi/tables 2>/dev/null | tr "\n" " "'

# --- OS ---
sh "OS release" 'cat /etc/os-release; echo; cat /etc/linuxmint/info 2>/dev/null'
run "Kernel" uname -a
sh "Kernel command line" 'cat /proc/cmdline'
sh "Session" 'echo "XDG_SESSION_TYPE=${XDG_SESSION_TYPE:-?} XDG_CURRENT_DESKTOP=${XDG_CURRENT_DESKTOP:-?}"; loginctl list-sessions --no-legend 2>/dev/null'

# --- CPU, RAM, storage ---
run "CPU" lscpu
run "RAM" free -h
sh "Swap / zram" 'swapon --show; cat /proc/sys/vm/swappiness'
run "Block devices" lsblk -o NAME,SIZE,TYPE,TRAN,MODEL,FSTYPE,MOUNTPOINTS
run "Disk usage" df -hT -x tmpfs -x devtmpfs -x squashfs
sh "eMMC details" 'for d in /sys/class/mmc_host/*/mmc*; do [ -d "$d" ] && echo "$d: $(cat $d/name $d/type 2>/dev/null | tr "\n" " ")"; done'

# --- buses and drivers ---
run "PCI devices with drivers" lspci -nnk
run "USB devices" lsusb
run "USB tree" lsusb -t
raw lsmod.txt lsmod

# --- graphics ---
sh "DRM / displays" 'for c in /sys/class/drm/card*-*; do echo "$(basename $c): $(cat $c/status 2>/dev/null) $(head -1 $c/modes 2>/dev/null)"; done'
run "OpenGL" glxinfo -B
run "VA-API (hardware video decode)" vainfo
run "Vulkan" vulkaninfo --summary

# --- audio ---
sh "Sound cards" 'cat /proc/asound/cards'
run "ALSA playback devices" aplay -l
run "ALSA capture devices" arecord -l
run "PipeWire / Pulse" pactl info
run "PipeWire graph" wpctl status
sh "Audio kernel messages" 'dmesg 2>/dev/null | grep -iE "sof|sst|snd|es83|rt5|hda|audio" | tail -60'

# --- input ---
sh "Input devices" 'grep -E "^(N|H|P):" /proc/bus/input/devices'
run "libinput devices" libinput list-devices

# --- power ---
sh "Battery and AC" 'for p in /sys/class/power_supply/*; do echo "--- $p"; cat $p/uevent; done'
sh "Backlight" 'for b in /sys/class/backlight/*; do echo "$b: type=$(cat $b/type) brightness=$(cat $b/brightness)/$(cat $b/max_brightness)"; done'
sh "Suspend support" 'echo "states: $(cat /sys/power/state)"; echo "mem_sleep: $(cat /sys/power/mem_sleep)"; cat /proc/acpi/button/lid/*/state 2>/dev/null'
sh "Recent suspend/resume log" 'journalctl -b --no-pager 2>/dev/null | grep -iE "PM: |suspend|resume|lid" | tail -40'
sh "Temperatures" 'for z in /sys/class/thermal/thermal_zone*; do echo "$(cat $z/type): $(( $(cat $z/temp) / 1000 ))C"; done'

# --- network (no SSIDs, no saved connections) ---
sh "Network interfaces" 'ip -br link'
run "rfkill" rfkill list
sh "Wireless driver and firmware" 'for i in /sys/class/net/*/wireless; do n=$(basename $(dirname $i)); echo "$n driver: $(basename $(readlink -f /sys/class/net/$n/device/driver))"; done; dmesg 2>/dev/null | grep -iE "iwlwifi|rtw|rtl8|brcm|ath|wlan" | tail -20'
run "Bluetooth" bluetoothctl show

# --- camera ---
sh "Cameras" 'ls -l /dev/video* 2>/dev/null; for v in /sys/class/video4linux/*; do echo "$(basename $v): $(cat $v/name)"; done'

# --- problems the kernel and systemd see ---
sh "Kernel errors and warnings" 'dmesg --level=emerg,alert,crit,err,warn 2>/dev/null | tail -150'
sh "Missing firmware" 'dmesg 2>/dev/null | grep -iE "firmware|fw" | grep -iE "fail|missing|error|not found|direct" | tail -40'
run "Failed services" systemctl --failed --no-pager
raw dmesg-full.txt dmesg

# --- what the current stack costs (baseline to beat) ---
run "Boot time" systemd-analyze
sh "Slowest boot units" 'systemd-analyze blame --no-pager | head -30'
sh "Top processes by memory" 'ps -eo rss,comm --sort=-rss | head -25 | awk "NR==1{print; next}{printf \"%7.1f MB  %s\n\", \$1/1024, \$2}"'
raw services-enabled.txt systemctl list-unit-files --state=enabled --no-pager
raw packages.txt dpkg-query -W -f '${Installed-Size}\t${Package}\n'

# --- browsers ---
sh "Browsers installed" 'for b in firefox chromium chromium-browser google-chrome; do command -v $b >/dev/null && echo "$b: $($b --version 2>/dev/null) ($(readlink -f $(command -v $b)))"; done; snap list 2>/dev/null | grep -iE "firefox|chrom"; flatpak list 2>/dev/null | grep -iE "firefox|chrom"'

# --- what the owner sees ---
section "What works (answered by hand)"
if [ -t 0 ]; then
	echo
	echo "A few quick questions. Answer y / n / ? (don't know), or press Enter to skip."
	for q in \
		"Sound from the speakers" \
		"Sound from headphones" \
		"Microphone" \
		"Wi-Fi" \
		"Bluetooth" \
		"Touchpad (moving, clicking, two-finger scroll)" \
		"Brightness keys / brightness slider" \
		"Volume keys" \
		"Suspend when closing the lid, and waking up again" \
		"Battery percentage shown and believable" \
		"Webcam" \
		"YouTube 1080p plays smoothly"; do
		read -r -p "  $q? " a
		printf '%-55s %s\n' "$q" "${a:-skipped}" >>"$report"
	done
	echo
	echo "Anything else that's broken or odd? Type it, then an empty line to finish:"
	while read -r line && [ -n "$line" ]; do echo "note: $line" >>"$report"; done
else
	echo "(not run interactively)" >>"$report"
fi

sync
echo
echo "Done. Everything is in: $out"
echo "Main file: $out/report.txt"
