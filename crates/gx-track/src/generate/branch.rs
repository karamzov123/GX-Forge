//! Branches: a second route that leaves the road, runs through its own
//! control points and rejoins it (plan `2026-09-25-branches.md`).
//!
//! As in retail junctions (working notes "2026-09-25-m5-junctions-and-corners"),
//! the main path is the shared frame and two `0x04000000` children carry the
//! routes: route A is the main road; route B's curves are its own frame
//! relative to the path's. Both begin as the two halves of the road
//! (Split Oval style) and widen to full width as they part.

use super::{GenerateError, GeneratedTrack, Rails, RoadSample, Run, Section, SurfaceSampler, path_of};
use crate::checkpoints::{CompiledCheckpoint, compile};
use crate::curve::{Channel, Keyframe, SegmentChain, SegmentCurves, TrackFrame, apply, euler_zyx, mul, rotation_zyx, transpose};

/// Flags of a junction's route segment (retail Split Oval, Trident, Double Branches).
pub const ROUTE_FLAGS: u32 = 0x0400_0000;
/// Road leaf under a route: road with both rails.
pub const ROUTE_LEAF_FLAGS: u32 = 0x0200_0c00;
/// Length over which the routes part (and meet again), in lap units.
pub const BRANCH_EASE: f32 = 150.0;
/// A second road this far above or below the first has left it.
const OVER: f32 = 12.0;
/// Each route's width where the routes meet, as a share of the road width,
/// and its centre's lateral offset (Split Oval: 0.5 and 0.2, overlapping).
pub const HALF_WIDTH: f32 = 0.55;
pub const HALF_OFFSET: f32 = 0.225;
/// Most branches whose roads are real ones at one place of the lap, so three
/// roads side by side with the lap's own (as on Trident). The game's: a
/// machine keeps its place on four checkpoint records of a node (`+0xb8`
/// and `+0xd8` of its course state, four words each, filled by `fn_1_8A1B4`
/// for as many records as the node has), and the first is the bare path. A
/// fourth road would write past them. More roads there are [`Ground`].
pub const ROADS_BESIDE: usize = 2;
/// How close to level (up or down, in the route's frame) the other route's
/// road may come beyond an edge before that edge loses its rail.
pub const LEVEL: f32 = 25.0;
/// How far behind or ahead (lap units) a route's node tracker may be.
pub const LAG: f32 = 200.0;
/// Shortest branch, in lap units: its two eases.
pub const MIN_BRANCH: f32 = 2.0 * BRANCH_EASE;

/// One of route B's control points (world units; bank in degrees, + tips
/// the right edge down).
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct RoutePoint {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    #[serde(default)]
    pub bank: f32,
    /// Route B's width here (default: the branch's).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<f32>,
}

/// A branch laid as solid ground (static-collision layer 0, as retail
/// courses 3, 5, 17 and 41 have) beside [`ROADS_BESIDE`] real ones: drawn
/// and driven like them, without rails.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Ground {
    pub branch: usize,
    /// Which rails may stand beside it: the lap road's, then each branch's.
    /// (A rail holds a machine however far beyond its edge it is, so none
    /// may face a road the game does not follow.)
    pub rails: Vec<Rails>,
}

/// One road of a stretch, as drawn.
pub(super) struct RouteStrip {
    /// Whose road: a branch's, or the lap's (`None`).
    pub road: Option<usize>,
    /// Every real road there, in order.
    pub roads: Vec<Option<usize>>,
    pub sections: Vec<Section>,
}

/// How a branch's routes meet the road.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BranchStyle {
    /// Both routes start as the whole road and part (Spiral), both rails on
    /// both routes throughout; raced b5.
    #[default]
    Coincident,
    /// Each route starts as an overlapping half of the road (Loop Cross);
    /// rails only where [`GeneratedTrack::apart_rails`] allows (races b1–b4).
    Halves,
}

impl BranchStyle {
    fn is_default(&self) -> bool {
        *self == BranchStyle::Coincident
    }
}

/// A second route over lap distances `from..to` of the main road.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Branch {
    pub from: f32,
    pub to: f32,
    pub points: Vec<RoutePoint>,
    /// Route B's width (default: the road's).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<f32>,
    /// Kept in the layout but left off the track (the editor's Hide).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
    /// Laid as solid ground because the author wants it so (a branch that
    /// finds [`ROADS_BESIDE`] others there is in any case).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ground: bool,
    #[serde(default, skip_serializing_if = "BranchStyle::is_default")]
    pub style: BranchStyle,
    /// Pads on route B, by distance along route B from the fork (see
    /// [`GeneratedTrack::route_sampler`]).
    #[serde(default, skip_serializing_if = "super::Effects::is_empty")]
    pub effects: super::Effects,
    /// Stretches of route B with fewer rails, by distance along route B
    /// from the fork; they apply where the two roads are apart (while the
    /// roads overlap both routes keep both rails).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rails: Vec<super::RailSection>,
    /// Stretches of route B with a raised cross-section, by distance along
    /// route B from the fork; like `rails`, where the two roads are apart.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub profiles: Vec<super::ProfileSection>,
    /// Tube sections of route B (pipe, cylinder, tunnel), by distance along
    /// route B from the fork; with their ramps, where the two roads are
    /// apart and clear of route B's rail and profile stretches.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sections: Vec<super::ShapeSection>,
    /// Stretches of route B with no road, by distance along route B from
    /// the fork (the lap's [`super::GapSection`], on this route): where the
    /// two roads are apart, clear of route B's tubes and profiles.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub gaps: Vec<super::GapSection>,
    /// Painted areas of route B's road ([`crate::layout::Paint`]), by
    /// distance along route B from the fork.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub paint: Vec<crate::layout::Paint>,
}

/// One route's segments under the shared path.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct RouteChain {
    pub route: SegmentCurves,
    pub leaf: SegmentCurves,
    /// `0x02000000` plus this route's rails in this part of the branch
    /// (`0x00200000` plus rails on a profiled run).
    pub leaf_flags: u32,
    /// A profiled run's emitted segments in place of `route` and `leaf`
    /// (which stay the frame the checkpoints compile from): the route with
    /// the width (scale x) and the profile's strength (scale y), and the
    /// profile leaf — retail COURSE17's `04000000 > 00200c00`.
    pub profile: Option<(SegmentCurves, SegmentCurves)>,
    /// The leaf's `+0x3c/+0x40` when it differs from the stage's.
    pub tail: Option<f32>,
    /// A tunnel's axis lift, a path segment between the route and the leaf.
    pub lift: Option<SegmentCurves>,
    /// A half-pipe stage's child, under the leaf.
    pub child: Option<SegmentCurves>,
}

impl RouteChain {
    /// Make its leaf the tube stage's.
    fn lay(&mut self, tube: Option<super::TubeLeaf>) {
        let Some(tube) = tube else { return };
        self.leaf = tube.leaf;
        self.lift = tube.lift;
        self.child = tube.child;
        self.leaf_flags = tube.flags;
        self.tail = Some(tube.tail);
    }

    /// Raise its cross-section: `strength` along the road, the `leaf` across it.
    fn raise(&mut self, strength: Channel, leaf: SegmentCurves, rails: Rails) {
        let mut route = self.route.clone();
        route.channels[0] = self.leaf.channels[0].clone();
        route.channels[1] = strength;
        self.profile = Some((route, leaf));
        self.leaf_flags = super::PROFILE_FLAGS & !Rails::Both.bits() | rails.bits();
        self.tail = Some(super::PROFILE_FIELD_3C_40);
    }
}

type Frame = ([[f64; 3]; 3], [f64; 3]);

fn key(time: f32, value: f32, slope: f32) -> Keyframe {
    Keyframe { interpolation: 2, time, value, tangent_in: slope, tangent_out: slope }
}

/// A channel through `(time, value)` samples, Hermite with slopes from
/// neighbouring samples (zero at the ends when `flat_ends`).
fn channel(samples: &[(f32, f32)], flat_ends: bool) -> Channel {
    let n = samples.len();
    let keys = (0..n)
        .map(|i| {
            let (a, b) = (i.saturating_sub(1), (i + 1).min(n - 1));
            let slope = if flat_ends && (i == 0 || i + 1 == n) {
                0.0
            } else {
                (samples[b].1 - samples[a].1) / (samples[b].0 - samples[a].0).max(1e-6)
            };
            key(samples[i].0, samples[i].1, slope)
        })
        .collect();
    Channel { keys }
}

/// [`channel`] for keys that are not evenly spaced: the nearer neighbour
/// counts for more.
fn fine_channel(samples: &[(f32, f32)]) -> Channel {
    let mut own = channel(samples, false);
    for i in 1..samples.len().saturating_sub(1) {
        let (a, p, b) = (samples[i - 1], samples[i], samples[i + 1]);
        let (h0, h1) = ((p.0 - a.0).max(1e-9), (b.0 - p.0).max(1e-9));
        let slope = ((p.1 - a.1) / h0 * h1 + (b.1 - p.1) / h1 * h0) / (h0 + h1);
        own.keys[i] = key(p.0, p.1, slope);
    }
    own
}

/// Most keys of one curve of a fine route.
const MAX_ROUTE_KEYS: usize = 4096;

/// Yaw and pitch of a unit forward vector, as `Layout::track` keys them.
fn yaw_pitch(forward: [f64; 3]) -> (f64, f64) {
    ((-forward[0]).atan2(-forward[2]).to_degrees(), forward[1].clamp(-1.0, 1.0).asin().to_degrees())
}

/// `Ry(yaw)·Rx(pitch)·Rz(−bank)`: a layout frame's rotation.
fn layout_rotation(yaw: f64, pitch: f64, bank: f64) -> [[f64; 3]; 3] {
    mul(rotation_zyx([pitch, yaw, 0.0]), rotation_zyx([0.0, 0.0, -bank]))
}

/// A frame's bank: the roll left after its yaw and pitch.
fn bank_of(rotation: [[f64; 3]; 3]) -> f64 {
    let forward = apply(rotation, [0.0, 0.0, -1.0]);
    let (yaw, pitch) = yaw_pitch(forward);
    let roll = mul(transpose(rotation_zyx([pitch, yaw, 0.0])), rotation);
    -roll[1][0].atan2(roll[0][0]).to_degrees()
}

/// Which way a fine route heads at `p`, between the points `a` and `b`.
pub(crate) fn through(a: [f64; 3], p: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    let (u, v): ([f64; 3], [f64; 3]) = (std::array::from_fn(|k| p[k] - a[k]), std::array::from_fn(|k| b[k] - p[k]));
    let long = |v: [f64; 3]| (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt().max(1e-9);
    let (h0, h1) = (long(u), long(v));
    // The nearer point counts for more.
    std::array::from_fn(|k| u[k] / h0 * h1 + v[k] / h1 * h0)
}

/// The centre line of a fine route from `start` to `end`, each a place and a
/// unit heading, and the index of every point in it (the ends are points).
pub(crate) fn fine_line(start: ([f64; 3], [f64; 3]), end: ([f64; 3], [f64; 3]), points: &[RoutePoint]) -> (Vec<[f64; 3]>, Vec<usize>) {
    let frame = |(position, forward): ([f64; 3], [f64; 3])| -> Frame {
        let (yaw, pitch) = yaw_pitch(forward);
        (layout_rotation(yaw, pitch, 0.0), position)
    };
    let curve = RouteCurve::new(frame(start), frame(end), points, true);
    let last = curve.samples.len() - 1;
    let at = curve.at.iter().map(|d| ((d / curve.length.max(1e-9) * last as f64).round() as usize).min(last)).collect();
    (curve.samples.into_iter().map(|s| s.0).collect(), at)
}

fn unit3(v: [f64; 3]) -> [f64; 3] {
    let length = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt().max(1e-12);
    v.map(|x| x / length)
}

/// Route B's centre line: a Catmull-Rom curve from the path at the run's
/// start through the branch's points to the path at its end, leaving and
/// arriving along the path, sampled by arc length.
struct RouteCurve {
    /// (position, bank) at equal arc-length steps.
    samples: Vec<([f64; 3], f64)>,
    length: f64,
    /// How far along it each point is, the ends among them.
    at: Vec<f64>,
    /// Which way is right all along it, on a fine road ([`crate::fine`]).
    roll: Option<crate::fine::Roll>,
}

impl RouteCurve {
    fn new(start: Frame, end: Frame, own: &[RoutePoint], fine: bool) -> RouteCurve {
        let mut points: Vec<([f64; 3], f64)> = vec![(start.1, bank_of(start.0))];
        points.extend(own.iter().map(|p| ([p.x, p.y, p.z].map(f64::from), f64::from(p.bank))));
        points.push((end.1, bank_of(end.0)));
        let forward = |frame: Frame| apply(frame.0, [0.0, 0.0, -1.0]);
        let gap = |i: usize| {
            let (a, b) = (points[i].0, points[i + 1].0);
            (0..3).map(|k| (b[k] - a[k]).powi(2)).sum::<f64>().sqrt()
        };
        let n = points.len();
        let tangent = |i: usize| -> [f64; 3] {
            if i == 0 {
                forward(start).map(|v| v * gap(0))
            } else if i + 1 == n {
                forward(end).map(|v| v * gap(n - 2))
            } else if fine {
                through(points[i - 1].0, points[i].0, points[i + 1].0)
            } else {
                std::array::from_fn(|k| (points[i + 1].0[k] - points[i - 1].0[k]) / 2.0)
            }
        };
        // Dense Hermite samples, then resampled by arc length.
        let steps = 64;
        let mut dense: Vec<([f64; 3], f64)> = Vec::new();
        for i in 0..n - 1 {
            let (p0, p1, mut m0, mut m1) = (points[i].0, points[i + 1].0, tangent(i), tangent(i + 1));
            if fine {
                // Inside, `tangent` is a heading: as fast as this span is long.
                let fast = gap(i);
                m0 = unit3(m0).map(|v| v * fast);
                m1 = unit3(m1).map(|v| v * fast);
            }
            for step in 0..steps {
                let u = step as f64 / steps as f64;
                let (u2, u3) = (u * u, u * u * u);
                let (h00, h10, h01, h11) = (2.0 * u3 - 3.0 * u2 + 1.0, u3 - 2.0 * u2 + u, -2.0 * u3 + 3.0 * u2, u3 - u2);
                let p = std::array::from_fn(|k| h00 * p0[k] + h10 * m0[k] + h01 * p1[k] + h11 * m1[k]);
                let bank = points[i].1 + (points[i + 1].1 - points[i].1) * (3.0 * u2 - 2.0 * u3);
                dense.push((p, bank));
            }
        }
        dense.push(points[n - 1]);
        let mut lengths = vec![0.0];
        for pair in dense.windows(2) {
            let d = (0..3).map(|k| (pair[1].0[k] - pair[0].0[k]).powi(2)).sum::<f64>().sqrt();
            lengths.push(lengths.last().unwrap() + d);
        }
        let total = *lengths.last().unwrap();
        let count = if fine { ((total / 4.0) as usize).clamp(512, 8192) } else { 512 };
        let samples = (0..=count)
            .map(|i| {
                let s = total * i as f64 / count as f64;
                let j = lengths.partition_point(|&l| l < s).clamp(1, dense.len() - 1);
                let f = if lengths[j] > lengths[j - 1] { (s - lengths[j - 1]) / (lengths[j] - lengths[j - 1]) } else { 0.0 };
                let (a, b) = (dense[j - 1], dense[j]);
                (std::array::from_fn(|k| a.0[k] + (b.0[k] - a.0[k]) * f), a.1 + (b.1 - a.1) * f)
            })
            .collect();
        let distances: Vec<f64> = (0..n).map(|i| lengths[(i * steps).min(lengths.len() - 1)]).collect();
        let mut curve = RouteCurve { samples, length: total, at: distances, roll: None };
        if fine {
            let places: Vec<crate::layout::LayoutPoint> = points.iter().map(|&(p, bank)| crate::layout::LayoutPoint { x: p[0] as f32, y: p[1] as f32, z: p[2] as f32, bank: bank as f32, width: None, pitch: None, turn: None }).collect();
            let at = |s: f64| {
                let (p, mut t) = curve.heading(s / total.max(1e-9));
                // At a point the very heading its bank was measured along:
                // on a road that stands upright a hair's breadth of
                // difference turns what is level about.
                if let Ok(i) = curve.at.binary_search_by(|d| d.total_cmp(&s)) {
                    t = unit3(tangent(i));
                }
                ([p[0], p[1], p[2], 0.0], [t[0], t[1], t[2], 0.0])
            };
            curve.roll = Some(crate::fine::Roll::new(at, &places, &curve.at, total, false));
        }
        curve
    }

    /// Where it is at arc fraction `s`, and its unit heading there: turning
    /// evenly from sample to sample.
    fn heading(&self, s: f64) -> ([f64; 3], [f64; 3]) {
        let n = self.samples.len() - 1;
        let x = (s.clamp(0.0, 1.0) * n as f64).min(n as f64 - 1e-9);
        let (i, f) = (x.floor() as usize, x.fract());
        let way = |i: usize| -> [f64; 3] {
            let (a, b) = (self.samples[i.saturating_sub(1)].0, self.samples[(i + 1).min(n)].0);
            unit3(std::array::from_fn(|k| b[k] - a[k]))
        };
        let (a, b) = (self.samples[i].0, self.samples[i + 1].0);
        let (t0, t1) = (way(i), way(i + 1));
        (std::array::from_fn(|k| a[k] + (b[k] - a[k]) * f), unit3(std::array::from_fn(|k| t0[k] + (t1[k] - t0[k]) * f)))
    }

    /// World frame at arc fraction `s` (0..1).
    fn frame(&self, s: f64) -> Frame {
        if let Some(roll) = &self.roll {
            let (position, t) = self.heading(s);
            let right = roll.right(s.clamp(0.0, 1.0) * self.length, t);
            let up = [right[1] * t[2] - right[2] * t[1], right[2] * t[0] - right[0] * t[2], right[0] * t[1] - right[1] * t[0]];
            return (std::array::from_fn(|k| [right[k], up[k], -t[k]]), position);
        }
        let n = self.samples.len() - 1;
        let x = (s.clamp(0.0, 1.0) * n as f64).min(n as f64 - 1e-9);
        let (i, f) = (x.floor() as usize, x.fract());
        let (a, b) = (self.samples[i], self.samples[i + 1]);
        let position = std::array::from_fn(|k| a.0[k] + (b.0[k] - a.0[k]) * f);
        let d: [f64; 3] = std::array::from_fn(|k| b.0[k] - a.0[k]);
        let length = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt().max(f64::MIN_POSITIVE);
        let (yaw, pitch) = yaw_pitch(d.map(|v| v / length));
        (layout_rotation(yaw, pitch, a.1 + (b.1 - a.1) * f), position)
    }
}

impl Branch {
    /// Route B's centre line as the generator lays it (`count + 1` points):
    /// from the road at `start` through the branch's points to the road at
    /// `end`, each given as (position, unit forward). `fine`: the layout is.
    /// The editor draws it.
    pub fn centre_line(&self, start: ([f32; 3], [f32; 3]), end: ([f32; 3], [f32; 3]), count: usize, fine: bool) -> Vec<[f32; 3]> {
        let frame = |(position, forward): ([f32; 3], [f32; 3])| -> Frame {
            let (yaw, pitch) = yaw_pitch(forward.map(f64::from));
            (layout_rotation(yaw, pitch, 0.0), position.map(f64::from))
        };
        let curve = RouteCurve::new(frame(start), frame(end), &self.points, fine);
        let count = count.max(1);
        (0..=count).map(|i| curve.frame(i as f64 / count as f64).1.map(|v| v as f32)).collect()
    }
}

impl GeneratedTrack {
    /// Add branches (sorted, apart, each at least [`MIN_BRANCH`] long, on
    /// road clear of tubes, rails and profiles, leaving the first and last
    /// nodes plain road). Each becomes its own COLI chain: path → route A
    /// (the main road) and route B, each with a road leaf.
    pub fn with_branches(mut self, branches: &[Branch]) -> Result<GeneratedTrack, GenerateError> {
        if branches.is_empty() {
            return Ok(self);
        }
        if self.shape != super::Shape::Road || !self.branches.is_empty() {
            return Err(GenerateError::Parameter("branches (only on a road track, once)"));
        }
        let lap = self.lap_length();
        let stages = self.stages();
        let mut previous = 0.0;
        for branch in branches {
            let ordered = branch.from.is_finite() && branch.to.is_finite() && branch.from > 0.0 && branch.from >= previous && branch.to < lap && branch.to - branch.from >= MIN_BRANCH - 0.01;
            if !ordered {
                return Err(GenerateError::Parameter("branches (sorted, at least 300 long, inside the lap)"));
            }
            let finite = branch.points.iter().all(|p| p.x.is_finite() && p.y.is_finite() && p.z.is_finite() && p.bank.is_finite() && p.bank.abs() <= crate::layout::MAX_BANK);
            if branch.points.is_empty() || !finite {
                return Err(GenerateError::Parameter("branch points (at least one, finite, bank within ±7200°)"));
            }
            if branch.width.iter().chain(branch.points.iter().filter_map(|p| p.width.as_ref())).any(|w| !(w.is_finite() && (10.0..=1000.0).contains(w))) {
                return Err(GenerateError::Parameter("branch width (10..=1000)"));
            }
            // On plain road, or wholly inside one lap cylinder section (not
            // its ramps): a fork on the cylinder, both routes cylinders, as
            // retail COURSE33. Not inside a pipe or tunnel: every route
            // that tracks a machine applies its surface to it, so where two
            // closed tubes part a machine is held to their shrinking
            // overlap and cannot enter either (raced b17, b19).
            let in_section = |shape: fn(&super::Shape) -> bool| {
                stages.iter().any(|s| s.kind == super::StageKind::Tube && shape(&s.shape) && s.from <= branch.from && branch.to <= s.to)
            };
            let sized = stages.iter().any(|s| matches!(s.kind, super::StageKind::Cuts { .. }) && s.from < branch.to && branch.from < s.to && !(branch.from < s.from && s.to < branch.to));
            if sized || in_section(|s| !matches!(s, super::Shape::Cylinder { .. })) {
                return Err(GenerateError::Parameter(
                    "a branch inside a pipe, tunnel, half pipe or a cylinder that changes width (closed tubes cannot fork: each route's wall is solid to every machine; a cylinder can)",
                ));
            }
            let inside_tube = in_section(|s| matches!(s, super::Shape::Cylinder { .. }));
            if inside_tube && (branch.style != BranchStyle::Coincident || !branch.rails.is_empty() || !branch.profiles.is_empty() || !branch.sections.is_empty() || !branch.gaps.is_empty()) {
                return Err(GenerateError::Parameter("a branch inside a tube (coincident, with no rails, profiles, tubes or gaps of its own)"));
            }
            previous = branch.from;
        }
        self.branches = branches.to_vec();
        self.ground = self.grounds()?;
        // Where each branch's two roads stop overlapping: until then (and
        // again as they meet) their inner edges have no rails, so a machine
        // can move from one to the other.
        let mut apart = Vec::with_capacity(branches.len());
        for index in 0..branches.len() {
            apart.push(self.apart_span(index)?);
        }
        self.branch_apart = apart;
        let mut rails = Vec::with_capacity(branches.len());
        for index in 0..branches.len() {
            rails.push(self.apart_rails(index)?);
        }
        self.branch_rails = rails;
        // How far along route B each curve time is (for `Branch::rails`).
        let mut route = Vec::with_capacity(branches.len());
        for index in 0..branches.len() {
            route.push(self.route_table(index)?);
        }
        self.branch_route = route;
        for i in 0..self.ground.len() {
            self.ground[i].rails = self.rails_beside(self.ground[i].branch)?;
        }
        for (index, branch) in branches.iter().enumerate() {
            let length = self.branch_route[index].last().map_or(0.0, |e| e.1);
            let mut previous_end = 0.0;
            for rail in &branch.rails {
                let ordered = rail.from.is_finite() && rail.to.is_finite() && rail.from >= previous_end && rail.to <= length + 1.0 && rail.to - rail.from >= super::SHORTEST;
                if !ordered {
                    return Err(GenerateError::Parameter("branch rails (sorted, apart, at least 50 long, inside route B)"));
                }
                previous_end = rail.to;
            }
        }
        for (index, branch) in branches.iter().enumerate() {
            if branch.profiles.is_empty() {
                continue;
            }
            if self.halves(index) {
                return Err(GenerateError::Parameter("branch profiles (on a coincident branch)"));
            }
            let length = self.branch_route[index].last().map_or(0.0, |e| e.1);
            let mut previous_end = 0.0;
            for profile in &branch.profiles {
                let fits = profile.from.is_finite()
                    && profile.to.is_finite()
                    && profile.from >= previous_end
                    && profile.to <= length + 1.0
                    && profile.to - profile.from >= super::MIN_SECTION
                    && profile.height.is_finite()
                    && profile.height.abs() <= super::MAX_PROFILE_HEIGHT
                    && profile.blend.is_finite()
                    && profile.blend >= 0.0;
                if !fits {
                    return Err(GenerateError::Parameter("branch profiles (sorted, apart, at least 50 long, inside route B, height within ±250)"));
                }
                previous_end = profile.to;
            }
        }
        let runs = self.runs();
        for (index, branch) in branches.iter().enumerate().filter(|(i, _)| !self.is_ground(*i)) {
            let mut seen: Vec<u16> = runs.iter().filter_map(|r| r.stage.route(index)?.profile).collect();
            seen.dedup();
            if seen.len() != branch.profiles.len() {
                return Err(GenerateError::Parameter("branch profiles (every stretch needs a node where the two roads are apart)"));
            }
        }
        for (index, branch) in branches.iter().enumerate() {
            if branch.sections.is_empty() {
                continue;
            }
            if self.halves(index) {
                return Err(GenerateError::Parameter("branch sections (on a coincident branch)"));
            }
            let (apart_from, apart_to) = self.route_apart(index).ok_or(GenerateError::Parameter("branch sections (the two roads never part)"))?;
            let mut previous_end = apart_from;
            for section in &branch.sections {
                if section.shape.radius().is_none() {
                    return Err(GenerateError::Parameter("branch section shape (pipe, cylinder or tunnel)"));
                }
                section.check()?;
                let ramp = 2.0 * section.shape.ramp(section.transition);
                let (from, to) = (section.from - ramp, section.to + ramp);
                let ordered = section.from.is_finite()
                    && section.to.is_finite()
                    && section.transition.is_finite()
                    && section.transition >= 0.0
                    && from >= previous_end
                    && to <= apart_to
                    && section.to - section.from >= super::SHORTEST;
                if !ordered {
                    return Err(GenerateError::Parameter("branch sections (sorted, apart including their ramps, at least 50 long, where the two roads are apart)"));
                }
                let clear = !branch.rails.iter().any(|r| r.from < to && from < r.to) && !branch.profiles.iter().any(|p| p.from < to && from < p.to);
                if !clear {
                    return Err(GenerateError::Parameter("branch sections (clear of route B's rail and profile stretches)"));
                }
                previous_end = to;
            }
            let stages: usize = branch.sections.iter().map(super::ShapeSection::stage_count).sum();
            let mut found: Vec<_> = runs.iter().filter_map(|r| r.stage.route(index)).map(|r| (r.kind, r.shape)).collect();
            found.dedup();
            if found.iter().filter(|(kind, _)| *kind != super::StageKind::Road).count() != stages {
                return Err(GenerateError::Parameter("branch sections (every stage needs a node on route B)"));
            }
        }
        for (index, branch) in branches.iter().enumerate() {
            if branch.gaps.is_empty() {
                continue;
            }
            let (apart_from, apart_to) = self.route_apart(index).ok_or(GenerateError::Parameter("branch gaps (the two roads never part)"))?;
            let mut previous_end = apart_from;
            for gap in &branch.gaps {
                let fits = gap.from.is_finite() && gap.to.is_finite() && gap.from >= previous_end && gap.to <= apart_to && gap.to - gap.from >= super::SHORTEST;
                if !fits {
                    return Err(GenerateError::Parameter("branch gaps (sorted, apart, at least 50 long, where the two roads are apart)"));
                }
                let clear = !branch.profiles.iter().any(|p| p.from < gap.to && gap.from < p.to)
                    && !branch.rails.iter().any(|r| r.from < gap.to && gap.from < r.to)
                    && !branch.sections.iter().any(|s| {
                        let ramp = 2.0 * s.shape.ramp(s.transition);
                        s.from - ramp < gap.to && gap.from < s.to + ramp
                    });
                if !clear {
                    return Err(GenerateError::Parameter("branch gaps (clear of route B's rail, profile and tube stretches)"));
                }
                // The gap's rails come off by node: one must lie in it.
                let node = self.is_ground(index) || self.road_checkpoints().iter().any(|record| self.route_distance(index, (record.t0 + record.t1) / 2.0).is_some_and(|d| (gap.from..gap.to).contains(&d)));
                if !node {
                    return Err(GenerateError::Parameter("branch gaps (every gap needs a node where the two roads are apart)"));
                }
                previous_end = gap.to;
            }
        }
        let middles: Vec<f32> = self.road_checkpoints().iter().map(|record| (record.t0 + record.t1) / 2.0).collect();
        for (index, branch) in branches.iter().enumerate().filter(|(i, b)| !b.rails.is_empty() && !self.is_ground(*i)) {
            let (apart_from, apart_to) = self.route_apart(index).ok_or(GenerateError::Parameter("branch rails (the two roads never part)"))?;
            let missed = branch.rails.iter().any(|rail| !middles.iter().filter_map(|&t| self.route_distance(index, t)).any(|d| (rail.from..rail.to).contains(&d) && (apart_from..apart_to).contains(&d)));
            if missed {
                return Err(GenerateError::Parameter("branch rails (every stretch needs a node where the two roads are apart)"));
            }
        }
        let ends = runs.first().is_some_and(|r| !r.stage.forked()) && runs.last().is_some_and(|r| !r.stage.forked());
        let nodes = |index: usize| match self.is_ground(index) {
            true => self.branch_span(index).is_some_and(|span| span.nodes.start > 0 && span.nodes.end + 1 < self.times.len()),
            false => runs.iter().any(|r| r.stage.route(index).is_some()),
        };
        if !ends || !(0..branches.len()).all(nodes) {
            return Err(GenerateError::Parameter("branches (every branch needs nodes, and the first and last nodes stay plain road)"));
        }
        // The roads must lie on each other where they part, so the lap's own
        // tubes and raised stretches begin and end where they are apart.
        let mixed = runs.iter().any(|r| (r.stage.kind != super::StageKind::Road || r.stage.profile.is_some()) && r.stage.routes.iter().flatten().any(|route| route.part != 1 && !self.in_cylinder(usize::from(route.branch))));
        let on_shaped = self.ground.iter().any(|g| {
            let b = &self.branches[g.branch];
            let (from, to) = self.branch_apart[g.branch];
            runs.iter().any(|r| (r.stage.kind != super::StageKind::Road || r.stage.profile.is_some()) && r.distances.0 < b.to && b.from < r.distances.1 && (r.distances.0 < from || to < r.distances.1))
        });
        if mixed || on_shaped {
            return Err(GenerateError::Parameter("branches (where one leaves the road or comes back, the road must be flat: no tube or raised stretch there)"));
        }
        for (index, branch) in branches.iter().enumerate() {
            if !branch.effects.is_empty() {
                let sampler = self.route_sampler(index).ok_or(GenerateError::Parameter("branch effects"))?;
                sampler.rects(&branch.effects).map_err(|_| GenerateError::Parameter("branch effects (inside route B, measured from the fork)"))?;
            }
        }
        Ok(self)
    }

    /// The branches (see [`GeneratedTrack::with_branches`]).
    pub fn branch_sections(&self) -> &[Branch] {
        &self.branches
    }

    /// The branches laid as ground (see [`laid_as_ground`]).
    fn grounds(&self) -> Result<Vec<Ground>, GenerateError> {
        let all: Vec<&Branch> = self.branches.iter().collect();
        let ground = laid_as_ground(&all);
        if ground.iter().any(|&i| !self.branches[i].sections.is_empty() || self.in_cylinder(i)) {
            return Err(GenerateError::Parameter("branches (one laid as solid ground, as every one beyond three roads at one place is, cannot be a tube or lie inside one)"));
        }
        Ok(ground.into_iter().map(|branch| Ground { branch, rails: Vec::new() }).collect())
    }

    /// Whether branch `index`'s road is laid as solid ground: [`ROADS_BESIDE`]
    /// others are real roads there. It has no rails, and cannot be a tube.
    pub fn is_ground(&self, index: usize) -> bool {
        self.ground.iter().any(|g| g.branch == index)
    }

    /// The rails that the lap's road (`None`) or a branch's may have at lap
    /// distance `at` for the ground beside it.
    pub(super) fn open_to_ground(&self, road: Option<usize>, at: f32) -> Rails {
        self.ground
            .iter()
            .filter(|g| (self.branches[g.branch].from..self.branches[g.branch].to).contains(&at))
            .filter_map(|g| g.rails.get(road.map_or(0, |i| i + 1)))
            .fold(Rails::Both, |all, rails| all.and(*rails))
    }

    /// Whether branch `index` starts as half of the road. Only one that has
    /// its place to itself can: beside another every road starts whole.
    fn halves(&self, index: usize) -> bool {
        self.branches.get(index).is_some_and(|own| own.style == BranchStyle::Halves && !self.branches.iter().enumerate().any(|(i, b)| i != index && b.from < own.to && own.from < b.to))
    }

    /// Whether branch `index` lies inside a cylinder of the lap: a fork of
    /// the cylinder itself, as on retail COURSE33.
    fn in_cylinder(&self, index: usize) -> bool {
        self.branches.get(index).is_some_and(|b| self.stages().iter().any(|s| s.kind == super::StageKind::Tube && matches!(s.shape, super::Shape::Cylinder { .. }) && s.from <= b.from && b.to <= s.to))
    }

    /// The whole of branch `index`'s node span (all its parts) as one run.
    pub(super) fn branch_span(&self, index: usize) -> Option<Run> {
        let branch = self.branches.get(index)?;
        let road = self.road_checkpoints();
        let inside = |r: &CompiledCheckpoint| (branch.from..branch.to).contains(&((r.distance_start + r.distance_end) / 2.0));
        let (first, last) = (road.iter().position(inside)?, road.iter().rposition(inside)?);
        let (times, distances) = ((road[first].t0, road[last].t1), (road[first].distance_start, road[last].distance_end));
        Some(Run { stage: super::Stage::plain(0.0, 0.0, super::Shape::Road, super::StageKind::Road), nodes: first..last + 1, times, distances, own: (times, distances), route_times: [times; 2] })
    }

    /// Lap distances between which branch `index`'s roads are apart: A's
    /// and B's surfaces neither overlap across nor lie within 20 units of
    /// each other up and down. Both at least one ease in from the ends;
    /// equal (the middle) when the roads never part.
    fn apart_span(&self, index: usize) -> Result<(f32, f32), GenerateError> {
        let span = self.branch_span(index).ok_or(GenerateError::Parameter("branches (every branch needs nodes)"))?;
        let chains = self.route_chain_frames(&span, index)?;
        let (t0, t1) = span.times;
        let (d0, d1) = span.distances;
        let steps = 256;
        let apart: Vec<(f32, bool)> = (0..=steps)
            .map(|i| {
                let f = i as f32 / steps as f32;
                let t = t0 + (t1 - t0) * f;
                let (a, b) = (&chains[0], &chains[1]);
                let (ca, cb) = (a.translation(t), b.translation(t));
                let d: [f32; 3] = std::array::from_fn(|k| cb[k] - ca[k]);
                let (right, up) = (a.right(t), a.up(t));
                let across = (0..3).map(|k| d[k] * right[k]).sum::<f32>().abs();
                let vertical = (0..3).map(|k| d[k] * up[k]).sum::<f32>().abs();
                let gap = across - (a.width(t) + b.width(t)) / 2.0;
                (d0 + (d1 - d0) * f, gap > 0.0 || vertical > 20.0)
            })
            .collect();
        let (low, high) = (d0 + BRANCH_EASE, d1 - BRANCH_EASE);
        let first = apart.iter().find(|(_, a)| *a).map(|(d, _)| *d);
        let last = apart.iter().rev().find(|(_, a)| *a).map(|(d, _)| *d);
        Ok(match (first, last) {
            (Some(a), Some(b)) if a.max(low) < b.min(high) => (a.max(low), b.min(high)),
            _ => {
                let middle = (d0 + d1) / 2.0;
                (middle, middle)
            }
        })
    }

    /// Rails of route A and route B while apart. main.rel's rail check
    /// (`fn_1_19AE0` → `fn_1_192E8`) has no sideways limit: once the other
    /// route's node tracker brackets a machine (the checkpoint planes are
    /// unbounded), a rail catches it however far beyond the edge, when it is
    /// level with the road (raced b3: a launch 274 units off route B's right
    /// edge). Retail's level, diverging routes (Trident) have no rails. So a
    /// route keeps a rail only if the other route's road never lies level
    /// with it ([`LEVEL`] up or down) beyond that edge, allowing the tracker
    /// to lag [`LAG`] lap units.
    fn apart_rails(&self, index: usize) -> Result<[Rails; 2], GenerateError> {
        let span = self.branch_span(index).ok_or(GenerateError::Parameter("branches (every branch needs nodes)"))?;
        let chains = self.route_chain_frames(&span, index)?;
        let (a, b) = self.branch_apart.get(index).copied().unwrap_or((0.0, 0.0));
        if a >= b {
            return Ok([Rails::None; 2]);
        }
        let (t0, t1) = span.times;
        let (d0, d1) = span.distances;
        let time_at = |d: f32| t0 + (t1 - t0) * ((d - d0) / (d1 - d0).max(1e-6)).clamp(0.0, 1.0);
        let lag = time_at(d0 + LAG) - t0;
        let keep = [clear_sides(&chains[0], &chains[1], (time_at(a), time_at(b)), (t0, t1), lag), clear_sides(&chains[1], &chains[0], (time_at(a), time_at(b)), (t0, t1), lag)];
        Ok(keep)
    }

    /// For ground road `ground`: the rails that may stand on the lap road
    /// and on each branch's beside it.
    fn rails_beside(&self, ground: usize) -> Result<Vec<Rails>, GenerateError> {
        let missing = || GenerateError::Parameter("branches (every branch needs nodes)");
        let span = self.branch_span(ground).ok_or_else(missing)?;
        let other = self.route_chain_frames(&span, ground)?.remove(1);
        let lag = (span.times.1 - span.times.0) * LAG / (span.distances.1 - span.distances.0).max(1.0);
        let mut rails = vec![clear_sides(&self.chain, &other, span.times, span.times, lag)];
        for index in 0..self.branches.len() {
            let own = self.branch_span(index).ok_or_else(missing)?;
            let (t0, t1) = (own.times.0.max(span.times.0), own.times.1.min(span.times.1));
            rails.push(if t0 >= t1 || index == ground { Rails::Both } else { clear_sides(&self.route_chain_frames(&own, index)?[1], &other, (t0, t1), span.times, lag) });
        }
        Ok(rails)
    }

    /// The lap's road and the branches' beside it on the forked run `run`,
    /// with the rails, tubes and raised stretches each has there.
    pub(super) fn route_chains_for(&self, run: &Run) -> Result<Vec<RouteChain>, GenerateError> {
        let mut chains: Vec<RouteChain> = Vec::with_capacity(3);
        let mut cylinder = false;
        for (slot, stage) in run.stage.routes.iter().enumerate() {
            let Some(stage) = stage else { continue };
            let index = usize::from(stage.branch);
            cylinder |= self.in_cylinder(index);
            let span = self.branch_span(index).ok_or(GenerateError::Parameter("branches (every branch needs nodes)"))?;
            let ([mut a, mut b], side) = self.route_chains(&span, index)?;
            let [a_rails, b_rails] = if !self.halves(index) {
                // Raced b5: both rails on both routes throughout; route B's own
                // rail stretches take rails off it where the roads are apart.
                [Rails::Both, Rails::Both]
            } else if stage.part != 1 {
                // A lies on −side, B on +side: each keeps its outer rail.
                if side > 0.0 { [Rails::Left, Rails::Right] } else { [Rails::Right, Rails::Left] }
            } else {
                self.branch_rails.get(index).copied().unwrap_or([Rails::None; 2])
            };
            if slot == 0 {
                let rails = a_rails.and(run.stage.rails);
                a.leaf_flags = 0x0200_0000 | rails.bits();
                if !cylinder {
                    a.lay(super::tube_leaf(run.stage.kind, run.stage.shape, run.own.0, self.chain.width(run.own.0.0)));
                }
                if let Some(profile) = run.stage.profile.and_then(|i| self.profiles.get(usize::from(i))) {
                    let (strength, leaf) = self.profile_segments(profile, run);
                    a.raise(strength.channels[1].clone(), leaf, rails);
                }
                chains.push(a);
            }
            let rails = b_rails.and(stage.rails);
            b.leaf_flags = 0x0200_0000 | rails.bits();
            // A tube stage of route B: its leaf becomes the stage's (the same
            // segments as a lap tube stage, under the route).
            let times = run.route_times[slot];
            let width = self.branches[index].width.unwrap_or_else(|| self.chain.width(times.0));
            b.lay(super::tube_leaf(stage.kind, stage.shape, times, width));
            if let Some(profile) = self.built_route_profile(slot, run) {
                // Strength keyed at the run's node times, as the lap's profiles.
                let points: Vec<(f32, f32)> = self.times[run.nodes.start..=run.nodes.end]
                    .iter()
                    .map(|&t| (t, profile.strength(self.route_distance(index, t).unwrap_or(0.0))))
                    .collect();
                let mut leaf = SegmentCurves::default();
                let linear = |time, value| Keyframe { interpolation: 1, time, value, tangent_in: 0.0, tangent_out: 0.0 };
                leaf.channels[6] = Channel { keys: vec![linear(0.0, -0.5), linear(1000.0, 0.5)] };
                leaf.channels[7] = profile.kind.channel();
                b.raise(channel(&points, true), leaf, rails);
            }
            chains.push(b);
        }
        // A fork inside a lap tube section: every road is that tube
        // (retail COURSE33: cylinder leaves under both routes).
        if cylinder && run.stage.kind == super::StageKind::Tube {
            for route in &mut chains {
                route.lay(super::tube_leaf(super::StageKind::Tube, run.stage.shape, run.times, 0.0));
            }
        }
        Ok(chains)
    }

    /// Route B's profile stretch on branch run `run`, as built: `from..to`
    /// snapped to the run's ends along route B, so it eases in from and out
    /// to flat road exactly where its chain starts and ends.
    pub(super) fn built_route_profile(&self, slot: usize, run: &Run) -> Option<super::ProfileSection> {
        let stage = run.stage.routes[slot]?;
        let index = usize::from(stage.branch);
        let profile = self.branches.get(index)?.profiles.get(usize::from(stage.profile?))?;
        let (t0, t1) = run.route_times[slot];
        Some(super::ProfileSection { from: self.route_distance(index, t0)?, to: self.route_distance(index, t1)?, ..*profile })
    }

    /// Branch `index`'s route B measured along itself: (curve time, distance
    /// from the fork) over the branch's span.
    fn route_table(&self, index: usize) -> Result<Vec<(f32, f32)>, GenerateError> {
        let span = self.branch_span(index).ok_or(GenerateError::Parameter("branches (every branch needs nodes)"))?;
        let chains = self.route_chain_frames(&span, index)?;
        let (t0, t1) = span.times;
        let steps = (((span.distances.1 - span.distances.0) / super::SURFACE_STEP).ceil() as usize).clamp(16, 4096);
        let mut distance = 0.0;
        let mut previous = chains[1].translation(t0);
        Ok((0..=steps)
            .map(|i| {
                let t = t0 + (t1 - t0) * i as f32 / steps as f32;
                let centre = chains[1].translation(t);
                distance += (0..3).map(|k| (centre[k] - previous[k]).powi(2)).sum::<f32>().sqrt();
                previous = centre;
                (t, distance)
            })
            .collect())
    }

    /// The stretch of branch `index`'s route B (distances from the fork)
    /// where the two roads are apart: where its rail and profile stretches
    /// apply. `None` when the roads never part.
    pub fn route_apart(&self, index: usize) -> Option<(f32, f32)> {
        if self.is_ground(index) {
            let (span, (from, to)) = (self.branch_span(index)?, *self.branch_apart.get(index)?);
            let time = |d: f32| span.times.0 + (span.times.1 - span.times.0) * (d - span.distances.0) / (span.distances.1 - span.distances.0).max(1e-6);
            return (from < to).then_some((self.route_distance(index, time(from))?, self.route_distance(index, time(to))?));
        }
        let runs: Vec<Run> = self.runs().into_iter().filter(|r| r.stage.route(index).is_some_and(|route| route.part == 1)).collect();
        Some((self.route_distance(index, runs.first()?.times.0)?, self.route_distance(index, runs.last()?.times.1)?))
    }

    /// How far along branch `index`'s route B curve time `t` is.
    pub(super) fn route_distance(&self, index: usize, t: f32) -> Option<f32> {
        let table = self.branch_route.get(index)?;
        let i = table.partition_point(|e| e.0 < t).clamp(1, table.len().checked_sub(1)?);
        let (a, b) = (table[i - 1], table[i]);
        Some(a.1 + (b.1 - a.1) * ((t - a.0) / (b.0 - a.0).max(1e-9)).clamp(0.0, 1.0))
    }

    /// The curve time at `distance` along branch `index`'s route B (the
    /// inverse of [`Self::route_distance`]).
    pub(super) fn route_time(&self, index: usize, distance: f32) -> Option<f32> {
        let table = self.branch_route.get(index)?;
        let i = table.partition_point(|e| e.1 < distance).clamp(1, table.len().checked_sub(1)?);
        let (a, b) = (table[i - 1], table[i]);
        Some(a.0 + (b.0 - a.0) * ((distance - a.1) / (b.1 - a.1).max(1e-9)).clamp(0.0, 1.0))
    }

    /// Path → route → leaf chains of both routes over `span`.
    fn route_chain_frames(&self, span: &Run, index: usize) -> Result<Vec<SegmentChain>, GenerateError> {
        let path = path_of(&self.chain)?;
        let (routes, _) = self.route_chains(span, index)?;
        Ok(routes
            .into_iter()
            .map(|r| {
                let mut chain = path.clone();
                chain.segments.push(r.route);
                chain.segments.push(r.leaf);
                chain
            })
            .collect())
    }

    /// Route A and route B under the shared path over branch `index`'s whole
    /// span, and the side (+1 right) route B leaves on.
    fn route_chains(&self, span: &Run, index: usize) -> Result<([RouteChain; 2], f32), GenerateError> {
        let branch = self.branches.get(index).ok_or(GenerateError::Parameter("branches"))?;
        let run = span;
        let path = path_of(&self.chain)?;
        let (t0, t1) = run.times;
        let span = (t1 - t0).max(1e-6);
        // The lap road's width: at both ends, and all along where it varies
        // (its points' widths, or a gap).
        let (width, end) = (self.chain.width(t0), self.chain.width(t1));
        let varied = (0..=256).any(|i| (self.chain.width(t0 + span * i as f32 / 256.0) - width).abs() > 0.01);
        let road_width = |t: f32| if varied { self.chain.width(t) } else { width };
        let route_width = branch.width.unwrap_or(width);
        let frame = |t: f32| -> Frame { path.world(t) };
        let curve = RouteCurve::new(frame(t0), frame(t1), &branch.points, self.fine);
        // Which side route B leaves on: its first point's side of the road.
        let first = branch.points[0];
        let (start_rotation, start_origin) = frame(t0);
        let right = apply(start_rotation, [1.0, 0.0, 0.0]);
        let lateral: f64 = (0..3).map(|k| (f64::from([first.x, first.y, first.z][k]) - start_origin[k]) * right[k]).sum();
        let side = if lateral >= 0.0 { 1.0f32 } else { -1.0 };

        // Keys along the run.
        let length = run.distances.1 - run.distances.0;
        let steps = ((length / 24.0).ceil() as usize).clamp(8, 512);
        let mut times: Vec<f32> = (0..=steps).map(|i| t0 + span * i as f32 / steps as f32).collect();
        let relative_at = |times: &[f32]| -> [Vec<(f32, f32)>; 6] {
            let mut rel: [Vec<(f32, f32)>; 6] = Default::default();
            let mut last: Option<[f64; 3]> = None;
            for &t in times {
                let (rotation, origin) = frame(t);
                let (b_rotation, b_origin) = curve.frame(f64::from((t - t0) / span));
                let inverse = transpose(rotation);
                let relative = mul(inverse, b_rotation);
                let offset = apply(inverse, std::array::from_fn(|k| b_origin[k] - origin[k]));
                let mut angles = euler_zyx(relative);
                if let Some(previous) = last {
                    let near = |angles: [f64; 3]| -> [f64; 3] { std::array::from_fn(|k| previous[k] + (angles[k] - previous[k] + 180.0).rem_euclid(360.0) - 180.0) };
                    let far = |angles: [f64; 3]| (0..3).map(|k| (angles[k] - previous[k]).abs()).sum::<f64>();
                    // The same turn said the other way, for a route that turns
                    // past square to the path.
                    let (a, b) = (near(angles), near([angles[0] + 180.0, 180.0 - angles[1], angles[2] + 180.0]));
                    angles = if self.fine && far(b) < far(a) { b } else { a };
                }
                last = Some(angles);
                for k in 0..3 {
                    rel[k].push((t, angles[k] as f32));
                    rel[3 + k].push((t, offset[k] as f32));
                }
            }
            rel
        };
        // On a fine road more keys where the path or the route turns too fast
        // for these: wherever half way between two of them is off.
        for _ in 0..if self.fine { 4 } else { 0 } {
            let halves: Vec<f32> = times.windows(2).flat_map(|w| [w[0], (w[0] + w[1]) / 2.0]).chain([t1]).collect();
            let truth = relative_at(&halves);
            let coarse: Vec<Channel> = truth.iter().map(|c| fine_channel(&c.iter().step_by(2).copied().collect::<Vec<_>>())).collect();
            let off = |i: usize| (0..6).any(|k| (coarse[k].evaluate(halves[i], 0.0) - truth[k][i].1).abs() > if k < 3 { 1.0 } else { 0.15 });
            let kept: Vec<f32> = (0..halves.len()).filter(|&i| i % 2 == 0 || off(i)).map(|i| halves[i]).collect();
            if kept.len() == times.len() || kept.len() > MAX_ROUTE_KEYS {
                break;
            }
            times = kept;
        }
        let mut rel = relative_at(&times);
        // While the roads overlap, B stays in the path's plane (retail
        // Spiral: rx, rz and ty are 0 while its routes part): its pitch,
        // roll and height are eased in only after the roads have parted,
        // so the shared surface has no step and the barriers meet flat.
        // Route B's width between its ends: from point to point.
        let shares: Vec<(f32, f32)> = curve.at[1..curve.at.len() - 1].iter().zip(&branch.points).map(|(d, p)| (t0 + span * (d / curve.length.max(1e-9)) as f32, p.width.unwrap_or(route_width))).collect();
        let varies = branch.points.iter().any(|p| p.width.is_some());
        let width_at = |t: f32| {
            let i = shares.partition_point(|s| s.0 <= t);
            match (i.checked_sub(1).map(|i| shares[i]), shares.get(i)) {
                (Some(a), Some(b)) => a.1 + (b.1 - a.1) * ((t - a.0) / (b.0 - a.0).max(1e-9)).clamp(0.0, 1.0),
                (Some(a), None) => a.1,
                (None, Some(b)) => b.1,
                (None, None) => route_width,
            }
        };
        // (On a fine road also where one goes over the other.)
        let over = |i: usize| self.fine && rel[4][i].1.abs() >= OVER;
        let parted: Vec<bool> = rel[3].iter().enumerate().map(|(i, &(_, tx))| tx.abs() >= (road_width(times[i]) + if varies { width_at(times[i]) } else { route_width }) / 2.0 || over(i)).collect();
        let first = parted.iter().position(|&p| p).map_or(t1, |i| rel[3][i].0);
        let last = parted.iter().rposition(|&p| p).map_or(t0, |i| rel[3][i].0);
        let ramp = (BRANCH_EASE / length.max(1e-6) * span).max(1e-6);
        let smooth = |x: f32| {
            let x = x.clamp(0.0, 1.0);
            x * x * (3.0 - 2.0 * x)
        };
        let weight = |t: f32| if first > last { 0.0 } else { smooth((t - first) / ramp).min(smooth((last - t) / ramp)) };
        // Where the route has gone right round by its end, it is eased to
        // that turn and not back through it.
        let half = |v: f32| (v / 180.0).round() * 180.0;
        let turned: [f32; 6] = std::array::from_fn(|k| if self.fine && k < 3 { half(rel[k][times.len() - 1].1) } else { 0.0 });
        for k in [0usize, 2, 4] {
            for sample in &mut rel[k] {
                let to = if sample.0 - t0 > t1 - sample.0 { turned[k] } else { 0.0 };
                sample.1 = to + (sample.1 - to) * weight(sample.0);
            }
        }
        let keyed = |samples: &[(f32, f32)]| if self.fine { fine_channel(samples) } else { channel(samples, false) };
        let mut route_b = SegmentCurves::default();
        for k in 0..3 {
            route_b.channels[3 + k] = keyed(&rel[k]);
            route_b.channels[6 + k] = keyed(&rel[3 + k]);
        }
        // Leaves: half the road at each end, full width between.
        let ease = (BRANCH_EASE / length.max(1e-6) * span).min(span / 2.0);
        let eased = |at_ends: [f32; 2], between: f32| {
            let samples = [(t0, at_ends[0]), (t0 + ease, between), (t1 - ease, between), (t1, at_ends[1])];
            let keys = samples.iter().map(|&(t, v)| key(t, v, 0.0)).collect();
            Channel { keys }
        };
        let (end_width, end_offset) = if self.halves(index) { (HALF_WIDTH, HALF_OFFSET) } else { (1.0, 0.0) };
        let leaf = |full: f32, offset: f32| {
            let mut leaf = SegmentCurves::default();
            leaf.channels[0] = eased([width * end_width, end * end_width], full);
            leaf.channels[6] = eased([offset * width * end_offset, offset * end * end_offset], 0.0);
            leaf
        };
        let mut leaf_a = leaf(width, -side);
        if varied {
            // The lap road's own width, narrowed to its half at the ends.
            let own = &self.chain.segments.last().ok_or(GenerateError::Parameter("branches"))?.channels[0];
            leaf_a.channels[0] = if end_width == 1.0 {
                own.clone()
            } else {
                let mut at: Vec<f32> = times.iter().copied().chain(own.keys.iter().map(|k| k.time).filter(|t| (t0..=t1).contains(t))).collect();
                at.sort_by(f32::total_cmp);
                at.dedup_by(|a, b| *a - *b < 1e-4);
                channel(&at.iter().map(|&t| (t, road_width(t) * (end_width + (1.0 - end_width) * ((t - t0).min(t1 - t) / ease).clamp(0.0, 1.0)))).collect::<Vec<_>>(), false)
            };
        }
        // Route B's gaps: its road narrows to a sliver, as the lap's does.
        // (No route table yet while that table itself is being measured:
        // the width does not move the centre line.)
        let mut leaf_b = leaf(route_width, side);
        if varies {
            let between = shares.iter().filter(|s| s.0 > t0 + ease && s.0 < t1 - ease).copied();
            let samples: Vec<(f32, f32)> = [(t0, width * end_width), (t0 + ease, width_at(t0 + ease))].into_iter().chain(between).chain([(t1 - ease, width_at(t1 - ease)), (t1, end * end_width)]).collect();
            let mut keys = channel(&samples, true).keys;
            // (No wider or narrower than its points between two of them.)
            for i in 1..keys.len() - 1 {
                if (samples[i + 1].1 - samples[i].1) * (samples[i].1 - samples[i - 1].1) <= 0.0 {
                    (keys[i].tangent_in, keys[i].tangent_out) = (0.0, 0.0);
                }
            }
            leaf_b.channels[0] = Channel { keys };
        }
        if self.branch_route.get(index).is_some() {
            let whole = leaf_b.channels[0].clone();
            let keys = &mut leaf_b.channels[0].keys;
            for gap in &branch.gaps {
                let taper = super::GAP_TAPER;
                for (d, sliver) in [(gap.from, false), (gap.from + taper, true), (gap.to - taper, true), (gap.to, false)] {
                    let t = self.route_time(index, d).ok_or(GenerateError::Parameter("branch gaps"))?;
                    keys.push(key(t, if sliver { super::GAP_WIDTH } else { whole.evaluate(t, route_width) }, 0.0));
                }
            }
            keys.sort_by(|a, b| a.time.total_cmp(&b.time));
        }
        Ok((
            [
                RouteChain { route: SegmentCurves::default(), leaf: leaf_a, leaf_flags: ROUTE_LEAF_FLAGS, profile: None, tail: None, lift: None, child: None },
                RouteChain { route: route_b, leaf: leaf_b, leaf_flags: ROUTE_LEAF_FLAGS, profile: None, tail: None, lift: None, child: None },
            ],
            side,
        ))
    }

    /// The whole chain of each route of branch run `run`, with its leaf
    /// flags: path → route → leaf.
    /// Each route of a branch run as a chain, with its leaf flags.
    pub(super) fn route_frames(&self, run: &Run) -> Option<Vec<(SegmentChain, u32)>> {
        if !run.stage.forked() {
            return None;
        }
        let path = path_of(&self.chain).ok()?;
        let routes = self.route_chains_for(run).ok()?;
        Some(
            routes
                .into_iter()
                .map(|r| {
                    let mut chain = path.clone();
                    chain.segments.push(r.route);
                    // A tunnel leaf's translation x is its flat half-width,
                    // not a move: the chain must know its leaf is a tunnel
                    // (raced b15 without: the tunnel's records and drawing
                    // sat 40 units to one side of its collision).
                    if r.lift.is_some() {
                        chain.leaf_flags = r.leaf_flags;
                    }
                    chain.segments.extend(r.lift);
                    chain.segments.push(r.leaf);
                    (chain, r.leaf_flags)
                })
                .collect(),
        )
    }

    /// Junction nodes' records: record 0 follows the bare path (retail
    /// Trident and Double Branches: width 0–1, so it claims no road), then
    /// one per route, sharing its times and lap distance. `extra` is empty
    /// for other nodes.
    pub(super) fn junction_records(&self, mut main: Vec<CompiledCheckpoint>) -> (Vec<CompiledCheckpoint>, Vec<Vec<CompiledCheckpoint>>) {
        let mut extra = vec![Vec::new(); main.len()];
        let Ok(path) = path_of(&self.chain) else { return (main, extra) };
        for run in self.runs() {
            let Some(chains) = self.route_frames(&run) else { continue };
            for k in run.nodes {
                let Some(record) = main.get(k).cloned() else { continue };
                let spine = compile(&path, record.t0, record.t1, record.distance_start);
                main[k] = CompiledCheckpoint { distance_start: record.distance_start, distance_end: record.distance_end, ..spine };
                extra[k] = chains
                    .iter()
                    .map(|(chain, _)| CompiledCheckpoint {
                        distance_start: record.distance_start,
                        distance_end: record.distance_end,
                        ..compile(chain, record.t0, record.t1, record.distance_start)
                    })
                    .collect();
            }
        }
        (main, extra)
    }

    /// Cross-sections of each road of the forked run `run`, `per` units apart
    /// (the same curve times on every road), with the road's rails.
    fn run_sections(&self, run: &Run, per: f32) -> Option<Vec<(Rails, Vec<Section>)>> {
        let chains = self.route_frames(run)?;
        let (t0, t1) = run.times;
        let steps = (((run.distances.1 - run.distances.0) / per.max(1.0)).ceil() as usize).max(2);
        let cylinder = run.stage.routes.iter().flatten().any(|r| self.in_cylinder(usize::from(r.branch)));
        Some(
            chains
                .into_iter()
                .enumerate()
                .map(|(route, (chain, flags))| {
                    // Inside a lap tube every road is that tube; else each
                    // may have tube stages of its own. (The tube's own chain
                    // carries the tube's size: the road's is needed too.)
                    let own = route.checked_sub(1).and_then(|slot| Some((slot, run.stage.routes[slot]?)));
                    let (kind, shape, times) = match own {
                        Some((slot, stage)) if !cylinder => (stage.kind, stage.shape, run.route_times[slot]),
                        _ => (run.stage.kind, run.stage.shape, run.own.0),
                    };
                    let index = own.map(|(_, stage)| usize::from(stage.branch));
                    let road_width = index.and_then(|i| self.branches[i].width).unwrap_or_else(|| self.chain.width(times.0));
                    let profile = own.map_or_else(|| self.built_profile(run), |(slot, _)| self.built_route_profile(slot, run));
                    let tube = kind != super::StageKind::Road;
                    let rails = match flags & 0xc00 {
                        // Tube stages (half-pipes too) have walls, not barriers.
                        _ if tube => Rails::None,
                        0xc00 => Rails::Both,
                        0x800 => Rails::Right,
                        0x400 => Rails::Left,
                        _ => Rails::None,
                    };
                    let mut distance = run.distances.0;
                    let mut previous = chain.translation(t0);
                    let sections = (0..=steps)
                        .map(|i| {
                            let t = t0 + (t1 - t0) * i as f32 / steps as f32;
                            let center = chain.translation(t);
                            distance += (0..3).map(|k| (center[k] - previous[k]).powi(2)).sum::<f32>().sqrt();
                            previous = center;
                            // Its raised cross-section on a profiled run, by
                            // how far along its own road this is.
                            let along = || match index {
                                Some(i) => self.route_distance(i, t).unwrap_or(0.0),
                                None => run.distances.0 + (run.distances.1 - run.distances.0) * i as f32 / steps as f32,
                            };
                            let raise = profile.map(|p| (p.kind, p.strength(along())));
                            // A tube stage's cross-section; its frame is the
                            // leaf's, raised off the floor by the leaf's own
                            // translation.
                            let u = ((t - times.0) / (times.1 - times.0).max(1e-6)).clamp(0.0, 1.0);
                            let offset = shape.floor_offset();
                            let lift = match kind {
                                super::StageKind::Cuts { .. } => kind.cut(u, road_width).map_or(0.0, |c| c.depth / 2.0 * offset.signum()),
                                super::StageKind::Trough { entering } => offset * if entering { u } else { 1.0 - u },
                                _ => offset,
                            };
                            let tube_profile = if tube { super::tube_profile(kind, shape, u, road_width, lift) } else { None };
                            Section { center, right: chain.right(t), up: chain.up(t), half_width: chain.width(t) * 0.5, distance, profile: tube_profile, raise }
                        })
                        .collect();
                    (rails, sections)
                })
                .collect(),
        )
    }

    /// Cross-sections of every road of every forked run, `per` units apart:
    /// what the road strips draw there instead of the main road.
    pub(super) fn route_sections(&self, per: f32) -> Vec<RouteStrip> {
        let mut strips = Vec::new();
        for run in self.runs() {
            let Some(sections) = self.run_sections(&run, per) else { continue };
            let roads = roads_of(&run);
            strips.extend(sections.into_iter().zip(&roads).map(|((_, sections), &road)| RouteStrip { road, roads: roads.clone(), sections }));
        }
        strips
    }

    /// The cross-sections of a road laid as ground, `per` units apart.
    fn ground_sections(&self, index: usize, per: f32) -> Option<Vec<Section>> {
        let span = self.branch_span(index)?;
        let chain = self.route_chain_frames(&span, index).ok()?.into_iter().nth(1)?;
        let (t0, t1) = span.times;
        let length = self.branch_route.get(index)?.last()?.1;
        let steps = ((length / per.max(1.0)).ceil() as usize).max(2);
        Some(
            (0..=steps)
                .map(|i| {
                    let t = t0 + (t1 - t0) * i as f32 / steps as f32;
                    let distance = self.route_distance(index, t).unwrap_or(0.0);
                    let raise = self.branches[index].profiles.iter().find(|p| (p.from..=p.to).contains(&distance)).map(|p| (p.kind, p.strength(distance)));
                    Section { center: chain.translation(t), right: chain.right(t), up: chain.up(t), half_width: chain.width(t) * 0.5, distance, profile: None, raise }
                })
                .collect(),
        )
    }

    /// The cross-sections of every branch laid as ground.
    pub(super) fn ground_branch_sections(&self, per: f32) -> Vec<Vec<Section>> {
        self.ground.iter().filter_map(|g| self.ground_sections(g.branch, per)).collect()
    }

    /// Branch `index`'s own road: its curve times, and its frame over them.
    pub(super) fn branch_chain(&self, index: usize) -> Option<((f32, f32), SegmentChain)> {
        let span = self.branch_span(index)?;
        Some((span.times, self.route_chain_frames(&span, index).ok()?.into_iter().nth(1)?))
    }

    /// Route B of branch `index` (into [`Self::branch_sections`]) as the
    /// generator lays it: cross-sections from the fork to the merge, about
    /// 8 units apart, `distance` measured along route B from the fork.
    fn route_b_sections(&self, index: usize) -> Option<Vec<Section>> {
        if self.is_ground(index) {
            return self.ground_sections(index, super::SURFACE_STEP);
        }
        let mut sections: Vec<Section> = Vec::new();
        for run in &self.runs() {
            let Some(at) = roads_of(run).iter().position(|road| *road == Some(index)) else { continue };
            let routes = self.run_sections(run, super::SURFACE_STEP)?;
            let (_, run_sections) = routes.into_iter().nth(at)?;
            for mut s in run_sections {
                // Measured along the driven floor: a tube stage's frame is
                // its lifted axis, which would add its rise to the length.
                let floor = |s: &Section| s.surface(0.0).0;
                s.distance = match sections.last() {
                    None => 0.0,
                    Some(last) => {
                        let step = (0..3).map(|k| (floor(&s)[k] - floor(last)[k]).powi(2)).sum::<f32>().sqrt();
                        // Neighbouring runs share their boundary section.
                        if step < 1e-3 {
                            continue;
                        }
                        last.distance + step
                    }
                };
                sections.push(s);
            }
        }
        (!sections.is_empty()).then_some(sections)
    }

    /// [`Self::route_b_sections`] as road samples (`rim` = the two edges):
    /// the editor draws and picks route B from these.
    pub fn route_samples(&self, index: usize) -> Option<Vec<RoadSample>> {
        Some(SurfaceSampler { lap: 0.0, sections: self.route_b_sections(index)? }.road_samples())
    }

    /// Route B of branch `index` sampled for placing that branch's effects:
    /// distances run along route B from the fork to its length at the merge.
    pub fn route_sampler(&self, index: usize) -> Option<SurfaceSampler> {
        let sections = self.route_b_sections(index)?;
        Some(SurfaceSampler { lap: sections.last()?.distance, sections })
    }

    /// The lap distances that forks take up: each a stretch where at least
    /// one real road runs beside the lap's.
    fn junctions(&self) -> Vec<Vec<Run>> {
        let mut junctions: Vec<Vec<Run>> = Vec::new();
        for run in self.runs().into_iter().filter(|r| r.stage.forked()) {
            match junctions.last_mut() {
                // (One branch may end right where the next begins.)
                Some(last) if last.last().is_some_and(|before| before.nodes.end == run.nodes.start && before.stage.routes.iter().flatten().any(|r| run.stage.route(usize::from(r.branch)).is_some())) => last.push(run),
                _ => junctions.push(vec![run]),
            }
        }
        junctions
    }

    /// The barriers of the roads of junction `runs`: each railed edge, except
    /// where it lies on another of the roads (coincident routes overlap as
    /// they part; the rail is still there, raced b5, but a barrier drawn
    /// across the other road looks like a wall). Pieces `(road, drawn
    /// rails, sections)` in order, road 0 the lap's; neighbouring pieces
    /// share a section.
    fn junction_barriers(&self, runs: &[Run], per: f32) -> Option<Vec<(usize, Rails, Vec<Section>)>> {
        // Every road fork to merge, each section with that part's rails:
        // one pass over the whole junction, so a crossing that falls at a part
        // boundary is still found (and bisected) against the other road's
        // neighbouring part. Each section's place (run, step) is the same
        // moment on every road that is there.
        struct Road {
            road: Option<usize>,
            rails: Vec<Rails>,
            sections: Vec<Section>,
            at: Vec<(usize, usize)>,
        }
        let mut roads: Vec<Road> = Vec::new();
        for (k, run) in runs.iter().enumerate() {
            for (road, (rails, sections)) in roads_of(run).into_iter().zip(self.run_sections(run, per)?) {
                let own = roads.iter().position(|r| r.road == road).unwrap_or_else(|| {
                    roads.push(Road { road, rails: Vec::new(), sections: Vec::new(), at: Vec::new() });
                    roads.len() - 1
                });
                let own = &mut roads[own];
                // Neighbouring parts share their boundary section.
                let skip = usize::from(own.sections.last().zip(sections.first()).is_some_and(|(a, b)| {
                    (0..3).map(|k| (a.center[k] - b.center[k]).powi(2)).sum::<f32>() < 1e-6
                }));
                for (i, section) in sections.into_iter().enumerate().skip(skip) {
                    own.rails.push(rails);
                    own.sections.push(section);
                    own.at.push((k, i));
                }
            }
        }
        let mut pieces = Vec::new();
        let distance = |a: [f32; 3], b: [f32; 3]| (0..3).map(|k| (a[k] - b[k]).powi(2)).sum::<f32>().sqrt();
        for (x, own) in roads.iter().enumerate() {
            let (rails, sections) = (own.rails.as_slice(), &own.sections);
            // The inner side faces another road: where its centre lies
            // where the two are furthest apart.
            let others: Vec<(&Vec<Section>, f32)> = roads
                .iter()
                .enumerate()
                .filter(|(y, _)| *y != x)
                .filter_map(|(_, other)| {
                    let mut places = other.at.iter().zip(&other.sections).peekable();
                    let furthest = own
                        .at
                        .iter()
                        .zip(sections)
                        .filter_map(|(at, s)| {
                            while places.next_if(|(place, _)| *place < at).is_some() {}
                            let (_, o) = places.next_if(|(place, _)| *place == at)?;
                            Some((0..3).map(|k| (o.center[k] - s.center[k]) * s.right[k]).sum::<f32>())
                        })
                        .max_by(|a, b| a.abs().total_cmp(&b.abs()))?;
                    Some((&other.sections, furthest.signum()))
                })
                .collect();
            // A cross-section a fraction `f` from `a` to `b`.
            let between = |a: &Section, b: &Section, f: f32| -> Section {
                let mix = |u: [f32; 3], v: [f32; 3]| -> [f32; 3] { std::array::from_fn(|k| u[k] + (v[k] - u[k]) * f) };
                let unit = |v: [f32; 3]| -> [f32; 3] {
                    let n = v.iter().map(|c| c * c).sum::<f32>().sqrt().max(1e-9);
                    v.map(|c| c / n)
                };
                Section {
                    center: mix(a.center, b.center),
                    right: unit(mix(a.right, b.right)),
                    up: unit(mix(a.up, b.up)),
                    half_width: a.half_width + (b.half_width - a.half_width) * f,
                    distance: a.distance + (b.distance - a.distance) * f,
                    profile: None,
                    raise: None,
                }
            };
            // Only the inner edge is hidden, while its edge point lies on the
            // other road: across the nearest of that road's cross-sections,
            // and level with it. Both inner barriers then start where the
            // inner edges cross.
            let drawn = |section: &Section, rails: Rails| -> Rails {
                let on = |other: &Vec<Section>, side: f32| {
                    let p = section.edge(side, 0.0);
                    let offset = |o: &Section| -> [f32; 3] { std::array::from_fn(|k| p[k] - o.center[k]) };
                    let length = |d: [f32; 3]| d.iter().map(|v| v * v).sum::<f32>();
                    let Some(j) = (0..other.len()).min_by(|&a, &b| length(offset(&other[a])).total_cmp(&length(offset(&other[b])))) else { return false };
                    // The other road at the point's own place along it:
                    // between the nearest cross-section and a neighbour.
                    let mut o = other[j].clone();
                    for k in [j.wrapping_sub(1), j + 1] {
                        let Some(n) = other.get(k) else { continue };
                        let along: [f32; 3] = std::array::from_fn(|c| n.center[c] - other[j].center[c]);
                        let t = (0..3).map(|c| offset(&other[j])[c] * along[c]).sum::<f32>() / length(along).max(1e-9);
                        if t > 0.0 && t <= 1.0 {
                            o = between(&other[j], n, t);
                        }
                    }
                    let d = offset(&o);
                    let across = (0..3).map(|k| d[k] * o.right[k]).sum::<f32>();
                    let vertical = (0..3).map(|k| d[k] * o.up[k]).sum::<f32>();
                    // (Beside it, not past an end of it.)
                    let along = (length(d) - across * across - vertical * vertical).max(0.0).sqrt();
                    across.abs() <= o.half_width && vertical.abs() < LEVEL && along < 2.0 * per + 8.0
                };
                let on_other = |side: f32| others.iter().any(|&(other, inner)| side == inner && on(other, side));
                let left = rails.has(-1.0) && !on_other(-1.0);
                let right = rails.has(1.0) && !on_other(1.0);
                match (left, right) {
                    (true, true) => Rails::Both,
                    (true, false) => Rails::Left,
                    (false, true) => Rails::Right,
                    (false, false) => Rails::None,
                }
            };
            let Some(first) = sections.first() else { continue };
            let mut state = drawn(first, rails[0]);
            let mut piece = vec![first.clone()];
            for (i, pair) in sections.windows(2).enumerate() {
                let next = drawn(&pair[1], rails[i + 1]);
                if next != state {
                    // Where it changes: bisect between the two sections, so
                    // the pieces meet at the exact crossing (a change of
                    // part rails lands on the second section).
                    let (mut lo, mut hi) = (0.0f32, 1.0f32);
                    for _ in 0..24 {
                        let mid = (lo + hi) / 2.0;
                        if drawn(&between(&pair[0], &pair[1], mid), rails[i]) == state { lo = mid } else { hi = mid }
                    }
                    // A tube stage begins or ends exactly at the stage
                    // boundary, on the road there: a barrier must not climb
                    // onto the tube's frame (its axis is lifted and its
                    // width is the tube's; raced b14: near-vertical rails).
                    let crossing = match (pair[0].profile, pair[1].profile) {
                        (None, Some(_)) => pair[0].clone(),
                        (Some(tube), None) => Section {
                            center: std::array::from_fn(|k| pair[0].center[k] - tube.lift * pair[0].up[k]),
                            half_width: pair[1].half_width,
                            profile: None,
                            ..pair[0].clone()
                        },
                        _ => between(&pair[0], &pair[1], (lo + hi) / 2.0),
                    };
                    piece.push(crossing.clone());
                    pieces.push((x, state, std::mem::replace(&mut piece, vec![crossing])));
                    state = next;
                }
                piece.push(pair[1].clone());
            }
            pieces.push((x, state, piece));
        }
        // Where the inner barriers begin or end, the two roads' crossings
        // lie on the same spot in plan but at slightly different heights
        // (the routes roll apart): move both to their midpoint so the
        // barriers meet.
        let mut crossings: Vec<(usize, usize, [f32; 3])> = Vec::new();
        for k in 1..pieces.len() {
            let (p, q) = (&pieces[k - 1], &pieces[k]);
            if p.0 == q.0 && p.1 != q.1 {
                let side = if p.1.has(-1.0) != q.1.has(-1.0) { -1.0 } else { 1.0 };
                crossings.push((p.0, k, q.2[0].edge(side, 0.0)));
            }
        }
        let mut met = vec![false; crossings.len()];
        for i in 0..crossings.len() {
            let a = &crossings[i];
            let Some((j, b)) = crossings
                .iter()
                .enumerate()
                .filter(|(j, c)| c.0 > a.0 && !met[*j] && !met[i])
                .min_by(|u, v| distance(u.1.2, a.2).total_cmp(&distance(v.1.2, a.2)))
                .filter(|(_, b)| distance(b.2, a.2) < 10.0)
            else {
                continue;
            };
            (met[i], met[j]) = (true, true);
            let middle: [f32; 3] = std::array::from_fn(|k| (a.2[k] + b.2[k]) / 2.0);
            for &(_, k, point) in [a, b] {
                let shift: [f32; 3] = std::array::from_fn(|c| middle[c] - point[c]);
                let (before, after) = pieces.split_at_mut(k);
                for section in [before[k - 1].2.last_mut(), after[0].2.first_mut()].into_iter().flatten() {
                    for (value, delta) in section.center.iter_mut().zip(shift) {
                        *value += delta;
                    }
                }
            }
        }
        Some(pieces)
    }

    /// Every junction's barrier pieces (see [`GeneratedTrack::junction_barriers`]).
    pub(super) fn route_barrier_sections(&self, per: f32) -> Vec<(Rails, Vec<Section>)> {
        self.junctions()
            .iter()
            .filter_map(|runs| self.junction_barriers(runs, per))
            .flatten()
            .filter(|piece| piece.2.len() >= 2)
            .map(|(_, rails, sections)| (rails, sections))
            .collect()
    }
}

/// Which of `branches` are laid as solid ground: those the author wants
/// so, and those that find
/// [`ROADS_BESIDE`] others beside the lap's road already, in the order of
/// their forks; those with tubes of their own (ground has none) come first.
pub fn laid_as_ground(branches: &[&Branch]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..branches.len()).collect();
    order.sort_by(|&a, &b| branches[a].sections.is_empty().cmp(&branches[b].sections.is_empty()).then(branches[a].from.total_cmp(&branches[b].from)));
    let mut real: Vec<&Branch> = Vec::new();
    let mut ground = Vec::new();
    for i in order {
        let branch = branches[i];
        let full = branch.ground || std::iter::once(branch.from)
            .chain(real.iter().map(|b| b.from).filter(|from| (branch.from..branch.to).contains(from)))
            .any(|at| real.iter().filter(|b| (b.from..b.to).contains(&at)).count() >= ROADS_BESIDE);
        if full { ground.push(i) } else { real.push(branch) }
    }
    ground.sort_unstable();
    ground
}

/// Whose roads a forked run's are, in the order of its records: the lap's
/// (`None`), then the branches'.
fn roads_of(run: &Run) -> Vec<Option<usize>> {
    std::iter::once(None).chain(run.stage.routes.iter().flatten().map(|r| Some(usize::from(r.branch)))).collect()
}

/// The rails road `own` may keep over curve times `from..to` with road
/// `other` (over `span`) about: none on a side where the other's surface
/// lies level with it beyond that edge, its tracker up to `lag` off.
fn clear_sides(own: &SegmentChain, other: &SegmentChain, (from, to): (f32, f32), span: (f32, f32), lag: f32) -> Rails {
    let (mut left, mut right_side) = (true, true);
    let steps = 128;
    for i in 0..=steps {
        let t = from + (to - from) * i as f32 / steps as f32;
        let (centre, right, up, half) = (own.translation(t), own.right(t), own.up(t), own.width(t) / 2.0);
        for j in -4..=4 {
            let other_t = (t + lag * j as f32 / 4.0).clamp(span.0, span.1);
            let (oc, or, ow) = (other.translation(other_t), other.right(other_t), other.width(other_t) / 2.0);
            for across in [-1.0f32, -0.5, 0.0, 0.5, 1.0] {
                let p: [f32; 3] = std::array::from_fn(|k| oc[k] + or[k] * ow * across);
                let d: [f32; 3] = std::array::from_fn(|k| p[k] - centre[k]);
                let lateral = (0..3).map(|k| d[k] * right[k]).sum::<f32>();
                let vertical = (0..3).map(|k| d[k] * up[k]).sum::<f32>();
                if vertical.abs() < LEVEL {
                    left &= lateral >= -half;
                    right_side &= lateral <= half;
                }
            }
        }
    }
    match (left, right_side) {
        (true, true) => Rails::Both,
        (true, false) => Rails::Left,
        (false, true) => Rails::Right,
        (false, false) => Rails::None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_coincident_route_hides_only_the_barrier_that_lies_on_the_other_road() {
        let layout: crate::layout::Layout = serde_json::from_str(include_str!("../../../../examples/layouts/demo-branches.json")).unwrap();
        let track = layout.track().unwrap();
        assert_eq!(track.branch_sections().len(), 2);
        for k in 0..track.branch_sections().len() {
            let pieces = track.junction_barriers(&track.junctions()[k], 16.0).expect("a branch");
            // Per route (A then B), its pieces in order.
            for route in [0usize, 1] {
                let mine: Vec<&(usize, Rails, Vec<Section>)> = pieces.iter().filter(|p| p.0 == route).collect();
                assert!(mine[0].1 != Rails::Both, "route {route} at the meet: the inner barrier lies on the other road, {:?}", mine.iter().map(|p| p.1).collect::<Vec<_>>());
                assert!(mine.last().unwrap().1 != Rails::Both, "route {route} at the merge, too");
                assert!(mine.iter().all(|p| p.1 != Rails::None), "outer barrier everywhere");
            }
        }
    }

    /// The example lap with a branch per `(from, to, side)`, each `side`
    /// units to the right of the lap road at its middle.
    fn beside(roads: &[(f32, f32, f32)]) -> crate::layout::Layout {
        let mut layout: crate::layout::Layout = serde_json::from_str(include_str!("../../../../examples/layouts/demo-branches.json")).unwrap();
        layout.branches.clear();
        let lap = layout.track().unwrap();
        for &(from, to, side) in roads {
            let points = [0.3f32, 0.5, 0.7]
                .map(|f| {
                    let frame = lap.surface_frame(from + (to - from) * f, 0.0).unwrap();
                    let right: [f32; 3] = std::array::from_fn(|k| frame.forward[(k + 1) % 3] * frame.up[(k + 2) % 3] - frame.forward[(k + 2) % 3] * frame.up[(k + 1) % 3]);
                    let p: [f32; 3] = std::array::from_fn(|k| frame.position[k] + right[k] * side);
                    RoutePoint { x: p[0], y: p[1], z: p[2], bank: 0.0, width: None }
                })
                .to_vec();
            let branch = serde_json::from_value(serde_json::json!({ "from": from, "to": to, "points": points })).unwrap();
            layout.branches.push(branch);
        }
        layout
    }

    fn selector(s: &gx_formats::coli_layout::GeneratedSegment) -> u32 {
        u32::from_be_bytes(s.fields[0x4c..0x50].try_into().unwrap())
    }

    #[test]
    fn three_roads_run_side_by_side_as_on_trident() {
        let layout = beside(&[(800.0, 2100.0, 130.0), (1000.0, 1900.0, -130.0)]);
        let track = layout.track().unwrap();
        let graph = track.to_graph();
        assert_eq!(graph.routes.iter().map(Vec::len).max(), Some(3));
        assert_eq!(graph.extra_checkpoints.iter().map(Vec::len).max(), Some(3));
        for (chain, routes) in graph.routes.iter().enumerate() {
            assert_eq!(routes.iter().map(|r| selector(&r[0])).collect::<Vec<_>>(), (1..=routes.len() as u32).collect::<Vec<_>>());
            for (node, _) in graph.node_chains.iter().enumerate().filter(|(_, c)| usize::from(**c) == chain) {
                assert_eq!(graph.extra_checkpoints[node].len(), routes.len(), "node {node}: a record per road");
            }
        }
        // Each road goes through its own points, and is drawn.
        let drawn: Vec<[f32; 8]> = track.road_strips(800).into_iter().flatten().collect();
        for (k, branch) in layout.branches.iter().enumerate() {
            let samples = track.route_samples(k).unwrap();
            for p in &branch.points {
                let far = |c: [f32; 3]| ((c[0] - p.x).powi(2) + (c[1] - p.y).powi(2) + (c[2] - p.z).powi(2)).sqrt();
                assert!(samples.iter().map(|s| far(s.centre)).fold(f32::MAX, f32::min) < 6.0, "road {k}");
                assert!(drawn.iter().map(|v| far([v[0], v[1], v[2]])).fold(f32::MAX, f32::min) < 40.0, "road {k} drawn");
            }
        }
        assert!(track.ground_polygons().is_empty(), "all three are real roads");
    }

    #[test]
    fn a_barrier_never_stands_on_another_of_three_roads() {
        let track = beside(&[(800.0, 2100.0, 130.0), (1000.0, 1900.0, -130.0)]).track().unwrap();
        let roads: Vec<Vec<RoadSample>> = vec![track.road_samples(), track.route_samples(0).unwrap(), track.route_samples(1).unwrap()];
        let mut seen = 0;
        for (rails, sections) in track.route_barrier_sections(8.0) {
            for s in &sections[1..sections.len() - 1] {
                for side in [-1.0f32, 1.0].into_iter().filter(|s| rails.has(*s)) {
                    let p = s.edge(side, 0.0);
                    for road in &roads {
                        let near = road.iter().min_by(|a, b| {
                            let far = |c: &RoadSample| (0..3).map(|k| (c.centre[k] - p[k]).powi(2)).sum::<f32>();
                            far(a).total_cmp(&far(b))
                        }).unwrap();
                        let off = (0..3).map(|k| (near.centre[k] - p[k]).powi(2)).sum::<f32>().sqrt();
                        assert!(off > near.half_width - 3.0, "a barrier {off} from the middle of a road {} wide, at {:.0}", 2.0 * near.half_width, s.distance);
                    }
                    seen += 1;
                }
            }
        }
        assert!(seen > 100, "{seen}");
    }

    #[test]
    fn a_fourth_and_fifth_road_beside_the_others_are_solid_ground() {
        let sides = [130.0, -130.0, 260.0, -260.0];
        let layout = beside(&sides.map(|side| (800.0, 2100.0, side)));
        let track = layout.track().unwrap();
        assert_eq!(track.to_graph().routes.iter().map(Vec::len).max(), Some(4), "the game follows three roads at one place, and the piece to hover over");
        assert_eq!((0..4).map(|k| track.is_ground(k)).collect::<Vec<_>>(), [false, false, true, true]);
        let ground = track.ground_polygons();
        assert!(ground.iter().all(|p| p.layer == gx_formats::coli_layout::SURFACE_GROUND));
        let (polygons, drawn): (Vec<_>, Vec<[f32; 8]>) = (track.surface_polygons(&Default::default()).unwrap(), track.road_strips(800).into_iter().flatten().collect());
        assert_eq!(polygons, ground, "they are built with the pads");
        for branch in &layout.branches[2..] {
            for p in &branch.points {
                // Driven side up, under the point.
                let under = ground.iter().filter(|q| {
                    let n = q.vertices.len();
                    (0..n).all(|i| {
                        let (a, b) = (q.vertices[i], q.vertices[(i + 1) % n]);
                        (b[0] - a[0]) * (p.z - a[2]) - (b[2] - a[2]) * (p.x - a[0]) <= 0.05
                    })
                }).count();
                assert!(under >= 1, "no ground at ({}, {})", p.x, p.z);
                assert!(drawn.iter().any(|v| (v[0] - p.x).hypot(v[2] - p.z) < 40.0), "not drawn at ({}, {})", p.x, p.z);
            }
        }
        // The real roads' rails are open towards them: a rail holds a machine
        // however far beyond its edge it is.
        let open = track.runs().iter().filter(|r| r.stage.routes[1].is_some()).all(|r| r.stage.rails == Rails::None);
        assert!(open, "the lap road lies between two of them");
    }

    #[test]
    fn a_lap_has_any_number_of_branches() {
        let roads: Vec<(f32, f32, f32)> = (0..9).map(|k| (200.0 + 450.0 * k as f32, 620.0 + 450.0 * k as f32, 110.0)).collect();
        let layout = beside(&roads);
        let track = layout.track().unwrap();
        assert_eq!(track.branch_sections().len(), 9);
        assert!((0..9).all(|k| !track.is_ground(k)));
    }

    #[test]
    fn the_lap_road_keeps_its_own_rails_profiles_and_tubes_beside_a_branch() {
        use crate::generate::{ProfileKind, ProfileSection, RailSection, Shape, ShapeSection, StageKind};
        let mut layout = beside(&[(800.0, 2300.0, 150.0)]);
        layout.rails.push(RailSection { from: 700.0, to: 1000.0, rails: Rails::Left, hidden: false });
        layout.profiles.push(ProfileSection { from: 1100.0, to: 1400.0, height: 8.0, blend: 60.0, kind: ProfileKind::Hump, ..serde_json::from_str(r#"{"from":0,"to":1,"height":1}"#).unwrap() });
        layout.sections.push(serde_json::from_str::<ShapeSection>(r#"{"from":1600,"to":1800,"transition":60,"shape":{"kind":"pipe","radius":40}}"#).unwrap_or(ShapeSection { from: 1600.0, to: 1800.0, transition: 60.0, shape: Shape::Pipe { radius: 40.0 }, hidden: false, sizes: Vec::new() }));
        let track = layout.track().unwrap();
        let runs: Vec<Run> = track.runs().into_iter().filter(|r| r.stage.routes[0].is_some()).collect();
        let leaf = |r: &Run| {
            let routes = track.route_chains_for(r).unwrap();
            (routes[0].leaf_flags, routes[1].leaf_flags)
        };
        assert!(runs.iter().any(|r| r.stage.rails == Rails::Left && leaf(r) == (0x0200_0400, 0x0200_0c00)));
        assert!(runs.iter().any(|r| r.stage.profile.is_some() && leaf(r).0 == crate::generate::PROFILE_FLAGS));
        assert!(runs.iter().any(|r| r.stage.kind == StageKind::Tube && leaf(r) == (crate::generate::PIPE_FLAGS, 0x0200_0c00)));
        // Where the two roads still lie on each other a tube cannot be.
        layout.sections[0].from = 900.0;
        layout.sections[0].to = 1050.0;
        layout.profiles.clear();
        assert!(layout.track().is_err());
    }

    #[test]
    fn overlapping_routes_stay_in_one_plane() {
        let layout: crate::layout::Layout = serde_json::from_str(include_str!("../../../../examples/layouts/demo-branches.json")).unwrap();
        let track = layout.track().unwrap();
        let mut checked = 0;
        for run in track.runs().into_iter().filter(|r| r.stage.forked()) {
            let routes = track.run_sections(&run, 4.0).unwrap();
            for (a, b) in routes[0].1.iter().zip(&routes[1].1) {
                let d: [f32; 3] = std::array::from_fn(|k| b.center[k] - a.center[k]);
                let across = (0..3).map(|k| d[k] * a.right[k]).sum::<f32>().abs();
                if across >= a.half_width + b.half_width {
                    continue;
                }
                // Overlapping: B's surface is A's plane (no step, no tilt).
                let height = (0..3).map(|k| d[k] * a.up[k]).sum::<f32>();
                let tilt = (0..3).map(|k| a.up[k] * b.up[k]).sum::<f32>();
                assert!(height.abs() < 0.05, "branch {:?} part {}: B {height:.3} above A", run.stage.routes[0].map(|b| b.branch), run.stage.routes[0].unwrap().part);
                assert!(tilt > 0.99999, "branch {:?} part {}: B tilted {:.4}°", run.stage.routes[0].map(|b| b.branch), run.stage.routes[0].unwrap().part, tilt.clamp(-1.0, 1.0).acos().to_degrees());
                checked += 1;
            }
        }
        assert!(checked > 20, "{checked}");
    }

    #[test]
    fn a_branchs_rail_stretches_take_rails_off_route_b_where_the_roads_are_apart() {
        use crate::generate::RailSection;
        let mut layout: crate::layout::Layout = serde_json::from_str(include_str!("../../../../examples/layouts/demo-branches.json")).unwrap();
        let plain = layout.track().unwrap();
        let length = plain.route_samples(0).unwrap().last().unwrap().distance;
        assert!(plain.runs().iter().all(|r| r.stage.routes.iter().flatten().all(|b| b.rails == Rails::Both)));
        let flags = |track: &GeneratedTrack| -> Vec<(u32, u32)> {
            track.runs().iter().filter(|r| r.stage.route(0).is_some()).map(|r| {
                let routes = track.route_chains_for(r).unwrap();
                (routes[0].leaf_flags, routes[1].leaf_flags)
            }).collect()
        };
        assert!(flags(&plain).iter().all(|f| *f == (0x0200_0c00, 0x0200_0c00)));
        // The middle third of route B without its right rail.
        let (from, to) = (length / 3.0, 2.0 * length / 3.0);
        layout.branches[0].rails.push(RailSection { from, to, rails: Rails::Left, hidden: false });
        let track = layout.track().unwrap();
        let runs: Vec<_> = track.runs().into_iter().filter(|r| r.stage.route(0).is_some()).collect();
        let cut: Vec<_> = runs.iter().filter(|r| r.stage.routes.iter().flatten().any(|b| b.rails == Rails::Left)).collect();
        assert_eq!(cut.len(), 1, "one run of nodes without the right rail");
        assert_eq!(cut[0].stage.routes[0].unwrap().part, 1);
        // The cut starts and ends within a node of where it was asked.
        let d0 = track.route_distance(0, cut[0].times.0).unwrap();
        let d1 = track.route_distance(0, cut[0].times.1).unwrap();
        assert!((d0 - from).abs() < 60.0 && (d1 - to).abs() < 60.0, "{d0}..{d1} for {from}..{to}");
        // Route A keeps both rails everywhere; route B loses its right rail there only.
        let all = flags(&track);
        assert!(all.iter().all(|f| f.0 == 0x0200_0c00));
        assert_eq!(all.iter().filter(|f| f.1 == 0x0200_0400).count(), 1);
        assert_eq!(all.iter().filter(|f| f.1 == 0x0200_0c00).count(), all.len() - 1);
        // The stretch lies inside the part where the roads are apart.
        let (a, b) = track.route_apart(0).unwrap();
        assert!(0.0 < a && a <= d0 && d1 <= b && b < length, "{a}..{b} holds {d0}..{d1} of {length}");
        assert_eq!(track.route_apart(9), None);
        // The route table ends at route B's length, and the drawn barriers follow.
        assert!((track.route_distance(0, f32::MAX).unwrap() - length).abs() < 2.0);
        let pieces = track.junction_barriers(&track.junctions()[0], 16.0).unwrap();
        assert!(pieces.iter().any(|(route, rails, _)| *route == 1 && *rails == Rails::Left));
        assert!(pieces.iter().all(|(route, rails, _)| *route == 1 || *rails != Rails::Left), "route A's barriers are whole");
        // Hidden stretches are left off; bad ones are refused.
        let mut hidden = layout.clone();
        hidden.branches[0].rails[0].hidden = true;
        assert!(hidden.active().track().unwrap().runs().iter().all(|r| r.stage.routes.iter().flatten().all(|b| b.rails == Rails::Both)));
        let mut short = layout.clone();
        short.branches[0].rails[0].to = from + 20.0;
        assert!(short.track().is_err());
        let mut past = layout.clone();
        past.branches[0].rails[0].to = length + 200.0;
        assert!(past.track().is_err());
        let mut overlapping = layout.clone();
        overlapping.branches[0].rails.push(RailSection { from: from + 50.0, to: to + 50.0, rails: Rails::None, hidden: false });
        assert!(overlapping.track().is_err());
        // At the very start the roads overlap: a stretch there has no node to change.
        let mut early = layout.clone();
        early.branches[0].rails[0] = RailSection { from: 0.0, to: 100.0, rails: Rails::None, hidden: false };
        assert!(early.track().is_err());
        assert!(!serde_json::to_string(&plain.branch_sections()[0]).unwrap().contains("rails"));
    }

    #[test]
    fn a_branchs_gap_leaves_a_sliver_of_route_b_without_rails() {
        use crate::generate::{GAP_WIDTH, GapSection};
        let mut layout: crate::layout::Layout = serde_json::from_str(include_str!("../../../../examples/layouts/demo-branches.json")).unwrap();
        let plain = layout.track().unwrap();
        let length = plain.route_samples(0).unwrap().last().unwrap().distance;
        let (from, to) = (length / 3.0, 2.0 * length / 3.0);
        layout.branches[0].gaps.push(GapSection { from, to });
        let track = layout.track().unwrap();
        // The nodes in the gap lose route B's rails; route A keeps its own.
        let runs: Vec<_> = track.runs().into_iter().filter(|r| r.stage.route(0).is_some()).collect();
        let bare: Vec<_> = runs.iter().filter(|r| r.stage.routes.iter().flatten().any(|b| b.rails == Rails::None)).collect();
        assert_eq!(bare.len(), 1);
        let routes = track.route_chains_for(bare[0]).unwrap();
        assert_eq!((routes[0].leaf_flags, routes[1].leaf_flags), (0x0200_0c00, 0x0200_0000));
        // Route B is a sliver across the gap and whole either side of it.
        let samples = track.route_samples(0).unwrap();
        let whole = plain.route_samples(0).unwrap();
        let width_at = |samples: &[RoadSample], d: f32| 2.0 * samples.iter().min_by(|a, b| (a.distance - d).abs().total_cmp(&(b.distance - d).abs())).unwrap().half_width;
        assert!((width_at(&samples, (from + to) / 2.0) - GAP_WIDTH).abs() < 0.01);
        for d in [from - 10.0, to + 10.0, 20.0, length - 20.0] {
            assert!((width_at(&samples, d) - width_at(&whole, d)).abs() < 0.01, "at {d}");
        }
        assert!((samples.last().unwrap().distance - length).abs() < 1.0, "the gap does not change route B's length");
        // Route A is as it was, and no road is drawn in the gap.
        let frames = track.route_frames(bare[0]).unwrap();
        let mid = (bare[0].times.0 + bare[0].times.1) / 2.0;
        assert!((frames[0].0.width(mid) - plain.chain.width(mid)).abs() < 0.01);
        let drawn = |track: &GeneratedTrack| track.road_strips(400).iter().map(|s| s.len()).sum::<usize>();
        assert!(drawn(&track) < drawn(&plain));
        // With jump plates asked for, one lies on route B before the gap.
        layout.jump_at_ends = true;
        let (raced, notes) = layout.drivable().unwrap();
        let plate = raced.branches[0].effects.surfaces.last().expect("a plate");
        assert!(plate.to == from - 5.0 && plate.layer == gx_formats::coli_layout::SURFACE_JUMP, "{plate:?}");
        assert!(notes.iter().any(|n| n.contains("branch roads")), "{notes:?}");
        raced.track().unwrap();
        // Refused: too short, where the roads overlap, across a rail stretch.
        let with = |gap: GapSection, rails: Option<(f32, f32)>| {
            let mut other = layout.clone();
            other.branches[0].gaps = vec![gap];
            other.branches[0].rails.extend(rails.map(|(from, to)| crate::generate::RailSection { from, to, rails: Rails::Left, hidden: false }));
            other.track().is_err()
        };
        assert!(with(GapSection { from, to: from + 40.0 }, None));
        assert!(with(GapSection { from: 0.0, to: 150.0 }, None));
        assert!(with(GapSection { from, to }, Some((from + 50.0, to + 150.0))));
        assert!(!with(GapSection { from, to }, None));
        assert!(!serde_json::to_string(&plain.branch_sections()[0]).unwrap().contains("gaps"));
    }

    #[test]
    fn a_branchs_profile_raises_route_b_like_retail_course_17() {
        use crate::generate::{PROFILE_FLAGS, ProfileKind, ProfileSection};
        let mut layout: crate::layout::Layout = serde_json::from_str(include_str!("../../../../examples/layouts/demo-branches.json")).unwrap();
        let plain = layout.track().unwrap();
        let length = plain.route_samples(0).unwrap().last().unwrap().distance;
        let (from, to) = (length / 3.0, 2.0 * length / 3.0);
        layout.branches[0].profiles.push(ProfileSection { from, to, kind: ProfileKind::Bowl, height: 25.0, blend: 60.0, hidden: false });
        let track = layout.track().unwrap();
        let runs: Vec<_> = track.runs().into_iter().filter(|r| r.stage.routes.iter().flatten().any(|b| b.profile.is_some())).collect();
        assert_eq!(runs.len(), 1);
        let routes = track.route_chains_for(&runs[0]).unwrap();
        // Route A is untouched; route B emits route (width, strength) > profile leaf.
        assert!(routes[0].profile.is_none() && routes[0].leaf_flags == 0x0200_0c00);
        let (route, leaf) = routes[1].profile.as_ref().expect("a profiled route B");
        assert_eq!(routes[1].leaf_flags, PROFILE_FLAGS);
        assert_eq!(routes[1].tail, Some(3.0));
        let (t0, t1) = runs[0].times;
        let mid = (t0 + t1) / 2.0;
        assert_eq!(route.channels[0].evaluate(mid, 0.0), 50.0, "the route carries the width");
        let strength = &route.channels[1];
        assert_eq!((strength.evaluate(t0, 9.0), strength.evaluate(t1, 9.0)), (0.0, 0.0), "flat where it meets plain road");
        assert!((strength.evaluate(mid, 0.0) - 25.0).abs() < 0.01);
        assert_eq!(leaf.channels[6].keys.iter().map(|k| (k.time, k.value)).collect::<Vec<_>>(), [(0.0, -0.5), (1000.0, 0.5)]);
        assert_eq!(leaf.channels[7], ProfileKind::Bowl.channel());
        // The checkpoints still compile from the plain frame.
        assert_eq!(routes[1].leaf.channels[0].evaluate(mid, 0.0), 50.0);
        assert_eq!(track.to_graph().checkpoints, plain.to_graph().checkpoints, "records do not move");
        // Drawn and sampled raised: the bowl's edges stand above its middle.
        let samples = track.route_samples(0).unwrap();
        let s = samples.iter().min_by(|a, b| (a.distance - length / 2.0).abs().total_cmp(&(b.distance - length / 2.0).abs())).unwrap();
        let flat = plain.route_samples(0).unwrap();
        let f = flat.iter().min_by(|a, b| (a.distance - length / 2.0).abs().total_cmp(&(b.distance - length / 2.0).abs())).unwrap();
        let rise = |a: [f32; 3], b: [f32; 3]| (0..3).map(|k| (a[k] - b[k]).powi(2)).sum::<f32>().sqrt();
        assert!((rise(s.rim[0], f.rim[0]) - 25.0).abs() < 8.0 && (rise(s.rim[1], f.rim[1]) - 25.0).abs() < 8.0, "edges up 25: {} {} (d {} vs {})", rise(s.rim[0], f.rim[0]), rise(s.rim[1], f.rim[1]), s.distance, f.distance);
        assert!(rise(s.centre, f.centre) < 8.0, "middle flat (the two samplings are up to a step apart along the road)");
        assert!(track.road_strips(356).len() > plain.road_strips(356).len(), "the profiled stretch is drawn in columns");
        // Rails compose with it; hidden and bad stretches behave like rails'.
        let mut railed = layout.clone();
        railed.branches[0].rails.push(crate::generate::RailSection { from, to, rails: Rails::None, hidden: false });
        let railed = railed.track().unwrap();
        let run = railed.runs().into_iter().find(|r| r.stage.routes.iter().flatten().any(|b| b.profile.is_some())).unwrap();
        assert_eq!(railed.route_chains_for(&run).unwrap()[1].leaf_flags, 0x0020_0000);
        let mut hidden = layout.clone();
        hidden.branches[0].profiles[0].hidden = true;
        assert!(hidden.active().track().unwrap().runs().iter().all(|r| r.stage.routes.iter().flatten().all(|b| b.profile.is_none())));
        let mut tall = layout.clone();
        tall.branches[0].profiles[0].height = 251.0;
        assert!(tall.track().is_err());
        let mut halves = layout.clone();
        halves.branches[0].style = BranchStyle::Halves;
        assert!(halves.track().is_err());
    }

    /// `layout` with branch 0's first section a tunnel about `middle`.
    fn tunnel_layout(layout: &crate::layout::Layout, middle: f32) -> crate::layout::Layout {
        use crate::generate::{Shape, ShapeSection};
        let mut tunnel = layout.clone();
        tunnel.branches[0].sections[0] = ShapeSection { from: middle - 150.0, to: middle + 150.0, shape: Shape::Tunnel { radius: 30.0, flat: 40.0 }, transition: 150.0, hidden: false, sizes: Vec::new() };
        tunnel
    }

    #[test]
    fn a_branchs_tube_sections_put_route_b_in_a_pipe_or_tunnel() {
        use crate::generate::{HALF_PIPE_FLAGS, PIPE_FLAGS, Shape, ShapeSection, StageKind};
        let mut layout: crate::layout::Layout = serde_json::from_str(include_str!("../../../../examples/layouts/demo-branches.json")).unwrap();
        let plain = layout.track().unwrap();
        let length = plain.route_samples(0).unwrap().last().unwrap().distance;
        let (a, b) = plain.route_apart(0).unwrap();
        let middle = (a + b) / 2.0;
        assert!(b - a > 900.0, "room for a pipe with ramps: {a}..{b} of {length}");
        // A pipe, 200 long, with 100-unit half-pipe stages at both ends.
        layout.branches[0].sections.push(ShapeSection { from: middle - 100.0, to: middle + 100.0, shape: Shape::Pipe { radius: 40.0 }, transition: 100.0, hidden: false, sizes: Vec::new() });
        let track = layout.track().unwrap();
        let runs: Vec<_> = track.runs().into_iter().filter(|r| r.stage.routes.iter().flatten().any(|b| b.kind != StageKind::Road)).collect();
        let kinds: Vec<StageKind> = runs.iter().map(|r| r.stage.routes[0].unwrap().kind).collect();
        assert_eq!(
            kinds,
            [
                StageKind::Trough { entering: true },
                StageKind::Close { entering: true },
                StageKind::Tube,
                StageKind::Close { entering: false },
                StageKind::Trough { entering: false }
            ]
        );
        let chains: Vec<_> = runs.iter().map(|r| track.route_chains_for(r).unwrap()).collect();
        // Route A stays road; route B: half-pipe leaves with a child, then the pipe.
        assert!(chains.iter().all(|c| c[0].leaf_flags == 0x0200_0c00 && c[0].child.is_none()));
        assert_eq!(chains.iter().map(|c| c[1].leaf_flags).collect::<Vec<_>>(), [HALF_PIPE_FLAGS, HALF_PIPE_FLAGS, PIPE_FLAGS, HALF_PIPE_FLAGS, HALF_PIPE_FLAGS]);
        assert_eq!(chains.iter().map(|c| c[1].child.is_some()).collect::<Vec<_>>(), [true, true, false, true, true]);
        assert_eq!(chains[2][1].leaf.statics[..3], [80.0, 80.0, 1.0]);
        assert_eq!(chains[2][1].leaf.statics[7], 40.0, "the axis is raised by r: the floor is route B's curve");
        // The trough starts as the flat road and ends 80 wide and deep.
        let (t0, t1) = runs[0].times;
        let trough = &chains[0][1].leaf;
        assert_eq!((trough.channels[0].evaluate(t0, 0.0), trough.channels[1].evaluate(t0, 9.0)), (50.0, 0.0));
        assert_eq!((trough.channels[0].evaluate(t1, 0.0), trough.channels[1].evaluate(t1, 0.0)), (80.0, 80.0));
        // The graph holds the extra segments, each with route B's selector.
        let graph = track.to_graph();
        let child = graph.routes.iter().flatten().flatten().filter(|s| u32::from_be_bytes(s.fields[0..4].try_into().unwrap()) == 2).count();
        assert_eq!(child, 4, "four half-pipe children");
        // Drawn as walls, not road: no barriers there, 16 wall strips per stage.
        assert!(track.tube_strips(356).len() >= 5 * 16 && plain.tube_strips(356).is_empty());
        let samples = track.route_samples(0).unwrap();
        let in_pipe = samples.iter().min_by(|x, y| (x.distance - middle).abs().total_cmp(&(y.distance - middle).abs())).unwrap();
        assert_eq!(in_pipe.rim.len(), 17, "a ring of wall points for picking");
        let flat = plain.route_samples(0).unwrap();
        let on_road = flat.iter().min_by(|x, y| (x.distance - middle).abs().total_cmp(&(y.distance - middle).abs())).unwrap();
        let gap = |p: [f32; 3], q: [f32; 3]| (0..3).map(|k| (p[k] - q[k]).powi(2)).sum::<f32>().sqrt();
        assert!(gap(in_pipe.centre, on_road.centre) < 10.0, "the pipe's floor is where the road was: {}", gap(in_pipe.centre, on_road.centre));
        let near = |strips: Vec<Vec<[f32; 8]>>| strips.iter().flatten().filter(|v| gap([v[0], v[1], v[2]], in_pipe.centre) < 30.0).count();
        assert!(near(plain.road_strips(356)) > 0 && near(track.road_strips(356)) == 0, "no flat road is drawn inside the pipe");
        assert!(near(track.tube_strips(356)) > 0);
        // Barriers stop at the stage boundaries, on the road: none on a
        // tube section, and none stepping up onto a tube's lifted frame.
        for layout_with in [&layout, &tunnel_layout(&layout, middle)] {
            let track = layout_with.track().unwrap();
            let pieces = track.junction_barriers(&track.junctions()[0], 16.0).unwrap();
            for (_, rails, sections) in pieces.iter().filter(|p| p.1 != Rails::None) {
                assert!(sections.iter().all(|s| s.profile.is_none()), "{rails:?} barrier on a tube section");
                for pair in sections.windows(2) {
                    let rise = (0..3).map(|k| (pair[1].center[k] - pair[0].center[k]) * pair[0].up[k]).sum::<f32>().abs();
                    let along = gap(pair[1].center, pair[0].center);
                    assert!(rise < 4.0 && along < 80.0, "a barrier steps {rise} up over {along}");
                    assert!((pair[1].half_width - pair[0].half_width).abs() < 2.0, "a barrier jumps sideways");
                }
            }
        }
        let top = in_pipe.rim[0];
        assert!((gap(top, in_pipe.centre) - 80.0).abs() < 1.0, "the arc's ends meet at the top, a diameter above the floor");
        // A tunnel is one stage with a lifted axis and no ramps.
        let tunnel = tunnel_layout(&layout, middle).track().unwrap();
        let runs: Vec<_> = tunnel.runs().into_iter().filter(|r| r.stage.routes.iter().flatten().any(|b| b.kind != StageKind::Road)).collect();
        assert_eq!(runs.len(), 1);
        // It sits on route B's own line: drawn and compiled on the axis,
        // as wide as the capsule (2r + 2·flat), not moved by the flat.
        let tunnel_samples = tunnel.route_samples(0).unwrap();
        let in_tunnel = tunnel_samples.iter().min_by(|x, y| (x.distance - middle).abs().total_cmp(&(y.distance - middle).abs())).unwrap();
        assert!(gap(in_tunnel.centre, on_road.centre) < 10.0, "the tunnel floor is {} from route B's line", gap(in_tunnel.centre, on_road.centre));
        let (chain, _) = &tunnel.route_frames(&runs[0]).unwrap()[1];
        assert!(chain.is_tunnel());
        let mid_t = (runs[0].times.0 + runs[0].times.1) / 2.0;
        assert!((chain.width(mid_t) - 140.0).abs() < 0.01);
        let graph = tunnel.to_graph();
        let plain_graph = plain.to_graph();
        let node = runs[0].nodes.start + 1;
        let x = |record: &[u8; 0x50], at: usize| f32::from_bits(u32::from_be_bytes(record[at..at + 4].try_into().unwrap()));
        // Record 2 is route B's: its start position stays where the road's was.
        let (a, b) = (&graph.extra_checkpoints[node][1], &plain_graph.extra_checkpoints[node][1]);
        let moved = (0..3).map(|k| (x(a, 0x18 + 4 * k) - x(b, 0x18 + 4 * k)).powi(2)).sum::<f32>().sqrt();
        assert!((moved - 30.0).abs() < 1.0, "the record moves up to the axis (r 30), not sideways: {moved}");
        let b = &tunnel.route_chains_for(&runs[0]).unwrap()[1];
        assert_eq!((b.leaf_flags, b.lift.as_ref().map(|l| l.statics[7]), b.leaf.statics[6]), (crate::curve::TUNNEL_FLAGS, Some(30.0), 40.0));
        // Refused: off the apart part, over a rail stretch, hidden ones left out.
        let mut early = layout.clone();
        early.branches[0].sections[0] = ShapeSection { from: 50.0, to: 250.0, ..early.branches[0].sections[0].clone() };
        assert!(early.track().is_err());
        let mut railed = layout.clone();
        railed.branches[0].rails.push(crate::generate::RailSection { from: middle - 50.0, to: middle + 60.0, rails: Rails::None, hidden: false });
        assert!(railed.track().is_err());
        let mut hidden = layout.clone();
        hidden.branches[0].sections[0].hidden = true;
        assert!(hidden.active().track().unwrap().runs().iter().all(|r| r.stage.routes.iter().flatten().all(|b| b.kind == StageKind::Road)));
    }

    #[test]
    fn a_branch_inside_a_cylinder_section_forks_the_cylinder() {
        use crate::generate::{CYLINDER_FLAGS, Shape, ShapeSection, StageKind};
        let mut layout: crate::layout::Layout = serde_json::from_str(include_str!("../../../../examples/layouts/demo-branches.json")).unwrap();
        let plain = layout.track().unwrap();
        let (from, to) = (layout.branches[0].from, layout.branches[0].to);
        // A cylinder section reaching 150 either side of branch 0.
        layout.sections.push(ShapeSection { from: from - 150.0, to: to + 150.0, shape: Shape::Cylinder { radius: 40.0 }, transition: 100.0, hidden: false, sizes: Vec::new() });
        let track = layout.track().unwrap();
        let runs: Vec<_> = track.runs().into_iter().filter(|r| r.stage.route(0).is_some()).collect();
        assert!(!runs.is_empty() && runs.iter().all(|r| r.stage.kind == StageKind::Tube));
        // Both routes are the cylinder; three records per junction node, as on road.
        for run in &runs {
            let routes = track.route_chains_for(run).unwrap();
            assert!(routes.iter().all(|r| r.leaf_flags == CYLINDER_FLAGS && r.leaf.statics[..3] == [80.0, 80.0, 1.0] && r.leaf.statics[7] == -40.0));
        }
        let (graph, plain_graph) = (track.to_graph(), plain.to_graph());
        let node = runs[0].nodes.start;
        assert_eq!(graph.extra_checkpoints[node].len(), 2);
        assert_eq!(graph.extra_checkpoints.iter().map(Vec::len).collect::<Vec<_>>(), plain_graph.extra_checkpoints.iter().map(Vec::len).collect::<Vec<_>>());
        // The lap's own tube is not drawn over the fork: the two routes' are.
        let samples = track.route_samples(0).unwrap();
        let mid = &samples[samples.len() / 2];
        assert_eq!(mid.rim.len(), 17, "route B is a tube");
        let gap = |p: [f32; 3], q: [f32; 3]| (0..3).map(|k| (p[k] - q[k]).powi(2)).sum::<f32>().sqrt();
        let walls = track.tube_strips(356);
        assert!(walls.iter().flatten().any(|v| gap([v[0], v[1], v[2]], mid.centre) < 20.0), "route B's tube floor is drawn");
        let lap_mid = track.centre_positions(&[(from + to) / 2.0])[0];
        assert!(walls.iter().flatten().any(|v| gap([v[0], v[1], v[2]], lap_mid) < 20.0), "route A's too");
        assert!(track.junction_barriers(&track.junctions()[0], 16.0).unwrap().iter().all(|p| p.1 == Rails::None), "no barriers in a tube");
        // Where the two cylinders overlap, neither wall is drawn inside
        // the other (raced b17: a wall across the tube at the fork).
        let axes: Vec<Vec<[f32; 3]>> = runs
            .iter()
            .map(|run| track.run_sections(run, 16.0).unwrap())
            .fold(vec![Vec::new(), Vec::new()], |mut axes, routes| {
                for (axis, (_, sections)) in axes.iter_mut().zip(routes) {
                    axis.extend(sections.iter().map(|s| s.center));
                }
                axes
            });
        let from_axis = |axis: &[[f32; 3]], p: [f32; 3]| axis.iter().map(|a| gap(*a, p)).fold(f32::INFINITY, f32::min);
        let deep = walls.iter().flatten().filter(|v| axes.iter().any(|axis| from_axis(axis, [v[0], v[1], v[2]]) < 15.0)).count();
        assert_eq!(deep, 0, "wall vertices near a pipe's axis");
        // Away from the fork both pipes are whole: a full ring of wall at route B's middle.
        let ring = walls.iter().flatten().filter(|v| gap([v[0], v[1], v[2]], mid.centre) < 85.0).count();
        assert!(ring > 16 * 4, "{ring}");
        // Where the two cylinders still coincide only one wall is drawn.
        let key = |strip: &Vec<[f32; 8]>| -> Vec<[i32; 3]> { strip.iter().take(4).map(|v| [0, 1, 2].map(|k| (v[k] * 2.0).round() as i32)).collect() };
        let mut starts: Vec<Vec<[i32; 3]>> = walls.iter().map(key).collect();
        let count = starts.len();
        starts.sort();
        starts.dedup();
        assert_eq!(starts.len(), count, "two wall strips in one place");
        // A closed tube cannot fork (raced b17, b19): pipes and tunnels are refused.
        for shape in [Shape::Pipe { radius: 40.0 }, Shape::Tunnel { radius: 30.0, flat: 40.0 }] {
            let mut closed = layout.clone();
            closed.sections[0].shape = shape;
            let error = closed.track().unwrap_err().to_string();
            assert!(error.contains("closed tubes cannot fork"), "{error}");
        }
        // Refused: across a ramp, or with route B features of its own.
        let mut ramp = layout.clone();
        ramp.sections[0].from = from + 50.0;
        assert!(ramp.track().is_err());
        let mut own = layout.clone();
        own.branches[0].rails.push(crate::generate::RailSection { from: 600.0, to: 800.0, rails: Rails::None, hidden: false });
        assert!(own.track().is_err());
    }

    #[test]
    fn a_branchs_pads_lie_on_route_b() {
        use crate::generate::{DashPlate, RecoverStrip, Side};
        let mut layout: crate::layout::Layout = serde_json::from_str(include_str!("../../../../examples/layouts/demo-branches.json")).unwrap();
        let plain = layout.track().unwrap();
        let before = plain.surface_polygons(&layout.effects).unwrap().len();
        let samples = plain.route_samples(0).unwrap();
        let length = samples.last().unwrap().distance;
        let mid = &samples[samples.len() / 2];
        // Route B really is away from the lap at its middle.
        let lap = plain.road_samples();
        let gap = |a: [f32; 3], b: [f32; 3]| (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f32>().sqrt();
        assert!(lap.iter().all(|s| gap(s.centre, mid.centre) > 60.0));

        let effects = &mut layout.branches[0].effects;
        effects.dash.push(DashPlate { at: mid.distance, lateral: 0.0, length: 20.0, width: 20.0, hidden: false });
        effects.recover.push(RecoverStrip { from: mid.distance + 40.0, to: mid.distance + 72.0, side: Side::Both, width: None, lateral: None, hidden: false });
        let track = layout.track().unwrap();
        let polygons = track.surface_polygons(&layout.effects).unwrap();
        // Two triangles for the plate, two lanes of two pieces of two triangles.
        assert_eq!(polygons.len(), before + 2 + 8);
        let dash: Vec<_> = polygons[before..before + 2].iter().collect();
        assert!(dash.iter().all(|p| p.layer == gx_formats::coli_layout::SURFACE_DASH));
        assert!(dash.iter().flat_map(|p| &p.vertices).all(|v| gap(*v, mid.centre) < 16.0), "the plate is on route B");
        assert!(polygons[before + 2..].iter().all(|p| p.layer == gx_formats::coli_layout::SURFACE_RECOVER));
        assert!(polygons[before + 2..].iter().flat_map(|p| &p.vertices).all(|v| gap(*v, mid.centre) < 90.0));
        // The board stands on the plate, and the lanes are drawn there.
        let frames = track.dash_frames(&layout.effects).unwrap();
        assert_eq!(frames.len(), layout.effects.dash.len() + 1);
        assert!(gap(frames.last().unwrap().position, mid.centre) < 1.0);
        let lanes = track.recover_strips(&layout.effects, 0.5);
        assert_eq!(lanes.len(), plain.recover_strips(&layout.effects, 0.5).len() + 4, "two lanes, each in both windings");
        assert!(lanes[lanes.len() - 4..].iter().flatten().all(|v| gap([v[0], v[1], v[2]], mid.centre) < 90.0));
        assert_eq!(track.pit_strips(&layout.effects, 0.5, 1).len(), lanes.len());

        // Hidden pads are left off; pads past route B's end are refused.
        let mut hidden = layout.clone();
        hidden.branches[0].effects.dash[0].hidden = true;
        hidden.branches[0].effects.recover[0].hidden = true;
        let active = hidden.active();
        assert!(active.branches[0].effects.is_empty());
        assert_eq!(active.track().unwrap().surface_polygons(&active.effects).unwrap().len(), before);
        layout.branches[0].effects.dash[0].at = length + 50.0;
        assert!(layout.track().is_err());
        // An empty set is not written to the layout file.
        assert!(!serde_json::to_string(&plain.branch_sections()[0]).unwrap().contains("effects"));
    }

    #[test]
    fn route_samples_run_along_route_b_from_the_fork_to_the_merge() {
        let layout: crate::layout::Layout = serde_json::from_str(include_str!("../../../../examples/layouts/demo-branches.json")).unwrap();
        let track = layout.track().unwrap();
        assert_eq!(track.route_samples(track.branch_sections().len()), None);
        for k in 0..track.branch_sections().len() {
            let samples = track.route_samples(k).expect("a branch");
            let span = track.branch_span(k).unwrap();
            let ends = track.centre_positions(&[span.distances.0, span.distances.1]);
            let gap = |a: [f32; 3], b: [f32; 3]| (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f32>().sqrt();
            assert!(gap(samples[0].centre, ends[0]) < 0.5, "branch {k} starts {:.2} from the fork", gap(samples[0].centre, ends[0]));
            assert!(gap(samples.last().unwrap().centre, ends[1]) < 0.5, "branch {k} ends off the merge");
            assert_eq!(samples[0].distance, 0.0);
            assert!(samples.windows(2).all(|w| w[1].distance > w[0].distance), "distances increase");
            for s in &samples {
                assert_eq!(s.rim.len(), 2);
                assert!((gap(s.rim[0], s.rim[1]) - 2.0 * s.half_width).abs() < 0.01);
            }
            // Route B is longer than a straight chord between its ends.
            assert!(samples.last().unwrap().distance > gap(ends[0], ends[1]));
        }
    }

    /// Branch `k`'s barrier pieces, fork to merge.
    fn branch_pieces(track: &GeneratedTrack, k: usize) -> Vec<(usize, Rails, Vec<Section>)> {
        track.junction_barriers(&track.junctions()[k], 16.0).unwrap()
    }

    #[test]
    fn inner_barriers_meet_at_the_fork_and_the_merge_even_across_part_boundaries() {
        let layouts = [
            ("demo-branches", include_str!("../../../../examples/layouts/demo-branches.json")),
            // An owner layout whose route A crosses into route B's road just
            // after the exit part begins (the merge showed a ~10 unit gap).
            ("merge-at-a-part-boundary", include_str!("testdata/branch-merge-at-a-part-boundary.json")),
        ];
        for (name, json) in layouts {
            let layout: crate::layout::Layout = serde_json::from_str(json).unwrap();
            let track = layout.track().unwrap();
            for k in 0..track.branch_sections().len() {
                let pieces = branch_pieces(&track, k);
                for entry in [true, false] {
                    // Where each route's inner barrier begins (fork) or ends (merge).
                    let end = |route: usize| -> [f32; 3] {
                        let mut both = pieces.iter().filter(|p| p.0 == route && p.1 == Rails::Both);
                        let piece = if entry { both.next() } else { both.next_back() };
                        let piece = piece.unwrap_or_else(|| panic!("{name} branch {k}: route {route} draws no inner barrier"));
                        let section = if entry { &piece.2[0] } else { piece.2.last().unwrap() };
                        // The inner side faces the other route's nearest centre.
                        let dist = |c: [f32; 3]| (0..3).map(|i| (c[i] - section.center[i]).powi(2)).sum::<f32>();
                        let other = pieces.iter().filter(|p| p.0 != route).flat_map(|p| &p.2).map(|s| s.center).min_by(|a, b| dist(*a).total_cmp(&dist(*b))).unwrap();
                        let d: [f32; 3] = std::array::from_fn(|i| other[i] - section.center[i]);
                        let inner = (0..3).map(|i| d[i] * section.right[i]).sum::<f32>().signum();
                        section.edge(if inner == 0.0 { 1.0 } else { inner }, 0.0)
                    };
                    let (a, b) = (end(0), end(1));
                    let gap = (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f32>().sqrt();
                    assert!(gap < 0.01, "{name} branch {k} {}: the inner barriers end {gap:.2} apart", if entry { "fork" } else { "merge" });
                }
            }
        }
    }
}
