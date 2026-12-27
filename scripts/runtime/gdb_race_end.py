#!/usr/bin/env python3
"""Drive GDB over a PTY against Dolphin's stub for the race-end breakpoint.

Three things about this stub shape the design, all observed in this session:

1. It reports every stop as a bare SIGTRAP with no `watch:` stop reason, so GDB
   never attributes a stop to a watchpoint and never runs a `commands` block --
   and a `commands` block that issues `continue` desynchronizes an outer
   `while 1 continue` loop, which is how the 2026-09-21 session died. This
   driver therefore owns the loop: GDB runs no script, and the driver reads
   `$pc` itself after every stop.
2. It ignores GDB's interrupt packet. Once the target is running, the session
   can never take control back. So the only way to act after main.rel exists is
   to already hold a breakpoint the boot keeps reaching.
3. GX does not link main.rel through the two-argument `OSLink` wrapper, so a
   breakpoint there does not fire for it.

Hence the boot phase breaks on `VIWaitForRetrace` -- a fixed main.dol address,
called once a frame -- and checks the OS module queue after each frame until
main.rel is linked, then resolves the race-end offsets against that boot's
section table. main.rel is OSLink'ed at a heap-dependent base; nothing here
hard-codes one.

Read-only: no memory writes, no code patches.
"""
import argparse
import importlib.util
import json
import os
import pty
import re
import select
import signal
import subprocess
import sys
import time
from pathlib import Path

_probe_path = Path(__file__).with_name("race_end_probe.py")
_spec = importlib.util.spec_from_file_location("race_end_probe", _probe_path)
probe = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(probe)

PROMPT = "(gdb) "
# From the GFZE01 decomp symbol table; main.dol is not relocated.
VI_WAIT_FOR_RETRACE = 0x8001AF64
MODULE_QUEUE = 0x800030C8
ANSI = re.compile(r"\x1b\[[0-9;]*m")


class Gdb:
    def __init__(self, gdb="gdb", log=None):
        self.master, slave = pty.openpty()
        self.process = subprocess.Popen(
            [gdb, "-q", "-nx"], stdin=slave, stdout=slave, stderr=slave,
            start_new_session=True, close_fds=True)
        os.close(slave)
        self.buffer = ""
        self.log = log
        self.expect(PROMPT, 30)

    def expect(self, needle, timeout):
        """Return as soon as `needle` arrives; the boot loop does thousands."""
        deadline = time.monotonic() + timeout
        while needle not in self.buffer:
            remaining = deadline - time.monotonic()
            if remaining <= 0:
                raise TimeoutError(f"waiting for {needle!r}; tail={self.buffer[-400:]!r}")
            ready, _, _ = select.select([self.master], [], [], min(0.1, remaining))
            if not ready:
                continue
            try:
                chunk = os.read(self.master, 65536)
            except OSError:
                raise TimeoutError("gdb pty closed")
            if not chunk:
                raise TimeoutError("gdb exited")
            text = chunk.decode("utf-8", "replace")
            self.buffer += text
            if self.log:
                self.log.write(text)
                self.log.flush()
        head, _, self.buffer = self.buffer.partition(needle)
        return head

    def send(self, line, timeout=30):
        self.buffer = ""
        os.write(self.master, (line + "\n").encode())
        return self.expect(PROMPT, timeout)

    def resume(self, timeout):
        """`continue`, and return when the target stops again."""
        self.buffer = ""
        os.write(self.master, b"continue\n")
        return self.expect(PROMPT, timeout)

    def value(self, expression):
        out = self.send(f"print/x {expression}")
        match = re.search(r"=\s*(\S+)", ANSI.sub("", out))
        if not match:
            raise RuntimeError(f"no value for {expression!r}: {out!r}")
        return int(match.group(1), 16)

    def close(self):
        try:
            self.send("detach", timeout=10)
            os.write(self.master, b"quit\n")
            self.process.wait(timeout=10)
        except Exception:
            self.process.send_signal(signal.SIGKILL)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--port", type=int, default=2345)
    parser.add_argument("--server", default="http://127.0.0.1:8786")
    parser.add_argument("--out", type=Path, required=True,
                        help="JSONL hit log (keep it under the ignored retail/ tree)")
    parser.add_argument("--gdb-log", type=Path, required=True)
    parser.add_argument("--step-timeout", type=float, default=120)
    parser.add_argument("--duration", type=float, default=2400)
    parser.add_argument("--link-frames", type=int, default=40000)
    parser.add_argument("--max-hits", type=int, default=400)
    parser.add_argument("--sites", nargs="+", default=["race_over_clear", "race_end_store"],
                        choices=sorted(probe.TEXT_OFFSETS),
                        help="named .text sites to break on; the first is normally a "
                             "positive control that is known to fire")
    arguments = parser.parse_args()

    log = arguments.gdb_log.open("w")
    gdb = Gdb(log=log)
    try:
        for setup in ("set pagination off", "set confirm off",
                      "set architecture powerpc:common", "set endian big"):
            gdb.send(setup)
        print(f"connecting to the stub on :{arguments.port}", flush=True)
        gdb.send(f"target remote 127.0.0.1:{arguments.port}", timeout=60)

        gdb.send(f"break *{VI_WAIT_FOR_RETRACE:#010x}")
        print("booting; stepping frames until main.rel links...", flush=True)
        image = probe.RemoteImage(arguments.server)
        addresses = None
        started_boot = time.monotonic()
        for frame in range(arguments.link_frames):
            gdb.resume(arguments.step_timeout)
            if image.u32(MODULE_QUEUE) == 0:
                continue  # one cheap read per frame until the queue exists
            try:
                addresses = probe.derive(probe.m4.resolve(image))
            except Exception as error:
                print(f"  frame {frame}: queue present but unresolved ({error})", flush=True)
                continue
            print(f"  main.rel linked after {frame + 1} frames "
                  f"({time.monotonic() - started_boot:.1f}s)", flush=True)
            break
        if addresses is None:
            raise RuntimeError("main.rel never linked")
        print(json.dumps(addresses, indent=2, sort_keys=True), flush=True)

        gdb.send("delete")
        # `race_over_clear` (.text+0x36838) is the positive control: it is the
        # MD_GAME reset store to the same byte, and the 2026-09-21 watchpoint
        # log already caught it firing. If it hits and `race_end_store` does
        # not, the absence is a result rather than an unarmed breakpoint.
        armed = {}
        for name in arguments.sites:
            out = ANSI.sub("", gdb.send(f"break *{addresses[name]:#010x}"))
            if "Breakpoint" not in out:
                raise RuntimeError(f"gdb refused a breakpoint at {name}: {out!r}")
            armed[addresses[name]] = name
            print(f"  armed {name} at {addresses[name]:#010x}: {out.strip().splitlines()[-1]}",
                  flush=True)
        print("\nRACE NOW. Dolphin hitches at each stop; the driver resumes it.",
              flush=True)

        hits = 0
        started = time.monotonic()
        with arguments.out.open("w") as out:
            while hits < arguments.max_hits and time.monotonic() - started < arguments.duration:
                try:
                    gdb.resume(arguments.duration - (time.monotonic() - started))
                except TimeoutError:
                    break
                hits += 1
                pc = gdb.value("$pc")
                record = {
                    "hit": hits,
                    "site": armed.get(pc, "unknown"),
                    "elapsed_s": round(time.monotonic() - started, 3),
                    "pc": pc,
                    "lr": gdb.value("$lr"),
                    "r3": gdb.value("$r3"),
                    "r28": gdb.value("$r28"),
                    "r30": gdb.value("$r30"),
                    "r31": gdb.value("$r31"),
                    "gate": gdb.value(f"*(unsigned char *){addresses['gate']:#x}"),
                    "race_over": gdb.value(f"*(unsigned char *){addresses['race_over']:#x}"),
                    "cup_id": gdb.value(f"*(unsigned char *){addresses['cup_id']:#x}"),
                    "race_index": gdb.value(f"*(unsigned char *){addresses['race_index']:#x}"),
                    "cup_advance_flag": gdb.value(
                        f"*(unsigned int *){addresses['cup_advance_flag']:#x}"),
                    "course": gdb.value(f"*(unsigned char *){addresses['course']:#x}"),
                    "return_source": gdb.value(f"*(unsigned short *){addresses['return_source']:#x}"),
                    "request_mode": gdb.value(f"*(unsigned short *){addresses['request_mode']:#x}"),
                    "mode": gdb.value(f"*(unsigned int *){addresses['mode']:#x}"),
                    "frame": gdb.value(f"*(unsigned int *){addresses['frame_counter']:#x}"),
                }
                out.write(json.dumps(record) + "\n")
                out.flush()
                print(json.dumps(record), flush=True)
        print(f"stopped after {hits} hits", flush=True)
        json.dump({"addresses": addresses, "hits": hits},
                  arguments.out.with_suffix(".meta.json").open("w"), indent=2, sort_keys=True)
    finally:
        gdb.close()
        log.close()


if __name__ == "__main__":
    sys.exit(main())
