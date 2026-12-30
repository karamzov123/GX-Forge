//! A retail road's look carried onto a generated road.
//!
//! Retail `*ROAD*` models are world-space meshes built around the course's
//! main route: the driving surface, its underside, the edge trim, the side
//! walls, the painted lines, each a submesh with its own material. To bring
//! a stretch of such a road along with its curve, every vertex is put into
//! *road space* — how far along the stretch it lies, how far across the
//! road (in road widths) and how far above it — and laid back on the
//! generated road at the same place. Directions (normals, tangents) turn
//! with the frame. The model keeps every byte but its vertices.

use crate::generate::SurfaceSampler;
use crate::refit::LapMap;
use crate::warp::Frame;

/// Lap distance between the frames a vertex is first matched against.
const STEP: f64 = 8.0;
/// How far from a jump's lap distance the road's two ends there are taken
/// to be.
const BESIDE_JUMP: f64 = 0.05;
/// A vertex farther than this from every road centre is not on the road.
pub const REACH: f64 = 400.0;

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

/// +1 when (right, up, forward) is a right-handed frame, else −1: road
/// space counts across the road in a right-handed frame, whichever way a
/// course's or a generated road's own "right" points.
pub fn hand(right: [f64; 3], up: [f64; 3], forward: [f64; 3]) -> f64 {
    if dot(cross(right, up), forward) >= 0.0 { 1.0 } else { -1.0 }
}

/// A look may reach this far past the end of its road (an imported road's
/// own length differs a little from its retail stretch's).
pub const SLACK: f32 = 30.0;

/// A retail course's main route, ready to locate points on.
pub struct RoadSpace<'a> {
    map: &'a LapMap,
    samples: Vec<(f64, Frame)>,
    /// Lap distances of the jumps.
    jumps: Vec<f64>,
}

/// A point on the main route: lap distance, offset across in road widths
/// (right-handed, see [`hand`]), height above the road, and the frame there.
#[derive(Debug, Clone, Copy)]
pub struct OnRoad {
    pub s: f64,
    pub across: f64,
    pub above: f64,
    pub frame: Frame,
}

impl<'a> RoadSpace<'a> {
    pub fn new(map: &'a LapMap) -> Self {
        let count = (map.length() / STEP).ceil().max(1.0) as usize;
        let samples = (0..count).filter_map(|i| {
            let s = map.length() * i as f64 / count as f64;
            map.road_frame(s).map(|frame| (s, frame))
        });
        Self { map, samples: samples.collect(), jumps: map.jumps() }
    }

    /// Where `p` lies on the main route: the nearest road centre, refined
    /// to the cross-section that holds `p`. `None` beyond [`REACH`].
    pub fn locate(&self, p: [f64; 3]) -> Option<OnRoad> {
        self.nearest(p, REACH, |_| true)
    }

    /// Where the vertices of one strip lie, each on the same stretch of road
    /// as the one before it: where the road runs over or beside itself the
    /// nearest road to a vertex is not always its own. Of the roads that are
    /// nearest to one of them, the strip is on the one nearest to them all.
    pub fn locate_strip(&self, strip: &[[f32; 3]]) -> Vec<Option<OnRoad>> {
        let points: Vec<[f64; 3]> = strip.iter().map(|p| p.map(f64::from)).collect();
        let lap = self.map.length();
        let apart = |a: f64, b: f64| ((a - b + lap / 2.0).rem_euclid(lap) - lap / 2.0).abs();
        // How far on the road may go between two vertices.
        let step = |i: usize, j: usize| {
            let d = sub(points[i], points[j]);
            60.0 + 1.5 * dot(d, d).sqrt()
        };
        let each: Vec<Option<OnRoad>> = points.iter().map(|&p| self.locate(p)).collect();
        let together = |found: &[Option<OnRoad>]| found.windows(2).enumerate().all(|(i, w)| matches!(w, [Some(a), Some(b)] if apart(a.s, b.s) <= step(i, i + 1)));
        if each.iter().all(Option::is_none) || together(&each) {
            return each;
        }
        let mut best: Option<(f64, Vec<Option<OnRoad>>)> = None;
        let mut tried: Vec<Vec<Option<OnRoad>>> = Vec::new();
        for (first, from) in each.iter().enumerate().filter_map(|(i, at)| Some((i, at.as_ref()?))) {
            // (Another vertex of a road that was followed already.)
            if tried.iter().any(|t| t[first].is_some_and(|at| apart(at.s, from.s) < 1.0)) {
                continue;
            }
            let mut found = vec![None; points.len()];
            found[first] = Some(*from);
            for (i, before) in (first + 1..points.len()).map(|i| (i, i - 1)).chain((0..first).rev().map(|i| (i, i + 1))) {
                let Some(last) = found[before] else { break };
                let near = step(i, before);
                found[i] = self.nearest(points[i], 2.0 * REACH, |s| apart(s, last.s) <= near);
            }
            if found.iter().all(Option::is_some) {
                let far: f64 = found.iter().flatten().zip(&points).map(|(at, &p)| { let d = sub(p, at.frame.origin); dot(d, d).sqrt() }).sum();
                if best.as_ref().is_none_or(|b| far < b.0) {
                    best = Some((far, found.clone()));
                }
            }
            tried.push(found);
        }
        best.map_or_else(|| vec![None; points.len()], |b| b.1)
    }

    /// The nearest road to `p` of what `among` takes, by its lap distance.
    fn nearest(&self, p: [f64; 3], reach: f64, among: impl Fn(f64) -> bool) -> Option<OnRoad> {
        if p.iter().any(|v| !v.is_finite()) {
            return None;
        }
        let nearest = *self.samples.iter().filter(|(s, _)| among(*s)).min_by(|a, b| {
            let d = |f: &Frame| dot(sub(p, f.origin), sub(p, f.origin));
            d(&a.1).total_cmp(&d(&b.1))
        })?;
        let (mut s, mut frame) = nearest;
        // The road before a jump and after it are at one lap distance: stay
        // on the side that is near.
        let (low, high) = self.jumps.iter().fold((f64::MIN, f64::MAX), |(low, high), &j| if j <= nearest.0 { (low.max(j + BESIDE_JUMP), high) } else { (low, high.min(j - BESIDE_JUMP)) });
        let side = |s: f64| s.min(high).max(low);
        for _ in 0..3 {
            let step = dot(sub(p, frame.origin), frame.forward);
            if step.abs() < 1e-3 {
                break;
            }
            let next = side(s + step).rem_euclid(self.map.length());
            let Some(f) = self.map.road_frame(next) else { break };
            (s, frame) = (next, f);
        }
        let ahead = |f: &Frame| dot(sub(p, f.origin), f.forward);
        if ahead(&frame).abs() > 0.05 {
            // Where the lap's distances are not the road's own length (a
            // sharp bend between two nodes) the steps go wide: halve the way
            // between a place before `p` and one after it instead.
            let lap = self.map.length();
            let at = |s: f64| self.map.road_frame(side(s).rem_euclid(lap)).map(|f| (side(s), f));
            let ends = [1.0, 2.0, 4.0].iter().find_map(|k| Some((at(nearest.0 - k * STEP)?, at(nearest.0 + k * STEP)?)).filter(|(a, b)| ahead(&a.1) > 0.0 && ahead(&b.1) <= 0.0));
            if let Some((mut a, mut b)) = ends {
                for _ in 0..16 {
                    let Some(middle) = at((a.0 + b.0) / 2.0) else { break };
                    if ahead(&middle.1) > 0.0 { a = middle } else { b = middle }
                }
                // (At a kink the two sides differ: the nearer one.)
                let best = if ahead(&a.1).abs() < ahead(&b.1).abs() { a } else { b };
                (s, frame) = (best.0.rem_euclid(lap), best.1);
            }
        }
        let d = sub(p, frame.origin);
        if dot(d, d).sqrt() > reach || frame.width <= 1e-6 {
            return None;
        }
        let side = hand(frame.right, frame.up, frame.forward);
        Some(OnRoad { s, across: side * dot(d, frame.right) / frame.width, above: dot(d, frame.up), frame })
    }

    /// Bring a strip of model vertices, each with its direction vectors, into
    /// the road space of what starts at `from`: x the distance from there,
    /// counting on over the start line, y the offset across in widths, z the
    /// height. A strip off the road altogether is brought to one point.
    pub fn into_road(&self, from: f64, strip: &mut [([f32; 3], &mut [[f32; 3]])]) {
        let lap = self.map.length();
        let found = self.locate_strip(&strip.iter().map(|v| v.0).collect::<Vec<_>>());
        let mut last: Option<f64> = None;
        for ((p, directions), at) in strip.iter_mut().zip(found) {
            let Some(at) = at else {
                *p = [0.0; 3];
                continue;
            };
            let along = last.map_or((at.s - from).rem_euclid(lap), |last| last + (at.s - from - last + lap / 2.0).rem_euclid(lap) - lap / 2.0);
            last = Some(along);
            let side = hand(at.frame.right, at.frame.up, at.frame.forward);
            for d in directions.iter_mut().filter(|d| d.iter().all(|v| v.is_finite())) {
                let v = d.map(f64::from);
                *d = [(side * dot(v, at.frame.right)) as f32, dot(v, at.frame.up) as f32, dot(v, at.frame.forward) as f32];
            }
            *p = [along as f32, at.across as f32, at.above as f32];
        }
    }
}

/// How a stretch is laid on a generated road: from `at` along it, `length`
/// long; `reversed` lays it back to front (its end at `at`, turned half
/// round about the road's up).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Laid<'a> {
    pub at: f32,
    pub length: f32,
    /// How long the stretch is on its own course.
    pub source: f32,
    /// See `crate::layout::RoadLook::marks`.
    pub marks: &'a [[f32; 2]],
    pub reversed: bool,
}

/// A road-space vertex ([`RoadSpace::into_stretch`]) laid on the generated
/// road `sampler`; `None` when that is off the road's ends (a stretch
/// reaching up to [`SLACK`] past the road's end is drawn up to the end).
pub fn onto_road(sampler: &SurfaceSampler, laid: Laid, p: [f32; 3], directions: &mut [[f32; 3]]) -> Option<[f32; 3]> {
    let along = match laid.marks {
        [] => p[0].clamp(0.0, laid.source) * laid.length / laid.source.max(1e-3),
        marks => crate::layout::along_marks(marks, (p[0] / laid.source.max(1e-3)).clamp(0.0, 1.0), 0) * laid.length,
    };
    let (along, turn) = if laid.reversed { (laid.length - along, -1.0) } else { (along, 1.0) };
    let distance = laid.at + along;
    let distance = if distance > sampler.length() && distance <= sampler.length() + SLACK { sampler.length() } else { distance };
    let p = [p[0], turn as f32 * p[1], p[2]];
    for d in directions.iter_mut().filter(|d| d.iter().all(|v| v.is_finite())) {
        *d = [turn as f32 * d[0], d[1], turn as f32 * d[2]];
    }
    let section = sampler.cross_section(distance)?;
    let f = |v: [f32; 3]| v.map(f64::from);
    let (right, up, forward) = (f(section.right), f(section.up), f(section.forward));
    let side = hand(right, up, forward);
    let across = side * f64::from(p[1]) * 2.0 * f64::from(section.half_width);
    for d in directions.iter_mut().filter(|d| d.iter().all(|v| v.is_finite())) {
        let v = d.map(f64::from);
        *d = std::array::from_fn(|k| (side * v[0] * right[k] + v[1] * up[k] + v[2] * forward[k]) as f32);
    }
    Some(std::array::from_fn(|k| (f64::from(section.centre[k]) + across * right[k] + f64::from(p[2]) * up[k]) as f32))
}
