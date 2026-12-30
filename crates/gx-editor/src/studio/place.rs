//! The Studio's Zones & rules and Walls & lights sections: what is put at a
//! spot on the track, and the rules of the whole course.

use super::*;
use gx_track::layout::PlacedModel;
use gx_track::stage_studio::{CourseGateDef, CourseSpawnDef, CourseVolumeDef, SpawnKind, SpotlightColorMode, SpotlightDef, StageStudio, SunFlareDef, VolumeKind, WallFrameDef};

/// What can be put on the track: its button, what it does, and how it is
/// added at a spot.
type Place = (&'static str, &'static str, fn(&mut StageStudio, V3) -> Item);

/// A box round `position`; the rest of it is off.
fn volume(name: String, kind: VolumeKind, position: V3, size: [f32; 3]) -> CourseVolumeDef {
    CourseVolumeDef { name, kind, position, angles_deg: [0.0; 3], size, dark: false, area_fog: false, no_motes: false, trigger_channels: 0 }
}

fn add_volume(studio: &mut StageStudio, volume: CourseVolumeDef) -> Item {
    studio.volumes.push(volume);
    Item::Volume(studio.volumes.len() - 1)
}

fn add_spawn(studio: &mut StageStudio, name: &str, kind: SpawnKind, position: V3) -> Item {
    let name = format!("{name} {}", studio.spawns.len() + 1);
    studio.spawns.push(CourseSpawnDef { name, kind, position, angles_deg: [0.0; 3], scale: [1.0; 3] });
    Item::Spawn(studio.spawns.len() - 1)
}

const PLACES: &[Place] = &[
    ("Dark zone", "Machines are darkened inside it, and rain stays out: a tunnel", |s, at| {
        let name = format!("Dark zone {}", s.volumes.len() + 1);
        add_volume(s, CourseVolumeDef { dark: true, no_motes: true, ..volume(name, VolumeKind::Effect, at, [140.0, 80.0, 300.0]) })
    }),
    ("Fog zone", "Inside it the game changes to the course slot's second fog. Most slots have none: there the fog clears away inside", |s, at| {
        let name = format!("Fog zone {}", s.volumes.len() + 1);
        add_volume(s, CourseVolumeDef { area_fog: true, ..volume(name, VolumeKind::Effect, at, [200.0, 120.0, 360.0]) })
    }),
    ("Trigger", "Starts the objects that wait for its channel when a racer enters", |s, at| {
        let name = format!("Trigger {}", s.volumes.len() + 1);
        add_volume(s, CourseVolumeDef { trigger_channels: 1, ..volume(name, VolumeKind::Trigger, at, [160.0, 80.0, 120.0]) })
    }),
    ("Smoke", "A plume of smoke", |s, at| add_spawn(s, "Smoke", SpawnKind::Smoke, at)),
    ("Energy capsule", "The capsule of the story missions", |s, at| add_spawn(s, "Capsule", SpawnKind::ETank, at)),
    ("Gate", "A gate to pass, as in the story missions", |s, at| {
        let round = s.gates.len() as u32 + 1;
        s.gates.push(CourseGateDef { name: format!("Gate {round}"), position: at, angles_deg: [0.0; 3], width: 120.0, height: 60.0, round });
        Item::Gate(s.gates.len() - 1)
    }),
];

/// The name field of a list's row.
fn name_field(ui: &mut egui::Ui, name: &mut String) -> bool {
    ui.add(egui::TextEdit::singleline(name).desired_width(110.0)).changed()
}

impl TrackTab {
    /// Where the next thing goes, as a place on the lap.
    fn spot_slider(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.label("At");
            let slider = egui::Slider::new(&mut self.studio.at, 0.0..=1.0).custom_formatter(|v, _| format!("{:.0}% of the lap", v * 100.0));
            if ui.add(slider).on_hover_text("Or click the road in the 3D view").changed() {
                self.studio.spot = None;
            }
        });
    }

    /// A row of `item`: its name, picked by a click, and its remove button.
    /// True when it is to be removed.
    fn studio_row(&mut self, ui: &mut egui::Ui, item: Item, kind: &str, name: &mut String, changed: &mut bool) -> bool {
        ui.horizontal_wrapped(|ui| {
            if ui.selectable_label(self.studio.picked == Some(item), kind).on_hover_text("Show it in the 3D view").clicked() {
                self.pick_in_studio(Some(item), None);
                if let Some(at) = self.studio_place(item) {
                    self.camera.target = at;
                }
            }
            *changed |= name_field(ui, name);
            ui.small_button("×").on_hover_text("Remove it").clicked()
        })
        .inner
    }

    pub(super) fn studio_zones(&mut self, ui: &mut egui::Ui) {
        let mut studio = self.doc.layout.studio.clone();
        let (mut changed, mut remove, mut picked) = (false, None, None);
        crate::kit::card(ui, "Add at the yellow ring", "Click the road in the 3D view to move the ring.", |ui| {
            self.spot_slider(ui);
            let at = self.studio_spot();
            ui.horizontal_wrapped(|ui| {
                for &(name, tip, add) in PLACES {
                    if ui.button(name).on_hover_text(tip).clicked() {
                        picked = Some(add(&mut studio, at));
                        changed = true;
                    }
                }
                if ui.button("Row of mines").on_hover_text("Five mines across the road. The simulated racers steer round them; whether they explode in the game is not checked").clicked() {
                    self.row_of_mines();
                }
            });
        });
        let none = studio.volumes.is_empty() && studio.spawns.is_empty() && studio.gates.is_empty();
        crate::kit::card(ui, "On the track", if none { "Nothing yet." } else { "The letters are their markers in the 3D view." }, |ui| {
            for (i, v) in studio.volumes.iter_mut().enumerate() {
                let item = Item::Volume(i);
                ui.push_id(("volume", i), |ui| {
                    let kind = match v.kind {
                        VolumeKind::Trigger => "T trigger",
                        _ if v.area_fog => "F fog",
                        _ => "D dark",
                    };
                    if self.studio_row(ui, item, kind, &mut v.name, &mut changed) {
                        remove = Some(item);
                    }
                    if self.studio.picked != Some(item) {
                        return;
                    }
                    ui.indent("volume", |ui| {
                        changed |= xyz(ui, &mut v.size, ["wide ", "high ", "deep "], 2.0, 10.0..=20000.0);
                        ui.horizontal_wrapped(|ui| {
                            changed |= ui.check(&mut v.dark, "dark").changed();
                            changed |= ui.check(&mut v.area_fog, "fog").changed();
                            changed |= ui.check(&mut v.no_motes, "no rain").changed();
                        });
                        if v.area_fog && !gx_track::atmosphere::slot_has_zone_fog(self.slot) {
                            ui.weak(format!("Course slot {} has no second fog: in the game the fog clears away inside this box. Slots 0, 14, 25, 26, 27, 30, 41 and 44 have one.", self.slot));
                        }
                        if v.kind == VolumeKind::Trigger {
                            ui.horizontal_wrapped(|ui| {
                                ui.label("starts channel");
                                for channel in 0..16u16 {
                                    if ui.selectable_label(v.trigger_channels & (1 << channel) != 0, channel.to_string()).clicked() {
                                        v.trigger_channels ^= 1 << channel;
                                        changed = true;
                                    }
                                }
                            });
                        }
                    });
                });
            }
            for (i, v) in studio.spawns.iter_mut().enumerate() {
                let item = Item::Spawn(i);
                ui.push_id(("spawn", i), |ui| {
                    if self.studio_row(ui, item, &format!("E {}", v.kind.label()), &mut v.name, &mut changed) {
                        remove = Some(item);
                    }
                });
            }
            for (i, v) in studio.gates.iter_mut().enumerate() {
                let item = Item::Gate(i);
                ui.push_id(("gate", i), |ui| {
                    if self.studio_row(ui, item, "G gate", &mut v.name, &mut changed) {
                        remove = Some(item);
                    }
                    if self.studio.picked == Some(item) {
                        ui.indent("gate", |ui| {
                            ui.horizontal_wrapped(|ui| {
                                changed |= ui.add(egui::DragValue::new(&mut v.width).speed(2.0).range(1.0..=20000.0).prefix("wide ")).changed();
                                changed |= ui.add(egui::DragValue::new(&mut v.height).speed(2.0).range(1.0..=20000.0).prefix("high ")).changed();
                            });
                        });
                    }
                });
            }
        });
        crate::kit::card(ui, "Rules of the course", "", |ui| {
            let rules = &mut studio.rules;
            if ui.button("Start line and goals…").on_hover_text("Where the race starts and ends").clicked() {
                self.goals_open = true;
            }
            // (From before goals could be placed.)
            if rules.point_to_point_open {
                changed |= ui.check(&mut rules.point_to_point_open, "From a start to a finish, not round and round").changed();
            }
            let lowest = self.doc.layout.points.iter().map(|p| p.y).fold(f32::INFINITY, f32::min);
            let floor = rules.min_y_override.unwrap_or(if lowest.is_finite() { lowest } else { 0.0 });
            // (An in-game course has a height of its own.)
            let (by_road, by_hand) = (rules.min_y_override.is_none() && rules.auto_min_y, rules.min_y_override.is_some());
            let own = !by_road && !by_hand;
            ui.label("Out below").on_hover_text("A racer who falls lower than this is out of the race");
            ui.horizontal_wrapped(|ui| {
                if ui.pick(by_road, "the road's lowest point").on_hover_text("900 below it, wherever you move the road").clicked() && !by_road {
                    (rules.auto_min_y, rules.min_y_override) = (true, None);
                    changed = true;
                }
                if ui.pick(by_hand, "a set height").clicked() && !by_hand {
                    rules.min_y_override = Some(floor);
                    changed = true;
                }
                if let Some(v) = &mut rules.min_y_override {
                    let field = egui::DragValue::new(v).speed(10.0).custom_formatter(|v, _| format!("{:.0}", v - 900.0)).custom_parser(|s| s.trim().parse::<f64>().ok().map(|v| v + 900.0));
                    changed |= ui.add(field).changed();
                }
                if (own || self.doc.layout.course.is_some()) && ui.pick(own, "the course's own").clicked() && !own {
                    (rules.auto_min_y, rules.min_y_override) = (false, None);
                    changed = true;
                }
            });
            if by_road {
                ui.add(egui::Label::new(egui::RichText::new(format!("Now {:.0}.", floor - 900.0)).weak()).wrap());
            }
        });
        self.finish_studio_edit(studio, changed, picked, remove);
    }

    /// Store what a section changed: then its removed item goes, or its new
    /// one is picked.
    fn finish_studio_edit(&mut self, studio: StageStudio, changed: bool, picked: Option<Item>, remove: Option<Item>) {
        if changed {
            let result = self.doc.set_studio(studio);
            self.edited(result);
        }
        if let Some(item) = remove {
            self.remove_studio_item(item);
        } else if picked.is_some() {
            self.pick_in_studio(picked, None);
        }
    }

    /// Five mines across the road where the ring is.
    fn row_of_mines(&mut self) {
        let Some(section) = self.samples().and_then(|t| {
            let far = t.1.last()?.distance * self.studio.at.clamp(0.0, 1.0);
            t.1.iter().min_by(|a, b| (a.distance - far).abs().total_cmp(&(b.distance - far).abs())).cloned()
        }) else {
            self.status = "there is no road yet to put mines on".into();
            return;
        };
        let mut placed = Ok(());
        for across in [-0.8, -0.4, 0.0, 0.4, 0.8f32] {
            let position = std::array::from_fn(|k| section.centre[k] + section.right[k] * section.half_width * across);
            let mut item = PlacedModel { stage: 1, model: "C01_MINE01".into(), position, yaw: 0.0, pitch: 0.0, roll: 0.0, scale: 1.0, scale_xyz: None, behavior: Default::default(), hidden: false };
            (item.behavior.solid, item.behavior.landmine) = (true, true);
            placed = placed.and(self.doc.add_retail_scenery(item).map(|_| ()));
        }
        self.edited_as(placed, "five mines across the road");
    }

    pub(super) fn studio_walls(&mut self, ui: &mut egui::Ui) {
        let mut studio = self.doc.layout.studio.clone();
        let (mut changed, mut remove, mut picked) = (false, None, None);
        crate::kit::card(ui, "Wall heights", "How high the walls are along a stretch, or a stretch that is seen but cannot be driven on.", |ui| {
            if ui.button("+ Stretch from the yellow ring").clicked() {
                let start = self.studio.at;
                studio.wall_frames.push(WallFrameDef { name: format!("Walls {}", studio.wall_frames.len() + 1), start_frac: start, end_frac: (start + 0.15).min(1.0), left_height: Some(24.0), right_height: Some(24.0), no_collision: false });
                changed = true;
            }
            let mut gone = None;
            for (i, wall) in studio.wall_frames.iter_mut().enumerate() {
                ui.push_id(("wall", i), |ui| {
                    ui.separator();
                    ui.horizontal_wrapped(|ui| {
                        changed |= name_field(ui, &mut wall.name);
                        if ui.small_button("×").on_hover_text("Remove it").clicked() {
                            gone = Some(i);
                        }
                    });
                    ui.horizontal_wrapped(|ui| {
                        for (value, name) in [(&mut wall.start_frac, "from "), (&mut wall.end_frac, "to ")] {
                            let field = egui::DragValue::new(value).speed(0.002).range(0.0..=1.0).prefix(name).custom_formatter(|v, _| format!("{:.1}%", v * 100.0)).custom_parser(|s| s.trim().trim_end_matches('%').trim().parse::<f64>().ok().map(|v| v / 100.0));
                            changed |= ui.add(field).changed();
                        }
                        for (value, name) in [(&mut wall.left_height, "left "), (&mut wall.right_height, "right ")] {
                            let mut height = value.unwrap_or(18.0);
                            if ui.add(egui::DragValue::new(&mut height).speed(1.0).range(0.0..=200.0).prefix(name)).changed() {
                                *value = Some(height);
                                changed = true;
                            }
                        }
                    });
                    changed |= ui.check(&mut wall.no_collision, "Cannot be driven on").changed();
                });
            }
            if let Some(i) = gone {
                studio.wall_frames.remove(i);
                changed = true;
            }
        });
        if unbuilt(ui, !studio.spotlights.is_empty() || !studio.sun_flares.is_empty()) {
        crate::kit::card(ui, "Lights", "", |ui| {
            preview_only(ui);
            self.spot_slider(ui);
            ui.horizontal_wrapped(|ui| {
                if ui.button("+ Spotlight at the ring").clicked() {
                    let name = format!("Spotlight {}", studio.spotlights.len() + 1);
                    studio.spotlights.push(SpotlightDef { name, color_mode: SpotlightColorMode::ColorCycle, position: self.studio_spot(), attach_to_object: None, radius: 140.0, intensity: 1.0 });
                    picked = Some(Item::Spotlight(studio.spotlights.len() - 1));
                    changed = true;
                }
                if ui.button("+ Sun flare").clicked() {
                    let name = format!("Sun flare {}", studio.sun_flares.len() + 1);
                    studio.sun_flares.push(SunFlareDef { name, position: [0.0, 2400.0, -4000.0], color: [255, 240, 195], intensity: 1.0 });
                    changed = true;
                }
            });
            for (i, light) in studio.spotlights.iter_mut().enumerate() {
                let item = Item::Spotlight(i);
                ui.push_id(("light", i), |ui| {
                    if self.studio_row(ui, item, "L light", &mut light.name, &mut changed) {
                        remove = Some(item);
                    }
                    if self.studio.picked != Some(item) {
                        return;
                    }
                    ui.indent("light", |ui| {
                        ui.horizontal_wrapped(|ui| {
                            for (mode, name) in [(SpotlightColorMode::White, "white"), (SpotlightColorMode::Red, "red"), (SpotlightColorMode::Blue, "blue"), (SpotlightColorMode::ColorCycle, "changing")] {
                                if ui.selectable_label(light.color_mode == mode, name).clicked() {
                                    light.color_mode = mode;
                                    changed = true;
                                }
                            }
                            changed |= ui.add(egui::DragValue::new(&mut light.radius).speed(5.0).range(1.0..=20000.0).prefix("radius ")).changed();
                        });
                    });
                });
            }
            let mut gone = None;
            for (i, flare) in studio.sun_flares.iter_mut().enumerate() {
                ui.push_id(("flare", i), |ui| {
                    ui.horizontal_wrapped(|ui| {
                        changed |= name_field(ui, &mut flare.name);
                        changed |= rgb(ui, &mut flare.color);
                        changed |= ui.add(egui::DragValue::new(&mut flare.intensity).speed(0.02).range(0.1..=3.0).prefix("glow ")).changed();
                        if ui.small_button("×").on_hover_text("Remove it").clicked() {
                            gone = Some(i);
                        }
                    });
                });
            }
            if let Some(i) = gone {
                studio.sun_flares.remove(i);
                changed = true;
            }
        });
        }
        self.finish_studio_edit(studio, changed, picked, remove);
    }
}
