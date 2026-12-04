#!/usr/bin/env bash
# Subset Noto Sans into assets/fonts (embedded in the binary): Latin, Greek
# (Ω), and the few symbols the UI draws. Needs fonttools (pyftsubset).
set -euo pipefail
cd "$(dirname "$0")/.."
SUBSET=${PYFTSUBSET:-"uvx --from fonttools pyftsubset"}
NOTO=/usr/share/fonts/truetype/noto
U="U+0020-007E,U+00A0-017F,U+0370-03FF,U+2000-206F,U+2100-2135,U+2190-2193,U+2212,U+2300,U+25B2-25C0"
for w in Regular SemiBold Bold; do
  $SUBSET "$NOTO/NotoSans-$w.ttf" --unicodes="$U" --layout-features='' --output-file="assets/fonts/NotoSans-$w.ttf"
done
ls -l assets/fonts
