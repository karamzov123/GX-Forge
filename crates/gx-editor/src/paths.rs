//! File → Paths…: where the programs and folders outside a track are. Each
//! is typed or chosen there and kept in the settings file; one left empty
//! is taken from its `GX_*` variable, else looked for in the usual places.
//! Nothing here assumes one computer's folders.

use crate::settings::{self, Pref};
use eframe::egui;
use std::path::{Path, PathBuf};

/// One path the editor can be told.
pub struct Entry {
    pub pref: Pref,
    /// The variable that gives it when the window does not.
    pub var: &'static str,
    pub label: &'static str,
    pub about: &'static str,
    pub folder: bool,
}

const fn entry(name: &'static str, var: &'static str, label: &'static str, about: &'static str, folder: bool) -> Entry {
    Entry { pref: Pref { name, legacy: name }, var, label, about, folder }
}

pub const PC_GAME: Entry = entry(
    "pc_game",
    "GX_PC_BIN",
    "FZGX-Native game",
    "The program \"F-Zero GX\" in the folder of a game made with FZGX-Native (USA version). Build & Test races your track in it",
    false,
);
pub const MODS: Entry = entry(
    "mods_dir",
    "GX_MODS",
    "Mods folder",
    "Where finished tracks go: File → Export as a mod, and Grand Prix mods. Empty: the mods folder of the FZGX-Native game above, whose menu has a page to switch them on and off. Build & Test does not use it",
    true,
);
pub const DOLPHIN: Entry = entry("dolphin", "GX_DOLPHIN", "Dolphin", "The Dolphin emulator's program, for Build & Test with a GameCube disc image", false);
pub const DOLPHIN_USER: Entry = entry(
    "dolphin_user",
    "GX_DOLPHIN_PROFILE",
    "Dolphin user folder",
    "The folder with Dolphin's own settings (it has Config inside). Needed only to race with the controller you set up there; the keyboard works without it",
    true,
);
pub const HELPER: Entry = entry("trace_helper", "GX_GCMEM_SERVER", "Memory helper", "gcmem-server.py: starts Dolphin and reads the race from its memory, for position traces", false);
pub const HELPER_DOL: Entry = entry("trace_dol", "GX_DOL", "main.dol", "The game's main.dol, taken from your own disc: the memory helper reads it", false);
pub const TRACE: Entry = entry("trace_script", "GX_RACER_TRACE", "Trace script", "racer_trace.py (in this project's scripts/runtime): writes the positions down", false);
pub const PYTHON: Entry = entry("python", "GX_PYTHON", "Python 3", "Runs the memory helper and the trace script", false);

const DOLPHIN_ARGS: Pref = Pref { name: "dolphin_args", legacy: "dolphin_args" };

/// The person's own folder.
pub fn home() -> Option<PathBuf> {
    ["HOME", "USERPROFILE"].iter().find_map(std::env::var_os).filter(|h| !h.is_empty()).map(PathBuf::from)
}

/// Where the editor keeps what it makes for itself.
pub fn data_dir() -> PathBuf {
    let base = if cfg!(windows) { std::env::var_os("APPDATA") } else { std::env::var_os("XDG_DATA_HOME") };
    let base = base.filter(|b| !b.is_empty()).map(PathBuf::from).or_else(|| home().map(|h| h.join(".local/share")));
    base.unwrap_or_else(std::env::temp_dir).join("gx-forge")
}

/// Show a folder in the system's file manager.
pub fn show_folder(folder: &Path) {
    if !folder.is_dir() {
        return;
    }
    let program = if cfg!(windows) { "explorer" } else if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
    if let Ok(mut child) = std::process::Command::new(program).arg(folder).spawn() {
        std::thread::spawn(move || child.wait());
    }
}

/// `~` at the start of a typed path is the person's own folder.
pub fn expand(text: &str) -> PathBuf {
    let text = text.trim().trim_matches('"');
    match (text.strip_prefix('~'), home()) {
        (Some(rest), Some(home)) if rest.is_empty() || rest.starts_with(['/', '\\']) => home.join(rest.trim_start_matches(['/', '\\'])),
        _ => PathBuf::from(text),
    }
}

fn on_path(names: &[&str]) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path).flat_map(|dir| names.iter().map(move |name| dir.join(name))).find(|p| p.is_file())
}

/// Where `entry` usually is, when nobody said.
fn usual_place(name: &str) -> Option<PathBuf> {
    let first = |list: Vec<Option<PathBuf>>, ok: fn(&Path) -> bool| list.into_iter().flatten().find(|p| ok(p));
    let under = |var: &str, rest: &str| std::env::var_os(var).map(|base| PathBuf::from(base).join(rest));
    match name {
        "pc_game" => on_path(&["fzgx"]),
        "dolphin" if cfg!(windows) => first(vec![under("ProgramFiles", "Dolphin/Dolphin.exe"), under("ProgramFiles", "Dolphin-x64/Dolphin.exe")], Path::is_file),
        "dolphin" => on_path(&["dolphin-emu"]),
        "dolphin_user" => first(
            vec![under("APPDATA", "Dolphin Emulator"), under("USERPROFILE", "Documents/Dolphin Emulator"), home().map(|h| h.join(".dolphin-emu"))],
            |p| p.join("Config").is_dir(),
        ),
        "python" if cfg!(windows) => on_path(&["python3.exe", "python.exe"]),
        "python" => on_path(&["python3"]),
        _ => None,
    }
}

/// Where a path came from, for the window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum From {
    Chosen,
    Variable,
    Found,
}

/// `entry`'s path: what was chosen, else its variable, else its usual place.
pub fn find(ctx: &egui::Context, entry: &Entry) -> Option<(PathBuf, From)> {
    let chosen = settings::get::<String>(ctx, entry.pref).filter(|t| !t.trim().is_empty()).map(|t| (expand(&t), From::Chosen));
    chosen
        .or_else(|| std::env::var_os(entry.var).filter(|v| !v.is_empty()).map(|v| (PathBuf::from(v), From::Variable)))
        .or_else(|| {
            let usual = if entry.pref.name == MODS.pref.name { usual_mods(find(ctx, &PC_GAME).map(|f| f.0).as_deref()) } else { usual_place(entry.pref.name) };
            usual.map(|p| (p, From::Found))
        })
}

/// The mods folder of the game `program`. A portable one (it has a file
/// `portable.txt`) keeps its own beside it.
fn usual_mods(program: Option<&Path>) -> Option<PathBuf> {
    // (The game takes the second name too: Windows hides the ending of the first.)
    let portable = |dir: &&Path| ["portable.txt", "portable.txt.txt"].iter().any(|name| dir.join(name).exists());
    program.and_then(Path::parent).filter(portable).map(|dir| dir.join("user").join("mods")).or_else(gx_project::fzgx_pc_mods_dir)
}

/// Where finished mods go.
pub fn mods_dir(ctx: &egui::Context) -> Option<PathBuf> {
    find(ctx, &MODS).map(|(path, _)| path)
}

/// The paths Build & Test uses, found once when it starts.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Paths {
    pub pc_game: Option<PathBuf>,
    pub dolphin: Option<PathBuf>,
    pub dolphin_user: Option<PathBuf>,
    pub dolphin_args: Vec<String>,
    pub helper: Option<PathBuf>,
    pub helper_dol: Option<PathBuf>,
    pub trace: Option<PathBuf>,
    pub python: Option<PathBuf>,
}

impl Paths {
    pub fn load(ctx: &egui::Context) -> Paths {
        let get = |entry: &Entry| find(ctx, entry).map(|(path, _)| path);
        Paths {
            pc_game: get(&PC_GAME),
            dolphin: get(&DOLPHIN),
            dolphin_user: get(&DOLPHIN_USER),
            dolphin_args: dolphin_args(ctx).split_whitespace().map(str::to_string).collect(),
            helper: get(&HELPER),
            helper_dol: get(&HELPER_DOL),
            trace: get(&TRACE),
            python: get(&PYTHON),
        }
    }
}

fn dolphin_args(ctx: &egui::Context) -> String {
    settings::get::<String>(ctx, DOLPHIN_ARGS).or_else(|| std::env::var("GX_DOLPHIN_ARGS").ok()).unwrap_or_default()
}

/// Ask for a file or folder without stopping the window.
pub fn choose(title: &str, folder: bool) -> std::sync::mpsc::Receiver<Option<PathBuf>> {
    let (tx, rx) = std::sync::mpsc::channel();
    let title = title.to_owned();
    std::thread::spawn(move || {
        let dialog = rfd::FileDialog::new().set_title(title);
        let _ = tx.send(if folder { dialog.pick_folder() } else { dialog.pick_file() });
    });
    rx
}

/// A chooser that is open, and the setting it is for.
#[derive(Default)]
pub struct Choosing(Option<(&'static str, std::sync::mpsc::Receiver<Option<PathBuf>>)>);

/// What the window calls the disc image's row while its chooser is open.
const DISC: &str = "source_iso";

fn state(ui: &mut egui::Ui, path: Option<&Path>, folder: bool, note: &str) {
    match path {
        None => ui.weak("not set"),
        Some(p) if (folder && p.is_dir()) || (!folder && p.is_file()) => ui.colored_label(egui::Color32::from_rgb(90, 210, 125), "✔").on_hover_text(format!("{}{note}", p.display())),
        Some(p) => ui.colored_label(egui::Color32::LIGHT_RED, "✖ not there").on_hover_text(p.display().to_string()),
    };
}

fn name(ui: &mut egui::Ui, label: &str, about: &str) {
    ui.horizontal(|ui| {
        ui.set_min_width(150.0);
        ui.label(label).on_hover_text(about);
    });
}

/// (A grid would squeeze a field to its narrowest column.)
fn field(ui: &mut egui::Ui, text: &mut String, hint: String) -> egui::Response {
    ui.add_sized([470.0, 20.0], egui::TextEdit::singleline(text).hint_text(hint))
}

fn row(ui: &mut egui::Ui, entry: &Entry, choosing: &mut Choosing) {
    let ctx = ui.ctx().clone();
    let mut text = settings::get::<String>(&ctx, entry.pref).unwrap_or_default();
    let found = find(&ctx, entry);
    name(ui, entry.label, entry.about);
    let hint = match &found {
        Some((path, From::Variable | From::Found)) => path.display().to_string(),
        _ => "empty: looked for by itself".into(),
    };
    if field(ui, &mut text, hint).on_hover_text(entry.about).changed() {
        let _ = settings::set(&ctx, entry.pref, text.clone());
    }
    if ui.add_enabled(choosing.0.is_none(), egui::Button::new("Choose…")).clicked() {
        choosing.0 = Some((entry.pref.name, choose(entry.label, entry.folder)));
    }
    let note = match found {
        Some((_, From::Variable)) => format!(" (from {})", entry.var),
        Some((_, From::Found)) => " (found by itself)".into(),
        _ => String::new(),
    };
    state(ui, found.as_ref().map(|f| f.0.as_path()), entry.folder, &note);
    ui.end_row();
}

/// The window's rows. `iso` is the app's own disc image path.
pub fn show(ui: &mut egui::Ui, iso: &mut String, choosing: &mut Choosing) {
    if let Some((name, rx)) = choosing.0.take() {
        match rx.try_recv() {
            Ok(Some(path)) if name == DISC => *iso = path.display().to_string(),
            Ok(Some(path)) => {
                if let Some(entry) = [PC_GAME, MODS, DOLPHIN, DOLPHIN_USER, HELPER, HELPER_DOL, TRACE, PYTHON].into_iter().find(|e| e.pref.name == name) {
                    let _ = settings::set(ui.ctx(), entry.pref, path.display().to_string());
                }
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {
                choosing.0 = Some((name, rx));
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
            }
            _ => {}
        }
    }
    let grid = |ui: &mut egui::Ui, id: &str, rows: &mut dyn FnMut(&mut egui::Ui)| {
        egui::Grid::new(id).num_columns(4).min_col_width(0.0).spacing([10.0, 6.0]).show(ui, |ui| rows(ui));
    };
    ui.strong("The game");
    grid(ui, "paths_game", &mut |ui| {
        let about = "Your own copy of F-Zero GX, USA version, as a plain .iso. Models, textures and the course template are read from it; it is never changed";
        name(ui, "Disc image", about);
        field(ui, iso, String::new()).on_hover_text(about);
        if ui.add_enabled(choosing.0.is_none(), egui::Button::new("Choose…")).clicked() {
            choosing.0 = Some((DISC, choose("F-Zero GX disc image", false)));
        }
        let path = expand(iso);
        state(ui, (!iso.trim().is_empty()).then_some(path.as_path()), false, "");
        ui.end_row();
    });
    ui.add_space(8.0);
    ui.strong("Build & Test");
    grid(ui, "paths_test", &mut |ui| {
        row(ui, &PC_GAME, choosing);
        row(ui, &DOLPHIN, choosing);
        row(ui, &DOLPHIN_USER, choosing);
    });
    ui.weak("One of the two games is enough. An empty field is looked for by itself.");
    ui.add_space(8.0);
    ui.strong("Finished tracks");
    grid(ui, "paths_mods", &mut |ui| row(ui, &MODS, choosing));
    ui.add_space(8.0);
    egui::CollapsingHeader::new("Race traces from Dolphin (for finding faults in a course)").show(ui, |ui| {
        ui.weak("Not needed for racing. With the first three set, a test in Dolphin also writes where every machine drove.");
        grid(ui, "paths_trace", &mut |ui| {
            for entry in [&HELPER, &HELPER_DOL, &TRACE, &PYTHON] {
                row(ui, entry, choosing);
            }
            name(ui, "Dolphin options", "Added to Dolphin's command line, with spaces between them");
            let mut args = dolphin_args(ui.ctx());
            if field(ui, &mut args, String::new()).changed() {
                let _ = settings::set(ui.ctx(), DOLPHIN_ARGS, args);
            }
            ui.end_row();
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chosen_path_comes_before_what_is_found() {
        let ctx = egui::Context::default();
        assert_eq!(find(&ctx, &TRACE), None, "nothing is assumed");
        settings::set(&ctx, TRACE.pref, "~/trace.py".to_string()).unwrap();
        assert_eq!(find(&ctx, &TRACE), Some((home().unwrap().join("trace.py"), From::Chosen)));
        settings::set(&ctx, TRACE.pref, "  ".to_string()).unwrap();
        assert_eq!(find(&ctx, &TRACE), None, "an emptied field is as if never set");
    }

    #[test]
    fn mods_go_to_the_chosen_games_folder() {
        let ctx = egui::Context::default();
        let dir = tempfile::tempdir().unwrap();
        settings::set(&ctx, PC_GAME.pref, dir.path().join("F-Zero GX").display().to_string()).unwrap();
        assert_eq!(mods_dir(&ctx), gx_project::fzgx_pc_mods_dir());
        std::fs::write(dir.path().join("portable.txt"), "").unwrap();
        assert_eq!(mods_dir(&ctx), Some(dir.path().join("user").join("mods")), "a portable game has its own");
        settings::set(&ctx, MODS.pref, "/my/mods".to_string()).unwrap();
        assert_eq!(mods_dir(&ctx), Some(PathBuf::from("/my/mods")));
    }

    #[test]
    fn typed_paths_lose_their_quotes() {
        assert_eq!(expand(" \"/games/F-Zero GX/F-Zero GX\" "), PathBuf::from("/games/F-Zero GX/F-Zero GX"));
        assert_eq!(expand("~other/x"), PathBuf::from("~other/x"));
    }
}
