#!/usr/bin/env bash
# Write an image to RECOVERY and set the misc BCB ("boot-recovery" in para) in ONE mtkclient session,
# so the next power-on boots it directly — Android must not run in between, or its
# install-recovery.sh restores stock recovery (see NOTES.md).
#
#   scripts/flash-recovery.sh [image]        default: build/x5init-recovery.img
#   scripts/flash-recovery.sh --undo         stock recovery + stock para back (from the backup)
#
# Phone: off (hold Power ~10 s), unplugged; run this, then plug in WITHOUT holding any key.
set -euo pipefail
cd "$(dirname "$0")/.."
MTK=${MTK:-/data/x5/mtkclient}
BK=${BACKUP:-/data/x5/backup}
if [ "${1:-}" = "--undo" ]; then
	files="$BK/recovery.bin,$BK/para.bin"
else
	img=$(realpath "${1:-build/x5init-recovery.img}")
	name=$(python3 -I scripts/bootimg.py ramdisk-name "$img")
	[ "$name" = RECOVERY ] || { echo "!!! $img: ramdisk name '$name', LK wants RECOVERY in this slot"; exit 1; }
	para=/data/x5/para-boot-recovery.bin
	[ -f "$para" ] || python3 -c "
b=bytearray(open('$BK/para.bin','rb').read()); b[:13]=b'boot-recovery'; open('$para','wb').write(b)"
	files="$img,$para"
fi
log=/data/x5/flash-$(date +%H%M%S).log
echo "writing recovery,para <- $files   (log: $log)"
echo ">>> now plug in the switched-off phone, no keys (or let a boot loop / adb reboot pass by) <<<"
(cd "$MTK" && uv run python mtk.py w recovery,para "$files") 2>&1 | tee "$log"
grep -c '^Wrote' "$log" | grep -qx 2 && echo "OK: both partitions written. Hold Power ~10 s (off), then press Power (no volume keys)." \
	|| { echo "!!! expected 2 'Wrote' lines — check $log"; exit 1; }
