//! Giving a track that is still an in-game course a road of normal points,
//! which everything can be added to (`gx_project::course::convert`).

use super::*;
use crate::layout_doc::NEEDS_NORMAL_POINTS;

/// The "Change to normal points" window, and what follows it.
pub(super) struct ToNormal {
    /// The command that asked for it: run on the new road.
    then: Option<&'static str>,
    /// The document's revision that `made` is of.
    of: u64,
    job: Option<Receiver<Result<Converted, String>>>,
    made: Option<Converted>,
    /// Changed: what remains is `then`, once the new road is measured.
    done: bool,
}

/// The new layout and what of the course it leaves out.
type Converted = (Layout, Vec<String>);

impl TrackTab {
    /// Ask whether the course's road may become one of normal points.
    pub(super) fn offer_normal_points(&mut self, then: Option<&'static str>) -> Result<(), String> {
        if !self.doc.layout.is_course_road() {
            return Err("The road has normal points already".into());
        }
        let made = self.to_normal.take().filter(|offer| offer.of == self.doc.revision()).and_then(|offer| offer.made);
        self.to_normal = Some(ToNormal { then, of: self.doc.revision(), job: None, made, done: false });
        Ok(())
    }

    /// An edit was refused with `error`: offer the road that would take it.
    pub(super) fn offer_if_needed(&mut self, error: &str) {
        if error.contains(NEEDS_NORMAL_POINTS) {
            let _ = self.offer_normal_points(None);
        }
    }

    pub(super) fn normal_points_window(&mut self, ctx: &egui::Context) {
        let Some(mut offer) = self.to_normal.take() else { return };
        let revision = self.doc.revision();
        if offer.done {
            // (Undone or changed meanwhile: whatever was asked for is off.)
            if offer.of == revision && self.preview.revision == revision {
                if let Some(Err(why)) = offer.then.map(|id| self.run_command(id)) {
                    self.fail(why);
                }
            } else if offer.of == revision {
                self.to_normal = Some(offer);
                ctx.request_repaint_after(Duration::from_millis(50));
            }
            return;
        }
        if !self.doc.layout.is_course_road() {
            return;
        }
        if offer.of != revision {
            (offer.of, offer.job, offer.made) = (revision, None, None);
        }
        if offer.job.is_none() && offer.made.is_none() {
            let (layout, project, repaint) = (self.doc.layout.clone(), self.course.project(), ctx.clone());
            offer.job = Some(crate::jobs::start(move || {
                let project = project.ok_or("the course is not loaded")?;
                let made = gx_project::course::convert(&layout, &project).map_err(|e| e.to_string());
                repaint.request_repaint();
                made
            }));
        }
        if let Some(ended) = crate::jobs::poll(&mut offer.job) {
            match ended.result("reading the course's road") {
                Ok(made) => offer.made = Some(made),
                Err(error) => {
                    self.fail(format!("The road cannot be changed to normal points: {error}"));
                    return;
                }
            }
        }
        let (mut open, mut change, mut cancel) = (true, false, false);
        crate::kit::dialog(ctx, "Change to normal points", &mut open).resizable(false).show(ctx, |ui| {
            ui.set_width(460.0);
            if let Some(command) = offer.then.and_then(commands::find) {
                ui.strong(format!("“{}” needs a road of normal points.", command.label.trim_end_matches('…')));
                ui.add_space(4.0);
            }
            ui.label("Pads, branches, shapes and textures can then be put on the road, and its corners moved one by one. It stays the course's own road until you do: only the stretch you change becomes new road, joined to the original at both ends.");
            ui.add_space(8.0);
            match &offer.made {
                None => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label("Following the course's road…");
                    });
                }
                Some((_, left)) if left.is_empty() => {
                    ui.label("New road looks and drives like the original here.");
                }
                Some((_, left)) => {
                    ui.strong("Where you change it, the new road goes without:");
                    egui::ScrollArea::vertical().max_height(240.0).show(ui, |ui| {
                        for what in left {
                            ui.horizontal_top(|ui| {
                                ui.label("•");
                                ui.add(egui::Label::new(what).wrap());
                            });
                        }
                    });
                }
            }
            ui.add_space(8.0);
            ui.weak("Undo a change, and the original road is back there.");
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                change = ui.add_enabled(offer.made.is_some(), egui::Button::new("Use normal points")).clicked();
                cancel = ui.button("Cancel").clicked();
            });
        });
        self.to_normal = Some(offer);
        if change || cancel || !open {
            self.answer_normal_points(change);
        }
    }

    /// The window's answer: change the road, or leave it.
    pub(super) fn answer_normal_points(&mut self, change: bool) {
        let Some(mut offer) = self.to_normal.take() else { return };
        let Some((next, _)) = offer.made.take().filter(|_| change) else { return };
        let result = self.doc.set_layout(next);
        let ok = result.is_ok();
        self.edited_as(result, "The road has normal points now: it stays the course's own wherever you change nothing");
        if ok && offer.then.is_some() {
            self.to_normal = Some(ToNormal { of: self.doc.revision(), done: true, ..offer });
        }
    }
}

#[cfg(test)]
impl ToNormal {
    pub(super) fn is_ready(&self) -> bool {
        self.made.is_some()
    }

    pub(super) fn pads(&self) -> usize {
        self.made.as_ref().map_or(0, |made| made.0.effects.dash.len())
    }
}
