#!/usr/bin/env python3
"""Read-only verifier for the COLI runtime-record array's sizing/publish site
and one indexed consumer; never collision semantics and never race acceptance.

`m4_evidence.py` proves that the stage loader copies from a `0x4b0`-stride
source record into a `0xa0`-stride runtime record whose array root is
BSS+`0x3be4`. This module covers two further instruction groups:

* the sizing-and-publish site, which reads the record count from the loaded
  COLI at +`0x18`, multiplies it by the `0xa0` runtime stride, calls the
  allocator at text+`0x45d0` -- identified from the string it reports on a zero
  size, not from a symbol map -- and stores the returned pointer into the array
  root;
* an indexed consumer outside the initializer, which forms
  `root_value + index * 0xa0` and passes element+`0x2c` to a call;
* the initializer field map, the second pass that writes +`0x8c`, and the
  `stcoli.c` translation-unit reference; and
* the per-element update pass at text+`0x07a6b4`, which evaluates six animation
  channels into the record's angle and position fields and rebuilds both `0x30`
  matrices from them. It is gated on a channel-table pointer that is null in all
  37 retail courses, so it never runs there; two authored-animation
  differentials ran it deliberately. See working notes "m4-animated-transform".

Every address is resolved from the running module's section table, so the
checks hold on both observed REL layouts. Field meanings stay opaque: this
says who sizes, publishes, and indexes the array, not what the records mean.
The consumer's own call target lies outside this module and is unidentified.
"""
import argparse
import hashlib
import importlib.util
import json
import math
import struct
from pathlib import Path

_spec = importlib.util.spec_from_file_location(
    "m4_evidence", Path(__file__).with_name("m4_evidence.py"))
assert _spec is not None and _spec.loader is not None
m4 = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(m4)

COLI_ROOT = 0x3be0
RUNTIME_ROOT = 0x3be4
RUNTIME_STRIDE = 0xa0
COUNT_FIELD = 0x18
SOURCE_FIELD = 0x1c
GRID_LIST_LIMIT = 4096
# Observed worst case across all 37 courses: 1.0e-7 and 1.4e-6.
GEOMETRY_TOLERANCE = 1e-5
DEGENERATE_NORMAL = 1e-6
PAIRED_VECTOR_TOLERANCE = 1e-5

# D-form primary opcodes (bits 0..5), not top-byte values.
DFORM = {14, 32, 33, 34, 35, 36, 37, 38, 39, 40, 41, 44, 45, 48, 50, 52, 54}
LIS = 15

# Section-1 offsets of every instruction pair that materializes the runtime
# array root. Verified identical in all 37 course dumps.
ROOT_SITES = ((0x014afc, 0x014b04), (0x014b28, 0x014b30), (0x014ce8, 0x014cf0),
              (0x014d18, 0x014d28), (0x0157a0, 0x0157a4), (0x01612c, 0x016130),
              (0x0164a0, 0x0164a4), (0x078f00, 0x078f10), (0x079828, 0x079830),
              (0x07a6d4, 0x07a6dc), (0x07a9c4, 0x07a9e8), (0x07ae7c, 0x07ae80))

# The known initializer site, already covered by m4_evidence.py.
INITIALIZER_SITE = (0x07ae7c, 0x07ae80)

SIZE_PUBLISH = {
    "count_load": (0x14aec, 0x80040018),   # lwz r0,0x18(r4)
    "size_mul": (0x14af4, 0x1c8000a0),     # mulli r4,r0,0xa0
    "publish": (0x14b10, 0x90660000),      # stw r3,0(r6)
    "root_deref": (0x14b14, 0x80a50000),   # lwz r5,0(r5)
    "count_reload": (0x14b18, 0x80050018),  # lwz r0,0x18(r5)
    "size_mul_again": (0x14b1c, 0x1ca000a0),  # mulli r5,r0,0xa0
}
SIZE_PUBLISH_PAIRS = (
    # lis r4 / addi r6,r4,lo -> runtime array root
    (0x14afc, 0x14b04, 0x3c800000, 0x38c40000, RUNTIME_ROOT),
    # lis r5 / addi r5,r5,lo -> loaded COLI root
    (0x14b00, 0x14b0c, 0x3ca00000, 0x38a50000, COLI_ROOT),
)

INDEXED_CONSUMER = {
    "index_mul": (0x16134, 0x1c1800a0),   # mulli r0,r24,0xa0
    "root_deref": (0x16138, 0x80630000),  # lwz r3,0(r3)
    "element_add": (0x1613c, 0x7dc30214),  # add r14,r3,r0
    "field_addi": (0x16140, 0x386e002c),  # addi r3,r14,0x2c
}
INDEXED_CONSUMER_PAIRS = (
    (0x1612c, 0x16130, 0x3c600000, 0x38630000, RUNTIME_ROOT),
)


# Fixed DOL routines (the DOL is not relocated, so these are absolute).
DOL_MEMSET = 0x80008bec
DOL_MATRIX_IDENTITY = 0x8006d758   # writes the current 0x30 matrix block as identity
DOL_MATRIX_BLOCK_LOAD = 0x8006db74  # copies the current block out to r3
DOL_MATRIX_BLOCK_STORE = 0x8006dbac  # copies r3 into the current block
DOL_MATRIX_OP = 0x8006e0c8          # T' = T - M*v on the current block
DOL_VEC_TRANSFORM = 0x8006e1b0      # r4 = block * vec3 at r3 (tail at 0x8006e204)
DOL_VEC_TRANSFORM_TAIL = 0x8006e204
MATRIX_BLOCK = 0xe0000000           # Gekko locked-cache staging address
MATRIX_BYTES = 0x30

# Matrix helpers used by the per-element update pass. Behaviour decoded from
# retail bytes and confirmed causally by the two authored-animation runs; no
# symbol map names any of these.
DOL_TRANSLATION_MATRIX = 0x8006d7dc  # block := identity 3x3 with T = vec3 at r3
DOL_ROT_X = 0x8006e324               # block := block * Rx(binary angle in r3)
DOL_ROT_Y = 0x8006e398               # block := block * Ry(binary angle in r3)
DOL_ROT_Z = 0x8006e424               # block := block * Rz(binary angle in r3)
DOL_SINCOS = 0x8006d1c4              # s16 binary angle -> f1 = sin, f2 = cos
# The inverse pair, decoded but with no traced caller yet: both multiply by the
# TRANSPOSE of the block's 3x3, which is the inverse rotation for a rigid
# matrix. text+0x015578 and text+0x0163bc call them with stack buffers after
# loading both per-element matrices; those two functions are not traced.
DOL_INVERSE_POINT = 0x8006e250       # r4 = transpose(M) * (vec3 at r3 - T)
DOL_INVERSE_DIRECTION = 0x8006e2b0   # r4 = transpose(M) * vec3 at r3
DOL_INVERSE_TAIL = 0x8006e2d8        # the shared transpose-multiply tail
DOL_SINCOS_TABLE = 0x80132820        # quarter-turn table, 16384 entries + 1

# Degrees -> 16-bit binary angle, and frames -> seconds. These live in REL
# section 4, not the DOL, so they move with the layout: the address is resolved
# from the update pass's own lis/lfs pair and then required to land on a fixed
# section-4 offset. The online image reads a different absolute address here.
ANGLE_SCALE_SECTION = 4
ANGLE_SCALE_OFFSET = 0x3330
ANGLE_SCALE_PAIR = (0x7a798, 0x7a79c, 0x3c600000, 0xc0030000)
ANGLE_SCALE = 65536.0 / 360.0  # stored as the nearest f32
TIME_DIVISOR_OFFSET = 0x332c
TIME_DIVISOR_PAIR = (0x7a768, 0x7a770, 0x3c600000, 0xc0030000)
TIME_DIVISOR = 60.0

# The DOL routines' own bodies, so the behaviour above is checked, not asserted.
# psq_l/psq_st pairs cover 0x30 bytes as six 8-byte float pairs.
DOL_BODIES = {
    DOL_MATRIX_BLOCK_LOAD: ((0x00, 0x3c80e000),   # lis r4,0xe000
                            (0x04, 0xe0040000),   # psq_l  f0,0(r4)
                            (0x1c, 0xf0030000),   # psq_st f0,0(r3)
                            (0x34, 0x4e800020)),  # blr
    DOL_MATRIX_BLOCK_STORE: ((0x00, 0x3c80e000),  # lis r4,0xe000
                             (0x04, 0xe0030000),  # psq_l  f0,0(r3)
                             (0x1c, 0xf0040000),  # psq_st f0,0(r4)
                             (0x34, 0x4e800020)),  # blr
    DOL_MATRIX_IDENTITY: ((0x00, 0x3c60e000),     # lis r3,0xe000
                          (0x10, 0xf0430000),     # psq_st f2,0(r3)
                          (0x28, 0x4e800020)),    # blr
    # T' = T - M*v: negate, multiply-accumulate against the rows, and store
    # only the three translation-column singles.
    DOL_VEC_TRANSFORM: ((0x00, 0x3ca0e000),       # lis r5,0xe000
                        (0x04, 0xe0230000),       # psq_l f1,0(r3)
                        (0x0c, 0x48000048)),      # b to the shared tail
    DOL_VEC_TRANSFORM_TAIL: ((0x00, 0xe0850000),  # psq_l f4,0(r5) - block row 0
                             (0x34, 0xd0840000),  # stfs f4,0(r4)
                             (0x3c, 0xd0c40004)),  # stfs f6,4(r4)
    DOL_MATRIX_OP: ((0x00, 0x3c80e000),           # lis r4,0xe000
                    (0x20, 0x10200850),           # ps_neg f1,f1
                    (0x5c, 0xd084000c),           # stfs f4,0x0c(r4)
                    (0x64, 0xd0c4001c),           # stfs f6,0x1c(r4)
                    (0x6c, 0xd104002c),           # stfs f8,0x2c(r4)
                    (0x70, 0x4e800020)),          # blr
    # block := identity 3x3 with the vec3 at r3 as the translation column.
    DOL_TRANSLATION_MATRIX: ((0x00, 0x3c80e000), (0x04, 0xe0230000),
                             (0x0c, 0xc0630008), (0x38, 0xf0840020),
                             (0x3c, 0xf1040008), (0x40, 0xf1240018),
                             (0x44, 0xf1440028), (0x48, 0xf0a40010),
                             (0x4c, 0xf0c40000), (0x50, 0x4e800020)),
    # Each rotation calls the sin/cos table, then mixes one pair of matrix
    # columns: X mixes columns 1 and 2, Y columns 0 and 2, Z columns 0 and 1.
    DOL_ROT_X: ((0x00, 0x7c8802a6), (0x04, 0x4bffee9d), (0x14, 0xe0640004),
                (0x40, 0xd0c40004), (0x5c, 0xd0c40008), (0x70, 0x4e800020)),
    DOL_ROT_Y: ((0x00, 0x7c8802a6), (0x04, 0x4bffee29), (0x14, 0xc0640000),
                (0x18, 0xc0c40008), (0x58, 0xd0c40008), (0x74, 0xd0c40000),
                (0x88, 0x4e800020)),
    DOL_ROT_Z: ((0x00, 0x7c8802a6), (0x04, 0x4bffed9d), (0x14, 0xe0640000),
                (0x40, 0xd0c40000), (0x5c, 0xd0c40004), (0x70, 0x4e800020)),
    # s16 binary angle -> sin/cos: the low 14 bits index a quarter-turn table
    # and the top two bits pick the quadrant, so 65536 is one full turn.
    DOL_SINCOS: ((0x00, 0x4cc63242), (0x04, 0x54688002), (0x08, 0x546604be),
                 (0x18, 0x20c64000), (0x1c, 0x20e64000), (0x20, 0x3d008013),
                 (0x28, 0x61082820), (0x30, 0x7c28342e), (0x34, 0x7c483c2e),
                 (0x48, 0x4d860020)),
    # Subtracts the translation column (block+0x0c/0x1c/0x2c) before the shared
    # tail, so it inverts a full rigid transform rather than a rotation.
    DOL_INVERSE_POINT: ((0x00, 0xc0230000), (0x0c, 0x48000014), (0x20, 0x3ca0e000),
                        (0x24, 0x4c421182), (0x28, 0xc145000c), (0x2c, 0xc165001c),
                        (0x30, 0xc185002c), (0x34, 0xec215028), (0x38, 0xec425828),
                        (0x3c, 0xec636028), (0x40, 0x48000048)),
    DOL_INVERSE_DIRECTION: ((0x00, 0xc0230000), (0x04, 0xc0430004),
                            (0x08, 0xc0630008), (0x0c, 0x48000014),
                            (0x20, 0x3ca0e000), (0x24, 0x4c421182)),
    # Pairs each vector component with a whole matrix ROW, so the accumulated
    # result is transpose(M)*v, not M*v as in the 0x8006e204 tail.
    DOL_INVERSE_TAIL: ((0x00, 0xe0850000), (0x04, 0xc0a50008), (0x08, 0x10840072),
                       (0x18, 0x108620ba), (0x20, 0xeca728ba), (0x28, 0x41820010),
                       (0x2c, 0x108820fa), (0x30, 0xeca928fa), (0x38, 0x108820fe),
                       (0x3c, 0xeca928fe), (0x40, 0xf0840000), (0x44, 0xd0a40008),
                       (0x48, 0x4e800020)),
}


# The source record's spatial grid. Offsets are structural only: an origin, a
# cell size, a pair of dimensions, and two groups of 14 pointers each reaching
# an array of width*height entries. No name is assigned to what the grid holds.
GRID_ORIGIN = 0x60      # two f32, the x and z of the grid's corner
GRID_STEP = 0x68        # two f32, the x and z cell size
GRID_WIDTH = 0x70
GRID_HEIGHT = 0x74
GRID_GROUP_A = tuple(range(0x28, 0x60, 4))   # 14 pointers
GRID_GROUP_B = tuple(range(0x7c, 0xb4, 4))   # 14 pointers
GRID_POINTERS = GRID_GROUP_A + GRID_GROUP_B
# Each group indexes the record array that sits immediately before it, whose
# element size the consumer supplies as a literal. Contents stay unknown.
RECORD_ARRAY_A, RECORD_STRIDE_A = 0x24, 0x58
RECORD_ARRAY_B, RECORD_STRIDE_B = 0x78, 0x70
# A record is a plane, then N vertices, then N per-vertex vectors, all vec3.
# N is 3 for group A and 4 for group B, and both strides are exactly accounted
# for with nothing left over. What the polygons represent is not decided here.
RECORD_PLANE_BYTES = 0x10
RECORD_VERTEX_BASE = 0x10
RECORD_SIDES_A, RECORD_SIDES_B = 3, 4
VEC3_BYTES = 12

# The segment-versus-record test at text+0x014f18. It intersects the segment
# with the record's plane, then tests the intersection point against each
# vertex with that vertex's paired vector. r7 is the record, r27 the segment
# end, r29 the delta, r30 the caller's output, r31 the side count, f1 a radius
# the caller supplies (squared at text+0x0150fc).
POLYGON_TEST = {
    "normal_x": (0x14f50, 0xc0470004),      # lfs f2,0x04(r7)
    "normal_y": (0x14f5c, 0xc0870008),      # lfs f4,0x08(r7)
    "normal_z": (0x14f6c, 0xc067000c),      # lfs f3,0x0c(r7)
    "denom_mul": (0x14f64, 0xecc20032),     # \ denominator = dot(normal, delta)
    "denom_madd_y": (0x14f7c, 0xecc4303a),  # |
    "denom_madd_z": (0x14f88, 0xecc330ba),  # /
    "plane_constant": (0x14fc8, 0xc0470000),  # lfs f2,0x00(r7)
    "plane_add": (0x14fd4, 0xec47102a),     # dot(normal, point) + constant
    "parameter": (0x14fd8, 0xec623024),     # fdivs f3,f2,f6 - the segment parameter
    "vertex_base": (0x1505c, 0x3ae70010),   # addi r23,r7,0x10
    "vertex_bytes": (0x150f0, 0x1c1f000c),  # mulli r0,r31,12 - sides * vec3
    "vertex_array": (0x150f4, 0x38a70010),  # addi r5,r7,0x10
    "radius_square": (0x150fc, 0xef810072),  # fmuls f28,f1,f1
    "edge_array": (0x15118, 0x7ec50214),    # add r22,r5,r0 - vertices + sides*12
    "vertex_load": (0x1512c, 0xe0570000),   # psq_l f2,0(r23)
    "vertex_sub": (0x15138, 0x10631028),    # ps_sub f3,f3,f2 - point - vertex
    "edge_dot_x": (0x1515c, 0xec810032),    # \ dot(point - vertex, paired vector)
    "edge_dot_y": (0x15168, 0xc0160008),    # |
    "edge_dot_z": (0x15170, 0xec82203a),    # /
    "edge_sign": (0x15174, 0xfc04e840),     # fcmpo f4,f29 - against zero
}

# A grid cell holds a pointer to a list of s16 indices ending at the first
# negative entry; each index selects one record from the group's array.
POLYGON_TEST_ENTRY = 0x14f18
CELL_LOOKUP = {
    "layer_scale": (0x15978, 0x5403103a),   # slwi r3,r0,2   - layer * 4
    "cell_scale": (0x1597c, 0x5780103a),    # slwi r0,r28,2  - cell * 4
    "grid_select": (0x15980, 0x7c73182e),   # lwzx r3,r19,r3 - the layer's grid
    "cell_load": (0x15984, 0x7e43002e),     # lwzx r18,r3,r0 - the cell's list
    "cell_null": (0x15988, 0x28120000),     # cmplwi r18,0
    "group_select": (0x15994, 0x2c140004),  # cmpwi r20,4
    "b_array": (0x159a0, 0x807b0078),       # lwz r3,0x78(r27)
    "b_stride": (0x159a4, 0x1c000070),      # mulli r0,r0,0x70
    "a_index": (0x159b0, 0xa8120000),       # lha r0,0(r18)
    "a_array": (0x159b4, 0x807b0024),       # lwz r3,0x24(r27)
    "a_stride": (0x159b8, 0x1c000058),      # mulli r0,r0,0x58
    "list_advance": (0x15c04, 0x3a520002),  # addi r18,r18,2 - s16 entries
    "list_load": (0x15c08, 0xa8120000),
    "list_end": (0x15c0c, 0x2c000000),      # cmpwi r0,0 - negative terminates
}

# Two consumers with the same shape: resolve an element of the runtime array,
# set the matrix block from rec+0x2c, inverse-transform a point in place, then
# do it again from rec+0x5c for a second point. They differ only in register
# and stack slot allocation, which is why both are checked.
LOCAL_FRAME_A = {
    "element_add": (0x157a8, 0x7e207214),       # add r17,r0,r14
    "current_matrix": (0x157ac, 0x3871002c),    # addi r3,r17,0x2c
    "point_arg": (0x157b4, 0x38610090),         # addi r3,r1,0x90
    "lagged_matrix": (0x157c8, 0x3871005c),     # addi r3,r17,0x5c
    "lagged_point_arg": (0x157d0, 0x38610084),  # addi r3,r1,0x84
    "grid_point_x": (0x157dc, 0xc0410084),      # lfs f2,0x84(r1)
    "grid_origin_x": (0x157e0, 0xc03b0060),     # lfs f1,0x60(r27)
    "grid_step_x": (0x157e4, 0xc01b0068),       # lfs f0,0x68(r27)
    "grid_offset_x": (0x157e8, 0xec220828),     # fsubs f1,f2,f1
    "grid_point_z": (0x157ec, 0xc041008c),      # lfs f2,0x8c(r1)
    "grid_divide_x": (0x157f0, 0xec010024),     # fdivs f0,f1,f0
    "floor_mode_hi": (0x157f4, 0xffc0004c),     # \ round toward -inf, so the
    "floor_mode_lo": (0x157f8, 0xffe0004c),     # / conversion below is a floor
    "floor_x": (0x157fc, 0xfc00001c),           # fctiw f0,f0
    "grid_origin_z": (0x15808, 0xc03b0064),     # lfs f1,0x64(r27)
    "grid_step_z": (0x15810, 0xc01b006c),       # lfs f0,0x6c(r27)
    "grid_offset_z": (0x15814, 0xec220828),
}
LOCAL_FRAME_B = {
    "element_add": (0x164a8, 0x7e00b214),       # add r16,r0,r22
    "current_matrix": (0x164ac, 0x3870002c),
    "point_arg": (0x164b4, 0x38610054),
    "lagged_matrix": (0x164c8, 0x3870005c),
    "lagged_point_arg": (0x164d0, 0x38610048),
}
LOCAL_FRAME_A_CALLS = ((0x157b0, DOL_MATRIX_BLOCK_STORE), (0x157bc, DOL_INVERSE_POINT),
                       (0x157c4, DOL_INVERSE_DIRECTION),
                       (0x157cc, DOL_MATRIX_BLOCK_STORE), (0x157d8, DOL_INVERSE_POINT))
LOCAL_FRAME_B_CALLS = ((0x164b0, DOL_MATRIX_BLOCK_STORE), (0x164bc, DOL_INVERSE_POINT),
                       (0x164c4, DOL_INVERSE_DIRECTION),
                       (0x164cc, DOL_MATRIX_BLOCK_STORE), (0x164d8, DOL_INVERSE_POINT))

# Bounds-checked 2D cell lookup: 0 <= x < width, 0 <= z < height, flat index
# z * width + x, selecting one of the two pointer groups.
GRID_INDEX = {
    "width_load": (0x15884, 0x807b0070),     # lwz r3,0x70(r27)
    "width_cmp": (0x15888, 0x7c051800),      # cmpw r5,r3
    "height_load": (0x158a0, 0x801b0074),    # lwz r0,0x74(r27)
    "height_cmp": (0x158a4, 0x7c040000),     # cmpw r4,r0
    "flat_mul": (0x158b4, 0x7c0419d6),       # mullw r0,r4,r3   z * width
    "flat_add": (0x158b8, 0x7f850214),       # add r28,r5,r0    + x
    "group_a_base": (0x158e0, 0x3a7b0028),   # addi r19,r27,0x28
    "group_b_base": (0x158d0, 0x3a7b007c),   # addi r19,r27,0x7c
}

# The loader relocates both pointer groups with a ctr = 7 loop stepping the
# base by 8, and every entry of each width*height array they reach. This is
# what makes the direct-store field list an incomplete relocation inventory.
GRID_FIXUP = {
    "loop_a_count": (0x13ef4, 0x38000007),   # li r0,7
    "loop_a_base": (0x13ef8, 0x7ca82b78),    # mr r8,r5
    "loop_a_ptr": (0x13f04, 0x81280028),     # lwz r9,0x28(r8)
    "loop_a_store": (0x13f24, 0x90080028),
    "cell_store": (0x13f44, 0x90090000),     # stw r0,0(r9) - relocate one cell
    "width": (0x13f50, 0x80c50070),
    "height": (0x13f54, 0x80050074),
    "cells_mul": (0x13f58, 0x7c0601d6),      # mullw r0,r6,r0 - width * height
    "loop_a_step": (0x13fc4, 0x39080008),    # addi r8,r8,8
    "loop_b_count": (0x13fec, 0x38000007),
    "loop_b_base": (0x13ff0, 0x7ca82b78),
    "loop_b_ptr": (0x13ffc, 0x8128007c),     # lwz r9,0x7c(r8)
    "loop_b_store": (0x1401c, 0x9008007c),
    "loop_b_step": (0x140bc, 0x39080008),
}

# The per-element update pass at text+0x07a6b4. It is gated on the channel-table
# pointer at src+0x14, which is null in all 37 retail courses, so the body is
# dead in retail; both authored-animation differentials ran it deliberately.
# Source register r29, record register r30, channel table r27.
UPDATE_PASS = {
    "src_array": (0x7a6e8, 0x83a3001c),          # lwz r29,0x1c(r3)
    "channels_load": (0x7a6f0, 0x837d0014),      # lwz r27,0x14(r29)
    "channels_guard": (0x7a6f4, 0x281b0000),     # cmplwi r27,0 - skip element
    "flags_load": (0x7a6fc, 0xa01d0012),         # lhz r0,0x12(r29)
    "flags_bit0": (0x7a708, 0x540007ff),         # clrlwi. r0,r0,31
    "wrap_hi": (0x7a710, 0xc01d010c),            # lfs f0,0x10c(r29)
    "wrap_lo": (0x7a718, 0xc05d0108),            # lfs f2,0x108(r29)
    "wrap_sub": (0x7a71c, 0xec601028),           # fsubs f3,f0,f2 - range length
    "angle0_guard": (0x7a76c, 0x801b0004),       # lwz r0,0x04(r27)
    "angle0_prev_load": (0x7a780, 0xa81e0020),   # lha r0,0x20(r30)
    "angle0_prev_store": (0x7a788, 0xb01e0026),  # sth r0,0x26(r30)
    "angle0_count": (0x7a78c, 0x807b0000),       # lwz r3,0x00(r27)
    "angle0_keys": (0x7a790, 0x809b0004),        # lwz r4,0x04(r27)
    "angle0_quantize": (0x7a7a0, 0xec000072),    # fmuls f0,f0,f1 - degrees * scale
    "angle0_trunc": (0x7a7a4, 0xfc00001e),       # fctiwz f0,f0
    "angle0_store": (0x7a7b0, 0xb01e0020),       # sth r0,0x20(r30)
    "angle1_guard": (0x7a7b4, 0x801b000c),
    "angle1_prev_store": (0x7a7c8, 0xb01e0028),
    "angle1_store": (0x7a7f0, 0xb01e0022),
    "angle2_guard": (0x7a7f4, 0x801b0014),
    "angle2_prev_store": (0x7a808, 0xb01e002a),
    "angle2_store": (0x7a830, 0xb01e0024),
    "float0_guard": (0x7a834, 0x801b001c),
    "float0_prev_load": (0x7a840, 0xc05e0008),   # lfs f2,0x08(r30)
    "float0_origin": (0x7a848, 0xc01d0018),      # lfs f0,0x18(r29)
    "float0_prev_store": (0x7a850, 0xd01e0014),  # stfs f0,0x14(r30)
    "float0_count": (0x7a854, 0x807b0018),
    "float0_keys": (0x7a858, 0x809b001c),
    "float0_store": (0x7a860, 0xd03e0008),       # stfs f1,0x08(r30)
    "float1_guard": (0x7a864, 0x801b0024),
    "float1_prev_store": (0x7a880, 0xd01e0018),
    "float1_store": (0x7a890, 0xd03e000c),
    "float2_guard": (0x7a894, 0x801b002c),
    "float2_prev_store": (0x7a8b0, 0xd01e001c),
    "float2_store": (0x7a8c0, 0xd03e0010),
    # current transform -> rec+0x2c
    "cur_translation": (0x7a8c4, 0x387e0008),    # addi r3,r30,0x08
    "cur_rot_z": (0x7a8cc, 0xa87e0024),          # lha r3,0x24(r30)
    "cur_rot_y": (0x7a8d4, 0xa87e0022),          # lha r3,0x22(r30)
    "cur_rot_x_bias": (0x7a8dc, 0xa87d000c),     # lha r3,0x0c(r29)
    "cur_rot_x_angle": (0x7a8e0, 0xa81e0020),    # lha r0,0x20(r30)
    "cur_rot_x_sub": (0x7a8e4, 0x7c030050),      # sub r0,r0,r3
    "cur_unbias_y": (0x7a8f0, 0xa81d000e),       # lha r0,0x0e(r29)
    "cur_unbias_y_neg": (0x7a8f4, 0x7c0000d0),   # neg r0,r0
    "cur_unbias_z": (0x7a900, 0xa81d0010),       # lha r0,0x10(r29)
    "cur_op_arg": (0x7a910, 0x7fa3eb78),         # mr r3,r29 - T -= M*src+0x00
    "cur_matrix_dest": (0x7a918, 0x387e002c),    # addi r3,r30,0x2c
    # lagged transform -> rec+0x5c
    "prev_translation": (0x7a920, 0x387e0014),   # addi r3,r30,0x14
    "prev_rot_z": (0x7a928, 0xa87e002a),
    "prev_rot_y": (0x7a930, 0xa87e0028),
    "prev_rot_x_bias": (0x7a938, 0xa87d000c),
    "prev_rot_x_angle": (0x7a93c, 0xa81e0026),
    "prev_op_arg": (0x7a96c, 0x7fa3eb78),
    "prev_matrix_dest": (0x7a974, 0x387e005c),   # addi r3,r30,0x5c
    "rec_advance": (0x7a980, 0x3bde00a0),
    "src_advance": (0x7a984, 0x3bbd04b0),
}
UPDATE_PASS_CALLS = (
    (0x7a8c8, DOL_TRANSLATION_MATRIX), (0x7a8d0, DOL_ROT_Z), (0x7a8d8, DOL_ROT_Y),
    (0x7a8ec, DOL_ROT_X), (0x7a8fc, DOL_ROT_Y), (0x7a90c, DOL_ROT_Z),
    (0x7a914, DOL_MATRIX_OP), (0x7a91c, DOL_MATRIX_BLOCK_LOAD),
    (0x7a924, DOL_TRANSLATION_MATRIX), (0x7a92c, DOL_ROT_Z), (0x7a934, DOL_ROT_Y),
    (0x7a948, DOL_ROT_X), (0x7a958, DOL_ROT_Y), (0x7a968, DOL_ROT_Z),
    (0x7a970, DOL_MATRIX_OP), (0x7a978, DOL_MATRIX_BLOCK_LOAD),
)

# The keyframe evaluator. The thunk pins r5 = 0 (value, not derivative); the
# entry returns keyframes[0]+0x08 verbatim when the count is below 2, which is
# the path both authored-animation runs used.
EVALUATOR_THUNK = 0x9e14c
EVALUATOR = 0x9dda8
KEYFRAME_STRIDE = 20
EVALUATOR_FIELDS = {
    "thunk_mode": (0x9e154, 0x38a00000),      # li r5,0
    "count_cmp": (0x9dda8, 0x2c030002),       # cmpwi r3,2
    "count_lt2": (0x9ddb4, 0x41800014),       # bt 0 -> the short path
    "mode_cmp": (0x9ddc8, 0x2c050000),        # cmpwi r5,0
    "mode_zero": (0x9ddcc, 0x4182000c),
    "first_value": (0x9ddd8, 0xc0240008),     # lfs f1,0x08(r4)
    "first_return": (0x9dddc, 0x4e800020),
    "key_stride": (0x9dde0, 0x1c030014),      # mulli r0,r3,20
}
UPDATE_PASS_REL_CALLS = ((0x7a794, EVALUATOR_THUNK), (0x7a7d4, EVALUATOR_THUNK),
                         (0x7a814, EVALUATOR_THUNK), (0x7a85c, EVALUATOR_THUNK),
                         (0x7a88c, EVALUATOR_THUNK), (0x7a8bc, EVALUATOR_THUNK),
                         (0x9e15c, EVALUATOR))

# The loader's fixup loop relocates src+0x14 and then, through it, exactly the
# six channel-table pointers. That list is independent evidence for the table's
# six {u32 count, keyframes*} pairs, which the update pass reads at the same
# offsets.
CHANNEL_POINTER_OFFSETS = (0x04, 0x0c, 0x14, 0x1c, 0x24, 0x2c)
FIXUP = {
    "channels_load": (0x13e2c, 0x80050014),    # lwz r0,0x14(r5)
    "channels_store": (0x13e44, 0x90050014),   # stw r0,0x14(r5) - relocated
    "channels_reload": (0x13e48, 0x80c50014),  # lwz r6,0x14(r5)
    "key0_store": (0x13e5c, 0x90060004),       # stw r0,0x04(r6)
    "key1_store": (0x13e74, 0x9006000c),
    "key2_store": (0x13e8c, 0x90060014),
    "key3_store": (0x13ea4, 0x9006001c),
    "key4_store": (0x13ebc, 0x90060024),
    "key5_store": (0x13ed4, 0x9006002c),
    "src_advance": (0x1420c, 0x38a504b0),      # addi r5,r5,0x4b0
}

# The initializer loop's field map. Source register r25, record register r27.
INITIALIZER_FIELDS = {
    "save_9c": (0x7ae98, 0x831b009c),      # lwz r24,0x9c(r27)
    "memset_size": (0x7aea4, 0x38a000a0),  # li r5,0xa0
    "restore_9c": (0x7aeac, 0x931b009c),   # stw r24,0x9c(r27)
    "copy0_load": (0x7aeb0, 0xc0190000),   # lfs f0,0(r25)
    "copy0_store": (0x7aeb4, 0xd01b0008),  # stfs f0,8(r27)
    "copy1_load": (0x7aeb8, 0xc0190004),
    "copy1_store": (0x7aebc, 0xd01b000c),
    "copy2_load": (0x7aec0, 0xc0190008),
    "copy2_store": (0x7aec4, 0xd01b0010),
    "diff0_a": (0x7aec8, 0xc0390000),      # lfs f1,0(r25)
    "diff0_b": (0x7aecc, 0xc0190018),      # lfs f0,0x18(r25)
    "diff0_sub": (0x7aed0, 0xec010028),    # fsubs f0,f1,f0 (xo=20)
    "diff0_store": (0x7aed4, 0xd01b0014),  # stfs f0,0x14(r27)
    "diff1_store": (0x7aee4, 0xd01b0018),
    "diff2_store": (0x7aef4, 0xd01b001c),
    "half0_load": (0x7aef8, 0xa819000c),   # lhz r0,0xc(r25)
    "half0_store": (0x7aefc, 0xb01b0020),  # sth r0,0x20(r27)
    "half3_store": (0x7af14, 0xb01b0026),  # second copy of the same three u16
    "mtx_a_dest": (0x7af2c, 0x387b002c),   # addi r3,r27,0x2c
    "mtx_op_arg": (0x7af34, 0x38790018),   # addi r3,r25,0x18
    "mtx_b_dest": (0x7af3c, 0x387b005c),   # addi r3,r27,0x5c
    "tail_ptr_load": (0x7af44, 0x807900f4),  # lwz r3,0xf4(r25)
    "tail_value_load": (0x7af50, 0xc003000c),  # lfs f0,0xc(r3)
    "tail_store": (0x7af54, 0xd01b0098),   # stfs f0,0x98(r27)
    "src_advance": (0x7af64, 0x3b3904b0),  # addi r25,r25,0x4b0
    "rec_advance": (0x7af70, 0x3b7b00a0),  # addi r27,r27,0xa0
}

# The second pass: sets the block from rec+0x2c, then transforms the structure
# at *(src+0xf4) into rec+0x8c. Source register r29, record register r30.
SECOND_PASS_FIELDS = {
    "guard_ptr_load": (0x7a9f4, 0x801d00f4),   # lwz r0,0xf4(r29)
    "block_src": (0x7aa00, 0x387e002c),        # addi r3,r30,0x2c
    "transform_src": (0x7aa08, 0x807d00f4),    # lwz r3,0xf4(r29)
    "transform_dest": (0x7aa0c, 0x389e008c),   # addi r4,r30,0x8c
    "rec_advance": (0x7aa18, 0x3bde00a0),      # addi r30,r30,0xa0
    "src_advance": (0x7aa1c, 0x3bbd04b0),      # addi r29,r29,0x4b0
}
SECOND_PASS_CALLS = (
    (0x7aa04, DOL_MATRIX_BLOCK_STORE),
    (0x7aa10, DOL_VEC_TRANSFORM),
)

# The REL-internal allocator, identified by the string it reports on a zero
# size rather than by any symbol map.
ALLOCATOR = 0x45d0
ALLOCATOR_FIELDS = {
    "size_guard": (0x45d8, 0x2c040000),        # cmpwi r4,0
}
# The string lives in REL section 5, so it shifts with the layout like the code.
ALLOCATOR_STRING_SECTION = 5
ALLOCATOR_STRING_OFFSET = 0x2c74
ALLOCATOR_STRING_PAIR = (0x45ec, 0x45f0, 0x3c600000, 0x38630000)
ALLOCATOR_STRING = b"Alloc: warning : allocate size is 0.\n"

# Translation-unit provenance. stcoli.c sits beside the COLI filename format in
# REL section 5, and a call at text+0x14d08 passes it with the line number 713
# alongside the runtime array root. This names the owning source file; it does
# not name any field.
TU_STRINGS = {0x5194: b"stage/COLI_COURSE%02d.lz", 0x51c8: b"stcoli.c"}
TU_STRING_PAIR = (0x14cf4, 0x14cfc, 0x3c800000, 0x38a40000, 0x51c8)
TU_LINE_NUMBER = (0x14d04, 0x38c002c9)  # li r6,713
SIZE_PUBLISH_CALL = (0x14af8, ALLOCATOR)

# Calls must be checked by computed target: a REL->DOL branch encodes a
# different displacement in each REL layout.
INITIALIZER_CALLS = (
    (0x7aea8, DOL_MEMSET),
    (0x7af28, DOL_MATRIX_IDENTITY),
    (0x7af30, DOL_MATRIX_BLOCK_LOAD),
    (0x7af38, DOL_MATRIX_OP),
    (0x7af40, DOL_MATRIX_BLOCK_LOAD),
)
CONSUMER_CALL = (0x16144, DOL_MATRIX_BLOCK_STORE)


def _f32(image, address):
    return struct.unpack(">f", image.read(address, 4))[0]


def _word(image, sections, offset):
    return image.u32(m4.section_at(sections, 1, offset))


def _check_group(image, sections, group, label):
    for name, (offset, expected) in group.items():
        actual = _word(image, sections, offset)
        if actual != expected:
            raise ValueError(
                f"{label}.{name} at text+{offset:#x}: {actual:08x} != {expected:08x}")


def _check_pairs(image, sections, pairs, label):
    for high_off, low_off, high_form, low_form, root in pairs:
        target = m4.address_pair(_word(image, sections, high_off),
                                 _word(image, sections, low_off),
                                 high_form, low_form)
        expected = m4.section_at(sections, 6, root)
        if target != expected:
            raise ValueError(
                f"{label}: text+{high_off:#x} forms {target:#x}, not {expected:#x}")



def _branch_target(image, sections, offset):
    start = sections[1][0]
    word = _word(image, sections, offset)
    if word >> 26 != 18 or not word & 1:
        raise ValueError(f"text+{offset:#x} is not a bl: {word:08x}")
    displacement = word & 0x03fffffc
    if displacement & 0x02000000:
        displacement -= 0x04000000
    if (word >> 1) & 1:
        return displacement & 0xffffffff
    return (start + offset + displacement) & 0xffffffff


def _check_calls(image, sections, calls, label):
    for offset, expected in calls:
        target = _branch_target(image, sections, offset)
        if target != expected:
            raise ValueError(
                f"{label}: bl at text+{offset:#x} targets {target:#x}, not {expected:#x}")


def _check_rel_call(image, sections, offset, target_offset, label):
    target = _branch_target(image, sections, offset)
    expected = m4.section_at(sections, 1, target_offset)
    if target != expected:
        raise ValueError(
            f"{label}: bl at text+{offset:#x} targets {target:#x}, not {expected:#x}")


def _check_allocator(image, sections):
    _check_group(image, sections, ALLOCATOR_FIELDS, "allocator")
    high_off, low_off, high_form, low_form = ALLOCATOR_STRING_PAIR
    target = m4.address_pair(_word(image, sections, high_off),
                             _word(image, sections, low_off), high_form, low_form)
    expected = m4.section_at(sections, ALLOCATOR_STRING_SECTION,
                             ALLOCATOR_STRING_OFFSET, len(ALLOCATOR_STRING))
    if target != expected:
        raise ValueError(f"allocator string address {target:#x} != {expected:#x}")
    actual = image.read(expected, len(ALLOCATOR_STRING))
    if actual != ALLOCATOR_STRING:
        raise ValueError(f"allocator string mismatch: {actual!r}")
    _check_rel_call(image, sections, SIZE_PUBLISH_CALL[0], SIZE_PUBLISH_CALL[1],
                    "size_and_publish")


def _check_tu_provenance(image, sections):
    for offset, expected in TU_STRINGS.items():
        address = m4.section_at(sections, 5, offset, len(expected))
        actual = image.read(address, len(expected))
        if actual != expected:
            raise ValueError(f"section5+{offset:#x}: {actual!r} != {expected!r}")
    high_off, low_off, high_form, low_form, string_offset = TU_STRING_PAIR
    target = m4.address_pair(_word(image, sections, high_off),
                             _word(image, sections, low_off), high_form, low_form)
    expected = m4.section_at(sections, 5, string_offset, len(TU_STRINGS[string_offset]))
    if target != expected:
        raise ValueError(f"stcoli.c reference {target:#x} != {expected:#x}")
    _check_group(image, sections, {"line_number": TU_LINE_NUMBER}, "tu_provenance")


def _check_float_constant(image, sections, pair, offset, expected, label):
    """Resolve a section-4 float from its lis/lfs pair, then check its value.

    The comparison is against the nearest f32 to `expected`, not the exact
    double, so the derivation stays visible instead of a pasted magic number.
    """
    high_off, low_off, high_form, low_form = pair
    address = m4.address_pair(_word(image, sections, high_off),
                              _word(image, sections, low_off), high_form, low_form)
    resolved = m4.section_at(sections, ANGLE_SCALE_SECTION, offset)
    if address != resolved:
        raise ValueError(f"{label}: text+{high_off:#x} forms {address:#x}, "
                         f"not section{ANGLE_SCALE_SECTION}+{offset:#x} = {resolved:#x}")
    expected = struct.unpack(">f", struct.pack(">f", expected))[0]
    actual = struct.unpack(">f", image.read(address, 4))[0]
    if actual != expected:
        raise ValueError(f"{label} at {address:#x}: {actual!r} != {expected!r}")


def _check_update_pass(image, sections):
    """The per-element update pass, its channel table, and the evaluator.

    Dead in every retail course, because the channel-table pointer at src+0x14
    is null in all 37 dumps. Two authored-animation differentials ran it.
    """
    _check_group(image, sections, UPDATE_PASS, "update_pass")
    _check_calls(image, sections, UPDATE_PASS_CALLS, "update_pass")
    for offset, target in UPDATE_PASS_REL_CALLS:
        _check_rel_call(image, sections, offset, target, "update_pass")
    _check_group(image, sections, EVALUATOR_FIELDS, "evaluator")
    _check_group(image, sections, FIXUP, "fixup")
    # The fixup's six channel-pointer stores must name exactly the offsets the
    # update pass reads as channel pointers.
    relocated = tuple(sorted(word & 0xffff
                             for name, (_, word) in FIXUP.items()
                             if name.startswith("key")))
    if relocated != CHANNEL_POINTER_OFFSETS:
        raise ValueError(f"relocated channel pointers {relocated} != "
                         f"{CHANNEL_POINTER_OFFSETS}")
    consumed = tuple(sorted(word & 0xffff
                            for name, (_, word) in UPDATE_PASS.items()
                            if name.endswith("_guard") and name != "channels_guard"))
    if consumed != CHANNEL_POINTER_OFFSETS:
        raise ValueError(f"update-pass channel guards {consumed} != "
                         f"{CHANNEL_POINTER_OFFSETS}")
    _check_float_constant(image, sections, ANGLE_SCALE_PAIR, ANGLE_SCALE_OFFSET,
                          ANGLE_SCALE, "angle_scale")
    _check_float_constant(image, sections, TIME_DIVISOR_PAIR, TIME_DIVISOR_OFFSET,
                          TIME_DIVISOR, "time_divisor")


def _check_local_frame_grid(image, sections):
    """Two consumers that inverse-transform a point into an element's frame.

    Both resolve an element of the runtime array, set the block from rec+0x2c
    and inverse-transform one point, then do the same from rec+0x5c for a
    second point, and then index a 2D grid described by the source record. What
    the grid holds is not decided here.
    """
    _check_group(image, sections, LOCAL_FRAME_A, "local_frame_a")
    _check_calls(image, sections, LOCAL_FRAME_A_CALLS, "local_frame_a")
    _check_group(image, sections, LOCAL_FRAME_B, "local_frame_b")
    _check_calls(image, sections, LOCAL_FRAME_B_CALLS, "local_frame_b")
    _check_group(image, sections, GRID_INDEX, "grid_index")
    _check_group(image, sections, GRID_FIXUP, "grid_fixup")
    _check_group(image, sections, CELL_LOOKUP, "cell_lookup")
    # Each group's record array must be the word immediately before the group.
    for name, array, group in (("a_array", RECORD_ARRAY_A, GRID_GROUP_A),
                               ("b_array", RECORD_ARRAY_B, GRID_GROUP_B)):
        if CELL_LOOKUP[name][1] & 0xffff != array or array + 4 != group[0]:
            raise ValueError(f"{name} does not read src+{array:#x} before "
                             f"src+{group[0]:#x}")
    for name, stride in (("a_stride", RECORD_STRIDE_A), ("b_stride", RECORD_STRIDE_B)):
        if CELL_LOOKUP[name][1] & 0xffff != stride:
            raise ValueError(f"{name} does not scale by {stride:#x}")
    _check_group(image, sections, POLYGON_TEST, "polygon_test")
    _check_rel_call(image, sections, 0x159f8, POLYGON_TEST_ENTRY, "cell_lookup")
    # Plane, N vertices and N paired vectors must account for each stride with
    # nothing left over; that is what makes the side counts 3 and 4 rather than
    # a guess about where the record ends.
    for sides, stride in ((RECORD_SIDES_A, RECORD_STRIDE_A),
                          (RECORD_SIDES_B, RECORD_STRIDE_B)):
        if RECORD_PLANE_BYTES + 2 * sides * VEC3_BYTES != stride:
            raise ValueError(f"{sides} sides do not account for stride {stride:#x}")
    if POLYGON_TEST["vertex_base"][1] & 0xffff != RECORD_VERTEX_BASE:
        raise ValueError("the vertex array does not start at the plane's end")
    # The offsets the consumer reads as grid geometry and the offsets the
    # loader treats as the two pointer groups must describe one structure.
    for name, offset in (("grid_origin_x", GRID_ORIGIN), ("grid_step_x", GRID_STEP),
                         ("grid_origin_z", GRID_ORIGIN + 4),
                         ("grid_step_z", GRID_STEP + 4)):
        if LOCAL_FRAME_A[name][1] & 0xffff != offset:
            raise ValueError(f"{name} does not read src+{offset:#x}")
    if GRID_INDEX["group_a_base"][1] & 0xffff != GRID_GROUP_A[0]:
        raise ValueError("consumer group A base is not the loader's group A")
    if GRID_INDEX["group_b_base"][1] & 0xffff != GRID_GROUP_B[0]:
        raise ValueError("consumer group B base is not the loader's group B")


def _walk_grid_cells(image, source, width, height):
    """Walk every populated cell, and check the index range against the array.

    Each list must end at a negative s16 within a bounded length, and the
    largest index any cell names must be the last record that fits between the
    record array and the grid group that follows it. That is what ties the
    grid, the lists and the array together as one structure.
    """
    cells = entries = 0
    exact = []
    referenced = []
    for group, array_offset, stride in ((GRID_GROUP_A, RECORD_ARRAY_A, RECORD_STRIDE_A),
                                        (GRID_GROUP_B, RECORD_ARRAY_B, RECORD_STRIDE_B)):
        array = image.u32(source + array_offset)
        capacity = (image.u32(source + group[0]) - array) // stride
        highest = -1
        seen = set()
        for offset in group:
            grid = image.u32(source + offset)
            if not grid:
                continue
            for cell in range(width * height):
                pointer = image.u32(grid + cell * 4)
                if not pointer:
                    continue
                cells += 1
                length = 0
                while length < GRID_LIST_LIMIT:
                    value = struct.unpack(">h", image.read(pointer + length * 2, 2))[0]
                    if value < 0:
                        break
                    if value >= capacity:
                        raise ValueError(
                            f"grid index {value} at {pointer:#x} exceeds the "
                            f"{capacity} records at src+{array_offset:#x}")
                    highest = max(highest, value)
                    seen.add(value)
                    length += 1
                else:
                    raise ValueError(f"grid list at {pointer:#x} is unterminated")
                entries += length
        exact.append(highest + 1 == capacity)
        referenced.append(seen)
    return cells, entries, exact, referenced


def _check_record_geometry(image, source, referenced):
    """Every referenced record must be a unit-normal plane its vertices lie on.

    This is the corpus half of the polygon reading: the instruction trace says
    the first 16 bytes are used as a plane and the next N vec3 as vertices, and
    this requires the data to agree, for every record any cell names, on every
    course. Records no cell references are reported, not required: on course 41
    the five unreferenced trailing slots of group A are exactly the five with a
    degenerate normal.
    """
    worst_normal = worst_plane = 0.0
    checked = unreferenced_degenerate = 0
    # The extent of every referenced vertex. Reported, not checked: it is the
    # only independent bound this project has on where a course's geometry
    # lies, which makes it the validator for any later claim about a runtime
    # world position. See the racer offsets in gx-test.
    low, high = [math.inf] * 3, [-math.inf] * 3
    for (group, array_offset, stride, sides), seen in zip(
            ((GRID_GROUP_A, RECORD_ARRAY_A, RECORD_STRIDE_A, RECORD_SIDES_A),
             (GRID_GROUP_B, RECORD_ARRAY_B, RECORD_STRIDE_B, RECORD_SIDES_B)),
            referenced):
        array = image.u32(source + array_offset)
        capacity = (image.u32(source + group[0]) - array) // stride
        for index in range(capacity):
            record = array + index * stride
            constant = _f32(image, record)
            normal = [_f32(image, record + 4 + axis * 4) for axis in range(3)]
            length = math.sqrt(sum(value * value for value in normal))
            if length < DEGENERATE_NORMAL:
                if index in seen:
                    raise ValueError(
                        f"referenced record {index} at src+{array_offset:#x} "
                        "has a degenerate normal")
                unreferenced_degenerate += 1
                continue
            worst_normal = max(worst_normal, abs(length - 1.0))
            for side in range(sides):
                vertex = record + RECORD_VERTEX_BASE + side * VEC3_BYTES
                point = [_f32(image, vertex + axis * 4) for axis in range(3)]
                distance = sum(n * v for n, v in zip(normal, point)) + constant
                scale = max(1.0, *(abs(value) for value in point))
                worst_plane = max(worst_plane, abs(distance) / scale)
                for axis in range(3):
                    low[axis] = min(low[axis], point[axis])
                    high[axis] = max(high[axis], point[axis])
            checked += 1
    if worst_normal > GEOMETRY_TOLERANCE:
        raise ValueError(f"a record normal is not unit length: off by {worst_normal}")
    if worst_plane > GEOMETRY_TOLERANCE:
        raise ValueError(f"a vertex is off its record's plane by {worst_plane}")
    return {"records_checked": checked,
            "unreferenced_degenerate_records": unreferenced_degenerate,
            "worst_normal_deviation": worst_normal,
            "worst_vertex_plane_distance": worst_plane,
            "vertex_extent": [list(low), list(high)]}


def _check_paired_vectors(image, source, referenced):
    """Check that each stored side vector is a positively scaled edge tangent.

    For a record normal n and directed edge e, the stored vector is parallel to
    cross(n, e), with a record/edge-dependent positive scale. The scale is not
    asserted: the polygon test only compares its dot product with zero, so the
    causal fact available from the bytes and data is direction, not magnitude.
    """
    checked = 0
    minimum_cosine = 1.0
    maximum_cross_error = 0.0
    for (array_offset, stride, sides), seen in zip(
            ((RECORD_ARRAY_A, RECORD_STRIDE_A, RECORD_SIDES_A),
             (RECORD_ARRAY_B, RECORD_STRIDE_B, RECORD_SIDES_B)),
            referenced):
        array = image.u32(source + array_offset)
        for index in seen:
            record = array + index * stride
            normal = [_f32(image, record + 4 + axis * 4) for axis in range(3)]
            vertices = [[_f32(image, record + RECORD_VERTEX_BASE + side * VEC3_BYTES + axis * 4)
                         for axis in range(3)] for side in range(sides)]
            for side in range(sides):
                edge = [vertices[(side + 1) % sides][axis] - vertices[side][axis]
                        for axis in range(3)]
                cross = [normal[1] * edge[2] - normal[2] * edge[1],
                         normal[2] * edge[0] - normal[0] * edge[2],
                         normal[0] * edge[1] - normal[1] * edge[0]]
                paired_base = (record + RECORD_VERTEX_BASE + sides * VEC3_BYTES
                               + side * VEC3_BYTES)
                paired = [_f32(image, paired_base + axis * 4) for axis in range(3)]
                cross_length = math.sqrt(sum(value * value for value in cross))
                paired_length = math.sqrt(sum(value * value for value in paired))
                if cross_length < DEGENERATE_NORMAL or paired_length < DEGENERATE_NORMAL:
                    raise ValueError(f"degenerate paired vector at src+{array_offset:#x} "
                                     f"record {index}, side {side}")
                cosine = sum(a * b for a, b in zip(cross, paired)) / (
                    cross_length * paired_length)
                minimum_cosine = min(minimum_cosine, cosine)
                maximum_cross_error = max(maximum_cross_error, abs(1.0 - cosine))
                if cosine < 1.0 - PAIRED_VECTOR_TOLERANCE:
                    raise ValueError(f"paired vector at src+{array_offset:#x} record "
                                     f"{index}, side {side} is not parallel to "
                                     f"cross(normal, next_vertex - vertex): {cosine}")
                checked += 1
    return {"side_vectors_checked": checked,
            "minimum_cross_cosine": minimum_cosine,
            "maximum_cross_cosine_error": maximum_cross_error}


def _check_dol_bodies(image):
    for address, words in DOL_BODIES.items():
        for offset, expected in words:
            actual = image.u32(address + offset)
            if actual != expected:
                raise ValueError(
                    f"DOL {address:#x}+{offset:#x}: {actual:08x} != {expected:08x}")


def root_reference_sites(image, sections):
    """Every lis/D-form pair in section 1 that materializes the runtime root."""
    start, length = sections[1]
    root = m4.section_at(sections, 6, RUNTIME_ROOT)
    words = [image.u32(start + offset) for offset in range(0, length & ~3, 4)]
    found = []
    for i, word in enumerate(words):
        if word >> 26 != LIS or (word >> 16) & 31:
            continue
        register, high = (word >> 21) & 31, (word & 0xffff) << 16
        for j in range(i + 1, min(i + 17, len(words))):
            following = words[j]
            opcode = following >> 26
            if opcode == LIS and (following >> 21) & 31 == register:
                break
            if opcode in DFORM and (following >> 16) & 31 == register:
                if (high + m4.signed16(following)) & 0xffffffff == root:
                    found.append((i * 4, j * 4))
                break
    return tuple(found)


def verify(image, sections):
    _check_group(image, sections, SIZE_PUBLISH, "size_and_publish")
    _check_pairs(image, sections, SIZE_PUBLISH_PAIRS, "size_and_publish")
    _check_group(image, sections, INDEXED_CONSUMER, "indexed_consumer")
    _check_pairs(image, sections, INDEXED_CONSUMER_PAIRS, "indexed_consumer")
    _check_group(image, sections, INITIALIZER_FIELDS, "initializer")
    _check_calls(image, sections, INITIALIZER_CALLS, "initializer")
    _check_calls(image, sections, (CONSUMER_CALL,), "indexed_consumer")
    _check_group(image, sections, SECOND_PASS_FIELDS, "second_pass")
    _check_calls(image, sections, SECOND_PASS_CALLS, "second_pass")
    _check_allocator(image, sections)
    _check_tu_provenance(image, sections)
    _check_update_pass(image, sections)
    _check_local_frame_grid(image, sections)
    _check_dol_bodies(image)
    sites = root_reference_sites(image, sections)
    if sites != ROOT_SITES:
        raise ValueError(f"runtime-root reference sites changed: {sites}")
    if INITIALIZER_SITE not in sites:
        raise ValueError("initializer site missing from enumeration")
    return {
        "size_and_publish_verified": True,
        "indexed_consumer_verified": True,
        "runtime_root_reference_sites": len(sites),
        "sites_excluding_initializer": len(sites) - 1,
        "published_size_expression": "coli[0x18] * 0xa0",
        "indexed_element_expression": "root_value + index * 0xa0",
        "consumed_field_offset": 0x2c,
        "initializer_field_map_verified": True,
        "matrix_block_address": MATRIX_BLOCK,
        "matrix_bytes": MATRIX_BYTES,
        "translation_op_form": "T' = T - M*v",
        "second_pass_verified": True,
        "second_pass_form": "rec+0x8c = block(rec+0x2c) * *(src+0xf4)",
        "update_pass_verified": True,
        "update_pass_gate": "src+0x14 (null in all 37 retail courses)",
        "channel_table_pointer_offsets": list(CHANNEL_POINTER_OFFSETS),
        "keyframe_stride": KEYFRAME_STRIDE,
        "angle_unit": "s16 binary angle, 65536 per turn",
        "angle_scale_constant": ANGLE_SCALE,
        "time_divisor_constant": TIME_DIVISOR,
        "current_matrix_expression":
            "rec+0x2c = T(rec+0x08).Rz(rec+0x24).Ry(rec+0x22).Rx(rec+0x20-src+0x0c).Ry(-src+0x0e).Rz(-src+0x10), T -= M*src+0x00",
        "inverse_transforms_decoded": {
            f"{DOL_INVERSE_POINT:#x}": "transpose(M) * (v - T)",
            f"{DOL_INVERSE_DIRECTION:#x}": "transpose(M) * v",
        },
        "inverse_transform_callers_traced": True,
        "local_frame_consumers_verified": 2,
        "grid_cell_index_expression": "z * src+0x70 + x, from floor((p - src+0x60) / src+0x68) on x and z",
        "grid_pointer_groups": [list(GRID_GROUP_A), list(GRID_GROUP_B)],
        "grid_array_length_expression": "src+0x70 * src+0x74",
        "record_layout": "plane at +0x00, %d or %d vertices at +0x%x, "
                         "then the same count of paired vec3"
                         % (RECORD_SIDES_A, RECORD_SIDES_B, RECORD_VERTEX_BASE),
        "polygon_test_verified": True,
        "grid_contents_proven": False,
        "lagged_matrix_expression":
            "rec+0x5c = the same expression from rec+0x14 and rec+0x26",
        "allocator_identified_by_string": True,
        "owning_translation_unit": "stcoli.c",
        "tu_provenance_verified": True,
        "collision_semantics_proven": False,
        "race_completion_proven": False,
    }


def inspect(path, base, code_only=False):
    data = Path(path).read_bytes()
    image = m4.Image(data, base)
    sections = m4.resolve(image)
    result = {"file": str(path), "sha256": hashlib.sha256(data).hexdigest(),
              "text": sections[1][0], "bss": sections[6][0],
              "code_only": bool(code_only)}
    result.update(verify(image, sections))
    if code_only:
        # A partial image may not cover the heap the roots point into.
        return result
    root = m4.section_at(sections, 6, RUNTIME_ROOT)
    coli = image.u32(m4.section_at(sections, 6, COLI_ROOT))
    result["runtime_root_address"] = root
    result["runtime_root_value"] = image.u32(root)
    result["coli_record_count"] = image.u32(coli + COUNT_FIELD)
    source = image.u32(coli + SOURCE_FIELD)
    width, height = image.u32(source + GRID_WIDTH), image.u32(source + GRID_HEIGHT)
    pointers = [image.u32(source + offset) for offset in GRID_POINTERS]
    for offset, pointer in zip(GRID_POINTERS, pointers):
        if pointer and not m4.MEM1 <= pointer < m4.END:
            raise ValueError(f"grid pointer src+{offset:#x} = {pointer:#x} "
                             "is outside MEM1")
    cells, entries, exact, referenced = _walk_grid_cells(image, source, width, height)
    result["grid_cells_walked"] = cells
    result["grid_index_entries"] = entries
    result["grid_index_range_matches_array_extent"] = exact
    result["record_geometry"] = _check_record_geometry(image, source, referenced)
    result["paired_vector_geometry"] = _check_paired_vectors(image, source, referenced)
    result["grid_dimensions"] = [width, height]
    result["grid_pointers_present"] = sum(1 for pointer in pointers if pointer)
    result["grid_channel_pointer"] = image.u32(source + 0x14)
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("dumps", nargs="+")
    parser.add_argument("--base", type=lambda value: int(value, 0), default=m4.MEM1)
    parser.add_argument("--code-only", action="store_true",
                        help="verify instructions only; skip heap-backed reads")
    arguments = parser.parse_args()
    print(json.dumps([inspect(dump, arguments.base, arguments.code_only)
                      for dump in arguments.dumps], indent=2))


if __name__ == "__main__":
    main()
