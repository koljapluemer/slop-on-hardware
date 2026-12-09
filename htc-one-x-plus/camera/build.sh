#!/bin/sh
# Build the camera helpers for Carbon's bionic (Android 5.1 = API 22), armv7a, PIE.
set -e
NDK=${NDK:-$HOME/Android/Sdk/ndk/28.2.13676358}
CC=$NDK/toolchains/llvm/prebuilt/linux-x86_64/bin/armv7a-linux-androideabi22-clang
OUT=${OUT:-/data/enrc2b/camera}
mkdir -p "$OUT"
cd "$(dirname "$0")"
for p in camprobe camshot; do
    $CC -O2 -Wall -fPIE -pie -Wl,--hash-style=both -o "$OUT/$p" $p.c -ldl
done
$CC -O2 -Wall -fPIC -shared -Wl,--hash-style=both -Wl,-soname,libsensorshim.so \
    -o "$OUT/libsensorshim.so" sensorshim.c
ls -l "$OUT"
