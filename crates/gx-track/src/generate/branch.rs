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
/// Each route's width where the routes meet, as a share of the road width,
/// and its centre's lateral offset (Split Oval: 0.5 and 0.2, overlapping).
pub const HALF_WIDTH: f32 = 0.55;
pub const HALF_OFFSET: f32 = 0.225;
/// Most branches on a lap.
pub const MAX_BRANCHES: usize = 4;
/// How close to level (up or down, in the route's frame) the other route's
/// road may come beyond an edge before that edge loses its rail.
pub const LEVEL: f32 = 25.0;
/// How far behind or ahead (lap units) a route's node tracker may be.
pub const LAG: f32 = 200.0;
/// Shortest branch, in lap units (two eases and a stretch between).
pub const MIN_BRANCH: f32 = 400.0;

/// One of route B's control points (world units; bank in degrees, + tips
/// the right edge down).
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct RoutePoint {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    #[serde(default)]
    pub bank: f32,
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

/// Route B's centre line: a Catmull-Rom curve from the path at the run's
/// start through the branch's points to the path at its end, leaving and
/// arriving along the path, sampled by arc length.
struct RouteCurve {
    /// (position, bank) at equal arc-length steps.
    samples: Vec<([f64; 3], f64)>,
}

impl RouteCurve {
    fn new(start: Frame, end: Frame, branch: &Branch) -> RouteCurve {
        let mut points: Vec<([f64; 3], f64)> = vec![(start.1, bank_of(start.0))];
        points.extend(branch.points.iter().map(|p| ([p.x, p.y, p.z].map(f64::from), f64::from(p.bank))));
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
            } else {
                std::array::from_fn(|k| (points[i + 1].0[k] - points[i - 1].0[k]) / 2.0)
            }
        };
        // Dense Hermite samples, then resampled by arc length.
        let steps = 64;
        let mut dense: Vec<([f64; 3], f64)> = Vec::new();
        for i in 0..n - 1 {
            let (p0, p1, m0, m1) = (points[i].0, points[i + 1].0, tangent(i), tangent(i + 1));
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
        let count = 512;
        let samples = (0..=count)
            .map(|i| {
                let s = total * i as f64 / count as f64;
                let j = lengths.partition_point(|&l| l < s).clamp(1, dense.len() - 1);
                let f = if lengths[j] > lengths[j - 1] { (s - lengths[j - 1]) / (lengths[j] - lengths[j - 1]) } else { 0.0 };
                let (a, b) = (dense[j - 1], dense[j]);
                (std::array::from_fn(|k| a.0[k] + (b.0[k] - a.0[k]) * f), a.1 + (b.1 - a.1) * f)
            })
            .collect();
        RouteCurve { samples }
    }

    /// World frame at arc fraction `s` (0..1).
    fn frame(&self, s: f64) -> Frame {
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
    /// `end`, each given as (position, unit forward). The editor draws it.
    pub fn centre_line(&self, start: ([f32; 3], [f32; 3]), end: ([f32; 3], [f32; 3]), count: usize) -> Vec<[f32; 3]> {
        let frame = |(position, forward): ([f32; 3], [f32; 3])| -> Frame {
            let (yaw, pitch) = yaw_pitch(forward.map(f64::from));
            (layout_rotation(yaw, pitch, 0.0), position.map(f64::from))
        };
        let curve = RouteCurve::new(frame(start), frame(end), self);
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
        if branches.len() > MAX_BRANCHES {
            return Err(GenerateError::Parameter("branches (at most 4)"));
        }
        let lap = self.lap_length();
        let stages = self.stages();
        let mut previous_end = 0.0;
        for branch in branches {
            let ordered = branch.from.is_finite() && branch.to.is_finite() && branch.from > previous_end && branch.to < lap && branch.to - branch.from >= MIN_BRANCH;
            if !ordered {
                return Err(GenerateError::Parameter("branches (sorted, apart, at least 400 long, inside the lap)"));
            }
            let finite = branch.points.iter().all(|p| p.x.is_finite() && p.y.is_finite() && p.z.is_finite() && p.bank.is_finite() && p.bank.abs() <= crate::layout::MAX_BANK);
            if branch.points.is_empty() || branch.points.len() > 64 || !finite {
                return Err(GenerateError::Parameter("branch points (1..=64, finite, bank within ±720°)"));
            }
            if branch.width.is_some_and(|w| !(w.is_finite() && (10.0..=1000.0).contains(&w))) {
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
            if in_section(|s| !matches!(s, super::Shape::Cylinder { .. })) {
                return Err(GenerateError::Parameter(
                    "a branch inside a pipe or tunnel (closed tubes cannot fork: each route's wall is solid to every machine; a cylinder can)",
                ));
            }
            let inside_tube = in_section(|s| matches!(s, super::Shape::Cylinder { .. }));
            let clear = (inside_tube || !stages.iter().any(|s| s.from < branch.to && branch.from < s.to))
                && !self.rails.iter().any(|r| r.from < branch.to && branch.from < r.to)
                && !self.profiles.iter().any(|p| p.from < branch.to && branch.from < p.to);
            if !clear {
                return Err(GenerateError::Parameter("branches (on plain road clear of rails and profiles, or wholly inside one tube section)"));
            }
            if inside_tube && (branch.style != BranchStyle::Coincident || !branch.rails.is_empty() || !branch.profiles.is_empty() || !branch.sections.is_empty() || !branch.gaps.is_empty()) {
                return Err(GenerateError::Parameter("a branch inside a tube (coincident, with no rails, profiles, tubes or gaps of its own)"));
            }
            previous_end = branch.to;
        }
        self.branches = branches.to_vec();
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
        for (index, branch) in branches.iter().enumerate() {
            let length = self.branch_route[index].last().map_or(0.0, |e| e.1);
            let mut previous_end = 0.0;
            for rail in &branch.rails {
                let ordered = rail.from.is_finite() && rail.to.is_finite() && rail.from >= previous_end && rail.to <= length + 1.0 && rail.to - rail.from >= super::MIN_SECTION;
                if !ordered {
                    return Err(GenerateError::Parameter("branch rails (sorted, apart, at least 100 long, inside route B)"));
                }
                previous_end = rail.to;
            }
        }
        for (index, branch) in branches.iter().enumerate() {
            if branch.profiles.is_empty() {
                continue;
            }
            if branch.style != BranchStyle::Coincident || branch.profiles.len() > super::MAX_PROFILE_SECTIONS {
                return Err(GenerateError::Parameter("branch profiles (at most 8, on a coincident branch)"));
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
                    return Err(GenerateError::Parameter("branch profiles (sorted, apart, at least 100 long, inside route B, height within ±60)"));
                }
                previous_end = profile.to;
            }
        }
        let runs = self.runs();
        for (index, branch) in branches.iter().enumerate() {
            let mut seen: Vec<u8> = runs.iter().filter(|r| r.stage.branch == Some(index as u8)).filter_map(|r| r.stage.route_profile).collect();
            seen.dedup();
            if seen.len() != branch.profiles.len() {
                return Err(GenerateError::Parameter("branch profiles (every stretch needs a node where the two roads are apart)"));
            }
        }
        for (index, branch) in branches.iter().enumerate() {
            if branch.sections.is_empty() {
                continue;
            }
            if branch.style != BranchStyle::Coincident || branch.sections.len() > super::MAX_SECTIONS {
                return Err(GenerateError::Parameter("branch sections (at most 4, on a coincident branch)"));
            }
            let (apart_from, apart_to) = self.route_apart(index).ok_or(GenerateError::Parameter("branch sections (the two roads never part)"))?;
            let mut previous_end = apart_from;
            for section in &branch.sections {
                if section.shape.radius().is_none() {
                    return Err(GenerateError::Parameter("branch section shape (pipe, cylinder or tunnel)"));
                }
                section.shape.check()?;
                let ramp = 2.0 * section.shape.ramp(section.transition);
                let (from, to) = (section.from - ramp, section.to + ramp);
                let ordered = section.from.is_finite()
                    && section.to.is_finite()
                    && section.transition.is_finite()
                    && section.transition >= 0.0
                    && from >= previous_end
                    && to <= apart_to
                    && section.to - section.from >= super::MIN_SECTION;
                if !ordered {
                    return Err(GenerateError::Parameter("branch sections (sorted, apart including their ramps, at least 100 long, where the two roads are apart)"));
                }
                let clear = !branch.rails.iter().any(|r| r.from < to && from < r.to) && !branch.profiles.iter().any(|p| p.from < to && from < p.to);
                if !clear {
                    return Err(GenerateError::Parameter("branch sections (clear of route B's rail and profile stretches)"));
                }
                previous_end = to;
            }
            let stages: usize = branch.sections.iter().map(|s| if s.shape.ramp(s.transition) > 0.0 { 5 } else { 1 }).sum();
            let found = runs.iter().filter(|r| r.stage.branch == Some(index as u8) && r.stage.route_kind != super::StageKind::Road).count();
            if found != stages {
                return Err(GenerateError::Parameter("branch sections (every stage needs a node on route B)"));
            }
        }
        if runs.len() > gx_formats::coli_layout::MAX_GENERATED_CHAINS {
            return Err(GenerateError::Parameter("branches (too many chains: fewer stretches on route B)"));
        }
        for (index, branch) in branches.iter().enumerate() {
            if branch.gaps.is_empty() {
                continue;
            }
            let (apart_from, apart_to) = self.route_apart(index).ok_or(GenerateError::Parameter("branch gaps (the two roads never part)"))?;
            let mut previous_end = apart_from;
            for gap in &branch.gaps {
                let fits = gap.from.is_finite() && gap.to.is_finite() && gap.from >= previous_end && gap.to <= apart_to && gap.to - gap.from >= super::MIN_SECTION;
                if !fits {
                    return Err(GenerateError::Parameter("branch gaps (sorted, apart, at least 100 long, where the two roads are apart)"));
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
                let node = self.road_checkpoints().iter().any(|record| self.route_distance(index, (record.t0 + record.t1) / 2.0).is_some_and(|d| (gap.from..gap.to).contains(&d)));
                if !node {
                    return Err(GenerateError::Parameter("branch gaps (every gap needs a node where the two roads are apart)"));
                }
                previous_end = gap.to;
            }
        }
        for (index, branch) in branches.iter().enumerate() {
            let wanted = branch.rails.iter().filter(|r| r.rails != Rails::Both).count();
            let mut found = 0;
            let mut last = Rails::Both;
            for run in runs.iter().filter(|r| r.stage.branch == Some(index as u8)) {
                if run.stage.route_rails != Rails::Both && run.stage.route_rails != last {
                    found += 1;
                }
                last = run.stage.route_rails;
            }
            if found < wanted {
                return Err(GenerateError::Parameter("branch rails (every stretch needs a node where the two roads are apart)"));
            }
        }
        let ends = runs.first().is_some_and(|r| r.stage.branch.is_none()) && runs.last().is_some_and(|r| r.stage.branch.is_none());
        let mut seen: Vec<u8> = runs.iter().filter_map(|r| r.stage.branch).collect();
        seen.dedup();
        if !ends || seen.len() != branches.len() {
            return Err(GenerateError::Parameter("branches (every branch needs nodes, and the first and last nodes stay plain road)"));
        }
        if runs.len() > gx_formats::coli_layout::MAX_GENERATED_CHAINS {
            return Err(GenerateError::Parameter("branches (too many chains)"));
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

    /// The whole of branch `index`'s node span (all its parts) as one run.
    pub(super) fn branch_span(&self, index: usize) -> Option<Run> {
        let runs: Vec<Run> = self.runs().into_iter().filter(|r| r.stage.branch == Some(index as u8)).collect();
        let (first, last) = (runs.first()?, runs.last()?);
        Some(Run {
            stage: first.stage,
            nodes: first.nodes.start..last.nodes.end,
            times: (first.times.0, last.times.1),
            distances: (first.distances.0, last.distances.1),
        })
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
        // [left, right] kept per route.
        let mut keep = [[true; 2]; 2];
        let steps = 128;
        for i in 0..=steps {
            let t = time_at(a + (b - a) * i as f32 / steps as f32);
            for (x, y) in [(0usize, 1usize), (1, 0)] {
                let own = &chains[x];
                let (centre, right, up, half) = (own.translation(t), own.right(t), own.up(t), own.width(t) / 2.0);
                for j in -4..=4 {
                    let other_t = (t + lag * j as f32 / 4.0).clamp(t0, t1);
                    let other = &chains[y];
                    let (oc, or, ow) = (other.translation(other_t), other.right(other_t), other.width(other_t) / 2.0);
                    for across in [-1.0f32, -0.5, 0.0, 0.5, 1.0] {
                        let p: [f32; 3] = std::array::from_fn(|k| oc[k] + or[k] * ow * across);
                        let d: [f32; 3] = std::array::from_fn(|k| p[k] - centre[k]);
                        let lateral = (0..3).map(|k| d[k] * right[k]).sum::<f32>();
                        let vertical = (0..3).map(|k| d[k] * up[k]).sum::<f32>();
                        if vertical.abs() < LEVEL {
                            if lateral < -half {
                                keep[x][0] = false;
                            } else if lateral > half {
                                keep[x][1] = false;
                            }
                        }
                    }
                }
            }
        }
        let rails = |[left, right]: [bool; 2]| match (left, right) {
            (true, true) => Rails::Both,
            (true, false) => Rails::Left,
            (false, true) => Rails::Right,
            (false, false) => Rails::None,
        };
        Ok([rails(keep[0]), rails(keep[1])])
    }

    /// Route A and route B of branch `index` in branch run `run`, with the
    /// rails of that part: outer rails only while the roads overlap.
    pub(super) fn route_chains_for(&self, run: &Run, index: usize) -> Result<[RouteChain; 2], GenerateError> {
        let span = self.branch_span(index).ok_or(GenerateError::Parameter("branches (every branch needs nodes)"))?;
        let (mut routes, side) = self.route_chains(&span, index)?;
        let coincident = self.branches.get(index).is_some_and(|b| b.style == BranchStyle::Coincident);
        let rails = if coincident {
            // Raced b5: both rails on both routes throughout; route B's own
            // rail stretches take rails off it where the roads are apart.
            [Rails::Both, run.stage.route_rails]
        } else if run.stage.branch_part != 1 {
            // A lies on −side, B on +side: each keeps its outer rail.
            if side > 0.0 { [Rails::Left, Rails::Right] } else { [Rails::Right, Rails::Left] }
        } else {
            let [a, b] = self.branch_rails.get(index).copied().unwrap_or([Rails::None; 2]);
            [a, b.and(run.stage.route_rails)]
        };
        for (route, rails) in routes.iter_mut().zip(rails) {
            route.leaf_flags = 0x0200_0000 | rails.bits();
        }
        // A fork inside a lap tube section: both routes are that tube
        // (retail COURSE33: cylinder leaves under both routes).
        if run.stage.kind == super::StageKind::Tube {
            for route in &mut routes {
                if let Some(tube) = super::tube_leaf(super::StageKind::Tube, run.stage.shape, run.times, 0.0) {
                    route.leaf = tube.leaf;
                    route.lift = tube.lift;
                    route.child = tube.child;
                    route.leaf_flags = tube.flags;
                    route.tail = Some(tube.tail);
                }
            }
        }
        // A tube stage of route B: its leaf becomes the stage's (the same
        // segments as a lap tube stage, under the route).
        let route_width = self.branches.get(index).and_then(|b| b.width).unwrap_or_else(|| self.chain.width(run.times.0));
        if let Some(tube) = super::tube_leaf(run.stage.route_kind, run.stage.route_shape, run.times, route_width) {
            let b = &mut routes[1];
            b.leaf = tube.leaf;
            b.lift = tube.lift;
            b.child = tube.child;
            b.leaf_flags = tube.flags;
            b.tail = Some(tube.tail);
        }
        if let Some(profile) = self.built_route_profile(index, run) {
            // Strength keyed at the run's node times, as the lap's profiles.
            let points: Vec<(f32, f32)> = self.times[run.nodes.start..=run.nodes.end]
                .iter()
                .map(|&t| (t, profile.strength(self.route_distance(index, t).unwrap_or(0.0))))
                .collect();
            let b = &mut routes[1];
            let mut route = b.route.clone();
            route.channels[0] = b.leaf.channels[0].clone();
            route.channels[1] = channel(&points, true);
            let mut leaf = SegmentCurves::default();
            let linear = |time, value| Keyframe { interpolation: 1, time, value, tangent_in: 0.0, tangent_out: 0.0 };
            leaf.channels[6] = Channel { keys: vec![linear(0.0, -0.5), linear(1000.0, 0.5)] };
            leaf.channels[7] = profile.kind.channel();
            b.profile = Some((route, leaf));
            b.leaf_flags = super::PROFILE_FLAGS & !Rails::Both.bits() | rails[1].bits();
            b.tail = Some(super::PROFILE_FIELD_3C_40);
        }
        Ok(routes)
    }

    /// Route B's profile stretch on branch run `run`, as built: `from..to`
    /// snapped to the run's ends along route B, so it eases in from and out
    /// to flat road exactly where its chain starts and ends.
    pub(super) fn built_route_profile(&self, index: usize, run: &Run) -> Option<super::ProfileSection> {
        let profile = self.branches.get(index)?.profiles.get(usize::from(run.stage.route_profile?))?;
        Some(super::ProfileSection { from: self.route_distance(index, run.times.0)?, to: self.route_distance(index, run.times.1)?, ..*profile })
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
        let runs: Vec<Run> = self.runs().into_iter().filter(|r| r.stage.branch == Some(index as u8) && r.stage.branch_part == 1).collect();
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
        let width = self.chain.width(t0);
        let route_width = branch.width.unwrap_or(width);
        let frame = |t: f32| -> Frame { path.world(t) };
        let curve = RouteCurve::new(frame(t0), frame(t1), branch);
        // Which side route B leaves on: its first point's side of the road.
        let first = branch.points[0];
        let (start_rotation, start_origin) = frame(t0);
        let right = apply(start_rotation, [1.0, 0.0, 0.0]);
        let lateral: f64 = (0..3).map(|k| (f64::from([first.x, first.y, first.z][k]) - start_origin[k]) * right[k]).sum();
        let side = if lateral >= 0.0 { 1.0f32 } else { -1.0 };

        // Keys along the run.
        let length = run.distances.1 - run.distances.0;
        let steps = ((length / 24.0).ceil() as usize).clamp(8, 512);
        let times: Vec<f32> = (0..=steps).map(|i| t0 + span * i as f32 / steps as f32).collect();
        let mut rel: [Vec<(f32, f32)>; 6] = Default::default();
        let mut last: Option<[f64; 3]> = None;
        for &t in &times {
            let (rotation, origin) = frame(t);
            let (b_rotation, b_origin) = curve.frame(f64::from((t - t0) / span));
            let inverse = transpose(rotation);
            let relative = mul(inverse, b_rotation);
            let offset = apply(inverse, std::array::from_fn(|k| b_origin[k] - origin[k]));
            let mut angles = euler_zyx(relative);
            if let Some(previous) = last {
                for k in 0..3 {
                    angles[k] = previous[k] + (angles[k] - previous[k] + 180.0).rem_euclid(360.0) - 180.0;
                }
            }
            last = Some(angles);
            for k in 0..3 {
                rel[k].push((t, angles[k] as f32));
                rel[3 + k].push((t, offset[k] as f32));
            }
        }
        // While the roads overlap, B stays in the path's plane (retail
        // Spiral: rx, rz and ty are 0 while its routes part): its pitch,
        // roll and height are eased in only after the roads have parted,
        // so the shared surface has no step and the barriers meet flat.
        let apart_width = (width + route_width) / 2.0;
        let parted: Vec<bool> = rel[3].iter().map(|&(_, tx)| tx.abs() >= apart_width).collect();
        let first = parted.iter().position(|&p| p).map_or(t1, |i| rel[3][i].0);
        let last = parted.iter().rposition(|&p| p).map_or(t0, |i| rel[3][i].0);
        let ramp = (BRANCH_EASE / length.max(1e-6) * span).max(1e-6);
        let smooth = |x: f32| {
            let x = x.clamp(0.0, 1.0);
            x * x * (3.0 - 2.0 * x)
        };
        let weight = |t: f32| if first > last { 0.0 } else { smooth((t - first) / ramp).min(smooth((last - t) / ramp)) };
        for k in [0usize, 2, 4] {
            for sample in &mut rel[k] {
                sample.1 *= weight(sample.0);
            }
        }
        let mut route_b = SegmentCurves::default();
        for k in 0..3 {
            route_b.channels[3 + k] = channel(&rel[k], false);
            route_b.channels[6 + k] = channel(&rel[3 + k], false);
        }
        // Leaves: half the road at each end, full width between.
        let ease = (BRANCH_EASE / length.max(1e-6) * span).min(span / 2.0);
        let eased = |at_ends: f32, between: f32| {
            let samples = [(t0, at_ends), (t0 + ease, between), (t1 - ease, between), (t1, at_ends)];
            let keys = samples.iter().map(|&(t, v)| key(t, v, 0.0)).collect();
            Channel { keys }
        };
        let (end_width, end_offset) = match branch.style {
            BranchStyle::Halves => (HALF_WIDTH, HALF_OFFSET),
            BranchStyle::Coincident => (1.0, 0.0),
        };
        let leaf = |full: f32, offset: f32| {
            let mut leaf = SegmentCurves::default();
            leaf.channels[0] = eased(width * end_width, full);
            leaf.channels[6] = eased(offset * width * end_offset, 0.0);
            leaf
        };
        // Route B's gaps: its road narrows to a sliver, as the lap's does.
        // (No route table yet while that table itself is being measured:
        // the width does not move the centre line.)
        let mut leaf_b = leaf(route_width, side);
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
                RouteChain { route: SegmentCurves::default(), leaf: leaf(width, -side), leaf_flags: ROUTE_LEAF_FLAGS, profile: None, tail: None, lift: None, child: None },
                RouteChain { route: route_b, leaf: leaf_b, leaf_flags: ROUTE_LEAF_FLAGS, profile: None, tail: None, lift: None, child: None },
            ],
            side,
        ))
    }

    /// The whole chain of each route of branch run `run`, with its leaf
    /// flags: path → route → leaf.
    /// Each route of a branch run as a chain, with its leaf flags.
    pub(super) fn route_frames(&self, run: &Run) -> Option<Vec<(SegmentChain, u32)>> {
        let index = usize::from(run.stage.branch?);
        let path = path_of(&self.chain).ok()?;
        let routes = self.route_chains_for(run, index).ok()?;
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

    /// Cross-sections of each route of branch run `run`, `per` units apart
    /// (the same curve times on both routes), with the route's rails.
    fn run_sections(&self, run: &Run, per: f32) -> Option<Vec<(Rails, Vec<Section>)>> {
        let chains = self.route_frames(run)?;
        let (t0, t1) = run.times;
        let steps = (((run.distances.1 - run.distances.0) / per.max(1.0)).ceil() as usize).max(2);
        let index = usize::from(run.stage.branch?);
        let profile = self.built_route_profile(index, run);
        let (kind, shape) = (run.stage.route_kind, run.stage.route_shape);
        // Route B's road width under a tube stage (the tube's own chain
        // carries the tube's size).
        let road_width = self.branches.get(index).and_then(|b| b.width).unwrap_or_else(|| self.chain.width(t0));
        Some(
            chains
                .into_iter()
                .enumerate()
                .map(|(route, (chain, flags))| {
                    // Inside a lap tube both routes are that tube; else
                    // route B may have tube stages of its own.
                    let (kind, shape) = if run.stage.kind == super::StageKind::Tube {
                        (super::StageKind::Tube, run.stage.shape)
                    } else if route == 1 {
                        (kind, shape)
                    } else {
                        (super::StageKind::Road, super::Shape::Road)
                    };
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
                            // Route B's raised cross-section on a profiled run.
                            let raise = profile.filter(|_| route == 1).map(|p| (p.kind, p.strength(self.route_distance(index, t).unwrap_or(0.0))));
                            // A tube stage's cross-section; its frame is the
                            // leaf's, raised off the floor by the leaf's own
                            // translation.
                            let u = ((t - t0) / (t1 - t0).max(1e-6)).clamp(0.0, 1.0);
                            let offset = shape.floor_offset();
                            let lift = match kind {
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

    /// Cross-sections of every route of every branch run, `per` units apart:
    /// what the road strips draw there instead of the main road.
    pub(super) fn route_sections(&self, per: f32) -> Vec<(Rails, Vec<Section>)> {
        self.runs().iter().filter_map(|run| self.run_sections(run, per)).flatten().collect()
    }

    /// Route B of branch `index` (into [`Self::branch_sections`]) as the
    /// generator lays it: cross-sections from the fork to the merge, about
    /// 8 units apart, `distance` measured along route B from the fork.
    fn route_b_sections(&self, index: usize) -> Option<Vec<Section>> {
        let index = u8::try_from(index).ok()?;
        let runs: Vec<Run> = self.runs().into_iter().filter(|r| r.stage.branch == Some(index)).collect();
        if runs.is_empty() {
            return None;
        }
        let mut sections: Vec<Section> = Vec::new();
        for run in &runs {
            let routes = self.run_sections(run, super::SURFACE_STEP)?;
            let (_, run_sections) = routes.into_iter().nth(1)?;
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
        Some(sections)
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

    /// The barriers of branch `index`'s routes: each railed edge, except
    /// where it lies on the other route's road (coincident routes overlap as
    /// they part; the rail is still there, raced b5, but a barrier drawn
    /// across the other road looks like a wall). Pieces `(route, drawn
    /// rails, sections)` in order; neighbouring pieces share a section.
    pub(super) fn branch_barriers(&self, index: usize, per: f32) -> Option<Vec<(usize, Rails, Vec<Section>)>> {
        // Both routes fork to merge, each section with that part's rails:
        // one pass over the whole branch, so a crossing that falls at a part
        // boundary is still found (and bisected) against the other road's
        // neighbouring part.
        let index = u8::try_from(index).ok()?;
        let mut routes: Vec<(Vec<Rails>, Vec<Section>)> = vec![(Vec::new(), Vec::new()), (Vec::new(), Vec::new())];
        for run in self.runs().into_iter().filter(|r| r.stage.branch == Some(index)) {
            for (route, (rails, sections)) in routes.iter_mut().zip(self.run_sections(&run, per)?) {
                // Neighbouring parts share their boundary section.
                let skip = usize::from(route.1.last().zip(sections.first()).is_some_and(|(a, b)| {
                    (0..3).map(|k| (a.center[k] - b.center[k]).powi(2)).sum::<f32>() < 1e-6
                }));
                for section in sections.into_iter().skip(skip) {
                    route.0.push(rails);
                    route.1.push(section);
                }
            }
        }
        if routes[0].1.is_empty() {
            return None;
        }
        let mut pieces = Vec::new();
        let mut inners = [0.0f32; 2];
        let distance = |a: [f32; 3], b: [f32; 3]| (0..3).map(|k| (a[k] - b[k]).powi(2)).sum::<f32>().sqrt();
        for (x, (rails, sections)) in routes.iter().enumerate() {
            let other = routes.get(1 - x.min(1)).map(|r| &r.1);
            let rails = rails.as_slice();
            // The inner side faces the other route: where its centre lies
            // where the two are furthest apart in this run.
            let inner = other
                .and_then(|o| {
                    sections
                        .iter()
                        .zip(o)
                        .map(|(s, o)| (0..3).map(|k| (o.center[k] - s.center[k]) * s.right[k]).sum::<f32>())
                        .max_by(|a, b| a.abs().total_cmp(&b.abs()))
                })
                .map_or(0.0, f32::signum);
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
                let on_other = |side: f32| {
                    let Some(other) = other else { return false };
                    if side != inner {
                        return false;
                    }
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
                    across.abs() <= o.half_width && vertical.abs() < LEVEL
                };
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
            inners[x] = inner;
        }
        // Where the inner barriers begin or end, the two routes' crossings
        // lie on the same spot in plan but at slightly different heights
        // (the routes roll apart): move both to their midpoint so the
        // barriers meet.
        let mut crossings: Vec<(usize, usize, [f32; 3])> = Vec::new();
        for k in 1..pieces.len() {
            let (p, q) = (&pieces[k - 1], &pieces[k]);
            if p.0 == q.0 && p.1 != q.1 {
                let side = if inners[p.0] == 0.0 { 1.0 } else { inners[p.0] };
                crossings.push((p.0, k, q.2[0].edge(side, 0.0)));
            }
        }
        for a in crossings.iter().filter(|c| c.0 == 0) {
            let Some(b) = crossings
                .iter()
                .filter(|c| c.0 == 1)
                .min_by(|u, v| distance(u.2, a.2).total_cmp(&distance(v.2, a.2)))
                .filter(|b| distance(b.2, a.2) < 10.0)
            else {
                continue;
            };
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

    /// Every branch's barrier pieces (see [`GeneratedTrack::branch_barriers`]).
    pub(super) fn route_barrier_sections(&self, per: f32) -> Vec<(Rails, Vec<Section>)> {
        (0..self.branches.len())
            .filter_map(|index| self.branch_barriers(index, per))
            .flatten()
            .filter(|piece| piece.2.len() >= 2)
            .map(|(_, rails, sections)| (rails, sections))
            .collect()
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
            let pieces = track.branch_barriers(k, 16.0).expect("a branch");
            // Per route (A then B), its pieces in order.
            for route in [0usize, 1] {
                let mine: Vec<&(usize, Rails, Vec<Section>)> = pieces.iter().filter(|p| p.0 == route).collect();
                assert!(mine[0].1 != Rails::Both, "route {route} at the meet: the inner barrier lies on the other road, {:?}", mine.iter().map(|p| p.1).collect::<Vec<_>>());
                assert!(mine.last().unwrap().1 != Rails::Both, "route {route} at the merge, too");
                assert!(mine.iter().all(|p| p.1 != Rails::None), "outer barrier everywhere");
            }
        }
    }

    #[test]
    fn overlapping_routes_stay_in_one_plane() {
        let layout: crate::layout::Layout = serde_json::from_str(include_str!("../../../../examples/layouts/demo-branches.json")).unwrap();
        let track = layout.track().unwrap();
        let mut checked = 0;
        for run in track.runs().into_iter().filter(|r| r.stage.branch.is_some()) {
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
                assert!(height.abs() < 0.05, "branch {:?} part {}: B {height:.3} above A", run.stage.branch, run.stage.branch_part);
                assert!(tilt > 0.99999, "branch {:?} part {}: B tilted {:.4}°", run.stage.branch, run.stage.branch_part, tilt.clamp(-1.0, 1.0).acos().to_degrees());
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
        assert!(plain.runs().iter().all(|r| r.stage.route_rails == Rails::Both));
        let flags = |track: &GeneratedTrack| -> Vec<(u32, u32)> {
            track.runs().iter().filter(|r| r.stage.branch == Some(0)).map(|r| {
                let routes = track.route_chains_for(r, 0).unwrap();
                (routes[0].leaf_flags, routes[1].leaf_flags)
            }).collect()
        };
        assert!(flags(&plain).iter().all(|f| *f == (0x0200_0c00, 0x0200_0c00)));
        // The middle third of route B without its right rail.
        let (from, to) = (length / 3.0, 2.0 * length / 3.0);
        layout.branches[0].rails.push(RailSection { from, to, rails: Rails::Left, hidden: false });
        let track = layout.track().unwrap();
        let runs: Vec<_> = track.runs().into_iter().filter(|r| r.stage.branch == Some(0)).collect();
        let cut: Vec<_> = runs.iter().filter(|r| r.stage.route_rails == Rails::Left).collect();
        assert_eq!(cut.len(), 1, "one run of nodes without the right rail");
        assert_eq!(cut[0].stage.branch_part, 1);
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
        let pieces = track.branch_barriers(0, 16.0).unwrap();
        assert!(pieces.iter().any(|(route, rails, _)| *route == 1 && *rails == Rails::Left));
        assert!(pieces.iter().all(|(route, rails, _)| *route == 1 || *rails != Rails::Left), "route A's barriers are whole");
        // Hidden stretches are left off; bad ones are refused.
        let mut hidden = layout.clone();
        hidden.branches[0].rails[0].hidden = true;
        assert!(hidden.active().track().unwrap().runs().iter().all(|r| r.stage.route_rails == Rails::Both));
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
        let runs: Vec<_> = track.runs().into_iter().filter(|r| r.stage.branch == Some(0)).collect();
        let bare: Vec<_> = runs.iter().filter(|r| r.stage.route_rails == Rails::None).collect();
        assert_eq!(bare.len(), 1);
        let routes = track.route_chains_for(bare[0], 0).unwrap();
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
        let runs: Vec<_> = track.runs().into_iter().filter(|r| r.stage.route_profile.is_some()).collect();
        assert_eq!(runs.len(), 1);
        let routes = track.route_chains_for(&runs[0], 0).unwrap();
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
        let run = railed.runs().into_iter().find(|r| r.stage.route_profile.is_some()).unwrap();
        assert_eq!(railed.route_chains_for(&run, 0).unwrap()[1].leaf_flags, 0x0020_0000);
        let mut hidden = layout.clone();
        hidden.branches[0].profiles[0].hidden = true;
        assert!(hidden.active().track().unwrap().runs().iter().all(|r| r.stage.route_profile.is_none()));
        let mut tall = layout.clone();
        tall.branches[0].profiles[0].height = 90.0;
        assert!(tall.track().is_err());
        let mut halves = layout.clone();
        halves.branches[0].style = BranchStyle::Halves;
        assert!(halves.track().is_err());
    }

    /// `layout` with branch 0's first section a tunnel about `middle`.
    fn tunnel_layout(layout: &crate::layout::Layout, middle: f32) -> crate::layout::Layout {
        use crate::generate::{Shape, ShapeSection};
        let mut tunnel = layout.clone();
        tunnel.branches[0].sections[0] = ShapeSection { from: middle - 150.0, to: middle + 150.0, shape: Shape::Tunnel { radius: 30.0, flat: 40.0 }, transition: 150.0, hidden: false };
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
        layout.branches[0].sections.push(ShapeSection { from: middle - 100.0, to: middle + 100.0, shape: Shape::Pipe { radius: 40.0 }, transition: 100.0, hidden: false });
        let track = layout.track().unwrap();
        let runs: Vec<_> = track.runs().into_iter().filter(|r| r.stage.route_kind != StageKind::Road).collect();
        let kinds: Vec<StageKind> = runs.iter().map(|r| r.stage.route_kind).collect();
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
        let chains: Vec<_> = runs.iter().map(|r| track.route_chains_for(r, 0).unwrap()).collect();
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
            let pieces = track.branch_barriers(0, 16.0).unwrap();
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
        let runs: Vec<_> = tunnel.runs().into_iter().filter(|r| r.stage.route_kind != StageKind::Road).collect();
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
        let b = &tunnel.route_chains_for(&runs[0], 0).unwrap()[1];
        assert_eq!((b.leaf_flags, b.lift.as_ref().map(|l| l.statics[7]), b.leaf.statics[6]), (crate::curve::TUNNEL_FLAGS, Some(30.0), 40.0));
        // Refused: off the apart part, over a rail stretch, hidden ones left out.
        let mut early = layout.clone();
        early.branches[0].sections[0] = ShapeSection { from: 50.0, to: 250.0, ..early.branches[0].sections[0] };
        assert!(early.track().is_err());
        let mut railed = layout.clone();
        railed.branches[0].rails.push(crate::generate::RailSection { from: middle - 50.0, to: middle + 60.0, rails: Rails::None, hidden: false });
        assert!(railed.track().is_err());
        let mut hidden = layout.clone();
        hidden.branches[0].sections[0].hidden = true;
        assert!(hidden.active().track().unwrap().runs().iter().all(|r| r.stage.route_kind == StageKind::Road));
    }

    #[test]
    fn a_branch_inside_a_cylinder_section_forks_the_cylinder() {
        use crate::generate::{CYLINDER_FLAGS, Shape, ShapeSection, StageKind};
        let mut layout: crate::layout::Layout = serde_json::from_str(include_str!("../../../../examples/layouts/demo-branches.json")).unwrap();
        let plain = layout.track().unwrap();
        let (from, to) = (layout.branches[0].from, layout.branches[0].to);
        // A cylinder section reaching 150 either side of branch 0.
        layout.sections.push(ShapeSection { from: from - 150.0, to: to + 150.0, shape: Shape::Cylinder { radius: 40.0 }, transition: 100.0, hidden: false });
        let track = layout.track().unwrap();
        let runs: Vec<_> = track.runs().into_iter().filter(|r| r.stage.branch == Some(0)).collect();
        assert!(!runs.is_empty() && runs.iter().all(|r| r.stage.kind == StageKind::Tube));
        // Both routes are the cylinder; three records per junction node, as on road.
        for run in &runs {
            let routes = track.route_chains_for(run, 0).unwrap();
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
        assert!(track.branch_barriers(0, 16.0).unwrap().iter().all(|p| p.1 == Rails::None), "no barriers in a tube");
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
        assert_eq!(track.pit_strips(&layout.effects, 0.5).len(), lanes.len());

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
        track.branch_barriers(k, 16.0).unwrap()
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
