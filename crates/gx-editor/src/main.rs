// Windows opens no console window beside the editor.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use crate::kit::Choices as _;
use std::{fmt, path::PathBuf, process::Command};

use eframe::egui;
use gx_formats::{disc::Disc, disc_layout::DiscLayout};
use gx_project::ProjectFolder;
use gx_track::CourseSlot;

mod asset_browser;
mod grand_prix;
mod jobs;
mod machines_page;
mod kit;
mod library;
mod names;
mod branch_edit;
mod camera;
mod categories;
mod direct;
mod dolphin;
mod fields;
mod game_view;
mod gizmo;
mod gl_view;
mod items;
mod layout_doc;
mod object_xform;
mod objects;
mod paths;
mod pick;
mod places;
mod presets;
mod course_ui;
mod new_track;
mod refit_tab;
mod retail_project;
mod retail_tree;
mod road_art;
mod scene;
mod settings;
mod simulate;
mod sky_view;
mod start_page;
mod theme;
mod timeline;
mod track_tab;
mod trash;
mod work_plane;

/// The egui font family of icon glyphs (a Nerd Font's symbols), when one
/// was found on this machine.
pub const SYMBOLS: &str = "symbols";
const SYMBOLS_FOUND: &str = "gx_symbols_found";

/// Whether [`SYMBOLS`] can be used (see [`install_symbol_font`]).
pub fn has_symbols(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp(egui::Id::new(SYMBOLS_FOUND))).unwrap_or(false)
}

/// Load a symbols font for icon glyphs (the numbered boxes of the camera
/// views): `GX_SYMBOL_FONT`, else the usual Nerd Font files. Without one
/// the editor draws its own plain shapes.
fn install_symbol_font(ctx: &egui::Context) {
    let candidates = [
        std::env::var("GX_SYMBOL_FONT").unwrap_or_default(),
        "/usr/share/fonts/TTF/SymbolsNerdFont-Regular.ttf".into(),
        "/usr/share/fonts/TTF/SymbolsNerdFontMono-Regular.ttf".into(),
        "/usr/share/fonts/truetype/nerd-fonts/SymbolsNerdFont-Regular.ttf".into(),
        paths::home().map(|h| h.join(".local/share/fonts/SymbolsNerdFont-Regular.ttf").display().to_string()).unwrap_or_default(),
    ];
    // A font file is a few MB at most; refuse anything absurd.
    ctx.set_fonts(theme::fonts());
    let Some(bytes) = candidates.iter().filter(|p| !p.is_empty()).find_map(|p| std::fs::read(p).ok().filter(|b| b.len() < 64 << 20)) else { return };
    let mut fonts = theme::fonts();
    fonts.font_data.insert(SYMBOLS.to_owned(), std::sync::Arc::new(egui::FontData::from_owned(bytes)));
    fonts.families.insert(egui::FontFamily::Name(SYMBOLS.into()), vec![SYMBOLS.to_owned()]);
    ctx.set_fonts(fonts);
    ctx.data_mut(|d| d.insert_temp(egui::Id::new(SYMBOLS_FOUND), true));
}

fn main() -> eframe::Result {
    eframe::run_native(
        "GX Forge",
        // The track view depth-tests its triangles (gl_view).
        // `vsync: false` prevents Wayland EGL `eglSwapBuffers` from blocking
        // on `wl_surface.frame` when occluded/unfocused (which triggers OS
        // "App is not responding" pings).
        eframe::NativeOptions {
            depth_buffer: 24,
            vsync: false,
            viewport: egui::ViewportBuilder::default().with_inner_size([1440.0, 900.0]).with_min_inner_size([900.0, 600.0]),
            ..Default::default()
        },
        Box::new(|cc| {
            install_symbol_font(&cc.egui_ctx);
            // The small preferences live in the settings file.
            settings::use_file(&cc.egui_ctx, settings::path());
            if let Some(settings) = settings::path() {
                names::open(names::beside(&settings));
                presets::open(settings.with_file_name("presets"));
            }
            theme::apply(&cc.egui_ctx);
            let mut editor = Editor::restored(&cc.egui_ctx, cc.storage);
            // `gx-editor <track folder>` opens that track project.
            if let Some(dir) = std::env::args_os().nth(1) {
                editor.track_dir = dir.to_string_lossy().into_owned();
                editor.open_track_project();
            }
            Ok(Box::new(editor))
        }),
    )
}

#[derive(Clone, Copy)]
enum ChoosePathTarget {
    Project,
    SourceIso,
    OutputIso,
    NewTrack,
    OpenTrack,
}

impl ChoosePathTarget {
    fn title(self) -> &'static str {
        match self {
            Self::Project => "Open GX Forge Project",
            Self::SourceIso => "Choose Source GFZE01 ISO",
            Self::OutputIso => "Export Patched GFZE01 ISO",
            Self::NewTrack => "Name your track: it gets a folder of its own",
            Self::OpenTrack => "Open Track Project",
        }
    }

    fn is_directory(self) -> bool {
        matches!(self, Self::Project | Self::OpenTrack)
    }

    fn is_save(self) -> bool {
        matches!(self, Self::OutputIso | Self::NewTrack)
    }

    fn set(self, editor: &mut Editor, value: String) {
        match self {
            Self::Project => editor.project_path = value,
            Self::SourceIso => editor.iso_path = value,
            Self::OutputIso => editor.output_iso = value,
            Self::NewTrack | Self::OpenTrack => editor.track_dir = value,
        }
    }
}

enum PendingPathAction {
    NewTrackWithLayout(gx_track::layout::Layout),
    OpenTrack,
    SetSourceIso,
    LoadProject,
    ImportIso,
    PatchIso,
}

#[derive(Default)]
struct Editor {
    project_path: String,
    iso_path: String,
    target_slot: String,
    output_iso: String,
    patch_target_slot: String,
    mem1_dump_path: String,
    project: Option<ProjectFolder>,
    undo_stack: Vec<ProjectFolder>,
    redo_stack: Vec<ProjectFolder>,
    history: Vec<String>,
    layout_status: String,
    layout_files: Vec<String>,
    node_index: usize,
    node_info: String,
    checkpoint_info: String,
    project_overview: String,
    track_length: String,
    area_index: usize,
    start: String,
    end: String,
    lateral_start: String,
    lateral_end: String,
    checkpoint_index: usize,
    checkpoint_plane_start: bool,
    checkpoint_x: String,
    checkpoint_y: String,
    checkpoint_z: String,
    map_zoom: f32,
    map_pan: egui::Vec2,
    map_drag_start: egui::Vec2,
    preview_yaw: f32,
    preview_pitch: f32,
    preview_zoom: f32,
    show_3d_planes: bool,
    show_3d_normals: bool,
    show_3d_labels: bool,
    show_opaque_overlay: bool,
    selected_checkpoint: Option<usize>,
    hovered_checkpoint: Option<usize>,
    last_validation_succeeded: bool,
    status: String,
    /// The last thing that could not be done (shown as such).
    failure: String,
    track: Option<track_tab::TrackTab>,
    /// Reshaping the loaded retail course through control points.
    refit: Option<refit_tab::RefitTab>,
    track_dir: String,
    retail_tree: retail_tree::RetailTree,
    /// File → Paths… is open.
    paths_open: bool,
    /// The "New track" window is open.
    new_track_open: bool,
    choosing_path: paths::Choosing,
    /// Comprehensive Start Page & Community Track Browser state.
    start_page: start_page::StartPageState,
    /// Track path to record in persistent recent tracks on the next UI frame.
    pending_recent_track: Option<PathBuf>,
    /// Background desktop file chooser so the UI loop never freezes ("not responding").
    pending_dialog: Option<(
        ChoosePathTarget,
        PendingPathAction,
        std::sync::mpsc::Receiver<Result<Option<String>, String>>,
    )>,
    /// Background track project create/open worker so ISO template extraction never freezes the UI.
    pending_track_open: Option<(PathBuf, bool, std::sync::mpsc::Receiver<Result<track_tab::TrackTab, String>>)>,
}

impl Editor {
    fn new() -> Self {
        Self {
            target_slot: "1".into(),
            preview_zoom: 1.0,
            show_3d_planes: true,
            show_3d_normals: true,
            show_3d_labels: true,
            show_opaque_overlay: true,
            ..Self::default()
        }
    }

    /// Keep the Source ISO for the next run (in the settings file).
    fn remember(&self, ctx: &egui::Context) {
        if !self.iso_path.is_empty() {
            let _ = settings::set(ctx, SOURCE_ISO, self.iso_path.clone());
        }
    }

    /// A new editor with what the last run remembered: the Source ISO path
    /// (in the settings file; older runs kept it in eframe's storage).
    fn restored(ctx: &egui::Context, storage: Option<&dyn eframe::Storage>) -> Self {
        let mut editor = Self::new();
        if let Some(iso) = settings::get::<String>(ctx, SOURCE_ISO).or_else(|| storage.and_then(|s| s.get_string(SOURCE_ISO_KEY))) {
            editor.iso_path = iso;
        }
        editor
    }

    /// Open the Reshape tab on the saved project (apply_lens starts from the
    /// retail course kept in it, so unsaved edits are not part of it).
    fn open_refit(&mut self) {
        let iso = PathBuf::from(&self.iso_path);
        if !iso.is_file() {
            self.fail("Choose your game disc first (File → Paths…)".into());
            return;
        }
        let path = PathBuf::from(self.project_path.trim());
        match refit_tab::RefitTab::open(path, iso) {
            Ok(tab) => {
                self.status = format!("Reshaping {} control points", tab.doc.edited.points.len());
                self.refit = Some(tab);
            }
            Err(error) => self.fail(format!("Reshape failed to open: {error}")),
        }
    }

    /// Close the open track project, saving its layout first. False (and the
    /// tab stays open) when the save fails.
    fn close_track_project(&mut self) -> bool {
        if let Some(track) = &mut self.track {
            if let Err(error) = track.close() {
                self.fail(format!("The track was not closed: {error}"));
                return false;
            }
            self.track = None;
            self.start_page.tracks_changed();
        }
        true
    }

    fn new_track_project(&mut self) {
        self.new_track_project_with_layout(presets::demo());
    }

    /// Do what was chosen on the Home page or in the New track window.
    fn start(&mut self, context: &egui::Context, action: start_page::StartAction) {
        let source_iso_ready = PathBuf::from(&self.iso_path).is_file();
        match action {
            start_page::StartAction::OpenTrack(path) => {
                self.track_dir = path.display().to_string();
                self.open_track_project();
            }
            start_page::StartAction::NewTrack(_) if !source_iso_ready => {
                self.fail("Choose your game disc first: a track is built from it".into());
                self.paths_open = true;
            }
            start_page::StartAction::NewFromCourse(_) if !source_iso_ready => {
                self.fail("Choose your game disc first: the course is read from it".into());
                self.paths_open = true;
            }
            start_page::StartAction::NewFromCourse(course) => match gx_project::course::layout_of(std::path::Path::new(&self.iso_path), course) {
                Ok(layout) => self.start_choose_path(context, ChoosePathTarget::NewTrack, PendingPathAction::NewTrackWithLayout(layout)),
                Err(error) => self.fail(format!("This course can't be read: {error}")),
            },
            start_page::StartAction::NewTrack(layout) => {
                self.start_choose_path(
                    context, ChoosePathTarget::NewTrack,
                    PendingPathAction::NewTrackWithLayout(*layout),
                );
            }
            start_page::StartAction::OpenTrackDialog => {
                self.start_choose_path(context, ChoosePathTarget::OpenTrack, PendingPathAction::OpenTrack);
            }
            start_page::StartAction::ImportRetailIso => {
                self.paths_open = true;
            }
            start_page::StartAction::OpenCommunityPack(pack_path) => {
                if let Ok(text) = std::fs::read(&pack_path)
                    && let Ok(pack) = gx_project::pack::CoursePack::read(&text)
                    && let Some(layout_val) = pack.layout.filter(gx_project::pack::names_only_own_files)
                    && let Ok(layout) = serde_json::from_value::<gx_track::layout::Layout>(layout_val)
                {
                    self.start_choose_path(
                        context, ChoosePathTarget::NewTrack,
                        PendingPathAction::NewTrackWithLayout(layout),
                    );
                } else {
                    self.status = format!("Could not read embedded layout from {}", pack_path.display());
                }
            }
            start_page::StartAction::BuildGrandPrixMod { name, assignments, bgm } => {
                let iso = PathBuf::from(&self.iso_path);
                let mods = paths::mods_dir(context);
                self.start_page.gp_build_rx = Some(jobs::start(move || {
                    let mods = mods.ok_or("Choose a mods folder in File → Paths…")?;
                    grand_prix::install_mod(&mods, &name, &assignments, &bgm, &iso)
                }));
                self.start_page.gp_status = None;
            }
            start_page::StartAction::ExportGrandPrixIso { name, assignments } => {
                let iso = PathBuf::from(&self.iso_path);
                self.start_page.gp_build_rx = Some(jobs::start(move || {
                    let out = rfd::FileDialog::new()
                        .set_title("Save Grand Prix Patched GameCube ISO")
                        .set_file_name(format!("{}.iso", name.replace([' ', '/', '\\'], "-")))
                        .add_filter("GameCube ISO", &["iso"])
                        .save_file()
                        .ok_or("ISO export cancelled")?;
                    grand_prix::export_iso(&out, &assignments, &iso)
                }));
                self.start_page.gp_status = None;
            }
            start_page::StartAction::LaunchFzgxPc => {
                let game = paths::Paths::load(context).pc_game;
                self.start_page.gp_status = Some(match dolphin::pc_game(game.as_deref()) {
                    Ok(game) => std::process::Command::new(&game)
                        .spawn()
                        .map(|_| format!("Started {}", game.display()))
                        .map_err(|e| format!("{}: {e}", game.display())),
                    Err(error) => {
                        self.paths_open = true;
                        Err(error)
                    }
                });
            }
        }
    }

    fn new_track_project_with_layout(&mut self, starter: gx_track::layout::Layout) {
        let (iso, root) = (PathBuf::from(&self.iso_path), PathBuf::from(&self.track_dir));
        if !iso.is_file() {
            self.fail("Choose your game disc first (File → Paths…)".into());
            return;
        }
        if self.pending_track_open.is_some() || !self.close_track_project() {
            return;
        }
        self.status = format!("Making {}…", folder_name(&root));
        let (tx, rx) = std::sync::mpsc::channel();
        let root_bg = root.clone();
        std::thread::spawn(move || {
            let res = gx_project::TrackWorkspace::create(&iso, &root_bg, &starter)
                .map_err(|e| e.to_string())
                .and_then(|workspace| track_tab::TrackTab::new(workspace, iso));
            let _ = tx.send(res);
        });
        self.pending_track_open = Some((root, true, rx));
    }

    fn open_track_project(&mut self) {
        let (iso, root) = (PathBuf::from(&self.iso_path), PathBuf::from(&self.track_dir));
        if !iso.is_file() {
            self.fail("Choose your game disc first (File → Paths…)".into());
            return;
        }
        if self.pending_track_open.is_some() || !self.close_track_project() {
            return;
        }
        self.status = format!("Opening {}…", folder_name(&root));
        let (tx, rx) = std::sync::mpsc::channel();
        let root_bg = root.clone();
        std::thread::spawn(move || {
            let res = gx_project::TrackWorkspace::open(&root_bg)
                .map_err(|e| e.to_string())
                .and_then(|workspace| track_tab::TrackTab::new(workspace, iso));
            let _ = tx.send(res);
        });
        self.pending_track_open = Some((root, false, rx));
    }

    /// Say that something could not be done.
    fn fail(&mut self, why: String) {
        self.failure.clone_from(&why);
        self.status = why;
    }

    fn poll_track_open(&mut self, ctx: &egui::Context) {
        let Some((root, created, rx)) = self.pending_track_open.take() else { return };
        match rx.try_recv() {
            Ok(Ok(tab)) => {
                self.pending_recent_track = Some(root.clone());
                self.track = Some(tab);
                self.status = if created {
                    format!("{} is made: it is saved in {}", folder_name(&root), root.display())
                } else {
                    format!("{} is open", folder_name(&root))
                };
                ctx.request_repaint();
            }
            Ok(Err(error)) => {
                self.fail(if created { format!("The track could not be made: {error}") } else { format!("The track could not be opened: {error}") });
                ctx.request_repaint();
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {
                self.pending_track_open = Some((root, created, rx));
                ctx.request_repaint_after(std::time::Duration::from_millis(50));
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => self.fail("The track could not be read: its reader stopped".into()),
        }
    }

    fn record_history(&mut self, description: impl Into<String>) {
        self.history.push(description.into());
        if self.history.len() > 24 {
            self.history.remove(0);
        }
    }

    /// Open the desktop's file chooser on a background thread so the window
    /// keeps responding to OS pings while the user browses.
    fn start_choose_path(&mut self, ctx: &egui::Context, target: ChoosePathTarget, after: PendingPathAction) {
        if self.pending_dialog.is_some() {
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let title = target.title().to_owned();
        let is_directory = target.is_directory();
        let is_save = target.is_save();
        // A track begins with a name and a place, so that Enter is enough.
        let folder = matches!(target, ChoosePathTarget::NewTrack | ChoosePathTarget::OpenTrack).then(|| start_page::tracks_folder(ctx)).flatten();
        let name = match &after {
            PendingPathAction::NewTrackWithLayout(layout) => layout.course.as_ref().map(|course| new_track::title(course.stage)),
            _ => None,
        };
        let name = new_track::free_name(folder.as_deref(), &name.unwrap_or_else(|| "New track".into()));
        std::thread::spawn(move || {
            let mut dialog = rfd::FileDialog::new().set_title(title);
            if let Some(folder) = folder {
                dialog = dialog.set_directory(folder);
            }
            // (The system's own chooser asks before a file is written over.)
            let picked = if is_directory {
                dialog.pick_folder()
            } else if matches!(target, ChoosePathTarget::NewTrack) {
                dialog.set_file_name(name).save_file()
            } else if is_save {
                dialog.add_filter("GameCube ISO", &["iso"]).save_file()
            } else {
                dialog.add_filter("GameCube ISO", &["iso", "gcm"]).pick_file()
            };
            let res = Ok(picked.map(|path| path.display().to_string()));
            let _ = tx.send(res);
        });
        self.pending_dialog = Some((target, after, rx));
    }

    fn poll_file_dialog(&mut self, ctx: &egui::Context) {
        let Some((target, after, rx)) = self.pending_dialog.take() else { return };
        match rx.try_recv() {
            Ok(Ok(Some(selected))) => {
                target.set(self, selected);
                match after {
                    PendingPathAction::NewTrackWithLayout(layout) => self.new_track_project_with_layout(layout),
                    PendingPathAction::OpenTrack => self.open_track_project(),
                    PendingPathAction::SetSourceIso => {}
                    PendingPathAction::LoadProject => self.load(),
                    PendingPathAction::ImportIso => self.import_iso(),
                    PendingPathAction::PatchIso => self.patch_iso(),
                }
                ctx.request_repaint();
            }
            Ok(Ok(None)) => {
                self.status = String::new();
                ctx.request_repaint();
            }
            Ok(Err(msg)) => {
                self.status = msg;
                ctx.request_repaint();
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {
                self.pending_dialog = Some((target, after, rx));
                ctx.request_repaint_after(std::time::Duration::from_millis(50));
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {}
        }
    }

}

/// A track's name: its folder's.
fn folder_name(root: &std::path::Path) -> String {
    root.file_name().map_or_else(|| root.display().to_string(), |name| name.to_string_lossy().into_owned())
}

/// eframe storage key of the last Source ISO path.
const SOURCE_ISO_KEY: &str = "gx_source_iso";
const SOURCE_ISO: settings::Pref = settings::Pref { name: "source_iso", legacy: SOURCE_ISO_KEY };

impl eframe::App for Editor {
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        if let Some(refit) = &mut self.refit {
            refit.close();
        }
        if let Some(track) = &mut self.track
            && let Err(error) = track.close()
        {
            eprintln!("gx-editor: {error}");
        }
    }

    fn update(&mut self, context: &egui::Context, _frame: &mut eframe::Frame) {
        kit::escape(context);
        self.remember(context);
        self.poll_file_dialog(context);
        self.poll_track_open(context);
        let menu_pal = theme::palette(context);
        egui::TopBottomPanel::top("main_menu")
            .exact_height(24.0)
            .frame(
                egui::Frame::NONE
                    .fill(menu_pal.bar)
                    .stroke(egui::Stroke::new(1.0_f32, menu_pal.border))
                    .inner_margin(egui::Margin::symmetric(6, 0)),
            )
            .show(context, |ui| {
                ui.spacing_mut().button_padding.y = 2.0;
                ui.horizontal_centered(|ui| {
                    ui.set_height(22.0);
                    egui::MenuBar::new().ui(ui, |ui| {
                ui.menu_button("File", |ui| {
                    // Track projects: what the editor is for.
                    if ui.button("New track…").on_hover_text("Blank, a circle or oval, an in-game course, or a lap that is ready").clicked() {
                        ui.close();
                        self.new_track_open = true;
                    }
                    if ui.button("Open track…").clicked() {
                        ui.close();
                        self.start_choose_path(context, ChoosePathTarget::OpenTrack, PendingPathAction::OpenTrack);
                    }
                    ui.add_enabled_ui(self.track.is_some(), |ui| {
                        if ui.button("Close track").clicked() {
                            if self.close_track_project() {
                                self.status = String::new();
                            }
                            ui.close();
                        }
                    });
                    if let Some(track) = &mut self.track {
                        ui.separator();
                        track.file_entries(ui);
                    }
                    ui.separator();
                    let iso = std::path::Path::new(&self.iso_path).file_name().map_or("none".to_string(), |n| n.to_string_lossy().into_owned());
                    if ui.button(format!("Source ISO: {iso}…")).on_hover_text("The retail GFZE01 ISO every build starts from").clicked() {
                        ui.close();
                        self.start_choose_path(context, ChoosePathTarget::SourceIso, PendingPathAction::SetSourceIso);
                    }
                    // The retail course projects (checkpoint edits, Reshape).
                    ui.menu_button("Retail course project", |ui| {
                        if ui.button("New (empty)").clicked() {
                            self.new_document();
                            ui.close();
                        }
                        if ui.button("Open project…").clicked() {
                            ui.close();
                            self.start_choose_path(context, ChoosePathTarget::Project, PendingPathAction::LoadProject);
                        }
                        if ui.button("Import ISO…").clicked() {
                            self.import_iso();
                            ui.close();
                        }
                        ui.add_enabled_ui(self.project.is_some() && self.track.is_none() && self.refit.is_none(), |ui| {
                            if ui
                                .button("Reshape course (control points)…")
                                .on_hover_text("drag the loaded retail course's control points in 3D; opens the saved project")
                                .clicked()
                            {
                                self.open_refit();
                                ui.close();
                            }
                        });
                        ui.add_enabled_ui(self.project.is_some(), |ui| {
                            if ui.button("Save").clicked() {
                                self.save();
                                ui.close();
                            }
                            if ui.button("Export patched ISO…").clicked() {
                                ui.close();
                                self.start_choose_path(context, ChoosePathTarget::OutputIso, PendingPathAction::PatchIso);
                            }
                        });
                    });
                    if ui.button("Paths…").on_hover_text("Where your disc image, the game and Dolphin are").clicked() {
                        self.paths_open = true;
                        ui.close();
                    }
                    ui.separator();
                    if ui.button("Quit").clicked() {
                        context.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                });
                // An open track brings its own menus (its commands, not the project's).
                if let Some(track) = &mut self.track {
                    track.menus(ui);
                } else if self.project.is_some() && self.refit.is_none() {
                    ui.menu_button("Edit", |ui| {
                        ui.add_enabled_ui(!self.undo_stack.is_empty(), |ui| {
                            if ui.button(format!("Undo ({} available)", self.undo_stack.len())).clicked() {
                                self.undo();
                                ui.close();
                            }
                        });
                        ui.add_enabled_ui(!self.redo_stack.is_empty(), |ui| {
                            if ui.button(format!("Redo ({} available)", self.redo_stack.len())).clicked() {
                                self.redo();
                                ui.close();
                            }
                        });
                    });
                }
                ui.separator();
                let on_home = self.track.is_none() && self.refit.is_none() && self.project.is_none();
                if ui
                    .add_enabled(!on_home, egui::Button::new("🏠 Home"))
                    .on_hover_text("Your tracks, packs and Grand Prix mods. An open track is closed; nothing is lost")
                    .clicked()
                {
                    if self.track.is_some() {
                        if self.close_track_project() {
                            self.status = "".into();
                        }
                    } else {
                        if let Some(mut r) = self.refit.take() {
                            r.close();
                        }
                        self.project = None;
                        self.status = "".into();
                    }
                }
                // (A track and a retail project have a status line at the bottom.)
                if self.track.is_none() && (self.project.is_none() || self.refit.is_some()) {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let failed = !self.status.is_empty() && self.status == self.failure;
                        let text = egui::RichText::new(if failed { format!("⚠ {}", self.status) } else { self.status.clone() });
                        let text = if failed { text.color(theme::palette(ui.ctx()).bad) } else { text };
                        ui.add(egui::Label::new(text).truncate()).on_hover_text(&self.status);
                    });
                }
                    });
                });
        });
        // What the window has to say is read where the track says things.
        if let Some(track) = &mut self.track
            && !self.status.is_empty()
        {
            let text = std::mem::take(&mut self.status);
            if text == self.failure {
                track.fail(text);
            } else {
                track.say(&text, self.pending_recent_track.is_some());
            }
        }
        // File → Paths…: where the game and the programs are.
        if self.track.as_mut().is_some_and(|track| std::mem::take(&mut track.wants_paths)) {
            self.paths_open = true;
        }
        if self.new_track_open {
            let iso = PathBuf::from(&self.iso_path);
            let mut open = true;
            let action = self.start_page.new_track_window(context, &mut open, iso.is_file().then_some(iso.as_path()));
            // (Without the disc the choice stays open: that is asked first.)
            self.new_track_open = open && (action.is_none() || !iso.is_file());
            if let Some(action) = action {
                self.start(context, action);
            }
        }
        let mut paths_open = self.paths_open;
        kit::dialog(context, "Paths", &mut paths_open).resizable(false).show(context, |ui| {
            paths::show(ui, &mut self.iso_path, &mut self.choosing_path);
            ui.add_space(8.0);
            egui::CollapsingHeader::new("Open something by its path").show(ui, |ui| {
                egui::Grid::new("paths").num_columns(3).show(ui, |ui| {
                    ui.label("Track project folder");
                    ui.add(egui::TextEdit::singleline(&mut self.track_dir).desired_width(360.0));
                    ui.horizontal(|ui| {
                        if ui.button("Open").clicked() {
                            self.open_track_project();
                        }
                        if ui.button("New").clicked() {
                            self.new_track_project();
                        }
                    });
                    ui.end_row();
                    ui.label("Retail course project");
                    ui.add(egui::TextEdit::singleline(&mut self.project_path).desired_width(360.0));
                    if ui.button("Open").clicked() {
                        self.load();
                    }
                    ui.end_row();
                });
            });
        });
        self.paths_open = paths_open;
        // A track tab handles its own keys (Ctrl+E splits there, Ctrl+Z undoes the layout).
        let shortcuts = context.input(|input| {
            if self.track.is_some() || self.refit.is_some() {
                return Default::default();
            }
            (
                input.modifiers.command && input.key_pressed(egui::Key::O),
                input.modifiers.command
                    && input.modifiers.shift
                    && input.key_pressed(egui::Key::O),
                input.modifiers.command && input.key_pressed(egui::Key::S),
                input.modifiers.command && input.key_pressed(egui::Key::E),
                input.modifiers.command && input.key_pressed(egui::Key::Z),
                input.modifiers.command && input.key_pressed(egui::Key::Y),
            )
        });
        if shortcuts.0 {
            self.start_choose_path(context, ChoosePathTarget::Project, PendingPathAction::LoadProject);
        } else if shortcuts.1 {
            self.start_choose_path(context, ChoosePathTarget::SourceIso, PendingPathAction::ImportIso);
        } else if shortcuts.2 && self.project.is_some() {
            self.save();
        } else if shortcuts.3 && self.project.is_some() {
            self.patch_iso();
        } else if shortcuts.4 && !self.undo_stack.is_empty() {
            self.undo();
        } else if shortcuts.5 && !self.redo_stack.is_empty() {
            self.redo();
        }
        // A track tab has its own status strip; this bar is the project's.
        egui::TopBottomPanel::bottom("status_bar").show_animated(context, self.track.is_none() && self.refit.is_none() && self.project.is_some(), |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.strong(self.state_label());
                ui.separator();
                ui.label(format!("Undo {} · Redo {}", self.undo_stack.len(), self.redo_stack.len()));
                ui.separator();
                ui.small("Ctrl+O Open · Ctrl+S Save · Ctrl+Z/Y Undo/Redo");
                ui.collapsing(format!("History ({})", self.history.len()), |ui| {
                    if self.history.is_empty() {
                        ui.small("No file or snapshot actions yet");
                    } else {
                        egui::ScrollArea::vertical().max_height(120.0).show(ui, |ui| {
                            for entry in self.history.iter().rev() {
                                ui.label(entry);
                            }
                        });
                    }
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.small(&self.status);
                });
            });
        });
        if let Some(recent_path) = self.pending_recent_track.take() {
            start_page::record_recent_track(context, &recent_path);
            self.start_page.tracks_changed();
        }
        if let Some(track) = &mut self.track {
            track.ui(context);
            return;
        }
        if let Some(refit) = &mut self.refit {
            refit.ui(context);
            if refit.close_requested {
                refit.close();
                self.refit = None;
                // The tab saved what it applied: show it.
                self.load();
            }
            return;
        }
        if self.project.is_none() {
            let source_iso_ready = PathBuf::from(&self.iso_path).is_file();
            let mut start_action = None;
            egui::CentralPanel::default()
                .frame(egui::Frame::NONE.fill(theme::palette(context).bg).inner_margin(egui::Margin::ZERO))
                .show(context, |ui| {
                    start_action = self.start_page.ui(ui, source_iso_ready.then(|| PathBuf::from(&self.iso_path)).as_deref());
                });
            if let Some(action) = start_action {
                self.start(context, action);
            }
            return;
        }
        self.project_view(context);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// In-memory eframe storage.
    #[derive(Default)]
    struct MemoryStorage(std::collections::HashMap<String, String>);

    impl eframe::Storage for MemoryStorage {
        fn get_string(&self, key: &str) -> Option<String> {
            self.0.get(key).cloned()
        }
        fn set_string(&mut self, key: &str, value: String) {
            self.0.insert(key.into(), value);
        }
        fn flush(&mut self) {}
    }

    #[test]
    fn the_source_iso_is_remembered_between_runs() {
        use crate::{SOURCE_ISO_KEY, settings};
        use eframe::egui;
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("settings.json");
        let run = || {
            let ctx = egui::Context::default();
            settings::use_file(&ctx, Some(file.clone()));
            ctx
        };
        let ctx = run();
        let mut first = Editor::restored(&ctx, None);
        assert_eq!(first.iso_path, "", "nothing remembered yet");
        first.iso_path = "/games/fzgx-us.iso".into();
        first.remember(&ctx);
        let second = Editor::restored(&run(), None);
        assert_eq!(second.iso_path, "/games/fzgx-us.iso");
        assert_eq!(second.target_slot, "1", "the other defaults still apply");
        // An older run kept it in eframe's storage: still found.
        let mut storage = MemoryStorage::default();
        eframe::Storage::set_string(&mut storage, SOURCE_ISO_KEY, "/old/gx.iso".into());
        assert_eq!(Editor::restored(&egui::Context::default(), Some(&storage)).iso_path, "/old/gx.iso");
        assert_eq!(Editor::restored(&egui::Context::default(), None).iso_path, "");
    }
}
