//! Disposable Dolphin profile and child-process launch.

use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use crate::process::ProcessMemory;
use crate::{Result, TestError};

/// Template entries not copied: AR codes, caches, savestates, logs.
pub const PROFILE_SKIP: &[&str] = &[
    "GameSettings",
    "Cache",
    "StateSaves",
    "Shaders",
    "ScreenShots",
    "Dump",
    "Logs",
];

/// Copy a Dolphin user directory, skipping [`PROFILE_SKIP`] at its top level.
pub fn copy_profile(template: &Path, destination: &Path) -> Result<()> {
    if !template.is_dir() {
        return Err(TestError::Runtime(format!(
            "Dolphin profile template {} is not a directory",
            template.display()
        )));
    }
    std::fs::create_dir(destination)?;
    copy_tree(template, destination, true)?;
    std::fs::create_dir_all(destination.join("Logs"))?;
    Ok(())
}

/// Recursive copy of directories and regular files; symlinks are not followed.
fn copy_tree(from: &Path, to: &Path, top_level: bool) -> Result<()> {
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let name = entry.file_name();
        if top_level && PROFILE_SKIP.iter().any(|skip| name == *skip) {
            continue;
        }
        let kind = entry.file_type()?;
        let target = to.join(&name);
        if kind.is_dir() {
            std::fs::create_dir(&target)?;
            copy_tree(&entry.path(), &target, false)?;
        } else if kind.is_file() {
            std::fs::copy(entry.path(), &target)?;
        }
    }
    Ok(())
}

/// A Dolphin child process, terminated when dropped.
pub struct Dolphin {
    child: Child,
}

impl Dolphin {
    pub fn spawn(executable: &Path, profile: &Path, iso: &Path) -> Result<Self> {
        let child = Command::new(executable)
            .arg("-u")
            .arg(profile)
            .arg("-e")
            .arg(iso)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        Ok(Self { child })
    }

    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    /// Poll for MEM1 until `timeout`; fails early if Dolphin exits.
    pub fn locate_mem1(&mut self, timeout: Duration) -> Result<Option<(ProcessMemory, String)>> {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(status) = self.child.try_wait()? {
                return Err(TestError::Runtime(format!(
                    "Dolphin exited early: {status}"
                )));
            }
            if let Some(found) = ProcessMemory::locate(self.pid())? {
                return Ok(Some(found));
            }
            if Instant::now() >= deadline {
                return Ok(None);
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

impl Drop for Dolphin {
    /// SIGTERM first so Dolphin can shut down cleanly, SIGKILL after 10 s.
    fn drop(&mut self) {
        if matches!(self.child.try_wait(), Ok(Some(_))) {
            return;
        }
        let _ = Command::new("kill")
            .arg("-TERM")
            .arg(self.pid().to_string())
            .status();
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            if matches!(self.child.try_wait(), Ok(Some(_))) {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;

    #[test]
    fn copies_profile_without_codes_caches_or_savestates() {
        let dir = tempfile::tempdir().unwrap();
        let template = dir.path().join("template");
        for sub in [
            "Config",
            "GC/USA/Card A",
            "GameSettings",
            "Cache",
            "StateSaves",
        ] {
            fs::create_dir_all(template.join(sub)).unwrap();
        }
        fs::write(
            template.join("Config/Dolphin.ini"),
            "[Core]\nFastmem = False\n",
        )
        .unwrap();
        fs::write(template.join("GC/USA/Card A/save.gci"), [1, 2, 3]).unwrap();
        fs::write(template.join("GameSettings/GFZE01.ini"), "[ActionReplay]").unwrap();
        fs::write(template.join("Cache/x"), [0]).unwrap();
        // Nested names matching the skip list are kept.
        fs::create_dir_all(template.join("Config/Cache")).unwrap();

        let profile = dir.path().join("profile");
        copy_profile(&template, &profile).unwrap();
        assert_eq!(
            fs::read(profile.join("GC/USA/Card A/save.gci")).unwrap(),
            [1, 2, 3]
        );
        assert!(profile.join("Config/Dolphin.ini").is_file());
        assert!(profile.join("Config/Cache").is_dir());
        assert!(!profile.join("GameSettings").exists());
        assert!(!profile.join("Cache").exists());
        assert!(!profile.join("StateSaves").exists());
        assert!(profile.join("Logs").is_dir());
    }

    #[test]
    fn copy_profile_rejects_missing_template_and_existing_destination() {
        let dir = tempfile::tempdir().unwrap();
        assert!(copy_profile(&dir.path().join("missing"), &dir.path().join("p")).is_err());
        fs::create_dir(dir.path().join("t")).unwrap();
        fs::create_dir(dir.path().join("exists")).unwrap();
        assert!(copy_profile(&dir.path().join("t"), &dir.path().join("exists")).is_err());
    }

    /// Spawn a freshly written script. Another test thread forking while the
    /// script was open for writing makes exec fail with ETXTBSY; retry that.
    fn spawn_fake(exe: &Path, dir: &Path) -> Dolphin {
        for _ in 0..50 {
            match Dolphin::spawn(exe, dir, dir) {
                Err(TestError::Io(error))
                    if error.kind() == std::io::ErrorKind::ExecutableFileBusy =>
                {
                    std::thread::sleep(Duration::from_millis(20));
                }
                result => return result.unwrap(),
            }
        }
        panic!("fake Dolphin stayed busy");
    }

    fn fake_dolphin(dir: &Path, body: &str) -> PathBuf {
        let path = dir.join("fake-dolphin");
        fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    #[test]
    fn locate_times_out_without_mem1_and_drop_terminates_the_child() {
        let dir = tempfile::tempdir().unwrap();
        let exe = fake_dolphin(dir.path(), "exec sleep 30");
        let mut dolphin = spawn_fake(&exe, dir.path());
        let pid = dolphin.pid();
        assert!(
            dolphin
                .locate_mem1(Duration::from_millis(300))
                .unwrap()
                .is_none()
        );
        drop(dolphin);
        assert!(!Path::new(&format!("/proc/{pid}")).exists());
    }

    #[test]
    fn locate_reports_an_exited_dolphin() {
        let dir = tempfile::tempdir().unwrap();
        let exe = fake_dolphin(dir.path(), "exit 3");
        let mut dolphin = spawn_fake(&exe, dir.path());
        let error = dolphin
            .locate_mem1(Duration::from_secs(10))
            .err()
            .expect("exit is an error");
        assert!(error.to_string().contains("exited"), "{error}");
    }
}
