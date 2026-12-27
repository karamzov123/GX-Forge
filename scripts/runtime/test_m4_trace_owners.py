import importlib.util
import unittest
from pathlib import Path


SPEC = importlib.util.spec_from_file_location(
    "m4_trace_owners", Path(__file__).with_name("m4_trace_owners.py"))
assert SPEC is not None and SPEC.loader is not None
MODULE = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(MODULE)


class TraceOwnerTests(unittest.TestCase):
    def test_maps_hit_addresses_and_skips_non_hit_rows(self):
        sections = [(0, 0), (0x1000, 0x100), (0x2000, 0x20)]
        rows = [
            {"resource_retarget": {"watch": "0x1000"}},
            {"hit": 1, "pc": 0x1010, "lr": 0x2008,
             "r6_plus_r5": 0x80001000, "watch_address": 0x80001000},
        ]
        result = MODULE.analyze_rows(rows, sections)
        self.assertEqual(len(result), 1)
        self.assertEqual(result[0]["pc"]["section"], 1)
        self.assertEqual(result[0]["pc"]["offset"], 0x10)
        self.assertEqual(result[0]["lr"]["section"], 2)
        self.assertEqual(result[0]["watch"]["kind"], "mem1_resource")
        self.assertTrue(result[0]["effective_matches_watch"])

    def test_missing_effective_address_is_explicit(self):
        result = MODULE.analyze_rows([{"hit": 2}], [(0, 0)],)
        self.assertIsNone(result[0]["effective"])

    def test_section_inventory_must_match_same_boot_metadata(self):
        sections = [(0, 0), (0x1000, 0x100)]
        MODULE.require_same_sections(sections, [[0, 0], [0x1000, 0x100]])
        with self.assertRaisesRegex(ValueError, "same-boot section inventory"):
            MODULE.require_same_sections(sections, [[0, 0], [0x1100, 0x100]])

    def test_dump_identity_must_match_metadata(self):
        import hashlib
        dump_bytes = b"MEM1_DUMP_TEST_BYTES"
        expected_sha = hashlib.sha256(dump_bytes).hexdigest()
        metadata = {"dump_sha256": expected_sha, "dump_size": len(dump_bytes)}
        MODULE.require_dump_identity(dump_bytes, metadata)

    def test_dump_identity_mismatch_sha256_fails(self):
        dump_bytes = b"MEM1_DUMP_TEST_BYTES"
        metadata = {"dump_sha256": "0" * 64, "dump_size": len(dump_bytes)}
        with self.assertRaisesRegex(ValueError, "dump sha256 mismatch"):
            MODULE.require_dump_identity(dump_bytes, metadata)

    def test_dump_identity_mismatch_size_fails(self):
        import hashlib
        dump_bytes = b"MEM1_DUMP_TEST_BYTES"
        expected_sha = hashlib.sha256(dump_bytes).hexdigest()
        metadata = {"dump_sha256": expected_sha, "dump_size": len(dump_bytes) + 1}
        with self.assertRaisesRegex(ValueError, "dump size mismatch"):
            MODULE.require_dump_identity(dump_bytes, metadata)

    def test_dump_identity_missing_in_metadata_fails(self):
        dump_bytes = b"MEM1_DUMP_TEST_BYTES"
        with self.assertRaisesRegex(ValueError, "missing required dump identity"):
            MODULE.require_dump_identity(dump_bytes, {})

    def test_inadmissible_candidate_with_effective_address_mismatch(self):
        sections = [(0, 0), (0x1000, 0x100)]
        row = {
            "hit": 1,
            "pc": 0x1010,
            "lr": 0x1020,
            "r5": 4,
            "r6": 0x80700100,
            "r6_plus_r5": 0x80700104,
            "watch_address": 0x80700100,
            "watch_byte": 1,
            "instruction": "lbzx r3,r6,r5",
            "root": 0x803E1E50,
            "wrapper": 0x80700000,
            "decoded_child": 0x80700100,
        }
        result = MODULE.analyze_rows([row], sections)
        self.assertFalse(result[0]["effective_matches_watch"])
        self.assertFalse(result[0]["candidate_admissible"])
        self.assertTrue(
            any("effective address mismatch" in err
                for err in result[0]["candidate_schema_errors"])
        )


if __name__ == "__main__":
    unittest.main()
