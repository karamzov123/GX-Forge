//! Route B editing helpers for the Track tab: route-road picking, where a
//! new route point goes, route-point forward, and drawing new branches.
//! Pure functions; `track_tab` wires them to input.

use crate::camera::{V3, norm, norm_len, sub};
use crate::layout_doc::EffectRef;
use crate::pick::{RoadPosition, road_hit};
use gx_track::generate::{Branch, GeneratedTrack, MAX_BRANCHES, RoadSample, RoutePoint};
use gx_track::layout::Layout;

/// Route B of layout branch `k`, sampled when that branch spanned `span`
/// (lap `from`, `to`).
#[derive(Clone, Debug, PartialEq)]
pub struct RouteB {
    pub k: usize,
    pub span: (f32, f32),
    pub samples: Vec<RoadSample>,
    /// Route B sampled for placing the branch's own pads (`None` in tests
    /// that only pick).
    pub sampler: Option<gx_track::generate::SurfaceSampler>,
    /// The stretch of route B where the two roads are apart (distances from
    /// the fork): where its rail and profile stretches apply.
    pub apart: Option<(f32, f32)>,
}

/// Route B samples of every visible branch (hidden branches have none).
pub type RouteSamples = Vec<RouteB>;

/// Route B samples for every visible branch of `layout`, keyed by its
/// layout index. The generator takes the visible branches sorted by
/// `from` (stable), so its `k`-th branch is the `k`-th of that order.
pub fn route_samples_for(layout: &Layout, track: &GeneratedTrack) -> RouteSamples {
    let mut visible: Vec<usize> = (0..layout.branches.len()).filter(|&k| !layout.branches[k].hidden).collect();
    visible.sort_by(|&a, &b| layout.branches[a].from.total_cmp(&layout.branches[b].from));
    visible
        .into_iter()
        .enumerate()
        .filter_map(|(j, k)| {
            let b = &layout.branches[k];
            Some(RouteB { k, span: (b.from, b.to), samples: track.route_samples(j)?, sampler: track.route_sampler(j), apart: track.route_apart(j) })
        })
        .collect()
}

/// The entries of `routes` that still describe `layout`: a preview keeps
/// its last good routes while the layout cannot be generated, and a delete
/// or reorder moves branch indices under them.
pub fn live_routes<'a>(routes: &'a [RouteB], layout: &'a Layout) -> impl Iterator<Item = &'a RouteB> + 'a {
    routes.iter().filter(|r| layout.branches.get(r.k).is_some_and(|b| !b.hidden && (b.from, b.to) == r.span))
}

/// A road spot: on the lap road, or on route B of layout branch `k`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RoadAt {
    Lap(RoadPosition),
    Route(usize, RoadPosition),
}

/// Where a ray first meets any road: the lap or a route B, with the ray
/// distance. Where they coincide (near a fork), the lap wins ties within
/// 0.5 units so lap clicks keep their meaning.
pub fn road_at<'a>(origin: V3, direction: V3, lap: &[RoadSample], routes: impl IntoIterator<Item = &'a RouteB>) -> Option<(f32, RoadAt)> {
    let on_lap = road_hit(origin, direction, lap).map(|(t, p)| (t, RoadAt::Lap(p)));
    let on_route = routes
        .into_iter()
        .filter_map(|r| road_hit(origin, direction, &r.samples).map(|(t, p)| (t, RoadAt::Route(r.k, p))))
        .min_by(|a, b| a.0.total_cmp(&b.0));
    match (on_lap, on_route) {
        (Some(l), Some(r)) => Some(if r.0 < l.0 - 0.5 { r } else { l }),
        (l, r) => l.or(r),
    }
}

/// A control point: the lap road's `Main(i)`, route point `Route(k, i)` or
/// a free road's `Road(r, i)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PointRef {
    Main(usize),
    Route(usize, usize),
    /// Point `.1` of free road `.0`.
    Road(usize, usize),
}

impl PointRef {
    /// The lap road's or a free road's point as (road, index); none for route B.
    pub fn on_road(self) -> Option<(gx_track::roads::RoadId, usize)> {
        match self {
            PointRef::Main(i) => Some((gx_track::roads::RoadId::Lap, i)),
            PointRef::Road(r, i) => Some((gx_track::roads::RoadId::Free(r), i)),
            PointRef::Route(..) => None,
        }
    }
}

/// Flat unit direction of route B at its point `i`: from the point before
/// to the point after (the point itself at either end; a route does not
/// wrap). `fallback` when there is nothing to go by.
pub fn route_forward(points: &[RoutePoint], i: usize, fallback: V3) -> V3 {
    if points.len() < 2 || i >= points.len() {
        return fallback;
    }
    let at = |j: usize| [points[j].x, points[j].y, points[j].z];
    let d = sub(at((i + 1).min(points.len() - 1)), at(i.saturating_sub(1)));
    let flat = [d[0], 0.0, d[2]];
    if norm_len(flat) < 1e-6 { fallback } else { norm(flat) }
}

/// How many of route B's `points` come before route distance `d`: each
/// point sits at its nearest sample's distance along `samples`.
pub fn route_insert_index(points: &[RoutePoint], samples: &[RoadSample], d: f32) -> usize {
    let along = |p: &RoutePoint| {
        let at = [p.x, p.y, p.z];
        samples
            .iter()
            .min_by(|a, b| norm_len(sub(a.centre, at)).total_cmp(&norm_len(sub(b.centre, at))))
            .map_or(0.0, |s| s.distance)
    };
    points.iter().filter(|p| along(p) < d).count()
}

/// A branch being drawn in the 3D view: the fork (lap distance) once
/// clicked, then route B's points.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DrawBranch {
    pub fork: Option<f32>,
    pub points: Vec<RoutePoint>,
}

/// The draw-mode controls box: its steps, then its keys.
pub const DRAW_STEPS: [&str; 3] = [
    "Click the road where it leaves",
    "Click the ground to add route B points  (Alt+drag: height of the last one)",
    "Click the road where it rejoins — this finishes the branch",
];
pub const DRAW_KEYS: &str = "Backspace / Delete: undo last point   ·   Esc: cancel";

/// What a click did while drawing.
#[derive(Clone, Debug, PartialEq)]
pub enum DrawStep {
    /// Nothing changed; show this hint.
    Hint(&'static str),
    /// The draft changed.
    Placed,
    /// The merge was clicked: this branch is ready to check and add.
    Merge(Box<Branch>),
}

impl DrawBranch {
    /// A click on the lap road: the fork, else the merge.
    pub fn click_road(&mut self, lap_distance: f32) -> DrawStep {
        match self.fork {
            None => {
                self.fork = Some(lap_distance);
                DrawStep::Placed
            }
            Some(_) if self.points.is_empty() => DrawStep::Hint("click the ground to place route B's first point"),
            Some(from) => DrawStep::Merge(Box::new(Branch { from, to: lap_distance, points: self.points.clone(), width: None, hidden: false, style: Default::default(), effects: Default::default(), rails: Vec::new(), profiles: Vec::new(), sections: Vec::new(), gaps: Vec::new(), paint: Vec::new() })),
        }
    }

    /// A click on the ground: route B's next point.
    pub fn click_ground(&mut self, at: V3) -> DrawStep {
        if self.fork.is_none() {
            return DrawStep::Hint("click the road where the branch leaves it");
        }
        self.points.push(RoutePoint { x: at[0], y: at[1], z: at[2], bank: 0.0 });
        DrawStep::Placed
    }

    /// Backspace: drop the last point, else the fork. False when empty.
    pub fn back(&mut self) -> bool {
        if self.points.pop().is_some() {
            return true;
        }
        self.fork.take().is_some()
    }

    /// The step the next click takes, 1 to 3 (see [`DRAW_STEPS`]).
    pub fn step(&self) -> usize {
        match (self.fork, self.points.is_empty()) {
            (None, _) => 1,
            (Some(_), true) => 2,
            (Some(_), false) => 3,
        }
    }

    /// What the next click does (the status line).
    pub fn next_step(&self) -> &'static str {
        match (self.fork, self.points.is_empty()) {
            (None, _) => "Draw branch: click the road where it leaves (Esc cancels)",
            (Some(_), true) => "Draw branch: click the ground for route B's points (Backspace: back, Esc cancels)",
            (Some(_), false) => "Draw branch: more points, or click the road where it rejoins (Alt+drag: last point's height)",
        }
    }
}

/// Why `branch` cannot be added to `layout` (lap length `lap`), or its
/// index once inserted in lap order: the timeline's flags for it (the
/// Branches panel's rules), then the generator, unless the layout was
/// refused already (a problem elsewhere never blocks a good branch).
pub fn check_drawn(layout: &Layout, branch: &Branch, lap: f32) -> Result<usize, String> {
    if branch.to <= branch.from {
        return Err("the merge must come after the fork along the lap".into());
    }
    if layout.branches.len() >= MAX_BRANCHES {
        return Err(format!("a lap holds at most {MAX_BRANCHES} branches"));
    }
    let k = layout.branches.partition_point(|b| b.from < branch.from);
    let mut next = layout.clone();
    next.branches.insert(k, branch.clone());
    let flagged = crate::timeline::build(&next, lap)
        .paths
        .iter()
        .flat_map(|p| &p.lanes)
        .flat_map(|l| &l.items)
        .find(|i| i.id == EffectRef::Branch(k))
        .and_then(|i| i.error.clone());
    if let Some(error) = flagged {
        return Err(error);
    }
    if layout.track().is_ok()
        && let Err(error) = next.track()
    {
        return Err(error.to_string());
    }
    Ok(k)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn branches() -> Layout {
        serde_json::from_str(include_str!("../../../examples/layouts/demo-branches.json")).unwrap()
    }

    #[test]
    fn route_samples_are_keyed_by_layout_index_past_hidden_branches() {
        let mut layout = branches();
        assert!(layout.branches.len() >= 2);
        layout.branches[0].hidden = true;
        let track = layout.track().unwrap();
        let routes = route_samples_for(&layout, &track);
        assert_eq!(routes.iter().map(|r| r.k).collect::<Vec<_>>(), (1..layout.branches.len()).collect::<Vec<_>>());
        // Branch 1's samples start where branch 1 leaves the road.
        let first = routes[0].samples[0].centre;
        let fork = track.centre_positions(&[layout.branches[1].from])[0];
        let gap = (0..3).map(|k| (first[k] - fork[k]).powi(2)).sum::<f32>().sqrt();
        assert!(gap < 60.0, "{gap}");
    }

    #[test]
    fn road_at_takes_the_nearer_road_and_the_lap_on_a_tie() {
        let flat = |x: f32, y: f32| -> Vec<RoadSample> {
            (0..=10)
                .map(|i| {
                    let z = -(i as f32) * 10.0;
                    RoadSample { distance: i as f32 * 10.0, centre: [x, y, z], right: [1.0, 0.0, 0.0], half_width: 20.0, rim: vec![[x - 20.0, y, z], [x + 20.0, y, z]] }
                })
                .collect()
        };
        let lap = flat(0.0, 0.0);
        let down = [0.0, -1.0, 0.0];
        // Route B raised above the lap road: the ray from above meets it first.
        let routes: RouteSamples = vec![RouteB { k: 3, span: (0.0, 100.0), samples: flat(0.0, 10.0), sampler: None, apart: None }];
        assert!(matches!(road_at([0.0, 100.0, -50.0], down, &lap, &routes), Some((_, RoadAt::Route(3, _)))));
        // Coincident (same height): the lap wins.
        let routes: RouteSamples = vec![RouteB { k: 3, span: (0.0, 100.0), samples: flat(0.0, 0.0), sampler: None, apart: None }];
        assert!(matches!(road_at([0.0, 100.0, -50.0], down, &lap, &routes), Some((_, RoadAt::Lap(_)))));
        // Only route B under the ray.
        let routes: RouteSamples = vec![RouteB { k: 3, span: (0.0, 100.0), samples: flat(200.0, 0.0), sampler: None, apart: None }];
        assert!(matches!(road_at([200.0, 100.0, -50.0], down, &lap, &routes), Some((_, RoadAt::Route(3, p))) if (p.distance - 50.0).abs() < 1.0));
        assert_eq!(road_at([500.0, 100.0, -50.0], down, &lap, &routes), None);
    }

    #[test]
    fn route_forward_follows_neighbours_without_wrapping() {
        use gx_track::generate::RoutePoint;
        let p = |x: f32, z: f32| RoutePoint { x, y: 600.0, z, bank: 0.0 };
        let points = [p(0.0, 0.0), p(0.0, -100.0), p(100.0, -100.0)];
        let f = route_forward(&points, 0, [1.0, 0.0, 0.0]);
        assert!(f[2] < -0.99, "first point: toward the second, {f:?}");
        let f = route_forward(&points, 2, [1.0, 0.0, 0.0]);
        assert!(f[0] > 0.99, "last point: from the one before, {f:?}");
        assert_eq!(route_forward(&points[..1], 0, [1.0, 0.0, 0.0]), [1.0, 0.0, 0.0]);
    }

    #[test]
    fn a_new_route_point_goes_between_the_points_around_it() {
        let samples: Vec<RoadSample> = (0..=10)
            .map(|i| RoadSample { distance: i as f32 * 10.0, centre: [0.0, 0.0, -(i as f32) * 10.0], right: [1.0, 0.0, 0.0], half_width: 5.0, rim: Vec::new() })
            .collect();
        let p = |z: f32| RoutePoint { x: 0.0, y: 0.0, z, bank: 0.0 };
        let points = [p(-20.0), p(-50.0), p(-80.0)];
        assert_eq!(route_insert_index(&points, &samples, 5.0), 0);
        assert_eq!(route_insert_index(&points, &samples, 35.0), 1);
        assert_eq!(route_insert_index(&points, &samples, 65.0), 2);
        assert_eq!(route_insert_index(&points, &samples, 95.0), 3);
    }

    #[test]
    fn drawing_goes_fork_then_points_then_merge_and_backs_up() {
        let mut draw = DrawBranch::default();
        assert!(matches!(draw.click_ground([0.0; 3]), DrawStep::Hint(_)), "needs the fork first");
        assert_eq!(draw.click_road(1000.0), DrawStep::Placed);
        assert!(matches!(draw.click_road(1500.0), DrawStep::Hint(_)), "needs a point before the merge");
        assert_eq!(draw.click_ground([1.0, 2.0, 3.0]), DrawStep::Placed);
        assert_eq!(draw.click_ground([4.0, 5.0, 6.0]), DrawStep::Placed);
        assert!(draw.back());
        assert_eq!(draw.points, vec![RoutePoint { x: 1.0, y: 2.0, z: 3.0, bank: 0.0 }]);
        match draw.click_road(1500.0) {
            DrawStep::Merge(b) => assert_eq!((b.from, b.to, b.points.len(), b.width, b.hidden), (1000.0, 1500.0, 1, None, false)),
            other => panic!("{other:?}"),
        }
        assert!(draw.back() && draw.back(), "the point, then the fork");
        assert_eq!(draw, DrawBranch::default());
        assert!(!draw.back());
    }

    #[test]
    fn a_drawn_branch_is_refused_with_a_reason_or_placed_in_lap_order() {
        let layout: Layout = serde_json::from_str(include_str!("../../../examples/layouts/demo-effects.json")).unwrap();
        let mut doc = crate::layout_doc::LayoutDoc::new(layout.clone());
        let lap = layout.track().unwrap().lap_length();
        let good = doc.default_branch(1000.0).unwrap();
        assert_eq!(check_drawn(&layout, &good, lap), Ok(0));
        let backwards = gx_track::generate::Branch { from: good.to, to: good.from, ..good.clone() };
        assert!(check_drawn(&layout, &backwards, lap).unwrap_err().contains("after the fork"));
        let short = gx_track::generate::Branch { to: good.from + 200.0, ..good.clone() };
        assert!(check_drawn(&layout, &short, lap).is_err());
        // A layout already broken elsewhere does not refuse a good branch.
        doc.add_branch(good.clone()).unwrap();
        let mut broken = doc.layout.clone();
        broken.branches[0].to = broken.branches[0].from + 100.0; // too short: flagged on branch 0 only
        let later = doc.default_branch(2200.0).unwrap();
        assert_eq!(check_drawn(&broken, &later, lap), Ok(1));
        // Five branches: refused.
        let mut full = layout.clone();
        full.branches = vec![good.clone(); gx_track::generate::MAX_BRANCHES];
        assert!(check_drawn(&full, &later, lap).is_err());
    }

    #[test]
    fn only_routes_matching_the_layout_are_live() {
        let mut layout = branches();
        let track = layout.track().unwrap();
        let routes = route_samples_for(&layout, &track);
        assert_eq!(live_routes(&routes, &layout).count(), routes.len());
        layout.branches.remove(0);
        assert_eq!(live_routes(&routes, &layout).count(), 0, "indices moved under the old samples");
        let mut hidden = branches();
        hidden.branches[1].hidden = true;
        assert_eq!(live_routes(&routes, &hidden).map(|r| r.k).collect::<Vec<_>>(), vec![0]);
    }
}
