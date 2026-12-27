"""Synthetic regression tests; no game assets are used."""
import importlib.util
from pathlib import Path
import struct
import unittest

spec = importlib.util.spec_from_file_location(
    "race_end_probe", Path(__file__).with_name("race_end_probe.py"))
assert spec is not None and spec.loader is not None
probe = importlib.util.module_from_spec(spec)
spec.loader.exec_module(probe)

TEXT_BASE, BSS_BASE = 0x80100000, 0x80400000


def image(text_base=TEXT_BASE, bss_base=BSS_BASE):
    data = bytearray(0x1800000)

    def put(address, value):
        struct.pack_into(">I", data, address - 0x80000000, value)

    module, table = 0x80004000, 0x80004100
    put(0x800030C8, module)
    put(module, 1)
    put(module + 12, 18)
    put(module + 16, table)
    for section, address, size in [(1, text_base | 1, 0x15F62C),
                                   (5, 0x80300000, 0x4C9C1),
                                   (6, bss_base, 0x8FEA4)]:
        put(table + section * 8, address)
        put(table + section * 8 + 4, size)
    return probe.m4.Image(bytes(data), 0x80000000)


class DeriveTests(unittest.TestCase):
    def test_offsets_resolve_against_this_boots_section_table(self):
        resolved = probe.derive(probe.m4.resolve(image()))
        self.assertEqual(resolved["text_base"], TEXT_BASE)
        self.assertEqual(resolved["bss_base"], BSS_BASE)
        self.assertEqual(resolved["race_end_store"], TEXT_BASE + 0x3798C)
        self.assertEqual(resolved["race_end_block"], TEXT_BASE + 0x37984)
        self.assertEqual(resolved["race_over"], BSS_BASE + 0x26C58)
        self.assertEqual(resolved["gate"], BSS_BASE + 0x3C10)
        self.assertEqual(resolved["request_mode"], BSS_BASE + 0x968)

    def test_a_shifted_layout_moves_every_address_and_no_offset(self):
        """The 0x2c0 that separates two known layouts is a base delta only."""
        first = probe.derive(probe.m4.resolve(image()))
        second = probe.derive(
            probe.m4.resolve(image(TEXT_BASE + 0x2C0, BSS_BASE + 0x2C0)))
        for name in probe.TEXT_OFFSETS | probe.BSS_OFFSETS:
            self.assertEqual(second[name] - first[name], 0x2C0, name)
        self.assertEqual(first["race_over"] - first["bss_base"], 0x26C58)
        self.assertEqual(second["race_over"] - second["bss_base"], 0x26C58)

    def test_the_race_end_block_reaches_the_race_over_byte_as_r30_plus_0x3058(self):
        resolved = probe.derive(probe.m4.resolve(image()))
        r30 = resolved["config"] + 0x2_0000
        self.assertEqual(r30 + 0x3058, resolved["race_over"])
        self.assertEqual(resolved["config"] + 0x10, resolved["gate"])
        self.assertEqual(resolved["config"] + 0x17F4, resolved["return_source"])


if __name__ == "__main__":
    unittest.main()
