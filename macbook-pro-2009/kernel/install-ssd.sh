#!/usr/bin/env bash
# Install notes on the MacBook's internal SSD. Run from the Arch live system on the stick:
#
#   mkdir -p /mnt/s && mount /dev/disk/by-label/ARCH_202612 /mnt/s
#   bash /mnt/s/notes-boot/install-ssd.sh
#
# First run: keeps partition 1 (the 200 MB EFI partition), deletes macOS and Recovery HD,
# makes the rest one ext4 partition labelled "notes", moves the stick's notes (and PIN) there,
# puts the kernel at EFI/BOOT/BOOTX64.EFI and adds a firmware boot entry for it.
# Later runs (a "notes" partition exists): only the kernel is replaced; nothing is erased.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
stick=$(dirname "$here")
disk=/dev/sda
esp=${disk}1
data=${disk}2
die() { echo "install-ssd: $*" >&2; exit 1; }

[ -f "$here/BOOTX64.EFI" ] || die "no BOOTX64.EFI next to this script"
lsblk -dno MODEL "$disk" | grep -q 'INTEL SSDSA2M080' || die "$disk is not the Mac's Intel SSD"
[ "$(lsblk -no PARTTYPE "$esp")" = c12a7328-f81f-11d2-ba4b-00a0c93ec93b ] || die "$esp is not an EFI partition"
lsblk -o NAME,SIZE,FSTYPE,LABEL,PARTTYPENAME "$disk"

mkdir -p /mnt/notes
if [ "$(lsblk -no LABEL "$data" 2>/dev/null)" = notes ] && [ "$(lsblk -no FSTYPE "$data")" = ext4 ]; then
    mount "$data" /mnt/notes && [ -d /mnt/notes/notes ] \
        || die "$data says it is the notes partition but has no notes folder; nothing changed"
    umount /mnt/notes
    echo "notes is installed already: replacing the kernel only"
else
    echo
    echo "This ERASES macOS and Recovery HD on $disk (everything but the EFI partition)."
    read -r -p 'Type "erase macos" to go on: ' answer
    [ "$answer" = "erase macos" ] || die "nothing changed"
    umount "${disk}"[23] 2>/dev/null || true
    n=$(sgdisk -p "$disk" | awk '/^ +[0-9]+ /{print $1}')
    for p in $n; do [ "$p" = 1 ] || sgdisk -d "$p" "$disk" >/dev/null; done
    sgdisk -n 2:0:0 -t 2:8300 -c 2:notes "$disk" >/dev/null
    # make the kernel use the new table: partx -u can't move a partition's start, and the new
    # partition 2 starts elsewhere than macOS's did
    blockdev --rereadpt "$disk"
    udevadm settle
    want=$(sgdisk -i 2 "$disk" | awk '/^First sector:/{print $3}')
    [ "$(cat /sys/class/block/${data##*/}/start)" = "$want" ] \
        || die "the kernel still has the old partition table; reboot into Arch and run this again"
    mkfs.ext4 -q -F -L notes -m 0 "$data"
    mount "$data" /mnt/notes
    mkdir -p /mnt/notes/notes
    # the stick's notes move to the SSD. The stick keeps a renamed copy that nothing opens, so
    # it can't be mistaken for the live notes later.
    if [ -d "$stick/notes" ]; then
        cp -r --preserve=timestamps "$stick/notes/." /mnt/notes/notes/
        echo "copied $(ls -A /mnt/notes/notes | wc -l) files from the stick"
        sync
        mv "$stick/notes" "$stick/notes-moved-to-ssd-$(date -u +%Y%m%d%H%M)"
    fi
    umount /mnt/notes
fi

# Sync: Syncthing and Wi-Fi in /data/sys. The Mac's Syncthing identity is made here, on the Mac,
# so its key never leaves the SSD; only its device ID goes to the stick, for pair-pc.sh.
if [ -x "$here/syncthing" ] && [ -f "$here/pc-device-id.txt" ]; then
    mount "$data" /mnt/notes
    sys=/mnt/notes/sys
    home=$sys/syncthing-home
    mkdir -p "$sys"
    cp "$here/syncthing" "$sys/syncthing.new"
    mv "$sys/syncthing.new" "$sys/syncthing"
    pc=$(tr -d '[:space:]' <"$here/pc-device-id.txt")
    if [ ! -f "$home/cert.pem" ]; then
        "$sys/syncthing" generate --home="$home" --no-default-folder >/dev/null
        me=$("$sys/syncthing" serve --home="$home" --device-id)
        key=$(head -c 24 /dev/urandom | base64 | tr -d '/+=')
        # The PC is the hub and the introducer: devices it shares "notes" with (a phone, another
        # laptop) are added here automatically. Discovery on the local network only.
        cat >"$home/config.xml" <<EOF
<configuration version="37">
    <folder id="notes" label="notes" path="/data/notes" type="sendreceive" rescanIntervalS="3600" fsWatcherEnabled="true" fsWatcherDelayS="1" ignorePerms="true">
        <device id="$me"></device>
        <device id="$pc"></device>
    </folder>
    <device id="$me" name="macbook" compression="metadata"><address>dynamic</address></device>
    <device id="$pc" name="pc" compression="metadata" introducer="true"><address>dynamic</address></device>
    <gui enabled="true" tls="false"><address>127.0.0.1:8384</address><apikey>$key</apikey></gui>
    <options>
        <listenAddress>tcp://:22000</listenAddress>
        <globalAnnounceEnabled>false</globalAnnounceEnabled>
        <localAnnounceEnabled>true</localAnnounceEnabled>
        <relaysEnabled>false</relaysEnabled>
        <natEnabled>false</natEnabled>
        <urAccepted>-1</urAccepted>
        <autoUpgradeIntervalH>0</autoUpgradeIntervalH>
        <crashReportingEnabled>false</crashReportingEnabled>
        <startBrowser>false</startBrowser>
    </options>
</configuration>
EOF
        echo "$pc" >"$sys/sync-peer"
    fi
    "$sys/syncthing" serve --home="$home" --device-id >"$here/mac-device-id.txt"
    echo "Mac's Syncthing ID: $(cat "$here/mac-device-id.txt") (also in notes-boot/mac-device-id.txt)"
    # the PIN and notes' temp files stay on the Mac
    mkdir -p /mnt/notes/notes
    [ -f /mnt/notes/notes/.stignore ] || printf '.notes-pin\n.*.tmp\n' >/mnt/notes/notes/.stignore

    wifi=$sys/wpa_supplicant.conf
    if [ -f "$wifi" ]; then
        read -r -p "Wi-Fi is set up for $(sed -n 's/^[[:space:]]*ssid="\(.*\)"/\1/p' "$wifi"); change it? [y/N] " a
        [ "$a" = y ] && rm "$wifi"
    fi
    if [ ! -f "$wifi" ]; then
        read -r -p "Wi-Fi name (SSID): " ssid
        read -r -s -p "Wi-Fi password: " pass; echo
        read -r -p "Country code, e.g. DE (empty: none): " cc
        # only the derived key is stored, not the password
        { [ -n "$cc" ] && echo "country=$cc"; wpa_passphrase "$ssid" "$pass" | grep -v '^[[:space:]]*#psk='; } >"$wifi.new"
        chmod 600 "$wifi.new"
        mv "$wifi.new" "$wifi"
    fi
    umount /mnt/notes
fi

mkdir -p /mnt/esp
mount "$esp" /mnt/esp
mkdir -p /mnt/esp/EFI/BOOT
cp "$here/BOOTX64.EFI" /mnt/esp/EFI/BOOT/BOOTX64.EFI.new
sync
mv /mnt/esp/EFI/BOOT/BOOTX64.EFI.new /mnt/esp/EFI/BOOT/BOOTX64.EFI
umount /mnt/esp

# Apple's firmware may ignore this; without it, it finds EFI/BOOT/BOOTX64.EFI by searching
if ! efibootmgr | grep -q '\* notes\s'; then
    efibootmgr -q -c -d "$disk" -p 1 -L notes -l '\EFI\BOOT\BOOTX64.EFI' || echo "no firmware boot entry (fine)"
fi
sync
echo "done: take the stick out and reboot"
