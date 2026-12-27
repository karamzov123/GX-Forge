"""Synthetic regression tests; no game assets and no emulator are used."""
import importlib.util
import os
from pathlib import Path
import unittest

spec = importlib.util.spec_from_file_location(
    "gdb_race_end", Path(__file__).with_name("gdb_race_end.py"))
assert spec is not None and spec.loader is not None
driver = importlib.util.module_from_spec(spec)
spec.loader.exec_module(driver)


class FakeGdb(driver.Gdb):
    """A Gdb speaking to a plain pipe instead of a real gdb on a PTY."""

    def __init__(self, transcript):
        read_fd, write_fd = os.pipe()
        os.write(write_fd, transcript.encode())
        os.close(write_fd)
        self.master = read_fd
        self.buffer = ""
        self.log = None


class ExpectTests(unittest.TestCase):
    def test_it_returns_the_text_before_the_needle(self):
        gdb = FakeGdb("hello\n(gdb) ")
        self.assertEqual(gdb.expect(driver.PROMPT, 1), "hello\n")

    def test_it_keeps_what_follows_the_needle_for_the_next_read(self):
        gdb = FakeGdb("one\n(gdb) two\n(gdb) ")
        gdb.expect(driver.PROMPT, 1)
        self.assertEqual(gdb.expect(driver.PROMPT, 1), "two\n")

    def test_it_times_out_rather_than_blocking_forever(self):
        gdb = FakeGdb("no prompt here")
        with self.assertRaises(TimeoutError):
            gdb.expect(driver.PROMPT, 0.2)

    def test_a_closed_stream_is_a_timeout_not_a_hang(self):
        gdb = FakeGdb("")
        with self.assertRaises(TimeoutError):
            gdb.expect(driver.PROMPT, 1)


class ValueTests(unittest.TestCase):
    """gdb colourizes its output on a PTY; the values must survive that."""

    def parse(self, printed):
        gdb = FakeGdb(printed + "\n(gdb) ")
        gdb.send = lambda line, timeout=30: gdb.expect(driver.PROMPT, 1)
        return gdb.value("$pc")

    def test_it_reads_a_plain_value(self):
        self.assertEqual(self.parse("$1 = 0x801f23c8"), 0x801F23C8)

    def test_it_strips_ansi_colour_from_the_value(self):
        coloured = "\x1b[36;49;22m$1\x1b[m = \x1b[34;49;22m0x801f1274\x1b[m"
        self.assertEqual(self.parse(coloured), 0x801F1274)

    def test_an_unparseable_reply_is_an_error_not_a_wrong_number(self):
        with self.assertRaises(RuntimeError):
            self.parse("No symbol table is loaded.")


class SiteTests(unittest.TestCase):
    def test_every_default_site_is_a_known_text_offset(self):
        for name in ("race_over_clear", "race_end_store"):
            self.assertIn(name, driver.probe.TEXT_OFFSETS)

    def test_the_control_is_the_reset_store_and_the_target_is_the_set_store(self):
        self.assertEqual(driver.probe.TEXT_OFFSETS["race_over_clear"], 0x36838)
        self.assertEqual(driver.probe.TEXT_OFFSETS["race_end_store"], 0x3798C)

    def test_all_four_race_index_increments_are_distinct_sites(self):
        """The module's only `raceIndex + 1` stores, one per sub-scene handler."""
        sites = [driver.probe.TEXT_OFFSETS[f"race_index_inc_{k}"] for k in "abcd"]
        self.assertEqual(sorted(sites), [0x3A234, 0x3B0FC, 0x3CCF8, 0x3DD8C])
        self.assertEqual(len(set(sites)), 4)

    def test_the_cup_advance_flag_gates_the_increments(self):
        """`race_index_inc_c` fired live only with this flag set."""
        self.assertEqual(driver.probe.BSS_OFFSETS["cup_advance_flag"], 0x25E6C)
        self.assertEqual(
            driver.probe.BSS_OFFSETS["cup_advance_flag"],
            driver.probe.BSS_OFFSETS["config"] + 0x2_0000 + 0x226C)

    def test_both_flag_setters_are_named_sites(self):
        for name in ("cup_advance_set_a", "cup_advance_set_b",
                     "cup_advance_clear_a", "cup_advance_clear_b"):
            self.assertIn(name, driver.probe.TEXT_OFFSETS)

    def test_the_cup_state_bytes_sit_inside_the_cfg_struct(self):
        """`current_course` reads cfg[0xa6]/cfg[0xa7] with cfg = config + 0x30."""
        bss = driver.probe.BSS_OFFSETS
        self.assertEqual(bss["cfg"], bss["config"] + 0x30)
        self.assertEqual(bss["cup_id"], bss["cfg"] + 0xA6)
        self.assertEqual(bss["race_index"], bss["cfg"] + 0xA7)
        self.assertEqual(bss["course"], bss["cfg"] + 6)

    def test_the_observed_handlers_are_race_results_main_and_exit(self):
        index, enter, main, exit_ = driver.probe.SUBSCENES["race_result"]
        self.assertEqual((index, enter, main, exit_), (42, 0x3B11C, 0x3B7D4, 0x3C880))
        # the completion-flag store is in main, the cup increment in exit
        self.assertTrue(main <= driver.probe.TEXT_OFFSETS["cup_advance_set_b"] < exit_)
        self.assertTrue(exit_ <= driver.probe.TEXT_OFFSETS["race_index_inc_c"] < 0x3CDB0)

    def test_race_main_holds_the_finish_decision(self):
        _, _, race_main, race_exit = driver.probe.SUBSCENES["race"]
        request = driver.probe.TEXT_OFFSETS["request_race_result"]
        self.assertTrue(race_main <= request < race_exit)

    def test_scene_indices_are_contiguous_from_37(self):
        ordered = sorted(driver.probe.SUBSCENES.items(), key=lambda kv: kv[1][0])
        self.assertEqual([i for _, (i, *_) in ordered], list(range(37, 47)))
        self.assertEqual(ordered[0][0], "course_intro")
        self.assertEqual(ordered[-1][0], "ticket")

    def test_every_subscene_is_breakable_by_name(self):
        for name in driver.probe.SUBSCENES:
            for role in ("enter", "main", "exit"):
                self.assertIn(f"{name}_{role}", driver.probe.TEXT_OFFSETS)

    def test_the_boot_breakpoint_is_a_fixed_dol_address(self):
        """main.dol is not relocated, so this one address needs no resolution.

        It must also be inside the DOL text the loader reads in, which ends at
        0x8008ff00 -- the check that caught `0x801F23C0` being mistaken for a
        DOL address in the first place.
        """
        self.assertEqual(driver.VI_WAIT_FOR_RETRACE, 0x8001AF64)
        self.assertLess(driver.VI_WAIT_FOR_RETRACE, 0x8008FF00)
        self.assertGreaterEqual(driver.VI_WAIT_FOR_RETRACE, 0x80003100)


if __name__ == "__main__":
    unittest.main()
