#!/usr/bin/env bash
# Subset Noto fonts into init/assets/fonts (embedded into the binary).
# Latin font: Latin incl. Vietnamese, Cyrillic, punctuation. Arabic font: base
# letters, harakat and the presentation forms gfx.rs shapes into.
# CJK isn't embedded: scripts/sync.py subsets it to the decks' characters and puts
# it on the SD card. Here only the test fixture's CJK subset is made.
set -euo pipefail
cd "$(dirname "$0")/.."
[ -x .venv/bin/pyftsubset ] || { python3 -m venv .venv && .venv/bin/pip install -q fonttools pyserial; }
OUT=init/assets/fonts
mkdir -p "$OUT"
NOTO=/usr/share/fonts/truetype/noto
CJK=/usr/share/fonts/opentype/noto
LATIN="U+0020-007E,U+00A0-024F,U+0300-036F,U+0400-04FF,U+1E00-1EFF,U+2000-206F,U+2190-2193,U+2212,U+25B2,U+25BC"
for w in Regular SemiBold Bold; do
  .venv/bin/pyftsubset "$NOTO/NotoSans-$w.ttf" --unicodes="$LATIN" \
    --layout-features='kern' --output-file="$OUT/NotoSans-$w.ttf"
done
FIX=init/testdata/flashcards
mkdir -p "$FIX/fonts"
HAN=$(cat "$FIX"/decks/*.json | .venv/bin/python -I -c '
import sys
s = sys.stdin.read()
print("".join(sorted({c for c in s if ord(c) >= 0x2E80})))')
for w in Regular Bold; do
  .venv/bin/pyftsubset "$CJK/NotoSansCJK-$w.ttc" --font-number=2 --text="$HAN" \
    --output-file="$FIX/fonts/NotoSansSC-$w.otf"
done
ARABIC="U+060C,U+061B,U+061F,U+0621-063A,U+0640-0652,U+0670,U+FE70-FEFC"
.venv/bin/pyftsubset "$NOTO/NotoNaskhArabic-Regular.ttf" --unicodes="$ARABIC" \
  --layout-features='' --output-file="$OUT/NotoNaskhArabic-Regular.ttf"
ls -l "$OUT" "$FIX/fonts"
