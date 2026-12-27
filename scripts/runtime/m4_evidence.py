#!/usr/bin/env python3
"""Read-only GFZE01 REL provenance and instruction evidence; never race acceptance.

Input is raw guest memory: full MEM1 uses --base 0x80000000 (default).
The historical online partial image REQUIRES --base 0x80003000. GFZE01 at
MEM1 start is game memory, not a container header; no bytes are removed.
"""
import argparse
import hashlib
import json
from pathlib import Path
import struct

MEM1 = 0x80000000
END = 0x81800000
REFERENCE_TEXT = 0x801baa3c
ROOTS = {"coli": 0x3be0, "tpl": 0x6d770, "gma": 0x6d774}


class Image:
    def __init__(self, data, base):
        if base & 3 or not MEM1 <= base < END or len(data) > END - base:
            raise ValueError("image is not contained in MEM1")
        self.data, self.base = data, base

    def read(self, address, size):
        offset = address - self.base
        if offset < 0 or size < 0 or size > len(self.data) - offset:
            raise ValueError(f"image does not cover {address:#x}+{size:#x}")
        return self.data[offset:offset + size]

    def u32(self, address):
        return struct.unpack(">I", self.read(address, 4))[0]


def resolve(image):
    module = image.u32(0x800030c8)
    seen = set()
    for _ in range(64):
        if module in seen or not MEM1 <= module <= END - 20 or module & 3:
            raise ValueError("invalid/cyclic OS module queue")
        seen.add(module)
        if image.u32(module) == 1:
            if image.u32(module + 12) != 18:
                raise ValueError("unexpected main.rel section count")
            table = image.u32(module + 16)
            if table & 3:
                raise ValueError("unaligned section table")
            image.read(table, 18 * 8)
            sections = [(image.u32(table + i * 8) & ~1,
                         image.u32(table + i * 8 + 4)) for i in range(18)]
            for address, size in sections:
                if size and (address & 3 or address < MEM1 or size > END - address):
                    raise ValueError("section outside MEM1")
            if sections[1][1] != 0x15f62c or not sections[6][1]:
                raise ValueError("unexpected main.rel section shape")
            return sections
        module = image.u32(module + 4)
    raise ValueError("main.rel not found within queue bound")


def section_at(sections, section, offset, size=4):
    address, length = sections[section]
    if offset < 0 or size < 0 or offset + size > length:
        raise ValueError(f"read outside section {section}: {offset:#x}+{size:#x}")
    return address + offset


def address_owner(sections, address, size=1):
    """Return ``(section_index, section_relative_offset)`` for a live address.

    The caller must supply addresses from the same boot as ``sections``. Gaps,
    zero-length sections, and reads crossing a section boundary are rejected so
    a main-DOL address cannot be silently assigned to an overlaid REL section.
    """
    if size < 0:
        raise ValueError("negative address span")
    end = address + size
    if end < address:
        raise ValueError("address span overflow")
    for index, (base, length) in enumerate(sections):
        if length and base <= address and end <= base + length:
            return index, address - base
    raise ValueError(f"address {address:#x}+{size:#x} is outside REL sections")


def root_values(image, sections):
    return {name: {"section": 6, "offset": offset,
                   "address": section_at(sections, 6, offset),
                   "value": image.u32(section_at(sections, 6, offset))}
            for name, offset in ROOTS.items()}


def signed16(word):
    value = word & 0xffff
    return value - 0x10000 if value & 0x8000 else value


def address_pair(high, low, high_form, low_form):
    if high & 0xffff0000 != high_form or low & 0xffff0000 != low_form:
        raise ValueError("address-forming instruction/register mismatch")
    return (((high & 0xffff) << 16) + signed16(low)) & 0xffffffff


def verify_checkpoint_grid_consumer(word):
    """Verify the retail checkpoint-grid selection/dataflow chain.

    This is intentionally an exact instruction trace, not a guessed decoder:
    the audited ``fn_1_20A5C`` loads the COLI grid header, computes a clamped
    cell, walks a signed-u16 list, selects a 12-byte track node, and advances
    through its 0x50-byte checkpoint records.
    """
    expected = {
        0x801db534: 0x800400bc,  # lwz r0,+bc(r4): checkpoint-grid table
        0x801db554: 0xc02400c0,  # lfs f1,+c0(r4): min X
        0x801db558: 0xc00400c8,  # lfs f0,+c8(r4): X cell span
        0x801db580: 0xc02400c4,  # lfs f1,+c4(r4): min Z
        0x801db584: 0xfc60048e,  # mffs: preserve FP state before Z math
        0x801db588: 0xc00400cc,  # lfs f0,+cc(r4): Z cell span
        0x801db604: 0x806400d0,  # lwz r3,+d0(r4): X subdivisions
        0x801db630: 0x80630000,  # reload course object
        0x801db634: 0x806300d4,  # lwz r3,+d4(course): Z subdivisions
        0x801db654: 0x800300d0,  # lwz r0,+d0(course): table width
        0x801db658: 0x806300bc,  # lwz r3,+bc(course): grid table
        0x801db65c: 0x7c0601d6,  # mullw r0,r6,r0: z * width
        0x801db660: 0x7c050214,  # add r0,r5,r0: + x
        0x801db664: 0x5400103a,  # slwi r0,r0,2: table entry scale
        0x801db668: 0x7f43002e,  # lwzx r26,r3,r0: selected cell list
        0x801db6c0: 0x7edafaae,  # lhax r22,r26,r31: signed u16 entry
        0x801db6c4: 0x2c160000,  # cmpwi r22,0: negative terminator gate
        0x801db6e0: 0x3b390001,  # addi r25,r25,1: accepted-node count
        0x801db6e4: 0x3bff0002,  # addi r31,r31,2: next u16 entry
        0x801db738: 0x1c16000c,  # mulli r0,r22,0xc: node index scale
        0x801db73c: 0x8063000c,  # lwz r3,+0xc(r3): node array
        0x801db740: 0x7c630214,  # add r3,r3,r0: selected node
        0x801db764: 0x82630004,  # lwz r19,+0x4(r3): checkpoint target
        0x801dba90: 0x3a730050,  # addi r19,r19,0x50: next checkpoint
    }
    for reference, instruction in expected.items():
        actual = word(reference)
        if actual != instruction:
            raise ValueError(
                f"checkpoint consumer {reference:#x}: "
                f"{actual:08x} != {instruction:08x}"
            )
    return {"consumer": "fn_1_20A5C", "text_start": 0x20a5c,
            "text_end": 0x210a8, "instruction_count": len(expected)}


def verify_checkpoint_only(image, sections):
    def word(reference):
        return image.u32(section_at(sections, 1, reference - REFERENCE_TEXT))
    return verify_checkpoint_grid_consumer(word)


def verify_instructions(image, sections):
    def word(reference):
        return image.u32(section_at(sections, 1, reference - REFERENCE_TEXT))

    def exact(reference, expected):
        actual = word(reference)
        if actual != expected:
            raise ValueError(f"text+{reference-REFERENCE_TEXT:#x}: {actual:08x} != {expected:08x}")

    def pair(a, b, high_form, low_form, target):
        actual = address_pair(word(a), word(b), high_form, low_form)
        if actual != target:
            raise ValueError(f"relocated target {actual:#x} != {target:#x}")

    checkpoint_grid = verify_checkpoint_grid_consumer(word)

    # Publisher of loaded COLI pointer: lis r3; stw r25,disp(r3).
    pair(0x801ce748, 0x801ce74c, 0x3c600000, 0x93230000,
         section_at(sections, 6, ROOTS["coli"]))
    # Stage loader establishes r30 then publishes TPL/GMA wrapper results.
    pair(0x80235738, 0x80235750, 0x3ce00000, 0x3bc70000,
         section_at(sections, 6, ROOTS["tpl"] - 0x170))
    exact(0x80235828, 0x907e0170)  # stw r3,+170(r30)
    exact(0x80235838, 0x809e0170)  # lwz r4,+170(r30)
    exact(0x80235840, 0x907e0174)  # stw r3,+174(r30)
    exact(0x80235824, 0x48058c65)  # module-relative call TPL wrapper
    exact(0x8023583c, 0x48058969)  # module-relative call GMA wrapper
    # A concrete COLI record consumer; not a collision-geometry schema.
    pair(0x802358a8, 0x802358b0, 0x3c600000, 0x3be30000,
         section_at(sections, 6, ROOTS["coli"]))
    pair(0x802358b8, 0x802358bc, 0x3c600000, 0x38830000,
         section_at(sections, 6, ROOTS["coli"] + 4))
    exact(0x802358c8, 0x83640000)  # runtime record-array pointer
    for address, expected in {
        0x802358c0: 0x807f0000, 0x802358cc: 0x8323001c,
        0x802358ec: 0xc0190000, 0x802358f0: 0xd01b0008,
        0x802358f4: 0xc0190004, 0x802358f8: 0xd01b000c,
        0x802358fc: 0xc0190008, 0x80235900: 0xd01b0010,
        0x802359a0: 0x3b3904b0, 0x802359ac: 0x3b7b00a0,
        0x802359b0: 0x807f0000, 0x802359b4: 0x80030018,
        0x802359b8: 0x7c1c0000, 0x802359bc: 0x4180ff18,
    }.items():
        exact(address, expected)
    # MD_GAME_main register provenance and request-mode branch. These establish
    # a transition block only: no assertion that laps caused it to execute.
    pair(0x801f1560, 0x801f1568, 0x3c600000, 0x3b830000,
         section_at(sections, 6, 0x3c00))
    exact(0x801f157c, 0x3fdc0002)  # r30 = r28 + 0x20000
    for address, expected in {
        0x801f23c0: 0x881c0010, 0x801f23c4: 0x38600001,
        0x801f23c8: 0x987e3058, 0x801f23cc: 0x28000000,
        0x801f23d0: 0x40820010, 0x801f23d4: 0xa81c17f4,
    }.items():
        exact(address, expected)
    pair(0x801f23d8, 0x801f23dc, 0x3c600000, 0xb0030000,
         section_at(sections, 6, 0x968))

    # GMA model binder: matches COLI static_objects names and binds GCMF pointers.
    exact(0x801ce2b0, 0x83230068)  # lwz r25, 0x68(r3) (loads COLI static_objects.ptr)
    exact(0x801ce2f8, 0x88140000)  # lbz r0, 0(r20) (reads model name byte)
    exact(0x801ce2fc, 0x2800004d)  # cmplwi r0, 77 ('M')
    exact(0x801ce3a4, 0x90780008)  # stw r3, 8(r24) (stores GCMF pointer into static_objects record)

    # GMA stage object dispatcher: passes GCMF model pointer to GCMF renderer.
    exact(0x80210968, 0x807b0008)  # lwz r3, 8(r27) (loads GCMF pointer from stage object)
    exact(0x8021096c, 0x4be67b0d)  # bl 0x800781b8 (calls GCMF draw function)

    # Inlined GX display list dispatcher in DOL: writes 0x40 directly to hardware FIFO.
    dol_dispatcher = None
    if image.base <= 0x80078344 and 0x80078360 <= image.base + len(image.data):
        for addr, expected_word in {
            0x80078344: 0x38c00040,  # li r6, 64 (0x40 = GX_CMD_CALL_DL)
            0x80078348: 0x3ce0cc00,  # lis r7, -13312
            0x8007834c: 0x60e78000,  # ori r7, r7, 32768 (0xCC008000 = GX_FIFO_BASE)
            0x80078350: 0x98c70000,  # stb r6, 0(r7)
            0x80078354: 0x90670000,  # stw r3, 0(r7) (display list address)
            0x80078358: 0x90870000,  # stw r4, 0(r7) (display list byte length)
            0x8007835c: 0x4e800020,  # blr
        }.items():
            actual = image.u32(addr)
            if actual != expected_word:
                raise ValueError(f"DOL {addr:#x}: {actual:08x} != {expected_word:08x}")
        dol_dispatcher = True

    return {"coli_publisher": True, "stage_resource_publishers": True,
            "coli_record_consumer": True, "checkpoint_grid_consumer": checkpoint_grid,
            "mode_transition_block": True,
            "request_branch": "bne skips request when gate != 0; store when gate == 0",
            "gma_model_binder": True,
            "gma_stage_object_dispatcher": True,
            "dol_display_list_dispatcher": dol_dispatcher,
            "race_completion_proven": False}


def inspect(path, base, code_only=False, checkpoint_only=False):
    data = path.read_bytes()
    image = Image(data, base)
    sections = resolve(image)
    roots = root_values(image, sections)
    checks = (verify_checkpoint_only(image, sections) if checkpoint_only
              else verify_instructions(image, sections))
    result = {"file": str(path), "sha256": hashlib.sha256(data).hexdigest(),
              "bytes": len(data), "dump_base": base, "sections": sections,
              "roots": roots, "instructions": checks}
    if code_only:
        return result
    coli = roots["coli"]["value"]
    records = {"count": image.u32(coli + 0x18), "pointer": image.u32(coli + 0x1c),
               "source_stride": 0x4b0, "runtime_stride": 0xa0}
    count, pointer = records["count"], records["pointer"]
    image.read(pointer, count * 0x4b0)
    runtime = image.u32(section_at(sections, 6, ROOTS["coli"] + 4))
    image.read(runtime, count * 0xa0)
    records["runtime_pointer"] = runtime
    records["first_three_words_equal"] = all(
        image.read(pointer + i * 0x4b0, 12) == image.read(runtime + i * 0xa0 + 8, 12)
        for i in range(count))
    wrapper = roots["gma"]["value"]
    child = image.u32(wrapper + 4)
    result.update({"coli_records": records, "gma_wrapper_child4": child,
                   "gma_child4_magic_hex": image.read(child, 4).hex()})
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("dumps", nargs="+", type=Path)
    parser.add_argument("--base", type=lambda s: int(s, 0), default=MEM1)
    parser.add_argument("--code-only", action="store_true",
                        help="verify instructions/roots without reading heap allocations")
    parser.add_argument("--checkpoint-only", action="store_true",
                        help="verify only the checkpoint-grid consumer trace")
    args = parser.parse_args()
    rows = []
    for path in args.dumps:
        try:
            rows.append(inspect(path, args.base, args.code_only, args.checkpoint_only))
        except (ValueError, OSError) as error:
            parser.exit(1, f"{path}: {error}\n")
    print(json.dumps(rows, indent=2))


if __name__ == "__main__":
    main()
