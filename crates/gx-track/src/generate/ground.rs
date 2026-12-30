//! Roads laid as solid ground: static collision (layer 0, as retail courses
//! 3, 5, 17 and 41 have) that the game does not follow. Branches laid so are in
//! `branch.rs`; here are the free roads, what both are made of, and which
//! rails stand open towards them.

use super::branch::{LAG, LEVEL};
use super::*;
use crate::motion::{Movement, MovingPart};
use gx_formats::coli_layout::{SURFACE_GROUND, SurfacePolygon, TrackSegment};

/// Road edges this near each other touch: a machine gets across.
pub const TOUCH: f32 = 10.0;

/// A free road laid as solid ground where it lies.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct GroundRoad {
    sections: Vec<Section>,
    closed: bool,
    effects: Effects,
    profiles: Vec<ProfileSection>,
    /// Where it is drawn as a retail road ([`crate::layout::RoadLook`]).
    undrawn: Vec<(f32, f32)>,
    movement: Option<Movement>,
}

impl GroundRoad {
    pub(crate) fn new(road: &crate::layout::Road, path: &crate::layout::RoadPath) -> Result<GroundRoad, GenerateError> {
        let items = &road.items;
        if items.sections.iter().any(|s| !s.hidden) {
            return Err(GenerateError::Parameter("a road laid as solid ground (it cannot be a tube)"));
        }
        let mut effects = items.effects.clone();
        effects.dash.retain(|d| !d.hidden);
        effects.recover.retain(|r| !r.hidden);
        effects.surfaces.retain(|p| !p.hidden);
        let sections = path.samples.iter().map(|s| Section { center: s.position, right: s.right, up: s.up, half_width: s.width / 2.0, distance: s.distance, profile: None, raise: None }).collect();
        let own = GroundRoad {
            sections,
            closed: path.closed,
            effects,
            profiles: items.profiles.iter().filter(|p| !p.hidden).copied().collect(),
            undrawn: items.looks.iter().filter(|l| !l.hidden).map(|l| l.span()).collect(),
            movement: match &road.motion {
                Some(motion) => Some(Movement::of_road(motion).ok_or(GenerateError::Parameter("a moving road's motion"))?),
                None => None,
            },
        };
        if own.movement.is_some() && !(own.effects.is_empty() && own.undrawn.is_empty()) {
            return Err(GenerateError::Parameter("a moving road (it carries no pads, strips or retail looks)"));
        }
        own.sampler().rects(&own.effects)?;
        Ok(own)
    }

    fn length(&self) -> f32 {
        self.sections.last().map_or(0.0, |s| s.distance)
    }

    /// Its cross-sections about `per` units apart, raised where it is.
    fn sections(&self, per: f32) -> Vec<Section> {
        let steps = ((self.length() / per.max(1.0)).ceil() as usize).max(2);
        (0..=steps)
            .map(|i| {
                let mut section = section_at(&self.sections, self.length() * i as f32 / steps as f32);
                section.raise = self.profiles.iter().find(|p| (p.from..=p.to).contains(&section.distance)).map(|p| (p.kind, p.strength(section.distance)));
                section
            })
            .collect()
    }

    fn sampler(&self) -> SurfaceSampler {
        SurfaceSampler { lap: self.length(), sections: self.sections(SURFACE_STEP) }
    }
}

/// Rails that may not stand over a stretch of lap distance, for ground there.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Opened {
    /// Whose rails: the lap road's, or a branch's.
    road: Option<usize>,
    from: f32,
    to: f32,
    /// The ones that stay.
    rails: Rails,
}

/// Triangles to drive on over a road's cross-sections, wound like the pads.
pub(super) fn polygons_of(sections: &[Section]) -> Vec<SurfacePolygon> {
    let mut polygons = Vec::new();
    let columns = if sections.iter().any(|s| s.raise.is_some()) { PROFILE_COLUMNS } else { 1 };
    for pair in sections.windows(2).filter(|pair| pair.iter().all(|s| 2.0 * s.half_width >= UNDRAWN_WIDTH)) {
        let corner = |s: &Section, k: usize| s.surface(2.0 * s.half_width * (k as f32 / columns as f32 - 0.5)).0;
        for k in 0..columns {
            let v = [corner(&pair[0], k), corner(&pair[0], k + 1), corner(&pair[1], k + 1), corner(&pair[1], k)];
            for vertices in [vec![v[0], v[1], v[2]], vec![v[0], v[2], v[3]]] {
                polygons.push(SurfacePolygon { layer: SURFACE_GROUND, vertices });
            }
        }
    }
    polygons
}

/// Let machines hover on solid ground beside, below or instead of the road.
/// For the game a machine is on the course only by the road it is at, in two
/// ways that solid ground is no part of:
///
/// - One beyond an edge, or lower than the road, has left it (`coli.c`, the
///   flat road's test: `side_mask`). Its corners then feel no ground, and it
///   slides on its belly until it stops. But it is enough that one piece of
///   the node has it, and raised road without rails has everything above it.
/// - Which node it is at is asked of the road last found under it, and looked
///   for no further than 10 nodes from there.
///
/// So there is a piece of raised road under all road (but tubes): lower than a
/// machine can get, in reach of the look down, and wide. The game takes the
/// last piece for where the road is (restarts, the camera): that is one without
/// a shape, as wide as the road again.
///
/// A rail within the outline of another piece is open, as where two roads
/// meet. The outline of this piece has less than no height, so no rail is.
/// (`index`: how deep in the node's tree it hangs, 1 or more.)
pub(super) fn hover_floor(index: usize) -> Vec<GeneratedSegment> {
    /// A machine is out 900 below the course, and looks 2000 down.
    const DOWN: f32 = 1_600.0;
    /// Times the road's width, of which a gap has [`super::GAP_WIDTH`].
    const WIDE: f32 = 4_096.0;
    let scaled = |x: f32, y: f32| SegmentCurves { statics: [x, 1.0, 1.0, 0.0, 0.0, 0.0, 0.0, y, 0.0], ..Default::default() };
    [
        (scaled(WIDE, 0.0), PATH_SEGMENT_FLAGS),
        (scaled(1.0, -DOWN), super::PROFILE_FLAGS & !Rails::Both.bits()),
        (scaled(1.0 / WIDE, 0.0), PATH_SEGMENT_FLAGS),
    ]
    .iter()
    .map(|(curves, flags)| emit(index, curves, *flags, -1.0))
    .collect()
}

impl GeneratedTrack {
    /// The [`hover_floor`] where the road is `roads` roads: looked at with the
    /// last one only (`+0x4c`, the road's number), because the game keeps no
    /// more than three pieces. At three roads that leaves the last without its
    /// place, so it is there only if ground lies beside them.
    pub(super) fn hover_floor_beside(&self, run: &super::Run, roads: usize) -> Option<Vec<GeneratedSegment>> {
        let (from, to) = run.distances;
        let beside = || self.branches.iter().enumerate().any(|(i, b)| self.is_ground(i) && b.from < to && from < b.to);
        if roads == 0 || roads >= 3 && !beside() {
            return None;
        }
        let mut floor = hover_floor(1);
        for segment in &mut floor {
            segment.fields[0x4c..0x50].copy_from_slice(&(roads as u32).to_be_bytes());
        }
        Some(floor)
    }

    /// Put the [`hover_floor`] under an in-game course's own nodes, too, where
    /// solid ground of this track is within [`GROUND_NEAR`] of them: under flat
    /// road, and under two such roads side by side. (`graph` is spliced: a run
    /// of nodes has its root for itself. The generated nodes in it have the
    /// piece already.)
    pub fn hover_over_course(&self, spliced: &mut crate::keep::Spliced) {
        let mut ground: Vec<[f32; 3]> = self.ground_polygons().iter().flat_map(|p| p.vertices.clone()).collect();
        for part in self.moving_parts() {
            let ways = std::iter::once([0.0; 3]).chain(part.movement.reach());
            ground.extend(ways.flat_map(|way| part.polygons.iter().flat_map(|p| p.vertices.clone()).map(move |v| std::array::from_fn(|k| v[k] + way[k]))));
        }
        let own: Vec<usize> = spliced.parts.iter().filter(|p| matches!(p.of, crate::keep::Source::Course(..))).flat_map(|p| p.node..p.node + p.nodes).collect();
        let graph = &mut spliced.graph;
        let mut under = vec![false; graph.roots.len()];
        for &node in &own {
            let root = graph.nodes[node].root;
            under[root] |= graph.nodes[node].checkpoints.iter().any(|record| {
                let at = |offset: usize| f32::from_be_bytes([record[offset], record[offset + 1], record[offset + 2], record[offset + 3]]);
                let (a, b) = ([at(0x18), at(0x20)], [at(0x34), at(0x3c)]);
                ground.iter().any(|p| distance_to(a, b, [p[0], p[2]]) < GROUND_NEAR)
            });
        }
        for (root, under) in graph.roots.iter_mut().zip(&mut under).filter(|(_, under)| **under) {
            *under = put_under(root);
        }
        for node in own {
            if under[graph.nodes[node].root] {
                for node in [node, (node + 1) % graph.nodes.len()] {
                    for record in &mut graph.nodes[node].checkpoints {
                        record[0x4c] = HOVER_CHECKPOINT_FLAGS[0];
                    }
                }
            }
        }
    }
}

/// How near a course's own node solid ground must be for [`hover_floor`].
const GROUND_NEAR: f32 = 1_000.0;

/// How far `p` is from the line `a`–`b`.
fn distance_to(a: [f32; 2], b: [f32; 2], p: [f32; 2]) -> f32 {
    let (d, v) = ([b[0] - a[0], b[1] - a[1]], [p[0] - a[0], p[1] - a[1]]);
    let t = ((v[0] * d[0] + v[1] * d[1]) / (d[0] * d[0] + d[1] * d[1]).max(1e-6)).clamp(0.0, 1.0);
    (v[0] - d[0] * t).hypot(v[1] - d[1] * t)
}

/// Hang the [`hover_floor`] in a course's node tree, if the tree is of a kind
/// known to take it: one flat road, or two routes of flat road. The strips on a
/// road (`0x1e0000`) are no roads.
fn put_under(root: &mut TrackSegment) -> bool {
    use crate::curve::SHAPE_MASK;
    const STRIPS: u32 = 0x1e_0000;
    const ROUTE: u32 = 0x0400_0000;
    fn count(s: &TrackSegment, what: &impl Fn(u32) -> bool) -> usize {
        usize::from(what(s.flags())) + s.children.iter().map(|c| count(c, what)).sum::<usize>()
    }
    let flat = Shape::Road.leaf_flags() & SHAPE_MASK;
    let is_flat = |flags: u32| flags & SHAPE_MASK == flat;
    let roads = count(root, &|flags| flags & SHAPE_MASK != 0 && flags & STRIPS == 0);
    if roads != count(root, &is_flat) {
        return false;
    }
    let routes = count(root, &|flags| flags & ROUTE != 0);
    let hang = |under: Vec<TrackSegment>, segment: &GeneratedSegment| vec![TrackSegment { fields: segment.fields, channels: segment.channels.clone(), children: under, extra: None }];
    // Down to the road, or to where the routes part. The piece's depth is
    // measured in the scale of all that it hangs in, which it takes back.
    let mut at = root;
    let mut tall = 1.0f32;
    loop {
        let scale = f32::from_be_bytes([at.fields[0x18], at.fields[0x19], at.fields[0x1a], at.fields[0x1b]]);
        if !at.channels[1].is_empty() || !(1e-3..=1e4).contains(&scale) {
            return false;
        }
        tall *= scale;
        let mut floor = hover_floor(1);
        for (segment, scale) in floor.iter_mut().zip([1.0 / tall, 1.0, tall]) {
            segment.fields[0x18..0x1c].copy_from_slice(&scale.to_be_bytes());
        }
        if is_flat(at.flags()) {
            if roads != 1 || routes != 0 {
                return false;
            }
            at.children.extend(floor.iter().rev().fold(Vec::new(), hang));
            return true;
        }
        if at.children.iter().all(|c| c.flags() & ROUTE != 0) && at.children.len() == 2 {
            if roads != 2 || routes != 2 {
                return false;
            }
            for segment in &mut floor {
                segment.fields[0x4c..0x50].copy_from_slice(&2u32.to_be_bytes());
            }
            at.children.splice(1..1, floor.iter().rev().fold(Vec::new(), hang));
            return true;
        }
        let Some(next) = at.children.iter().position(|c| count(c, &is_flat) > 0) else { return false };
        at = &mut at.children[next];
    }
}

/// Checkpoint flags of the nodes with a [`hover_floor`]: not joined to the node
/// before. Of nodes joined to both neighbours any piece a machine was above
/// counts for the others (`coli.c`, `match_any_branch`), and a machine on
/// ground below the road would be put on the road over it.
pub(super) const HOVER_CHECKPOINT_FLAGS: [u8; 4] = [0, 1, 0, 0];

/// The drawn road over a road's cross-sections, but for `undrawn`.
fn strips_of(own: &[Section], undrawn: &[(f32, f32)]) -> Vec<Vec<[f32; 8]>> {
    strip_ranges(own.len() - 1)
        .flat_map(|range| drawn_pieces(own, range, undrawn))
        .flat_map(|piece| {
            let piece: Vec<Section> = piece.into_iter().map(|(section, _)| section).collect();
            let drawn = |s: &Section| 2.0 * s.half_width >= UNDRAWN_WIDTH;
            piece.chunk_by(|a, b| drawn(a) == drawn(b)).filter(|run| run.len() > 1 && drawn(&run[0])).flat_map(section_strips).collect::<Vec<_>>()
        })
        .collect()
}

impl GeneratedTrack {
    /// Lay `roads` as solid ground, and open the rails they touch.
    pub(crate) fn with_ground_roads(mut self, roads: Vec<GroundRoad>) -> Self {
        self.ground_roads = roads;
        self.ground_open = self.opened_to_roads();
        self
    }

    /// Free road `index` of those laid as ground, sampled as
    /// [`Self::surface_sampler`] does the lap.
    pub fn ground_sampler(&self, index: usize) -> Option<SurfaceSampler> {
        self.ground_roads.get(index).map(GroundRoad::sampler)
    }

    /// The pads and strips on the ground roads that have any.
    pub(super) fn ground_effects(&self) -> impl Iterator<Item = (SurfaceSampler, &Effects)> {
        self.ground_roads.iter().filter(|road| !road.effects.is_empty()).map(|road| (road.sampler(), &road.effects))
    }

    /// Add platforms that move, where they are at rest.
    pub(crate) fn with_platforms(mut self, cells: &[crate::stage_studio::MovingCellDef]) -> Result<Self, GenerateError> {
        self.platforms = cells.iter().map(MovingPart::platform).collect::<Option<_>>().ok_or(GenerateError::Parameter("a moving platform"))?;
        if self.moving_roads().count() + self.platforms.len() >= gx_formats::coli_layout::MAX_STATIC_CELLS {
            return Err(GenerateError::Parameter("moving roads and platforms (32 at most)"));
        }
        Ok(self)
    }

    /// Whether any solid ground is laid, to stay or to move.
    pub(super) fn has_ground(&self) -> bool {
        !self.ground_roads.is_empty() || !self.platforms.is_empty() || (0..self.branches.len()).any(|i| self.is_ground(i))
    }

    fn moving_roads(&self) -> impl Iterator<Item = (&GroundRoad, &Movement)> {
        self.ground_roads.iter().filter_map(|road| Some((road, road.movement.as_ref()?)))
    }

    /// All that moves: the ground roads that do, in their order, then the
    /// platforms. They are in none of the other lists of ground.
    pub fn moving_parts(&self) -> Vec<MovingPart> {
        self.moving_road_parts().into_iter().chain(self.platforms.iter().cloned()).collect()
    }

    /// The ground roads that move, of [`Self::moving_parts`].
    pub fn moving_road_parts(&self) -> Vec<MovingPart> {
        self.moving_roads().map(|(road, movement)| {
            let sections = road.sections(2.0 * SURFACE_STEP);
            let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
            for s in &sections {
                for k in 0..3 {
                    (lo[k], hi[k]) = (lo[k].min(s.center[k]), hi[k].max(s.center[k]));
                }
            }
            MovingPart { pivot: std::array::from_fn(|k| (lo[k] + hi[k]) / 2.0), movement: movement.clone(), polygons: polygons_of(&sections), strips: strips_of(&sections, &[]) }
        }).collect()
    }

    /// All that is laid as solid ground and stays, branches first, as cross-sections
    /// about `per` units apart and where it is left undrawn.
    fn ground_pieces(&self, per: f32) -> Vec<(Vec<Section>, &[(f32, f32)])> {
        let branches = self.ground_branch_sections(per).into_iter().map(|sections| (sections, [].as_slice()));
        branches.chain(self.ground_roads.iter().filter(|road| road.movement.is_none()).map(|road| (road.sections(per), road.undrawn.as_slice()))).collect()
    }

    /// The collision of all solid ground.
    pub fn ground_polygons(&self) -> Vec<SurfacePolygon> {
        self.ground_pieces(2.0 * SURFACE_STEP).iter().flat_map(|(sections, _)| polygons_of(sections)).collect()
    }

    /// The drawn road of all solid ground, as [`Self::road_strips`] gives it.
    pub fn ground_strips(&self, sections: usize) -> Vec<Vec<[f32; 8]>> {
        let per = self.lap_length() / sections.max(1) as f32;
        self.ground_pieces(per)
            .iter()
            .flat_map(|(own, undrawn)| strips_of(own, undrawn))
            .collect()
    }

    /// Cross-sections of all solid ground, to outline it.
    pub fn ground_samples(&self) -> Vec<Vec<RoadSample>> {
        self.ground_pieces(SURFACE_STEP).into_iter().map(|(sections, _)| SurfaceSampler { lap: 0.0, sections }.road_samples()).collect()
    }

    /// The rails that ground roads leave to the lap's road (`None`) or a
    /// branch's on the node over lap distances `from..to`.
    pub(super) fn open_to_roads(&self, road: Option<usize>, (from, to): (f32, f32)) -> Rails {
        self.ground_open.iter().filter(|o| o.road == road && o.from < to && from < o.to).fold(Rails::Both, |all, o| all.and(o.rails))
    }

    /// The stretches of the lap on which ground roads open the lap road's
    /// or a branch's rails.
    pub fn opened_by_ground(&self) -> Vec<(f32, f32)> {
        self.ground_open.iter().map(|o| (o.from, o.to)).collect()
    }

    fn opened_to_roads(&self) -> Vec<Opened> {
        if self.ground_roads.is_empty() {
            return Vec::new();
        }
        let steps = ((self.lap_length() / 16.0).ceil() as usize).max(64);
        let lap = self.sections(steps);
        // Lap distance at a curve time (the lap's samples are evenly spaced in it).
        let distance = |t: f32| {
            let x = (t / LOOP_TIME).clamp(0.0, 1.0) * steps as f32;
            let i = (x as usize).min(steps - 1);
            lap[i].distance + (lap[i + 1].distance - lap[i].distance) * (x - i as f32)
        };
        let mut own: Vec<(Option<usize>, Vec<Section>, Vec<f32>)> = vec![(None, lap.clone(), lap.iter().map(|s| s.distance).collect())];
        for index in (0..self.branches.len()).filter(|&i| !self.is_ground(i)) {
            let Some((times, chain)) = self.branch_chain(index) else { continue };
            let count = (((times.1 - times.0) / LOOP_TIME * steps as f32).ceil() as usize).max(8);
            let at: Vec<f32> = (0..=count).map(|i| times.0 + (times.1 - times.0) * i as f32 / count as f32).collect();
            let sections = at.iter().map(|&t| Section { center: chain.translation(t), right: chain.right(t), up: chain.up(t), half_width: chain.width(t) / 2.0, distance: 0.0, profile: None, raise: None }).collect();
            own.push((Some(index), sections, at.into_iter().map(distance).collect()));
        }
        let mut opened = Vec::new();
        for (road, sections, at) in &own {
            let mut open = vec![[false; 2]; sections.len()];
            for ground in &self.ground_roads {
                open_sides(sections, road.is_none(), ground, &mut open);
                // Where a moving one goes to, too.
                for by in ground.movement.iter().flat_map(Movement::reach) {
                    let mut there = ground.clone();
                    for section in &mut there.sections {
                        section.center = std::array::from_fn(|k| section.center[k] + by[k]);
                    }
                    open_sides(sections, road.is_none(), &there, &mut open);
                }
            }
            let mut from = 0;
            for run in open.chunk_by(|a, b| a == b) {
                let to = from + run.len();
                let rails = match run[0] {
                    [false, false] => Rails::Both,
                    [true, false] => Rails::Right,
                    [false, true] => Rails::Left,
                    [true, true] => Rails::None,
                };
                if rails != Rails::Both {
                    opened.push(Opened { road: *road, from: at[from], to: at[to.min(at.len() - 1)], rails });
                }
                from = to;
            }
        }
        opened
    }
}

/// Mark in `open` (left, right) where road `own` can have no rail for
/// `ground`. A rail holds a machine that is level with its road however far
/// beyond the edge it is, as long as the road's node tracker is about there.
/// So the tracker is followed along the ground from each place where the
/// two touch, both ways; the sides on which the ground then lies are open,
/// the tracker up to [`LAG`] off. `round`: `own` is a loop.
fn open_sides(own: &[Section], round: bool, ground: &GroundRoad, open: &mut [[bool; 2]]) {
    let along = ground.sections(16.0);
    // (A loop's last cross-section is its first again.)
    let count = if round { own.len() - 1 } else { own.len() };
    if count < 2 {
        return;
    }
    let sub = |a: [f32; 3], b: [f32; 3]| -> [f32; 3] { std::array::from_fn(|k| a[k] - b[k]) };
    let dot = |a: [f32; 3], b: [f32; 3]| (0..3).map(|k| a[k] * b[k]).sum::<f32>();
    let next = |i: usize| if round { (i + 1) % count } else { (i + 1).min(count - 1) };
    let ways: Vec<([f32; 3], f32)> = (0..count)
        .map(|i| {
            let (a, b) = if next(i) == i { (i - 1, i) } else { (i, next(i)) };
            let d = sub(own[b].center, own[a].center);
            let length = dot(d, d).sqrt();
            (d.map(|v| v / length.max(1e-6)), length)
        })
        .collect();
    let step = ways.iter().map(|w| w.1).sum::<f32>() / count as f32;
    // Points across each cross-section of the ground, close enough that a
    // narrow road beside a wide one is not missed.
    let across: Vec<Vec<[f32; 3]>> = along
        .iter()
        .map(|s| {
            let n = ((s.half_width / 10.0).ceil() as usize).clamp(4, 50);
            (0..=n).map(|k| s.surface(s.half_width * (2.0 * k as f32 / n as f32 - 1.0)).0).collect()
        })
        .collect();
    let beside = |i: usize, p: [f32; 3]| {
        let d = sub(p, own[i].center);
        (dot(d, ways[i].0), dot(d, own[i].right), dot(d, own[i].up))
    };
    let touch: Vec<Option<usize>> = along
        .iter()
        .zip(&across)
        .map(|(g, points)| {
            let far = |i: usize| dot(sub(g.center, own[i].center), sub(g.center, own[i].center));
            (0..count)
                .filter(|&i| far(i) <= (g.half_width + own[i].half_width + TOUCH + LEVEL + step).powi(2))
                .filter(|&i| {
                    points.iter().any(|&p| {
                        let (ahead, side, above) = beside(i, p);
                        ahead.abs() <= step && above.abs() < LEVEL && side.abs() <= own[i].half_width + TOUCH
                    })
                })
                .min_by(|&a, &b| far(a).total_cmp(&far(b)))
        })
        .collect();
    let lag = (LAG / step.max(1.0)).ceil() as isize;
    let forth = 0..along.len();
    let turns = if ground.closed { 2 } else { 1 };
    let ways_along: [Vec<usize>; 2] = [forth.clone().cycle().take(turns * along.len()).collect(), forth.rev().cycle().take(turns * along.len()).collect()];
    for order in ways_along {
        let mut tracker: Option<usize> = None;
        for j in order {
            tracker = touch[j].or_else(|| {
                let mut i = tracker?;
                for _ in 0..64 {
                    let ahead = dot(sub(along[j].center, own[i].center), ways[i].0);
                    let to = if ahead > ways[i].1 {
                        next(i)
                    } else if ahead < 0.0 {
                        if i > 0 { i - 1 } else if round { count - 1 } else { 0 }
                    } else {
                        break;
                    };
                    if to == i {
                        // Past the end of a branch: it is not followed there.
                        return None;
                    }
                    i = to;
                }
                Some(i)
            });
            let Some(at) = tracker else { continue };
            for off in -lag..=lag {
                let i = at as isize + off;
                let i = if round { i.rem_euclid(count as isize) } else { i };
                if !(0..count as isize).contains(&i) {
                    continue;
                }
                let i = i as usize;
                for &p in &across[j] {
                    let (_, side, above) = beside(i, p);
                    if above.abs() < LEVEL {
                        open[i][0] |= side < -own[i].half_width;
                        open[i][1] |= side > own[i].half_width;
                    }
                }
            }
        }
    }
    if round {
        open[count] = open[0];
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::{Layout, LayoutPoint, Road};

    /// The example lap, all plain road, and a point `side` units to the right
    /// of it at `at`.
    fn lap() -> Layout {
        let mut layout: Layout = serde_json::from_str(include_str!("../../../../examples/layouts/demo-branches.json")).unwrap();
        layout.branches.clear();
        layout
    }

    fn beside(track: &GeneratedTrack, at: f32, side: f32, up: f32) -> LayoutPoint {
        let s = track.surface_sampler().at(at);
        let p: [f32; 3] = std::array::from_fn(|k| s.center[k] + s.right[k] * side + s.up[k] * up);
        LayoutPoint { x: p[0], y: p[1], z: p[2], bank: 0.0, width: None, pitch: None, turn: None }
    }

    fn road(points: Vec<LayoutPoint>) -> Road {
        Road { points, ground: true, ..Road::default() }
    }

    /// A road that leaves the lap to the right at 900, runs beside it and
    /// comes back at 2000.
    fn shortcut() -> Layout {
        let mut layout = lap();
        let track = layout.track().unwrap();
        layout.roads.push(road([(900.0, 0.0), (1200.0, 180.0), (1700.0, 180.0), (2000.0, 0.0)].map(|(at, side)| beside(&track, at, side, 0.0)).to_vec()));
        layout
    }

    fn up_facing(p: &SurfacePolygon) -> bool {
        let v = &p.vertices;
        let (a, b): ([f32; 3], [f32; 3]) = (std::array::from_fn(|k| v[1][k] - v[0][k]), std::array::from_fn(|k| v[2][k] - v[0][k]));
        a[2] * b[0] - a[0] * b[2] > 0.0
    }

    #[test]
    fn a_free_road_is_laid_as_ground_where_it_lies() {
        let layout = shortcut();
        assert!(lap().track().unwrap().ground_polygons().is_empty());
        let (raced, notes) = layout.active().drivable().unwrap();
        assert!(raced.roads.len() == 1 && !notes.iter().any(|n| n.contains("left out")), "{notes:?}");
        let track = raced.track().unwrap();
        // The game's graph has no road more than before.
        assert_eq!(track.to_graph().routes, lap().track().unwrap().to_graph().routes);
        let ground = track.ground_polygons();
        assert_eq!(track.surface_polygons(&Effects::default()).unwrap(), ground);
        assert!(ground.iter().all(|p| p.layer == SURFACE_GROUND));
        // Driven side up, the same way round as a pad on the lap.
        let pad = Effects { dash: vec![serde_json::from_str(r#"{"at":500}"#).unwrap()], ..Effects::default() };
        let pads = track.surface_polygons(&pad).unwrap();
        assert!(up_facing(&pads[0]) == up_facing(&ground[0]) && ground.iter().all(|p| up_facing(p) == up_facing(&ground[0])));
        // Drawn, the same way round as the lap's road.
        let side = |s: &Vec<[f32; 8]>| (s[1][0] - s[0][0]) * (s[2][2] - s[0][2]) - (s[1][2] - s[0][2]) * (s[2][0] - s[0][0]) > 0.0;
        let (all, own) = (track.road_strips(400), track.ground_strips(400));
        assert_eq!(all.len(), track.followed_strips_without(400, &[]).len() + own.len());
        assert!(!own.is_empty() && own.iter().all(|s| side(s) == side(&all[0])));
        for p in &layout.roads[0].points {
            assert!(own.iter().flatten().any(|v| (v[0] - p.x).hypot(v[2] - p.z) < 60.0));
        }
    }

    #[test]
    fn rails_open_where_ground_touches_the_road_and_nowhere_else() {
        let track = shortcut().track().unwrap();
        let rails = |track: &GeneratedTrack, at: f32| track.runs().iter().find(|r| (r.distances.0..r.distances.1).contains(&at)).unwrap().stage.rails;
        for at in [900.0, 1450.0, 2000.0] {
            assert!(!rails(&track, at).has(1.0), "right rail at {at}");
        }
        assert!(rails(&track, 1450.0).has(-1.0), "the far side keeps its rail");
        let end = track.lap_length();
        for at in [10.0, 300.0, 2600.0, end - 10.0] {
            assert_eq!(rails(&track, at), Rails::Both, "at {at}");
        }
        // Beside the road and touching nothing, or passing under it: all stay.
        for (side, up) in [([200.0, 200.0, 200.0], 0.0), ([-200.0, 0.0, 200.0], -60.0)] {
            let mut layout = lap();
            let bare = layout.track().unwrap();
            layout.roads.push(road([1000.0, 1300.0, 1600.0].into_iter().zip(side).map(|(at, side)| beside(&bare, at, side, up)).collect()));
            assert!(layout.track().unwrap().opened_by_ground().is_empty(), "{side:?}");
        }
    }

    #[test]
    fn ground_over_the_start_line_leaves_the_first_and_last_node_their_rails() {
        let mut layout = lap();
        let bare = layout.track().unwrap();
        layout.roads.push(road([-1.0f32, 1.0].map(|way| beside(&bare, 1.0, way * 300.0, 0.0)).to_vec()));
        let track = layout.track().unwrap();
        assert!(!track.opened_by_ground().is_empty());
        let runs = track.runs();
        assert!(runs[0].stage.rails == Rails::Both && runs.last().unwrap().stage.rails == Rails::Both);
    }

    #[test]
    fn a_loop_of_ground_has_no_seam() {
        let mut layout = lap();
        let points = [(5000.0, 0.0), (5400.0, 0.0), (5400.0, 400.0), (5000.0, 400.0)].map(|(x, z)| LayoutPoint { x, y: 0.0, z, bank: 0.0, width: None, pitch: None, turn: None });
        layout.roads.push(Road { closed: true, ..road(points.to_vec()) });
        let ground = layout.track().unwrap().ground_polygons();
        let key = |v: &[f32; 3]| v.map(|c| (c * 8.0).round() as i64);
        let mut edges = std::collections::HashMap::new();
        for p in &ground {
            for i in 0..3 {
                let (a, b) = (key(&p.vertices[i]), key(&p.vertices[(i + 1) % 3]));
                *edges.entry(if a < b { (a, b) } else { (b, a) }).or_insert(0) += 1;
            }
        }
        // A band without a seam: as many outer edges as it has rows, twice.
        assert_eq!(edges.values().filter(|n| **n == 1).count(), ground.len());
    }

    #[test]
    fn ground_is_no_tube_no_goal_and_not_bridged_in() {
        let mut layout = shortcut();
        layout.roads[0].goal = true;
        assert_eq!(layout.goal_road(), None);
        layout.roads[0].goal = false;
        layout.roads[0].items.sections.push(serde_json::from_str(r#"{"from":200,"to":400,"transition":50,"shape":{"kind":"pipe","radius":40}}"#).unwrap_or(ShapeSection { from: 200.0, to: 400.0, transition: 50.0, shape: Shape::Pipe { radius: 40.0 }, hidden: false, sizes: Vec::new() }));
        assert!(layout.track().unwrap_err().to_string().contains("tube"));
        // An open lap is chained of its other roads only.
        let mut open = shortcut();
        open.open = true;
        let (raced, _) = open.drivable().unwrap();
        let without = Layout { roads: Vec::new(), ..open.clone() }.drivable().unwrap().0;
        assert_eq!((&raced.points, &raced.gaps, raced.roads.len()), (&without.points, &without.gaps, 1));
        assert!(!raced.track().unwrap().ground_polygons().is_empty());
        // Hidden, it is not there.
        let mut hidden = shortcut();
        hidden.roads[0].hidden = true;
        assert!(hidden.track().unwrap().ground_polygons().is_empty());
    }

    #[test]
    fn a_branch_can_be_ground_and_makes_room_for_a_third_road() {
        let mut layout: Layout = serde_json::from_str(include_str!("../../../../examples/layouts/demo-branches.json")).unwrap();
        layout.branches.truncate(1);
        let first = layout.branches[0].clone();
        layout.branches.extend([first.clone(), first]);
        assert_eq!(layout.ground_branches(), [2]);
        layout.branches[0].ground = true;
        assert_eq!(layout.ground_branches(), [0]);
        assert!(layout.track().unwrap().is_ground(0));
    }

    #[test]
    fn old_layouts_are_written_as_they_were() {
        let text = serde_json::to_string(&lap()).unwrap();
        assert!(!text.contains("ground\":"));
        let kept: Layout = serde_json::from_str(&serde_json::to_string(&shortcut()).unwrap()).unwrap();
        assert!(kept.roads[0].ground);
    }

    #[test]
    fn pads_on_ground_are_built() {
        let mut layout = shortcut();
        let plain = layout.track().unwrap().surface_polygons(&Effects::default()).unwrap().len();
        layout.roads[0].items.effects.dash.push(serde_json::from_str(r#"{"at":300}"#).unwrap());
        let track = layout.track().unwrap();
        assert_eq!(track.surface_polygons(&Effects::default()).unwrap().len(), plain + 2);
        assert_eq!(track.dash_frames(&Effects::default()).unwrap().len(), 1);
    }

    /// A shared track file can say anything: looks that run backwards are
    /// named, and do not multiply what is drawn (twice with each, before).
    #[test]
    fn backward_looks_on_ground_are_named_and_harmless() {
        let mut layout = shortcut();
        let strips = layout.track().unwrap().ground_strips(200);
        let look = crate::layout::RoadLook { stage: 1, source_from: 0.0, source_to: 100.0, at: 600.0, reversed: false, hidden: false, laid: Some(-500.0), marks: Vec::new() };
        layout.roads[0].items.looks = vec![look.clone(); 64];
        assert_eq!(layout.track().unwrap().ground_strips(200), strips);
        let problems = layout.asset_problems();
        assert!(problems.iter().any(|p| p.starts_with("retail road look 1 on road 1: it runs forward")), "{problems:?}");
        layout.roads[0].items.looks = vec![crate::layout::RoadLook { laid: None, ..look }];
        assert!(layout.asset_problems().is_empty());
    }

    #[test]
    fn a_moving_road_is_a_part_of_its_own_and_no_fixed_ground() {
        use crate::motion::Motion;
        let mut layout = shortcut();
        let fixed = layout.track().unwrap();
        layout.roads[0].motion = Some(Motion { travel: [0.0, 80.0, 0.0], ..Motion::default() });
        let track = layout.track().unwrap();
        assert!(track.ground_polygons().is_empty() && track.ground_strips(400).is_empty() && track.ground_samples().is_empty());
        let parts = track.moving_parts();
        assert_eq!(parts.len(), 1);
        assert_eq!(parts[0].polygons, fixed.ground_polygons());
        assert!(!parts[0].strips.is_empty());
        // The rails are open where it lies, as for a road that stays there.
        assert_eq!(track.opened_by_ground(), fixed.opened_by_ground());
        // Lying below the lap, it opens them where its way ends.
        for point in &mut layout.roads[0].points {
            point.y -= 80.0;
        }
        assert!(!layout.track().unwrap().opened_by_ground().is_empty());
        layout.roads[0].motion = None;
        assert!(layout.track().unwrap().opened_by_ground().is_empty());
    }

    #[test]
    fn a_moving_road_carries_no_pads_and_its_numbers_are_checked() {
        use crate::motion::Motion;
        let mut layout = shortcut();
        layout.roads[0].motion = Some(Motion { period_frames: 1.0, ..Motion::default() });
        assert!(layout.track().is_err());
        layout.roads[0].motion = Some(Motion::default());
        layout.roads[0].items.effects.dash.push(crate::generate::DashPlate { at: 100.0, lateral: 0.0, length: 20.0, width: 20.0, hidden: false });
        assert!(layout.track().unwrap_err().to_string().contains("no pads"));
    }

    #[test]
    fn platforms_are_moving_parts_after_the_roads() {
        let mut layout = lap();
        let cell = |name: &str| crate::stage_studio::MovingCellDef { name: name.into(), position: [0.0, 100.0, 0.0], amplitude: [0.0, 20.0, 0.0], period_frames: 240.0, rot_deg_per_sec: [0.0; 3], no_repeat: false, size: crate::stage_studio::platform_size() };
        layout.studio.moving_cells = vec![cell("a"); 32];
        let parts = layout.track().unwrap().moving_parts();
        assert_eq!((parts.len(), parts[0].polygons.len(), parts[0].strips.len()), (32, 2, 6));
        layout.studio.moving_cells.push(cell("b"));
        assert!(layout.track().unwrap_err().to_string().contains("32 at most"));
    }

    /// Machines hover on ground only at nodes with the piece under them (raced:
    /// without it they slid to a stop).
    #[test]
    fn every_node_beside_ground_has_the_piece_to_hover_over() {
        let has = |chain: &[GeneratedSegment]| chain.iter().any(|s| s.fields[0x1..0x4] == [0x20, 0, 0] && s.fields[0x3c..0x44] == [(-1.0f32).to_be_bytes(); 2].concat()[..]);
        let mut layout = shortcut();
        let graph = layout.track().unwrap().to_graph();
        let chains: Vec<_> = std::iter::once(&graph.segments).chain(&graph.extra_chains).collect();
        for (i, chain) in chains.iter().enumerate() {
            assert!(has(chain) || graph.routes.get(i).is_some_and(|routes| routes.iter().any(|r| has(r))), "chain {i}");
            // The last piece has no shape and is as wide as the road again.
            let scale = |s: &GeneratedSegment| f32::from_be_bytes(s.fields[0x14..0x18].try_into().unwrap());
            let last = &chain[chain.len() - 3..];
            assert!(!has(chain) || scale(&last[0]) * scale(&last[2]) == 1.0 && last[2].fields[0] == 8);
        }
        assert!(graph.checkpoints.iter().all(|record| record[0x4c..0x4e] == HOVER_CHECKPOINT_FLAGS[..2]));
        layout.roads.clear();
        let plain = layout.track().unwrap().to_graph();
        assert!(!has(&plain.segments) && plain.checkpoints.iter().all(|record| record[0x4c..0x4e] == [1, 1]), "and no other track");
    }
}
