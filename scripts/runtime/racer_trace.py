#!/usr/bin/env python3
"""Record racer positions from a running game through gcmem-server.

The racer array root is resolved per sample from main.rel BSS (+0x6d838, count
at +0x6d84a; 0x620-byte racers, position at +0x7c, velocity at +0x94). The
layout comes from `retail/runtime/physical-natural/observe.py`. Course length
and progress are read through the state pointer at machine +0x49c (+0xfc and
+0x100, as `gx-test` telemetry does). Read-only; one JSON line per sample.
"""
import argparse
import json
import struct
import sys
import time
import urllib.request
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))
import m4_evidence as m4  # noqa: E402

BSS = 6
RACER_ROOT = 0x6D838
RACER_COUNT = 0x6D84A
RACER_STRIDE = 0x620


class Server:
    def __init__(self, url):
        self.url = url.rstrip("/")

    def read(self, address, size):
        with urllib.request.urlopen(f"{self.url}/read?addr={address:#x}&len={size}", timeout=3) as r:
            return bytes.fromhex(json.load(r)["hex"])

    def u32(self, address):
        return int.from_bytes(self.read(address, 4), "big")


def sample(server, bss, limit, raw=False):
    root = server.u32(bss + RACER_ROOT)
    count = server.read(bss + RACER_COUNT, 1)[0]
    if not 1 <= count <= 30 or not 0x80000000 <= root < 0x81800000:
        return None
    racers = []
    for index in range(min(count, limit)):
        machine = root + index * RACER_STRIDE
        block = server.read(machine, 0xa0)
        racer = {"position": list(struct.unpack_from(">3f", block, 0x7C)),
                 "velocity": list(struct.unpack_from(">3f", block, 0x94))}
        state = server.u32(machine + 0x49C)
        if 0x80000000 <= state < 0x81800000 and state % 4 == 0:
            length, progress = struct.unpack(">2f", server.read(state + 0xFC, 8))
            racer.update(course_length=length, progress=progress)
        if raw:
            racer["raw"] = server.read(machine, RACER_STRIDE).hex()
        racers.append(racer)
    return {"root": root, "count": count, "racers": racers}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--server", default="http://127.0.0.1:8777")
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--hz", type=float, default=20)
    parser.add_argument("--seconds", type=float, default=600)
    parser.add_argument("--racers", type=int, default=1)
    parser.add_argument("--raw", action="store_true",
                        help="also record each racer's whole 0x620-byte block as hex")
    args = parser.parse_args()

    server = Server(args.server)
    bss = None
    started = time.monotonic()
    with args.out.open("x") as out:
        index = 0
        while time.monotonic() - started < args.seconds:
            row = {"t": round(time.monotonic() - started, 3)}
            try:
                if bss is None and server.u32(0x800030C8):
                    bss = m4.resolve(RemoteImage(server))[BSS][0]
                if bss is not None:
                    frame = sample(server, bss, args.racers, args.raw)
                    if frame:
                        row.update(frame)
            except Exception as error:  # the game may be mid-load; keep sampling
                row["error"] = repr(error)
            out.write(json.dumps(row) + "\n")
            out.flush()
            index += 1
            time.sleep(max(0.0, started + index / args.hz - time.monotonic()))


class RemoteImage:
    def __init__(self, server):
        self.server = server

    def read(self, address, size):
        return self.server.read(address, size)

    def u32(self, address):
        return self.server.u32(address)

    def u8(self, address):
        return self.server.read(address, 1)[0]


if __name__ == "__main__":
    main()
