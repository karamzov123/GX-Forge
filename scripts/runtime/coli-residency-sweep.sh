#!/usr/bin/env bash
# Verify COLI residency for every retail course, one Dolphin process at a time.
# Each slot gets its own imported project, expected coli.bin, JSON report, and
# validated 24 MiB MEM1 dump under the supplied work directory.
#
# Usage: scripts/runtime/coli-residency-sweep.sh [work-dir] [slot...]
# Needs GX_RETAIL_ISO, GX_DOLPHIN, and GX_DOLPHIN_TEMPLATE (or defaults).
set -u -o pipefail
root="$(cd "$(dirname "$0")/../.." && pwd)"
iso="${GX_RETAIL_ISO:?set GX_RETAIL_ISO to a plain GFZE01 .iso}"
dolphin="${GX_DOLPHIN:-dolphin-emu}"
template="${GX_DOLPHIN_TEMPLATE:?set GX_DOLPHIN_TEMPLATE to the Dolphin profile template}"
work="${1:-$root/retail/runtime/coli-sweep}"
if [ "$#" -gt 0 ]; then shift; fi
slots=("$@")
if [ ${#slots[@]} -eq 0 ]; then
  slots=(1 3 5 7 8 9 10 11 13 14 15 16 17 21 24 25 26 27 28 29 31 32 33 34 35 36 37 38 39 40 41 42 43 44 45 49 50)
fi
mkdir -p "$work"
gx="$root/target/release/gx"
for slot in "${slots[@]}"; do
  id=$(printf '%02d' "$slot")
  project="$work/c$id-project"
  report="$work/c$id-report.json"
  dump="$work/c$id-mem1.bin"
  rm -rf "$project"
  rm -f "$report" "$dump"
  "$gx" project import-iso "$iso" "$project" --slot "$slot" || exit $?
  # This command owns the only Dolphin process in the sweep.
  timeout 240s env GX_DOLPHIN="$dolphin" GX_DOLPHIN_TEMPLATE="$template" \
    "$gx" test course --iso "$iso" --course "$slot" \
    --expect-coli "$project/coli.bin" --dump-mem1 "$dump" > "$report" 2>&1
  rc=$?
  printf 'slot=%s rc=%s report=%s dump=%s\n' "$slot" "$rc" "$report" "$dump"
done

python3 - "$work" "${slots[@]}" <<'PY'
import json
import pathlib
import sys

work = pathlib.Path(sys.argv[1])
slots = [int(value) for value in sys.argv[2:]]
failures = []
for slot in slots:
    ident = f"c{slot:02d}"
    report_path = work / f"{ident}-report.json"
    dump_path = work / f"{ident}-mem1.bin"
    try:
        report = json.loads(report_path.read_text())
        dump_size = dump_path.stat().st_size
    except (OSError, json.JSONDecodeError) as error:
        failures.append((slot, str(error)))
        continue
    if report.get("passed") is not True:
        failures.append((slot, "report passed is not true"))
    if report.get("coli_buffer") is None:
        failures.append((slot, "report coli_buffer is null"))
    if dump_size != 24 * 1024 * 1024:
        failures.append((slot, f"MEM1 dump is {dump_size} bytes"))
print(f"validated {len(slots) - len(failures)}/{len(slots)} course reports")
for slot, reason in failures:
    print(f"invalid slot {slot}: {reason}")
raise SystemExit(bool(failures))
PY
