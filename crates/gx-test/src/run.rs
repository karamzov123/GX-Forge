//! Launch Dolphin on an ISO and run the course smoke test against it.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use crate::launch::{Dolphin, copy_profile};
use crate::smoke::{Clock, SmokeReport, SmokeSpec, run_course_smoke};
use crate::{Result, TestError};

pub struct SystemClock(Instant);

impl SystemClock {
    pub fn start() -> Self {
        Self(Instant::now())
    }
}

impl Clock for SystemClock {
    fn elapsed(&self) -> Duration {
        self.0.elapsed()
    }
    fn sleep(&mut self, duration: Duration) {
        std::thread::sleep(duration);
    }
}

pub struct DolphinRun {
    pub dolphin: PathBuf,
    pub template: PathBuf,
    pub iso: PathBuf,
    pub boot_timeout: Duration,
    pub dump_mem1: Option<PathBuf>,
}

impl DolphinRun {
    /// Every input must exist before anything is launched.
    pub fn validate(&self) -> Result<()> {
        for (what, path) in [
            ("ISO", &self.iso),
            ("Dolphin profile template", &self.template),
            ("Dolphin executable", &self.dolphin),
        ] {
            if !path.exists() {
                return Err(TestError::Runtime(format!(
                    "{what} {} does not exist",
                    path.display()
                )));
            }
        }
        Ok(())
    }

    pub fn run(&self, spec: &SmokeSpec) -> Result<SmokeReport> {
        self.validate()?;
        let work = std::env::temp_dir().join(format!(
            "gx-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |elapsed| elapsed.as_nanos())
        ));
        let profile = work.join("profile");
        std::fs::create_dir_all(&work)?;
        let result = (|| {
            copy_profile(&self.template, &profile)?;
            let mut dolphin = Dolphin::spawn(&self.dolphin, &profile, &self.iso)?;
            let (memory, game_id) = dolphin.locate_mem1(self.boot_timeout)?.ok_or_else(|| {
                TestError::Runtime("MEM1 was not located before the boot timeout".into())
            })?;
            if game_id != "GFZE01" {
                return Err(TestError::Runtime(format!("unsupported game id {game_id}")));
            }
            let report = run_course_smoke(&memory, spec, &mut SystemClock::start());
            if let Some(path) = &self.dump_mem1 {
                memory.dump_mem1(path).map_err(|error| {
                    TestError::Runtime(format!("writing MEM1 dump {}: {error}", path.display()))
                })?;
            }
            drop(dolphin);
            report
        })();
        let _ = std::fs::remove_dir_all(&work);
        result
    }
}
