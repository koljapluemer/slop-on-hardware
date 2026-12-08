#!/bin/bash
# Does b43 give usable Wi-Fi on the BCM4322? Run in the Arch live system, stick mounted at /mnt/s:
#
#   mkdir -p /mnt/s && mount /dev/disk/by-label/ARCH_202612 /mnt/s
#   bash /mnt/s/wifi-test.sh [SSID]          # asks for the passphrase; ~11 min
#
# Needs /mnt/s/b43/ (firmware from b43-fwcutter). Writes wifi-test-<time>.log to the stick.
set -u
s=$(cd "$(dirname "$0")" && pwd)
log=$s/wifi-test-$(date +%Y%m%d-%H%M%S).log
exec > >(tee "$log") 2>&1
step() { echo; echo "== $*"; }

step firmware
mkdir -p /lib/firmware/b43 && cp "$s"/b43/* /lib/firmware/b43/ && ls /lib/firmware/b43 | tr '\n' ' '; echo
modprobe -r b43 2>/dev/null; modprobe b43; sleep 3
dmesg | grep -iE 'b43|ssb|bcma' | tail -15

dev=$(iw dev | awk '/Interface/ {print $2; exit}')
[ -n "$dev" ] || { echo "no wireless interface: b43 did not come up"; exit 1; }
step "interface $dev"
iw phy | grep -E 'Band|MHz \[' | grep -v disabled | head -30

step scan
iwctl station "$dev" scan; sleep 5
iwctl station "$dev" get-networks
ssid=${1:-}
[ -n "$ssid" ] || read -rp "SSID: " ssid
read -rsp "Passphrase (empty for open networks): " pw </dev/tty; echo   # not echoed, not logged
iwctl ${pw:+--passphrase "$pw"} station "$dev" connect "$ssid" || { echo "connect failed"; dmesg | tail -20; exit 1; }
for _ in $(seq 30); do ip -4 addr show "$dev" | grep -q inet && break; sleep 1; done
ip -4 addr show "$dev"; iw dev "$dev" link

gw=$(ip route | awk '/default/ {print $3; exit}')
step "throughput (30 s download)"
curl -s -o /dev/null --max-time 30 -w 'avg %{speed_download} B/s, %{size_download} B\n' \
    https://geo.mirror.pkgbuild.com/iso/latest/archlinux-x86_64.iso

step "10 min ping to gateway $gw"
ping -i 1 -c 600 -q "$gw"
iw dev "$dev" link
step "b43 messages during the test"
dmesg | grep -iE 'b43|wlan|deauth|disassoc|firmware' | tail -30
echo; echo "log: $log"
sync
