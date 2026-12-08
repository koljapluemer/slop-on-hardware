#!/usr/bin/env bash
# Pair this PC's Syncthing with the Mac, after install-ssd.sh ran on the Mac (it leaves the Mac's
# device ID on the stick). Shares folder "notes" at DIR (default ~/Sync/notes) with the Mac only.
#
#   kernel/pair-pc.sh [DIR]
set -euo pipefail
stick=${STICK:-/run/media/$USER/ARCH_202612}
dir=${1:-$HOME/Sync/notes}
mac=$(tr -d '[:space:]' <"$stick/notes-boot/mac-device-id.txt")
[[ $mac =~ ^[A-Z0-9]{7}(-[A-Z0-9]{7}){7}$ ]] || { echo "no Mac device ID on the stick" >&2; exit 1; }

mkdir -p "$dir"
# the Mac's PIN and notes' temp files never come here
[ -f "$dir/.stignore" ] || printf '.notes-pin\n.*.tmp\n' >"$dir/.stignore"

st() { syncthing cli config "$@"; }
st devices list | grep -qx "$mac" || st devices add --device-id "$mac" --name macbook
st folders list | grep -qx notes || st folders add --id notes --label notes --path "$dir"
st folders notes devices list | grep -qx "$mac" || st folders notes devices add --device-id "$mac"
echo "paired: folder notes ($dir) <-> macbook ($mac)"
