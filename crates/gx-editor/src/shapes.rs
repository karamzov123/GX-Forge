//! Shaping big stretches of road at once: many points selected together
//! (moved, turned, scaled, raised, banked, levelled as one), ready-made
//! pieces laid from a point (turns, hairpins, S-bends, chicanes, hills,
//! ramps, helixes), and starter laps — the "Shapes & turns" window.

use crate::kit::Choices as _;
use super::TrackTab;
use crate::camera::V3;
use eframe::egui;
use gx_track::layout::LayoutPoint;
use gx_track::maneuver::{Maneuver, Template};
use gx_track::roads::RoadId;

/// Something a button in the window asked for, run after the window is drawn.
type Action = Box<dyn FnOnce(&mut TrackTab) -> Result<(), String>>;

/// Several control points of one road selected together.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Group {
    pub road: RoadId,
    /// Point indices, in order, no repeats.
    pub points: Vec<usize>,
}

impl Group {
    pub fn new(road: RoadId, mut points: Vec<usize>) -> Group {
        points.sort_unstable();
        points.dedup();
        Group { road, points }
    }
}

/// The middle of `idx` of `points`.
pub fn middle(points: &[LayoutPoint], idx: &[usize]) -> Option<V3> {
    let picked: Vec<&LayoutPoint> = idx.iter().filter_map(|&i| points.get(i)).collect();
    let n = picked.len() as f32;
    (n > 0.0).then(|| [picked.iter().map(|p| p.x).sum::<f32>() / n, picked.iter().map(|p| p.y).sum::<f32>() / n, picked.iter().map(|p| p.z).sum::<f32>() / n])
}

/// One change to the selected points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Change {
    /// Turned `turn` degrees (positive right, seen from above) about
    /// `pivot`, scaled by `scale` about it (on the ground; heights too when
    /// `tall`), then moved by `delta`.
    Place { pivot: V3, turn: f32, scale: f32, tall: bool, delta: V3 },
    /// Every point at height `y`.
    Level(f32),
    /// Heights eased between the first and the last point (a steady slope).
    Slope,
    /// Each height the average of its neighbours' and its own (`times`).
    Smooth(usize),
    /// Every point banked `bank` degrees.
    Bank(f32),
    /// Every point's bank multiplied by −1 and its place mirrored left to
    /// right about `pivot` across `heading` (degrees).
    Mirror { pivot: V3, heading: f32 },
}

/// `points` with `change` applied to `idx` (the others as they are).
pub fn changed(points: &[LayoutPoint], idx: &[usize], change: Change) -> Vec<LayoutPoint> {
    let mut out = points.to_vec();
    let picked: Vec<usize> = idx.iter().copied().filter(|&i| i < points.len()).collect();
    match change {
        Change::Place { pivot, turn, scale, tall, delta } => {
            let (sin, cos) = turn.to_radians().sin_cos();
            for &i in &picked {
                let p = points[i];
                let (x, z) = ((p.x - pivot[0]) * scale, (p.z - pivot[2]) * scale);
                let y = if tall { pivot[1] + (p.y - pivot[1]) * scale } else { p.y };
                out[i] = LayoutPoint { x: pivot[0] + x * cos - z * sin + delta[0], y: y + delta[1], z: pivot[2] + x * sin + z * cos + delta[2], bank: p.bank, width: p.width, pitch: None, turn: None };
            }
        }
        Change::Level(y) => picked.iter().for_each(|&i| out[i].y = y),
        Change::Slope => {
            if let (Some(&first), Some(&last)) = (picked.first(), picked.last()) {
                let n = (picked.len() - 1).max(1) as f32;
                for (k, &i) in picked.iter().enumerate() {
                    out[i].y = points[first].y + (points[last].y - points[first].y) * k as f32 / n;
                }
            }
        }
        Change::Smooth(times) => {
            for _ in 0..times {
                let before = out.clone();
                for (k, &i) in picked.iter().enumerate() {
                    if k == 0 || k + 1 == picked.len() {
                        continue;
                    }
                    out[i].y = (before[picked[k - 1]].y + 2.0 * before[i].y + before[picked[k + 1]].y) / 4.0;
                }
            }
        }
        Change::Bank(bank) => picked.iter().for_each(|&i| out[i].bank = bank),
        Change::Mirror { pivot, heading } => {
            let (s, c) = heading.to_radians().sin_cos();
            // Unit right of the heading on the ground.
            let right = [c, s];
            for &i in &picked {
                let p = points[i];
                let side = (p.x - pivot[0]) * right[0] + (p.z - pivot[2]) * right[1];
                out[i] = LayoutPoint { x: p.x - 2.0 * side * right[0], y: p.y, z: p.z - 2.0 * side * right[1], bank: -p.bank, width: p.width, pitch: None, turn: None };
            }
        }
    }
    out
}

/// Which changes the preview shows (and Apply makes).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Which {
    /// The piece and every transform value that is set.
    All,
    Piece,
    Move,
    Turn,
    Mirror,
    Scale,
    ScaleTall,
    Level,
    Slope,
    Smooth,
    Bank,
    /// The starter lap in place of the lap road.
    Lap,
}

/// The window's state: what is set and not yet applied.
pub(super) struct ShapesState {
    pub open: bool,
    /// The piece picked in the list (an index into `Maneuver::presets`)
    /// and its sizes as set; none picked: no piece.
    pub preset: Option<usize>,
    pub piece: Maneuver,
    /// One point selected: the rest of the road follows on from the
    /// piece's end.
    pub carry: bool,
    /// Two points: the piece keeps its sizes and the second point and the
    /// rest of the road move to its end (else it bends onto that point).
    pub keep_shape: bool,
    pub template: Template,
    pub template_size: f32,
    /// The transform values; at their neutral values they do nothing.
    pub delta: V3,
    pub turn: f32,
    pub scale: f32,
    pub level: Option<f32>,
    pub bank: Option<f32>,
    /// What was touched last: the starter lap (its preview shows) or the rest.
    pub lap_touched: bool,
    /// The preview's road: what it was made for, and its lines.
    pub ghost: Option<(String, Vec<crate::scene::Line>)>,
}

impl Default for ShapesState {
    fn default() -> Self {
        let presets = Maneuver::presets(96.0);
        ShapesState {
            open: false,
            preset: None,
            piece: presets[1].1,
            carry: true,
            keep_shape: false,
            template: Template::Oval,
            template_size: 6000.0,
            delta: [0.0; 3],
            turn: 0.0,
            scale: 100.0,
            level: None,
            bank: None,
            lap_touched: false,
            ghost: None,
        }
    }
}

impl ShapesState {
    /// The transform values back to doing nothing (the piece stays picked).
    pub fn clear_transforms(&mut self) {
        (self.delta, self.turn, self.scale, self.level, self.bank) = ([0.0; 3], 0.0, 100.0, None, None);
    }

    /// Whether `which` would change anything.
    pub fn pending(&self, which: Which) -> bool {
        match which {
            Which::All => self.preset.is_some() || [Which::Move, Which::Turn, Which::Scale, Which::Level, Which::Bank].iter().any(|&w| self.pending(w)),
            Which::Piece => self.preset.is_some(),
            Which::Move => self.delta != [0.0; 3],
            Which::Turn => self.turn != 0.0,
            Which::Scale | Which::ScaleTall => self.scale != 100.0,
            Which::Level => self.level.is_some(),
            Which::Bank => self.bank.is_some(),
            Which::Mirror | Which::Slope | Which::Smooth | Which::Lap => true,
        }
    }

    /// What `All` would do, in a few words.
    pub fn summary(&self) -> String {
        let mut parts = Vec::new();
        if self.preset.is_some() {
            parts.push(self.piece.describe());
        }
        if self.delta != [0.0; 3] {
            parts.push(format!("move x {:+.0} y {:+.0} z {:+.0}", self.delta[0], self.delta[1], self.delta[2]));
        }
        if self.turn != 0.0 {
            parts.push(format!("turn {:+.0}°", self.turn));
        }
        if self.scale != 100.0 {
            parts.push(format!("scale {:.0}%", self.scale));
        }
        if let Some(y) = self.level {
            parts.push(format!("level at y {y:.0}"));
        }
        if let Some(b) = self.bank {
            parts.push(format!("bank {b:.0}°"));
        }
        parts.join(" + ")
    }
}

/// `group`'s points in order along a road of `n` points (`closed`: a
/// loop, where the order starts after the widest gap between them).
pub fn in_road_order(points: &[usize], n: usize, closed: bool) -> Vec<usize> {
    let mut sorted: Vec<usize> = points.iter().copied().filter(|&i| i < n).collect();
    sorted.sort_unstable();
    sorted.dedup();
    if !closed || sorted.len() < 2 {
        return sorted;
    }
    let gap = |k: usize| (sorted[(k + 1) % sorted.len()] + n - sorted[k]) % n;
    let widest = (0..sorted.len()).max_by_key(|&k| (gap(k), std::cmp::Reverse(k))).unwrap_or(0);
    let len = sorted.len();
    sorted.rotate_left((widest + 1) % len);
    sorted
}

/// Every point from `a` to `b` on a road of `n` points, inclusive: the
/// shorter way round on a loop.
pub fn range(a: usize, b: usize, n: usize, closed: bool) -> Vec<usize> {
    if !closed {
        return (a.min(b)..=a.max(b)).collect();
    }
    let forward = (b + n - a) % n;
    let (from, steps) = if forward <= n - forward { (a, forward) } else { (b, n - forward) };
    (0..=steps).map(|k| (from + k) % n).collect()
}

/// The transform that `which` names, on `points` of a road whose selected
/// points are `idx` (in road order); `start` is the lap's start line when
/// it is among them (it stays put: turning and scaling go about it).
fn transform(points: &[LayoutPoint], idx: &[usize], start: Option<usize>, state: &ShapesState, which: Which) -> Result<Vec<LayoutPoint>, String> {
    let holds_start = start.is_some_and(|s| idx.contains(&s));
    let pivot = match start.filter(|_| holds_start) {
        Some(s) => [points[s].x, points[s].y, points[s].z],
        None => middle(points, idx).ok_or("select points first")?,
    };
    let mut delta = state.delta;
    if holds_start {
        (delta[0], delta[2]) = (0.0, 0.0);
    }
    let place = |turn: f32, scale: f32, tall: bool, delta: V3| Change::Place { pivot, turn, scale, tall, delta };
    let mut out = points.to_vec();
    let all = which == Which::All;
    if (all || which == Which::Scale) && state.pending(Which::Scale) {
        out = changed(&out, idx, place(0.0, state.scale / 100.0, false, [0.0; 3]));
    }
    if which == Which::ScaleTall {
        out = changed(&out, idx, place(0.0, state.scale / 100.0, true, [0.0; 3]));
    }
    if (all || which == Which::Turn) && state.pending(Which::Turn) {
        out = changed(&out, idx, place(state.turn, 1.0, false, [0.0; 3]));
    }
    if (all || which == Which::Move) && state.pending(Which::Move) {
        out = changed(&out, idx, place(0.0, 1.0, false, delta));
    }
    if (all || which == Which::Level)
        && let Some(y) = state.level
    {
        out = changed(&out, idx, Change::Level(y));
    }
    if (all || which == Which::Bank)
        && let Some(b) = state.bank
    {
        out = changed(&out, idx, Change::Bank(b));
    }
    match which {
        Which::Slope => out = changed(&out, idx, Change::Slope),
        Which::Smooth => out = changed(&out, idx, Change::Smooth(3)),
        Which::Mirror => {
            let (a, b) = (out[*idx.first().ok_or("select points first")?], out[*idx.last().ok_or("select points first")?]);
            let heading = if (b.x - a.x).hypot(b.z - a.z) > 1.0 { gx_track::maneuver::heading_of([b.x - a.x, b.z - a.z]) } else { 0.0 };
            out = changed(&out, idx, Change::Mirror { pivot: [a.x, a.y, a.z], heading });
        }
        _ => {}
    }
    Ok(out)
}

/// The layout with `which` done to the selection `group` (or, with no
/// group, from the single point `single`): the road it changed and the
/// points selected after it (the piece's own, with the end points).
pub(super) fn apply_to(layout: &gx_track::layout::Layout, group: Option<&Group>, single: Option<(RoadId, usize)>, state: &ShapesState, which: Which) -> Result<(gx_track::layout::Layout, Option<Group>), String> {
    let mut out = layout.clone();
    if which == Which::Lap {
        let y = layout.points.first().map_or(600.0, |p| p.y);
        out.points = state.template.points(state.template_size, layout.width, y);
        out.open = false;
        out.start = 0;
        out.check().map_err(|e| e.to_string())?;
        return Ok((out, None));
    }
    let road = group.map(|g| g.road).or(single.map(|s| s.0)).ok_or("select a control point first")?;
    let (n, closed) = match road {
        RoadId::Lap => (layout.points.len(), !layout.open),
        RoadId::Free(r) => layout.roads.get(r).map(|road| (road.points.len(), road.closed)).ok_or("that road is gone")?,
    };
    let mut order: Vec<usize> = match (group, single) {
        (Some(g), _) => in_road_order(&g.points, n, closed),
        (None, Some((_, i))) => vec![i],
        _ => Vec::new(),
    };
    if order.is_empty() {
        return Err("select a control point first".into());
    }
    if (which == Which::All || which == Which::Piece) && state.preset.is_some() {
        let a = order[0];
        let (m, ends) = if order.len() >= 2 {
            let b = *order.last().expect("two");
            (out.lay_piece_between(road, a, b, &state.piece, state.keep_shape)?, 2)
        } else {
            (out.lay_piece(road, a, &state.piece, state.carry)?, 1)
        };
        // The selection is now the piece with its ends.
        let len = match road {
            RoadId::Lap => out.points.len(),
            RoadId::Free(r) => out.roads[r].points.len(),
        };
        order = (0..m + ends).map(|k| (a + k) % len).collect();
    }
    if which != Which::Piece {
        let start = (road == RoadId::Lap).then_some(out.start);
        let points = match road {
            RoadId::Lap => &out.points,
            RoadId::Free(r) => &out.roads[r].points,
        };
        order.retain(|&i| i < points.len());
        let next = transform(points, &order, start, state, which)?;
        if road == RoadId::Lap && next.get(out.start).is_some_and(|p| p.x.abs() > 1e-3 || p.z.abs() > 1e-3) {
            return Err("the start line's point stays at x = z = 0".into());
        }
        match road {
            RoadId::Lap => out.points = next,
            RoadId::Free(r) => out.roads[r].points = next,
        }
    }
    out.check().map_err(|e| e.to_string())?;
    Ok((out, Some(Group::new(road, order))))
}

/// A small drawing of `piece` laid from the bottom middle of `rect`,
/// heading up the picture (seen from above); hills and ramps are drawn
/// from the side.
pub fn sketch(painter: &egui::Painter, rect: egui::Rect, piece: &Maneuver, colour: egui::Color32) {
    let side_view = matches!(piece, Maneuver::Hill { .. } | Maneuver::Ramp { .. });
    let Ok((points, _)) = piece.lay(gx_track::maneuver::Pose { at: [0.0; 3], heading: 0.0 }) else { return };
    let mut all: Vec<[f32; 2]> = vec![[0.0, 0.0]];
    for p in &points {
        // Screen x right, y up the picture.
        all.push(if side_view { [-p.z, p.y] } else { [p.x, -p.z] });
    }
    let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
    for p in &all {
        for k in 0..2 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    let span = (hi[0] - lo[0]).max(hi[1] - lo[1]).max(1.0);
    let inner = rect.shrink(4.0);
    let fit = inner.width().min(inner.height()) / span;
    let mid = [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0];
    let at = |p: [f32; 2]| inner.center() + egui::vec2((p[0] - mid[0]) * fit, -(p[1] - mid[1]) * fit);
    // A smooth line through the points.
    let pts: Vec<egui::Pos2> = all.iter().map(|&p| at(p)).collect();
    painter.add(egui::Shape::line(pts.clone(), egui::Stroke::new(2.0_f32, colour)));
    painter.circle_filled(pts[0], 2.5, colour.gamma_multiply(0.6));
    if let Some(&end) = pts.last() {
        painter.circle_filled(end, 2.5, colour);
    }
}

impl TrackTab {
    /// The middle of the selected group (two or more points).
    pub(super) fn group_pivot(&self) -> Option<V3> {
        let group = self.group.as_ref().filter(|g| g.points.len() >= 2)?;
        middle(self.road_points_of(group.road)?, &group.points)
    }

    pub(super) fn road_points_of(&self, road: RoadId) -> Option<&Vec<LayoutPoint>> {
        match road {
            RoadId::Lap => Some(&self.doc.layout.points),
            RoadId::Free(r) => self.doc.layout.roads.get(r).map(|road| &road.points),
        }
    }

    fn road_shape(&self, road: RoadId) -> Option<(usize, bool)> {
        match road {
            RoadId::Lap => Some((self.doc.layout.points.len(), !self.doc.layout.open)),
            RoadId::Free(r) => self.doc.layout.roads.get(r).map(|road| (road.points.len(), road.closed)),
        }
    }

    /// The selected point of `road`, if any (where a Shift+click range starts).
    fn anchor_on(&self, road: RoadId) -> Option<usize> {
        match (road, self.doc.selection(), self.doc.road_point()) {
            (RoadId::Lap, Some(s), _) => Some(s),
            (RoadId::Free(r), _, Some((rr, s))) if rr == r => Some(s),
            _ => None,
        }
    }

    /// Ctrl+click on a point: in or out of the points selected together (a
    /// point of another road starts a new group with the one selected).
    pub(super) fn toggle_in_group(&mut self, road: RoadId, i: usize) {
        let mut group = match self.group.take() {
            Some(g) if g.road == road => g,
            _ => Group::new(road, self.anchor_on(road).into_iter().collect()),
        };
        if let Some(at) = group.points.iter().position(|&p| p == i) {
            group.points.remove(at);
        } else {
            group.points.push(i);
            group.points.sort_unstable();
        }
        let n = group.points.len();
        self.group = (n > 0).then_some(group);
        self.status = format!("{n} point{} selected: drag one to move them all; Shapes & turns (M) shapes the road between the first and the last", if n == 1 { "" } else { "s" });
    }

    /// Shift+click on a point: it, the selected point, and every point
    /// between them (the shorter way round a loop).
    pub(super) fn select_range_to(&mut self, road: RoadId, i: usize) {
        let Some((n, closed)) = self.road_shape(road) else { return };
        let Some(anchor) = self.anchor_on(road) else {
            match road {
                RoadId::Lap => self.doc.select_point(Some(i)),
                RoadId::Free(r) => self.doc.select_road_point(r, i),
            }
            return;
        };
        let points = range(anchor, i, n, closed);
        self.group = Some(Group::new(road, points.clone()));
        self.status = format!("points {} to {} selected ({}): drag one to move them all; Shapes & turns (M) shapes the road between them", points.first().copied().unwrap_or(0), points.last().copied().unwrap_or(0), points.len());
    }

    /// Select `points` of `road` together.
    pub(super) fn select_group(&mut self, road: RoadId, points: Vec<usize>) {
        let group = Group::new(road, points);
        let n = group.points.len();
        self.whole_road = None;
        self.objects.clear();
        self.doc.select_effect(None);
        match (road, group.points.first()) {
            (RoadId::Lap, Some(&i)) => self.doc.select_point(Some(i)),
            (RoadId::Free(r), Some(&i)) => self.doc.select_road_point(r, i),
            _ => {}
        }
        self.group = (n > 0).then_some(group);
        self.status = format!("{n} points selected");
    }

    /// The lap points between the marked stretch's ends.
    pub(super) fn select_stretch_points(&mut self) -> Result<(), String> {
        let (at, _) = crate::layout_doc::lap_point_distances(&self.doc.layout).ok_or("the lap road is open: Shift+click its points or drag a box round them")?;
        let (from, to) = self.timeline.range.ok_or("mark a stretch first (Shift+click the road)")?;
        let inside: Vec<usize> = at.iter().enumerate().filter(|(_, d)| (from..=to).contains(*d)).map(|(i, _)| i).collect();
        if inside.is_empty() {
            return Err("no control point lies on the marked stretch".into());
        }
        self.select_group(RoadId::Lap, inside);
        Ok(())
    }

    /// Delete every point of the group, one undo step.
    pub(super) fn delete_group(&mut self) -> Result<(), String> {
        let group = self.group.take().ok_or("nothing is selected")?;
        self.doc.begin_gesture();
        let mut result = Ok(());
        for &i in group.points.iter().rev() {
            let step = match group.road {
                RoadId::Lap => self.doc.delete(i),
                RoadId::Free(r) => self.doc.delete_road_point(r, i),
            };
            if let Err(e) = step {
                result = Err(e);
                break;
            }
        }
        self.doc.end_gesture();
        if result.is_err() {
            self.doc.undo();
        }
        result
    }

    /// The single point a piece starts from when no group is selected.
    fn single_point(&self) -> Option<(RoadId, usize)> {
        if self.group.as_ref().is_some_and(|g| g.points.len() >= 2) {
            return None;
        }
        self.group.as_ref().and_then(|g| g.points.first().map(|&i| (g.road, i))).or(self.doc.picked())
    }

    /// The first and the last selected point along their road.
    pub(super) fn selection_ends(&self) -> Option<(RoadId, usize, Option<usize>)> {
        if let Some(g) = self.group.as_ref().filter(|g| g.points.len() >= 2) {
            let (n, closed) = self.road_shape(g.road)?;
            let order = in_road_order(&g.points, n, closed);
            return Some((g.road, order[0], order.last().copied()));
        }
        self.single_point().map(|(road, i)| (road, i, None))
    }

    /// Make `which` (one undo step); the selection follows.
    pub(super) fn apply_shapes(&mut self, which: Which) -> Result<(), String> {
        let (next, group) = apply_to(&self.doc.layout, self.group.as_ref().filter(|g| g.points.len() >= 2), self.single_point(), &self.shapes, which)?;
        self.doc.set_layout(next)?;
        let summary = if which == Which::All { self.shapes.summary() } else { format!("{which:?}").to_lowercase() };
        match which {
            Which::Lap => {
                self.group = None;
                self.doc.select_point(None);
                self.reset_camera();
            }
            _ => {
                if let Some(g) = group.filter(|g| g.points.len() >= 2) {
                    self.group = Some(g);
                }
            }
        }
        match which {
            Which::All => {
                self.shapes.clear_transforms();
                self.shapes.preset = None;
            }
            Which::Piece => self.shapes.preset = None,
            Which::Move => self.shapes.delta = [0.0; 3],
            Which::Turn => self.shapes.turn = 0.0,
            Which::Scale | Which::ScaleTall => self.shapes.scale = 100.0,
            Which::Level => self.shapes.level = None,
            Which::Bank => self.shapes.bank = None,
            _ => {}
        }
        self.status = format!("applied: {summary}");
        Ok(())
    }

    /// The preview: the road as `which` would leave it (cyan: its middle
    /// dashed, its edges dotted), remade only when something it hangs on
    /// changes.
    pub(super) fn shapes_ghost(&mut self, which: Option<Which>) -> Vec<crate::scene::Line> {
        let Some(which) = which.filter(|_| self.shapes.open) else { return Vec::new() };
        if !self.shapes.pending(which) {
            return Vec::new();
        }
        let s = &self.shapes;
        let key = format!("{} {which:?} {:?} {:?} {:?} {} {} {:?} {:?} {} {:?} {:?} {:?} {:?} {} {}", self.doc.revision(), s.preset, s.piece, self.group, s.carry, s.keep_shape, s.delta, s.turn, s.scale, s.level, s.bank, self.single_point(), s.template, s.template_size, self.doc.layout.width);
        if self.shapes.ghost.as_ref().map(|g| &g.0) != Some(&key) {
            let lines = apply_to(&self.doc.layout, self.group.as_ref().filter(|g| g.points.len() >= 2), self.single_point(), &self.shapes, which)
                .ok()
                .and_then(|(layout, group)| {
                    let road = if which == Which::Lap { RoadId::Lap } else { group.map(|g| g.road)? };
                    let (points, closed, width) = match road {
                        RoadId::Lap => (layout.points.clone(), !layout.open, layout.width),
                        RoadId::Free(r) => (layout.roads.get(r)?.points.clone(), layout.roads[r].closed, layout.roads[r].width.unwrap_or(layout.width)),
                    };
                    let path = gx_track::layout::road_path(&points, closed, layout.spline, width, 8.0)?;
                    // Only where the road would change: cells the road
                    // passes through now are left out.
                    let cell = |p: [f32; 3]| [(p[0] / 6.0).floor() as i32, (p[1] / 6.0).floor() as i32, (p[2] / 6.0).floor() as i32];
                    let now: std::collections::HashSet<[i32; 3]> = {
                        let l = &self.doc.layout;
                        let current = match road {
                            RoadId::Lap => Some((l.points.clone(), !l.open)),
                            RoadId::Free(r) => l.roads.get(r).map(|road| (road.points.clone(), road.closed)),
                        };
                        current
                            .and_then(|(pts, closed)| gx_track::layout::road_path(&pts, closed, l.spline, width, 2.0))
                            .map(|p| p.samples.iter().flat_map(|s| {
                                let c = cell(s.position);
                                (-1..=1).flat_map(move |i| (-1..=1).flat_map(move |j| (-1..=1).map(move |k| [c[0] + i, c[1] + j, c[2] + k])))
                            }).collect())
                            .unwrap_or_default()
                    };
                    let same = |a: [f32; 3], b: [f32; 3]| now.contains(&cell(a)) && now.contains(&cell(b));
                    let half = width / 2.0;
                    let edge = |p: &gx_track::layout::PathSample, side: f32| [p.position[0] + p.right[0] * half * side, p.position[1] + p.right[1] * half * side + 1.0, p.position[2] + p.right[2] * half * side];
                    let mut out = Vec::new();
                    for (k, w) in path.samples.windows(2).enumerate() {
                        if same(w[0].position, w[1].position) {
                            continue;
                        }
                        if k % 3 != 2 {
                            out.push(crate::scene::Line { a: w[0].position, b: w[1].position, color: [120, 240, 255, 240] });
                        }
                        if k % 2 == 0 {
                            for side in [-1.0, 1.0] {
                                out.push(crate::scene::Line { a: edge(&w[0], side), b: edge(&w[1], side), color: [120, 240, 255, 150] });
                            }
                        }
                    }
                    Some(out)
                })
                .unwrap_or_default();
            self.shapes.ghost = Some((key, lines));
        }
        self.shapes.ghost.as_ref().map(|g| g.1.clone()).unwrap_or_default()
    }

    /// The "Shapes & turns" window. Returns what the preview should show.
    pub(super) fn shapes_window(&mut self, ctx: &egui::Context) {
        if !self.shapes.open {
            self.shapes_preview = None;
            return;
        }
        let mut open = true;
        let mut apply: Option<Which> = None;
        let mut hovered: Option<Which> = None;
        let mut select: Option<Action> = None;
        egui::Window::new("Shapes & turns").open(&mut open).resizable(true).default_width(400.0).default_height(700.0).default_pos(ctx.content_rect().right_top() + egui::vec2(-440.0, 90.0)).show(ctx, |ui| {
            egui::ScrollArea::vertical().max_height(ctx.content_rect().height() - 160.0).show(ui, |ui| {
                let ends = self.selection_ends();
                match ends {
                    Some((road, a, Some(b))) => {
                        let between = self.road_shape(road).map_or(0, |(n, _)| (b + n - a) % n).saturating_sub(1);
                        ui.label(format!("Between point {a} and point {b}{}: a piece replaces the {between} point{} between them", road_label(road), if between == 1 { "" } else { "s" }));
                    }
                    Some((road, a, None)) => {
                        ui.label(format!("From point {a}{}, along the road's heading. Shift+click another point to work between the two", road_label(road)));
                    }
                    None => {
                        ui.colored_label(crate::theme::palette(ui.ctx()).warn, "Select a control point. Shift+click a second one for the points between them; Ctrl+click adds one point");
                    }
                }
                ui.add_space(4.0);
                ui.strong("A piece of road");
                let presets = Maneuver::presets(self.doc.layout.width);
                let colour = ui.visuals().strong_text_color();
                egui::Grid::new("shape_presets").spacing([4.0, 4.0]).show(ui, |ui| {
                    for (k, (name, piece)) in presets.iter().enumerate() {
                        let picked = self.shapes.preset == Some(k);
                        let (rect, response) = ui.allocate_exact_size(egui::vec2(66.0, 56.0), egui::Sense::click());
                        let fill = if picked { ui.visuals().selection.bg_fill } else if response.hovered() { ui.visuals().widgets.hovered.bg_fill } else { ui.visuals().extreme_bg_color };
                        ui.painter().rect_filled(rect, 4.0, fill);
                        sketch(ui.painter(), egui::Rect::from_min_size(rect.min, egui::vec2(66.0, 40.0)), piece, colour);
                        ui.painter().text(rect.center_bottom() - egui::vec2(0.0, 9.0), egui::Align2::CENTER_CENTER, *name, crate::theme::small(ui.painter().ctx()), colour);
                        if response.on_hover_text(format!("{} (click again: no piece)", piece.describe())).clicked() {
                            if picked {
                                self.shapes.preset = None;
                            } else {
                                self.shapes.preset = Some(k);
                                self.shapes.piece = *piece;
                            }
                            self.shapes.lap_touched = false;
                        }
                        if k % 5 == 4 {
                            ui.end_row();
                        }
                    }
                });
                if self.shapes.preset.is_some() {
                    if self.piece_fields(ui) {
                        self.shapes.lap_touched = false;
                    }
                    if matches!(ends, Some((_, _, Some(_)))) {
                        ui.pick_value(&mut self.shapes.keep_shape, false, "Bend it to end on the second point (nothing else moves)");
                        ui.pick_value(&mut self.shapes.keep_shape, true, "Keep its exact shape: the second point and the rest of the road move to its end");
                    } else {
                        ui.check(&mut self.shapes.carry, "The rest of the road follows on from its end").on_hover_text("Off: the points after it stay, and the road bends back to them");
                    }
                    ui.horizontal(|ui| {
                        let b = ui.add_enabled(ends.is_some(), egui::Button::new("Apply piece"));
                        if b.hovered() {
                            hovered = Some(Which::Piece);
                        }
                        if b.clicked() {
                            apply = Some(Which::Piece);
                        }
                        if let Err(why) = self.shapes.piece.check() {
                            ui.colored_label(crate::theme::palette(ui.ctx()).bad, why);
                        }
                    });
                }

                ui.separator();
                ui.strong("The selected points");
                let count = self.group.as_ref().map_or(0, |g| g.points.len());
                ui.horizontal_wrapped(|ui| {
                    ui.label(if count >= 2 { format!("{count} selected.") } else { "Select them:".to_string() });
                    if ui.button("The marked stretch's points").on_hover_text("Every lap point between the ends of the stretch marked on the road (Shift+click the road)").clicked() {
                        select = Some(Box::new(|tab: &mut TrackTab| tab.select_stretch_points()));
                    }
                    if ui.button("Every lap point").clicked() {
                        let n = self.doc.layout.points.len();
                        select = Some(Box::new(move |tab: &mut TrackTab| {
                            tab.select_group(RoadId::Lap, (0..n).collect());
                            Ok(())
                        }));
                    }
                    if count > 0 && ui.button("Select none").clicked() {
                        self.group = None;
                    }
                });
                ui.add_enabled_ui(ends.is_some(), |ui| self.group_fields(ui, &mut apply, &mut hovered));

                ui.separator();
                ui.horizontal(|ui| {
                    let any = self.shapes.pending(Which::All);
                    let b = ui.add_enabled(any && ends.is_some(), egui::Button::new(egui::RichText::new("✔ Apply all").strong()).min_size(egui::vec2(110.0, 26.0)));
                    if b.hovered() {
                        hovered = Some(Which::All);
                    }
                    if b.clicked() {
                        apply = Some(Which::All);
                    }
                    if ui.add_enabled(any, egui::Button::new("Reset")).on_hover_text("Every value back to doing nothing, no piece").clicked() {
                        self.shapes.clear_transforms();
                        self.shapes.preset = None;
                    }
                });
                ui.weak(if self.shapes.pending(Which::All) { format!("Previewed in cyan: {}", self.shapes.summary()) } else { "Pick a piece or set a value: the preview shows it before you apply it".to_string() });

                ui.separator();
                egui::CollapsingHeader::new("Replace your track with a starter lap").id_salt("starter_lap").default_open(false).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        let before = (self.shapes.template, self.shapes.template_size);
                        egui::ComboBox::from_id_salt("lap_template").selected_text(self.shapes.template.name()).show_ui(ui, |ui| {
                            for t in Template::ALL {
                                ui.selectable_value(&mut self.shapes.template, t, t.name());
                            }
                        });
                        crate::fields::resettable(ui, &mut self.shapes.template_size, |v| egui::DragValue::new(v).range(2000.0..=40000.0).speed(50.0).suffix(" across"));
                        if before != (self.shapes.template, self.shapes.template_size) {
                            self.shapes.lap_touched = true;
                        }
                    });
                    ui.label("Replace your currently built track with the above selection. Pads and other items keep their distances along the lap; Ctrl+Z brings your track back.");
                    let b = ui.button("Replace lap");
                    if b.hovered() {
                        hovered = Some(Which::Lap);
                    }
                    if b.clicked() {
                        apply = Some(Which::Lap);
                    }
                });
            });
        });
        if let Some(act) = select {
            let result = act(self);
            self.edited(result);
        }
        if let Some(which) = apply {
            let result = self.apply_shapes(which);
            self.edited(result);
            self.shapes.lap_touched = false;
        }
        // The preview: what is pointed at, else the starter lap just
        // changed, else everything set.
        self.shapes_preview = Some(hovered.unwrap_or(if self.shapes.lap_touched { Which::Lap } else { Which::All }));
        self.shapes.open = open;
    }

    /// The picked piece's sizes; whether one changed.
    fn piece_fields(&mut self, ui: &mut egui::Ui) -> bool {
        let width = self.doc.layout.width;
        let mut touched = false;
        let mut size = |ui: &mut egui::Ui, v: &mut f32, name: &str, min: f32, max: f32, unit: &str| {
            ui.horizontal(|ui| {
                ui.label(name);
                touched |= crate::fields::resettable(ui, v, |v| egui::DragValue::new(v).range(min..=max).speed(((max - min) / 400.0).max(0.1)).suffix(unit)).changed();
            });
        };
        match &mut self.shapes.piece {
            Maneuver::Straight { length } => size(ui, length, "Length", 10.0, 20000.0, ""),
            Maneuver::Turn { angle, radius, bank } => {
                size(ui, angle, "Angle (− left, + right)", -360.0, 360.0, "°");
                size(ui, radius, "Radius", width * 0.6, 20000.0, "");
                size(ui, bank, "Bank into the turn", -80.0, 80.0, "°");
            }
            Maneuver::SBend { offset, length } | Maneuver::Chicane { offset, length } => {
                size(ui, offset, "Sideways (− left, + right)", -5000.0, 5000.0, "");
                size(ui, length, "Length", 50.0, 20000.0, "");
            }
            Maneuver::Hill { length, height } => {
                size(ui, height, "Height (− a dip)", -3000.0, 3000.0, "");
                size(ui, length, "Length", 50.0, 20000.0, "");
            }
            Maneuver::Ramp { length, rise } => {
                size(ui, rise, "Rise (− down)", -5000.0, 5000.0, "");
                size(ui, length, "Length", 50.0, 20000.0, "");
            }
            Maneuver::Helix { turns, radius, rise, bank } => {
                size(ui, turns, "Turns (− left, + right)", -8.0, 8.0, "");
                size(ui, radius, "Radius", width * 0.6, 20000.0, "");
                size(ui, rise, "Climb a turn (− down)", -3000.0, 3000.0, "");
                size(ui, bank, "Bank into the turn", -80.0, 80.0, "°");
                if rise.abs() < width * 1.2 && turns.abs() >= 1.0 {
                    ui.colored_label(crate::theme::palette(ui.ctx()).warn, format!("Each turn passes {:.0} over the last: machines need about {:.0}", rise.abs(), width * 1.2));
                }
            }
        }
        touched
    }

    /// The selected points' transform form: each row previews when its
    /// value is set (with the others, as Apply all would) or its Apply is
    /// pointed at, and its Apply makes that row alone.
    fn group_fields(&mut self, ui: &mut egui::Ui, apply: &mut Option<Which>, hovered: &mut Option<Which>) {
        let holds_start = self.group.as_ref().is_some_and(|g| g.road == RoadId::Lap && g.points.contains(&self.doc.layout.start));
        let pivot = self.group_pivot();
        if let Some(p) = pivot {
            ui.weak(format!("Middle at {}", super::guides::xyz(p)));
        }
        if holds_start {
            ui.weak("The start line's point is selected: it stays put, so turns and scales go about it and moves only raise or lower.");
        }
        let mut button = |ui: &mut egui::Ui, text: &str, which: Which, enabled: bool, tip: &str| {
            let b = ui.add_enabled(enabled, egui::Button::new(text)).on_hover_text(tip);
            if b.hovered() {
                *hovered = Some(which);
            }
            if b.clicked() {
                *apply = Some(which);
            }
        };
        let middle_y = pivot.map_or(0.0, |p| p[1]);
        let first_bank = self.selection_ends().and_then(|(road, a, _)| self.road_points_of(road)?.get(a).map(|p| p.bank)).unwrap_or(0.0);
        let s = &mut self.shapes;
        let mut touched = false;
        egui::Grid::new("group_form").num_columns(3).spacing([6.0, 4.0]).show(ui, |ui| {
            ui.label("Move");
            ui.horizontal(|ui| {
                for (k, axis) in ["x", "y", "z"].iter().enumerate() {
                    touched |= crate::fields::resettable(ui, &mut s.delta[k], |v| egui::DragValue::new(v).speed(5.0).prefix(format!("{axis} "))).changed();
                }
            });
            button(ui, "Apply", Which::Move, s.pending(Which::Move), "Move them by this much");
            ui.end_row();
            ui.label("Turn");
            touched |= crate::fields::resettable(ui, &mut s.turn, |v| egui::DragValue::new(v).range(-360.0..=360.0).speed(1.0).suffix("° (+ right)")).changed();
            ui.horizontal(|ui| {
                button(ui, "Apply", Which::Turn, s.pending(Which::Turn), "Turn them about their middle");
                button(ui, "Mirror", Which::Mirror, true, "Flip them left to right across the line from the first to the last (banks flip too)");
            });
            ui.end_row();
            ui.label("Scale");
            touched |= crate::fields::resettable(ui, &mut s.scale, |v| egui::DragValue::new(v).range(5.0..=1000.0).speed(1.0).suffix(" %")).changed();
            ui.horizontal(|ui| {
                button(ui, "Apply", Which::Scale, s.pending(Which::Scale), "On the ground: the turns get wider or tighter, heights stay");
                button(ui, "With heights", Which::ScaleTall, s.pending(Which::Scale), "Heights scale too, about the middle");
            });
            ui.end_row();
            ui.label("Height");
            let mut y = s.level.unwrap_or(middle_y);
            if crate::fields::resettable(ui, &mut y, |v| egui::DragValue::new(v).speed(5.0).prefix("y ")).changed() {
                s.level = Some(y);
                touched = true;
            }
            ui.horizontal(|ui| {
                button(ui, "Level", Which::Level, s.level.is_some(), "Every selected point at this height");
                button(ui, "Slope", Which::Slope, true, "A steady slope from the first selected point to the last");
                button(ui, "Smooth", Which::Smooth, true, "Even out bumps in the heights (the ends stay)");
            });
            ui.end_row();
            ui.label("Bank");
            let mut bank = s.bank.unwrap_or(first_bank);
            if crate::fields::resettable(ui, &mut bank, |v| egui::DragValue::new(v).range(-gx_track::layout::MAX_BANK..=gx_track::layout::MAX_BANK).speed(1.0).suffix("°")).changed() {
                s.bank = Some(bank);
                touched = true;
            }
            button(ui, "Apply", Which::Bank, s.bank.is_some(), "Every selected point banked this much");
            ui.end_row();
        });
        if touched {
            s.lap_touched = false;
        }
        if ui.add_enabled(self.group.as_ref().is_some_and(|g| g.points.len() >= 2), egui::Button::new("🗑 Delete these points")).clicked() {
            let result = self.delete_group();
            self.edited(result);
        }
    }
}

fn road_label(road: RoadId) -> String {
    match road {
        RoadId::Lap => String::new(),
        RoadId::Free(r) => format!(" of road {}", r + 1),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(x: f32, y: f32, z: f32) -> LayoutPoint {
        LayoutPoint { x, y, z, bank: 0.0, width: None, pitch: None, turn: None }
    }

    #[test]
    fn a_group_turns_scales_and_moves_about_its_pivot_and_leaves_the_rest() {
        let points = vec![p(0.0, 0.0, 0.0), p(100.0, 10.0, 0.0), p(200.0, 20.0, 0.0), p(300.0, 0.0, 0.0)];
        let out = changed(&points, &[1, 2], Change::Place { pivot: [150.0, 0.0, 0.0], turn: 90.0, scale: 2.0, tall: false, delta: [0.0, 5.0, 0.0] });
        assert_eq!(out[0], points[0]);
        assert_eq!(out[3], points[3]);
        // (−50, 0) from the pivot, doubled and turned 90° right (toward −z… +z): x' = −z s, z' = x s.
        assert!((out[1].x - 150.0).abs() < 1e-3 && (out[1].z + 100.0).abs() < 1e-3, "{:?}", out[1]);
        assert_eq!(out[1].y, 15.0);
    }

    #[test]
    fn heights_level_slope_and_smooth() {
        let points = vec![p(0.0, 0.0, 0.0), p(1.0, 100.0, 0.0), p(2.0, 0.0, 0.0), p(3.0, 60.0, 0.0)];
        let level = changed(&points, &[1, 2], Change::Level(30.0));
        assert_eq!((level[1].y, level[2].y, level[3].y), (30.0, 30.0, 60.0));
        let slope = changed(&points, &[0, 1, 2, 3], Change::Slope);
        assert_eq!(slope.iter().map(|p| p.y).collect::<Vec<_>>(), vec![0.0, 20.0, 40.0, 60.0]);
        let smooth = changed(&points, &[0, 1, 2, 3], Change::Smooth(1));
        assert_eq!((smooth[0].y, smooth[3].y), (0.0, 60.0), "the ends stay");
        assert!(smooth[1].y < 100.0 && smooth[2].y > 0.0);
    }

    #[test]
    fn mirroring_flips_across_the_line_and_flips_banks() {
        let mut points = vec![p(0.0, 0.0, 0.0), p(50.0, 0.0, -100.0), p(0.0, 0.0, -200.0)];
        points[1].bank = 10.0;
        // The line from (0,0) toward −z: heading 0, right is +x.
        let out = changed(&points, &[0, 1, 2], Change::Mirror { pivot: [0.0; 3], heading: 0.0 });
        assert!((out[1].x + 50.0).abs() < 1e-3 && (out[1].z + 100.0).abs() < 1e-3, "{:?}", out[1]);
        assert_eq!(out[1].bank, -10.0);
        assert_eq!(out[2].x, 0.0);
    }

    #[test]
    fn ranges_go_the_short_way_round_and_groups_read_along_the_road() {
        assert_eq!(range(2, 5, 20, true), vec![2, 3, 4, 5]);
        assert_eq!(range(5, 2, 20, true), vec![2, 3, 4, 5], "either click order");
        assert_eq!(range(18, 1, 20, true), vec![18, 19, 0, 1], "over the start of a loop");
        assert_eq!(range(18, 1, 20, false), (1..=18).collect::<Vec<_>>(), "a road with ends has one way");
        assert_eq!(in_road_order(&[0, 1, 18, 19], 20, true), vec![18, 19, 0, 1]);
        assert_eq!(in_road_order(&[3, 9, 4], 20, true), vec![3, 4, 9]);
        assert_eq!(in_road_order(&[1, 18], 20, false), vec![1, 18]);
    }

    #[test]
    fn groups_keep_their_points_in_order_once() {
        assert_eq!(Group::new(RoadId::Lap, vec![3, 1, 3, 2]).points, vec![1, 2, 3]);
        assert_eq!(middle(&[p(0.0, 0.0, 0.0), p(10.0, 20.0, 30.0)], &[0, 1]), Some([5.0, 10.0, 15.0]));
        assert_eq!(middle(&[], &[0]), None);
    }
}
