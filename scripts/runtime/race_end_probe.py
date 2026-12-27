#!/usr/bin/env python3
"""Read-only per-boot addresses for the MD_GAME race-end experiment.

Every address here is derived from main.rel's own section table for the boot
being probed. main.rel is OSLink'ed at a heap-dependent base and two live
layouts 0x2c0 apart are known, so an absolute address that worked in one boot
is not reusable in the next, and the delta between two absolute layouts is not
an offset correction. Never hard-code a base.

The offsets are the ones working notes "2026-09-21-race-end-static-derivation"
derives from retail bytes and `crates/gx-test/tests/race_end_derivation.rs`
pins. This script only resolves and prints them; it observes nothing and
proves nothing on its own.

This resolves addresses only. Breaking on them is `gdb_race_end.py`, which has
to own the whole session: these addresses do not exist until the game has
booted, and Dolphin's stub ignores GDB's interrupt packet, so a session that
has already resumed can never take control back to set a breakpoint. An
earlier plan to emit a standalone GDB command file from here was dropped for
that reason -- there is no point in the boot at which it could be sourced.

Usage:
    race_end_probe.py --mem1 dump.bin                  # resolve from a dump
    race_end_probe.py --server http://127.0.0.1:8786   # resolve from gcmem
"""
import argparse
import importlib.util
import json
from pathlib import Path
import sys
import urllib.request

_spec = importlib.util.spec_from_file_location(
    "m4_evidence", Path(__file__).with_name("m4_evidence.py"))
assert _spec is not None and _spec.loader is not None
m4 = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(m4)

TEXT, DATA5, BSS = 1, 5, 6

# .text offsets. MD_GAME main's race-end block; the store that is the only
# instruction in the module setting the race-over byte to 1; the two sites that
# clear it; and the cup-progression sites.
#
# `cup_course` is the module's only consumer of the cup table (DATA4+0x8230):
# it copies the 0x84-byte table to the stack and indexes it 12 bytes per cup,
# one halfword per race. `current_course` returns `cup_course(cfg[0xa6],
# cfg[0xa7])` unless the cup id is 0xff, in which case it returns `cfg[6]`.
# The four `race_index_inc_*` sites are the module's only `raceIndex + 1`
# stores, one per sub-scene handler; `race_index_reset` is the MD_GAME reset's
# store to the same byte.
TEXT_OFFSETS = {
    "md_game_main": 0x36B10,
    "race_over_clear": 0x36838,
    "race_index_reset": 0x36804,
    "race_end_block": 0x37984,
    "race_end_store": 0x3798C,
    "race_index_inc_a": 0x3A234,
    "race_index_inc_b": 0x3B0FC,
    "race_index_inc_c": 0x3CCF8,
    "race_index_inc_d": 0x3DD8C,
    "cup_advance_clear_a": 0x30458,
    "cup_advance_set_a": 0x33FE8,
    "cup_advance_clear_b": 0x358C8,
    "cup_advance_set_b": 0x3C0F8,
    "race_reset_helper": 0x3EFF0,
    "current_course": 0x3F1F8,
    "cup_course": 0x12EF24,
}
# The scene table the dispatcher in md_game_main indexes: entries of 0x10 at
# DATA5+0x587c, `{enter, main, exit, name}`. The ten named entries below are
# indices 37..46; `race` is 41, confirmed live (`cfg+0x2a` read 41 while the
# demo called `race`'s main every frame).
#
# The dispatcher (.text+0x37a2c..0x37a84) reads the request at `cfg+0x14e8`,
# calls the outgoing scene's exit and the incoming scene's enter, stores the
# new index to `cfg+0x2a`, resets the request to -1, then calls the current
# scene's main once per frame.
#
# `race`'s main requests `race_result` at .text+0x3a9e0 -- the finish decision.
# `race_result`'s main sets the completion flag and its exit advances the cup.
SCENE_TABLE_BASE = 0x587C
SCENE_TABLE_STRIDE = 0x10
SUBSCENES = {
    "course_intro": (37, 0x382C4, 0x384E8, 0x385A4),
    "customize": (38, 0x3867C, 0x38BBC, 0x38CF4),
    "course_view": (39, 0x3908C, 0x391F0, 0x39420),
    "race_start": (40, 0x395CC, 0x39C60, 0x3A044),
    "race": (41, 0x3A2C4, 0x3A330, 0x3AEC4),
    "race_result": (42, 0x3B11C, 0x3B7D4, 0x3C880),
    "fail_result": (43, 0x3CDB0, 0x3CE94, 0x3DB9C),
    "pilotpoint": (44, 0x3E628, 0x3E62C, 0x3E66C),
    "over": (45, 0x3DDAC, 0x3DE80, 0x3E5D0),
    "ticket": (46, 0x3E670, 0x3E6D8, 0x3EA70),
}
for _name, (_index, *_fns) in SUBSCENES.items():
    for _role, _offset in zip(("enter", "main", "exit"), _fns):
        TEXT_OFFSETS.setdefault(f"{_name}_{_role}", _offset)
# The request that starts the results scene, inside `race`'s main.
TEXT_OFFSETS["request_race_result"] = 0x3A9E0
TEXT_OFFSETS["request_fail_result"] = 0x3AB64
TEXT_OFFSETS["scene_dispatch"] = 0x37A2C

BSS_OFFSETS = {
    "mode": 0x960,
    "request_mode": 0x968,
    "config": 0x3C00,
    "gate": 0x3C10,
    "cfg": 0x3C30,
    "course": 0x3C36,
    "return_mode_source": 0x3C37,
    "human_count": 0x3C38,
    "cup_id": 0x3CD6,
    "race_index": 0x3CD7,
    "return_source": 0x53F4,
    "race_over": 0x26C58,
    # The scene machine: current index and the pending request (-1 = none).
    "current_scene": 0x3C2A,
    "requested_scene": 0x50E8,
    # Gate on every `raceIndex + 1`: `if (*(u32*)(config + 0x20000 + 0x226c))`.
    # Two sites set it to 1 after an identical jingle sequence, two clear it.
    "cup_advance_flag": 0x25E6C,
}
# DATA5 offsets. `frame_counter` is confirmed live: it advances by exactly 60
# per second. `scene_id` is section-resolved but still unidentified -- it is
# not the mode machine's scene, which lives in the `mode` word.
DATA5_OFFSETS = {
    "frame_counter": 0x1DFA8,
    "scene_id": 0x2A7E0,
}


class RemoteImage:
    """`m4_evidence.resolve` over a gcmem-server, reading only what it asks for."""

    def __init__(self, base_url, timeout=5):
        self.base_url, self.timeout = base_url.rstrip("/"), timeout

    def read(self, address, size):
        url = f"{self.base_url}/read?addr={address:#x}&len={size}"
        with urllib.request.urlopen(url, timeout=self.timeout) as response:
            return bytes.fromhex(json.load(response)["hex"])

    def u32(self, address):
        return int.from_bytes(self.read(address, 4), "big")

    def u8(self, address):
        return self.read(address, 1)[0]


def derive(sections):
    """Resolve every named offset against this boot's section table."""
    resolved = {"text_base": sections[TEXT][0], "bss_base": sections[BSS][0]}
    for name, offset in TEXT_OFFSETS.items():
        resolved[name] = m4.section_at(sections, TEXT, offset)
    for name, offset in BSS_OFFSETS.items():
        resolved[name] = m4.section_at(sections, BSS, offset)
    for name, offset in DATA5_OFFSETS.items():
        resolved[name] = m4.section_at(sections, DATA5, offset)
    return resolved


def main():
    parser = argparse.ArgumentParser(description=__doc__,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    source = parser.add_mutually_exclusive_group(required=True)
    source.add_argument("--mem1", type=Path, help="raw MEM1 dump")
    source.add_argument("--server", help="gcmem-server base URL")
    parser.add_argument("--base", type=lambda value: int(value, 0), default=m4.MEM1,
                        help="base address of a partial --mem1 image")
    arguments = parser.parse_args()

    if arguments.mem1 is not None:
        image = m4.Image(arguments.mem1.read_bytes(), arguments.base)
    else:
        image = RemoteImage(arguments.server)
    resolved = derive(m4.resolve(image))
    json.dump(resolved, sys.stdout, indent=2, sort_keys=True)
    print()


if __name__ == "__main__":
    main()
