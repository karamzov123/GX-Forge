//! The lap timeline's drawing and input, Ableton-style: a ruler that zooms
//! and scrolls, lanes with activators, double-click to add, click / Ctrl /
//! Shift / marquee selection, group drags with snapping, and the usual
//! editing keys. The pure model is `crate::timeline`.

use super::{RowMap, TrackTab};
use crate::items::Clip;
use crate::layout_doc::EffectRef;
use crate::timeline::{self, LaneKind};
use eframe::egui;
use gx_track::generate::{Branch, DashPlate, ProfileKind, ProfileSection, RailSection, Rails, RecoverStrip, Shape, ShapeSection, Side, SurfacePatch};
use gx_track::layout::Layout;

const TOP: f32 = 20.0;
/// The strip under the ruler with the control points and checkpoint nodes.
const POINTS: f32 = 18.0;
/// How near (px) the pointer must be to pick a point marker.
const POINT_PICK: f32 = 7.0;
const LANE: f32 = 24.0;
pub(super) const GUTTER: f32 = 96.0;
/// Width of a lane's activator (eye) at the left of the gutter.
const EYE: f32 = 20.0;
/// Put on the system clipboard by Copy so that Ctrl+V reaches the editor
/// (egui only reports a paste when the system clipboard holds text).
const CLIPBOARD_MARKER: &str = "gx-forge timeline items";

pub(in crate::track_tab) const SHORTCUTS: &str = "Double-click a lane: add · Click: select · Ctrl+click: add to / take from selection · \
Shift+click: select the block between · Drag empty space: scroll · Ctrl+drag: box select (Shift+drag: add a box) · Drag items: move (all selected) · Drag edges: resize · \
Alt while dragging: no snap · Right-click: item menu\n\
Delete: remove · H: hide/show · Ctrl+D: duplicate · Ctrl+C / Ctrl+X / Ctrl+V: copy / cut / paste at the cursor · \
Ctrl+E: split at the cursor · ←/→: nudge (Shift: a tick) · Ctrl+A: select all · Esc: select none\n\
Ctrl+wheel or +/−: zoom · Wheel: scroll · Drag the ruler: down/up zooms, sideways scrolls · Click the ruler: place the cursor · \
Shift+click the ruler (or the road in 3D): mark a stretch from the cursor; right-click it to make it a surface, tube, recover strip or rail change\n\
Route A / B1 / B2 … (header): flip between the lap and each branch's route B. A route B view shows that route's own lanes on the lap's ruler: the lit band from its fork to its merge is route B (it is longer than the lap stretch it replaces); items go only there, and rails and profiles only where the two roads are apart\n\
Points strip (under the ruler): ◆ control points (click selects, double-click frames in 3D, right-click for options), ticks are the game's checkpoint nodes\n\
Z: zoom to selection (or the whole lap) · F: frame the selection in 3D · Ctrl+4: snap on/off · Ctrl+Z / Ctrl+Shift+Z: undo / redo";

/// Timeline state kept between frames.
pub(super) struct TimelineState {
    /// Visible lap span; `None` = the whole lap.
    pub view: Option<(f32, f32)>,
    pub drag: Option<TimelineDrag>,
    pub menu: Option<MenuTarget>,
    /// The insert cursor (click the ruler or an empty lane): where paste and
    /// split act. Shown in the 3D view too.
    pub cursor: Option<f32>,
    /// A marked stretch of road (Shift+click the ruler or the road in 3D
    /// after placing the cursor); its right-click menu turns it into a
    /// surface, a tube, a recover strip or a rail change.
    pub range: Option<(f32, f32)>,
    pub snap: bool,
    /// Surface layer a double-click on the Surfaces lane adds.
    pub surface: usize,
    /// The route shown: `None` = route A (the lap), `Some(k)` = branch
    /// `k`'s route B, a view of its own measured from the fork.
    pub route: Option<usize>,
    /// The other view's `view`, `cursor` and `range`, swapped in while the
    /// panel shows a route B (each view keeps its own).
    pub route_state: RouteState,
    /// While the panel runs on a route B view: its branch, that branch's
    /// fork (the lap distance its items are drawn from) and route B's
    /// length. The view is on the lap's ruler: route B is the band from the
    /// fork to the fork plus its length; the rest is greyed out.
    pub active: Option<(usize, f32, f32)>,
    /// The shown route B's last previewed length: kept while an edit's
    /// preview is still on its way, so the view does not flicker.
    pub route_length: Option<f32>,
    /// A route picked in the header, shown from the next frame.
    pub flip: Option<Option<usize>>,
    /// Zoom a newly shown route B view to its band.
    pub frame_route: bool,
}

type RouteState = (Option<(f32, f32)>, Option<f32>, Option<(f32, f32)>);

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
            route_state: (None, None, None),
            active: None,
            route_length: None,
            flip: None,
            frame_route: false,
        }
    }
}

pub(super) enum TimelineDrag {
    /// `grip` of `id` grabbed at lap distance `grab`, applied to `start`;
    /// `group` moves the whole selection.
    Item { id: EffectRef, grip: timeline::Grip, grab: f32, start: Box<Layout>, group: bool },
    /// Box selection from `from`, added to `base`.
    Marquee { from: egui::Pos2, to: egui::Pos2, base: Vec<EffectRef> },
    /// Ruler drag from `press` with the view and pointer distance then.
    Ruler { press: egui::Pos2, view: (f32, f32), anchor: f32 },
    /// A drag on empty lane space (or a middle-drag): scroll the view from `view`.
    Pan { press: egui::Pos2, view: (f32, f32) },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum MenuTarget {
    Item(EffectRef),
    Empty { kind: LaneKind, at: f32 },
    /// A control point's marker in the points strip.
    Point(usize),
    /// The marked stretch of road.
    Range(f32, f32),
    /// A spot on the road in the 3D view.
    Road(f32),
    /// A spot on branch `.0`'s route B in the 3D view, `.1` along it from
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

fn route_is_none<T>(active: &Option<T>) -> bool {
    active.is_none()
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
                Clip::Section(ShapeSection { from, to, shape, transition, hidden: false })
            }
            Make::Recover => Clip::Recover(RecoverStrip { from, to, side: Side::Both, width: None, lateral: None, hidden: false }),
            Make::Rails(rails) => Clip::Rail(RailSection { from: from.max(1.0), to, rails, hidden: false }),
            Make::Profile(kind) => Clip::Profile(profile_clip(kind, from.max(1.0), to)),
            Make::Boost => Clip::Dash(DashPlate { at: (from + to) / 2.0, lateral: 0.0, length: 20.0, width: 20.0, hidden: false }),
        }
    }
}

/// What double-clicking a lane adds at lap distance `at`.
pub(super) fn default_clip(kind: LaneKind, at: f32, surface: usize) -> Clip {
    match kind.pad() {
        LaneKind::RouteBoost | LaneKind::RouteRecover | LaneKind::RouteSurface | LaneKind::RouteRails | LaneKind::RouteProfiles | LaneKind::RouteShape => unreachable!("pad() maps route lanes to lap lanes"),
        LaneKind::Shape => Clip::Section(ShapeSection { from: at, to: at + 400.0, shape: Shape::Pipe { radius: 60.0 }, transition: 150.0, hidden: false }),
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
        LaneKind::Branches => Clip::Branch(Box::new(Branch { from: at.max(50.0), to: at.max(50.0) + 600.0, points: Vec::new(), width: None, hidden: false, style: Default::default(), effects: Default::default(), rails: Vec::new(), profiles: Vec::new(), sections: Vec::new(), gaps: Vec::new(), paint: Vec::new() })),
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

fn lane_default_name(kind: LaneKind, surface: usize) -> String {
    if kind.on_route() {
        return format!("{} on route B", lane_default_name(kind.pad(), surface));
    }
    match kind {
        LaneKind::RouteBoost | LaneKind::RouteRecover | LaneKind::RouteSurface | LaneKind::RouteRails | LaneKind::RouteProfiles | LaneKind::RouteShape => unreachable!("handled above"),
        LaneKind::Shape => "pipe section".into(),
        LaneKind::Boost => "boost pad".into(),
        LaneKind::Recover => "recover strip".into(),
        LaneKind::Surface => crate::layout_doc::surface_name(surface).unwrap_or("surface").into(),
        LaneKind::Rails => "no-rails stretch".into(),
        LaneKind::Profiles => "bowl profile".into(),
        LaneKind::Branches => "branch".into(),
    }
}

impl TrackTab {
    /// Add the default item of lane `kind` at lap distance `at`.
    pub(super) fn add_default(&mut self, kind: LaneKind, at: f32) -> Result<(), String> {
        if kind == LaneKind::Branches {
            return self.doc.add_branch_at(at).map(|_| ());
        }
        if kind.on_route() {
            // In a route B view `at` is already along that route; otherwise
            // the pad goes to the branch forking last before `at`.
            let (k, d) = match self.timeline.active {
                Some((k, fork, length)) => {
                    // Only inside route B's band; rail and profile
                    // stretches only where the two roads are apart.
                    let d = at - fork;
                    let apart = super::live_routes(&self.preview.routes, &self.doc.layout).find(|r| r.k == k).and_then(|r| r.apart);
                    let (from, to) = timeline::route_zone(kind, length, apart);
                    if !(from..=to).contains(&d) {
                        return Err(if (0.0..=length).contains(&d) {
                            "rails, profiles and tubes on route B go where the two roads are apart (the lit part of the lane)".into()
                        } else {
                            "that is off route B: add between its fork and its merge (the lit band)".into()
                        });
                    }
                    (k, d)
                }
                None => timeline::route_spot(&self.doc.layout, &self.route_lengths(), at)?,
            };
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

    /// The route B views there are: each visible branch with a previewed
    /// route B, as (branch, fork, length).
    pub(super) fn route_views(&self) -> Vec<(usize, f32, f32)> {
        self.route_lengths().into_iter().filter_map(|(k, length)| Some((k, self.doc.layout.branches.get(k)?.from, length))).collect()
    }

    /// Show route A (`None`) or branch `k`'s route B in the timeline.
    pub(super) fn show_route(&mut self, route: Option<usize>) {
        if self.timeline.route != route {
            self.timeline.route = route;
            // Each route B view starts whole; route A keeps its own state.
            self.timeline.route_state = (None, None, None);
            self.timeline.route_length = None;
            self.timeline.frame_route = route.is_some();
            self.timeline.drag = None;
            // A lane's own menu belongs to the view that is leaving; a menu
            // opened in the 3D view (a node, a pad, a road) stays: its click
            // is often what flipped the route.
            if matches!(self.timeline.menu, Some(MenuTarget::Empty { .. } | MenuTarget::Range(..))) {
                self.timeline.menu = None;
            }
        }
    }

    /// The model of the view shown: the lap (route A), or the active route B.
    fn view_model(&self, lap: f32) -> timeline::Timeline {
        let lengths = self.route_lengths();
        let full = timeline::build_with(&self.doc.layout, lap, &lengths);
        match self.timeline.active {
            Some((k, _, length)) => timeline::route_view(&full, &self.doc.layout, k, length),
            None => timeline::lap_view(&full),
        }
    }

    /// The timeline: route A (the lap) by default, or one branch's route B
    /// as a view of its own, with its own zoom, cursor and marked stretch.
    pub(super) fn timeline_panel(&mut self, ui: &mut egui::Ui) {
        if self.doc.layout.open {
            return self.cut_lap_timeline(ui);
        }
        self.lens = None;
        self.lap_timeline(ui);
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
        let Some(mut view) = self.lens.take() else { return };
        let mut close = false;
        ui.horizontal(|ui| {
            ui.strong("Lap road open").on_hover_text("Shown as it is raced: the lap road from the start line, the roads chained to it, a gap wherever two road ends are apart. Pads, tubes, rails and profiles are edited as on a closed lap and stay on their own road; the roads themselves are edited in the 3D view");
            close = ui.add_enabled(self.doc.layout.points.len() >= 3, egui::Button::new("Close road").small()).on_hover_text("Join the lap road's two ends with a new stretch").clicked();
            if let Some(reason) = &view.refused {
                ui.colored_label(egui::Color32::from_rgb(255, 150, 60), reason);
            }
        });
        // The timeline's ruler, markers and routes are the raced lap's.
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
        self.lap_timeline(ui);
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
        if close {
            let result = self.doc.close_road(gx_track::roads::RoadId::Lap);
            self.edited(result);
        }
    }

    /// A closed lap's timeline (or a cut lap's raced lap, see above).
    fn lap_timeline(&mut self, ui: &mut egui::Ui) {
        let views = self.route_views();
        if let Some(route) = self.timeline.flip.take() {
            self.show_route(route);
        }
        // The branch went or is hidden: back to route A.
        if self.timeline.route.is_some_and(|k| self.doc.layout.branches.get(k).is_none_or(|b| b.hidden)) {
            self.show_route(None);
        }
        self.timeline.active = self.timeline.route.and_then(|k| {
            let length = views.iter().find(|v| v.0 == k).map(|v| v.2).or(self.timeline.route_length)?;
            self.timeline.route_length = Some(length);
            Some((k, self.doc.layout.branches.get(k)?.from, length))
        });
        if self.timeline.active.is_none() {
            // Route A, or a route B not previewed yet (shown once it is).
            return self.timeline_body(ui, &views);
        }
        if std::mem::take(&mut self.timeline.frame_route)
            && let (Some((_, fork, length)), Some(lap)) = (self.timeline.active, self.samples().and_then(|t| t.1.last().map(|s| s.distance)))
        {
            self.timeline.route_state.0 = Some(timeline::frame((fork, fork + length), lap));
        }
        let swap = |t: &mut TimelineState| {
            std::mem::swap(&mut t.view, &mut t.route_state.0);
            std::mem::swap(&mut t.cursor, &mut t.route_state.1);
            std::mem::swap(&mut t.range, &mut t.route_state.2);
        };
        swap(&mut self.timeline);
        self.timeline_body(ui, &views);
        swap(&mut self.timeline);
        self.timeline.active = None;
    }

    /// A header, then a ruler and one row per lane of the view shown.
    fn timeline_body(&mut self, ui: &mut egui::Ui, views: &[(usize, f32, f32)]) {
        let ctx = ui.ctx().clone();
        let open = self.timeline_open(&ctx);
        let full_lap = self.samples().and_then(|t| t.1.last().map(|s| s.distance)).filter(|lap| *lap > 0.0);
        let active = self.timeline.active;
        // Both views are on the lap's ruler.
        let lap = full_lap;
        let view = lap.map(|lap| timeline::clamp_view(self.timeline.view.unwrap_or((0.0, lap)), lap));
        let mut flip = None;
        ui.horizontal(|ui| {
            if ui.button(if open { "Hide timeline" } else { "Show timeline" }).on_hover_text("Show or hide the lap timeline").clicked() {
                self.set_timeline_open(&ctx, !open);
            }
            if !views.is_empty() {
                ui.label("Route").on_hover_text("Flip between the lap (A) and each branch's route B; each has its own timeline");
                if ui.selectable_label(active.is_none(), "A").on_hover_text("Route A: the lap").clicked() {
                    flip = Some(None);
                }
                for &(k, fork, length) in views {
                    let hint = format!("Route B of branch {k}: leaves the lap at {fork:.0}, {length:.0} long");
                    if ui.selectable_label(active.map(|a| a.0) == Some(k), format!("B{}", k + 1)).on_hover_text(hint).clicked() {
                        flip = Some(Some(k));
                    }
                }
                ui.separator();
            }
            ui.label(match (active, lap) {
                (Some((k, fork, length)), Some(_)) => format!("route B of branch {k} · {length:.0} long from its fork at lap {fork:.0}"),
                (_, Some(lap)) => format!("lap {lap:.0}"),
                _ => "no lap yet".to_string(),
            });
            let (true, Some(lap), Some(view)) = (open, lap, view) else { return };
            ui.separator();
            ui.checkbox(&mut self.timeline.snap, "Snap").on_hover_text("Snap drags and adds to the grid (Ctrl+4); hold Alt to drag freely");
            if ui.small_button("−").on_hover_text("Zoom out (−)").clicked() {
                self.timeline.view = Some(timeline::zoom_about(view, lap, (view.0 + view.1) / 2.0, 1.5));
            }
            if ui.small_button("+").on_hover_text("Zoom in (+)").clicked() {
                self.timeline.view = Some(timeline::zoom_about(view, lap, (view.0 + view.1) / 2.0, 1.0 / 1.5));
            }
            if ui.small_button("Fit").on_hover_text("Show the whole lap").clicked() {
                self.timeline.view = None;
            }
            ui.weak(format!("{:.0} – {:.0}", view.0, view.1));
            if let Some(cursor) = self.timeline.cursor {
                ui.separator();
                ui.label(format!("cursor {cursor:.0}"));
            }
            let n = self.doc.selected().len();
            if n > 0 {
                ui.separator();
                ui.label(format!("{n} selected"));
            }
            ui.separator();
            ui.weak("shortcuts (?)").on_hover_text(SHORTCUTS);
        });
        if let Some(route) = flip {
            // Applied by the next frame's panel (this one is mid-swap).
            self.timeline.flip = Some(route);
            ctx.request_repaint();
        }
        let (true, Some(lap), Some(view), Some(full_lap)) = (open, lap, view, full_lap) else {
            self.timeline_geometry = None;
            self.timeline.drag = None;
            return;
        };
        let route_lengths = self.route_lengths();
        let t = self.view_model(full_lap);
        let rows: Vec<(usize, usize)> = timeline::rows(&t).collect();
        let (response, painter) =
            ui.allocate_painter(egui::vec2(ui.available_width(), TOP + POINTS + LANE * rows.len() as f32 + 4.0), egui::Sense::click_and_drag());
        let rect = response.rect;
        let axis = timeline::Axis { lap, view, x0: rect.left() + GUTTER, width: (rect.width() - GUTTER - 10.0).max(1.0) };
        let map = RowMap { top: rect.top() + TOP + POINTS, height: LANE };
        let band = (rect.top() + TOP)..=map.top;
        let markers = self.preview.markers.clone();
        // Branch (route B) nodes, shown on the lap's strip between their fork
        // and merge, evenly spaced in order.
        let route_marks: Vec<(usize, usize, f32)> = if self.timeline.active.is_none() {
            self.doc.layout.branches.iter().enumerate().flat_map(|(k, branch)| {
                let n = branch.points.len() as f32;
                (0..branch.points.len()).map(move |i| (k, i, branch.from + (branch.to - branch.from) * (i as f32 + 1.0) / (n + 1.0)))
            }).collect()
        } else {
            Vec::new()
        };
        let route_point_at = |pos: egui::Pos2| -> Option<(usize, usize)> {
            if !band.contains(&pos.y) || pos.x < axis.x0 {
                return None;
            }
            route_marks.iter().map(|&(k, i, d)| ((k, i), (axis.x(d) - pos.x).abs())).filter(|&(_, dx)| dx <= POINT_PICK).min_by(|a, b| a.1.total_cmp(&b.1)).map(|(at, _)| at)
        };
        let point_at = |pos: egui::Pos2| -> Option<usize> {
            if !band.contains(&pos.y) || pos.x < axis.x0 {
                return None;
            }
            markers
                .points
                .iter()
                .enumerate()
                .map(|(i, &d)| (i, (axis.x(d) - pos.x).abs()))
                .filter(|&(_, dx)| dx <= POINT_PICK)
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(i, _)| i)
        };
        self.timeline_geometry = Some((axis, map));
        let row_at = |y: f32| -> Option<usize> {
            let row = ((y - map.top) / LANE).floor();
            (row >= 0.0 && (row as usize) < rows.len()).then_some(row as usize)
        };
        let kind_of = |row: usize| rows.get(row).map(|&(p, l)| t.paths[p].lanes[l].kind);
        let lane_ids = |row: usize| -> Vec<EffectRef> { rows.get(row).map_or(Vec::new(), |&(p, l)| t.paths[p].lanes[l].items.iter().map(|i| i.id).collect()) };
        let hit_at = |pos: egui::Pos2| -> Option<(EffectRef, timeline::Grip)> {
            if pos.x < axis.x0 {
                return None;
            }
            let (p, l) = *rows.get(row_at(pos.y)?)?;
            // Topmost drawn (last) item first.
            t.paths[p].lanes[l].items.iter().rev().find_map(|item| timeline::hit(&axis, item, pos.x).map(|grip| (item.id, grip)))
        };
        let modifiers = ui.input(|i| i.modifiers);
        let grid = (self.timeline.snap && !modifiers.alt).then(|| axis.grid());
        let snapped = |d: f32| grid.map_or(d, |g| timeline::snap(d, g).clamp(0.0, lap));

        // Wheel: Ctrl zooms about the pointer, otherwise scrolls.
        if let Some(pos) = response.hover_pos() {
            let (zoom, scroll) = ui.input(|i| (i.zoom_delta(), i.smooth_scroll_delta));
            if zoom != 1.0 {
                self.timeline.view = Some(timeline::zoom_about(view, lap, axis.distance(pos.x), 1.0 / zoom));
            } else if scroll.x != 0.0 || scroll.y != 0.0 {
                self.timeline.view = Some(timeline::pan(view, lap, -(scroll.x + scroll.y) * axis.per_px()));
            }
        }

        // Press: grab an item, start a box, or grab the ruler.
        let middle = response.drag_started_by(egui::PointerButton::Middle);
        if response.drag_started()
            && let Some(press) = ui.input(|i| i.pointer.press_origin()).or(response.interact_pointer_pos())
        {
            let empty = press.y >= map.top && press.x >= axis.x0 && hit_at(press).is_none();
            let boxing = modifiers.command || modifiers.shift;
            if middle || (empty && !boxing) {
                self.timeline.drag = Some(TimelineDrag::Pan { press, view });
            } else if press.y < map.top {
                if press.x >= axis.x0 {
                    self.timeline.drag = Some(TimelineDrag::Ruler { press, view, anchor: axis.distance(press.x) });
                }
            } else if let Some((id, grip)) = hit_at(press) {
                if !self.doc.is_selected(id) {
                    if modifiers.command || modifiers.shift {
                        self.doc.extend_selection(vec![id]);
                    } else {
                        self.doc.select_effect(Some(id));
                    }
                }
                let group = grip == timeline::Grip::Body && self.doc.selected().len() > 1;
                self.doc.begin_gesture();
                self.timeline.drag =
                    Some(TimelineDrag::Item { id, grip, grab: axis.distance(press.x), start: Box::new(self.doc.layout.clone()), group });
            } else if press.x >= axis.x0 {
                // Ctrl+drag: a new box; Shift(+Ctrl)+drag: add a box.
                let additive = modifiers.shift;
                let base = if additive { self.doc.selected().to_vec() } else { Vec::new() };
                if !additive {
                    self.doc.select_effect(None);
                }
                self.timeline.drag = Some(TimelineDrag::Marquee { from: press, to: press, base });
            }
        }
        if response.dragged()
            && let Some(pos) = response.interact_pointer_pos()
        {
            let mut result = None;
            match &mut self.timeline.drag {
                Some(TimelineDrag::Item { id, grip, grab, start, group }) => {
                    let now = timeline::snapped(start, *id, *grip, *grab, axis.distance(pos.x), grid);
                    result = Some(if *group {
                        self.doc.move_selected_live(start, now - *grab, lap)
                    } else {
                        // A route B pad stays inside its route B (once previewed).
                        let length = match id.branch() {
                            Some(k) => route_lengths.iter().find(|r| r.0 == k).map_or(1.0e7, |r| r.1),
                            None => lap,
                        };
                        match timeline::dragged(start, *id, *grip, *grab, now, length) {
                            Some(timeline::Edit::Item(id, clip)) => self.doc.set_item_live(id, clip),
                            Some(timeline::Edit::Dash(k, plate)) => self.doc.set_dash_live(k, plate),
                            Some(timeline::Edit::Recover(k, strip)) => self.doc.set_recover_live(k, strip),
                            Some(timeline::Edit::Section(k, section)) => self.doc.set_section_live(k, section),
                            Some(timeline::Edit::Surface(k, patch)) => self.doc.set_surface_live(k, patch),
                            Some(timeline::Edit::Rail(k, stretch)) => self.doc.set_rail_live(k, stretch),
                            Some(timeline::Edit::Profile(k, profile)) => self.doc.set_profile_live(k, profile),
                            Some(timeline::Edit::Branch(k, branch)) => self.doc.set_branch_live(k, branch),
                            None => Ok(()),
                        }
                    });
                }
                Some(TimelineDrag::Marquee { from, to, base }) => {
                    *to = pos;
                    let top = row_at(from.y.min(pos.y).max(map.top)).unwrap_or(0);
                    let bottom = row_at(from.y.max(pos.y)).unwrap_or(rows.len().saturating_sub(1));
                    let mut ids = base.clone();
                    ids.extend(timeline::items_in(&t, top..=bottom, (axis.distance(from.x), axis.distance(pos.x))));
                    self.doc.select_effects(ids);
                }
                Some(TimelineDrag::Pan { press, view }) => {
                    self.timeline.view = Some(timeline::pan(*view, lap, -(pos.x - press.x) * axis.per_px()));
                }
                Some(TimelineDrag::Ruler { press, view, anchor }) => {
                    // Ableton: drag down to zoom in, sideways to scroll.
                    let zoomed = timeline::zoom_about(*view, lap, *anchor, (-(pos.y - press.y) * 0.01).exp());
                    let per_px = (zoomed.1 - zoomed.0) / axis.width;
                    self.timeline.view = Some(timeline::pan(zoomed, lap, -(pos.x - press.x) * per_px));
                }
                None => {}
            }
            if let Some(result) = result {
                self.edited(result);
            }
        }
        if response.drag_stopped() {
            if matches!(self.timeline.drag, Some(TimelineDrag::Item { .. })) {
                self.doc.end_gesture();
            }
            self.timeline.drag = None;
        }

        // Clicks: select, place the cursor, lane activators.
        if response.clicked()
            && let Some(pos) = response.interact_pointer_pos()
        {
            if let Some(point) = point_at(pos) {
                self.doc.select_point(Some(point));
            } else if let Some((k, i)) = route_point_at(pos) {
                self.doc.select_route_point(k, i);
            } else if pos.y < map.top {
                if pos.x >= axis.x0 {
                    self.cursor_or_range(snapped(axis.distance(pos.x)), modifiers.shift);
                }
            } else if pos.x < axis.x0 {
                if let Some(row) = row_at(pos.y) {
                    let ids = lane_ids(row);
                    if pos.x < rect.left() + EYE {
                        let all_hidden = ids.iter().all(|&id| crate::items::clip(&self.doc.layout, id).is_some_and(|c| c.hidden()));
                        self.doc.set_hidden(&ids, !all_hidden);
                    } else if modifiers.command || modifiers.shift {
                        self.doc.extend_selection(ids);
                    } else {
                        self.doc.select_effects(ids);
                    }
                }
            } else if let Some((id, _)) = hit_at(pos) {
                if modifiers.command {
                    self.doc.toggle_effect(id);
                } else if modifiers.shift {
                    let anchor = self.doc.effect().unwrap_or(id);
                    self.doc.extend_selection(timeline::range(&t, anchor, id));
                    self.doc.extend_selection(vec![id]);
                } else {
                    self.doc.select_effect(Some(id));
                }
            } else {
                if !(modifiers.command || modifiers.shift) {
                    self.doc.select_effect(None);
                }
                self.timeline.cursor = Some(snapped(axis.distance(pos.x)));
            }
        }
        if response.double_clicked()
            && let Some(point) = response.interact_pointer_pos().and_then(point_at)
        {
            self.frame_point_in_3d(point);
        }
        if response.double_clicked()
            && let Some(pos) = response.interact_pointer_pos()
            && pos.y >= map.top
            && pos.x >= axis.x0
            && hit_at(pos).is_none()
            && let Some(kind) = row_at(pos.y).and_then(kind_of)
        {
            let result = self.add_default(kind, snapped(axis.distance(pos.x)));
            self.edited(result);
        }
        if response.secondary_clicked() {
            self.timeline.menu = response.interact_pointer_pos().and_then(|pos| {
                if let Some(point) = point_at(pos) {
                    self.doc.select_point(Some(point));
                    return Some(MenuTarget::Point(point));
                }
                if pos.y < map.top {
                    let d = axis.distance(pos.x);
                    return self.timeline.range.filter(|r| (r.0..=r.1).contains(&d)).map(|r| MenuTarget::Range(r.0, r.1));
                }
                if let Some((id, _)) = hit_at(pos) {
                    if !self.doc.is_selected(id) {
                        self.doc.select_effect(Some(id));
                    }
                    return Some(MenuTarget::Item(id));
                }
                let kind = (pos.x >= axis.x0).then(|| row_at(pos.y).and_then(kind_of)).flatten()?;
                Some(MenuTarget::Empty { kind, at: snapped(axis.distance(pos.x)) })
            });
        }
        response.context_menu(|ui| self.timeline_menu(ui, lap));
        self.timeline_keys(&ctx, response.hovered(), lap, &axis);

        // Draw.
        let view = timeline::clamp_view(self.timeline.view.unwrap_or((0.0, lap)), lap);
        let axis = timeline::Axis { view, ..axis };
        let hovered = response.hover_pos().and_then(hit_at);
        // Hover is shared with the 3D view both ways.
        self.view3d.timeline_hover = hovered.map(|h| h.0);
        let hovered_in_3d = match self.hover {
            Some(super::Hover::Effect(id)) => Some(id),
            _ => None,
        };
        let lanes_clip = egui::Rect::from_min_max(egui::pos2(axis.x0, rect.top()), rect.max);
        let lanes = painter.with_clip_rect(lanes_clip);
        painter.rect_filled(rect, 0.0, egui::Color32::from_rgb(24, 26, 32));
        painter.rect_filled(egui::Rect::from_min_max(rect.min, egui::pos2(rect.right(), map.top)), 0.0, egui::Color32::from_rgb(34, 37, 45));
        painter.rect_filled(
            egui::Rect::from_min_max(egui::pos2(rect.left(), map.top), egui::pos2(axis.x0 - 2.0, rect.bottom())),
            0.0,
            egui::Color32::from_rgb(30, 32, 40),
        );
        painter.rect_filled(
            egui::Rect::from_min_max(egui::pos2(rect.left(), rect.top() + TOP), egui::pos2(rect.right(), map.top)),
            0.0,
            egui::Color32::from_rgb(28, 30, 38),
        );
        painter.text(egui::pos2(rect.left() + 4.0, rect.top() + TOP + POINTS / 2.0), egui::Align2::LEFT_CENTER, "Points", egui::FontId::proportional(12.0), egui::Color32::from_gray(170));
        // Grid, ticks and labels over the visible span.
        let (step, fine) = (axis.tick_step(), axis.grid());
        let mut d = (view.0 / fine).floor() * fine;
        while d <= view.1 {
            let x = axis.x(d);
            let major = (d / step - (d / step).round()).abs() < 1e-3;
            let color = if major { egui::Color32::from_gray(52) } else { egui::Color32::from_gray(36) };
            lanes.line_segment([egui::pos2(x, if major { rect.top() + 12.0 } else { map.top }), egui::pos2(x, rect.bottom())], egui::Stroke::new(1.0_f32, color));
            if major {
                lanes.text(egui::pos2(x + 2.0, rect.top() + 1.0), egui::Align2::LEFT_TOP, format!("{d:.0}"), egui::FontId::proportional(11.0), egui::Color32::from_gray(160));
            }
            d += fine;
        }
        // Thin grey lines between the ruler and each row.
        for row in 0..=rows.len() {
            let y = map.top + LANE * row as f32;
            painter.hline(rect.left()..=rect.right(), y, egui::Stroke::new(1.0_f32, egui::Color32::from_gray(62)));
        }
        let start = axis.x(0.0);
        lanes.line_segment([egui::pos2(start, rect.top()), egui::pos2(start, rect.bottom())], egui::Stroke::new(2.0_f32, egui::Color32::from_rgb(90, 230, 120)));
        let mut tip = None;
        for (row, &(p, l)) in rows.iter().enumerate() {
            let (path, lane) = (&t.paths[p], &t.paths[p].lanes[l]);
            let y = map.y(row);
            // Gutter: activator and name.
            let all_hidden = !lane.items.is_empty() && lane.items.iter().all(|i| i.hidden);
            let eye = egui::pos2(rect.left() + EYE / 2.0 + 2.0, y);
            if all_hidden {
                painter.circle_stroke(eye, 5.0, egui::Stroke::new(1.5_f32, egui::Color32::from_gray(120)));
            } else {
                painter.circle_filled(eye, 5.0, egui::Color32::from_rgb(235, 200, 70));
            }
            let name = if p == 0 { lane.name.to_string() } else { format!("{} · {}", path.name, lane.name) };
            // A route B view: the lane is lit where items may go (route B's
            // band; for rails and profiles the part where the roads are
            // apart) and greyed out elsewhere.
            if let Some((k, fork, length)) = active {
                let apart = super::live_routes(&self.preview.routes, &self.doc.layout).find(|r| r.k == k).and_then(|r| r.apart);
                let (from, to) = timeline::route_zone(lane.kind, length, apart);
                let rows = (y - LANE / 2.0 + 1.0)..=(y + LANE / 2.0 - 1.0);
                let (x0, x1) = (axis.x(fork + from), axis.x(fork + to));
                let grey = egui::Color32::from_rgba_unmultiplied(8, 9, 12, 190);
                lanes.rect_filled(egui::Rect::from_x_y_ranges(axis.x0..=x0, rows.clone()), 0.0, grey);
                lanes.rect_filled(egui::Rect::from_x_y_ranges(x1..=rect.right(), rows.clone()), 0.0, grey);
                lanes.rect_filled(egui::Rect::from_x_y_ranges(x0..=x1, rows), 0.0, egui::Color32::from_rgba_unmultiplied(255, 150, 60, 22));
            }
            let name_color = if all_hidden { egui::Color32::from_gray(120) } else { egui::Color32::from_gray(210) };
            painter.text(egui::pos2(rect.left() + EYE + 4.0, y), egui::Align2::LEFT_CENTER, name, egui::FontId::proportional(12.0), name_color);
            for item in &lane.items {
                let base = if item.error.is_some() { egui::Color32::from_rgb(230, 60, 60) } else { self.item_colour(lane.kind, item.id) };
                let color = if item.hidden { egui::Color32::from_gray(70) } else { base };
                let (a, b) = timeline::item_px(&axis, item);
                if b < axis.x0 || a > rect.right() {
                    continue;
                }
                let body = egui::Rect::from_x_y_ranges(a..=b, (y - 8.0)..=(y + 8.0));
                if let Some((r0, r1)) = item.ramps {
                    let ramp = |from: f32, to: f32| egui::Rect::from_x_y_ranges(from.min(to)..=to.max(from), (y - 5.0)..=(y + 5.0));
                    lanes.rect_filled(ramp(axis.x(r0), a), 2.0, color.gamma_multiply(0.45));
                    lanes.rect_filled(ramp(b, axis.x(r1)), 2.0, color.gamma_multiply(0.45));
                }
                lanes.rect_filled(body, 3.0, color);
                if item.hidden {
                    lanes.rect_stroke(body, 3.0, egui::Stroke::new(1.0_f32, base.gamma_multiply(0.6)), egui::StrokeKind::Inside);
                }
                if b - a > 44.0 && !item.label.is_empty() {
                    let text = if item.hidden { egui::Color32::from_gray(150) } else { egui::Color32::BLACK };
                    lanes.text(body.center(), egui::Align2::CENTER_CENTER, &item.label, egui::FontId::proportional(11.0), text);
                }
                if self.doc.is_selected(item.id) {
                    let width = if self.doc.effect() == Some(item.id) { 2.0_f32 } else { 1.5 };
                    lanes.rect_stroke(body.expand(1.0), 3.0, egui::Stroke::new(width, egui::Color32::WHITE), egui::StrokeKind::Outside);
                } else if hovered.map(|h| h.0) == Some(item.id) || hovered_in_3d == Some(item.id) {
                    lanes.rect_stroke(body.expand(1.0), 3.0, egui::Stroke::new(1.0_f32, egui::Color32::from_gray(220)), egui::StrokeKind::Outside);
                }
                if hovered.map(|h| h.0) == Some(item.id) {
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
        }
        // A route B view: where route B is along the lap's ruler.
        if let Some((_, fork, length)) = active {
            let orange = egui::Color32::from_rgb(255, 150, 60);
            let (x0, x1) = (axis.x(fork), axis.x(fork + length));
            lanes.rect_filled(egui::Rect::from_x_y_ranges(x0..=x1, (rect.top() + TOP - 4.0)..=(rect.top() + TOP)), 0.0, orange);
            for (x, label, align) in [(x0, "fork", egui::Align2::LEFT_TOP), (x1, "merge", egui::Align2::RIGHT_TOP)] {
                lanes.line_segment([egui::pos2(x, rect.top()), egui::pos2(x, rect.bottom())], egui::Stroke::new(1.5_f32, orange));
                let at = egui::pos2(if label == "fork" { x + 3.0 } else { x - 3.0 }, rect.top() + TOP + 2.0);
                lanes.text(at, align, label, egui::FontId::proportional(10.0), orange);
            }
        }
        // Checkpoint nodes (ticks) and control points (diamonds).
        let band_mid = rect.top() + TOP + POINTS / 2.0;
        for &d in &markers.nodes {
            let x = axis.x(d);
            lanes.line_segment([egui::pos2(x, map.top - 5.0), egui::pos2(x, map.top - 1.0)], egui::Stroke::new(1.0_f32, egui::Color32::from_gray(110)));
        }
        let hovered_point = response.hover_pos().and_then(point_at);
        let spacing = markers.points.windows(2).map(|w| axis.x(w[1]) - axis.x(w[0])).fold(f32::INFINITY, f32::min);
        for (i, &d) in markers.points.iter().enumerate() {
            let x = axis.x(d);
            let selected = self.doc.selection() == Some(i);
            let r = if selected { 6.5 } else { 5.0 };
            let fill = match (selected, i) {
                (true, _) => egui::Color32::from_rgb(255, 210, 60),
                (false, 0) => egui::Color32::from_rgb(90, 230, 120),
                _ => egui::Color32::from_gray(230),
            };
            let diamond = vec![egui::pos2(x, band_mid - r), egui::pos2(x + r, band_mid), egui::pos2(x, band_mid + r), egui::pos2(x - r, band_mid)];
            let stroke = if hovered_point == Some(i) { egui::Stroke::new(1.5_f32, egui::Color32::WHITE) } else { egui::Stroke::NONE };
            lanes.add(egui::Shape::convex_polygon(diamond, fill, stroke));
            if spacing > 30.0 || selected || hovered_point == Some(i) {
                lanes.text(egui::pos2(x + r + 2.0, band_mid), egui::Align2::LEFT_CENTER, format!("{i}"), egui::FontId::proportional(10.0), egui::Color32::from_gray(190));
            }
        }
        // Branch nodes: smaller, in the branch's orange, under the lap's.
        let picked_route = self.doc.route_point();
        let hovered_route = response.hover_pos().filter(|&pos| point_at(pos).is_none()).and_then(route_point_at);
        for &(k, i, d) in &route_marks {
            let (x, y) = (axis.x(d), band_mid + 3.0);
            let selected = picked_route == Some((k, i));
            let r = if selected { 5.5 } else { 4.0 };
            let fill = if selected { egui::Color32::from_rgb(255, 210, 60) } else { egui::Color32::from_rgb(255, 150, 60) };
            let diamond = vec![egui::pos2(x, y - r), egui::pos2(x + r, y), egui::pos2(x, y + r), egui::pos2(x - r, y)];
            let stroke = if hovered_route == Some((k, i)) { egui::Stroke::new(1.5_f32, egui::Color32::WHITE) } else { egui::Stroke::NONE };
            lanes.add(egui::Shape::convex_polygon(diamond, fill, stroke));
        }
        if let Some((k, i)) = hovered_route {
            tip = Some(format!("branch {k} · route B node {} — click selects it (drag it in 3D; e adds a node after it)", i + 1));
        } else if let Some(i) = hovered_point
            && let (Some(&d), Some(p)) = (markers.points.get(i), self.doc.layout.points.get(i))
        {
            tip = Some(format!(
                "point {i}{} · lap {d:.0} · bank {:.0}° — click selects, double-click frames in 3D, right-click for options",
                if i == 0 { " (start line)" } else { "" },
                p.bank
            ));
        } else if let Some(pos) = response.hover_pos().filter(|p| band.contains(&p.y) && p.x >= axis.x0)
            && let Some((k, &d)) = markers.nodes.iter().enumerate().min_by(|a, b| (axis.x(*a.1) - pos.x).abs().total_cmp(&(axis.x(*b.1) - pos.x).abs()))
            && (axis.x(d) - pos.x).abs() <= 3.0
        {
            tip = Some(format!("checkpoint node {k} of {} · lap {d:.0}", markers.nodes.len()));
        }
        // The marked stretch.
        if let Some((from, to)) = self.timeline.range {
            let r = egui::Rect::from_x_y_ranges(axis.x(from)..=axis.x(to), rect.top()..=rect.bottom());
            lanes.rect_filled(r, 0.0, egui::Color32::from_rgba_unmultiplied(80, 200, 255, 22));
            lanes.rect_filled(egui::Rect::from_x_y_ranges(r.x_range(), rect.top()..=(rect.top() + TOP)), 0.0, egui::Color32::from_rgba_unmultiplied(80, 200, 255, 90));
        }
        // Cursor, pointer readout and the box being dragged.
        if let Some(cursor) = self.timeline.cursor {
            let x = axis.x(cursor);
            let orange = egui::Color32::from_rgb(255, 160, 40);
            lanes.line_segment([egui::pos2(x, rect.top()), egui::pos2(x, rect.bottom())], egui::Stroke::new(1.5_f32, orange));
            lanes.add(egui::Shape::convex_polygon(
                vec![egui::pos2(x - 5.0, rect.top()), egui::pos2(x + 5.0, rect.top()), egui::pos2(x, rect.top() + 7.0)],
                orange,
                egui::Stroke::NONE,
            ));
        }
        if let Some(pos) = response.hover_pos().filter(|p| p.x >= axis.x0) {
            painter.text(
                egui::pos2(rect.left() + 4.0, rect.top() + 2.0),
                egui::Align2::LEFT_TOP,
                format!("{:.0}", snapped(axis.distance(pos.x))),
                egui::FontId::monospace(11.0),
                egui::Color32::from_gray(200),
            );
        }
        if let Some(TimelineDrag::Marquee { from, to, .. }) = &self.timeline.drag {
            let r = egui::Rect::from_two_pos(*from, *to);
            lanes.rect_filled(r, 0.0, egui::Color32::from_rgba_unmultiplied(120, 170, 255, 30));
            lanes.rect_stroke(r, 0.0, egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(120, 170, 255)), egui::StrokeKind::Inside);
        }
        match &self.timeline.drag {
            Some(TimelineDrag::Item { .. }) => ctx.set_cursor_icon(egui::CursorIcon::Grabbing),
            Some(TimelineDrag::Ruler { .. }) => ctx.set_cursor_icon(egui::CursorIcon::ResizeVertical),
            Some(TimelineDrag::Pan { .. }) => ctx.set_cursor_icon(egui::CursorIcon::AllScroll),
            _ => {
                if let Some((_, grip)) = hovered {
                    ctx.set_cursor_icon(if grip == timeline::Grip::Body { egui::CursorIcon::Grab } else { egui::CursorIcon::ResizeHorizontal });
                } else if hovered_point.is_some() {
                    ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                } else if response.hover_pos().is_some_and(|p| p.y < map.top && p.x >= axis.x0) {
                    ctx.set_cursor_icon(egui::CursorIcon::ResizeVertical);
                }
            }
        }
        if let Some(tip) = tip {
            response.on_hover_text(tip);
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
                Some(Shape::Cylinder { .. }) => egui::Color32::from_rgb(255, 170, 90),
                Some(Shape::Tunnel { .. }) => egui::Color32::from_rgb(170, 140, 255),
                _ => egui::Color32::from_rgb(90, 170, 255),
            },
            (LaneKind::Shape, EffectRef::Section(k)) => match self.doc.layout.sections.get(k).map(|s| s.shape) {
                Some(Shape::Cylinder { .. }) => egui::Color32::from_rgb(255, 170, 90),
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

    /// The right-click menu: an item's actions, or add/paste on an empty lane.
    pub(super) fn timeline_menu(&mut self, ui: &mut egui::Ui, lap: f32) {
        let Some(target) = self.timeline.menu else { return };
        let mut result: Option<Result<(), String>> = None;
        // Menus are as wide as their longest entry: no squeezed, wrapped labels.
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
        match target {
            MenuTarget::Empty { kind, at } => {
                menu_title(ui, format!("Lane · at {at:.0}"));
                if ui.button(format!("Add {} here", lane_default_name(kind, self.timeline.surface))).on_hover_text("Double-click the lane does this too").clicked() {
                    result = Some(self.add_default(kind, at));
                }
                if kind == LaneKind::Surface {
                    ui.horizontal(|ui| {
                        ui.weak("adds:");
                        for (layer, name) in crate::layout_doc::SURFACE_KINDS {
                            ui.selectable_value(&mut self.timeline.surface, layer, name);
                        }
                    });
                }
                if ui.add_enabled(self.doc.has_clipboard(), egui::Button::new("Paste here")).on_hover_text("Ctrl+V pastes at the cursor").clicked() {
                    // (Only the timeline opens this menu: `at` is in its view.)
                    self.doc.paste_at(at);
                    result = Some(Ok(()));
                }
            }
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
            }
            MenuTarget::Item(id) => {
                let n = self.doc.selected().len();
                let name = crate::items::clip(&self.doc.layout, id).map_or("Item".to_string(), |clip| format!("{} · {:.0} – {:.0}", clip.kind_name(), clip.span().0, clip.span().1));
                menu_title(ui, if n > 1 { format!("{name} (+{} more)", n - 1) } else { name });
                let hidden = crate::items::clip(&self.doc.layout, id).is_some_and(|c| c.hidden());
                if ui.button(if hidden { "Show  (H)" } else { "Hide  (H)" }).on_hover_text("Hidden items stay in the timeline but are left off the track and out of the build").clicked() {
                    let ids = self.doc.selected().to_vec();
                    self.doc.set_hidden(&ids, !hidden);
                    result = Some(Ok(()));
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
            if ui.button("Texture mode  (F6)").on_hover_text("Designs: how roads are drawn — their meshes, textures and where each is used. F1 to F5 leave it").clicked() {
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
            // A stretch of a route B makes pads on that route.
            let route = self.timeline.active;
            for make in Make::all().into_iter().filter(|m| route.is_none() || matches!(m, Make::Surface(_) | Make::Recover | Make::Boost | Make::Rails(_) | Make::Profile(_) | Make::Tube(_))) {
                if ui.button(make.label()).clicked() {
                    *result = Some(match route {
                        // Along route B from its fork, inside its band.
                        Some((k, fork, length)) if from >= fork && to <= fork + length => {
                            self.doc.add_route_clip(k, make.clip(from - fork, to - fork, self.doc.layout.width)).map(|_| ())
                        }
                        Some(_) => Err("that stretch runs off route B: mark it inside the lit band".into()),
                        None => self.doc.add_clip(make.clip(from, to, self.doc.layout.width)).map(|_| ()),
                    });
                }
            }
        })
        .response
        .on_hover_text("Surfaces cover the whole road width; tubes add their ramps outside the stretch");
        if route_is_none(&self.timeline.active) && ui.button("Open a gap over it").on_hover_text("No road over this stretch: machines must jump it").clicked() {
            *result = Some(self.open_gap(from, to));
        }
        if ui.button("Select items in it").clicked() {
            let full_lap = self.samples().and_then(|t| t.1.last().map(|s| s.distance)).unwrap_or(lap);
            let ids = timeline::items_in(&self.view_model(full_lap), 0..=usize::MAX, (from, to));
            self.doc.select_effects(ids);
            *result = Some(Ok(()));
        }
        if ui.button("Zoom timeline to it").clicked() {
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
        if ui.button("Zoom timeline to it").clicked() {
            let fork = self.doc.layout.branches.get(k).map_or(0.0, |b| b.from);
            self.show_route(Some(k));
            self.timeline.route_state.0 = Some(timeline::frame((fork + from, fork + to), lap));
            self.timeline.frame_route = false;
            *result = Some(Ok(()));
        }
        if ui.button("Clear the stretch").clicked() {
            self.timeline.route_state.2 = None;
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
    fn frame_point_in_3d(&mut self, i: usize) {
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
                let Some(section) = self.doc.layout.sections.get(k).copied() else { return };
                let radius = section.shape.radius().unwrap_or(60.0);
                let options = [
                    ("Pipe", Shape::Pipe { radius }),
                    ("Cylinder", Shape::Cylinder { radius }),
                    ("Tunnel", Shape::Tunnel { radius: gx_track::generate::TUNNEL_RADIUS, flat: gx_track::generate::TUNNEL_FLAT }),
                ];
                ui.menu_button("Shape", |ui| {
                    for (name, shape) in options {
                        let current = std::mem::discriminant(&section.shape) == std::mem::discriminant(&shape);
                        if ui.selectable_label(current, name).clicked() && !current {
                            let transition = if matches!(shape, Shape::Tunnel { .. }) { 0.0 } else { section.transition.max(150.0) };
                            *result = Some(self.doc.set_section(k, ShapeSection { shape, transition, ..section }));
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
                let options = [
                    ("Pipe", Shape::Pipe { radius }),
                    ("Cylinder", Shape::Cylinder { radius }),
                    ("Tunnel", Shape::Tunnel { radius: gx_track::generate::TUNNEL_RADIUS, flat: gx_track::generate::TUNNEL_FLAT }),
                ];
                ui.menu_button("Shape", |ui| {
                    for (name, shape) in options {
                        let current = std::mem::discriminant(&section.shape) == std::mem::discriminant(&shape);
                        if ui.selectable_label(current, name).clicked() && !current {
                            let transition = if matches!(shape, Shape::Tunnel { .. }) { 0.0 } else { section.transition.max(100.0) };
                            *result = Some(self.doc.set_item(id, Clip::Section(ShapeSection { shape, transition, ..section })));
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
        let (Some((from, to)), Some(track)) = (crate::items::extent_on_lap(&self.doc.layout, self.doc.selected()), self.samples()) else { return };
        let mut bounds: Option<([f32; 3], [f32; 3])> = None;
        for sample in track.1.iter().filter(|s| s.distance >= from - 50.0 && s.distance <= to + 50.0) {
            for side in [-1.0, 1.0] {
                let r = sample.half_width * side;
                let p = [0, 1, 2].map(|k| sample.centre[k] + sample.right[k] * r);
                bounds = Some(match bounds {
                    None => (p, p),
                    Some((lo, hi)) => ([0, 1, 2].map(|k| lo[k].min(p[k])), [0, 1, 2].map(|k| hi[k].max(p[k]))),
                });
            }
        }
        if let Some((lo, hi)) = bounds {
            self.camera = crate::camera::Camera::framing(lo, hi);
            self.free_camera = false;
        }
    }

    fn zoom_to_selection(&mut self, lap: f32) {
        self.timeline.view = crate::items::extent_on_lap(&self.doc.layout, self.doc.selected()).map(|extent| timeline::frame(extent, lap));
    }

    /// Editing keys while the pointer is over the timeline (Delete, too) or
    /// the 3D view (not Delete: the view deletes points and effects itself).
    fn timeline_keys(&mut self, ctx: &egui::Context, over_timeline: bool, lap: f32, axis: &timeline::Axis) {
        let over_view = ctx.pointer_hover_pos().zip(self.view_rect).is_some_and(|(p, r)| r.contains(p));
        if !(over_timeline || over_view) || ctx.wants_keyboard_input() {
            return;
        }
        let (events, m) = ctx.input(|i| (i.events.clone(), i.modifiers));
        let pressed = |key: egui::Key| {
            events.iter().any(|e| matches!(e, egui::Event::Key { key: k, pressed: true, .. } if *k == key))
        };
        let at = self.timeline.cursor;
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
        }
        if !m.command && pressed(egui::Key::Z) {
            if self.doc.selected().is_empty() {
                self.timeline.view = None;
            } else {
                self.zoom_to_selection(lap);
            }
        }
        if !m.command && (pressed(egui::Key::Plus) || pressed(egui::Key::Equals)) {
            self.timeline.view = Some(timeline::zoom_about(view, lap, centre, 1.0 / 1.5));
        }
        if !m.command && pressed(egui::Key::Minus) {
            self.timeline.view = Some(timeline::zoom_about(view, lap, centre, 1.5));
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
