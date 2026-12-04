#!/usr/bin/env bash
# Package the kiosk with Cascadia's laptop-free installer in a private directory.
set -euo pipefail
umask 077

if [[ $# != 3 || ( "$1" != build && "$1" != install ) ]]; then
    echo "Usage: $0 {build|install} CASCADIA_CHECKOUT KIOSK_BUNDLE" >&2
    exit 2
fi
action=$1
checkout=$(realpath -- "$2")
bundle=$(realpath -- "$3")
source_a5="$checkout/devices/a5"
[[ -s "$bundle" && $(cat "$source_a5/output/board") == k93 ]]

staging=$(mktemp -d)
trap 'rm -rf -- "$staging"' EXIT
a5="$staging/devices/a5"
mkdir -p "$a5"/{tools,build/k93,output}
ln -s "$checkout/lib" "$staging/lib"
ln -s "$source_a5/scripts" "$a5/scripts"
ln -s "$source_a5/tools/ios-ssh.sh" "$a5/tools/ios-ssh.sh"
ln -s "$source_a5/tools/mtdump" "$a5/tools/mtdump"
ln -s "$source_a5/build/cache" "$a5/build/cache"
ln -s "$source_a5/build/k93/bootchain-v2" "$a5/build/k93/bootchain-v2"
ln -s "$source_a5/build/k93/firmware-12H321" "$a5/build/k93/firmware-12H321"
ln -s "$bundle" "$a5/output/staging-bundle.bin"
printf 'k93\n' > "$a5/output/board"
cp "$source_a5/tools/k93-pcless.sh" "$a5/tools/"
IPSW="${IPSW:-$checkout/iPad2,1_8.4.1_12H321_Restore.ipsw}" \
    bash "$a5/tools/k93-pcless.sh" "$action"
