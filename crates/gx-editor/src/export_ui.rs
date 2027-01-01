//! File → Export… (`Ctrl+Shift+B`): the finished track as a course pack to
//! share, a folder for FZGX-Native, or a whole disc image. How the track
//! stands against a GameCube's disc, memory and processor is shown for the
//! forms that may be played on one; nothing is refused for being over.

use crate::kit::Choices as _;
use super::TrackTab;
use eframe::egui;
use gx_project::{CapabilityGauge, CapabilityLevel, GcCapabilities};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, channel};

/// What the track is exported as.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum Form {
    /// `.fzcourse`: how to make the course from the player's own disc.
    #[default]
    Pack,
    /// `stage/`, `enemy_line/` and `mapset.json` for FZGX-Native's `mods`.
    NativeFolder,
    /// The whole game (1.46 GB) with the track in its slot.
    Iso,
}

impl Form {
    const ALL: [Form; 3] = [Form::Pack, Form::NativeFolder, Form::Iso];

    fn label(self) -> &'static str {
        match self {
            Form::Pack => "Course pack to share (.fzcourse)",
            Form::NativeFolder => "Mod for FZGX-Native",
            Form::Iso => "Disc image for Dolphin or a GameCube (.iso)",
        }
    }

    fn about(self) -> &'static str {
        match self {
            Form::Pack => "Small, and holds nothing of the game: each player's editor makes the course from their own disc.",
            Form::NativeFolder => "Goes into your mods folder; the game's settings have a page to switch it on and off. For yourself: it holds files made from your disc.",
            Form::Iso => "The whole game, 1.46 GB, with your track in its slot. For yourself: it is your disc.",
        }
    }
}

/// A finished export.
#[derive(Debug, Clone)]
pub(super) struct Exported {
    pub path: PathBuf,
    pub summary: String,
    pub detail: String,
}

/// The Export window's state.
#[derive(Default)]
pub(super) struct PackExport {
    pub open: bool,
    pub form: Form,
    pub name: String,
    pub author: String,
    pub about: String,
    /// The build under way: result or error message.
    pub rx: Option<Receiver<Result<Exported, String>>>,
    pub last: Option<Result<Exported, String>>,
}

fn gauge_color(pal: &crate::theme::Palette, level: CapabilityLevel) -> egui::Color32 {
    match level {
        CapabilityLevel::Ok => pal.good,
        CapabilityLevel::Tight => pal.warn,
        CapabilityLevel::OverLimit => pal.bad,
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
    let color = gauge_color(&crate::theme::palette(ui.ctx()), gauge.level);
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

    /// Export the track in the chosen form to `path`, on a worker.
    pub(super) fn start_export(&mut self, path: PathBuf) {
        let (layout, iso, root) = (
            self.doc.layout.clone(),
            self.retail_iso.clone(),
            self.workspace.root().to_path_buf(),
        );
        let slot = self.slot;
        let form = self.pack_export.form;
        let in_mods = form == Form::NativeFolder && path.parent() == self.mods_dir.as_deref();
        let info = gx_project::pack::PackInfo {
            name: self.pack_export.name.clone(),
            author: self.pack_export.author.clone(),
            about: self.pack_export.about.clone(),
        };
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let outcome = (|| -> Result<Exported, String> {
                let slot = gx_track::CourseSlot::new(u16::from(slot)).map_err(|e| e.to_string())?;
                let workspace = gx_project::TrackWorkspace::open(&root).map_err(|e| e.to_string())?;
                let visuals = gx_project::TrackVisuals {
                    surface_art: Some(iso.clone()),
                    allow_over_budget: true,
                    ..gx_project::TrackVisuals::course01_default()
                };
                match form {
                    Form::NativeFolder => {
                        let write = |dir: &std::path::Path| workspace.export_pc_map_set(&layout, slot, &iso, &visuals, &info, dir).map_err(|e| e.to_string());
                        let built = if in_mods {
                            if let (Some(mods), Some(name)) = (path.parent(), path.file_name().and_then(|n| n.to_str())) {
                                std::fs::create_dir_all(mods).map_err(|e| format!("{}: {e}", mods.display()))?;
                                crate::grand_prix::place_for(mods, name);
                            }
                            // Another's mod of this name is not written over.
                            gx_project::replace::replace_folder(&path, crate::grand_prix::MARK, write)?
                        } else {
                            write(&path)?
                        };
                        Ok(Exported {
                            path,
                            summary: format!("Folder written ({} files)", built.files.len()),
                            detail: format!(
                                "{}. It holds files made from your disc: to share the track, export a course pack",
                                if in_mods { "The game uses it from its next start on" } else { "Put the folder into FZGX-Native's mods folder" }
                            ),
                        })
                    }
                    Form::Iso => {
                        let built = gx_project::replace::replace_file(&path, &[&iso], |staged| {
                            workspace.build_iso_to(&layout, slot, &iso, &visuals, staged, true).map_err(|e| e.to_string())
                        })?;
                        Ok(Exported {
                            path,
                            summary: format!(
                                "Disc image written (slot {:02}, {} nodes)",
                                slot.get(),
                                built.report.nodes
                            ),
                            detail: "Ready to boot in Dolphin or on GameCube hardware (Nintendont / Swiss).".into(),
                        })
                    }
                    Form::Pack => {
                        let pack = workspace
                            .export_pack_with_options(&layout, slot, &iso, &visuals, &info, true)
                            .map_err(|e| e.to_string())?;
                        let text = serde_json::to_vec_pretty(&pack).map_err(|e| e.to_string())?;
                        gx_project::replace::replace_file(&path, &[&iso], |staged| std::fs::write(staged, text).map_err(|e| format!("{}: {e}", staged.display())))?;
                        Ok(Exported {
                            path,
                            summary: format!("Course pack written (fingerprint {})", &pack.fingerprint[..12]),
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

    /// The Export window.
    pub(super) fn pack_export_window(&mut self, ctx: &egui::Context) {
        if let Some(ended) = crate::jobs::poll(&mut self.pack_export.rx) {
            let outcome = ended.result("The export");
            self.status = match &outcome {
                Ok(result) => format!("{}: {}", result.summary, result.path.display()),
                Err(error) => {
                    self.failure = format!("Not exported: {error}");
                    self.failure.clone()
                }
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
        let mut go = false;
        let mut elsewhere = false;
        self.mods_dir = crate::paths::mods_dir(ctx);
        let into_mods = self.mods_dir.clone().filter(|_| self.pack_export.form == Form::NativeFolder);
        let gc_caps = (self.pack_export.form != Form::NativeFolder).then(|| self.gc_capabilities());

        crate::kit::dialog(ctx, "Export", &mut open)
            .resizable(false)
            .default_width(470.0)
            .show(ctx, |ui| {
                ui.set_max_width(470.0);
                for form in Form::ALL {
                    ui.pick_value(&mut self.pack_export.form, form, form.label());
                }
                ui.add_space(4.0);
                ui.add(egui::Label::new(egui::RichText::new(self.pack_export.form.about()).weak()).wrap());
                if let Some(caps) = &gc_caps {
                    ui.add_space(6.0);
                    egui::Frame::group(ui.style()).show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.strong("On a GameCube");
                            ui.weak(if caps.measured { "(measured)" } else { "(estimated)" });
                        });
                        ui.add_space(4.0);
                        show_capability_row(ui, "Disc space", &caps.space);
                        show_capability_row(ui, "Memory", &caps.ram);
                        show_capability_row(ui, "Road and objects", &caps.cpu);
                        if caps.any_over_limit() {
                            ui.colored_label(crate::theme::palette(ui.ctx()).warn, "⚠ More than any of the game's own courses: it may lag or crash on a GameCube. FZGX-Native has more memory. You can export it all the same.");
                        }
                    });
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
                    ui.label("Takes the place of");
                    ui.label(format!("course {} — {course} ({cup})", self.slot));
                    ui.end_row();
                });

                let needs_game_name = self.pack_export.form == Form::Pack;
                let name_problem = if needs_game_name {
                    gx_project::pack::check_name(&self.pack_export.name).err()
                } else {
                    None
                };
                if let Some(why) = &name_problem {
                    ui.colored_label(crate::theme::BAD, why);
                }
                if let Some(issue) = self
                    .preview
                    .issues
                    .iter()
                    .find(|i| i.severity == gx_track::layout::Severity::Error)
                {
                    ui.colored_label(
                        crate::theme::BAD,
                        format!("The track has an error: {}", issue.message),
                    );
                }

                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    let busy = self.pack_export.rx.is_some();
                    if ui
                        .add_enabled(name_problem.is_none() && !busy, egui::Button::new(egui::RichText::new("Export…").strong()).fill(crate::theme::palette(ui.ctx()).go))
                        .clicked()
                    {
                        go = true;
                    }
                    if into_mods.is_some() && ui.add_enabled(!busy, egui::Button::new("Elsewhere…")).on_hover_text("Choose a folder for this export").clicked() {
                        (go, elsewhere) = (true, true);
                    }
                    if busy {
                        ui.spinner();
                        ui.weak("exporting…");
                    }
                });
                if let Some(mods) = &into_mods {
                    ui.add(egui::Label::new(egui::RichText::new(format!("Into {} (File → Paths… changes it)", mods.display())).weak()).wrap());
                }

                match &self.pack_export.last {
                    Some(Ok(result)) => {
                        ui.add_space(4.0);
                        ui.label(format!("{}: {}", result.summary, result.path.display()));
                        ui.weak(&result.detail);
                    }
                    Some(Err(error)) => {
                        ui.add_space(4.0);
                        ui.colored_label(crate::theme::BAD, error);
                    }
                    None => {}
                }
            });

        if go {
            let stem = {
                let s = self.pack_export.name.trim().replace([' ', '/', '\\'], "-");
                if s.is_empty() { format!("course-{:02}", self.slot) } else { s }
            };
            let form = self.pack_export.form;
            if let Some(mods) = into_mods.filter(|_| !elsewhere) {
                self.start_export(mods.join(stem));
                self.pack_export.open = open;
                return;
            }
            self.ask_for_file(move || {
                let picked = match form {
                    Form::NativeFolder => rfd::FileDialog::new().set_title("Where to put the track's folder").pick_folder().map(|dir| dir.join(&stem)),
                    Form::Iso => rfd::FileDialog::new().set_title("Save the disc image").set_file_name(format!("{stem}.iso")).add_filter("GameCube disc image", &["iso"]).save_file(),
                    Form::Pack => rfd::FileDialog::new().set_title("Save the course pack").set_file_name(format!("{stem}.fzcourse")).add_filter("Course pack", &["fzcourse"]).save_file(),
                };
                picked.map(super::TrackDialogResult::Export)
            });
        }
        self.pack_export.open = open;
    }
}
