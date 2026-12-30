//! The Studio's Animate section: keyframes and behaviour of the object
//! (or objects) picked in the 3D view, moving platforms, and the keyframe timeline under
//! the view.

use super::*;
use crate::objects::{Asset, object_asset, object_ids, object_moves};
use gx_track::stage_studio::{MovingCellDef, ObjectAnimation, ObjectBehavior};

/// The height of the keyframe timeline.
const TIMELINE_HEIGHT: f32 = 86.0;

const NO: [f32; 3] = [0.0; 3];

impl TrackTab {
    /// What the section edits: the picked platform, else the first picked
    /// object that can move (else the first).
    pub(in super::super) fn studio_target(&self) -> Option<Target> {
        match self.studio.picked {
            Some(Item::Cell(i)) if i < self.doc.layout.studio.moving_cells.len() => Some(Target::Cell(i)),
            _ => {
                let there = |id: &&ObjectId| object_asset(&self.doc.layout, **id).is_some();
                let moves = self.objects.iter().filter(there).find(|id| matches!(id, ObjectId::Retail(_)));
                moves.or_else(|| self.objects.iter().find(there)).map(|&id| Target::Object(id))
            }
        }
    }

    /// The picked objects that can move by themselves.
    fn picked_movers(&self) -> Vec<usize> {
        self.objects.iter().filter_map(|id| if let ObjectId::Retail(k) = id { Some(*k) } else { None }).filter(|&k| k < self.doc.layout.retail_scenery.len()).collect()
    }

    /// The objects that share the motion of object `k`, itself among them.
    pub(in super::super) fn sharing(&self, k: usize) -> Vec<usize> {
        let models = &self.doc.layout.retail_scenery;
        let group = models.get(k).and_then(|m| m.behavior.motion_group);
        (0..models.len()).filter(|&i| i == k || (group.is_some() && models[i].behavior.motion_group == group)).collect()
    }

    /// Give object `k` the behaviour `after`. What changed is given to every
    /// picked object, and a change of its motion to all that share it; more
    /// than one of them share it from then on. One step.
    pub(in super::super) fn set_behavior(&mut self, k: usize, after: ObjectBehavior) {
        self.spread(k, after, false);
    }

    /// Give the motion of object `k` to every picked one, to share.
    pub(in super::super) fn share_motion(&mut self, k: usize) {
        if let Some(model) = self.doc.layout.retail_scenery.get(k) {
            self.spread(k, model.behavior.clone(), true);
        }
    }

    fn spread(&mut self, k: usize, mut after: ObjectBehavior, share: bool) {
        let models = &self.doc.layout.retail_scenery;
        let Some(before) = models.get(k).map(|m| m.behavior.clone()) else { return };
        let picked = self.picked_movers();
        let mut with = self.sharing(k);
        let motion = share || (&before.animation, before.wobbles, before.trigger_channel) != (&after.animation, after.wobbles, after.trigger_channel);
        with.extend(picked.iter().filter(|i| !with.contains(i)).copied().collect::<Vec<_>>());
        if motion && with.len() > 1 && after.motion_group.is_none() {
            after.motion_group = Some(models.iter().filter_map(|m| m.behavior.motion_group).max().map_or(1, |n| n.saturating_add(1)));
        }
        let changes = with
            .into_iter()
            .map(|i| {
                let mut b = models[i].behavior.clone();
                if motion {
                    b.animation.clone_from(&after.animation);
                    (b.wobbles, b.trigger_channel, b.motion_group) = (after.wobbles, after.trigger_channel, after.motion_group);
                }
                if i == k || picked.contains(&i) {
                    macro_rules! carry {
                        ($($field:ident),*) => { $(if before.$field != after.$field { b.$field = after.$field; })* };
                    }
                    carry!(solid, landmine, billboard, additive_glow, no_z_write, lap_mask, uv_scroll);
                }
                (i, b)
            })
            .collect();
        let result = self.doc.set_behaviors(changes);
        self.edited(result);
    }

    /// The objects `which` go on alone, each with the motion it has.
    pub(in super::super) fn stop_sharing(&mut self, which: &[usize]) {
        let models = &self.doc.layout.retail_scenery;
        let changes = which.iter().filter_map(|&k| Some((k, ObjectBehavior { motion_group: None, ..models.get(k)?.behavior.clone() }))).collect();
        let result = self.doc.set_behaviors(changes);
        self.edited(result);
    }

    /// Several objects are picked, or the picked one shares its motion: what
    /// a change here reaches.
    fn shared_motion(&mut self, ui: &mut egui::Ui, k: usize) {
        let picked = self.picked_movers();
        let sharing = self.sharing(k);
        let still = self.objects.len() - picked.len();
        if picked.len() < 2 && sharing.len() < 2 && still == 0 {
            return;
        }
        let as_one = sharing.len() > 1 && picked.iter().all(|i| sharing.contains(i));
        let count = if as_one { sharing.len() } else { picked.len() };
        let title = if count == 1 { "1 object".to_string() } else { format!("{count} objects") };
        crate::kit::card(ui, &title, "", |ui| {
            let say = |ui: &mut egui::Ui, text: String| ui.add(egui::Label::new(text).wrap());
            if as_one {
                say(ui, "They share one motion: change it on any of them and it changes on all.".into());
                ui.horizontal_wrapped(|ui| {
                    if picked.len() < sharing.len() && ui.button(format!("Select all {}", sharing.len())).clicked() {
                        self.select_objects(sharing.iter().map(|&i| ObjectId::Retail(i)).collect());
                    }
                    if ui.button("Stop sharing").on_hover_text("What is picked keeps the motion it has, and is changed on its own from now on").clicked() {
                        self.stop_sharing(&picked);
                    }
                });
            } else if picked.len() > 1 {
                let name = object_asset(&self.doc.layout, ObjectId::Retail(k)).map(|o| o.0.label()).unwrap_or_default();
                say(ui, format!("Choose a motion below for all of them, or give them the one {name} has. They share it from then on."));
                let has = object_moves(&self.doc.layout, ObjectId::Retail(k));
                if ui.add_enabled(has, egui::Button::new("Share this motion")).on_disabled_hover_text(format!("{name} has no motion yet")).clicked() {
                    self.share_motion(k);
                }
            }
            if still > 0 {
                say(ui, format!("{still} more cannot move: a .glb model, or one of the course's own."));
            }
        });
    }

    pub(super) fn studio_animate(&mut self, ui: &mut egui::Ui) {
        self.animate_picker(ui);
        match self.studio_target() {
            Some(Target::Object(ObjectId::Retail(k))) => {
                self.shared_motion(ui, k);
                self.animate_object(ui, k);
            }
            Some(Target::Object(ObjectId::Glb(_))) => crate::kit::card(ui, "This model stands still", "", |ui| {
                ui.add(egui::Label::new("A .glb model becomes part of the road's own model when the track is built, so it cannot move by itself. The game's own models can.").wrap());
            }),
            Some(Target::Object(ObjectId::Course(_))) => crate::kit::card(ui, "This model is the course's own", "", |ui| {
                ui.add(egui::Label::new("It keeps the motion it has in the game. To give it another, duplicate it: the copy can be animated.").wrap());
            }),
            Some(Target::Cell(i)) => self.animate_platform(ui, i),
            None => {}
        }
    }

    /// What is picked, a list to pick from, and new platforms.
    fn animate_picker(&mut self, ui: &mut egui::Ui) {
        let target = self.studio_target();
        let name = |tab: &Self, target: Target| match target {
            Target::Object(id) => {
                let label = object_asset(&tab.doc.layout, id).map(|o| o.0.label()).unwrap_or_default();
                if object_moves(&tab.doc.layout, id) { format!("● {label}") } else { label }
            }
            Target::Cell(i) => tab.doc.layout.studio.moving_cells.get(i).map(|c| format!("Platform: {}", c.name)).unwrap_or_default(),
        };
        let all: Vec<Target> = object_ids(&self.doc.layout).into_iter().map(Target::Object).chain((0..self.doc.layout.studio.moving_cells.len()).map(Target::Cell)).collect();
        if all.is_empty() {
            ui.add(egui::Label::new("There is nothing to animate yet: place a model first.").wrap());
            if ui.button("Place models in Decorate mode (F3)").clicked() {
                self.set_studio(None);
                self.set_mode(super::super::commands::Mode::Decorate);
            }
        } else {
            let others = if matches!(target, Some(Target::Object(_))) { self.objects.len().saturating_sub(1) } else { 0 };
            let shown = target.map_or("Click an object in the view, or choose…".to_string(), |t| name(self, t));
            let shown = if others > 0 { format!("{shown} + {others} more") } else { shown };
            let mut picked = None;
            egui::ComboBox::from_id_salt("studio_target").width(ui.available_width() - 8.0).truncate().selected_text(shown).show_ui(ui, |ui| {
                for each in all {
                    if ui.selectable_label(target == Some(each), name(self, each)).clicked() {
                        picked = Some(each);
                    }
                }
            });
            match picked {
                Some(Target::Object(id)) => {
                    self.pick_in_studio(None, Some(id));
                    let _ = self.run_command("view.frame");
                }
                Some(Target::Cell(i)) => self.pick_in_studio(Some(Item::Cell(i)), None),
                None => {}
            }
            if others == 0 && matches!(target, Some(Target::Object(ObjectId::Retail(_)))) && self.doc.layout.retail_scenery.len() > 1 {
                ui.add(egui::Label::new(egui::RichText::new("Ctrl+click more objects in the view to give them one motion.").weak()).wrap());
            }
        }
        if ui.small_button("+ Moving platform").on_hover_text("A box to drive on that slides or turns, at the yellow ring of Zones & rules. A whole road can move, too: lay a free road as solid ground").clicked() {
            let mut studio = self.doc.layout.studio.clone();
            let i = studio.moving_cells.len();
            studio.moving_cells.push(MovingCellDef {
                name: format!("Platform {}", i + 1),
                position: self.studio_spot(),
                amplitude: [0.0, 28.0, 0.0],
                period_frames: 180.0,
                rot_deg_per_sec: NO,
                no_repeat: false,
                size: gx_track::stage_studio::platform_size(),
            });
            let result = self.doc.set_studio(studio);
            self.edited(result);
            self.pick_in_studio(Some(Item::Cell(i)), None);
        }
        ui.add_space(8.0);
    }

    fn animate_object(&mut self, ui: &mut egui::Ui, k: usize) {
        let mut item = self.doc.layout.retail_scenery[k].clone();
        let mut changed = false;
        crate::kit::card(ui, "Motion", "Start from a ready-made motion; the timeline under the view has its keyframes.", |ui| {
            ui.horizontal_wrapped(|ui| {
                for motion in &crate::presets::all().motions {
                    if ui.button(&motion.name).clicked() {
                        item.behavior.animation = motion.animation();
                        (self.studio.keyframe, self.studio.clock, self.studio.playing) = (Some(1), 0.0, true);
                        changed = true;
                    }
                }
                if !item.behavior.animation.keyframes.is_empty() && ui.button("None").on_hover_text("Remove the keyframes: it stands still").clicked() {
                    item.behavior.animation = Default::default();
                    changed = true;
                }
                if !item.behavior.animation.keyframes.is_empty()
                    && let Some(name) = crate::presets::save_button(ui, "Save motion…", "Keep this motion for other objects and tracks")
                {
                    self.keep_preset(crate::presets::Preset::Motion(crate::presets::Motion::of(&name, &item.behavior.animation)));
                }
            });
            changed |= ui.check(&mut item.behavior.wobbles, "Gentle wobble").on_hover_text("The game's own sway; needs no keyframes").changed();
        });
        let length = item.behavior.animation.duration();
        if let Some(i) = self.studio.keyframe.filter(|&i| i < item.behavior.animation.keyframes.len()) {
            let key = &mut item.behavior.animation.keyframes[i];
            let mut delete = false;
            crate::kit::card(ui, &format!("Keyframe {} at {:.2} s", i + 1, key.frame / 60.0), "Where it is, how it is turned and how large, at that moment.", |ui| {
                let before = changed;
                egui::Grid::new("studio_key").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
                    ui.label("Time");
                    changed |= ui.add(egui::DragValue::new(&mut key.frame).speed(1.0).range(0.0..=length).suffix(" f")).changed();
                    ui.end_row();
                    ui.label("Move");
                    changed |= xyz(ui, &mut key.offset, ["x ", "y ", "z "], 1.0, -1e6..=1e6);
                    ui.end_row();
                    ui.label("Turn °");
                    changed |= xyz(ui, &mut key.rot_deg, ["pitch ", "yaw ", "roll "], 1.0, -36000.0..=36000.0);
                    ui.end_row();
                    ui.label("Size ×");
                    changed |= xyz(ui, &mut key.scale, ["x ", "y ", "z "], 0.02, 0.05..=10.0);
                    ui.end_row();
                    ui.label("Opacity");
                    changed |= ui.add(egui::Slider::new(&mut key.opacity, 0.0..=1.0)).on_hover_text("The race fades it; the editor draws it solid").changed();
                    ui.end_row();
                });
                if changed && !before {
                    // The view shows the moment that is being edited.
                    (self.studio.playing, self.studio.clock) = (false, key.frame);
                }
                delete = ui.small_button("Delete this keyframe").clicked();
            });
            if delete {
                item.behavior.animation.keyframes.remove(i);
                self.studio.keyframe = None;
                changed = true;
            }
        }
        crate::kit::card(ui, "In the race", "", |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label("Shown on");
                for lap in 0..3u8 {
                    if ui.selectable_label(item.behavior.lap_mask & (1 << lap) != 0, format!("lap {}", lap + 1)).clicked() {
                        let next = item.behavior.lap_mask ^ (1 << lap);
                        item.behavior.lap_mask = if next == 0 { 0x7 } else { next };
                        changed = true;
                    }
                }
            });
            ui.horizontal_wrapped(|ui| {
                let mut waits = item.behavior.trigger_channel.is_some();
                if ui.check(&mut waits, "Starts when a racer enters a trigger zone").changed() {
                    item.behavior.trigger_channel = waits.then_some(0);
                    changed = true;
                }
                if let Some(channel) = &mut item.behavior.trigger_channel {
                    changed |= ui.add(egui::DragValue::new(channel).range(0..=15).prefix("channel ")).changed();
                }
            });
            ui.horizontal_wrapped(|ui| {
                changed |= ui.check(&mut item.behavior.billboard, "Always faces the camera").changed();
                changed |= ui.check(&mut item.behavior.additive_glow, "Glows").on_hover_text("Drawn as light over what is behind it: holograms, beams").changed();
            });
            ui.horizontal_wrapped(|ui| {
                ui.label("Texture slides");
                for (value, axis) in item.behavior.uv_scroll.iter_mut().zip(["across ", "along "]) {
                    changed |= ui.add(egui::DragValue::new(value).speed(0.002).prefix(axis)).changed();
                }
            });
            ui.separator();
            preview_only(ui);
            ui.horizontal_wrapped(|ui| {
                changed |= ui.check(&mut item.behavior.solid, "Solid").changed();
                changed |= ui.check(&mut item.behavior.landmine, "Landmine").on_hover_text("The simulated racers steer round it").changed();
            });
        });
        if changed {
            self.set_behavior(k, item.behavior);
        }
    }

    fn animate_platform(&mut self, ui: &mut egui::Ui, i: usize) {
        let mut studio = self.doc.layout.studio.clone();
        let (mut changed, mut delete) = (false, false);
        crate::kit::card(ui, "Moving platform", "Slides to and fro both ways from its place, and turns. Its top carries machines; its sides are not solid.", |ui| {
            let cell = &mut studio.moving_cells[i];
            egui::Grid::new("studio_cell").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
                ui.label("Name");
                changed |= ui.add(egui::TextEdit::singleline(&mut cell.name).desired_width(140.0)).changed();
                ui.end_row();
                ui.label("Size");
                changed |= xyz(ui, &mut cell.size, ["wide ", "high ", "long "], 1.0, 1.0..=10_000.0);
                ui.end_row();
                ui.label("Travels");
                changed |= xyz(ui, &mut cell.amplitude, ["x ", "y ", "z "], 1.0, -1e6..=1e6);
                ui.end_row();
                ui.label("There and back in");
                changed |= ui.add(egui::DragValue::new(&mut cell.period_frames).speed(5.0).range(15.0..=3600.0).suffix(" f")).changed();
                ui.end_row();
                ui.label("Turns °/s");
                changed |= xyz(ui, &mut cell.rot_deg_per_sec, ["x ", "y ", "z "], 1.0, -3600.0..=3600.0);
                ui.end_row();
            });
            changed |= ui.check(&mut cell.no_repeat, "Once only").changed();
            delete = ui.small_button("Delete this platform").clicked();
        });
        if delete {
            self.remove_studio_item(Item::Cell(i));
        } else if changed {
            let result = self.doc.set_studio(studio);
            self.edited(result);
        }
    }

    /// The picked object's keyframes, under the 3D view.
    pub(super) fn animation_timeline(&mut self, ctx: &egui::Context) {
        let Some(Target::Object(ObjectId::Retail(k))) = self.studio_target() else {
            // (As high as with keyframes: the view does not jump at a click.)
            egui::TopBottomPanel::bottom("studio_timeline").resizable(false).show(ctx, |ui| {
                ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), TIMELINE_HEIGHT + ui.spacing().interact_size.y + 16.0), egui::Layout::centered_and_justified(egui::Direction::TopDown), |ui| {
                    ui.weak("The keyframes of the object you click are here.");
                });
            });
            return;
        };
        let mut item = self.doc.layout.retail_scenery[k].clone();
        let length = item.behavior.animation.duration();
        let mut changed = false;
        egui::TopBottomPanel::bottom("studio_timeline").resizable(false).show(ctx, |ui| {
            ui.add_space(4.0);
            let mut head = if item.behavior.animation.looping { self.studio.clock.rem_euclid(length) } else { self.studio.clock.min(length) };
            ui.horizontal_wrapped(|ui| {
                if ui.button(if self.studio.playing { "⏸ Pause" } else { "▶ Play" }).clicked() {
                    self.studio.playing = !self.studio.playing;
                    if self.studio.playing && head >= length {
                        self.studio.clock = 0.0;
                    }
                }
                if ui.button("⏮").on_hover_text("Back to the start").clicked() {
                    (self.studio.clock, head) = (0.0, 0.0);
                }
                ui.monospace(format!("{:.2} / {:.2} s", head / 60.0, length / 60.0));
                ui.separator();
                if ui.button("+ Keyframe").on_hover_text("Add a keyframe here, with the object as it is at this moment").clicked() {
                    let animation = &mut item.behavior.animation;
                    let mut key = animation.sample(head);
                    key.frame = head.round();
                    animation.enabled = true;
                    animation.keyframes.push(key);
                    self.studio.keyframe = Some(animation.keyframes.len() - 1);
                    self.studio.playing = false;
                    changed = true;
                }
                ui.add_enabled_ui(!item.behavior.animation.keyframes.is_empty(), |ui| {
                    changed |= ui.check(&mut item.behavior.animation.enabled, "On").on_hover_text("Off: the keyframes stay, the object stands still").changed();
                    changed |= ui.check(&mut item.behavior.animation.looping, "Loop").changed();
                    changed |= ui.add(egui::DragValue::new(&mut item.behavior.animation.duration_frames).speed(5.0).range(15.0..=gx_track::stage_studio::MAX_ANIM_FRAMES).prefix("length ").suffix(" f")).changed();
                });
                if let Some((Asset::Retail { model, .. }, ..)) = object_asset(&self.doc.layout, ObjectId::Retail(k)) {
                    ui.weak(model);
                }
            });
            ui.add_space(4.0);
            let before = head;
            draw_timeline(ui, &item.behavior.animation, &mut head, &mut self.studio.keyframe);
            if head != before {
                (self.studio.clock, self.studio.playing) = (head, false);
            }
            ui.add_space(4.0);
        });
        if changed {
            self.set_behavior(k, item.behavior);
        }
    }
}

/// Interactive keyframe timeline scrubber with diamond markers.
fn draw_timeline(
    ui: &mut egui::Ui,
    anim: &ObjectAnimation,
    playhead: &mut f32,
    selected_kf: &mut Option<usize>,
) {
    let dur = anim.duration();
    let desired = egui::vec2(ui.available_width(), TIMELINE_HEIGHT);
    let (rect, resp) = ui.allocate_exact_size(desired, egui::Sense::click_and_drag());
    let p = ui.painter_at(rect);
    let pal = crate::theme::palette(p.ctx());
        p.rect_filled(rect, pal.corners(), pal.widget);

    let pad_l = 88.0;
    let pad_r = 14.0;
    let track_l = rect.left() + pad_l;
    let track_r = (rect.right() - pad_r).max(track_l + 40.0);
    let track_w = track_r - track_l;
    let frame_to_x = |f: f32| track_l + (f / dur).clamp(0.0, 1.0) * track_w;
    let x_to_frame = |x: f32| ((x - track_l) / track_w).clamp(0.0, 1.0) * dur;

    // Ruler ticks every 30 frames (0.5 s at 60 fps)
    let ruler_h = 20.0;
    let step = if dur > 360.0 { 60.0 } else { 30.0 };
    for tick in 0..=(dur / step) as u32 {
        let f = tick as f32 * step;
        let x = frame_to_x(f);
        p.line_segment(
            [egui::pos2(x, rect.top() + 2.0), egui::pos2(x, rect.bottom() - 2.0)],
            egui::Stroke::new(1.0_f32, egui::Color32::from_white_alpha(18)),
        );
        p.text(
            egui::pos2(x + 2.0, rect.top() + 3.0),
            egui::Align2::LEFT_TOP,
            format!("{:.1}s", f / 60.0),
            crate::theme::small(p.ctx()),
            pal.muted,
        );
    }

    // Track lanes
    let lanes = [
        ("Position", egui::Color32::from_rgb(95, 210, 255)),
        ("Rotation", egui::Color32::from_rgb(255, 190, 90)),
        ("Size, fade", egui::Color32::from_rgb(155, 235, 130)),
    ];
    let lane_h = (rect.height() - ruler_h) / lanes.len() as f32;
    for (li, (name, col)) in lanes.iter().enumerate() {
        let y0 = rect.top() + ruler_h + li as f32 * lane_h;
        let ym = y0 + lane_h * 0.5;
        p.line_segment(
            [egui::pos2(rect.left(), y0), egui::pos2(rect.right(), y0)],
            egui::Stroke::new(1.0_f32, egui::Color32::from_white_alpha(14)),
        );
        p.text(
            egui::pos2(rect.left() + 8.0, ym),
            egui::Align2::LEFT_CENTER,
            *name,
            crate::theme::small(p.ctx()),
            *col,
        );
    }

    // Keyframe diamonds
    let mut clicked_kf = None;
    if resp.clicked()
        && let Some(pos) = resp.interact_pointer_pos()
    {
        for (i, kf) in anim.keyframes.iter().enumerate() {
            let x = frame_to_x(kf.frame);
            if (pos.x - x).abs() <= 8.0 && pos.y >= rect.top() + ruler_h {
                clicked_kf = Some(i);
                break;
            }
        }
    }
    if let Some(i) = clicked_kf {
        *selected_kf = Some(i);
        *playhead = anim.keyframes[i].frame;
    } else if (resp.clicked() || resp.dragged())
        && let Some(pos) = resp.interact_pointer_pos()
        && pos.x >= track_l - 6.0 {
            *playhead = x_to_frame(pos.x).round();
        }

    for (i, kf) in anim.keyframes.iter().enumerate() {
        let x = frame_to_x(kf.frame);
        let sel = *selected_kf == Some(i);
        for (li, (_, col)) in lanes.iter().enumerate() {
            let ym = rect.top() + ruler_h + (li as f32 + 0.5) * lane_h;
            let r = if sel { 5.5 } else { 4.2 };
            let diamond = vec![
                egui::pos2(x, ym - r),
                egui::pos2(x + r, ym),
                egui::pos2(x, ym + r),
                egui::pos2(x - r, ym),
            ];
            let fill = if sel { egui::Color32::WHITE } else { *col };
            p.add(egui::Shape::convex_polygon(diamond, fill, egui::Stroke::new(1.0_f32, egui::Color32::BLACK)));
        }
    }

    // Playhead line
    let px = frame_to_x(*playhead);
    p.line_segment(
        [egui::pos2(px, rect.top()), egui::pos2(px, rect.bottom())],
        egui::Stroke::new(2.0_f32, egui::Color32::from_rgb(255, 95, 110)),
    );
    p.rect_stroke(rect, pal.corners(), egui::Stroke::new(1.0_f32, egui::Color32::from_white_alpha(28)), egui::StrokeKind::Inside);
}

