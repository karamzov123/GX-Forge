//! Milestone 4: carry a retail course's scenery along with a track edit.
//!
//! An edit ([`crate::edit`]) changes the track graph, which is the road the
//! machines drive on, but the stage models, static collision and objects
//! were placed around the old road. [`TrackWarp`] maps a world point from
//! the old road to the edited one: it finds the curve time `t` whose
//! cross-section plane contains the point (the checkpoint start-plane
//! normal is the plane normal), expresses the point in that frame (lateral
//! in road widths, height and forward in world units) and rebuilds it from
//! the edited frame at the same `t`. A translate therefore moves every point
//! rigidly, a width edit stretches across the road only, and a keyframe edit
//! bends whatever lies along the bent stretch.
//!
//! Frames come from the checkpoint record chains ([`record_chain`]), one per
//! root and record index over the `t` range its nodes cover, so branch routes
//! and junction paths are frames of their own. A point takes the frame whose
//! road centre is nearest within the search radius.

use crate::curve::{SegmentChain, TrackFrame, apply};
use crate::edit::record_chain;
use gx_formats::coli_layout::TrackGraph;
use std::collections::HashMap;
use thiserror::Error;

/// Sample spacing along the road, in world units.
const SAMPLE_STEP: f64 = 8.0;
/// Most samples per frame span.
const MAX_SAMPLES: usize = 20_000;
/// Hash cell edge, in world units.
const CELL: f64 = 100.0;
/// Refinement steps of the plane search (regula falsi, Illinois).
const REFINE_STEPS: usize = 24;

#[derive(Debug, Error, PartialEq)]
pub enum WarpError {
    #[error("the edited graph has {edited} roots and {nodes} nodes; the original has {roots} and {original_nodes}")]
    Structure { roots: usize, edited: usize, original_nodes: usize, nodes: usize },
    #[error("search radius {0} must be finite and positive")]
    Radius(f64),
}

/// One road frame at `t`: centre, orthonormal axes and width.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frame {
    pub origin: [f64; 3],
    pub right: [f64; 3],
    pub up: [f64; 3],
    pub forward: [f64; 3],
    pub width: f64,
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn scaled(a: [f64; 3], s: f64) -> [f64; 3] {
    a.map(|v| v * s)
}

fn add(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn unit(v: [f64; 3]) -> Option<[f64; 3]> {
    let length = dot(v, v).sqrt();
    (length > 1e-9 && length.is_finite()).then(|| scaled(v, 1.0 / length))
}

/// The frame of `chain` at `t`: forward is the checkpoint plane normal,
/// up and right are the chain's local y and x made orthogonal to it (in
/// that order), width is [`TrackFrame::width`]. `None` when degenerate.
/// Under a path that is not scaled evenly the road lies along its x, and
/// what faces ahead is not its z ([`SegmentChain::facing`]).
pub fn frame(chain: &SegmentChain, t: f32) -> Option<Frame> {
    let (m, origin) = chain.world(t);
    let (x, y) = (apply(m, [1.0, 0.0, 0.0]), apply(m, [0.0, 1.0, 0.0]));
    let square = |v: [f64; 3], a: [f64; 3]| unit(sub(v, scaled(a, dot(v, a))));
    let (forward, right, up);
    if chain.is_uneven(t) {
        forward = unit(chain.facing(t))?;
        right = square(x, forward)?;
        up = unit(sub(sub(y, scaled(forward, dot(y, forward))), scaled(right, dot(y, right))))?;
    } else {
        forward = unit(apply(m, [0.0, 0.0, -1.0]))?;
        up = square(y, forward)?;
        right = unit(sub(sub(x, scaled(forward, dot(x, forward))), scaled(up, dot(x, up))))?;
    }
    let width = f64::from(TrackFrame::width(chain, t)).abs();
    origin.iter().all(|v| v.is_finite()).then_some(Frame { origin, right, up, forward, width })
}

/// Width used to express lateral offsets: a frame without a real width (a
/// junction path) measures in world units, on both sides of the edit.
fn lateral_scale(old: f64, new: f64) -> (f64, f64) {
    if old < 1e-3 || new < 1e-3 || !old.is_finite() || !new.is_finite() { (1.0, 1.0) } else { (old, new) }
}

/// A frame chain over the `t` range of one root and record index.
#[derive(Debug, Clone)]
struct Span {
    root: usize,
    record: usize,
    t0: f32,
    t1: f32,
    old: SegmentChain,
    new: SegmentChain,
    same: bool,
}

#[derive(Debug, Clone, Copy)]
struct Sample {
    span: u32,
    index: u32,
    t: f32,
    origin: [f64; 3],
    forward: [f64; 3],
}

/// Where a point sits relative to the old road.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Located {
    span: usize,
    pub t: f32,
    /// Offset across the road in widths (edges at ±0.5 on a road).
    pub lateral: f64,
    /// Offset along the frame's up, in world units.
    pub height: f64,
    /// Offset along forward (zero unless the point is past a span end).
    pub along: f64,
    /// Distance from the road centre at `t` (within the cross-section
    /// plane unless the point is past a span end).
    pub distance: f64,
    /// Whether the frame at `t` is unchanged by the edit.
    pub unchanged: bool,
}

/// Maps points from an original track graph to its edited version (same
/// roots and nodes).
#[derive(Debug, Clone)]
pub struct TrackWarp {
    spans: Vec<Span>,
    samples: Vec<Sample>,
    /// Sample indices per span, in `t` order.
    per_span: Vec<Vec<u32>>,
    cells: HashMap<[i32; 3], Vec<u32>>,
    radius: f64,
}

fn cell_of(p: [f64; 3]) -> [i32; 3] {
    p.map(|v| (v / CELL).floor().clamp(f64::from(i32::MIN), f64::from(i32::MAX)) as i32)
}

impl TrackWarp {
    /// Build the warp from `original` to `edited`. Points farther than
    /// `radius` from every road centre are not located.
    pub fn new(original: &TrackGraph, edited: &TrackGraph, radius: f64) -> Result<Self, WarpError> {
        if !radius.is_finite() || radius <= 0.0 {
            return Err(WarpError::Radius(radius));
        }
        if original.roots.len() != edited.roots.len() || original.nodes.len() != edited.nodes.len() {
            return Err(WarpError::Structure {
                roots: original.roots.len(),
                edited: edited.roots.len(),
                original_nodes: original.nodes.len(),
                nodes: edited.nodes.len(),
            });
        }
        // t range per (root, record index).
        let mut ranges: Vec<((usize, usize), (f32, f32))> = Vec::new();
        for node in &original.nodes {
            for (k, record) in node.checkpoints.iter().enumerate() {
                let t = |at: usize| f32::from_be_bytes([record[at], record[at + 1], record[at + 2], record[at + 3]]);
                let (a, b) = (t(0), t(4));
                if !a.is_finite() || !b.is_finite() || node.root >= original.roots.len() {
                    continue;
                }
                let (lo, hi) = (a.min(b), a.max(b));
                match ranges.iter_mut().find(|(key, _)| *key == (node.root, k)) {
                    Some((_, range)) => *range = (range.0.min(lo), range.1.max(hi)),
                    None => ranges.push(((node.root, k), (lo, hi))),
                }
            }
        }
        let mut warp = Self { spans: Vec::new(), samples: Vec::new(), per_span: Vec::new(), cells: HashMap::new(), radius };
        for ((root, k), (t0, t1)) in ranges {
            let (Some(old), Some(new)) = (record_chain(&original.roots[root], k), record_chain(&edited.roots[root], k)) else {
                continue;
            };
            let same = old == new;
            // Sample count from a coarse arc length.
            let mut length = 0.0;
            let mut previous: Option<[f64; 3]> = None;
            for step in 0..=64 {
                let t = t0 + (t1 - t0) * step as f32 / 64.0;
                let point = old.world(t).1;
                if let Some(p) = previous {
                    length += dot(sub(point, p), sub(point, p)).sqrt();
                }
                previous = Some(point);
            }
            let count = if length.is_finite() { ((length / SAMPLE_STEP).ceil() as usize).clamp(4, MAX_SAMPLES) } else { 4 };
            let frames: Vec<(f32, Frame)> = (0..=count)
                .filter_map(|step| {
                    let t = if step == count { t1 } else { t0 + (t1 - t0) * step as f32 / count as f32 };
                    frame(&old, t).map(|f| (t, f))
                })
                .collect();
            if frames.len() < 2 {
                continue;
            }
            let span = warp.spans.len() as u32;
            let mut indices = Vec::with_capacity(frames.len());
            for (index, (t, f)) in frames.into_iter().enumerate() {
                let id = warp.samples.len() as u32;
                warp.samples.push(Sample { span, index: index as u32, t, origin: f.origin, forward: f.forward });
                warp.cells.entry(cell_of(f.origin)).or_default().push(id);
                indices.push(id);
            }
            warp.spans.push(Span { root, record: k, t0, t1, old, new, same });
            warp.per_span.push(indices);
        }
        Ok(warp)
    }

    /// Whether every frame is unchanged (the warp is the identity).
    pub fn is_identity(&self) -> bool {
        self.spans.iter().all(|span| span.same)
    }

    /// Number of frame spans (root and record pairs) the warp follows.
    pub fn span_count(&self) -> usize {
        self.spans.len()
    }

    /// Whether a changed frame's road centre comes within `reach` of
    /// `centre` (a cheap test before locating a model's vertices).
    pub fn touches(&self, centre: [f64; 3], reach: f64) -> bool {
        let r2 = reach * reach;
        self.samples.iter().any(|s| {
            let d = sub(centre, s.origin);
            !self.spans[s.span as usize].same && dot(d, d) <= r2
        })
    }

    /// The search radius.
    pub fn radius(&self) -> f64 {
        self.radius
    }

    /// Root, record index and `t` range of the span a point was located on.
    pub fn span_of(&self, at: &Located) -> Option<(usize, usize, f32, f32)> {
        self.spans.get(at.span).map(|s| (s.root, s.record, s.t0, s.t1))
    }

    fn plane_offset(&self, span: &Span, t: f32, p: [f64; 3]) -> Option<(f64, Frame)> {
        let f = frame(&span.old, t)?;
        Some((dot(sub(p, f.origin), f.forward), f))
    }

    /// Find the old-road frame of `p`: the curve time whose cross-section
    /// plane holds `p` with the nearest centre, or, when `p` lies past a
    /// span end, that end. `None` when no road centre is within the radius.
    pub fn locate(&self, p: [f64; 3]) -> Option<Located> {
        if p.iter().any(|v| !v.is_finite()) {
            return None;
        }
        let reach = (self.radius / CELL).ceil() as i32;
        let centre = cell_of(p);
        let r2 = self.radius * self.radius;
        let mut near: Vec<u32> = Vec::new();
        for dx in -reach..=reach {
            for dy in -reach..=reach {
                for dz in -reach..=reach {
                    let key = [centre[0].saturating_add(dx), centre[1].saturating_add(dy), centre[2].saturating_add(dz)];
                    if let Some(list) = self.cells.get(&key) {
                        near.extend(list.iter().copied().filter(|&i| {
                            let d = sub(p, self.samples[i as usize].origin);
                            dot(d, d) <= r2
                        }));
                    }
                }
            }
        }
        if near.is_empty() {
            return None;
        }
        // Candidate intervals (span, i) between samples i and i + 1.
        let mut intervals: Vec<(u32, u32)> = Vec::new();
        for &i in &near {
            let s = self.samples[i as usize];
            let last = self.per_span[s.span as usize].len() as u32 - 1;
            if s.index > 0 {
                intervals.push((s.span, s.index - 1));
            }
            if s.index < last {
                intervals.push((s.span, s.index));
            }
        }
        intervals.sort_unstable();
        intervals.dedup();
        let offset = |id: u32| {
            let s = self.samples[id as usize];
            dot(sub(p, s.origin), s.forward)
        };
        let mut best: Option<Located> = None;
        let mut consider = |candidate: Located| {
            if best.is_none_or(|b| candidate.distance < b.distance) {
                best = Some(candidate);
            }
        };
        for &(span_id, i) in &intervals {
            let ids = &self.per_span[span_id as usize];
            let (a, b) = (ids[i as usize], ids[i as usize + 1]);
            let (mut ga, mut gb) = (offset(a), offset(b));
            let (mut ta, mut tb) = (self.samples[a as usize].t, self.samples[b as usize].t);
            if ga * gb > 0.0 {
                continue;
            }
            let span = &self.spans[span_id as usize];
            // Regula falsi (Illinois) on the plane offset.
            let mut t = ta;
            let mut side = 0i8;
            for _ in 0..REFINE_STEPS {
                let denominator = gb - ga;
                t = if denominator.abs() > 1e-12 { (f64::from(ta) - ga * f64::from(tb - ta) / denominator) as f32 } else { ta };
                if !t.is_finite() || t < ta.min(tb) || t > ta.max(tb) {
                    t = 0.5 * (ta + tb);
                }
                let Some((g, _)) = self.plane_offset(span, t, p) else { break };
                if g.abs() < 1e-6 {
                    break;
                }
                if g * gb > 0.0 {
                    (tb, gb) = (t, g);
                    if side == -1 {
                        ga *= 0.5;
                    }
                    side = -1;
                } else {
                    (ta, ga) = (t, g);
                    if side == 1 {
                        gb *= 0.5;
                    }
                    side = 1;
                }
            }
            if let Some(found) = self.express(span_id as usize, t, p) {
                consider(found);
            }
        }
        // Past a span end: the end sample's frame, extrapolated.
        for &i in &near {
            let s = self.samples[i as usize];
            let last = self.per_span[s.span as usize].len() as u32 - 1;
            let g = offset(i);
            let outside = (s.index == 0 && g < 0.0) || (s.index == last && g > 0.0);
            if outside && let Some(found) = self.express(s.span as usize, s.t, p) {
                consider(found);
            }
        }
        best
    }

    fn express(&self, span_id: usize, t: f32, p: [f64; 3]) -> Option<Located> {
        let span = &self.spans[span_id];
        let f = frame(&span.old, t)?;
        let new_width = if span.same { f.width } else { frame(&span.new, t)?.width };
        let (w, _) = lateral_scale(f.width, new_width);
        let d = sub(p, f.origin);
        let along = dot(d, f.forward);
        Some(Located {
            span: span_id,
            t: t.clamp(span.t0.min(span.t1), span.t0.max(span.t1)),
            lateral: dot(d, f.right) / w,
            height: dot(d, f.up),
            along,
            distance: dot(d, d).sqrt(),
            unchanged: span.same,
        })
    }

    /// The edited position of a located point, and a map for its direction
    /// vectors. `None` when a frame is degenerate.
    pub fn map(&self, at: &Located) -> Option<Mapped> {
        let span = self.spans.get(at.span)?;
        let old = frame(&span.old, at.t)?;
        let new = if span.same { old } else { frame(&span.new, at.t)? };
        let (w0, w1) = lateral_scale(old.width, new.width);
        let position = add(add(add(new.origin, scaled(new.right, at.lateral * w1)), scaled(new.up, at.height)), scaled(new.forward, at.along));
        Some(Mapped { old, new, lateral_ratio: w1 / w0, position })
    }
}

/// A located point's edited position and frame pair.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Mapped {
    pub old: Frame,
    pub new: Frame,
    /// New width over old width (1 when either has no width).
    pub lateral_ratio: f64,
    pub position: [f64; 3],
}

impl Mapped {
    /// Map a direction that moves with the surface (a tangent): lateral
    /// parts stretch with the width.
    pub fn tangent(&self, v: [f64; 3]) -> [f64; 3] {
        let (a, b, c) = (dot(v, self.old.right) * self.lateral_ratio, dot(v, self.old.up), dot(v, self.old.forward));
        add(add(scaled(self.new.right, a), scaled(self.new.up, b)), scaled(self.new.forward, c))
    }

    /// Map a surface normal (inverse transpose of [`Self::tangent`]).
    pub fn normal(&self, v: [f64; 3]) -> [f64; 3] {
        let (a, b, c) = (dot(v, self.old.right) / self.lateral_ratio, dot(v, self.old.up), dot(v, self.old.forward));
        add(add(scaled(self.new.right, a), scaled(self.new.up, b)), scaled(self.new.forward, c))
    }

    /// The rotation taking the old frame's axes onto the new one's (rows).
    pub fn rotation(&self) -> [[f64; 3]; 3] {
        let (o, n) = (&self.old, &self.new);
        std::array::from_fn(|i| std::array::from_fn(|j| n.right[i] * o.right[j] + n.up[i] * o.up[j] + n.forward[i] * o.forward[j]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lane_under_a_wide_path_faces_along_its_road() {
        // A path scaled to its road's width, and a lane turned 2 degrees
        // under it: with the scales it would face 70 degrees aside.
        let mut path = crate::curve::SegmentCurves::default();
        path.statics[0] = 80.0;
        let mut lane = crate::curve::SegmentCurves::default();
        (lane.statics[0], lane.statics[4], lane.statics[5]) = (0.5, 2.0, 1.0);
        let chain = SegmentChain { segments: vec![path, lane], leaf_flags: 0 };
        let f = frame(&chain, 0.0).unwrap();
        let near = |a: [f64; 3], b: [f64; 3]| dot(a, b) > 0.999;
        assert!(near(f.forward, [0.0, 0.0, -1.0]) && near(f.right, [1.0, 0.0, 0.0]) && near(f.up, [0.0, 1.0, 0.0]), "{f:?}");
        assert!((f.width - 40.0).abs() < 0.1);
        assert!(near(crate::curve::TrackFrame::forward(&chain, 0.0).map(f64::from), [0.0, 0.0, -1.0]));
    }
    use gx_formats::coli_layout::{TrackGraphNode, TrackSegment};

    fn key(time: f32, value: f32) -> [u8; 20] {
        let mut raw = [0u8; 20];
        raw[0..4].copy_from_slice(&1u32.to_be_bytes());
        raw[4..8].copy_from_slice(&time.to_be_bytes());
        raw[8..12].copy_from_slice(&value.to_be_bytes());
        raw
    }

    /// A straight road from z = 0 to z = -1000 (t 0..1000), `width` wide,
    /// at height `y`, one node per 250.
    fn straight(width: f32, y: f32) -> TrackGraph {
        let mut fields = [0u8; 0x50];
        fields[0..4].copy_from_slice(&0x0200_0c00u32.to_be_bytes());
        for (k, v) in [width, 1.0, 1.0, 0.0, 0.0, 0.0, 0.0, y, 0.0].iter().enumerate() {
            fields[0x14 + 4 * k..0x18 + 4 * k].copy_from_slice(&v.to_be_bytes());
        }
        let mut channels: [Vec<[u8; 20]>; 9] = Default::default();
        channels[8] = vec![key(0.0, 0.0), key(1000.0, -1000.0)];
        let root = TrackSegment { fields, channels, children: Vec::new(), extra: None };
        let nodes = (0..4)
            .map(|n| {
                let mut record = [0u8; 0x50];
                record[0..4].copy_from_slice(&(250.0 * n as f32).to_be_bytes());
                record[4..8].copy_from_slice(&(250.0 * (n + 1) as f32).to_be_bytes());
                TrackGraphNode { checkpoints: vec![record], root: 0 }
            })
            .collect();
        TrackGraph { roots: vec![root], nodes, grid: Vec::new(), track_length: 1000.0 }
    }

    fn warp_point(warp: &TrackWarp, p: [f64; 3]) -> [f64; 3] {
        warp.map(&warp.locate(p).expect("located")).expect("mapped").position
    }

    fn close(a: [f64; 3], b: [f64; 3]) -> bool {
        a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-3)
    }

    #[test]
    fn locates_points_in_the_cross_section_plane() {
        let g = straight(100.0, 0.0);
        let warp = TrackWarp::new(&g, &g, 300.0).unwrap();
        assert!(warp.is_identity());
        let at = warp.locate([25.0, 10.0, -400.0]).unwrap();
        assert!((at.t - 400.0).abs() < 1e-2, "{at:?}");
        assert!((at.lateral - 0.25).abs() < 1e-6 && (at.height - 10.0).abs() < 1e-6 && at.along.abs() < 1e-3);
        assert!(warp.locate([1000.0, 0.0, -400.0]).is_none(), "beyond the radius");
        assert!(warp.locate([f64::NAN, 0.0, 0.0]).is_none());
        // Past the start: the end frame, extrapolated along forward.
        let before = warp.locate([0.0, 0.0, 20.0]).unwrap();
        assert!(before.t == 0.0 && (before.along + 20.0).abs() < 1e-6, "{before:?}");
        assert!(close(warp_point(&warp, [0.0, 0.0, 20.0]), [0.0, 0.0, 20.0]));
    }

    #[test]
    fn raising_and_narrowing_the_road_move_points_with_it() {
        let g = straight(100.0, 0.0);
        let raised = TrackWarp::new(&g, &straight(100.0, 30.0), 300.0).unwrap();
        assert!(!raised.is_identity());
        assert!(close(warp_point(&raised, [40.0, 5.0, -600.0]), [40.0, 35.0, -600.0]));
        let narrow = TrackWarp::new(&g, &straight(50.0, 0.0), 300.0).unwrap();
        let at = narrow.locate([50.0, 5.0, -600.0]).unwrap();
        let mapped = narrow.map(&at).unwrap();
        assert!(close(mapped.position, [25.0, 5.0, -600.0]), "{mapped:?}");
        // Normals tilt the opposite way to tangents under a lateral squeeze.
        let n = mapped.normal([1.0, 1.0, 0.0]);
        let t = mapped.tangent([1.0, 1.0, 0.0]);
        assert!(n[0] > 1.9 && (t[0] - 0.5).abs() < 1e-9, "{n:?} {t:?}");
        assert_eq!(mapped.rotation()[0], [1.0, 0.0, 0.0]);
    }

    #[test]
    fn structure_changes_and_bad_radii_are_refused() {
        let g = straight(100.0, 0.0);
        let mut fewer = g.clone();
        fewer.nodes.pop();
        assert!(matches!(TrackWarp::new(&g, &fewer, 300.0), Err(WarpError::Structure { .. })));
        assert_eq!(TrackWarp::new(&g, &g, 0.0).unwrap_err(), WarpError::Radius(0.0));
        assert!(TrackWarp::new(&g, &g, f64::NAN).is_err());
    }
}
