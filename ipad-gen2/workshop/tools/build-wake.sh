#!/usr/bin/env bash
# Build the iOS helpers (bodo-wake, bodo-escape) on Linux with clang, cctools ld64 and ldid.
set -euo pipefail

if [[ $# != 1 ]]; then
    echo "Usage: IOS_LD=path/to/ld LDID=path/to/ldid $0 OUTPUT_DIR" >&2
    exit 2
fi
: "${IOS_LD:?Set IOS_LD to an ARMv7-capable cctools ld64}"
: "${LDID:?Set LDID to ldid}"
output=$(realpath -m -- "$1")
mkdir -p -- "$output"
source_dir=$(cd -- "$(dirname -- "$0")" && pwd)
scratch=$(mktemp -d)
trap 'rm -rf -- "$scratch"' EXIT

target=(-target armv7-apple-ios8.0 -marm)
link=(-arch armv7 -ios_version_min 8.0)

# The linker needs only the export names and install paths. These dummy
# libraries stay on the host. The executable loads the libraries on iOS.
stub() {
    local name=$1 install_name=$2 symbol
    shift 2
    {
        printf '.text\n.arm\n.p2align 2\n'
        for symbol in "$@"; do
            printf '.globl %s\n%s:\n  bx lr\n' "$symbol" "$symbol"
        done
    } > "$scratch/$name.s"
    clang "${target[@]}" -c "$scratch/$name.s" -o "$scratch/$name.o"
    "$IOS_LD" "${link[@]}" -dylib -install_name "$install_name" \
        -o "$scratch/$name.dylib" "$scratch/$name.o"
}

stub System /usr/lib/libSystem.B.dylib _printf _puts _atoi _usleep _dlopen _dlsym dyld_stub_binder
stub CoreFoundation /System/Library/Frameworks/CoreFoundation.framework/CoreFoundation \
    _CFAbsoluteTimeGetCurrent _CFDateCreate _CFStringCreateWithCString _CFRelease \
    _CFRunLoopGetCurrent _CFRunLoopRunInMode
stub IOKit /System/Library/Frameworks/IOKit.framework/Versions/A/IOKit _IOPMSchedulePowerEvent

cat > "$scratch/escape.xml" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>com.apple.private.hid.client.event-monitor</key>
    <true/>
</dict>
</plist>
PLIST

build() {
    local name=$1 entitlements=${2:-}
    clang "${target[@]}" -Os -fno-stack-protector -Wall -Wextra -Werror \
        -c "$source_dir/$name.c" -o "$scratch/$name.o"
    "$IOS_LD" "${link[@]}" -pie -o "$scratch/$name" "$scratch/$name.o" \
        "$scratch/System.dylib" "$scratch/CoreFoundation.dylib" "$scratch/IOKit.dylib"
    "$LDID" "-S$entitlements" "$scratch/$name"
    install -m 755 "$scratch/$name" "$output/$name"
}

build bodo-wake
build bodo-escape "$scratch/escape.xml"
