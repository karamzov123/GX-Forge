#!/usr/bin/env python3
"""Catch the code that writes a racer's position when a race starts.

Boots through the same VIWaitForRetrace loop as `gdb_race_end.py` until
main.rel links, then sets one write watchpoint on the position x word of one
racer block (`root + index*0x620 + 0x7c`). The single-racer block root has been
0x80c34dc0 on every recorded boot, so the watch can be armed from the menus,
before the race allocates the block.

Every stop logs $pc, $lr, three back-chain return addresses, the watched
position, and the racer root/count from main.rel BSS, each with its owning
main.rel section and offset when it lies in one. The driver stops after
`--race-hits` stops taken while the root/count identify a live racer, or after
`--max-hits` stops in total.

Read-only: no memory writes, no code patches.
"""
import argparse
import importlib.util
import json
import os
import struct
import time
from pathlib import Path

HERE = Path(__file__).parent
spec = importlib.util.spec_from_file_location("gdb_race_end", HERE / "gdb_race_end.py")
assert spec and spec.loader
race = importlib.util.module_from_spec(spec)
spec.loader.exec_module(race)
m4 = race.probe.m4

BSS = 6
MODULE_QUEUE = 0x800030C8
RACER_ROOT = 0x6D838
RACER_COUNT = 0x6D84A
RACER_STRIDE = 0x620
POSITION = 0x7C


def owner(sections, address):
    try:
        section, offset = m4.address_owner(sections, address)
    except ValueError:
        return None
    return f"{section}+{offset:#x}"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--port", type=int, default=2345)
    parser.add_argument("--server", default="http://127.0.0.1:8777")
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--gdb-log", type=Path, required=True)
    parser.add_argument("--root", type=lambda text: int(text, 0), default=0x80C34DC0)
    parser.add_argument("--racer", type=int, default=0)
    parser.add_argument("--step-timeout", type=float, default=600)
    parser.add_argument("--duration", type=float, default=1800)
    parser.add_argument("--link-frames", type=int, default=40000)
    parser.add_argument("--max-hits", type=int, default=5000)
    parser.add_argument("--race-hits", type=int, default=120)
    args = parser.parse_args()

    target = args.root + args.racer * RACER_STRIDE + POSITION
    args.out.parent.mkdir(parents=True, exist_ok=True)
    log = args.gdb_log.open("w")
    gdb = race.Gdb(log=log)
    try:
        for setup in ("set pagination off", "set confirm off",
                      "set architecture powerpc:common", "set endian big"):
            gdb.send(setup)
        remote = gdb.send(f"target remote 127.0.0.1:{args.port}", timeout=60)
        if "could not connect" in remote or "not being run" in remote:
            raise RuntimeError(f"GDB remote attach failed: {remote.strip()!r}")
        gdb.send(f"break *{race.VI_WAIT_FOR_RETRACE:#x}")

        image = race.probe.RemoteImage(args.server)
        sections = None
        for frame in range(args.link_frames):
            gdb.resume(args.step_timeout)
            if image.u32(MODULE_QUEUE) == 0:
                continue
            try:
                sections = m4.resolve(image)
            except Exception:
                continue
            print(f"main.rel linked after {frame + 1} frames", flush=True)
            break
        if sections is None:
            raise RuntimeError("main.rel never linked")

        root_address = m4.section_at(sections, BSS, RACER_ROOT)
        count_address = m4.section_at(sections, BSS, RACER_COUNT, 1)
        gdb.send("delete")
        armed = race.ANSI.sub("", gdb.send(f"watch *(unsigned int *){target:#x}"))
        if "atchpoint" not in armed:
            raise RuntimeError(f"gdb refused the watchpoint: {armed!r}")
        print(json.dumps({"watch": hex(target), "text": hex(sections[1][0]),
                          "bss": hex(sections[BSS][0]), "armed": armed.strip()}), flush=True)
        print("\nWATCH ARMED. Start the race now.", flush=True)

        hits = race_hits = 0
        started = time.monotonic()
        with args.out.open("w") as output:
            while (hits < args.max_hits and race_hits < args.race_hits
                   and time.monotonic() - started < args.duration):
                remaining = args.duration - (time.monotonic() - started)
                try:
                    gdb.resume(min(args.step_timeout, remaining))
                except TimeoutError:
                    break
                text = gdb.send(
                    'printf "REGS %x %x %x %x %x %x %x\\n", $pc, $lr, $r1, '
                    '*(unsigned int *)(*(unsigned int *)$r1 + 4), '
                    '*(unsigned int *)(**(unsigned int **)$r1 + 4), '
                    '*(unsigned int *)(***(unsigned int ***)$r1 + 4), '
                    f'*(unsigned int *){root_address:#x}')
                if "REGS " not in text:
                    # A back-chain pointer outside readable memory fails the
                    # whole printf; fall back to the registers alone.
                    text = gdb.send('printf "REGS %x %x %x 0 0 0 %x\\n", $pc, $lr, $r1, '
                                    f'*(unsigned int *){root_address:#x}')
                fields = race.ANSI.sub("", text).split("REGS ")[-1].split()[:7]
                pc, lr, sp, ret1, ret2, ret3, root = (int(field, 16) for field in fields)
                count = image.read(count_address, 1)[0]
                position = list(struct.unpack(">3f", image.read(target, 12)))
                hits += 1
                live = root == args.root and 1 <= count <= 30
                race_hits += live
                row = {
                    "hit": hits, "elapsed_s": round(time.monotonic() - started, 3),
                    "pc": hex(pc), "pc_owner": owner(sections, pc),
                    "lr": hex(lr), "lr_owner": owner(sections, lr),
                    "returns": [[hex(a), owner(sections, a)] for a in (ret1, ret2, ret3)],
                    "sp": hex(sp), "root": hex(root), "count": count,
                    "position": position,
                }
                output.write(json.dumps(row) + "\n")
                output.flush()
                if hits <= 40 or live and race_hits <= 20:
                    print(json.dumps(row), flush=True)
        print(f"stopped after {hits} stops ({race_hits} with a live racer)", flush=True)
    finally:
        # Dolphin's stub rejects `detach` and would stay halted at the last
        # stop: drop the watch and resume the target before GDB exits.
        try:
            gdb.send("delete", timeout=10)
            os.write(gdb.master, b"continue\n")
            time.sleep(1)
        except Exception:
            pass
        gdb.close()
        log.close()


if __name__ == "__main__":
    main()
