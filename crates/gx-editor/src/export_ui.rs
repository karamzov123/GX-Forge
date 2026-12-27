//! File → Build map set… (`Ctrl+Shift+B`): asks whether to create a
//! **PC map set** (FZGX-Native) or a **GameCube map set** (Dolphin / console).
//! GameCube map sets display live Space, RAM, and CPU capability indicators
//! against retail GameCube limits while still allowing the user to build if
//! any indicator is exceeded.

use super::TrackTab;
use eframe::egui;
use gx_project::{CapabilityGauge, CapabilityLevel, GcCapabilities};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, channel};

/// Top-level target chosen in the Build Map Set dialog.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum MapSetTarget {
    /// Native PC port (FZGX-Native): no GameCube 24 MB / 8.1 MB ARAM cap.
    #[default]
    Pc,
    /// GameCube / Dolphin: displays Space, RAM, and CPU hardware indicators
    /// (advisory — building past limits is still allowed).
    GameCube,
}

/// Output artifact format for a PC map set.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum PcMapFormat {
    /// Standalone folder (`stage/`, `enemy_line/`, `mapset.json`) ready for FZGX-Native.
    #[default]
    Folder,
    /// Portable `.fzcourse` course pack with relaxed PC budget.
    CoursePack,
}

/// Output artifact format for a GameCube map set.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum GcMapFormat {
    /// Patched 1.46 GB GameCube `.iso`.
    #[default]
    Iso,
    /// Portable `.fzcourse` course pack.
    CoursePack,
}

/// Result of a finished map-set build.
#[derive(Debug, Clone)]
pub(super) struct MapSetResult {
    pub path: PathBuf,
    pub summary: String,
    pub detail: String,
}

/// The Build Map Set window's state.
#[derive(Default)]
pub(super) struct PackExport {
    pub open: bool,
    pub target: MapSetTarget,
    pub pc_format: PcMapFormat,
    pub gc_format: GcMapFormat,
    pub name: String,
    pub author: String,
    pub about: String,
    /// The build under way: result or error message.
    pub rx: Option<Receiver<Result<MapSetResult, String>>>,
    pub last: Option<Result<MapSetResult, String>>,
}

fn gauge_color(level: CapabilityLevel) -> egui::Color32 {
    match level {
        CapabilityLevel::Ok => egui::Color32::from_rgb(70, 175, 95),
        CapabilityLevel::Tight => egui::Color32::from_rgb(225, 170, 55),
        CapabilityLevel::OverLimit => egui::Color32::from_rgb(220, 75, 65),
    }
}

fn gauge_badge(level: CapabilityLevel) -> &'static str {
    match level {
        CapabilityLevel::Ok => "OK",
        CapabilityLevel::Tight => "TIGHT",
        CapabilityLevel::OverLimit => "OVER",
    }
}

fn show_capability_row(ui: &mut egui::Ui, label: &str, gauge: &CapabilityGauge) {
    let color = gauge_color(gauge.level);
    ui.horizontal(|ui| {
        ui.strong(label);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.colored_label(color, egui::RichText::new(gauge_badge(gauge.level)).strong().small());
            ui.label(&gauge.summary);
        });
    });
    let bar = egui::ProgressBar::new(gauge.ratio.clamp(0.0, 1.0))
        .fill(color)
        .desired_height(8.0);
    ui.add(bar).on_hover_text(&gauge.detail);
    ui.weak(egui::RichText::new(&gauge.detail).small());
    ui.add_space(4.0);
}

impl TrackTab {
    pub(super) fn open_pack_export(&mut self) {
        let export = &mut self.pack_export;
        if export.name.is_empty() {
            // The folder's name, as far as the game's font writes it.
            let folder = self
                .workspace
                .root()
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            export.name = folder
                .chars()
                .map(|c| if c.is_ascii_alphanumeric() || " -'.&".contains(c) { c } else { ' ' })
                .take(31)
                .collect::<String>()
                .trim()
                .to_string();
        }
        export.open = true;
    }

    /// Compute current GameCube hardware capability indicators (exact if we
    /// have a build report for the current layout revision & slot, else fast
    /// live estimate from the layout and preview).
    pub(super) fn gc_capabilities(&self) -> GcCapabilities {
        if let Some((rev, slot, report)) = &self.last_build_report
            && *rev == self.doc.revision()
            && *slot == self.slot
        {
            return GcCapabilities::from_report(report, self.slot, None);
        }
        let nodes = self.preview.markers.nodes.len();
        let scenery = self
            .doc
            .layout
            .retail_scenery
            .iter()
            .filter(|m| !m.hidden)
            .count()
            + self.doc.layout.scenery.len();
        GcCapabilities::estimate(&self.doc.layout, self.slot, nodes, scenery)
    }

    /// Start building the chosen PC or GameCube map set to `path` on a worker.
    pub(super) fn start_map_set_build(&mut self, path: PathBuf) {
        let (layout, iso, root) = (
            self.doc.layout.clone(),
            self.retail_iso.clone(),
            self.workspace.root().to_path_buf(),
        );
        let slot = self.slot;
        let target = self.pack_export.target;
        let pc_format = self.pack_export.pc_format;
        let gc_format = self.pack_export.gc_format;
        let info = gx_project::pack::PackInfo {
            name: self.pack_export.name.clone(),
            author: self.pack_export.author.clone(),
            about: self.pack_export.about.clone(),
        };
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let outcome = (|| -> Result<MapSetResult, String> {
                let slot = gx_track::CourseSlot::new(u16::from(slot)).map_err(|e| e.to_string())?;
                let workspace = gx_project::TrackWorkspace::open(&root).map_err(|e| e.to_string())?;
                let visuals = gx_project::TrackVisuals {
                    surface_art: Some(iso.clone()),
                    allow_over_budget: true,
                    ..gx_project::TrackVisuals::course01_default()
                };
                match (target, pc_format, gc_format) {
                    (MapSetTarget::Pc, PcMapFormat::Folder, _) => {
                        let built = workspace
                            .export_pc_map_set(&layout, slot, &iso, &visuals, &info, &path)
                            .map_err(|e| e.to_string())?;
                        Ok(MapSetResult {
                            path: built.dir.clone(),
                            summary: format!("PC map set written ({} files)", built.files.len()),
                            detail: format!(
                                "Put the folder {} into FZGX-Native's mods folder. It holds files made from your disc: to share the track, export a course pack",
                                built.dir.display()
                            ),
                        })
                    }
                    (MapSetTarget::Pc, PcMapFormat::CoursePack, _) => {
                        let pack = workspace
                            .export_pack_with_options(&layout, slot, &iso, &visuals, &info, true)
                            .map_err(|e| e.to_string())?;
                        let text = serde_json::to_vec_pretty(&pack).map_err(|e| e.to_string())?;
                        std::fs::write(&path, text).map_err(|e| format!("{}: {e}", path.display()))?;
                        Ok(MapSetResult {
                            path,
                            summary: format!("PC course pack written (fingerprint {})", &pack.fingerprint[..12]),
                            detail: format!("Fingerprint {}", pack.fingerprint),
                        })
                    }
                    (MapSetTarget::GameCube, _, GcMapFormat::Iso) => {
                        if path.exists() {
                            std::fs::remove_file(&path).map_err(|e| format!("{}: {e}", path.display()))?;
                        }
                        let built = workspace
                            .build_iso_to(&layout, slot, &iso, &visuals, &path, true)
                            .map_err(|e| e.to_string())?;
                        Ok(MapSetResult {
                            path: built.iso,
                            summary: format!(
                                "GameCube ISO written (slot {:02}, {} nodes)",
                                slot.get(),
                                built.report.nodes
                            ),
                            detail: "Ready to boot in Dolphin or on GameCube hardware (Nintendont / Swiss).".into(),
                        })
                    }
                    (MapSetTarget::GameCube, _, GcMapFormat::CoursePack) => {
                        let pack = workspace
                            .export_pack_with_options(&layout, slot, &iso, &visuals, &info, true)
                            .map_err(|e| e.to_string())?;
                        let text = serde_json::to_vec_pretty(&pack).map_err(|e| e.to_string())?;
                        std::fs::write(&path, text).map_err(|e| format!("{}: {e}", path.display()))?;
                        Ok(MapSetResult {
                            path,
                            summary: format!("GameCube course pack written (fingerprint {})", &pack.fingerprint[..12]),
                            detail: format!(
                                "Fingerprint {} · rebuild with: gx course-pack apply PACK --iso DISC --out FOLDER",
                                pack.fingerprint
                            ),
                        })
                    }
                }
            })();
            let _ = tx.send(outcome);
        });
        self.pack_export.rx = Some(rx);
        self.pack_export.last = None;
    }

    /// The Build Map Set window.
    pub(super) fn pack_export_window(&mut self, ctx: &egui::Context) {
        if let Some(rx) = &self.pack_export.rx
            && let Ok(outcome) = rx.try_recv()
        {
            self.pack_export.rx = None;
            self.status = match &outcome {
                Ok(result) => format!("{}: {}", result.summary, result.path.display()),
                Err(error) => format!("map set build failed: {error}"),
            };
            self.pack_export.last = Some(outcome);
        }
        if self.pack_export.rx.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
        if !self.pack_export.open {
            return;
        }
        let mut open = true;
        let mut trigger_build = false;
        let gc_caps = (self.pack_export.target == MapSetTarget::GameCube).then(|| self.gc_capabilities());

        egui::Window::new("Build Map Set")
            .open(&mut open)
            .resizable(false)
            .default_width(470.0)
            .show(ctx, |ui| {
                ui.strong("What do you wish to create?");
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    let pc_selected = self.pack_export.target == MapSetTarget::Pc;
                    let gc_selected = self.pack_export.target == MapSetTarget::GameCube;
                    if ui
                        .selectable_label(pc_selected, egui::RichText::new("💻 PC Map Set (FZGX-Native)").strong())
                        .on_hover_text("For the native PC port: expanded 48 MB ARAM and no GameCube hardware caps")
                        .clicked()
                    {
                        self.pack_export.target = MapSetTarget::Pc;
                    }
                    if ui
                        .selectable_label(gc_selected, egui::RichText::new("🎮 GameCube Map Set").strong())
                        .on_hover_text("For Dolphin or real GameCube hardware, with live Space / RAM / CPU indicators")
                        .clicked()
                    {
                        self.pack_export.target = MapSetTarget::GameCube;
                    }
                });
                ui.add_space(6.0);

                match self.pack_export.target {
                    MapSetTarget::Pc => {
                        ui.weak("Builds for FZGX-Native without GameCube RAM or disc-extent caps (uses the PC port's 48 MB ARAM).");
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            ui.label("Format");
                            ui.radio_value(&mut self.pack_export.pc_format, PcMapFormat::Folder, "PC Map Set Folder")
                                .on_hover_text("Writes stage/, enemy_line/ and mapset.json into a folder");
                            ui.radio_value(&mut self.pack_export.pc_format, PcMapFormat::CoursePack, "Course Pack (.fzcourse)")
                                .on_hover_text("Portable .fzcourse recipe over the player's USA disc");
                        });
                    }
                    MapSetTarget::GameCube => {
                        ui.weak("Builds for Dolphin or real GameCube hardware. Indicators below are advisory — you can still build if limits are exceeded.");
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            ui.label("Format");
                            ui.radio_value(&mut self.pack_export.gc_format, GcMapFormat::Iso, "Patched ISO (.iso)")
                                .on_hover_text("Full 1.46 GB GameCube ISO patched for the target course slot");
                            ui.radio_value(&mut self.pack_export.gc_format, GcMapFormat::CoursePack, "Course Pack (.fzcourse)")
                                .on_hover_text("Portable .fzcourse recipe over the player's USA disc");
                        });
                        if let Some(caps) = &gc_caps {
                            ui.add_space(6.0);
                            egui::Frame::group(ui.style()).show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.strong("GameCube Hardware Capabilities");
                                    ui.weak(if caps.measured { "(measured)" } else { "(estimated)" });
                                });
                                ui.add_space(4.0);
                                show_capability_row(ui, "Disc / Slot Space", &caps.space);
                                show_capability_row(ui, "RAM (MEM1 / ARAM)", &caps.ram);
                                show_capability_row(ui, "CPU (Gekko 486 MHz)", &caps.cpu);
                                if caps.any_over_limit() {
                                    ui.colored_label(
                                        egui::Color32::from_rgb(255, 165, 90),
                                        "⚠ Exceeds GameCube retail limits — may lag or crash on real hardware. Building is still allowed.",
                                    );
                                }
                            });
                        }
                    }
                }

                ui.add_space(8.0);
                let (cup, course) = gx_track::courses::course_name(self.slot).unwrap_or(("", "this slot"));
                egui::Grid::new("pack_form").num_columns(2).spacing([8.0, 6.0]).show(ui, |ui| {
                    ui.label("Name");
                    ui.text_edit_singleline(&mut self.pack_export.name).on_hover_text(
                        "At most 31 characters the game's font writes: letters, digits, space and - ' . &",
                    );
                    ui.end_row();
                    ui.label("Author");
                    ui.text_edit_singleline(&mut self.pack_export.author);
                    ui.end_row();
                    ui.label("About");
                    ui.text_edit_singleline(&mut self.pack_export.about);
                    ui.end_row();
                    ui.label("Course slot");
                    ui.label(format!("course {} — {course} ({cup})", self.slot));
                    ui.end_row();
                });

                let needs_game_name = matches!(
                    (self.pack_export.target, self.pack_export.pc_format, self.pack_export.gc_format),
                    (MapSetTarget::Pc, PcMapFormat::CoursePack, _) | (MapSetTarget::GameCube, _, GcMapFormat::CoursePack)
                );
                let name_problem = if needs_game_name {
                    gx_project::pack::check_name(&self.pack_export.name).err()
                } else {
                    None
                };
                if let Some(why) = &name_problem {
                    ui.colored_label(egui::Color32::from_rgb(255, 150, 120), why);
                }
                if let Some(issue) = self
                    .preview
                    .issues
                    .iter()
                    .find(|i| i.severity == gx_track::layout::Severity::Error)
                {
                    ui.colored_label(
                        egui::Color32::from_rgb(255, 150, 120),
                        format!("The track has a geometry error: {}", issue.message),
                    );
                }

                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    let busy = self.pack_export.rx.is_some();
                    let button_label = match (self.pack_export.target, self.pack_export.pc_format, self.pack_export.gc_format) {
                        (MapSetTarget::Pc, PcMapFormat::Folder, _) => "Build PC Map Set…",
                        (MapSetTarget::Pc, PcMapFormat::CoursePack, _) => "Build PC Course Pack…",
                        (MapSetTarget::GameCube, _, GcMapFormat::Iso) => "Build GameCube ISO…",
                        (MapSetTarget::GameCube, _, GcMapFormat::CoursePack) => "Build GameCube Course Pack…",
                    };
                    if ui
                        .add_enabled(name_problem.is_none() && !busy, egui::Button::new(egui::RichText::new(button_label).strong()))
                        .clicked()
                    {
                        trigger_build = true;
                    }
                    if busy {
                        ui.spinner();
                        ui.weak("building map set…");
                    }
                });

                match &self.pack_export.last {
                    Some(Ok(result)) => {
                        ui.add_space(4.0);
                        ui.label(format!("{}: {}", result.summary, result.path.display()));
                        ui.weak(&result.detail);
                    }
                    Some(Err(error)) => {
                        ui.add_space(4.0);
                        ui.colored_label(egui::Color32::from_rgb(255, 150, 120), error);
                    }
                    None => {}
                }
            });

        if trigger_build && self.file_dialog_rx.is_none() {
            let stem = {
                let s = self.pack_export.name.trim().replace(' ', "-");
                if s.is_empty() { format!("course-{:02}", self.slot) } else { s }
            };
            let target = self.pack_export.target;
            let pc_format = self.pack_export.pc_format;
            let gc_format = self.pack_export.gc_format;
            let (tx, rx) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                let picked = match (target, pc_format, gc_format) {
                    (MapSetTarget::Pc, PcMapFormat::Folder, _) => rfd::FileDialog::new()
                        .set_title("Choose output folder for PC Map Set")
                        .pick_folder()
                        .map(|dir| dir.join(&stem)),
                    (MapSetTarget::Pc, PcMapFormat::CoursePack, _) => rfd::FileDialog::new()
                        .set_title("Save PC Course Pack")
                        .set_file_name(format!("{stem}.fzcourse"))
                        .add_filter("Course pack", &["fzcourse"])
                        .save_file(),
                    (MapSetTarget::GameCube, _, GcMapFormat::Iso) => rfd::FileDialog::new()
                        .set_title("Save GameCube ISO")
                        .set_file_name(format!("{stem}.iso"))
                        .add_filter("GameCube ISO", &["iso"])
                        .save_file(),
                    (MapSetTarget::GameCube, _, GcMapFormat::CoursePack) => rfd::FileDialog::new()
                        .set_title("Save GameCube Course Pack")
                        .set_file_name(format!("{stem}.fzcourse"))
                        .add_filter("Course pack", &["fzcourse"])
                        .save_file(),
                };
                let _ = tx.send(picked.map(super::TrackDialogResult::ExportMapSet));
            });
            self.file_dialog_rx = Some(rx);
        }
        self.pack_export.open = open;
    }
}
