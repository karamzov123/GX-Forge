//! Identity-bound runtime observations, not a completed-race acceptance test.
//!
//! Retail main.rel: fn_1_86254 indexes BSS+0x6d838 with stride 0x620;
//! fn_1_8627c returns machine+0x49c. The length/progress producers use
//! that pointee's +0xfc/+0x100. Never discover these fields by value scanning.
//!
//! Every BSS constant below is a **section-relative** offset resolved per boot
//! through [`MainRelSections`]. main.rel's load base is heap-dependent and two
//! live layouts 0x2c0 apart are known, so an absolute address observed in one
//! boot is never a valid offset, and a delta between two absolute layouts is
//! never an offset correction. working notes "2026-09-21-race-end-static-derivation"
//! records the relocation-level derivation these constants must agree with.
use serde::{Deserialize, Serialize};

use crate::guest::{BSS, GuestMemory, MEM1_BASE, MEM1_SIZE, MainRelSections};
use crate::{Result, TestError};

pub const MACHINE_ROOT: u32 = 0x6d838;
pub const MACHINE_COUNT: u32 = 0x6d84a;
pub const MACHINE_STRIDE: u32 = 0x620;
pub const HUMAN_COUNT: u32 = 0x3c38;
/// Race-end gate byte, `r28 + 0x10` in the MD_GAME race-end block.
pub const RACE_GATE: u32 = 0x3c10;
/// Race-over byte, `r30 + 0x3058`. The race-end block is its only writer of 1.
pub const FINISH_MARKER: u32 = 0x26c58;
/// `reqMode`, written by the race-end block through an ADDR16_HA/LO pair.
pub const REQUEST_MODE: u32 = 0x968;
/// Return-mode source, `r28 + 0x17f4`, copied into [`REQUEST_MODE`].
pub const REQUEST_SOURCE: u32 = 0x53f4;
/// The configuration object the race-end block addresses as `r28`.
pub const CONFIG_OBJECT: u32 = 0x3c00;
/// Set to 1 when a race completes, and the gate on every `raceIndex + 1` in
/// the module. Producer `.text+0x3c0f8` and consumer `.text+0x3ccf8` were both
/// caught live in one frame of a finished Grand Prix race; see
/// working notes "2026-09-21-cup-advance-chain". This is the only observed
/// race-completion signal: `FINISH_MARKER` is never set on this path.
pub const CUP_ADVANCE_FLAG: u32 = 0x25e6c;
/// `cfg = config + 0x30`; `currentCourse()` reads `cfg[0xa6]`/`cfg[0xa7]` and
/// falls back to `cfg[6]` only when the cup id is 0xff.
pub const CUP_ID: u32 = 0x3cd6;
pub const RACE_INDEX: u32 = 0x3cd7;
/// `.text` offset of the race-end block's `lbz r0, 0x10(r28)`.
pub const RACE_END_BLOCK: u32 = 0x37984;
/// `.text` offset of the race-end block's `stb r3, 0x3058(r30)` with `r3 == 1`.
pub const RACE_END_STORE: u32 = 0x3798c;
/// Unresolved absolute addresses, valid only for the layout they were sampled
/// in. Neither has a proven section and offset, and neither is a mode-machine
/// scene: `SCENE_ID` reads 1 for a whole race while mode reads `0x0002_0024`.
/// Do not build a finish claim on either until both are section-resolved.
pub const SCENE_ID: u32 = 0x8035_2740;
pub const FRAME_COUNTER: u32 = 0x8034_5f08;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RacerObservation {
    pub machine: u32,
    pub state: u32,
    pub entrant_id: u16,
    pub machine_id: u16,
    pub flags: u32,
    pub position: [f32; 3],
    /// Raw machine +0x94 vector. Not scalar speed in km/h.
    pub velocity: [f32; 3],
    pub course_length: f32,
    pub progress: f32,
    /// Raw counters only; displayed lap numbering and finish remain unproven.
    pub latest_lap_counter: u32,
    pub current_lap_counter: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RacerFrame {
    pub elapsed_ms: u128,
    pub mode: u32,
    pub resident_stage: i16,
    pub human_count: u8,
    pub race_gate: u8,
    pub finish_marker: u8,
    pub request_mode: u16,
    pub request_source: u16,
    #[serde(default)]
    pub cup_advance_flag: u32,
    #[serde(default)]
    pub cup_id: u8,
    #[serde(default)]
    pub race_index: u8,
    #[serde(default)]
    pub scene_id: i16,
    #[serde(default)]
    pub frame_counter: u32,
    pub root: u32,
    pub count: u8,
    pub racers: Vec<RacerObservation>,
}

fn checked_range(address: u32, len: u32) -> Result<()> {
    if !address.is_multiple_of(4)
        || address < MEM1_BASE
        || !address
            .checked_add(len)
            .is_some_and(|end| end <= MEM1_BASE + MEM1_SIZE)
    {
        return Err(TestError::OutOfRange {
            addr: address,
            len: len as usize,
        });
    }
    Ok(())
}

pub fn observe(
    memory: &impl GuestMemory,
    sections: &MainRelSections,
    requested: usize,
    elapsed_ms: u128,
) -> Result<RacerFrame> {
    if !(1..=30).contains(&requested) {
        return Err(TestError::Runtime(
            "racer sample count must be 1..=30".into(),
        ));
    }
    let root_address = sections.address(BSS, MACHINE_ROOT);
    let count_address = sections.address(BSS, MACHINE_COUNT);
    let root = memory.u32(root_address)?;
    let count = memory.read(count_address, 1)?[0];
    if !(1..=30).contains(&count) {
        return Err(TestError::Runtime(format!(
            "invalid active machine count {count}"
        )));
    }
    checked_range(root, u32::from(count) * MACHINE_STRIDE)?;
    let mut racers = Vec::with_capacity(requested.min(usize::from(count)));
    for index in 0..requested.min(usize::from(count)) {
        let machine = root + index as u32 * MACHINE_STRIDE;
        let bytes = memory.read(machine, MACHINE_STRIDE as usize)?;
        if bytes.len() != MACHINE_STRIDE as usize {
            return Err(TestError::Runtime("short machine read".into()));
        }
        let word = |offset| u32::from_be_bytes(bytes[offset..offset + 4].try_into().unwrap());
        let half = |offset| u16::from_be_bytes(bytes[offset..offset + 2].try_into().unwrap());
        let vector =
            |offset: usize| [0usize, 4, 8].map(|delta| f32::from_bits(word(offset + delta)));
        let state = word(0x49c);
        if !machine.is_multiple_of(4) || !state.is_multiple_of(4) {
            return Err(TestError::Runtime(format!(
                "misaligned machine/state at {machine:#x}"
            )));
        }
        checked_range(state, 0x120)?;
        let fields = memory.read(state + 0xfc, 0x24)?;
        if fields.len() != 0x24 {
            return Err(TestError::Runtime("short progression-state read".into()));
        }
        let field = |offset| u32::from_be_bytes(fields[offset..offset + 4].try_into().unwrap());
        let observation = RacerObservation {
            machine,
            state,
            entrant_id: half(4),
            machine_id: half(6),
            flags: word(0),
            position: vector(0x7c),
            velocity: vector(0x94),
            course_length: f32::from_bits(field(0)),
            progress: f32::from_bits(field(4)),
            latest_lap_counter: field(0x1c),
            current_lap_counter: field(0x20),
        };
        if !observation
            .position
            .iter()
            .chain(&observation.velocity)
            .all(|v| v.is_finite())
            || !observation.course_length.is_finite()
            || observation.course_length <= 0.0
            || !observation.progress.is_finite()
        {
            return Err(TestError::Runtime(format!(
                "non-finite or invalid racer state at {machine:#x}"
            )));
        }
        if memory.u32(machine + 0x49c)? != state {
            return Err(TestError::Runtime(
                "racer state changed during observation".into(),
            ));
        }
        racers.push(observation);
    }
    // Live process reads are not atomic. Detect root replacement, never silently
    // combine two different allocations into a motion/progress result.
    if memory.u32(root_address)? != root || memory.read(count_address, 1)?[0] != count {
        return Err(TestError::Runtime(
            "machine array changed during observation".into(),
        ));
    }
    let stage = memory.read(sections.address(crate::guest::DATA5, 0x1dfac), 2)?;
    Ok(RacerFrame {
        elapsed_ms,
        root,
        count,
        racers,
        mode: memory.u32(sections.address(BSS, 0x960))?,
        resident_stage: i16::from_be_bytes([stage[0], stage[1]]),
        human_count: memory.read(sections.address(BSS, HUMAN_COUNT), 1)?[0],
        race_gate: memory.read(sections.address(BSS, RACE_GATE), 1)?[0],
        finish_marker: memory.read(sections.address(BSS, FINISH_MARKER), 1)?[0],
        request_mode: {
            let bytes = memory.read(sections.address(BSS, REQUEST_MODE), 2)?;
            u16::from_be_bytes([bytes[0], bytes[1]])
        },
        request_source: {
            let bytes = memory.read(sections.address(BSS, REQUEST_SOURCE), 2)?;
            u16::from_be_bytes([bytes[0], bytes[1]])
        },
        cup_advance_flag: memory.u32(sections.address(BSS, CUP_ADVANCE_FLAG))?,
        cup_id: memory.read(sections.address(BSS, CUP_ID), 1)?[0],
        race_index: memory.read(sections.address(BSS, RACE_INDEX), 1)?[0],
        scene_id: {
            let bytes = memory.read(SCENE_ID, 2)?;
            i16::from_be_bytes([bytes[0], bytes[1]])
        },
        frame_counter: memory.u32(FRAME_COUNTER)?,
    })
}

pub fn same_identity(a: &RacerFrame, b: &RacerFrame) -> bool {
    a.root == b.root
        && a.count == b.count
        && a.racers.len() == b.racers.len()
        && a.racers.iter().zip(&b.racers).all(|(a, b)| {
            (a.machine, a.state, a.entrant_id, a.machine_id)
                == (b.machine, b.state, b.entrant_id, b.machine_id)
        })
}

/// Evidence from a natural one-player race crossing the start/finish line.
///
/// This is intentionally a pure validator over identity-bound observations. It
/// does not claim that the counters or progress field have broader semantics,
/// and it is separate from the forced-attract smoke path.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct NaturalLapEvidence {
    pub before_frame: usize,
    pub after_frame: usize,
    pub racer_index: usize,
    pub progress_before: f32,
    pub progress_after: f32,
    pub lap_before: u32,
    pub lap_after: u32,
}

pub fn natural_lap_evidence(
    frames: &[RacerFrame],
    expected_course_length: f32,
    expected_stage: i16,
) -> Result<NaturalLapEvidence> {
    if !expected_course_length.is_finite() || expected_course_length <= 0.0 {
        return Err(TestError::Runtime(
            "natural lap evidence requires a finite positive course length".into(),
        ));
    }
    let Some(start) = frames.iter().position(|frame| {
        frame.mode == 0x0002_0024
            && frame.resident_stage == expected_stage
            && frame.human_count == 1
            && !frame.racers.is_empty()
            && frame.racers.iter().all(|racer| {
                racer.course_length.is_finite()
                    && racer.course_length.to_bits() == expected_course_length.to_bits()
            })
    }) else {
        return Err(TestError::Runtime(
            "natural lap evidence did not reach a natural race".into(),
        ));
    };
    let first = &frames[start];
    let mut race = vec![first];
    for frame in &frames[start + 1..] {
        if frame.mode != 0x0002_0024
            || frame.resident_stage != expected_stage
            || frame.human_count != 1
            || frame.racers.is_empty()
            || frame.racers.iter().any(|racer| {
                !racer.course_length.is_finite()
                    || racer.course_length.to_bits() != expected_course_length.to_bits()
            })
        {
            break;
        }
        if !same_identity(first, frame) {
            return Err(TestError::Runtime(
                "natural lap evidence racer identity changed".into(),
            ));
        }
        race.push(frame);
    }
    if race.len() < 2 {
        return Err(TestError::Runtime(
            "natural lap evidence requires at least two stable race frames".into(),
        ));
    }

    let near_finish = expected_course_length * 0.9;
    let after_start = expected_course_length * 0.2;
    for (before_frame, pair) in race.windows(2).enumerate() {
        for (racer_index, (before, after)) in pair[0].racers.iter().zip(&pair[1].racers).enumerate()
        {
            if before.progress.is_finite()
                && after.progress.is_finite()
                && before.progress >= near_finish
                && after.progress >= 0.0
                && after.progress <= after_start
                && before.latest_lap_counter != u32::MAX
                && before.current_lap_counter != u32::MAX
                && after.latest_lap_counter > before.latest_lap_counter
                && after.current_lap_counter > before.current_lap_counter
            {
                return Ok(NaturalLapEvidence {
                    before_frame: start + before_frame,
                    after_frame: start + before_frame + 1,
                    racer_index,
                    progress_before: before.progress,
                    progress_after: after.progress,
                    lap_before: before.current_lap_counter,
                    lap_after: after.current_lap_counter,
                });
            }
        }
    }
    Err(TestError::Runtime(
        "no natural lap transition was observed".into(),
    ))
}

/// Evidence that a natural race actually completed.
///
/// `CUP_ADVANCE_FLAG` is the one signal with a producer and a consumer that
/// were both observed live: `.text+0x3c0f8` sets it to 1 when a race ends, and
/// `.text+0x3ccf8` reads it to increment `cfg[0xa7]`. This validator only
/// reports the transition and the cup state around it; it does not claim the
/// flag means anything else, and it does not replace [`natural_lap_evidence`],
/// which is about crossing the line rather than finishing.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct RaceCompletionEvidence {
    pub before_frame: usize,
    pub after_frame: usize,
    pub cup_id: u8,
    pub race_index_before: u8,
    pub race_index_after: u8,
}

pub fn race_completion_evidence(
    frames: &[RacerFrame],
    expected_stage: i16,
) -> Result<RaceCompletionEvidence> {
    let in_race = |frame: &RacerFrame| {
        frame.mode == 0x0002_0024
            && frame.resident_stage == expected_stage
            && frame.human_count == 1
            && !frame.racers.is_empty()
    };
    let Some(start) = frames.iter().position(in_race) else {
        return Err(TestError::Runtime(
            "race completion evidence did not reach a natural race".into(),
        ));
    };
    let first = &frames[start];
    if first.cup_advance_flag != 0 {
        return Err(TestError::Runtime(
            "race completion evidence requires the flag clear when the race starts".into(),
        ));
    }
    for (offset, pair) in frames[start..].windows(2).enumerate() {
        let (before, after) = (&pair[0], &pair[1]);
        if !in_race(before) || !in_race(after) {
            break;
        }
        if !same_identity(first, before) {
            return Err(TestError::Runtime(
                "race completion evidence racer identity changed".into(),
            ));
        }
        if before.cup_advance_flag == 0 && after.cup_advance_flag == 1 {
            return Ok(RaceCompletionEvidence {
                before_frame: start + offset,
                after_frame: start + offset + 1,
                cup_id: after.cup_id,
                race_index_before: before.race_index,
                race_index_after: after.race_index,
            });
        }
    }
    Err(TestError::Runtime(
        "no race completion transition was observed".into(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn racer(progress: f32, latest: u32, current: u32) -> RacerObservation {
        RacerObservation {
            machine: 0x80c3_4dc0,
            state: 0x80c3_5940,
            entrant_id: 0,
            machine_id: 6,
            flags: 0,
            position: [progress, 0.0, 0.0],
            velocity: [10.0, 0.0, 0.0],
            course_length: 7958.783,
            progress,
            latest_lap_counter: latest,
            current_lap_counter: current,
        }
    }

    fn frame(elapsed_ms: u128, racer: RacerObservation) -> RacerFrame {
        RacerFrame {
            elapsed_ms,
            mode: 0x0002_0024,
            resident_stage: 1,
            human_count: 1,
            race_gate: 0,
            cup_advance_flag: 0,
            cup_id: 0xff,
            race_index: 0,
            finish_marker: 1,
            request_mode: 0,
            request_source: 0,
            scene_id: 36,
            frame_counter: 100,
            root: 0x80c3_4dc0,
            count: 1,
            racers: vec![racer],
        }
    }

    fn completion_frames(flags: &[u32]) -> Vec<RacerFrame> {
        flags
            .iter()
            .enumerate()
            .map(|(index, &flag)| {
                let mut f = frame(index as u128 * 250, racer(100.0 * index as f32, 0, 0));
                f.cup_advance_flag = flag;
                f.cup_id = 1;
                f.race_index = if flag == 0 { 0 } else { 1 };
                f
            })
            .collect()
    }

    #[test]
    fn race_completion_reports_the_flag_transition_and_the_cup_state() {
        let frames = completion_frames(&[0, 0, 0, 1, 1]);
        let evidence = race_completion_evidence(&frames, 1).unwrap();
        assert_eq!(evidence.before_frame, 2);
        assert_eq!(evidence.after_frame, 3);
        assert_eq!(evidence.cup_id, 1);
        assert_eq!(evidence.race_index_before, 0);
        assert_eq!(evidence.race_index_after, 1);
    }

    #[test]
    fn race_completion_rejects_a_race_that_never_finishes() {
        let frames = completion_frames(&[0, 0, 0, 0]);
        assert!(race_completion_evidence(&frames, 1).is_err());
    }

    #[test]
    fn race_completion_rejects_a_flag_already_set_at_the_start() {
        let frames = completion_frames(&[1, 1, 1]);
        assert!(race_completion_evidence(&frames, 1).is_err());
    }

    #[test]
    fn race_completion_rejects_a_capture_that_never_reaches_a_race() {
        let mut frames = completion_frames(&[0, 0, 1]);
        for f in &mut frames {
            f.mode = 0x000a_009c;
        }
        assert!(race_completion_evidence(&frames, 1).is_err());
    }

    #[test]
    fn race_completion_rejects_a_changed_racer_identity() {
        let mut frames = completion_frames(&[0, 0, 0, 1]);
        frames[2].racers[0].machine = 0x80c4_0000;
        assert!(race_completion_evidence(&frames, 1).is_err());
    }

    #[test]
    fn natural_lap_evidence_accepts_identity_stable_wrap_and_counter_increment() {
        let frames = vec![
            frame(0, racer(7933.08, 0, 0)),
            frame(250, racer(21.28, 1, 1)),
        ];

        let evidence = natural_lap_evidence(&frames, 7958.783, 1).unwrap();

        assert_eq!(evidence.before_frame, 0);
        assert_eq!(evidence.after_frame, 1);
        assert_eq!(evidence.racer_index, 0);
        assert_eq!(evidence.lap_before, 0);
        assert_eq!(evidence.lap_after, 1);
    }

    #[test]
    fn natural_lap_evidence_ignores_title_and_loading_prelude() {
        let mut prelude = frame(0, racer(0.0, u32::MAX, u32::MAX));
        prelude.mode = 0x000a_009c;
        prelude.human_count = 0;
        prelude.racers[0].course_length = 0.0;
        let frames = vec![
            prelude,
            frame(100, racer(7933.08, 0, 0)),
            frame(350, racer(21.28, 1, 1)),
        ];

        let evidence = natural_lap_evidence(&frames, 7958.783, 1).unwrap();

        assert_eq!(evidence.before_frame, 1);
        assert_eq!(evidence.after_frame, 2);
    }
    #[test]
    fn natural_lap_evidence_rejects_motion_without_a_wrap() {
        let frames = vec![frame(0, racer(100.0, 0, 0)), frame(250, racer(200.0, 0, 0))];

        let error = natural_lap_evidence(&frames, 7958.783, 1).unwrap_err();

        assert!(error.to_string().contains("no natural lap transition"));
    }

    #[test]
    fn natural_lap_evidence_rejects_changed_identity() {
        let mut changed = racer(21.28, 1, 1);
        changed.state += 0x200;
        let frames = vec![frame(0, racer(7933.08, 0, 0)), frame(250, changed)];

        let error = natural_lap_evidence(&frames, 7958.783, 1).unwrap_err();

        assert!(error.to_string().contains("identity changed"));
    }

    #[test]
    fn natural_lap_evidence_rejects_sentinel_counter_transition() {
        let frames = vec![
            frame(0, racer(7933.08, u32::MAX, u32::MAX)),
            frame(250, racer(21.28, 0, 0)),
        ];

        let error = natural_lap_evidence(&frames, 7958.783, 1).unwrap_err();

        assert!(error.to_string().contains("no natural lap transition"));
    }
}
