"""Synthetic regression tests; no game assets are used.

The backend is injectable, so the alignment guard -- the whole reason this
module exists -- is tested directly rather than only in passing.
"""
import importlib.util
from pathlib import Path
import shutil
import struct
import unittest


def _load(name):
    spec = importlib.util.spec_from_file_location(
        name, Path(__file__).with_name(f"{name}.py"))
    assert spec is not None and spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


ppc = _load("ppc_disasm")
m4c = _load("m4_record_consumers")
m4 = ppc.m4

TEXT = 0x80100000

# The identity-matrix routine, which every new decoder here is checked against
# before it is trusted. Its behaviour is established in
# working notes "m4-record-field-map".
IDENTITY_ROUTINE = (0x3C60E000, 0xE02321AC, 0xE04321AE, 0x10010828,
                    0xF0430000, 0xF0030008, 0xF0230010, 0xF0030018,
                    0xF0030020, 0xF0430028, 0x4E800020)


def image_with(words, text_base=TEXT, offset=0):
    """A minimal module image holding `words` at text+`offset`."""
    data = bytearray(0x1800000)
    data[:6] = b"GFZE01"

    def put(address, value):
        struct.pack_into(">I", data, address - 0x80000000, value)

    module, table = 0x80004000, 0x80004100
    put(0x800030C8, module)
    put(module, 1)
    put(module + 12, 18)
    put(module + 16, table)
    for section, address, size in ((1, text_base | 1, 0x15F62C),
                                   (6, 0x80400000, 0x8FEA4)):
        put(table + section * 8, address)
        put(table + section * 8 + 4, size)
    for index, word in enumerate(words):
        put(text_base + offset + index * 4, word)
    image = m4.Image(data, 0x80000000)
    return image, m4.resolve(image)


class PairedSingleDecodeTests(unittest.TestCase):
    def test_known_encodings(self):
        # Each of these was read out of retail memory and cross-checked by hand
        # against the Gekko forms before being written down here.
        for word, expected in (
                (0x10010828, "ps_sub 0, 1, 1"),
                (0x10020C20, "ps_merge00 0, 2, 1"),
                (0x11240C60, "ps_merge01 9, 4, 1"),
                (0x10C30032, "ps_mul 6, 3, 0"),
                (0x10C63194, "ps_sum0 6, 6, 6, 6"),
                (0x108620BA, "ps_madd 4, 6, 2, 4"),
                (0x108820FE, "ps_nmadd 4, 8, 3, 4"),
                (0x10200850, "ps_neg 1, 1"),
                (0xE0040000, "psq_l 0, 0(4), 0, 0"),
                (0xE0638008, "psq_l 3, 8(3), 1, 0"),
                (0xE02321AC, "psq_l 1, 428(3), 0, 2"),
                (0xF0840020, "psq_st 4, 32(4), 0, 0")):
            self.assertEqual(ppc.ps_decode(word), expected, f"{word:08x}")

    def test_negative_quantized_displacement_is_signed(self):
        # The displacement is 12 bits, not 16; treating it as unsigned would
        # silently produce a wrong offset rather than an error.
        self.assertEqual(ppc.ps_decode(0xE023_0FFF), "psq_l 1, -1(3), 0, 0")

    def test_ordinary_instructions_are_left_to_the_backend(self):
        for word in (0x4E800020, 0x83A3001C, 0x387E002C, 0xC0240008,
                     0x1C030014, 0x7C030050, 0x3C60E000):
            self.assertIsNone(ppc.ps_decode(word))

    def test_unassigned_primary_four_is_still_claimed(self):
        # It must not return None: the backend would drop the word and shift
        # every following line, which is the failure this module prevents.
        decoded = ppc.ps_decode((4 << 26) | (999 << 1))
        self.assertIsNotNone(decoded)
        self.assertTrue(decoded.startswith(".ps4"))

    def test_every_paired_single_word_in_the_evidence_tables_decodes(self):
        # Ties the decoder to the instructions the evidence actually rests on.
        seen = 0
        for words in m4c.DOL_BODIES.values():
            for _, word in words:
                if word >> 26 == 4 or word >> 26 in (56, 57, 60, 61):
                    self.assertIsNotNone(ppc.ps_decode(word), f"{word:08x}")
                    self.assertFalse(ppc.ps_decode(word).startswith(".ps4"))
                    seen += 1
        self.assertGreater(seen, 10)

    def test_identity_routine_store_order(self):
        decoded = [ppc.ps_decode(word) for word in IDENTITY_ROUTINE]
        stores = [line for line in decoded if line and line.startswith("psq_st")]
        self.assertEqual(stores, ["psq_st 2, 0(3), 0, 0", "psq_st 0, 8(3), 0, 0",
                                  "psq_st 1, 16(3), 0, 0", "psq_st 0, 24(3), 0, 0",
                                  "psq_st 0, 32(3), 0, 0", "psq_st 2, 40(3), 0, 0"])


class AlignmentTests(unittest.TestCase):
    def test_paired_single_words_never_reach_the_backend(self):
        received = []

        def run(words):
            received.extend(words)
            return ["nop"] * len(words)

        ppc.disassemble(IDENTITY_ROUTINE, run)
        for word, passed in zip(IDENTITY_ROUTINE, received):
            if ppc.ps_decode(word) is None:
                self.assertEqual(passed, word)
            else:
                self.assertEqual(passed, ppc.NOP)

    def test_dropped_backend_line_is_rejected(self):
        # This is exactly what llvm-mc does with a Gekko opcode: it warns and
        # emits nothing, so the mapping drifts by one from that point on.
        with self.assertRaises(ValueError):
            ppc.disassemble((0x4E800020, 0x4E800020),
                            lambda words: ["blr"])

    def test_extra_backend_line_is_rejected(self):
        with self.assertRaises(ValueError):
            ppc.disassemble((0x4E800020,), lambda words: ["blr", "blr"])

    def test_decoded_words_are_spliced_back_at_their_own_index(self):
        words = (0x4E800020, 0x10010828, 0x3C60E000)
        lines = ppc.disassemble(words, lambda passed: ["A", "B", "C"])
        self.assertEqual(lines, ["A", "ps_sub 0, 1, 1", "C"])


class ListingTests(unittest.TestCase):
    def test_relative_branch_is_resolved_to_an_absolute_address(self):
        image, sections = image_with((0x4E800020, 0x4E800020))
        lines = list(ppc.listing(image, sections, TEXT, TEXT + 8,
                                 run=lambda words: ["bl .+32"] * len(words)))
        self.assertIn("0x80100020", lines[0])   # from the first word
        self.assertIn("0x80100024", lines[1])   # from the second

    def test_offsets_are_section_relative_at_two_module_bases(self):
        # The property that distinguishes this from a hardcoded address map;
        # the two known retail REL layouts differ by exactly such a shift.
        tags = []
        for base in (TEXT, 0x80180000):
            image, sections = image_with((0x4E800020,), text_base=base,
                                         offset=0x7A6B4)
            line, = ppc.listing(image, sections, base + 0x7A6B4,
                                base + 0x7A6B8, run=lambda w: ["blr"])
            tags.append(line.split()[1])
        self.assertEqual(tags, ["text+0x07a6b4", "text+0x07a6b4"])

    def test_address_outside_section_one_has_no_relative_tag(self):
        image, sections = image_with((0x4E800020,))
        line, = ppc.listing(image, sections, 0x80050000, 0x80050004,
                            run=lambda words: ["blr"])
        self.assertNotIn("text+", line)


class BlrSpanTests(unittest.TestCase):
    def test_span_covers_the_body_between_terminators(self):
        words = (ppc.BLR, 0x60000000, 0x60000000, ppc.BLR, 0x60000000)
        image, sections = image_with(words)
        self.assertEqual(ppc.blr_span(image, sections, 0x8), (0x4, 0x10))

    def test_early_blr_splits_one_function_and_is_documented_as_such(self):
        # A guard clause that returns before the body makes the heuristic
        # report two short spans. Asserting it keeps the limitation honest:
        # the retail keyframe evaluator behaves exactly this way.
        words = (ppc.BLR, 0x60000000, ppc.BLR, 0x60000000, ppc.BLR)
        image, sections = image_with(words)
        # A span runs from just past one terminator through the next one.
        self.assertEqual(ppc.blr_span(image, sections, 0x4), (0x4, 0xC))
        self.assertEqual(ppc.blr_span(image, sections, 0xC), (0xC, 0x14))

    def test_offset_outside_section_one_is_rejected(self):
        image, sections = image_with((ppc.BLR,))
        with self.assertRaises(ValueError):
            ppc.blr_span(image, sections, 0x15F62C)


class AddressParsingTests(unittest.TestCase):
    def test_text_relative_and_absolute_forms(self):
        _, sections = image_with((ppc.BLR,))
        self.assertEqual(ppc.parse_address("text+0x7a6b4", sections),
                         TEXT + 0x7A6B4)
        self.assertEqual(ppc.parse_address("0x8006e250", sections), 0x8006E250)

    def test_text_relative_beyond_the_section_is_rejected(self):
        _, sections = image_with((ppc.BLR,))
        with self.assertRaises(ValueError):
            ppc.parse_address("text+0x200000", sections)


@unittest.skipUnless(shutil.which("llvm-mc"), "llvm-mc is not installed")
class BackendTests(unittest.TestCase):
    def test_backend_alone_is_wrong_about_paired_singles(self):
        """Pins the reason this module exists, as an executable assertion.

        For each word the raw backend either drops it -- shifting every
        following address -- or returns a plausible AltiVec mnemonic that is
        simply not the instruction the Gekko executes.
        """
        for word, correct in ((0xE02321AC, "psq_l 1, 428(3), 0, 2"),
                              (0x108620BA, "ps_madd 4, 6, 2, 4"),
                              (0x10200850, "ps_neg 1, 1"),
                              (0x10010828, "ps_sub 0, 1, 1"),
                              (0x10C63194, "ps_sum0 6, 6, 6, 6"),
                              (0xF0430000, "psq_st 2, 0(3), 0, 0")):
            raw = ppc._run_llvm_mc((word,))
            self.assertTrue(len(raw) == 0 or not raw[0].startswith("ps"),
                            f"{word:08x}: backend unexpectedly correct")
            self.assertEqual(ppc.disassemble((word,))[0], correct)

    def test_real_backend_keeps_alignment_across_a_mixed_sequence(self):
        # Without the substitution this returns two lines for three words and
        # every address after the gap is wrong.
        words = (0x4E800020, 0xE02321AC, 0x3C60E000)
        self.assertEqual(len(ppc._run_llvm_mc(words)), 2)
        lines = ppc.disassemble(words)
        self.assertEqual(len(lines), 3)
        self.assertEqual(lines[1], "psq_l 1, 428(3), 0, 2")
        self.assertTrue(lines[0].startswith("blr"))
        self.assertTrue(lines[2].startswith("lis"))


if __name__ == "__main__":
    unittest.main()
