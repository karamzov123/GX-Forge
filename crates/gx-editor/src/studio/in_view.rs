//! The Studio's side of the 3D view: what a click picks, what a drag moves,
//! and the marks of zones, gates, emitters and lights.

use super::super::{Drag, pick_point, road_hit};
use super::*;

/// How near (points) the pointer counts as on a marker.
const REACH: f32 = 13.0;

impl TrackTab {
    /// Every item of the Studio with its place, letter and colour.
    fn studio_markers(&self) -> Vec<(Item, V3, &'static str, egui::Color32)> {
        use gx_track::stage_studio::VolumeKind;
        let studio = &self.doc.layout.studio;
        let rgb = egui::Color32::from_rgb;
        let mut out = Vec::new();
        for (i, v) in studio.volumes.iter().enumerate() {
            let (letter, colour) = match v.kind {
                VolumeKind::Trigger => ("T", rgb(190, 115, 255)),
                _ if v.area_fog => ("F", rgb(100, 225, 210)),
                _ => ("D", rgb(95, 165, 255)),
            };
            out.push((Item::Volume(i), v.position, letter, colour));
        }
        out.extend(studio.spawns.iter().enumerate().map(|(i, v)| (Item::Spawn(i), v.position, "E", rgb(255, 165, 70))));
        out.extend(studio.gates.iter().enumerate().map(|(i, v)| (Item::Gate(i), v.position, "G", rgb(90, 235, 145))));
        out.extend(studio.spotlights.iter().enumerate().map(|(i, v)| (Item::Spotlight(i), v.position, "L", rgb(255, 240, 150))));
        out.extend(studio.moving_cells.iter().enumerate().map(|(i, v)| (Item::Cell(i), v.position, "P", rgb(95, 200, 255))));
        out
    }

    /// The marker under `mouse`.
    fn studio_item_at(&self, mouse: [f32; 2], size: [f32; 2]) -> Option<Item> {
        let markers = self.studio_markers();
        let places: Vec<V3> = markers.iter().map(|m| m.1).collect();
        pick_point(&self.camera, size, &places, mouse, REACH).map(|k| markers[k].0)
    }

    /// The object under `mouse` that no nearer road hides, and the road there.
    pub(crate) fn studio_hit(&self, mouse: [f32; 2], size: [f32; 2]) -> (Option<ObjectId>, Option<(V3, f32)>) {
        let (from, dir) = self.camera.ray(mouse, size);
        let road = self.samples().and_then(|track| road_hit(from, dir, &track.1)).map(|(t, at)| (t, at.distance));
        let object = self.pick_any(from, dir).filter(|&(_, t)| road.is_none_or(|(r, _)| t < r));
        (object.map(|o| o.0), road.map(|(t, d)| (std::array::from_fn(|k| from[k] + dir[k] * t), d)))
    }

    /// Clicks and drags over the 3D view while the Studio is open: they pick
    /// and move the Studio's items and pick objects; no road is edited.
    pub(in super::super) fn studio_view_input(&mut self, ui: &mut egui::Ui, response: &egui::Response, rect: egui::Rect, size: [f32; 2]) {
        let local = |p: egui::Pos2| [p.x - rect.min.x, p.y - rect.min.y];
        if response.drag_started() {
            let press = ui.input(|i| i.pointer.press_origin()).or(response.interact_pointer_pos());
            let (secondary, middle, shift) = ui.input(|i| (i.pointer.button_down(egui::PointerButton::Secondary), i.pointer.button_down(egui::PointerButton::Middle), i.modifiers.shift));
            if middle && !shift {
                self.drag = Some(Drag::Pan);
            } else if let Some(item) = press.filter(|_| !secondary && !middle).and_then(|p| self.studio_item_at(local(p), size)) {
                self.pick_in_studio(Some(item), None);
                self.studio.dragging = Some(item);
            } else {
                self.drag = Some(Drag::Orbit);
            }
        }
        if response.dragged()
            && let Some(item) = self.studio.dragging
            && let Some(mouse) = response.interact_pointer_pos().map(local)
            && let Some(at) = self.studio_place(item)
            && let Some(to) = self.studio_hit(mouse, size).1.map(|road| road.0).or_else(|| crate::work_plane::hit(&self.camera, size, mouse, crate::work_plane::Plane::Floor, at))
        {
            self.move_studio_item(item, to);
        }
        if response.drag_stopped() {
            self.studio.dragging = None;
        }
        if response.clicked()
            && let Some(mouse) = response.interact_pointer_pos().map(local)
        {
            let (object, road) = self.studio_hit(mouse, size);
            if ui.input(|i| i.modifiers.command) {
                // (Beside every object it changes nothing.)
                if let Some(id) = object {
                    self.pick_with_others(id);
                }
            } else if let Some(item) = self.studio_item_at(mouse, size) {
                self.pick_in_studio(Some(item), None);
            } else {
                self.pick_in_studio(None, object);
                if let (None, Some((spot, distance))) = (object, road) {
                    self.studio.spot = Some(spot);
                    self.studio.at = distance / self.lap_length().max(1.0);
                }
            }
        }
        if let Some(item) = self.studio.picked
            && !ui.ctx().wants_keyboard_input()
            && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Delete))
        {
            self.remove_studio_item(item);
        }
        // What a click here would do.
        if let Some(mouse) = response.hover_pos().filter(|_| !response.dragged()).map(local) {
            let (object, _) = self.studio_hit(mouse, size);
            let hint = if self.studio_item_at(mouse, size).is_some() {
                Some("click: pick it · drag: move it · Delete: remove it".to_string())
            } else {
                object.and_then(|id| crate::objects::object_asset(&self.doc.layout, id)).map(|o| format!("{} · click: animate it · Ctrl+click: with the others", o.0.label()))
            };
            if let Some(hint) = hint {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                response.clone().on_hover_text_at_pointer(hint);
            }
        }
    }

    /// The Studio's marks over the drawn scene.
    pub(in super::super) fn studio_paint(&self, ui: &egui::Ui, painter: &egui::Painter, rect: egui::Rect, size: [f32; 2]) {
        let layout = &self.doc.layout;
        if self.studio_section == Section::World && weather::any(&layout.studio.weather) {
            weather::paint(painter, rect, &layout.studio.weather, self.studio.clock / 60.0);
        }
        let on_screen = |p: V3| self.camera.project(p, size).map(|(px, _)| rect.min + egui::vec2(px[0], px[1]));
        for (item, place, letter, colour) in self.studio_markers() {
            let Some(at) = on_screen(place) else { continue };
            let picked = self.studio.picked == Some(item);
            painter.circle_filled(at, if picked { 10.0 } else { 8.0 }, egui::Color32::from_rgba_unmultiplied(14, 17, 24, 220));
            painter.circle_stroke(at, if picked { 11.0 } else { 8.0 }, egui::Stroke::new(if picked { 3.0_f32 } else { 1.5_f32 }, colour));
            painter.text(at, egui::Align2::CENTER_CENTER, letter, crate::theme::small(painter.ctx()), colour);
        }
        if matches!(self.studio_section, Section::Zones | Section::Walls)
            && let Some(at) = on_screen(self.studio_spot())
        {
            let yellow = egui::Color32::from_rgb(255, 230, 90);
            painter.circle_stroke(at, 13.0, egui::Stroke::new(2.0_f32, yellow));
            painter.text(at + egui::vec2(17.0, 0.0), egui::Align2::LEFT_CENTER, "next goes here", egui::TextStyle::Small.resolve(ui.style()), yellow);
        }
        // Where the picked objects were put, while they are away from there;
        // in the Studio's colour, those that share their motion unpicked.
        if self.studio_section != Section::Animate {
            return;
        }
        let picked = self.objects.iter().map(|&id| (id, egui::Color32::from_rgb(110, 225, 255)));
        let with_them = match self.studio_target() {
            Some(Target::Object(ObjectId::Retail(k))) => self.sharing(k),
            _ => Vec::new(),
        };
        let unpicked = with_them.into_iter().map(ObjectId::Retail).filter(|id| !self.objects.contains(id)).map(|id| (id, COLOUR));
        for (id, colour) in picked.chain(unpicked) {
            if let (Some(rest), Some(now)) = (crate::objects::object_pose(layout, id, None), crate::objects::object_pose(layout, id, self.moving_frame()))
                && let (Some(a), Some(b)) = (on_screen(rest.position), on_screen(now.position))
            {
                painter.circle_stroke(a, 5.0, egui::Stroke::new(1.5_f32, colour));
                painter.line_segment([a, b], egui::Stroke::new(1.5_f32, colour));
            }
        }
    }
}
