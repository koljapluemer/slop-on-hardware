#!/bin/sh
set -eu
out=$1
target=$2
here=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
deps=${GALLERY_LVGL_DEPS:-$here/../target/lvgl-deps}
mkdir -p "$deps"
deps=$(CDPATH= cd -- "$deps" && pwd)

fetch() (
    name=$1
    url=$2
    checksum=$3
    test -f "$deps/$name/.ready" && exit 0
    exec 9>"$deps/$name.lock"
    flock -x 9
    if [ ! -f "$deps/$name/.ready" ]; then
        mkdir -p "$deps/$name"
        archive=$(mktemp "$deps/$name.XXXXXX")
        trap 'rm -f -- "$archive"' EXIT
        curl -fsSL --retry 2 "$url" -o "$archive"
        printf '%s  %s\n' "$checksum" "$archive" | sha256sum -c
        tar -xzf "$archive" -C "$deps/$name" --strip-components=1
        touch "$deps/$name/.ready"
        rm -f -- "$archive"
        trap - EXIT
    fi
)

fetch lvgl https://codeload.github.com/lvgl/lvgl/tar.gz/refs/tags/v9.4.0 \
    932c864de98431b38c5758a87f1de12bbee7b76943b8312bcf13d2f29ac14627

set --
if [ "$target" = armv7-unknown-linux-musleabihf ]; then
    fetch musl https://musl.libc.org/releases/musl-1.2.5.tar.gz \
        a9a118bbe84d8764da0ea0d28b3ab3fae8477fc7c75e4
    if [ ! -f "$out/sysroot/usr/include/stdlib.h" ]; then
        mkdir -p "$out/musl"
        (cd "$out/musl" && "$deps/musl/configure" --target=arm-linux-musleabihf \
            --prefix="$out/sysroot/usr" CC="clang --target=$target" && make install-headers)
    fi
    set -- -DCMAKE_SYSTEM_NAME=Linux -DCMAKE_SYSTEM_PROCESSOR=armv7 \
        -DCMAKE_C_COMPILER=clang -DCMAKE_CXX_COMPILER=clang++ -DCMAKE_ASM_COMPILER=clang \
        "-DCMAKE_C_COMPILER_TARGET=$target" "-DCMAKE_CXX_COMPILER_TARGET=$target" \
        "-DCMAKE_ASM_COMPILER_TARGET=$target" "-DCMAKE_SYSROOT=$out/sysroot" \
        -DCMAKE_TRY_COMPILE_TARGET_TYPE=STATIC_LIBRARY
fi
cmake -G Ninja -B "$out/cmake" -S "$here" "-DLVGL_SOURCE=$deps/lvgl" -DCMAKE_BUILD_TYPE=MinSizeRel "$@"
cmake --build "$out/cmake" --target gallery_caption --parallel 6
