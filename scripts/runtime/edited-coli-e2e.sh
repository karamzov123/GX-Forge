#!/usr/bin/env bash
# End-to-end runtime proof of an edited COLI: import a course from a plain
# GFZE01 ISO, change one alignment NUL after a string terminator in coli.bin,
# patch a copy of the ISO, audit the diff, then boot it in Dolphin and require
# the forced course to load with the edited byte present and racers moving.
#
# Usage: scripts/runtime/edited-coli-e2e.sh [course] [work-dir]
# Needs GX_RETAIL_ISO; work-dir defaults to the git-ignored retail/runtime.
# GX_E2E_RECOMPRESS_STAGE=1 also recompresses st##.gma.lz/st##.tpl.lz with our
# encoder so they are zero-padded into their original extents.
set -euo pipefail
: "${GX_RETAIL_ISO:?set GX_RETAIL_ISO to a plain GFZE01 .iso}"
course="${1:-1}"
root="$(cd "$(dirname "$0")/../.." && pwd)"
work="${2:-$root/retail/runtime}"
id="$(printf %02d "$course")"
project="$work/c$id"
edited_iso="$work/c$id-edited.iso"

cd "$root"
cargo build --release --quiet
gx=target/release/gx
mkdir -p "$work"
rm -rf "$project" "$edited_iso"

"$gx" project import-iso "$GX_RETAIL_ISO" "$project" --slot "$course"
"$gx" lz decompress "$project/assets/stage/COLI_COURSE$id.lz" "$work/c$id-original-coli.bin"
python3 - "$project/coli.bin" <<'EOF'
import sys
path = sys.argv[1]
data = bytearray(open(path, "rb").read())
# Last NUL that follows a printable string's own terminator: padding, not data.
offset = max(i + 1 for i in range(1, len(data) - 1)
             if 0x20 <= data[i - 1] < 0x7F and data[i] == 0 and data[i + 1] == 0)
data[offset] = 0x47
open(path, "wb").write(data)
print(f"edited coli.bin offset {offset:#x}: 0x00 -> 0x47")
EOF
if [ "${GX_E2E_RECOMPRESS_STAGE:-0}" = 1 ]; then
  for kind in gma tpl; do
    asset="$project/assets/stage/st$id.$kind.lz"
    "$gx" lz decompress "$asset" "$work/st$id.$kind"
    "$gx" lz compress "$work/st$id.$kind" "$asset"
    rm "$work/st$id.$kind"
  done
fi
"$gx" project patch-iso "$GX_RETAIL_ISO" "$project" "$edited_iso"
"$gx" iso diff "$GX_RETAIL_ISO" "$edited_iso"
# Dolphin and profile template: GX_DOLPHIN / GX_DOLPHIN_TEMPLATE (see README).
"$gx" test course --iso "$edited_iso" --course "$course" \
  --expect-coli "$project/coli.bin" --baseline-coli "$work/c$id-original-coli.bin"
