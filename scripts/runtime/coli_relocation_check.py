#!/usr/bin/env python3
"""Check `gx coli relocations` against loaded COLI buffers in MEM1 dumps.

For each dump, the loaded COLI buffer is found through main.rel's BSS+0x3be0
pointer, resolved from the dump's own OS module queue. Every 4-byte word is
classified against the decompressed retail file:

- `relocated`: live == file + base and file != 0 (the loader added the base);
- `unchanged`: live == file;
- `rewritten`: anything else (runtime state written after load).

The model passes a dump when every relocated word is predicted, and every
predicted word that was not observed relocated was rewritten. A predicted word
still equal to its file value would mean the loader skipped it, so that fails
the check. Read-only.
"""
import argparse
import json
import re
import struct
import subprocess
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))
import m4_evidence as m4  # noqa: E402

BSS = 6
COLI_POINTER = 0x3BE0


def classify(file_bytes, live_bytes, base):
    relocated, rewritten = set(), set()
    for offset in range(0, len(file_bytes) - 3, 4):
        (stored,) = struct.unpack_from(">I", file_bytes, offset)
        (live,) = struct.unpack_from(">I", live_bytes, offset)
        if stored == live:
            continue
        if stored != 0 and (stored + base) & 0xFFFFFFFF == live:
            relocated.add(offset)
        else:
            rewritten.add(offset)
    return relocated, rewritten


def compare(predicted, relocated, rewritten):
    return {
        "predicted": len(predicted),
        "observed_relocated": len(relocated),
        "unpredicted_relocations": sorted(relocated - predicted),
        "predicted_but_unchanged": sorted(predicted - relocated - rewritten),
        "predicted_then_rewritten": len(predicted & rewritten),
    }


def passes(result):
    return not result["unpredicted_relocations"] and not result["predicted_but_unchanged"]


def predicted_sites(gx, coli_lz):
    output = subprocess.run([gx, "coli", "relocations", str(coli_lz)], check=True,
                            capture_output=True, text=True).stdout
    return {int(line.split()[0], 16) for line in output.splitlines()}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--gx", default="target/release/gx")
    source = parser.add_mutually_exclusive_group(required=True)
    source.add_argument("--files", type=Path, help="retail files/ directory")
    source.add_argument("--coli", type=Path,
                        help="one decompressed COLI (e.g. a project's coli.bin) for every dump")
    parser.add_argument("dumps", type=Path, nargs="+", help="course-NN.mem1.bin dumps")
    args = parser.parse_args()

    results, failed = {}, False
    for dump in args.dumps:
        match = re.search(r"(\d+)\.mem1\.bin$", dump.name)
        course = int(match.group(1)) if match else dump.name
        if args.coli is not None:
            coli_lz = args.coli
            file_bytes = args.coli.read_bytes()
        else:
            coli_lz = args.files / "stage" / f"COLI_COURSE{course:02d}.lz"
            file_bytes = subprocess.run([args.gx, "lz", "decompress", str(coli_lz),
                                         "/dev/stdout"], check=True, capture_output=True).stdout
        image = m4.Image(dump.read_bytes(), m4.MEM1)
        base = image.u32(m4.resolve(image)[BSS][0] + COLI_POINTER)
        relocated, rewritten = classify(file_bytes, image.read(base, len(file_bytes)), base)
        result = compare(predicted_sites(args.gx, coli_lz), relocated, rewritten)
        result["base"] = hex(base)
        results[course] = result
        failed |= not passes(result)
        print(json.dumps({"course": course, "pass": passes(result),
                          **{k: (len(v) if isinstance(v, list) else v)
                             for k, v in result.items()}}), flush=True)
    print(json.dumps({"dumps": len(results), "pass": not failed}))
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
