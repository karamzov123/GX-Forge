//! Pins the MD_GAME race-end constants to retail main.rel bytes.
//!
//! The constants in `gx_test::telemetry` are `.text`/BSS **section-relative**
//! offsets. main.rel is OSLink'ed at a heap-dependent base, so they can only
//! ever be derived from the module's own instructions and relocations, never
//! from an absolute address seen in one boot. This test re-derives them from
//! the retail file so a future absolute-layout delta cannot be mistaken for an
//! offset correction again. See
//! working notes "2026-09-21-race-end-static-derivation".

use gx_formats::line::{self, Region};
use gx_test::telemetry::{
    CONFIG_OBJECT, FINISH_MARKER, RACE_END_BLOCK, RACE_END_STORE, RACE_GATE, REQUEST_MODE,
    REQUEST_SOURCE,
};

const TEXT: u8 = 1;
const BSS: u8 = 6;
const ADDR16_LO: u8 = 4;
const ADDR16_HA: u8 = 6;
const R_DOLPHIN_NOP: u8 = 201;
const R_DOLPHIN_SECTION: u8 = 202;
const R_DOLPHIN_END: u8 = 203;

/// `r30 = r28 + 0x20000` (`addis r30, r28, 2`) in the MD_GAME main prologue.
const R30_BIAS: u32 = 0x2_0000;

fn word(bytes: &[u8], at: usize) -> u32 {
    u32::from_be_bytes(bytes[at..at + 4].try_into().unwrap())
}

fn retail_main_rel() -> Option<Vec<u8>> {
    let files = match std::env::var_os("GX_RETAIL_FILES") {
        Some(files) => std::path::PathBuf::from(files),
        None if std::env::var_os("GX_REQUIRE_RETAIL").is_some() => {
            panic!("GX_RETAIL_FILES must be set when GX_REQUIRE_RETAIL is set")
        }
        None => {
            eprintln!("GX_RETAIL_FILES not set; skipping retail test");
            return None;
        }
    };
    let line_bin = std::fs::read(files.join("enemy_line/line__.bin")).unwrap();
    Some(line::decode_main_rel(&line_bin, Region::Int).unwrap())
}

/// `(file_offset, size)` per section index.
fn sections(rel: &[u8]) -> Vec<(usize, usize)> {
    let count = word(rel, 12) as usize;
    let table = word(rel, 16) as usize;
    (0..count)
        .map(|i| {
            let entry = table + i * 8;
            ((word(rel, entry) & !3) as usize, word(rel, entry + 4) as usize)
        })
        .collect()
}

/// Every non-`NOP` relocation this module applies to itself, as
/// `(section, offset, type, target_section, addend)`.
fn self_relocations(rel: &[u8]) -> Vec<(u8, u32, u8, u8, u32)> {
    let import_offset = word(rel, 40) as usize;
    let import_size = word(rel, 44) as usize;
    let mut out = Vec::new();
    for import in 0..import_size / 8 {
        let entry = import_offset + import * 8;
        if word(rel, entry) != 1 {
            continue; // not a self-relocation
        }
        let mut at = word(rel, entry + 4) as usize;
        let (mut section, mut offset) = (0u8, 0u32);
        loop {
            let skip = u16::from_be_bytes(rel[at..at + 2].try_into().unwrap());
            let (kind, target) = (rel[at + 2], rel[at + 3]);
            let addend = word(rel, at + 4);
            at += 8;
            match kind {
                R_DOLPHIN_END => break,
                R_DOLPHIN_SECTION => (section, offset) = (target, 0),
                R_DOLPHIN_NOP => offset += u32::from(skip),
                _ => {
                    offset += u32::from(skip);
                    out.push((section, offset, kind, target, addend));
                }
            }
        }
    }
    out
}

#[test]
fn race_end_constants_match_retail_main_rel() {
    let Some(rel) = retail_main_rel() else { return };
    let sections = sections(&rel);
    let (text, text_size) = sections[TEXT as usize];
    assert_eq!(text_size, gx_test::guest::MAIN_REL_TEXT_SIZE as usize);
    assert_eq!(sections[BSS as usize].0, 0, "BSS is not backed by the file");
    assert_eq!(sections[BSS as usize].1, word(&rel, 32) as usize);

    let at = |offset: u32| word(&rel, text + offset as usize);

    // MD_GAME main's prologue: r28 = &config, r30 = r28 + 0x20000.
    assert_eq!(at(0x36b24), 0x3c60_0000, "lis r3, ha(config)");
    assert_eq!(at(0x36b2c), 0x3b83_0000, "addi r28, r3, lo(config)");
    assert_eq!(at(0x36b40), 0x3fdc_0002, "addis r30, r28, 2");

    // The race-end block itself. `bne` skips the request when the gate is
    // nonzero, so the request is made only when the gate reads zero.
    assert_eq!(at(RACE_END_BLOCK), 0x881c_0010, "lbz r0, 0x10(r28)");
    assert_eq!(at(RACE_END_BLOCK + 4), 0x3860_0001, "li r3, 1");
    assert_eq!(at(RACE_END_STORE), 0x987e_3058, "stb r3, 0x3058(r30)");
    assert_eq!(at(RACE_END_STORE + 4), 0x2800_0000, "cmplwi r0, 0");
    assert_eq!(at(RACE_END_STORE + 8), 0x4082_0010, "bne +0x10");
    assert_eq!(at(RACE_END_STORE + 12), 0xa81c_17f4, "lha r0, 0x17f4(r28)");
    assert_eq!(at(RACE_END_STORE + 16), 0x3c60_0000, "lis r3, ha(reqMode)");
    assert_eq!(at(RACE_END_STORE + 20), 0xb003_0000, "sth r0, lo(reqMode)(r3)");

    // The two operands the block cannot state in its own displacements.
    let relocations = self_relocations(&rel);
    let addend = |offset: u32, kind: u8| {
        relocations
            .iter()
            .find(|&&(section, at, k, _, _)| section == TEXT && at == offset && k == kind)
            .map(|&(_, _, _, target, addend)| (target, addend))
            .unwrap_or_else(|| panic!("no relocation of type {kind} at .text+{offset:#x}"))
    };
    assert_eq!(addend(0x36b26, ADDR16_HA), (BSS, CONFIG_OBJECT));
    assert_eq!(addend(0x36b2e, ADDR16_LO), (BSS, CONFIG_OBJECT));
    assert_eq!(addend(RACE_END_STORE + 18, ADDR16_HA), (BSS, REQUEST_MODE));
    assert_eq!(addend(RACE_END_STORE + 22, ADDR16_LO), (BSS, REQUEST_MODE));

    // What the observed BSS offsets are, and the only thing they can be.
    assert_eq!(RACE_GATE, CONFIG_OBJECT + 0x10);
    assert_eq!(REQUEST_SOURCE, CONFIG_OBJECT + 0x17f4);
    assert_eq!(FINISH_MARKER, CONFIG_OBJECT + R30_BIAS + 0x3058);
}

/// The race-over byte is written as `r30 + 0x3058` and through relocated
/// absolute pointers. Both forms are enumerated here so a later claim that some
/// other code path produces the finish state has a complete writer set to argue
/// against. Nothing here covers a store through a pointer loaded from a struct.
#[test]
fn the_race_end_block_is_the_only_writer_that_sets_the_race_over_byte() {
    let Some(rel) = retail_main_rel() else { return };
    let sections = sections(&rel);
    let (text, text_size) = sections[TEXT as usize];

    // `stb rS, 0x3058(rA)`: primary opcode 38, displacement 0x3058.
    let mut base_relative = Vec::new();
    for offset in (0..text_size as u32).step_by(4) {
        let instruction = word(&rel, text + offset as usize);
        if instruction >> 26 == 38 && instruction & 0xffff == 0x3058 {
            base_relative.push((offset, (instruction >> 21) & 0x1f));
        }
    }
    assert_eq!(
        base_relative,
        vec![(0x36838, 3), (RACE_END_STORE, 3)],
        "unexpected set of `stb rS, 0x3058(rA)` sites"
    );
    // .text+0x36838 stores r3 after `li r3, 0`; the race-end block after `li r3, 1`.
    assert_eq!(word(&rel, text + 0x36820), 0x3860_0000, "li r3, 0");
    assert_eq!(word(&rel, text + RACE_END_BLOCK as usize + 4), 0x3860_0001);

    // Absolute references, which carry no displacement to scan for.
    let absolute: Vec<u32> = self_relocations(&rel)
        .into_iter()
        .filter(|&(section, _, kind, target, addend)| {
            section == TEXT && kind == ADDR16_LO && target == BSS && addend == FINISH_MARKER
        })
        .map(|(_, offset, _, _, _)| offset - 2)
        .collect();
    assert_eq!(absolute, vec![0x3f020, 0x3f048, 0x3f09c]);
    assert_eq!(word(&rel, text + 0x3f020), 0x9806_0000, "stb r0, lo(..)(r6)");
    assert_eq!(word(&rel, text + 0x3f048), 0x8803_0000, "lbz r0, lo(..)(r3)");
    assert_eq!(word(&rel, text + 0x3f09c), 0x8803_0000, "lbz r0, lo(..)(r3)");
}

const DATA5: u8 = 5;
const ADDR32: u8 = 1;
/// The scene table `md_game_main`'s dispatcher indexes: `{enter, main, exit,
/// name}`, stride 0x10, based at DATA5+0x587c. The named block below is
/// indices 37..46. The phasing comes from the dispatcher's own displacements
/// (it calls entry+0x00, +0x04 and +0x08) and was confirmed live: `cfg+0x2a`
/// read 41 while `race`'s main ran once per frame.
const SUBSCENE_TABLE: u32 = 0x5ACC;
const SUBSCENE_STRIDE: u32 = 0x10;
const SUBSCENES: [&str; 10] = [
    "course_intro",
    "customize",
    "course_view",
    "race_start",
    "race",
    "race_result",
    "fail_result",
    "pilotpoint",
    "over",
    "ticket",
];

/// The sub-scene table names the functions the runtime probes break on.
///
/// `race_result`'s `enter` is the only instruction path observed setting the
/// cup-advance flag, and its `main` is the one observed consuming it. Naming
/// them from the game's own table is what turns "some handler" into a located
/// scene. See working notes "2026-09-21-cup-advance-chain".
#[test]
fn the_md_game_subscene_table_names_the_race_result_handlers() {
    let Some(rel) = retail_main_rel() else { return };
    let sections = sections(&rel);
    let (data5, data5_size) = sections[DATA5 as usize];

    // ADDR32 relocations applied to the table, by their offset within DATA5.
    let pointers: std::collections::HashMap<u32, (u8, u32)> = self_relocations(&rel)
        .into_iter()
        .filter(|&(section, _, kind, _, _)| section == DATA5 && kind == ADDR32)
        .map(|(_, offset, _, target, addend)| (offset, (target, addend)))
        .collect();

    let name_at = |offset: u32| -> String {
        let (target, addend) = pointers[&offset];
        assert_eq!(target, DATA5, "name slot does not point into DATA5");
        assert!((addend as usize) < data5_size, "name outside DATA5");
        let bytes = &rel[data5 + addend as usize..];
        let end = bytes.iter().position(|&b| b == 0).expect("unterminated name");
        String::from_utf8(bytes[..end].to_vec()).expect("non-UTF-8 name")
    };
    let code_at = |offset: u32| -> u32 {
        let (target, addend) = pointers[&offset];
        assert_eq!(target, TEXT, "handler slot does not point into .text");
        addend
    };

    let names: Vec<String> = (0..SUBSCENES.len() as u32)
        .map(|index| name_at(SUBSCENE_TABLE + index * SUBSCENE_STRIDE + 0xc))
        .collect();
    assert_eq!(names, SUBSCENES);

    let race_result = SUBSCENE_TABLE
        + SUBSCENES.iter().position(|&n| n == "race_result").unwrap() as u32 * SUBSCENE_STRIDE;
    assert_eq!(code_at(race_result), 0x3b11c, "race_result.enter");
    assert_eq!(code_at(race_result + 4), 0x3b7d4, "race_result.main");
    assert_eq!(code_at(race_result + 8), 0x3c880, "race_result.exit");

    // The completion-flag store observed live sits inside race_result's main,
    // and the cup increment that consumes it inside its exit.
    assert!((0x3b7d4..0x3c880).contains(&0x3c0f8), "flag store is in main");
    assert!((0x3c880..0x3cdb0).contains(&0x3ccf8), "increment is in exit");

    // `race`'s main is what requests the results scene: the finish decision.
    let race = SUBSCENE_TABLE
        + SUBSCENES.iter().position(|&n| n == "race").unwrap() as u32 * SUBSCENE_STRIDE;
    let (race_main, race_exit) = (code_at(race + 4), code_at(race + 8));
    assert_eq!((race_main, race_exit), (0x3a330, 0x3aec4));
    assert!((race_main..race_exit).contains(&0x3a9e0), "scene request is in race.main");
}
