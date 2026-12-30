//! Build & Test's runtime half: start the game, or gcmem-server (which starts Dolphin on
//! the controller profile) and the racer trace, and stop exactly those
//! processes again. Nothing is ever killed by name.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::time::{Duration, Instant};

/// Where Build & Test launches the built track.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TestTarget {
    /// The native port, FZGX-Native: the track as a mod of it.
    #[default]
    Pc,
    /// GameCube ISO launched in Dolphin.
    Dolphin,
}

impl TestTarget {
    pub const ALL: [TestTarget; 2] = [TestTarget::Pc, TestTarget::Dolphin];

    pub fn label(self) -> &'static str {
        match self {
            TestTarget::Pc => "FZGX-Native",
            TestTarget::Dolphin => "Dolphin (GameCube)",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            TestTarget::Pc => "FZGX-Native",
            TestTarget::Dolphin => "Dolphin",
        }
    }

    pub fn to_setting(self) -> &'static str {
        match self {
            TestTarget::Pc => "pc",
            TestTarget::Dolphin => "dolphin",
        }
    }

    pub fn from_setting(setting: &str) -> Self {
        match setting {
            "dolphin" => TestTarget::Dolphin,
            _ => TestTarget::Pc,
        }
    }
}

/// The FZGX-Native game at `program`, when it is there and the USA version.
pub fn pc_game(program: Option<&Path>) -> Result<PathBuf, String> {
    let program = program.ok_or("Choose your FZGX-Native game in File → Paths… (or test in Dolphin)")?;
    if !program.is_file() {
        return Err(format!("The FZGX-Native game is not at {}: choose it in File → Paths…", program.display()));
    }
    // A made game says which region it is; tracks are built for the USA one.
    let region = program.parent().and_then(|dir| std::fs::read_to_string(dir.join("region.txt")).ok());
    match region.as_deref().map(str::trim) {
        Some(code) if code != "GFZE01" => Err(format!("{} is another region's game ({code}): tracks need the USA one (GFZE01)", program.display())),
        // (`FZGX_DISC` is how a build of the port itself is told of its files.)
        None if std::env::var_os("FZGX_DISC").is_none() => {
            Err(format!("{} is not in the folder of a made game: choose \"F-Zero GX\" in the folder that FZGX-Native's maker made from your disc", program.display()))
        }
        _ => Ok(program.to_path_buf()),
    }
}

/// What reads the race out of Dolphin's memory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Helper {
    pub python: PathBuf,
    pub gcmem_server: PathBuf,
    pub dol: PathBuf,
    pub trace_script: PathBuf,
    pub port: u16,
}

/// Whether tests start without sound.
pub const MUTED_SETTING: crate::settings::Pref = crate::settings::Pref { name: "test_muted", legacy: "gx_test_muted" };

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchConfig {
    pub dolphin: PathBuf,
    /// The Dolphin user folder to run with.
    pub profile: PathBuf,
    pub args: Vec<String>,
    /// Start it without sound, whatever the profile says.
    pub muted: bool,
    /// Without it Dolphin is started by itself and no trace is written.
    pub helper: Option<Helper>,
}

impl LaunchConfig {
    pub fn new(paths: &crate::paths::Paths, controls: &Controls, muted: bool) -> Result<Self, String> {
        let dolphin = paths.dolphin.clone().ok_or("Choose Dolphin in File → Paths…")?;
        if !dolphin.is_file() {
            return Err(format!("Dolphin is not at {}: choose it in File → Paths…", dolphin.display()));
        }
        let helper = match (&paths.helper, &paths.helper_dol, &paths.trace, &paths.python) {
            (Some(server), Some(dol), Some(trace), Some(python)) => {
                for path in [server, dol, trace] {
                    if !path.is_file() {
                        return Err(format!("{} is not there: correct or empty it in File → Paths… → Race traces", path.display()));
                    }
                }
                Some(Helper { python: python.clone(), gcmem_server: server.clone(), dol: dol.clone(), trace_script: trace.clone(), port: 8778 })
            }
            _ => None,
        };
        Ok(Self { dolphin, profile: controls.profile(paths.dolphin_user.as_deref())?, args: paths.dolphin_args.clone(), muted, helper })
    }

    /// (For this run only: `-C` does not go into the profile.)
    fn sound_args(&self) -> &'static [&'static str] {
        if self.muted { &["-C", "Dolphin.DSP.Muted=True"] } else { &[] }
    }
}

/// Which controller Build & Test's Dolphin reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Controls {
    /// The Dolphin user folder of File → Paths…, as it is set up there.
    Adapter,
    /// [`keyboard_profile`], made once (from that folder when there is one).
    Keyboard,
    /// Any Dolphin user folder.
    Custom(PathBuf),
}

impl Controls {
    /// How the choice is remembered between runs.
    pub fn to_setting(&self) -> String {
        match self {
            Controls::Adapter => "adapter".into(),
            Controls::Keyboard => "keyboard".into(),
            Controls::Custom(path) => format!("custom:{}", path.display()),
        }
    }

    pub fn from_setting(setting: &str) -> Controls {
        match setting {
            "keyboard" => Controls::Keyboard,
            other => other.strip_prefix("custom:").map_or(Controls::Adapter, |path| Controls::Custom(PathBuf::from(path))),
        }
    }

    /// The Dolphin user folder to launch with, making the keyboard one
    /// first if needed.
    pub fn profile(&self, user: Option<&Path>) -> Result<PathBuf, String> {
        match self {
            Controls::Adapter => match user {
                Some(path) if path.join("Config").is_dir() => Ok(path.to_path_buf()),
                Some(path) => Err(format!("{} is not a Dolphin user folder (no Config/ inside)", path.display())),
                None => Err("choose your Dolphin user folder in File → Paths…, or test with the keyboard".into()),
            },
            Controls::Keyboard => {
                let dest = std::env::var_os("GX_KEYBOARD_PROFILE").map_or_else(|| crate::paths::data_dir().join("keyboard-profile"), PathBuf::from);
                keyboard_profile(user, &dest)?;
                Ok(dest)
            }
            Controls::Custom(path) if path.join("Config").is_dir() => Ok(path.clone()),
            Controls::Custom(path) => Err(format!("{} is not a Dolphin user folder (no Config/ inside)", path.display())),
        }
    }
}

/// Keyboard keys of controller 1 in [`keyboard_profile`], as shown to the owner.
pub const KEYBOARD_KEYS: &[(&str, &str)] = &[
    ("Arrow keys", "stick (steer, menus)"),
    ("Z", "A (accelerate, confirm)"),
    ("X", "B (boost, back)"),
    ("C / S / D", "X / Y / Z"),
    ("Q / W", "L / R (lean, drift)"),
    ("Enter", "Start"),
    ("I J K L", "D-pad"),
];

/// [`KEYBOARD_PAD`] in Windows' names.
fn windows_pad() -> String {
    let mut pad = KEYBOARD_PAD.replace("XInput2/0/Virtual core pointer", "DInput/0/Keyboard Mouse").replace("= Return", "= RETURN");
    for key in ["Up", "Down", "Left", "Right"] {
        pad = pad.replace(&format!("= {key}\n"), &format!("= {}\n", key.to_uppercase()));
    }
    pad
}

/// `[GCPad1]` on the keyboard (X11 key names through XInput2; the mapping
/// the owner raced with on 2026-09-24).
const KEYBOARD_PAD: &str = "[GCPad1]
Device = XInput2/0/Virtual core pointer
Buttons/A = Z
Buttons/B = X
Buttons/X = C
Buttons/Y = S
Buttons/Z = D
Buttons/Start = Return
Triggers/L = Q
Triggers/R = W
Triggers/L-Analog = Q
Triggers/R-Analog = W
Main Stick/Up = Up
Main Stick/Down = Down
Main Stick/Left = Left
Main Stick/Right = Right
D-Pad/Up = I
D-Pad/Down = K
D-Pad/Left = J
D-Pad/Right = L
";

/// `ini` with section `[name]` replaced by `section` (appended when missing).
fn replace_section(ini: &str, name: &str, section: &str) -> String {
    let header = format!("[{name}]");
    let mut out = String::new();
    let mut skipping = false;
    let mut replaced = false;
    for line in ini.lines() {
        if line.trim_start().starts_with('[') {
            skipping = line.trim() == header;
            if skipping && !replaced {
                out.push_str(section);
                replaced = true;
            }
        }
        if !skipping {
            out.push_str(line);
            out.push('\n');
        }
    }
    if !replaced {
        out.push_str(section);
    }
    out
}

/// `ini` with `key = value` set in section `[name]`.
fn set_key(ini: &str, name: &str, key: &str, value: &str) -> String {
    let header = format!("[{name}]");
    let mut out = String::new();
    let (mut inside, mut done) = (false, false);
    for line in ini.lines() {
        if line.trim_start().starts_with('[') {
            if inside && !done {
                out.push_str(&format!("{key} = {value}\n"));
                done = true;
            }
            inside = line.trim() == header;
        }
        if inside && line.split('=').next().is_some_and(|k| k.trim() == key) {
            out.push_str(&format!("{key} = {value}\n"));
            done = true;
            continue;
        }
        out.push_str(line);
        out.push('\n');
    }
    if !done {
        if !inside {
            out.push_str(&format!("{header}\n"));
        }
        out.push_str(&format!("{key} = {value}\n"));
    }
    out
}

/// Make `dest` from the Dolphin user folder `adapter` (a new one without
/// it) when it does not exist yet: a copy (memory cards and settings; not the shader cache) with
/// controller port 1 set to a standard controller (`SIDevice0 = 6`) read
/// from the keyboard. An existing `dest` is left alone, so mapping changes
/// made in Dolphin stick.
pub fn keyboard_profile(adapter: Option<&Path>, dest: &Path) -> Result<(), String> {
    if dest.join("Config").is_dir() {
        return Ok(());
    }
    let staging = dest.with_extension("staging");
    let _ = std::fs::remove_dir_all(&staging);
    if let Some(adapter) = adapter {
        copy_tree(adapter, &staging).map_err(|e| format!("copying {}: {e}", adapter.display()))?;
    }
    let config = staging.join("Config");
    std::fs::create_dir_all(&config).map_err(|e| format!("{}: {e}", config.display()))?;
    let io = |path: &Path, e: std::io::Error| format!("{}: {e}", path.display());
    let dolphin_ini = config.join("Dolphin.ini");
    let ini = std::fs::read_to_string(&dolphin_ini).unwrap_or_default();
    std::fs::write(&dolphin_ini, set_key(&ini, "Core", "SIDevice0", "6")).map_err(|e| io(&dolphin_ini, e))?;
    let pad_ini = config.join("GCPadNew.ini");
    let pads = std::fs::read_to_string(&pad_ini).unwrap_or_default();
    std::fs::write(&pad_ini, replace_section(&pads, "GCPad1", &if cfg!(windows) { windows_pad() } else { KEYBOARD_PAD.into() })).map_err(|e| io(&pad_ini, e))?;
    std::fs::rename(&staging, dest).map_err(|e| io(dest, e))
}

/// Copy the files under `from` into `to`, skipping `Cache` and symlinks.
fn copy_tree(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        let target = to.join(entry.file_name());
        if kind.is_dir() && entry.file_name() != "Cache" {
            copy_tree(&entry.path(), &target)?;
        } else if kind.is_file() {
            std::fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

/// PIDs of running processes that are the Dolphin at `dolphin` (compared
/// by resolved executable, however it was started) or a `dolphin-emu*`
/// build, except those whose PID or process group is in `own`. A bare
/// `dolphin` is KDE's file manager, so it is not matched by name.
pub fn foreign_dolphins(dolphin: &Path, own: &[u32]) -> Vec<u32> {
    let target = std::fs::canonicalize(dolphin).unwrap_or_else(|_| dolphin.to_path_buf());
    let Ok(entries) = std::fs::read_dir("/proc") else { return Vec::new() };
    entries
        .filter_map(|entry| entry.ok()?.file_name().to_str()?.parse::<u32>().ok())
        .filter(|pid| !own.contains(pid) && !process_group(*pid).is_some_and(|group| own.contains(&group)))
        .filter(|pid| {
            let exe = std::fs::read_link(format!("/proc/{pid}/exe")).ok();
            let by_exe = exe.as_deref().is_some_and(|exe| {
                exe == target || exe.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("dolphin-emu"))
            });
            let by_argv0 = std::fs::read(format!("/proc/{pid}/cmdline"))
                .ok()
                .and_then(|cmdline| {
                    cmdline.split(|&b| b == 0).next().map(|argv0| argv0 == dolphin.as_os_str().as_encoded_bytes())
                })
                .unwrap_or(false);
            by_exe || by_argv0
        })
        .collect()
}

/// Process group of `pid` (field 5 of `/proc/<pid>/stat`, after the
/// parenthesised command name).
fn process_group(pid: u32) -> Option<u32> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    stat.rsplit_once(')')?.1.split_whitespace().nth(2)?.parse().ok()
}

/// GET `/status` from gcmem-server; true once MEM1 is located in a Dolphin
/// running `iso` (so another server on the same port is never mistaken for
/// this build's).
pub fn http_ready_for(port: u16, iso: &Path) -> Result<bool, String> {
    let mut stream = std::net::TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), Duration::from_secs(2))
        .map_err(|e| format!("gcmem-server not answering on :{port}: {e}"))?;
    stream.set_read_timeout(Some(Duration::from_secs(3))).map_err(|e| e.to_string())?;
    stream
        .write_all(format!("GET /status HTTP/1.0\r\nHost: 127.0.0.1:{port}\r\n\r\n").as_bytes())
        .map_err(|e| e.to_string())?;
    let mut body = String::new();
    stream.read_to_string(&mut body).map_err(|e| e.to_string())?;
    let expected_iso = serde_json::to_string(&iso.to_string_lossy()).map_err(|e| e.to_string())?;
    Ok(body.contains("\"mem1_located\": true") && body.contains(&expected_iso))
}

fn port_in_use(port: u16) -> bool {
    std::net::TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), Duration::from_millis(300)).is_ok()
}

pub struct Session {
    children: Vec<Child>,
}

/// `cmd` started in a process group of its own, its output added to `log`.
fn spawn_logged(mut cmd: Command, log: &Path) -> std::io::Result<Child> {
    let file = std::fs::OpenOptions::new().create(true).append(true).open(log)?;
    cmd.stdout(file.try_clone()?).stderr(file);
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
    // A program that was only just written may still be "busy" for a moment.
    for _ in 0..50 {
        match cmd.spawn() {
            Err(e) if e.kind() == std::io::ErrorKind::ExecutableFileBusy => std::thread::sleep(Duration::from_millis(20)),
            result => return result,
        }
    }
    cmd.spawn()
}

#[cfg(not(unix))]
fn kill_group(child: &mut Child) {
    let _ = child.kill();
    let _ = child.wait();
}

#[cfg(unix)]
fn kill_group(child: &mut Child) {
    let pid = child.id() as i32;
    // SAFETY: signals the process group this session created with
    // `process_group(0)`; a group that is already gone only yields ESRCH.
    unsafe {
        libc::kill(-pid, libc::SIGTERM);
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if let Ok(Some(_)) = child.try_wait() {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    // Reap the leader first, then make sure nothing else in its group lives on.
    unsafe {
        libc::kill(-pid, libc::SIGKILL);
    }
    let _ = child.wait();
}

/// Format [`crate::direct::Start`] for FZGX-Native's `FZGX_START` environment
/// variable (`stage:mode:racers:machine`, and `:laps` if they are not 3; games up to 0.2.4 take no notice of the
/// laps and race 3).
pub fn pc_start_env(start: crate::direct::Start) -> String {
    let (mode, racers) = match start.race {
        crate::direct::Race::TimeAttack => (2u8, 1u8),
        crate::direct::Race::Practice { rivals } => (3u8, rivals.clamp(1, 29) + 1),
    };
    // (A practice race that is given laps ends after them.)
    let laps = if start.laps == 3 { String::new() } else { format!(":{}", start.laps) };
    format!("{}:{mode}:{racers}:{}{laps}", start.stage, start.machine)
}

impl Session {
    /// Start the FZGX-Native game `program` with the mods in `mods` alone
    /// (the player's own could replace the same course), booting straight
    /// into `start` when given, and logging to `log`. With `FZGX_SAVES`
    /// not set the game keeps the records of changed courses apart from
    /// the player's own save. It runs in its own process group so
    /// [`Self::stop`] ends it cleanly.
    pub fn start_pc(program: &Path, mods: &Path, start: Option<crate::direct::Start>, muted: bool, log: &Path) -> Result<Session, String> {
        let mods = std::path::absolute(mods).map_err(|e| format!("{}: {e}", mods.display()))?;
        let mut cmd = Command::new(program);
        cmd.env("FZGX_MODS", mods).env_remove("FZGX_CHANGED_FILES").env_remove("FZGX_START");
        if let Some(start) = start {
            cmd.env("FZGX_START", pc_start_env(start));
        }
        if muted {
            // SDL's silent device: the player's volume settings stay.
            cmd.env("SDL_AUDIO_DRIVER", "dummy");
        }
        let mut child = spawn_logged(cmd, log).map_err(|e| format!("starting {}: {e}", program.display()))?;
        // One that gives up at once says why in its last line.
        for _ in 0..15 {
            std::thread::sleep(Duration::from_millis(100));
            if let Ok(Some(exit)) = child.try_wait() {
                let said = std::fs::read(log).map(|b| String::from_utf8_lossy(&b).lines().last().unwrap_or_default().to_owned()).unwrap_or_default();
                return Err(format!("the game stopped at once ({exit}): {said}"));
            }
        }
        Ok(Session { children: vec![child] })
    }

    /// Start Dolphin on `iso`: by itself, or with the helper as below.
    pub fn start_dolphin(config: &LaunchConfig, iso: &Path, trace_out: &Path, log: &Path) -> Result<Session, String> {
        let Some(helper) = &config.helper else {
            let mut cmd = Command::new(&config.dolphin);
            cmd.arg("-u").arg(&config.profile).args(&config.args).args(config.sound_args()).args(["-b", "-e"]).arg(iso);
            let child = spawn_logged(cmd, log).map_err(|e| format!("starting {}: {e}", config.dolphin.display()))?;
            return Ok(Session { children: vec![child] });
        };
        Self::start(config, helper, iso, trace_out, log, |port| http_ready_for(port, iso))
    }

    /// Start gcmem-server on `iso`, wait up to 180 s for `ready(port)`, then
    /// start the 20 Hz all-racer trace into `trace_out`. Output of both goes
    /// to `log`. On failure everything started is stopped again.
    pub fn start(
        config: &LaunchConfig,
        helper: &Helper,
        iso: &Path,
        trace_out: &Path,
        log: &Path,
        ready: impl Fn(u16) -> Result<bool, String>,
    ) -> Result<Session, String> {
        Self::start_with_timeout(config, helper, iso, trace_out, log, ready, Duration::from_secs(180))
    }

    /// [`Session::start`] with an explicit boot timeout. `ready` errors
    /// (port not open yet) are retried until the timeout, then reported.
    pub fn start_with_timeout(
        config: &LaunchConfig,
        helper: &Helper,
        iso: &Path,
        trace_out: &Path,
        log: &Path,
        ready: impl Fn(u16) -> Result<bool, String>,
        timeout: Duration,
    ) -> Result<Session, String> {
        if port_in_use(helper.port) {
            return Err(format!(
                "port {} is already in use (another gcmem-server?); close it before Build & Test",
                helper.port
            ));
        }
        let mut server = Command::new(&helper.python);
        server
            .arg(&helper.gcmem_server)
            .args(["--port", &helper.port.to_string(), "--read-only", "--dolphin"])
            .arg(&config.dolphin)
            .arg("--iso")
            .arg(iso)
            .arg("--dol")
            .arg(&helper.dol)
            .args(["--", "-u"])
            .arg(&config.profile)
            .args(&config.args)
            .args(config.sound_args());
        let server = spawn_logged(server, log).map_err(|e| format!("starting gcmem-server: {e}"))?;
        let mut session = Session { children: vec![server] };
        let deadline = Instant::now() + timeout;
        loop {
            let status = ready(helper.port);
            if status == Ok(true) {
                break;
            }
            if Instant::now() >= deadline {
                session.stop();
                return Err(match status {
                    Err(error) => error,
                    _ => format!("Dolphin did not boot within {} s", timeout.as_secs()),
                });
            }
            if let Ok(Some(exit)) = session.children[0].try_wait() {
                session.stop();
                return Err(format!("gcmem-server exited ({exit}); see {}", log.display()));
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        let mut trace = Command::new(&helper.python);
        trace
            .arg(&helper.trace_script)
            .args(["--server", &format!("http://127.0.0.1:{}", helper.port), "--out"])
            .arg(trace_out)
            .args(["--hz", "20", "--seconds", "3600", "--racers", "30"]);
        match spawn_logged(trace, log) {
            Ok(child) => session.children.push(child),
            Err(error) => {
                session.stop();
                return Err(format!("starting racer_trace.py: {error}"));
            }
        }
        Ok(session)
    }

    #[cfg(test)]
    pub fn pids(&self) -> Vec<u32> {
        self.children.iter().map(Child::id).collect()
    }

    /// Process groups this session owns (each child leads its own group;
    /// Dolphin runs in the server's).
    pub fn groups(&self) -> Vec<u32> {
        self.children.iter().map(Child::id).collect()
    }

    /// Stop the trace, then the server and its Dolphin (same process group).
    pub fn stop(&mut self) {
        while let Some(mut child) = self.children.pop() {
            kill_group(&mut child);
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.stop();
    }
}


#[cfg(all(test, unix))]
mod tests {
    #[test]
    fn keyboard_profile_is_made_once_from_the_adapter_profile() {
        let dir = tempfile::tempdir().unwrap();
        let adapter = dir.path().join("adapter");
        std::fs::create_dir_all(adapter.join("Config")).unwrap();
        std::fs::create_dir_all(adapter.join("GC/USA/Card A")).unwrap();
        std::fs::create_dir_all(adapter.join("Cache")).unwrap();
        std::fs::write(adapter.join("Cache/big.bin"), [0u8; 16]).unwrap();
        std::fs::write(adapter.join("GC/USA/Card A/save.gci"), b"unlocks").unwrap();
        std::fs::write(adapter.join("Config/Dolphin.ini"), "[General]\nX = 1\n[Core]\nCPUThread = True\nSIDevice0 = 12\nSIDevice1 = 0\n").unwrap();
        std::fs::write(adapter.join("Config/GCPadNew.ini"), "[GCPad1]\nDevice = evdev/0/Pad\nButtons/A = SOUTH\n[GCPad2]\nDevice = evdev/1/Pad\n").unwrap();
        let dest = dir.path().join("kb");
        keyboard_profile(Some(&adapter), &dest).unwrap();
        let ini = std::fs::read_to_string(dest.join("Config/Dolphin.ini")).unwrap();
        assert!(ini.contains("SIDevice0 = 6\n") && ini.contains("SIDevice1 = 0") && !ini.contains("SIDevice0 = 12"), "{ini}");
        let pads = std::fs::read_to_string(dest.join("Config/GCPadNew.ini")).unwrap();
        assert!(pads.contains("Device = XInput2/0/Virtual core pointer") && pads.contains("Buttons/A = Z"), "{pads}");
        assert!(pads.contains("[GCPad2]\nDevice = evdev/1/Pad") && !pads.contains("SOUTH"), "{pads}");
        assert_eq!(std::fs::read(dest.join("GC/USA/Card A/save.gci")).unwrap(), b"unlocks", "memory cards come along");
        assert!(!dest.join("Cache").exists(), "the shader cache does not");
        // Made once: later edits (e.g. remapping in Dolphin) are kept.
        std::fs::write(dest.join("Config/GCPadNew.ini"), "mine").unwrap();
        keyboard_profile(Some(&adapter), &dest).unwrap();
        assert_eq!(std::fs::read_to_string(dest.join("Config/GCPadNew.ini")).unwrap(), "mine");
    }

    #[test]
    fn controls_round_trip_through_their_setting() {
        for controls in [Controls::Adapter, Controls::Keyboard, Controls::Custom(PathBuf::from("/x/y"))] {
            assert_eq!(Controls::from_setting(&controls.to_setting()), controls);
        }
        assert_eq!(Controls::from_setting(""), Controls::Adapter);
        assert_eq!(set_key("[Other]\nA = 1\n", "Core", "SIDevice0", "6"), "[Other]\nA = 1\n[Core]\nSIDevice0 = 6\n");
    }

    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::process::CommandExt;

    fn script(dir: &Path, name: &str, body: &str) -> PathBuf {
        let path = dir.join(name);
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    fn alive(pid: u32) -> bool {
        // SAFETY: signal 0 only checks existence.
        unsafe { libc::kill(pid as i32, 0) == 0 }
    }

    fn config(dir: &Path) -> LaunchConfig {
        // `python` runs the "scripts" as shell scripts; server and trace both
        // leave a long-lived child in their process group.
        LaunchConfig {
            dolphin: dir.join("fake-dolphin"),
            profile: dir.to_path_buf(),
            args: Vec::new(),
            muted: false,
            helper: Some(helper(dir)),
        }
    }

    fn helper(dir: &Path) -> Helper {
        Helper {
            python: PathBuf::from("/bin/sh"),
            gcmem_server: script(dir, "server.sh", "echo \"$@\" > \"$(dirname \"$0\")/server.args\"; sleep 300 & wait"),
            dol: dir.join("main.dol"),
            trace_script: script(dir, "trace.sh", "echo \"$@\" > \"$(dirname \"$0\")/trace.args\"; sleep 300"),
            port: 18778,
        }
    }

    #[test]
    fn a_game_must_be_there_and_of_the_usa() {
        let dir = tempfile::tempdir().unwrap();
        let game = dir.path().join("F-Zero GX");
        assert!(pc_game(None).unwrap_err().contains("Paths"));
        assert!(pc_game(Some(&game)).unwrap_err().contains("is not at"));
        std::fs::write(&game, "").unwrap();
        assert!(pc_game(Some(&game)).unwrap_err().contains("made game"), "a copy without its files cannot race");
        std::fs::write(dir.path().join("region.txt"), "GFZP01\n").unwrap();
        assert!(pc_game(Some(&game)).unwrap_err().contains("GFZP01"));
        std::fs::write(dir.path().join("region.txt"), "GFZE01\n").unwrap();
        assert!(pc_game(Some(&game)).is_ok());
    }

    #[test]
    fn dolphin_starts_by_itself_without_the_helper() {
        let dir = tempfile::tempdir().unwrap();
        let dolphin = script(dir.path(), "dolphin", "echo \"$@\" > \"$(dirname \"$0\")/args\"; sleep 300");
        let config = LaunchConfig { dolphin, helper: None, args: vec!["-C".into(), "A.B=1".into()], ..config(dir.path()) };
        let mut session = Session::start_dolphin(&config, Path::new("/x/a.iso"), Path::new("/x/t"), &dir.path().join("log")).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(300));
        let args = std::fs::read_to_string(dir.path().join("args")).unwrap();
        assert_eq!(args.trim(), format!("-u {} -C A.B=1 -b -e /x/a.iso", dir.path().display()));
        session.stop();
    }

    #[test]
    fn a_muted_test_makes_no_sound_in_either_game() {
        let dir = tempfile::tempdir().unwrap();
        // (Waited for, and taken away: the next round must not read it again.)
        let said = |name: &str| {
            let path = dir.path().join(name);
            for _ in 0..500 {
                let text = std::fs::read_to_string(&path).unwrap_or_default();
                if text.ends_with('\n') {
                    std::fs::remove_file(&path).unwrap();
                    return text.trim().to_owned();
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            panic!("{name} was not written");
        };
        let game = script(dir.path(), "game", "echo \"driver:$SDL_AUDIO_DRIVER\" > \"$(dirname \"$0\")/sound\"; sleep 300");
        let dolphin = script(dir.path(), "dolphin", "echo \"$@\" > \"$(dirname \"$0\")/args\"; sleep 300");
        for muted in [true, false] {
            let _session = Session::start_pc(&game, dir.path(), None, muted, &dir.path().join("log")).unwrap();
            assert_eq!(said("sound") == "driver:dummy", muted);
            let config = LaunchConfig { dolphin: dolphin.clone(), helper: None, muted, ..config(dir.path()) };
            let _session = Session::start_dolphin(&config, Path::new("/x/a.iso"), Path::new("/x/t"), &dir.path().join("log")).unwrap();
            assert_eq!(said("args").contains("-C Dolphin.DSP.Muted=True -b"), muted);
        }
        // Through the helper too.
        let config = LaunchConfig { muted: true, helper: Some(Helper { port: 18779, ..helper(dir.path()) }), ..config(dir.path()) };
        let _session = Session::start(&config, config.helper.as_ref().unwrap(), Path::new("/x/a.iso"), Path::new("/x/t"), &dir.path().join("log"), |_| Ok(dir.path().join("server.args").exists())).unwrap();
        assert!(said("server.args").ends_with("-C Dolphin.DSP.Muted=True"));
    }

    #[test]
    fn the_keyboard_profile_needs_no_other() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("kb");
        keyboard_profile(None, &dest).unwrap();
        assert!(std::fs::read_to_string(dest.join("Config/GCPadNew.ini")).unwrap().contains("Buttons/A = Z"));
        assert!(std::fs::read_to_string(dest.join("Config/Dolphin.ini")).unwrap().contains("SIDevice0 = 6"));
    }

    #[test]
    fn session_stop_kills_group() {
        let dir = tempfile::tempdir().unwrap();
        let config = config(dir.path());
        let log = dir.path().join("log.txt");
        let mut session =
            Session::start(&config, config.helper.as_ref().unwrap(), &dir.path().join("a.iso"), &dir.path().join("t.jsonl"), &log, |_| Ok(true)).unwrap();
        let pids = session.pids();
        assert_eq!(pids.len(), 2);
        std::thread::sleep(std::time::Duration::from_millis(300));
        let args = std::fs::read_to_string(dir.path().join("server.args")).unwrap();
        assert!(args.contains("--read-only") && args.contains("a.iso") && args.contains("--dol"), "{args}");
        let trace = std::fs::read_to_string(dir.path().join("trace.args")).unwrap();
        assert!(trace.contains("--racers 30") && trace.contains("t.jsonl"), "{trace}");
        session.stop();
        std::thread::sleep(std::time::Duration::from_millis(300));
        assert!(pids.iter().all(|&pid| !alive(pid)));
    }

    #[test]
    fn a_server_that_never_gets_ready_is_stopped() {
        let dir = tempfile::tempdir().unwrap();
        let config = config(dir.path());
        let error = Session::start_with_timeout(
            &config,
            config.helper.as_ref().unwrap(),
            &dir.path().join("a.iso"),
            &dir.path().join("t.jsonl"),
            &dir.path().join("log"),
            |_| Err("port closed".into()),
            std::time::Duration::from_millis(500),
        )
        .err()
        .unwrap();
        assert!(error.contains("port closed"), "{error}");
    }

    #[test]
    fn foreign_dolphins_matches_the_executable_not_the_command_line() {
        let dir = tempfile::tempdir().unwrap();
        let fake = dir.path().join("fz-dolphin-real");
        std::fs::copy("/bin/sleep", &fake).unwrap();
        let alias = dir.path().join("dolphin-alias");
        std::os::unix::fs::symlink(&fake, &alias).unwrap();
        let mut child = (0..50)
            .find_map(|_| match std::process::Command::new(&alias).arg("30").spawn() {
                Err(error) if error.kind() == std::io::ErrorKind::ExecutableFileBusy => {
                    std::thread::sleep(std::time::Duration::from_millis(20));
                    None
                }
                result => Some(result.unwrap()),
            })
            .expect("fake Dolphin stayed busy");
        std::thread::sleep(std::time::Duration::from_millis(100));
        let found = foreign_dolphins(&fake, &[]);
        child.kill().unwrap();
        child.wait().unwrap();
        assert!(found.contains(&child.id()), "started through a symlink: {found:?}");
    }

    #[test]
    fn a_busy_port_is_refused_before_anything_starts() {
        let dir = tempfile::tempdir().unwrap();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let helper = Helper { port: listener.local_addr().unwrap().port(), ..helper(dir.path()) };
        let config = LaunchConfig { helper: Some(helper), ..config(dir.path()) };
        let error = Session::start(&config, config.helper.as_ref().unwrap(), &dir.path().join("a.iso"), &dir.path().join("t.jsonl"), &dir.path().join("log"), |_| Ok(true))
            .err()
            .unwrap();
        assert!(error.contains("in use"), "{error}");
        assert!(!dir.path().join("server.args").exists(), "the server must not have started");
    }

    #[test]
    fn readiness_requires_this_builds_iso() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            for body in ["{\"mem1_located\": true, \"iso\": \"/other.iso\"}", "{\"mem1_located\": true, \"iso\": \"/mine.iso\"}"] {
                let (mut stream, _) = listener.accept().unwrap();
                let mut request = [0u8; 512];
                let _ = std::io::Read::read(&mut stream, &mut request);
                let _ = std::io::Write::write_all(&mut stream, format!("HTTP/1.0 200 OK\r\n\r\n{body}").as_bytes());
            }
        });
        assert_eq!(http_ready_for(port, Path::new("/mine.iso")), Ok(false));
        assert_eq!(http_ready_for(port, Path::new("/mine.iso")), Ok(true));
        server.join().unwrap();
    }

    #[test]
    fn a_dolphin_in_an_owned_process_group_is_not_foreign() {
        let dir = tempfile::tempdir().unwrap();
        let fake = dir.path().join("fz-dolphin-grouped");
        std::fs::copy("/bin/sleep", &fake).unwrap();
        // A leader shell in its own group starts the "Dolphin", as
        // gcmem-server does, so Dolphin's PID differs from the group id.
        let mut leader = std::process::Command::new("/bin/sh")
            .arg("-c")
            .arg(format!("{} 30 & wait", fake.display()))
            .process_group(0)
            .spawn()
            .unwrap();
        let group = leader.id();
        let mut found = Vec::new();
        for _ in 0..50 {
            std::thread::sleep(std::time::Duration::from_millis(40));
            // Only this test's group: a real Dolphin elsewhere on the
            // machine is foreign too (by its dolphin-emu executable).
            found = foreign_dolphins(&fake, &[]).into_iter().filter(|pid| process_group(*pid) == Some(group)).collect();
            if !found.is_empty() {
                break;
            }
        }
        let owned: Vec<u32> =
            foreign_dolphins(&fake, &[group]).into_iter().filter(|pid| process_group(*pid) == Some(group)).collect();
        // SAFETY: kill the test's own process group.
        unsafe {
            libc::kill(-(group as i32), libc::SIGKILL);
        }
        leader.wait().unwrap();
        assert_eq!(found.len(), 1, "{found:?}");
        assert_ne!(found[0], group);
        assert!(owned.is_empty(), "{owned:?}");
    }

    #[test]
    fn foreign_dolphins_finds_other_processes() {
        let dir = tempfile::tempdir().unwrap();
        let fake = dir.path().join("fz-dolphin-test");
        std::fs::copy("/bin/sleep", &fake).unwrap();
        // Another test thread forking while the copy was open for writing
        // makes exec fail with ETXTBSY; retry that, as gx-test's spawn_fake does.
        let mut child = (0..50)
            .find_map(|_| match std::process::Command::new(&fake).arg("30").spawn() {
                Err(error) if error.kind() == std::io::ErrorKind::ExecutableFileBusy => {
                    std::thread::sleep(std::time::Duration::from_millis(20));
                    None
                }
                result => Some(result.unwrap()),
            })
            .expect("fake Dolphin stayed busy");
        std::thread::sleep(std::time::Duration::from_millis(100));
        assert!(foreign_dolphins(&fake, &[]).contains(&child.id()));
        assert!(!foreign_dolphins(&fake, &[child.id()]).contains(&child.id()));
        child.kill().unwrap();
        child.wait().unwrap();
    }
}
