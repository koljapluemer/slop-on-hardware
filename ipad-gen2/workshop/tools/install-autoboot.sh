#!/usr/bin/env bash
# Install or remove the iOS startup job that hands over to Linux.
# iPad booted into iOS, `iproxy 2222:22` running (ssh alias ipad2, see ../../NOTES.md).
# HELPERS_DIR is the output of build-wake.sh (bodo-wake, bodo-escape).
set -euo pipefail

usage() { echo "Usage: $0 install HELPERS_DIR | $0 uninstall" >&2; exit 2; }
[[ $# -ge 1 ]] || usage
here=$(cd -- "$(dirname -- "$0")" && pwd)
dir=/usr/local/cascadia
plist=/Library/LaunchDaemons/org.bodo.autoboot.plist

put() { # put LOCAL REMOTE MODE
    ssh ipad2 "cat > '$2.new' && chmod $3 '$2.new' && chown root:wheel '$2.new' && mv '$2.new' '$2'" < "$1"
}

case $1 in
    install)
        [[ $# == 2 && -x "$2/bodo-wake" && -x "$2/bodo-escape" ]] || usage
        ssh ipad2 "mkdir -p $dir && test -x /usr/bin/linux"
        put "$2/bodo-wake" "$dir/bodo-wake" 755
        put "$2/bodo-escape" "$dir/bodo-escape" 755
        put "$here/bodo-linux" "$dir/bodo-linux" 755
        put "$here/bodo-autoboot" "$dir/bodo-autoboot" 755
        put "$here/org.bodo.autoboot.plist" "$plist" 644
        echo "Installed. It runs on the next iOS boot; $dir/bodo-escape alone tests the buttons."
        ;;
    uninstall)
        [[ $# == 1 ]] || usage
        ssh ipad2 "rm -f $plist $dir/bodo-autoboot"
        echo "Removed the startup job; the helpers stay in $dir."
        ;;
    *) usage ;;
esac
