//! The lap strip's drawing and input: the whole lap on a few thin rows
//! under the 3D view, for finding a place, and for moving and resizing what
//! is there. The pure model is `crate::timeline`.

use super::{StripMap, TrackTab};
use crate::items::Clip;
use crate::layout_doc::EffectRef;
use crate::timeline::{self, Axis, Grip, LaneKind, RoadScale};
use eframe::egui;
use gx_track::generate::{Branch, DashPlate, ProfileKind, ProfileSection, RailSection, Rails, RecoverStrip, RoadSample, Shape, ShapeSection, Side, SurfacePatch};
use gx_track::layout::Layout;

const RULER: f32 = 15.0;
/// Height of one thing on the strip.
const LEVEL: f32 = 14.0;
/// Most a row takes for things lying over each other.
const DEEPEST: f32 = 56.0;
/// A row's own room above and below its things, together.
const PAD: f32 = 4.0;
/// Width of the fold arrow.
const FOLD: f32 = 18.0;
/// The furthest off the camera is when a click on the strip brings it somewhere.
const NEAR: f32 = 600.0;
/// Put on the system clipboard by Copy so that Ctrl+V reaches the editor
/// (egui only reports a paste when the system clipboard holds text).
const CLIPBOARD_MARKER: &str = "gx-forge timeline items";

pub(in crate::track_tab) const SHORTCUTS: &str = "Click: select it, or put the cursor there; the camera goes along · Double-click: frame it in 3D · Drag: move (all selected) · Drag an end: resize · \
Alt while dragging: no snap · Right-click: menu (Add here, …) · Wheel: zoom · Drag empty strip, or Shift+wheel: scroll\n\
Ctrl+click: add to / take from selection · Shift+click: select everything between · Ctrl+drag: box select (Shift+drag: add a box)\n\
Shift+click the ruler, a branch, or the road in 3D: mark a stretch from the cursor; right-click it to make it a surface, tube, recover strip or rail change\n\
Delete: remove · H: hide/show · Ctrl+D: duplicate · Ctrl+C / Ctrl+X / Ctrl+V: copy / cut / paste at the cursor · \
Ctrl+E: split at the cursor · ←/→: nudge (Shift: a tick) · Ctrl+A: select all · Esc: select none\n\
Z: zoom to selection (or the whole lap) · + / −: zoom · F: frame the selection in 3D · Ctrl+4: snap on/off · Ctrl+Z / Ctrl+Shift+Z: undo / redo";

/// Strip state kept between frames.
pub(super) struct TimelineState {
    /// Visible lap span; `None` = the whole lap.
    pub view: Option<(f32, f32)>,
    pub drag: Option<TimelineDrag>,
    pub menu: Option<MenuTarget>,
    /// The insert cursor (click the ruler or empty strip): where paste and
    /// split act. Shown in the 3D view too.
    pub cursor: Option<f32>,
    /// A marked stretch of road (Shift+click the ruler or the road in 3D
    /// after placing the cursor); its right-click menu turns it into a
    /// surface, a tube, a recover strip or a rail change.
    pub range: Option<(f32, f32)>,
    pub snap: bool,
    /// The surface the next `add.…` surface command lays.
    pub surface: usize,
    /// The road the cursor and the marked stretch are on: the lap (`None`),
    /// or branch `k`'s.
    pub route: Option<usize>,
    /// On branch `route`'s road: the cursor and the marked stretch, as its
    /// fork's lap distance plus the distance along that road.
    pub route_cursor: Option<f32>,
    pub route_range: Option<(f32, f32)>,
}

/// A cut lap seen as its raced lap: the timeline edits `doc` (that lap),
/// and each edit goes back through `lens` onto the roads.
pub(super) struct LensView {
    pub(super) lens: gx_track::lens::Lens,
    pub(super) doc: crate::layout_doc::LayoutDoc,
    /// The real document's revision this is in step with.
    revision: u64,
    /// A drag here has a drag open on the real document.
    gesture: bool,
    /// Why the last edit was not kept.
    pub(super) refused: Option<String>,
}

impl Default for TimelineState {
    fn default() -> Self {
        TimelineState {
            view: None,
            drag: None,
            menu: None,
            cursor: None,
            range: None,
            snap: true,
            surface: gx_formats::coli_layout::SURFACE_JUMP,
            route: None,
            route_cursor: None,
            route_range: None,
        }
    }
}

pub(super) enum TimelineDrag {
    /// `grip` of `id` grabbed at lap distance `grab`, applied to `start`;
    /// `group` moves the whole selection.
    Item { id: EffectRef, grip: timeline::Grip, grab: f32, start: Box<Layout>, group: bool },
    /// Box selection from `from`, added to `base`.
    Marquee { from: egui::Pos2, to: egui::Pos2, base: Vec<EffectRef> },
    /// A drag on empty strip (or a middle-drag): scroll the view from `view`.
    Pan { press: egui::Pos2, view: (f32, f32) },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum MenuTarget {
    Item(EffectRef),
    /// A control point.
    Point(usize),
    /// The marked stretch of road.
    Range(f32, f32),
    /// A spot on the road.
    Road(f32),
    /// A spot on branch `.0`'s route B, `.1` along it from
    /// the fork.
    Route(usize, f32),
    /// The stretch marked on branch `.0`'s route B, along it from the fork.
    RouteRange(usize, f32, f32),
    /// A spot on a plain road (an open lap road or a free road): its span,
    /// and how far along the road from its first point.
    Plain(gx_track::roads::RoadId, usize, f32),
    /// Point `.1` of free road `.0`.
    RoadPoint(usize, usize),
    /// Node `.1` of branch `.0`'s route B.
    RoutePoint(usize, usize),
    /// The marked area of road (`TrackTab::area`).
    Area,
    /// A placed object in the 3D view.
    Object(crate::objects::ObjectId),
    /// A saved camera view's box.
    View(usize),
}

/// The first line of every right-click menu: what the menu is for.
pub(super) fn menu_title(ui: &mut egui::Ui, what: impl Into<String>) {
    ui.strong(what.into());
    ui.separator();
}

/// What a stretch of road (or a converted item's span) can be made into.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Make {
    Surface(usize),
    Tube(Shape),
    Recover,
    Rails(Rails),
    Profile(ProfileKind),
    Boost,
}

impl Make {
    /// Every choice, in menu order (Boost only for stretches).
    pub(super) fn all() -> Vec<Make> {
        let mut all: Vec<Make> = crate::layout_doc::SURFACE_KINDS.iter().map(|&(layer, _)| Make::Surface(layer)).collect();
        all.extend([
            Make::Tube(Shape::Pipe { radius: 60.0 }),
            Make::Tube(Shape::Cylinder { radius: 60.0 }),
            Make::Tube(Shape::Tunnel { radius: gx_track::generate::TUNNEL_RADIUS, flat: gx_track::generate::TUNNEL_FLAT }),
            Make::Tube(Shape::HalfPipe { radius: 60.0, outside: false }),
            Make::Tube(Shape::HalfPipe { radius: 60.0, outside: true }),
            Make::Recover,
            Make::Rails(Rails::None),
            Make::Rails(Rails::Left),
            Make::Rails(Rails::Right),
        ]);
        all.extend(ProfileKind::ALL.iter().map(|&(kind, _)| Make::Profile(kind)));
        all.push(Make::Boost);
        all
    }

    pub(super) fn label(self) -> String {
        match self {
            Make::Surface(layer) => format!("{} surface", crate::layout_doc::surface_name(layer).unwrap_or("surface")),
            Make::Tube(Shape::Pipe { .. }) => "pipe (tube, inside)".into(),
            Make::Tube(Shape::Cylinder { .. }) => "cylinder (tube, outside)".into(),
            Make::Tube(Shape::HalfPipe { outside: false, .. }) => "half pipe (open trough)".into(),
            Make::Tube(Shape::HalfPipe { outside: true, .. }) => "half cylinder (over the top)".into(),
            Make::Tube(_) => "tunnel".into(),
            Make::Recover => "recover strip".into(),
            Make::Rails(rails) => timeline::rails_label(rails).into(),
            Make::Profile(kind) => format!("{} (road profile)", kind.name()),
            Make::Boost => "boost pad (middle)".into(),
        }
    }

    /// The item this makes over lap span `from..to` on a road `width` wide.
    pub(super) fn clip(self, from: f32, to: f32, width: f32) -> Clip {
        match self {
            Make::Surface(layer) => Clip::Surface(SurfacePatch { layer, from, to, lateral: 0.0, width, hidden: false }),
            Make::Tube(shape) => {
                let transition = if matches!(shape, Shape::Tunnel { .. }) { 0.0 } else { gx_track::generate::DEFAULT_TRANSITION };
                Clip::Section(ShapeSection { from, to, shape, transition, hidden: false, sizes: Vec::new() })
            }
            Make::Recover => Clip::Recover(RecoverStrip { from, to, side: Side::Both, width: None, lateral: None, hidden: false }),
            Make::Rails(rails) => Clip::Rail(RailSection { from: from.max(1.0), to, rails, hidden: false }),
            Make::Profile(kind) => Clip::Profile(profile_clip(kind, from.max(1.0), to)),
            Make::Boost => Clip::Dash(DashPlate { at: (from + to) / 2.0, lateral: 0.0, length: 20.0, width: 20.0, hidden: false }),
        }
    }
}

/// What adding a `kind` at lap distance `at` lays.
pub(super) fn default_clip(kind: LaneKind, at: f32, surface: usize) -> Clip {
    match kind.pad() {
        LaneKind::RouteBoost | LaneKind::RouteRecover | LaneKind::RouteSurface | LaneKind::RouteRails | LaneKind::RouteProfiles | LaneKind::RouteShape => unreachable!("pad() maps route lanes to lap lanes"),
        LaneKind::Shape => Clip::Section(ShapeSection { from: at, to: at + 400.0, shape: Shape::Pipe { radius: 60.0 }, transition: 150.0, hidden: false, sizes: Vec::new() }),
        LaneKind::Boost => Clip::Dash(DashPlate { at, lateral: 0.0, length: 20.0, width: 20.0, hidden: false }),
        LaneKind::Recover => Clip::Recover(RecoverStrip { from: at, to: at + 150.0, side: Side::Both, width: None, lateral: None, hidden: false }),
        LaneKind::Surface => Clip::Surface(SurfacePatch { layer: surface, from: at, to: at + 120.0, lateral: 0.0, width: 20.0, hidden: false }),
        LaneKind::Rails => {
            let from = at.max(50.0);
            Clip::Rail(RailSection { from, to: from + 200.0, rails: Rails::None, hidden: false })
        }
        LaneKind::Profiles => {
            let from = at.max(50.0);
            Clip::Profile(profile_clip(ProfileKind::Bowl, from, from + 600.0))
        }
        // A branch's points come from the road: `TrackTab::add_default` asks
        // the document (`LayoutDoc::add_branch_at`). This placeholder has
        // none, and `add_clip` refuses it.
        LaneKind::Branches => Clip::Branch(Box::new(Branch { from: at.max(50.0), to: at.max(50.0) + 600.0, points: Vec::new(), width: None, hidden: false, ground: false, style: Default::default(), effects: Default::default(), rails: Vec::new(), profiles: Vec::new(), sections: Vec::new(), gaps: Vec::new(), paint: Vec::new() })),
    }
}

/// A new profile stretch of `kind` over `from..to`, at a height that reads
/// well: banks 30, a bowl 25, a ridge or valley 10 (the raced heights).
pub(super) fn profile_clip(kind: ProfileKind, from: f32, to: f32) -> ProfileSection {
    let height = match kind {
        ProfileKind::BankLeft | ProfileKind::BankRight => 30.0,
        ProfileKind::Bowl => 25.0,
        ProfileKind::Hump | ProfileKind::Valley => 10.0,
    };
    ProfileSection { from, to, kind, height, blend: gx_track::generate::DEFAULT_PROFILE_BLEND, hidden: false }
}

impl TrackTab {
    /// Add the default item of `kind` at lap distance `at`; for a kind on a
    /// branch's road, on `route`: (branch, its fork, its road's length),
    /// `at` counted on from the fork.
    pub(super) fn add_default(&mut self, kind: LaneKind, at: f32, route: Option<(usize, f32, f32)>) -> Result<(), String> {
        if kind == LaneKind::Branches {
            return self.doc.add_branch_at(at).map(|_| ());
        }
        if kind.on_route() {
            let (k, fork, length) = route.ok_or("click a branch's road first")?;
            // Rail and profile stretches only where the two roads are apart.
            let d = at - fork;
            let apart = super::live_routes(&self.preview.routes, &self.doc.layout).find(|r| r.k == k).and_then(|r| r.apart);
            let (from, to) = timeline::route_zone(kind, length, apart);
            if !(from..=to).contains(&d) {
                return Err(if (0.0..=length).contains(&d) {
                    "rails, profiles and tubes on a branch go where the two roads are apart, away from its fork and merge".into()
                } else {
                    "that is off the branch's road: add between its fork and its merge".into()
                });
            }
            // (A rail stretch may start right at the fork.)
            let clip = match default_clip(kind, d, self.timeline.surface) {
                Clip::Rail(r) => Clip::Rail(RailSection { from: d, to: d + (r.to - r.from), ..r }),
                // A profile sized to route B (the lap's default is 600 long).
                Clip::Profile(p) => Clip::Profile(ProfileSection { from: d, to: d + 300.0, ..p }),
                // A pipe sized to route B: its entry ramp starts at the click (two
                // 100-unit stages), then 200 of pipe, r40.
                Clip::Section(s) => Clip::Section(ShapeSection { from: d + 200.0, to: d + 400.0, shape: Shape::Pipe { radius: 40.0 }, transition: 100.0, ..s }),
                clip => clip,
            };
            return self.doc.add_route_clip(k, clip).map(|_| ());
        }
        self.doc.add_clip(default_clip(kind, at, self.timeline.surface)).map(|_| ())
    }

    /// The cursor and the marked stretch go to the lap (`None`) or to branch
    /// `k`'s road.
    pub(super) fn show_route(&mut self, route: Option<usize>) {
        if self.timeline.route != route {
            self.timeline.route = route;
            (self.timeline.route_cursor, self.timeline.route_range) = (None, None);
        }
    }

    /// Where item `id` is drawn on the strip, in the lap's distances: what
    /// is on a branch's road lies between its fork and merge.
    pub(super) fn strip_span(&self, id: EffectRef) -> Option<(f32, f32)> {
        let layout = &self.doc.layout;
        let (from, to) = crate::items::extent_on_lap(layout, &[id])?;
        match id.branch() {
            None => Some((from, to)),
            Some(k) => {
                let scale = RoadScale::of(layout, k, self.route_length(k))?;
                Some((scale.on_lap(from), scale.on_lap(to)))
            }
        }
    }

    /// Show `view` on the strip (all of the lap: no zoom).
    fn set_strip_view(&mut self, view: (f32, f32), lap: f32) {
        let view = timeline::clamp_view(view, lap);
        self.timeline.view = (view.1 - view.0 < lap - 0.5).then_some(view);
    }

    /// Bring the camera to `d` along the lap, or along branch `route`'s
    /// road, looking the same way; no further off than `most`.
    fn go_there(&mut self, route: Option<usize>, d: f32, most: f32) {
        let near = |samples: &[RoadSample]| samples.iter().min_by(|a, b| (a.distance - d).abs().total_cmp(&(b.distance - d).abs())).map(|s| s.centre);
        let at = match route {
            None => self.samples().and_then(|track| near(&track.1)),
            Some(k) => super::live_routes(&self.preview.routes, &self.doc.layout).find(|r| r.k == k).and_then(|r| near(&r.samples)),
        };
        if let Some(target) = at {
            self.camera = crate::camera::Camera { target, distance: self.camera.distance.min(most), ..self.camera };
            self.free_camera = false;
        }
    }

    /// [`Self::go_there`], to the middle of item `id`.
    fn go_to_item(&mut self, id: EffectRef) {
        if let Some((from, to)) = crate::items::clip(&self.doc.layout, id).map(|c| c.span()) {
            self.go_there(id.branch(), (from + to) / 2.0, NEAR.max((to - from) * 1.5));
        }
    }

    /// The strip under the 3D view.
    pub(super) fn timeline_panel(&mut self, ui: &mut egui::Ui) {
        if self.doc.layout.open {
            return self.cut_lap_timeline(ui);
        }
        self.lens = None;
        self.lap_strip(ui);
    }

    /// The timeline of a cut lap: the lap as it is raced (the open lap road
    /// and the roads chained to it, a gap where road ends are apart), edited
    /// like a closed lap's. Each edit is put back on the road that owns the
    /// item; what cannot be (an item in a gap, across a road end, or a
    /// change of the roads themselves) is refused with the reason.
    fn cut_lap_timeline(&mut self, ui: &mut egui::Ui) {
        let revision = self.doc.revision();
        if self.lens.as_ref().is_none_or(|view| view.revision != revision) {
            self.lens = match gx_track::lens::Lens::new(&self.doc.layout) {
                Ok(lens) => Some(LensView { doc: crate::layout_doc::LayoutDoc::new(lens.lap.clone()), lens, revision, gesture: false, refused: None }),
                Err(reason) => {
                    ui.weak(format!("Items are not edited here yet: {reason}."));
                    return self.open_lap_strip(ui);
                }
            };
        }
        let refused = self.lens.as_ref().and_then(|view| view.refused.clone());
        let mut close = false;
        ui.horizontal(|ui| {
            ui.strong("Lap road open").on_hover_text("Shown as it is raced: the lap road from the start line, the roads chained to it, a gap wherever two road ends are apart. Pads, tubes, rails and profiles are edited as on a closed lap and stay on their own road; the roads themselves are edited in the 3D view");
            close = ui.add_enabled(self.doc.layout.points.len() >= 3, egui::Button::new("Close road").small()).on_hover_text("Join the lap road's two ends with a new stretch").clicked();
            if let Some(reason) = &refused {
                ui.colored_label(crate::theme::palette(ui.ctx()).warn, reason);
            }
        });
        self.on_raced_lap(|tab| tab.lap_strip(ui));
        if close {
            let result = self.doc.close_road(gx_track::roads::RoadId::Lap);
            self.edited(result);
        }
    }

    /// Run `act` with a cut lap's raced lap in place of the document and the
    /// preview, and put what it changed back on the roads. `None`, and `act`
    /// not run: there is no raced lap in step with the document.
    pub(super) fn on_raced_lap<T>(&mut self, act: impl FnOnce(&mut TrackTab) -> T) -> Option<T> {
        let mut view = self.lens.take_if(|view| view.revision == self.doc.revision())?;
        let mut raced = self.preview.raced.clone().map(|raced| (Some(raced.track), raced.markers, raced.routes));
        let mut lend = |tab: &mut TrackTab| {
            std::mem::swap(&mut tab.doc, &mut view.doc);
            if let Some((track, markers, routes)) = &mut raced {
                std::mem::swap(&mut tab.preview.track, track);
                std::mem::swap(&mut tab.preview.markers, markers);
                std::mem::swap(&mut tab.preview.routes, routes);
            }
        };
        lend(self);
        let result = act(self);
        lend(self);
        if view.doc.layout != view.lens.lap {
            match view.lens.write_back(&self.doc.layout, &view.doc.layout) {
                Ok(layout) => {
                    // One undo step for a whole drag, as on a closed lap.
                    if view.doc.in_gesture() {
                        self.doc.begin_gesture();
                        view.gesture = true;
                    }
                    self.doc.replace_layout(layout);
                    view.lens = view.lens.with_lap(view.doc.layout.clone());
                    view.revision = self.doc.revision();
                    view.refused = None;
                }
                Err(reason) => {
                    view.doc.restore(view.lens.lap.clone());
                    view.refused = Some(reason);
                }
            }
        }
        if view.gesture && !view.doc.in_gesture() {
            self.doc.end_gesture();
            view.gesture = false;
        }
        self.lens = Some(view);
        Some(result)
    }

    /// The arrow that folds the strip away, or opens it.
    fn fold_arrow(&mut self, ui: &mut egui::Ui, open: bool) {
        let arrow = egui::Button::new(if open { "⏷" } else { "⏵" }).frame(false).min_size(egui::vec2(FOLD, 0.0));
        if ui.add(arrow).on_hover_text(if open { "Fold the lap strip away" } else { "Show the lap strip" }).clicked() {
            let ctx = ui.ctx().clone();
            self.set_strip_open(&ctx, !open);
        }
    }

    /// The whole lap as a strip: a ruler, the pads, the road's own shape,
    /// and the branches under it (a closed lap, or a cut lap's raced lap).
    fn lap_strip(&mut self, ui: &mut egui::Ui) {
        // The branch went or is hidden: back to the lap.
        if self.timeline.route.is_some_and(|k| self.doc.layout.branches.get(k).is_none_or(|b| b.hidden)) {
            self.show_route(None);
        }
        let open = self.strip_open(ui.ctx());
        let lap = self.samples().and_then(|t| t.1.last().map(|s| s.distance)).filter(|lap| *lap > 0.0);
        let (Some(lap), true) = (lap, open) else {
            self.timeline_geometry = None;
            self.view3d.timeline_hover = None;
            if matches!(self.timeline.drag.take(), Some(TimelineDrag::Item { .. })) {
                self.doc.end_gesture();
            }
            ui.horizontal(|ui| {
                self.fold_arrow(ui, open);
                ui.weak(if open { "no lap yet" } else { "Lap strip" });
            });
            return;
        };
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            self.fold_arrow(ui, open);
            self.strip_body(ui, lap);
        });
    }

    fn strip_body(&mut self, ui: &mut egui::Ui, lap: f32) {
        let ctx = ui.ctx().clone();
        let view = timeline::clamp_view(self.timeline.view.unwrap_or((0.0, lap)), lap);
        let full = timeline::build_with(&self.doc.layout, lap, &self.route_lengths());
        let rows = timeline::strip(&full);
        // Things stacked many deep are drawn thinner, not ever taller.
        let level = |row: &timeline::StripRow| LEVEL.min(DEEPEST / row.levels as f32);
        let height = |row: &timeline::StripRow| level(row) * row.levels as f32 + PAD;
        let size = egui::vec2(ui.available_width(), RULER + rows.iter().map(height).sum::<f32>());
        let (response, painter) = ui.allocate_painter(size, egui::Sense::click_and_drag());
        let rect = response.rect;
        let axis = Axis { lap, view, x0: rect.left(), width: (rect.width() - 6.0).max(1.0) };
        let ruler = rect.top() + RULER;
        let scales: Vec<Option<RoadScale>> = (0..self.doc.layout.branches.len()).map(|k| RoadScale::of(&self.doc.layout, k, self.route_length(k))).collect();
        // The ruler something on branch `route`'s road is measured on.
        let axis_on = |route: Option<usize>, axis: &Axis| route.and_then(|k| *scales.get(k)?).map_or(*axis, |scale| scale.axis(axis));
        // Everything on the strip with the heights it covers, back to front.
        let mut top = ruler;
        let mut tops = Vec::new();
        let mut drawn: Vec<(&timeline::Placed, egui::Rangef)> = Vec::new();
        for row in &rows {
            tops.push(top);
            for placed in &row.items {
                let y = top + PAD / 2.0 + placed.level as f32 * level(row);
                let tall = if placed.kind == LaneKind::Branches { height(row) - PAD } else { level(row) };
                drawn.push((placed, egui::Rangef::new(y + 0.5, y + tall - 0.5)));
            }
            top += height(row);
        }
        self.timeline_geometry = Some(StripMap {
            axis,
            ruler: rect.top() + RULER / 2.0,
            empty: [tops[0] + 1.0, tops[1] + 1.0],
            items: drawn.iter().map(|(p, y)| (p.item.id, axis_on(p.item.id.branch(), &axis), if p.kind == LaneKind::Branches { y.min + 1.0 } else { y.center() })).collect(),
        });
        let hit_at = |pos: egui::Pos2| -> Option<(EffectRef, Grip)> {
            drawn.iter().rev().filter(|(_, y)| y.contains(pos.y)).find_map(|(p, _)| timeline::hit(&axis_on(p.item.id.branch(), &axis), &p.item, pos.x).map(|grip| (p.item.id, grip)))
        };
        // The branch whose road is under the pointer, and how far along it.
        let road_at = |pos: egui::Pos2| -> Option<(usize, f32)> {
            drawn.iter().filter(|(p, y)| p.kind == LaneKind::Branches && !p.item.hidden && y.contains(pos.y)).find_map(|(p, _)| {
                let EffectRef::Branch(k) = p.item.id else { return None };
                timeline::hit(&axis, &p.item, pos.x)?;
                Some((k, (axis_on(Some(k), &axis).distance(pos.x) - p.item.from).max(0.0)))
            })
        };
        let modifiers = ui.input(|i| i.modifiers);
        let snapping = self.timeline.snap && !modifiers.alt;
        let snapped = |axis: &Axis, d: f32| if snapping { timeline::snap(d, axis.grid()).clamp(0.0, axis.lap) } else { d };

        // The wheel zooms about the pointer; sideways (or with Shift) it scrolls.
        if let Some(pos) = response.hover_pos() {
            let (zoom, scroll) = ui.input(|i| (i.zoom_delta(), i.smooth_scroll_delta));
            let factor = if zoom != 1.0 { 1.0 / zoom } else { (-scroll.y * 0.005).exp() };
            if factor != 1.0 {
                self.set_strip_view(timeline::zoom_about(view, lap, axis.distance(pos.x), factor), lap);
            } else if scroll.x != 0.0 {
                self.set_strip_view(timeline::pan(view, lap, -scroll.x * axis.per_px()), lap);
            }
        }

        // Press: take hold of an item, start a box, or scroll.
        if response.drag_started()
            && let Some(press) = ui.input(|i| i.pointer.press_origin()).or(response.interact_pointer_pos())
        {
            let boxing = modifiers.command || modifiers.shift;
            self.timeline.drag = Some(match hit_at(press) {
                Some((id, grip)) if !response.drag_started_by(egui::PointerButton::Middle) => {
                    if !self.doc.is_selected(id) {
                        if boxing {
                            self.doc.extend_selection(vec![id]);
                        } else {
                            self.doc.select_effect(Some(id));
                        }
                    }
                    let group = grip == Grip::Body && self.doc.selected().len() > 1;
                    self.doc.begin_gesture();
                    let grab = axis_on(id.branch(), &axis).distance(press.x);
                    TimelineDrag::Item { id, grip, grab, start: Box::new(self.doc.layout.clone()), group }
                }
                None if boxing && press.y >= ruler => {
                    // Ctrl+drag: a new box; Shift(+Ctrl)+drag: add a box.
                    let base = if modifiers.shift { self.doc.selected().to_vec() } else { Vec::new() };
                    if !modifiers.shift {
                        self.doc.select_effect(None);
                    }
                    TimelineDrag::Marquee { from: press, to: press, base }
                }
                _ => TimelineDrag::Pan { press, view },
            });
        }
        if response.dragged()
            && let Some(pos) = response.interact_pointer_pos()
            && let Some(mut drag) = self.timeline.drag.take()
        {
            match &mut drag {
                TimelineDrag::Item { id, grip, grab, start, group } => {
                    let own = axis_on(id.branch(), &axis);
                    let now = timeline::snapped(start, *id, *grip, *grab, own.distance(pos.x), snapping.then(|| own.grid()));
                    let result = if *group { self.doc.move_selected_live(start, now - *grab, lap) } else { self.drag_item_live(start, *id, *grip, *grab, now, lap) };
                    self.edited(result);
                }
                TimelineDrag::Marquee { from, to, base } => {
                    *to = pos;
                    let boxed = egui::Rect::from_two_pos(*from, pos);
                    let mut ids = base.clone();
                    // (A branch only by its fork or merge: else any box on its road takes it.)
                    ids.extend(drawn.iter().filter(|(p, y)| {
                        let (a, b) = timeline::item_px(&axis_on(p.item.id.branch(), &axis), &p.item);
                        let ends = p.kind != LaneKind::Branches || boxed.x_range().contains(a) || boxed.x_range().contains(b);
                        ends && boxed.intersects(egui::Rect::from_x_y_ranges(a..=b, *y))
                    }).map(|(p, _)| p.item.id));
                    self.doc.select_effects(ids);
                }
                TimelineDrag::Pan { press, view } => self.set_strip_view(timeline::pan(*view, lap, -(pos.x - press.x) * axis.per_px()), lap),
            }
            self.timeline.drag = Some(drag);
        }
        if response.drag_stopped() && matches!(self.timeline.drag.take(), Some(TimelineDrag::Item { .. })) {
            self.doc.end_gesture();
        }

        // Click: select, or put the cursor there; the camera goes along.
        // (Two quick clicks on different things are not a double-click.)
        let again = response.interact_pointer_pos().and_then(hit_at).is_some_and(|(id, _)| self.doc.selected() == [id]);
        if response.double_clicked() && again && !modifiers.any() {
            self.frame_selection_in_3d();
        } else if response.clicked()
            && let Some(pos) = response.interact_pointer_pos()
        {
            let extend = modifiers.command || modifiers.shift;
            match (hit_at(pos), road_at(pos)) {
                (Some((id, _)), _) if modifiers.command => self.doc.toggle_effect(id),
                // A branch's bar is its road, as in 3D.
                (Some((EffectRef::Branch(_), _)), Some((k, along))) => {
                    self.click_route_road(k, along, modifiers.shift);
                    if !extend {
                        self.go_there(Some(k), along, NEAR);
                    }
                }
                (Some((id, _)), _) if modifiers.shift => {
                    let anchor = self.doc.effect().filter(|a| a.branch() == id.branch()).unwrap_or(id);
                    self.doc.extend_selection(timeline::range(&full, anchor, id));
                    self.doc.extend_selection(vec![id]);
                }
                (Some((id, _)), _) => {
                    self.doc.select_effect(Some(id));
                    self.show_route(id.branch());
                    self.go_to_item(id);
                }
                (None, _) => {
                    // (The ruler leaves the selection: split acts on it at the cursor.)
                    if !extend && pos.y >= ruler {
                        self.doc.select_effect(None);
                    }
                    let d = snapped(&axis, axis.distance(pos.x));
                    self.show_route(None);
                    self.cursor_or_range(d, modifiers.shift);
                    if !extend {
                        self.go_there(None, d, NEAR);
                    }
                }
            }
        }
        if response.secondary_clicked() {
            self.timeline.menu = response.interact_pointer_pos().map(|pos| {
                let d = axis.distance(pos.x);
                match (hit_at(pos), road_at(pos)) {
                    (Some((EffectRef::Branch(_), _)), Some((k, along))) => match self.route_stretch() {
                        Some((on, from, to)) if on == k && (from..=to).contains(&along) => MenuTarget::RouteRange(k, from, to),
                        _ => MenuTarget::Route(k, along),
                    },
                    (Some((id, _)), _) => {
                        if !self.doc.is_selected(id) {
                            self.doc.select_effect(Some(id));
                        }
                        MenuTarget::Item(id)
                    }
                    (None, _) => match self.timeline.range {
                        Some((from, to)) if (from..=to).contains(&d) => MenuTarget::Range(from, to),
                        _ => MenuTarget::Road(snapped(&axis, d)),
                    },
                }
            });
        }
        response.context_menu(|ui| self.timeline_menu(ui, lap));
        self.timeline_keys(&ctx, response.hovered(), lap, &axis);

        // Draw.
        let view = timeline::clamp_view(self.timeline.view.unwrap_or((0.0, lap)), lap);
        let axis = Axis { view, ..axis };
        let hovered = response.hover_pos().and_then(hit_at);
        // Hover is shared with the 3D view both ways.
        self.view3d.timeline_hover = hovered.map(|h| h.0);
        let hovered_in_3d = match self.hover {
            Some(super::Hover::Effect(id) | super::Hover::ItemEnd(id, _)) => Some(id),
            _ => None,
        };
        let pal = crate::theme::palette(&ctx);
        let small = crate::theme::small(&ctx);
        let line = |x: f32, y: egui::Rangef, width: f32, color: egui::Color32| painter.vline(x, y, egui::Stroke::new(width, color));
        let tall = rect.y_range();
        painter.rect_filled(rect, 0.0, pal.bg);
        painter.rect_filled(egui::Rect::from_x_y_ranges(rect.x_range(), rect.top()..=ruler), 0.0, pal.widget);
        let step = axis.tick_step();
        let mut d = (view.0 / step).floor() * step;
        while d <= view.1 {
            line(axis.x(d), egui::Rangef::new(rect.top() + 9.0, rect.bottom()), 1.0, pal.border.gamma_multiply(0.7));
            painter.text(egui::pos2(axis.x(d) + 3.0, rect.top() + 1.0), egui::Align2::LEFT_TOP, format!("{d:.0}"), small.clone(), pal.muted);
            d += step;
        }
        for y in tops {
            painter.hline(rect.x_range(), y, egui::Stroke::new(1.0_f32, pal.border));
        }
        line(axis.x(0.0), tall, 2.0, egui::Color32::from_rgb(90, 230, 120));
        let mut tip = None;
        // On an in-game course: where its own road was changed for a new one.
        let own = &self.preview.own.at;
        if !own.is_empty() {
            let mut from = 0.0;
            for (a, b) in own.iter().copied().chain([(lap, lap)]) {
                if a - from > 1.0 {
                    let band = egui::Rect::from_x_y_ranges(axis.x(from)..=axis.x(a), (ruler - 4.0)..=(ruler - 1.0));
                    painter.rect_filled(band, 1.0, egui::Color32::from_rgba_unmultiplied(255, 140, 40, 130));
                    if response.hover_pos().is_some_and(|p| p.y < ruler && band.x_range().contains(p.x)) {
                        tip = Some("New road: this stretch was changed. The rest is the course's own.".into());
                    }
                }
                from = b;
            }
        }
        for (placed, y) in &drawn {
            let item = &placed.item;
            let on = axis_on(item.id.branch(), &axis);
            let (a, b) = timeline::item_px(&on, item);
            if b < rect.left() || a > rect.right() {
                continue;
            }
            let bar = placed.kind == LaneKind::Branches;
            let base = if item.error.is_some() { pal.bad } else { self.item_colour(placed.kind, item.id) };
            let color = if item.hidden { egui::Color32::from_gray(70) } else { base };
            let body = egui::Rect::from_x_y_ranges(a..=b, *y);
            if let Some((r0, r1)) = item.ramps {
                for (from, to) in [(on.x(r0), a), (b, on.x(r1))] {
                    painter.rect_filled(egui::Rect::from_x_y_ranges(from.min(to)..=to.max(from), y.min + 2.5..=y.max - 2.5), 2.0, color.gamma_multiply(0.45));
                }
            }
            // A branch is a road that things lie on: dim, with its outline.
            painter.rect_filled(body, 3.0, if bar { color.gamma_multiply(0.28) } else { color });
            if bar || item.hidden {
                painter.rect_stroke(body, 3.0, egui::Stroke::new(1.0_f32, base.gamma_multiply(if item.hidden { 0.6 } else { 1.0 })), egui::StrokeKind::Inside);
            }
            // (In the middle where it fits, else from its beginning.)
            let seen = body.intersect(rect).shrink2(egui::vec2(3.0, 0.0));
            if seen.width() > 38.0 && !item.label.is_empty() && y.span() >= 9.0 {
                let ink = if item.hidden { egui::Color32::from_gray(150) } else if bar { pal.text } else { egui::Color32::BLACK };
                let words = painter.layout_no_wrap(item.label.clone(), small.clone(), ink);
                let x = if bar { seen.left() } else { (seen.center().x - words.size().x / 2.0).max(seen.left()) };
                painter.with_clip_rect(seen).galley(egui::pos2(x, y.center() - words.size().y / 2.0), words, ink);
            }
            let here = hovered.map(|h| h.0) == Some(item.id);
            if self.doc.is_selected(item.id) {
                painter.rect_stroke(body, 3.0, egui::Stroke::new(if self.doc.effect() == Some(item.id) { 2.0_f32 } else { 1.5 }, egui::Color32::WHITE), egui::StrokeKind::Middle);
            } else if here || hovered_in_3d == Some(item.id) {
                painter.rect_stroke(body, 3.0, egui::Stroke::new(1.0_f32, egui::Color32::from_gray(220)), egui::StrokeKind::Middle);
            }
            if here {
                let mut text = item.tooltip.clone();
                if item.hidden {
                    text.push_str("\nhidden: kept here, left off the track (H shows it)");
                }
                if let Some(error) = &item.error {
                    text.push_str(&format!("\n⚠ {error}"));
                }
                tip = Some(text);
            }
        }
        // The marked stretch and the cursor: the lap's, and those on a branch's road.
        let blue = |alpha: u8| egui::Color32::from_rgba_unmultiplied(80, 200, 255, alpha);
        let orange = egui::Color32::from_rgb(255, 160, 40);
        if let Some((from, to)) = self.timeline.range {
            let along = axis.x(from)..=axis.x(to);
            painter.rect_filled(egui::Rect::from_x_y_ranges(along.clone(), tall), 0.0, blue(30));
            painter.rect_filled(egui::Rect::from_x_y_ranges(along, rect.top()..=ruler), 0.0, blue(90));
        }
        if let Some(k) = self.timeline.route
            && let Some((_, y)) = drawn.iter().find(|(p, _)| p.item.id == EffectRef::Branch(k))
        {
            let on = axis_on(Some(k), &axis);
            if let Some((from, to)) = self.timeline.route_range {
                painter.rect_filled(egui::Rect::from_x_y_ranges(on.x(from)..=on.x(to), *y), 0.0, blue(110));
            }
            if let Some(cursor) = self.timeline.route_cursor {
                line(on.x(cursor), *y, 2.0, orange);
            }
        }
        for at in self.goal_marks() {
            line(axis.x(at), tall, 2.0, egui::Color32::WHITE);
            painter.text(egui::pos2(axis.x(at) + 4.0, rect.top() + 1.0), egui::Align2::LEFT_TOP, "GOAL", small.clone(), egui::Color32::WHITE);
        }
        if let Some(cursor) = self.timeline.cursor {
            // (Dim while the one in use is on a branch.)
            let orange = if self.timeline.route.is_some() { orange.gamma_multiply(0.35) } else { orange };
            let x = axis.x(cursor);
            line(x, tall, 1.5, orange);
            painter.add(egui::Shape::convex_polygon(vec![egui::pos2(x - 5.0, rect.top()), egui::pos2(x + 5.0, rect.top()), egui::pos2(x, rect.top() + 7.0)], orange, egui::Stroke::NONE));
        }
        // Where the pointer is.
        if let Some(pos) = response.hover_pos().filter(|_| hovered.is_none()) {
            let x = axis.x(snapped(&axis, axis.distance(pos.x)));
            line(x, tall, 1.0, pal.muted);
            let words = painter.layout_no_wrap(format!("{:.0}", snapped(&axis, axis.distance(pos.x))), small.clone(), pal.text);
            let at = egui::Rect::from_min_size(egui::pos2((x + 4.0).min(rect.right() - words.size().x - 4.0), rect.top()), words.size());
            painter.rect_filled(at.expand2(egui::vec2(2.0, 0.0)), 2.0, pal.widget);
            painter.galley(at.min, words, pal.text);
        }
        if let Some(TimelineDrag::Marquee { from, to, .. }) = &self.timeline.drag {
            let r = egui::Rect::from_two_pos(*from, *to);
            painter.rect_filled(r, 0.0, egui::Color32::from_rgba_unmultiplied(120, 170, 255, 30));
            painter.rect_stroke(r, 0.0, egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(120, 170, 255)), egui::StrokeKind::Inside);
        }
        match (&self.timeline.drag, hovered) {
            (Some(TimelineDrag::Item { grip: Grip::Body, .. }), _) => ctx.set_cursor_icon(egui::CursorIcon::Grabbing),
            (Some(TimelineDrag::Pan { .. }), _) => ctx.set_cursor_icon(egui::CursorIcon::AllScroll),
            (Some(TimelineDrag::Item { .. }), _) => ctx.set_cursor_icon(egui::CursorIcon::ResizeHorizontal),
            (None, Some((_, grip))) => ctx.set_cursor_icon(if grip == Grip::Body { egui::CursorIcon::PointingHand } else { egui::CursorIcon::ResizeHorizontal }),
            _ => {}
        }
        if let Some(tip) = tip {
            response.on_hover_text(tip);
        }
        if self.timeline.view.is_some() {
            let at = egui::Rect::from_min_size(egui::pos2(rect.right() - 40.0, rect.top()), egui::vec2(40.0, RULER));
            if ui.put(at, egui::Button::new(egui::RichText::new("Fit").font(small)).small().wrap_mode(egui::TextWrapMode::Extend)).on_hover_text("Show the whole lap").clicked() {
                self.timeline.view = None;
            }
        }
    }

    fn item_colour(&self, kind: LaneKind, id: EffectRef) -> egui::Color32 {
        match (kind.pad(), id) {
            (LaneKind::RouteBoost | LaneKind::RouteRecover | LaneKind::RouteSurface | LaneKind::RouteRails | LaneKind::RouteProfiles | LaneKind::RouteShape, _) => egui::Color32::GRAY,
            (LaneKind::Surface, EffectRef::RouteSurface(k, i)) => {
                let layer = self.doc.layout.branches.get(k).and_then(|b| b.effects.surfaces.get(i)).map_or(0, |p| p.layer);
                let [r, g, b, _] = crate::scene::surface_colour(layer);
                egui::Color32::from_rgb(r, g, b)
            }
            (LaneKind::Shape, EffectRef::RouteSection(k, i)) => match self.doc.layout.branches.get(k).and_then(|b| b.sections.get(i)).map(|s| s.shape) {
                Some(Shape::Cylinder { .. } | Shape::HalfPipe { outside: true, .. }) => egui::Color32::from_rgb(255, 170, 90),
                Some(Shape::Tunnel { .. }) => egui::Color32::from_rgb(170, 140, 255),
                _ => egui::Color32::from_rgb(90, 170, 255),
            },
            (LaneKind::Shape, EffectRef::Section(k)) => match self.doc.layout.sections.get(k).map(|s| s.shape) {
                Some(Shape::Cylinder { .. } | Shape::HalfPipe { outside: true, .. }) => egui::Color32::from_rgb(255, 170, 90),
                Some(Shape::Tunnel { .. }) => egui::Color32::from_rgb(170, 140, 255),
                _ => egui::Color32::from_rgb(90, 170, 255),
            },
            (LaneKind::Shape, _) => egui::Color32::from_rgb(90, 170, 255),
            (LaneKind::Boost, _) => egui::Color32::from_rgb(80, 220, 255),
            (LaneKind::Recover, _) => egui::Color32::from_rgb(255, 110, 200),
            (LaneKind::Surface, EffectRef::Surface(k)) => {
                let [r, g, b, _] = crate::scene::surface_colour(self.doc.layout.effects.surfaces.get(k).map_or(0, |p| p.layer));
                egui::Color32::from_rgb(r, g, b)
            }
            (LaneKind::Surface, _) => egui::Color32::GRAY,
            (LaneKind::Rails, _) => egui::Color32::from_rgb(235, 200, 70),
            (LaneKind::Profiles, _) => egui::Color32::from_rgb(150, 210, 140),
            (LaneKind::Branches, _) => egui::Color32::from_rgb(255, 150, 60),
        }
    }

    /// The right-click menu, of the strip and of the 3D view.
    pub(super) fn timeline_menu(&mut self, ui: &mut egui::Ui, lap: f32) {
        let Some(target) = self.timeline.menu else { return };
        let mut result: Option<Result<(), String>> = None;
        // Menus are as wide as their longest entry: no squeezed, wrapped labels.
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
        match target {
            MenuTarget::Point(i) => self.point_menu(ui, i, &mut result),
            MenuTarget::Plain(road, span, along) => self.plain_road_menu(ui, road, span, along, &mut result),
            MenuTarget::RoadPoint(r, i) => self.road_point_menu(ui, r, i, &mut result),
            MenuTarget::RoutePoint(k, i) => self.route_point_menu(ui, k, i, &mut result),
            MenuTarget::Area => self.area_menu(ui, &mut result),
            MenuTarget::Object(id) => self.object_menu(ui, id, &mut result),
            MenuTarget::View(k) => self.view_menu(ui, k, &mut result),
            MenuTarget::Range(from, to) => self.range_menu(ui, from, to, lap, &mut result),
            MenuTarget::Road(at) => {
                menu_title(ui, format!("Road · at {at:.0}"));
                if ui.button("Split here").on_hover_text("Split the lap road at this spot: a node is added on the curve here (the road keeps its shape), nothing is removed and its two ends touch").clicked() {
                    result = Some(self.split_here(gx_track::roads::RoadId::Lap, at, true));
                }
                if let Some(point) = self.point_near(at)
                    && ui.button(format!("Split at the nearest point ({point})")).on_hover_text("Split the lap road at that control point: nothing is removed, its two ends touch there").clicked()
                {
                    result = Some(self.cut_at(gx_track::roads::RoadId::Lap, point));
                }
                if ui.button("Remove this span (leaves a gap)").on_hover_text("Remove the road between the two control points around this spot: the lap road gets two ends").clicked() {
                    let n = self.doc.layout.points.len();
                    let span = self.preview.markers.points.iter().rposition(|&p| p <= at).unwrap_or(0).min(n.saturating_sub(1));
                    result = Some(self.cut_road(gx_track::roads::RoadId::Lap, span));
                }
                self.goal_menu(ui, at, None, &mut result);
                self.look_menu(ui, gx_track::roads::RoadId::Lap, at, &mut result);
                ui.menu_button("Add here", |ui| {
                    for make in Make::all() {
                        let length = match make {
                            Make::Tube(_) => 400.0,
                            Make::Rails(_) => 200.0,
                            Make::Recover => 150.0,
                            _ => 120.0,
                        };
                        let from = if make == Make::Boost { at - length / 2.0 } else { at };
                        if ui.button(make.label().replace(" (middle)", "")).clicked() {
                            result = Some(self.doc.add_clip(make.clip(from, from + length, self.doc.layout.width)).map(|_| ()));
                        }
                    }
                });
                if ui.button("Add branch here").on_hover_text("A second route to the right of the road: leaves here, rejoins 600 further on").clicked() {
                    result = Some(self.doc.add_branch_at(at).map(|_| ()));
                }
                if ui.button("Put the cursor here").on_hover_text("Then Shift+click elsewhere on the road to mark a stretch").clicked() {
                    self.timeline.cursor = Some(at);
                    self.timeline.range = None;
                    result = Some(Ok(()));
                }
                if ui.add_enabled(self.doc.has_clipboard(), egui::Button::new("Paste here")).clicked() {
                    self.doc.paste_at(at);
                    result = Some(Ok(()));
                }
                let under = self.doc.items_at(at);
                if ui.add_enabled(!under.is_empty(), egui::Button::new(format!("Select what covers this spot ({})", under.len()))).clicked() {
                    self.doc.select_effects(under);
                    result = Some(Ok(()));
                }
            }
            MenuTarget::RouteRange(k, from, to) => self.route_range_menu(ui, k, from, to, lap, &mut result),
            // The lap road's menu, entry for entry; what a branch's road
            // cannot do is greyed with the reason.
            MenuTarget::Route(k, at) => {
                menu_title(ui, format!("Branch {k}'s road · at {at:.0} from the fork"));
                ui.add_enabled(false, egui::Button::new("Split at the nearest point")).on_disabled_hover_text("A branch's road is not split: move its fork or merge, or delete the branch");
                if ui.button("Open a gap here (250 long)").on_hover_text("No road for 250 units from this spot: machines must jump it. Where the two roads are apart").clicked() {
                    result = Some(self.open_route_gap(k, at, at + 250.0));
                }
                ui.menu_button("Add here", |ui| {
                    let width = self.doc.layout.branches.get(k).and_then(|b| b.width).unwrap_or(self.doc.layout.width);
                    for make in Make::all().into_iter().filter(|m| matches!(m, Make::Surface(_) | Make::Recover | Make::Boost | Make::Rails(_) | Make::Profile(_) | Make::Tube(_))) {
                        let length = if make == Make::Recover { 150.0 } else { 120.0 };
                        let from = if make == Make::Boost { at - length / 2.0 } else { at };
                        if ui.button(make.label().replace(" (middle)", "")).clicked() {
                            result = Some(self.doc.add_route_clip(k, make.clip(from.max(0.0), from.max(0.0) + length, width)).map(|_| ()));
                        }
                    }
                });
                ui.add_enabled(false, egui::Button::new("Add branch here")).on_disabled_hover_text("A branch cannot leave another branch's road");
                if ui.button("Put the cursor here").on_hover_text("Then Shift+click elsewhere on this road to mark a stretch").clicked() {
                    self.click_route_road(k, at, false);
                    result = Some(Ok(()));
                }
                if ui.add_enabled(self.doc.has_clipboard(), egui::Button::new("Paste here")).clicked() {
                    result = Some(if self.doc.paste_on_route(k, at) > 0 { Ok(()) } else { Err("nothing copied can go on a branch's road (pads, surfaces, rail stretches, profiles and tubes can)".into()) });
                }
                let under = self.route_items_on(k, at, at);
                if ui.add_enabled(!under.is_empty(), egui::Button::new(format!("Select what covers this spot ({})", under.len()))).clicked() {
                    self.doc.select_effects(under);
                    result = Some(Ok(()));
                }
                if ui.button("Select this branch").clicked() {
                    self.doc.select_effect(Some(EffectRef::Branch(k)));
                    result = Some(Ok(()));
                }
                if ui.button("Hide this branch").on_hover_text("It is kept here but left off the track (H shows it again)").clicked() {
                    self.doc.set_hidden(&[EffectRef::Branch(k)], true);
                    result = Some(Ok(()));
                }
                if ui.button("Delete this branch").clicked() {
                    self.doc.remove_items(&[EffectRef::Branch(k)]);
                    result = Some(Ok(()));
                }
            }
            MenuTarget::Item(id) => {
                let n = self.doc.selected().len();
                let name = crate::items::clip(&self.doc.layout, id).map_or("Item".to_string(), |clip| format!("{} · {:.0} – {:.0}", clip.kind_name(), clip.span().0, clip.span().1));
                menu_title(ui, if n > 1 { format!("{name} (+{} more)", n - 1) } else { name });
                let hidden = crate::items::clip(&self.doc.layout, id).is_some_and(|c| c.hidden());
                if ui.button(if hidden { "Show  (H)" } else { "Hide  (H)" }).on_hover_text("Hidden items stay on the strip but are left off the track and out of the build").clicked() {
                    let ids = self.doc.selected().to_vec();
                    self.doc.set_hidden(&ids, !hidden);
                    result = Some(Ok(()));
                }
                if let EffectRef::Branch(k) = id
                    && let Some(ground) = self.doc.layout.branches.get(k).map(|b| b.ground)
                    && ui.button(if ground { "Not solid ground" } else { "Lay as solid ground" }).on_hover_text(super::field_help("ground")).clicked()
                {
                    result = Some(self.doc.set_branch_ground(k, !ground));
                }
                if ui.button("Duplicate  (Ctrl+D)").clicked() {
                    self.doc.duplicate_selected();
                    result = Some(Ok(()));
                }
                if ui.button("Cut  (Ctrl+X)").on_hover_text("Copy the selection and remove it: Paste puts it elsewhere").clicked() {
                    self.doc.copy_selected();
                    ui.ctx().copy_text(CLIPBOARD_MARKER.into());
                    self.doc.remove_selected();
                    result = Some(Ok(()));
                }
                if ui.button("Copy  (Ctrl+C)").clicked() {
                    self.doc.copy_selected();
                    ui.ctx().copy_text(CLIPBOARD_MARKER.into());
                    result = Some(Ok(()));
                }
                if ui.add_enabled(self.doc.has_clipboard(), egui::Button::new("Paste after it  (Ctrl+V at the cursor)")).on_hover_text("The copied items, starting where this one ends").clicked() {
                    let end = crate::items::clip(&self.doc.layout, id).map_or(0.0, |clip| clip.span().1 + crate::items::offset(&self.doc.layout, id));
                    self.doc.paste_at(end);
                    result = Some(Ok(()));
                }
                // The cursor is along the lap's ruler; a route B item's
                // distances are from its fork.
                let can_split = self
                    .timeline
                    .cursor
                    .is_some_and(|c| crate::items::clip(&self.doc.layout, id).and_then(|clip| clip.split(c - crate::items::offset(&self.doc.layout, id))).is_some());
                if ui.add_enabled(can_split, egui::Button::new("Split at cursor  (Ctrl+E)")).on_hover_text("Recover strips and surface patches under the cursor").clicked()
                    && let Some(cursor) = self.timeline.cursor
                {
                    self.doc.split_selected_at(cursor);
                    result = Some(Ok(()));
                }
                if ui.button("Zoom to  (Z)").clicked() {
                    self.zoom_to_selection(lap);
                    result = Some(Ok(()));
                }
                self.kind_options(ui, id, &mut result);
                let width = self.doc.layout.width;
                ui.menu_button("Convert selection to", |ui| {
                    for make in Make::all().into_iter().filter(|m| *m != Make::Boost) {
                        if ui.button(make.label()).clicked() {
                            let n = self.doc.convert_selected(|c| (!matches!(c, Clip::Dash(_))).then(|| make.clip(c.span().0, c.span().1, width)));
                            result = Some(if n > 0 { Ok(()) } else { Err("boost pads have no stretch to convert".into()) });
                        }
                    }
                })
                .response
                .on_hover_text("Each selected strip, patch, tube or rail stretch becomes this over the same stretch of road");
                ui.separator();
                if ui.button("Delete  (Del)").clicked() {
                    self.doc.remove_selected();
                    result = Some(Ok(()));
                }
            }
        }
        // Every right-click menu leads into Texture mode (left again by an F key).
        if self.mode != super::commands::Mode::Texture {
            ui.separator();
            if ui.button("Texture mode  (F4)").on_hover_text("What the road looks like: course looks, textures and colours, stretch by stretch. F1 to F5 leave it").clicked() {
                self.set_mode(super::commands::Mode::Texture);
                result = Some(Ok(()));
            }
        }
        if let Some(result) = result {
            self.edited(result);
            ui.close();
        }
    }

    /// The marked stretch: make it into something, select what is in it,
    /// zoom to it or clear it.
    fn range_menu(&mut self, ui: &mut egui::Ui, from: f32, to: f32, lap: f32, result: &mut Option<Result<(), String>>) {
        menu_title(ui, format!("Stretch · {from:.0} – {to:.0} ({:.0} long)", to - from));
        ui.menu_button("Make this stretch", |ui| {
            for make in Make::all() {
                if ui.button(make.label()).clicked() {
                    *result = Some(self.doc.add_clip(make.clip(from, to, self.doc.layout.width)).map(|_| ()));
                }
            }
        })
        .response
        .on_hover_text("Surfaces cover the whole road width; tubes add their ramps outside the stretch");
        if ui.button("Open a gap over it").on_hover_text("No road over this stretch: machines must jump it").clicked() {
            *result = Some(self.open_gap(from, to));
        }
        if ui.button("Select items in it").clicked() {
            let full_lap = self.samples().and_then(|t| t.1.last().map(|s| s.distance)).unwrap_or(lap);
            let ids = timeline::items_in(&timeline::lap_view(&timeline::build(&self.doc.layout, full_lap)), 0..=usize::MAX, (from, to));
            self.doc.select_effects(ids);
            *result = Some(Ok(()));
        }
        if ui.button("Zoom the strip to it").clicked() {
            self.timeline.view = Some(timeline::frame((from, to), lap));
            *result = Some(Ok(()));
        }
        if ui.button("Clear the stretch").clicked() {
            self.timeline.range = None;
            *result = Some(Ok(()));
        }
    }

    /// The stretch marked on branch `k`'s road, from the 3D view: the lap
    /// stretch's menu, entry for entry (`from`..`to` from the fork).
    fn route_range_menu(&mut self, ui: &mut egui::Ui, k: usize, from: f32, to: f32, lap: f32, result: &mut Option<Result<(), String>>) {
        menu_title(ui, format!("Branch {k}'s road · stretch {from:.0} – {to:.0} ({:.0} long)", to - from));
        let width = self.doc.layout.branches.get(k).and_then(|b| b.width).unwrap_or(self.doc.layout.width);
        ui.menu_button("Make this stretch", |ui| {
            for make in Make::all().into_iter().filter(|m| matches!(m, Make::Surface(_) | Make::Recover | Make::Boost | Make::Rails(_) | Make::Profile(_) | Make::Tube(_))) {
                if ui.button(make.label()).clicked() {
                    *result = Some(self.doc.add_route_clip(k, make.clip(from, to, width)).map(|_| ()));
                }
            }
        })
        .response
        .on_hover_text("Surfaces cover the whole road width; tubes add their ramps outside the stretch");
        if ui.button("Open a gap over it").on_hover_text("No road over this stretch: machines must jump it. Where the two roads are apart").clicked() {
            *result = Some(self.open_route_gap(k, from, to));
        }
        if ui.button("Select items in it").clicked() {
            let ids = self.route_items_on(k, from, to);
            self.doc.select_effects(ids);
            *result = Some(Ok(()));
        }
        if ui.button("Zoom the strip to it").clicked() {
            if let Some(scale) = RoadScale::of(&self.doc.layout, k, self.route_length(k)) {
                let on = |d: f32| scale.on_lap(scale.fork + d);
                self.timeline.view = Some(timeline::frame((on(from), on(to)), lap));
            }
            *result = Some(Ok(()));
        }
        if ui.button("Clear the stretch").clicked() {
            self.timeline.route_range = None;
            *result = Some(Ok(()));
        }
    }

    /// Place the cursor at `d`, or with `extend` (Shift) mark the stretch
    /// from the cursor to `d`.
    pub(super) fn cursor_or_range(&mut self, d: f32, extend: bool) {
        match (extend, self.timeline.cursor) {
            (true, Some(c)) if (c - d).abs() > 1.0 => self.timeline.range = Some((c.min(d), c.max(d))),
            _ => {
                self.timeline.cursor = Some(d);
                self.timeline.range = None;
            }
        }
    }

    /// A control point's options: frame it, put the cursor there, insert
    /// after, delete, bank presets.
    fn point_menu(&mut self, ui: &mut egui::Ui, i: usize, result: &mut Option<Result<(), String>>) {
        let Some(point) = self.doc.layout.points.get(i).copied() else { return };
        let d = self.preview.markers.points.get(i).copied();
        let start = self.doc.layout.start;
        menu_title(ui, format!("Point {i}{}{}", if i == start { " · start line" } else { "" }, d.map_or(String::new(), |d| format!(" · lap {d:.0}"))));
        if self.end_of(gx_track::roads::RoadId::Lap, i).is_some() && ui.button("Close road").on_hover_text("Join the lap road's two ends with a new stretch").clicked() {
            *result = Some(self.doc.close_road(gx_track::roads::RoadId::Lap));
        }
        if self.end_of(gx_track::roads::RoadId::Lap, i).is_some() && ui.button("Connect to the nearest end").on_hover_text("A generated road from this end to the nearest other end, leaving and arriving along the roads' headings").clicked() {
            self.doc.select_point(Some(i));
            *result = Some(self.connect_end());
        }
        if self.end_of(gx_track::roads::RoadId::Lap, i).is_none() && ui.button("Split here").on_hover_text("Split the lap road at this point: nothing is removed, both sides keep the point and the ends touch").clicked() {
            *result = Some(self.cut_at(gx_track::roads::RoadId::Lap, i));
        }
        self.goal_menu(ui, d.unwrap_or(0.0), Some(i), result);
        if ui.button("Frame in 3D  (double-click)").clicked() {
            self.frame_point_in_3d(i);
            *result = Some(Ok(()));
        }
        if let Some(d) = d
            && ui.button("Put the cursor here").clicked()
        {
            self.timeline.cursor = Some(d);
            *result = Some(Ok(()));
        }
        if ui.button("Add node after").on_hover_text("A new node halfway to the next one, on the road as it is: the road keeps its shape").clicked() {
            *result = Some(self.add_node(gx_track::roads::RoadId::Lap, i));
        }
        ui.menu_button(format!("Bank ({:.0}°)", point.bank), |ui| {
            for bank in [-180.0, -90.0, -45.0, -30.0, -15.0, 0.0, 15.0, 30.0, 45.0, 90.0, 180.0, 360.0] {
                let label = match bank {
                    0.0 => "level".to_string(),
                    180.0 | -180.0 => format!("{bank:+.0}° upside down"),
                    360.0 => "+360° full roll".to_string(),
                    _ => format!("{bank:+.0}°"),
                };
                if ui.selectable_label(point.bank == bank, label).clicked() {
                    *result = Some(self.doc.set_bank(i, bank));
                }
            }
        })
        .response
        .on_hover_text("Positive = right edge down (the inside of a right-hand turn)");
        if i != start {
            ui.separator();
            if ui.button("Delete point").clicked() {
                *result = Some(self.doc.delete(i));
            }
        }
    }

    /// A node of branch `k`'s route B: the lap node's menu, entry for
    /// entry (what a branch's node cannot do is greyed with the reason).
    fn route_point_menu(&mut self, ui: &mut egui::Ui, k: usize, i: usize, result: &mut Option<Result<(), String>>) {
        let Some(point) = self.doc.layout.branches.get(k).and_then(|b| b.points.get(i)).copied() else { return };
        let count = self.doc.layout.branches[k].points.len();
        let at = [point.x, point.y, point.z];
        // How far along the branch's road the node is (the road's nearest centre).
        let along = crate::branch_edit::live_routes(&self.preview.routes, &self.doc.layout).find(|route| route.k == k).and_then(|route| {
            let apart = |s: &gx_track::generate::RoadSample| (0..3).map(|n| (s.centre[n] - at[n]).powi(2)).sum::<f32>();
            route.samples.iter().min_by(|a, b| apart(a).total_cmp(&apart(b))).map(|s| s.distance)
        });
        menu_title(ui, format!("Branch {k}'s road · node {}{}", i + 1, along.map_or(String::new(), |d| format!(" · {d:.0} from the fork"))));
        ui.add_enabled(false, egui::Button::new("Split here")).on_disabled_hover_text("A branch's road is not split: move its fork or merge, or delete the branch");
        if ui.button("Frame in 3D").clicked() {
            let r = 150.0;
            self.camera = crate::camera::Camera::framing([at[0] - r, at[1] - r, at[2] - r], [at[0] + r, at[1] + r, at[2] + r]);
            self.free_camera = false;
            *result = Some(Ok(()));
        }
        if let Some(d) = along
            && ui.button("Put the cursor here").clicked()
        {
            self.click_route_road(k, d, false);
            self.doc.select_route_point(k, i);
            *result = Some(Ok(()));
        }
        if ui.button("Add node after").on_hover_text("A new node halfway to the next one (or to the merge), on the road as it is").clicked() {
            *result = Some(self.add_route_node(k, i));
        }
        ui.menu_button(format!("Bank ({:.0}°)", point.bank), |ui| {
            for bank in [-180.0, -90.0, -45.0, -30.0, -15.0, 0.0, 15.0, 30.0, 45.0, 90.0, 180.0, 360.0] {
                let label = match bank {
                    0.0 => "level".to_string(),
                    180.0 | -180.0 => format!("{bank:+.0}° upside down"),
                    360.0 => "+360° full roll".to_string(),
                    _ => format!("{bank:+.0}°"),
                };
                if ui.selectable_label(point.bank == bank, label).clicked() {
                    *result = Some(self.doc.set_route_bank(k, i, bank));
                }
            }
        })
        .response
        .on_hover_text("Positive = right edge down (the inside of a right-hand turn)");
        ui.separator();
        if ui.add_enabled(count > 1, egui::Button::new("Delete point")).on_disabled_hover_text("A branch's road keeps at least one node").clicked() {
            *result = Some(self.doc.delete_route_point(k, i));
        }
    }

    /// Point the 3D camera at control point `i`.
    pub(super) fn frame_point_in_3d(&mut self, i: usize) {
        if let Some(p) = self.doc.layout.points.get(i) {
            let r = 150.0;
            self.camera = crate::camera::Camera::framing([p.x - r, p.y - r, p.z - r], [p.x + r, p.y + r, p.z + r]);
            self.free_camera = false;
            self.doc.select_point(Some(i));
        }
    }

    /// The primary item's kind choices (shape, surface, rails, recover side).
    fn kind_options(&mut self, ui: &mut egui::Ui, id: EffectRef, result: &mut Option<Result<(), String>>) {
        match id {
            EffectRef::Section(k) => {
                let Some(section) = self.doc.layout.sections.get(k).cloned() else { return };
                let radius = section.shape.radius().unwrap_or(60.0);
                ui.menu_button("Shape", |ui| {
                    for shape in Shape::choices(radius) {
                        let current = section.shape.name() == shape.name();
                        if ui.selectable_label(current, shape.name()).clicked() && !current {
                            let transition = section.transition.max(150.0);
                            *result = Some(self.doc.set_section(k, ShapeSection { transition, ..section.clone() }.reshaped(shape)));
                        }
                    }
                });
            }
            EffectRef::Surface(k) => {
                let Some(patch) = self.doc.layout.effects.surfaces.get(k).cloned() else { return };
                ui.menu_button("Surface", |ui| {
                    for (layer, name) in crate::layout_doc::SURFACE_KINDS {
                        if ui.selectable_label(patch.layer == layer, name).clicked() && patch.layer != layer {
                            self.timeline.surface = layer;
                            *result = Some(self.doc.set_surface(k, SurfacePatch { layer, ..patch.clone() }));
                        }
                    }
                });
            }
            EffectRef::Rail(k) => {
                let Some(stretch) = self.doc.layout.rails.get(k).copied() else { return };
                ui.menu_button("Rails", |ui| {
                    for rails in [Rails::None, Rails::Left, Rails::Right] {
                        if ui.selectable_label(stretch.rails == rails, timeline::rails_label(rails)).clicked() && stretch.rails != rails {
                            *result = Some(self.doc.set_rail(k, RailSection { rails, ..stretch }));
                        }
                    }
                });
            }
            EffectRef::Recover(k) => {
                let Some(strip) = self.doc.layout.effects.recover.get(k).cloned() else { return };
                ui.menu_button("Side", |ui| {
                    for side in [Side::Both, Side::Left, Side::Right] {
                        let current = strip.lateral.is_none() && strip.side == side;
                        if ui.selectable_label(current, format!("{side:?}")).clicked() && !current {
                            *result = Some(self.doc.set_recover(k, RecoverStrip { side, lateral: None, ..strip.clone() }));
                        }
                    }
                });
            }
            EffectRef::Profile(k) => {
                let Some(profile) = self.doc.layout.profiles.get(k).copied() else { return };
                ui.menu_button("Profile", |ui| {
                    for (kind, name) in ProfileKind::ALL {
                        if ui.selectable_label(profile.kind == kind, name).clicked() && profile.kind != kind {
                            *result = Some(self.doc.set_profile(k, ProfileSection { kind, ..profile }));
                        }
                    }
                });
            }
            EffectRef::RouteSurface(..) => {
                let Some(Clip::Surface(patch)) = crate::items::clip(&self.doc.layout, id) else { return };
                ui.menu_button("Surface", |ui| {
                    for (layer, name) in crate::layout_doc::SURFACE_KINDS {
                        if ui.selectable_label(patch.layer == layer, name).clicked() && patch.layer != layer {
                            self.timeline.surface = layer;
                            *result = Some(self.doc.set_item(id, Clip::Surface(SurfacePatch { layer, ..patch.clone() })));
                        }
                    }
                });
            }
            EffectRef::RouteRecover(..) => {
                let Some(Clip::Recover(strip)) = crate::items::clip(&self.doc.layout, id) else { return };
                ui.menu_button("Side", |ui| {
                    for side in [Side::Both, Side::Left, Side::Right] {
                        let current = strip.lateral.is_none() && strip.side == side;
                        if ui.selectable_label(current, format!("{side:?}")).clicked() && !current {
                            *result = Some(self.doc.set_item(id, Clip::Recover(RecoverStrip { side, lateral: None, ..strip.clone() })));
                        }
                    }
                });
            }
            EffectRef::RouteSection(..) => {
                let Some(Clip::Section(section)) = crate::items::clip(&self.doc.layout, id) else { return };
                let radius = section.shape.radius().unwrap_or(40.0);
                ui.menu_button("Shape", |ui| {
                    for shape in Shape::choices(radius) {
                        let current = section.shape.name() == shape.name();
                        if ui.selectable_label(current, shape.name()).clicked() && !current {
                            let transition = section.transition.max(100.0);
                            *result = Some(self.doc.set_item(id, Clip::Section(ShapeSection { transition, ..section.clone() }.reshaped(shape))));
                        }
                    }
                });
            }
            EffectRef::RouteProfile(..) => {
                let Some(Clip::Profile(profile)) = crate::items::clip(&self.doc.layout, id) else { return };
                ui.menu_button("Profile", |ui| {
                    for (kind, name) in ProfileKind::ALL {
                        if ui.selectable_label(profile.kind == kind, name).clicked() && profile.kind != kind {
                            *result = Some(self.doc.set_item(id, Clip::Profile(ProfileSection { kind, ..profile })));
                        }
                    }
                });
            }
            EffectRef::RouteRail(..) => {
                let Some(Clip::Rail(stretch)) = crate::items::clip(&self.doc.layout, id) else { return };
                ui.menu_button("Rails", |ui| {
                    for rails in [Rails::None, Rails::Left, Rails::Right] {
                        if ui.selectable_label(stretch.rails == rails, timeline::rails_label(rails)).clicked() && stretch.rails != rails {
                            *result = Some(self.doc.set_item(id, Clip::Rail(RailSection { rails, ..stretch })));
                        }
                    }
                });
            }
            EffectRef::Dash(_) | EffectRef::Branch(_) | EffectRef::RouteDash(..) => {}
        }
    }

    /// F: point the 3D camera at the road under the selection.
    pub(crate) fn frame_selection_in_3d(&mut self) {
        let Some(track) = self.samples() else { return };
        let mut bounds: Option<([f32; 3], [f32; 3])> = None;
        for &id in self.doc.selected() {
            // What is on a branch's road is measured along that road.
            let samples = match id.branch() {
                None => &track.1,
                Some(k) => match super::live_routes(&self.preview.routes, &self.doc.layout).find(|r| r.k == k) {
                    Some(route) => &route.samples,
                    None => continue,
                },
            };
            let Some((from, to)) = crate::items::clip(&self.doc.layout, id).map(|c| c.span()) else { continue };
            for sample in samples.iter().filter(|s| s.distance >= from - 50.0 && s.distance <= to + 50.0) {
                for side in [-1.0, 1.0] {
                    let r = sample.half_width * side;
                    let p = [0, 1, 2].map(|k| sample.centre[k] + sample.right[k] * r);
                    bounds = Some(match bounds {
                        None => (p, p),
                        Some((lo, hi)) => ([0, 1, 2].map(|k| lo[k].min(p[k])), [0, 1, 2].map(|k| hi[k].max(p[k]))),
                    });
                }
            }
        }
        if let Some((lo, hi)) = bounds {
            self.camera = crate::camera::Camera::framing(lo, hi);
            self.free_camera = false;
        }
    }

    fn zoom_to_selection(&mut self, lap: f32) {
        let spans: Vec<(f32, f32)> = self.doc.selected().iter().filter_map(|&id| self.strip_span(id)).collect();
        let extent = spans.into_iter().reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)));
        self.timeline.view = extent.map(|extent| timeline::frame(extent, lap));
    }

    /// Editing keys while the pointer is over the strip (Delete, too) or
    /// the 3D view (not Delete: the view deletes points and effects itself).
    fn timeline_keys(&mut self, ctx: &egui::Context, over_timeline: bool, lap: f32, axis: &Axis) {
        let over_view = ctx.pointer_hover_pos().zip(self.view_rect).is_some_and(|(p, r)| r.contains(p));
        if !(over_timeline || over_view) || ctx.wants_keyboard_input() {
            return;
        }
        let (events, m) = ctx.input(|i| (i.events.clone(), i.modifiers));
        let pressed = |key: egui::Key| {
            events.iter().any(|e| matches!(e, egui::Event::Key { key: k, pressed: true, .. } if *k == key))
        };
        let at = if self.timeline.route.is_some() { self.timeline.route_cursor } else { self.timeline.cursor };
        for event in &events {
            match event {
                egui::Event::Copy => {
                    if self.doc.copy_selected() > 0 {
                        ctx.copy_text(CLIPBOARD_MARKER.into());
                    }
                }
                egui::Event::Cut => {
                    if self.doc.copy_selected() > 0 {
                        ctx.copy_text(CLIPBOARD_MARKER.into());
                        self.doc.remove_selected();
                    }
                }
                egui::Event::Paste(_) => {
                    let pointer = ctx.pointer_hover_pos().filter(|_| over_timeline).map(|p| axis.distance(p.x));
                    self.doc.paste_at(at.or(pointer).unwrap_or(0.0));
                }
                _ => {}
            }
        }
        let view = timeline::clamp_view(self.timeline.view.unwrap_or((0.0, lap)), lap);
        let centre = at.filter(|c| (view.0..=view.1).contains(c)).unwrap_or((view.0 + view.1) / 2.0);
        if over_timeline && (ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Delete)) || pressed(egui::Key::Backspace)) {
            if let Some(point) = self.doc.selection() {
                let result = self.doc.delete(point);
                self.edited(result);
            } else {
                self.doc.remove_selected();
            }
        }
        if pressed(egui::Key::Escape) {
            self.doc.select_effect(None);
        }
        if m.command && pressed(egui::Key::E)
            && let Some(cursor) = at
            && self.doc.split_selected_at(cursor) == 0
        {
            self.status = "nothing selected under the cursor splits (recover strips and surfaces do)".into();
        }
        // Over the 3D view Ctrl+digits save camera bookmarks.
        if over_timeline && m.command && pressed(egui::Key::Num4) {
            self.timeline.snap = !self.timeline.snap;
            self.status = format!("lap strip: snap {}", if self.timeline.snap { "on" } else { "off (Ctrl+4)" });
        }
        if !m.command && pressed(egui::Key::Z) {
            if self.doc.selected().is_empty() {
                self.timeline.view = None;
            } else {
                self.zoom_to_selection(lap);
            }
        }
        if !m.command && (pressed(egui::Key::Plus) || pressed(egui::Key::Equals)) {
            self.set_strip_view(timeline::zoom_about(view, lap, centre, 1.0 / 1.5), lap);
        }
        if !m.command && pressed(egui::Key::Minus) {
            self.set_strip_view(timeline::zoom_about(view, lap, centre, 1.5), lap);
        }
        if !m.command && pressed(egui::Key::F) {
            self.frame_selection_in_3d();
        }
        let step = if m.shift { axis.tick_step() } else { axis.grid() };
        if pressed(egui::Key::ArrowLeft) {
            self.doc.nudge_selected(-step, lap);
        }
        if pressed(egui::Key::ArrowRight) {
            self.doc.nudge_selected(step, lap);
        }
    }
}
