import importlib.util
import struct
import unittest
from pathlib import Path

spec = importlib.util.spec_from_file_location(
    "coli_relocation_check", Path(__file__).with_name("coli_relocation_check.py"))
check = importlib.util.module_from_spec(spec)
spec.loader.exec_module(check)


def words(*values):
    return struct.pack(f">{len(values)}I", *values)


class ClassifyTests(unittest.TestCase):
    BASE = 0x80700000

    def test_classifies_relocated_unchanged_and_rewritten_words(self):
        stored = words(0x10, 0, 0x20, 7)
        live = words(self.BASE + 0x10, 0, 0x1234, 7)
        relocated, rewritten = check.classify(stored, live, self.BASE)
        self.assertEqual(relocated, {0})
        self.assertEqual(rewritten, {8})

    def test_zero_word_gaining_base_is_rewritten_not_relocated(self):
        relocated, rewritten = check.classify(words(0), words(self.BASE), self.BASE)
        self.assertEqual((relocated, rewritten), (set(), {0}))

    def test_pass_requires_prediction_to_cover_observation(self):
        result = check.compare({0, 4}, {0, 8}, set())
        self.assertEqual(result["unpredicted_relocations"], [8])
        self.assertFalse(check.passes(result))

    def test_predicted_word_left_unchanged_fails(self):
        result = check.compare({0, 4}, {0}, set())
        self.assertEqual(result["predicted_but_unchanged"], [4])
        self.assertFalse(check.passes(result))

    def test_predicted_word_rewritten_after_load_passes(self):
        result = check.compare({0, 4}, {0}, {4})
        self.assertTrue(check.passes(result))
        self.assertEqual(result["predicted_then_rewritten"], 1)


if __name__ == "__main__":
    unittest.main()
