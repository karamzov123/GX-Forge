//! The Studio (F6): what moves, the sky and fog, zones and rules, walls and
//! lights, set in a panel beside the live 3D view. Nothing is shown in a
//! picture of its own: a click on an object in the view picks it here, it
//! moves on the track, and the fog is the track's fog.

use super::{TrackTab, V3};
use crate::kit::Choices as _;
use crate::objects::ObjectId;
use eframe::egui;

mod animate;
mod in_view;
mod place;
mod weather;
mod world;


/// The Studio's colour, as a mode has one.
pub(crate) const COLOUR: egui::Color32 = egui::Color32::from_rgb(175, 120, 255);
pub(crate) const ABOUT: &str = "Studio (F6): make objects move, change the sky and fog, add zones, rules, walls and lights, beside the 3D view";

/// A part of the Studio.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Section {
    #[default]
    Animate,
    World,
    Zones,
    Walls,
}

impl Section {
    pub(crate) const ALL: [Section; 4] = [Section::Animate, Section::World, Section::Zones, Section::Walls];

    fn label(self) -> &'static str {
        match self {
            Section::Animate => "Animate",
            Section::World => "Sky & surroundings",
            Section::Zones => "Zones & rules",
            Section::Walls => "Walls & lights",
        }
    }

    fn summary(self) -> &'static str {
        match self {
            Section::Animate => "Click an object in the 3D view, then make it move.",
            Section::World => "The sky, the fog and how it changes. The 3D view shows it on your track.",
            Section::Zones => "Click the road to say where, then add what goes there. Drag a marker to move it.",
            Section::Walls => "Wall heights along the road, and coloured lights beside it.",
        }
    }
}

/// Something the Studio puts on the track, by its place in its list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Item {
    Volume(usize),
    Spawn(usize),
    Gate(usize),
    Spotlight(usize),
    Cell(usize),
}

impl Item {
    /// Where it is set.
    fn section(self) -> Section {
        match self {
            Item::Volume(_) | Item::Spawn(_) | Item::Gate(_) => Section::Zones,
            Item::Spotlight(_) => Section::Walls,
            Item::Cell(_) => Section::Animate,
        }
    }
}

/// What the Animate section is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Target {
    Object(ObjectId),
    Cell(usize),
}

/// The Studio's own state; what it edits is in the layout.
#[derive(Debug, Clone)]
pub(crate) struct State {
    pub playing: bool,
    /// Frames (60 a second) since the clock was last set to 0. Everything
    /// that moves is drawn at it.
    pub clock: f32,
    pub keyframe: Option<usize>,
    /// The Studio's own item picked in the view or a list. (A picked object
    /// is the track's selection.)
    pub picked: Option<Item>,
    /// Where on the lap (0–1) the next thing goes.
    pub at: f32,
    /// The exact spot, when it was clicked in the view.
    pub spot: Option<V3>,
    /// The item being dragged in the view.
    dragging: Option<Item>,
}

impl Default for State {
    fn default() -> Self {
        Self { playing: true, clock: 0.0, keyframe: Some(0), picked: None, at: 0.25, spot: None, dragging: None }
    }
}

/// Whether cards are shown for what only the editor can show so far.
pub(crate) const UNBUILT: crate::settings::Pref = crate::settings::Pref { name: "unbuilt_features", legacy: "" };

/// Whether to offer something only the editor can show: when that was asked
/// for, or the track has it (`used`).
fn unbuilt(ui: &egui::Ui, used: bool) -> bool {
    used || crate::settings::get(ui.ctx(), UNBUILT).unwrap_or(false)
}

/// Says that what a card sets is not in the built track.
pub(super) fn preview_only(ui: &mut egui::Ui) {
    ui.add(egui::Label::new(egui::RichText::new("⚠ Editor preview only: a built track does not have this yet.").small().color(crate::theme::palette(ui.ctx()).warn)).wrap());
    ui.add_space(4.0);
}

/// The colour of a moving platform.
pub(super) const PLATFORM: [u8; 4] = [95, 200, 255, 255];

/// How a road laid as solid ground moves; true when it was changed.
pub(super) fn motion_fields(ui: &mut egui::Ui, motion: &mut gx_track::motion::Motion) -> bool {
    let mut changed = false;
    egui::Grid::new("road_motion").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
        ui.label("Goes by").on_hover_text("From where it lies to its far end: x and z along the map, y up");
        changed |= xyz(ui, &mut motion.travel, ["x ", "y ", "z "], 1.0, -1e6..=1e6);
        ui.end_row();
        ui.label("There and back in");
        changed |= ui.add(egui::DragValue::new(&mut motion.period_frames).speed(5.0).range(15.0..=36_000.0).suffix(" f")).on_hover_text("60 frames are a second; both waits are part of it").changed();
        ui.end_row();
        ui.label("Waits at each end");
        changed |= ui.add(egui::DragValue::new(&mut motion.wait_frames).speed(5.0).range(0.0..=18_000.0).suffix(" f")).changed();
        ui.end_row();
        ui.label("Turns °/s").on_hover_text("Round its middle");
        changed |= xyz(ui, &mut motion.rot_deg_per_sec, ["x ", "y ", "z "], 1.0, -3600.0..=3600.0);
        ui.end_row();
    });
    changed | ui.check(&mut motion.no_repeat, "Once only").on_hover_text("It stays at its far end").changed()
}

/// Three number fields, one per axis; true when one changed.
fn xyz(ui: &mut egui::Ui, value: &mut [f32; 3], names: [&str; 3], speed: f64, range: std::ops::RangeInclusive<f32>) -> bool {
    crate::kit::cell(ui, |ui| {
        let mut changed = false;
        for (v, name) in value.iter_mut().zip(names) {
            changed |= ui.add(egui::DragValue::new(v).speed(speed).range(range.clone()).prefix(name)).changed();
        }
        changed
    })
}

fn rgb(ui: &mut egui::Ui, rgb: &mut [u8; 3]) -> bool {
    let mut c = egui::Color32::from_rgb(rgb[0], rgb[1], rgb[2]);
    let changed = ui.color_edit_button_srgba(&mut c).changed();
    if changed {
        *rgb = [c.r(), c.g(), c.b()];
    }
    changed
}

fn rgba(ui: &mut egui::Ui, rgba: &mut [u8; 4]) -> bool {
    let mut c = egui::Color32::from_rgba_unmultiplied(rgba[0], rgba[1], rgba[2], rgba[3]);
    let changed = ui.color_edit_button_srgba(&mut c).changed();
    if changed {
        *rgba = c.to_srgba_unmultiplied();
    }
    changed
}

impl TrackTab {
    /// Open the Studio at `section`, or close it (`None`). What was being
    /// drawn or armed in the 3D view is put away first.
    pub(super) fn set_studio(&mut self, section: Option<Section>) {
        if section.is_some() && (self.draw.is_some() || self.road_draw.is_some()) {
            self.status = "finish the road you are drawing first (Enter), or cancel it (Esc)".into();
            return;
        }
        self.studio_open = section.is_some();
        self.studio.dragging = None;
        if let Some(section) = section {
            self.studio_section = section;
            self.put_tools_away();
            self.hover = None;
        } else {
            // Back in the mode it was opened from, whatever was picked meanwhile.
            self.focus = self.focus();
        }
    }

    pub(super) fn toggle_studio(&mut self) {
        self.set_studio((!self.studio_open).then_some(self.studio_section));
    }

    /// The frame everything that moves is drawn at: the race simulation's,
    /// else the Studio's while it is open.
    pub(super) fn moving_frame(&self) -> Option<f32> {
        self.view3d.sim.as_ref().map(|s| s.elapsed * 60.0).or(self.studio_open.then_some(self.studio.clock))
    }

    /// The sky and fog the 3D view is drawn with (`None`: switched off).
    pub(super) fn live_atmosphere(&self) -> Option<crate::gl_view::AtmosphereGl> {
        self.view3d.show_skybox.then(|| {
            let mut sky = self.doc.layout.atmosphere.resolve(self.sky_slot());
            let fog = &self.doc.layout.studio.fog_curves;
            // It takes the place of the venue's in the game, so it is never the venue's here.
            if let Some(now) = fog.sample(self.moving_frame().unwrap_or(0.0)) {
                (sky.fog_enabled, sky.fog_type) = (true, fog.fog_type);
                (sky.fog_start, sky.fog_end, sky.fog_color) = (now.start, now.end, now.color);
            }
            crate::gl_view::AtmosphereGl::from_resolved(&sky, self.slot).with_game_lighting(self.view3d.game_lighting)
        })
    }

    /// Whether anything on the track moves by itself while the Studio is open.
    fn studio_moves(&self) -> bool {
        let layout = &self.doc.layout;
        !layout.studio.moving_cells.is_empty()
            || layout.roads.iter().any(|road| road.motion.is_some() && !road.hidden)
            || layout.studio.fog_curves.sample(0.0).is_some()
            || weather::any(&layout.studio.weather)
            || (0..layout.retail_scenery.len()).any(|k| crate::objects::object_moves(layout, ObjectId::Retail(k)))
    }

    /// Move the clock on, while something moves and the window is in front.
    fn tick_studio(&mut self, ctx: &egui::Context) {
        if self.studio.playing && self.studio_moves() && ctx.input(|i| i.focused) {
            self.studio.clock += ctx.input(|i| i.stable_dt).min(0.1) * 60.0;
            ctx.request_repaint();
        }
    }

    /// The Studio's panels; the 3D view takes what they leave.
    pub(super) fn show_studio(&mut self, ctx: &egui::Context) {
        self.tick_studio(ctx);
        if self.studio_section == Section::Animate {
            self.animation_timeline(ctx);
        }
        let room = ctx.content_rect().width().max(640.0);
        // Where the modes have their Inspect panel: the view stays in its place.
        let panel = match self.dock.of(self.mode).place(super::SideTab::Inspect) {
            super::dock::Place::Right => egui::SidePanel::right("studio_panel"),
            _ => egui::SidePanel::left("studio_panel"),
        };
        panel.width_range(260.0..=(room * 0.5).max(300.0)).default_width((room * 0.27).clamp(320.0, 460.0)).show(ctx, |ui| {
            ui.add_space(4.0);
            self.first_lap_card(ui);
            crate::kit::tabs(ui, |ui| {
                for section in Section::ALL {
                    if ui.selectable_label(self.studio_section == section, section.label()).clicked() {
                        self.studio_section = section;
                    }
                }
            });
            ui.add(egui::Label::new(egui::RichText::new(self.studio_section.summary()).weak()).wrap());
            ui.separator();
            egui::ScrollArea::vertical().id_salt(self.studio_section.label()).auto_shrink([false, false]).show(ui, |ui| {
                match self.studio_section {
                    Section::Animate => self.studio_animate(ui),
                    Section::World => self.studio_world(ui),
                    Section::Zones => self.studio_zones(ui),
                    Section::Walls => self.studio_walls(ui),
                }
                let mut all = unbuilt(ui, false);
                if ui.check(&mut all, "Show what is not in a built track yet").on_hover_text("Rain and particles, lights beside the road, a light of the track's own: the editor shows them, the game does not have them so far. What this track already uses is always shown.").changed() {
                    let _ = crate::settings::set(ui.ctx(), UNBUILT, all);
                }
            });
        });
    }

    /// Where the next thing goes: the clicked spot, else the road's middle
    /// at the slider's place on the lap.
    /// Save a preset and say so.
    pub(super) fn keep_preset(&mut self, preset: crate::presets::Preset) {
        self.status = match crate::presets::save(&preset) {
            Ok(file) => format!("Saved as a preset: {}", file.display()),
            Err(error) => format!("Not saved: {error}"),
        };
    }

    fn studio_spot(&self) -> V3 {
        self.studio.spot.or_else(|| self.lap_spot(self.studio.at)).or_else(|| self.doc.layout.points.first().map(|p| [p.x, p.y, p.z])).unwrap_or([0.0; 3])
    }

    /// The road's middle at `at` (0–1) of the lap.
    fn lap_spot(&self, at: f32) -> Option<V3> {
        let track = self.samples()?;
        let far = track.1.last()?.distance * at.clamp(0.0, 1.0);
        track.1.iter().min_by(|a, b| (a.distance - far).abs().total_cmp(&(b.distance - far).abs())).map(|s| s.centre)
    }

    /// Where `item` is.
    fn studio_place(&self, item: Item) -> Option<V3> {
        let studio = &self.doc.layout.studio;
        match item {
            Item::Volume(i) => studio.volumes.get(i).map(|v| v.position),
            Item::Spawn(i) => studio.spawns.get(i).map(|v| v.position),
            Item::Gate(i) => studio.gates.get(i).map(|v| v.position),
            Item::Spotlight(i) => studio.spotlights.get(i).map(|v| v.position),
            Item::Cell(i) => studio.moving_cells.get(i).map(|v| v.position),
        }
    }

    /// Put `item` at `to`.
    fn move_studio_item(&mut self, item: Item, to: V3) {
        let mut studio = self.doc.layout.studio.clone();
        let place = match item {
            Item::Volume(i) => studio.volumes.get_mut(i).map(|v| &mut v.position),
            Item::Spawn(i) => studio.spawns.get_mut(i).map(|v| &mut v.position),
            Item::Gate(i) => studio.gates.get_mut(i).map(|v| &mut v.position),
            Item::Spotlight(i) => studio.spotlights.get_mut(i).map(|v| &mut v.position),
            Item::Cell(i) => studio.moving_cells.get_mut(i).map(|v| &mut v.position),
        };
        if let Some(place) = place {
            *place = to;
            let result = self.doc.set_studio(studio);
            self.edited(result);
        }
    }

    /// Take `item` off the track.
    fn remove_studio_item(&mut self, item: Item) {
        fn take<T>(list: &mut Vec<T>, i: usize) {
            if i < list.len() {
                list.remove(i);
            }
        }
        let mut studio = self.doc.layout.studio.clone();
        match item {
            Item::Volume(i) => take(&mut studio.volumes, i),
            Item::Spawn(i) => take(&mut studio.spawns, i),
            Item::Gate(i) => take(&mut studio.gates, i),
            Item::Spotlight(i) => take(&mut studio.spotlights, i),
            Item::Cell(i) => take(&mut studio.moving_cells, i),
        }
        self.studio.picked = None;
        let result = self.doc.set_studio(studio);
        self.edited(result);
    }

    /// Ctrl+click on an object: with the others, or out of them again.
    fn pick_with_others(&mut self, id: ObjectId) {
        let mut ids = std::mem::take(&mut self.objects);
        if ids.contains(&id) {
            ids.retain(|&other| other != id);
        } else {
            ids.push(id);
        }
        self.studio.picked = None;
        self.studio_section = Section::Animate;
        self.select_objects(ids);
    }

    /// Pick one of the Studio's own items (its section comes up), an object
    /// or nothing.
    fn pick_in_studio(&mut self, item: Option<Item>, object: Option<ObjectId>) {
        self.studio.picked = item;
        self.studio.keyframe = Some(0);
        self.select_objects(object.into_iter().collect());
        if let Some(item) = item {
            self.studio_section = item.section();
        } else if object.is_some() {
            self.studio_section = Section::Animate;
        }
    }
}
