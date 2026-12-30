//! Roads with ends: cut, close and join the roads of a [`Layout`].
//!
//! A layout holds the lap road (`points`, a loop unless `open`) and free
//! roads (`roads`). These operations change which points belong to which
//! road and keep every lap item: on an open lap road an item's distance is
//! measured from the start line (`points[start]`), negative before it, so
//! cutting and joining away from an item never moves it. Nothing here
//! builds game data; only a closed lap with no loose roads builds
//! ([`Layout::track`]).
//!
//! Spec: working notes "2026-10-06-open-tracks-design".

use crate::layout::{Layout, LayoutPoint, Road, point_distances};
use thiserror::Error;

/// One road of a layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RoadId {
    Lap,
    Free(usize),
}

/// One end of a road with ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum End {
    First,
    Last,
}

#[derive(Debug, Error, PartialEq)]
pub enum RoadError {
    #[error("there is no such road")]
    NoRoad,
    #[error("there is no such span on this road")]
    NoSpan,
    #[error("this road is a loop and has no ends")]
    Closed,
    #[error("this road already has two ends")]
    Open,
    #[error("a cut here would leave a single point; delete the end point instead")]
    TooShort,
    #[error("a loop needs three points")]
    LoopTooShort,
    #[error("{0} item(s) lie on the part that would leave the lap road; move or delete them first")]
    ItemsLeave(usize),
    #[error("these are the same end")]
    SameEnd,
    #[error("this road carries {0} item(s) and would be joined back to front, which would put them on the wrong side: join its other end, or remove them first")]
    ItemsTurn(usize),
    #[error("the road's points do not make a road")]
    Points,
    #[error("{0}")]
    Cannot(String),
}

/// Where a free road goes into the closed lap ([`Layout::insertion`]).
#[derive(Debug, Clone, PartialEq)]
pub struct Insertion {
    /// The lap distances (from the start line) the road replaces.
    pub from: f32,
    pub to: f32,
    /// The road goes in last point first.
    pub reversed: bool,
    /// The spots on the lap where it leaves the lap road and comes back.
    pub entry: [f32; 3],
    pub exit: [f32; 3],
    /// The lap's new part: a node at `entry`, a curve onto the road, the
    /// road, a curve back, a node at `exit`.
    pub points: Vec<LayoutPoint>,
    /// Where each of the road's points (in the order they are driven) is
    /// in `points`.
    road_at: Vec<usize>,
}

/// Nodes of a curve from `a` (heading `out` on the ground) to `b`
/// (arriving along `into`), climbing evenly: none when the two are within
/// 20 units (plain road joins them).
fn connector(a: LayoutPoint, out: [f32; 2], b: LayoutPoint, into: [f32; 2]) -> Vec<LayoutPoint> {
    let reach = (b.x - a.x).hypot(b.z - a.z);
    if reach < 20.0 {
        return Vec::new();
    }
    [0.25f32, 0.5, 0.75]
        .into_iter()
        .map(|t| {
            let (t2, t3) = (t * t, t * t * t);
            let (h00, h10, h01, h11) = (2.0 * t3 - 3.0 * t2 + 1.0, t3 - 2.0 * t2 + t, -2.0 * t3 + 3.0 * t2, t3 - t2);
            let smooth = 3.0 * t2 - 2.0 * t3;
            LayoutPoint {
                x: h00 * a.x + h10 * out[0] * reach + h01 * b.x + h11 * into[0] * reach,
                y: a.y + (b.y - a.y) * smooth,
                z: h00 * a.z + h10 * out[1] * reach + h01 * b.z + h11 * into[1] * reach,
                bank: a.bank + (b.bank - a.bank) * smooth,
                width: None,
 pitch: None, turn: None,
            }
        })
        .collect()
}

fn ground_heading(from: &LayoutPoint, to: &LayoutPoint) -> [f32; 2] {
    let d = [to.x - from.x, to.z - from.z];
    let length = d[0].hypot(d[1]).max(1e-6);
    [d[0] / length, d[1] / length]
}

impl Layout {
    /// The points of `road`, and whether it is a loop.
    pub fn road(&self, road: RoadId) -> Option<(&[LayoutPoint], bool)> {
        match road {
            RoadId::Lap => Some((&self.points, !self.open)),
            RoadId::Free(i) => self.roads.get(i).map(|r| (r.points.as_slice(), r.closed)),
        }
    }

    pub fn road_points_mut(&mut self, road: RoadId) -> Option<&mut Vec<LayoutPoint>> {
        match road {
            RoadId::Lap => Some(&mut self.points),
            RoadId::Free(i) => self.roads.get_mut(i).map(|r| &mut r.points),
        }
    }

    pub fn road_width(&self, road: RoadId) -> f32 {
        match road {
            RoadId::Lap => self.width,
            RoadId::Free(i) => self.roads.get(i).and_then(|r| r.width).unwrap_or(self.width),
        }
    }

    /// Every road: the lap road, then the free roads.
    pub fn road_ids(&self) -> impl Iterator<Item = RoadId> + use<> {
        std::iter::once(RoadId::Lap).chain((0..self.roads.len()).map(RoadId::Free))
    }

    /// Lap distances the lap road covers: `(0, lap)` for a loop,
    /// `(−before, after)` around the start line when it has ends.
    pub fn lap_extent(&self) -> Option<(f32, f32)> {
        let (distances, length) = point_distances(&self.points, !self.open, self.spline)?;
        let start = *distances.get(self.start)?;
        Some(((-start) as f32, (length - start) as f32))
    }

    /// How free road `road` would be made part of the closed lap, where it
    /// lies now: the lap leaves its road at the spot nearest one end of
    /// the road, runs through the road and comes back at the spot nearest
    /// its other end, with a smooth curve at each end where they are
    /// apart. The stretch of lap between the two spots is replaced; it
    /// never holds the start line, and the road is driven in the lap's
    /// direction (so it may go in last point first).
    pub fn insertion(&self, road: usize) -> Result<Insertion, RoadError> {
        const MARGIN: f32 = 30.0;
        const LEAST: f32 = 60.0;
        let cannot = |why: &str| RoadError::Cannot(why.to_string());
        if self.open {
            return Err(cannot("The lap road is open: drag one of this road's ends onto a lap road end to join them"));
        }
        let own = self.roads.get(road).ok_or(RoadError::NoRoad)?;
        if own.closed {
            return Err(cannot("This road is a loop: split it first"));
        }
        if own.points.len() < 2 {
            return Err(RoadError::Points);
        }
        let path = self.path_of(RoadId::Lap, 8.0).ok_or(RoadError::Points)?;
        let length = path.length;
        if length < 2.0 * MARGIN + LEAST + 10.0 {
            return Err(cannot("The lap is too short to take a road in"));
        }
        let start = path.point_distances.get(self.start).copied().unwrap_or(0.0);
        let along = |s: &crate::layout::PathSample| (s.distance - start).rem_euclid(length);
        let nearest = |p: &LayoutPoint| {
            let d = |s: &crate::layout::PathSample| (s.position[0] - p.x).powi(2) + (s.position[1] - p.y).powi(2) + (s.position[2] - p.z).powi(2);
            path.samples.iter().min_by(|a, b| d(a).total_cmp(&d(b))).map(along).unwrap_or(0.0)
        };
        let mut driven = own.points.clone();
        let (mut from, mut to) = (nearest(&driven[0]), nearest(&driven[driven.len() - 1]));
        let reversed = to < from;
        if reversed {
            driven.reverse();
            for p in &mut driven {
                p.bank = -p.bank;
            }
            std::mem::swap(&mut from, &mut to);
        }
        from = from.clamp(MARGIN, length - MARGIN - LEAST);
        to = to.clamp(from + LEAST, length - MARGIN);
        let spot = |at: f32| -> Option<(LayoutPoint, [f32; 2])> {
            let s = path.samples.iter().min_by(|a, b| (along(a) - at).abs().total_cmp(&(along(b) - at).abs()))?;
            let flat = s.tangent[0].hypot(s.tangent[2]).max(1e-6);
            Some((s.point(self.points.iter().any(|p| p.width.is_some())), [s.tangent[0] / flat, s.tangent[2] / flat]))
        };
        let ((entry, entry_heading), (exit, exit_heading)) = (spot(from).ok_or(RoadError::Points)?, spot(to).ok_or(RoadError::Points)?);
        let apart = |a: &LayoutPoint, b: &LayoutPoint| ((a.x - b.x).powi(2) + (a.y - b.y).powi(2) + (a.z - b.z).powi(2)).sqrt();
        let last = driven.len() - 1;
        let mut points = vec![entry];
        points.extend(connector(entry, entry_heading, driven[0], ground_heading(&driven[0], &driven[1])));
        let mut road_at = Vec::with_capacity(driven.len());
        for (i, p) in driven.iter().enumerate() {
            // An end that is on the lap already is the node there.
            if i == 0 && apart(p, &entry) < 1.0 {
                road_at.push(0);
            } else if i == last && apart(p, &exit) < 1.0 {
                road_at.push(usize::MAX);
            } else {
                road_at.push(points.len());
                points.push(*p);
            }
        }
        points.extend(connector(driven[last], ground_heading(&driven[last - 1], &driven[last]), exit, exit_heading));
        points.push(exit);
        for at in &mut road_at {
            if *at == usize::MAX {
                *at = points.len() - 1;
            }
        }
        Ok(Insertion { from, to, reversed, entry: [entry.x, entry.y, entry.z], exit: [exit.x, exit.y, exit.z], points, road_at })
    }

    /// Make free road `road` part of the closed lap as [`Layout::insertion`]
    /// says. The lap's items past the replaced stretch keep their place on
    /// the road (their distances move on by the change in length); the
    /// road's looks come with it (turned when it goes in last point first),
    /// and its other items too unless it is turned. The start line stays.
    pub fn insert_into_lap(&mut self, road: usize) -> Result<Insertion, RoadError> {
        let plan = self.insertion(road)?;
        let mut out = self.clone();
        let spline = self.spline;
        let (distances, length) = point_distances(&self.points, true, spline).ok_or(RoadError::Points)?;
        let n = self.points.len();
        let start = distances[self.start];
        let along = |i: usize| (distances[i] - start).rem_euclid(length) as f32;
        let order: Vec<usize> = (0..n).map(|k| (self.start + k) % n).collect();
        let before: Vec<LayoutPoint> = order.iter().filter(|&&i| i == self.start || along(i) < plan.from - 1.0).map(|&i| self.points[i]).collect();
        let after: Vec<LayoutPoint> = order.iter().filter(|&&i| i != self.start && along(i) > plan.to + 1.0).map(|&i| self.points[i]).collect();
        let first = before.len();
        out.points = before;
        out.points.extend(plan.points.iter().copied());
        out.points.extend(after);
        out.start = 0;
        let (new_distances, new_length) = point_distances(&out.points, true, spline).ok_or(RoadError::Points)?;
        // The lap's items keep their place between the control points that
        // stay (the whole lap's curve shifts a little when points change);
        // those on the replaced stretch keep their share of the way along it.
        let kept = |keep: &dyn Fn(usize) -> bool| -> Vec<f64> { order.iter().filter(|&&i| keep(i)).map(|&i| f64::from(along(i))).collect() };
        let (entry_at, exit_at) = (new_distances[first], new_distances[first + plan.points.len() - 1]);
        let mut head_old = kept(&|i| i == self.start || along(i) < plan.from - 1.0);
        let mut head_new: Vec<f64> = new_distances[..first].to_vec();
        head_old.push(f64::from(plan.from));
        head_new.push(entry_at);
        let mut tail_old = vec![f64::from(plan.to)];
        let mut tail_new = vec![exit_at];
        tail_old.extend(kept(&|i| i != self.start && along(i) > plan.to + 1.0));
        tail_new.extend(new_distances[first + plan.points.len()..].iter().copied());
        tail_old.push(length);
        tail_new.push(new_length);
        let moved = |d: &mut f32| {
            let at = f64::from(*d);
            *d = if *d <= plan.from {
                crate::layout::carry(at, &head_old, &head_new)
            } else if *d >= plan.to {
                crate::layout::carry(at, &tail_old, &tail_new)
            } else {
                crate::layout::carry(at, &[f64::from(plan.from), f64::from(plan.to)], &[entry_at, exit_at])
            } as f32;
        };
        out.lap_distances_mut().into_iter().for_each(moved);
        for gap in &mut out.gaps {
            moved(&mut gap.from);
            moved(&mut gap.to);
        }
        for paint in &mut out.paint {
            moved(&mut paint.from);
            moved(&mut paint.to);
        }
        // The road's own items, at their places in the lap.
        let own_points: Vec<LayoutPoint> = if plan.reversed { self.roads[road].points.iter().rev().copied().collect() } else { self.roads[road].points.clone() };
        let (own, own_length) = point_distances(&own_points, false, spline).ok_or(RoadError::Points)?;
        let raced: Vec<f64> = plan.road_at.iter().map(|&k| new_distances[first + k]).collect();
        let items = &self.roads[road].items;
        let mut carried = if plan.reversed { items.turned_looks(own_length as f32) } else { items.clone() };
        carried.remap(|d| crate::layout::carry(f64::from(d), &own, &raced).rem_euclid(new_length) as f32);
        out.add_lap_items(carried);
        out.remove_road(road)?;
        out.check().map_err(|e| RoadError::Cannot(e.to_string()))?;
        *self = out;
        Ok(plan)
    }

    /// Every lap-distance field of the lap road's items (a branch's own
    /// items are measured from its fork and are not among them).
    pub(crate) fn lap_distances_mut(&mut self) -> Vec<&mut f32> {
        let mut all: Vec<&mut f32> = Vec::new();
        all.extend(self.effects.dash.iter_mut().map(|d| &mut d.at));
        for r in &mut self.effects.recover {
            all.extend([&mut r.from, &mut r.to]);
        }
        for p in &mut self.effects.surfaces {
            all.extend([&mut p.from, &mut p.to]);
        }
        for s in &mut self.sections {
            all.extend([&mut s.from, &mut s.to]);
        }
        for r in &mut self.rails {
            all.extend([&mut r.from, &mut r.to]);
        }
        for look in &mut self.looks {
            all.push(&mut look.at);
        }
        for used in &mut self.design_uses {
            all.extend([&mut used.from, &mut used.to]);
        }
        for p in &mut self.profiles {
            all.extend([&mut p.from, &mut p.to]);
        }
        for b in &mut self.branches {
            all.extend([&mut b.from, &mut b.to]);
        }
        all.extend(self.goal.iter_mut().flat_map(crate::goal::Goal::distances_mut));
        all
    }

    /// From and to of every lap item (a dash plate is a point).
    pub fn lap_item_spans(&self) -> Vec<(f32, f32)> {
        let e = &self.effects;
        (e.dash.iter().map(|d| (d.at, d.at)))
            .chain(e.recover.iter().map(|r| (r.from, r.to)))
            .chain(e.surfaces.iter().map(|p| (p.from, p.to)))
            .chain(self.sections.iter().map(|s| (s.from, s.to)))
            .chain(self.rails.iter().map(|r| (r.from, r.to)))
            .chain(self.profiles.iter().map(|p| (p.from, p.to)))
            .chain(self.branches.iter().map(|b| (b.from, b.to)))
            .collect()
    }

    /// How many lap items lie (wholly or partly) off the lap road: beyond
    /// an open lap road's ends.
    pub fn items_off_road(&self) -> usize {
        let Some((before, after)) = self.lap_extent() else { return 0 };
        let on = |d: f32| (before - 1e-3..=after + 1e-3).contains(&d);
        self.lap_item_spans().into_iter().filter(|&(from, to)| !(on(from) && on(to) && from <= to)).count()
    }

    /// Remove the span that starts at control point `span` of `road`. A
    /// loop becomes a road with ends (its points rotated so the cut is at
    /// the ends); a road with ends becomes two, the part without the start
    /// line a new free road (returned).
    pub fn cut(&mut self, road: RoadId, span: usize) -> Result<Option<RoadId>, RoadError> {
        let (points, closed) = self.road(road).ok_or(RoadError::NoRoad)?;
        let n = points.len();
        if closed {
            if span >= n {
                return Err(RoadError::NoSpan);
            }
            let first = (span + 1) % n;
            match road {
                RoadId::Lap => {
                    let (distances, lap) = point_distances(&self.points, true, self.spline).ok_or(RoadError::Points)?;
                    // Cutting the closing span moves nothing before the line.
                    let far = if first == 0 { f64::INFINITY } else { distances[first] };
                    for d in self.lap_distances_mut() {
                        if f64::from(*d) >= far {
                            *d = (f64::from(*d) - lap) as f32;
                        }
                    }
                    self.points.rotate_left(first);
                    self.start = (n - first) % n;
                    self.open = true;
                }
                RoadId::Free(i) => {
                    self.roads[i].points.rotate_left(first);
                    self.roads[i].closed = false;
                }
            }
            return Ok(None);
        }
        if span + 1 >= n {
            return Err(RoadError::NoSpan);
        }
        if span < 1 || n - (span + 1) < 2 {
            return Err(RoadError::TooShort);
        }
        let new = RoadId::Free(self.roads.len());
        match road {
            RoadId::Lap => {
                let (distances, length) = point_distances(&self.points, false, self.spline).ok_or(RoadError::Points)?;
                let start = distances[self.start];
                let keeps_head = self.start <= span;
                let leaving = if keeps_head { distances[span + 1]..=length } else { 0.0..=distances[span] };
                let on = |d: f32| leaving.contains(&(start + f64::from(d)));
                let leave = self.lap_item_spans().into_iter().filter(|&(from, to)| on(from) || on(to)).count();
                if leave > 0 {
                    return Err(RoadError::ItemsLeave(leave));
                }
                let tail = self.points.split_off(span + 1);
                let other = if keeps_head {
                    tail
                } else {
                    self.start -= span + 1;
                    std::mem::replace(&mut self.points, tail)
                };
                self.roads.push(Road { points: other, ..Road::default() });
            }
            RoadId::Free(i) => {
                let tail = self.roads[i].points.split_off(span + 1);
                let (width, hidden, ground, motion) = (self.roads[i].width, self.roads[i].hidden, self.roads[i].ground, self.roads[i].motion);
                self.roads.push(Road { points: tail, closed: false, width, hidden, ground, motion, ..Road::default() });
            }
        }
        Ok(Some(new))
    }

    /// Cut `road` at its control point `at` without removing any road: both
    /// sides keep the point, so the two ends touch but are not joined. A
    /// loop becomes one road whose ends touch; a road with ends becomes two
    /// (the lap road keeps the part with the start line) and the new road's
    /// id is returned. Touching ends race as plain road
    /// ([`Layout::drivable`]).
    pub fn split(&mut self, road: RoadId, at: usize) -> Result<Option<RoadId>, RoadError> {
        let (points, closed) = self.road(road).ok_or(RoadError::NoRoad)?;
        let n = points.len();
        if at >= n {
            return Err(RoadError::NoSpan);
        }
        if closed {
            match road {
                RoadId::Lap => {
                    let (distances, lap) = point_distances(&self.points, true, self.spline).ok_or(RoadError::Points)?;
                    // What lies past the cut is now before the start line.
                    let far = if at == 0 { f64::INFINITY } else { distances[at] };
                    for d in self.lap_distances_mut() {
                        if f64::from(*d) >= far {
                            *d = (f64::from(*d) - lap) as f32;
                        }
                    }
                    self.points.rotate_left(at);
                    self.points.push(self.points[0]);
                    self.start = (n - at) % n;
                    self.open = true;
                }
                RoadId::Free(i) => {
                    let own = &mut self.roads[i];
                    own.points.rotate_left(at);
                    own.points.push(own.points[0]);
                    own.closed = false;
                }
            }
            return Ok(None);
        }
        // An end is already cut; each side needs two points.
        if at == 0 || at + 1 >= n {
            return Err(RoadError::NoSpan);
        }
        let new = RoadId::Free(self.roads.len());
        let spline = self.spline;
        let measure = |points: &[LayoutPoint]| point_distances(points, false, spline).map(|(distances, _)| distances).ok_or(RoadError::Points);
        // An item wholly on the far side goes with it; one across the cut refuses it.
        let side = |from: f64, to: f64, edge: f64| if from >= edge - 1e-3 { Some(true) } else if to <= edge + 1e-3 { Some(false) } else { None };
        match road {
            RoadId::Lap => {
                let distances = measure(&self.points)?;
                let (start, edge) = (distances[self.start], distances[at]);
                let keeps_head = self.start <= at;
                let abs = |d: f32| start + f64::from(d);
                // `Some(true)`: on the part that leaves the lap road.
                let leaves = |from: f32, to: f32| side(abs(from), abs(to), edge).map(|after| after == keeps_head);
                crate::layout::split_looks(&mut self.looks, (edge - start) as f32);
                let across = self.lap_item_spans().into_iter().filter(|&(from, to)| leaves(from, to).is_none()).count();
                let branches = self.branches.iter().filter(|b| leaves(b.from, b.to) != Some(false)).count();
                if across + branches > 0 {
                    return Err(RoadError::ItemsLeave(across.max(branches)));
                }
                let mut gone = self.take_lap_items(|from, to| leaves(from, to) == Some(true));
                let tail = self.points.split_off(at);
                self.points.push(tail[0]);
                let other = if keeps_head {
                    tail
                } else {
                    self.start -= at;
                    std::mem::replace(&mut self.points, tail)
                };
                // What stays keeps its distance from the start line (cutting away
                // from an item never moves it); what goes is measured from the
                // piece's first point.
                gone.remap(|d| (abs(d) - if keeps_head { edge } else { 0.0 }) as f32);
                self.roads.push(Road { points: other, items: gone, ..Road::default() });
            }
            RoadId::Free(i) => {
                let distances = measure(&self.roads[i].points)?;
                let edge = distances[at];
                let leaves = |from: f32, to: f32| side(f64::from(from), f64::from(to), edge);
                crate::layout::split_looks(&mut self.roads[i].items.looks, edge as f32);
                let across = self.roads[i].items.spans().into_iter().filter(|&(from, to)| leaves(from, to).is_none()).count();
                if across > 0 {
                    return Err(RoadError::ItemsLeave(across));
                }
                let mut gone = self.roads[i].items.take(|from, to| leaves(from, to) == Some(true));
                let tail = self.roads[i].points.split_off(at);
                self.roads[i].points.push(tail[0]);
                gone.remap(|d| (f64::from(d) - edge) as f32);
                let (width, hidden, ground, motion) = (self.roads[i].width, self.roads[i].hidden, self.roads[i].ground, self.roads[i].motion);
                self.roads.push(Road { points: tail, closed: false, width, hidden, ground, motion, items: gone, goal: false });
            }
        }
        Ok(Some(new))
    }

    /// Join a road's own two ends with a new span (the inverse of the cut
    /// that opened it).
    pub fn close(&mut self, road: RoadId) -> Result<(), RoadError> {
        let (points, closed) = self.road(road).ok_or(RoadError::NoRoad)?;
        if closed {
            return Err(RoadError::Closed);
        }
        if points.len() < 3 {
            return Err(RoadError::LoopTooShort);
        }
        // Ends that touch (a cut that removed no road) are one point again.
        let n = points.len();
        let touch = n >= 4 && ((points[0].x - points[n - 1].x).powi(2) + (points[0].y - points[n - 1].y).powi(2) + (points[0].z - points[n - 1].z).powi(2)).sqrt() < 1.0;
        if touch {
            match road {
                // The start line's own point stays.
                RoadId::Lap if self.start == n - 1 => {
                    self.points.remove(0);
                    self.start = n - 2;
                }
                RoadId::Lap => {
                    self.points.pop();
                }
                RoadId::Free(i) => {
                    self.roads[i].points.pop();
                }
            }
        }
        match road {
            RoadId::Lap => {
                self.points.rotate_left(self.start);
                self.start = 0;
                self.open = false;
                let (_, lap) = point_distances(&self.points, true, self.spline).ok_or(RoadError::Points)?;
                for d in self.lap_distances_mut() {
                    if *d < 0.0 {
                        *d = (f64::from(*d) + lap) as f32;
                    }
                }
            }
            RoadId::Free(i) => self.roads[i].closed = true,
        }
        Ok(())
    }

    /// Make the roads of two ends one: the ends' points become a single
    /// point at `b`'s position (the start line's point never moves). The
    /// lap road keeps its direction; between two free roads `a`'s keeps
    /// its. Two ends of one road close it. Returns the road that remains.
    pub fn join(&mut self, a: (RoadId, End), b: (RoadId, End)) -> Result<RoadId, RoadError> {
        if a == b {
            return Err(RoadError::SameEnd);
        }
        for (road, _) in [a, b] {
            let (points, closed) = self.road(road).ok_or(RoadError::NoRoad)?;
            if closed {
                return Err(RoadError::Closed);
            }
            if points.len() < 2 {
                return Err(RoadError::Points);
            }
        }
        let end_point = |layout: &Layout, (road, end): (RoadId, End)| {
            let points = layout.road(road).map(|(points, _)| points).unwrap_or_default();
            match end {
                End::First => points[0],
                End::Last => points[points.len() - 1],
            }
        };
        let target = end_point(self, b);
        if a.0 == b.0 {
            let road = a.0;
            let start = if road == RoadId::Lap { Some(self.start) } else { None };
            let points = self.road_points_mut(road).ok_or(RoadError::NoRoad)?;
            let n = points.len();
            if n < 4 {
                return Err(RoadError::LoopTooShort);
            }
            // Drop a's point and leave b's, unless a's is the start line.
            let index = |end| if end == End::First { 0 } else { n - 1 };
            let drop = if start == Some(index(a.1)) { index(b.1) } else { index(a.1) };
            points.remove(drop);
            if let Some(start) = start
                && drop < start
            {
                self.start -= 1;
            }
            self.close(road)?;
            return Ok(road);
        }
        // The road that stays (the lap road, else a's) and the one merged in.
        let (keep, keep_end, other, other_end) = if b.0 == RoadId::Lap { (b.0, b.1, a.0, a.1) } else { (a.0, a.1, b.0, b.1) };
        let RoadId::Free(other_index) = other else { return Err(RoadError::NoRoad) };
        let mut incoming = self.roads[other_index].points.clone();
        // Oriented so `incoming` continues past the kept road's joined end.
        let reversed = (keep_end == End::Last) == (other_end == End::Last);
        let carried = self.roads[other_index].items.clone();
        if reversed && carried.has_fixed() {
            return Err(RoadError::ItemsTurn(carried.len()));
        }
        // Both roads' lengths as they are now, for carrying the items across.
        let spline = self.spline;
        let length = |points: &[LayoutPoint]| point_distances(points, false, spline).map(|(_, length)| length).ok_or(RoadError::Points);
        let own_points = self.road(keep).map(|(points, _)| points.to_vec()).ok_or(RoadError::NoRoad)?;
        let (own_length, other_length) = (length(&own_points)?, length(&incoming)?);
        // (Only looks are left on a road joined back to front: they turn with it.)
        let carried = if reversed { carried.turned_looks(other_length as f32) } else { carried };
        let old_start = if keep == RoadId::Lap { point_distances(&own_points, false, spline).map(|(d, _)| d[self.start]).ok_or(RoadError::Points)? } else { 0.0 };
        if reversed {
            incoming.reverse();
            for p in &mut incoming {
                p.bank = -p.bank;
            }
        }
        let mut merged = if b.0 == other { if keep_end == End::Last { incoming[0] } else { incoming[incoming.len() - 1] } } else { target };
        let start = if keep == RoadId::Lap { Some(self.start) } else { None };
        let points = self.road_points_mut(keep).ok_or(RoadError::NoRoad)?;
        let kept_index = if keep_end == End::Last { points.len() - 1 } else { 0 };
        if start == Some(kept_index) {
            merged = points[kept_index];
        }
        points[kept_index] = merged;
        if keep_end == End::Last {
            points.extend_from_slice(&incoming[1..]);
        } else {
            let added = incoming.len() - 1;
            points.splice(0..0, incoming[..added].iter().copied());
            if start.is_some() {
                self.start += added;
            }
        }
        // Items: the kept road's stay as they are (the lap's are measured from
        // the start line); the other road's follow on after it, or lead in before it.
        let mut carried = carried;
        match keep {
            RoadId::Lap => {
                carried.remap(|d| if keep_end == End::Last { (own_length + f64::from(d) - old_start) as f32 } else { (f64::from(d) - other_length - old_start) as f32 });
                self.add_lap_items(carried);
            }
            RoadId::Free(i) => {
                if keep_end == End::Last {
                    carried.remap(|d| (own_length + f64::from(d)) as f32);
                } else {
                    self.roads[i].items.remap(|d| (other_length + f64::from(d)) as f32);
                }
                self.roads[i].items.append(carried);
            }
        }
        self.roads.remove(other_index);
        Ok(match keep {
            RoadId::Free(i) if i > other_index => RoadId::Free(i - 1),
            keep => keep,
        })
    }

    /// Add a free road through `points` (two or more).
    pub fn add_road(&mut self, points: Vec<LayoutPoint>) -> Result<RoadId, RoadError> {
        if points.len() < 2 {
            return Err(RoadError::Points);
        }
        self.roads.push(Road { points, ..Road::default() });
        Ok(RoadId::Free(self.roads.len() - 1))
    }

    pub fn remove_road(&mut self, index: usize) -> Result<Road, RoadError> {
        if index >= self.roads.len() {
            return Err(RoadError::NoRoad);
        }
        Ok(self.roads.remove(index))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::generate::{DashPlate, GenerateError, RailSection, Rails};

    fn point(x: f32, y: f32, z: f32, bank: f32) -> LayoutPoint {
        LayoutPoint { x, y, z, bank, width: None, pitch: None, turn: None }
    }

    /// A six-point loop of about 2,300 units with a dash plate on each side
    /// of the lap and a one-rail stretch.
    fn lap() -> Layout {
        let mut layout: Layout = serde_json::from_str(r#"{"points": []}"#).unwrap();
        layout.points = vec![
            point(0.0, 0.0, 0.0, 0.0),
            point(0.0, 0.0, -400.0, 0.0),
            point(200.0, 0.0, -700.0, 10.0),
            point(600.0, 0.0, -700.0, 0.0),
            point(800.0, 0.0, -300.0, -5.0),
            point(500.0, 0.0, 200.0, 0.0),
        ];
        let dash = |at| DashPlate { at, ..serde_json::from_str(r#"{"at": 0}"#).unwrap() };
        layout.effects.dash = vec![dash(100.0), dash(1900.0)];
        layout.rails = vec![RailSection { from: 150.0, to: 300.0, rails: Rails::Left, hidden: false }];
        layout
    }

    #[test]
    fn a_split_keeps_all_the_road_and_touching_ends_race_as_one_lap() {
        let whole = lap();
        let closed = whole.drivable().unwrap().0;
        // The loop cut at point 3: one road, its two ends on that point.
        let mut layout = whole.clone();
        assert_eq!(layout.split(RoadId::Lap, 3), Ok(None));
        assert!(layout.open && layout.points.len() == 7 && layout.points[0] == layout.points[6] && layout.points[0] == whole.points[3]);
        assert_eq!(layout.points[layout.start], whole.points[0], "the start line stays");
        assert_eq!(layout.check(), Ok(()));
        // Cut again at the old point 1: two roads that touch there.
        let at = layout.points.iter().position(|p| *p == whole.points[1]).unwrap();
        let moved: Vec<f32> = distances(&layout);
        let made = layout.split(RoadId::Lap, at);
        let Ok(Some(RoadId::Free(0))) = made else { panic!("{made:?}") };
        assert_eq!(layout.roads[0].points.first(), Some(&whole.points[1]));
        assert_eq!(layout.points.last(), Some(&whole.points[1]), "both keep the point");
        assert_eq!(layout.points[layout.start], whole.points[0]);
        assert_eq!(distances(&layout), moved, "items keep their place");
        assert_eq!(layout.split(RoadId::Lap, 0), Err(RoadError::NoSpan), "an end is already cut");
        // Closing a road whose ends touch makes them one point again: the loop as it was.
        let mut again = whole.clone();
        again.split(RoadId::Lap, 3).unwrap();
        again.close(RoadId::Lap).unwrap();
        assert_eq!(again.points, whole.points);
        assert!(!again.open && again.start == 0);
        // Raced: the ends touch, so there is no gap and the lap is the loop it was.
        let (race, notes) = layout.drivable().unwrap();
        assert!(race.gaps.is_empty(), "{:?} {notes:?}", race.gaps);
        assert_eq!(race.points, closed.points, "{notes:?}");
        assert!(notes.iter().any(|n| n.contains("touch")), "{notes:?}");
        // Pull one piece away: now there is a gap again.
        for p in &mut layout.roads[0].points {
            p.y += 0.0;
            p.x += 900.0;
        }
        assert!(!layout.drivable().unwrap().0.gaps.is_empty());
    }

    #[test]
    fn a_cut_piece_keeps_its_items_and_a_join_brings_them_back() {
        let whole = lap();
        let closed = whole.drivable().unwrap().0;
        // The loop cut at point 3, then at point 5: the old points 3 → 4 → 5 become a road of their own.
        let mut layout = whole.clone();
        layout.split(RoadId::Lap, 3).unwrap();
        // A pad, a strip and a rail change on the part between the old points 3 and 5 (before the start line).
        let lap_road = point_distances(&layout.points, false, layout.spline).unwrap().0;
        let start = lap_road[layout.start];
        let on = |i: usize, part: f64| (lap_road[i] + part * (lap_road[i + 1] - lap_road[i]) - start) as f32;
        layout.effects.dash.push(DashPlate { at: on(0, 0.5), ..layout.effects.dash[0].clone() });
        layout.rails.push(RailSection { from: on(1, 0.2), to: on(1, 0.7), rails: Rails::Right, hidden: false });
        let items = layout.lap_item_spans().len();
        let at = layout.points.iter().position(|p| *p == whole.points[5]).unwrap();
        let made = layout.split(RoadId::Lap, at);
        assert_eq!(made, Ok(Some(RoadId::Free(0))), "nothing is refused: the items go with their piece");
        let piece = &layout.roads[0];
        assert!(piece.items.effects.dash.iter().any(|d| d.lateral == layout.roads[0].items.effects.dash[0].lateral) && piece.items.rails.len() == 1, "{:?}", piece.items);
        assert_eq!(layout.lap_item_spans().len() + piece.items.len(), items);
        // On the piece they are measured from its first point, between the same nodes as before.
        let own = point_distances(&piece.points, false, layout.spline).unwrap().0;
        assert!(piece.items.effects.dash.iter().any(|d| (f64::from(d.at) - (own[0] + own[1]) / 2.0).abs() < 8.0), "one halfway between its first two nodes: {:?}", piece.items.effects.dash);
        assert!(f64::from(piece.items.rails[0].from) > own[1] && f64::from(piece.items.rails[0].to) < own[2]);
        // An item across a cut still refuses it.
        let mut across = layout.clone();
        across.roads[0].items.rails[0].from = (own[0] + 5.0) as f32;
        assert_eq!(across.split(RoadId::Free(0), 1), Err(RoadError::ItemsLeave(1)));
        // Raced: the piece's items are in the lap at their places (the old lap's distances).
        let (race, notes) = layout.drivable().unwrap();
        assert_eq!(race.points, closed.points, "{notes:?}");
        assert_eq!(race.effects.dash.len(), 3, "{notes:?}");
        let lap_closed = point_distances(&closed.points, true, closed.spline).unwrap().0;
        let middle = (lap_closed[3] + lap_closed[4]) / 2.0;
        assert!(race.effects.dash.iter().any(|d| (f64::from(d.at) - middle).abs() < 25.0), "one between the loop's points 3 and 4 ({middle}): {:?}", race.effects.dash);
        assert!(race.rails.iter().any(|r| r.rails == Rails::Right && f64::from(r.from) > lap_closed[4] && f64::from(r.to) < lap_closed[5]));
        // Joined back end to end: the items are the lap road's again.
        let joined = layout.join((RoadId::Free(0), End::Last), (RoadId::Lap, End::First));
        assert_eq!(joined, Ok(RoadId::Lap));
        assert!(layout.roads.is_empty());
        assert_eq!(layout.lap_item_spans().len(), items);
        assert_eq!(layout.items_off_road(), 0);
        // A road with items is not joined back to front.
        let mut turned = whole.clone();
        turned.split(RoadId::Lap, 3).unwrap();
        let at = turned.points.iter().position(|p| *p == whole.points[1]).unwrap();
        turned.split(RoadId::Lap, at).unwrap();
        turned.roads[0].items.effects.dash.push(whole.effects.dash[0].clone());
        assert_eq!(turned.join((RoadId::Free(0), End::Last), (RoadId::Lap, End::Last)), Err(RoadError::ItemsTurn(1)));
    }

    fn distances(layout: &Layout) -> Vec<f32> {
        layout.lap_item_spans().into_iter().flat_map(|(a, b)| [a, b]).collect()
    }

    fn close_to(a: &[f32], b: &[f32]) -> bool {
        a.len() == b.len() && a.iter().zip(b).all(|(x, y)| (x - y).abs() < 0.01)
    }

    #[test]
    fn cutting_a_loop_opens_it_and_closing_restores_it() {
        let original = lap();
        let (all, length) = point_distances(&original.points, true, original.spline).unwrap();
        for span in 0..6 {
            let mut layout = original.clone();
            assert_eq!(layout.cut(RoadId::Lap, span), Ok(None));
            assert!(layout.open && layout.check().is_ok() && layout.check_grid_start().is_ok(), "span {span}: the start line is still at the origin");
            assert_eq!(layout.points[0], original.points[(span + 1) % 6], "span {span}: the far point of the cut is the first end");
            assert_eq!(layout.points[5], original.points[span], "span {span}: the near point is the last end");
            assert_eq!(layout.points[layout.start], original.points[0]);
            assert_eq!(layout.track().unwrap_err(), GenerateError::OpenLap);
            let (before, after) = layout.lap_extent().unwrap();
            assert!(before <= 0.0 && after >= 0.0 && f64::from(after - before) < length, "span {span}: extent {before}..{after}");
            // A plate at or beyond the cut's far point is before the line now.
            let moved = layout.effects.dash[1].at;
            if span < 5 && 1900.0 >= all[span + 1] {
                assert!((f64::from(moved) - (1900.0 - length)).abs() < 0.01 && moved > before, "span {span}: {moved} lies on the road before the line");
            } else {
                assert_eq!(moved, 1900.0, "span {span}: items short of the cut do not move");
            }
            layout.close(RoadId::Lap).unwrap();
            assert_eq!(layout.points, original.points, "span {span}");
            assert!(!layout.open && layout.start == 0);
            assert!(close_to(&distances(&layout), &distances(&original)), "span {span}: {:?}", distances(&layout));
            assert!(layout.track().is_ok());
        }
        let mut layout = original.clone();
        assert_eq!(layout.cut(RoadId::Lap, 6), Err(RoadError::NoSpan));
        assert_eq!(layout.close(RoadId::Lap), Err(RoadError::Closed));
    }

    #[test]
    fn an_item_on_the_removed_span_is_kept_off_the_road() {
        let mut layout = lap();
        // Span 0 is 0..400: the plate at 100 and the rails 150..300 lie on it.
        layout.cut(RoadId::Lap, 0).unwrap();
        let (before, after) = layout.lap_extent().unwrap();
        assert!((after - 0.0).abs() < 1e-3, "the start line is the last end");
        assert_eq!(layout.effects.dash[0].at, 100.0, "kept where it was");
        assert!(layout.effects.dash[0].at > after && layout.rails[0].from > after, "and now beyond the end");
        assert!(layout.effects.dash[1].at < 0.0 && layout.effects.dash[1].at > before);
        assert_eq!(layout.lap_item_spans().len(), 3, "nothing is dropped");
        assert_eq!(layout.items_off_road(), 2, "the plate and the rails on the removed span");
        assert_eq!(lap().items_off_road(), 0);
    }

    #[test]
    fn a_second_cut_splits_the_road_and_joins_restore_it() {
        let original = lap();
        let mut layout = original.clone();
        layout.cut(RoadId::Lap, 2).unwrap(); // open order 3 4 5 0 1 2, start 3
        assert_eq!(layout.start, 3);
        assert_eq!(layout.cut(RoadId::Lap, 0), Err(RoadError::TooShort), "one point cannot be a road");
        assert_eq!(layout.cut(RoadId::Lap, 4), Err(RoadError::TooShort));
        assert_eq!(layout.cut(RoadId::Lap, 5), Err(RoadError::NoSpan));
        let items = distances(&layout);
        assert_eq!(layout.cut(RoadId::Lap, 1), Ok(Some(RoadId::Free(0)))); // 3 4 | 5 0 1 2
        assert_eq!(layout.roads[0].points, [original.points[3], original.points[4]]);
        assert_eq!(layout.points, [original.points[5], original.points[0], original.points[1], original.points[2]]);
        assert_eq!(layout.start, 1);
        assert!(layout.check().is_ok() && layout.check_grid_start().is_ok());
        assert_eq!(distances(&layout), items, "distances from the start line do not change");
        assert_eq!(layout.track().unwrap_err(), GenerateError::OpenLap);
        // Join the free road's last point (4) back before the lap's first (5).
        let mut gap = layout.clone();
        gap.roads[0].points.push(point(500.0, 0.0, 200.0, 0.0));
        assert_eq!(gap.join((RoadId::Free(0), End::Last), (RoadId::Lap, End::First)), Ok(RoadId::Lap));
        assert!(gap.roads.is_empty());
        assert_eq!(gap.points, [3, 4, 5, 0, 1, 2].map(|i| original.points[i]));
        assert_eq!(gap.start, 3);
        assert_eq!(distances(&gap), items);
        gap.close(RoadId::Lap).unwrap();
        assert_eq!(gap.points, original.points);
        assert!(close_to(&distances(&gap), &distances(&original)));
    }

    #[test]
    fn a_split_is_refused_while_items_would_leave_the_lap_road() {
        let mut layout = lap();
        layout.cut(RoadId::Lap, 5).unwrap(); // the closing span: 0 1 2 3 4 5, start 0
        assert_eq!((layout.start, layout.effects.dash[1].at), (0, 1900.0));
        // Cutting 2|3 keeps 0..2; the plate at 1,900 (between 4 and 5) leaves.
        assert_eq!(layout.cut(RoadId::Lap, 2), Err(RoadError::ItemsLeave(1)));
        assert_eq!(layout.roads.len(), 0, "nothing changed");
        layout.effects.dash.pop();
        assert_eq!(layout.cut(RoadId::Lap, 2), Ok(Some(RoadId::Free(0))));
        assert_eq!(layout.lap_item_spans().len(), 2);
        // The free road splits freely and keeps its width and Hide.
        layout.roads[0].width = Some(60.0);
        layout.roads[0].points.push(point(900.0, 50.0, 600.0, 0.0));
        assert_eq!(layout.cut(RoadId::Free(0), 1), Ok(Some(RoadId::Free(1))));
        assert_eq!((layout.roads[0].points.len(), layout.roads[1].points.len(), layout.roads[1].width), (2, 2, Some(60.0)));
    }

    #[test]
    fn joins_reverse_the_incoming_road_when_the_ends_demand_it() {
        let mut layout = lap();
        layout.cut(RoadId::Lap, 5).unwrap();
        let far = vec![point(900.0, 300.0, 900.0, 20.0), point(700.0, 200.0, 600.0, 10.0), point(520.0, 10.0, 230.0, 5.0)];
        // Its LAST point is dragged onto the lap's last end (500, 0, 200).
        let road = layout.add_road(far.clone()).unwrap();
        assert_eq!(layout.join((road, End::Last), (RoadId::Lap, End::Last)), Ok(RoadId::Lap));
        assert_eq!(layout.points.len(), 8);
        assert_eq!(layout.points[5], point(500.0, 0.0, 200.0, 0.0), "the merged point is the target end's");
        assert_eq!(layout.points[6..], [point(700.0, 200.0, 600.0, -10.0), point(900.0, 300.0, 900.0, -20.0)], "reversed, banks negated");
        // The lap's end dragged onto a road's first point: the merged point is that road's.
        let mut layout = lap();
        layout.cut(RoadId::Lap, 5).unwrap();
        let road = layout.add_road(far.clone()).unwrap();
        layout.join((RoadId::Lap, End::Last), (road, End::First)).unwrap();
        assert_eq!(layout.points[5..], far[..], "the end moved to the road's first point");
        // The start line never moves: joined at the lap's first end (the start), it stays at the origin.
        let mut layout = lap();
        layout.cut(RoadId::Lap, 5).unwrap();
        let road = layout.add_road(far.clone()).unwrap();
        layout.join((RoadId::Lap, End::First), (road, End::Last)).unwrap();
        assert_eq!(layout.start, 2);
        assert_eq!(layout.points[2], point(0.0, 0.0, 0.0, 0.0));
        assert_eq!(layout.points[..2], far[..2]);
        assert!(layout.check_grid_start().is_ok());
        // Two free roads: a's direction stays, and indices close up.
        let mut layout = lap();
        let first = layout.add_road(far.clone()).unwrap();
        let second = layout.add_road(vec![point(-300.0, 0.0, 0.0, 0.0), point(-300.0, 0.0, -300.0, 0.0)]).unwrap();
        assert_eq!(layout.join((second, End::First), (first, End::First)), Ok(RoadId::Free(0)));
        assert_eq!(layout.roads.len(), 1);
        assert_eq!(layout.roads[0].points.len(), 4);
        assert_eq!(layout.roads[0].points[2], point(900.0, 300.0, 900.0, -20.0), "second's first end sits on first's first point (bank in the kept direction)");
        assert_eq!(layout.roads[0].points[3], point(-300.0, 0.0, -300.0, 0.0), "second keeps its direction");
        assert_eq!(layout.roads[0].points[0], point(520.0, 10.0, 230.0, -5.0), "first came in reversed");
        assert_eq!(layout.join((RoadId::Free(0), End::First), (RoadId::Free(0), End::First)), Err(RoadError::SameEnd));
        assert_eq!(layout.join((RoadId::Lap, End::First), (RoadId::Free(0), End::First)), Err(RoadError::Closed), "a loop has no ends");
    }

    #[test]
    fn joining_a_roads_own_ends_closes_it() {
        let mut layout = lap();
        let road = layout.add_road(vec![point(-300.0, 0.0, 0.0, 0.0), point(-300.0, 0.0, -300.0, 0.0), point(-600.0, 0.0, -300.0, 0.0), point(-600.0, 0.0, 10.0, 0.0)]).unwrap();
        assert_eq!(layout.join((road, End::Last), (road, End::First)), Ok(road));
        assert!(layout.roads[0].closed);
        assert_eq!(layout.roads[0].points.len(), 3, "the two ends became one point");
        assert_eq!(layout.cut(road, 2), Ok(None));
        assert!(!layout.roads[0].closed);
        assert_eq!(layout.remove_road(0).map(|r| r.points.len()), Ok(3));
        // On the lap road the start line's point is the one that stays.
        let mut layout = lap();
        layout.cut(RoadId::Lap, 5).unwrap();
        layout.join((RoadId::Lap, End::First), (RoadId::Lap, End::Last)).unwrap();
        assert!(!layout.open);
        assert_eq!(layout.points, lap().points[..5], "the far end went, the origin stayed");
        assert_eq!(layout.add_road(vec![point(0.0, 0.0, 0.0, 0.0)]), Err(RoadError::Points));
    }
    #[test]
    fn a_look_is_cut_with_its_road_turns_with_it_and_is_raced_where_its_road_is() {
        use crate::layout::RoadLook;
        let p = |x: f32, z: f32| LayoutPoint { x, y: 0.0, z, bank: 0.0, width: None, pitch: None, turn: None };
        let mut layout: Layout = serde_json::from_str(r#"{"width": 96, "points": [{"x":0,"y":0,"z":0},{"x":0,"y":0,"z":-600},{"x":600,"y":0,"z":-600},{"x":600,"y":0,"z":0}]}"#).unwrap();
        // A straight free road, 900 long, drawn as a retail road over 100..700.
        layout.add_road(vec![p(2000.0, 0.0), p(2300.0, 0.0), p(2600.0, 0.0), p(2900.0, 0.0)]).unwrap();
        let look = RoadLook { stage: 1, source_from: 1000.0, source_to: 1600.0, at: 100.0, reversed: false, hidden: false, laid: None, marks: Vec::new() };
        layout.roads[0].items.looks = vec![look.clone()];
        // Cut at its second point (300 along): the look is cut there too.
        let mut cut = layout.clone();
        assert_eq!(cut.split(RoadId::Free(0), 1), Ok(Some(RoadId::Free(1))));
        let (head, tail) = (&cut.roads[0].items.looks, &cut.roads[1].items.looks);
        assert!(head.len() == 1 && tail.len() == 1, "{head:?} {tail:?}");
        assert!((head[0].at - 100.0).abs() < 0.5 && (head[0].source_to - 1200.0).abs() < 0.5 && head[0].source_from == 1000.0, "{head:?}");
        assert!(tail[0].at.abs() < 0.5 && (tail[0].source_from - 1200.0).abs() < 0.5 && tail[0].source_to == 1600.0, "measured from the piece's first point: {tail:?}");
        // Joined back again end to end, the two parts lie where the one did.
        cut.join((RoadId::Free(0), End::Last), (RoadId::Free(1), End::First)).unwrap();
        let joined = &cut.roads[0].items.looks;
        assert!(joined.len() == 2 && (joined[1].at - 300.0).abs() < 0.5, "{joined:?}");
        // Joined to another road back to front, the look turns with it.
        let mut turned = layout.clone();
        turned.add_road(vec![p(2900.0, 400.0), p(3200.0, 400.0)]).unwrap();
        turned.join((RoadId::Free(1), End::First), (RoadId::Free(0), End::First)).unwrap();
        let road = turned.roads.iter().find(|r| !r.items.looks.is_empty()).expect("the look is kept");
        let (length, got) = (crate::layout::point_distances(&road.points, false, turned.spline).unwrap().1 as f32, &road.items.looks[0]);
        // The old road's 100..700 from its first point, now its last 900: 200..800 from its far end.
        assert!(got.reversed && got.length() == 600.0 && got.span().0 >= -1.0 && got.span().1 <= length + 1.0, "{got:?} on {length}");
        // Raced: the open lap and the road are chained, and the look is on the raced lap where its road is.
        let mut open = layout.clone();
        open.split(RoadId::Lap, 2).unwrap();
        let (race, notes) = open.drivable().unwrap();
        assert_eq!(race.looks.len(), 1, "{notes:?}");
        let track = race.track().unwrap();
        let sampler = track.surface_sampler();
        let middle = race.looks[0].span().0 + 300.0;
        let c = sampler.cross_section(middle).expect("on the lap").centre;
        // 400 along the road from its first point, or from its last when raced the other way.
        let expect = if race.looks[0].reversed { 2000.0 + 900.0 - 400.0 } else { 2000.0 + 400.0 };
        assert!((c[0] - expect).abs() < 40.0 && c[2].abs() < 40.0, "the look's middle is at {c:?}, expected x {expect} ({:?})", race.looks[0]);
    }

    #[test]
    fn a_road_goes_into_the_lap_where_it_lies_with_curves_at_its_ends() {
        use crate::layout::RoadLook;
        let p = |x: f32, z: f32| LayoutPoint { x, y: 0.0, z, bank: 0.0, width: None, pitch: None, turn: None };
        // A square lap, driven (0,0) → (0,-1200) → (1200,-1200) → (1200,0).
        let mut layout: Layout = serde_json::from_str(r#"{"width": 96, "points": [{"x":0,"y":0,"z":0},{"x":0,"y":0,"z":-1200},{"x":1200,"y":0,"z":-1200},{"x":1200,"y":0,"z":0}]}"#).unwrap();
        layout.effects.dash = vec![crate::generate::DashPlate { at: 300.0, lateral: 0.0, length: 20.0, width: 24.0, hidden: false }];
        let (_, lap) = point_distances(&layout.points, true, layout.spline).unwrap();
        let late = (lap - 600.0) as f32;
        layout.effects.dash.push(crate::generate::DashPlate { at: late, lateral: 0.0, length: 20.0, width: 24.0, hidden: false });
        let before = layout.clone().track().unwrap().surface_sampler().cross_section(late).unwrap().centre;
        // A bulging road beside the lap's far side, drawn against the lap's
        // direction, with a look on it.
        layout.add_road(vec![p(900.0, -1500.0), p(600.0, -1600.0), p(300.0, -1500.0)]).unwrap();
        layout.roads[0].items.looks = vec![RoadLook { stage: 1, source_from: 0.0, source_to: 300.0, at: 0.0, reversed: false, hidden: false, laid: None, marks: Vec::new() }];
        let plan = layout.insertion(0).unwrap();
        assert!(plan.reversed && plan.from < plan.to && plan.from > 20.0 && (plan.to as f64) < lap - 20.0, "{plan:?}");
        let mut inserted = layout.clone();
        inserted.insert_into_lap(0).unwrap();
        assert!(inserted.roads.is_empty() && !inserted.open && inserted.start == 0 && inserted.points[0] == layout.points[0], "the start line stays");
        assert_eq!(inserted.check(), Ok(()));
        // The road's own points are lap points now, and the lap still builds.
        for q in &layout.roads[0].points {
            assert!(inserted.points.iter().any(|l| (l.x, l.z) == (q.x, q.z)), "{q:?}");
        }
        let track = inserted.clone().track().unwrap();
        let sampler = track.surface_sampler();
        // The pad before the insertion did not move; the one after it is where it was on the road.
        assert!((inserted.effects.dash[0].at - 300.0).abs() < 40.0, "{}", inserted.effects.dash[0].at);
        let now = sampler.cross_section(inserted.effects.dash[1].at).unwrap().centre;
        assert!((0..3).all(|k| (now[k] - before[k]).abs() < 40.0), "{now:?} vs {before:?}");
        // The look came along, turned, and lies on the road's part of the lap.
        let look = &inserted.looks[0];
        let middle = sampler.cross_section(look.span().0 + 150.0).unwrap().centre;
        assert!(look.reversed && (middle[0] - 760.0).abs() < 100.0 && middle[2] < -1450.0, "{look:?} middle {middle:?}");
        // An open lap, a loop: refused with a reason.
        let mut open = layout.clone();
        open.split(RoadId::Lap, 2).unwrap();
        assert!(matches!(open.insertion(0), Err(RoadError::Cannot(_))));
    }

}
