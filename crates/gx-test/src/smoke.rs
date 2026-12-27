//! Course smoke test orchestration over guest memory.
//!
//! Route (fzero-gx-online findings/133, re-addressed for the plain ISO): wait
//! for the attract race `000A/009C`, write `cfg+6 = course` and
//! `reqMode = 0002/FFFF`, then require MD_GAME, `residentStage == course`, the
//! loaded COLI buffer, and racer motion.

use std::collections::BTreeMap;
use std::time::Duration;

use serde::Serialize;

use crate::checks::ColiComparison;
use crate::guest::{BSS, DATA5, GuestMemory, MainRelSections, TEXT};
use crate::{Result, TestError};

/// main.rel section offsets (see the working notes runtime entry).
pub const CFG: (usize, u32) = (BSS, 0x3C30);
pub const MODE_STATE: (usize, u32) = (BSS, 0x960);
pub const REQ_MODE: (usize, u32) = (BSS, 0x968);
pub const RESIDENT_STAGE: (usize, u32) = (DATA5, 0x1DFAC);
/// `lis r3,ha` / `stw r25,lo(r3)` in loadColiCourse storing the COLI buffer.
pub const COLI_STORE: (usize, u32) = (TEXT, 0x13D0C);
pub const RACER_HEAD_OFFSET: u32 = 0x0022_7878;
pub const RACER_STRIDE: u32 = 0x620;
pub const RACER_POSITION: u32 = 0x7C;
/// Racer-block speed/progress-like value used as a live motion observation.
pub const RACER_SPEED: u32 = 0x94;
pub const ATTRACT_RACE: (u16, u16) = (0x000A, 0x009C);

pub trait Clock {
    fn elapsed(&self) -> Duration;
    fn sleep(&mut self, duration: Duration);
}

#[derive(Debug, Clone)]
pub struct Timing {
    pub poll: Duration,
    pub link_timeout: Duration,
    pub attract_timeout: Duration,
    pub attract_settle: Duration,
    pub stage_timeout: Duration,
    pub race_settle: Duration,
    pub motion_window: Duration,
    pub motion_sample: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            poll: Duration::from_millis(250),
            link_timeout: Duration::from_secs(300),
            attract_timeout: Duration::from_secs(300),
            attract_settle: Duration::from_secs(3),
            stage_timeout: Duration::from_secs(120),
            race_settle: Duration::from_secs(20),
            motion_window: Duration::from_secs(12),
            motion_sample: Duration::from_millis(500),
        }
    }
}

#[derive(Debug, Clone)]
pub struct SmokeSpec {
    pub course: u8,
    pub expect_coli: Option<Vec<u8>>,
    pub baseline_coli: Option<Vec<u8>>,
    /// Edited course length that must appear in game state outside the COLI.
    pub expect_track_length: Option<f32>,
    pub racers: usize,
    /// Minimum summed planar travel of the fastest racer over the window.
    pub min_travel: f32,
    pub timing: Timing,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct SmokeReport {
    pub course: u8,
    pub checks: BTreeMap<&'static str, bool>,
    pub main_rel: Option<BTreeMap<&'static str, String>>,
    pub entered_after_ms: Option<u128>,
    pub stage_after_ms: Option<u128>,
    pub resident_stage: Option<i16>,
    pub coli_buffer: Option<String>,
    pub coli: Option<ColiComparison>,
    pub checkpoint_active_states: Vec<crate::checks::CheckpointActiveStateSample>,
    pub track_length_copies: Option<Vec<String>>,
    /// Absolute endpoint progress delta for each identity-stable linked racer.
    pub track_progress: Vec<f32>,
    pub racer_frames: Vec<crate::telemetry::RacerFrame>,
    /// Racer-block +0x94 values sampled at the end of the motion window.
    pub racer_speeds: Vec<f32>,
    pub travel: Vec<f32>,
    pub passed: bool,
}

pub fn run_course_smoke(
    memory: &impl GuestMemory,
    spec: &SmokeSpec,
    clock: &mut impl Clock,
) -> Result<SmokeReport> {
    let mut report = SmokeReport {
        course: spec.course,
        ..SmokeReport::default()
    };
    let result = smoke_steps(memory, spec, clock, &mut report);
    report.passed =
        result.is_ok() && !report.checks.is_empty() && report.checks.values().all(|ok| *ok);
    result.map(|()| report)
}

/// Poll `condition` until it returns `Some` or `timeout` elapses.
fn wait_for<T>(
    clock: &mut impl Clock,
    poll: Duration,
    timeout: Duration,
    mut condition: impl FnMut() -> Result<Option<T>>,
) -> Result<Option<T>> {
    let deadline = clock.elapsed() + timeout;
    loop {
        if let Some(value) = condition()? {
            return Ok(Some(value));
        }
        if clock.elapsed() >= deadline {
            return Ok(None);
        }
        clock.sleep(poll);
    }
}

fn smoke_steps(
    memory: &impl GuestMemory,
    spec: &SmokeSpec,
    clock: &mut impl Clock,
    report: &mut SmokeReport,
) -> Result<()> {
    let timing = &spec.timing;
    let sections = wait_for(clock, timing.poll, timing.link_timeout, || {
        MainRelSections::resolve(memory)
    })?;
    report.checks.insert("main_rel_linked", sections.is_some());
    let Some(sections) = sections else {
        return Ok(());
    };
    let at = |(section, offset): (usize, u32)| sections.address(section, offset);
    report.main_rel = Some(BTreeMap::from([
        ("text", format!("{:#010x}", sections.addresses[TEXT])),
        ("data5", format!("{:#010x}", sections.addresses[DATA5])),
        ("bss", format!("{:#010x}", sections.addresses[BSS])),
    ]));
    let mode = || -> Result<(u16, u16)> {
        let word = memory.u32(at(MODE_STATE))?;
        Ok(((word >> 16) as u16, word as u16))
    };

    let attract = wait_for(clock, timing.poll, timing.attract_timeout, || {
        Ok((mode()? == ATTRACT_RACE).then_some(()))
    })?;
    report.checks.insert("attract", attract.is_some());
    if attract.is_none() {
        return Ok(());
    }
    clock.sleep(timing.attract_settle);

    let cfg_course = at(CFG) + 6;
    memory.write(cfg_course, &[spec.course])?;
    memory.write(at(REQ_MODE), &[0x00, 0x02, 0xFF, 0xFF])?;
    let poked = clock.elapsed();
    let entered = wait_for(clock, timing.poll, timing.stage_timeout, || {
        Ok((mode()?.0 == 2).then_some(()))
    })?;
    report.checks.insert("md_game", entered.is_some());
    if entered.is_none() {
        return Ok(());
    }
    report.entered_after_ms = Some((clock.elapsed() - poked).as_millis());

    let stage = wait_for(clock, timing.poll, timing.stage_timeout, || {
        let resident = memory.read(at(RESIDENT_STAGE), 2)?;
        Ok((resident == i16::from(spec.course).to_be_bytes()).then_some(()))
    })?;
    let resident = memory.read(at(RESIDENT_STAGE), 2)?;
    report.resident_stage = Some(i16::from_be_bytes([resident[0], resident[1]]));
    report.checks.insert("resident_stage", stage.is_some());
    if stage.is_none() {
        return Ok(());
    }
    report.stage_after_ms = Some((clock.elapsed() - poked).as_millis());
    clock.sleep(timing.race_settle);

    if let Some(expected) = &spec.expect_coli {
        let global = coli_global(memory, at(COLI_STORE))?;
        let base = memory.u32(global)?;
        report.coli_buffer = Some(format!("{base:#010x}"));
        let actual = memory.read(base, expected.len())?;
        let comparison =
            crate::checks::compare_coli(&actual, expected, base, spec.baseline_coli.as_deref());
        report
            .checks
            .insert("coli_header", comparison.header_matches());
        if spec.baseline_coli.is_some() {
            report
                .checks
                .insert("coli_edits_loaded", comparison.edits_loaded());
        }
        report.checkpoint_active_states =
            crate::checks::checkpoint_active_state_samples(&actual, expected, base);
        report.coli = Some(comparison);
    }

    let length = spec.expect_track_length.or_else(|| {
        spec.expect_coli
            .as_deref()
            .and_then(crate::checks::coli_track_length)
    });
    let end = clock.elapsed() + timing.motion_window;
    loop {
        report.racer_frames.push(crate::telemetry::observe(
            memory,
            &sections,
            spec.racers,
            clock.elapsed().as_millis(),
        )?);
        if clock.elapsed() >= end {
            break;
        }
        clock.sleep(timing.motion_sample);
    }
    let first = &report.racer_frames[0];
    let stable = report.racer_frames.iter().all(|frame| {
        crate::telemetry::same_identity(first, frame)
            && frame.mode >> 16 == 2
            && frame.resident_stage == i16::from(spec.course)
    });
    report.checks.insert("racer_identity_stable", stable);
    if let Some(length) = length {
        let matches = report.racer_frames.iter().all(|frame| {
            frame
                .racers
                .iter()
                .all(|racer| racer.course_length.to_bits() == length.to_bits())
        });
        report.checks.insert("track_length_propagated", matches);
        report.track_length_copies = Some(
            first
                .racers
                .iter()
                .map(|racer| format!("{:#010x}", racer.state + 0xfc))
                .collect(),
        );
    }
    report.track_progress = vec![0.0; first.racers.len()];
    if stable {
        let last = report.racer_frames.last().unwrap();
        for ((a, b), delta) in first
            .racers
            .iter()
            .zip(&last.racers)
            .zip(&mut report.track_progress)
        {
            *delta = (b.progress - a.progress).abs();
        }
    }
    if spec.expect_track_length.is_some() {
        report.checks.insert(
            "track_progress_advances",
            stable
                && report
                    .track_progress
                    .iter()
                    .any(|delta| delta.is_finite() && *delta > 1.0),
        );
    }
    let samples: Vec<_> = report
        .racer_frames
        .iter()
        .map(|frame| frame.racers.iter().map(|racer| racer.position).collect())
        .collect();
    // Compatibility field: these are velocity-X samples, not scalar speed.
    report.racer_speeds = report
        .racer_frames
        .last()
        .unwrap()
        .racers
        .iter()
        .map(|racer| racer.velocity[0])
        .collect();
    let speed_observed = report
        .racer_speeds
        .iter()
        .any(|speed| speed.is_finite() && speed.abs() > 1.0);
    report.checks.insert("racer_speed_observed", speed_observed);
    report.travel = crate::checks::planar_travel(&samples);
    let fastest = report.travel.iter().copied().fold(0.0f32, f32::max);
    report
        .checks
        .insert("racers_move", fastest > spec.min_travel);
    Ok(())
}

/// Decode `lis r3,ha` + `stw r25,lo(r3)` into the stored address.
fn coli_global(memory: &impl GuestMemory, store: u32) -> Result<u32> {
    let lis = memory.u32(store)?;
    let stw = memory.u32(store + 4)?;
    if lis >> 26 != 15 || stw >> 26 != 36 {
        return Err(TestError::Runtime(format!(
            "unexpected loadColiCourse store code {lis:08x} {stw:08x}"
        )));
    }
    let high = (lis & 0xFFFF) << 16;
    let low = i32::from(stw as u16 as i16);
    Ok(high.wrapping_add_signed(low))
}

#[cfg(test)]
mod tests;
