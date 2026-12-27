#!/usr/bin/env bash
# Run edited-coli-e2e.sh (edited COLI + recompressed stage GMA/TPL) for every
# retail GFZE01 course slot, deleting each derived ISO afterwards. Writes one
# "slot<TAB>result" line per course to <work-dir>/all-courses.tsv and exits
# non-zero if any course fails.
#
# Usage: scripts/runtime/all-courses-e2e.sh [work-dir] [slot...]
# Needs GX_RETAIL_ISO, GX_DOLPHIN, GX_DOLPHIN_TEMPLATE.
set -uo pipefail
root="$(cd "$(dirname "$0")/../.." && pwd)"
work="${1:-$root/retail/runtime/all}"
shift || true
slots=("$@")
if [ ${#slots[@]} -eq 0 ]; then
  slots=(1 3 5 7 8 9 10 11 13 14 15 16 17 21 24 25 26 27 28 29 31 32 33 34 35 36 37 38 39 40 41 42 43 44 45 49 50)
fi
mkdir -p "$work"
summary="$work/all-courses.tsv"
: > "$summary"
failed=0
for slot in "${slots[@]}"; do
  log="$work/c$(printf %02d "$slot").log"
  if GX_E2E_RECOMPRESS_STAGE=1 "$root/scripts/runtime/edited-coli-e2e.sh" "$slot" "$work" > "$log" 2>&1; then
    result=pass
  else
    result=fail
    failed=1
  fi
  rm -f "$work/c$(printf %02d "$slot")-edited.iso"
  printf '%s\t%s\n' "$slot" "$result" | tee -a "$summary"
done
exit "$failed"
