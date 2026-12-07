#!/usr/bin/env bash
# Collect hardware facts and a power/boot baseline for the 13" MacBook Pro (A1278, mid 2009,
# MacBookPro5,5), from a live Linux USB stick. Read-only: changes nothing on the laptop.
#
#   sudo bash /path/to/collect-info.sh            # inventory + 60 s idle power sample
#   sudo bash /path/to/collect-info.sh --flash    # also read the Apple EFI flash (read-only)
#
# Writes a folder next to this script if that's writable (put it on a FAT stick, or on
# Ventoy's data partition), otherwise into /tmp, which a live session loses at power-off.
# Runs without sudo too, but then misses dmidecode, dmesg, SMART and the flash dump.
# MAC addresses are masked; Wi-Fi network names are never read.

set -u
want_flash=0
[ "${1:-}" = "--flash" ] && want_flash=1

here="$(cd "$(dirname "$0")" && pwd)"
stamp="$(date +%Y%m%d-%H%M%S)"
out="$here/mbp-info-$stamp"
if ! mkdir -p "$out" 2>/dev/null || ! touch "$out/.w" 2>/dev/null; then
	out="/tmp/mbp-info-$stamp"
	mkdir -p "$out"
	echo "WARNING: $here is read-only, writing to $out instead. Copy it off before powering down!"
fi
rm -f "$out/.w"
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
	echo "MacBook Pro 13" (MacBookPro5,5) info report, $(date -Is)"
	echo "root: $([ "$(id -u)" -eq 0 ] && echo yes || echo no)"
} >"$report"

# --- identity and firmware ---
sh "DMI (model, board, firmware)" 'cd /sys/class/dmi/id && for f in sys_vendor product_name product_version board_name bios_vendor bios_version bios_date; do printf "%-15s %s\n" "$f" "$(cat $f 2>/dev/null)"; done'
sh "EFI boot, EFI bitness" '[ -d /sys/firmware/efi ] && echo "EFI, firmware is $(cat /sys/firmware/efi/fw_platform_size)-bit" || echo "legacy BIOS boot (CSM): reboot and pick the stick labelled EFI Boot"'
run "EFI boot entries" efibootmgr -v
run "Memory modules" dmidecode -t memory
sh "ACPI tables" 'ls /sys/firmware/acpi/tables 2>/dev/null | tr "\n" " "'

# --- live system we're on ---
sh "OS release" 'cat /etc/os-release'
run "Kernel" uname -a
sh "Kernel command line" 'cat /proc/cmdline'

# --- CPU, RAM ---
run "CPU" lscpu
sh "CPU frequency scaling" 'cd /sys/devices/system/cpu/cpu0/cpufreq 2>/dev/null && for f in scaling_driver scaling_governor scaling_available_governors cpuinfo_min_freq cpuinfo_max_freq; do printf "%-28s %s\n" $f "$(cat $f)"; done; echo "idle driver: $(cat /sys/devices/system/cpu/cpuidle/current_driver 2>/dev/null)"; ls /sys/devices/system/cpu/cpu0/cpuidle 2>/dev/null | while read s; do echo "  $s: $(cat /sys/devices/system/cpu/cpu0/cpuidle/$s/name)"; done'
run "RAM" free -h

# --- storage: spinning disk or SSD? what's on it? ---
run "Block devices" lsblk -o NAME,SIZE,TYPE,TRAN,ROTA,MODEL,FSTYPE,LABEL,PARTTYPENAME
sh "Rotational? (1 = spinning disk)" 'for d in /sys/block/sd*; do echo "$(basename $d): rotational=$(cat $d/queue/rotational) model=$(cat $d/device/model 2>/dev/null)"; done'
sh "SATA link speed" 'dmesg 2>/dev/null | grep -E "ata[0-9]+: SATA link" '
sh "SMART health (internal disk)" 'command -v smartctl >/dev/null || { echo "(not installed: smartctl)"; exit; }; for d in /dev/sd?; do [ "$(cat /sys/block/$(basename $d)/removable)" = 0 ] || continue; echo "--- $d"; smartctl -i -H -A $d; done'
run "Partition tables" fdisk -l

# --- buses and drivers ---
run "PCI devices with drivers" lspci -nnk
run "USB devices" lsusb
run "USB tree" lsusb -t
raw lsmod.txt lsmod

# --- graphics ---
sh "DRM / displays" 'for c in /sys/class/drm/card*-*; do echo "$(basename $c): $(cat $c/status 2>/dev/null) $(head -1 $c/modes 2>/dev/null)"; done'
sh "Framebuffers" 'cat /proc/fb'
sh "Graphics kernel messages" 'dmesg 2>/dev/null | grep -iE "nouveau|drm|efifb|simpledrm|fb0" | head -60'
run "OpenGL" glxinfo -B

# --- input ---
sh "Input devices" 'grep -E "^(N|H|P):" /proc/bus/input/devices'

# --- Apple SMC: fans, sensors, keyboard backlight ---
sh "applesmc / hwmon" 'for h in /sys/class/hwmon/hwmon*; do echo "--- $h: $(cat $h/name)"; for f in $h/fan*_input $h/temp*_input; do [ -e "$f" ] && echo "  $(basename $f) = $(cat $f) $(cat ${f%_input}_label 2>/dev/null)"; done 2>/dev/null | head -20; done'
sh "LEDs (keyboard backlight)" 'ls /sys/class/leds'

# --- power ---
sh "Battery and AC" 'for p in /sys/class/power_supply/*; do echo "--- $p"; cat $p/uevent; done'
sh "Battery wear" 'b=/sys/class/power_supply/BAT0; [ -d $b ] || { echo "no BAT0"; exit; }; if [ -e $b/energy_full ]; then f=$(cat $b/energy_full) d=$(cat $b/energy_full_design) u=Wh; else f=$(cat $b/charge_full) d=$(cat $b/charge_full_design) u=Ah; fi; echo "full now: $((f/1000))m$u  design: $((d/1000))m$u  health: $((100*f/d))%  cycles: $(cat $b/cycle_count 2>/dev/null)"'
sh "Backlight" 'for b in /sys/class/backlight/*; do echo "$b: type=$(cat $b/type) brightness=$(cat $b/brightness)/$(cat $b/max_brightness)"; done'
sh "Suspend support" 'echo "states: $(cat /sys/power/state)"; echo "mem_sleep: $(cat /sys/power/mem_sleep)"; cat /proc/acpi/button/lid/*/state 2>/dev/null'
sh "Wakeup sources" 'cat /proc/acpi/wakeup'
sh "Temperatures" 'for z in /sys/class/thermal/thermal_zone*; do echo "$(cat $z/type): $(( $(cat $z/temp) / 1000 ))C"; done'

# --- network ---
sh "Network interfaces" 'ip -br link'
run "rfkill" rfkill list
sh "Wireless driver and firmware" 'for i in /sys/class/net/*/wireless; do n=$(basename $(dirname $i)); echo "$n driver: $(basename $(readlink -f /sys/class/net/$n/device/driver))"; done; dmesg 2>/dev/null | grep -iE "b43|bcma|ssb|brcm|wl:|wlan" | tail -20'
run "Bluetooth" bluetoothctl show

# --- problems the kernel sees ---
sh "Kernel errors and warnings" 'dmesg --level=emerg,alert,crit,err,warn 2>/dev/null | tail -150'
sh "Missing firmware" 'dmesg 2>/dev/null | grep -iE "firmware|fw" | grep -iE "fail|missing|error|not found|direct" | tail -40'
raw dmesg-full.txt dmesg

# --- boot time of this live system (firmware share is the part we can't remove) ---
run "Boot time" systemd-analyze
sh "Kernel timestamps (first and last lines)" 'dmesg 2>/dev/null | head -3; echo ...; dmesg 2>/dev/null | tail -3'

# --- idle power draw baseline ---
section "Idle power draw (on battery, 60 s)"
bat=/sys/class/power_supply/BAT0
ac_online=0
for m in /sys/class/power_supply/*; do
	[ "$(cat $m/type 2>/dev/null)" = Mains ] && [ "$(cat $m/online 2>/dev/null)" = 1 ] && ac_online=1
done
if [ ! -d "$bat" ]; then
	echo "no BAT0, skipped" >>"$report"
elif [ "$ac_online" = 1 ]; then
	echo "on AC power, skipped. Unplug the charger and run again for this number." >>"$report"
	echo "Skipping the power sample: the charger is plugged in. Unplug and rerun for that number."
else
	echo "Sampling battery draw for 60 s. Leave the laptop alone (screen on, no typing)..."
	echo "brightness: $(cat /sys/class/backlight/*/brightness 2>/dev/null | head -1)/$(cat /sys/class/backlight/*/max_brightness 2>/dev/null | head -1)" >>"$report"
	echo "t_s,watts" >"$out/power-samples.csv"
	for t in $(seq 0 2 58); do
		if [ "$(cat $bat/power_now 2>/dev/null || echo 0)" -gt 0 ]; then
			w=$(awk '{printf "%.2f", $1/1e6}' $bat/power_now)
		else
			w=$(awk -v i="$(cat $bat/current_now)" -v v="$(cat $bat/voltage_now)" 'BEGIN{printf "%.2f", i*v/1e12}')
		fi
		echo "$t,$w" >>"$out/power-samples.csv"
		sleep 2
	done
	awk -F, 'NR>1{s+=$2; n++; if(min==""||$2<min)min=$2; if($2>max)max=$2} END{printf "mean %.2f W  min %.2f W  max %.2f W  (%d samples)\n", s/n, min, max, n}' \
		"$out/power-samples.csv" >>"$report"
	[ -e $bat/energy_now ] && awk -v e="$(cat $bat/energy_now)" -F, 'NR>1{s+=$2;n++} END{if(s>0) printf "estimated runtime at this draw: %.1f h\n", e/1e6/(s/n)}' "$out/power-samples.csv" >>"$report"
fi
run "powertop (if available)" powertop --time=20 --csv="$out/powertop.csv"

# --- optional: Apple EFI flash backup (read-only) ---
if [ "$want_flash" = 1 ]; then
	section "EFI flash backup"
	if ! command -v flashrom >/dev/null; then
		echo "(not installed: flashrom)" | tee -a "$report"
	else
		echo "Reading the firmware flash (read-only, takes a minute)..."
		flashrom -p internal -r "$out/apple-efi-1.bin" >>"$report" 2>&1 &&
			flashrom -p internal -r "$out/apple-efi-2.bin" >>"$report" 2>&1
		if cmp -s "$out/apple-efi-1.bin" "$out/apple-efi-2.bin"; then
			sha256sum "$out/apple-efi-1.bin" >>"$report"
			rm "$out/apple-efi-2.bin"
			echo "two reads match" >>"$report"
		else
			echo "WARNING: reads differ or failed, keep both files and check the log above" >>"$report"
		fi
	fi
fi

# --- what the owner sees ---
section "Answered by hand"
if [ -t 0 ]; then
	echo
	echo "A few quick questions. Answer y / n / ? (don't know), or press Enter to skip."
	for q in \
		"Built-in keyboard and trackpad work" \
		"Brightness keys work" \
		"Wi-Fi shows networks" \
		"Fan is loud / always on" \
		"Battery percentage believable"; do
		read -r -p "  $q? " a
		printf '%-40s %s\n' "$q" "${a:-skipped}" >>"$report"
	done
	read -r -p "  Seconds from power button to the boot picker / chime (stopwatch, optional)? " a
	printf '%-40s %s\n' "Firmware time to boot picker (s)" "${a:-skipped}" >>"$report"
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
