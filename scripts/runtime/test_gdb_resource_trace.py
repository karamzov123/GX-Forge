import importlib.util
import unittest
from pathlib import Path


SPEC = importlib.util.spec_from_file_location(
    "gdb_resource_trace", Path(__file__).with_name("gdb_resource_trace.py"))
assert SPEC is not None and SPEC.loader is not None
MODULE = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(MODULE)


class Image:
    def __init__(self, words):
        self.words = words

    def read(self, address, size):
        return bytes(range(size))

    def u32(self, address):
        return self.words.get(address, 0)


class ResourcePointerTests(unittest.TestCase):
    def test_gma_uses_bss_root_and_decoded_child(self):
        bss = 0x803746E0
        root = bss + 0x6D774
        wrapper = 0x807B8EE0
        child = 0x807B9680
        image = Image({root: wrapper, wrapper + 4: child})
        sections = {MODULE.BSS: (bss, 0x8FEA4)}
        self.assertEqual(
            MODULE.resource_pointer(image, sections, "gma"), (root, wrapper, child))

    def test_tpl_uses_separate_root(self):
        bss = 0x803746E0
        root = bss + 0x6D770
        wrapper = 0x80604DA0
        child = 0x80605000
        image = Image({root: wrapper, wrapper + 4: child})
        sections = {MODULE.BSS: (bss, 0x8FEA4)}
        self.assertEqual(
            MODULE.resource_pointer(image, sections, "tpl"), (root, wrapper, child))

    def test_zero_root_is_not_claimed_live(self):
        image = Image({})
        bss = 0x803746E0
        sections = {MODULE.BSS: (bss, 0x8FEA4)}
        root, wrapper, child = MODULE.resource_pointer(image, sections, "gma")
        self.assertEqual((wrapper, child), (0, None))
        self.assertGreater(root, 0x80000000)

    def test_wrapper_pointer_field_can_be_watched(self):
        wrapper = 0x807B8EE0
        table = 0x807BA000
        image = Image({wrapper + 0x0C: table})
        args = MODULE.argparse.Namespace(pointer_field=0x0C, watch_offset=0)
        self.assertEqual(MODULE.watch_pointer(image, (0, wrapper, None), args), table)

    def test_byte_watch_uses_byte_expression(self):
        args = MODULE.argparse.Namespace(watch_size=1)
        self.assertEqual(
            MODULE.watch_expression(0x807BA009, args),
            "*(unsigned char *)0x807ba009")
    def test_indexed_effective_address_wraps_u32(self):
        self.assertEqual(
            MODULE.indexed_effective_address(0x80700000, 0x1234), 0x80701234)
        self.assertEqual(MODULE.indexed_effective_address(0xFFFFFFFF, 2), 1)

    def test_resource_context_persists_active_retarget(self):
        args = MODULE.argparse.Namespace(pointer_field=None)
        self.assertEqual(
            MODULE.resource_context(
                (0x803E1E50, 0x80700000, 0x80700100),
                0x80700100,
                args,
            ),
            {
                "root": 0x803E1E50,
                "wrapper": 0x80700000,
                "decoded_child": 0x80700100,
                "pointer_field": None,
                "watch_address": 0x80700100,
            },
        )

    def test_candidate_row_requires_indexed_load_provenance(self):
        complete = {
            "pc": 0x801CE238,
            "lr": 0x801CDD3C,
            "r5": 0,
            "r6": 0x80700100,
            "r6_plus_r5": 0x80700100,
            "watch_address": 0x80700100,
            "watch_byte": 1,
            "instruction": "lbzx r3,r6,r5",
            "root": 0x803E1E50,
            "wrapper": 0x80700000,
            "decoded_child": 0x80700100,
        }
        self.assertEqual(MODULE.candidate_row_errors(complete), [])
        del complete["decoded_child"]
        self.assertEqual(
            MODULE.candidate_row_errors(complete), ["missing decoded_child"])

    def test_breakpoint_number_tracks_gdb_assigned_handle(self):
        self.assertEqual(
            MODULE.breakpoint_number(
                "Hardware read watchpoint 7: *(unsigned char *)0x80700100"),
            7,
        )
        self.assertEqual(MODULE.breakpoint_number("Breakpoint 12 at 0x801ce238"), 12)

    def test_watch_retargets_when_resource_disappears(self):
        self.assertTrue(MODULE.needs_watch_retarget(0x80700100, None))
        self.assertFalse(MODULE.needs_watch_retarget(None, None))

    def test_pointer_bytes_rejects_non_mem1_and_reads_valid_pointer(self):
        image = Image({})
        self.assertEqual(MODULE.pointer_bytes(image, 0x80600000), bytes(range(16)))
        self.assertIsNone(MODULE.pointer_bytes(image, 0x20))
        self.assertIsNone(MODULE.pointer_bytes(image, None))

    def test_candidate_breakpoint_can_filter_r4_first_byte(self):
        self.assertEqual(
            MODULE.candidate_break_command(0x800718BC, 1),
            "break *0x800718bc if *(unsigned char *)$r4 == 1",
        )

    def test_candidate_row_errors_detects_effective_mismatch(self):
        row = {
            "pc": 0x801CE238,
            "lr": 0x801CDD3C,
            "r5": 0,
            "r6": 0x80700100,
            "r6_plus_r5": 0x80700104,
            "watch_address": 0x80700100,
            "watch_byte": 1,
            "instruction": "lbzx r3,r6,r5",
            "root": 0x803E1E50,
            "wrapper": 0x80700000,
            "decoded_child": 0x80700100,
        }
        errors = MODULE.candidate_row_errors(row)
        self.assertTrue(any("effective address mismatch" in err for err in errors))

    def test_candidate_r4_byte_validation(self):
        parser = MODULE.build_parser()
        with self.assertRaises(SystemExit):
            args = parser.parse_args([
                "--resource", "tpl", "--out", "out.jsonl", "--gdb-log", "log.txt",
                "--candidate-r4-byte", "1"])
            MODULE.validate_args(parser, args)
        with self.assertRaises(SystemExit):
            args = parser.parse_args([
                "--resource", "tpl", "--out", "out.jsonl", "--gdb-log", "log.txt",
                "--candidate-pc", "0x800718bc", "--candidate-r4-byte", "256"])
            MODULE.validate_args(parser, args)

    def test_capture_mem1_atomic_sibling_staging(self):
        import tempfile
        import hashlib
        with tempfile.TemporaryDirectory() as tmpdir:
            out_path = Path(tmpdir) / "dump.bin"
            class ChunkImage:
                def read(self, addr, size):
                    return b"\x5a" * size
            res = MODULE.capture_mem1(ChunkImage(), out_path, size=1024, chunk_size=256)
            self.assertTrue(out_path.is_file())
            self.assertEqual(res["size"], 1024)
            self.assertEqual(res["sha256"], hashlib.sha256(b"\x5a" * 1024).hexdigest())
            with self.assertRaises(FileExistsError):
                MODULE.capture_mem1(ChunkImage(), out_path, size=1024, chunk_size=256)

    def test_state_machine_handles_watchpoint_lifecycle_and_zero_root_retarget(self):
        import io
        import json
        import struct

        image, tpl_root, wrapper, child = _make_synthetic_image()
        bootstrap_stop = {"$pc": MODULE.VI_WAIT_FOR_RETRACE}
        stops = [
            bootstrap_stop,
            {"$pc": 0x800718e8, "$lr": 0x80071c54, "$r4": child + 4, "$r5": 0,
             "$r6": child + 4, "instruction": "lwz r3,4(r29)"},
            {"$pc": 0x80235718, "$lr": 0x801caa90, "$r4": 0, "$r5": 0,
             "$r6": 0, "instruction": "blr"},
            {"$pc": 0x800718e8, "$lr": 0x80071c54, "$r4": 0x80750824, "$r5": 0,
             "$r6": 0x80750824, "instruction": "lwz r3,4(r29)"},
        ]
        fake_gdb = FakeGdb(stops=stops)

        args = MODULE.argparse.Namespace(
            resource="tpl",
            watch_offset=4,
            watch_size=4,
            pointer_field=None,
            loader_offset=MODULE.SHARED_DECODER_OFFSET,
            candidate_pc=None,
            candidate_r4_byte=None,
            link_frames=10,
            duration=10.0,
            max_hits=5,
        )

        session = MODULE.TraceSession(fake_gdb, image, args)
        session.bootstrap()

        # Check initial watch handle was 4
        self.assertEqual(session.child_watchpoint, 4)

        output = io.StringIO()
        # In run: step 1 is hit 1, step 2 root cleared, step 3 root repointed
        orig_resume = fake_gdb.resume
        step = 0
        def dynamic_resume(timeout):
            nonlocal step
            step += 1
            if step == 2:
                # Transition root to zero
                image.words_dict[tpl_root] = 0
            elif step == 3:
                # Retarget to new child
                image.words_dict[tpl_root] = 0x80750000
                image.words_dict[0x80750004] = 0x80750820
            return orig_resume(timeout)
        fake_gdb.resume = dynamic_resume

        session.run(output)

        lines = [json.loads(line) for line in output.getvalue().splitlines() if line.strip()]
        retargets = [l["resource_retarget"] for l in lines if "resource_retarget" in l]

        # Verified:
        # 1. GDB assigned child-watch handle 4
        # 2. On root transition to 0: GDB received delete 4
        # 3. Persisted zero-root retarget was recorded
        # 4. On later root transition: GDB installed a different handle (5)
        self.assertIn("delete 4", fake_gdb.commands)
        self.assertIn("delete 1", fake_gdb.commands)  # initial VI stop deleted
        rwatch_cmds = [c for c in fake_gdb.commands if c.startswith("rwatch ")]
        self.assertEqual(len(rwatch_cmds), 2)
        # Check retargets: initial, zero-root, and re-armed
        self.assertTrue(any(r["decoded_child"] is None for r in retargets))
        self.assertEqual(retargets[-1]["decoded_child"], 0x80750820)
        self.assertEqual(session.child_watchpoint, 5)

    def test_candidate_sequencing_and_distinct_handles(self):
        import io

        image, tpl_root, wrapper, child = _make_synthetic_image()
        fake_gdb = FakeGdb(stops=[
            {"$pc": MODULE.VI_WAIT_FOR_RETRACE},
            {"$pc": 0x800718e8, "$lr": 0x80071c54, "$r4": child + 4, "$r5": 0,
             "$r6": child + 4, "instruction": "lwz r3,4(r29)"},
        ])

        args = MODULE.argparse.Namespace(
            resource="tpl",
            watch_offset=4,
            watch_size=4,
            pointer_field=None,
            loader_offset=MODULE.SHARED_DECODER_OFFSET,
            candidate_pc=0x800718BC,
            candidate_r4_byte=1,
            link_frames=10,
            duration=10.0,
            max_hits=1,
        )

        session = MODULE.TraceSession(fake_gdb, image, args)
        session.bootstrap()

        # Verify VI/resource bootstrap occurs first, candidate armed afterward
        vi_cmd = f"break *{MODULE.VI_WAIT_FOR_RETRACE:#x}"
        candidate_cmd = "break *0x800718bc if *(unsigned char *)$r4 == 1"
        self.assertIn(vi_cmd, fake_gdb.commands)
        self.assertIn(candidate_cmd, fake_gdb.commands)
        vi_idx = fake_gdb.commands.index(vi_cmd)
        cand_idx = fake_gdb.commands.index(candidate_cmd)
        self.assertLess(vi_idx, cand_idx)

        # Initial child watch was handle 4, candidate was handle 5
        self.assertEqual(session.child_watchpoint, 4)
        self.assertEqual(session.candidate_breakpoint, 5)

        # Simulate a retarget (root becomes 0)
        image.words_dict[tpl_root] = 0
        output = io.StringIO()
        # Even if child watch is deleted, candidate breakpoint is NOT deleted
        session.retarget_watch(None, output)
        self.assertIn("delete 4", fake_gdb.commands)
        self.assertNotIn("delete 5", fake_gdb.commands)
        self.assertIsNone(session.child_watchpoint)
        self.assertEqual(session.candidate_breakpoint, 5)


def _make_synthetic_image():
    import struct
    words = {}
    module, table = 0x80004000, 0x80004100
    words[0x800030c8] = module
    words[module] = 1
    words[module + 12] = 18
    words[module + 16] = table
    bss = 0x80400000
    for section, address, size in [(1, 0x80100000, 0x15f62c),
                                   (5, 0x80300000, 0x4c9c1),
                                   (6, bss, 0x8fea4)]:
        words[table + section * 8] = address
        words[table + section * 8 + 4] = size
    tpl_root = bss + 0x6D770
    wrapper = 0x80700000
    child = 0x80700100
    words[tpl_root] = wrapper
    words[wrapper + 4] = child

    class SyntheticImage:
        def __init__(self, words_dict):
            self.words_dict = words_dict

        def u32(self, addr):
            return self.words_dict.get(addr, 0)

        def u8(self, addr):
            return 1

        def read(self, addr, size):
            data = bytearray(size)
            for i in range(0, size, 4):
                val = self.words_dict.get(addr + i, 0)
                struct.pack_into(">I", data, i, val)
            return bytes(data)

    return SyntheticImage(words), tpl_root, wrapper, child


class FakeGdb:
    def __init__(self, stops=None):
        self.commands = []
        self.next_handle = 1
        self.stops = list(stops or [])
        self.current_stop = None

    def send(self, command, timeout=30):
        self.commands.append(command)
        if command.startswith("break ") or command.startswith("watch ") or command.startswith("rwatch "):
            handle = self.next_handle
            self.next_handle += 1
            if command.startswith("rwatch "):
                return f"Hardware read watchpoint {handle}: {command.split(None, 1)[1]}"
            elif command.startswith("watch "):
                return f"Hardware watchpoint {handle}: {command.split(None, 1)[1]}"
            return f"Breakpoint {handle} at {command.split(None, 1)[1]}"
        elif command.startswith("delete "):
            return ""
        return ""

    def resume(self, timeout):
        if self.stops:
            self.current_stop = self.stops.pop(0)
            return ""
        raise TimeoutError("fake target finished")

    def value(self, expr):
        if self.current_stop and expr in self.current_stop:
            return self.current_stop[expr]
        return 0

    def text(self, cmd):
        if self.current_stop and "instruction" in self.current_stop and cmd == "x/i $pc":
            return self.current_stop["instruction"]
        return ""

    def interrupt(self, timeout=15):
        pass

    def close(self):
        pass


if __name__ == "__main__":
    unittest.main()
