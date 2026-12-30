//! Build & Test straight into a race: a small patch of the game's own
//! code, given to Dolphin as an `[OnFrame]` patch in the test profile's
//! `GameSettings/GFZE01.ini` (no cheat handler and no "Enable Cheats"
//! needed). Nothing is pressed, so it works with any controller, and the
//! logos, the title screen and the menus are never shown.
//!
//! Once per frame (a hook on the first instruction of `VIWaitForRetrace`,
//! `0x8001AF64` in the GFZE01 DOL) the routine waits for the game's first
//! scene (the logos, `0x9E` of the title's mode), asks the mode manager
//! for the race mode, and on the first frame of that mode fills in the
//! race the way the menus do: the mode source (2 Time Attack, 3 practice),
//! the game's own race setup (`.text+0x3ED8C`: laps, stage, racers), one
//! player record (`.text+0x3EC88`: the machine) and `.text+0x3EF08`.
//! main.rel's sections are read from the game's module list
//! (`0x800030C8`), because built ISOs load it 0x80 higher than retail
//! does. Found and raced on 2026-10-07 (the working notes).

use std::path::Path;

/// The patch's name in the ini.
pub const NAME: &str = "$gx-forge: straight into the race";
/// What it was called when it only did Time Attacks (taken out with it).
const OLD_NAME: &str = "$gx-forge: straight into Time Attack";
/// Where the routine sits: low memory the game does not use. Not
/// `0x80001800`: Dolphin hooks `0x800018A8` for its own code handler.
const BASE: u32 = 0x8000_2100;
/// `VIWaitForRetrace`'s first instruction (`mflr r0`), replaced by a branch.
const HOOK: u32 = 0x8001_AF64;
/// Blue Falcon.
pub const MACHINE: u8 = 6;

/// How Build & Test enters the course once the game is up.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum TestEntry {
    /// Straight into a race against the computer on the built course, by
    /// the patch of the game's code: nothing is pressed.
    #[default]
    Race,
    /// Straight into a Time Attack, the same way.
    Direct,
    /// The game is not patched: its menus are the owner's.
    Menus,
}

impl TestEntry {
    pub const ALL: [TestEntry; 3] = [TestEntry::Race, TestEntry::Direct, TestEntry::Menus];

    pub fn label(self) -> &'static str {
        match self {
            TestEntry::Race => "Practice race",
            TestEntry::Direct => "Time Attack",
            TestEntry::Menus => "Menus",
        }
    }

    pub fn about(self) -> &'static str {
        match self {
            TestEntry::Race => "The game itself is patched for this test: it boots straight into a race against the computer on this course (no logos, title or menus; Blue Falcon). Nothing is pressed, so any controller works. The number of rivals is set below; a practice race has no last lap (use the Time Attack to see laps counted) unless the track has a goal elsewhere. The memory card is not read on the way",
            TestEntry::Direct => "As above, into a Time Attack (3 laps, no rivals). Records and ghosts are not kept: the memory card is not read on the way",
            TestEntry::Menus => "The game is left as it is and starts at its title screen: the menus are yours",
        }
    }

    /// The name it is remembered by (older names of the starts through
    /// the menus, taken out on 2026-10-07, fall to the default).
    pub fn to_setting(self) -> &'static str {
        match self {
            TestEntry::Race => "practice-direct",
            TestEntry::Direct => "time-attack-direct",
            TestEntry::Menus => "menus",
        }
    }

    pub fn from_setting(setting: &str) -> TestEntry {
        TestEntry::ALL.into_iter().find(|entry| entry.to_setting() == setting).unwrap_or_default()
    }
}

/// What the patched game starts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Race {
    TimeAttack,
    /// A race against `rivals` computer machines (1…29). The game's
    /// practice race never ends by itself: laps are counted per machine
    /// but nothing is done at the last one (the lap count only shows in
    /// the course intro).
    Practice { rivals: u8 },
}

/// A race to boot into.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Start {
    /// The course's stage number (the build's slot).
    pub stage: u8,
    pub machine: u8,
    pub race: Race,
    /// 3, or 1 where the race ends at a goal.
    pub laps: u8,
}

/// The routine (PowerPC, assembled from `docs/time-attack-patch.s`) as a
/// Time Attack on stage 9 with machine 6; the `*_AT` words carry the race.
const CODE: [u32; 96] = [
    0x9421FFA0, 0x7C0802A6, 0x90010064, 0x93E1005C, 0x93C10058, 0x93A10054,
    0x93810050, 0x3FE08000, 0x63FF20F0, 0x801F0000, 0x2C00FFFF, 0x41820130,
    0x3D808000, 0x818C30C8, 0x2C0C0000, 0x41820120, 0x800C0000, 0x2C000001,
    0x40820114, 0x816C0010, 0x83CB0008, 0x57DE003C, 0x838B0028, 0x83AB0030,
    0x801F0000, 0x2C00FFFE, 0x41820054, 0xA81D0960, 0x2C00000A, 0x408200E0,
    0xA81D0962, 0x2C00009E, 0x408200D4, 0x801D0968, 0x2C00FFFF, 0x408200C8,
    0x809F0000, 0x38840001, 0x909F0000, 0x2C040005, 0x418000BC, 0x3C000002,
    0x6000FFFF, 0x901D0968, 0x3800FFFE, 0x901F0000, 0x480000A4, 0xA81D0960,
    0x2C000002, 0x40820098, 0x38000002, 0x981C5B7C, 0x38600000, 0x38800003,
    0x38A00001, 0x38C00009, 0x38E00001, 0x39000001, 0x39200000, 0x3D9E0004,
    0x398CED8C, 0x7D8903A6, 0x4E800421, 0x3C000006, 0x60000100, 0x90010008,
    0x38004156, 0x9001000C, 0x3C002020, 0x60002032, 0x90010010, 0x38600001,
    0x38810008, 0x3D9E0004, 0x398CEC88, 0x7D8903A6, 0x4E800421, 0x38600001,
    0x3D9E0004, 0x398CEF08, 0x7D8903A6, 0x4E800421, 0x3800FFFF, 0x901F0000,
    0x4800000C, 0x38000000, 0x901F0000, 0x83810050, 0x83A10054, 0x83C10058,
    0x83E1005C, 0x80010064, 0x7C0803A6, 0x38210060, 0x7C0802A6, 0x48018CEC,
];
/// `li r0, mode source`.
const MODE_AT: usize = 50;
/// `li r4, laps`.
const LAPS_AT: usize = 53;
/// `li r6, stage`.
const STAGE_AT: usize = 55;
/// `li r8, racers`.
const RACERS_AT: usize = 57;
/// `lis r0, machine`.
const MACHINE_AT: usize = 63;

/// The patch's `[OnFrame]` lines for `start`.
pub fn patch_lines(start: Start) -> Vec<String> {
    // The race setup's second argument is the lap count (`cfg+4`): 3 as the
    // menus start a Time Attack (one racer). Mode 6 is what they make of
    // a practice race with a last lap.
    let (mode, racers) = match start.race {
        Race::TimeAttack => (2, 1),
        Race::Practice { rivals } => (if start.laps == 3 { 3 } else { 6 }, rivals.clamp(1, 29) + 1),
    };
    let mut code = CODE;
    code[MODE_AT] = 0x3800_0000 | mode;
    code[LAPS_AT] = 0x3880_0000 | u32::from(start.laps);
    code[STAGE_AT] = 0x38C0_0000 | u32::from(start.stage);
    code[RACERS_AT] = 0x3900_0000 | u32::from(racers);
    code[MACHINE_AT] = 0x3C00_0000 | u32::from(start.machine);
    let mut lines: Vec<String> = code.iter().zip(0u32..).map(|(word, i)| format!("0x{:08X}:dword:0x{word:08X}", BASE + 4 * i)).collect();
    // The hook: `b BASE` from HOOK (the routine ends with the replaced
    // instruction and a branch back to HOOK + 4).
    lines.push(format!("0x{HOOK:08X}:dword:0x{:08X}", 0x4800_0000 | (BASE.wrapping_sub(HOOK) & 0x03FF_FFFC)));
    lines
}

/// `ini` (a Dolphin game ini) with the patch put in (`Some`) or taken out
/// (`None`). Everything else in it is kept.
pub fn with_patch(ini: &str, patch: Option<Start>) -> String {
    // Without ours: its name wherever it is, and its lines under [OnFrame].
    let (mut out, mut section, mut ours) = (Vec::<String>::new(), String::new(), false);
    for line in ini.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            section = trimmed.to_string();
            ours = false;
        } else if trimmed == NAME || trimmed == OLD_NAME {
            ours = section == "[OnFrame]";
            continue;
        } else if trimmed.starts_with('$') {
            ours = false;
        }
        if !ours {
            out.push(line.to_string());
        }
    }
    if let Some(start) = patch {
        let mut add = |section: &str, lines: Vec<String>| match out.iter().position(|line| line.trim() == section) {
            Some(at) => {
                out.splice(at + 1..at + 1, lines);
            }
            None => {
                out.push(section.to_string());
                out.extend(lines);
            }
        };
        let mut body = vec![NAME.to_string()];
        body.extend(patch_lines(start));
        add("[OnFrame]", body);
        add("[OnFrame_Enabled]", vec![NAME.to_string()]);
    }
    let mut text = out.join("\n");
    if !text.is_empty() {
        text.push('\n');
    }
    text
}

/// Put the patch into (or take it out of) the Dolphin user folder
/// `profile`'s `GameSettings/GFZE01.ini`.
pub fn set_patch(profile: &Path, patch: Option<Start>) -> Result<(), String> {
    let file = profile.join("GameSettings/GFZE01.ini");
    let before = std::fs::read_to_string(&file).unwrap_or_default();
    let after = with_patch(&before, patch);
    if after == before {
        return Ok(());
    }
    let say = |error: std::io::Error| format!("{}: {error}", file.display());
    if let Some(folder) = file.parent() {
        std::fs::create_dir_all(folder).map_err(say)?;
    }
    std::fs::write(&file, after).map_err(say)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_patch_goes_into_a_game_ini_and_comes_out_leaving_the_rest() {
        let attack = |stage| Start { stage, machine: MACHINE, race: Race::TimeAttack, laps: 3 };
        let lines = patch_lines(attack(34));
        assert_eq!(lines.len(), 97);
        assert_eq!(lines[0], "0x80002100:dword:0x9421FFA0");
        assert_eq!(lines[STAGE_AT], format!("0x{:08X}:dword:0x38C00022", BASE + 4 * 55), "li r6, 34");
        assert_eq!(lines[96], "0x8001AF64:dword:0x4BFE719C", "b 0x80002100");
        // Stage 9 as a Time Attack is the routine as it was raced.
        let raced: Vec<String> = CODE.iter().zip(0u32..).map(|(word, i)| format!("0x{:08X}:dword:0x{word:08X}", BASE + 4 * i)).collect();
        assert_eq!(patch_lines(attack(9))[..96], raced[..]);
        // A practice race: its mode, laps and the player among the racers.
        let practice = patch_lines(Start { stage: 9, machine: 6, race: Race::Practice { rivals: 29 }, laps: 3 });
        assert_eq!((&practice[MODE_AT][17..], &practice[LAPS_AT][17..], &practice[RACERS_AT][17..]), ("0x38000003", "0x38800003", "0x3900001E"));
        let crowded = patch_lines(Start { stage: 9, machine: 6, race: Race::Practice { rivals: 200 }, laps: 1 });
        assert_eq!((&crowded[LAPS_AT][17..], &crowded[MODE_AT][17..]), ("0x38800001", "0x38000006"), "one goal, one lap");
        let pc = |race, laps| crate::dolphin::pc_start_env(Start { stage: 9, machine: 6, race, laps });
        assert_eq!((pc(Race::TimeAttack, 3), pc(Race::Practice { rivals: 9 }, 1)), ("9:2:1:6".into(), "9:3:10:6:1".into()));
        assert_eq!(&crowded[RACERS_AT][17..], "0x3900001E", "kept within what the game has");
        // The routine ends by doing what the hook replaced and going back.
        assert_eq!(CODE[94], 0x7C0802A6);
        assert_eq!(BASE + 4 * 95 + (CODE[95] & 0x03FF_FFFC), HOOK + 4);
        // No instruction of it sits on Dolphin's own hook address.
        const { assert!(BASE > 0x8000_18A8 && BASE + 4 * 96 < 0x8000_3000) };

        let own = "[Core]\nCPUThread = False\n[OnFrame]\n$Widescreen\n0x80001234:dword:0x60000000\n[OnFrame_Enabled]\n$Widescreen\n";
        let patched = with_patch(own, Some(attack(9)));
        assert!(patched.contains("[Core]\nCPUThread = False\n") && patched.contains("$Widescreen\n0x80001234:dword:0x60000000\n"), "{patched}");
        assert_eq!(patched.matches(NAME).count(), 2, "under [OnFrame] and [OnFrame_Enabled]");
        assert!(patched.contains(":dword:0x38C00009"));
        // Again with another stage: replaced, not doubled.
        let again = with_patch(&patched, Some(attack(1)));
        assert_eq!((again.matches(NAME).count(), again.matches(":dword:").count()), (2, 98));
        assert!(again.contains(":dword:0x38C00001") && !again.contains(":dword:0x38C00009"));
        // Out again, the earlier version's too: the owner's ini as it was.
        let older = again.replace(NAME, OLD_NAME);
        assert_eq!((with_patch(&again, None), with_patch(&older, None)), (own.to_string(), own.to_string()));
        assert_eq!(with_patch(&older, Some(attack(1))), again);
        // An empty ini gets the two sections; taking it out leaves them empty.
        let fresh = with_patch("", Some(attack(9)));
        assert!(fresh.starts_with(&format!("[OnFrame]\n{NAME}\n0x80002100")) && fresh.trim_end().ends_with(NAME));
        assert_eq!(with_patch(&fresh, None), "[OnFrame]\n[OnFrame_Enabled]\n");

        let dir = tempfile::tempdir().unwrap();
        set_patch(dir.path(), None).unwrap();
        assert!(!dir.path().join("GameSettings").exists(), "nothing to take out: nothing written");
        set_patch(dir.path(), Some(attack(9))).unwrap();
        assert_eq!(std::fs::read_to_string(dir.path().join("GameSettings/GFZE01.ini")).unwrap(), fresh);
    }

    #[test]
    fn the_starts_are_remembered_by_name_and_the_old_menu_starts_fall_to_the_default() {
        assert!(TestEntry::ALL.into_iter().all(|entry| TestEntry::from_setting(entry.to_setting()) == entry));
        assert_eq!((TestEntry::from_setting("practice-menus"), TestEntry::from_setting("time-attack-menus"), TestEntry::from_setting("menus")), (TestEntry::Race, TestEntry::Race, TestEntry::Menus));
        assert_eq!(TestEntry::ALL.map(TestEntry::label), ["Practice race", "Time Attack", "Menus"]);
    }

    /// For a check in a real Dolphin (not part of the suite): puts a
    /// practice race on `GX_PATCH_STAGE` into the profile `GX_PATCH_PROFILE`.
    #[test]
    #[ignore]
    fn live_patch() {
        let profile = std::path::PathBuf::from(std::env::var("GX_PATCH_PROFILE").unwrap());
        let stage: u8 = std::env::var("GX_PATCH_STAGE").unwrap().parse().unwrap();
        set_patch(&profile, Some(Start { stage, machine: MACHINE, race: Race::Practice { rivals: 9 }, laps: 3 })).unwrap();
    }
}
