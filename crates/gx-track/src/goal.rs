//! Where a race ends: at the start line after a lap (every layout without a
//! [`Goal`]), at a goal elsewhere on the road, at several goals along a road
//! that does not repeat, or at the end of a road that leaves the lap.
//!
//! The game knows two kinds of course. On a *closed* one a lap counts each
//! time a machine crosses the world plane z = 0 toward −z, not lower than its
//! first node says it starts, on a node whose distance is within 50 of 0 or of
//! the course's length. On an *open* one (header byte `+0x7d`) the start counts once and
//! the goal is the end plane of the **last** node, anywhere in the world.
//! [`apply`] brings a finished track graph into one of these forms:
//!
//! - [`Finish::Line`]: open. The goal's node is stored a second time as the
//!   last one; the nodes in lap order before it keep the road past the goal.
//! - [`Finish::Passes`]: closed. Each stretch between two goals has the
//!   distances of one whole lap, so every goal counts as a lap.
//! - [`Finish::Way`]: open. The lap's road is there again past the start line
//!   (or the game takes a machine that comes round for one that starts), then
//!   the road that leaves the lap, its goal last.
//!
//! Design and races: working notes "2026-12-28-start-and-goal-design".

use crate::checkpoints::{arc_length, compile};
use crate::curve::TrackFrame;
use crate::edit::{geometry_matches, record_chain};
use crate::generate::{GenerateError, GeneratedTrack};
use crate::layout::{Layout, LayoutPoint, point_distances};
use gx_formats::coli_layout::{TrackGraph, TrackGraphNode};
use serde::{Deserialize, Serialize};

/// A goal that is not the start line. (A goal at the end of a road of its
/// own is that road's `goal`.)
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Goal {
    /// The race is one way, from the start line to this lap distance.
    Line { at: f32 },
    /// The road passes the line of the start side by side with itself, or above
    /// itself: each of these lap distances counts as a lap, and so does the
    /// start line.
    Passes { at: Vec<f32> },
}

impl Goal {
    pub(crate) fn distances_mut(&mut self) -> Vec<&mut f32> {
        match self {
            Goal::Line { at } => vec![at],
            Goal::Passes { at } => at.iter_mut().collect(),
        }
    }

    pub fn distances(&self) -> Vec<f32> {
        match self {
            Goal::Line { at } => vec![*at],
            Goal::Passes { at } => at.clone(),
        }
    }
}

/// The road past a goal at the end of a road.
pub const RUN_OUT: f32 = 300.0;
/// Least road between two goals, or a goal and the start.
pub const LEAST: f32 = 300.0;
/// How far from its place the crossing of the start's line may be.
const REACH: f64 = 300.0;
/// How far the lap goes on past the start line once more ([`Finish::Way`]).
const AGAIN: f64 = 600.0;
/// How far below its road a goal still counts.
const BELOW: f32 = 400.0;
/// Distances this near the course's length count at the goal's line.
const WINDOW: f32 = 50.0;

/// Where the parts of a lap with a way out lie in the raced lap
/// ([`Layout::drivable`] chains them).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Way {
    /// The start line again, and the end of the road past it.
    pub lap: f32,
    pub again: f32,
    /// The place on the lap where the road out begins.
    pub leaves: f32,
    /// The road out: its beginning, its goal and its end.
    pub from: f32,
    pub goal: f32,
    pub to: f32,
}

/// A place on a raced lap; `pos` finds it in a graph whose distances are
/// measured a little differently.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spot {
    pub at: f32,
    pub pos: Option<[f32; 3]>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Finish {
    Line(Spot),
    Passes(Vec<Spot>),
    Way { lap: Spot, again: Spot, leaves: Spot, from: Spot, goal: Spot, to: Spot },
}

/// What [`apply`] made.
#[derive(Debug, Clone, PartialEq)]
pub struct Applied {
    pub graph: TrackGraph,
    /// The course is open (header `+0x7d`).
    pub one_way: bool,
    /// The road the computer's racers are led along ends here on the lap as
    /// it was, and its distances are multiplied by `scale` now.
    pub upto: f32,
    pub scale: f32,
    pub was_length: f32,
    /// The nodes whose end is a goal.
    pub goals: Vec<usize>,
}

/// How long the line drawn at a goal is, and how many squares lie across it.
const DRAWN: f32 = 16.0;
const SQUARES: f32 = 20.0;

impl Applied {
    /// The lines to draw at the goals: strips of place, normal and texture
    /// place, for a picture of 2 × 2 squares. None on a raised or half-round
    /// road, whose surface the graph does not tell simply.
    pub fn drawn_lines(&self) -> Vec<Vec<Vec<f32>>> {
        self.goals.iter().filter_map(|&n| self.drawn_line(n)).flatten().collect()
    }

    fn drawn_line(&self, node: usize) -> Option<Vec<Vec<Vec<f32>>>> {
        let node = &self.graph.nodes[node];
        let (.., t1) = span(node)?;
        let chain = record_chain(&self.graph.roots[node.root], 0)?;
        let shape = chain.leaf_flags & crate::curve::SHAPE_MASK;
        let round = shape == crate::generate::PIPE_FLAGS;
        if !round && shape != crate::generate::SEGMENT_FLAGS & crate::curve::SHAPE_MASK {
            return None;
        }
        let outside = round && chain.leaf_flags & 1 != 0;
        let (at, on, right) = (chain.translation(t1), chain.forward(t1), chain.right(t1));
        // (Its own curves end here: the line lies straight across.)
        let up = [right[1] * on[2] - right[2] * on[1], right[2] * on[0] - right[0] * on[2], right[0] * on[1] - right[1] * on[0]];
        let half = get(&node.checkpoints[0], 0x48) / 2.0;
        let columns = if round { 32 } else { 1 };
        // Where column edge `k` lies: the place from the middle, and its normal.
        let edge = |k: usize| -> ([f32; 3], [f32; 3]) {
            let f = k as f32 / columns as f32;
            if round {
                let (sin, cos) = (f * std::f32::consts::TAU).sin_cos();
                let out: [f32; 3] = std::array::from_fn(|i| right[i] * cos + up[i] * sin);
                let (r, face) = if outside { (half + crate::layout::PAINT_LIFT, 1.0) } else { (half - crate::layout::PAINT_LIFT, -1.0) };
                (out.map(|v| v * r), out.map(|v| v * face))
            } else {
                (std::array::from_fn(|i| right[i] * half * (2.0 * f - 1.0) + up[i] * crate::layout::PAINT_LIFT), up)
            }
        };
        Some(
            (0..columns)
                .map(|k| {
                    [0.0f32, 1.0]
                        .iter()
                        .flat_map(|&along| {
                            [k, k + 1].map(|k| {
                                let (place, normal) = edge(k);
                                let mut v: Vec<f32> = (0..3).map(|i| at[i] + place[i] + on[i] * DRAWN * (along - 0.5)).collect();
                                v.extend(normal);
                                v.extend([k as f32 / columns as f32 * SQUARES / 2.0, along]);
                                v
                            })
                        })
                        .collect()
                })
                .collect(),
        )
    }

    /// The computer's line (`enemy_line`: 4 lanes of 512 steps along the
    /// course's length), its steps moved to where they are now.
    pub fn line(&self, line: &[u8]) -> Vec<u8> {
        const STEPS: usize = 512;
        if !line.len().is_multiple_of(STEPS) {
            return line.to_vec();
        }
        let share = self.upto / self.was_length.max(1.0);
        line.chunks(STEPS).flat_map(|lane| (0..STEPS).map(move |i| lane[((i as f32 * share).round() as usize).min(STEPS - 1)])).collect()
    }

    /// The zones for the computer's racers at their distances now, and the
    /// record that ends the list.
    pub fn zones(&self, zones: &[[u8; 20]]) -> Vec<[u8; 20]> {
        let mut out = Vec::new();
        for zone in zones {
            let value = |at: usize| f32::from_be_bytes([zone[at], zone[at + 1], zone[at + 2], zone[at + 3]]);
            let (from, to) = (value(0), value(4).min(self.upto));
            if value(4) > -1.0 && to > from {
                let mut zone = *zone;
                zone[0..4].copy_from_slice(&(from * self.scale).to_be_bytes());
                zone[4..8].copy_from_slice(&(to * self.scale).to_be_bytes());
                out.push(zone);
            }
        }
        let mut end = [0u8; 20];
        end[..4].copy_from_slice(&(-1.0f32).to_be_bytes());
        end[4..8].copy_from_slice(&(-1.0f32).to_be_bytes());
        out.push(end);
        out
    }
}

fn get(record: &[u8; 0x50], at: usize) -> f32 {
    f32::from_be_bytes([record[at], record[at + 1], record[at + 2], record[at + 3]])
}

fn put(record: &mut [u8; 0x50], at: usize, value: f32) {
    record[at..at + 4].copy_from_slice(&value.to_be_bytes());
}

/// A node's distances and curve times (its first record's).
fn span(node: &TrackGraphNode) -> Option<(f32, f32, f32, f32)> {
    node.checkpoints.first().map(|r| (get(r, 0x40), get(r, 0x44), get(r, 0), get(r, 4)))
}

fn position(record: &[u8; 0x50], at: usize) -> [f32; 3] {
    [get(record, at), get(record, at + 4), get(record, at + 8)]
}

/// Where along `node` (0 to 1 of its curve time) the road is nearest `pos`,
/// and how near.
fn nearest(graph: &TrackGraph, node: usize, pos: [f32; 3]) -> Option<(f32, f64)> {
    let (_, _, t0, t1) = span(&graph.nodes[node])?;
    let chain = record_chain(&graph.roots[graph.nodes[node].root], 0)?;
    let off = |f: f32| {
        let p = chain.translation(t0 + (t1 - t0) * f);
        (0..3).map(|i| f64::from(p[i] - pos[i]).powi(2)).sum::<f64>().sqrt()
    };
    let mut best = (0..=16).map(|k| k as f32 / 16.0).map(|f| (f, off(f))).min_by(|a, b| a.1.total_cmp(&b.1))?;
    let mut step = 1.0 / 32.0;
    for _ in 0..16 {
        for f in [best.0 - step, best.0 + step] {
            let f = f.clamp(0.0, 1.0);
            if off(f) < best.1 {
                best = (f, off(f));
            }
        }
        step /= 2.0;
    }
    Some(best)
}

/// The distance along `graph` of `spot`; `stretch` is how much longer the
/// graph's lap is than the one the spot was measured on.
fn locate(graph: &TrackGraph, spot: Spot, stretch: f32) -> f32 {
    let at = spot.at * stretch;
    let Some(pos) = spot.pos else { return at };
    let window = 300.0 + 0.03 * at.abs();
    (0..graph.nodes.len())
        .filter_map(|n| {
            let (s0, s1, t0, t1) = span(&graph.nodes[n])?;
            if s1 < at - window || s0 > at + window {
                return None;
            }
            let (f, off) = nearest(graph, n, pos)?;
            let chain = record_chain(&graph.roots[graph.nodes[n].root], 0)?;
            let whole = arc_length(&chain, t0, t1).max(1e-6);
            Some((off, s0 + (s1 - s0) * (arc_length(&chain, t0, t0 + (t1 - t0) * f) / whole) as f32))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map_or(at, |found| found.1)
}

/// The node of `graph` that ends at distance `at`, made by cutting one in two
/// there; where a node's records do not follow its curves, or there may be no
/// more nodes, the nearest node end is taken.
fn ends_at(graph: &mut TrackGraph, at: f32, may_split: bool) -> Result<usize, String> {
    let near = |graph: &TrackGraph| {
        (0..graph.nodes.len()).filter_map(|n| span(&graph.nodes[n]).map(|s| (n, (s.1 - at).abs()))).min_by(|a, b| a.1.total_cmp(&b.1)).ok_or("the course has no road")
    };
    let (closest, off) = near(graph)?;
    if off < 0.5 || !may_split {
        return Ok(closest);
    }
    let Some(n) = (0..graph.nodes.len()).find(|&n| span(&graph.nodes[n]).is_some_and(|s| s.0 < at && at < s.1)) else { return Ok(closest) };
    let (s0, s1, t0, t1) = span(&graph.nodes[n]).ok_or("the course has no road")?;
    let root = &graph.roots[graph.nodes[n].root];
    let Some(chain) = record_chain(root, 0) else { return Ok(closest) };
    let whole = arc_length(&chain, t0, t1);
    let (mut low, mut high) = (t0, t1);
    for _ in 0..24 {
        let t = (low + high) / 2.0;
        if arc_length(&chain, t0, t) / whole < f64::from((at - s0) / (s1 - s0)) { low = t } else { high = t }
    }
    let t = (low + high) / 2.0;
    let (mut before, mut after) = (Vec::new(), Vec::new());
    for (k, record) in graph.nodes[n].checkpoints.iter().enumerate() {
        let Some(chain) = record_chain(root, k).filter(|chain| geometry_matches(record, &compile(chain, t0, t1, 0.0))) else { return Ok(closest) };
        let middle = get(record, 0x40) + (get(record, 0x44) - get(record, 0x40)) * (at - s0) / (s1 - s0);
        let (first, second) = (compile(&chain, t0, t, 0.0).to_bytes([0; 4]), compile(&chain, t, t1, 0.0).to_bytes([0; 4]));
        let mut a = *record;
        put(&mut a, 0x04, t);
        a[0x24..0x40].copy_from_slice(&first[0x24..0x40]);
        put(&mut a, 0x44, middle);
        a[0x4d] = 1;
        let mut b = *record;
        put(&mut b, 0x00, t);
        b[0x08..0x24].copy_from_slice(&second[0x08..0x24]);
        put(&mut b, 0x40, middle);
        b[0x4c] = 1;
        before.push(a);
        after.push(b);
    }
    let root = graph.nodes[n].root;
    graph.nodes[n].checkpoints = before;
    graph.nodes.insert(n + 1, TrackGraphNode { checkpoints: after, root });
    Ok(n)
}

/// `graph`'s nodes in `order` (a node may be there twice). A chain used by two
/// runs of nodes is there twice: the game relocates a chain once per run.
fn ordered(graph: &TrackGraph, order: &[usize]) -> TrackGraph {
    let mut out = TrackGraph { roots: Vec::new(), nodes: Vec::with_capacity(order.len()), grid: vec![None; graph.grid.len()], track_length: graph.track_length };
    let mut last = None;
    for &n in order {
        let node = &graph.nodes[n];
        if last != Some(node.root) {
            out.roots.push(graph.roots[node.root].clone());
            last = Some(node.root);
        }
        out.nodes.push(TrackGraphNode { checkpoints: node.checkpoints.clone(), root: out.roots.len() - 1 });
    }
    out
}

fn redistance(node: &mut TrackGraphNode, map: impl Fn(f32) -> f32) {
    for record in &mut node.checkpoints {
        for at in [0x40, 0x44] {
            let d = map(get(record, at));
            put(record, at, d);
        }
    }
}

/// Distances of road past a goal at `goal`: near it still at the goal (a
/// machine crosses the line between two frames), further on well beyond.
fn past(d: f32, goal: f32, end: f32, length: f32) -> f32 {
    let on = d - goal;
    if on <= RUN_OUT { length + on / RUN_OUT * 45.0 } else { length + 60.0 + (on - RUN_OUT) / (end - goal - RUN_OUT).max(1.0) * 100.0 }
}

/// The goal's node once more: nothing follows or leads to it, and its end is
/// far down, for the game counts no goal below that (a machine on the floor of
/// a pipe is lower than the middle of its road).
fn alone(node: &mut TrackGraphNode) {
    for record in &mut node.checkpoints {
        let y = get(record, 0x38);
        put(record, 0x38, y - BELOW);
        record[0x4c] = 0;
        record[0x4d] = 0;
    }
}

/// Give the finished track graph `graph` its goal. `lap` is the length of the
/// lap `finish` was measured on; `most` the node limit of the course it is for.
pub fn apply(graph: &TrackGraph, finish: &Finish, lap: f32, most: Option<usize>) -> Result<Applied, String> {
    let mut graph = graph.clone();
    let was_length = graph.track_length;
    let stretch = was_length / lap.max(1.0);
    // The goal's node is there twice.
    let room = |graph: &TrackGraph| most.is_none_or(|most| graph.nodes.len() + 2 <= most);
    match finish {
        Finish::Line(spot) => {
            let at = locate(&graph, *spot, stretch);
            let may = room(&graph);
            let goal = ends_at(&mut graph, at, may)?;
            let end = graph.track_length;
            let length = span(&graph.nodes[goal]).ok_or("the course has no road")?.1;
            if length < LEAST {
                return Err(format!("the goal is {length:.0} units after the start line: at least {LEAST:.0} are needed"));
            }
            let mut nodes: Vec<usize> = (0..graph.nodes.len()).collect();
            if !may && most.is_some_and(|most| nodes.len() >= most) {
                nodes.truncate(most.unwrap_or(usize::MAX).saturating_sub(1).max(goal + 1));
            }
            nodes.push(goal);
            let mut out = ordered(&graph, &nodes);
            let count = nodes.len();
            for node in &mut out.nodes[goal + 1..count - 1] {
                redistance(node, |d| past(d, length, end, length));
            }
            if let Some(last) = out.nodes.get_mut(count - 2).filter(|_| count - 2 > goal) {
                last.checkpoints.iter_mut().for_each(|r| r[0x4d] = 0);
            }
            alone(&mut out.nodes[count - 1]);
            out.track_length = length;
            Ok(Applied { graph: out, one_way: true, upto: length, scale: 1.0, was_length, goals: vec![goal] })
        }
        Finish::Passes(spots) => {
            let start = graph.nodes.first().and_then(|n| n.checkpoints.first()).map(|r| position(r, 0x18)).ok_or("the course has no road")?;
            let mut goals = Vec::new();
            for spot in spots {
                let at = locate(&graph, *spot, stretch);
                goals.push(crossing(&graph, at)?);
            }
            goals.sort_by(f32::total_cmp);
            let mut edges = vec![0.0f32];
            for at in goals {
                let may = room(&graph);
                let node = ends_at(&mut graph, at, may)?;
                edges.push(span(&graph.nodes[node]).ok_or("the course has no road")?.1);
            }
            // No lap counts below where the first node says it starts.
            let lowest = edges[1..].iter().filter_map(|&at| graph.nodes.iter().find(|n| span(n).is_some_and(|s| (s.1 - at).abs() < 0.5))).map(|n| get(&n.checkpoints[0], 0x38)).fold(f32::MAX, f32::min);
            if lowest < start[1] {
                graph.nodes[0].checkpoints.iter_mut().for_each(|r| put(r, 0x1c, lowest - 5.0));
            }
            edges.push(graph.track_length);
            if let Some(w) = edges.windows(2).find(|w| w[1] - w[0] < LEAST) {
                return Err(format!("two goals are {:.0} units apart: at least {LEAST:.0} are needed", w[1] - w[0]));
            }
            let length = graph.track_length / (edges.len() - 1) as f32;
            let lines = (0..graph.nodes.len()).filter(|&n| span(&graph.nodes[n]).is_some_and(|s| edges[1..edges.len() - 1].iter().any(|e| (s.1 - e).abs() < 0.01))).collect();
            for node in &mut graph.nodes {
                let Some((s0, s1, ..)) = span(node) else { continue };
                let middle = (s0 + s1) / 2.0;
                let k = edges.partition_point(|e| *e <= middle).clamp(1, edges.len() - 1);
                let (a, b) = (edges[k - 1], edges[k]);
                redistance(node, |d| (d - a) / (b - a) * length);
            }
            graph.track_length = length;
            Ok(Applied { graph, one_way: false, upto: edges[1], scale: length / edges[1], was_length, goals: lines })
        }
        Finish::Way { lap, again, leaves, from, goal, to } => {
            let [lap, again, leaves, from, goal, to] = [lap, again, leaves, from, goal, to].map(|spot| locate(&graph, *spot, stretch));
            let may = room(&graph);
            ends_at(&mut graph, goal, may)?;
            let of = |a: f32, b: f32| -> Vec<usize> {
                (0..graph.nodes.len()).filter(|&n| span(&graph.nodes[n]).is_some_and(|s| ((s.0 + s.1) / 2.0) > a && ((s.0 + s.1) / 2.0) < b)).collect()
            };
            let (round, out, rest) = (of(-1.0, again), of(from, goal), of(goal, to));
            let (Some(&line), false) = (out.last(), round.is_empty()) else { return Err("the road out has no goal".into()) };
            let (begins, ends) = (span(&graph.nodes[out[0]]).ok_or("no road")?.0, span(&graph.nodes[line]).ok_or("no road")?.1);
            let own = ends - begins;
            if own < LEAST {
                return Err(format!("the road to the goal is {own:.0} units long up to it: at least {LEAST:.0} are needed"));
            }
            // The lap is as long as the way to the goal is, for the computer's
            // racers keep to the course's length; on the road out no unit may
            // count as much more than one, or a jump there is taken for a
            // short cut (over 1,000) and the machine blows up.
            let left = (lap - leaves).max(1.0);
            let scale = (2.0 * own / left).min(1.0);
            let length = lap * scale;
            let enters = (length - (left * scale).max(own.min(500.0))).max(0.0);
            let nodes: Vec<usize> = round.iter().chain(&out).chain(&rest).copied().chain([line]).collect();
            // The goal's line, carried on without end, across the lap near its start?
            let plane = graph.nodes[line].checkpoints[0];
            let side = |p: [f32; 3]| (0..3).map(|i| get(&plane, 0x28 + 4 * i) * p[i]).sum::<f32>() + get(&plane, 0x24);
            for &n in &round {
                let Some((s0, s1, ..)) = span(&graph.nodes[n]) else { continue };
                let r = &graph.nodes[n].checkpoints[0];
                if ((s0 * scale) < length + WINDOW && (s1 * scale) > length - WINDOW) && side(position(r, 0x18)) * side(position(r, 0x34)) <= 0.0 {
                    return Err("the line of the goal, carried on, crosses the lap at the start line: every lap would finish the race. Turn or move the end of the road to the goal".into());
                }
            }
            let mut made = ordered(&graph, &nodes);
            let (a, b, c) = (round.len(), round.len() + out.len(), nodes.len() - 1);
            for (k, node) in made.nodes.iter_mut().enumerate() {
                if k < a {
                    redistance(node, |d| d * scale);
                } else if k < b || k == c {
                    redistance(node, |d| enters + (d - begins) / own * (length - enters));
                } else {
                    redistance(node, |d| past(d, ends, to, length));
                }
            }
            for k in [a - 1, b - 1, c - 1] {
                if k != b - 1 || rest.is_empty() {
                    made.nodes[k].checkpoints.iter_mut().for_each(|r| r[0x4d] = 0);
                }
            }
            made.nodes[a].checkpoints.iter_mut().for_each(|r| r[0x4c] = 0);
            alone(&mut made.nodes[c]);
            made.track_length = length;
            Ok(Applied { graph: made, one_way: true, upto: lap, scale, was_length, goals: vec![b - 1] })
        }
    }
}

/// Why a road that comes to `z = 0` with its forward direction `forward`
/// cannot have a goal there, if it cannot.
fn no_pass(forward: [f32; 3]) -> Option<String> {
    (-forward[2] < 0.85 * forward[0].hypot(forward[2])).then(|| "the road does not cross the start's line straight, in the start's direction".into())
}

const NOT_ON_THE_LINE: &str = "the road does not cross the line of the start near it. Goals beside the start must lie side by side with it";

/// The distance nearest `at` where the road crosses the start's line.
fn crossing(graph: &TrackGraph, at: f32) -> Result<f32, String> {
    let mut best: Option<(f32, [f32; 3])> = None;
    for node in &graph.nodes {
        let Some((s0, s1, t0, t1)) = span(node) else { continue };
        if f64::from(s1) < f64::from(at) - REACH || f64::from(s0) > f64::from(at) + REACH {
            continue;
        }
        let Some(chain) = record_chain(&graph.roots[node.root], 0) else { continue };
        let z = |t: f32| chain.translation(t)[2];
        for k in 0..8 {
            let (mut a, mut b) = (t0 + (t1 - t0) * k as f32 / 8.0, t0 + (t1 - t0) * (k + 1) as f32 / 8.0);
            if !(z(a) > 0.0 && z(b) <= 0.0) {
                continue;
            }
            for _ in 0..24 {
                let m = (a + b) / 2.0;
                if z(m) > 0.0 { a = m } else { b = m }
            }
            let d = s0 + (s1 - s0) * (arc_length(&chain, t0, b) / arc_length(&chain, t0, t1).max(1e-6)) as f32;
            if best.is_none_or(|was| (was.0 - at).abs() > (d - at).abs()) {
                best = Some((d, chain.forward(b)));
            }
        }
    }
    let (d, forward) = best.ok_or_else(|| format!("The goal at {at:.0}: {NOT_ON_THE_LINE}."))?;
    match no_pass(forward) {
        Some(why) => Err(format!("The goal at {at:.0}: {why}.")),
        None => Ok(d),
    }
}

impl Layout {
    /// The road whose end is the goal.
    pub fn goal_road(&self) -> Option<usize> {
        self.roads.iter().position(|road| road.goal && road.is_raced() && !road.closed)
    }

    /// Whether the race ends at the first goal: it is raced with one lap.
    pub fn is_one_way(&self) -> bool {
        matches!(self.goal, Some(Goal::Line { .. })) || self.goal_road().is_some()
    }

    /// The goal of a raced lap (from [`Layout::drivable`]), for [`apply`];
    /// `track` is the lap as built, if it was.
    pub fn finish(&self, track: Option<&GeneratedTrack>) -> Option<Finish> {
        let spots = |at: &[f32]| -> Vec<Spot> {
            match track {
                Some(track) => at.iter().zip(track.centre_positions(at)).map(|(&at, pos)| Spot { at, pos: Some(pos) }).collect(),
                None => at.iter().map(|&at| Spot { at, pos: None }).collect(),
            }
        };
        if let Some(way) = &self.way {
            let [lap, again, leaves, from, goal, to] = spots(&[way.lap, way.again, way.leaves, way.from, way.goal, way.to])[..] else { return None };
            return Some(Finish::Way { lap, again, leaves, from, goal, to });
        }
        match self.goal.as_ref()? {
            Goal::Line { at } => Some(Finish::Line(spots(&[*at])[0])),
            Goal::Passes { at } if at.is_empty() => None,
            Goal::Passes { at } => Some(Finish::Passes(spots(at))),
        }
    }

    /// This closed lap with a road out to the goal, as one road with ends:
    /// a little of the lap before the start line, the lap, a little of it
    /// again, and the road out beside it.
    pub(crate) fn with_way(&self, road: usize) -> Result<(Layout, impl Fn(&[f64]) -> Way + use<>), GenerateError> {
        if self.open {
            return Err(GenerateError::Parameter("the goal (a road to the goal leaves a closed lap: close the lap first)"));
        }
        let n = self.points.len();
        let (distances, lap) = point_distances(&self.points, true, self.spline).ok_or(GenerateError::Parameter("points"))?;
        // Enough points that the curve through them is the lap's own.
        let after = (3..n).find(|&k| distances[k] > AGAIN).unwrap_or(n - 1);
        let before = (3..n).find(|&k| lap - distances[n - k] > crate::layout::GRID_APRON).unwrap_or(n - 1);
        let mut open = self.clone();
        open.points = self.points[n - before..].iter().chain(&self.points).chain(&self.points[..=after]).copied().collect();
        open.open = true;
        open.start = before;
        open.goal = None;
        open.jump_at_ends = false;
        // (A course's own limit was for its lap alone; the slot's is put on later.)
        open.max_nodes = open.max_nodes.filter(|_| self.course.is_none());
        // (Its road is raced as it is drawn: `drivable` turns none of these.)
        open.way = Some(Way { lap: 0.0, again: 0.0, leaves: 0.0, from: 0.0, goal: 0.0, to: 0.0 });
        let mut out = self.roads[road].clone();
        out.goal = false;
        let near = |p: &LayoutPoint| {
            let path = self.path_of(crate::roads::RoadId::Lap, 10.0)?;
            let off = |q: [f32; 3]| (q[0] - p.x).powi(2) + (q[1] - p.y).powi(2) + (q[2] - p.z).powi(2);
            path.samples.iter().map(|q| (off(q.position), q.distance)).min_by(|a, b| a.0.total_cmp(&b.0))
        };
        let (Some(first), Some(last)) = (out.points.first().and_then(near), out.points.last().and_then(near)) else { return Err(GenerateError::Parameter("roads")) };
        let leaves = if first.0 <= last.0 {
            first.1
        } else {
            // Drawn from the goal to the lap.
            out.points.reverse();
            out.points.iter_mut().for_each(|p| p.bank = -p.bank);
            if out.items.has_fixed() {
                return Err(GenerateError::Parameter("the road to the goal (it is drawn from the goal to the lap and has items on it: draw it from the lap)"));
            }
            if let Some((_, length)) = point_distances(&out.points, false, self.spline) {
                out.items = out.items.turned_looks(length as f32);
            }
            last.1
        };
        open.roads = vec![out];
        // It goes on plain: up to the first tube, raised road or fork.
        let first = self.sections.iter().filter(|s| !s.hidden).map(|s| s.from - 2.0 * s.shape.ramp(s.transition));
        let first = first.chain(self.profiles.iter().filter(|p| !p.hidden).map(|p| p.from)).chain(self.branches.iter().filter(|b| !b.hidden).map(|b| b.from));
        let first = first.chain(self.gaps.iter().map(|g| g.from)).fold(f32::MAX, f32::min);
        let again = distances[after].min(f64::from(first.max(170.0)) - 20.0);
        for rail in self.rails.iter().filter(|r| !r.hidden && f64::from(r.from) < again - 100.0) {
            open.rails.push(crate::generate::RailSection { from: rail.from + lap as f32, to: rail.to.min(again as f32) + lap as f32, ..*rail });
        }
        let place = move |raced: &[f64]| {
            let (from, to) = (raced.first().copied().unwrap_or(0.0) as f32, raced.last().copied().unwrap_or(0.0) as f32);
            Way { lap: lap as f32, again: (lap + again) as f32, leaves, from, goal: to - RUN_OUT.min((to - from) / 3.0), to }
        };
        Ok((open, place))
    }

    /// Stretches of a raced lap `length` long that are there for the game
    /// only: the lap's road a second time, and what closes the loop.
    pub fn unseen(&self, length: f32) -> Vec<(f32, f32)> {
        self.way.map_or(Vec::new(), |way| vec![(way.lap + 20.0, way.from), (way.to, length)])
    }

    /// What is wrong with the goals of a raced lap built as `track`.
    pub fn goal_problems(&self, track: &GeneratedTrack) -> Vec<String> {
        let samples = track.road_samples();
        let lap = track.lap_length();
        let mut out = Vec::new();
        match &self.goal {
            Some(Goal::Line { at }) if !(LEAST..=lap - 20.0).contains(at) => {
                out.push(format!("The goal is at {at:.0}. It must be on the lap, at least {LEAST:.0} units after the start line."));
            }
            Some(Goal::Passes { at }) => {
                let mut places = vec![0.0];
                for &at in at {
                    match pass_near(&samples, at) {
                        Ok(d) => places.push(d),
                        Err(why) => out.push(format!("The goal at {at:.0}: {why}.")),
                    }
                }
                places.push(lap);
                places.sort_by(f32::total_cmp);
                if places.windows(2).any(|w| w[1] - w[0] < LEAST) {
                    out.push(format!("Two goals are less than {LEAST:.0} units of road apart."));
                }
            }
            _ => {}
        }
        out
    }
}

/// The lap distance nearest `at` where the road of `samples` crosses the
/// start's line as a goal can lie there, or why it does not.
pub fn pass_near(samples: &[crate::generate::RoadSample], at: f32) -> Result<f32, String> {
    let cross = samples
        .windows(2)
        .filter(|w| w[0].centre[2] > 0.0 && w[1].centre[2] <= 0.0)
        .map(|w| {
            let f = w[0].centre[2] / (w[0].centre[2] - w[1].centre[2]);
            (w[0].distance + (w[1].distance - w[0].distance) * f, w)
        })
        .filter(|(d, _)| f64::from((d - at).abs()) <= REACH)
        .min_by(|a, b| (a.0 - at).abs().total_cmp(&(b.0 - at).abs()));
    let (d, w) = cross.ok_or(NOT_ON_THE_LINE)?;
    let forward = [0, 1, 2].map(|i| w[1].centre[i] - w[0].centre[i]);
    no_pass(forward).map_or(Ok(d), Err)
}

/// Every lap distance where a goal beside the start can lie.
pub fn passes(samples: &[crate::generate::RoadSample]) -> Vec<f32> {
    let lap = samples.last().map_or(0.0, |s| s.distance);
    let mut out: Vec<f32> = Vec::new();
    for w in samples.windows(2).filter(|w| w[0].centre[2] > 0.0 && w[1].centre[2] <= 0.0) {
        if let Ok(d) = pass_near(samples, w[1].distance)
            && d >= LEAST
            && d <= lap - LEAST
            && out.last().is_none_or(|last| d - last >= LEAST)
        {
            out.push(d);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::roads::RoadId;

    fn point(x: f32, y: f32, z: f32) -> LayoutPoint {
        LayoutPoint { x, y, z, bank: 0.0, width: None, pitch: None, turn: None }
    }

    fn turns(count: usize, step: f32) -> Layout {
        let points = (0..12 * count)
            .map(|k| {
                let a = k as f32 / 12.0 * std::f32::consts::TAU;
                point(1000.0 - 1000.0 * a.cos(), step * k as f32 / 12.0, -1000.0 * a.sin())
            })
            .collect();
        Layout::bare(points, 90.0)
    }

    fn built(layout: &Layout) -> (Layout, GeneratedTrack, TrackGraph) {
        let (raced, _) = layout.active().drivable().unwrap();
        let track = raced.track().unwrap();
        let graph = graph_of(&track);
        (raced, track, graph)
    }

    /// A plain road as the game has it: one chain, a node per checkpoint.
    fn graph_of(track: &GeneratedTrack) -> TrackGraph {
        use gx_formats::coli_layout::TrackSegment;
        let mut root: Option<TrackSegment> = None;
        for curves in track.chain.segments.iter().rev() {
            let mut fields = [0u8; 0x50];
            let flags = if root.is_none() { crate::generate::SEGMENT_FLAGS } else { 0 };
            fields[..4].copy_from_slice(&flags.to_be_bytes());
            for (i, v) in curves.statics.iter().enumerate() {
                fields[0x14 + 4 * i..0x18 + 4 * i].copy_from_slice(&v.to_be_bytes());
            }
            let channels = std::array::from_fn(|i| curves.channels[i].keys.iter().map(|k| k.to_bytes()).collect());
            root = Some(TrackSegment { fields, channels, children: root.into_iter().collect(), extra: None });
        }
        let (records, track_length) = track.checkpoints();
        let nodes = records.iter().map(|r| TrackGraphNode { checkpoints: vec![r.to_bytes([1, 1, 0, 0])], root: 0 }).collect();
        TrackGraph { roots: vec![root.unwrap()], nodes, grid: Vec::new(), track_length }
    }

    fn finished(layout: &Layout) -> Applied {
        let (raced, track, graph) = built(layout);
        assert_eq!(raced.goal_problems(&track), Vec::<String>::new());
        apply(&graph, &raced.finish(Some(&track)).unwrap(), track.lap_length(), None).unwrap()
    }

    /// Distances and curve times of each node run on from one to the next
    /// where its records say it is joined, on one root.
    fn sound(made: &Applied) {
        let mut last: Option<usize> = None;
        let mut seen = std::collections::HashSet::new();
        for node in &made.graph.nodes {
            if last != Some(node.root) {
                assert!(seen.insert(node.root), "a chain serves one run of nodes only");
                last = Some(node.root);
            }
            let (s0, s1, t0, t1) = span(node).unwrap();
            assert!(s1 > s0 && t1 > t0, "{s0} {s1} {t0} {t1}");
        }
    }

    #[test]
    fn a_goal_part_way_round_is_the_last_node_and_the_road_goes_on() {
        let mut layout = turns(1, 0.0);
        layout.goal = Some(Goal::Line { at: 4000.0 });
        let made = finished(&layout);
        sound(&made);
        assert!(made.one_way && layout.is_one_way());
        assert!((made.graph.track_length - 4000.0).abs() < 1.0, "{}", made.graph.track_length);
        let (last, goal) = (made.graph.nodes.last().unwrap(), &made.graph.nodes[made.goals[0]]);
        assert_eq!(span(last), span(goal));
        let (_, track, _) = built(&layout);
        let there = track.centre_positions(&[4000.0])[0];
        let end = position(&last.checkpoints[0], 0x34);
        assert!((end[0] - there[0]).abs() < 1.0 && (end[2] - there[2]).abs() < 1.0);
        assert!((end[1] - there[1] + BELOW).abs() < 1.0, "counts below its road too");
        // No road after the goal is as near it as 50 but the first of it.
        let beyond = made.graph.nodes[made.goals[0] + 1..made.graph.nodes.len() - 1].iter().filter_map(span).filter(|s| s.0 > made.graph.track_length + 60.0).count();
        assert!(beyond > 5);
        assert!(!made.drawn_lines().is_empty());
        let line: Vec<u8> = (0..4 * 512).map(|i| (i % 512 / 2) as u8).collect();
        assert_eq!(made.line(&line)[511], (511.0 * 4000.0 / made.was_length / 2.0) as u8);
    }

    #[test]
    fn a_goal_must_be_on_the_lap_and_away_from_the_start() {
        for at in [100.0, 9000.0, f32::NAN] {
            let mut layout = turns(1, 0.0);
            layout.goal = Some(Goal::Line { at });
            let (issues, _) = layout.validate(None);
            assert!(issues.iter().any(|i| i.message.contains("goal")), "{at}: {issues:?}");
        }
    }

    #[test]
    fn goals_above_the_start_each_count_a_whole_lap() {
        for step in [400.0, -400.0] {
            // Three turns, then back to the start outside them.
            let mut layout = turns(3, step);
            layout.points.extend([point(-600.0, step * 2.8, 300.0), point(-900.0, step, 1500.0), point(0.0, 0.0, 900.0)]);
            let (_, track, _) = built(&layout);
            let places = passes(&track.road_samples());
            assert_eq!(places.len(), 2, "{places:?}");
            layout.goal = Some(Goal::Passes { at: places.clone() });
            assert!(!layout.is_one_way());
            let made = finished(&layout);
            sound(&made);
            assert!(!made.one_way);
            assert_eq!(made.goals.len(), 2);
            for &g in &made.goals {
                assert!((span(&made.graph.nodes[g]).unwrap().1 - made.graph.track_length).abs() < 0.5);
                assert!(span(&made.graph.nodes[g + 1]).unwrap().0.abs() < 0.5);
                assert!(position(&made.graph.nodes[g].checkpoints[0], 0x34)[2].abs() < 1.0, "on the start's line");
            }
            let starts = position(&made.graph.nodes[0].checkpoints[0], 0x18)[1];
            assert!(made.goals.iter().all(|&g| position(&made.graph.nodes[g].checkpoints[0], 0x34)[1] >= starts));
        }
    }

    #[test]
    fn a_goal_away_from_the_starts_line_is_no_pass() {
        let mut layout = turns(1, 0.0);
        layout.goal = Some(Goal::Passes { at: vec![2000.0] });
        let (raced, track, _) = built(&layout);
        assert_eq!(raced.goal_problems(&track).len(), 1);
    }

    fn with_way() -> Layout {
        let mut layout = turns(1, 0.0);
        let mut points: Vec<LayoutPoint> = (1..8).map(|k| point(2150.0 + 20.0 * k as f32, -30.0, 300.0 * (k as f32 - 1.0))).collect();
        points[0].z = -100.0;
        let road = layout.add_road(points).unwrap();
        let RoadId::Free(k) = road else { panic!() };
        layout.roads[k].goal = true;
        layout
    }

    #[test]
    fn a_way_out_keeps_the_lap_round_and_has_its_goal_last() {
        let layout = with_way();
        assert!(layout.is_one_way());
        let (raced, track, _) = built(&layout);
        let way = raced.way.unwrap();
        assert!(way.lap < way.again && way.again < way.from && way.from < way.goal && way.goal < way.to, "{way:?}");
        assert_eq!(raced.unseen(track.lap_length()).len(), 2);
        let made = finished(&layout);
        sound(&made);
        assert!(made.one_way);
        let last = made.graph.nodes.last().unwrap();
        assert!((span(last).unwrap().1 - made.graph.track_length).abs() < 0.5);
        // The lap's road goes on past the start line.
        let again = made.graph.nodes.iter().filter_map(span).filter(|s| s.0 > made.graph.track_length + 100.0).count();
        assert!(again > 3, "{again}");
        // No node on the way out leaps by more than the game bears.
        assert!(made.graph.nodes.iter().filter_map(span).all(|s| s.1 - s.0 < 500.0));
    }

    #[test]
    fn a_goal_is_kept_in_the_file() {
        let mut layout = with_way();
        layout.goal = Some(Goal::Line { at: 800.0 });
        let text = serde_json::to_string(&layout).unwrap();
        assert!(text.contains(r#""goal":{"line":{"at":800.0}}"#) && text.contains(r#""goal":true"#), "{text}");
        assert_eq!(serde_json::from_str::<Layout>(&text).unwrap(), layout);
        let plain = serde_json::to_string(&turns(1, 0.0)).unwrap();
        assert!(!plain.contains("goal") && !plain.contains("way"), "{plain}");
    }
}
