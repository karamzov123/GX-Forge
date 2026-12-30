//! Keeping an in-game course's own road wherever it was not changed.
//!
//! A course whose road was changed to normal points remembers what the change
//! made ([`Converted`]). Where the layout still equals that, a build puts the
//! course's own pieces back: its track nodes with their segment trees, byte
//! for byte but for the lap distances. Only what was touched is generated,
//! and it is made to meet the course's road exactly at both ends
//! (working notes "2026-12-28-kept-roads-design").

use crate::convert::Lanes;
use crate::course::CourseRoad;
use crate::curve::{Channel, Keyframe, SegmentCurves};
use crate::generate::{GenerateError, GeneratedTrack, LOOP_TIME};
use crate::layout::{Layout, LayoutPoint};
use crate::refit::{Lens, RefitError};
use crate::roads::RoadId;
use crate::warp::{Frame, frame};
use gx_formats::coli_layout::{TrackGraph, TrackGraphNode};
use serde::{Deserialize, Serialize};

type V = [f64; 3];

/// What a course's road was as it became normal points.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Converted {
    /// The points the course's own road had then, and what goes with them:
    /// the course was perhaps bent already.
    pub bent: Vec<LayoutPoint>,
    pub road: CourseRoad,
    /// The road of normal points as it was made.
    pub layout: Box<Layout>,
    /// Where each of its points is on the course's own lap.
    pub at: Vec<f32>,
    /// From where to where on that lap each of its free roads runs beside
    /// the first: roads of the course that never join it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub beside: Vec<(f32, f32)>,
}

impl Converted {
    /// The course's own road as it was then.
    pub fn lens(&self) -> Lens {
        Lens { anchors: self.road.anchors.clone(), points: self.bent.clone(), widths: self.road.widths.clone() }
    }

    /// Its free roads that are in `layout` as they were, and where those
    /// that are not run beside the first.
    fn roads<'a>(&'a self, layout: &'a Layout) -> (Vec<(&'a crate::layout::Road, (f32, f32))>, Vec<(f32, f32)>) {
        let (there, gone): (Vec<_>, Vec<_>) = self.layout.roads.iter().zip(self.beside.iter().copied()).partition(|(road, _)| layout.roads.contains(road));
        (there, gone.into_iter().map(|(_, span)| span).collect())
    }

    fn sound(&self) -> bool {
        let points = self.layout.points.len();
        points >= 4 && self.at.len() == points && self.at.first() == Some(&0.0) && self.at.windows(2).all(|w| w[1] > w[0]) && self.road.fits(self.bent.len())
    }
}

/// A stretch of the lap that is the course's own.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Kept {
    /// On the course's lap; `to` runs past the lap's end over its start line.
    pub from: f64,
    pub to: f64,
    /// Its first track node, and how many follow one another round the lap.
    pub node: usize,
    pub nodes: usize,
    /// Distances on the layout's road, between which nothing is generated.
    pub at: (f64, f64),
}

/// What of a layout is the course's own, and what is to be generated.
#[derive(Debug, Clone, PartialEq)]
pub struct Plan {
    /// In lap order.
    pub kept: Vec<Kept>,
    /// The layout without the items that are on kept road.
    pub layout: Layout,
    /// The layout's lap length, and the course's.
    pub length: f64,
    pub lap: f64,
    /// How many track nodes the course has.
    count: usize,
    /// Where they begin on its lap.
    node_starts: Vec<f64>,
    /// Whether the lap begins at the course's own start line.
    own_start: bool,
    pins: Vec<Pin>,
    /// Stretches near the course's: from and to on the layout's road, and
    /// on the course's lap.
    like: Vec<[f64; 4]>,
}

/// Where generated road meets the course's.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Pin {
    /// Distance on the layout's road.
    at: f64,
    /// How the course's road lies there, and which way it goes.
    target: Frame,
    way: V,
}

/// Shorter stretches of the course's road are not worth two joins.
const LEAST: f64 = 150.0;
/// How far a join is moved to have it on plain road.
const PLAIN: f64 = 500.0;
/// Over what distance generated road is brought to the course's at a join.
const REACH: f64 = 140.0;
/// How far points may be moved for the course's own racing line to still
/// suit the road.
const NEAR: f32 = 100.0;
/// Two items at distances closer than this are at one place.
const SAME: f64 = 0.75;

fn dot(a: V, b: V) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: V, b: V) -> V {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn sub(a: V, b: V) -> V {
    std::array::from_fn(|k| a[k] - b[k])
}

fn unit(v: V) -> Option<V> {
    let l = dot(v, v).sqrt();
    (l > 1e-9 && l.is_finite()).then(|| v.map(|x| x / l))
}

/// Something along a road.
struct Item<'a> {
    /// What it is, but for its place.
    what: String,
    from: f64,
    to: f64,
    /// A look: what of its course lies where counts too.
    look: Option<&'a crate::layout::RoadLook>,
}

impl Item<'_> {
    /// Whether this and `other`, measured from the starts of two spans
    /// `length` long, are the same there.
    fn alike(&self, start: f64, other: &Item, other_start: f64, length: f64) -> bool {
        let clip = |item: &Item, start: f64| ((item.from - start).max(0.0), (item.to - start).min(length));
        let (a, b) = (clip(self, start), clip(other, other_start));
        if self.what != other.what || (a.0 - b.0).abs() > SAME || (a.1 - b.1).abs() > SAME {
            return false;
        }
        match (self.look, other.look) {
            (Some(x), Some(y)) => [(a.0, b.0), (a.1, b.1)].iter().all(|(p, q)| (x.source_at((start + p) as f32) - y.source_at((other_start + q) as f32)).abs() < 3.0),
            _ => true,
        }
    }

    /// How much of it is on the span from `start`, `length` long.
    fn over(&self, start: f64, length: f64) -> f64 {
        self.to.min(start + length) - self.from.max(start)
    }
}

fn items(layout: &Layout) -> Vec<Item<'_>> {
    let mut out = Vec::new();
    fn add<T: std::fmt::Debug>(out: &mut Vec<Item>, kind: &str, item: &T, from: f32, to: f32) {
        out.push(Item { what: format!("{kind} {item:?}"), from: f64::from(from), to: f64::from(to), look: None });
    }
    for d in layout.effects.dash.iter().filter(|d| !d.hidden) {
        add(&mut out, "dash", &crate::generate::DashPlate { at: 0.0, ..*d }, d.at - d.length / 2.0, d.at + d.length / 2.0);
    }
    for r in layout.effects.recover.iter().filter(|r| !r.hidden) {
        add(&mut out, "recover", &crate::generate::RecoverStrip { from: 0.0, to: 0.0, ..r.clone() }, r.from, r.to);
    }
    for p in layout.effects.surfaces.iter().filter(|p| !p.hidden) {
        add(&mut out, "surface", &crate::generate::SurfacePatch { from: 0.0, to: 0.0, ..p.clone() }, p.from, p.to);
    }
    for s in layout.sections.iter().filter(|s| !s.hidden) {
        add(&mut out, "tube", &crate::generate::ShapeSection { from: 0.0, to: 0.0, ..s.clone() }, s.from, s.to);
    }
    for r in layout.rails.iter().filter(|r| !r.hidden) {
        add(&mut out, "rail", &crate::generate::RailSection { from: 0.0, to: 0.0, ..*r }, r.from, r.to);
    }
    for p in layout.profiles.iter().filter(|p| !p.hidden) {
        add(&mut out, "profile", &crate::generate::ProfileSection { from: 0.0, to: 0.0, ..*p }, p.from, p.to);
    }
    for b in layout.branches.iter().filter(|b| !b.hidden) {
        add(&mut out, "branch", &crate::generate::Branch { from: 0.0, to: 0.0, ..b.clone() }, b.from, b.to);
    }
    for g in &layout.gaps {
        add(&mut out, "gap", &(), g.from, g.to);
    }
    for l in layout.looks.iter().filter(|l| !l.hidden) {
        out.push(Item { what: format!("look {} {}", l.stage, l.reversed), from: f64::from(l.span().0), to: f64::from(l.span().1), look: Some(l) });
    }
    for p in layout.paint.iter().filter(|p| !p.hidden) {
        add(&mut out, "paint", &crate::layout::Paint { from: 0.0, to: 0.0, ..p.clone() }, p.from, p.to);
    }
    for u in &layout.design_uses {
        add(&mut out, "design", &u.design, u.from, u.to);
    }
    out
}

/// The course's road (`graph`, as the game has it) bent as it was when
/// `layout` was given normal points. `None`: that is not said.
pub fn bent(layout: &Layout, graph: &TrackGraph) -> Result<Option<TrackGraph>, RefitError> {
    let Some(was) = layout.course.as_ref().and_then(|c| c.converted.as_deref()) else { return Ok(None) };
    let lens = was.lens();
    let fitted = crate::refit::baseline(graph, &lens)?;
    let mut bent = crate::refit::apply(graph, &fitted, &lens)?.graph;
    if bent != *graph {
        crate::edit::recompute_edited(graph, &mut bent, crate::edit::EditOptions { allow_stale: true }).map_err(|_| RefitError::Shape("the course's road cannot be read"))?;
    }
    Ok(Some(bent))
}

/// What of `layout` is still the road of the course whose track graph (bent
/// as [`Converted::lens`] says) is `graph`. `None`: nothing is.
pub fn plan(layout: &Layout, graph: &TrackGraph) -> Result<Option<Plan>, RefitError> {
    let Some(was) = layout.course.as_ref().filter(|c| c.road.is_none()).and_then(|c| c.converted.as_deref()).filter(|c| c.sound()) else { return Ok(None) };
    let old = &was.layout;
    let same_art = |l: &Layout| (l.road_texture.clone(), l.road_texture_tile, l.barrier_texture.clone(), l.barrier_texture_tile);
    if layout.open || layout.roads.iter().any(crate::layout::Road::is_raced) || same_art(layout) != same_art(old) {
        return Ok(None);
    }
    let unread = RefitError::Shape("the course's road cannot be read");
    let lanes = Lanes::new(graph, 0)?;
    let lap = lanes.end();
    let (Some(path), Some(old_path)) = (layout.path_of(RoadId::Lap, 2.0), old.path_of(RoadId::Lap, 8.0)) else { return Err(unread) };
    let (length, old_length) = (f64::from(path.length), f64::from(old_path.length));
    let (n, m) = (layout.points.len(), old.points.len());

    // Which of the course's points each point still is.
    let key = |p: &LayoutPoint, width: f32| [p.x, p.y, p.z, p.bank, p.width.unwrap_or(width)].map(f32::to_bits);
    let mut known: std::collections::HashMap<[u32; 5], Vec<usize>> = std::collections::HashMap::new();
    for (j, p) in old.points.iter().enumerate() {
        known.entry(key(p, old.width)).or_default().push(j);
    }
    let mut is: Vec<Option<usize>> = Vec::with_capacity(n);
    for p in &layout.points {
        let last = is.last().copied().flatten();
        let next = last.map(|j: usize| (j + 1) % m);
        is.push(known.get(&key(p, layout.width)).and_then(|all| all.iter().copied().find(|j| Some(*j) == next).or(all.first().copied())));
    }
    let follows = |i: usize| matches!((is[i % n], is[(i + 1) % n]), (Some(a), Some(b)) if (a + 1) % m == b);
    // Spans of road between two points that lie as they did.
    let mut good: Vec<bool> = (0..n).map(|i| follows(i + n - 1) && follows(i) && follows(i + 1)).collect();

    // And with the same things on them. (Items may run on past a span that
    // changed, or be cut there: only what is on this one counts.)
    let at = |i: usize| if i == n { length } else { f64::from(path.point_distances[i]) };
    let old_at = |j: usize| if j == m { old_length } else { f64::from(old_path.point_distances[j]) };
    let (mut now, mut before) = (items(layout), items(old));
    // Ground beside the road opens its rails there: that is new road. (The
    // course's own roads that are laid so do it before and after.)
    let (own_roads, gone) = was.roads(layout);
    let others = layout.roads.iter().filter(|r| r.ground && !r.hidden).count() > own_roads.len();
    if others || !gone.is_empty() {
        for (layout, items) in [(layout, &mut now), (old, &mut before)] {
            if layout.roads.iter().any(|r| r.ground && !r.hidden) {
                let opened = layout.track().map_err(|_| RefitError::Shape("the road with its solid ground cannot be made"))?.opened_by_ground();
                items.extend(opened.into_iter().map(|(from, to)| Item { what: "ground".into(), from: f64::from(from), to: f64::from(to), look: None }));
            }
        }
    }
    for i in 0..n {
        let Some(j) = is[i].filter(|_| good[i]) else { continue };
        let (a, b, span) = (at(i), old_at(j), at(i + 1) - at(i));
        let all_in = |these: &[Item], start: f64, those: &[Item], other: f64| {
            these.iter().filter(|x| x.over(start, span) > 2.0 * SAME).all(|x| those.iter().any(|y| y.over(other, span) > -SAME && x.alike(start, y, other, span)))
        };
        good[i] = all_in(&now, a, &before, b) && all_in(&before, b, &now, a);
    }

    // Roads side by side and jumps are the course's own whole or not at all.
    let span_on_course = |i: usize| {
        let j = is[i]?;
        Some((f64::from(was.at[j]), if j + 1 == m { lap } else { f64::from(was.at[j + 1]) }))
    };
    for (i, good) in good.iter_mut().enumerate() {
        if span_on_course(i).is_some_and(|(a, b)| gone.iter().any(|&(from, to)| a < f64::from(to) && b > f64::from(from))) {
            *good = false;
        }
    }
    let mut whole = lanes.forks();
    // (A small step can be met at either edge.)
    whole.extend(lanes.leaps(lap).iter().filter(|leap| leap.flown).map(|leap| (leap.from - 1.0, leap.to + 1.0)));
    for _ in 0..whole.len() + 1 {
        let mut again = false;
        for &(from, to) in &whole {
            let over = |i: &usize| span_on_course(*i).is_some_and(|(a, b)| a < to && b > from);
            let all: Vec<usize> = (0..n).filter(over).collect();
            // (It is still there when its spans follow one another over it.)
            let there = all.iter().all(|&i| good[i]) && all.windows(2).all(|w| w[1] == w[0] + 1) && all.first().zip(all.last()).and_then(|(a, b)| Some((span_on_course(*a)?.0, span_on_course(*b)?.1))).is_some_and(|(a, b)| a <= from.max(0.0) + 0.05 && b >= to.min(lap) - 0.05);
            if !there {
                for i in all.into_iter().filter(|&i| good[i]).collect::<Vec<_>>() {
                    good[i] = false;
                    again = true;
                }
            }
        }
        if !again {
            break;
        }
    }

    // Changed stretches that still run about where the course does: the
    // computer's racers can drive them by the course's own line.
    let mut like = Vec::new();
    if n == m {
        let near = |i: usize| {
            let (p, q) = (&layout.points[i % n], &old.points[i % n]);
            (p.x - q.x).hypot(p.y - q.y).hypot(p.z - q.z) <= NEAR
        };
        for run in (0..n).collect::<Vec<_>>().chunk_by(|&a, &b| good[a] == good[b]) {
            // (Where roads part, the course's line may be on any of them, and
            // a pipe's goes up its sides.)
            let (from, to) = (f64::from(was.at[run[0]]), was.at.get(run[run.len() - 1] + 1).map_or(lap, |&s| f64::from(s)));
            let odd = lanes.0.iter().any(|lane| lane.is_shaped() && lane.at.0 < to && lane.at.1 > from);
            if !odd && !lanes.forks().iter().any(|f| f.0 < to && f.1 > from) && run.iter().all(|&i| near(i) && near(i + 1)) {
                like.extend(run.iter().map(|&i| [at(i), at(i + 1), f64::from(was.at[i]), was.at.get(i + 1).map_or(lap, |&s| f64::from(s))]));
            }
        }
    }

    // Runs of good spans, in lap order. (The start line is a node's end: a
    // run over it is two, unless it is the course's own start line.)
    let starts_alike = is[0] == Some(0);
    let (mut kept, mut pins) = (Vec::new(), Vec::new());
    let mut i = 0;
    while i < n {
        if !good[i] {
            i += 1;
            continue;
        }
        let first = i;
        while i < n && good[i] && (i == first || follows(i - 1)) {
            i += 1;
        }
        let Some(a) = is[first] else { continue };
        let from = f64::from(was.at[a]);
        let to = from + (first..i).filter_map(span_on_course).map(|(a, b)| b - a).sum::<f64>();
        let (whole_start, whole_end) = (first == 0 && starts_alike, i == n && starts_alike);
        let Some(run) = lanes.run(from, to, whole_start, whole_end, &whole) else { continue };
        // Where the joins are on the layout's road.
        let place = |s: f64, target: &Frame| -> f64 {
            let mut left = s - from;
            let mut guess = at(i);
            for k in first..i {
                let Some((a, b)) = span_on_course(k) else { continue };
                if left <= b - a {
                    guess = at(k) + (at(k + 1) - at(k)) * (left / (b - a).max(1e-6)).clamp(0.0, 1.0);
                    break;
                }
                left -= b - a;
            }
            // To where the road goes through the join's cross-section.
            for _ in 0..8 {
                let Some(p) = path.samples.get(path.samples.partition_point(|p| f64::from(p.distance) < guess).min(path.samples.len() - 1)) else { break };
                let ahead = dot(sub(target.origin, p.position.map(f64::from)), p.tangent.map(f64::from));
                let next = (f64::from(p.distance) + ahead).clamp(guess - 20.0, guess + 20.0);
                if (next - guess).abs() < 0.01 {
                    break;
                }
                guess = next;
            }
            guess.clamp(0.0, length)
        };
        let (Some(start), Some(end)) = (lanes.pose(run.node, false), lanes.pose((run.node + run.nodes - 1) % lanes.count(), true)) else { continue };
        let (a, b) = (if whole_start { 0.0 } else { place(run.from, &start.0) }, if whole_end { length } else { place(run.to, &end.0) });
        if b - a < LEAST * 0.5 {
            continue;
        }
        pins.push(Pin { at: a, target: start.0, way: start.1 });
        pins.push(Pin { at: b, target: end.0, way: end.1 });
        kept.push(Kept { at: (a, b), ..run });
    }
    if kept.is_empty() {
        return Ok(None);
    }
    // Two that meet at the start line need no join there.
    if starts_alike {
        let (open, close) = (kept.first().is_some_and(|k| k.at.0 == 0.0), kept.last().is_some_and(|k| k.at.1 == length));
        pins.retain(|p| !(open && close && (p.at == 0.0 || p.at == length)));
    }

    // Only what is generated keeps its items.
    let inside = |from: f32, to: f32| kept.iter().any(|k| f64::from(from) >= k.at.0 - 0.5 && f64::from(to) <= k.at.1 + 0.5);
    let mut rest = layout.clone();
    rest.effects.dash.retain(|d| !inside(d.at, d.at));
    rest.effects.recover.retain(|r| !inside(r.from, r.to));
    rest.effects.surfaces.retain(|p| !inside(p.from, p.to));
    rest.sections.retain(|s| !inside(s.from, s.to));
    rest.rails.retain(|r| !inside(r.from, r.to));
    rest.profiles.retain(|p| !inside(p.from, p.to));
    rest.branches.retain(|b| !inside(b.from, b.to));
    rest.gaps.retain(|g| !inside(g.from, g.to));
    // (A road of the course that never joins the first is the course's own
    // where the first is.)
    let own = |(from, to): (f32, f32)| kept.iter().any(|k| [0.0, lap].iter().any(|over| k.from <= f64::from(from) + over + 1.0 && f64::from(to) + over - 1.0 <= k.to));
    rest.roads.retain(|road| !own_roads.iter().any(|(there, span)| *there == road && own(*span)));
    Ok(Some(Plan { kept, layout: rest, length, lap, count: lanes.count(), node_starts: lanes.0.iter().map(|lane| lane.at.0).collect(), own_start: starts_alike, pins, like }))
}

impl Plan {
    /// Whether the whole lap is the course's own.
    pub fn is_whole(&self) -> bool {
        self.kept.len() == 1 && self.kept[0].at == (0.0, self.length)
    }

    /// Curve times of the layout's road between which it is the course's own.
    pub fn undrawn(&self) -> Vec<(f32, f32)> {
        self.kept.iter().map(|k| (self.time(k.at.0), self.time(k.at.1))).collect()
    }

    fn time(&self, d: f64) -> f32 {
        if d >= self.length { LOOP_TIME } else { (d / self.length * f64::from(LOOP_TIME)) as f32 }
    }

    /// The looks on `track`, the generated one, cut where the course's own
    /// road begins.
    pub fn looks(&self, track: &GeneratedTrack) -> Vec<crate::layout::RoadLook> {
        let sampler = track.surface_sampler();
        let count = sampler.road_samples().len() - 1;
        let mut left = self.layout.looks.clone();
        for (from, to) in self.undrawn() {
            let (from, to) = (track.distance_in(count, from), track.distance_in(count, to));
            left = left
                .into_iter()
                .flat_map(|look| {
                    let (a, b) = look.span();
                    if to <= a || from >= b {
                        return vec![look];
                    }
                    // (A look is 20 units long or more.)
                    let before = (from - a >= 20.5).then(|| look.split(from).0);
                    let after = (b - to >= 20.5).then(|| look.split(to).1);
                    before.into_iter().chain(after).collect()
                })
                .collect();
        }
        left.retain(|look| look.source_to - look.source_from >= 20.0);
        left
    }

    /// The stretches of the course's lap that are not in the track, rising;
    /// one over the start line is given as two.
    pub fn replaced(&self) -> Vec<(f64, f64)> {
        let mut kept: Vec<(f64, f64)> = self.kept.iter().flat_map(|k| if k.to > self.lap + 1e-6 { vec![(k.from, self.lap), (0.0, k.to - self.lap)] } else { vec![(k.from, k.to)] }).collect();
        kept.sort_by(|a, b| a.0.total_cmp(&b.0));
        let (mut out, mut from) = (Vec::new(), 0.0);
        for (a, b) in kept {
            if a > from + 1e-3 {
                out.push((from, a));
            }
            from = f64::max(from, b);
        }
        if from < self.lap - 1e-3 {
            out.push((from, self.lap));
        }
        out
    }

    /// Whether the course's own road at its lap distance `s` is in the track.
    pub fn keeps(&self, s: f64) -> bool {
        self.kept.iter().any(|k| (k.from..=k.to).contains(&s) || (k.from..=k.to).contains(&(s + self.lap)))
    }

    /// The stretches of the layout's road to generate, each with how many of
    /// the course's nodes were there.
    fn made(&self) -> Vec<(f64, f64, usize)> {
        let count = self.count.max(1);
        let gone = |after: &Kept, before: &Kept| (before.node + 2 * count - (after.node + after.nodes) % count) % count;
        let (Some(first), Some(last)) = (self.kept.first(), self.kept.last()) else { return Vec::new() };
        let mut out: Vec<(f64, f64, usize)> = self.kept.windows(2).map(|w| (w[0].at.1, w[1].at.0, gone(&w[0], &w[1]))).collect();
        // Over the start line it is two.
        let (head, tail) = (first.at.0, self.length - last.at.1);
        let over = gone(last, first);
        let before = if over > 0 && first.node <= over && self.own_start { first.node } else { (over as f64 * head / (head + tail).max(1e-6)).round() as usize };
        out.insert(0, (0.0, head, before));
        out.push((last.at.1, self.length, over.saturating_sub(before)));
        out.retain(|r| r.1 - r.0 > 1e-3);
        out
    }

    /// The track to generate: it meets the course's road at the joins, with a
    /// track node ending at each. Where the road is new there are as many
    /// nodes as the course had, so that all others keep their numbers: the
    /// game treats some specially. With `hold` a longer road gets no more.
    pub fn track(&self, hold: bool) -> Result<GeneratedTrack, GenerateError> {
        let usual = self.lap / self.count.max(1) as f64;
        let wanted: Vec<(f64, f64, usize)> = self
            .made()
            .into_iter()
            .map(|(a, b, was)| {
                // (A jump is one step, however deep.)
                let flown: f64 = self.layout.gaps.iter().map(|g| (f64::from(g.to).min(b) - f64::from(g.from).max(a)).max(0.0)).sum();
                let least = (b - a - flown) / if hold { 900.0 } else { f64::max(3.0 * usual, 60.0) };
                (a, b, was.max(least.ceil() as usize).max(1))
            })
            .collect();
        let mut layout = self.layout.clone();
        layout.max_nodes = None;
        layout.node_spacing = layout.node_spacing.clamp(5.0, 1000.0);
        let mut counts: Vec<usize> = wanted.iter().map(|w| w.2).collect();
        let mut best: Option<(usize, GeneratedTrack)> = None;
        // (A tube or a rail that ends inside a node cuts it in two.)
        for _ in 0..4 {
            let track = layout.track_with(&|track| {
                self.pin(track);
                self.divide(track, &wanted, &counts);
            })?;
            let mut off = 0;
            for ((a, b, want), count) in wanted.iter().zip(&mut counts) {
                let (a, b) = (self.time(*a), self.time(*b));
                let got = track.times.windows(2).filter(|w| (a..b).contains(&((w[0] + w[1]) / 2.0))).count();
                off += got.abs_diff(*want);
                *count = (*count + want).saturating_sub(got).max(1);
            }
            if best.as_ref().is_none_or(|(least, _)| off < *least) {
                best = Some((off, track));
            }
            if off == 0 {
                break;
            }
        }
        best.map(|(_, track)| track).ok_or(GenerateError::Parameter("node_spacing"))
    }

    /// The whole of `layout`'s road, as it is where it is generated: to show
    /// it and place things on it.
    pub fn shown(&self, layout: &Layout) -> Result<GeneratedTrack, GenerateError> {
        layout.track_with(&|track| self.pin(track))
    }

    /// Curve times on the layout's road at which the nodes of the build
    /// begin; `track` is [`Self::track`]'s.
    pub fn node_times(&self, track: &GeneratedTrack) -> Vec<f32> {
        let own = self.kept.iter().map(|k| (self.time(k.at.0), self.time(k.at.1))).collect::<Vec<_>>();
        let made = track.times.windows(2).filter(|w| !own.iter().any(|o| (o.0..o.1).contains(&((w[0] + w[1]) / 2.0)))).map(|w| w[0]);
        let kept = self.kept.iter().flat_map(|k| {
            (k.node..k.node + k.nodes).map(move |n| {
                let start = self.node_starts[n % self.count] + if n >= self.count { self.lap } else { 0.0 };
                self.time(k.at.0 + (k.at.1 - k.at.0) * ((start - k.from) / (k.to - k.from)).clamp(0.0, 1.0))
            })
        });
        let mut all: Vec<f32> = made.chain(kept).collect();
        all.sort_by(f32::total_cmp);
        all
    }

    /// How much of the lap is the course's own, from 0 to 1.
    pub fn share(&self) -> f64 {
        (self.kept.iter().map(|k| k.at.1 - k.at.0).sum::<f64>() / self.length.max(1.0)).clamp(0.0, 1.0)
    }

    /// Give `track` node ends at every join, and `counts` nodes on each of
    /// the stretches `made`.
    fn divide(&self, track: &mut GeneratedTrack, made: &[(f64, f64, usize)], counts: &[usize]) {
        let mut all: Vec<(f64, f64, usize)> = made.iter().zip(counts).map(|(m, count)| (m.0, m.1, *count)).collect();
        all.extend(self.kept.iter().map(|k| (k.at.0, k.at.1, ((k.at.1 - k.at.0) / 200.0).ceil().max(1.0) as usize)));
        all.sort_by(|a, b| a.0.total_cmp(&b.0));
        let rest = &self.layout;
        let edges: Vec<f64> = (rest.sections.iter().filter(|s| !s.hidden).map(|s| (s.from, s.to)))
            .chain(rest.rails.iter().filter(|r| !r.hidden).map(|r| (r.from, r.to)))
            .chain(rest.profiles.iter().filter(|p| !p.hidden).map(|p| (p.from, p.to)))
            .chain(rest.branches.iter().filter(|b| !b.hidden).map(|b| (b.from, b.to)))
            .chain(rest.gaps.iter().map(|g| (g.from, g.to)))
            .flat_map(|(from, to)| [f64::from(from), f64::from(to)])
            .collect();
        // (And each half of a tube's mouths.)
        let mouths = rest.sections.iter().filter(|s| !s.hidden).flat_map(|s| {
            let ramp = s.shape.ramp(s.transition);
            [s.from - 2.0 * ramp, s.from - ramp, s.to + ramp, s.to + 2.0 * ramp].map(f64::from)
        });
        let edges: Vec<f64> = edges.into_iter().chain(mouths).collect();
        track.times = vec![0.0];
        for (a, b, count) in all {
            // Tubes, rails and profiles begin and end with a node.
            let mut ends: Vec<f64> = vec![a, b];
            for edge in &edges {
                if ends.iter().all(|e| (e - edge).abs() > 8.0) && *edge > a && *edge < b {
                    ends.push(*edge);
                }
            }
            ends.sort_by(f64::total_cmp);
            // The nodes go where they would be longest; a jump is one step.
            let jump = |k: usize| rest.gaps.iter().any(|g| f64::from(g.from) < ends[k] + 8.0 && ends[k + 1] < f64::from(g.to) + 8.0);
            let mut parts = vec![1usize; ends.len() - 1];
            for _ in parts.len()..count {
                let size = |k: usize| (ends[k + 1] - ends[k]) / parts[k] as f64;
                if let Some(k) = (0..parts.len()).filter(|k| !jump(*k)).max_by(|x, y| size(*x).total_cmp(&size(*y))) {
                    parts[k] += 1;
                }
            }
            for (k, parts) in parts.into_iter().enumerate() {
                let (a, b) = (self.time(ends[k]), self.time(ends[k + 1]));
                track.times.extend((1..=parts).map(|i| if i == parts { b } else { a + (b - a) * i as f32 / parts as f32 }));
            }
        }
    }

    /// Bring the road of `track` to the course's at the joins.
    fn pin(&self, track: &mut GeneratedTrack) {
        let to_time = f64::from(LOOP_TIME) / self.length;
        let chain = &mut track.chain;
        if chain.segments.len() == 1 {
            // A road that lies level everywhere has no roll of its own yet.
            let mut road = SegmentCurves::default();
            road.channels[0] = std::mem::take(&mut chain.segments[0].channels[0]);
            chain.segments.extend([SegmentCurves::default(), road]);
        }
        let before = chain.clone();
        let length = self.length;
        // How far round the lap from a join.
        let away = |s: f64, pin: &Pin| (s - pin.at + length / 2.0).rem_euclid(length) - length / 2.0;
        let reach = |pin: &Pin| {
            let other = self.pins.iter().map(|q| away(q.at, pin).abs()).filter(|d| *d > 1.0).fold(f64::MAX, f64::min);
            REACH.min(other * 0.5)
        };
        let reaches: Vec<f64> = self.pins.iter().map(reach).collect();
        let deltas: Vec<Option<(V, V, f64, V, f64)>> = self
            .pins
            .iter()
            .map(|pin| {
                let here = frame(&before, (pin.at * to_time) as f32)?;
                let target = facing(&pin.target);
                let (turn, by) = turn_between([here.right, here.up, here.forward], [target.right, target.up, target.forward]);
                let (a, b) = (frame(&before, ((pin.at - 0.5).max(0.0) * to_time) as f32)?, frame(&before, ((pin.at + 0.5).min(length) * to_time) as f32)?);
                let way = unit(sub(b.origin, a.origin))?;
                Some((sub(target.origin, here.origin), turn, by, sub(pin.way, way), target.width - here.width))
            })
            .collect();
        // The road at a distance: where, its cross-section, its width.
        let pose = |s: f64| -> Option<(V, V, V, f64)> {
            let f = frame(&before, (s.clamp(0.0, length) * to_time) as f32)?;
            let (mut origin, mut right, mut forward, mut width) = (f.origin, f.right, f.forward, f.width);
            for ((pin, reach), delta) in self.pins.iter().zip(&reaches).zip(&deltas) {
                let d = away(s, pin);
                let Some((offset, turn, by, way, wider)) = delta.filter(|_| d.abs() < *reach) else { continue };
                let x = 1.0 - d.abs() / reach;
                let w = x * x * (3.0 - 2.0 * x);
                origin = std::array::from_fn(|k| origin[k] + w * (offset[k] + d * way[k]));
                (right, forward) = (turned(right, turn, by * w), turned(forward, turn, by * w));
                width += w * wider;
                break;
            }
            Some((origin, right, forward, width))
        };
        let read = |s: f64| -> Option<[f64; 7]> {
            let (p, right, t, width) = pose(s)?;
            let t = unit(t)?;
            let (yaw, pitch) = ((-t[0]).atan2(-t[2]).to_degrees(), t[1].clamp(-1.0, 1.0).asin().to_degrees());
            Some([pitch, yaw, -crate::fine::bank_along(t, right), p[0], p[1], p[2], width])
        };
        let channel_of = |k: usize| match k {
            0 => (0, 3),
            1 => (0, 4),
            2 => (1, 5),
            6 => (2, 0),
            k => (0, k + 3),
        };
        let own = |s: f64| -> [f64; 7] { std::array::from_fn(|k| { let (segment, channel) = channel_of(k); f64::from(before.segments[segment].channels[channel].evaluate((s * to_time) as f32, before.segments[segment].statics[channel])) }) };
        // An angle said the way the curve around it says it.
        let nearest = |v: [f64; 7], to: [f64; 7]| -> [f64; 7] {
            let wrap = |d: f64| (d + 180.0).rem_euclid(360.0) - 180.0;
            let say = |v: [f64; 7]| -> [f64; 7] { std::array::from_fn(|k| if k < 3 { to[k] + wrap(v[k] - to[k]) } else { v[k] }) };
            let far = |v: &[f64; 7]| (0..3).map(|k| (v[k] - to[k]).abs()).sum::<f64>();
            let other = [180.0 - v[0], v[1] + 180.0, v[2] + 180.0, v[3], v[4], v[5], v[6]];
            let (a, b) = (say(v), say(other));
            if far(&a) <= far(&b) { a } else { b }
        };
        // Windows of the lap to say anew.
        let mut windows: Vec<(f64, f64)> = Vec::new();
        for (pin, reach) in self.pins.iter().zip(&reaches) {
            for turn in [-length, 0.0, length] {
                let (a, b) = ((pin.at + turn - reach).max(0.0), (pin.at + turn + reach).min(length));
                if b - a > 1e-3 {
                    windows.push((a, b));
                }
            }
        }
        windows.sort_by(|a, b| a.0.total_cmp(&b.0));
        windows.dedup_by(|next, last| {
            let one = next.0 <= last.1 + 1.0;
            if one {
                last.1 = last.1.max(next.1);
            }
            one
        });
        for (a, b) in windows {
            let count = ((b - a) / 5.0).ceil().max(2.0) as usize;
            let mut places: Vec<f64> = (0..=count).map(|k| a + (b - a) * k as f64 / count as f64).collect();
            // (A key at the join itself.)
            for pin in &self.pins {
                if let Some(near) = places.iter_mut().skip(1).take(count - 1).min_by(|x, y| (**x - pin.at).abs().total_cmp(&(**y - pin.at).abs())).filter(|x| (**x - pin.at).abs() < 5.0) {
                    *near = pin.at;
                }
            }
            places.sort_by(f64::total_cmp);
            places.dedup_by(|x, y| (*x - *y).abs() < 0.2);
            let mut said: Vec<(f64, [f64; 7], [f64; 7])> = Vec::with_capacity(places.len());
            for s in places {
                let Some(value) = read(s).map(|v| nearest(v, own(s))) else { continue };
                let h = 0.4;
                let (x, y) = ((s - h).max(0.0), (s + h).min(length));
                let (Some(p), Some(q)) = (read(x), read(y)) else { continue };
                let (p, q) = (nearest(p, value), nearest(q, value));
                said.push((s, value, std::array::from_fn(|k| (q[k] - p[k]) / (y - x) / to_time)));
            }
            let (ta, tb) = ((a * to_time) as f32, (b * to_time) as f32);
            for k in 0..7 {
                let (segment, channel) = channel_of(k);
                let old = &before.segments[segment].channels[channel];
                let keys = &mut chain.segments[segment].channels[channel];
                let key = |s: f64, value: f64, slope: f64| Keyframe {
                    interpolation: 2,
                    time: if s >= length { LOOP_TIME } else { (s * to_time) as f32 },
                    value: value as f32,
                    tangent_in: slope as f32,
                    tangent_out: slope as f32,
                };
                let mut next: Vec<Keyframe> = keys.keys.iter().filter(|key| key.time < ta - 1e-6).copied().collect();
                let after: Vec<Keyframe> = keys.keys.iter().filter(|key| key.time > tb + 1e-6).copied().collect();
                if old.keys.len() < 2 && next.is_empty() && a > 0.0 {
                    // It was the same all along: it still is up to here.
                    next.push(key(0.0, own(0.0)[k], 0.0));
                }
                next.extend(said.iter().map(|(s, value, slope)| key(*s, value[k], slope[k])));
                if old.keys.len() < 2 && after.is_empty() && b < length {
                    next.push(key(length, own(length)[k], 0.0));
                }
                next.extend(after);
                *keys = Channel { keys: next };
            }
        }
    }

    /// The course's own nodes (`graph`, bent) and the generated ones
    /// (`made`, the graph of [`Self::track`]) as one lap, its grid still
    /// empty.
    pub fn splice(&self, graph: &TrackGraph, made: &TrackGraph) -> Spliced {
        let to_distance = self.length / f64::from(LOOP_TIME);
        let mut out = TrackGraph { roots: Vec::new(), nodes: Vec::new(), grid: vec![None; graph.grid.len()], track_length: 0.0 };
        let mut parts = Vec::new();
        let mut distance = 0.0f64;
        let mut add = |out: &mut TrackGraph, distance: &mut f64, from: &TrackGraph, nodes: &[usize]| {
            let mut roots: Vec<(usize, usize)> = Vec::new();
            for &n in nodes {
                let node = &from.nodes[n];
                let root = match roots.last() {
                    Some(&(was, now)) if was == node.root => now,
                    _ => {
                        out.roots.push(from.roots[node.root].clone());
                        roots.push((node.root, out.roots.len() - 1));
                        out.roots.len() - 1
                    }
                };
                let value = |r: &[u8; 0x50], at: usize| f64::from(f32::from_be_bytes([r[at], r[at + 1], r[at + 2], r[at + 3]]));
                let Some(first) = node.checkpoints.first() else { continue };
                let (start, end) = (value(first, 0x40), value(first, 0x44));
                let checkpoints = node
                    .checkpoints
                    .iter()
                    .map(|r| {
                        let mut r = *r;
                        for at in [0x40, 0x44] {
                            let d = (value(&r, at) - start + *distance) as f32;
                            r[at..at + 4].copy_from_slice(&d.to_be_bytes());
                        }
                        r
                    })
                    .collect();
                out.nodes.push(TrackGraphNode { checkpoints, root });
                *distance += end - start;
            }
        };
        let middle = |n: usize| {
            let r = &made.nodes[n].checkpoints[0];
            let t = |at: usize| f64::from(f32::from_be_bytes([r[at], r[at + 1], r[at + 2], r[at + 3]]));
            (t(0) + t(4)) / 2.0 * to_distance
        };
        let mut from = 0.0;
        let generated = |out: &mut TrackGraph, distance: &mut f64, parts: &mut Vec<Part>, from: f64, to: f64, add: &mut dyn FnMut(&mut TrackGraph, &mut f64, &TrackGraph, &[usize])| {
            let nodes: Vec<usize> = (0..made.nodes.len()).filter(|&n| !made.nodes[n].checkpoints.is_empty() && (from..to).contains(&middle(n))).collect();
            if !nodes.is_empty() {
                let (start, first) = (*distance, out.nodes.len());
                add(out, distance, made, &nodes);
                parts.push(Part { from: start, to: *distance, node: first, nodes: nodes.len(), of: Source::Made(from, to) });
            }
        };
        for k in &self.kept {
            generated(&mut out, &mut distance, &mut parts, from, k.at.0, &mut add);
            let nodes: Vec<usize> = (0..k.nodes).map(|i| (k.node + i) % graph.nodes.len()).collect();
            let (start, first) = (distance, out.nodes.len());
            add(&mut out, &mut distance, graph, &nodes);
            parts.push(Part { from: start, to: distance, node: first, nodes: nodes.len(), of: Source::Course(k.from, k.to) });
            from = k.at.1;
        }
        generated(&mut out, &mut distance, &mut parts, from, self.length, &mut add);
        out.track_length = distance as f32;
        Spliced { graph: out, parts, lap: self.lap, like: self.like.clone() }
    }
}

/// Where a part of the lap is from, and between which distances there.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Source {
    /// The course's own lap (the second may run past its end).
    Course(f64, f64),
    /// The layout's road.
    Made(f64, f64),
}

/// A part of a spliced lap.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Part {
    pub from: f64,
    pub to: f64,
    pub node: usize,
    pub nodes: usize,
    pub of: Source,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Spliced {
    pub graph: TrackGraph,
    /// In lap order, together the whole lap.
    pub parts: Vec<Part>,
    lap: f64,
    like: Vec<[f64; 4]>,
}

impl Spliced {
    /// Where distance `d` of the spliced lap is from.
    pub fn source(&self, d: f64) -> Option<Source> {
        let part = self.parts.iter().find(|p| d < p.to).or(self.parts.last())?;
        let share = ((d - part.from) / (part.to - part.from).max(1e-6)).clamp(0.0, 1.0);
        Some(match part.of {
            Source::Course(a, b) => {
                let s = (a + (b - a) * share).rem_euclid(self.lap);
                Source::Course(s, s)
            }
            Source::Made(a, b) => {
                let s = a + (b - a) * share;
                Source::Made(s, s)
            }
        })
    }

    /// The computer's racers' lines of the spliced lap, from the course's
    /// and the generated road's.
    pub fn ai_lines(&self, course: &[u8], made: &[u8], made_length: f64) -> Vec<u8> {
        use crate::ai_line::{AI_LINE_BYTES, AI_LINE_LANES, AI_LINE_SAMPLES};
        if course.len() != AI_LINE_BYTES || made.len() != AI_LINE_BYTES {
            return made.to_vec();
        }
        let total = f64::from(self.graph.track_length);
        let read = read_line;
        let mut out = vec![0; AI_LINE_BYTES];
        for lane in 0..AI_LINE_LANES {
            for i in 0..AI_LINE_SAMPLES {
                out[lane * AI_LINE_SAMPLES + i] = match self.source(total * i as f64 / AI_LINE_SAMPLES as f64) {
                    Some(Source::Course(s, _)) => read(course, lane, s / self.lap),
                    Some(Source::Made(s, _)) => match self.like.iter().find(|l| (l[0]..l[1]).contains(&s)) {
                        Some(&[a, b, from, to]) => read(course, lane, (from + (to - from) * (s - a) / (b - a)) / self.lap),
                        None => read(made, lane, s / made_length),
                    },
                    None => 0,
                };
            }
        }
        out
    }

    /// The zones for the computer's racers, from the course's own and those
    /// of the generated road; the list ends as the game wants it to.
    pub fn zones(&self, course: &[[u8; 20]], made: &[[u8; 20]]) -> Vec<[u8; 20]> {
        let value = |z: &[u8; 20], at: usize| f64::from(f32::from_be_bytes([z[at], z[at + 1], z[at + 2], z[at + 3]]));
        let mut out = Vec::new();
        for part in &self.parts {
            let (zones, a, b) = match part.of {
                Source::Course(a, b) => (course, a, b),
                Source::Made(a, b) => (made, a, b),
            };
            let turns: &[f64] = if matches!(part.of, Source::Course(..)) && b > self.lap { &[0.0, self.lap] } else { &[0.0] };
            for zone in zones.iter().filter(|z| value(z, 4) > -1.0) {
                for turn in turns {
                    let (from, to) = (value(zone, 0) + turn, value(zone, 4) + turn);
                    let (from, to) = (from.max(a), to.min(b));
                    if to - from < 0.5 {
                        continue;
                    }
                    let scale = (part.to - part.from) / (b - a).max(1e-6);
                    let mut zone = *zone;
                    for (at, d) in [(0, from), (4, to)] {
                        zone[at..at + 4].copy_from_slice(&((part.from + (d - a) * scale) as f32).to_be_bytes());
                    }
                    out.push(zone);
                }
            }
        }
        out.sort_by(|a, b| value(a, 0).total_cmp(&value(b, 0)));
        let mut end = [0u8; 20];
        end[..4].copy_from_slice(&(-1.0f32).to_be_bytes());
        end[4..8].copy_from_slice(&(-1.0f32).to_be_bytes());
        out.push(end);
        out
    }
}

/// `f` with its right side on the right (a course's may point either way).
fn facing(f: &Frame) -> Frame {
    let forward = unit(f.forward).unwrap_or(f.forward);
    let right = unit(cross(forward, f.up)).unwrap_or(f.right);
    Frame { forward, right, up: cross(right, forward), ..*f }
}

/// `v` turned about the unit vector `axis` by `angle` (radians).
fn turned(v: V, axis: V, angle: f64) -> V {
    let (sin, cos) = angle.sin_cos();
    let (side, along) = (cross(axis, v), dot(axis, v));
    std::array::from_fn(|k| v[k] * cos + side[k] * sin + axis[k] * along * (1.0 - cos))
}

/// The axis and angle that turn the directions `from` into `to`.
fn turn_between(from: [V; 3], to: [V; 3]) -> (V, f64) {
    // R = Σ to ⊗ from; its antisymmetric part is the axis times the sine.
    let r: [[f64; 3]; 3] = std::array::from_fn(|i| std::array::from_fn(|j| (0..3).map(|k| to[k][i] * from[k][j]).sum()));
    let axis = [r[2][1] - r[1][2], r[0][2] - r[2][0], r[1][0] - r[0][1]];
    let (sin, cos) = (dot(axis, axis).sqrt() / 2.0, (r[0][0] + r[1][1] + r[2][2] - 1.0) / 2.0);
    (unit(axis).unwrap_or([0.0, 1.0, 0.0]), sin.atan2(cos))
}

impl Lanes<'_> {
    pub(crate) fn count(&self) -> usize {
        self.0.len()
    }

    fn end(&self) -> f64 {
        self.0.last().map_or(0.0, |lane| lane.at.1)
    }

    /// Stretches where the course has roads side by side.
    pub(crate) fn forks(&self) -> Vec<(f64, f64)> {
        self.runs(|lane| lane.routes > 1 || lane.records > 1).into_iter().filter(|r| r.0).map(|r| (r.1, r.2)).collect()
    }

    /// How the road lies at the start or end of `node`, and where it goes.
    fn pose(&self, node: usize, end: bool) -> Option<(Frame, V)> {
        let lane = self.0.get(node)?;
        let (a, b) = lane.at;
        let near = (b - a).min(1.0);
        let (s, beside) = if end { (b, b - near) } else { (a, a + near) };
        // (The mouth of a tube is flat: no depth, no "up". It lies as the
        // tube does a little further in.)
        let mouth = || Some(Frame { origin: lane.origin(s), ..lane.floor(if end { b - near * 0.5 } else { a + near * 0.5 })? });
        let (f, g) = (lane.floor(s).or_else(mouth)?, lane.floor(beside)?);
        let way = if end { sub(f.origin, g.origin) } else { sub(g.origin, f.origin) };
        Some((f, unit(way).or(unit(f.forward))?))
    }

    /// Whole nodes from `from` to `to` (which may run past the lap's end),
    /// joined where the road is plain if there is such a place near. Neither
    /// join is inside one of `whole`.
    fn run(&self, from: f64, to: f64, own_start: bool, own_end: bool, whole: &[(f64, f64)]) -> Option<Kept> {
        let (count, lap) = (self.0.len(), self.end());
        let node = |k: usize| (&self.0[k % count], if k >= count { lap } else { 0.0 });
        let first = (0..2 * count).find(|&k| node(k).0.at.0 + node(k).1 >= from - 0.02)?;
        let last = (0..2 * count).rev().find(|&k| node(k).0.at.1 + node(k).1 <= to + 0.02)?;
        if last < first || last - first >= count {
            return None;
        }
        let free = |s: f64| {
            let s = s.rem_euclid(lap);
            !whole.iter().any(|(a, b)| s > *a + 0.01 && s < *b - 0.01)
        };
        let starts: Vec<usize> = (first..=last).filter(|&k| free(node(k).0.at.0 + 1e-3)).collect();
        let ends: Vec<usize> = (first..=last).filter(|&k| free(node(k).0.at.1 - 1e-3)).collect();
        let pick = |all: Vec<usize>, own: bool, distance: &dyn Fn(usize) -> f64| -> Option<usize> {
            let nearest = *all.first()?;
            if own {
                return Some(nearest);
            }
            Some(all.iter().copied().find(|&k| node(k).0.is_plain() && distance(k) < PLAIN).unwrap_or(nearest))
        };
        let a = pick(starts, own_start, &|k| node(k).0.at.0 + node(k).1 - from)?;
        let b = pick(ends.into_iter().rev().collect(), own_end, &|k| to - node(k).0.at.1 - node(k).1)?;
        let (from, to) = (node(a).0.at.0 + node(a).1, node(b).0.at.1 + node(b).1);
        if b < a || (to - from < LEAST && !(own_start && own_end)) {
            return None;
        }
        let shift = if a >= count { lap } else { 0.0 };
        Some(Kept { from: from - shift, to: to - shift, node: a % count, nodes: b - a + 1, at: (0.0, 0.0) })
    }
}

/// Where the surface that is driven on begins and ends in each node of
/// `graph`, whichever way its road is made.
/// `None`: it is too thin there to have a direction.
pub fn floors(graph: &TrackGraph) -> Result<Vec<Option<[[f64; 3]; 2]>>, RefitError> {
    let lanes = Lanes::new(graph, 0)?;
    Ok((0..lanes.count()).map(|node| Some([lanes.pose(node, false)?.0.origin, lanes.pose(node, true)?.0.origin])).collect())
}

/// `next` is `before` with its lap's points changed: what lies along the lap
/// stays at its place on the road, not at its distance from the start line.
/// Nothing is done where the change has moved such things itself.
pub fn follow(before: &Layout, next: &mut Layout) {
    if before.open || next.open || before.start != 0 || next.start != 0 || before.points == next.points {
        return;
    }
    let lists = |l: &Layout| (l.effects.clone(), l.sections.clone(), l.rails.clone(), l.profiles.clone(), l.looks.clone(), l.gaps.clone(), l.branches.clone(), l.paint.clone(), l.design_uses.clone());
    if lists(before) != lists(next) {
        return;
    }
    let measure = |l: &Layout| crate::layout::point_distances(&l.points, true, l.spline);
    let (Some((from, from_length)), Some((to, to_length))) = (measure(before), measure(next)) else { return };
    let (n, m) = (before.points.len(), next.points.len());
    let (from, to): (Vec<f64>, Vec<f64>) = if n == m {
        (from.into_iter().chain([from_length]).collect(), to.into_iter().chain([to_length]).collect())
    } else {
        // Points came or went: those before and after them are still there.
        let least = n.min(m);
        let head = (0..least).take_while(|&i| before.points[i] == next.points[i]).count().max(1);
        let tail = (0..least - head.min(least)).take_while(|&i| before.points[n - 1 - i] == next.points[m - 1 - i]).count();
        (
            from[..head].iter().chain(&from[n - tail..]).copied().chain([from_length]).collect(),
            to[..head].iter().chain(&to[m - tail..]).copied().chain([to_length]).collect(),
        )
    };
    let map = |d: f32| crate::layout::carry(f64::from(d), &from, &to) as f32;
    let mut looks = std::mem::take(&mut next.looks);
    for look in &mut looks {
        let (start, end) = look.span();
        let (a, b) = (map(start), map(end));
        let mut places: Vec<f32> = look.marks.iter().map(|m| if look.reversed { end - m[1] * (end - start) } else { start + m[1] * (end - start) }).collect();
        places.extend(from.iter().map(|d| *d as f32).filter(|d| *d > start + 1.0 && *d < end - 1.0));
        places.sort_by(f32::total_cmp);
        let was = look.clone();
        look.at = a;
        look.laid = Some(b - a);
        look.marks.clear();
        // Each place in order from the stretch's start; those that lie
        // evenly between their neighbours say nothing.
        let mut all: Vec<[f32; 2]> = places
            .into_iter()
            .map(|d| {
                let own = (was.source_at(d) - was.source_from) / (was.source_to - was.source_from);
                let laid = (map(d) - a) / (b - a);
                [own, if look.reversed { 1.0 - laid } else { laid }]
            })
            .collect();
        all.sort_by(|x, y| x[0].total_cmp(&y[0]));
        all.push([1.0, 1.0]);
        let mut last = [0.0f32; 2];
        let mut first = 0;
        for k in 0..all.len() - 1 {
            let ahead = all[k + 1];
            let off = all[first..=k].iter().any(|m| {
                let share = (m[0] - last[0]) / (ahead[0] - last[0]).max(1e-6);
                (last[1] + (ahead[1] - last[1]) * share - m[1]).abs() * (b - a) > 0.4
            });
            if off && all[k][0] > last[0] && all[k][1] > last[1] && all[k][0] < 1.0 && all[k][1] < 1.0 {
                last = all[k];
                look.marks.push(last);
                first = k + 1;
            }
        }
    }
    next.looks = looks;
    next.effects.dash.iter_mut().for_each(|d| d.at = map(d.at));
    next.effects.recover.iter_mut().for_each(|r| (r.from, r.to) = (map(r.from), map(r.to)));
    next.effects.surfaces.iter_mut().for_each(|p| (p.from, p.to) = (map(p.from), map(p.to)));
    next.sections.iter_mut().for_each(|s| (s.from, s.to) = (map(s.from), map(s.to)));
    next.rails.iter_mut().for_each(|r| (r.from, r.to) = (map(r.from), map(r.to)));
    next.profiles.iter_mut().for_each(|p| (p.from, p.to) = (map(p.from), map(p.to)));
    next.gaps.iter_mut().for_each(|g| (g.from, g.to) = (map(g.from), map(g.to)));
    next.branches.iter_mut().for_each(|b| (b.from, b.to) = (map(b.from), map(b.to)));
    next.paint.iter_mut().for_each(|p| (p.from, p.to) = (map(p.from), map(p.to)));
    next.design_uses.iter_mut().for_each(|u| (u.from, u.to) = (map(u.from), map(u.to)));
}

/// `layout`, whose whole road is still its course's own, with that road again
/// instead of points. `None`: it has something that such a road cannot carry.
pub fn as_course(layout: &Layout) -> Option<Layout> {
    let was = layout.course.as_ref()?.converted.as_deref()?;
    let mut own = layout.clone();
    let made = Layout::bare(was.bent.clone(), was.layout.width);
    (own.points, own.spline, own.fine) = (made.points, crate::layout::SplineKind::CatmullRom, false);
    (own.effects, own.sections, own.rails, own.profiles, own.branches, own.gaps) = (made.effects, made.sections, made.rails, made.profiles, made.branches, made.gaps);
    (own.looks, own.designs) = (made.looks, made.designs);
    let (there, _) = was.roads(layout);
    own.roads.retain(|road| !there.iter().any(|(own, _)| *own == road));
    let course = own.course.as_mut()?;
    course.converted = None;
    course.road = Some(was.road.clone());
    (own.needs_normal_points().is_empty() && own.ai_line.is_default()).then_some(own)
}

/// The value of a line's lane at a share of the lap.
fn read_line(of: &[u8], lane: usize, share: f64) -> u8 {
    use crate::ai_line::AI_LINE_SAMPLES;
    let x = share.rem_euclid(1.0) * AI_LINE_SAMPLES as f64;
    let i = x as usize % AI_LINE_SAMPLES;
    let value = |i: usize| f64::from(of[lane * AI_LINE_SAMPLES + i % AI_LINE_SAMPLES] as i8);
    // (No point is no place on the road: there is nothing between it and one.)
    // (Nor through the middle of a tube when it runs over the tube's edge.)
    if [value(i), value(i + 1)].contains(&f64::from(crate::ai_line::NO_POINT)) || (value(i + 1) - value(i)).abs() > 128.0 {
        return value(i + x.fract().round() as usize) as i8 as u8;
    }
    (value(i) + (value(i + 1) - value(i)) * x.fract()).round().clamp(-127.0, 127.0) as i8 as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_without_a_point_somewhere_has_none_there_afterwards() {
        use crate::ai_line::{AI_LINE_BYTES, AI_LINE_SAMPLES, NO_POINT};
        let mut line = vec![100i8 as u8; AI_LINE_BYTES];
        line[AI_LINE_SAMPLES + 7] = NO_POINT as u8;
        let at = |x: f64| read_line(&line, 1, x / AI_LINE_SAMPLES as f64) as i8;
        assert_eq!([at(5.5), at(6.2), at(6.8), at(7.4), at(7.7)], [100, 100, NO_POINT, NO_POINT, 100]);
    }

    use crate::generate::DashPlate;
    use crate::layout::RoadLook;

    /// A round lap with pads all along it and one course's look.
    fn lap() -> Layout {
        let points = (0..24)
            .map(|i| {
                let a = f32::to_radians(15.0 * i as f32);
                LayoutPoint { x: 1500.0 * a.sin(), y: 100.0, z: 1500.0 * (a.cos() - 1.0), bank: 0.0, width: None, pitch: None, turn: None }
            })
            .collect();
        let mut layout = Layout::bare(points, 90.0);
        layout.effects.dash = (1..18).map(|i| DashPlate { at: 500.0 * i as f32, lateral: 0.0, length: 20.0, width: 20.0, hidden: false }).collect();
        layout.looks = vec![RoadLook { stage: 1, source_from: 0.0, source_to: 8000.0, at: 0.0, laid: Some(layout_length(&layout)), marks: Vec::new(), reversed: false, hidden: false }];
        layout
    }

    fn layout_length(layout: &Layout) -> f32 {
        layout.path_of(RoadId::Lap, 2.0).unwrap().length
    }

    fn at(layout: &Layout, d: f32) -> [f32; 3] {
        let path = layout.path_of(RoadId::Lap, 1.0).unwrap();
        path.samples[path.samples.partition_point(|s| s.distance < d).min(path.samples.len() - 1)].position
    }

    #[test]
    fn what_lies_on_a_road_stays_at_its_place_when_a_corner_is_moved() {
        let before = lap();
        let mut moved = before.clone();
        (moved.points[8].x, moved.points[8].z) = (moved.points[8].x + 150.0, moved.points[8].z - 100.0);
        let mut split = before.clone();
        let (a, b) = (before.points[8], before.points[9]);
        split.points.insert(9, LayoutPoint { x: (a.x + b.x) / 2.0 + 60.0, z: (a.z + b.z) / 2.0, ..a });
        for mut next in [moved, split] {
            follow(&before, &mut next);
            assert!((layout_length(&next) - layout_length(&before)).abs() > 5.0);
            for (was, now) in before.effects.dash.iter().zip(&next.effects.dash) {
                let (p, q) = (at(&before, was.at), at(&next, now.at));
                let apart = (0..3).map(|k| (p[k] - q[k]).powi(2)).sum::<f32>().sqrt();
                // (Beside the moved corner the pad goes with its road.)
                if !(2200.0..4600.0).contains(&was.at) {
                    assert!(apart < 4.0, "{} was at {p:?}, is at {q:?}", was.at);
                    assert!((before.looks[0].source_at(was.at) - next.looks[0].source_at(now.at)).abs() < 3.0);
                }
            }
            assert!(next.effects.dash.windows(2).all(|w| w[1].at > w[0].at) && next.looks[0].marks.len() < 12, "{:?}", next.looks[0].marks);
            next.check().unwrap();
        }
        // An edit that has seen to them itself is left alone.
        let mut own = before.clone();
        own.points[8].x += 100.0;
        own.effects.dash.pop();
        let was = own.clone();
        follow(&before, &mut own);
        assert_eq!(own, was);
    }
}
