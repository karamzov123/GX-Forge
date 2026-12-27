#!/usr/bin/env bash
# Runs every test with retail data required (no silent skips).
set -euo pipefail
: "${GX_RETAIL_FILES:?set GX_RETAIL_FILES to an extracted GFZE01 files/ directory}"
: "${GX_RETAIL_ISO:?set GX_RETAIL_ISO to a plain GFZE01 .iso}"
export GX_REQUIRE_RETAIL=1
cd "$(dirname "$0")/.."
# Retail tests run in parallel and several write a patched ~1.5 GB ISO each;
# a RAM-backed /tmp (7.5 GB tmpfs here) runs out. Keep them on disk.
export TMPDIR="${GX_GATE_TMPDIR:-$PWD/target/gate-tmp}"
mkdir -p "$TMPDIR"
cargo test --workspace -- --nocapture
cargo clippy --workspace --all-targets -- -D warnings
