#!/usr/bin/env python3
"""Trace reads from one decoded stage resource with Dolphin's GDB stub.

The stub reports access-watchpoint stops as bare SIGTRAPs.  This driver therefore
keeps the VIWaitForRetrace breakpoint armed as a positive control, owns the
resume loop, and classifies every stop by reading $pc itself.  It never writes
guest memory or patches code.
"""
import argparse
import hashlib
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
assert _spec is not None and _spec.loader is not None
probe = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(probe)

PROMPT = "(gdb) "
VI_WAIT_FOR_RETRACE = 0x8001AF64
MODULE_QUEUE = 0x800030C8
BSS = 6
SHARED_DECODER_OFFSET = 0x12F78
ANSI = re.compile(r"\x1b\[[0-9;]*m")
MEM1_BASE = 0x80000000
MEM1_SIZE = 24 * 1024 * 1024
CHUNK_SIZE = 0x100000


def indexed_effective_address(base, index):
    """Compute the 32-bit effective address used by an indexed load."""
    return (base + index) & 0xFFFFFFFF


def resource_context(resource, watch_address, args):
    """Describe the exact decoded-resource target active for a trace row."""
    return {
        "root": resource[0] if resource else None,
        "wrapper": resource[1] if resource else None,
        "decoded_child": resource[2] if resource else None,
        "pointer_field": args.pointer_field,
        "watch_address": watch_address,
    }


CANDIDATE_ROW_FIELDS = (
    "pc", "lr", "r5", "r6", "r6_plus_r5", "watch_address", "watch_byte",
    "instruction", "root", "wrapper", "decoded_child",
)


def candidate_row_errors(row):
    """Return missing fields or mismatches that make an indexed-load hit inadmissible."""
    errors = [f"missing {field}" for field in CANDIDATE_ROW_FIELDS
              if field not in row or row[field] is None]
    if "r6_plus_r5" in row and "watch_address" in row:
        if row["r6_plus_r5"] is not None and row["watch_address"] is not None:
            if row["r6_plus_r5"] != row["watch_address"]:
                errors.append(
                    f"effective address mismatch: r6_plus_r5 ({row['r6_plus_r5']:#x}) "
                    f"!= watch_address ({row['watch_address']:#x})"
                )
    return errors


def breakpoint_number(output):
    """Extract the stable GDB breakpoint/watchpoint identifier."""
    match = re.search(r"(?:Breakpoint|watchpoint)\s+(\d+)", output,
                      flags=re.IGNORECASE)
    if match is None:
        raise RuntimeError(f"GDB did not report a breakpoint number: {output!r}")
    return int(match.group(1))


def needs_watch_retarget(old_address, new_address):
    """A vanished resource must disarm its stale heap watchpoint too."""
    return old_address != new_address


def pointer_bytes(image, address, size=16):
    if address is None or not (0x80000000 <= address and address + size <= 0x81800000):
        return None
    return image.read(address, size)


def candidate_break_command(address, r4_byte=None):
    command = f"break *{address:#x}"
    if r4_byte is not None:
        command += f" if *(unsigned char *)$r4 == {r4_byte}"
    return command


def capture_mem1(image, destination, base=MEM1_BASE, size=MEM1_SIZE, chunk_size=CHUNK_SIZE):
    """Atomically capture MEM1 to destination via sibling staging."""
    destination = Path(destination)
    if destination.exists():
        raise FileExistsError(f"destination already exists: {destination}")
    destination.parent.mkdir(parents=True, exist_ok=True)
    staging = destination.with_name(f"{destination.name}.tmp.{os.getpid()}")
    hasher = hashlib.sha256()
    total_written = 0
    try:
        with staging.open("wb") as f:
            for offset in range(0, size, chunk_size):
                chunk_len = min(chunk_size, size - offset)
                chunk = image.read(base + offset, chunk_len)
                if len(chunk) != chunk_len:
                    raise IOError(
                        f"short read: expected {chunk_len} bytes from {base + offset:#x}, got {len(chunk)}")
                f.write(chunk)
                hasher.update(chunk)
                total_written += len(chunk)
        os.replace(staging, destination)
    except Exception:
        if staging.exists():
            try:
                staging.unlink()
            except OSError:
                pass
        raise
    return {
        "sha256": hasher.hexdigest(),
        "size": total_written,
        "path": str(destination),
    }


def file_identity(path, chunk_size=CHUNK_SIZE):
    """Compute sha256 and size of an existing file."""
    path = Path(path)
    hasher = hashlib.sha256()
    size = 0
    with path.open("rb") as f:
        while chunk := f.read(chunk_size):
            hasher.update(chunk)
            size += len(chunk)
    return {
        "sha256": hasher.hexdigest(),
        "size": size,
        "path": str(path),
    }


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
        deadline = time.monotonic() + timeout
        while needle not in self.buffer:
            remaining = deadline - time.monotonic()
            if remaining <= 0:
                raise TimeoutError(f"waiting for {needle!r}; tail={self.buffer[-400:]!r}")
            ready, _, _ = select.select([self.master], [], [], min(.1, remaining))
            if not ready:
                continue
            try:
                chunk = os.read(self.master, 65536)
            except OSError as error:
                raise TimeoutError("gdb pty closed") from error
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
        self.buffer = ""
        os.write(self.master, b"continue\n")
        return self.expect(PROMPT, timeout)

    def interrupt(self, timeout=15):
        """Stop a running target after a breakpoint wait expires."""
        self.buffer = ""
        os.write(self.master, b"\x03")
        return self.expect(PROMPT, timeout)

    def value(self, expression):
        out = ANSI.sub("", self.send(f"print/x {expression}"))
        match = re.search(r"=\s*(0x[0-9a-fA-F]+|[0-9]+)", out)
        if not match:
            raise RuntimeError(f"no value for {expression!r}: {out!r}")
        return int(match.group(1), 0)

    def text(self, command):
        return ANSI.sub("", self.send(command))

    def close(self):
        try:
            self.send("detach", timeout=10)
            os.write(self.master, b"quit\n")
            self.process.wait(timeout=10)
        except Exception:
            self.process.send_signal(signal.SIGKILL)


def resource_pointer(image, sections, resource):
    root = probe.m4.section_at(sections, BSS,
                               0x6D770 if resource == "tpl" else 0x6D774)
    wrapper = image.u32(root)
    if not 0x80000000 <= wrapper < 0x81800000:
        return root, wrapper, None
    child = image.u32(wrapper + 4)
    return root, wrapper, child


def watch_pointer(image, resource, args):
    if args.pointer_field is None:
        return None if resource[2] is None else resource[2] + args.watch_offset
    if not 0x80000000 <= resource[1] < 0x81800000:
        return None
    pointer = image.u32(resource[1] + args.pointer_field)
    if not 0x80000000 <= pointer < 0x81800000:
        return None
    return pointer + args.watch_offset


def watch_expression(address, args):
    types = {1: "unsigned char", 2: "unsigned short", 4: "unsigned int"}
    return f"*({types[args.watch_size]} *){address:#x}"


class TraceSession:
    def __init__(self, gdb, image, args):
        self.gdb = gdb
        self.image = image
        self.args = args
        self.initial_breakpoint = None
        self.child_watchpoint = None
        self.candidate_breakpoint = None
        self.child_watch_address = None
        self.watch = None
        self.sections = None
        self.addresses = None
        self.loader_address = None
        self.root_watch_address = None
        self.current = None
        self.hits = 0

    def bootstrap(self):
        # Always use VI to reach a fully linked resource graph first.  A
        # candidate breakpoint may execute before the wrapper is published;
        # using it as the bootstrap stop can deadlock setup after its first hit.
        self.initial_breakpoint = breakpoint_number(
            self.gdb.send(f"break *{VI_WAIT_FOR_RETRACE:#x}"))

        for frame in range(self.args.link_frames):
            self.gdb.resume(120)
            if self.image.u32(MODULE_QUEUE) == 0:
                continue
            try:
                self.sections = probe.m4.resolve(self.image)
                self.addresses = probe.derive(self.sections)
                if self.loader_address is None:
                    self.loader_address = (self.addresses["text_base"] +
                                          self.args.loader_offset)
                    self.gdb.send(f"break *{self.loader_address:#x}")
                    print(json.dumps({"loader_breakpoint": hex(self.loader_address),
                                      "loader_offset": hex(self.args.loader_offset)}),
                          flush=True)
                resource = resource_pointer(self.image, self.sections, self.args.resource)
                if self.root_watch_address is None:
                    self.root_watch_address = resource[0]
                    # Once main.rel is linked, the fixed VI stop is no longer
                    # needed: the loader breakpoint and this access watch keep
                    # control without paying one GDB round trip per frame.
                    self.gdb.send(f"delete {self.initial_breakpoint}")
                    self.gdb.send(f"watch *(unsigned int *){self.root_watch_address:#x}")
                    print(json.dumps({"root_access_watch": hex(self.root_watch_address)}),
                          flush=True)
                initial_watch = watch_pointer(self.image, resource, self.args)
                if initial_watch is not None:
                    self.child_watch_address = initial_watch
                    self.child_watchpoint = breakpoint_number(self.gdb.send(
                        f"rwatch {watch_expression(self.child_watch_address, self.args)}"))
                    self.current = resource
                    self.watch = self.child_watch_address
                    print(json.dumps({"linked_after_frames": frame + 1,
                                      "resource": self.args.resource,
                                      "root": hex(resource[0]),
                                      "wrapper": hex(resource[1]),
                                      "decoded_child": (hex(resource[2])
                                                         if resource[2] is not None
                                                         else None),
                                      "pointer_field": (hex(self.args.pointer_field)
                                                         if self.args.pointer_field is not None
                                                         else None),
                                      "watch": hex(self.child_watch_address)}), flush=True)
                    break
            except Exception as error:
                print(f"frame {frame}: unresolved ({error})", flush=True)

        if self.current is None or self.watch is None:
            raise RuntimeError("decoded resource did not become live")
        assert self.sections is not None

        # Candidate breakpoint is armed only after VI/resource bootstrap
        if self.args.candidate_pc is not None:
            self.candidate_breakpoint = breakpoint_number(self.gdb.send(candidate_break_command(
                self.args.candidate_pc, self.args.candidate_r4_byte)))

    def retarget_watch(self, new_watch, output_file=None):
        if needs_watch_retarget(self.child_watch_address, new_watch):
            if self.child_watchpoint is not None:
                self.gdb.send(f"delete {self.child_watchpoint}")
                self.child_watchpoint = None
            self.child_watch_address = new_watch
            self.watch = new_watch
            if self.child_watch_address is not None:
                self.child_watchpoint = breakpoint_number(self.gdb.send(
                    f"rwatch {watch_expression(self.child_watch_address, self.args)}"))
            retarget = {"resource_retarget": resource_context(
                self.current, self.watch, self.args)}
            if output_file is not None:
                output_file.write(json.dumps(retarget) + "\n")
                output_file.flush()
            print(json.dumps(retarget), flush=True)

    def run(self, output_file, timeout_out=None, error_out=None):
        armed = {}
        if self.args.candidate_pc is None:
            armed[VI_WAIT_FOR_RETRACE] = "vi_wait_positive_control"
        else:
            armed[self.args.candidate_pc] = "candidate_pc_positive_control"
        if self.loader_address is not None:
            armed[self.loader_address] = "shared_decoder_positive_control"
        if self.root_watch_address is not None:
            armed[self.root_watch_address] = "resource_root_write_watch"

        started = time.monotonic()
        initial_context = resource_context(self.current, self.watch, self.args)
        output_file.write(json.dumps({"resource_retarget": initial_context}) + "\n")
        output_file.flush()

        while self.hits < self.args.max_hits and time.monotonic() - started < self.args.duration:
            try:
                self.gdb.resume(max(1, self.args.duration - (time.monotonic() - started)))
            except TimeoutError as timeout_error:
                failure = {"resource": self.args.resource,
                           "error": str(timeout_error),
                           "elapsed_s": round(time.monotonic() - started, 3)}
                try:
                    self.gdb.interrupt()
                    failure["pc"] = self.gdb.value("$pc")
                    failure["instruction"] = self.gdb.text("x/i $pc").strip()
                except (RuntimeError, TimeoutError) as interrupt_error:
                    failure["interrupt_error"] = str(interrupt_error)
                print(json.dumps(failure), flush=True)
                if timeout_out is not None:
                    with timeout_out.open("w") as report:
                        json.dump(failure, report, indent=2)
                break
            try:
                pc = self.gdb.value("$pc")
            except RuntimeError as error:
                failure = {"resource": self.args.resource,
                           "error": str(error),
                           "elapsed_s": round(time.monotonic() - started, 3)}
                print(json.dumps(failure), flush=True)
                if error_out is not None:
                    with error_out.open("w") as report:
                        json.dump(failure, report, indent=2)
                break

            self.current = resource_pointer(self.image, self.sections, self.args.resource)
            new_watch = watch_pointer(self.image, self.current, self.args)
            self.retarget_watch(new_watch, output_file)

            context = self.gdb.text("x/8i $pc-16").strip()
            r20 = self.gdb.value("$r20")
            r4 = self.gdb.value("$r4")
            r5 = self.gdb.value("$r5")
            r6 = self.gdb.value("$r6")
            r4_bytes = pointer_bytes(self.image, r4)
            record = {
                "hit": self.hits + 1,
                "resource": self.args.resource,
                "watch_address": self.watch,
                "watch_byte": self.image.u8(self.watch) if self.watch is not None else None,
                "r20": r20,
                "r20_byte": (self.image.u8(r20)
                              if 0x80000000 <= r20 < 0x81800000 else None),
                "pc": pc,
                "stop": armed.get(pc, "bare_sigtrap_unknown"),
                "lr": self.gdb.value("$lr"),
                "r0": self.gdb.value("$r0"),
                "r3": self.gdb.value("$r3"),
                "r4": r4,
                "r4_bytes16": r4_bytes.hex() if r4_bytes is not None else None,
                "r5": r5,
                "r6": r6,
                "r6_plus_r5": indexed_effective_address(r6, r5),
                "r28": self.gdb.value("$r28"),
                "r29": self.gdb.value("$r29"),
                "r30": self.gdb.value("$r30"),
                "r31": self.gdb.value("$r31"),
                "instruction": self.gdb.text("x/i $pc").strip(),
                "context": context,
                "elapsed_s": round(time.monotonic() - started, 3),
            }
            record.update(resource_context(self.current, self.watch, self.args))
            record["candidate_schema_errors"] = candidate_row_errors(record)
            output_file.write(json.dumps(record) + "\n")
            output_file.flush()
            print(json.dumps(record), flush=True)
            self.hits += 1


def build_parser():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--port", type=int, default=2345)
    parser.add_argument("--server", default="http://127.0.0.1:8786")
    parser.add_argument("--resource", choices=("gma", "tpl"), required=True)
    parser.add_argument("--watch-offset", type=lambda value: int(value, 0), default=0)
    parser.add_argument("--watch-size", type=int, choices=(1, 2, 4), default=4)
    parser.add_argument("--pointer-field", type=lambda value: int(value, 0),
                        help="wrapper field whose decoded pointer should be watched")
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--gdb-log", type=Path, required=True)
    parser.add_argument("--dump-out", type=Path,
                        help="optional path to capture same-session MEM1 dump atomically")
    parser.add_argument("--dump-mem1", type=Path,
                        help="optional path to bind an existing same-boot MEM1 dump")
    parser.add_argument("--link-frames", type=int, default=5000)
    parser.add_argument("--loader-offset", type=lambda value: int(value, 0),
                        default=SHARED_DECODER_OFFSET,
                        help="main.rel .text offset for the shared decoder")
    parser.add_argument("--candidate-pc", type=lambda value: int(value, 0),
                        help="optional same-boot candidate PC to break directly")
    parser.add_argument("--candidate-r4-byte", type=lambda value: int(value, 0),
                        help="stop at candidate PC only when byte [$r4] matches")
    parser.add_argument("--duration", type=float, default=1200)
    parser.add_argument("--max-hits", type=int, default=1000)
    return parser


def validate_args(parser, args):
    if args.candidate_r4_byte is not None:
        if args.candidate_pc is None:
            parser.error("--candidate-r4-byte requires --candidate-pc")
        if not (0 <= args.candidate_r4_byte <= 255):
            parser.error("--candidate-r4-byte must be an integer in 0..255")


def main():
    parser = build_parser()
    args = parser.parse_args()
    validate_args(parser, args)

    image = probe.RemoteImage(args.server)
    log = args.gdb_log.open("w")
    gdb = Gdb(log=log)
    try:
        for setup in ("set pagination off", "set confirm off",
                      "set architecture powerpc:common", "set endian big"):
            gdb.send(setup)
        connected = False
        for _ in range(5):
            result = gdb.send(f"target remote 127.0.0.1:{args.port}", timeout=60)
            if "Remote debugging using" in result:
                connected = True
                break
            time.sleep(1)
        if not connected:
            raise RuntimeError("GDB remote target did not connect")

        session = TraceSession(gdb, image, args)
        session.bootstrap()

        watch_str = f"{session.watch:#x}" if session.watch is not None else "None"
        print(f"armed read watch on {watch_str}; root writes remain armed", flush=True)

        timeout_path = args.out.with_suffix(".timeout.json")
        error_path = args.out.with_suffix(".error.json")
        with args.out.open("w") as output:
            session.run(output, timeout_out=timeout_path, error_out=error_path)

        dump_info = None
        if args.dump_out:
            dump_info = capture_mem1(image, args.dump_out)
        elif args.dump_mem1:
            dump_info = file_identity(args.dump_mem1)

        meta = {
            "session_id": args.out.stem,
            "resource": args.resource,
            "sections": session.sections,
            "root": session.current[0] if session.current else None,
            "wrapper": session.current[1] if session.current else None,
            "decoded_child": session.current[2] if session.current else None,
            "watch": session.watch,
            "hits": session.hits,
            "trace_parameters": {
                "resource": args.resource,
                "watch_offset": args.watch_offset,
                "watch_size": args.watch_size,
                "pointer_field": args.pointer_field,
                "loader_offset": args.loader_offset,
                "candidate_pc": args.candidate_pc,
                "candidate_r4_byte": args.candidate_r4_byte,
                "max_hits": args.max_hits,
                "duration": args.duration,
            },
        }
        if dump_info is not None:
            meta["dump_sha256"] = dump_info["sha256"]
            meta["dump_size"] = dump_info["size"]
            meta["dump"] = dump_info

        with args.out.with_suffix(".meta.json").open("w") as meta_f:
            json.dump(meta, meta_f, indent=2)
    finally:
        gdb.close()
        log.close()


if __name__ == "__main__":
    sys.exit(main())
