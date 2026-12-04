#!/usr/bin/env bash
# Build, copy to the iPad (Linux running, USB link up) and start in place of
# fbkeyboard. Log: /tmp/workshop.log on the iPad. Uses data/board.tsv if present.
set -euo pipefail
cd "$(dirname "$0")"
cargo build --release
ssh ipad2-linux 'killall workshop 2>/dev/null; cat > /tmp/workshop.new && chmod +x /tmp/workshop.new && mv /tmp/workshop.new /tmp/workshop' \
    < target/armv7-unknown-linux-musleabihf/release/workshop
ssh ipad2-linux 'killall fbkeyboard 2>/dev/null; setsid /tmp/workshop >/tmp/workshop.log 2>&1 </dev/null & sleep 1; cat /tmp/workshop.log'
