#!/usr/bin/env bash
# Fetch Broadcom's wl 6.30.163.46 and cut the b43 firmware out of it (BCM4322 needs ucode16_mimo.fw).
#
#   tools/get-b43-firmware.sh OUTDIR        writes OUTDIR/b43/*.fw
#
# The firmware can't be redistributed, so it is not in git. lwfinger.com (the upstream URL) was down
# on 2026-12-08; Gentoo's distfiles mirror has the same file (SHA-512 from Gentoo's Manifest).
# b43-fwcutter comes from the host or, failing that, from the Arch ISO on the stick.
set -euo pipefail
out=${1:?usage: $0 OUTDIR}
stick=${STICK:-/run/media/$USER/ARCH_202612}
f=broadcom-wl-6.30.163.46.tar.bz2
sha512=0144894fbbb5e8ebab6c423d9bd0f3249be94f2f468a50b8bf721a3b17f1f6e57467c79e87abc8d136bfc92e701ed046885fead892e9a73efa5217d710311ae9
work=$(mktemp -d)
trap 'chmod -R u+w "$work"; rm -rf -- "$work"' EXIT

curl -fsSL --connect-timeout 15 -o "$work/$f" "https://distfiles.gentoo.org/distfiles/c5/$f" \
    || curl -fsSL --connect-timeout 15 -o "$work/$f" "https://www.lwfinger.com/b43-firmware/$f"
echo "$sha512  $work/$f" | sha512sum -c --quiet

fwc=$(command -v b43-fwcutter || true)
if [ -z "$fwc" ]; then
    unsquashfs -q -n -d "$work/sfs" "$stick/arch/x86_64/airootfs.sfs" usr/bin/b43-fwcutter >/dev/null
    fwc=$work/sfs/usr/bin/b43-fwcutter
fi
tar xjf "$work/$f" -C "$work"
mkdir -p "$out"
"$fwc" -w "$out" "$work/broadcom-wl-6.30.163.46.wl_apsta.o" >/dev/null
ls "$out/b43/ucode16_mimo.fw"
