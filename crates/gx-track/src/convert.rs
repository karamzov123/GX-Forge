//! An in-game course's own road as a road of normal points.
//!
//! The course's segments are read back into what a layout has: control
//! points with bank and width, tubes, rails, raised stretches, second
//! routes, strips and pads. What a layout cannot say is left out and named
//! (working notes "2026-12-27-skies-and-course-starts-design").

use crate::curve::{SegmentChain, apply};
use crate::edit::{ROUTE_FLAG, segment_curves};
use crate::generate::{Branch, DashPlate, Effects, GapSection, LOOP_TIME, MIN_BRANCH, MIN_SECTION, ProfileKind, ProfileSection, RAIL_LEFT, RAIL_RIGHT, RailSection, Rails, RecoverStrip, RoutePoint, Shape, ShapeSection, Side, SurfacePatch, TubeSize};
use crate::layout::{Layout, LayoutPoint, Road, RoadLook, SplineKind};
use crate::refit::{LapMap, RefitError};
use crate::roads::RoadId;
use crate::warp::{Frame, frame};
use gx_formats::coli_layout::{SURFACE_DAMAGE, SURFACE_DASH, SURFACE_DIRT, SURFACE_RECOVER, SURFACE_SLIP, SurfacePolygon, TrackGraph, TrackSegment};

/// Segment flags of the road shapes a machine drives on.
const DRIVEN: u32 = 0x03E0_0000;
const PROFILE: u32 = 0x0020_0000;
const TUNNEL: u32 = 0x0040_0000;
const HALF_TUBE: u32 = 0x0080_0000;
const TUBE: u32 = 0x0100_0000;
/// A rail that stands in a frame of its own: a square corner's.
const CORNER: u32 = 0x3000;
/// Strips on the road, and the surface layers that do the same (the strips'
/// meaning: main.rel `fn_1_1B010` ors these bits into the ground's flags).
const STRIPS: [(u32, usize); 4] = [(0x0010_0000, SURFACE_RECOVER), (0x0008_0000, SURFACE_SLIP), (0x0004_0000, SURFACE_DIRT), (0x0002_0000, SURFACE_DAMAGE)];

/// How far the converted road may be from the course's (units).
pub const TOLERANCE: f64 = 2.0;
/// An edge may be this much farther off than the middle (as a share).
const EDGE: f64 = 0.33;
/// Most control points a converted lap gets.
const MOST_POINTS: usize = 480;
/// Farther above or below the road than this, a pad is not on it.
const ON_ROAD: f64 = 12.0;

/// How far before and after a jump's lap distance its two points are.
const JUMP: f64 = 0.01;

/// The road of one node along one route.
pub(crate) struct Lane<'a> {
    root: usize,
    times: (f32, f32),
    pub(crate) at: (f64, f64),
    chain: SegmentChain,
    flags: u32,
    leaf: &'a TrackSegment,
    /// A raised road's chain with its rise.
    raise: Option<SegmentChain>,
    /// Strips and the chain they hang under.
    strips: Vec<(&'a TrackSegment, SegmentChain)>,
    /// The routes at a fork (1: none).
    pub(crate) routes: usize,
    /// Its node's checkpoint records (1: one way through).
    pub(crate) records: usize,
    /// How far round its wall the tube is driven at its two ends (degrees).
    round: (f64, f64),
}

/// The lane of `root` along its `route`th route, or `None`: no road there.
fn lane_of(root: &TrackSegment, route: usize) -> Option<Lane<'_>> {
    let (mut chain, mut current, mut routes) = (SegmentChain::default(), root, 1);
    let mut strips = Vec::new();
    loop {
        let flags = current.flags();
        if flags & DRIVEN != 0 {
            let mut raise = None;
            // A raised road follows the chain above its leaf, whose scale y
            // is how far it rises: down to nothing and below.
            if flags & DRIVEN == PROFILE {
                raise = Some(chain.clone());
                if let Some(last) = chain.segments.last_mut() {
                    last.channels[1].keys.clear();
                    last.statics[1] = 1.0;
                }
            } else {
                chain.segments.push(segment_curves(current));
            }
            let under = SegmentChain { segments: chain.segments.clone(), leaf_flags: 0 };
            strips.extend(current.children.iter().filter(|c| c.flags() & 0x001E_0000 != 0).map(|c| (c, under.clone())));
            chain.leaf_flags = flags;
            return Some(Lane { root: 0, times: (0.0, 0.0), at: (0.0, 0.0), chain, flags, leaf: current, raise, strips, routes, records: 1, round: (0.0, 0.0) });
        }
        chain.segments.push(segment_curves(current));
        let forks: Vec<&TrackSegment> = current.children.iter().filter(|c| c.flags() & ROUTE_FLAG != 0).collect();
        let next = if forks.is_empty() {
            strips.extend(current.children.iter().filter(|c| c.flags() & DRIVEN == 0 && c.flags() & 0x001E_0000 != 0).map(|c| (c, chain.clone())));
            current.children.iter().find(|c| drivable(c))
        } else {
            routes = forks.len();
            forks.get(route.min(forks.len() - 1)).copied()
        };
        current = next?;
    }
}

/// The chain of `root`'s flat or raised road, whose scale is the road's
/// width, and whether it is raised.
pub(crate) fn road_chain(root: &TrackSegment) -> Option<(SegmentChain, bool)> {
    lane_of(root, 0).filter(|lane| lane.flags & (TUBE | HALF_TUBE | TUNNEL) == 0).map(|lane| (lane.chain, lane.flags & DRIVEN == PROFILE))
}

fn drivable(segment: &TrackSegment) -> bool {
    segment.flags() & DRIVEN != 0 || segment.children.iter().any(drivable)
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|k| a[k] - b[k])
}

fn apart(a: [f64; 3], b: [f64; 3]) -> f64 {
    dot(sub(a, b), sub(a, b)).sqrt()
}

fn length(v: [f64; 3]) -> f64 {
    dot(v, v).sqrt()
}

impl Lane<'_> {
    fn time(&self, s: f64) -> f32 {
        let share = if self.at.1 > self.at.0 { ((s - self.at.0) / (self.at.1 - self.at.0)).clamp(0.0, 1.0) } else { 0.0 };
        self.times.0 + (self.times.1 - self.times.0) * share as f32
    }

    /// The course's frame at `s`, its origin on the surface that is driven
    /// on (a tube's own is its middle).
    pub(crate) fn floor(&self, s: f64) -> Option<Frame> {
        let t = self.time(s);
        let mut f = crate::refit::right_side_up(frame(&self.chain, t)?);
        if self.round != (0.0, 0.0) {
            let share = if self.at.1 > self.at.0 { ((s - self.at.0) / (self.at.1 - self.at.0)).clamp(0.0, 1.0) } else { 0.0 };
            let (sin, cos) = (self.round.0 + (self.round.1 - self.round.0) * share).to_radians().sin_cos();
            let (right, up) = (f.right, f.up);
            f.right = std::array::from_fn(|k| right[k] * cos - up[k] * sin);
            f.up = std::array::from_fn(|k| up[k] * cos + right[k] * sin);
        }
        if self.flags & (TUBE | HALF_TUBE | TUNNEL) != 0 {
            let radius = length(apply(self.chain.world(t).0, [0.0, 1.0, 0.0])) / 2.0;
            let down = if self.flags & 1 != 0 { radius } else { -radius };
            f.origin = std::array::from_fn(|k| f.origin[k] + down * f.up[k]);
            // (A tube's own width says nothing about the road it opens into.)
            if self.flags & TUBE != 0 {
                f.width = f.width.min(2.0 * radius);
            }
        }
        Some(f)
    }

    /// Where its line is at `s`.
    pub(crate) fn origin(&self, s: f64) -> [f64; 3] {
        self.chain.world(self.time(s)).1
    }

    /// Flat road with nothing beside it.
    pub(crate) fn is_plain(&self) -> bool {
        self.routes == 1 && self.records == 1 && !self.is_shaped()
    }

    /// Whether it is a tube, a pipe or a profile.
    pub(crate) fn is_shaped(&self) -> bool {
        self.flags & (TUBE | HALF_TUBE | TUNNEL | PROFILE) != 0
    }

    /// The tube's radius at `s`.
    fn radius(&self, s: f64) -> f64 {
        length(apply(self.chain.world(self.time(s)).0, [0.0, 1.0, 0.0])) / 2.0
    }

    /// A tube's width, depth and how much of the circle it has, at `s`.
    fn cut(&self, s: f64) -> (f64, f64, f64) {
        let t = self.time(s);
        let m = self.chain.world(t).0;
        let open = self.leaf.children.iter().find(|c| c.flags() & 0xffff == 2).map(|c| length(apply(SegmentChain { segments: vec![segment_curves(c)], leaf_flags: 0 }.world(t).0, [0.0, 1.0, 0.0])));
        (length(apply(m, [1.0, 0.0, 0.0])), length(apply(m, [0.0, 1.0, 0.0])), if self.flags & HALF_TUBE != 0 { open.unwrap_or(0.5) } else { 1.0 })
    }

    fn rails(&self) -> Rails {
        match self.flags & (RAIL_LEFT | RAIL_RIGHT) {
            0 => Rails::None,
            RAIL_LEFT => Rails::Left,
            RAIL_RIGHT => Rails::Right,
            _ => Rails::Both,
        }
    }
}

/// How far round (degrees) the tube `lane` at `s` the road `next` lies that
/// goes on there at `t`: 0 where it lies elsewhere.
fn around(lane: &Lane, s: f64, next: &Lane, t: f64) -> f64 {
    let (Some(middle), Some(own), Some(other)) = (frame(&lane.chain, lane.time(s)), lane.floor(s), next.floor(t)) else { return 0.0 };
    let to = sub(other.origin, middle.origin);
    let radius = lane.radius(s);
    let square = length(std::array::from_fn(|k| to[k] - dot(to, own.forward) * own.forward[k]));
    if lane.flags & 1 != 0 || (square - radius).abs() > 0.25 * radius || dot(to, other.up) > -0.7 * square {
        return 0.0;
    }
    dot(other.up, own.right).atan2(dot(other.up, own.up)).to_degrees()
}

/// The nodes' lanes in lap order along one route.
pub(crate) struct Lanes<'a>(pub(crate) Vec<Lane<'a>>);

impl<'a> Lanes<'a> {
    pub(crate) fn new(graph: &'a TrackGraph, route: usize) -> Result<Lanes<'a>, RefitError> {
        let mut lanes = Vec::new();
        for (n, node) in graph.nodes.iter().enumerate() {
            let (record, root) = (node.checkpoints.first().ok_or(RefitError::Unmodelled(n))?, graph.roots.get(node.root).ok_or(RefitError::Unmodelled(n))?);
            let value = |at: usize| f32::from_be_bytes([record[at], record[at + 1], record[at + 2], record[at + 3]]);
            let lane = lane_of(root, route).ok_or(RefitError::Unmodelled(n))?;
            lanes.push(Lane { root: node.root, records: node.checkpoints.len(), times: (value(0), value(4)), at: (f64::from(value(0x40)), f64::from(value(0x44))), ..lane });
        }
        let mut lanes = Lanes(lanes);
        lanes.wind();
        Ok(lanes)
    }

    /// A tube may be left elsewhere on its wall than it is entered: the road
    /// winds round from the one place to the other on the way.
    fn wind(&mut self) {
        let tube = |lane: &Lane| lane.flags & TUBE != 0;
        let mut i = 0;
        while i < self.0.len() {
            let end = (i..self.0.len()).take_while(|&k| tube(&self.0[k])).last();
            let Some(end) = end else {
                i += 1;
                continue;
            };
            if let (true, Some((before, after))) = (i > 0, (i > 0).then(|| self.0.get(end + 1).map(|after| (&self.0[i - 1], after))).flatten()) {
                let entered = around(&self.0[i], self.0[i].at.0, before, before.at.1);
                let leaving = around(&self.0[end], self.0[end].at.1, after, after.at.0);
                // (Less is a bend in the road like any other.)
                if entered.abs().max(leaving.abs()) > 90.0 {
                    let (from, to) = (self.0[i].at.0, self.0[end].at.1);
                    let turn = |s: f64| {
                        let f = ((s - from) / (to - from).max(1e-6)).clamp(0.0, 1.0);
                        entered + (leaving - entered) * f * f * (3.0 - 2.0 * f)
                    };
                    for lane in &mut self.0[i..=end] {
                        lane.round = (turn(lane.at.0), turn(lane.at.1));
                    }
                }
            }
            i = end + 1;
        }
    }

    /// Half the road at `s`, or round a tube's wall to its edge.
    fn half_across(&self, s: f64) -> Option<f64> {
        let lane = self.at(s)?;
        if lane.flags & (TUBE | HALF_TUBE) != 0 {
            let (width, depth, closed) = lane.cut(s);
            return Some(std::f64::consts::PI * closed * width.max(depth) / 2.0);
        }
        Some(self.floor(s)?.width / 2.0)
    }

    fn at(&self, s: f64) -> Option<&Lane<'a>> {
        self.0.get(self.0.partition_point(|lane| lane.at.1 <= s).min(self.0.len().saturating_sub(1)))
    }

    fn floor(&self, s: f64) -> Option<Frame> {
        self.at(s)?.floor(s)
    }

    /// Lap distances where the road ends in the air and goes on elsewhere.
    fn jumps(&self) -> Vec<f64> {
        // (Where road becomes tube only one of the two goes elsewhere: the
        // floor, or the line it is measured from.)
        let floor = |lane: &Lane, s: f64| lane.floor(s).map(|f| f.origin);
        let line = |lane: &Lane, s: f64| frame(&lane.chain, lane.time(s)).map(|f| f.origin);
        let leaps = |a: Option<[f64; 3]>, b: Option<[f64; 3]>| matches!((a, b), (Some(a), Some(b)) if apart(a, b) > 3.0);
        self.0
            .windows(2)
            .filter(|pair| {
                let (a, b) = ((&pair[0], pair[0].at.1), (&pair[1], pair[1].at.0));
                leaps(floor(a.0, a.1), floor(b.0, b.1)) && leaps(line(a.0, a.1), line(b.0, b.1))
            })
            .map(|pair| pair[0].at.1)
            .collect()
    }

    /// Every place where the road's surface leaps, and what becomes of it.
    pub(crate) fn leaps(&self, lap: f64) -> Vec<Leap> {
        let jumps = self.jumps();
        let found: Vec<(f64, Frame, Frame)> = self
            .0
            .windows(2)
            .filter_map(|pair| {
                let (end, start) = (pair[0].floor(pair[0].at.1)?, pair[1].floor(pair[1].at.0)?);
                (apart(end.origin, start.origin) > 3.0).then_some((pair[0].at.1, end, start))
            })
            .collect();
        // The racers stand level behind the start line: a step on the line
        // is a slope after it.
        let line = self.raised_start().and_then(|end| {
            let next = found.first().map_or(lap, |f| f.0);
            Some(Leap { flown: false, ..Leap::new(0.0, &end, &self.floor(0.0)?, [0.0, 0.45 * next], false) })
        });
        let rest = (0..found.len())
            .map(|i| {
                let (at, end, start) = &found[i];
                let last = i.checked_sub(1).map_or(0.0, |k| found[k].0);
                let next = found.get(i + 1).map_or(lap, |f| f.0);
                Leap::new(*at, end, start, [0.45 * (at - last), 0.45 * (next - at)], jumps.contains(at))
            });
        line.into_iter().chain(rest).collect()
    }

    /// Where the new road goes at lap distance `s`. At a jump it runs on
    /// straight for a little, and comes in straight, so that it does not bend
    /// down before its edge: machines would dive, not fly.
    fn place(&self, s: f64, leaps: &[Leap]) -> Option<Frame> {
        if s <= 0.0 {
            return self.raised_start().or(self.floor(0.0));
        }
        // Past the end of a one-way course: road to run out on, and the road
        // that the racers stand on before the start.
        if let Some(over) = self.0.last().map(|last| s - last.at.1).filter(|over| *over > 0.5) {
            let (at, ahead) = if over < 1.5 { (self.floor(s)?, f64::from(crate::goal::RUN_OUT) + 20.0) } else { (self.floor(0.0)?, -crate::layout::GRID_APRON) };
            return Some(Frame { origin: std::array::from_fn(|k| at.origin[k] + ahead * at.forward[k]), ..at });
        }
        let same = |a: f64| (a - s).abs() < JUMP / 10.0;
        let Some(leap) = leaps.iter().find(|j| j.flown && (same(j.from - JUMP / 2.0) || same(j.to + JUMP / 2.0))) else { return self.floor(s) };
        let (end, start) = (self.floor(leap.from - JUMP)?, self.floor(leap.to + JUMP)?);
        let lead = (0.3 * apart(end.origin, start.origin)).min(60.0);
        let (at, beside) = if same(leap.from - JUMP / 2.0) { (end, self.floor(leap.from - 8.0)?) } else { (start, self.floor(leap.to + 8.0)?) };
        let way = sub(at.origin, beside.origin);
        let l = length(way).max(1e-6);
        Some(Frame { origin: std::array::from_fn(|k| at.origin[k] + way[k] / l * lead), ..at })
    }

    /// Whether the course ends far from where it begins, as some story
    /// chapters do: it is no lap.
    fn one_way(&self) -> bool {
        self.0.last().and_then(|last| last.floor(last.at.1)).zip(self.floor(0.0)).is_some_and(|(end, start)| apart(end.origin, start.origin) > ELSEWHERE)
    }

    /// The end of the lap, when it is not where the lap begins.
    fn raised_start(&self) -> Option<Frame> {
        if self.one_way() {
            return None;
        }
        let last = self.0.last()?;
        let (end, start) = (last.floor(last.at.1)?, self.floor(0.0)?);
        (apart(end.origin, start.origin) > 3.0).then_some(end)
    }

    /// Runs of nodes with the same `key`: (key, from, to), lap distances.
    pub(crate) fn runs<K: PartialEq>(&self, key: impl Fn(&Lane) -> K) -> Vec<(K, f64, f64)> {
        let mut runs: Vec<(K, f64, f64)> = Vec::new();
        for lane in &self.0 {
            let own = key(lane);
            match runs.last_mut() {
                Some(last) if last.0 == own => last.2 = lane.at.1,
                _ => runs.push((own, lane.at.0, lane.at.1)),
            }
        }
        runs
    }
}

/// Where the course's road leaps: it ends at lap distance `at` and goes on
/// elsewhere. A road through both ends as they are would be a wall there, so
/// the new one leaves the old at `from` and meets it again at `to`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Leap {
    at: f64,
    pub(crate) from: f64,
    pub(crate) to: f64,
    /// Machines fly over it: no road between the two.
    pub(crate) flown: bool,
}

/// A drop of more than this is flown over, not driven down.
const FLOWN: f64 = 45.0;
/// (Up to 30 degrees.) Machines fall the way their road leans: past one that
/// leans otherwise.
const ALIKE: f64 = 0.866;
/// Stretches with different barriers do not touch.
const APART: f32 = 0.05;

/// A course that ends farther than this from its start is no lap.
const ELSEWHERE: f64 = 300.0;

/// How far beyond the edge the road under a jump begins.
const LANDING: f64 = 80.0;

impl Leap {
    /// The leap from `end` to `start`, when up to `before` and `after` of the
    /// road on either side can be given to it. `both`: the line the road is
    /// measured from leaps too.
    fn new(at: f64, end: &Frame, start: &Frame, [before, after]: [f64; 2], both: bool) -> Leap {
        let v = sub(start.origin, end.origin);
        let ahead = dot(v, end.forward);
        let aside = length(std::array::from_fn(|k| v[k] - ahead * end.forward[k]));
        let down = -dot(v, end.up);
        let falls = down > 0.7 * aside;
        let alike = dot(end.up, start.up) > ALIKE;
        let flown = both && (aside < 3.0 || (falls && down > FLOWN && alike));
        // The game pulls machines down to road that is under them: the lower
        // road begins almost where the upper one ends, as the course's does.
        if flown {
            let length = |landing: f64| (landing.min(1.2 * aside) - ahead).max(0.0);
            let after = length(LANDING).min(after);
            // (Right before the start line there is little road after it:
            // half of that will do then, for it costs road before the edge.)
            return Leap { at, from: at - (length(LANDING / 2.0) - after).clamp(0.0, before), to: at + after, flown };
        }
        let (steep, share) = if falls { (2.5, 0.0) } else { (3.5, 0.5) };
        let length = (steep * aside - ahead).max(0.0);
        let after = (length * (1.0 - share)).min(after);
        // (Right before the start line there is little road after it.)
        Leap { at, from: at - (length - after).min(before), to: at + after, flown }
    }

    fn covers(&self, s: f64) -> bool {
        (self.from - 2.0 * JUMP..self.to + 2.0 * JUMP).contains(&s) && self.to - self.from > 1.0
    }
}

/// The converted lap: control points on the course's road, and where each of
/// them is on the course's lap.
struct Traced {
    points: Vec<LayoutPoint>,
    at: Vec<f64>,
}

/// Cross-sections turned less than this (degrees) lie along the road.
const ASKEW: f64 = 3.0;

fn trace(lanes: &Lanes, leaps: &[Leap], lap: f64, at: &[f64]) -> Option<Traced> {
    let mut out = Traced { points: Vec::new(), at: Vec::new() };
    let mut frames = Vec::new();
    for &s in at {
        let f = lanes.place(s, leaps)?;
        let point = LayoutPoint { x: f.origin[0] as f32, y: f.origin[1] as f32, z: f.origin[2] as f32, bank: 0.0, width: Some((f.width as f32).clamp(10.0, 1000.0)), pitch: None, turn: None };
        let place = |p: &LayoutPoint| [p.x, p.y, p.z].map(f64::from);
        let close = |q: Option<&LayoutPoint>| q.is_some_and(|q| apart(place(q), place(&point)) < 2.0);
        if close(out.points.last()) || (s > lap - 60.0 && close(out.points.first())) {
            continue;
        }
        out.points.push(point);
        out.at.push(s);
        frames.push(f);
    }
    // The course's cross-sections may stand askew, most of all around square
    // corners: how far is said there, and beside there.
    let headings = crate::layout::headings(&out.points, SplineKind::Cubic);
    let turns: Vec<Option<f64>> = frames.iter().zip(&headings).map(|(f, &heading)| Some(crate::fine::turn_of(heading, f.forward, f.up)).filter(|turn| turn.abs() < 80.0)).collect();
    let n = out.points.len();
    let askew = |i: usize| turns[i % n].is_some_and(|turn| turn.abs() > ASKEW);
    let mut stands = Vec::new();
    for (i, f) in frames.iter().enumerate() {
        let turn = turns[i].filter(|_| askew(i) || askew(i + 1) || askew(i + n - 1));
        let (forward, right) = crate::fine::unturned(f.forward, f.right, turn.unwrap_or(0.0));
        out.points[i].turn = turn.map(|turn| turn as f32);
        out.points[i].bank = crate::fine::bank_along(headings[i], right) as f32;
        let own = forward[1].clamp(-1.0, 1.0).asin().to_degrees();
        stands.push((f.up[1] > 0.5 && own.abs() < 60.0).then_some(own));
    }
    // On many hills they stand upright: said where they do not look along
    // the road, and beside there. (Not in loops: there is no "up" there.)
    let up = |v: [f64; 3]| (v[1] / length(v).max(1e-9)).clamp(-1.0, 1.0).asin().to_degrees();
    let differs: Vec<bool> = (0..n).map(|i| stands[i].is_some_and(|own| (own - up(headings[i])).abs() > 1.0)).collect();
    for i in 0..n {
        if differs[i] || differs[(i + 1) % n] || differs[(i + n - 1) % n] {
            out.points[i].pitch = stands[i].map(|own| own as f32);
        }
    }
    Some(out)
}

/// Points for the lap, more where the road through them strays.
fn fit(lanes: &Lanes, leaps: &[Leap], lap: f64) -> Result<Traced, RefitError> {
    let bad = RefitError::Shape("the course's road cannot be read");
    let spans = ((lap / 100.0).round() as usize).clamp(8, MOST_POINTS / 2);
    let mut at: Vec<f64> = (0..spans).map(|i| lap * i as f64 / spans as f64).collect();
    // Both ends of the road at a leap are points.
    at.retain(|s| !leaps.iter().any(|j| (j.from - 15.0..j.to + 15.0).contains(s)));
    at.extend(leaps.iter().flat_map(|j| [(j.from - JUMP).max(0.0), j.to + JUMP]));
    at.extend(leaps.iter().filter(|j| j.flown).flat_map(|j| [j.from - JUMP / 2.0, j.to + JUMP / 2.0]));
    if lanes.one_way() {
        at.extend([lap, lap + 1.0, lap + 2.0]);
    }
    at.sort_by(f64::total_cmp);
    loop {
        let Some(traced) = trace(lanes, leaps, lap, &at) else { return Err(bad) };
        let mut layout = Layout::bare(traced.points.clone(), 90.0);
        layout.fine = true;
        let Some(path) = layout.path_of(RoadId::Lap, 4.0) else { return Err(bad) };
        // How far the road has turned to its right, about its own up.
        let mut swung = vec![0.0; path.samples.len()];
        for (k, pair) in path.samples.windows(2).enumerate() {
            let v = |v: [f32; 3]| v.map(f64::from);
            swung[k + 1] = swung[k] + crate::fine::swing(v(pair[0].tangent), v(pair[0].right), v(pair[1].tangent));
        }
        let swung_at = |d: f32| {
            let i = path.samples.partition_point(|p| p.distance <= d).clamp(1, path.samples.len() - 1);
            let (a, b) = (path.samples[i - 1].distance, path.samples[i].distance);
            swung[i - 1] + (swung[i] - swung[i - 1]) * f64::from(((d - a) / (b - a).max(1e-6)).clamp(0.0, 1.0))
        };
        // The worst place of every span that is off.
        let mut more = Vec::new();
        for (i, &from) in traced.at.iter().enumerate() {
            let to = traced.at.get(i + 1).copied().unwrap_or(lap.max(from));
            let (d0, d1) = (path.point_distances[i], path.point_distances.get(i + 1).copied().unwrap_or(path.length));
            let on = &path.samples[path.samples.partition_point(|p| p.distance < d0 - 12.0)..path.samples.partition_point(|p| p.distance <= d1 + 12.0)];
            let steps = ((to - from) / 6.0).ceil().clamp(2.0, 200.0) as usize;
            let mut worst = (TOLERANCE * 0.75, None);
            for k in 1..steps {
                let s = from + (to - from) * k as f64 / steps as f64;
                let Some(f) = lanes.floor(s).filter(|_| !leaps.iter().any(|j| j.covers(s))) else { continue };
                let Some(p) = on.iter().min_by(|a, b| apart(a.position.map(f64::from), f.origin).total_cmp(&apart(b.position.map(f64::from), f.origin))) else { continue };
                // (Along the road the samples are 4 apart: across it counts.)
                let away = sub(f.origin, p.position.map(f64::from));
                let t = p.tangent.map(f64::from);
                let centre = length(std::array::from_fn(|k| away[k] - dot(away, t) * t[k]));
                // How far apart the edges are, seen along the road: a course's
                // cross-sections may stand askew.
                let flat = |v: [f64; 3]| -> [f64; 3] {
                    let on: [f64; 3] = std::array::from_fn(|k| v[k] - dot(v, t) * t[k]);
                    let l = length(on).max(1e-6);
                    on.map(|x| x / l)
                };
                let (ours, theirs) = (flat(p.right.map(f64::from)), flat(f.right));
                let edge = length(std::array::from_fn(|k| ours[k] * f64::from(p.width) - theirs[k] * f.width)) / 2.0;
                // And how far it stands from where the road's turns to
                // between the points, both from the way the road goes on.
                let ours = match (traced.points[i].turn, traced.points[(i + 1) % traced.points.len()].turn) {
                    (Some(a), Some(b)) => {
                        let (a, b) = (f64::from(a) + swung_at(d0), f64::from(b) + swung_at(d1));
                        a + (b - a) * f64::from((p.distance - d0) / (d1 - d0).max(1e-6)) - swung_at(p.distance)
                    }
                    _ => 0.0,
                };
                let askew = (crate::fine::turn_of(t, f.forward, f.up) - ours).abs();
                let askew = if askew > ASKEW { askew.min(90.0).to_radians().sin() * f.width / 2.0 } else { 0.0 };
                let off = centre.max(edge * EDGE).max(askew * EDGE);
                if off > worst.0 && s - from >= 4.0 && to - s >= 4.0 {
                    worst = (off, Some((off, s)));
                }
            }
            more.extend(worst.1);
        }
        more.sort_by(|a, b| b.0.total_cmp(&a.0));
        more.truncate(MOST_POINTS.saturating_sub(at.len()));
        if more.is_empty() {
            return Ok(traced);
        }
        at.extend(more.iter().map(|m| m.1));
        at.sort_by(f64::total_cmp);
    }
}

/// The course's lap distances as the new road's.
struct Along {
    old: Vec<f64>,
    new: Vec<f64>,
}

impl Along {
    fn to(&self, s: f64) -> f32 {
        let i = self.old.partition_point(|&o| o <= s).clamp(1, self.old.len() - 1);
        let (a, b) = (self.old[i - 1], self.old[i]);
        let share = if b > a { (s - a) / (b - a) } else { 0.0 };
        (self.new[i - 1] + (self.new[i] - self.new[i - 1]) * share) as f32
    }
}

impl Along {
    /// The places between `from` and `to`, as shares of both lengths, that
    /// say within a unit where all of it comes to lie.
    fn marks(&self, from: f64, to: f64) -> Vec<[f32; 2]> {
        let (a, b) = (f64::from(self.to(from)), f64::from(self.to(to)));
        let places: Vec<[f64; 2]> = std::iter::once([from, a]).chain(self.old.iter().zip(&self.new).filter(|p| *p.0 > from + 1.0 && *p.0 < to - 1.0).map(|(o, n)| [*o, *n])).chain([[to, b]]).collect();
        // Keep the place farthest off the straight way, and look on both
        // sides of it.
        let mut kept = Vec::new();
        let mut open = vec![(0, places.len() - 1)];
        while let Some((i, j)) = open.pop() {
            let (p, q) = (places[i], places[j]);
            let off = |k: &usize| (places[*k][1] - p[1] - (q[1] - p[1]) * (places[*k][0] - p[0]) / (q[0] - p[0]).max(1e-6)).abs();
            let Some(k) = (i + 1..j).max_by(|x, y| off(x).total_cmp(&off(y))).filter(|k| off(k) > 1.0) else { continue };
            kept.push(k);
            open.extend([(i, k), (k, j)]);
        }
        kept.sort_unstable();
        kept.into_iter().map(|k| [((places[k][0] - from) / (to - from)) as f32, ((places[k][1] - a) / (b - a)) as f32]).collect()
    }
}

/// A rectangle on a route: distances along the course's lap, middle and
/// width across in units.
#[derive(Debug, Clone, Copy)]
struct Pad {
    layer: usize,
    from: f64,
    to: f64,
    middle: f64,
    width: f64,
    /// Half the road's width there.
    half: f64,
}

impl Pad {
    /// Joins `next` when it goes on where this ends.
    fn join(&mut self, next: &Pad) -> bool {
        let same = self.layer == next.layer && (next.from - self.to).abs() < 3.0 && (next.middle - self.middle).abs() < 2.0 && (next.width - self.width).abs() < 3.0 && (next.half - self.half).abs() < 0.1 * self.half;
        if same {
            self.to = self.to.max(next.to);
        }
        same
    }
}

fn joined(mut pads: Vec<Pad>) -> Vec<Pad> {
    pads.sort_by(|a, b| a.layer.cmp(&b.layer).then(a.middle.round().total_cmp(&b.middle.round())).then(a.from.total_cmp(&b.from)));
    let mut out: Vec<Pad> = Vec::new();
    for pad in pads {
        if !out.last_mut().is_some_and(|last| last.join(&pad)) {
            out.push(pad);
        }
    }
    out.sort_by(|a, b| a.from.total_cmp(&b.from));
    out
}

/// The strips that are segments of the road.
fn strips(lanes: &Lanes) -> Vec<Pad> {
    let mut pads = Vec::new();
    for lane in &lanes.0 {
        for (strip, under) in &lane.strips {
            let Some(layer) = STRIPS.iter().find(|s| strip.flags() & s.0 != 0).map(|s| s.1) else { continue };
            let curves = segment_curves(strip);
            let keys = curves.channels.iter().flat_map(|c| c.keys.iter().map(|k| k.time));
            let (t0, t1) = keys.fold((f32::MAX, f32::MIN), |(lo, hi), t| (lo.min(t), hi.max(t)));
            let (t0, t1) = if t0 <= t1 { (t0.max(lane.times.0), t1.min(lane.times.1)) } else { lane.times };
            if t1 - t0 < 1e-4 {
                continue;
            }
            let mut chain = under.clone();
            chain.segments.push(curves);
            let whole = f64::from(lane.times.1 - lane.times.0).max(1e-9);
            let s = |t: f32| lane.at.0 + (lane.at.1 - lane.at.0) * f64::from(t - lane.times.0) / whole;
            let pieces = ((s(t1) - s(t0)) / 40.0).ceil().clamp(1.0, 40.0) as usize;
            for k in 0..pieces {
                let time = |k: f32| t0 + (t1 - t0) * k / pieces as f32;
                let middle = time(k as f32 + 0.5);
                let (Some(road), (m, origin)) = (frame(&lane.chain, middle), chain.world(middle)) else { continue };
                let width = length(apply(m, [1.0, 0.0, 0.0]));
                if width > 0.5 {
                    pads.push(Pad { layer, from: s(time(k as f32)), to: s(time(k as f32 + 1.0)), middle: dot(sub(origin, road.origin), road.right), width, half: if lane.flags & (TUBE | HALF_TUBE) != 0 { let (w, d, closed) = lane.cut(s(middle)); std::f64::consts::PI * closed * w.max(d) / 2.0 } else { road.width / 2.0 } });
                }
            }
        }
    }
    joined(pads)
}

/// Where a point is on a route: lap distance, across (units; round the wall
/// in a tube) and above.
struct Locator<'a, 'b> {
    lanes: &'a Lanes<'b>,
    samples: Vec<(f64, Frame)>,
}

impl<'a, 'b> Locator<'a, 'b> {
    fn new(lanes: &'a Lanes<'b>, lap: f64) -> Self {
        let count = (lap / 6.0).ceil().max(1.0) as usize;
        Self { lanes, samples: (0..count).filter_map(|i| lanes.floor(lap * i as f64 / count as f64).map(|f| (lap * i as f64 / count as f64, f))).collect() }
    }

    /// Lap distance and place in the cross-section nearest `p`, looked for
    /// among the samples that `p`'s height is near.
    fn locate(&self, p: [f64; 3]) -> Option<(f64, f64, f64)> {
        let mut best: Option<(f64, f64, f64, f64)> = None;
        for (s, f) in &self.samples {
            let d = sub(p, f.origin);
            let ahead = dot(d, f.forward);
            if ahead.abs() > 5.0 {
                continue;
            }
            let lane = self.lanes.at(*s)?;
            let (mut across, mut above) = (dot(d, f.right), dot(d, f.up));
            if lane.flags & (TUBE | HALF_TUBE) != 0 {
                let (a, b, _) = lane.cut(*s);
                let (a, b) = ((a / 2.0).max(1.0), b / 2.0);
                let rise = if lane.flags & 1 != 0 { -above } else { above };
                // (A shallow half pipe is all but flat.)
                let angle = if b < 0.2 * a { (across / a).clamp(-1.0, 1.0).asin() } else { (across / a).atan2(1.0 - rise / b) };
                above = (across - a * angle.sin()).hypot(rise - b * (1.0 - angle.cos()));
                across = angle * a.max(b);
            }
            let cost = above.abs() + (across.abs() - f.width / 2.0).max(0.0) + ahead.abs() * 0.1;
            if best.is_none_or(|b| cost < b.3) {
                best = Some((*s + ahead, across, above, cost));
            }
        }
        best.filter(|b| b.3 < 40.0).map(|b| (b.0, b.1, b.2))
    }
}

/// `polygons` as pads on the route, and how many are not on it.
fn pads(locator: &Locator, polygons: &[SurfacePolygon], lap: f64) -> (Vec<Pad>, Vec<SurfacePolygon>) {
    let (mut pads, mut off) = (Vec::new(), Vec::new());
    // Polygons that share a corner and a layer are one plate.
    let key = |v: &[f32; 3]| v.map(|x| (x * 4.0).round() as i64);
    let mut groups: Vec<Vec<usize>> = Vec::new();
    let mut seen = std::collections::HashMap::<(usize, [i64; 3]), usize>::new();
    let mut parent: Vec<usize> = (0..polygons.len()).collect();
    fn top(parent: &mut [usize], mut i: usize) -> usize {
        while parent[i] != i {
            parent[i] = parent[parent[i]];
            i = parent[i];
        }
        i
    }
    for (i, p) in polygons.iter().enumerate() {
        for v in &p.vertices {
            match seen.get(&(p.layer, key(v))) {
                Some(&j) => {
                    let (a, b) = (top(&mut parent, i), top(&mut parent, j));
                    parent[a] = b;
                }
                None => {
                    seen.insert((p.layer, key(v)), i);
                }
            }
        }
    }
    let mut of = std::collections::HashMap::<usize, usize>::new();
    for i in 0..polygons.len() {
        let t = top(&mut parent, i);
        let g = *of.entry(t).or_insert_with(|| {
            groups.push(Vec::new());
            groups.len() - 1
        });
        groups[g].push(i);
    }
    for group in groups {
        let spot = |v: &[f32; 3]| locator.locate(v.map(f64::from)).filter(|s| s.2.abs() <= ON_ROAD);
        let rect = |of: &[usize]| -> Option<Pad> {
            let mut spots = Vec::new();
            for &i in of {
                for v in &polygons[i].vertices {
                    spots.push(spot(v)?);
                }
            }
            let first = spots.first()?.0;
            // (Counting on over the start line.)
            for s in &mut spots {
                s.0 = first + (s.0 - first + lap / 2.0).rem_euclid(lap) - lap / 2.0;
            }
            let ends = |f: &dyn Fn(&(f64, f64, f64)) -> f64| spots.iter().map(f).fold((f64::MAX, f64::MIN), |(lo, hi), v| (lo.min(v), hi.max(v)));
            let ((from, to), (left, right)) = (ends(&|s| s.0), ends(&|s| s.1));
            let half = locator.lanes.half_across(((from + to) / 2.0).clamp(0.0, lap - 1e-3))?;
            Some(Pad { layer: polygons[of[0]].layer, from: from.max(0.0), to: to.min(lap), middle: (left + right) / 2.0, width: right - left, half }).filter(|p| p.to - p.from > 1.0 && p.width > 1.0)
        };
        let area = |of: &[usize]| -> f64 {
            of.iter()
                .map(|&i| {
                    let v: Vec<[f64; 3]> = polygons[i].vertices.iter().map(|v| v.map(f64::from)).collect();
                    (1..v.len().saturating_sub(1))
                        .map(|k| {
                            let (a, b) = (sub(v[k], v[0]), sub(v[k + 1], v[0]));
                            length([a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]) / 2.0
                        })
                        .sum::<f64>()
                })
                .sum()
        };
        match rect(&group) {
            Some(pad) if area(&group) > 0.7 * (pad.to - pad.from) * pad.width => pads.push(pad),
            Some(_) if group.len() > 1 => {
                for &i in &group {
                    match rect(&[i]) {
                        Some(pad) => pads.push(pad),
                        None => off.push(polygons[i].clone()),
                    }
                }
            }
            Some(pad) => pads.push(pad),
            None => off.extend(group.iter().map(|&i| polygons[i].clone())),
        }
    }
    (joined(pads), off)
}

/// `pads` as a road's effects; `at` turns lap distances into the road's own.
fn effects(pads: &[Pad], at: &dyn Fn(f64) -> f32) -> Effects {
    let mut out = Effects::default();
    for pad in pads {
        let (from, to) = (at(pad.from), at(pad.to));
        let (lateral, width) = ((pad.middle / pad.half) as f32, pad.width as f32);
        if to - from < 1.0 {
            continue;
        }
        match pad.layer {
            SURFACE_DASH => out.dash.push(DashPlate { at: (from + to) / 2.0, lateral, length: to - from, width, hidden: false }),
            SURFACE_RECOVER => out.recover.push(RecoverStrip { from, to, side: Side::Both, width: Some(width), lateral: Some(lateral), hidden: false }),
            layer => out.surfaces.push(SurfacePatch { layer, from, to, lateral, width, hidden: false }),
        }
    }
    out
}

/// How the tube from `from` to `to` grows and narrows: sizes at lap
/// distances (their `at` is still to be set), a step wherever one segment of
/// the course does not go on as the last one ended.
fn sizes(lanes: &Lanes, from: f64, to: f64, half: bool) -> Vec<(f64, TubeSize)> {
    type Cut = [f64; 3];
    /// Pieces of `a..b` that are straight or eased between their ends.
    fn split(at: &dyn Fn(f64) -> Option<Cut>, a: f64, b: f64, out: &mut Vec<(f64, f64, Cut, Cut, bool)>) {
        let (Some(first), Some(last)) = (at(a), at(b)) else { return };
        let mut best = (f64::MAX, true, (a + b) / 2.0);
        for straight in [false, true] {
            let mut worst = (0.0, (a + b) / 2.0);
            for k in 1..32 {
                let u = f64::from(k) / 32.0;
                let f = if straight { u } else { u * u * (3.0 - 2.0 * u) };
                let s = a + (b - a) * u;
                let Some(own) = at(s) else { continue };
                // (A hundredth of the circle counts as much as a unit.)
                let off = (0..3).map(|k| (own[k] - first[k] - (last[k] - first[k]) * f).abs() * if k == 2 { 60.0 } else { 1.0 }).fold(0.0, f64::max);
                if off > worst.0 {
                    worst = (off, s);
                }
            }
            if worst.0 < best.0 {
                best = (worst.0, straight, worst.1);
            }
        }
        let allowed = 1.0f64.max(0.015 * first[0].max(last[0]));
        let cut = best.2.clamp(a + 60.0, (b - 60.0).max(a + 60.0));
        if best.0 <= allowed || b - a < 120.0 {
            out.push((a, b, first, last, best.1));
        } else {
            split(at, a, cut, out);
            split(at, cut, b, out);
        }
    }
    let mut pieces = Vec::new();
    for (_, a, b) in lanes.runs(|lane| lane.root) {
        let (a, b) = (a.max(from), b.min(to));
        // (Too short to have a node: a step.)
        if b - a > 24.0 {
            split(&|s| lanes.at(s).map(|lane| lane.cut(s)).map(|c| [c.0, if half { c.1 } else { c.0 }, c.2]), a + 0.01, b - 0.01, &mut pieces);
        }
    }
    // Sizes that differ by less than is seen are the same one.
    let size = |cut: Cut, straight: bool| {
        let width = cut[0].max(20.0);
        let near = |x: f64, to: f64| if (x - to).abs() < 0.01 { to } else { x };
        TubeSize {
            at: 0.0,
            radius: ((width * 5.0).round() / 10.0) as f32,
            depth: half.then(|| near(cut[1] / width, 1.0)).filter(|d| *d != 1.0).map(|d| (d.min(1.5) * 200.0).round() as f32 / 200.0),
            closed: half.then(|| near(near(cut[2], 0.5), 1.0).clamp(0.5, 1.0)).filter(|c| *c != 0.5).map(|c| (c * 200.0).round() as f32 / 200.0),
            straight,
        }
    };
    let mut out: Vec<(f64, TubeSize)> = Vec::new();
    for (a, b, first, last, straight) in pieces {
        let first = size(first, straight);
        let last = size(last, false);
        let straight = straight && first != TubeSize { straight, ..last };
        let first = TubeSize { straight, ..first };
        let bare = |size: &TubeSize| TubeSize { straight: false, ..*size };
        // (Right after the last piece, not a hair on.)
        let a = out.last().map_or(a, |end| if a - end.0 < 24.1 { end.0 } else { a });
        match out.last_mut() {
            Some(end) if bare(&end.1) == bare(&first) => end.1 = first,
            _ => out.push((a, first)),
        }
        out.push((b, last));
    }
    // What stays the same for several pieces needs its ends only.
    let mut k = 1;
    while k + 1 < out.len() {
        if out[k - 1].1 == out[k].1 && out[k].1 == out[k + 1].1 {
            out.remove(k);
        } else {
            k += 1;
        }
    }
    out
}

/// The kinds a raised road can have, their rise across the road at 21 places.
fn kinds() -> [(ProfileKind, Vec<f64>); 4] {
    [ProfileKind::BankRight, ProfileKind::BankLeft, ProfileKind::Bowl, ProfileKind::Hump].map(|kind| (kind, (0..=20).map(|k| f64::from(kind.channel().evaluate(50.0 * k as f32, 0.0))).collect()))
}

/// The raised stretches of a run of raised road, and how far (units) their
/// surface is from the course's at worst.
fn profiles(lanes: &Lanes, from: f64, to: f64) -> (Vec<ProfileSection>, f64) {
    // How much of its leaf's shape the road has at `s`, and that shape.
    let row = |s: f64| -> Option<(f64, Vec<f64>)> {
        let lane = lanes.at(s)?;
        let (leaf, t) = (segment_curves(lane.leaf), lane.time(s));
        let tall = dot(apply(lane.raise.as_ref()?.world(t).0, [0.0, 1.0, 0.0]), frame(&lane.chain, t)?.up);
        // (The leaf's curves run across the road, over the root's times.)
        let keys = &leaf.channels[6].keys;
        let (t0, t1) = (keys.first()?.time, keys.last()?.time);
        Some((tall, (0..=20).map(|k| f64::from(leaf.translation(t0 + (t1 - t0) * k as f32 / 20.0)[1])).collect()))
    };
    let steps = ((to - from) / 10.0).ceil().clamp(4.0, 800.0) as usize;
    let place = |k: usize| (from + (to - from) * k as f64 / steps as f64).min(to - 1e-3);
    let rows: Vec<(f64, f64, Vec<f64>)> = (0..=steps).filter_map(|k| row(place(k)).map(|(tall, shape)| (place(k), tall, shape))).collect();
    let rise = |r: &(f64, f64, Vec<f64>)| r.2.iter().fold(0.0f64, |m, v| m.max(v.abs())) * r.1;
    let kinds = kinds();
    let (mut out, mut worst) = (Vec::new(), 0.0f64);
    let mut start = 0;
    while start < rows.len() {
        let sign = rise(&rows[start]).signum();
        // One stretch rises one way, with one shape.
        let alike = |r: &(f64, f64, Vec<f64>)| rise(r).signum() == sign && r.2.iter().zip(&rows[start].2).all(|(a, b)| (a - b).abs() < 0.05 * a.abs().max(b.abs()) + 1e-3);
        let end = rows[start..].iter().position(|r| !alike(r)).map_or(rows.len(), |n| start + n.max(1));
        let piece = &rows[start..end];
        start = end;
        let Some(top) = piece.iter().max_by(|a, b| rise(a).abs().total_cmp(&rise(b).abs())) else { continue };
        if rise(top).abs() < 1.0 {
            continue;
        }
        let want: Vec<f64> = top.2.iter().map(|v| v * top.1).collect();
        let fits = kinds.iter().map(|(kind, unit)| {
            let height = unit.iter().zip(&want).map(|(u, w)| u * w).sum::<f64>() / unit.iter().map(|u| u * u).sum::<f64>();
            (*kind, height, unit, unit.iter().zip(&want).map(|(u, w)| (u * height - w).abs()).fold(0.0, f64::max))
        });
        let Some((kind, height, unit, _)) = fits.min_by(|a, b| a.3.total_cmp(&b.3)) else { continue };
        let full = piece.iter().position(|r| rise(r).abs() > 0.9 * rise(top).abs()).unwrap_or(0);
        let falls = piece.iter().rposition(|r| rise(r).abs() > 0.9 * rise(top).abs()).unwrap_or(piece.len() - 1);
        let (a, b) = (piece[0].0, piece[piece.len() - 1].0);
        // (Smoothstep is at nine tenths after eight tenths of the way.)
        let blend = (((piece[full].0 - a) + (b - piece[falls].0)) / 2.0 / 0.8).min((b - a) / 2.0);
        let (kind, tall) = if kind == ProfileKind::Hump && height < 0.0 { (ProfileKind::Valley, -height) } else { (kind, height) };
        let section = ProfileSection { from: a as f32, to: b as f32, kind, height: tall as f32, blend: blend as f32, hidden: false };
        for r in piece {
            let share = f64::from(section.strength(r.0 as f32) / section.height) * height;
            worst = worst.max(unit.iter().zip(&r.2).map(|(u, v)| (u * share - v * r.1).abs()).fold(0.0, f64::max));
        }
        out.push(section);
    }
    (out, worst)
}

/// Lap distances of `runs` as the course names them.
fn said(from: f64, to: f64) -> String {
    format!("{from:.0} to {to:.0}")
}

/// One line for all of `places` that have the same thing said of them.
fn tell(left: &mut Vec<String>, what: &str, places: &[(f64, f64)], how: &str) {
    match places {
        [] => {}
        [(from, to)] => left.push(format!("{what} at {}{how}", said(*from, *to))),
        [(from, to), rest @ ..] => left.push(format!("{what} at {} and {} more places{how}", said(*from, *to), rest.len())),
    }
}

/// The frames of the surface that the first route of a course is driven on,
/// about every `step` units: (lap distance, frame).
pub fn driven_frames(graph: &TrackGraph, step: f64) -> Result<Vec<(f64, Frame)>, RefitError> {
    let (lap, lanes) = (LapMap::new(graph)?.length(), Lanes::new(graph, 0)?);
    let count = (lap / step).ceil().max(1.0) as usize;
    Ok((0..count).filter_map(|i| lanes.floor(lap * i as f64 / count as f64).map(|f| (lap * i as f64 / count as f64, f))).collect())
}

/// Whether the course's two roads are one, or touch, at lap distance `s`.
fn beside(lanes: &Lanes, second: &Lanes, s: f64) -> bool {
    lanes.floor(s).zip(second.floor(s)).is_some_and(|(one, two)| {
        let d = sub(two.origin, one.origin);
        dot(d, one.up).abs() <= ON_ROAD && dot(d, one.right).abs() <= (one.width + two.width) / 2.0 + ON_ROAD
    })
}

/// Points for the second road between `from` and `to` on the course's lap,
/// more where the route through them strays, and its usual width. `None`: it
/// does not leave the first road and come back to it, but hangs over it or
/// ends in the air.
fn second_road(lanes: &Lanes, second: &Lanes, leaps: &[Leap], from: f64, to: f64) -> Option<(Vec<RoutePoint>, f32)> {
    let (s0, s1) = (from + 2.0 * JUMP, to - 2.0 * JUMP);
    if !(beside(lanes, second, s0) && beside(lanes, second, s1)) {
        return None;
    }
    let ends = [lanes.floor(s0)?, lanes.floor(s1)?];
    let place = |i: usize| ends[i].origin;
    // (A matrix may stand askew: the way the road goes on is what counts.)
    let heading = |s: f64| {
        let (a, b) = (lanes.floor((s - 2.0).max(s0))?.origin, lanes.floor((s + 2.0).min(s1))?.origin);
        let d = sub(b, a);
        Some(d.map(|v| v / length(d).max(1e-9)))
    };
    let [start, end] = [(place(0), heading(s0)?), (place(1), heading(s1)?)];
    let inset = 0.12 * (to - from).min(1500.0);
    let count = (((to - from - 2.0 * inset) / 100.0).round() as usize).clamp(3, MOST_POINTS - 16);
    let mut at: Vec<f64> = (0..=count).map(|k| from + inset + (to - from - 2.0 * inset) * k as f64 / count as f64).collect();
    // Where the course's road ends in the air this one slopes down to where
    // it goes on: a road through both ends as they are would be a wall.
    at.retain(|s| !leaps.iter().any(|j| (j.from - 15.0..j.to + 15.0).contains(s)));
    at.extend(leaps.iter().flat_map(|j| [j.from - JUMP, j.to + JUMP]));
    at.sort_by(f64::total_cmp);
    at.dedup_by(|b, a| *b - *a < 1.0);
    loop {
        at.retain(|&s| second.floor(s).is_some());
        let frames: Vec<Frame> = at.iter().filter_map(|&s| second.floor(s)).collect();
        let mut points: Vec<RoutePoint> = frames.iter().map(|f| RoutePoint { x: f.origin[0] as f32, y: f.origin[1] as f32, z: f.origin[2] as f32, bank: 0.0, width: Some((f.width as f32).clamp(10.0, 1000.0)) }).collect();
        // Each bank is measured along the new road.
        let own: Vec<[f64; 3]> = std::iter::once(start.0).chain(points.iter().map(|p| [p.x, p.y, p.z].map(f64::from))).chain([end.0]).collect();
        for (i, (p, f)) in points.iter_mut().zip(&frames).enumerate() {
            p.bank = crate::fine::bank_along(crate::generate::branch::through(own[i], own[i + 1], own[i + 2]), f.right) as f32;
        }
        let (line, marks) = crate::generate::branch::fine_line(start, end, &points);
        // The worst place of every span that is off.
        let mut more: Vec<(f64, f64)> = Vec::new();
        for i in 1..at.len() {
            let on = &line[marks[i]..=marks[i + 1]];
            let steps = ((at[i] - at[i - 1]) / 6.0) as usize;
            let worst = (1..steps).filter_map(|k| {
                let s = at[i - 1] + (at[i] - at[i - 1]) * k as f64 / steps as f64;
                // (Not close to a point: two beside a step in the course's
                // road would put a kink in this one.)
                if (s - at[i - 1]).min(at[i] - s) < 20.0 || leaps.iter().any(|j| j.covers(s)) {
                    return None;
                }
                let p = second.floor(s)?.origin;
                let off = on.windows(2).map(|pair| {
                    let (way, d) = (sub(pair[1], pair[0]), sub(p, pair[0]));
                    apart(d, way.map(|w| w * (dot(d, way) / dot(way, way).max(1e-9)).clamp(0.0, 1.0)))
                });
                Some((off.min_by(f64::total_cmp)?, s))
            });
            let worst = worst.max_by(|a, b| a.0.total_cmp(&b.0)).filter(|w| w.0 > TOLERANCE * 0.75);
            // Where it rolls or turns fast, too.
            let turns = dot(frames[i - 1].right, frames[i].right) < 0.9 && at[i] - at[i - 1] > 40.0;
            more.extend(worst.or(turns.then(|| (TOLERANCE, (at[i - 1] + at[i]) / 2.0))));
        }
        more.sort_by(|a, b| b.0.total_cmp(&a.0));
        more.truncate(MOST_POINTS.saturating_sub(at.len()));
        if more.is_empty() {
            let mut wide: Vec<f32> = points.iter().filter_map(|p| p.width).collect();
            wide.sort_by(f32::total_cmp);
            let width = *wide.get(wide.len() / 2)?;
            for p in &mut points {
                p.width = p.width.filter(|w| (w - width).abs() > 0.5);
            }
            return Some((points, width));
        }
        at.extend(more.iter().map(|m| m.1));
        at.sort_by(f64::total_cmp);
    }
}

/// A road that never joins the first: solid ground through the course's
/// second road between `from` and `to` on its lap, and where on it each of
/// its points is. `None`: there is no such road, or it is a tube.
fn loose_road(second: &Lanes, like: &Layout, from: f64, to: f64) -> Option<(Road, Along)> {
    let (from, to) = (from + 1.0, to - 1.0);
    if to - from < MIN_SECTION.into() || second.0.iter().any(|lane| lane.at.0 < to && lane.at.1 > from && lane.flags & (TUBE | HALF_TUBE | TUNNEL) != 0) {
        return None;
    }
    let count = (((to - from) / 150.0).ceil() as usize).clamp(3, MOST_POINTS / 4);
    let mut at: Vec<f64> = (0..=count).map(|k| from + (to - from) * k as f64 / count as f64).collect();
    loop {
        let frames: Vec<Frame> = at.iter().map(|&s| second.floor(s)).collect::<Option<_>>()?;
        let mut points: Vec<LayoutPoint> = frames
            .iter()
            .map(|f| LayoutPoint { x: f.origin[0] as f32, y: f.origin[1] as f32, z: f.origin[2] as f32, bank: 0.0, width: Some((f.width as f32).clamp(10.0, 1000.0)), pitch: None, turn: None })
            .collect();
        let path = like.path_through(RoadId::Lap, &points, false, 4.0)?;
        // How the road lies at each point is told from the way it goes there.
        for (p, (f, d)) in points.iter_mut().zip(frames.iter().zip(&path.point_distances)) {
            let k = path.samples.partition_point(|s| s.distance < *d).min(path.samples.len() - 1);
            p.bank = crate::fine::bank_along(path.samples[k].tangent.map(f64::from), f.right) as f32;
        }
        let mut more: Vec<(f64, f64)> = at
            .windows(2)
            .filter(|w| w[1] - w[0] > 20.0)
            .filter_map(|w| {
                let steps = ((w[1] - w[0]) / 8.0) as usize;
                let off = (1..steps).filter_map(|k| {
                    let s = w[0] + (w[1] - w[0]) * k as f64 / steps as f64;
                    Some((path.distance_to(second.floor(s)?.origin), s))
                });
                off.max_by(|a, b| a.0.total_cmp(&b.0)).filter(|worst| worst.0 > TOLERANCE * 0.75).map(|(off, _)| (off, (w[0] + w[1]) / 2.0))
            })
            .collect();
        more.sort_by(|a, b| b.0.total_cmp(&a.0));
        more.truncate(MOST_POINTS.saturating_sub(at.len()));
        if more.is_empty() {
            let along = Along { old: at, new: path.point_distances.iter().map(|&d| d.into()).collect() };
            return Some((Road { points, ground: true, ..Road::default() }, along));
        }
        at.extend(more.iter().map(|m| m.1));
        at.sort_by(f64::total_cmp);
    }
}

/// The course's other roads wherever they run beside the first: from and to
/// on the lap, and the frames of each every `step` units of it (but where it
/// leaps).
pub fn other_roads(graph: &TrackGraph, step: f64) -> Result<Vec<(f64, f64, Vec<Frame>)>, RefitError> {
    let lanes = Lanes::new(graph, 0)?;
    let mut roads = Vec::new();
    for route in 1..lanes.0.iter().map(|lane| lane.routes).max().unwrap_or(1) {
        let other = Lanes::new(graph, route)?;
        let leaps = other.leaps(other.0.last().map_or(0.0, |l| l.at.1));
        for (_, from, to) in lanes.runs(|lane| lane.routes > route).into_iter().filter(|r| r.0) {
            roads.push((from, to, (0..=((to - from) / step) as usize).map(|k| from + k as f64 * step).filter(|&s| !leaps.iter().any(|j| j.covers(s))).filter_map(|s| other.floor(s)).collect()));
        }
    }
    Ok(roads)
}

/// The lap distances between which a converted road goes its own way: where
/// the course's drops a step, or ends and goes on elsewhere.
pub fn leaps(graph: &TrackGraph) -> Result<Vec<(f64, f64)>, RefitError> {
    let lap = LapMap::new(graph)?.length();
    Ok(Lanes::new(graph, 0)?.leaps(lap).iter().map(|leap| (leap.from, leap.to)).collect())
}

/// `layout`, whose road is the course's own as `graph` has it, with normal
/// points instead; the second value says what new road goes without.
/// `surfaces`: the pads and other surfaces beside the road's own segments;
/// `max_nodes`: how many nodes the slot it is raced in may have.
pub fn convert(layout: &Layout, graph: &TrackGraph, surfaces: &[SurfacePolygon], max_nodes: Option<usize>) -> Result<(Layout, Vec<String>), RefitError> {
    // Jumps whose gap cannot be built: known once it was tried.
    let mut sloped = Vec::new();
    loop {
        let known = sloped.len();
        if let Some(made) = convert_with(layout, graph, surfaces, max_nodes, &mut sloped)? {
            return Ok(made);
        }
        if sloped.len() == known {
            return Err(RefitError::Shape("the course's jumps cannot be built from points"));
        }
    }
}

/// [`convert`] with an even slope over the jumps at `sloped`. `None`: there
/// are more such now.
fn convert_with(layout: &Layout, graph: &TrackGraph, surfaces: &[SurfacePolygon], max_nodes: Option<usize>, sloped: &mut Vec<f64>) -> Result<Option<(Layout, Vec<String>)>, RefitError> {
    let lap = LapMap::new(graph)?.length();
    let lanes = Lanes::new(graph, 0)?;
    let mut left: Vec<String> = Vec::new();
    let mut leaps = lanes.leaps(lap);
    leaps.iter_mut().filter(|leap| sloped.contains(&leap.at)).for_each(|leap| leap.flown = false);
    let traced = fit(&lanes, &leaps, lap)?;
    let mut next = layout.clone();
    // (Points are not built while the course's own road is there.)
    let road = next.course.as_mut().and_then(|course| course.road.take());
    let mut widths: Vec<f32> = traced.points.iter().filter_map(|p| p.width).collect();
    widths.sort_by(f32::total_cmp);
    next.width = widths.get(widths.len() / 2).copied().unwrap_or(90.0).round();
    next.spline = SplineKind::Cubic;
    next.fine = true;
    next.points = traced.points;
    // (A course may begin a hair beside its line.)
    if let Some(start) = next.points.first_mut().filter(|p| p.x.hypot(p.z) < 0.5) {
        (start.x, start.z) = (0.0, 0.0);
    }
    for p in &mut next.points {
        p.width = p.width.filter(|w| (w - next.width).abs() > 0.05);
    }
    // Nodes at least as close together as the course's.
    next.node_spacing = ((lap / graph.nodes.len().max(1) as f64) as f32).clamp(20.0, 60.0);
    next.key_spacing = next.key_spacing.min(20.0);
    next.max_nodes = max_nodes.or(next.max_nodes);
    let bare = |l: &Layout| Layout { effects: Effects::default(), roads: Vec::new(), looks: Vec::new(), ..l.clone() };
    let built = |l: &Layout| bare(l).track();
    let unbuilt = || RefitError::Shape("the course's road cannot be built from points");
    // Where the points are on the lap as it is built: straight from node to
    // node, a little shorter than the curve.
    let times = bare(&next).point_times().map_err(|_| unbuilt())?;
    let spline_lap = f64::from(next.path_of(RoadId::Lap, 8.0).ok_or(unbuilt())?.length);
    // Jumps: no road between their two points.
    let jumps: Vec<(f64, Option<GapSection>)> = leaps
        .iter()
        .filter_map(|leap| {
            let (before, after) = (traced.at.iter().rposition(|s| *s < leap.from - 0.7 * JUMP)?, traced.at.iter().position(|s| *s > leap.to + 0.7 * JUMP)?);
            let [from, to] = [times[before], times[after]].map(|t| (f64::from(t / LOOP_TIME) * spline_lap) as f32);
            // (One that is nearly long enough takes a little of the road.)
            let more = ((MIN_SECTION + 1.0 - (to - from)) / 2.0).max(0.0);
            Some((leap.at, (leap.flown && more <= 20.0).then_some(GapSection { from: from - more, to: to + more })))
        })
        .collect();
    // A one-way course has no road from its end back to its start.
    let mut jumps = jumps;
    if lanes.one_way() {
        let [goal, from, to] = [3, 2, 1].map(|k| (f64::from(times[times.len() - k] / LOOP_TIME) * spline_lap) as f32);
        jumps.push((lap, Some(GapSection { from, to })));
        next.goal = Some(crate::goal::Goal::Line { at: goal });
    }
    // (The hidden road there has a length of its own.)
    let with_jumps = Layout { gaps: jumps.iter().filter_map(|j| j.1).collect(), ..next.clone() };
    let track = built(&with_jumps).or_else(|_| built(&next)).map_err(|_| unbuilt())?;
    let records = track.checkpoints().0;
    let distance = |t: f32| {
        let r = &records[records.partition_point(|r| r.t1 < t).min(records.len() - 1)];
        f64::from(r.distance_start + (r.distance_end - r.distance_start) * ((t - r.t0) / (r.t1 - r.t0)).clamp(0.0, 1.0))
    };
    let new_lap = f64::from(records[records.len() - 1].distance_end);
    // Pads and looks are measured along the road's surface, a little
    // differently.
    let sampler = track.surface_sampler();
    let samples = sampler.road_samples();
    let on_surface = |t: f32| {
        let x = (t / LOOP_TIME).clamp(0.0, 1.0) * (samples.len() - 1) as f32;
        let i = (x as usize).min(samples.len() - 2);
        f64::from(samples[i].distance + (samples[i + 1].distance - samples[i].distance) * (x - i as f32))
    };
    // The course counts its distances unevenly round sharp bends, so places
    // between the points are looked for on the new road.
    let (mut old, mut when) = (Vec::new(), Vec::new());
    let mut strays: Vec<(f64, f64)> = Vec::new();
    let mut farthest = 0.0f64;
    for (i, &from) in traced.at.iter().enumerate() {
        let to = traced.at.get(i + 1).copied().unwrap_or(lap.max(from));
        let (t0, t1) = (times[i], times.get(i + 1).copied().unwrap_or(LOOP_TIME));
        old.push(from);
        when.push(t0);
        let index = |t: f32| t / LOOP_TIME * (samples.len() - 1) as f32;
        let (low, high) = (index(t0) as usize, (index(t1).ceil() as usize).min(samples.len() - 1));
        let steps = ((to - from) / 6.0) as usize;
        for k in 1..steps {
            let s = from + (to - from) * k as f64 / steps as f64;
            let Some(f) = lanes.floor(s).filter(|_| !leaps.iter().any(|j| j.covers(s))) else { continue };
            let found = samples[low..=high].windows(2).enumerate().map(|(n, pair)| {
                let (a, b) = (pair[0].centre.map(f64::from), pair[1].centre.map(f64::from));
                let (way, p) = (sub(b, a), sub(f.origin, a));
                let share = (dot(p, way) / dot(way, way).max(1e-9)).clamp(0.0, 1.0);
                (apart(p, way.map(|w| w * share)), (low + n) as f32 + share as f32)
            });
            if let Some((off, x)) = found.min_by(|a, b| a.0.total_cmp(&b.0)) {
                if off > TOLERANCE {
                    farthest = farthest.max(off);
                    match strays.last_mut() {
                        Some(last) if s - last.1 < 100.0 => last.1 = s,
                        _ => strays.push((s, s)),
                    }
                }
                let t = x / (samples.len() - 1) as f32 * LOOP_TIME;
                old.push(s);
                when.push(t.clamp(when[when.len() - 1], t1));
            }
        }
    }
    old.push(old.last().copied().unwrap_or(0.0).max(lap));
    tell(&mut left, "the exact line of the road", &strays, &format!(": it is up to {farthest:.1} units off"));
    let along = Along { old: old.clone(), new: when.iter().map(|&t| distance(t)).chain([new_lap]).collect() };
    // Where a stretch from or to a place on the course's lap begins or ends
    // on the new one: a jump right at its end is not part of it.
    let begins = |s: f64| along.to(s + 2.0 * JUMP);
    let ends = |s: f64| along.to(s - 2.0 * JUMP);
    let surface_lap = sampler.length();
    let surface = Along { old, new: when.iter().map(|&t| on_surface(t)).chain([f64::from(surface_lap)]).collect() };
    let on = |s: f64| surface.to(s).min(surface_lap);
    let edge = (new_lap / records.len() as f64) as f32 * 1.5;

    // The other roads beside the first. (`route` counts them from 1.)
    let mut branches: Vec<(usize, (f64, f64), Branch)> = Vec::new();
    // Those that never join it: solid ground.
    let mut loose: Vec<(usize, (f64, f64), Road, Along)> = Vec::new();
    let named = |route: usize| ["second", "third", "fourth"].get(route - 1).map_or_else(|| format!("{}th", route + 1), |n| n.to_string());
    let others = (1..lanes.0.iter().map(|lane| lane.routes).max().unwrap_or(1)).map(|route| Lanes::new(graph, route)).collect::<Result<Vec<_>, _>>()?;
    for (route, other) in (1..).zip(&others) {
        let drops = other.leaps(lap);
        let find = |(from, to): (f64, f64)| {
            let own: Vec<Leap> = drops.iter().filter(|j| j.from > from + 24.0 && j.to < to - 24.0).copied().collect();
            let (points, width) = second_road(&lanes, other, &own, from.max(f64::from(edge)), to.min(lap - f64::from(edge)))?;
            let (a, b) = (begins(from).max(edge), ends(to).min(new_lap as f32 - edge));
            Some((route, (from, to), Branch { from: a, to: b, points, width: Some(width), hidden: false, ground: false, style: Default::default(), effects: Effects::default(), rails: Vec::new(), profiles: Vec::new(), sections: Vec::new(), gaps: Vec::new(), paint: Vec::new() }))
        };
        for (_, from, to) in lanes.runs(|lane| lane.routes > route).into_iter().filter(|r| r.0) {
            if let Some(whole) = find((from, to)) {
                branches.push(whole);
                continue;
            }
            // (It may be one road only between two changes of their number.)
            for (_, from, to) in lanes.runs(|lane| lane.routes).into_iter().filter(|r| r.0 > route && r.1 >= from - 0.5 && r.2 <= to + 0.5) {
                match find((from, to)) {
                    Some(part) => branches.push(part),
                    None => {
                        // (Where it ends in the air another begins.)
                        let (mut start, mut pieces) = (from, Vec::new());
                        for leap in drops.iter().filter(|j| j.flown && j.from > from && j.to < to) {
                            pieces.push((start, leap.from));
                            start = leap.to;
                        }
                        pieces.push((start, to));
                        for (from, to) in pieces {
                            match loose_road(other, &next, from, to) {
                                Some((road, along)) => loose.push((route, (from, to), road, along)),
                                None => left.push(format!("the {} road at {}: it does not part from the first and come back to it", named(route), said(from, to))),
                            }
                        }
                    }
                }
            }
        }
    }
    let spans: Vec<(usize, (f64, f64))> = branches.iter().map(|b| (b.0, b.1)).chain(loose.iter().map(|l| (l.0, l.1))).collect();
    let forked = |route: usize, from: f64, to: f64| spans.iter().any(|(r, f)| *r == route && f.0 < to - 1.0 && from < f.1 - 1.0);

    // Tubes, with the half pipes they are entered through, and half pipes.
    let kind = |lane: &Lane| lane.flags & (TUBE | HALF_TUBE | TUNNEL | 1);
    let runs = lanes.runs(kind);
    let mut sections = Vec::new();
    for (i, &(flags, from, to)) in runs.iter().enumerate() {
        let outside = flags & 1 != 0;
        let half = flags & HALF_TUBE != 0;
        if flags & (TUBE | HALF_TUBE | TUNNEL) == 0 {
            continue;
        }
        let beside = |j: Option<usize>| j.and_then(|j| runs.get(j)).is_some_and(|r| r.0 & TUBE != 0);
        if half && to - from < 1200.0 && (beside(i.checked_sub(1)) || beside(Some(i + 1))) {
            continue;
        }
        let ramp = |j: Option<usize>| j.and_then(|j| runs.get(j)).filter(|r| r.0 & HALF_TUBE != 0 && r.2 - r.1 < 1200.0).map_or(0.0, |r| (r.2 - r.1) / 2.0);
        let ramps = [ramp(i.checked_sub(1)), ramp(Some(i + 1))];
        // (A half pipe begins and ends as the course's does.)
        let transition = if flags & (TUNNEL | HALF_TUBE) != 0 { 0.0 } else { f64::max(ramps[0], ramps[1]).max(100.0) };
        let samples: Vec<f64> = (0..=20).map(|k| from + (to - from) * (0.02 + 0.96 * f64::from(k) / 20.0)).collect();
        let mut radii: Vec<f64> = samples.iter().filter_map(|&s| lanes.at(s).map(|l| l.radius(s))).collect();
        radii.sort_by(f64::total_cmp);
        let radius = radii[radii.len() / 2];
        let mut wide: Vec<f64> = samples.iter().filter_map(|&s| lanes.floor(s)).map(|f| f.width).collect();
        wide.sort_by(f64::total_cmp);
        let middling = wide[wide.len() / 2];
        let shape = if flags & TUNNEL != 0 {
            Shape::Tunnel { radius: radius as f32, flat: ((middling - 2.0 * radius) / 2.0).max(0.0) as f32 }
        } else if half {
            Shape::HalfPipe { radius: (middling / 2.0) as f32, outside }
        } else if outside {
            Shape::Cylinder { radius: radius as f32 }
        } else {
            Shape::Pipe { radius: radius as f32 }
        };
        let cuts = if half || flags & TUNNEL == 0 && radii[radii.len() - 1] - radii[0] > 1.0 { sizes(&lanes, from, to, half) } else { Vec::new() };
        // Machines ride anywhere on top of a tube: the road it runs out into
        // is there for them on both sides.
        if outside && !half {
            for (p, _) in next.points.iter_mut().zip(&traced.at).filter(|(_, s)| (from..=to).contains(*s)) {
                p.width = Some(p.width.unwrap_or(next.width).max(2.0 * radius as f32));
            }
        }
        // The lap begins and ends on road; a ramp that the course does not
        // have is taken from the tube.
        let room = |own: f64| if transition == 0.0 { 0.0 } else { (2.0 * transition - 2.0 * own).max(0.0) as f32 };
        let mut a = begins(from) + room(ramps[0]);
        let mut b = ends(to) - room(ramps[1]);
        a = a.max(2.0 * transition as f32 + edge + 1.0);
        b = b.min(new_lap as f32 - 2.0 * transition as f32 - edge - 1.0);
        let place = |s: f64| ((along.to(s) - a) / (b - a).max(1.0)).clamp(0.0, 1.0);
        let mut last = 0.0f32;
        let cuts: Vec<TubeSize> = cuts
            .into_iter()
            .map(|(s, cut)| {
                last = last.max(place(s));
                TubeSize { at: last, ..cut }
            })
            .collect();
        let same = cuts.is_empty() && sections.last().is_some_and(|last: &ShapeSection| last.sizes.is_empty() && last.shape == shape && a - last.to < 1.0);
        if same {
            sections.last_mut().expect("checked").to = b;
        } else {
            sections.push(ShapeSection { from: a, to: b, shape, transition: transition as f32, hidden: false, sizes: cuts });
        }
    }

    // Raised stretches.
    let mut raised = Vec::new();
    let (mut rough, mut roughest) = (Vec::new(), 0.0f64);
    for (own, from, to) in lanes.runs(|lane| lane.flags & DRIVEN == PROFILE) {
        if !own {
            continue;
        }
        let (found, off) = profiles(&lanes, from, to);
        if off > 4.0 {
            rough.push((from, to));
            roughest = roughest.max(off);
        }
        raised.extend(found.into_iter().map(|p| {
            let (a, b) = (begins(f64::from(p.from)).max(edge), ends(f64::from(p.to)).min(new_lap as f32 - edge));
            ProfileSection { from: a, to: b, ..p }
        }));
    }

    tell(&mut left, "the exact shape of the raised road", &rough, &format!(": it is up to {roughest:.0} units off"));

    // Rails.
    let mut rails: Vec<RailSection> = Vec::new();
    for (own, from, to) in lanes.runs(|lane| if lane.flags & (TUBE | HALF_TUBE | TUNNEL) != 0 || lane.routes > 1 { Rails::Both } else { lane.rails() }) {
        if own == Rails::Both {
            continue;
        }
        let (a, b) = (begins(from).max(edge), ends(to).min(new_lap as f32 - edge));
        rails.push(RailSection { from: a, to: b, rails: own, hidden: false });
    }
    let corners = lanes.runs(|lane| (lane.flags & CORNER != 0).then_some(lane.root)).into_iter().filter(|r| r.0.is_some()).count();
    if corners > 0 {
        left.push("the square corners' own walls: the corners are slightly round".into());
    }

    // Strips and pads, on the route they lie on.
    let own_strips = strips(&lanes);
    let known: Vec<SurfacePolygon> = surfaces.iter().filter(|p| (SURFACE_RECOVER..=SURFACE_DAMAGE).contains(&p.layer) && p.layer != 2).cloned().collect();
    let (own_pads, off) = pads(&Locator::new(&lanes, lap), &known, lap);
    let own: Vec<Pad> = own_strips.into_iter().chain(own_pads).collect();
    next.effects = effects(&own, &on);
    let mut lost = off;
    let mut on_others = Vec::new();
    for (route, other) in (1..).zip(&others).filter(|(route, _)| spans.iter().any(|b| b.0 == *route)) {
        let place = Locator { lanes: other, samples: Locator::new(other, lap).samples.into_iter().filter(|s| forked(route, s.0, s.0 + 2.0)).collect() };
        let (there, still) = pads(&place, &lost, lap);
        lost = still;
        on_others.extend(strips(other).into_iter().filter(|p| forked(route, p.from, p.to)).chain(there).map(|pad| (route, pad)));
    }
    for (route, (from, to), branch) in &mut branches {
        let mine: Vec<Pad> = on_others.iter().filter(|(r, p)| r == route && p.from >= *from - 1.0 && p.to <= *to + 1.0).map(|(_, p)| *p).collect();
        // (Route B is about as long as the lap beside it; the scale is
        // put right below, when its own length is known.)
        let (from, to) = (*from, *to);
        branch.effects = effects(&mine, &|s| ((s - from) / (to - from)) as f32 * 1000.0);
    }
    for (route, (from, to), road, along) in &mut loose {
        let mine: Vec<Pad> = on_others.iter().filter(|(r, p)| r == route && p.from >= *from - 1.0 && p.to <= *to + 1.0).map(|(_, p)| *p).collect();
        road.items.effects = effects(&mine, &|s| along.to(s));
    }
    if !lost.is_empty() {
        left.push(format!("{} boost, jump or other pads that are not on these roads", lost.len()));
    }

    // Put it together, leaving out what the road cannot carry.
    let mut flat: [Vec<(f64, f64)>; 5] = Default::default();
    let mut evened = Vec::new();
    for mut section in sections {
        let whole = section.sizes.len();
        let span = (f64::from(section.from), f64::from(section.to));
        let laid = section.to - section.from >= MIN_SECTION && loop {
            let mut with = next.clone();
            with.sections.push(section.clone());
            if built(&with).is_ok() {
                next = with;
                break true;
            }
            // Each piece needs a node: the shortest goes first.
            let shortest = (1..section.sizes.len().saturating_sub(1)).min_by(|&a, &b| {
                let room = |k: usize| section.sizes[k + 1].at - section.sizes[k - 1].at;
                room(a).total_cmp(&room(b))
            });
            match shortest {
                Some(k) => drop(section.sizes.remove(k)),
                None if section.sizes.is_empty() => break false,
                None => section.sizes.clear(),
            }
        };
        if laid && section.sizes.len() < whole {
            evened.push(span);
        }
        if !laid {
            let kind = match section.shape {
                Shape::Cylinder { .. } => 0,
                Shape::Tunnel { .. } => 1,
                Shape::HalfPipe { .. } => 4,
                _ => 2,
            };
            flat[kind].push(span);
        }
    }
    tell(&mut left, "some short changes of width in the tube", &evened, "");
    for (route, _, mut branch) in branches {
        let effects = std::mem::take(&mut branch.effects);
        let mut with = next.clone();
        with.branches.push(branch.clone());
        let track = (branch.to - branch.from >= MIN_BRANCH).then(|| built(&with).ok()).flatten();
        let Some(track) = track else {
            left.push(format!("the {} road at {:.0} to {:.0}", named(route), branch.from, branch.to));
            continue;
        };
        // (The track has them in the order of their forks.)
        let index = with.branches.len() - 1;
        let place = with.branches[..index].iter().filter(|b| b.from <= branch.from).count();
        let scale = track.route_sampler(place).map_or(1.0, |route| route.length() / 1000.0);
        let within = |d: f32| d.clamp(2.0, 1000.0 * scale - 2.0);
        let slot = &mut with.branches[index].effects;
        slot.dash = effects.dash.into_iter().map(|d| { let length = d.length * scale; DashPlate { at: (d.at * scale).clamp(length / 2.0 + 2.0, (1000.0 * scale - length / 2.0 - 2.0).max(length / 2.0 + 2.0)), length, ..d } }).collect();
        slot.recover = effects.recover.into_iter().map(|r| RecoverStrip { from: within(r.from * scale), to: within(r.to * scale), ..r }).collect();
        slot.surfaces = effects.surfaces.into_iter().map(|p| SurfacePatch { from: within(p.from * scale), to: within(p.to * scale), ..p }).collect();
        next = with;
    }

    let (mut beside, mut fenced) = (Vec::new(), Vec::new());
    for (route, (from, to), road, _) in loose {
        let mut with = next.clone();
        with.roads.push(road);
        if (Layout { roads: with.roads.clone(), ..bare(&with) }).track().is_ok() {
            next = with;
            beside.push((from as f32, to as f32));
            fenced.push((from, to));
        } else {
            left.push(format!("the {} road at {}", named(route), said(from, to)));
        }
    }
    tell(&mut left, "barriers on the road that never joins the first", &fenced, ": it is solid ground, which has none");

    for profile in raised {
        let mut with = next.clone();
        with.profiles.push(profile);
        if profile.to - profile.from >= MIN_SECTION && built(&with).is_ok() {
            next = with;
        } else {
            flat[3].push((profile.from.into(), profile.to.into()));
        }
    }
    for (what, places) in ["the cylinder", "the tunnel", "the pipe", "the raised road", "the half pipe"].into_iter().zip(&flat) {
        tell(&mut left, what, places, ": flat road instead");
    }
    let mut unrailed = 0;
    for rail in rails {
        let mut with = next.clone();
        with.rails.push(rail);
        if rail.to - rail.from >= MIN_SECTION && built(&with).is_ok() {
            next = with;
        } else {
            unrailed += 1;
        }
    }
    if unrailed > 0 {
        left.push(format!("{unrailed} short stretch(es) without barriers: they have barriers"));
    }
    let (mut steps, mut more_sloped) = (0, Vec::new());
    for (at, gap) in jumps {
        let Some(gap) = gap else {
            steps += usize::from(!sloped.contains(&at));
            continue;
        };
        let mut with = next.clone();
        with.gaps.push(gap);
        // Barriers do not begin or end for a few units beside it.
        for rail in with.rails.iter_mut().filter(|r| r.rails == Rails::None) {
            if (gap.from..gap.to + 30.0).contains(&rail.from) {
                rail.from = gap.to;
            }
            if (gap.from - 30.0..gap.to).contains(&rail.to) {
                rail.to = gap.from;
            }
        }
        // One that is on one side only ends at it and begins again after it.
        with.rails = with
            .rails
            .iter()
            .flat_map(|r| if r.rails != Rails::None && r.from < gap.to + APART && gap.from - APART < r.to { [RailSection { to: gap.from - APART, ..*r }, RailSection { from: gap.to + APART, ..*r }] } else { [*r, RailSection { to: r.from, ..*r }] })
            .filter(|r| r.to - r.from >= MIN_SECTION)
            .collect();
        if built(&with).is_ok() {
            next = with;
        } else if at == lap {
            return Err(unbuilt());
        } else {
            more_sloped.push(at);
        }
    }
    if !more_sloped.is_empty() {
        sloped.extend(more_sloped);
        return Ok(None);
    }
    if steps > 0 {
        left.push(format!("{steps} step(s) in the road: it slopes there"));
    }
    if let Some(first) = sloped.iter().copied().reduce(f64::min) {
        left.push(format!("{} jump(s), the first at {first:.0}: the road runs on across", sloped.len()));
    }

    // The course's own look on the plain stretches.
    let plain = |lane: &Lane| lane.routes == 1 && lane.flags & (TUBE | HALF_TUBE | TUNNEL) == 0;
    if let Some(stage) = next.course.as_ref().map(|c| c.stage) {
        let stretches: Vec<(f64, f64)> = lanes.runs(plain).into_iter().filter(|r| r.0 && r.2 - r.1 > 60.0).map(|r| (r.1, r.2)).collect();
        next.looks.extend(stretches.iter().map(|&(from, to)| {
            // (A jump may be right at its end: on this side of it.)
            let (inside, till) = (from + 2.0 * JUMP, to - 2.0 * JUMP);
            let (a, b) = (on(inside), on(till));
            let marks = surface.marks(inside, till);
            RoadLook { stage, source_from: from as f32, source_to: to as f32, at: a, laid: Some(b - a), marks, reversed: false, hidden: false }
        }));
        if lanes.runs(plain).iter().any(|r| !r.0) {
            left.push("the course's own look in its tubes and where roads part: they are drawn as normal road".into());
        }
    }
    left.push("the course's own barriers: the normal ones stand in their place".into());
    if lanes.forks().iter().any(|(from, to)| to - from > lap - 1.0) {
        left.insert(0, "the original anywhere: this course's roads run side by side all the way round, so the first change makes the whole lap new road".into());
    } else if let Some((from, to)) = lanes.forks().into_iter().find(|(from, to)| to - from > 5000.0) {
        left.insert(0, format!("a clean split from {from:.0} to {to:.0}: its roads wind round each other, and new ones may run into each other. Best leave that part as it is"));
    }
    // What is not changed from here on is built as the course's own.
    let at = traced.at.iter().map(|&s| s as f32).collect();
    if let Some(course) = &mut next.course {
        course.converted = None;
        let made = Layout { course: None, ..Layout::bare(next.points.clone(), next.width) };
        let made = Layout {
            spline: next.spline, fine: next.fine, gaps: next.gaps.clone(), effects: next.effects.clone(), sections: next.sections.clone(), rails: next.rails.clone(),
            profiles: next.profiles.clone(), branches: next.branches.clone(), looks: next.looks.clone(), roads: next.roads.clone(), ..made
        };
        course.converted = road.map(|road| Box::new(crate::keep::Converted { bent: layout.points.clone(), road, layout: Box::new(made), at, beside }));
    }
    Ok(Some((next, left)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn road(origin: [f64; 3]) -> Frame {
        Frame { origin, right: [1.0, 0.0, 0.0], up: [0.0, 1.0, 0.0], forward: [0.0, 0.0, -1.0], width: 90.0 }
    }

    fn leap(to: [f64; 3], room: [f64; 2], both: bool) -> (f64, f64, bool) {
        let leap = Leap::new(1000.0, &road([0.0; 3]), &road(to), room, both);
        (1000.0 - leap.from, leap.to - 1000.0, leap.flown)
    }

    #[test]
    fn a_step_becomes_a_slope_and_a_jump_lands_further_on() {
        let wide = [400.0, 400.0];
        assert_eq!(leap([0.0, -30.0, 0.0], wide, true), (0.0, 75.0, false), "driven down");
        assert_eq!(leap([0.0, -200.0, 0.0], wide, true), (0.0, 80.0, true), "flown, with road under it all the way");
        assert_eq!(leap([0.0, -920.0, 0.0], [700.0, 900.0], true), (0.0, 80.0, true), "however deep it is");
        assert_eq!(leap([0.0, -200.0, -300.0], wide, true), (0.0, 0.0, true), "far enough on already");
        assert_eq!(leap([0.0, 0.0, -150.0], wide, true), (0.0, 0.0, true), "a plain gap");
        assert_eq!(leap([60.0, 0.0, 0.0], wide, true), (105.0, 105.0, false), "aside: a bend over both");
        let (sin, cos) = 35f64.to_radians().sin_cos();
        let leaning = Frame { right: [cos, sin, 0.0], up: [-sin, cos, 0.0], ..road([0.0, -200.0, 0.0]) };
        assert!(!Leap::new(1000.0, &road([0.0; 3]), &leaning, wide, true).flown, "machines would fall past road that leans away: driven down");
        assert_eq!(leap([0.0, 45.0, 0.0], wide, false), (78.75, 78.75, false), "up, where a tube begins");
    }

    #[test]
    fn a_fall_onto_the_start_line_takes_road_from_before_it() {
        assert_eq!(leap([0.0, -200.0, 0.0], [400.0, 10.0], true), (30.0, 10.0, true));
        assert_eq!(leap([0.0, -200.0, 0.0], [20.0, 10.0], true), (20.0, 10.0, true), "never more than there is");
    }
}
