"""Synthetic regression tests; no game assets are used."""
import importlib.util
from pathlib import Path
import struct
import unittest

spec = importlib.util.spec_from_file_location("m4", Path(__file__).with_name("m4_evidence.py"))
assert spec is not None and spec.loader is not None
m4 = importlib.util.module_from_spec(spec)
spec.loader.exec_module(m4)


def fixture():
    data = bytearray(0x1800000)
    data[:6] = b"GFZE01"
    def put(address, value):
        struct.pack_into(">I", data, address - 0x80000000, value)
    module, table = 0x80004000, 0x80004100
    put(0x800030c8, module)
    put(module, 1)
    put(module + 12, 18)
    put(module + 16, table)
    for section, address, size in [(1, 0x80100001, 0x15f62c),
                                   (5, 0x80300000, 0x4c9c1),
                                   (6, 0x80400000, 0x8fea4)]:
        put(table + section * 8, address)
        put(table + section * 8 + 4, size)
    for offset in (0x3be0, 0x6d770, 0x6d774):
        put(0x80400000 + offset, 0x80500000)
    return data, put


class EvidenceTests(unittest.TestCase):
    def test_address_owner_resolves_section_and_offset(self):
        data, _ = fixture()
        sections = m4.resolve(m4.Image(data, 0x80000000))
        self.assertEqual(m4.address_owner(sections, 0x80100020), (1, 0x20))
        self.assertEqual(m4.address_owner(sections, 0x80400040, 4), (6, 0x40))

    def test_address_owner_rejects_gaps_and_cross_section_reads(self):
        data, _ = fixture()
        sections = m4.resolve(m4.Image(data, 0x80000000))
        with self.assertRaises(ValueError):
            m4.address_owner(sections, 0x80280000)
        with self.assertRaises(ValueError):
            m4.address_owner(sections, 0x80100000 + 0x15f62b, 4)

    def test_raw_mem1_header_is_not_removed(self):
        data, _ = fixture()
        image = m4.Image(data, 0x80000000)
        sections = m4.resolve(image)
        self.assertEqual(sections[6], (0x80400000, 0x8fea4))
        self.assertEqual(m4.root_values(image, sections)["gma"]["value"], 0x80500000)

    def test_partial_image_requires_explicit_base(self):
        data, _ = fixture()
        full = m4.resolve(m4.Image(data, 0x80000000))
        partial = m4.resolve(m4.Image(data[0x3000:], 0x80003000))
        self.assertEqual(full, partial)
        with self.assertRaises(ValueError):
            m4.resolve(m4.Image(data[0x3000:], 0x80000000))

    def test_root_is_bounded_by_own_section(self):
        data, put = fixture()
        put(0x80004100 + 6 * 8 + 4, 0x4000)
        image = m4.Image(data, 0x80000000)
        with self.assertRaises(ValueError):
            m4.root_values(image, m4.resolve(image))

    def test_truncated_table_rejected(self):
        data, put = fixture()
        put(0x80004010, 0x817ffffc)
        with self.assertRaises(ValueError):
            m4.resolve(m4.Image(data, 0x80000000))

    def test_text_size_typo_rejected(self):
        data, put = fixture()
        put(0x8000410c, 0x15f62)
        with self.assertRaises(ValueError):
            m4.resolve(m4.Image(data, 0x80000000))

    def test_cyclic_queue_rejected(self):
        data, put = fixture()
        put(0x80004000, 2)
        put(0x80004004, 0x80004000)
        with self.assertRaises(ValueError):
            m4.resolve(m4.Image(data, 0x80000000))

    def test_address_pair_uses_signed_low_half(self):
        self.assertEqual(m4.address_pair(0x3c608038, 0x93238580, 0x3c600000, 0x93230000), 0x80378580)
        with self.assertRaises(ValueError):
            m4.address_pair(0x3c608038, 0x93248580, 0x3c600000, 0x93230000)

    def test_instruction_mismatch_rejected(self):
        data, _ = fixture()
        image = m4.Image(data, 0x80000000)
        with self.assertRaises(ValueError):
            m4.verify_instructions(image, m4.resolve(image))

    def test_verify_instructions_passes_on_matching_words(self):
        data, put = fixture()
        image = m4.Image(data, 0x80000000)
        sections = m4.resolve(image)

        def put_ref(ref, val):
            addr = m4.section_at(sections, 1, ref - m4.REFERENCE_TEXT)
            put(addr, val)

        def put_pair(a, b, hi_form, lo_form, target):
            lo = target & 0xffff
            hi = (target >> 16) + (1 if lo & 0x8000 else 0)
            put_ref(a, hi_form | (hi & 0xffff))
            put_ref(b, lo_form | lo)

        # Checkpoint-grid consumer: fn_1_20A5C, relocated from section-1 offset 0x20a5c.
        for addr, val in {
            0x801db534: 0x800400bc, 0x801db554: 0xc02400c0,
            0x801db558: 0xc00400c8, 0x801db580: 0xc02400c4,
            0x801db584: 0xfc60048e, 0x801db588: 0xc00400cc,
            0x801db604: 0x806400d0, 0x801db630: 0x80630000,
            0x801db634: 0x806300d4, 0x801db654: 0x800300d0,
            0x801db658: 0x806300bc, 0x801db65c: 0x7c0601d6,
            0x801db660: 0x7c050214, 0x801db664: 0x5400103a,
            0x801db668: 0x7f43002e, 0x801db6c0: 0x7edafaae,
            0x801db6c4: 0x2c160000, 0x801db6e0: 0x3b390001,
            0x801db6e4: 0x3bff0002,
            0x801db738: 0x1c16000c, 0x801db73c: 0x8063000c,
            0x801db740: 0x7c630214, 0x801db764: 0x82630004,
            0x801dba90: 0x3a730050,
        }.items():
            put_ref(addr, val)

        # COLI publisher
        put_pair(0x801ce748, 0x801ce74c, 0x3c600000, 0x93230000,
                 m4.section_at(sections, 6, m4.ROOTS["coli"]))

        # Stage loader TPL/GMA wrapper calls
        put_pair(0x80235738, 0x80235750, 0x3ce00000, 0x3bc70000,
                 m4.section_at(sections, 6, m4.ROOTS["tpl"] - 0x170))
        put_ref(0x80235828, 0x907e0170)
        put_ref(0x80235838, 0x809e0170)
        put_ref(0x80235840, 0x907e0174)
        put_ref(0x80235824, 0x48058c65)
        put_ref(0x8023583c, 0x48058969)

        # COLI record consumer
        put_pair(0x802358a8, 0x802358b0, 0x3c600000, 0x3be30000,
                 m4.section_at(sections, 6, m4.ROOTS["coli"]))
        put_pair(0x802358b8, 0x802358bc, 0x3c600000, 0x38830000,
                 m4.section_at(sections, 6, m4.ROOTS["coli"] + 4))
        put_ref(0x802358c8, 0x83640000)
        for addr, val in {
            0x802358c0: 0x807f0000, 0x802358cc: 0x8323001c,
            0x802358ec: 0xc0190000, 0x802358f0: 0xd01b0008,
            0x802358f4: 0xc0190004, 0x802358f8: 0xd01b000c,
            0x802358fc: 0xc0190008, 0x80235900: 0xd01b0010,
            0x802359a0: 0x3b3904b0, 0x802359ac: 0x3b7b00a0,
            0x802359b0: 0x807f0000, 0x802359b4: 0x80030018,
            0x802359b8: 0x7c1c0000, 0x802359bc: 0x4180ff18,
        }.items():
            put_ref(addr, val)

        # MD_GAME_main transitions
        put_pair(0x801f1560, 0x801f1568, 0x3c600000, 0x3b830000,
                 m4.section_at(sections, 6, 0x3c00))
        put_ref(0x801f157c, 0x3fdc0002)
        for addr, val in {
            0x801f23c0: 0x881c0010, 0x801f23c4: 0x38600001,
            0x801f23c8: 0x987e3058, 0x801f23cc: 0x28000000,
            0x801f23d0: 0x40820010, 0x801f23d4: 0xa81c17f4,
        }.items():
            put_ref(addr, val)
        put_pair(0x801f23d8, 0x801f23dc, 0x3c600000, 0xb0030000,
                 m4.section_at(sections, 6, 0x968))

        # GMA model binder
        put_ref(0x801ce2b0, 0x83230068)
        put_ref(0x801ce2f8, 0x88140000)
        put_ref(0x801ce2fc, 0x2800004d)
        put_ref(0x801ce3a4, 0x90780008)

        # GMA stage object dispatcher
        put_ref(0x80210968, 0x807b0008)
        put_ref(0x8021096c, 0x4be67b0d)

        # DOL display list dispatcher
        put(0x80078344, 0x38c00040)
        put(0x80078348, 0x3ce0cc00)
        put(0x8007834c, 0x60e78000)
        put(0x80078350, 0x98c70000)
        put(0x80078354, 0x90670000)
        put(0x80078358, 0x90870000)
        put(0x8007835c, 0x4e800020)

        res = m4.verify_instructions(image, sections)
        self.assertEqual(res["checkpoint_grid_consumer"]["consumer"], "fn_1_20A5C")
        self.assertEqual(res["checkpoint_grid_consumer"]["instruction_count"], 24)
        self.assertTrue(res["gma_model_binder"])
        self.assertTrue(res["gma_stage_object_dispatcher"])
        self.assertTrue(res["dol_display_list_dispatcher"])
        self.assertFalse(res["race_completion_proven"])

    def test_truncated_word_rejected(self):
        with self.assertRaises(ValueError):
            m4.Image(b"abc", 0x80000000).u32(0x80000000)


if __name__ == "__main__":
    unittest.main()
