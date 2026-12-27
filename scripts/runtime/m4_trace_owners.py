#!/usr/bin/env python3
"""Map gdb_resource_trace JSONL addresses to same-boot REL sections."""
import argparse
import hashlib
import importlib.util
import json
from pathlib import Path


_spec = importlib.util.spec_from_file_location(
    "m4_evidence", Path(__file__).with_name("m4_evidence.py"))
assert _spec is not None and _spec.loader is not None
m4 = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(m4)

MEM1_START = 0x80000000
MEM1_END = 0x81800000


def owner_or_error(sections, address, size):
    if address is None:
        return None
    try:
        section, offset = m4.address_owner(sections, address, size)
    except ValueError as error:
        return {"error": str(error), "address": address, "size": size}
    return {"section": section, "offset": offset, "address": address, "size": size}


def resource_address(address, size):
    if address is None:
        return None
    end = address + size
    if address < MEM1_START or end < address or end > MEM1_END:
        return {"kind": "outside_mem1", "address": address, "size": size}
    return {"kind": "mem1_resource", "address": address, "size": size}


def require_same_sections(sections, recorded_sections):
    if [list(section) for section in sections] != recorded_sections:
        raise ValueError("trace metadata does not match the same-boot section inventory")


def require_dump_identity(dump_bytes, metadata):
    expected_sha256 = metadata.get("dump_sha256")
    expected_size = metadata.get("dump_size")
    if (expected_sha256 is None or expected_size is None) and isinstance(metadata.get("dump"), dict):
        expected_sha256 = metadata["dump"].get("sha256")
        expected_size = metadata["dump"].get("size")
    if expected_sha256 is None or expected_size is None:
        raise ValueError("trace metadata is missing required dump identity (dump_sha256 / dump_size)")
    actual_size = len(dump_bytes)
    if actual_size != expected_size:
        raise ValueError(
            f"dump size mismatch: expected {expected_size} bytes, got {actual_size}")
    actual_sha256 = hashlib.sha256(dump_bytes).hexdigest()
    if actual_sha256.lower() != expected_sha256.lower():
        raise ValueError(
            f"dump sha256 mismatch: expected {expected_sha256}, got {actual_sha256}")


def analyze_rows(rows, sections):
    """Return provenance-only ownership records for hit rows."""
    reports = []
    for row in rows:
        if "hit" not in row:
            continue
        effective_matches = (
            row.get("r6_plus_r5") is not None
            and row.get("r6_plus_r5") == row.get("watch_address")
        )
        candidate_errors = list(row.get("candidate_schema_errors") or [])
        if not effective_matches and row.get("r6_plus_r5") is not None and row.get("watch_address") is not None:
            mismatch_msg = (
                f"effective address mismatch: r6_plus_r5 ({row.get('r6_plus_r5'):#x}) "
                f"!= watch_address ({row.get('watch_address'):#x})"
            )
            if not any("effective address mismatch" in err for err in candidate_errors):
                candidate_errors.append(mismatch_msg)
        admissible = bool(
            effective_matches
            and not candidate_errors
            and row.get("pc") is not None
        )
        report = {
            "hit": row["hit"],
            "pc": owner_or_error(sections, row.get("pc"), 4),
            "lr": owner_or_error(sections, row.get("lr"), 4),
            "effective": resource_address(row.get("r6_plus_r5"), 1),
            "watch": resource_address(row.get("watch_address"), 1),
            "effective_matches_watch": effective_matches,
            "candidate_schema_errors": candidate_errors if candidate_errors else None,
            "candidate_admissible": admissible,
        }
        reports.append(report)
    return reports


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--dump", required=True, type=Path,
                        help="same-boot full MEM1 dump")
    parser.add_argument("--trace", required=True, type=Path,
                        help="gdb_resource_trace JSONL output")
    parser.add_argument("--meta", required=True, type=Path,
                        help="same-run gdb_resource_trace metadata")
    parser.add_argument("--base", type=lambda value: int(value, 0),
                        default=m4.MEM1)
    args = parser.parse_args()

    dump_bytes = args.dump.read_bytes()
    metadata = json.loads(args.meta.read_text())
    try:
        require_dump_identity(dump_bytes, metadata)
        sections = m4.resolve(m4.Image(dump_bytes, args.base))
        require_same_sections(sections, metadata.get("sections"))
    except ValueError as error:
        parser.exit(1, f"{error}\n")
    rows = []
    with args.trace.open() as source:
        for line_number, line in enumerate(source, 1):
            try:
                row = json.loads(line)
            except json.JSONDecodeError as error:
                parser.exit(1, f"{args.trace}:{line_number}: {error}\n")
            if isinstance(row, dict):
                rows.append(row)
    print(json.dumps({"sections": sections,
                      "rows": analyze_rows(rows, sections)}, indent=2))


if __name__ == "__main__":
    main()
