import importlib.util
import unittest
from pathlib import Path

spec = importlib.util.spec_from_file_location(
    "gdb_spawn_watch", Path(__file__).with_name("gdb_spawn_watch.py"))
watch = importlib.util.module_from_spec(spec)
spec.loader.exec_module(watch)

# Sections as (address, size); index 1 = .text, 6 = .bss, 0 unused.
SECTIONS = [(0, 0), (0x801BAA3C, 0x15F62C)] + [(0, 0)] * 4 + [(0x803749A0, 0x8FEA4)]


class OwnerTests(unittest.TestCase):
    def test_text_address_is_section_relative(self):
        self.assertEqual(watch.owner(SECTIONS, 0x801BAA3C + 0x230A4), "1+0x230a4")

    def test_bss_address_is_section_relative(self):
        self.assertEqual(watch.owner(SECTIONS, 0x803749A0 + 0x6D838), "6+0x6d838")

    def test_address_outside_every_section_has_no_owner(self):
        self.assertIsNone(watch.owner(SECTIONS, 0x80C34E3C))


if __name__ == "__main__":
    unittest.main()
