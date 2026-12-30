//! The track being edited: a `Layout` with selection, guards and undo.
//! Every change goes through here; nothing else mutates the layout.

use gx_track::generate::{Branch, DashPlate, RoutePoint, MAX_PROFILE_HEIGHT, MIN_SECTION, ProfileSection, RailSection, Rails, RecoverStrip, Shape, ShapeSection, Side, SurfacePatch};
use gx_track::layout::{Layout, LayoutPoint, PlacedModel, Scenery, SplineKind, TextureRef};
use gx_track::roads::{End, RoadId};
use crate::objects::{self, Asset, ObjectId};

use crate::branch_edit::PointRef;
use crate::items::{self, Clip};

const UNDO_LIMIT: usize = 200;

/// A dash plate, recover strip or tube section, by index in the layout's
/// lists: what the 3D view, the timeline and the side panel select.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EffectRef {
    Dash(usize),
    Recover(usize),
    Section(usize),
    /// A jump, ice, dirt or damage patch (`Effects::surfaces`).
    Surface(usize),
    /// A road stretch with one or no rails (`Layout::rails`).
    Rail(usize),
    /// A road stretch with a raised cross-section (`Layout::profiles`).
    Profile(usize),
    /// A second route that leaves the road and rejoins it (`Layout::branches`).
    Branch(usize),
    /// A boost pad on route B of branch `.0` (`Branch::effects`, item `.1`),
    /// placed by distance along route B from the fork.
    RouteDash(usize, usize),
    /// A recover strip on route B of branch `.0`.
    RouteRecover(usize, usize),
    /// A surface patch on route B of branch `.0`.
    RouteSurface(usize, usize),
    /// A stretch of route B of branch `.0` with fewer rails (`Branch::rails`).
    RouteRail(usize, usize),
    /// A stretch of route B of branch `.0` with a raised cross-section
    /// (`Branch::profiles`).
    RouteProfile(usize, usize),
    /// A tube section of route B of branch `.0` (`Branch::sections`).
    RouteSection(usize, usize),
}

/// The surface layers the editor places, with their names (raced in the
/// surface lab: working notes "2026-09-24-m5-surface-layer-survey").
pub const SURFACE_KINDS: [(usize, &str); 4] = [
    (gx_formats::coli_layout::SURFACE_JUMP, "jump"),
    (gx_formats::coli_layout::SURFACE_SLIP, "ice"),
    (gx_formats::coli_layout::SURFACE_DIRT, "dirt"),
    (gx_formats::coli_layout::SURFACE_DAMAGE, "damage"),
];

/// A short account of what changed from `before` to `after`.
pub fn describe(before: &Layout, after: &Layout) -> String {
    let mut parts = Vec::new();
    let (a, b) = (&before.points, &after.points);
    // Roads cut, closed, joined, added or removed (their points only moved
    // between roads).
    let total = |l: &Layout| l.points.len() + l.roads.iter().map(|r| r.points.len()).sum::<usize>();
    let roads_changed = before.open != after.open || before.roads.len() != after.roads.len() || before.roads.iter().zip(&after.roads).any(|(x, y)| x.closed != y.closed);
    if roads_changed {
        use std::cmp::Ordering::*;
        parts.push(
            match (before.roads.len().cmp(&after.roads.len()), total(before).cmp(&total(after))) {
                (Equal, _) if before.open != after.open => if after.open { "split the lap road" } else { "closed the lap road" },
                (Equal, _) => if after.roads.iter().zip(&before.roads).any(|(y, x)| y.closed && !x.closed) { "closed a road" } else { "split a road" },
                (Less, Equal) => "split a road in two",
                (Less, _) => "added a road",
                (Greater, Greater) if total(before) - total(after) > 1 => "removed a road",
                (Greater, _) => "joined two roads",
            }
            .to_string(),
        );
    } else if before.roads != after.roads {
        let hidden = before.roads.iter().zip(&after.roads).any(|(x, y)| x.hidden != y.hidden);
        let ground = before.roads.iter().zip(&after.roads).any(|(x, y)| x.ground != y.ground);
        let moves = before.roads.iter().zip(&after.roads).any(|(x, y)| x.motion != y.motion);
        parts.push(if ground { "changed a road to or from solid ground" } else if hidden { "hid or showed a road" } else if moves { "changed how a road moves" } else { "changed a road" }.to_string());
    }
    let goal_road = |l: &Layout| l.roads.iter().position(|r| r.goal);
    if (&before.goal, goal_road(before)) != (&after.goal, goal_road(after)) && before.points == after.points {
        parts.retain(|part| part != "changed a road");
        parts.push(if after.goal.is_none() && goal_road(after).is_none() { "put the goal back at the start line" } else { "moved the goal" }.to_string());
        return parts.join(", ");
    }
    if before.open == after.open && before.points.len() == after.points.len() && a.first() != b.first() && a.iter().zip(b).all(|(x, y)| x != y) && before.course.is_none() {
        return "moved the start line".into();
    }
    if roads_changed {
        // Item distances are re-measured from the start line by the cut or
        // the close: not a change of the items.
        return parts.join(", ");
    }
    if a.len() != b.len() {
        parts.push(if b.len() > a.len() { "added a point".to_string() } else { "deleted a point".to_string() });
    } else {
        let changed: Vec<usize> = (0..a.len()).filter(|&i| a[i] != b[i]).collect();
        let banked = changed.iter().all(|&i| (a[i].x, a[i].y, a[i].z) == (b[i].x, b[i].y, b[i].z));
        match (changed.as_slice(), banked) {
            ([], _) => {}
            ([i], true) => parts.push(format!("banked point {i}")),
            ([i], false) => parts.push(format!("moved point {i}")),
            (many, _) => parts.push(format!("changed {} points", many.len())),
        }
    }
    for kind in [
        items::ItemKind::Section,
        items::ItemKind::Rail,
        items::ItemKind::Profile,
        items::ItemKind::Branch,
        items::ItemKind::Dash,
        items::ItemKind::Recover,
        items::ItemKind::Surface,
        items::ItemKind::RouteDash,
        items::ItemKind::RouteRecover,
        items::ItemKind::RouteSurface,
        items::ItemKind::RouteRail,
        items::ItemKind::RouteProfile,
        items::ItemKind::RouteSection,
    ] {
        let name = match kind {
            items::ItemKind::Section => "tube section",
            items::ItemKind::Rail => "rail stretch",
            items::ItemKind::Profile => "road profile",
            items::ItemKind::Branch => "branch",
            items::ItemKind::Dash => "boost pad",
            items::ItemKind::Recover => "recover strip",
            items::ItemKind::Surface => "surface",
            items::ItemKind::RouteDash => "route B boost pad",
            items::ItemKind::RouteRecover => "route B recover strip",
            items::ItemKind::RouteSurface => "route B surface",
            items::ItemKind::RouteRail => "route B rail stretch",
            items::ItemKind::RouteProfile => "route B profile",
            items::ItemKind::RouteSection => "route B tube section",
        };
        let (n, m) = (items::count(before, kind), items::count(after, kind));
        let plural = |k: usize| if k == 1 { format!("a {name}") } else { format!("{k} {name}s") };
        if m > n {
            parts.push(format!("added {}", plural(m - n)));
        } else if m < n {
            parts.push(format!("removed {}", plural(n - m)));
        } else {
            let clips = |l: &Layout| items::of_kind(l, kind).into_iter().filter_map(|id| items::clip(l, id)).collect::<Vec<_>>();
            let (x, y) = (clips(before), clips(after));
            let hidden = x.iter().zip(&y).filter(|(p, q)| p.hidden() != q.hidden()).count();
            let other = x.iter().zip(&y).filter(|(p, q)| p != q && p.hidden() == q.hidden()).count();
            if hidden > 0 {
                let now_hidden = x.iter().zip(&y).any(|(p, q)| !p.hidden() && q.hidden());
                parts.push(format!("{} {}", if now_hidden { "hid" } else { "showed" }, plural(hidden)));
            }
            if other > 0 {
                parts.push(format!("changed {}", plural(other)));
            }
        }
    }
    if before.road_texture != after.road_texture || before.road_texture_tile != after.road_texture_tile {
        parts.push("changed the road texture".into());
    }
    if before.barrier_texture != after.barrier_texture || before.barrier_texture_tile != after.barrier_texture_tile {
        parts.push("changed the barrier texture".into());
    }
    if before.scenery != after.scenery {
        parts.push(match before.scenery.len().cmp(&after.scenery.len()) {
            std::cmp::Ordering::Less => "added scenery".to_string(),
            std::cmp::Ordering::Greater => "removed scenery".to_string(),
            std::cmp::Ordering::Equal => "changed scenery".to_string(),
        });
    }
    if before.retail_scenery != after.retail_scenery {
        parts.push(match before.retail_scenery.len().cmp(&after.retail_scenery.len()) {
            std::cmp::Ordering::Less => "added retail scenery".to_string(),
            std::cmp::Ordering::Greater => "removed retail scenery".to_string(),
            std::cmp::Ordering::Equal => "changed retail scenery".to_string(),
        });
    }
    if before.designs != after.designs {
        parts.push(match before.designs.len().cmp(&after.designs.len()) {
            std::cmp::Ordering::Less => "added a design".to_string(),
            std::cmp::Ordering::Greater => "removed a design".to_string(),
            std::cmp::Ordering::Equal => "edited a design".to_string(),
        });
    }
    if before.design_uses != after.design_uses {
        parts.push(match before.design_uses.len().cmp(&after.design_uses.len()) {
            std::cmp::Ordering::Less => "applied a design".to_string(),
            std::cmp::Ordering::Greater => "removed a design stretch".to_string(),
            std::cmp::Ordering::Equal => "changed a design stretch".to_string(),
        });
    }
    if before.paint != after.paint {
        parts.push(match before.paint.len().cmp(&after.paint.len()) {
            std::cmp::Ordering::Less => "painted an area".to_string(),
            std::cmp::Ordering::Greater => "removed a painted area".to_string(),
            std::cmp::Ordering::Equal => "changed a painted area".to_string(),
        });
    }
    if before.looks != after.looks {
        parts.push(match before.looks.len().cmp(&after.looks.len()) {
            std::cmp::Ordering::Less => "added a retail look".to_string(),
            std::cmp::Ordering::Greater => "removed a retail look".to_string(),
            std::cmp::Ordering::Equal => "changed a retail look".to_string(),
        });
    }
    if before.gaps != after.gaps {
        parts.push(match before.gaps.len().cmp(&after.gaps.len()) {
            std::cmp::Ordering::Less => "added a gap".to_string(),
            std::cmp::Ordering::Greater => "removed a gap".to_string(),
            std::cmp::Ordering::Equal => "changed a gap".to_string(),
        });
    }
    if parts.is_empty() {
        parts.push("changed track settings".into());
    }
    parts.join(", ")
}

/// The editor's name for surface `layer`, if it places that layer.
pub fn surface_name(layer: usize) -> Option<&'static str> {
    SURFACE_KINDS.iter().find(|(l, _)| *l == layer).map(|(_, name)| *name)
}

pub struct LayoutDoc {
    pub layout: Layout,
    /// The selected control point of any road. A lap or free-road point is
    /// exclusive with the selected items; a route point belongs to its
    /// branch and counts only while that branch is the primary selected
    /// item (see [`LayoutDoc::route_point`]).
    point: Option<PointRef>,
    /// Selected items, primary (last clicked) last.
    effects: Vec<EffectRef>,
    /// Items copied with `copy_selected`.
    clipboard: Vec<(Option<usize>, Clip)>,
    pub dirty: bool,
    undo: Vec<Layout>,
    redo: Vec<Layout>,
    gesture: Option<Layout>,
    /// The pointer is down: what is edited until it is let go is one step.
    held: bool,
    /// The gesture was opened by an edit under a held pointer.
    held_gesture: bool,
    revision: u64,
    /// Undo and redo steps taken (ids into the layout's lists may now name
    /// other entries).
    travels: u64,
    /// The road of the in-game course the track was made from.
    pub course: Option<std::sync::Arc<gx_formats::coli_layout::TrackGraph>>,
}

/// In the refusal of an edit that a road of normal points would take.
pub const NEEDS_NORMAL_POINTS: &str = "needs normal points first";

/// What a track that is still an in-game course may not become by an edit:
/// its road bends, and nothing else.
fn stays_the_course(before: &Layout, next: &Layout) -> Result<(), String> {
    if !(before.is_course_road() && next.is_course_road()) {
        return Ok(());
    }
    let unbuilt: Vec<&str> = next.needs_normal_points().into_iter().filter(|what| !before.needs_normal_points().contains(what)).collect();
    if !unbuilt.is_empty() {
        return Err(format!("the course's own road cannot carry {}: it {NEEDS_NORMAL_POINTS}", unbuilt.join(", ")));
    }
    if next.points.first() != before.points.first() {
        return Err("this point is the course's start line and stays where the game lines up the racers".into());
    }
    if (next.open, next.start, next.spline) != (before.open, before.start, before.spline) {
        return Err("the course's own road stays one closed lap".into());
    }
    next.check().map_err(|e| e.to_string())
}

fn finite(values: &[f32]) -> Result<(), String> {
    if values.iter().all(|v| v.is_finite()) { Ok(()) } else { Err("values must be finite".into()) }
}

/// A road's points, whether it is closed, its curve, and its measures.
type Measured = (Vec<LayoutPoint>, bool, gx_track::layout::SplineKind, Option<(Vec<f64>, f64)>);

/// [`gx_track::layout::point_distances`], which the panels and the 3D view ask
/// for many times a frame: the last roads measured are kept, and found again by
/// their points.
pub fn measure(points: &[LayoutPoint], closed: bool, spline: gx_track::layout::SplineKind) -> Option<(Vec<f64>, f64)> {
    const KEPT: usize = 32;
    thread_local!(static LAST: std::cell::RefCell<std::collections::VecDeque<Measured>> = const { std::cell::RefCell::new(std::collections::VecDeque::new()) });
    LAST.with_borrow_mut(|last| {
        if let Some(known) = last.iter().find(|m| m.1 == closed && m.2 == spline && m.0 == points) {
            return known.3.clone();
        }
        let measured = gx_track::layout::point_distances(points, closed, spline);
        last.truncate(KEPT - 1);
        last.push_front((points.to_vec(), closed, spline, measured.clone()));
        measured
    })
}

/// The lap distance (from the start line) of each of a closed lap's control
/// points, and the lap's length.
pub fn lap_point_distances(layout: &Layout) -> Option<(Vec<f32>, f32)> {
    if layout.open {
        return None;
    }
    let (from_first, length) = measure(&layout.points, true, layout.spline)?;
    let start = *from_first.get(layout.start)?;
    Some((from_first.iter().map(|d| (d - start).rem_euclid(length) as f32).collect(), length as f32))
}

/// How near a gap's end must be to a control point to count as sitting on it.
const ON_POINT: f32 = 1.0;

/// The gap ends that sit on a control point: (gap, far end, point).
pub fn gap_anchors(layout: &Layout) -> Vec<(usize, bool, usize)> {
    if layout.gaps.is_empty() {
        return Vec::new();
    }
    let Some((at, _)) = lap_point_distances(layout) else { return Vec::new() };
    let on = |d: f32| at.iter().position(|p| (p - d).abs() < ON_POINT);
    layout.gaps.iter().enumerate().flat_map(|(k, gap)| [(k, false, on(gap.from)), (k, true, on(gap.to))]).filter_map(|(k, far, point)| Some((k, far, point?))).collect()
}

/// A gap is refused where it would stop a track that builds from building
/// (over a branch, a tube or a rail stretch): `before` is the layout
/// without the change, `next` with it.
fn gap_builds(before: &Layout, next: &Layout) -> Result<(), String> {
    let builds = |layout: &Layout| layout.drivable().and_then(|(drive, _)| drive.track().map(|_| ()));
    match builds(next) {
        Err(problem) if builds(before).is_ok() => Err(format!("no gap there: it must be on plain road, clear of branches, tubes and rail stretches ({problem})")),
        _ => Ok(()),
    }
}

/// A name no design of `designs` has, starting from `base`.
pub fn free_design_name(designs: &[gx_track::layout::Design], base: &str) -> String {
    let free = |name: &str| !designs.iter().any(|d| d.name == name);
    if free(base) {
        return base.to_string();
    }
    (2..).map(|n| format!("{base} {n}")).find(|name| free(name)).expect("some number is free")
}

impl LayoutDoc {
    pub fn new(layout: Layout) -> Self {
        Self { layout, point: None, effects: Vec::new(), clipboard: Vec::new(), dirty: false, undo: Vec::new(), redo: Vec::new(), gesture: None, held: false, held_gesture: false, revision: 0, travels: 0, course: None }
    }

    pub fn select_point(&mut self, point: Option<usize>) {
        match point {
            Some(i) => {
                self.point = Some(PointRef::Main(i));
                self.effects.clear();
            }
            None => self.clear_points(),
        }
    }

    /// The selected lap point.
    pub fn selection(&self) -> Option<usize> {
        match self.point {
            Some(PointRef::Main(i)) => Some(i),
            _ => None,
        }
    }

    /// The selected control point of any road (lap, free road or route B),
    /// while it exists.
    pub fn point(&self) -> Option<PointRef> {
        match self.point? {
            PointRef::Main(i) => Some(PointRef::Main(i)),
            PointRef::Road(..) => self.road_point().map(|(r, i)| PointRef::Road(r, i)),
            PointRef::Route(..) => self.route_point().map(|(k, i)| PointRef::Route(k, i)),
        }
    }

    /// Select `point` (of any road).
    pub fn select(&mut self, point: PointRef) {
        match point {
            PointRef::Main(i) => self.select_point(Some(i)),
            PointRef::Road(r, i) => self.select_road_point(r, i),
            PointRef::Route(k, i) => self.select_route_point(k, i),
        }
    }

    /// Select point `i` of free road `road` (and nothing else).
    pub fn select_road_point(&mut self, road: usize, i: usize) {
        self.effects.clear();
        self.point = Some(PointRef::Road(road, i));
    }

    /// The selected free-road point (road, point), while it exists.
    pub fn road_point(&self) -> Option<(usize, usize)> {
        let Some(PointRef::Road(road, i)) = self.point else { return None };
        (i < self.layout.roads.get(road)?.points.len()).then_some((road, i))
    }

    /// The selected control point on any road.
    pub fn picked(&self) -> Option<(RoadId, usize)> {
        match (self.selection(), self.road_point()) {
            (Some(i), _) => Some((RoadId::Lap, i)),
            (None, Some((road, i))) => Some((RoadId::Free(road), i)),
            _ => None,
        }
    }

    /// Select point `i` of `road`.
    pub fn pick(&mut self, road: RoadId, i: usize) {
        match road {
            RoadId::Lap => self.select_point(Some(i)),
            RoadId::Free(r) => self.select_road_point(r, i),
        }
    }

    /// Select route B's point `i` of branch `k` (and the branch itself).
    pub fn select_route_point(&mut self, k: usize, i: usize) {
        self.select_effect(Some(EffectRef::Branch(k)));
        self.point = Some(PointRef::Route(k, i));
    }

    /// The selected route point (branch, point), while its branch is the
    /// primary selection and the point exists.
    pub fn route_point(&self) -> Option<(usize, usize)> {
        let Some(PointRef::Route(k, i)) = self.point else { return None };
        (self.effect() == Some(EffectRef::Branch(k)) && i < self.layout.branches.get(k)?.points.len()).then_some((k, i))
    }

    /// Select only `effect` (or nothing).
    pub fn select_effect(&mut self, effect: Option<EffectRef>) {
        self.select_effects(effect.into_iter().collect());
    }

    /// Select exactly `ids`; the last is the primary.
    pub fn select_effects(&mut self, ids: Vec<EffectRef>) {
        self.effects.clear();
        self.extend_selection(ids);
    }

    /// Add `ids` to the selection; the last becomes the primary.
    pub fn extend_selection(&mut self, ids: Vec<EffectRef>) {
        for id in ids {
            self.effects.retain(|&e| e != id);
            self.effects.push(id);
        }
        if !self.effects.is_empty() {
            self.clear_points();
        }
    }

    /// Ctrl+click: add `id` to the selection, or take it out.
    pub fn toggle_effect(&mut self, id: EffectRef) {
        if self.is_selected(id) {
            self.effects.retain(|&e| e != id);
        } else {
            self.extend_selection(vec![id]);
        }
    }

    /// The primary selected item: the last one clicked.
    pub fn effect(&self) -> Option<EffectRef> {
        self.effects.last().copied()
    }

    pub fn selected(&self) -> &[EffectRef] {
        &self.effects
    }

    pub fn is_selected(&self, id: EffectRef) -> bool {
        self.effects.contains(&id)
    }

    pub fn select_all(&mut self) {
        self.select_effects(items::all(&self.layout));
    }

    /// Remove `ids` in one undo step; the selection follows the survivors.
    pub fn remove_items(&mut self, ids: &[EffectRef]) {
        let ids: Vec<EffectRef> = ids.iter().copied().filter(|&id| items::exists(&self.layout, id)).collect();
        if ids.is_empty() {
            return;
        }
        let _ = self.edit(|l| {
            items::remove(l, &ids);
            Ok(())
        });
        self.effects = self.effects.iter().filter_map(|&e| items::after_removal(e, &ids)).collect();
    }

    /// Hide or show `ids` (kept in the layout, left off the track) in one
    /// undo step.
    pub fn set_hidden(&mut self, ids: &[EffectRef], hidden: bool) {
        let _ = self.edit(|l| {
            for &id in ids {
                if let Some(c) = items::clip(l, id) {
                    items::replace(l, id, c.with_hidden(hidden));
                }
            }
            Ok(())
        });
    }

    /// H: hide the selection, or show it when all of it is hidden.
    pub fn toggle_hidden_selected(&mut self) {
        let ids = self.effects.clone();
        let all_hidden = ids.iter().all(|&id| items::clip(&self.layout, id).is_some_and(|c| c.hidden()));
        if !ids.is_empty() {
            self.set_hidden(&ids, !all_hidden);
        }
    }

    /// Ctrl+D: copies of the selection placed right after it, selected.
    pub fn duplicate_selected(&mut self) {
        let Some((from, to)) = items::extent(&self.layout, &self.effects) else { return };
        let clips: Vec<(Option<usize>, Clip)> = self.effects.iter().filter_map(|&id| Some((id.branch(), items::clip(&self.layout, id)?))).collect();
        self.insert_clips(clips, to - from);
    }

    /// Ctrl+C.
    pub fn copy_selected(&mut self) -> usize {
        self.clipboard = self.effects.iter().filter_map(|&id| Some((id.branch(), items::clip(&self.layout, id)?))).collect();
        self.clipboard.len()
    }

    /// Ctrl+V: the copied items with their start at lap `distance`,
    /// selected. A route B pad returns to its branch's route B (drawn in the
    /// timeline from that branch's fork); without the branch, to the lap.
    pub fn paste_at(&mut self, distance: f32) {
        let clips = self.clipboard.clone();
        let fork = |home: &Option<usize>| home.and_then(|k| self.layout.branches.get(k)).map_or(0.0, |b| b.from);
        let Some(from) = clips.iter().map(|(home, c)| c.span().0 + fork(home)).reduce(f32::min) else { return };
        self.insert_clips(clips, distance - from);
    }

    /// Paste the clipboard onto branch `k`'s route B, its first item at
    /// `at` from the fork (only the kinds a route holds). Returns how many.
    pub fn paste_on_route(&mut self, k: usize, at: f32) -> usize {
        let clips: Vec<(Option<usize>, Clip)> = self
            .clipboard
            .iter()
            .filter(|(_, c)| matches!(c, Clip::Dash(_) | Clip::Recover(_) | Clip::Surface(_) | Clip::Rail(_) | Clip::Profile(_) | Clip::Section(_)))
            .map(|(_, c)| (Some(k), c.clone()))
            .collect();
        let Some(from) = clips.iter().map(|(_, c)| c.span().0).reduce(f32::min) else { return 0 };
        if k >= self.layout.branches.len() {
            return 0;
        }
        let n = clips.len();
        self.insert_clips(clips, at - from);
        n
    }

    /// Every item whose span covers lap distance `distance`.
    pub fn items_at(&self, distance: f32) -> Vec<EffectRef> {
        items::all(&self.layout)
            .into_iter()
            .filter(|id| id.branch().is_none())
            .filter(|&id| items::clip(&self.layout, id).is_some_and(|c| (c.span().0..=c.span().1).contains(&distance)))
            .collect()
    }

    /// Replace each selected item that `convert` maps with what it returns
    /// (e.g. a tube section into an ice patch over the same stretch), in one
    /// undo step; the new items are selected. Returns how many changed.
    pub fn convert_selected(&mut self, convert: impl Fn(&Clip) -> Option<Clip>) -> usize {
        // A route B item only becomes what route B holds.
        let pad = |c: &Clip| matches!(c, Clip::Dash(_) | Clip::Recover(_) | Clip::Surface(_) | Clip::Rail(_) | Clip::Profile(_) | Clip::Section(_));
        let pairs: Vec<(EffectRef, Clip)> = self
            .effects
            .iter()
            .filter_map(|&id| items::clip(&self.layout, id).and_then(|c| convert(&c)).map(|next| (id, next)))
            .filter(|(id, next)| id.branch().is_none() || pad(next))
            .collect();
        if pairs.is_empty() {
            return 0;
        }
        let ids: Vec<EffectRef> = pairs.iter().map(|(id, _)| *id).collect();
        let mut added = Vec::new();
        let _ = self.edit(|l| {
            items::remove(l, &ids);
            // Removing pads does not move branches: each stays in its home.
            for (id, next) in &pairs {
                added.push(items::insert(l, id.branch(), next.clone()));
            }
            Ok(())
        });
        self.select_effects(added);
        pairs.len()
    }

    pub fn has_clipboard(&self) -> bool {
        !self.clipboard.is_empty()
    }

    /// Add one item (a timeline double-click), selected, in one undo step.
    pub fn add_clip(&mut self, clip: Clip) -> Result<EffectRef, String> {
        if !clip.is_sane() {
            return Err("an item must be finite and end after it starts".into());
        }
        if let Clip::Branch(b) = &clip {
            Self::check_branch(b)?;
        }
        self.insert_clips(vec![(None, clip)], 0.0);
        self.effect().ok_or_else(|| "nothing added".into())
    }

    /// Add one pad to branch `k`'s route B (distances from the fork),
    /// selected, in one undo step.
    pub fn add_route_clip(&mut self, k: usize, clip: Clip) -> Result<EffectRef, String> {
        if k >= self.layout.branches.len() {
            return Err(format!("no branch {k}"));
        }
        if !clip.is_sane() || clip.span().0 < 0.0 {
            return Err("a pad on route B must be finite, end after it starts and lie after the fork".into());
        }
        if !matches!(clip, Clip::Dash(_) | Clip::Recover(_) | Clip::Surface(_) | Clip::Rail(_) | Clip::Profile(_) | Clip::Section(_)) {
            return Err("route B holds boost pads, recover strips, surfaces, rail stretches, profiles and tube sections".into());
        }
        self.insert_clips(vec![(Some(k), clip)], 0.0);
        self.effect().ok_or_else(|| "nothing added".into())
    }

    /// Replace item `id` with `clip` (for the kinds without a setter of
    /// their own: route B's pads).
    pub fn set_item(&mut self, id: EffectRef, clip: Clip) -> Result<(), String> {
        if !items::exists(&self.layout, id) {
            return Err(format!("no item {id:?}"));
        }
        let (from, to) = clip.span();
        finite(&[from, to])?;
        match &clip {
            Clip::Dash(d) => finite(&[d.lateral, d.length, d.width])?,
            Clip::Surface(p) => finite(&[p.lateral, p.width])?,
            _ => {}
        }
        self.edit(|l| {
            items::replace(l, id, clip);
            Ok(())
        })
    }

    /// `set_item` inside a drag gesture.
    pub fn set_item_live(&mut self, id: EffectRef, clip: Clip) -> Result<(), String> {
        self.begin_gesture();
        self.set_item(id, clip)
    }

    fn insert_clips(&mut self, clips: Vec<(Option<usize>, Clip)>, delta: f32) {
        if clips.is_empty() || !delta.is_finite() {
            return;
        }
        let mut added = Vec::new();
        let _ = self.edit(|l| {
            for (home, c) in clips {
                added.push(items::insert(l, home, c.shifted(delta)));
            }
            Ok(())
        });
        self.select_effects(added);
    }

    /// Ctrl+E: cut every selected strip or patch that spans lap `distance`
    /// in two; both halves stay selected.
    pub fn split_selected_at(&mut self, distance: f32) -> usize {
        let cuts: Vec<(EffectRef, Clip, Clip)> = self
            .effects
            .iter()
            .filter_map(|&id| items::clip(&self.layout, id)?.split(distance - items::offset(&self.layout, id)).map(|(a, b)| (id, a, b)))
            .collect();
        if cuts.is_empty() {
            return 0;
        }
        let mut added = Vec::new();
        let _ = self.edit(|l| {
            for (id, first, second) in &cuts {
                items::replace(l, *id, first.clone());
                added.push(items::insert(l, id.branch(), second.clone()));
            }
            Ok(())
        });
        self.extend_selection(added);
        cuts.len()
    }

    /// The selection of `start` moved together by `delta` inside a drag
    /// gesture (clamped to the lap).
    pub fn move_selected_live(&mut self, start: &Layout, delta: f32, lap: f32) -> Result<(), String> {
        finite(&[delta, lap])?;
        self.begin_gesture();
        let next = items::moved(start, &self.effects, delta, lap);
        self.edit(|l| {
            *l = next;
            Ok(())
        })
    }

    /// Arrow keys: move the selection by `delta` in one undo step.
    pub fn nudge_selected(&mut self, delta: f32, lap: f32) {
        if self.effects.is_empty() {
            return;
        }
        let start = self.layout.clone();
        let _ = self.move_selected_live(&start, delta, lap);
        self.end_gesture();
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn undo_depth(&self) -> usize {
        self.undo.len()
    }

    pub fn redo_depth(&self) -> usize {
        self.redo.len()
    }

    /// Translate and uniformly scale the track's control points so they fit
    /// cleanly inside `cam`'s HUD minimap frustum (`[-0.82, 0.82]` NDC).
    pub fn fit_to_minimap_camera(&mut self, cam: &gx_formats::minimap::MinimapCamera) -> Result<(), String> {
        if self.layout.points.len() < 3 {
            return Err("Need at least 3 track points to fit to minimap".into());
        }
        let n = self.layout.points.len() as f32;
        let avg_y = self.layout.points.iter().map(|p| p.y).sum::<f32>() / n;
        let axis = cam.axis_at_height(avg_y);
        let (mut cx, mut cz) = (0.0f32, 0.0f32);
        for p in &self.layout.points {
            cx += p.x;
            cz += p.z;
        }
        cx /= n;
        cz /= n;
        // Shift centroid onto camera axis first, then measure max NDC extent.
        let mut max_ndc = 0.0f32;
        for p in &self.layout.points {
            let shifted = [p.x - cx + axis[0], p.y, p.z - cz + axis[2]];
            if let Some([u, v]) = cam.project(shifted) {
                max_ndc = max_ndc.max(u.abs()).max(v.abs());
            } else {
                max_ndc = max_ndc.max(2.0);
            }
        }
        let scale = if max_ndc > 0.82 { (0.80 / max_ndc).clamp(0.15, 1.0) } else { 1.0 };
        self.edit(|l| {
            for p in &mut l.points {
                p.x = axis[0] + (p.x - cx) * scale;
                p.z = axis[2] + (p.z - cz) * scale;
            }
            Ok(())
        })
    }

    fn touched(&mut self) {
        self.dirty = true;
        self.revision += 1;
    }

    fn push_undo(&mut self, previous: Layout) {
        self.undo.push(previous);
        if self.undo.len() > UNDO_LIMIT {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    /// Apply `change` to a copy; on success record the old layout for undo
    /// (inside a gesture, `end_gesture` records it once).
    fn edit(&mut self, change: impl FnOnce(&mut Layout) -> Result<(), String>) -> Result<(), String> {
        let mut next = self.layout.clone();
        change(&mut next)?;
        stays_the_course(&self.layout, &next)?;
        // A gap end that sits on a control point stays on it when the points move.
        let before = &self.layout;
        if next.course.as_ref().is_some_and(|c| c.converted.is_some()) {
            // On an in-game course all that lies along the road stays at its
            // place when a corner is moved.
            gx_track::keep::follow(before, &mut next);
        }
        if !before.gaps.is_empty() && next.gaps == before.gaps && next.points != before.points && next.points.len() == before.points.len() && next.start == before.start {
            let anchors = gap_anchors(before);
            if let Some((at, _)) = lap_point_distances(&next) {
                for (k, far, point) in anchors {
                    let end = if far { &mut next.gaps[k].to } else { &mut next.gaps[k].from };
                    *end = at[point];
                }
            }
        }
        if self.held && self.gesture.is_none() {
            self.begin_gesture();
            self.held_gesture = true;
        }
        let previous = std::mem::replace(&mut self.layout, next);
        if self.gesture.is_none() {
            self.push_undo(previous);
        }
        self.touched();
        Ok(())
    }

    fn check_index(&self, index: usize) -> Result<(), String> {
        if index < self.layout.points.len() { Ok(()) } else { Err(format!("no point {index}")) }
    }

    fn place(layout: &mut Layout, index: usize, position: [f32; 3]) -> Result<(), String> {
        finite(&position)?;
        if position.iter().any(|v| v.abs() > gx_track::layout::MAX_COORDINATE) {
            return Err(format!("coordinates are limited to ±{}", gx_track::layout::MAX_COORDINATE));
        }
        if index == layout.start && (position[0] != 0.0 || position[2] != 0.0) {
            return Err("this point is the start line and stays at x = z = 0 (the retail grid is placed from the origin)".into());
        }
        let point = &mut layout.points[index];
        [point.x, point.y, point.z] = position;
        Ok(())
    }

    fn bank(layout: &mut Layout, index: usize, bank: f32) -> Result<(), String> {
        finite(&[bank])?;
        if bank.abs() > gx_track::layout::MAX_BANK.max(layout.points[index].bank.abs()) {
            return Err("bank must be within ±7200°".into());
        }
        layout.points[index].bank = bank;
        Ok(())
    }

    pub fn set_point(&mut self, index: usize, position: [f32; 3]) -> Result<(), String> {
        self.check_index(index)?;
        self.edit(|l| Self::place(l, index, position))
    }

    pub fn set_bank(&mut self, index: usize, bank: f32) -> Result<(), String> {
        self.check_index(index)?;
        self.edit(|l| Self::bank(l, index, bank))
    }

    /// Start a drag: live edits until `end_gesture` form one undo step.
    pub fn begin_gesture(&mut self) {
        if self.gesture.is_none() {
            self.gesture = Some(self.layout.clone());
        }
    }

    /// The pointer is down on some control, or was let go just now. Until
    /// [`Self::release`] everything edited is one undo step, so a field can
    /// simply set its value on every frame of a drag.
    pub fn hold(&mut self) {
        self.held = true;
    }

    /// The pointer is up and its last edits are in. (A gesture somebody
    /// opened themselves stays theirs to end.)
    pub fn release(&mut self) {
        self.held = false;
        if std::mem::take(&mut self.held_gesture) {
            self.end_gesture();
        }
    }

    /// Where control point `point` (of any road) is.
    pub fn point_ref_at(&self, point: PointRef) -> Option<[f32; 3]> {
        let layout = &self.layout;
        match point {
            PointRef::Main(i) => layout.points.get(i).map(|p| [p.x, p.y, p.z]),
            PointRef::Route(k, i) => layout.branches.get(k)?.points.get(i).map(|p| [p.x, p.y, p.z]),
            PointRef::Road(r, i) => layout.roads.get(r)?.points.get(i).map(|p| [p.x, p.y, p.z]),
        }
    }

    /// Control point `point`'s bank (degrees).
    pub fn point_bank(&self, point: PointRef) -> Option<f32> {
        let layout = &self.layout;
        match point {
            PointRef::Main(i) => layout.points.get(i).map(|p| p.bank),
            PointRef::Route(k, i) => layout.branches.get(k)?.points.get(i).map(|p| p.bank),
            PointRef::Road(r, i) => layout.roads.get(r)?.points.get(i).map(|p| p.bank),
        }
    }

    /// Move control point `point` (of any road) to `at`, live.
    pub fn set_point_ref_live(&mut self, point: PointRef, at: [f32; 3]) -> Result<(), String> {
        match point {
            PointRef::Main(i) => self.set_point_live(i, at),
            PointRef::Route(k, i) => self.set_route_point_live(k, i, at),
            PointRef::Road(r, i) => self.set_road_point_live(gx_track::roads::RoadId::Free(r), i, at),
        }
    }

    pub fn set_point_live(&mut self, index: usize, position: [f32; 3]) -> Result<(), String> {
        self.check_index(index)?;
        self.begin_gesture();
        self.edit(|l| Self::place(l, index, position))
    }

    pub fn set_bank_live(&mut self, index: usize, bank: f32) -> Result<(), String> {
        self.check_index(index)?;
        self.begin_gesture();
        self.edit(|l| Self::bank(l, index, bank))
    }

    /// A drag is under way (see [`Self::begin_gesture`]).
    pub fn in_gesture(&self) -> bool {
        self.gesture.is_some()
    }

    /// Put `layout` back as it was (an edit that could not be kept): no
    /// undo step, a drag under way goes on.
    pub fn restore(&mut self, layout: Layout) {
        self.layout = layout;
        self.clamp_selection();
        self.touched();
    }

    pub fn end_gesture(&mut self) {
        self.held_gesture = false;
        if let Some(before) = self.gesture.take()
            && before != self.layout
        {
            self.push_undo(before);
        }
    }

    /// Insert a point halfway to the next one (wrapping) and select it.
    /// Add a control point (node) on `road` halfway along the road between
    /// its point `after` and the next, **on the road as it is**: position
    /// and bank are read off the current curve, so the road keeps its shape
    /// (a hair's difference where the curve is tight). The new point is
    /// selected. Returns its index and how far the road moved at most.
    pub fn insert_on_curve(&mut self, road: RoadId, after: usize) -> Result<(usize, f32), String> {
        if self.layout.is_course_road() {
            return Ok((self.insert_on_course(after, 0.5)?, 0.0));
        }
        let layout = &self.layout;
        let (points, closed) = layout.road(road).ok_or("no such road")?;
        let n = points.len();
        if after >= n || (!closed && after + 1 == n) {
            return Err("there is no road after this point: it is the road's last end".into());
        }
        let sampled = |points: &[LayoutPoint]| layout.path_through(road, points, closed, 4.0).ok_or("the road cannot be measured here");
        let path = sampled(points)?;
        let from = path.point_distances[after];
        let to = path.point_distances.get(after + 1).copied().unwrap_or(path.length);
        let middle = (from + to) / 2.0;
        let at = path.samples.iter().min_by(|a, b| (a.distance - middle).abs().total_cmp(&(b.distance - middle).abs())).ok_or("the road cannot be measured here")?;
        let node = at.point(points.iter().any(|p| p.width.is_some()));
        let mut next = points.to_vec();
        next.insert(after + 1, node);
        // How far the road moves: each old sample to the nearest new one.
        let after_path = sampled(&next)?;
        let apart = |a: &[f32; 3], b: &[f32; 3]| ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt();
        let moved = path.samples.iter().map(|old| after_path.samples.iter().map(|new| apart(&old.position, &new.position)).fold(f32::MAX, f32::min)).fold(0.0, f32::max);
        self.edit(|l| {
            match road {
                RoadId::Lap => {
                    l.points = next;
                    if after < l.start {
                        l.start += 1;
                    }
                }
                RoadId::Free(r) => l.roads[r].points = next,
            }
            l.check().map_err(|e| e.to_string())
        })?;
        self.pick(road, after + 1);
        // Samples are 4 apart: under that is the measure's own grain.
        Ok((after + 1, (moved - 2.0).max(0.0)))
    }

    /// A node on `road` at `along` (distance along it from its first
    /// point), on the road as it is: the point already there (within a
    /// unit), else a new one read off the curve. Returns its index.
    pub fn node_at_road_distance(&mut self, road: RoadId, along: f32) -> Result<usize, String> {
        let layout = &self.layout;
        let (points, closed) = layout.road(road).ok_or("no such road")?;
        let path = layout.path_of(road, 4.0).ok_or("the road cannot be measured here")?;
        if !(along.is_finite() && (0.0..=path.length).contains(&along)) {
            return Err("that spot is not on the road".into());
        }
        if let Some(at) = path.point_distances.iter().position(|p| (p - along).abs() <= ON_POINT) {
            return Ok(at);
        }
        if layout.is_course_road() {
            let after = path.point_distances.iter().rposition(|p| *p <= along).unwrap_or(0);
            let (from, to) = (path.point_distances[after], path.point_distances.get(after + 1).copied().unwrap_or(path.length));
            return self.insert_on_course(after, f64::from((along - from) / (to - from).max(1e-3)));
        }
        // The closed lap's own insert keeps its gaps' ends on their points.
        if road == RoadId::Lap && closed {
            let start = path.point_distances[layout.start];
            return self.insert_at_lap_distance((along - start).rem_euclid(path.length));
        }
        let after = path.point_distances.iter().rposition(|p| *p <= along).unwrap_or(0);
        let at = path.samples.iter().min_by(|a, b| (a.distance - along).abs().total_cmp(&(b.distance - along).abs())).ok_or("the road cannot be measured here")?;
        let node = at.point(points.iter().any(|p| p.width.is_some()));
        self.edit(|l| {
            match road {
                RoadId::Lap => {
                    l.points.insert(after + 1, node);
                    if after < l.start {
                        l.start += 1;
                    }
                }
                RoadId::Free(r) => l.roads[r].points.insert(after + 1, node),
            }
            l.check().map_err(|e| e.to_string())
        })?;
        Ok(after + 1)
    }

    /// Split `road` at `along` (distance along it from its first point):
    /// a node goes onto the curve there if none is (the road keeps its
    /// shape), and the road is split at it. One undo step. Returns the
    /// node and the road the far part became.
    pub fn split_at_road_distance(&mut self, road: RoadId, along: f32) -> Result<(usize, Option<RoadId>), String> {
        self.grouped(|doc| {
            let at = doc.node_at_road_distance(road, along)?;
            Ok((at, doc.split(road, at)?))
        })
    }

    /// [`Self::split_at_road_distance`] on the closed lap, by lap distance
    /// (from the start line).
    pub fn split_at_lap_distance(&mut self, d: f32) -> Result<(usize, Option<RoadId>), String> {
        let layout = &self.layout;
        let path = layout.path_of(RoadId::Lap, 4.0).ok_or("the road cannot be measured here")?;
        let start = path.point_distances.get(layout.start).copied().unwrap_or(0.0);
        self.split_at_road_distance(RoadId::Lap, (d + start).rem_euclid(path.length.max(1.0)))
    }

    /// Insert `point` after point `after` (wrapping to the end before the
    /// start line) and select it.
    pub fn insert_point(&mut self, after: usize, point: LayoutPoint) -> Result<usize, String> {
        self.check_index(after)?;
        if self.layout.is_course_road() {
            return self.grouped(|doc| {
                let at = doc.insert_on_course(after, 0.5)?;
                doc.edit(|l| {
                    Self::place(l, at, [point.x, point.y, point.z])?;
                    Self::bank(l, at, point.bank)
                })?;
                Ok(at)
            });
        }
        finite(&[point.x, point.y, point.z, point.bank])?;
        if [point.x, point.y, point.z].iter().any(|v| v.abs() > gx_track::layout::MAX_COORDINATE) {
            return Err(format!("coordinates are limited to ±{}", gx_track::layout::MAX_COORDINATE));
        }
        self.edit(|l| {
            l.points.insert(after + 1, point);
            if after < l.start {
                l.start += 1;
            }
            Ok(())
        })?;
        self.select_point(Some(after + 1));
        Ok(after + 1)
    }

    /// The course's road with its points as fitted and as they are now, when
    /// the lap is still the course's own.
    #[allow(clippy::type_complexity)]
    fn course_lenses(&self) -> Result<Option<(std::sync::Arc<gx_formats::coli_layout::TrackGraph>, gx_track::refit::Lens, gx_track::refit::Lens)>, String> {
        let Some(edited) = self.layout.course_lens() else { return Ok(None) };
        let graph = self.course.clone().ok_or("the course's own road is not loaded")?;
        let fitted = gx_track::refit::baseline(&graph, &edited).map_err(|e| e.to_string())?;
        Ok(Some((graph, fitted, edited)))
    }

    /// A point on the course's own road, `part` of the way (0 to 1) from
    /// point `after` to the next: the road stays as it is.
    fn insert_on_course(&mut self, after: usize, part: f64) -> Result<usize, String> {
        self.check_index(after)?;
        let (graph, fitted, edited) = self.course_lenses()?.ok_or("this is not a course's own road")?;
        let from = f64::from(edited.anchors[after]);
        let to = edited.anchors.get(after + 1).map_or(f64::from(graph.track_length), |&a| f64::from(a));
        let (_, next, at) = gx_track::refit::insert_point(&graph, &fitted, &edited, from + (to - from) * part).map_err(|e| e.to_string())?;
        self.edit(|l| {
            l.set_course_lens(next);
            Ok(())
        })?;
        self.select_point(Some(at));
        Ok(at)
    }

    /// The width of the lap road at point `index` (`None`: the road's own).
    pub fn set_point_width(&mut self, index: usize, width: Option<f32>) -> Result<(), String> {
        self.check_index(index)?;
        self.edit(|l| {
            l.points[index].width = width;
            l.check().map_err(|e| e.to_string())
        })
    }

    /// The width of a course's own road at point `index`.
    pub fn set_course_width(&mut self, index: usize, width: f32) -> Result<(), String> {
        self.check_index(index)?;
        if !(width.is_finite() && width > 0.0 && width <= 1000.0) {
            return Err("the width must be above 0 and at most 1000".into());
        }
        self.edit(|l| {
            let road = l.course.as_mut().and_then(|c| c.road.as_mut()).ok_or("this is not a course's own road")?;
            road.widths[index] = width;
            Ok(())
        })
    }

    pub fn delete(&mut self, index: usize) -> Result<(), String> {
        self.check_index(index)?;
        if index == self.layout.start {
            return Err("this point is the start line and cannot be deleted".into());
        }
        if let Some((graph, fitted, edited)) = self.course_lenses()? {
            let (_, next) = gx_track::refit::remove_point(&graph, &fitted, &edited, index).map_err(|e| e.to_string())?;
            self.edit(|l| {
                l.set_course_lens(next);
                Ok(())
            })?;
            self.point = Some(PointRef::Main(index.saturating_sub(1)));
            return Ok(());
        }
        let least = if self.layout.open { 2 } else { 3 };
        if self.layout.points.len() <= least {
            return Err(format!("the lap road needs at least {least} points"));
        }
        self.edit(|l| {
            l.points.remove(index);
            if index < l.start {
                l.start -= 1;
            }
            Ok(())
        })?;
        self.point = Some(PointRef::Main(index.saturating_sub(1)));
        Ok(())
    }

    fn check_road_point(&self, road: usize, i: usize) -> Result<(), String> {
        match self.layout.roads.get(road) {
            Some(r) if i < r.points.len() => Ok(()),
            _ => Err(format!("no point {i} on road {}", road + 1)),
        }
    }

    fn place_on_road(layout: &mut Layout, road: usize, i: usize, position: [f32; 3]) -> Result<(), String> {
        finite(&position)?;
        if position.iter().any(|v| v.abs() > gx_track::layout::MAX_COORDINATE) {
            return Err(format!("coordinates are limited to ±{}", gx_track::layout::MAX_COORDINATE));
        }
        let point = &mut layout.roads[road].points[i];
        [point.x, point.y, point.z] = position;
        Ok(())
    }

    fn bank_on_road(layout: &mut Layout, road: usize, i: usize, bank: f32) -> Result<(), String> {
        finite(&[bank])?;
        if bank.abs() > gx_track::layout::MAX_BANK {
            return Err("bank must be within ±7200°".into());
        }
        layout.roads[road].points[i].bank = bank;
        Ok(())
    }

    /// Move point `i` of `road` (any road).
    pub fn set_road_point(&mut self, road: RoadId, i: usize, position: [f32; 3]) -> Result<(), String> {
        match road {
            RoadId::Lap => self.set_point(i, position),
            RoadId::Free(r) => {
                self.check_road_point(r, i)?;
                self.edit(|l| Self::place_on_road(l, r, i, position))
            }
        }
    }

    pub fn set_road_point_live(&mut self, road: RoadId, i: usize, position: [f32; 3]) -> Result<(), String> {
        self.begin_gesture();
        self.set_road_point(road, i, position)
    }

    /// Make free road `road` part of the closed lap road where it lies
    /// (`Layout::insert_into_lap`), one undo step.
    pub fn insert_road_into_lap(&mut self, road: usize) -> Result<gx_track::roads::Insertion, String> {
        let mut plan = None;
        self.edit(|l| {
            plan = Some(l.insert_into_lap(road).map_err(|e| e.to_string())?);
            Ok(())
        })?;
        self.clear_points();
        plan.ok_or_else(|| "nothing was inserted".to_string())
    }

    /// Replace every point of free road `road` with `points` (the same
    /// count: a whole-road move or turn), live.
    pub fn set_road_points_live(&mut self, road: usize, points: Vec<LayoutPoint>) -> Result<(), String> {
        let own = self.layout.roads.get(road).ok_or("no such road")?;
        if own.points.len() != points.len() {
            return Err(format!("road {} has {} points", road + 1, own.points.len()));
        }
        for p in &points {
            finite(&[p.x, p.y, p.z])?;
            if [p.x, p.y, p.z].iter().any(|v| v.abs() > gx_track::layout::MAX_COORDINATE) {
                return Err(format!("coordinates are limited to ±{}", gx_track::layout::MAX_COORDINATE));
            }
        }
        self.begin_gesture();
        self.edit(|l| {
            l.roads[road].points = points;
            Ok(())
        })
    }

    /// Replace every point of `road` (the lap or a free road) with
    /// `points`, the same count (many points moved, turned or scaled at
    /// once), live: one undo step with the rest of the gesture. The lap's
    /// start line stays at x = z = 0.
    pub fn set_points_live(&mut self, road: RoadId, points: Vec<LayoutPoint>) -> Result<(), String> {
        match road {
            RoadId::Free(r) => self.set_road_points_live(r, points),
            RoadId::Lap => {
                if points.len() != self.layout.points.len() {
                    return Err(format!("the lap road has {} points", self.layout.points.len()));
                }
                for p in &points {
                    finite(&[p.x, p.y, p.z, p.bank])?;
                    if [p.x, p.y, p.z].iter().any(|v| v.abs() > gx_track::layout::MAX_COORDINATE) {
                        return Err(format!("coordinates are limited to ±{}", gx_track::layout::MAX_COORDINATE));
                    }
                    if p.bank.abs() > gx_track::layout::MAX_BANK {
                        return Err("bank must be within ±7200°".into());
                    }
                }
                let start = self.layout.start;
                if points.get(start).is_some_and(|p| p.x.abs() > 1e-3 || p.z.abs() > 1e-3) {
                    return Err("the start line's point stays at x = z = 0: leave it out of the selection to move the rest, or turn about it".into());
                }
                self.begin_gesture();
                self.edit(|l| {
                    l.points = points;
                    if let Some(p) = l.points.get_mut(start) {
                        (p.x, p.z) = (0.0, 0.0);
                    }
                    Ok(())
                })
            }
        }
    }

    /// Replace the whole layout with `next` (a change worked out on a
    /// copy, such as the Shapes window's), one undo step.
    pub fn set_layout(&mut self, next: Layout) -> Result<(), String> {
        next.check().map_err(|e| e.to_string())?;
        self.edit(|l| {
            *l = next;
            Ok(())
        })?;
        self.clamp_selection();
        Ok(())
    }

    /// The width of free road `road` at its point `i` (`None`: the whole road's).
    pub fn set_road_point_width(&mut self, road: usize, i: usize, width: Option<f32>) -> Result<(), String> {
        self.check_road_point(road, i)?;
        self.edit(|l| {
            l.roads[road].points[i].width = width;
            l.check().map_err(|e| e.to_string())
        })
    }

    pub fn set_road_bank(&mut self, road: RoadId, i: usize, bank: f32) -> Result<(), String> {
        match road {
            RoadId::Lap => self.set_bank(i, bank),
            RoadId::Free(r) => {
                self.check_road_point(r, i)?;
                self.edit(|l| Self::bank_on_road(l, r, i, bank))
            }
        }
    }

    pub fn set_road_bank_live(&mut self, road: RoadId, i: usize, bank: f32) -> Result<(), String> {
        self.begin_gesture();
        self.set_road_bank(road, i, bank)
    }

    /// Insert `point` at `index` of free road `road` (0 = before its first
    /// end, its length = past its last) and select it.
    pub fn insert_road_point(&mut self, road: usize, index: usize, point: LayoutPoint) -> Result<(), String> {
        let n = self.layout.roads.get(road).ok_or("no such road")?.points.len();
        if index > n {
            return Err(format!("no point {index} on road {}", road + 1));
        }
        finite(&[point.x, point.y, point.z, point.bank])?;
        self.edit(|l| {
            l.roads[road].points.insert(index, point);
            l.check().map_err(|e| e.to_string())
        })?;
        self.select_road_point(road, index);
        Ok(())
    }

    /// Put `point` before the lap road's first end (an open lap road only).
    pub fn prepend_point(&mut self, point: LayoutPoint) -> Result<(), String> {
        if !self.layout.open {
            return Err("the lap road is a loop".into());
        }
        finite(&[point.x, point.y, point.z, point.bank])?;
        self.edit(|l| {
            l.points.insert(0, point);
            l.start += 1;
            l.check().map_err(|e| e.to_string())
        })?;
        self.select_point(Some(0));
        Ok(())
    }

    /// Delete point `i` of free road `road`; a road left with too few
    /// points (2 with ends, 3 as a loop) goes with it.
    pub fn delete_road_point(&mut self, road: usize, i: usize) -> Result<(), String> {
        self.check_road_point(road, i)?;
        let r = &self.layout.roads[road];
        let whole = r.points.len() <= if r.closed { 3 } else { 2 };
        self.edit(|l| {
            if whole {
                l.roads.remove(road);
            } else {
                l.roads[road].points.remove(i);
            }
            Ok(())
        })?;
        if !whole {
            self.point = Some(PointRef::Road(road, i.saturating_sub(1)));
        } else if matches!(self.point, Some(PointRef::Road(..))) {
            self.point = None;
        }
        Ok(())
    }

    /// Clear a selected lap or free-road point (a route point stays with its branch).
    fn clear_points(&mut self) {
        if matches!(self.point, Some(PointRef::Main(_) | PointRef::Road(..))) {
            self.point = None;
        }
    }

    /// Remove the span starting at point `span` of `road` (see
    /// [`Layout::cut`]).
    pub fn cut(&mut self, road: RoadId, span: usize) -> Result<Option<RoadId>, String> {
        let mut made = None;
        self.edit(|l| {
            made = l.cut(road, span).map_err(|e| e.to_string())?;
            Ok(())
        })?;
        self.clear_points();
        Ok(made)
    }

    /// Join `road`'s own ends with a new span.
    /// Cut `road` at its point `at`, keeping all the road (see
    /// [`Layout::split`]): the two ends touch.
    pub fn split(&mut self, road: RoadId, at: usize) -> Result<Option<RoadId>, String> {
        let mut made = None;
        self.edit(|l| {
            made = l.split(road, at).map_err(|e| e.to_string())?;
            l.check().map_err(|e| e.to_string())
        })?;
        self.clear_points();
        Ok(made)
    }

    pub fn close_road(&mut self, road: RoadId) -> Result<(), String> {
        self.edit(|l| l.close(road).map_err(|e| e.to_string()))?;
        self.clear_points();
        Ok(())
    }

    /// Make the roads of ends `a` and `b` one (see [`Layout::join`]).
    pub fn join(&mut self, a: (RoadId, End), b: (RoadId, End)) -> Result<RoadId, String> {
        let mut kept = RoadId::Lap;
        self.edit(|l| {
            kept = l.join(a, b).map_err(|e| e.to_string())?;
            l.check().map_err(|e| e.to_string())
        })?;
        self.clear_points();
        Ok(kept)
    }

    /// Add a free road through `points` and select its last point.
    pub fn add_road(&mut self, points: Vec<LayoutPoint>) -> Result<usize, String> {
        let last = points.len().saturating_sub(1);
        let mut index = 0;
        self.edit(|l| {
            let RoadId::Free(i) = l.add_road(points).map_err(|e| e.to_string())? else { return Err("no road".into()) };
            index = i;
            l.check().map_err(|e| e.to_string())
        })?;
        self.select_road_point(index, last);
        Ok(index)
    }

    /// Draw free road `road` from its first point on as `look`.
    pub fn set_road_look(&mut self, road: usize, look: gx_track::layout::RoadLook) -> Result<(), String> {
        self.edit(|l| {
            let own = l.roads.get_mut(road).ok_or("no such road")?;
            own.items.looks.push(gx_track::layout::RoadLook { at: 0.0, ..look });
            Ok(())
        })
    }

    /// Extend `road` past `end` with `points` (in drawing order from it).
    pub fn extend_road(&mut self, road: RoadId, end: End, points: Vec<LayoutPoint>) -> Result<(), String> {
        self.extend_road_with(road, end, points, None)
    }

    /// [`Self::extend_road`]; the new part is drawn as `look` (its `at` is
    /// set here: where the new part begins on the road). A free road
    /// extended before its first point keeps its items where they are
    /// (they are measured from that point).
    pub fn extend_road_with(&mut self, road: RoadId, end: End, points: Vec<LayoutPoint>, look: Option<gx_track::layout::RoadLook>) -> Result<(), String> {
        self.edit(|l| {
            let (_, closed) = l.road(road).ok_or("no such road")?;
            if closed {
                return Err("this road is a loop and has no ends".into());
            }
            let spline = l.spline;
            // The road's length, and how far along it items are counted from.
            let measure = |l: &Layout| -> Result<(f64, f64), String> {
                let (own, _) = l.road(road).ok_or("no such road")?;
                let (distances, length) = gx_track::layout::point_distances(own, false, spline).ok_or("the road's points do not make a road")?;
                Ok((length, if road == RoadId::Lap { distances[l.start] } else { 0.0 }))
            };
            let (length, origin) = measure(l)?;
            let added = points.len();
            let own = l.road_points_mut(road).ok_or("no such road")?;
            match end {
                End::Last => own.extend(points),
                End::First => {
                    own.splice(0..0, points.into_iter().rev());
                    if road == RoadId::Lap {
                        l.start += added;
                    }
                }
            }
            let (new_length, new_origin) = measure(l)?;
            if let (End::First, RoadId::Free(i)) = (end, road) {
                let grown = (new_length - length) as f32;
                l.roads[i].items.remap(|d| d + grown);
            }
            if let Some(mut look) = look {
                look.at = match end {
                    End::Last => (length - origin) as f32,
                    End::First => -new_origin as f32,
                };
                match road {
                    RoadId::Lap => l.looks.push(look),
                    RoadId::Free(i) => l.roads[i].items.looks.push(look),
                }
            }
            l.check().map_err(|e| e.to_string())
        })?;
        self.clear_points();
        Ok(())
    }

    pub fn remove_road(&mut self, road: usize) -> Result<(), String> {
        self.edit(|l| l.remove_road(road).map(|_| ()).map_err(|e| e.to_string()))?;
        self.clear_points();
        Ok(())
    }

    /// Whether a gap `from`..`to` fits a closed lap of length `lap` beside
    /// the other gaps (`skip`: the one being edited).
    fn gap_fits(&self, from: f32, to: f32, lap: f32, skip: Option<usize>) -> Result<(), String> {
        let least = gx_track::generate::MIN_SECTION;
        if self.layout.open {
            return Err("the lap road is open: it already has a gap wherever a road ends".into());
        }
        if !(from.is_finite() && to.is_finite()) || to - from < least {
            return Err(format!("a gap is at least {least:.0} long"));
        }
        // The grid stands before the line and the lap's first node is just past it.
        let last = lap - gx_track::layout::GRID_APRON as f32;
        if from < least || to > last {
            return Err(format!("a gap lies between {least:.0} and {last:.0}: the start line and the grid behind it need road"));
        }
        let clash = self.layout.gaps.iter().enumerate().any(|(k, other)| Some(k) != skip && from < other.to + 1.0 && other.from < to + 1.0);
        if clash { Err("gaps cannot touch or overlap: widen the other one instead".into()) } else { Ok(()) }
    }

    /// Open a gap in the closed lap road: no road from `from` to `to`
    /// (kept sorted along the lap). Returns its index.
    pub fn add_gap(&mut self, from: f32, to: f32, lap: f32) -> Result<usize, String> {
        self.gap_fits(from, to, lap, None)?;
        let at = self.layout.gaps.partition_point(|gap| gap.from < from);
        let before = self.layout.clone();
        self.grouped(|doc| {
            doc.edit(|l| {
                l.gaps.insert(at, gx_track::generate::GapSection { from, to });
                gap_builds(&before, l)
            })?;
            // Its two road ends are nodes of the road from the start.
            doc.anchor_gap_end(at, false)?;
            doc.anchor_gap_end(at, true)?;
            Ok(at)
        })
    }

    pub fn set_gap(&mut self, k: usize, from: f32, to: f32, lap: f32) -> Result<(), String> {
        if k >= self.layout.gaps.len() {
            return Err("no such gap".into());
        }
        self.gap_fits(from, to, lap, Some(k))?;
        let before = self.layout.clone();
        self.edit(|l| {
            l.gaps[k] = gx_track::generate::GapSection { from, to };
            l.gaps.sort_by(|a, b| a.from.total_cmp(&b.from));
            gap_builds(&before, l)
        })
    }

    /// Several edits as one undo step; when `work` fails the layout is as
    /// it was before.
    fn grouped<T>(&mut self, work: impl FnOnce(&mut Self) -> Result<T, String>) -> Result<T, String> {
        let own = self.gesture.is_none();
        let before = self.layout.clone();
        self.begin_gesture();
        let result = work(self);
        if result.is_err() && self.layout != before {
            self.layout = before;
            self.touched();
        }
        if own {
            self.end_gesture();
        }
        result
    }

    /// Put a node on the lap's curve at lap distance `d` (the road keeps
    /// its shape). Gap ends that sit on control points stay on theirs.
    /// Returns the new point's index.
    fn insert_at_lap_distance(&mut self, d: f32) -> Result<usize, String> {
        let layout = &self.layout;
        let path = layout.path_of(RoadId::Lap, 4.0).ok_or("the road cannot be measured here")?;
        // Along the road from its first point, where lap distance `d` is.
        let along = (d + path.point_distances[layout.start]).rem_euclid(path.length);
        let after = path.point_distances.iter().rposition(|p| *p <= along).unwrap_or(0);
        let at = path.samples.iter().min_by(|a, b| (a.distance - along).abs().total_cmp(&(b.distance - along).abs())).ok_or("the road cannot be measured here")?;
        let node = at.point(layout.points.iter().any(|p| p.width.is_some()));
        let anchored = gap_anchors(layout);
        self.edit(|l| {
            l.points.insert(after + 1, node);
            if after < l.start {
                l.start += 1;
            }
            l.check().map_err(|e| e.to_string())?;
            // The lap's length changed a hair: ends on points go back onto them.
            let (lap, _) = lap_point_distances(l).ok_or("the road cannot be measured here")?;
            for (k, far, point) in anchored {
                let end = if far { &mut l.gaps[k].to } else { &mut l.gaps[k].from };
                *end = lap[if point > after { point + 1 } else { point }];
            }
            Ok(())
        })?;
        Ok(after + 1)
    }

    /// Make gap `k`'s end (`far`: where road begins again) a control point
    /// of the lap, so that it can be raised, lowered and moved like any
    /// other: a node goes onto the curve there (the road keeps its shape)
    /// unless one is there already. Returns the point's index.
    pub fn anchor_gap_end(&mut self, k: usize, far: bool) -> Result<usize, String> {
        let gap = *self.layout.gaps.get(k).ok_or("no such gap")?;
        if let Some(&(_, _, point)) = gap_anchors(&self.layout).iter().find(|a| (a.0, a.1) == (k, far)) {
            return Ok(point);
        }
        self.grouped(|doc| {
            let point = doc.insert_at_lap_distance(if far { gap.to } else { gap.from })?;
            doc.edit(|l| {
                let (lap, _) = lap_point_distances(l).ok_or("the road cannot be measured here")?;
                let end = if far { &mut l.gaps[k].to } else { &mut l.gaps[k].from };
                *end = lap[point];
                Ok(())
            })?;
            Ok(point)
        })
    }

    /// The lap's control points inside gap `k` (not its ends): they shape
    /// the curve the missing road would take.
    pub fn gap_nodes(&self, k: usize) -> Vec<usize> {
        let (Some(gap), Some((at, _))) = (self.layout.gaps.get(k), lap_point_distances(&self.layout)) else { return Vec::new() };
        (0..at.len()).filter(|&i| at[i] > gap.from + ON_POINT && at[i] < gap.to - ON_POINT).collect()
    }

    /// Add a node inside gap `k`, where no road is: in the middle of the
    /// widest stretch between the nodes already there. It shapes the curve
    /// between the gap's ends. Returns its index.
    pub fn add_gap_node(&mut self, k: usize) -> Result<usize, String> {
        let gap = *self.layout.gaps.get(k).ok_or("no such gap")?;
        let (at, _) = lap_point_distances(&self.layout).ok_or("the lap road is open")?;
        let mut stops: Vec<f32> = self.gap_nodes(k).into_iter().map(|i| at[i]).collect();
        stops.extend([gap.from, gap.to]);
        stops.sort_by(f32::total_cmp);
        let (a, b) = stops.windows(2).map(|w| (w[0], w[1])).max_by(|x, y| (x.1 - x.0).total_cmp(&(y.1 - y.0))).ok_or("no such gap")?;
        if b - a < 20.0 {
            return Err("there is no room for another node in this gap".into());
        }
        let point = self.insert_at_lap_distance((a + b) / 2.0)?;
        self.select_point(Some(point));
        Ok(point)
    }

    /// Open a gap in branch `k`'s route B, `from`..`to` along it from the
    /// fork (kept sorted). Refused, with the reason, where the track would
    /// no longer build. Returns its index.
    pub fn add_route_gap(&mut self, k: usize, from: f32, to: f32) -> Result<usize, String> {
        let least = gx_track::generate::MIN_SECTION;
        let branch = self.layout.branches.get(k).ok_or_else(|| format!("no branch {k}"))?;
        if !(from.is_finite() && to.is_finite()) || to - from < least {
            return Err(format!("a gap is at least {least:.0} long"));
        }
        if branch.gaps.iter().any(|other| from < other.to + 1.0 && other.from < to + 1.0) {
            return Err("gaps cannot touch or overlap: widen the other one instead".into());
        }
        let at = branch.gaps.partition_point(|gap| gap.from < from);
        let before = self.layout.clone();
        self.edit(|l| {
            l.branches[k].gaps.insert(at, gx_track::generate::GapSection { from, to });
            let builds = |layout: &Layout| layout.drivable().and_then(|(drive, _)| drive.track().map(|_| ()));
            match builds(l) {
                Err(problem) if builds(&before).is_ok() => Err(format!("no gap there: on a branch's road it must be where the two roads are apart, clear of its tubes, rail stretches and profiles ({problem})")),
                _ => Ok(()),
            }
        })?;
        Ok(at)
    }

    /// Move gap `i` of branch `k`'s route B to `from`..`to` (refused where
    /// the track would stop building, or on another gap).
    pub fn set_route_gap(&mut self, k: usize, i: usize, from: f32, to: f32) -> Result<(), String> {
        let least = gx_track::generate::MIN_SECTION;
        let branch = self.layout.branches.get(k).ok_or_else(|| format!("no branch {k}"))?;
        if i >= branch.gaps.len() {
            return Err("no such gap".into());
        }
        if !(from.is_finite() && to.is_finite()) || to - from < least {
            return Err(format!("a gap is at least {least:.0} long"));
        }
        if branch.gaps.iter().enumerate().any(|(n, other)| n != i && from < other.to + 1.0 && other.from < to + 1.0) {
            return Err("gaps cannot touch or overlap: widen the other one instead".into());
        }
        let before = self.layout.clone();
        self.edit(|l| {
            l.branches[k].gaps[i] = gx_track::generate::GapSection { from, to };
            let builds = |layout: &Layout| layout.drivable().and_then(|(drive, _)| drive.track().map(|_| ()));
            match builds(l) {
                Err(problem) if builds(&before).is_ok() => Err(format!("no gap there: on a branch's road it must be where the two roads are apart, clear of its tubes, rail stretches and profiles ({problem})")),
                _ => Ok(()),
            }
        })
    }

    pub fn remove_route_gap(&mut self, k: usize, i: usize) -> Result<(), String> {
        if self.layout.branches.get(k).is_none_or(|b| i >= b.gaps.len()) {
            return Err("no such gap".into());
        }
        self.edit(|l| {
            l.branches[k].gaps.remove(i);
            Ok(())
        })
    }

    pub fn remove_gap(&mut self, k: usize) -> Result<(), String> {
        if k >= self.layout.gaps.len() {
            return Err("no such gap".into());
        }
        self.edit(|l| {
            l.gaps.remove(k);
            Ok(())
        })
    }

    /// Jump plates before the gaps of an incomplete track (see
    /// [`Layout::drivable`]).
    /// The lap distance of point `i` of the lap road (from the start line,
    /// negative before it on an open one).
    pub fn lap_distance_of(&self, i: usize) -> Option<f32> {
        let layout = &self.layout;
        if !layout.open {
            return lap_point_distances(layout)?.0.get(i).copied();
        }
        let (from_first, _) = measure(&layout.points, false, layout.spline)?;
        Some((from_first.get(i)? - from_first.get(layout.start)?) as f32)
    }

    /// Where the race ends: a goal on the lap road, the end of free road
    /// `road`, or neither (the start line).
    pub fn set_goal(&mut self, goal: Option<gx_track::goal::Goal>, road: Option<usize>) -> Result<(), String> {
        if road.is_some_and(|r| self.layout.roads.get(r).is_none_or(|road| road.closed)) {
            return Err("the goal goes at the end of a road that has ends".into());
        }
        if road.is_some_and(|r| self.layout.roads[r].ground) {
            return Err("the game does not follow solid ground: a road to the goal is a plain one".into());
        }
        if road.is_some() && self.layout.open {
            return Err("the road to the goal leaves a closed lap: close the lap road first".into());
        }
        self.edit(|l| {
            l.goal = goal;
            for (r, free) in l.roads.iter_mut().enumerate() {
                free.goal = Some(r) == road;
            }
            Ok(())
        })
    }

    /// Make point `node` of the lap road the start line ([`Layout::start_at`]).
    pub fn start_at(&mut self, node: usize) -> Result<Vec<String>, String> {
        let mut notes = Vec::new();
        self.edit(|l| {
            notes = l.start_at(node)?;
            Ok(())
        })?;
        self.select_point(Some(self.layout.start));
        Ok(notes)
    }

    /// [`Self::start_at`] a place of the closed lap: a node is put there.
    pub fn start_at_lap_distance(&mut self, d: f32) -> Result<Vec<String>, String> {
        self.grouped(|doc| {
            let path = doc.layout.path_of(RoadId::Lap, 4.0).ok_or("the road cannot be measured here")?;
            let start = path.point_distances.get(doc.layout.start).copied().unwrap_or(0.0);
            let node = doc.node_at_road_distance(RoadId::Lap, (d + start).rem_euclid(path.length.max(1.0)))?;
            doc.start_at(node)
        })
    }

    pub fn set_jump_at_ends(&mut self, on: bool) -> Result<(), String> {
        self.edit(|l| {
            l.jump_at_ends = on;
            Ok(())
        })
    }

    pub fn set_road_hidden(&mut self, road: usize, hidden: bool) -> Result<(), String> {
        if road >= self.layout.roads.len() {
            return Err("no such road".into());
        }
        self.edit(|l| {
            l.roads[road].hidden = hidden;
            Ok(())
        })
    }

    /// Lay free road `road` as solid ground, or not.
    pub fn set_road_ground(&mut self, road: usize, ground: bool) -> Result<(), String> {
        let own = self.layout.roads.get(road).ok_or("no such road")?;
        if ground && own.goal {
            return Err("the goal is at the end of this road, and the game does not follow solid ground: put the goal elsewhere first".into());
        }
        if ground && own.items.sections.iter().any(|s| !s.hidden) {
            return Err("solid ground cannot be a tube: take the tube off this road first".into());
        }
        self.edit(|l| {
            l.roads[road].ground = ground;
            // (Only solid ground can move.)
            l.roads[road].motion = l.roads[road].motion.filter(|_| ground);
            Ok(())
        })
    }

    /// How solid ground `road` moves (`None`: it lies still).
    pub fn set_road_motion(&mut self, road: usize, motion: Option<gx_track::motion::Motion>) -> Result<(), String> {
        let own = self.layout.roads.get(road).ok_or("no such road")?;
        if motion.is_some() && !own.ground {
            return Err("only a road laid as solid ground can move".into());
        }
        self.edit(|l| {
            l.roads[road].motion = motion;
            Ok(())
        })
    }

    /// Lay branch `k` as solid ground, or not.
    pub fn set_branch_ground(&mut self, k: usize, ground: bool) -> Result<(), String> {
        let own = self.layout.branches.get(k).ok_or("no such branch")?;
        if ground && own.sections.iter().any(|s| !s.hidden) {
            return Err("solid ground cannot be a tube: take the tube off this branch first".into());
        }
        self.edit(|l| {
            l.branches[k].ground = ground;
            Ok(())
        })
    }

    pub fn set_road_width(&mut self, road: usize, width: Option<f32>) -> Result<(), String> {
        if road >= self.layout.roads.len() {
            return Err("no such road".into());
        }
        if width.is_some_and(|w| !(w.is_finite() && w > 0.0 && w <= 1000.0)) {
            return Err("width must be in (0, 1000]".into());
        }
        self.edit(|l| {
            l.roads[road].width = width;
            Ok(())
        })
    }

    pub fn set_width(&mut self, width: f32) -> Result<(), String> {
        if !(width.is_finite() && width > 0.0 && width <= 1000.0) {
            return Err("width must be in (0, 1000]".into());
        }
        self.edit(|l| {
            l.width = width;
            Ok(())
        })
    }

    pub fn set_node_spacing(&mut self, spacing: f32) -> Result<(), String> {
        if !(spacing.is_finite() && (5.0..=1000.0).contains(&spacing)) {
            return Err("node spacing must be in [5, 1000]".into());
        }
        self.edit(|l| {
            l.node_spacing = spacing;
            Ok(())
        })
    }

    pub fn set_spline(&mut self, spline: SplineKind) -> Result<(), String> {
        if self.layout.fine && spline != SplineKind::Cubic {
            return Err("this road follows an in-game course's: its points are fitted for the cubic curve".into());
        }
        self.edit(|l| {
            l.spline = spline;
            Ok(())
        })
    }

    /// Replace the track's editable AI racing line settings (one undo step).
    pub fn set_ai_line(&mut self, ai_line: gx_track::ai_line::AiLineSettings) -> Result<(), String> {
        self.edit(|l| {
            l.ai_line = ai_line;
            Ok(())
        })
    }

    /// Replace each object in `updates` using its own `(ObjectId, pos, yaw)` payload (one undo step).
    pub fn edit_objects_by_id(
        &mut self,
        updates: &[(crate::objects::ObjectId, [f32; 3], f32)],
        mut f: impl FnMut(&mut [f32; 3], &mut f32, &mut f32, [f32; 3], f32),
    ) -> Result<(), String> {
        if updates.is_empty() {
            return Ok(());
        }
        self.edit(|l| {
            for &(id, np, ny) in updates {
                objects::change_place(l, id, |m| f(m.position, m.yaw, m.scale, np, ny));
            }
            Ok(())
        })
    }

    /// Update vertical pitch (degrees) for each `(ObjectId, new_pitch)` in one undo step.
    pub fn edit_objects_pitch(&mut self, updates: &[(crate::objects::ObjectId, f32)]) -> Result<(), String> {
        if updates.is_empty() {
            return Ok(());
        }
        self.edit(|l| {
            for &(id, np) in updates {
                let p = (np + 180.0).rem_euclid(360.0) - 180.0;
                objects::change_place(l, id, |m| *m.pitch = p);
            }
            Ok(())
        })
    }

    /// Replace the track's venue atmosphere (skybox, fog, lighting) in one undo step.
    pub fn set_atmosphere(&mut self, atmosphere: gx_track::atmosphere::VenueAtmosphere) -> Result<(), String> {
        self.edit(|l| {
            l.atmosphere = atmosphere;
            Ok(())
        })
    }

    /// Update the sky and the Studio settings together (one undo step).
    pub fn set_world(&mut self, atmosphere: gx_track::atmosphere::VenueAtmosphere, studio: gx_track::stage_studio::StageStudio) -> Result<(), String> {
        self.edit(|l| {
            (l.atmosphere, l.studio) = (atmosphere, studio);
            Ok(())
        })
    }

    /// Update the track's Studio settings (one undo step).
    pub fn set_studio(&mut self, studio: gx_track::stage_studio::StageStudio) -> Result<(), String> {
        self.edit(|l| {
            l.studio = studio;
            Ok(())
        })
    }

    /// Update `roll` (degrees) on one or more placed objects.
    pub fn edit_objects_roll(&mut self, updates: &[(crate::objects::ObjectId, f32)]) -> Result<(), String> {
        if updates.is_empty() {
            return Ok(());
        }
        self.edit(|l| {
            for &(id, nr) in updates {
                let r = (nr + 180.0).rem_euclid(360.0) - 180.0;
                objects::change_place(l, id, |m| *m.roll = r);
            }
            Ok(())
        })
    }

    /// Update non-uniform `scale_xyz` on one or more placed objects.
    pub fn edit_objects_scale_xyz(&mut self, updates: &[(crate::objects::ObjectId, Option<[f32; 3]>)]) -> Result<(), String> {
        if updates.is_empty() {
            return Ok(());
        }
        self.edit(|l| {
            for &(id, sxyz) in updates {
                objects::change_place(l, id, |m| *m.scale_xyz = sxyz);
            }
            Ok(())
        })
    }

    /// Apply an asset-field change, refusing it (with the reason) when the
    /// layout's asset checks would fail; empty paths mean "none".
    /// Paint areas of road with a texture (one undo step): each on the lap
    /// road (`None`) or on a branch's road (its index; distances from the
    /// fork). An area on a branch that is not there is refused.
    pub fn add_paint(&mut self, areas: Vec<(Option<usize>, gx_track::layout::Paint)>) -> Result<(), String> {
        if let Some(k) = areas.iter().filter_map(|(route, _)| *route).find(|&k| k >= self.layout.branches.len()) {
            return Err(format!("there is no branch {k}"));
        }
        self.edit_assets(|l| {
            for (route, paint) in areas {
                match route {
                    None => l.paint.push(paint),
                    Some(k) => l.branches[k].paint.push(paint),
                }
            }
        })
    }

    /// Add `design` to the track's designs.
    #[cfg(test)]
    pub fn add_design(&mut self, design: gx_track::layout::Design) -> Result<(), String> {
        self.edit_assets(|l| l.designs.push(design))
    }

    /// Delete design `index` and take it off the road wherever it is used.
    pub fn remove_design(&mut self, index: usize) -> Result<(), String> {
        let name = self.layout.designs.get(index).ok_or("there is no such design")?.name.clone();
        self.edit_assets(|l| {
            l.designs.remove(index);
            l.design_uses.retain(|u| u.design != name);
        })
    }

    /// Rename design `index`; the places it is used follow.
    pub fn rename_design(&mut self, index: usize, name: &str) -> Result<(), String> {
        let old = self.layout.designs.get(index).ok_or("there is no such design")?.name.clone();
        if self.layout.designs.iter().any(|d| d.name == name) {
            return Err(format!("there is already a design {name:?}"));
        }
        self.edit_assets(|l| {
            l.designs[index].name = name.to_string();
            for used in l.design_uses.iter_mut().filter(|u| u.design == old) {
                used.design = name.to_string();
            }
        })
    }

    /// Show or hide mesh `part` of design `index`.
    pub fn set_design_part_hidden(&mut self, index: usize, part: usize, hidden: bool) -> Result<(), String> {
        if self.layout.designs.get(index).and_then(|d| d.parts.get(part)).is_none() {
            return Err("there is no such mesh".into());
        }
        self.edit_assets(|l| l.designs[index].parts[part].hidden = hidden)
    }

    /// Change mesh `part` of design `index` (its place, size, tiling or
    /// textures): one undo step.
    pub fn edit_design_part(&mut self, index: usize, part: usize, change: impl FnOnce(&mut gx_track::layout::DesignPart)) -> Result<(), String> {
        if self.layout.designs.get(index).and_then(|d| d.parts.get(part)).is_none() {
            return Err("there is no such mesh".into());
        }
        self.edit_assets(|l| change(&mut l.designs[index].parts[part]))
    }

    /// Draw a design on a stretch of the lap road; a use it overlaps is
    /// replaced where they overlap is not attempted: overlapping an
    /// earlier use is refused.
    pub fn add_design_use(&mut self, used: gx_track::layout::DesignUse) -> Result<(), String> {
        if self.layout.design_uses.iter().any(|u| !u.hidden && u.from < used.to && used.from < u.to) {
            return Err("another look is already drawn on part of that stretch".into());
        }
        self.edit_assets(|l| l.design_uses.push(used))
    }

    /// Draw the lap road from `from` to `to` with `design` (`None`: as the
    /// plain road) in place of what it is drawn with there: one step. A
    /// design with the same parts as one the track has is that one; another
    /// gets a name of its own. The designs named in `spare` go when nothing
    /// is drawn with them any more. Returns the design's name.
    pub fn draw_stretch(&mut self, design: Option<gx_track::layout::Design>, from: f32, to: f32, spare: &[String]) -> Result<Option<String>, String> {
        if !(from.is_finite() && to.is_finite()) || from < 0.0 || to - from < 4.0 {
            return Err("a look needs at least 4 units of road, from the start line on".into());
        }
        let mut name = None;
        self.edit_assets(|l| {
            l.clear_road_look(from, to);
            let uses = &l.design_uses;
            l.designs.retain(|d| !spare.contains(&d.name) || uses.iter().any(|u| u.design == d.name));
            if let Some(mut design) = design {
                let known = l.designs.iter().find(|d| d.parts == design.parts).map(|d| d.name.clone());
                let used = known.clone().unwrap_or_else(|| free_design_name(&l.designs, &design.name));
                if known.is_none() {
                    design.name = used.clone();
                    l.designs.push(design);
                }
                l.design_uses.push(gx_track::layout::DesignUse { design: used.clone(), from, to, adjust: None, hidden: false });
                name = Some(used);
            }
        })?;
        Ok(name)
    }

    /// Take design use `index` off the road.
    pub fn remove_design_use(&mut self, index: usize) -> Result<(), String> {
        if index >= self.layout.design_uses.len() {
            return Err("there is no such use".into());
        }
        self.edit_assets(|l| {
            l.design_uses.remove(index);
        })
    }

    /// Take retail road look `index` off `road` (the generated road is
    /// drawn there again).
    pub fn remove_look(&mut self, road: RoadId, index: usize) -> Result<(), String> {
        self.edit(|l| {
            let looks = match road {
                RoadId::Lap => &mut l.looks,
                RoadId::Free(i) => &mut l.roads.get_mut(i).ok_or("no such road")?.items.looks,
            };
            if index >= looks.len() {
                return Err("there is no such look".into());
            }
            looks.remove(index);
            Ok(())
        })
    }

    /// Remove painted areas: each the road it is on (as [`Self::add_paint`])
    /// and its place in that road's list.
    pub fn remove_paint(&mut self, painted: &[(Option<usize>, usize)]) -> Result<(), String> {
        self.edit_assets(|l| {
            let drop = |list: &mut Vec<gx_track::layout::Paint>, route: Option<usize>| {
                let mut n = 0;
                list.retain(|_| {
                    n += 1;
                    !painted.contains(&(route, n - 1))
                });
            };
            drop(&mut l.paint, None);
            for (k, branch) in l.branches.iter_mut().enumerate() {
                drop(&mut branch.paint, Some(k));
            }
        })
    }

    /// Change painted area `index` of the lap road (`None`) or of a
    /// branch's road: its place, texture, tiling or colours. One undo step.
    pub fn edit_paint(&mut self, route: Option<usize>, index: usize, change: impl FnOnce(&mut gx_track::layout::Paint)) -> Result<(), String> {
        let list = match route {
            None => &self.layout.paint,
            Some(k) => self.layout.branches.get(k).map_or(&[][..], |b| b.paint.as_slice()),
        };
        if index >= list.len() {
            return Err("there is no such painted area".into());
        }
        self.edit_assets(|l| match route {
            None => change(&mut l.paint[index]),
            Some(k) => change(&mut l.branches[k].paint[index]),
        })
    }

    /// Change design use `index` (its stretch, its design or its colours);
    /// it may not come to lie over another use. One undo step.
    pub fn edit_design_use(&mut self, index: usize, change: impl FnOnce(&mut gx_track::layout::DesignUse)) -> Result<(), String> {
        let mut used = self.layout.design_uses.get(index).cloned().ok_or("there is no such use")?;
        change(&mut used);
        if !(used.from.is_finite() && used.to.is_finite()) || used.to - used.from < 4.0 || used.from < 0.0 {
            return Err("a look needs at least 4 units of road, from the start line on".into());
        }
        if !self.layout.designs.iter().any(|d| d.name == used.design) {
            return Err(format!("there is no design {:?}", used.design));
        }
        if self.layout.design_uses.iter().enumerate().any(|(i, u)| i != index && !u.hidden && u.from < used.to && used.from < u.to) {
            return Err("another look is already drawn on part of that stretch".into());
        }
        self.edit_assets(|l| l.design_uses[index] = used)
    }

    fn edit_assets(&mut self, change: impl FnOnce(&mut Layout)) -> Result<(), String> {
        self.edit(|l| {
            change(l);
            for texture in [&mut l.road_texture, &mut l.barrier_texture] {
                if texture.as_ref().and_then(TextureRef::png).is_some_and(|p| p.trim().is_empty()) {
                    *texture = None;
                }
            }
            match l.asset_problems().into_iter().next() {
                Some(problem) => Err(problem),
                None => Ok(()),
            }
        })
    }

    /// The road texture (`None` clears it).
    pub fn set_road_texture_ref(&mut self, texture: Option<TextureRef>) -> Result<(), String> {
        self.edit_assets(|l| l.road_texture = texture)
    }

    /// The barrier texture (`None` clears it).
    pub fn set_barrier_texture_ref(&mut self, texture: Option<TextureRef>) -> Result<(), String> {
        self.edit_assets(|l| l.barrier_texture = texture)
    }

    /// World units per road-texture repeat (`None` = the road width).
    pub fn set_road_tile(&mut self, tile: Option<[f32; 2]>) -> Result<(), String> {
        self.edit_assets(|l| l.road_texture_tile = tile)
    }

    /// Add a scenery model; returns its index.
    pub fn add_scenery(&mut self, item: gx_track::layout::Scenery) -> Result<usize, String> {
        self.edit_assets(|l| l.scenery.push(item))?;
        Ok(self.layout.scenery.len() - 1)
    }

    pub fn set_scenery(&mut self, k: usize, item: gx_track::layout::Scenery) -> Result<(), String> {
        if k >= self.layout.scenery.len() {
            return Err(format!("no scenery {k}"));
        }
        self.edit_assets(|l| l.scenery[k] = item)
    }

    /// Place a retail model from another stage; returns its index.
    pub fn add_retail_scenery(&mut self, item: gx_track::layout::PlacedModel) -> Result<usize, String> {
        self.edit_assets(|l| l.retail_scenery.push(item))?;
        Ok(self.layout.retail_scenery.len() - 1)
    }

    pub fn set_retail_scenery(&mut self, k: usize, item: gx_track::layout::PlacedModel) -> Result<(), String> {
        if k >= self.layout.retail_scenery.len() {
            return Err(format!("no retail scenery {k}"));
        }
        self.edit_assets(|l| l.retail_scenery[k] = item)
    }

    /// Give several of the game's models their behaviour, as one step.
    pub fn set_behaviors(&mut self, changes: Vec<(usize, gx_track::stage_studio::ObjectBehavior)>) -> Result<(), String> {
        if changes.iter().any(|&(k, _)| k >= self.layout.retail_scenery.len()) {
            return Err("an object to change no longer exists".into());
        }
        self.edit_assets(|l| {
            for (k, behavior) in changes {
                l.retail_scenery[k].behavior = behavior;
            }
        })
    }

    /// Place `asset` at `position` (yaw 0, scale 1); returns its id.
    pub fn add_object(&mut self, asset: &Asset, position: [f32; 3]) -> Result<ObjectId, String> {
        match asset {
            Asset::Retail { stage, model } => {
                let item = PlacedModel { stage: *stage, model: model.clone(), position, yaw: 0.0, pitch: 0.0, roll: 0.0, scale: 1.0, scale_xyz: None, behavior: Default::default(), hidden: false };
                self.add_retail_scenery(item).map(ObjectId::Retail)
            }
            Asset::Glb(path) => self.add_scenery(Scenery { model: path.clone(), position, yaw: 0.0, pitch: 0.0, roll: 0.0, scale: 1.0, scale_xyz: None, bake_collision: false, behavior: Default::default() }).map(ObjectId::Glb),
        }
    }

    /// Give every object in `ids` the model `asset`, keeping position, yaw,
    /// scale (and hidden, between retail entries). One undo step. Returns
    /// the objects' new ids in the order of `ids`.
    pub fn replace_objects(&mut self, ids: &[ObjectId], asset: &Asset) -> Result<Vec<ObjectId>, String> {
        let Some(placed) = ids.iter().map(|&id| objects::object_asset(&self.layout, id)).collect::<Option<Vec<_>>>() else {
            return Err("an object to replace no longer exists".into());
        };
        if matches!(asset, Asset::Glb(_)) && placed.iter().any(|o| o.4) {
            return Err("a hidden retail model cannot become a .glb (.glb scenery has no Hide); unhide it first".into());
        }
        let mut out = Vec::new();
        self.edit_assets(|l| {
            // (A course's own object stays in the course, hidden.)
            for &id in ids {
                if let ObjectId::Course(k) = id {
                    l.change_course_object(k, |place| place.hidden = true);
                }
            }
            // Remove every replaced entry (highest index first), then append.
            let mut retail: Vec<usize> = ids.iter().filter_map(|id| if let ObjectId::Retail(k) = id { Some(*k) } else { None }).collect();
            let mut glb: Vec<usize> = ids.iter().filter_map(|id| if let ObjectId::Glb(k) = id { Some(*k) } else { None }).collect();
            retail.sort_unstable();
            retail.dedup();
            glb.sort_unstable();
            glb.dedup();
            for &k in retail.iter().rev() {
                l.retail_scenery.remove(k);
            }
            for &k in glb.iter().rev() {
                l.scenery.remove(k);
            }
            for (_, position, yaw, scale, hidden) in placed {
                match asset {
                    Asset::Retail { stage, model } => {
                        l.retail_scenery.push(PlacedModel { stage: *stage, model: model.clone(), position, yaw, pitch: 0.0, roll: 0.0, scale, scale_xyz: None, behavior: Default::default(), hidden });
                        out.push(ObjectId::Retail(l.retail_scenery.len() - 1));
                    }
                    Asset::Glb(path) => {
                        l.scenery.push(Scenery { model: path.clone(), position, yaw, pitch: 0.0, roll: 0.0, scale, scale_xyz: None, bake_collision: false, behavior: Default::default() });
                        out.push(ObjectId::Glb(l.scenery.len() - 1));
                    }
                }
            }
        })?;
        Ok(out)
    }
    /// Remove every object in `ids` (one undo step). One of the in-game
    /// course's own is hidden: it can be shown or put back again.
    pub fn remove_objects(&mut self, ids: &[ObjectId]) -> Result<(), String> {
        if ids.iter().any(|&id| objects::object_asset(&self.layout, id).is_none()) {
            return Err("an object to remove no longer exists".into());
        }
        self.edit_assets(|l| {
            for &id in ids {
                if let ObjectId::Course(k) = id {
                    l.change_course_object(k, |place| place.hidden = true);
                }
            }
            let mut retail: Vec<usize> = ids.iter().filter_map(|id| if let ObjectId::Retail(k) = id { Some(*k) } else { None }).collect();
            let mut glb: Vec<usize> = ids.iter().filter_map(|id| if let ObjectId::Glb(k) = id { Some(*k) } else { None }).collect();
            retail.sort_unstable();
            retail.dedup();
            glb.sort_unstable();
            glb.dedup();
            for k in retail.into_iter().rev() {
                l.retail_scenery.remove(k);
            }
            for k in glb.into_iter().rev() {
                l.scenery.remove(k);
            }
        })
    }

    /// Move the objects by `delta` and turn them `turn` degrees, inside a
    /// gesture (the caller ends it; see `end_gesture`).
    /// Copy every object in `ids`, each copy moved by `offset`; returns the
    /// copies' ids (one undo step, or part of the open gesture).
    pub fn duplicate_objects(&mut self, ids: &[ObjectId], offset: [f32; 3]) -> Result<Vec<ObjectId>, String> {
        if ids.is_empty() || ids.iter().any(|&id| objects::object_asset(&self.layout, id).is_none()) {
            return Err("an object to copy no longer exists".into());
        }
        let mut out = Vec::new();
        self.edit_assets(|l| {
            for &id in ids {
                match id {
                    ObjectId::Retail(k) => {
                        let mut copy = l.retail_scenery[k].clone();
                        (0..3).for_each(|a| copy.position[a] += offset[a]);
                        l.retail_scenery.push(copy);
                        out.push(ObjectId::Retail(l.retail_scenery.len() - 1));
                    }
                    ObjectId::Glb(k) => {
                        let mut copy = l.scenery[k].clone();
                        (0..3).for_each(|a| copy.position[a] += offset[a]);
                        l.scenery.push(copy);
                        out.push(ObjectId::Glb(l.scenery.len() - 1));
                    }
                    ObjectId::Course(k) => {
                        let Some(mut copy) = objects::course_model(l, k) else { continue };
                        (0..3).for_each(|a| copy.position[a] += offset[a]);
                        l.retail_scenery.push(copy);
                        out.push(ObjectId::Retail(l.retail_scenery.len() - 1));
                    }
                }
            }
        })?;
        Ok(out)
    }

    /// Have the course's own objects among `ids` as the course has them.
    pub fn put_back_objects(&mut self, ids: &[ObjectId]) -> Result<(), String> {
        let slots: Vec<usize> = ids.iter().filter_map(|id| if let ObjectId::Course(k) = id { Some(*k) } else { None }).collect();
        self.edit_assets(|l| l.put_back_course_objects(&slots))
    }

    /// Change objects in place: `change(position, yaw, scale)` for each.
    pub fn edit_objects(&mut self, ids: &[ObjectId], change: impl Fn(&mut [f32; 3], &mut f32, &mut f32)) -> Result<(), String> {
        if ids.iter().any(|&id| objects::object_asset(&self.layout, id).is_none()) {
            return Err("an object to change no longer exists".into());
        }
        self.edit_assets(|l| {
            for &id in ids {
                objects::change_place(l, id, |m| change(m.position, m.yaw, m.scale));
            }
        })
    }

    /// Hide or show retail models (kept in the track, left out of builds).
    pub fn set_objects_hidden(&mut self, ids: &[ObjectId], hidden: bool) -> Result<(), String> {
        self.edit_assets(|l| {
            for &id in ids {
                match id {
                    ObjectId::Retail(k) => l.retail_scenery.get_mut(k).into_iter().for_each(|m| m.hidden = hidden),
                    ObjectId::Course(k) => drop(l.change_course_object(k, |place| place.hidden = hidden)),
                    ObjectId::Glb(_) => {}
                }
            }
        })
    }

    pub fn nudge_objects(&mut self, ids: &[ObjectId], delta: [f32; 3], turn: f32) -> Result<(), String> {
        if ids.iter().any(|&id| objects::object_asset(&self.layout, id).is_none()) {
            return Err("an object to move no longer exists".into());
        }
        let opened = self.gesture.is_none();
        self.begin_gesture();
        let result = self.edit_assets(|l| {
            for &id in ids {
                objects::change_place(l, id, |m| {
                    (0..3).for_each(|axis| m.position[axis] += delta[axis]);
                    [*m.pitch, *m.yaw, *m.roll] = objects::turned([*m.pitch, *m.yaw, *m.roll], [0.0, 1.0, 0.0], turn);
                });
            }
        });
        self.close_refused_nudge(opened, &result);
        result
    }

    /// Turn each object `degrees` about the world's `axis` through its own
    /// place ([`objects::turned`]), inside a gesture.
    pub fn turn_objects(&mut self, ids: &[ObjectId], axis: [f32; 3], degrees: f32) -> Result<(), String> {
        let opened = self.gesture.is_none();
        self.begin_gesture();
        let result = self.edit_assets(|l| {
            for &id in ids {
                objects::change_place(l, id, |m| [*m.pitch, *m.yaw, *m.roll] = objects::turned([*m.pitch, *m.yaw, *m.roll], axis, degrees));
            }
        });
        self.close_refused_nudge(opened, &result);
        result
    }

    /// A refused nudge that opened the gesture closes it again, so later
    /// edits keep their own undo steps.
    fn close_refused_nudge(&mut self, opened: bool, result: &Result<(), String>) {
        if opened && result.is_err() {
            self.gesture = None;
        }
    }

    /// Move control point `index` by `delta` and bank it `bank` degrees more,
    /// inside a gesture.
    pub fn nudge_point(&mut self, index: usize, delta: [f32; 3], bank: f32) -> Result<(), String> {
        self.check_index(index)?;
        let p = self.layout.points[index];
        let opened = self.gesture.is_none();
        self.begin_gesture();
        let result = self.edit(|l| {
            Self::place(l, index, [p.x + delta[0], p.y + delta[1], p.z + delta[2]])?;
            Self::bank(l, index, p.bank + bank)
        });
        self.close_refused_nudge(opened, &result);
        result
    }

    /// Move control point `point` (of any road) by `delta` and bank it
    /// `bank` degrees more, inside a gesture.
    pub fn nudge_point_ref(&mut self, point: PointRef, delta: [f32; 3], bank: f32) -> Result<(), String> {
        match point {
            PointRef::Main(i) => self.nudge_point(i, delta, bank),
            PointRef::Route(k, i) => self.nudge_route_point(k, i, delta, bank),
            PointRef::Road(r, i) => {
                let p = *self.layout.roads.get(r).and_then(|road| road.points.get(i)).ok_or("no such road point")?;
                self.set_road_point_live(RoadId::Free(r), i, [p.x + delta[0], p.y + delta[1], p.z + delta[2]]).and_then(|()| self.set_road_bank_live(RoadId::Free(r), i, p.bank + bank))
            }
        }
    }

    /// Move route point `i` of branch `k` by `delta` and bank it `bank`
    /// degrees more, inside a gesture.
    pub fn nudge_route_point(&mut self, k: usize, i: usize, delta: [f32; 3], bank: f32) -> Result<(), String> {
        let p = self.route_point_of(k, i)?;
        let mut branch = self.layout.branches[k].clone();
        branch.points[i] = RoutePoint { x: p.x + delta[0], y: p.y + delta[1], z: p.z + delta[2], bank: p.bank + bank, width: p.width };
        let opened = self.gesture.is_none();
        self.begin_gesture();
        let result = self.set_branch(k, branch);
        self.close_refused_nudge(opened, &result);
        result
    }

    pub fn add_dash(&mut self, at: f32) -> usize {
        let plate = DashPlate { at, lateral: 0.0, length: 20.0, width: 20.0, hidden: false };
        let _ = self.edit(|l| {
            l.effects.dash.push(plate);
            Ok(())
        });
        // (A road that cannot carry one refused it.)
        let Some(k) = self.layout.effects.dash.len().checked_sub(1) else { return 0 };
        self.select_effect(Some(EffectRef::Dash(k)));
        k
    }

    fn check_dash(&self, k: usize, plate: &DashPlate) -> Result<(), String> {
        finite(&[plate.at, plate.lateral, plate.length, plate.width])?;
        if !(plate.length > 0.0 && plate.width > 0.0 && (-1.0..=1.0).contains(&plate.lateral)) {
            return Err("a dash plate needs positive size and lateral in [-1, 1]".into());
        }
        if k >= self.layout.effects.dash.len() {
            return Err(format!("no dash plate {k}"));
        }
        Ok(())
    }

    pub fn set_dash(&mut self, k: usize, plate: DashPlate) -> Result<(), String> {
        self.check_dash(k, &plate)?;
        self.edit(|l| {
            l.effects.dash[k] = plate;
            Ok(())
        })
    }

    /// `set_dash` inside a drag gesture.
    pub fn set_dash_live(&mut self, k: usize, plate: DashPlate) -> Result<(), String> {
        self.check_dash(k, &plate)?;
        self.begin_gesture();
        self.set_dash(k, plate)
    }

    pub fn remove_dash(&mut self, k: usize) {
        self.remove_items(&[EffectRef::Dash(k)]);
    }

    pub fn add_recover(&mut self, from: f32, to: f32) -> usize {
        let strip = RecoverStrip { from, to, side: Side::Both, width: None, lateral: None, hidden: false };
        let _ = self.edit(|l| {
            l.effects.recover.push(strip);
            Ok(())
        });
        // (A road that cannot carry one refused it.)
        let Some(k) = self.layout.effects.recover.len().checked_sub(1) else { return 0 };
        self.select_effect(Some(EffectRef::Recover(k)));
        k
    }

    fn check_recover(&self, k: usize, strip: &RecoverStrip) -> Result<(), String> {
        finite(&[strip.from, strip.to, strip.width.unwrap_or(1.0)])?;
        if strip.to <= strip.from {
            return Err("a recover strip must end after it starts".into());
        }
        if k >= self.layout.effects.recover.len() {
            return Err(format!("no recover strip {k}"));
        }
        Ok(())
    }

    pub fn set_recover(&mut self, k: usize, strip: RecoverStrip) -> Result<(), String> {
        self.check_recover(k, &strip)?;
        self.edit(|l| {
            l.effects.recover[k] = strip;
            Ok(())
        })
    }

    /// `set_recover` inside a drag gesture.
    pub fn set_recover_live(&mut self, k: usize, strip: RecoverStrip) -> Result<(), String> {
        self.check_recover(k, &strip)?;
        self.begin_gesture();
        self.set_recover(k, strip)
    }

    pub fn remove_recover(&mut self, k: usize) {
        self.remove_items(&[EffectRef::Recover(k)]);
    }

    /// Append a pipe section (radius 60, transitions 150, 1700 long), 1500
    /// into the lap or 600 past the previous section's exit transition, as
    /// raced in rung 4d. Ordering and fit are the preview's to report.
    pub fn add_section(&mut self) -> Result<usize, String> {
        let from = self.layout.sections.last().map_or(1500.0, |s| s.to + 2.0 * s.ramp() + 600.0);
        let section = ShapeSection { from, to: from + 1700.0, shape: Shape::Pipe { radius: 60.0 }, transition: 150.0, hidden: false, sizes: Vec::new() };
        self.edit(|l| {
            l.sections.push(section);
            Ok(())
        })?;
        let k = self.layout.sections.len() - 1;
        self.select_effect(Some(EffectRef::Section(k)));
        Ok(k)
    }

    /// `set_section` inside a drag gesture.
    pub fn set_section_live(&mut self, k: usize, section: ShapeSection) -> Result<(), String> {
        self.begin_gesture();
        self.set_section(k, section)
    }

    #[cfg(test)]
    /// A dash plate centred at lap `distance`, selected.
    pub fn add_dash_at(&mut self, distance: f32) -> usize {
        self.add_dash(distance)
    }

    #[cfg(test)]
    /// A 300-long recover strip centred at lap `distance` (starting no
    /// earlier than the line), selected.
    pub fn add_recover_at(&mut self, distance: f32) -> usize {
        let from = (distance - 150.0).max(0.0);
        self.add_recover(from, from + 300.0)
    }

    #[cfg(test)]
    /// A 1700-long `shape` section with 150 ramps starting at lap
    /// `distance`, kept in lap order and selected.
    pub fn add_section_at(&mut self, distance: f32, shape: Shape) -> Result<usize, String> {
        finite(&[distance])?;
        let transition = if matches!(shape, Shape::Tunnel { .. }) { 0.0 } else { 150.0 };
        let section = ShapeSection { from: distance, to: distance + 1700.0, shape, transition, hidden: false, sizes: Vec::new() };
        let k = self.layout.sections.partition_point(|s| s.from < distance);
        self.edit(|l| {
            l.sections.insert(k, section);
            Ok(())
        })?;
        self.select_effect(Some(EffectRef::Section(k)));
        Ok(k)
    }

    /// A 120-long patch of surface `layer` (a named kind) starting at lap
    /// `distance`, across the whole road centre, selected.
    pub fn add_surface_at(&mut self, distance: f32, layer: usize) -> Result<usize, String> {
        let patch = SurfacePatch { layer, from: distance.max(0.0), to: distance.max(0.0) + 120.0, lateral: 0.0, width: 20.0, hidden: false };
        Self::check_surface(&patch)?;
        self.edit(|l| {
            l.effects.surfaces.push(patch);
            Ok(())
        })?;
        let k = self.layout.effects.surfaces.len() - 1;
        self.select_effect(Some(EffectRef::Surface(k)));
        Ok(k)
    }

    fn check_surface(patch: &SurfacePatch) -> Result<(), String> {
        finite(&[patch.from, patch.to, patch.lateral, patch.width])?;
        if surface_name(patch.layer).is_none() {
            return Err("a surface is jump, ice, dirt or damage".into());
        }
        if !(patch.to > patch.from && patch.width > 0.0 && (-1.0..=1.0).contains(&patch.lateral)) {
            return Err("a surface must end after it starts, with positive width and across in [-1, 1]".into());
        }
        Ok(())
    }

    pub fn set_surface(&mut self, k: usize, patch: SurfacePatch) -> Result<(), String> {
        if k >= self.layout.effects.surfaces.len() {
            return Err(format!("no surface {k}"));
        }
        Self::check_surface(&patch)?;
        self.edit(|l| {
            l.effects.surfaces[k] = patch;
            Ok(())
        })
    }

    /// `set_surface` inside a drag gesture.
    pub fn set_surface_live(&mut self, k: usize, patch: SurfacePatch) -> Result<(), String> {
        self.begin_gesture();
        self.set_surface(k, patch)
    }

    pub fn remove_surface(&mut self, k: usize) {
        self.remove_items(&[EffectRef::Surface(k)]);
    }

    /// A 300-long stretch with `rails` starting at lap `distance` (after
    /// the line), kept in lap order and selected. Overlaps, tubes and the lap
    /// end are the preview's and the timeline's to report.
    pub fn add_rail_at(&mut self, distance: f32, rails: Rails) -> Result<usize, String> {
        let from = distance.max(MIN_SECTION / 2.0);
        let stretch = RailSection { from, to: from + 300.0, rails, hidden: false };
        Self::check_rail(&stretch)?;
        let k = self.layout.rails.partition_point(|r| r.from < from);
        self.edit(|l| {
            l.rails.insert(k, stretch);
            Ok(())
        })?;
        self.select_effect(Some(EffectRef::Rail(k)));
        Ok(k)
    }

    fn check_rail(stretch: &RailSection) -> Result<(), String> {
        finite(&[stretch.from, stretch.to])?;
        if stretch.rails == Rails::Both {
            return Err("a rail stretch removes the left, the right or both rails".into());
        }
        if stretch.to <= stretch.from {
            return Err("a rail stretch must end after it starts".into());
        }
        Ok(())
    }

    pub fn set_rail(&mut self, k: usize, stretch: RailSection) -> Result<(), String> {
        if k >= self.layout.rails.len() {
            return Err(format!("no rail stretch {k}"));
        }
        Self::check_rail(&stretch)?;
        self.edit(|l| {
            l.rails[k] = stretch;
            Ok(())
        })
    }

    /// `set_rail` inside a drag gesture.
    pub fn set_rail_live(&mut self, k: usize, stretch: RailSection) -> Result<(), String> {
        self.begin_gesture();
        self.set_rail(k, stretch)
    }

    pub fn remove_rail(&mut self, k: usize) {
        self.remove_items(&[EffectRef::Rail(k)]);
    }

    /// Replace profile stretch `k`. Checked here: finite values, from < to,
    /// height within ±[`MAX_PROFILE_HEIGHT`], blend ≥ 0; placement (road only,
    /// apart, clear of the line) is the timeline's and the generator's.
    pub fn set_profile(&mut self, k: usize, profile: ProfileSection) -> Result<(), String> {
        if k >= self.layout.profiles.len() {
            return Err(format!("no profile stretch {k}"));
        }
        finite(&[profile.from, profile.to, profile.height, profile.blend])?;
        if profile.to <= profile.from {
            return Err("a profile must end after it starts".into());
        }
        if profile.height.abs() > MAX_PROFILE_HEIGHT || profile.blend < 0.0 {
            return Err(format!("profile height within ±{MAX_PROFILE_HEIGHT}, blend at least 0"));
        }
        self.edit(|l| {
            l.profiles[k] = profile;
            Ok(())
        })
    }

    /// `set_profile` inside a drag gesture.
    pub fn set_profile_live(&mut self, k: usize, profile: ProfileSection) -> Result<(), String> {
        self.begin_gesture();
        self.set_profile(k, profile)
    }

    /// A new branch over `distance..distance + 600` (moved to fit the lap):
    /// route B leaves the road, swings out through four points level with it,
    /// and rejoins: 260 units to the right, or where another branch is there
    /// already to the left, or further out. Built from the road
    /// alone, so it stays valid whatever the layout's other branches do.
    /// Where it overlaps a tube, rail stretch or profile the timeline flags
    /// it; nothing here checks that.
    pub fn default_branch(&self, distance: f32) -> Result<Branch, String> {
        const LENGTH: f32 = 600.0;
        let mut plain = self.layout.clone();
        plain.branches.clear();
        let track = plain.track().map_err(|e| e.to_string())?;
        let samples = track.road_samples();
        let lap = samples.last().map_or(0.0, |s| s.distance);
        if lap < LENGTH + 100.0 {
            return Err("the lap is too short for a branch".into());
        }
        let from = if distance.is_finite() { distance } else { 0.0 }.clamp(50.0, lap - LENGTH - 50.0);
        let at = |d: f32| samples.iter().min_by(|a, b| (a.distance - d).abs().total_cmp(&(b.distance - d).abs()));
        let laid = |swing: f32| {
            [(0.2, 0.55), (0.4, 1.0), (0.6, 1.0), (0.8, 0.55)]
                .into_iter()
                .map(|(f, out)| {
                    let s = at(from + LENGTH * f).ok_or("no road")?;
                    let r = swing * out;
                    Ok(RoutePoint { x: s.centre[0] + s.right[0] * r, y: s.centre[1] + s.right[1] * r, z: s.centre[2] + s.right[2] * r, bank: 0.0, width: None })
                })
                .collect::<Result<Vec<_>, String>>()
        };
        let beside: Vec<&RoutePoint> = self.layout.branches.iter().filter(|b| !b.hidden && b.from < from + LENGTH && from < b.to).flat_map(|b| &b.points).collect();
        let room = self.layout.width * 1.5;
        let free = |points: &[RoutePoint]| points[1..3].iter().all(|p| beside.iter().all(|q| (p.x - q.x).hypot(p.z - q.z).max((p.y - q.y).abs() * 2.0) > room));
        let mut points = laid(260.0)?;
        for swing in (1..=8).flat_map(|k| [260.0 * k as f32, -260.0 * k as f32]) {
            let there = laid(swing)?;
            if free(&there) {
                points = there;
                break;
            }
        }
        Ok(Branch { from, to: from + LENGTH, points, width: None, hidden: false, ground: false, style: Default::default(), effects: Default::default(), rails: Vec::new(), profiles: Vec::new(), sections: Vec::new(), gaps: Vec::new(), paint: Vec::new() })
    }

    /// Add a default branch at `distance`, kept in lap order and selected.
    pub fn add_branch_at(&mut self, distance: f32) -> Result<usize, String> {
        let branch = self.default_branch(distance)?;
        self.add_branch(branch)
    }

    /// Add `branch` in lap order and select it (one undo step).
    pub fn add_branch(&mut self, branch: Branch) -> Result<usize, String> {
        Self::check_branch(&branch)?;
        let k = self.layout.branches.partition_point(|b| b.from < branch.from);
        self.edit(|l| {
            l.branches.insert(k, branch);
            Ok(())
        })?;
        self.select_effect(Some(EffectRef::Branch(k)));
        Ok(k)
    }

    fn check_branch(branch: &Branch) -> Result<(), String> {
        finite(&[branch.from, branch.to])?;
        if branch.to <= branch.from {
            return Err("a branch must end after it starts".into());
        }
        if branch.points.is_empty() {
            return Err("route B needs a point".into());
        }
        for p in &branch.points {
            finite(&[p.x, p.y, p.z, p.bank])?;
            if [p.x, p.y, p.z].iter().any(|v| v.abs() > gx_track::layout::MAX_COORDINATE) {
                return Err(format!("coordinates are limited to ±{}", gx_track::layout::MAX_COORDINATE));
            }
            if p.bank.abs() > gx_track::layout::MAX_BANK {
                return Err("bank must be within ±7200°".into());
            }
        }
        if let Some(width) = branch.width
            && !(width.is_finite() && (10.0..=1000.0).contains(&width))
        {
            return Err("branch width within 10 to 1000".into());
        }
        Ok(())
    }

    /// Replace branch `k`. Checked here: finite values, from < to, a
    /// point, width and bank ranges; the length and flat road where it
    /// parts are the timeline's flags and
    /// the generator's.
    pub fn set_branch(&mut self, k: usize, branch: Branch) -> Result<(), String> {
        if k >= self.layout.branches.len() {
            return Err(format!("no branch {k}"));
        }
        Self::check_branch(&branch)?;
        self.edit(|l| {
            l.branches[k] = branch;
            Ok(())
        })
    }

    /// `set_branch` inside a drag gesture.
    pub fn set_branch_live(&mut self, k: usize, branch: Branch) -> Result<(), String> {
        self.begin_gesture();
        self.set_branch(k, branch)
    }

    fn route_point_of(&self, k: usize, i: usize) -> Result<RoutePoint, String> {
        self.layout.branches.get(k).ok_or_else(|| format!("no branch {k}"))?.points.get(i).copied().ok_or_else(|| format!("no route point {i} on branch {k}"))
    }

    /// Move route point `i` of branch `k` to `position`.
    pub fn set_route_point(&mut self, k: usize, i: usize, position: [f32; 3]) -> Result<(), String> {
        let p = self.route_point_of(k, i)?;
        let mut branch = self.layout.branches[k].clone();
        branch.points[i] = RoutePoint { x: position[0], y: position[1], z: position[2], ..p };
        self.set_branch(k, branch)
    }

    /// `set_route_point` inside a drag gesture.
    pub fn set_route_point_live(&mut self, k: usize, i: usize, position: [f32; 3]) -> Result<(), String> {
        self.begin_gesture();
        self.set_route_point(k, i, position)
    }

    /// Set route point `i`'s bank, in degrees.
    pub fn set_route_bank(&mut self, k: usize, i: usize, bank: f32) -> Result<(), String> {
        let p = self.route_point_of(k, i)?;
        let mut branch = self.layout.branches[k].clone();
        branch.points[i] = RoutePoint { bank, ..p };
        self.set_branch(k, branch)
    }

    /// `set_route_bank` inside a drag gesture.
    pub fn set_route_bank_live(&mut self, k: usize, i: usize, bank: f32) -> Result<(), String> {
        self.begin_gesture();
        self.set_route_bank(k, i, bank)
    }

    /// Insert `point` as route point `index` of branch `k` and select it.
    pub fn add_route_point(&mut self, k: usize, index: usize, point: RoutePoint) -> Result<usize, String> {
        let mut branch = self.layout.branches.get(k).ok_or_else(|| format!("no branch {k}"))?.clone();
        if index > branch.points.len() {
            return Err(format!("no route point slot {index} on branch {k}"));
        }
        branch.points.insert(index, point);
        self.set_branch(k, branch)?;
        self.select_route_point(k, index);
        Ok(index)
    }

    /// Insert a route point after point `i` (halfway to the next one; after
    /// the last, half a step further along the line before it) and select it.
    pub fn insert_route_point(&mut self, k: usize, i: usize) -> Result<usize, String> {
        let p = self.route_point_of(k, i)?;
        let points = &self.layout.branches[k].points;
        let mid = |a: RoutePoint, b: RoutePoint| RoutePoint { x: (a.x + b.x) / 2.0, y: (a.y + b.y) / 2.0, z: (a.z + b.z) / 2.0, bank: (a.bank + b.bank) / 2.0, width: None };
        let new = match points.get(i + 1) {
            Some(&next) => mid(p, next),
            None if i > 0 => {
                let q = points[i - 1];
                RoutePoint { x: p.x + (p.x - q.x) / 2.0, y: p.y + (p.y - q.y) / 2.0, z: p.z + (p.z - q.z) / 2.0, bank: p.bank, width: None }
            }
            None => RoutePoint { z: p.z - 100.0, ..p },
        };
        let mut branch = self.layout.branches[k].clone();
        branch.points.insert(i + 1, new);
        self.set_branch(k, branch)?;
        self.select_route_point(k, i + 1);
        Ok(i + 1)
    }

    /// Delete route point `i` (a route keeps at least one).
    pub fn delete_route_point(&mut self, k: usize, i: usize) -> Result<(), String> {
        self.route_point_of(k, i)?;
        if self.layout.branches[k].points.len() <= 1 {
            return Err("route B keeps at least one point".into());
        }
        let mut branch = self.layout.branches[k].clone();
        branch.points.remove(i);
        self.set_branch(k, branch)?;
        self.select_route_point(k, i.saturating_sub(1).min(self.layout.branches[k].points.len() - 1));
        Ok(())
    }

    /// Remove every selected item (one undo step).
    pub fn remove_selected(&mut self) {
        let ids = self.effects.clone();
        self.remove_items(&ids);
    }

    /// Replace section `k`. Checked here: finite values, from < to, a pipe
    /// or cylinder of radius 10..=250, transition ≥ 0; ordering, spacing and
    /// the road at both ends of the lap are checked by the generator.
    pub fn set_section(&mut self, k: usize, section: ShapeSection) -> Result<(), String> {
        if k >= self.layout.sections.len() {
            return Err(format!("no tube section {k}"));
        }
        finite(&[section.from, section.to, section.transition])?;
        if section.to <= section.from || section.transition < 0.0 {
            return Err("a tube section must end after it starts, with transitions ≥ 0".into());
        }
        if section.shape.radius().is_none() {
            return Err("a tube section is a pipe or a cylinder".into());
        }
        section.check().map_err(|e| e.to_string())?;
        self.edit(|l| {
            l.sections[k] = section;
            Ok(())
        })
    }

    pub fn remove_section(&mut self, k: usize) {
        self.remove_items(&[EffectRef::Section(k)]);
    }

    /// What each undo step did, oldest first (the last is the newest edit).
    pub fn history(&self) -> Vec<String> {
        self.undo
            .iter()
            .enumerate()
            .map(|(i, before)| describe(before, self.undo.get(i + 1).unwrap_or(&self.layout)))
            .collect()
    }

    /// Undo back to just after history entry `entry` (`None`: before them all).
    pub fn undo_to(&mut self, entry: Option<usize>) {
        let keep = entry.map_or(0, |e| e + 1);
        while self.undo.len() > keep && self.undo() {}
    }

    /// Replace the whole layout (restoring an autosave) as one undo step.
    pub fn replace_layout(&mut self, layout: Layout) {
        let _ = self.edit(|l| {
            *l = layout;
            Ok(())
        });
        self.clamp_selection();
    }

    pub fn undo(&mut self) -> bool {
        self.end_gesture();
        match self.undo.pop() {
            Some(previous) => {
                self.redo.push(std::mem::replace(&mut self.layout, previous));
                self.travels += 1;
                self.clamp_selection();
                self.touched();
                true
            }
            None => false,
        }
    }

    pub fn redo(&mut self) -> bool {
        match self.redo.pop() {
            Some(next) => {
                self.undo.push(std::mem::replace(&mut self.layout, next));
                self.travels += 1;
                self.clamp_selection();
                self.touched();
                true
            }
            None => false,
        }
    }

    /// Undo and redo steps taken so far.
    pub fn travels(&self) -> u64 {
        self.travels
    }

    pub(crate) fn clamp_selection(&mut self) {
        if self.selection().is_some_and(|s| s >= self.layout.points.len()) {
            self.point = None;
        }
        let layout = &self.layout;
        self.effects.retain(|&id| items::exists(layout, id));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn branches_and_route_points_are_added_in_order_and_banked_live() {
        let mut d = LayoutDoc::new(serde_json::from_str(include_str!("../../../examples/layouts/demo-effects.json")).unwrap());
        let late = d.default_branch(1800.0).unwrap();
        let early = d.default_branch(900.0).unwrap();
        assert_eq!(d.add_branch(late.clone()), Ok(0));
        assert_eq!(d.add_branch(early.clone()), Ok(0), "kept in lap order");
        assert_eq!(d.layout.branches[1], late);
        assert_eq!(d.effect(), Some(EffectRef::Branch(0)));
        let bad = Branch { points: Vec::new(), ..early.clone() };
        assert!(d.add_branch(bad).is_err());
        // A point inserted at index 1 is selected; one undo step removes it.
        let depth = d.history().len();
        let p = RoutePoint { x: 5.0, y: 600.0, z: -5.0, bank: 0.0, width: None };
        assert_eq!(d.add_route_point(0, 1, p), Ok(1));
        assert_eq!((d.layout.branches[0].points[1], d.route_point()), (p, Some((0, 1))));
        assert_eq!(d.history().len(), depth + 1);
        assert!(d.add_route_point(0, 99, p).is_err());
        // Live bank: many updates, one undo step.
        d.set_route_bank_live(0, 1, 10.0).unwrap();
        d.set_route_bank_live(0, 1, 25.0).unwrap();
        d.end_gesture();
        assert_eq!(d.layout.branches[0].points[1].bank, 25.0);
        assert!(d.undo());
        assert_eq!(d.layout.branches[0].points[1].bank, 0.0);
    }

    fn doc() -> LayoutDoc {
        LayoutDoc::new(serde_json::from_str(include_str!("../../../examples/layouts/demo-effects.json")).unwrap())
    }

    #[test]
    fn point_zero_keeps_x_and_z() {
        let mut d = doc();
        assert!(d.set_point(0, [5.0, 600.0, 0.0]).is_err());
        assert!(d.set_point(0, [0.0, 640.0, 0.0]).is_ok());
        assert_eq!(d.layout.points[0].y, 640.0);
        assert!(!d.can_redo() && d.can_undo());
    }

    #[test]
    fn delete_guards_and_undo() {
        let mut d = doc();
        let original = d.layout.clone();
        assert!(d.delete(0).is_err());
        d.delete(3).unwrap();
        assert_eq!(d.layout.points.len(), original.points.len() - 1);
        assert!(d.undo());
        assert_eq!(d.layout, original);
        assert!(d.redo());
        let mut small = LayoutDoc::new(Layout { points: original.points[..3].to_vec(), ..original.clone() });
        assert!(small.delete(1).is_err());
    }

    #[test]
    fn asset_edits_validate_undo_and_are_described() {
        use gx_track::layout::Scenery;
        let mut d = doc();
        let original = d.layout.clone();
        d.set_road_texture_ref(Some(TextureRef::Png("art/road.png".into()))).unwrap();
        d.set_barrier_texture_ref(Some(TextureRef::Png("b.png".into()))).unwrap();
        d.set_road_tile(Some([32.0, 64.0])).unwrap();
        assert!(d.set_road_tile(Some([0.0, 64.0])).is_err(), "a zero tile is refused and changes nothing");
        assert_eq!(d.layout.road_texture_tile, Some([32.0, 64.0]));
        d.set_barrier_texture_ref(Some(TextureRef::Png("  ".into()))).unwrap();
        assert_eq!(d.layout.barrier_texture, None, "an empty path clears the texture");
        let tree = Scenery { model: "tree.glb".into(), position: [10.0, 0.0, -50.0], yaw: 0.0, pitch: 0.0, roll: 0.0, scale: 1.0, scale_xyz: None, bake_collision: false, behavior: Default::default() };
        assert_eq!(d.add_scenery(tree.clone()).unwrap(), 0);
        assert!(d.add_scenery(Scenery { scale: -1.0, ..tree.clone() }).is_err());
        assert!(d.set_scenery(3, tree.clone()).is_err());
        d.set_scenery(0, Scenery { yaw: 90.0, ..tree.clone() }).unwrap();
        assert_eq!(d.layout.scenery[0].yaw, 90.0);
        assert!(d.set_scenery(0, Scenery { scale: 0.0, ..tree.clone() }).is_err());
        assert_eq!(d.layout.scenery[0].scale, 1.0, "a refused edit changes nothing");
        assert!(d.remove_objects(&[crate::objects::ObjectId::Glb(4)]).is_err());
        d.remove_objects(&[crate::objects::ObjectId::Glb(0)]).unwrap();
        assert!(d.layout.scenery.is_empty());
        let edited = d.layout.clone();
        assert!(describe(&original, &edited).contains("road texture"));
        let mut with_scenery = edited.clone();
        with_scenery.scenery.push(tree);
        assert_eq!(describe(&edited, &with_scenery), "added scenery");
        assert_eq!(describe(&with_scenery, &edited), "removed scenery");
        while d.undo() {}
        assert_eq!(d.layout, original);
    }

    #[test]
    fn objects_are_added_replaced_across_kinds_removed_and_nudged() {
        use crate::objects::{Asset, ObjectId};
        let mut d = doc();
        let original = d.layout.clone();
        let gate = Asset::Retail { stage: 25, model: "SAN_BIG_GATE".into() };
        let tree = Asset::Glb("art/tree.glb".into());
        let a = d.add_object(&gate, [0.0, 0.0, -300.0]).unwrap();
        let b = d.add_object(&tree, [50.0, 0.0, -100.0]).unwrap();
        assert_eq!((a, b), (ObjectId::Retail(0), ObjectId::Glb(0)));
        d.set_retail_scenery(0, gx_track::layout::PlacedModel { yaw: 30.0, scale: 2.0, ..d.layout.retail_scenery[0].clone() }).unwrap();
        let undo_depth = d.history().len();
        // Both become the tree: the gate moves to `scenery`, keeping its placement.
        let ids = d.replace_objects(&[a, b], &tree).unwrap();
        assert_eq!(d.history().len(), undo_depth + 1, "one undo step");
        assert!(d.layout.retail_scenery.is_empty());
        assert_eq!(d.layout.scenery.len(), 2);
        assert_eq!(ids, vec![ObjectId::Glb(0), ObjectId::Glb(1)], "new ids follow the order of `ids`");
        let moved = &d.layout.scenery[0];
        assert_eq!((moved.model.as_str(), moved.position, moved.yaw, moved.scale), ("art/tree.glb", [0.0, 0.0, -300.0], 30.0, 2.0));
        // And back: .glb -> retail keeps placement; hidden defaults to false for .glb sources.
        let ids = d.replace_objects(&[ObjectId::Glb(1)], &gate).unwrap();
        assert_eq!(ids, vec![ObjectId::Retail(0)]);
        assert_eq!(d.layout.retail_scenery[0].position, [50.0, 0.0, -100.0]);
        d.nudge_objects(&ids, [1.0, 0.0, -10.0], 5.0).unwrap();
        d.nudge_objects(&ids, [1.0, 2.0, 0.0], 0.0).unwrap();
        d.end_gesture();
        assert_eq!(d.layout.retail_scenery[0].position, [52.0, 2.0, -110.0]);
        assert_eq!(d.layout.retail_scenery[0].yaw, 5.0);
        assert!(d.nudge_objects(&ids, [1e9, 0.0, 0.0], 0.0).is_err(), "out of bounds is refused");
        d.end_gesture();
        d.remove_objects(&[ObjectId::Retail(0), ObjectId::Glb(0)]).unwrap();
        assert!(d.layout.retail_scenery.is_empty() && d.layout.scenery.is_empty(), "both removed in one step");
        assert!(d.replace_objects(&[ObjectId::Glb(7)], &gate).is_err());
        while d.undo() {}
        assert_eq!(d.layout, original);
    }

    #[test]
    fn points_and_route_points_nudge_and_the_start_line_stays_put() {
        let mut d = doc();
        let p = d.layout.points[2];
        d.nudge_point(2, [1.0, 0.0, 0.0], 0.0).unwrap();
        d.nudge_point(2, [0.0, 10.0, 0.0], 1.0).unwrap();
        d.end_gesture();
        let q = d.layout.points[2];
        assert_eq!((q.x, q.y, q.z, q.bank), (p.x + 1.0, p.y + 10.0, p.z, p.bank + 1.0));
        let error = d.nudge_point(0, [1.0, 0.0, 0.0], 0.0).unwrap_err();
        assert!(error.contains("start line"), "{error}");
        assert!(d.nudge_point(0, [0.0, 1.0, 0.0], 0.0).is_ok(), "height of the start point may change");
        d.end_gesture();
        let k = d.add_branch_at(1000.0).unwrap();
        let r = d.layout.branches[k].points[1];
        d.nudge_route_point(k, 1, [0.0, 0.0, -1.0], 2.0).unwrap();
        d.end_gesture();
        let s = d.layout.branches[k].points[1];
        assert_eq!((s.x, s.z, s.bank), (r.x, r.z - 1.0, r.bank + 2.0));
    }

    #[test]
    fn a_refused_nudge_leaves_undo_recording_on() {
        let mut d = doc();
        let depth = d.history().len();
        assert!(d.nudge_point(0, [1.0, 0.0, 0.0], 0.0).is_err());
        let p = d.layout.points[2];
        d.set_point(2, [p.x + 1.0, p.y, p.z]).unwrap();
        d.set_point(2, [p.x + 2.0, p.y, p.z]).unwrap();
        assert_eq!(d.history().len(), depth + 2, "each later edit is its own undo step");
    }

    #[test]
    fn a_hidden_retail_object_is_not_replaced_by_a_glb() {
        use crate::objects::{Asset, ObjectId};
        let mut d = doc();
        let gate = Asset::Retail { stage: 25, model: "SAN_BIG_GATE".into() };
        d.add_object(&gate, [0.0, 0.0, -300.0]).unwrap();
        d.set_retail_scenery(0, gx_track::layout::PlacedModel { hidden: true, ..d.layout.retail_scenery[0].clone() }).unwrap();
        let before = d.layout.clone();
        let error = d.replace_objects(&[ObjectId::Retail(0)], &Asset::Glb("tree.glb".into())).unwrap_err();
        assert!(error.contains("hidden"), "{error}");
        assert_eq!(d.layout, before);
    }

    #[test]
    fn retail_scenery_edits_validate_hide_undo_and_are_described() {
        use gx_track::layout::PlacedModel;
        let mut d = doc();
        let original = d.layout.clone();
        let gate = PlacedModel { stage: 25, model: "SAN_BIG_GATE".into(), position: [0.0, 0.0, -120.0], yaw: 0.0, pitch: 0.0, roll: 0.0, scale: 1.0, scale_xyz: None, behavior: Default::default(), hidden: false };
        assert_eq!(d.add_retail_scenery(gate.clone()).unwrap(), 0);
        assert!(d.add_retail_scenery(PlacedModel { stage: 0, ..gate.clone() }).is_err());
        assert!(d.set_retail_scenery(2, gate.clone()).is_err());
        d.set_retail_scenery(0, PlacedModel { yaw: 45.0, hidden: true, ..gate.clone() }).unwrap();
        assert_eq!((d.layout.retail_scenery[0].yaw, d.layout.retail_scenery[0].hidden), (45.0, true));
        assert!(d.set_retail_scenery(0, PlacedModel { scale: 0.0, ..gate.clone() }).is_err());
        assert_eq!(d.layout.retail_scenery[0].scale, 1.0, "a refused edit changes nothing");
        let placed = d.layout.clone();
        assert_eq!(describe(&original, &placed), "added retail scenery");
        assert!(d.remove_objects(&[crate::objects::ObjectId::Retail(3)]).is_err());
        d.remove_objects(&[crate::objects::ObjectId::Retail(0)]).unwrap();
        assert_eq!(describe(&placed, &d.layout), "removed retail scenery");
        while d.undo() {}
        assert_eq!(d.layout, original);
    }

    #[test]
    fn a_node_added_on_the_curve_keeps_the_road_and_is_selected() {
        let mut d = doc();
        let before = d.layout.points.clone();
        let (spline, width) = (d.layout.spline, d.layout.width);
        let path = |points: &[LayoutPoint]| gx_track::layout::road_path(points, true, spline, width, 4.0).unwrap();
        let old = path(&before);
        let (index, moved) = d.insert_on_curve(RoadId::Lap, 1).unwrap();
        assert_eq!((index, d.selection(), d.layout.points.len()), (2, Some(2), before.len() + 1));
        // On the road as it was, between its neighbours (not on the straight line between them).
        let node = d.layout.points[2];
        let nearest = old.samples.iter().map(|s| ((s.position[0] - node.x).powi(2) + (s.position[1] - node.y).powi(2) + (s.position[2] - node.z).powi(2)).sqrt()).fold(f32::MAX, f32::min);
        assert!(nearest < 0.01, "{nearest}");
        assert_eq!((d.layout.points[1], d.layout.points[3]), (before[1], before[2]));
        // The road keeps its shape and its length.
        let new = path(&d.layout.points);
        assert!(moved < 3.0 && (new.length - old.length).abs() < 3.0, "moved {moved}; {} → {}", old.length, new.length);
        // One undo step; the last end of an open road has nothing after it.
        assert!(d.undo());
        assert_eq!(d.layout.points, before);
        let road = d.add_road(vec![LayoutPoint { x: 3000.0, y: 0.0, z: 0.0, bank: 0.0, width: None, pitch: None, turn: None }, LayoutPoint { x: 3400.0, y: 0.0, z: 100.0, bank: 10.0, width: None, pitch: None, turn: None }]).unwrap();
        assert!(d.insert_on_curve(RoadId::Free(road), 1).is_err());
        let (index, _) = d.insert_on_curve(RoadId::Free(road), 0).unwrap();
        assert_eq!((index, d.layout.roads[road].points.len(), d.road_point()), (1, 3, Some((road, 1))));
        assert!((d.layout.roads[road].points[1].bank - 5.0).abs() < 1.5, "the bank there: {}", d.layout.roads[road].points[1].bank);
    }

    #[test]
    fn coordinates_beyond_the_generator_bound_are_refused() {
        let mut d = doc();
        assert!(d.set_point(3, [60_000.0, 600.0, 0.0]).is_err());
        assert!(d.set_point_live(3, [0.0, 600.0, -1.0e7]).is_err());
        assert!(d.set_point(3, [49_000.0, 600.0, 0.0]).is_ok());
    }

    #[test]
    fn a_gesture_is_one_undo_step() {
        let mut d = doc();
        let original = d.layout.clone();
        d.begin_gesture();
        for k in 1..20 {
            d.set_point_live(4, [100.0 + k as f32, 650.0, -900.0]).unwrap();
        }
        d.end_gesture();
        assert!(d.undo());
        assert_eq!(d.layout, original);
        assert!(!d.can_undo());
    }

    #[test]
    fn profiles_are_added_edited_checked_and_described() {
        use gx_track::generate::{ProfileKind, ProfileSection};
        let mut d = doc();
        let before = d.layout.clone();
        let bowl = ProfileSection { from: 800.0, to: 1400.0, kind: ProfileKind::Bowl, height: 25.0, blend: 100.0, hidden: false };
        let id = d.add_clip(Clip::Profile(bowl)).unwrap();
        assert_eq!(id, EffectRef::Profile(0));
        assert_eq!(describe(&before, &d.layout), "added a road profile");
        assert!(d.set_profile(0, ProfileSection { kind: ProfileKind::Valley, ..bowl }).is_ok());
        assert_eq!(d.layout.profiles[0].kind, ProfileKind::Valley);
        assert!(d.set_profile(0, ProfileSection { height: 251.0, ..bowl }).is_err());
        assert!(d.set_profile(0, ProfileSection { to: 700.0, ..bowl }).is_err());
        assert!(d.set_profile(1, bowl).is_err());
        assert!(d.layout.track().unwrap().profile_sections().len() == 1, "the preview builds it");
        d.undo();
        d.undo();
        assert!(d.layout.profiles.is_empty());
    }

    #[test]
    fn branches_are_added_valid_edited_checked_undone_and_saved() {
        let mut d = doc();
        let before = d.layout.clone();
        let k = d.add_branch_at(1000.0).unwrap();
        assert_eq!((k, d.effect()), (0, Some(EffectRef::Branch(0))));
        assert_eq!(describe(&before, &d.layout), "added a branch");
        let b = d.layout.branches[0].clone();
        assert_eq!((b.from, b.to, b.points.len()), (1000.0, 1600.0, 4));
        assert!(d.layout.track().is_ok(), "the default branch is valid for with_branches");
        assert_eq!(d.layout.track().unwrap().branch_sections().len(), 1);
        // Placed near the lap's ends it is moved to fit.
        let late = d.default_branch(1e9).unwrap();
        assert!(late.to < 5700.0 && late.to - late.from == 600.0, "{late:?}");
        assert_eq!(d.default_branch(-5.0).unwrap().from, 50.0);
        // Route B swings out to the right of the road.
        let road = d.layout.track().unwrap().road_samples();
        let mid = road.iter().find(|s| s.distance >= 1300.0).unwrap();
        let p = b.points[1];
        let across = (p.x - mid.centre[0]) * mid.right[0] + (p.z - mid.centre[2]) * mid.right[2];
        assert!(across > 200.0, "{across}");
        // Edits are checked.
        assert!(d.set_branch(0, Branch { to: 900.0, ..b.clone() }).is_err());
        assert!(d.set_branch(0, Branch { points: vec![], ..b.clone() }).is_err());
        assert!(d.set_branch(0, Branch { width: Some(5.0), ..b.clone() }).is_err());
        assert!(d.set_branch(0, Branch { from: f32::NAN, ..b.clone() }).is_err());
        assert!(d.set_branch(1, b.clone()).is_err());
        assert!(d.set_route_point(0, 9, [0.0; 3]).is_err());
        assert!(d.set_route_point(0, 0, [f32::INFINITY, 0.0, 0.0]).is_err());
        assert!(d.set_route_bank(0, 0, 7201.0).is_err());
        d.set_route_point(0, 2, [1.0, 2.0, 3.0]).unwrap();
        d.set_route_bank(0, 2, 15.0).unwrap();
        assert_eq!(d.layout.branches[0].points[2], RoutePoint { x: 1.0, y: 2.0, z: 3.0, bank: 15.0, width: None });
        // A point is inserted halfway and selected, and at least one stays.
        let n = d.insert_route_point(0, 0).unwrap();
        assert_eq!((n, d.route_point(), d.layout.branches[0].points.len()), (1, Some((0, 1)), 5));
        d.delete_route_point(0, 1).unwrap();
        assert_eq!(d.layout.branches[0].points.len(), 4);
        for _ in 0..3 {
            d.delete_route_point(0, 0).unwrap();
        }
        assert!(d.delete_route_point(0, 0).is_err());
        // The route point selection follows its branch only.
        d.select_route_point(0, 0);
        assert_eq!(d.route_point(), Some((0, 0)));
        d.select_effect(None);
        assert_eq!(d.route_point(), None);
        // Undo walks it all back; the JSON round trip keeps the branch.
        while d.undo() {}
        assert_eq!(d.layout, before);
        d.redo();
        let json = serde_json::to_string(&d.layout).unwrap();
        assert_eq!(serde_json::from_str::<Layout>(&json).unwrap().branches, d.layout.branches);
        // Copies shift along the lap, keep their points, and hide.
        d.select_effect(Some(EffectRef::Branch(0)));
        d.toggle_hidden_selected();
        assert!(d.layout.branches[0].hidden && d.layout.track().unwrap().branch_sections().is_empty());
        d.toggle_hidden_selected();
        d.duplicate_selected();
        assert_eq!(d.layout.branches.len(), 2);
        assert_eq!((d.layout.branches[1].from, d.layout.branches[1].points.len()), (1600.0, 4));
        d.remove_items(&[EffectRef::Branch(0)]);
        assert_eq!(d.layout.branches.len(), 1);
    }

    #[test]
    fn a_lap_holds_any_number_of_branches_and_new_ones_find_a_free_side() {
        let mut d = doc();
        for k in 0..6 {
            d.add_branch_at(500.0 + 800.0 * k as f32).unwrap();
        }
        assert!(d.layout.track().is_ok(), "{:?}", d.layout.track().err());
        // Three more over the first one: each has a place of its own, the
        // third road beside the lap's (and any later one) is solid ground.
        for _ in 0..3 {
            d.add_branch_at(500.0).unwrap();
        }
        let first: Vec<&Branch> = d.layout.branches.iter().filter(|b| b.from < 600.0).collect();
        assert_eq!(first.len(), 4);
        for (i, a) in first.iter().enumerate() {
            for b in &first[..i] {
                let (p, q) = (a.points[1], b.points[1]);
                assert!((p.x - q.x).hypot(p.z - q.z) > d.layout.width, "{p:?} {q:?}");
            }
        }
        assert_eq!(d.layout.ground_branches().len(), 2);
        assert!(!d.layout.track().unwrap().ground_polygons().is_empty());
    }

    #[test]
    fn bank_and_parameters_are_range_checked() {
        let mut d = doc();
        assert!(d.set_bank(2, 7201.0).is_err());
        assert!(d.set_bank(2, 180.0).is_ok(), "upside down");
        assert!(d.set_bank(2, -30.0).is_ok());
        assert!(d.set_width(0.0).is_err());
        assert!(d.set_width(120.0).is_ok());
        assert!(d.set_node_spacing(1.0).is_err());
        assert!(d.set_point(1, [f32::NAN, 0.0, 0.0]).is_err());
    }

    #[test]
    fn effects_can_be_added_edited_and_removed() {
        let mut d = doc();
        let k = d.add_dash(1000.0);
        assert_eq!(d.layout.effects.dash[k].at, 1000.0);
        let mut plate = d.layout.effects.dash[k].clone();
        plate.lateral = 0.5;
        d.set_dash(k, plate).unwrap();
        assert!(d.set_dash(k, DashPlate { at: f32::NAN, ..d.layout.effects.dash[k].clone() }).is_err());
        d.remove_dash(k);
        let r = d.add_recover(100.0, 400.0);
        assert!(d.set_recover(r, RecoverStrip { from: 500.0, to: 400.0, side: Side::Both, width: None, lateral: None, hidden: false }).is_err());
        d.remove_recover(r);
        let revision = d.revision();
        d.undo();
        assert!(d.revision() > revision);
    }

    #[test]
    fn sections_can_be_added_edited_and_removed() {
        use gx_track::generate::{Shape, ShapeSection};
        let mut d = doc();
        let original = d.layout.clone();
        let k = d.add_section().unwrap();
        let first = d.layout.sections[k].clone();
        assert_eq!(first, ShapeSection { from: 1500.0, to: 3200.0, shape: Shape::Pipe { radius: 60.0 }, transition: 150.0, hidden: false, sizes: Vec::new() });
        // The next default starts 600 past the previous exit transition.
        let next = d.add_section().unwrap();
        assert_eq!(d.layout.sections[next].from, 3200.0 + 300.0 + 600.0);
        let cylinder = ShapeSection { shape: Shape::Cylinder { radius: 45.0 }, ..first.clone() };
        d.set_section(k, cylinder.clone()).unwrap();
        assert_eq!(d.layout.sections[k], cylinder);
        for bad in [
            ShapeSection { shape: Shape::Pipe { radius: 5.0 }, ..first.clone() },
            ShapeSection { shape: Shape::Road, ..first.clone() },
            ShapeSection { to: first.from, ..first.clone() },
            ShapeSection { from: f32::NAN, ..first.clone() },
            ShapeSection { transition: -1.0, ..first.clone() },
        ] {
            assert!(d.set_section(k, bad.clone()).is_err(), "{bad:?}");
        }
        assert!(d.set_section(9, first).is_err());
        while d.layout.sections.len() < 9 {
            d.add_section().unwrap();
        }
        d.remove_section(0);
        assert_eq!(d.layout.sections.len(), 8);
        while d.undo() {}
        assert_eq!(d.layout, original);
    }

    #[test]
    fn sections_are_selectable_and_added_where_asked() {
        let mut d = doc();
        let k = d.add_section_at(2000.0, Shape::Cylinder { radius: 50.0 }).unwrap();
        assert_eq!(d.effect(), Some(EffectRef::Section(k)));
        assert_eq!((d.layout.sections[k].from, d.layout.sections[k].to), (2000.0, 3700.0));
        let first = d.add_section_at(500.0, Shape::Pipe { radius: 60.0 }).unwrap();
        assert_eq!(first, 0, "sections stay in lap order");
        assert_eq!(d.effect(), Some(EffectRef::Section(0)));
        let dash = d.add_dash_at(1234.0);
        assert_eq!(d.layout.effects.dash[dash].at, 1234.0);
        let recover = d.add_recover_at(1000.0);
        assert_eq!((d.layout.effects.recover[recover].from, d.layout.effects.recover[recover].to), (850.0, 1150.0));
        // A live section drag is one undo step; removing the selection keeps indices valid.
        let before = d.layout.clone();
        let mut s = d.layout.sections[1].clone();
        for step in 1..5 {
            s.from += step as f32;
            d.set_section_live(1, s.clone()).unwrap();
        }
        d.end_gesture();
        assert!(d.undo());
        assert_eq!(d.layout, before);
        d.select_effect(Some(EffectRef::Section(1)));
        d.remove_selected();
        assert_eq!(d.effect(), None);
        assert_eq!(d.layout.sections.len(), 1);
        d.select_effect(Some(EffectRef::Section(0)));
        assert!(d.undo());
        d.clamp_selection();
        assert!(matches!(d.effect(), Some(EffectRef::Section(0)) | None));
        // Undoing the add of a selected section drops the stale selection.
        let mut e = doc();
        e.add_section_at(700.0, Shape::Pipe { radius: 60.0 }).unwrap();
        assert!(e.undo());
        assert_eq!(e.effect(), None);
    }

    #[test]
    fn removing_an_earlier_section_keeps_the_same_section_selected() {
        let mut d = doc();
        d.add_section_at(500.0, Shape::Pipe { radius: 60.0 }).unwrap();
        d.add_section_at(3000.0, Shape::Cylinder { radius: 40.0 }).unwrap();
        assert_eq!(d.effect(), Some(EffectRef::Section(1)));
        d.remove_section(0);
        assert_eq!(d.effect(), Some(EffectRef::Section(0)), "the cylinder is still the one selected");
        assert!(matches!(d.layout.sections[0].shape, Shape::Cylinder { .. }));
        d.remove_section(0);
        assert_eq!(d.effect(), None);
    }

    #[test]
    fn items_added_near_the_start_line_stay_in_the_lap() {
        let mut d = doc();
        let k = d.add_recover_at(40.0);
        let strip = &d.layout.effects.recover[k];
        assert_eq!((strip.from, strip.to), (0.0, 300.0));
    }

    #[test]
    fn surfaces_can_be_added_edited_and_removed() {
        use gx_formats::coli_layout::{SURFACE_DIRT, SURFACE_JUMP};
        use gx_track::generate::SurfacePatch;
        let mut d = doc();
        let original = d.layout.clone();
        let k = d.add_surface_at(1000.0, SURFACE_JUMP).unwrap();
        assert_eq!(d.effect(), Some(EffectRef::Surface(k)));
        let patch = d.layout.effects.surfaces[k].clone();
        assert_eq!((patch.layer, patch.from, patch.to, patch.lateral), (SURFACE_JUMP, 1000.0, 1120.0, 0.0));
        let dirt = SurfacePatch { layer: SURFACE_DIRT, width: 12.0, ..patch.clone() };
        d.set_surface(k, dirt.clone()).unwrap();
        assert_eq!(d.layout.effects.surfaces[k], dirt);
        for bad in [
            SurfacePatch { layer: 1, ..patch.clone() },
            SurfacePatch { layer: 9, ..patch.clone() },
            SurfacePatch { to: patch.from, ..patch.clone() },
            SurfacePatch { lateral: 1.5, ..patch.clone() },
            SurfacePatch { width: 0.0, ..patch.clone() },
            SurfacePatch { from: f32::NAN, ..patch.clone() },
        ] {
            assert!(d.set_surface(k, bad.clone()).is_err(), "{bad:?}");
        }
        assert!(d.add_surface_at(500.0, 3).is_err(), "boost has its own list");
        let second = d.add_surface_at(2000.0, SURFACE_JUMP).unwrap();
        d.remove_surface(k);
        assert_eq!(d.effect(), Some(EffectRef::Surface(second - 1)), "later patches shift down");
        d.remove_selected();
        assert_eq!(d.effect(), None);
        while d.undo() {}
        assert_eq!(d.layout, original);
    }

    #[test]
    fn rail_stretches_can_be_added_edited_and_removed() {
        use gx_track::generate::{RailSection, Rails};
        let mut d = doc();
        let original = d.layout.clone();
        let k = d.add_rail_at(2000.0, Rails::None).unwrap();
        assert_eq!(d.effect(), Some(EffectRef::Rail(k)));
        assert_eq!(d.layout.rails[k], RailSection { from: 2000.0, to: 2300.0, rails: Rails::None, hidden: false });
        let first = d.add_rail_at(700.0, Rails::Left).unwrap();
        assert_eq!(first, 0, "stretches stay in lap order");
        assert_eq!(d.add_rail_at(-50.0, Rails::Right).unwrap(), 0);
        assert!(d.layout.rails[0].from > 0.0, "a stretch starts after the line");
        let right = RailSection { from: 2000.0, to: 2500.0, rails: Rails::Right, hidden: false };
        d.set_rail(2, right).unwrap();
        assert_eq!(d.layout.rails[2], right);
        for bad in [
            RailSection { rails: Rails::Both, ..right },
            RailSection { to: right.from, ..right },
            RailSection { from: f32::NAN, ..right },
        ] {
            assert!(d.set_rail(2, bad).is_err(), "{bad:?}");
        }
        assert!(d.set_rail(9, right).is_err());
        assert!(d.add_rail_at(100.0, Rails::Both).is_err(), "both rails is plain road");
        // A live drag is one undo step.
        let before = d.layout.clone();
        for step in 1..5 {
            d.set_rail_live(2, RailSection { to: 2500.0 + step as f32, ..right }).unwrap();
        }
        d.end_gesture();
        assert!(d.undo());
        assert_eq!(d.layout, before);
        d.select_effect(Some(EffectRef::Rail(2)));
        d.remove_rail(0);
        assert_eq!(d.effect(), Some(EffectRef::Rail(1)), "later stretches shift down");
        d.remove_selected();
        assert_eq!(d.effect(), None);
        while d.layout.rails.len() < 40 {
            let at = d.layout.rails.last().map_or(100.0, |r| r.to + 50.0);
            d.add_rail_at(at, Rails::None).unwrap();
        }
        d.select_effect(Some(EffectRef::Rail(39)));
        while d.undo() {}
        assert_eq!(d.layout, original);
        assert_eq!(d.effect(), None, "undo drops a stale rail selection");
    }

    #[test]
    fn many_items_select_hide_duplicate_paste_split_and_remove_together() {
        let mut d = doc();
        let original = d.layout.clone();
        let (a, b) = (d.add_recover_at(1000.0), d.add_recover_at(2000.0));
        d.select_effect(Some(EffectRef::Recover(a)));
        d.toggle_effect(EffectRef::Dash(0));
        d.toggle_effect(EffectRef::Recover(b));
        assert_eq!(d.selected(), [EffectRef::Recover(a), EffectRef::Dash(0), EffectRef::Recover(b)]);
        assert_eq!(d.effect(), Some(EffectRef::Recover(b)), "the last clicked is primary");
        d.toggle_effect(EffectRef::Dash(0));
        assert!(!d.is_selected(EffectRef::Dash(0)));
        // H hides both, H again shows both; one undo step each.
        d.toggle_hidden_selected();
        assert!(d.layout.effects.recover[a].hidden && d.layout.effects.recover[b].hidden);
        d.toggle_hidden_selected();
        assert!(!d.layout.effects.recover[a].hidden);
        // Ctrl+D: copies right after the selection's extent, selected.
        let n = d.layout.effects.recover.len();
        d.duplicate_selected();
        assert_eq!(d.layout.effects.recover.len(), n + 2);
        assert_eq!(d.selected(), [EffectRef::Recover(n), EffectRef::Recover(n + 1)]);
        let extent = 2150.0 - 850.0;
        assert_eq!(d.layout.effects.recover[n].from, 850.0 + extent);
        // Ctrl+C / Ctrl+V at 4000: the copied group starts there.
        assert_eq!(d.copy_selected(), 2);
        d.paste_at(4000.0);
        assert_eq!(d.layout.effects.recover[n + 2].from, 4000.0);
        // Ctrl+E splits the strips under the cut.
        d.select_effect(Some(EffectRef::Recover(a)));
        assert_eq!(d.split_selected_at(1000.0), 1);
        assert_eq!((d.layout.effects.recover[a].to, d.layout.effects.recover.last().unwrap().from), (1000.0, 1000.0));
        assert_eq!(d.selected().len(), 2, "both halves selected");
        // Arrow nudges move the group in one step.
        d.nudge_selected(50.0, 5700.0);
        assert_eq!(d.layout.effects.recover[a].from, 900.0);
        // Delete removes every selected item at once; others shift.
        let before = d.layout.effects.recover.len();
        d.select_all();
        assert!(d.selected().len() > before);
        d.select_effects(vec![EffectRef::Recover(0), EffectRef::Recover(a)]);
        d.remove_selected();
        assert_eq!(d.layout.effects.recover.len(), before - 2);
        assert!(d.selected().is_empty());
        while d.undo() {}
        assert_eq!(d.layout, original);
    }

    #[test]
    fn a_selection_converts_in_one_step_and_items_are_found_by_distance() {
        use gx_formats::coli_layout::SURFACE_SLIP;
        use gx_track::generate::SurfacePatch;
        let mut d = doc();
        let original = d.layout.clone();
        let k = d.add_section_at(2000.0, Shape::Pipe { radius: 60.0 }).unwrap();
        let r = d.add_recover_at(1000.0);
        assert!(d.items_at(2500.0).contains(&EffectRef::Section(k)));
        assert!(d.items_at(1000.0).contains(&EffectRef::Recover(r)));
        d.select_effects(vec![EffectRef::Section(k), EffectRef::Recover(r)]);
        let ice = |c: &Clip| {
            let (from, to) = c.span();
            Some(Clip::Surface(SurfacePatch { layer: SURFACE_SLIP, from, to, lateral: 0.0, width: 30.0, hidden: false }))
        };
        assert_eq!(d.convert_selected(ice), 2);
        assert!(d.layout.sections.is_empty());
        let patches: Vec<(f32, f32)> = d.layout.effects.surfaces.iter().map(|p| (p.from, p.to)).collect();
        assert!(patches.contains(&(2000.0, 3700.0)) && patches.contains(&(850.0, 1150.0)), "{patches:?}");
        assert_eq!(d.selected().len(), 2, "the new patches are selected");
        assert!(d.undo());
        assert_eq!(d.layout.sections.len(), 1, "one undo step brings the tube back");
        while d.undo() {}
        assert_eq!(d.layout, original);
    }

    #[test]
    fn history_names_each_step_and_undoes_back_to_any_of_them() {
        let mut d = doc();
        let original = d.layout.clone();
        d.set_point(2, [10.0, 600.0, -690.0]).unwrap();
        d.set_bank(3, 12.0).unwrap();
        d.add_dash(700.0);
        d.set_hidden(&[EffectRef::Dash(0)], true);
        let history = d.history();
        assert_eq!(history, ["moved point 2", "banked point 3", "added a boost pad", "hid a boost pad"]);
        d.undo_to(Some(1));
        assert_eq!(d.history().len(), 2);
        assert!(d.can_redo());
        d.undo_to(None);
        assert_eq!(d.layout, original);
        let mut edited = original.clone();
        edited.width += 2.0;
        d.replace_layout(edited.clone());
        assert_eq!(d.layout, edited);
        assert_eq!(d.history(), ["changed track settings"]);
    }

    #[test]
    fn selecting_a_point_or_an_effect_clears_the_other() {
        let mut d = doc();
        d.select_point(Some(2));
        d.select_effect(Some(EffectRef::Dash(0)));
        assert_eq!((d.selection(), d.effect()), (None, Some(EffectRef::Dash(0))));
        d.select_point(Some(3));
        assert_eq!((d.selection(), d.effect()), (Some(3), None));
        let k = d.add_recover(100.0, 400.0);
        assert_eq!((d.selection(), d.effect()), (None, Some(EffectRef::Recover(k))), "a new effect is selected");
    }

    #[test]
    fn removing_or_undoing_keeps_the_effect_selection_valid() {
        let mut d = doc();
        let dashes = d.layout.effects.dash.len();
        assert!(dashes >= 2);
        d.select_effect(Some(EffectRef::Dash(dashes - 1)));
        d.remove_dash(0);
        assert_eq!(d.effect(), Some(EffectRef::Dash(dashes - 2)), "later plates shift down");
        d.remove_dash(dashes - 2);
        assert_eq!(d.effect(), None, "the removed plate is deselected");
        let k = d.add_dash(700.0);
        d.undo();
        assert!(d.layout.effects.dash.len() <= k);
        assert_eq!(d.effect(), None);
    }

    #[test]
    fn an_effect_drag_is_one_undo_step_and_checked() {
        let mut d = doc();
        let original = d.layout.clone();
        let mut plate = d.layout.effects.dash[0].clone();
        for k in 1..10 {
            plate.at += k as f32;
            d.set_dash_live(0, plate.clone()).unwrap();
        }
        let mut strip = d.layout.effects.recover[0].clone();
        strip.to += 50.0;
        d.set_recover_live(0, strip.clone()).unwrap();
        assert!(d.set_recover_live(0, RecoverStrip { to: strip.from, ..strip }).is_err());
        d.end_gesture();
        assert!(d.undo());
        assert_eq!(d.layout, original);
        assert!(!d.can_undo());
    }

    /// Course 9 of the disc, open as a track.
    fn course_doc() -> Option<LayoutDoc> {
        let iso = std::env::var_os("GX_RETAIL_ISO").map(std::path::PathBuf::from)?;
        let mut doc = LayoutDoc::new(gx_project::course::layout_of(&iso, 9).unwrap());
        let coli = gx_formats::lz::decompress(&gx_formats::disc::Disc::open(&iso).unwrap().read_raw(b"stage/COLI_COURSE09.lz").unwrap()).unwrap();
        doc.course = Some(std::sync::Arc::new(gx_formats::coli_layout::read_track_graph(&coli).unwrap()));
        Some(doc)
    }

    #[test]
    fn a_courses_road_takes_and_gives_points_in_one_step_and_stays_a_course() {
        let Some(mut doc) = course_doc() else { return };
        let before = doc.layout.clone();
        let n = before.points.len();
        let at = doc.insert_on_curve(RoadId::Lap, 4).unwrap().0;
        let lens = doc.layout.course_lens().unwrap();
        assert_eq!((at, lens.points.len(), lens.anchors.len(), lens.widths.len()), (5, n + 1, n + 1, n + 1));
        doc.delete(at).unwrap();
        assert_eq!(doc.layout.course_lens().unwrap().anchors, before.course_lens().unwrap().anchors);
        doc.set_course_width(3, 60.0).unwrap();
        doc.set_bank(3, 20.0).unwrap();
        for _ in 0..4 {
            assert!(doc.undo());
        }
        assert_eq!(doc.layout, before, "each was one step");
        assert!(!doc.can_undo());
        // What only a road of normal points can have is refused, with why.
        doc.add_dash(500.0);
        doc.add_recover(500.0, 800.0);
        assert!(doc.set_jump_at_ends(true).is_ok() || doc.layout == before);
        assert!(doc.layout.effects.dash.is_empty() && doc.layout.effects.recover.is_empty());
        assert!(doc.set_point(0, [0.0, 50.0, 0.0]).unwrap_err().contains("start line"));
        assert!(doc.delete(0).is_err() && doc.split_at_lap_distance(500.0).is_err());
        assert!(doc.set_spline(SplineKind::Cubic).is_err());
    }

    #[test]
    fn a_road_fitted_to_a_course_keeps_its_curve() {
        let mut d = doc();
        d.set_spline(SplineKind::CatmullRom).unwrap();
        d.set_spline(SplineKind::Cubic).unwrap();
        d.layout.fine = true;
        assert!(d.set_spline(SplineKind::CatmullRom).unwrap_err().contains("in-game course"));
        assert_eq!(d.layout.spline, SplineKind::Cubic);
    }

    #[test]
    fn a_road_measured_before_is_measured_again_once_it_changed() {
        let mut points: Vec<LayoutPoint> = (0..5).map(|i| LayoutPoint { x: 100.0 * i as f32, y: 0.0, z: (i % 2) as f32 * 50.0, bank: 0.0, width: None, pitch: None, turn: None }).collect();
        for step in 0..80 {
            points[step % 5].z += 7.0;
            for closed in [false, true, false] {
                for spline in [SplineKind::Cubic, SplineKind::CatmullRom] {
                    assert_eq!(measure(&points, closed, spline), gx_track::layout::point_distances(&points, closed, spline));
                }
            }
        }
    }
}
