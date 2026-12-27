use super::*;
use crate::TestError;
use crate::guest::{
    MAIN_REL_ID, MAIN_REL_SECTIONS, MAIN_REL_TEXT_SIZE, MEM1_BASE, MEM1_SIZE, MODULE_QUEUE,
};
use std::cell::RefCell;
use std::rc::Rc;

const MODULE: u32 = 0x801B_A6A0;
const TEXT_AT: u32 = 0x801B_A77C;
const DATA5_AT: u32 = 0x8032_7CA0;
const BSS_AT: u32 = 0x8037_46E0;
const COLI_GLOBAL: u32 = 0x8037_82C0;
const COLI_AT: u32 = 0x806E_F2A0;
const RACERS_AT: u32 = 0x8090_0000;
const STATES_AT: u32 = 0x80a0_0000;

/// A tiny simulated GFZE01: time advances only through the fake clock.
struct Game {
    ram: Vec<u8>,
    now: Duration,
    poked_at: Option<Duration>,
    coli: Vec<u8>,
    honour_course: bool,
    racers_move: bool,
    progress_moves: bool,
    stale_length: Option<f32>,
}

impl Game {
    fn put(&mut self, addr: u32, bytes: &[u8]) {
        let at = (addr - MEM1_BASE) as usize;
        self.ram[at..at + bytes.len()].copy_from_slice(bytes);
    }
    fn get(&self, addr: u32, len: usize) -> &[u8] {
        let at = (addr - MEM1_BASE) as usize;
        &self.ram[at..at + len]
    }
    fn step(&mut self) {
        let t = self.now;
        if let Some(length) = self.stale_length {
            self.put(0x80b0_0000, &length.to_be_bytes());
            self.put(0x80b0_0004, &(t.as_millis() as f32).to_be_bytes());
        }
        if t >= Duration::from_secs(1) && self.get(MODULE_QUEUE, 4) == [0; 4] {
            let table = MODULE + 0x40;
            self.put(MODULE_QUEUE, &MODULE.to_be_bytes());
            self.put(MODULE, &MAIN_REL_ID.to_be_bytes());
            self.put(MODULE + 0x0C, &MAIN_REL_SECTIONS.to_be_bytes());
            self.put(MODULE + 0x10, &table.to_be_bytes());
            self.put(table + 8, &(TEXT_AT | 1).to_be_bytes());
            self.put(table + 12, &MAIN_REL_TEXT_SIZE.to_be_bytes());
            self.put(table + 40, &DATA5_AT.to_be_bytes());
            self.put(table + 48, &BSS_AT.to_be_bytes());
            // lis r3,0x8038 ; stw r25,-0x7D40(r3)  => 0x803782C0
            self.put(TEXT_AT + 0x13D0C, &0x3C60_8038u32.to_be_bytes());
            self.put(TEXT_AT + 0x13D10, &0x9323_82C0u32.to_be_bytes());
            self.put(
                BSS_AT + crate::telemetry::MACHINE_ROOT,
                &RACERS_AT.to_be_bytes(),
            );
            self.put(BSS_AT + crate::telemetry::MACHINE_COUNT, &[4]);
            for racer in 0..4 {
                self.put(
                    RACERS_AT + racer * RACER_STRIDE + 0x49c,
                    &(STATES_AT + racer * 0x200).to_be_bytes(),
                );
            }
        }
        if t >= Duration::from_secs(2) && self.poked_at.is_none() {
            self.put(BSS_AT + 0x960, &[0x00, 0x0A, 0x00, 0x9C]);
            if self.get(BSS_AT + 0x968, 2) == [0, 2] {
                self.poked_at = Some(t);
            }
        }
        if let Some(poked) = self.poked_at {
            if t >= poked + Duration::from_secs(1) {
                self.put(BSS_AT + 0x960, &[0x00, 0x02, 0x00, 0x24]);
            }
            if t >= poked + Duration::from_secs(3) {
                let course = if self.honour_course {
                    self.get(BSS_AT + 0x3C30 + 6, 1)[0]
                } else {
                    9
                };
                self.put(DATA5_AT + 0x1DFAC, &i16::from(course).to_be_bytes());
                let mut loaded = self.coli.clone();
                let pointer = u32::from_be_bytes(loaded[4..8].try_into().unwrap()) + COLI_AT;
                loaded[4..8].copy_from_slice(&pointer.to_be_bytes());
                self.put(COLI_AT, &loaded);
                self.put(COLI_GLOBAL, &COLI_AT.to_be_bytes());
            }
            if t >= poked + Duration::from_secs(4) {
                // Race init copies the course length into racer track state.
                for racer in 0..4 {
                    self.put(STATES_AT + racer * 0x200 + 0xFC, &7777.25f32.to_be_bytes());
                    if self.progress_moves {
                        let progress = (t.as_millis() as f32) / 100.0;
                        self.put(STATES_AT + racer * 0x200 + 0x100, &progress.to_be_bytes());
                    }
                }
            }
            if self.racers_move {
                let x = (t.as_millis() as f32) / 10.0;
                let speed = (t.as_millis() as f32) / 100.0;
                for racer in 0..4 {
                    self.put(
                        RACERS_AT + racer * RACER_STRIDE + RACER_SPEED,
                        &speed.to_be_bytes(),
                    );
                    self.put(
                        RACERS_AT + racer * RACER_STRIDE + RACER_POSITION,
                        &x.to_be_bytes(),
                    );
                }
            }
        }
    }
}

#[derive(Clone)]
struct Sim(Rc<RefCell<Game>>);

impl GuestMemory for Sim {
    fn read(&self, addr: u32, len: usize) -> crate::Result<Vec<u8>> {
        let game = self.0.borrow();
        let at = addr.wrapping_sub(MEM1_BASE) as usize;
        if addr < MEM1_BASE || at + len > MEM1_SIZE as usize {
            return Err(TestError::OutOfRange { addr, len });
        }
        Ok(game.ram[at..at + len].to_vec())
    }
    fn write(&self, addr: u32, data: &[u8]) -> crate::Result<()> {
        self.0.borrow_mut().put(addr, data);
        Ok(())
    }
}

impl Clock for Sim {
    fn elapsed(&self) -> Duration {
        self.0.borrow().now
    }
    fn sleep(&mut self, duration: Duration) {
        let mut game = self.0.borrow_mut();
        game.now += duration;
        game.step();
    }
}

fn coli() -> Vec<u8> {
    let mut bytes = vec![0u8; 0x100];
    bytes[4..8].copy_from_slice(&0x40u32.to_be_bytes());
    bytes[0xF0] = 0x47;
    bytes
}

fn sim(honour_course: bool, racers_move: bool) -> Sim {
    Sim(Rc::new(RefCell::new(Game {
        ram: vec![0; MEM1_SIZE as usize],
        now: Duration::ZERO,
        poked_at: None,
        coli: coli(),
        honour_course,
        racers_move,
        progress_moves: racers_move,
        stale_length: None,
    })))
}

fn spec() -> SmokeSpec {
    let mut baseline = coli();
    baseline[0xF0] = 0;
    SmokeSpec {
        course: 8,
        expect_coli: Some(coli()),
        baseline_coli: Some(baseline),
        expect_track_length: None,
        racers: 4,
        min_travel: 1.0,
        timing: Timing {
            poll: Duration::from_millis(250),
            link_timeout: Duration::from_secs(30),
            attract_timeout: Duration::from_secs(30),
            attract_settle: Duration::from_secs(1),
            stage_timeout: Duration::from_secs(30),
            race_settle: Duration::from_secs(1),
            motion_window: Duration::from_secs(2),
            motion_sample: Duration::from_millis(500),
        },
    }
}

#[test]
fn passes_when_course_loads_with_edits_and_racers_move() {
    let mut game = sim(true, true);
    let memory = game.clone();
    let report = run_course_smoke(&memory, &spec(), &mut game).unwrap();
    assert!(report.passed, "{report:?}");
    assert_eq!(report.resident_stage, Some(8));
    assert_eq!(report.coli_buffer.as_deref(), Some("0x806ef2a0"));
    let coli = report.coli.unwrap();
    assert_eq!((coli.relocated_words, coli.edited_bytes_loaded), (1, 1));
    assert_eq!(report.travel.len(), 4);
    for check in [
        "main_rel_linked",
        "attract",
        "md_game",
        "resident_stage",
        "coli_header",
        "coli_edits_loaded",
        "racer_speed_observed",
        "racers_move",
    ] {
        assert_eq!(report.checks.get(check), Some(&true), "{check}");
    }
}

#[test]
fn fails_when_the_game_ignores_the_forced_course() {
    let mut game = sim(false, true);
    let memory = game.clone();
    let report = run_course_smoke(&memory, &spec(), &mut game).unwrap();
    assert!(!report.passed);
    assert_eq!(report.checks.get("resident_stage"), Some(&false));
}

#[test]
fn fails_when_racers_do_not_move() {
    let mut game = sim(true, false);
    let memory = game.clone();
    let report = run_course_smoke(&memory, &spec(), &mut game).unwrap();
    assert!(!report.passed);
    assert_eq!(report.checks.get("racers_move"), Some(&false));
}

#[test]
fn fails_when_main_rel_never_links() {
    let game = sim(true, true);
    let memory = game.clone();
    let mut frozen = FrozenClock(Duration::ZERO);
    let report = run_course_smoke(&memory, &spec(), &mut frozen).unwrap();
    assert!(!report.passed);
    assert_eq!(report.checks.get("main_rel_linked"), Some(&false));
}

/// Advances time without the game ever stepping.
struct FrozenClock(Duration);

impl Clock for FrozenClock {
    fn elapsed(&self) -> Duration {
        self.0
    }
    fn sleep(&mut self, duration: Duration) {
        self.0 += duration;
    }
}

#[test]
fn checks_that_the_expected_track_length_reaches_game_state() {
    let mut game = sim(true, true);
    let memory = game.clone();
    let mut expecting = spec();
    expecting.expect_track_length = Some(7777.25);
    let report = run_course_smoke(&memory, &expecting, &mut game).unwrap();
    assert_eq!(
        report.checks.get("track_length_propagated"),
        Some(&true),
        "{report:?}"
    );
    assert_eq!(report.track_length_copies.as_ref().unwrap().len(), 4);

    let mut game = sim(true, true);
    let memory = game.clone();
    expecting.expect_track_length = Some(1234.5);
    let report = run_course_smoke(&memory, &expecting, &mut game).unwrap();
    assert_eq!(report.checks.get("track_length_propagated"), Some(&false));
    assert!(!report.passed);
}

fn coli_with_length(length: f32) -> Vec<u8> {
    let mut bytes = coli();
    bytes[0x90..0x94].copy_from_slice(&0xF8u32.to_be_bytes());
    bytes[0xF8..0xFC].copy_from_slice(&length.to_be_bytes());
    bytes
}

#[test]
fn checks_track_progress_beside_the_course_length_from_the_coli() {
    let run = |racers_move| {
        let mut game = sim(true, racers_move);
        game.0.borrow_mut().coli = coli_with_length(7777.25);
        let memory = game.clone();
        let mut expecting = spec();
        expecting.expect_coli = Some(coli_with_length(7777.25));
        expecting.baseline_coli = None;
        expecting.expect_track_length = Some(7777.25);
        run_course_smoke(&memory, &expecting, &mut game).unwrap()
    };
    let moving = run(true);
    assert_eq!(
        moving.checks.get("track_progress_advances"),
        Some(&true),
        "{moving:?}"
    );
    assert_eq!(moving.track_progress.len(), 4);
    assert!(moving.track_progress[0] > 1.0);
    assert!(moving.passed);

    let frozen = run(false);
    assert_eq!(frozen.checks.get("track_progress_advances"), Some(&false));
}

#[test]
fn movement_and_unrelated_length_copies_cannot_satisfy_progress() {
    let run = |require_progress: bool| {
        let mut game = sim(true, true);
        game.0.borrow_mut().progress_moves = false;
        game.0.borrow_mut().stale_length = Some(7777.25);
        let memory = game.clone();
        let mut expecting = spec();
        expecting.expect_track_length = require_progress.then_some(7777.25);
        run_course_smoke(&memory, &expecting, &mut game).unwrap()
    };
    let report = run(true);
    assert_eq!(report.checks.get("racers_move"), Some(&true));
    assert_eq!(report.checks.get("track_length_propagated"), Some(&true));
    assert_eq!(report.checks.get("track_progress_advances"), Some(&false));
    assert!(!report.passed);
    assert_eq!(
        report.track_length_copies.unwrap(),
        (0..4)
            .map(|i| format!("{:#010x}", STATES_AT + i as u32 * 0x200 + 0xfc))
            .collect::<Vec<_>>()
    );
    // The existing liveness-only invocation makes no progression claim.
    let demo = run(false);
    assert_eq!(demo.checks.get("track_progress_advances"), None);
    assert!(demo.passed, "{demo:?}");
}

#[test]
fn unrelated_length_cannot_hide_wrong_linked_length() {
    let mut game = sim(true, true);
    game.0.borrow_mut().stale_length = Some(1234.5);
    let memory = game.clone();
    let mut expecting = spec();
    expecting.expect_track_length = Some(1234.5);
    let report = run_course_smoke(&memory, &expecting, &mut game).unwrap();
    assert_eq!(report.checks.get("track_length_propagated"), Some(&false));
    assert!(!report.passed);
}

#[test]
fn linked_telemetry_uses_relocated_bss_and_rejects_invalid_state() {
    let mut game = sim(true, true);
    game.sleep(Duration::from_secs(1));
    let mut sections = MainRelSections::resolve(&game).unwrap().unwrap();
    let moved_bss = 0x8070_0000;
    sections.addresses[BSS] = moved_bss;
    {
        let mut ram = game.0.borrow_mut();
        ram.put(
            moved_bss + crate::telemetry::MACHINE_ROOT,
            &RACERS_AT.to_be_bytes(),
        );
        ram.put(moved_bss + crate::telemetry::MACHINE_COUNT, &[1]);
        ram.put(STATES_AT + 0xfc, &7777.25f32.to_be_bytes());
        ram.put(STATES_AT + 0x100, &42.0f32.to_be_bytes());
        // The historical module-relative root must not participate.
        ram.put(MODULE + 0x227878, &0u32.to_be_bytes());
    }
    let frame = crate::telemetry::observe(&game, &sections, 4, 0).unwrap();
    assert_eq!(frame.racers.len(), 1);
    assert_eq!(frame.racers[0].state, STATES_AT);
    assert_eq!(frame.racers[0].progress, 42.0);
    for bad in [0u32, STATES_AT + 1, MEM1_BASE + MEM1_SIZE - 4, u32::MAX] {
        game.0
            .borrow_mut()
            .put(RACERS_AT + 0x49c, &bad.to_be_bytes());
        assert!(crate::telemetry::observe(&game, &sections, 1, 0).is_err());
    }
    assert!(crate::telemetry::observe(&game, &sections, usize::MAX, 0).is_err());
}

#[test]
fn changed_state_identity_is_not_motion_of_the_same_racer() {
    let mut game = sim(true, true);
    let memory = game.clone();
    let report = run_course_smoke(&memory, &spec(), &mut game).unwrap();
    let a = &report.racer_frames[0];
    let mut b = a.clone();
    assert!(crate::telemetry::same_identity(a, &b));
    b.racers[0].state += 0x200;
    assert!(!crate::telemetry::same_identity(a, &b));
    b = a.clone();
    b.racers[0].entrant_id += 1;
    assert!(!crate::telemetry::same_identity(a, &b));
}

#[test]
fn telemetry_reflects_one_linked_state_without_cross_talk() {
    let mut game = sim(true, true);
    game.sleep(Duration::from_secs(1));
    let sections = MainRelSections::resolve(&game).unwrap().unwrap();
    for racer in 0..4u32 {
        game.0
            .borrow_mut()
            .put(STATES_AT + racer * 0x200 + 0xfc, &7777.25f32.to_be_bytes());
    }
    let set = |value: f32, which: usize| {
        game.0.borrow_mut().put(
            STATES_AT + which as u32 * 0x200 + 0x100,
            &value.to_be_bytes(),
        );
    };
    set(10.0, 0);
    let before = crate::telemetry::observe(&game, &sections, 4, 0).unwrap();
    assert_eq!(before.racers[1].progress, 0.0);
    set(11.0, 1);
    let after = crate::telemetry::observe(&game, &sections, 4, 0).unwrap();
    assert_eq!(after.racers[0].progress, 10.0);
    assert_eq!(after.racers[1].progress, 11.0);
    assert_eq!(after.racers[2].progress, 0.0);
    // Stale-machine checks: an unlinked machine block must not satisfy progress.
    game.0
        .borrow_mut()
        .put(RACERS_AT + RACER_STRIDE + 0x49c, &0u32.to_be_bytes());
    assert!(crate::telemetry::observe(&game, &sections, 2, 0).is_err());
}

#[test]
fn records_racer_speed_at_the_documented_offset() {
    let mut game = sim(true, true);
    let memory = game.clone();
    let report = run_course_smoke(&memory, &spec(), &mut game).unwrap();
    assert_eq!(report.checks.get("racer_speed_observed"), Some(&true));
    assert_eq!(report.racer_speeds.len(), 4);
    assert!(report.racer_speeds.iter().any(|speed| speed.abs() > 1.0));

    let mut game = sim(true, false);
    let memory = game.clone();
    let report = run_course_smoke(&memory, &spec(), &mut game).unwrap();
    assert_eq!(report.checks.get("racer_speed_observed"), Some(&false));
    assert!(report.racer_speeds.iter().all(|speed| *speed == 0.0));
}
