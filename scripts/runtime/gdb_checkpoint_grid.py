#!/usr/bin/env python3
"""Trace live COLI checkpoint-grid decisions through Dolphin's GDB stub.

The driver owns the entire GDB session. It first breaks on the fixed
VIWaitForRetrace DOL routine, advances one frame at a time until main.rel is
linked, resolves the relocated fn_1_20A5C return site from the live section
table, verifies the instruction words there, then records one row per
checkpoint decision.

At text+0x21064 (`mr r3,r27`) the loop has finished: r27 is the selected
track-node index (or -1), r15 points at the queried position, and r26 is the
checkpoint-grid list the decision walked. Each row carries the position, the
grid cell recomputed from the live COLI header, the list address, and the
selected node. The list contents are read from MEM1 once per list address.

Read-only: it never writes guest memory or changes the ISO.
"""
import argparse
import importlib.util
import json
import math
import struct
import time
from pathlib import Path

HERE = Path(__file__).parent
spec = importlib.util.spec_from_file_location("gdb_race_end", HERE / "gdb_race_end.py")
assert spec and spec.loader
race = importlib.util.module_from_spec(spec)
spec.loader.exec_module(race)

TEXT = 1
BSS = race.probe.BSS
MODULE_QUEUE = 0x800030C8
VI_WAIT_FOR_RETRACE = race.VI_WAIT_FOR_RETRACE
# fn_1_20A5C in the permitted rayanht/fzgx audit assembly.
LIST_LOAD = 0x20C84      # lhax r22,r26,r31
LIST_LOAD_WORD = 0x7EDAFAAE
DECISION = 0x21064       # mr r3,r27
DECISION_WORD = 0x7F63DB78
COLI_HEADER_POINTER = 0x3BE0  # lbl_1_bss_3BE0


def signed32(value):
    return value - (1 << 32) if value & 0x80000000 else value


def grid_cell(header, x, z):
    """Reproduce fn_1_20A5C's clamped `z * width + x` cell selection.

    `header` holds COLI header bytes 0xc0..0xd8: min X, min Z, X step, Z step,
    width, height. The consumer sets FPSCR RN=0b11 (mtfsb1 30/31) before
    fctiw, so each coordinate is floored.
    """
    min_x, min_z, step_x, step_z, width, height = struct.unpack(">4f2I", header)
    cell_x = min(max(math.floor((x - min_x) / step_x), 0), width - 1)
    cell_z = min(max(math.floor((z - min_z) / step_z), 0), height - 1)
    return cell_z * width + cell_x


def read_list(image, address, limit=4096):
    nodes = []
    for index in range(limit):
        (value,) = struct.unpack(">h", image.read(address + 2 * index, 2))
        if value < 0:
            return nodes
        nodes.append(value)
    raise RuntimeError(f"checkpoint list {address:#x} has no terminator")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--port", type=int, default=2345)
    parser.add_argument("--server", default="http://127.0.0.1:8777")
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--gdb-log", type=Path, required=True)
    parser.add_argument("--step-timeout", type=float, default=600)
    parser.add_argument("--duration", type=float, default=1800)
    parser.add_argument("--link-frames", type=int, default=40000)
    parser.add_argument("--max-hits", type=int, default=20000)
    parser.add_argument("--box", type=lambda text: [float(v) for v in text.split(",")],
                        default=[-40.0, 60.0, -230.0, -40.0],
                        help="x_min,x_max,z_min,z_max: stop only for queries inside "
                             "this world-space box (GDB-side condition) so menus "
                             "and the attract demo are not stalled")
    args = parser.parse_args()

    args.out.parent.mkdir(parents=True, exist_ok=True)
    args.gdb_log.parent.mkdir(parents=True, exist_ok=True)
    log = args.gdb_log.open("w")
    gdb = race.Gdb(log=log)
    try:
        for setup in ("set pagination off", "set confirm off",
                      "set architecture powerpc:common", "set endian big"):
            gdb.send(setup)
        remote = gdb.send(f"target remote 127.0.0.1:{args.port}", timeout=60)
        if "could not connect" in remote or "not being run" in remote:
            raise RuntimeError(f"GDB remote attach failed: {remote.strip()!r}")
        gdb.send(f"break *{VI_WAIT_FOR_RETRACE:#x}")

        image = race.probe.RemoteImage(args.server)
        sections = None
        for frame in range(args.link_frames):
            resume_output = gdb.resume(args.step_timeout)
            if "not being run" in resume_output:
                raise RuntimeError(f"GDB target stopped before frame {frame}: "
                                   f"{resume_output.strip()!r}")
            if frame == 0:
                print("first VI stop reached", flush=True)
            if image.u32(MODULE_QUEUE) == 0:
                continue
            try:
                sections = race.probe.m4.resolve(image)
            except Exception:
                continue
            print(f"main.rel linked after {frame + 1} frames", flush=True)
            break
        if sections is None:
            raise RuntimeError("main.rel never linked")

        list_load = race.probe.m4.section_at(sections, TEXT, LIST_LOAD)
        decision = race.probe.m4.section_at(sections, TEXT, DECISION)
        for address, word in ((list_load, LIST_LOAD_WORD), (decision, DECISION_WORD)):
            if image.u32(address) != word:
                raise RuntimeError(f"unexpected instruction at {address:#x}: "
                                   f"{image.u32(address):#010x} != {word:#010x}")
        header_pointer = race.probe.m4.section_at(sections, BSS, COLI_HEADER_POINTER)
        gdb.send("delete")
        x_min, x_max, z_min, z_max = args.box
        x = "*(float *)$r15"
        z = "*(float *)($r15 + 8)"
        gdb.send(f"break *{decision:#x} if {x} >= {x_min} && {x} <= {x_max} "
                 f"&& {z} >= {z_min} && {z} <= {z_max}")
        print(json.dumps({"decision_breakpoint": hex(decision),
                          "list_load": hex(list_load),
                          "coli_header_pointer": hex(header_pointer),
                          "box": args.box}), flush=True)

        lists = {}
        hits = 0
        started = time.monotonic()
        with args.out.open("w") as output:
            while hits < args.max_hits and time.monotonic() - started < args.duration:
                remaining = args.duration - (time.monotonic() - started)
                try:
                    gdb.resume(min(args.step_timeout, remaining))
                except TimeoutError:
                    break
                registers = gdb.send('printf "REGS %x %x %x %x %x\\n", $pc, $r15, $r26, '
                                     '$r27, *(unsigned int *)($r1 + 0x114)')
                fields = race.ANSI.sub("", registers).split("REGS ")[-1].split()[:5]
                pc, position_address, cell_list, selected, caller = (
                    int(field, 16) for field in fields)
                if pc != decision:
                    raise RuntimeError(f"unexpected stop at {pc:#x}")
                hits += 1
                selected = signed32(selected)
                x, y, z = struct.unpack(">3f", image.read(position_address, 12))
                header = image.u32(header_pointer)
                row = {
                    "hit": hits,
                    "caller": caller,
                    "position_address": position_address,
                    "position": [x, y, z],
                    "coli_header": header,
                    "cell": grid_cell(image.read(header + 0xc0, 0x18), x, z),
                    "cell_list": cell_list,
                    "selected_node": selected,
                    "elapsed_s": round(time.monotonic() - started, 3),
                }
                if cell_list not in lists:
                    lists[cell_list] = read_list(image, cell_list)
                    row["cell_list_nodes"] = lists[cell_list]
                output.write(json.dumps(row) + "\n")
                output.flush()
                if hits % 20 == 1:
                    print(json.dumps(row), flush=True)
        print(f"stopped after {hits} checkpoint decisions", flush=True)
    finally:
        gdb.close()
        log.close()


if __name__ == "__main__":
    main()
