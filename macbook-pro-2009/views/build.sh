#!/usr/bin/env bash
# Build every view in this folder and put it where Syncthing sends it to the Mac.
#
#   ./build.sh            build all views into $VIEWS_OUT (default ~/notes-views)
#   ./build.sh todos      just one
#
# Each view is a crate here with a manifest.json beside its Cargo.toml; the result is
# $VIEWS_OUT/<name>/{manifest.json,view.wasm}. Share $VIEWS_OUT with the Mac as Syncthing folder
# "views", Send Only. Needs `rustup target add wasm32-unknown-unknown`.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
out=${VIEWS_OUT:-$HOME/notes-views}
names=("$@")
if [ ${#names[@]} -eq 0 ]; then
    for m in "$here"/*/manifest.json; do names+=("$(basename "$(dirname "$m")")"); done
fi
for name in "${names[@]}"; do
    [ -f "$here/$name/manifest.json" ] || { echo "no view called $name" >&2; exit 1; }
    cargo build --release --target wasm32-unknown-unknown --manifest-path "$here/Cargo.toml" -p "$name"
    mkdir -p "$out/$name"
    # temp file + rename, so neither the Mac's notes nor Syncthing sees half a module
    cp "$here/target/wasm32-unknown-unknown/release/$name.wasm" "$out/$name/.view.wasm.tmp"
    mv "$out/$name/.view.wasm.tmp" "$out/$name/view.wasm"
    cp "$here/$name/manifest.json" "$out/$name/.manifest.json.tmp"
    mv "$out/$name/.manifest.json.tmp" "$out/$name/manifest.json"
    [ ! -f "$here/$name/icon.mask" ] || cp "$here/$name/icon.mask" "$out/$name/icon.mask"
    echo "$name: $(stat -c %s "$out/$name/view.wasm") bytes -> $out/$name"
done
