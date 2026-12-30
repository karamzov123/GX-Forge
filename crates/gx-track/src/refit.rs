//! Milestone 4 step 3: reshape a retail course through control points.
//!
//! A [`Lens`] is a closed loop of control points fitted to a retail course's
//! main route: each point sits on the road centre at a lap distance
//! (`anchors`), with the road's bank and width there. [`apply`] takes the
//! fitted lens and an edited copy of it and bends the retail track graph by
//! their difference: at every lap distance `s` the edited lens frame and the
//! fitted one differ by a rigid move `D(s)` (plus a width ratio), and each
//! root segment's curves become `D(s(t)) · R(t)`, resampled into keys over
//! the stretch the moved points reach (a Catmull-Rom point reaches two
//! spans each way, and `D` meets the identity there with zero slope). Leaf
//! widths are scaled by the width ratio. The retail tree is kept as it is:
//! roots, children, flags, `+0x08` blocks, nodes and their record structure,
//! so main.rel's node-index special cases and junction routes stay valid;
//! checkpoint records, distances and the grid are then recomputed
//! ([`crate::edit::recompute_edited`]). An unedited lens changes nothing.

use crate::curve::{Keyframe, rotation_zyx};
use crate::edit::{MAX_KEYFRAMES, keyframe_of, record_chain, segment_curves};
use crate::layout::{LayoutPoint, Spline, SplineKind};
use crate::warp::{Frame, frame};
use gx_formats::coli_layout::{TrackGraph, TrackSegment};
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Default distance between fitted control points, in world units.
pub const DEFAULT_SPACING: f64 = 200.0;
/// Longest stretch of lap between two resampled keys, in world units
/// (halved down to [`MIN_KEY_STRIDE`] until the keys follow the bend).
const KEY_STRIDE: f64 = 40.0;
const MIN_KEY_STRIDE: f64 = 2.5;

#[derive(Debug, Error, PartialEq)]
pub enum RefitError {
    #[error("node {0}'s first checkpoint does not follow a modelled segment chain")]
    Unmodelled(usize),
    #[error("node {0}'s checkpoint times or distances are not finite and increasing")]
    Distances(usize),
    #[error("the course has no track nodes")]
    Empty,
    #[error("the edited lens must keep the fitted point count and anchors ({0})")]
    Shape(&'static str),
    #[error("control point {0} is not finite, or a width is not positive")]
    Point(usize),
    #[error("the start line must stay where the retail grid places racers (moved {0:.1} units or turned {1:.1} degrees)")]
    StartMoved(f64, f64),
    #[error("a curve would need {0} keys (limit {MAX_KEYFRAMES})")]
    TooManyKeys(usize),
    #[error("the bent curve is not finite near t = {0}")]
    NotFinite(f32),
    #[error("root {root}'s resampled curve misses the bend by {position:.2} units / {angle:.2} degrees near t = {t}")]
    Fidelity { root: usize, t: f32, position: f64, angle: f64 },
    #[error("{0}")]
    PointEdit(String),
}

/// Control points fitted to a retail course, with the lap distance and the
/// road width at each point.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Lens {
    /// Lap distance of each point (strictly increasing from 0).
    pub anchors: Vec<f32>,
    pub points: Vec<LayoutPoint>,
    pub widths: Vec<f32>,
}

/// One node's first checkpoint: where its root and curve time sit on the lap.
#[derive(Debug, Clone)]
struct NodeSpan {
    root: usize,
    t0: f32,
    t1: f32,
    s0: f64,
    s1: f64,
    chain: crate::curve::SegmentChain,
    /// The chain that ends in the road itself, where that is not where
    /// `chain` is ([`elsewhere`]) or it is raised.
    road: Option<crate::curve::SegmentChain>,
}

/// The main route of a track graph by lap distance (record 0 of each node;
/// retail distances chain from 0 to the track length).
#[derive(Debug, Clone)]
pub struct LapMap {
    spans: Vec<NodeSpan>,
    length: f64,
}

fn f32_at(record: &[u8; 0x50], at: usize) -> f32 {
    f32::from_be_bytes([record[at], record[at + 1], record[at + 2], record[at + 3]])
}

impl LapMap {
    pub fn new(graph: &TrackGraph) -> Result<Self, RefitError> {
        let mut spans = Vec::with_capacity(graph.nodes.len());
        for (n, node) in graph.nodes.iter().enumerate() {
            let record = node.checkpoints.first().ok_or(RefitError::Unmodelled(n))?;
            let root = graph.roots.get(node.root).ok_or(RefitError::Unmodelled(n))?;
            let chain = record_chain(root, 0).ok_or(RefitError::Unmodelled(n))?;
            let (t0, t1, s0, s1) = (f32_at(record, 0), f32_at(record, 4), f32_at(record, 0x40), f32_at(record, 0x44));
            if ![t0, t1, s0, s1].iter().all(|v| v.is_finite()) || t1 <= t0 || s1 < s0 {
                return Err(RefitError::Distances(n));
            }
            spans.push(NodeSpan { root: node.root, t0, t1, s0: f64::from(s0), s1: f64::from(s1), road: crate::convert::road_chain(root).filter(|road| road.1 || elsewhere(&chain, &road.0, (t0 + t1) / 2.0)).map(|road| road.0), chain });
        }
        let length = f64::from(graph.track_length);
        if spans.is_empty() || length.is_nan() || length <= 0.0 {
            return Err(RefitError::Empty);
        }
        Ok(Self { spans, length })
    }

    pub fn length(&self) -> f64 {
        self.length
    }

    fn span_at(&self, s: f64) -> (&NodeSpan, f32) {
        let s = s.rem_euclid(self.length);
        let i = self.spans.partition_point(|span| span.s1 <= s).min(self.spans.len() - 1);
        let span = &self.spans[i];
        let f = if span.s1 > span.s0 { ((s - span.s0) / (span.s1 - span.s0)).clamp(0.0, 1.0) } else { 0.0 };
        (span, span.t0 + (span.t1 - span.t0) * f as f32)
    }

    /// The road frame of the main route at lap distance `s`.
    pub fn frame(&self, s: f64) -> Option<Frame> {
        let (span, t) = self.span_at(s);
        frame(&span.chain, t)
    }

    /// Like [`Self::frame`], of the road itself: the main route may only be
    /// the path that it hangs under, and may be upside down where a raised
    /// road dips.
    pub fn road_frame(&self, s: f64) -> Option<Frame> {
        let (span, t) = self.span_at(s);
        frame(span.road.as_ref().unwrap_or(&span.chain), t).map(right_side_up)
    }

    /// Where the road ends in the air and goes on elsewhere, which the lap's
    /// distances do not count.
    pub fn jumps(&self) -> Vec<f64> {
        let ends = |span: &NodeSpan, t: f32| frame(span.road.as_ref().unwrap_or(&span.chain), t).map(|f| f.origin);
        self.spans
            .windows(2)
            .filter_map(|pair| {
                let (a, b) = (ends(&pair[0], pair[0].t1)?, ends(&pair[1], pair[1].t0)?);
                (dot(sub(a, b), sub(a, b)) > 9.0).then_some(pair[0].s1)
            })
            .collect()
    }

    /// Lap distance of curve time `t` on `root` (clamped to its nodes).
    fn root_s(&self, root: usize, t: f32) -> Option<f64> {
        let on: Vec<&NodeSpan> = self.spans.iter().filter(|s| s.root == root).collect();
        let first = on.first()?;
        let last = on.last()?;
        if t <= first.t0 {
            return Some(first.s0);
        }
        if t >= last.t1 {
            return Some(last.s1);
        }
        let span = on.iter().find(|s| t >= s.t0 && t <= s.t1).or(on.iter().find(|s| t < s.t0))?;
        let f = f64::from(((t - span.t0) / (span.t1 - span.t0)).clamp(0.0, 1.0));
        Some(span.s0 + (span.s1 - span.s0) * f)
    }

    /// Main-route nodes (one per track node, in lap order).
    pub fn node_count(&self) -> usize {
        self.spans.len()
    }

    /// Lap length of node `i`'s main-route checkpoint.
    pub fn node_length(&self, i: usize) -> Option<f64> {
        self.spans.get(i).map(|span| span.s1 - span.s0)
    }

    /// The road frame at fraction `f` (0..1) of node `i`'s curve time. The
    /// same node and fraction on a reshaped graph (same nodes) is the same
    /// place of the road, however the lap lengths changed.
    pub fn node_frame(&self, i: usize, f: f32) -> Option<Frame> {
        let span = self.spans.get(i)?;
        frame(&span.chain, span.t0 + (span.t1 - span.t0) * f.clamp(0.0, 1.0))
    }

    /// Curve time on `root` of lap distance `s` within the root's nodes.
    fn root_t(&self, root: usize, s: f64) -> Option<f32> {
        let on: Vec<&NodeSpan> = self.spans.iter().filter(|x| x.root == root).collect();
        let span = on.iter().find(|x| s >= x.s0 && s <= x.s1)?;
        let f = if span.s1 > span.s0 { (s - span.s0) / (span.s1 - span.s0) } else { 0.0 };
        Some(span.t0 + (span.t1 - span.t0) * f as f32)
    }

    /// The lap-distance range `[first s0, last s1]` of `root`'s nodes.
    fn root_range(&self, root: usize) -> Option<(f64, f64)> {
        let mut on = self.spans.iter().filter(|x| x.root == root);
        let first = on.next()?;
        let last = on.next_back().unwrap_or(first);
        Some((first.s0, last.s1))
    }
}

/// Half of Dragon Slope's road is mirrored: its y points into the road.
/// Its x and its heading are as everywhere (the lap lands on it from above).
pub(crate) fn right_side_up(mut f: Frame) -> Frame {
    let (r, u, w) = (f.right, f.up, f.forward);
    let across = [u[1] * w[2] - u[2] * w[1], u[2] * w[0] - u[0] * w[2], u[0] * w[1] - u[1] * w[0]];
    if dot(across, r) > 0.0 {
        f.up = u.map(|v| -v);
    }
    f
}

/// Whether the road itself is not where its `path` is at `t`: a path may
/// have no width (its scale is 1), or its road under it, or turned over.
fn elsewhere(path: &crate::curve::SegmentChain, road: &crate::curve::SegmentChain, t: f32) -> bool {
    let (Some(a), Some(b)) = (frame(path, t), frame(road, t)) else { return true };
    let away = sub(a.origin, b.origin);
    a.width <= 1.5 || dot(away, away) > 0.25 || dot(a.up, b.up) < 0.9
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
fn unit(v: [f64; 3]) -> Option<[f64; 3]> {
    let l = dot(v, v).sqrt();
    (l > 1e-12 && l.is_finite()).then(|| v.map(|x| x / l))
}

/// The level right of a forward direction (heading −z gives +x).
fn flat_right(forward: [f64; 3]) -> [f64; 3] {
    unit([-forward[2], 0.0, forward[0]]).unwrap_or([1.0, 0.0, 0.0])
}

/// Bank of a frame in degrees: how far its right edge dips below level
/// (positive = right edge down, the layout convention).
pub(crate) fn bank_of(f: &Frame) -> f64 {
    let r0 = flat_right(f.forward);
    let u0 = cross(r0, f.forward);
    (-dot(f.right, u0)).atan2(dot(f.right, r0)).to_degrees()
}

/// A stretch of a retail course's main route as control points: what the
/// track editor imports as a road (working notes "2026-10-06-imported-roads-design").
#[derive(Debug, Clone, PartialEq)]
pub struct Stretch {
    /// From the stretch's start to its end, in the course's own world
    /// coordinates, with the road's bank at each point.
    pub points: Vec<LayoutPoint>,
    /// The road's median width over the stretch (a branch route's own
    /// segment reads 1: use the track's width when this is under 20).
    pub width: f32,
    pub length: f32,
}

/// Default distance between an imported stretch's control points: close
/// enough that the editor's spline through them stays within a few units
/// of the retail centreline (retail test `imported_stretches_follow…`).
pub const IMPORT_SPACING: f64 = 100.0;
/// Most control points one imported stretch gets.
pub const IMPORT_POINTS: usize = 300;
/// Points are added until the road through them is this close to the
/// retail centreline everywhere (or [`IMPORT_POINTS`] is reached).
pub const IMPORT_TOLERANCE: f64 = 2.0;

impl LapMap {
    /// Control points along the main route from lap distance `from` to
    /// `to` (which may run past the start line, up to one lap on), about
    /// every `spacing` units, both ends included.
    pub fn stretch(&self, from: f64, to: f64, spacing: f64) -> Result<Stretch, RefitError> {
        let length = to - from;
        if !(from.is_finite() && to.is_finite() && spacing.is_finite()) || from < 0.0 || from >= self.length || length < 20.0 || length > self.length || spacing < 5.0 {
            return Err(RefitError::Shape("a stretch runs forward from inside the lap, 20 units to one lap long"));
        }
        let spans = ((length / spacing).round() as usize).clamp(1, IMPORT_POINTS / 2);
        let mut at: Vec<f64> = (0..=spans).map(|i| from + length * i as f64 / spans as f64).collect();
        // Where the spline through the points strays from the retail road
        // (sharp corners), a point is added at the worst place.
        let checks = ((length / 10.0) as usize).clamp(8, 4000);
        loop {
            let stretch = self.stretch_at(&at, length)?;
            if at.len() >= IMPORT_POINTS {
                return Ok(stretch);
            }
            let Some(path) = crate::layout::road_path(&stretch.points, false, SplineKind::Cubic, 96.0, 8.0) else { return Ok(stretch) };
            let mut worst = (IMPORT_TOLERANCE, None);
            for k in 1..checks {
                let s = from + length * k as f64 / checks as f64;
                let Some(f) = self.frame(s) else { continue };
                let off = path.distance_to(f.origin);
                // Not on top of a point already there.
                if off > worst.0 && at.iter().all(|a| (a - s).abs() >= 5.0) {
                    worst = (off, Some(s));
                }
            }
            match worst.1 {
                Some(s) => {
                    let i = at.partition_point(|&a| a < s);
                    at.insert(i, s);
                }
                None => return Ok(stretch),
            }
        }
    }

    /// The control points at lap distances `at` (rising).
    fn stretch_at(&self, at: &[f64], length: f64) -> Result<Stretch, RefitError> {
        let (mut points, mut widths, mut previous) = (Vec::with_capacity(at.len()), Vec::with_capacity(at.len()), None::<f64>);
        for &s in at {
            let f = self.frame(s).ok_or(RefitError::Unmodelled(self.span_at(s).0.root))?;
            let mut bank = bank_of(&f);
            if let Some(p) = previous {
                bank = p + (bank - p + 180.0).rem_euclid(360.0) - 180.0;
            }
            previous = Some(bank);
            let point = LayoutPoint { x: f.origin[0] as f32, y: f.origin[1] as f32, z: f.origin[2] as f32, bank: bank as f32, width: None, pitch: None, turn: None };
            // (Some courses' lap distance runs on where the road does not: no repeated points.)
            let apart = points.last().is_none_or(|q: &LayoutPoint| ((q.x - point.x).powi(2) + (q.y - point.y).powi(2) + (q.z - point.z).powi(2)).sqrt() >= 2.0);
            if apart {
                points.push(point);
                widths.push(f.width as f32);
            }
        }
        if points.len() < 2 {
            return Err(RefitError::Shape("the road does not move over this stretch"));
        }
        // Whole turns of roll do not show: keep the stretch's banks around level.
        let (low, high) = points.iter().fold((f32::MAX, f32::MIN), |(lo, hi), p| (lo.min(p.bank), hi.max(p.bank)));
        let turns = ((low + high) / 2.0 / 360.0).round() * 360.0;
        for p in &mut points {
            p.bank -= turns;
        }
        if points.iter().any(|p| p.bank.abs() > crate::layout::MAX_BANK) {
            return Err(RefitError::Shape("this stretch rolls through more than four full turns; take a shorter one"));
        }
        widths.sort_by(f32::total_cmp);
        Ok(Stretch { points, width: widths[widths.len() / 2], length: length as f32 })
    }
}

/// Move `points` rigidly (a turn about the vertical and a shift) so that
/// point `anchor` sits at `at` and the road's level heading there is
/// `heading` (x, z). The heading at an end is taken from its neighbour.
pub fn place(points: &mut [LayoutPoint], anchor: usize, at: [f32; 3], heading: [f32; 2]) {
    let n = points.len();
    if n < 2 || anchor >= n {
        return;
    }
    let (a, b) = (points[anchor.saturating_sub(1).min(n - 2)], points[(anchor.saturating_sub(1).min(n - 2)) + 1]);
    let own = [f64::from(b.x - a.x), f64::from(b.z - a.z)];
    let turn = f64::from(heading[1]).atan2(f64::from(heading[0])) - own[1].atan2(own[0]);
    let (sin, cos) = turn.sin_cos();
    let pivot = points[anchor];
    for p in points.iter_mut() {
        let (dx, dz) = (f64::from(p.x - pivot.x), f64::from(p.z - pivot.z));
        p.x = at[0] + (dx * cos - dz * sin) as f32;
        p.z = at[2] + (dx * sin + dz * cos) as f32;
        p.y = at[1] + (p.y - pivot.y);
    }
}

/// Fit a lens to `graph`'s main route: points every `spacing` units of lap
/// (at least 8, and [`MIN_POINT_GAP`] apart).
pub fn fit(graph: &TrackGraph, spacing: f64) -> Result<Lens, RefitError> {
    let map = LapMap::new(graph)?;
    let spacing = if spacing.is_finite() && spacing > 1.0 { spacing } else { DEFAULT_SPACING };
    let n = ((map.length / spacing).round() as usize).clamp(8, ((map.length / f64::from(MIN_POINT_GAP)) as usize).max(8));
    let at: Vec<f64> = (0..n).map(|i| map.length * i as f64 / n as f64).collect();
    fit_lap(&map, &at)
}

/// Fit control points at `anchors` (lap distances rising from 0 and below
/// the track length, as a lens keeps them); [`fit`] is the evenly spaced
/// case.
pub fn fit_at(graph: &TrackGraph, anchors: &[f32]) -> Result<Lens, RefitError> {
    let map = LapMap::new(graph)?;
    let rising = anchors.first() == Some(&0.0) && anchors.windows(2).all(|w| w[1] > w[0]);
    if anchors.len() < 4 || !rising || anchors.last().is_some_and(|&a| f64::from(a) >= map.length) {
        return Err(RefitError::Shape("anchors must rise from 0 within the lap"));
    }
    let at: Vec<f64> = anchors.iter().map(|&a| f64::from(a)).collect();
    fit_lap(&map, &at)
}

/// The fitted lens `lens` was edited from: the even fit when its anchors
/// are the even ones for its point count (bit for bit, so unmoved points
/// stay unmoved), else a fit at its anchors.
pub fn baseline(graph: &TrackGraph, lens: &Lens) -> Result<Lens, RefitError> {
    let map = LapMap::new(graph)?;
    let n = lens.points.len().max(1);
    let even = fit(graph, map.length / n as f64)?;
    if even.anchors.iter().map(|a| a.to_bits()).eq(lens.anchors.iter().map(|a| a.to_bits())) {
        return Ok(even);
    }
    fit_at(graph, &lens.anchors)
}

/// Least lap distance between two control points.
pub const MIN_POINT_GAP: f32 = 20.0;

/// Catmull-Rom through `p` (4 values) at `f` in 0..1 (between p[1] and p[2]).
fn catmull_rom(p: [f64; 4], f: f64) -> f64 {
    let (f2, f3) = (f * f, f * f * f);
    0.5 * (2.0 * p[1] + (p[2] - p[0]) * f + (2.0 * p[0] - 5.0 * p[1] + 4.0 * p[2] - p[3]) * f2 + (3.0 * p[1] - p[0] - 3.0 * p[2] + p[3]) * f3)
}

/// Add a control point at lap distance `s` to a fitted/edited lens pair:
/// the fitted point is fitted there, and the edited one keeps the edited
/// shape (the neighbours' offsets from their fitted points, interpolated;
/// exactly the fitted point where the neighbours are unmoved). Returns the
/// new pair and the new point's index.
pub fn insert_point(graph: &TrackGraph, fitted: &Lens, edited: &Lens, s: f64) -> Result<(Lens, Lens, usize), RefitError> {
    check_lens(fitted, edited)?;
    let map = LapMap::new(graph)?;
    let n = fitted.points.len();
    if !(s.is_finite() && s > 0.0 && s < map.length) {
        return Err(RefitError::PointEdit("the new point must be on the lap, after the start".into()));
    }
    let i = fitted.anchors.partition_point(|&a| f64::from(a) <= s) - 1;
    let (a, b) = (f64::from(fitted.anchors[i]), fitted.anchors.get(i + 1).map_or(map.length, |&b| f64::from(b)));
    if s - a < f64::from(MIN_POINT_GAP) || b - s < f64::from(MIN_POINT_GAP) {
        return Err(RefitError::PointEdit(format!("points must be at least {MIN_POINT_GAP} units of lap apart")));
    }
    let new_fitted = {
        let lens = fit_lap(&map, &[s])?;
        let mut p = lens.points[0];
        let previous = f64::from(fitted.points[i].bank);
        p.bank = (previous + (f64::from(p.bank) - previous + 180.0).rem_euclid(360.0) - 180.0) as f32;
        (p, lens.widths[0])
    };
    let wrap = |k: isize| k.rem_euclid(n as isize) as usize;
    let near: [usize; 4] = std::array::from_fn(|k| wrap(i as isize - 1 + k as isize));
    let unmoved = near.iter().all(|&k| fitted.points[k] == edited.points[k]) && [near[1], near[2]].iter().all(|&k| fitted.widths[k] == edited.widths[k]);
    let new_edited = if unmoved {
        new_fitted
    } else {
        let f = (s - a) / (b - a);
        let offset = |get: fn(&LayoutPoint) -> f32| {
            catmull_rom(near.map(|k| f64::from(get(&edited.points[k])) - f64::from(get(&fitted.points[k]))), f)
        };
        let (p, w) = new_fitted;
        let ratio = |k: usize| if fitted.widths[k] > 0.0 { f64::from(edited.widths[k] / fitted.widths[k]) } else { 1.0 };
        let point = LayoutPoint {
            x: (f64::from(p.x) + offset(|q| q.x)) as f32,
            y: (f64::from(p.y) + offset(|q| q.y)) as f32,
            z: (f64::from(p.z) + offset(|q| q.z)) as f32,
            bank: (f64::from(p.bank) + offset(|q| q.bank)) as f32,
            width: None,
 pitch: None, turn: None,
        };
        (point, (f64::from(w) * (ratio(near[1]) * (1.0 - f) + ratio(near[2]) * f)) as f32)
    };
    let (mut fitted, mut edited) = (fitted.clone(), edited.clone());
    for (lens, (point, width)) in [(&mut fitted, new_fitted), (&mut edited, new_edited)] {
        lens.anchors.insert(i + 1, s as f32);
        lens.points.insert(i + 1, point);
        lens.widths.insert(i + 1, width);
    }
    if fitted.anchors[i + 1] <= fitted.anchors[i] || fitted.anchors.get(i + 2).is_some_and(|&b| b <= fitted.anchors[i + 1]) {
        return Err(RefitError::PointEdit("the new point rounds onto its neighbour".into()));
    }
    let (fitted, edited) = rebase(graph, &fitted, &edited)?;
    Ok((fitted, edited, i + 1))
}

/// Refit `fitted` as [`baseline`] would at its anchors, carrying every
/// unmoved edited point and width along bit for bit, so that later applies
/// (which refit the same way) see exactly the points the user moved.
fn rebase(graph: &TrackGraph, fitted: &Lens, edited: &Lens) -> Result<(Lens, Lens), RefitError> {
    let refit = baseline(graph, fitted)?;
    let mut edited = edited.clone();
    for k in 0..refit.points.len() {
        if edited.points[k] == fitted.points[k] {
            edited.points[k] = refit.points[k];
        }
        if edited.widths[k] == fitted.widths[k] {
            edited.widths[k] = refit.widths[k];
        }
    }
    edited.anchors.clone_from(&refit.anchors);
    Ok((refit, edited))
}

/// Remove control point `i` (not the start point) from a fitted/edited
/// lens pair; at least 8 points stay.
pub fn remove_point(graph: &TrackGraph, fitted: &Lens, edited: &Lens, i: usize) -> Result<(Lens, Lens), RefitError> {
    check_lens(fitted, edited)?;
    if i == 0 || i >= fitted.points.len() {
        return Err(RefitError::PointEdit("the start point stays".into()));
    }
    if fitted.points.len() <= 8 {
        return Err(RefitError::PointEdit("a lens keeps at least 8 points".into()));
    }
    let (mut fitted, mut edited) = (fitted.clone(), edited.clone());
    for lens in [&mut fitted, &mut edited] {
        lens.anchors.remove(i);
        lens.points.remove(i);
        lens.widths.remove(i);
    }
    rebase(graph, &fitted, &edited)
}

/// Points of a lens at lap distances `at` (bank unwrapped along them).
fn fit_lap(map: &LapMap, at: &[f64]) -> Result<Lens, RefitError> {
    let n = at.len();
    let mut lens = Lens { anchors: Vec::with_capacity(n), points: Vec::with_capacity(n), widths: Vec::with_capacity(n) };
    let mut previous: Option<f64> = None;
    for &s in at {
        let f = map.frame(s).ok_or(RefitError::Unmodelled(map.span_at(s).0.root))?;
        let mut bank = bank_of(&f);
        if let Some(p) = previous {
            bank = p + (bank - p + 180.0).rem_euclid(360.0) - 180.0;
        }
        previous = Some(bank);
        lens.anchors.push(s as f32);
        lens.points.push(LayoutPoint { x: f.origin[0] as f32, y: f.origin[1] as f32, z: f.origin[2] as f32, bank: bank as f32, width: None, pitch: None, turn: None });
        lens.widths.push(f.width as f32);
    }
    Ok(lens)
}

/// A lens frame at spline parameter `u`: origin, orthonormal right/up/forward
/// (the level right rolled by the bank) and width.
#[derive(Debug, Clone, Copy)]
struct LensFrame {
    origin: [f64; 3],
    axes: [[f64; 3]; 3],
    width: f64,
}

fn lens_frame(spline: &Spline, widths: &[f32], u: f64) -> LensFrame {
    let (value, slope) = spline.eval(u);
    let forward = unit([slope[0], slope[1], slope[2]]).unwrap_or([0.0, 0.0, -1.0]);
    let r0 = flat_right(forward);
    let u0 = cross(r0, forward);
    let (sin, cos) = value[3].to_radians().sin_cos();
    let right = [0, 1, 2].map(|k| r0[k] * cos - u0[k] * sin);
    let up = [0, 1, 2].map(|k| u0[k] * cos + r0[k] * sin);
    let n = widths.len();
    let i = u.floor().rem_euclid(n as f64) as usize;
    let f = u - u.floor();
    let width = f64::from(widths[i]) * (1.0 - f) + f64::from(widths[(i + 1) % n]) * f;
    LensFrame { origin: [value[0], value[1], value[2]], axes: [right, up, forward], width }
}

/// A rigid move and a width ratio at one lap distance.
#[derive(Debug, Clone, Copy)]
struct Delta {
    q: [[f64; 3]; 3],
    from: [f64; 3],
    to: [f64; 3],
    ratio: f64,
}

impl Delta {
    /// This move seen from inside a parent frame `(m, o)` (world =
    /// m · local + o): `m⁻¹ · (D(m · y + o) − o)`. `None` when `m` is not
    /// a rotation (scaled parents), where the result would not be rigid.
    fn into_frame(self, (m, o): ([[f64; 3]; 3], [f64; 3])) -> Option<Delta> {
        let mt = crate::curve::transpose(m);
        let identity = crate::curve::mul(mt, m);
        if (0..3).any(|i| (0..3).any(|j| (identity[i][j] - if i == j { 1.0 } else { 0.0 }).abs() > 1e-4)) {
            return None;
        }
        let q = crate::curve::mul(crate::curve::mul(mt, self.q), m);
        // Fixed point: local `from` maps to local `to`.
        let from = crate::curve::apply(mt, sub(self.from, o));
        let to = crate::curve::apply(mt, sub(self.to, o));
        Some(Delta { q, from, to, ratio: self.ratio })
    }

    fn point(&self, p: [f64; 3]) -> [f64; 3] {
        let d = sub(p, self.from);
        std::array::from_fn(|i| self.to[i] + dot(self.q[i], d))
    }
    fn rotate(&self, m: [[f64; 3]; 3]) -> [[f64; 3]; 3] {
        std::array::from_fn(|i| std::array::from_fn(|j| (0..3).map(|k| self.q[i][k] * m[k][j]).sum()))
    }
}

struct Pair<'a> {
    old: Spline<'a>,
    new: Spline<'a>,
    baseline: &'a Lens,
    edited: &'a Lens,
    length: f64,
}

impl Pair<'_> {
    fn n(&self) -> usize {
        self.baseline.points.len()
    }

    fn same_point(&self, i: isize) -> bool {
        let i = i.rem_euclid(self.n() as isize) as usize;
        let (a, b) = (self.baseline.points[i], self.edited.points[i]);
        [a.x, a.y, a.z, a.bank].map(f32::to_bits) == [b.x, b.y, b.z, b.bank].map(f32::to_bits)
    }

    fn same_width(&self, i: isize) -> bool {
        let i = i.rem_euclid(self.n() as isize) as usize;
        self.baseline.widths[i].to_bits() == self.edited.widths[i].to_bits()
    }

    /// Spline parameter of lap distance `s`.
    fn u_of(&self, s: f64) -> f64 {
        let s = s.rem_euclid(self.length);
        let anchors = &self.baseline.anchors;
        let n = anchors.len();
        let i = anchors.partition_point(|&a| f64::from(a) <= s).saturating_sub(1);
        let (a, b) = (f64::from(anchors[i]), if i + 1 < n { f64::from(anchors[i + 1]) } else { self.length });
        i as f64 + if b > a { (s - a) / (b - a) } else { 0.0 }
    }

    /// `D(s)`, or `None` where no moved point reaches.
    fn delta(&self, s: f64) -> Option<Delta> {
        let u = self.u_of(s);
        let i = u.floor() as isize;
        if (i - 1..=i + 2).all(|k| self.same_point(k)) && self.same_width(i) && self.same_width(i + 1) {
            return None;
        }
        let (old, new) = (lens_frame(&self.old, &self.baseline.widths, u), lens_frame(&self.new, &self.edited.widths, u));
        let q = std::array::from_fn(|r| std::array::from_fn(|c| (0..3).map(|k| new.axes[k][r] * old.axes[k][c]).sum()));
        let ratio = if old.width > 1e-6 && new.width.is_finite() { new.width / old.width } else { 1.0 };
        Some(Delta { q, from: old.origin, to: new.origin, ratio })
    }

    /// Lap-distance intervals the edit reaches (each within `0..length`).
    fn reach(&self) -> Vec<(f64, f64)> {
        let n = self.n() as isize;
        let mut spans = vec![false; n as usize];
        for i in 0..n {
            if !self.same_point(i) {
                for k in i - 2..i + 2 {
                    spans[k.rem_euclid(n) as usize] = true;
                }
            }
            if !self.same_width(i) {
                for k in i - 1..i + 1 {
                    spans[k.rem_euclid(n) as usize] = true;
                }
            }
        }
        let s_of = |span: usize| if span < n as usize { f64::from(self.baseline.anchors[span]) } else { self.length };
        let mut out: Vec<(f64, f64)> = Vec::new();
        for (span, &on) in spans.iter().enumerate() {
            if !on {
                continue;
            }
            let (a, b) = (s_of(span), s_of(span + 1));
            match out.last_mut() {
                Some(last) if (last.1 - a).abs() < 1e-9 => last.1 = b,
                _ => out.push((a, b)),
            }
        }
        out
    }
}

fn check_lens(baseline: &Lens, edited: &Lens) -> Result<(), RefitError> {
    let n = baseline.points.len();
    if n < 4 || baseline.anchors.len() != n || baseline.widths.len() != n {
        return Err(RefitError::Shape("fitted lens"));
    }
    if edited.points.len() != n || edited.widths.len() != n {
        return Err(RefitError::Shape("point count"));
    }
    if edited.anchors.iter().map(|a| a.to_bits()).ne(baseline.anchors.iter().map(|a| a.to_bits())) {
        return Err(RefitError::Shape("anchors"));
    }
    if baseline.anchors.first() != Some(&0.0) || baseline.anchors.windows(2).any(|w| w[1].is_nan() || w[1] <= w[0]) {
        return Err(RefitError::Shape("anchors must rise from 0"));
    }
    for (i, (p, w)) in edited.points.iter().zip(&edited.widths).enumerate() {
        // Fitted banks unwrap along the lap, so a twisting course may pass
        // any number of turns; widths are 0 where the main route follows a
        // bare junction path.
        let finite = [p.x, p.y, p.z].iter().all(|v| v.is_finite() && v.abs() <= 50_000.0) && p.bank.is_finite() && p.bank.abs() <= 1.0e5;
        if !finite || !(w.is_finite() && *w >= 0.0 && *w <= 1000.0) {
            return Err(RefitError::Point(i));
        }
    }
    Ok(())
}

/// Weight (per degree) pulling solved angles toward the original ones: it
/// only decides among rotations that are equal, i.e. at ry = ±90°, where
/// rx and rz turn about the same axis and would otherwise drift apart.
const ANCHOR_WEIGHT: f64 = 1e-4;

/// Rotation angles `[rx, ry, rz]` (degrees) of `Rz·Ry·Rx` equal to
/// `target`, closest to `anchor` where several are, found from `anchor` by
/// damped Gauss-Newton.
///
/// The anchor term also biases the exact solution by a few millionths of
/// the turn, far below what the game resolves; it keeps the angles smooth
/// along the road so their keys interpolate.
fn angles_near(target: [[f64; 3]; 3], anchor: [f64; 3]) -> [f64; 3] {
    solve_angles(target, anchor, [true; 3])
}

/// [`angles_near`] with only the `free` angles solved (the others stay at
/// the anchor).
fn solve_angles(target: [[f64; 3]; 3], anchor: [f64; 3], free: [bool; 3]) -> [f64; 3] {
    let residual = |a: [f64; 3]| {
        let m = rotation_zyx(a);
        let mut r = [0.0; 12];
        for i in 0..3 {
            for j in 0..3 {
                r[3 * i + j] = m[i][j] - target[i][j];
            }
            r[9 + i] = ANCHOR_WEIGHT * (a[i] - anchor[i]);
        }
        r
    };
    let guess = anchor;
    let norm = |r: &[f64; 12]| r.iter().map(|x| x * x).sum::<f64>();
    let mut a = guess;
    let mut r = residual(a);
    let mut lambda = 1e-3;
    for _ in 0..60 {
        if norm(&r) < 1e-28 {
            break;
        }
        // Jacobian in degrees.
        let h = 1e-4;
        let mut j = [[0.0f64; 3]; 12];
        for k in (0..3).filter(|&k| free[k]) {
            let mut b = a;
            b[k] += h;
            let rb = residual(b);
            for i in 0..12 {
                j[i][k] = (rb[i] - r[i]) / h;
            }
        }
        let mut jtj = [[0.0f64; 3]; 3];
        let mut jtr = [0.0f64; 3];
        for i in 0..12 {
            for p in 0..3 {
                jtr[p] += j[i][p] * r[i];
                for q in 0..3 {
                    jtj[p][q] += j[i][p] * j[i][q];
                }
            }
        }
        let scale = (0..3).map(|p| jtj[p][p]).fold(0.0, f64::max).max(1e-12);
        for p in 0..3 {
            jtj[p][p] += if free[p] { lambda * scale } else { 1.0 };
        }
        let Some(step) = solve3(jtj, jtr.map(|v| -v)) else { break };
        let b = [a[0] + step[0], a[1] + step[1], a[2] + step[2]];
        let rb = residual(b);
        if norm(&rb) < norm(&r) {
            (a, r) = (b, rb);
            lambda = (lambda * 0.3).max(1e-9);
        } else {
            lambda *= 10.0;
            if lambda > 1e6 {
                break;
            }
        }
    }
    a
}

fn solve3(m: [[f64; 3]; 3], v: [f64; 3]) -> Option<[f64; 3]> {
    let det = |m: [[f64; 3]; 3]| {
        m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1]) - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
            + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0])
    };
    let d = det(m);
    if d.abs() < 1e-300 || !d.is_finite() {
        return None;
    }
    Some(std::array::from_fn(|k| {
        let mut c = m;
        for (row, value) in c.iter_mut().zip(v) {
            row[k] = value;
        }
        det(c) / d
    }))
}

/// Split `want` as `Rz(rz)·Ry(ry)·Rx(rx)·Rz(roll)` with `rz` kept from
/// `original` (all degrees): the new `[rx, ry, rz]` (unwrapped next to the
/// original ones) and the roll left for a roll child. Exact; singular only
/// when the segment points straight up or down (rx = ±90°).
fn keep_rz(want: [[f64; 3]; 3], original: [f64; 3]) -> ([f64; 3], f64) {
    let unrotate = rotation_zyx([0.0, 0.0, -original[2]]);
    let m: [[f64; 3]; 3] = std::array::from_fn(|i| std::array::from_fn(|j| (0..3).map(|k| unrotate[i][k] * want[k][j]).sum()));
    let rx = (-m[1][2]).clamp(-1.0, 1.0).asin().to_degrees();
    let ry = m[0][2].atan2(m[2][2]).to_degrees();
    let roll = m[1][0].atan2(m[1][1]).to_degrees();
    let near = |value: f64, to: f64| value + ((to - value) / 360.0).round() * 360.0;
    // Both branches give the same rotation; keep the one nearest the
    // original angles (upside-down retail roads sit at rx = 180°).
    [(rx, ry, roll), (180.0 - rx, ry + 180.0, roll + 180.0)]
        .into_iter()
        .map(|(x, y, r)| ([near(x, original[0]), near(y, original[1]), original[2]], near(r, 0.0)))
        .min_by(|a, b| {
            let cost = |(v, r): &([f64; 3], f64)| (v[0] - original[0]).abs() + (v[1] - original[1]).abs() + r.abs();
            cost(a).total_cmp(&cost(b))
        })
        .expect("two branches")
}

/// The child that can carry a roll for its root: the only child, a path
/// segment (no shape) that does not move (translation zero), as the roll
/// segments of retail banked chains (path → roll → road).
fn roll_carrier(root: &mut TrackSegment) -> Option<&mut TrackSegment> {
    let [child] = root.children.as_mut_slice() else { return None };
    let curves = segment_curves(child);
    let still = (6..9).all(|c| curves.channels[c].keys.iter().all(|k| k.value.abs() < 1e-3) && curves.statics[c].abs() < 1e-3);
    (child.flags() & crate::curve::SHAPE_MASK == 0 && still).then_some(child)
}

/// Shape bits of a plain road leaf (`0x02000c00` and its rail variants).
const ROAD_SHAPE: u32 = 0x0200_0000;

/// Least roll (degrees) worth adding a roll segment for.
const MIN_INSERTED_ROLL: f64 = 0.5;

/// A still path segment (`PATH_SEGMENT_FLAGS`, unit scale, no rotation or
/// translation) holding `children`: the roll segment of retail banked
/// chains, before it takes a roll.
fn still_path(children: Vec<TrackSegment>) -> TrackSegment {
    let mut fields = [0u8; 0x50];
    fields[0..4].copy_from_slice(&crate::generate::PATH_SEGMENT_FLAGS.to_be_bytes());
    for k in 0..3 {
        fields[0x14 + 4 * k..0x18 + 4 * k].copy_from_slice(&1.0f32.to_be_bytes());
    }
    TrackSegment { fields, channels: Default::default(), children, extra: None }
}

/// Give `target` a roll carrier when it has none: a still path segment
/// between it and its children, or, when `target` is itself the road leaf,
/// split it into path (its rotation, translation and control mask) → roll
/// → leaf (its flags, scale, `+0x3c/+0x40` and children), the same
/// product T·R·S. A leaf with an opaque `+0x08` block (rail bits
/// `0x1000/0x2000`) is left alone. Returns whether a carrier is there now.
fn ensure_roll_carrier(target: &mut TrackSegment) -> bool {
    if roll_carrier(target).is_some() {
        return true;
    }
    if target.flags() & crate::curve::SHAPE_MASK == 0 {
        if target.children.is_empty() {
            return false;
        }
        let children = std::mem::take(&mut target.children);
        target.children = vec![still_path(children)];
        return true;
    }
    // Only plain roads: other leaves give their own translation a meaning
    // (a capsule tunnel's x is its flat half-width, tubes sit on ty).
    if target.extra.is_some() || target.flags() & crate::curve::SHAPE_MASK != ROAD_SHAPE {
        return false;
    }
    let mut leaf = target.clone();
    let mut path = still_path(Vec::new());
    // The path takes rotation and translation (statics and keys) and the
    // control mask; the leaf keeps flags, scale, tail and children.
    path.fields[0x20..0x3c].copy_from_slice(&target.fields[0x20..0x3c]);
    leaf.fields[0x20..0x3c].fill(0);
    for c in 3..9 {
        path.channels[c] = std::mem::take(&mut leaf.channels[c]);
    }
    path.children = vec![still_path(vec![leaf])];
    *target = path;
    true
}

/// A resampled key: time, value, and the slopes arriving and leaving
/// (one-sided, so a corner of the curve at a key is kept).
type Sample = (f32, f64, f64, f64);

fn key(interpolation: u32, (time, value, tangent_in, tangent_out): Sample) -> [u8; 20] {
    Keyframe { interpolation, time, value: value as f32, tangent_in: tangent_in as f32, tangent_out: tangent_out as f32 }.to_bytes()
}

/// The interpolation code of the key a channel uses at `t` (the last key at
/// or before `t`; cubic when none).
fn interpolation_at(keys: &[[u8; 20]], t: f32) -> u32 {
    keys.iter().map(keyframe_of).rfind(|k| k.time <= t).map_or(2, |k| k.interpolation)
}

/// Replace `channel`'s keys strictly inside `(ta, tb)` and at the ends with
/// `samples` (time, value, slope). The first and last samples take the
/// interpolation of the curve around them so the untouched curve on either
/// side is reproduced.
fn splice(keys: &[[u8; 20]], ta: f32, tb: f32, samples: &[Sample]) -> Result<Vec<[u8; 20]>, RefitError> {
    let before = keys.iter().copied().filter(|k| keyframe_of(k).time < ta);
    let after = keys.iter().copied().filter(|k| keyframe_of(k).time > tb);
    let last = samples.len().saturating_sub(1);
    let tail_interpolation = interpolation_at(keys, tb);
    let middle = samples.iter().enumerate().map(|(i, &sample)| key(if i == last { tail_interpolation } else { 2 }, sample));
    let out: Vec<[u8; 20]> = before.chain(middle).chain(after).collect();
    if out.len() > MAX_KEYFRAMES {
        return Err(RefitError::TooManyKeys(out.len()));
    }
    Ok(out)
}

/// Bend one root over `[ta, tb]`.
/// The segments from `root` down `depth` single children (`None` when the
/// chain branches or ends first).
fn chain_to(root: &TrackSegment, depth: usize) -> Option<Vec<&TrackSegment>> {
    let mut out = vec![root];
    for _ in 0..depth {
        match out.last()?.children.as_slice() {
            [only] => out.push(only),
            _ => return None,
        }
    }
    Some(out)
}

fn segment_at(root: &mut TrackSegment, depth: usize) -> &mut TrackSegment {
    let mut segment = root;
    for _ in 0..depth {
        segment = &mut segment.children[0];
    }
    segment
}

/// Bend `root` over `[ta, tb]` by changing the segment `depth` single
/// children below it: the bend, carried into that segment's parent frame,
/// changes its translation and angles (`mode`). Returns whether a roll
/// child took a roll.
#[allow(clippy::too_many_arguments)]
fn bend_root(root: &mut TrackSegment, map: &LapMap, pair: &Pair, index: usize, ta: f32, tb: f32, stride: f64, mode: Mode, depth: usize) -> Result<bool, RefitError> {
    let Some(path) = chain_to(root, depth) else { return Err(RefitError::Unmodelled(index)) };
    let parents = crate::curve::SegmentChain { segments: path[..depth].iter().map(|s| segment_curves(s)).collect(), leaf_flags: 0 };
    let curves = segment_curves(path[depth]);
    // Times: the ends, the root's own keys and node boundaries inside, then
    // refined until no step covers more than KEY_STRIDE of lap.
    let mut times: Vec<f32> = vec![ta, tb];
    for segment in &path {
        for channel in &segment_curves(segment).channels[3..9] {
            times.extend(channel.keys.iter().map(|k| k.time).filter(|&t| t > ta && t < tb));
        }
    }
    times.extend(map.spans.iter().filter(|s| s.root == index).flat_map(|s| [s.t0, s.t1]).filter(|&t| t > ta && t < tb));
    // Control points: the width ratio has a corner at each.
    times.extend(pair.baseline.anchors.iter().filter_map(|&a| map.root_t(index, f64::from(a))).filter(|&t| t > ta && t < tb));
    times.sort_by(f32::total_cmp);
    times.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
    let mut refined = vec![times[0]];
    for w in times.windows(2) {
        let (sa, sb) = (map.root_s(index, w[0]).unwrap_or(0.0), map.root_s(index, w[1]).unwrap_or(0.0));
        let pieces = (((sb - sa).abs() / stride).ceil() as usize).clamp(1, 256);
        for k in 1..=pieces {
            refined.push(w[0] + (w[1] - w[0]) * k as f32 / pieces as f32);
        }
    }
    if refined.len() > MAX_KEYFRAMES {
        return Err(RefitError::TooManyKeys(refined.len()));
    }

    // New translation and angles at t.
    let original_angles = |t: f32| curves.rotation(t).map(f64::from);
    // New translation, angles and left-over roll at t.
    let bent = |t: f32| -> ([f64; 3], [f64; 3], f64) {
        let s = map.root_s(index, t).unwrap_or(0.0);
        let translation = curves.translation(t).map(f64::from);
        let angles = original_angles(t);
        match pair.delta(s).and_then(|d| if depth == 0 { Some(d) } else { d.into_frame(parents.world(t)) }) {
            None => (translation, angles, 0.0),
            // rz stays: with ry at ±90° (common in retail) a free rz trades
            // turns with rx discontinuously. What rx and ry cannot express
            // is a roll about the segment's own z; a roll child takes it.
            Some(d) => {
                let want = d.rotate(rotation_zyx(angles));
                let (solved, roll) = match mode {
                    Mode::KeepRz => keep_rz(want, angles),
                    Mode::Free => (angles_near(want, angles), 0.0),
                    Mode::Translate => (angles, 0.0),
                };
                (d.point(translation), solved, roll)
            }
        }
    };
    let span = (tb - ta).max(1e-3);
    let h = (span * 1e-4).max(1e-5);
    // Per time: value, slope in, slope out (one-sided differences).
    struct Row {
        t: f32,
        p: [f64; 3],
        a: [f64; 3],
        roll: f64,
        dp: [[f64; 3]; 2],
        da: [[f64; 3]; 2],
        droll: [f64; 2],
    }
    let mut rows: Vec<Row> = Vec::with_capacity(refined.len());
    let dh = f64::from(h);
    for &t in &refined {
        let (p, a, roll) = bent(t);
        let (p1, a1, roll1) = bent(t + h);
        let (p0, a0, roll0) = bent(t - h);
        let dp = [std::array::from_fn(|k| (p[k] - p0[k]) / dh), std::array::from_fn(|k| (p1[k] - p[k]) / dh)];
        let da = [std::array::from_fn(|k| (a[k] - a0[k]) / dh), std::array::from_fn(|k| (a1[k] - a[k]) / dh)];
        let droll = [(roll - roll0) / dh, (roll1 - roll) / dh];
        let all = p.iter().chain(&a).chain(dp.as_flattened()).chain(da.as_flattened()).chain(&droll).chain([&roll]);
        if all.clone().any(|v| !v.is_finite()) {
            return Err(RefitError::NotFinite(t));
        }
        rows.push(Row { t, p, a, roll, dp, da, droll });
    }
    let rolls: Vec<Sample> = rows.iter().map(|r| (r.t, r.roll, r.droll[0], r.droll[1])).collect();
    let mut carried = false;
    if rolls.iter().any(|&(_, r, _, _)| r.abs() > MIN_INSERTED_ROLL) {
        ensure_roll_carrier(segment_at(root, depth));
    }
    if rolls.iter().any(|&(_, r, _, _)| r.abs() > 1e-4)
        && let Some(child) = roll_carrier(segment_at(root, depth))
    {
        carried = true;
        let old = segment_curves(child);
        let samples: Vec<Sample> = rolls
            .iter()
            .map(|&(t, r, din, dout)| {
                let rz = |t: f32| f64::from(old.rotation(t)[2]);
                (t, rz(t) + r, (rz(t) - rz(t - h)) / dh + din, (rz(t + h) - rz(t)) / dh + dout)
            })
            .collect();
        child.channels[5] = splice(&child.channels[5], ta, tb, &samples)?;
    }
    for channel in 3..9 {
        let samples: Vec<Sample> = rows
            .iter()
            .map(|r| {
                let (v, d) = if channel >= 6 { (r.p, r.dp) } else { (r.a, r.da) };
                let k = (channel - 3) % 3;
                (r.t, v[k], d[0][k], d[1][k])
            })
            .collect();
        let unchanged = samples.iter().all(|&(t, v, _, _)| {
            let original = if channel >= 6 { curves.translation(t)[channel - 6] } else { curves.rotation(t)[channel - 3] };
            (v - f64::from(original)).abs() < 1e-5
        });
        if unchanged {
            continue;
        }
        let target = segment_at(root, depth);
        target.channels[channel] = splice(&target.channels[channel], ta, tb, &samples)?;
    }

    // Leaf widths follow the width ratio.
    let ratio = |t: f32| map.root_s(index, t).and_then(|s| pair.delta(s)).map_or(1.0, |d| d.ratio);
    if refined.iter().any(|&t| (ratio(t) - 1.0).abs() > 1e-9) {
        let mut leaves = Vec::new();
        crate::edit::shape_leaves(root, &mut Vec::new(), &mut leaves);
        for path in leaves {
            let mut leaf = &mut *root;
            for &i in &path {
                leaf = &mut leaf.children[i];
            }
            let widths = segment_curves(leaf);
            let w = |t: f32| ratio(t) * f64::from(widths.scale(t)[0]);
            let samples: Vec<Sample> = refined.iter().map(|&t| (t, w(t), (w(t) - w(t - h)) / dh, (w(t + h) - w(t)) / dh)).collect();
            leaf.channels[0] = splice(&leaf.channels[0], ta, tb, &samples)?;
        }
    }
    Ok(carried)
}

/// How a root takes the bend's rotation (tried in this order).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// rx and ry follow, rz stays, the roll goes to a roll child if any.
    KeepRz,
    /// All three angles solved (near the originals).
    Free,
    /// Only the position follows; the segment keeps its retail turn.
    Translate,
}

/// What [`apply`] made.
#[derive(Debug, Clone, PartialEq)]
pub struct Bent {
    pub graph: TrackGraph,
    /// Largest turn (degrees) of the bend the roots could not make: a roll
    /// asked of a root without a roll child, or the whole turn where only
    /// the position could follow. That road keeps its retail angle there.
    pub unfollowed_turn: f64,
    /// Roots bent keeping rz / with all angles / by position only.
    pub roots: [usize; 3],
    /// Lap stretches `(from, to)` of the bent main route where the road
    /// turns tighter than half its width: its inside edge folds over
    /// itself (visuals tear). Only within the edit's reach.
    pub folds: Vec<(f32, f32)>,
}

/// Stretches of `graph`'s main route inside `reach` where half the road
/// width exceeds the turn radius, sampled every 5 units.
fn folds(graph: &TrackGraph, reach: &[(f64, f64)]) -> Vec<(f32, f32)> {
    let Ok(map) = LapMap::new(graph) else { return Vec::new() };
    let mut out: Vec<(f32, f32)> = Vec::new();
    for &(a, b) in reach {
        let steps = ((b - a) / 5.0).ceil().max(1.0) as usize;
        let mut previous: Option<Frame> = None;
        for k in 0..=steps {
            let s = a + (b - a) * k as f64 / steps as f64;
            let Some(f) = map.frame(s) else { continue };
            if let Some(p) = previous {
                // Turning within the road surface (toward its right),
                // not over a crest.
                // Per unit of road actually driven: a bend that shortens
                // the road packs the turn into less than the retail step.
                let turn = dot(sub(f.forward, p.forward), f.right).abs();
                let step = (b - a) / steps as f64;
                let driven = sub(f.origin, p.origin);
                let driven = dot(driven, driven).sqrt();
                if turn * (f.width / 2.0) > driven {
                    match out.last_mut() {
                        Some(last) if (f64::from(last.1) - (s - step)).abs() < step * 1.5 => last.1 = s as f32,
                        _ => out.push(((s - step) as f32, s as f32)),
                    }
                }
            }
            previous = Some(f);
        }
    }
    out
}

/// Bend `graph` by the difference between `baseline` (fitted with [`fit`])
/// and `edited`. Checkpoint records are not recomputed here (see
/// [`crate::edit::recompute_edited`]).
pub fn apply(graph: &TrackGraph, baseline: &Lens, edited: &Lens) -> Result<Bent, RefitError> {
    check_lens(baseline, edited)?;
    let map = LapMap::new(graph)?;
    let pair = Pair {
        old: Spline::new(&baseline.points, SplineKind::CatmullRom),
        new: Spline::new(&edited.points, SplineKind::CatmullRom),
        baseline,
        edited,
        length: map.length,
    };
    if let Some(d) = pair.delta(0.0) {
        let start = map.frame(0.0).ok_or(RefitError::Unmodelled(0))?;
        let moved = d.point(start.origin);
        let shift = (moved[0] - start.origin[0]).hypot(moved[2] - start.origin[2]);
        let heading = d.rotate([[start.forward[0], 0.0, 0.0], [start.forward[1], 0.0, 0.0], [start.forward[2], 0.0, 0.0]]);
        let (a, b) = ((-start.forward[0]).atan2(-start.forward[2]), (-heading[0][0]).atan2(-heading[2][0]));
        let turn = ((b - a).to_degrees() + 180.0).rem_euclid(360.0) - 180.0;
        if shift > 0.5 || turn.abs() > 1.0 {
            return Err(RefitError::StartMoved(shift, turn.abs()));
        }
    }
    let mut out = graph.clone();
    let mut unfollowed_turn = 0.0f64;
    let mut roots = [0usize; 3];
    let reach = pair.reach();
    for (index, root) in out.roots.iter_mut().enumerate() {
        let Some((r0, r1)) = map.root_range(index) else { continue };
        for &(sa, sb) in &reach {
            let (a, b) = (sa.max(r0), sb.min(r1));
            if b <= a {
                continue;
            }
            let (Some(ta), Some(tb)) = (map.root_t(index, a), map.root_t(index, b)) else { continue };
            if tb > ta {
                // Resample finer until the keys follow the bend closely,
                // with the first way of turning that works.
                let original = root.clone();
                let mut done = None;
                let mut last = (ta, 0.0, 0.0);
                // The root first; where its angles cannot follow (they sit
                // at a singular turn), a single child below it; position
                // only as the last resort.
                let depths = (0..6).take_while(|&d| chain_to(&original, d).is_some());
                let attempts: Vec<(Mode, usize)> =
                    depths.flat_map(|d| [(Mode::KeepRz, d), (Mode::Free, d)]).chain([(Mode::Translate, 0)]).collect();
                'modes: for (mode, depth) in attempts {
                    let m = match mode {
                        Mode::KeepRz => 0,
                        Mode::Free => 1,
                        Mode::Translate => 2,
                    };
                    let mut stride = KEY_STRIDE;
                    while stride >= MIN_KEY_STRIDE {
                        *root = original.clone();
                        let carried = bend_root(root, &map, &pair, index, ta, tb, stride, mode, depth)?;
                        let m_ = miss(&original, root, &map, &pair, index, ta, tb);
                        let (angle, unfollowed) = match mode {
                            Mode::KeepRz if carried => (m_.full, 0.0),
                            Mode::KeepRz => (m_.heading.max(if m_.full > MAX_UNCARRIED_ROLL { m_.full } else { 0.0 }), m_.full),
                            Mode::Free => (m_.full, 0.0),
                            Mode::Translate => (0.0, m_.full),
                        };
                        last = (m_.t, m_.position, angle);
                        if m_.position <= MAX_MISS_UNITS && angle <= MAX_MISS_DEGREES {
                            done = Some((m, unfollowed));
                            break 'modes;
                        }
                        stride /= 2.0;
                    }
                }
                let Some((m, unfollowed)) = done else {
                    *root = original;
                    return Err(RefitError::Fidelity { root: index, t: last.0, position: last.1, angle: last.2 });
                };
                roots[m] += 1;
                unfollowed_turn = unfollowed_turn.max(unfollowed);
            }
        }
    }
    let folds = folds(&out, &reach);
    Ok(Bent { graph: out, unfollowed_turn, roots, folds })
}

/// Largest miss allowed between a resampled root and the exact bend.
const MAX_MISS_UNITS: f64 = 2.0;
const MAX_MISS_DEGREES: f64 = 1.5;
/// Largest roll left out on a root without a roll child before a full
/// solve is tried instead (larger means the split was near its singular
/// case, a segment pointing straight up or down).
const MAX_UNCARRIED_ROLL: f64 = 10.0;

/// [`miss`]'s worst case: where, position error, heading (z axis) angle and
/// whole-rotation angle, in degrees.
struct Miss {
    t: f32,
    position: f64,
    heading: f64,
    full: f64,
}

/// How far the road on `bent` (record 0's chain down to the road) strays
/// from `D(s(t))` applied to the road on `original`, between the keys, over
/// 16 samples per resampled step: position, heading (forward) and the whole
/// turn (forward and up), in degrees.
fn miss(original: &TrackSegment, bent: &TrackSegment, map: &LapMap, pair: &Pair, index: usize, ta: f32, tb: f32) -> Miss {
    let mut worst = Miss { t: ta, position: 0.0, heading: 0.0, full: 0.0 };
    let (Some(old), Some(new)) = (record_chain(original, 0), record_chain(bent, 0)) else {
        worst.position = f64::INFINITY;
        return worst;
    };
    let steps = (((map.root_s(index, tb).unwrap_or(0.0) - map.root_s(index, ta).unwrap_or(0.0)).abs() / KEY_STRIDE).ceil() as usize + 1) * 16;
    let angle = |a: [f64; 3], b: [f64; 3]| (a[0] * b[0] + a[1] * b[1] + a[2] * b[2]).clamp(-1.0, 1.0).acos().to_degrees();
    for k in 0..=steps {
        let t = ta + (tb - ta) * k as f32 / steps as f32;
        let s = map.root_s(index, t).unwrap_or(0.0);
        let (Some(was), Some(got)) = (frame(&old, t), frame(&new, t)) else {
            worst.position = f64::INFINITY;
            return worst;
        };
        let (origin, forward, up) = match pair.delta(s) {
            Some(d) => {
                let turn = |v: [f64; 3]| -> [f64; 3] { std::array::from_fn(|i| (0..3).map(|k| d.q[i][k] * v[k]).sum()) };
                (d.point(was.origin), turn(was.forward), turn(was.up))
            }
            None => (was.origin, was.forward, was.up),
        };
        let position = (0..3).map(|i| (got.origin[i] - origin[i]).powi(2)).sum::<f64>().sqrt();
        let heading = angle(got.forward, forward);
        let full = heading.max(angle(got.up, up));
        if position > worst.position || heading > worst.heading || full > worst.full {
            worst.t = t;
        }
        worst.position = worst.position.max(position);
        worst.heading = worst.heading.max(heading);
        worst.full = worst.full.max(full);
    }
    worst
}

#[cfg(test)]
mod tests {
    use super::*;
    use gx_formats::coli_layout::TrackGraphNode;

    fn k(time: f32, value: f32) -> [u8; 20] {
        Keyframe { interpolation: 1, time, value, tangent_in: 0.0, tangent_out: 0.0 }.to_bytes()
    }

    /// Four straight roots of 500 around a square, one node per 100 units,
    /// distances chained.
    fn square() -> TrackGraph {
        let corners = [[0.0f32, 0.0, 0.0], [0.0, 0.0, -500.0], [500.0, 0.0, -500.0], [500.0, 0.0, 0.0]];
        let mut roots = Vec::new();
        let mut nodes = Vec::new();
        for r in 0..4 {
            let (a, b) = (corners[r], corners[(r + 1) % 4]);
            let yaw = [0.0f32, -90.0, -180.0, -270.0][r];
            let mut fields = [0u8; 0x50];
            fields[0..4].copy_from_slice(&0x0200_0c00u32.to_be_bytes());
            for (i, v) in [100.0f32, 1.0, 1.0, 0.0, yaw, 0.0].iter().enumerate() {
                fields[0x14 + 4 * i..0x18 + 4 * i].copy_from_slice(&v.to_be_bytes());
            }
            let mut channels: [Vec<[u8; 20]>; 9] = Default::default();
            for axis in 0..3 {
                channels[6 + axis] = vec![k(0.0, a[axis]), k(5.0, b[axis])];
            }
            roots.push(TrackSegment { fields, channels, children: Vec::new(), extra: None });
            for i in 0..5 {
                let mut record = [0u8; 0x50];
                let s0 = 500.0 * r as f32 + 100.0 * i as f32;
                for (at, v) in [(0, i as f32), (4, i as f32 + 1.0), (0x40, s0), (0x44, s0 + 100.0)] {
                    record[at..at + 4].copy_from_slice(&v.to_be_bytes());
                }
                nodes.push(TrackGraphNode { checkpoints: vec![record], root: r });
            }
        }
        TrackGraph { roots, nodes, grid: Vec::new(), track_length: 2000.0 }
    }

    #[test]
    fn fits_points_on_the_centre_with_width_and_no_bank() {
        let g = square();
        let lens = fit(&g, 250.0).unwrap();
        assert_eq!(lens.points.len(), 8);
        assert_eq!(lens.anchors[1], 250.0);
        let p = lens.points[1];
        assert!((p.x - 0.0).abs() < 1e-3 && (p.z + 250.0).abs() < 1e-3 && p.bank.abs() < 1e-3, "{p:?}");
        assert!(lens.widths.iter().all(|&w| w == 100.0));
    }

    #[test]
    fn an_unedited_lens_changes_nothing() {
        let g = square();
        let lens = fit(&g, 250.0).unwrap();
        assert_eq!(apply(&g, &lens, &lens).unwrap().graph, g);
    }

    #[test]
    fn raising_a_point_bends_only_the_stretch_it_reaches() {
        let g = square();
        let lens = fit(&g, 125.0).unwrap(); // 16 points
        let mut edited = lens.clone();
        edited.points[6].y += 40.0; // at s = 750, on root 1
        edited.widths[6] = 50.0;
        let bent = apply(&g, &lens, &edited).unwrap().graph;
        assert_eq!(bent.roots[3], g.roots[3], "root 3 is out of reach");
        let map = LapMap::new(&bent).unwrap();
        let top = map.frame(750.0).unwrap();
        assert!((top.origin[1] - 40.0).abs() < 0.5 && (top.width - 50.0).abs() < 0.5, "{top:?}");
        let far = map.frame(1250.0).unwrap();
        assert!(far.origin[1].abs() < 1e-3 && (far.width - 100.0).abs() < 1e-3, "{far:?}");
        // Continuous where the reach ends (s = 500, the corner).
        let near = map.frame(505.0).unwrap();
        assert!(near.origin[1].abs() < 0.5, "{near:?}");
    }

    #[test]
    fn points_can_be_added_and_removed_keeping_the_edited_shape() {
        let g = square();
        let lens = fit(&g, 125.0).unwrap(); // 16 points, 125 apart
        assert_eq!(baseline(&g, &lens).unwrap(), lens, "an even lens is its own baseline");
        // Unmoved neighbours: the new edited point is the fitted one, and
        // the lens still changes nothing.
        let (fitted, edited, i) = insert_point(&g, &lens, &lens, 810.0).unwrap();
        assert_eq!((i, fitted.points.len(), fitted.anchors[7]), (7, 17, 810.0));
        assert_eq!(fitted, edited);
        assert_eq!(baseline(&g, &edited).unwrap(), fitted, "an uneven lens refits at its anchors");
        assert_eq!(apply(&g, &fitted, &edited).unwrap().graph, g);
        // Moved neighbours: the new point carries their offset.
        let mut raised = lens.clone();
        for point in &mut raised.points[5..=8] {
            point.y += 40.0;
        }
        let (fitted, edited, i) = insert_point(&g, &lens, &raised, 810.0).unwrap();
        assert!((edited.points[i].y - fitted.points[i].y - 40.0).abs() < 1e-3, "{:?}", edited.points[i]);
        let before = apply(&g, &lens, &raised).unwrap().graph;
        let after = apply(&g, &fitted, &edited).unwrap().graph;
        let (a, b) = (LapMap::new(&before).unwrap().frame(810.0).unwrap(), LapMap::new(&after).unwrap().frame(810.0).unwrap());
        assert!((a.origin[1] - b.origin[1]).abs() < 0.5, "{} vs {}", a.origin[1], b.origin[1]);
        // Too close, before the start, or removing the start: refused.
        assert!(insert_point(&g, &lens, &lens, 760.0).is_err());
        assert!(insert_point(&g, &lens, &lens, 0.0).is_err());
        assert!(remove_point(&g, &fitted, &edited, 0).is_err());
        assert_eq!(baseline(&g, &edited).unwrap(), fitted, "the pair stays consistent");
        let (f2, e2) = remove_point(&g, &fitted, &edited, i).unwrap();
        assert_eq!((f2, e2), (lens.clone(), raised), "back to the even fit");
        let small = fit(&g, 250.0).unwrap();
        assert!(remove_point(&g, &small, &small, 3).is_err(), "8 points stay");
    }

    #[test]
    fn a_bank_on_a_bare_road_root_gets_a_roll_segment() {
        let g = square();
        let lens = fit(&g, 125.0).unwrap();
        let mut edited = lens.clone();
        edited.points[6].bank += 20.0; // s = 750, root 1: a bare road leaf
        let bent = apply(&g, &lens, &edited).unwrap();
        assert!(bent.unfollowed_turn < 0.5, "{}", bent.unfollowed_turn);
        let root = &bent.graph.roots[1];
        // path (heading, position) → roll → road (flags, width).
        assert_eq!(root.flags(), crate::generate::PATH_SEGMENT_FLAGS);
        let roll = &root.children[0];
        assert_eq!((roll.flags(), roll.children.len()), (crate::generate::PATH_SEGMENT_FLAGS, 1));
        assert!(!roll.channels[5].is_empty() && roll.channels[6..9].iter().all(Vec::is_empty));
        let leaf = &roll.children[0];
        assert_eq!(leaf.flags(), g.roots[1].flags());
        assert_eq!(leaf.fields[0x14..0x20], g.roots[1].fields[0x14..0x20], "the leaf keeps its scale");
        assert_eq!(bent.graph.roots[3], g.roots[3], "out of reach");
        let measured = fit_at(&bent.graph, &lens.anchors).unwrap();
        assert!((measured.points[6].bank - 20.0).abs() < 1.0, "{:?}", measured.points[6]);
        assert!((measured.points[6].y).abs() < 0.5 && (measured.widths[6] - 100.0).abs() < 0.5);
        // A roll too small to matter leaves the tree alone.
        let mut tiny = lens.clone();
        tiny.points[6].bank += 0.2;
        assert!(apply(&g, &lens, &tiny).unwrap().graph.roots[1].children.is_empty());
    }

    #[test]
    fn the_start_may_not_move() {
        let g = square();
        let lens = fit(&g, 250.0).unwrap();
        let mut edited = lens.clone();
        edited.points[0].x += 30.0;
        assert!(matches!(apply(&g, &lens, &edited), Err(RefitError::StartMoved(..))));
        let mut bad = lens.clone();
        bad.points.pop();
        assert!(matches!(apply(&g, &lens, &bad), Err(RefitError::Shape(_))));
        let mut nan = lens.clone();
        nan.widths[2] = f32::NAN;
        assert_eq!(apply(&g, &lens, &nan), Err(RefitError::Point(2)));
    }

    #[test]
    fn keeping_rz_splits_off_an_exact_roll() {
        for (original, turn) in [([0.0, -90.0, 0.0], [8.0, 0.0, 0.0]), ([5.0, -270.0, 30.0], [2.0, 3.0, -4.0]), ([180.0, 10.0, 0.0], [0.0, 0.0, 12.0])] {
            let want: [[f64; 3]; 3] = crate::curve::mul(rotation_zyx(turn), rotation_zyx(original));
            let (angles, roll) = keep_rz(want, original);
            assert_eq!(angles[2], original[2]);
            let got = crate::curve::mul(rotation_zyx(angles), rotation_zyx([0.0, 0.0, roll]));
            assert!(turn_between(got, want) < 1e-9, "{original:?} {turn:?}: {angles:?} roll {roll}");
            assert!((0..2).all(|k| (angles[k] - original[k]).abs() < 30.0), "{angles:?}");
        }
    }

    #[test]
    fn a_pitch_at_the_gimbal_stays_near_the_original_angles() {
        // Heading +x (ry = -90): a pitch is a turn about world z, which
        // rx and rz both make there. The solver must not trade them.
        for theta in [1.0f64, 10.0, 30.0] {
            let pitch = rotation_zyx([0.0, 0.0, theta]);
            let original = [0.0, -90.0, 0.0];
            let target: [[f64; 3]; 3] =
                std::array::from_fn(|i| std::array::from_fn(|j| (0..3).map(|k| pitch[i][k] * rotation_zyx(original)[k][j]).sum()));
            let found = angles_near(target, original);
            assert!((0..3).all(|k| (found[k] - original[k]).abs() <= theta + 1e-6), "{theta}: {found:?}");
            let m = rotation_zyx(found);
            let error = (0..9).map(|k| (m[k / 3][k % 3] - target[k / 3][k % 3]).abs()).fold(0.0, f64::max);
            assert!(error < 1e-5, "{theta}: {found:?}");
        }
    }

    /// Angle in degrees between two rotations.
    fn turn_between(a: [[f64; 3]; 3], b: [[f64; 3]; 3]) -> f64 {
        let trace: f64 = (0..3).map(|i| (0..3).map(|k| a[i][k] * b[i][k]).sum::<f64>()).sum();
        ((trace - 1.0) / 2.0).clamp(-1.0, 1.0).acos().to_degrees()
    }

    #[test]
    fn angles_follow_through_the_gimbal() {
        for guess in [[0.0, 90.0, 0.0], [10.0, -90.0, 5.0], [180.0, 45.0, -30.0]] {
            let target = rotation_zyx([guess[0] + 3.0, guess[1] - 2.0, guess[2] + 1.0]);
            let found = angles_near(target, guess);
            assert!(turn_between(rotation_zyx(found), target) < 0.01, "{guess:?} -> {found:?}");
        }
    }

    #[test]
    fn channel_splices_keep_the_curve_outside() {
        let keys = vec![k(0.0, 0.0), k(1.0, 10.0), k(2.0, 20.0), k(3.0, 30.0)];
        let out = splice(&keys, 1.0, 2.0, &[(1.0, 10.0, 10.0, 10.0), (1.5, 99.0, 0.0, 0.0), (2.0, 20.0, 10.0, 10.0)]).unwrap();
        let times: Vec<f32> = out.iter().map(|k| keyframe_of(k).time).collect();
        assert_eq!(times, [0.0, 1.0, 1.5, 2.0, 3.0]);
        assert_eq!(keyframe_of(&out[3]).interpolation, 1, "the tail keeps the linear segment after it");
    }
}
