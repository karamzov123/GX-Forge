//! "What do I do next?": the first lap's steps, from an empty field to a
//! race. Each step is known to be done by looking at the track itself, so
//! nothing is recorded and any order works. The card sits at the top of
//! Inspect until the track has been raced once, or it is put away
//! (Help → First lap guide brings it back).

use super::commands::Mode;
use super::studio::Section;
use super::TrackTab;
use crate::settings::Pref;
use eframe::egui;

use gx_track::roads::{End, RoadId};

/// The guide is shown (the user's setting; on until it is put away).
const SHOWN: Pref = Pref { name: "first_lap", legacy: "" };

/// What the guide keeps for an open track.
#[derive(Default)]
pub(super) struct FirstLap {
    /// The track has been raced (a test's log is in `builds/`).
    pub raced: bool,
    /// It was raced for the first time just now.
    pub finished: bool,
    /// Help → First lap guide was run: bring the card back, or put it away.
    pub toggle: bool,
    /// It was asked for on a track that does not show it by itself.
    pub wanted: bool,
    /// Steps passed over, by place in [`STEPS`].
    pub skipped: Vec<usize>,
}

impl FirstLap {
    pub fn of(root: &std::path::Path) -> FirstLap {
        let raced = std::fs::read_dir(root.join("builds")).is_ok_and(|files| files.flatten().any(|f| f.path().extension().is_some_and(|e| e == "log")));
        FirstLap { raced, ..FirstLap::default() }
    }

    /// A race was started.
    pub fn race_started(&mut self) {
        self.finished |= !self.raced;
        self.raced = true;
    }
}

struct Step {
    name: &'static str,
    why: &'static str,
    done: fn(&TrackTab) -> bool,
    button: &'static str,
    act: fn(&mut TrackTab) -> Result<(), String>,
}

const STEPS: [Step; 6] = [
    Step {
        name: "Draw the road",
        why: "Click the ground, point after point, away from the start. Click the ringed end behind the start line to close the lap, or press Enter to stop.",
        done: |tab| !tab.doc.layout.open || tab.doc.layout.points.len() >= 6,
        button: "✏ Draw",
        act: |tab| {
            tab.draw_on_from_the_lap();
            Ok(())
        },
    },
    Step {
        name: "Close the lap",
        why: "Joins the two ringed ends with road, so that a race can go round. Drag any white point to shape the road.",
        done: |tab| !tab.doc.layout.open,
        button: "Close the lap",
        act: |tab| tab.run_command("road.close"),
    },
    Step {
        name: "Give it some speed",
        why: "Two boost pads after the start, and a recover strip before the line. Move them, or add more in Surface mode (F2).",
        done: |tab| {
            let effects = &tab.doc.layout.effects;
            !(effects.dash.is_empty() && effects.recover.is_empty() && effects.surfaces.is_empty())
        },
        button: "Add them",
        act: |tab| tab.first_pads(),
    },
    Step {
        name: "Choose a road look",
        why: "Make the road look like one of the game's courses, under \"Looks like\" in Texture mode (F4).",
        done: |tab| {
            let layout = &tab.doc.layout;
            layout.road_texture.is_some() || !(layout.design_uses.is_empty() && layout.looks.is_empty() && layout.paint.is_empty())
        },
        button: "Show me",
        act: |tab| {
            tab.set_studio(None);
            tab.set_mode(Mode::Texture);
            Ok(())
        },
    },
    Step {
        name: "Choose a sky",
        why: "Pick a mood in the Studio: a venue's sky with its fog and light.",
        done: |tab| !tab.doc.layout.atmosphere.is_default(),
        button: "Show me",
        act: |tab| {
            tab.set_studio(Some(Section::World));
            Ok(())
        },
    },
    Step {
        name: "Race it",
        why: "Builds the course and starts the game on its grid. If the game is not set up yet, you are asked where it is.",
        done: |tab| tab.first_lap.raced,
        button: "▶ Build & Test",
        act: |tab| tab.run_command("track.build"),
    },
];

impl TrackTab {
    /// The first step that is neither done nor passed over.
    fn next_step(&self) -> Option<usize> {
        (0..STEPS.len()).find(|i| !self.first_lap.skipped.contains(i) && !(STEPS[*i].done)(self))
    }

    pub(super) fn first_lap_shown(&self, ctx: &egui::Context) -> bool {
        // (A track made from an in-game course is a race already.)
        (self.doc.layout.course.is_none() || self.first_lap.wanted) && !self.doc.layout.is_course_road() && (!self.first_lap.raced || self.first_lap.finished) && crate::settings::get::<bool>(ctx, SHOWN).unwrap_or(true)
    }

    /// The card: how far the track is, and its next step with a button.
    pub(super) fn first_lap_card(&mut self, ui: &mut egui::Ui) {
        if std::mem::take(&mut self.first_lap.toggle) {
            let show = !self.first_lap_shown(ui.ctx());
            if show {
                // (On a track that was raced too: from its first open step.)
                self.first_lap = FirstLap { wanted: true, ..FirstLap::default() };
            }
            let _ = crate::settings::set(ui.ctx(), SHOWN, show);
        }
        if !self.first_lap_shown(ui.ctx()) {
            return;
        }
        let pal = crate::theme::palette(ui.ctx());
        let next = if self.first_lap.finished { None } else { self.next_step() };
        let mut act = None;
        let mut away = false;
        egui::Frame::new().fill(ui.visuals().faint_bg_color).stroke(egui::Stroke::new(1.0_f32, pal.accent)).inner_margin(6.0).corner_radius(pal.corners()).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("Your first lap").strong().color(pal.accent));
                // One mark a step: done, now, to come.
                for (i, step) in STEPS.iter().enumerate() {
                    let done = (step.done)(self);
                    let (rect, dot) = ui.allocate_exact_size(egui::vec2(8.0, 12.0), egui::Sense::hover());
                    if done {
                        ui.painter().circle_filled(rect.center(), 3.5, pal.accent);
                    } else {
                        ui.painter().circle_stroke(rect.center(), 3.0, egui::Stroke::new(1.0_f32, if next == Some(i) { pal.accent } else { pal.border }));
                    }
                    dot.on_hover_text(format!("{}{}", step.name, if done { " ✔" } else { "" }));
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    away = ui.small_button("×").on_hover_text("Put the guide away (Help → First lap guide brings it back)").clicked();
                });
            });
            match next {
                Some(i) => {
                    let step = &STEPS[i];
                    ui.strong(step.name);
                    ui.add(egui::Label::new(egui::RichText::new(step.why).weak()).wrap());
                    ui.horizontal(|ui| {
                        if ui.button(step.button).clicked() {
                            act = Some(i);
                        }
                        if i + 1 < STEPS.len() && i > 1 && ui.small_button("Later").on_hover_text("Go on to the next step").clicked() {
                            self.first_lap.skipped.push(i);
                        }
                    });
                }
                None => {
                    ui.strong("That is your own track, raced.");
                    ui.add(egui::Label::new(egui::RichText::new("From here: scenery in Decorate mode (F3), tubes and branches in Track mode (F1), moving things in the Studio (F6). Press ; to find any command by name.").weak()).wrap());
                }
            }
        });
        ui.add_space(6.0);
        if away {
            self.first_lap.finished = false;
            let _ = crate::settings::set(ui.ctx(), SHOWN, false);
        }
        if let Some(i) = act
            && let Err(error) = (STEPS[i].act)(self)
        {
            self.fail(error);
        }
    }

    /// Draw on from the lap road's last end, seen from above with room
    /// around it.
    fn draw_on_from_the_lap(&mut self) {
        self.set_studio(None);
        self.set_mode(Mode::Track);
        self.start_road_drawing();
        let Some(((_, _), at)) = self.ends().into_iter().find(|(end, _)| *end == (RoadId::Lap, End::Last)) else { return };
        let Some(draw) = &mut self.road_draw else { return };
        draw.from = Some((RoadId::Lap, End::Last));
        if self.view3d.before_top.is_none() {
            self.view3d.before_top = Some(self.camera);
        }
        self.free_camera = false;
        self.camera = crate::camera::Camera::framing([at[0] - 1400.0, at[1], at[2] - 1100.0], [at[0] + 1400.0, at[1], at[2] + 1100.0]);
        (self.camera.yaw, self.camera.pitch) = (0.0, 1.55);
        self.status = "click the ground for the road's next point".into();
    }

    /// Boost pads and a recover strip where a first lap wants them: one
    /// undo step.
    fn first_pads(&mut self) -> Result<(), String> {
        let lap = self.lap_length();
        if self.doc.layout.open || lap < 1000.0 {
            return Err("The lap is too short for them: make it 1,000 units or longer".into());
        }
        self.doc.begin_gesture();
        self.doc.add_dash(250.0);
        self.doc.add_dash(450.0);
        self.doc.add_recover(lap * 0.88, lap * 0.96);
        self.doc.end_gesture();
        self.doc.select_effect(None);
        self.edited_as(Ok(()), "Two boost pads and a recover strip added".to_string());
        Ok(())
    }
}
