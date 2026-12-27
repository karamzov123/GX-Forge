#!/usr/bin/env python3
"""Read-only GameCube PowerPC disassembly for a raw MEM1 dump.

This machine has no capstone and no PowerPC objdump. `llvm-mc` is the only
complete decoder available, but it has two gaps this module fills.

**It has no Gekko paired-single support, and fails at it in two ways.** Some
words it drops: it prints a warning and emits no line at all, so every
following line shifts by one instruction and the whole address-to-instruction
mapping is wrong from that point on. Worse, most it decodes as the AltiVec or
VSX instruction sharing that encoding, with no warning whatsoever -- `ps_sub
0,1,1` comes back as `vmsumshm 0,1,1,0`, and `ps_sum0 6,6,6,6` as `mtvsrbmi 6,
12684`. A reader has no way to tell those apart from a correct decode, and GX's
matrix code is made of them.

So every word with a Gekko primary opcode (4, and 56/57/60/61 for the quantized
loads and stores) is decoded here and replaced by `nop` before the llvm-mc
call, then spliced back in by index. The substitution is unconditional because
the target is always a Gekko: on this CPU those encodings are never AltiVec.
`disassemble` additionally asserts that the line count matches the word count,
which catches any drift the substitution did not prevent.

**It has no notion of where the code lives**, so branch displacements come out
PC-relative. They are resolved to absolute addresses here.

Addresses in `main.rel` print section-relative as well as absolute, because the
REL lands at a heap-dependent base and two layouts are known, 0x2c0 apart.
Nothing here interprets or names anything; it only decodes bytes.

Usage:
    ppc_disasm.py <dump> text+0x7a6b4 text+0x7a9b8   # section-1 relative
    ppc_disasm.py <dump> 0x8006e250 0x8006e324       # absolute (DOL)
    ppc_disasm.py <dump> --function text+0x7a700     # the enclosing blr span
    ppc_disasm.py <dump> ... --base 0x80003000       # a partial image
"""
import argparse
import importlib.util
from pathlib import Path
import re
import subprocess
import sys

_spec = importlib.util.spec_from_file_location(
    "m4_evidence", Path(__file__).with_name("m4_evidence.py"))
assert _spec is not None and _spec.loader is not None
m4 = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(m4)

BLR = 0x4E800020
NOP = 0x60000000
LLVM_MC = ("llvm-mc", "--disassemble", "--triple=powerpc-unknown-none")

# llvm-mc prints branch displacements as a bare ".+N"/".-N" token. Resolving
# those by hand is an easy way to compute a wrong address; do it mechanically.
_RELATIVE = re.compile(r"\.([+-]\d+)")

# Primary opcode 4, A-form: xo in bits 26..30.
_PS_A = {10: "ps_sum0", 11: "ps_sum1", 12: "ps_muls0", 13: "ps_muls1",
         14: "ps_madds0", 15: "ps_madds1", 18: "ps_div", 20: "ps_sub",
         21: "ps_add", 23: "ps_sel", 24: "ps_res", 25: "ps_mul",
         26: "ps_rsqrte", 28: "ps_msub", 29: "ps_madd", 30: "ps_nmsub",
         31: "ps_nmadd"}
# Primary opcode 4, X-form: xo in bits 21..30. None of these collides with an
# assigned A-form xo, which is why the A-form table is consulted first.
_PS_X = {0: "ps_cmpu0", 32: "ps_cmpo0", 40: "ps_neg", 64: "ps_cmpu1",
         72: "ps_mr", 96: "ps_cmpo1", 136: "ps_nabs", 264: "ps_abs",
         528: "ps_merge00", 560: "ps_merge01", 592: "ps_merge10",
         624: "ps_merge11", 1014: "dcbz_l"}
_PS_AB = {"ps_div", "ps_sub", "ps_add"}          # frD, frA, frB
_PS_B = {"ps_res", "ps_rsqrte"}                  # frD, frB
_PS_AC = {"ps_mul", "ps_muls0", "ps_muls1"}      # frD, frA, frC
_PS_UNARY = {"ps_neg", "ps_mr", "ps_abs", "ps_nabs"}
_PS_COMPARE = {"ps_cmpu0", "ps_cmpo0", "ps_cmpu1", "ps_cmpo1"}
# Quantized load/store, which carry a GQR index and a "load one value" bit.
_PSQ = {56: "psq_l", 57: "psq_lu", 60: "psq_st", 61: "psq_stu"}


def ps_decode(word):
    """Return a Gekko paired-single mnemonic for `word`, or None.

    None means llvm-mc can decode it. A `.ps4` result means the word has
    primary opcode 4 but an unassigned extended opcode: it is still returned
    rather than passed on, because llvm-mc would drop it and misalign.
    """
    primary = word >> 26
    if primary in _PSQ:
        rt, ra = (word >> 21) & 31, (word >> 16) & 31
        load_one, gqr = (word >> 15) & 1, (word >> 12) & 7
        displacement = word & 0xFFF
        if displacement & 0x800:
            displacement -= 0x1000
        return f"{_PSQ[primary]} {rt}, {displacement}({ra}), {load_one}, {gqr}"
    if primary != 4:
        return None
    d, a, b, c = ((word >> 21) & 31, (word >> 16) & 31,
                  (word >> 11) & 31, (word >> 6) & 31)
    record = "." if word & 1 else ""
    name = _PS_A.get((word >> 1) & 31)
    if name is not None:
        if name in _PS_AB:
            return f"{name}{record} {d}, {a}, {b}"
        if name in _PS_B:
            return f"{name}{record} {d}, {b}"
        if name in _PS_AC:
            return f"{name}{record} {d}, {a}, {c}"
        return f"{name}{record} {d}, {a}, {c}, {b}"
    name = _PS_X.get((word >> 1) & 0x3FF)
    if name is None:
        return f".ps4 {word:08x}"
    if name == "dcbz_l":
        return f"dcbz_l {a}, {b}"
    if name in _PS_COMPARE:
        return f"{name} {(word >> 23) & 7}, {a}, {b}"
    if name in _PS_UNARY:
        return f"{name}{record} {d}, {b}"
    return f"{name}{record} {d}, {a}, {b}"


def _run_llvm_mc(words):
    """Disassemble `words` with llvm-mc; returns its non-directive lines."""
    encoded = " ".join(f"0x{byte:02x}"
                       for word in words for byte in word.to_bytes(4, "big"))
    try:
        finished = subprocess.run(LLVM_MC, input=encoded,
                                  capture_output=True, text=True, check=False)
    except FileNotFoundError as error:
        raise RuntimeError(
            "llvm-mc is required for disassembly and was not found") from error
    return [line.strip() for line in finished.stdout.splitlines()
            if line.strip() and not line.strip().startswith(".")]


def disassemble(words, run=_run_llvm_mc):
    """One mnemonic per word, in order, with paired-single words handled here.

    Raises ValueError if the backend returns a different number of lines than
    it was given words, which is the drift this module exists to prevent.
    """
    words = list(words)
    decoded = [ps_decode(word) for word in words]
    passed = [NOP if text is not None else word
              for word, text in zip(words, decoded)]
    lines = run(passed)
    if len(lines) != len(words):
        raise ValueError(
            f"backend returned {len(lines)} lines for {len(words)} words; "
            "the address mapping would be wrong")
    return [text if text is not None else line
            for line, text in zip(lines, decoded)]


def blr_span(image, sections, offset):
    """The `blr`-bounded span of section 1 containing `offset`.

    A heuristic, and deliberately a conservative one: a function with an early
    `blr` -- a guard clause returning before the body -- reports as several
    short spans rather than one. Treat the result as a starting window to
    disassemble, never as proof of a function's extent.
    """
    start, length = sections[1]
    if not 0 <= offset < length:
        raise ValueError(f"text+{offset:#x} is outside section 1")
    begin = offset
    while begin > 0 and image.u32(start + begin - 4) != BLR:
        begin -= 4
    end = offset
    while end < length and image.u32(start + end) != BLR:
        end += 4
    return begin, min(end + 4, length)


def listing(image, sections, start, end, run=_run_llvm_mc):
    """Yield one formatted line per instruction in [start, end)."""
    text_start, text_length = sections[1]
    words = [image.u32(address) for address in range(start, end, 4)]
    for index, line in enumerate(disassemble(words, run)):
        address = start + index * 4
        line = _RELATIVE.sub(
            lambda match: f"0x{(address + int(match.group(1))) & 0xFFFFFFFF:08X}",
            line)
        relative = address - text_start
        tag = (f"text+{relative:#08x}" if 0 <= relative < text_length
               else " " * 12)
        yield f"{address:08X} {tag} {words[index]:08X}  {line}"


def parse_address(token, sections):
    """`text+0x...` resolves against section 1; anything else is absolute."""
    if token.startswith("text+"):
        return m4.section_at(sections, 1, int(token[len("text+"):], 0))
    return int(token, 0)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("dump")
    parser.add_argument("start")
    parser.add_argument("end", nargs="?")
    parser.add_argument("--function", action="store_true",
                        help="disassemble the blr span containing `start`")
    parser.add_argument("--base", type=lambda value: int(value, 0),
                        default=m4.MEM1)
    arguments = parser.parse_args()

    image = m4.Image(Path(arguments.dump).read_bytes(), arguments.base)
    sections = m4.resolve(image)
    start = parse_address(arguments.start, sections)
    if arguments.function:
        if arguments.end is not None:
            parser.error("--function takes a single address")
        begin, end = blr_span(image, sections, start - sections[1][0])
        print(f"; blr span text+{begin:#08x}..text+{end:#08x} "
              f"({(end - begin) // 4} instructions)", file=sys.stderr)
        start, end = sections[1][0] + begin, sections[1][0] + end
    elif arguments.end is None:
        parser.error("give an end address or use --function")
    else:
        end = parse_address(arguments.end, sections)
    for line in listing(image, sections, start, end):
        print(line)


if __name__ == "__main__":
    main()
