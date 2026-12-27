"""Synthetic regression tests; no game assets are used."""
import importlib.util
from pathlib import Path
import struct
import unittest

spec = importlib.util.spec_from_file_location(
    "m4c", Path(__file__).with_name("m4_record_consumers.py"))
assert spec is not None and spec.loader is not None
m4c = importlib.util.module_from_spec(spec)
spec.loader.exec_module(m4c)
m4 = m4c.m4

TEXT = 0x80100000
BSS = 0x80400000
HEAP = 0x80500000
DATA4 = 0x80290000


def fixture(text_base=TEXT, bss=BSS, heap=HEAP, data4=DATA4):
    """A minimal module image carrying only the checked instruction groups."""
    data = bytearray(0x1800000)
    data[:6] = b"GFZE01"

    def put(address, value):
        struct.pack_into(">I", data, address - 0x80000000, value)

    module, table = 0x80004000, 0x80004100
    put(0x800030c8, module)
    put(module, 1)
    put(module + 12, 18)
    put(module + 16, table)
    for section, address, size in [(1, text_base | 1, 0x15f62c),
                                   (4, data4, 0xdeec),
                                   (5, 0x80300000, 0x4c9c1),
                                   (6, bss, 0x8fea4)]:
        put(table + section * 8, address)
        put(table + section * 8 + 4, size)
    put(bss + m4c.COLI_ROOT, heap)
    put(bss + m4c.RUNTIME_ROOT, heap + 0x1000)
    put(heap + m4c.COUNT_FIELD, 1)

    def text(offset, word):
        put(text_base + offset, word)

    high, low = (bss + m4c.RUNTIME_ROOT) >> 16, (bss + m4c.RUNTIME_ROOT) & 0xffff
    for lis_offset, use_offset in m4c.ROOT_SITES:
        # Default form: lis r3,hi / addi r3,r3,lo.
        text(lis_offset, 0x3c600000 | high)
        text(use_offset, 0x38630000 | low)
    # The sizing-and-publish site materializes the root into r6 via r4.
    text(0x14afc, 0x3c800000 | high)
    text(0x14b04, 0x38c40000 | low)
    for offset, word in m4c.SIZE_PUBLISH.values():
        text(offset, word)
    for offset, word in m4c.INDEXED_CONSUMER.values():
        text(offset, word)
    # lis r5 / addi r5,r5,lo -> loaded COLI root.
    text(0x14b00, 0x3ca00000 | ((bss + m4c.COLI_ROOT) >> 16))
    text(0x14b0c, 0x38a50000 | ((bss + m4c.COLI_ROOT) & 0xffff))
    for offset, word in m4c.INITIALIZER_FIELDS.values():
        text(offset, word)

    def call(offset, target):
        displacement = (target - (text_base + offset)) & 0x03fffffc
        text(offset, (18 << 26) | displacement | 1)

    for offset, target in m4c.INITIALIZER_CALLS:
        call(offset, target)
    call(*m4c.CONSUMER_CALL)
    for offset, word in m4c.SECOND_PASS_FIELDS.values():
        text(offset, word)
    for offset, target in m4c.SECOND_PASS_CALLS:
        call(offset, target)
    for offset, word in m4c.ALLOCATOR_FIELDS.values():
        text(offset, word)
    string_address = 0x80300000 + m4c.ALLOCATOR_STRING_OFFSET
    data[string_address - 0x80000000:
         string_address - 0x80000000 + len(m4c.ALLOCATOR_STRING)] = m4c.ALLOCATOR_STRING
    text(0x45ec, 0x3c600000 | (string_address >> 16))
    text(0x45f0, 0x38630000 | (string_address & 0xffff))
    call(m4c.SIZE_PUBLISH_CALL[0], text_base + m4c.SIZE_PUBLISH_CALL[1])
    for offset, expected in m4c.TU_STRINGS.items():
        start = 0x80300000 + offset - 0x80000000
        data[start:start + len(expected)] = expected
    tu_address = 0x80300000 + m4c.TU_STRING_PAIR[4]
    text(0x14cf4, 0x3c800000 | (tu_address >> 16))
    text(0x14cfc, 0x38a40000 | (tu_address & 0xffff))
    text(*m4c.TU_LINE_NUMBER)
    for address, words in m4c.DOL_BODIES.items():
        for offset, word in words:
            put(address + offset, word)
    for offset, word in m4c.UPDATE_PASS.values():
        text(offset, word)
    for offset, target in m4c.UPDATE_PASS_CALLS:
        call(offset, target)
    for offset, target in m4c.UPDATE_PASS_REL_CALLS:
        call(offset, text_base + target)
    for offset, word in m4c.EVALUATOR_FIELDS.values():
        text(offset, word)
    for offset, word in m4c.FIXUP.values():
        text(offset, word)
    for group in (m4c.LOCAL_FRAME_A, m4c.LOCAL_FRAME_B,
                  m4c.GRID_INDEX, m4c.GRID_FIXUP, m4c.CELL_LOOKUP,
                  m4c.POLYGON_TEST):
        for offset, word in group.values():
            text(offset, word)
    for offset, target in m4c.LOCAL_FRAME_A_CALLS + m4c.LOCAL_FRAME_B_CALLS:
        call(offset, target)
    call(0x159f8, text_base + m4c.POLYGON_TEST_ENTRY)
    for pair, field_offset, value in (
            (m4c.ANGLE_SCALE_PAIR, m4c.ANGLE_SCALE_OFFSET, m4c.ANGLE_SCALE),
            (m4c.TIME_DIVISOR_PAIR, m4c.TIME_DIVISOR_OFFSET, m4c.TIME_DIVISOR)):
        address = data4 + field_offset
        text(pair[0], pair[2] | (address >> 16))
        text(pair[1], pair[3] | (address & 0xffff))
        struct.pack_into(">f", data, address - 0x80000000, value)
    return data, text, call, put


def verify(data):
    image = m4.Image(data, 0x80000000)
    return m4c.verify(image, m4.resolve(image))


class RecordConsumerTests(unittest.TestCase):
    def test_fixture_passes_and_reports_open_gates(self):
        data, *_ = fixture()
        result = verify(data)
        self.assertTrue(result["size_and_publish_verified"])
        self.assertTrue(result["indexed_consumer_verified"])
        self.assertEqual(result["runtime_root_reference_sites"], 12)
        self.assertEqual(result["sites_excluding_initializer"], 11)
        self.assertFalse(result["collision_semantics_proven"])
        self.assertFalse(result["race_completion_proven"])

    def test_dform_opcodes_are_six_bit_primary_values(self):
        # Guards the defect that made an earlier scanner match nothing: top-byte
        # values such as 0x80 can never equal a 6-bit primary opcode.
        self.assertTrue(all(0 <= opcode <= 63 for opcode in m4c.DFORM))
        self.assertIn(0x80040018 >> 26, m4c.DFORM)  # lwz
        self.assertIn(0x38c482c4 >> 26, m4c.DFORM)  # addi
        self.assertNotIn(0x80, m4c.DFORM)

    def test_wrong_runtime_stride_rejected(self):
        data, text, call, put = fixture()
        text(0x16134, 0x1c1800b0)  # mulli r0,r24,0xb0
        with self.assertRaises(ValueError):
            verify(data)

    def test_size_publish_count_field_change_rejected(self):
        data, text, call, put = fixture()
        text(0x14aec, 0x8004001c)  # lwz r0,0x1c(r4)
        with self.assertRaises(ValueError):
            verify(data)

    def test_publish_store_change_rejected(self):
        data, text, call, put = fixture()
        text(0x14b10, 0x80660000)  # lwz instead of stw
        with self.assertRaises(ValueError):
            verify(data)

    def test_relocation_target_must_be_the_runtime_root(self):
        data, text, call, put = fixture()
        wrong = BSS + m4c.COLI_ROOT
        text(0x14afc, 0x3c800000 | (wrong >> 16))
        text(0x14b04, 0x38c40000 | (wrong & 0xffff))
        with self.assertRaises(ValueError):
            verify(data)

    def test_extra_root_reference_site_rejected(self):
        data, text, call, put = fixture()
        root = BSS + m4c.RUNTIME_ROOT
        text(0x20000, 0x3c600000 | (root >> 16))
        text(0x20004, 0x38630000 | (root & 0xffff))
        with self.assertRaises(ValueError):
            verify(data)

    def test_missing_root_reference_site_rejected(self):
        data, text, call, put = fixture()
        text(0x0157a0, 0)
        text(0x0157a4, 0)
        with self.assertRaises(ValueError):
            verify(data)

    def test_initializer_field_map_word_change_rejected(self):
        data, text, _, _ = fixture()
        text(0x7af54, 0xd01b0094)  # stfs f0,0x94(r27) instead of 0x98
        with self.assertRaises(ValueError):
            verify(data)

    def test_wrong_call_target_rejected(self):
        data, _, call, _ = fixture()
        call(0x7af30, m4c.DOL_MATRIX_BLOCK_STORE)  # load/store swapped
        with self.assertRaises(ValueError):
            verify(data)

    def test_consumer_must_store_not_load_the_matrix_block(self):
        data, _, call, _ = fixture()
        call(m4c.CONSUMER_CALL[0], m4c.DOL_MATRIX_BLOCK_LOAD)
        with self.assertRaises(ValueError):
            verify(data)

    def test_dol_routine_body_change_rejected(self):
        data, _, _, put = fixture()
        put(m4c.DOL_MATRIX_BLOCK_STORE + 4, 0xe0040000)  # psq_l from r4, not r3
        with self.assertRaises(ValueError):
            verify(data)

    def test_non_branch_at_call_site_rejected(self):
        data, text, _, _ = fixture()
        text(0x7af30, 0x60000000)  # nop
        with self.assertRaises(ValueError):
            verify(data)

    def test_allocator_string_must_match(self):
        data, _, _, _ = fixture()
        start = 0x80300000 + m4c.ALLOCATOR_STRING_OFFSET - 0x80000000
        data[start:start + 5] = b"Free:"
        with self.assertRaises(ValueError):
            verify(data)

    def test_allocator_string_pointer_must_resolve_into_section_five(self):
        data, text, _, _ = fixture()
        text(0x45f0, 0x38630000)  # addi r3,r3,0 -> wrong address
        with self.assertRaises(ValueError):
            verify(data)

    def test_second_pass_transform_destination_change_rejected(self):
        data, text, _, _ = fixture()
        text(0x7aa0c, 0x389e0098)  # addi r4,r30,0x98 instead of 0x8c
        with self.assertRaises(ValueError):
            verify(data)

    def test_size_publish_must_call_the_allocator(self):
        data, _, call, _ = fixture()
        call(m4c.SIZE_PUBLISH_CALL[0], m4c.DOL_MEMSET)
        with self.assertRaises(ValueError):
            verify(data)

    def test_translation_unit_string_must_match(self):
        data, _, _, _ = fixture()
        start = 0x80300000 + 0x51c8 - 0x80000000
        data[start:start + 6] = b"stgma."
        with self.assertRaises(ValueError):
            verify(data)

    def test_coli_filename_format_must_be_present(self):
        data, _, _, _ = fixture()
        start = 0x80300000 + 0x5194 - 0x80000000
        data[start:start + 5] = b"sound"
        with self.assertRaises(ValueError):
            verify(data)

    def test_update_pass_and_evaluator_verify(self):
        data, *_ = fixture()
        result = verify(data)
        self.assertTrue(result["update_pass_verified"])
        self.assertEqual(result["keyframe_stride"], 20)
        self.assertEqual(result["channel_table_pointer_offsets"],
                         [0x04, 0x0c, 0x14, 0x1c, 0x24, 0x2c])
        # Naming the translation unit never licensed naming the fields.
        self.assertFalse(result["collision_semantics_proven"])

    def test_moved_angle_destination_rejected(self):
        data, text, _, _ = fixture()
        text(0x7a7b0, 0xb01e0030)  # sth r0,0x30(r30) instead of 0x20
        with self.assertRaises(ValueError):
            verify(data)

    def test_swapped_rotation_axis_rejected(self):
        # The composition order is the part the second differential proved; a
        # Y call where the trace says X must not verify.
        data, _, call, _ = fixture()
        call(0x7a8ec, m4c.DOL_ROT_Y)
        with self.assertRaises(ValueError):
            verify(data)

    def test_lagged_matrix_destination_rejected(self):
        data, text, _, _ = fixture()
        text(0x7a974, 0x387e002c)  # write rec+0x2c twice, never rec+0x5c
        with self.assertRaises(ValueError):
            verify(data)

    def test_channel_guard_offsets_must_match_the_fixup_list(self):
        # The loader's six relocated channel pointers and the six offsets the
        # update pass guards on are independent evidence for the same table;
        # if they stop agreeing the decode is wrong.
        data, text, _, _ = fixture()
        text(0x13e5c, 0x90060008)  # relocate +0x08 instead of +0x04
        with self.assertRaises(ValueError):
            verify(data)

    def test_channel_offset_agreement_is_actually_checked(self):
        # The word-level checks fire first for any table edit, so exercise the
        # cross-check on its own: it is what states that the loader's relocation
        # list and the update pass's guards describe one table.
        data, *_ = fixture()
        original = m4c.CHANNEL_POINTER_OFFSETS
        m4c.CHANNEL_POINTER_OFFSETS = (0x04, 0x0c, 0x14, 0x1c, 0x24, 0x30)
        try:
            with self.assertRaises(ValueError):
                verify(data)
        finally:
            m4c.CHANNEL_POINTER_OFFSETS = original
        self.assertTrue(verify(data)["update_pass_verified"])

    def test_update_pass_channel_guard_change_rejected(self):
        data, text, _, _ = fixture()
        text(0x7a834, 0x801b0020)  # guard on +0x20, not the +0x1c pointer
        with self.assertRaises(ValueError):
            verify(data)

    def test_evaluator_short_path_must_return_the_first_value(self):
        data, text, _, _ = fixture()
        text(0x9ddd8, 0xc024000c)  # lfs f1,0x0c(r4) instead of 0x08
        with self.assertRaises(ValueError):
            verify(data)

    def test_evaluator_keyframe_stride_change_rejected(self):
        data, text, _, _ = fixture()
        text(0x9dde0, 0x1c030018)  # mulli r0,r3,24
        with self.assertRaises(ValueError):
            verify(data)

    def test_angle_scale_must_be_a_turn_over_65536(self):
        data, *_ = fixture()
        struct.pack_into(">f", data, DATA4 + m4c.ANGLE_SCALE_OFFSET - 0x80000000,
                         65536.0 / 400.0)
        with self.assertRaises(ValueError):
            verify(data)

    def test_angle_scale_pointer_must_land_in_section_four(self):
        # This is the error the online partial image caught: treating a
        # section-4 constant as a fixed DOL address passes on one layout only.
        data, text, _, _ = fixture()
        text(m4c.ANGLE_SCALE_PAIR[0], m4c.ANGLE_SCALE_PAIR[2] | 0x8031)
        text(m4c.ANGLE_SCALE_PAIR[1], m4c.ANGLE_SCALE_PAIR[3] | 0xd0e0)
        with self.assertRaises(ValueError):
            verify(data)

    def test_sincos_table_body_change_rejected(self):
        data, _, _, put = fixture()
        put(m4c.DOL_SINCOS + 0x08, 0x546604bc)  # a different bit width
        with self.assertRaises(ValueError):
            verify(data)

    def test_translation_matrix_body_change_rejected(self):
        data, _, _, put = fixture()
        put(m4c.DOL_TRANSLATION_MATRIX + 0x3c, 0xf1040010)  # wrong block slot
        with self.assertRaises(ValueError):
            verify(data)

    def test_local_frame_consumers_and_grid_verify(self):
        data, *_ = fixture()
        result = verify(data)
        self.assertEqual(result["local_frame_consumers_verified"], 2)
        self.assertTrue(result["inverse_transform_callers_traced"])
        self.assertEqual(result["grid_pointer_groups"],
                         [list(range(0x28, 0x60, 4)), list(range(0x7c, 0xb4, 4))])
        # Structure only: nothing says what a cell holds.
        self.assertFalse(result["grid_contents_proven"])
        self.assertFalse(result["collision_semantics_proven"])

    def test_both_consumers_read_the_same_two_matrices(self):
        # The pair is the evidence; if they stopped agreeing, one of the two
        # decodes would be wrong.
        for group in (m4c.LOCAL_FRAME_A, m4c.LOCAL_FRAME_B):
            self.assertEqual(group["current_matrix"][1] & 0xffff, 0x2c)
            self.assertEqual(group["lagged_matrix"][1] & 0xffff, 0x5c)

    def test_lagged_matrix_offset_change_rejected(self):
        data, text, _, _ = fixture()
        text(0x157c8, 0x3871002c)  # read rec+0x2c twice, never rec+0x5c
        with self.assertRaises(ValueError):
            verify(data)

    def test_second_consumer_is_checked_independently(self):
        data, text, _, _ = fixture()
        text(0x164c8, 0x3870002c)
        with self.assertRaises(ValueError):
            verify(data)

    def test_lagged_point_must_use_the_point_inverse(self):
        data, _, call, _ = fixture()
        call(0x157d8, m4c.DOL_INVERSE_DIRECTION)
        with self.assertRaises(ValueError):
            verify(data)

    def test_grid_geometry_offsets_are_cross_checked(self):
        # Word checks fire first for any table edit, so move the constant.
        data, *_ = fixture()
        original = m4c.GRID_ORIGIN
        m4c.GRID_ORIGIN = 0x50
        try:
            with self.assertRaises(ValueError):
                verify(data)
        finally:
            m4c.GRID_ORIGIN = original
        self.assertEqual(verify(data)["local_frame_consumers_verified"], 2)

    def test_consumer_group_base_must_match_the_loader_group(self):
        data, *_ = fixture()
        original = m4c.GRID_GROUP_B
        m4c.GRID_GROUP_B = tuple(range(0x80, 0xb8, 4))
        try:
            with self.assertRaises(ValueError):
                verify(data)
        finally:
            m4c.GRID_GROUP_B = original

    def test_grid_array_length_must_be_width_times_height(self):
        data, text, _, _ = fixture()
        text(0x13f54, 0x80050070)  # height loaded from the width field
        with self.assertRaises(ValueError):
            verify(data)

    def test_flat_cell_index_change_rejected(self):
        data, text, _, _ = fixture()
        text(0x158b8, 0x7f840214)  # add r28,r4,r0 - z counted twice
        with self.assertRaises(ValueError):
            verify(data)

    def test_record_array_precedes_its_group(self):
        self.assertEqual(m4c.RECORD_ARRAY_A + 4, m4c.GRID_GROUP_A[0])
        self.assertEqual(m4c.RECORD_ARRAY_B + 4, m4c.GRID_GROUP_B[0])

    def test_cell_list_entry_size_change_rejected(self):
        data, text, _, _ = fixture()
        text(0x15c04, 0x3a520004)  # advance by 4, not the s16 stride
        with self.assertRaises(ValueError):
            verify(data)

    def test_record_stride_change_rejected(self):
        data, text, _, _ = fixture()
        text(0x159b8, 0x1c000070)  # group A scaled by group B's stride
        with self.assertRaises(ValueError):
            verify(data)

    def test_record_array_offset_is_cross_checked(self):
        data, *_ = fixture()
        original = m4c.RECORD_ARRAY_A
        m4c.RECORD_ARRAY_A = 0x20
        try:
            with self.assertRaises(ValueError):
                verify(data)
        finally:
            m4c.RECORD_ARRAY_A = original

    def test_polygon_test_verifies_and_strides_are_accounted_for(self):
        data, *_ = fixture()
        self.assertTrue(verify(data)["polygon_test_verified"])
        for sides, stride in ((m4c.RECORD_SIDES_A, m4c.RECORD_STRIDE_A),
                              (m4c.RECORD_SIDES_B, m4c.RECORD_STRIDE_B)):
            self.assertEqual(
                m4c.RECORD_PLANE_BYTES + 2 * sides * m4c.VEC3_BYTES, stride)

    def test_plane_constant_offset_change_rejected(self):
        data, text, _, _ = fixture()
        text(0x14fc8, 0xc0470010)  # read the first vertex as the constant
        with self.assertRaises(ValueError):
            verify(data)

    def test_vertex_array_base_change_rejected(self):
        data, text, _, _ = fixture()
        text(0x1505c, 0x3ae7000c)  # start the vertices inside the plane
        with self.assertRaises(ValueError):
            verify(data)

    def test_side_count_must_account_for_the_stride(self):
        data, *_ = fixture()
        original = m4c.RECORD_SIDES_A
        m4c.RECORD_SIDES_A = 5
        try:
            with self.assertRaises(ValueError):
                verify(data)
        finally:
            m4c.RECORD_SIDES_A = original

    def test_cell_lookup_must_call_the_polygon_test(self):
        data, _, call, _ = fixture()
        call(0x159f8, TEXT + 0x14f00)
        with self.assertRaises(ValueError):
            verify(data)

    def test_grid_pointer_group_sizes(self):
        self.assertEqual(len(m4c.GRID_GROUP_A), 14)
        self.assertEqual(len(m4c.GRID_GROUP_B), 14)
        self.assertEqual(len(set(m4c.GRID_POINTERS)), 28)

    def test_inverse_point_translation_subtract_change_rejected(self):
        # Dropping the translation subtract turns the point inverse into the
        # direction inverse; they must stay distinguishable.
        data, _, _, put = fixture()
        put(m4c.DOL_INVERSE_POINT + 0x34, 0xec21502a)  # fadds instead of fsubs
        with self.assertRaises(ValueError):
            verify(data)

    def test_inverse_tail_must_not_look_like_the_forward_tail(self):
        data, _, _, put = fixture()
        put(m4c.DOL_INVERSE_TAIL + 0x04, 0xe0a50008)  # psq_l, as the forward tail does
        with self.assertRaises(ValueError):
            verify(data)

    def test_sites_are_section_relative_not_absolute(self):
        # The same offsets must verify at a different module base, which is the
        # property that distinguishes these checks from hardcoded addresses.
        # Both retail layouts differ only by such a shift.
        first, *_ = fixture()
        second, *_ = fixture(text_base=0x80180000, bss=0x80480000, heap=0x80600000)
        results = []
        for data, expected_text in ((first, TEXT), (second, 0x80180000)):
            image = m4.Image(data, 0x80000000)
            sections = m4.resolve(image)
            self.assertEqual(sections[1][0], expected_text)
            self.assertEqual(m4c.root_reference_sites(image, sections), m4c.ROOT_SITES)
            results.append(m4c.verify(image, sections))
        self.assertEqual(results[0], results[1])


class GridWalkTests(unittest.TestCase):
    """Covers _walk_grid_cells, the only check here that reads heap data."""

    HEAP = 0x80500000

    def build(self, lists, capacity_records=4, width=1, height=1):
        data = bytearray(0x1800000)

        def put(address, value):
            struct.pack_into(">I", data, address - 0x80000000, value)

        def put16(address, value):
            struct.pack_into(">h", data, address - 0x80000000, value)

        source = self.HEAP
        array = self.HEAP + 0x1000
        # The first grid pointer must sit capacity * stride past the array.
        first_grid = array + capacity_records * m4c.RECORD_STRIDE_A
        put(source + m4c.RECORD_ARRAY_A, array)
        put(source + m4c.RECORD_ARRAY_B, self.HEAP + 0x8000)
        put(source + m4c.GRID_GROUP_B[0],
            self.HEAP + 0x8000 + capacity_records * m4c.RECORD_STRIDE_B)
        grid = self.HEAP + 0x20000
        put(source + m4c.GRID_GROUP_A[0], first_grid)
        # Point group A's first slot at a real grid by overwriting after the
        # capacity is fixed: the walker reads the slot, the capacity uses it.
        cell_lists = self.HEAP + 0x30000
        for index, entries in enumerate(lists):
            put(grid + index * 4, cell_lists + index * 0x100)
            for position, value in enumerate(entries):
                put16(cell_lists + index * 0x100 + position * 2, value)
            put16(cell_lists + index * 0x100 + len(entries) * 2, -1)
        return data, source, first_grid, grid

    def walk(self, lists, capacity_records=4, width=1, height=1):
        data, source, first_grid, grid = self.build(lists, capacity_records,
                                                    width, height)
        # Make group A's slot point at the grid while keeping the capacity the
        # walker computes equal to capacity_records.
        image = m4.Image(data, 0x80000000)
        struct.pack_into(">I", data, source + m4c.GRID_GROUP_A[0] - 0x80000000,
                         first_grid)
        struct.pack_into(">I", data, first_grid - 0x80000000, 0)
        for index in range(width * height):
            struct.pack_into(
                ">I", data, first_grid + index * 4 - 0x80000000,
                image.u32(grid + index * 4))
        return m4c._walk_grid_cells(image, source, width, height)

    def test_walks_and_counts_a_terminated_list(self):
        cells, entries, exact, referenced = self.walk([[0, 1, 2, 3]])
        self.assertEqual((cells, entries), (1, 4))
        self.assertEqual(exact[0], True)   # index 3 is the last of 4 records
        self.assertEqual(referenced[0], {0, 1, 2, 3})

    def test_unreferenced_trailing_record_is_reported_not_rejected(self):
        # Course 41 behaves this way for group A; it is an observation, not an
        # invariant, so the walk must still succeed.
        cells, entries, exact, referenced = self.walk([[0, 1]])
        self.assertEqual((cells, entries), (1, 2))
        self.assertEqual(exact[0], False)
        self.assertEqual(referenced[0], {0, 1})

    def test_index_beyond_the_array_is_rejected(self):
        with self.assertRaises(ValueError):
            self.walk([[0, 4]])          # only 4 records exist, so 4 is past the end

    def test_unterminated_list_is_rejected(self):
        with self.assertRaises(ValueError):
            self.walk([[0] * (m4c.GRID_LIST_LIMIT + 8)])

    def test_null_cells_are_skipped(self):
        cells, entries, _, referenced = self.walk([[]], width=2, height=1)
        self.assertEqual((cells, entries), (1, 0))
        self.assertEqual(referenced[0], set())


class RecordGeometryTests(unittest.TestCase):
    """Covers _check_record_geometry, the corpus half of the polygon reading."""

    HEAP = 0x80600000

    def geometry(self, records, referenced=(0,), sides=None):
        """Build one group-A array of `records` and check it.

        Each record is (constant, normal, vertices). Group B is given a single
        well-formed record so only group A is under test.
        """
        sides = m4c.RECORD_SIDES_A if sides is None else sides
        data = bytearray(0x1800000)
        source, array_a, array_b = self.HEAP, self.HEAP + 0x1000, self.HEAP + 0x9000

        def put(address, value):
            struct.pack_into(">I", data, address - 0x80000000, value)

        def putf(address, value):
            struct.pack_into(">f", data, address - 0x80000000, value)

        put(source + m4c.RECORD_ARRAY_A, array_a)
        put(source + m4c.GRID_GROUP_A[0], array_a + len(records) * m4c.RECORD_STRIDE_A)
        put(source + m4c.RECORD_ARRAY_B, array_b)
        put(source + m4c.GRID_GROUP_B[0], array_b + m4c.RECORD_STRIDE_B)
        for index, (constant, normal, vertices) in enumerate(records):
            record = array_a + index * m4c.RECORD_STRIDE_A
            putf(record, constant)
            for axis in range(3):
                putf(record + 4 + axis * 4, normal[axis])
            for side, vertex in enumerate(vertices):
                for axis in range(3):
                    putf(record + m4c.RECORD_VERTEX_BASE
                         + side * m4c.VEC3_BYTES + axis * 4, vertex[axis])
        # Group B: the z = 0 plane with four vertices on it.
        putf(array_b + 4 + 8, 1.0)
        for side, corner in enumerate(((0, 0, 0), (1, 0, 0), (1, 1, 0), (0, 1, 0))):
            for axis in range(3):
                putf(array_b + m4c.RECORD_VERTEX_BASE + side * m4c.VEC3_BYTES
                     + axis * 4, corner[axis])
        image = m4.Image(data, 0x80000000)
        return m4c._check_record_geometry(image, source, [set(referenced), {0}])

    # A unit normal along +z with three vertices on the z = 5 plane.
    FLAT = (-5.0, (0.0, 0.0, 1.0), ((0, 0, 5), (10, 0, 5), (0, 10, 5)))

    def test_a_well_formed_record_passes(self):
        result = self.geometry([self.FLAT])
        self.assertEqual(result["records_checked"], 2)   # group A plus group B
        self.assertLess(result["worst_vertex_plane_distance"], 1e-6)

    def test_vertex_extent_is_reported(self):
        result = self.geometry([self.FLAT])
        low, high = result["vertex_extent"]
        self.assertEqual(low[2], 0.0)    # group B's quad sits on z = 0
        self.assertEqual(high[2], 5.0)   # group A's triangle on z = 5
        self.assertEqual(high[0], 10.0)

    def test_non_unit_normal_is_rejected(self):
        scaled = (-10.0, (0.0, 0.0, 2.0), self.FLAT[2])
        with self.assertRaises(ValueError):
            self.geometry([scaled])

    def test_vertex_off_the_plane_is_rejected(self):
        moved = (self.FLAT[0], self.FLAT[1], ((0, 0, 5), (10, 0, 5), (0, 10, 6)))
        with self.assertRaises(ValueError):
            self.geometry([moved])

    def test_unreferenced_degenerate_record_is_reported_not_rejected(self):
        # Course 41's five trailing group-A slots behave this way.
        blank = (0.0, (0.0, 0.0, 0.0), ((0, 0, 0),) * 3)
        result = self.geometry([self.FLAT, blank], referenced=(0,))
        self.assertEqual(result["unreferenced_degenerate_records"], 1)
        self.assertEqual(result["records_checked"], 2)

    def test_referenced_degenerate_record_is_rejected(self):
        blank = (0.0, (0.0, 0.0, 0.0), ((0, 0, 0),) * 3)
        with self.assertRaises(ValueError):
            self.geometry([self.FLAT, blank], referenced=(0, 1))


if __name__ == "__main__":
    unittest.main()
