#!/usr/bin/env bash
# Build, copy to the iPad (Linux running, USB link up) and start in place of
# fbkeyboard and p105-keys. Log: /tmp/workshop.log on the iPad. Uses data/board.tsv if present.
set -euo pipefail
cd "$(dirname "$0")"
cargo build --release
ssh ipad2-linux 'cat > /tmp/workshop.new && chmod +x /tmp/workshop.new && mv /tmp/workshop.new /tmp/workshop' \
    < target/armv7-unknown-linux-musleabihf/release/workshop
ssh ipad2-linux '
    killall workshop fbkeyboard p105-keys 2>/dev/null || true
    sleep 1
    echo 0 > /sys/class/backlight/apple-pmu-wled/bl_power
    setsid /tmp/workshop >/tmp/workshop.log 2>&1 </dev/null &
    pid=$!
    sleep 1
    cat /tmp/workshop.log
    kill -0 "$pid"
'
