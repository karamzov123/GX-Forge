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
            map.frame(s).map(|frame| (s, frame))
        });
        Self { map, samples: samples.collect() }
    }

    /// Where `p` lies on the main route: the nearest road centre, refined
    /// to the cross-section that holds `p`. `None` beyond [`REACH`].
    pub fn locate(&self, p: [f64; 3]) -> Option<OnRoad> {
        if p.iter().any(|v| !v.is_finite()) {
            return None;
        }
        let (mut s, mut frame) = *self.samples.iter().min_by(|a, b| {
            let d = |f: &Frame| dot(sub(p, f.origin), sub(p, f.origin));
            d(&a.1).total_cmp(&d(&b.1))
        })?;
        for _ in 0..3 {
            let step = dot(sub(p, frame.origin), frame.forward);
            if step.abs() < 1e-3 {
                break;
            }
            let next = (s + step).rem_euclid(self.map.length());
            let Some(f) = self.map.frame(next) else { break };
            (s, frame) = (next, f);
        }
        let d = sub(p, frame.origin);
        if dot(d, d).sqrt() > REACH || frame.width <= 1e-6 {
            return None;
        }
        let side = hand(frame.right, frame.up, frame.forward);
        Some(OnRoad { s, across: side * dot(d, frame.right) / frame.width, above: dot(d, frame.up), frame })
    }

    /// `p` (a model vertex, with its direction vectors) in the road space of
    /// the stretch `from`..`to` (`to` may run past the start line): x the
    /// distance from the stretch's start, y the offset across in widths, z
    /// the height. Returns whether the vertex lies in the stretch; one
    /// outside it is brought to the nearer end, one off the road altogether
    /// to the start's centre.
    pub fn into_stretch(&self, from: f64, to: f64, p: [f32; 3], directions: &mut [[f32; 3]]) -> ([f32; 3], bool) {
        let length = to - from;
        let Some(at) = self.locate(p.map(f64::from)) else { return ([0.0; 3], false) };
        // Along the stretch, counting on over the start line; a vertex
        // outside it is brought to the nearer end, keeping its place in the
        // cross-section, so a triangle the cut goes through ends there and
        // the road beyond folds flat into the end's cross-section.
        let lap = self.map.length();
        let mut along = (at.s - from).rem_euclid(lap);
        let inside = along <= length;
        if !inside {
            along = if lap - along < along - length { 0.0 } else { length };
        }
        let side = hand(at.frame.right, at.frame.up, at.frame.forward);
        for d in directions.iter_mut().filter(|d| d.iter().all(|v| v.is_finite())) {
            let v = d.map(f64::from);
            *d = [(side * dot(v, at.frame.right)) as f32, dot(v, at.frame.up) as f32, dot(v, at.frame.forward) as f32];
        }
        ([along as f32, at.across as f32, at.above as f32], inside)
    }
}

/// How a stretch is laid on a generated road: from `at` along it, `length`
/// long; `reversed` lays it back to front (its end at `at`, turned half
/// round about the road's up).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Laid {
    pub at: f32,
    pub length: f32,
    pub reversed: bool,
}

/// A road-space vertex ([`RoadSpace::into_stretch`]) laid on the generated
/// road `sampler`; `None` when that is off the road's ends (a stretch
/// reaching up to [`SLACK`] past the road's end is drawn up to the end).
pub fn onto_road(sampler: &SurfaceSampler, laid: Laid, p: [f32; 3], directions: &mut [[f32; 3]]) -> Option<[f32; 3]> {
    let along = p[0].clamp(0.0, laid.length);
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
