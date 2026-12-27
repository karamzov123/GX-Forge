//! Pointer picking in the track view: control points on screen, rays onto
//! triangles, road positions under the mouse, and the effect drags built on
//! them. Pure math, no egui.

use crate::camera::{Camera, V3};
use crate::camera::{add, cross, dot, scale, sub};
use crate::layout_doc::EffectRef;
use crate::scene::Tri;
use gx_track::generate::{DashPlate, RecoverStrip, RoadSample, Side, SurfacePatch};

/// Distance along a ray to where it crosses triangle `v` (either face), or
/// `None` when it misses or the crossing is behind the origin.
pub fn ray_triangle(origin: V3, direction: V3, v: [V3; 3]) -> Option<f32> {
    ray_triangle_uv(origin, direction, v).map(|(t, _, _)| t)
}

/// [`ray_triangle`] with the crossing's barycentric weights of `v[1]` and `v[2]`.
fn ray_triangle_uv(origin: V3, direction: V3, v: [V3; 3]) -> Option<(f32, f32, f32)> {
    let (e1, e2) = (sub(v[1], v[0]), sub(v[2], v[0]));
    let p = cross(direction, e2);
    let det = dot(e1, p);
    if det.abs() < 1e-9 {
        return None;
    }
    let s = sub(origin, v[0]);
    let u = dot(s, p) / det;
    let q = cross(s, e1);
    let w = dot(direction, q) / det;
    let t = dot(e2, q) / det;
    // A little slack: a ray through the edge two triangles share must not slip between them.
    const EDGE: f32 = 1e-5;
    (u >= -EDGE && w >= -EDGE && u + w <= 1.0 + EDGE && t > 0.0).then_some((t, u, w))
}

/// Index and distance of the nearest triangle the ray crosses.
pub fn nearest_hit(origin: V3, direction: V3, tris: impl IntoIterator<Item = [V3; 3]>) -> Option<(usize, f32)> {
    tris.into_iter()
        .enumerate()
        .filter_map(|(i, v)| ray_triangle(origin, direction, v).map(|t| (i, t)))
        .min_by(|a, b| a.1.total_cmp(&b.1))
}

/// The point drawn nearest to `mouse`, within `radius` pixels.
pub fn pick_point(camera: &Camera, size: [f32; 2], points: &[V3], mouse: [f32; 2], radius: f32) -> Option<usize> {
    points
        .iter()
        .enumerate()
        .filter_map(|(i, p)| camera.project(*p, size).map(|(px, _)| (i, (px[0] - mouse[0]).hypot(px[1] - mouse[1]))))
        .filter(|&(_, d)| d < radius)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(i, _)| i)
}

/// Where a world point lies on the road: lap distance and lateral (−1 left
/// edge … +1 right edge, like [`DashPlate::lateral`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RoadPosition {
    pub distance: f32,
    pub lateral: f32,
}

/// Where a ray first meets the driving surface, as a distance along the
/// ray and a road position. The surface spans consecutive samples' rims
/// (the road edges, or points round a tube's arc), so a tube is picked on
/// its wall with lateral round it. Crossings and overpasses resolve to the
/// surface in front.
pub fn road_hit(origin: V3, direction: V3, samples: &[RoadSample]) -> Option<(f32, RoadPosition)> {
    // Rim point at `lateral` (−1..1), interpolated between rim points.
    let rim_at = |s: &RoadSample, lateral: f32| -> V3 {
        let last = s.rim.len().saturating_sub(1).max(1) as f32;
        let x = ((lateral + 1.0) / 2.0 * last).clamp(0.0, last);
        let (i, f) = (x.floor() as usize, x - x.floor());
        let (a, b) = (s.rim[i.min(s.rim.len() - 1)], s.rim[(i + 1).min(s.rim.len() - 1)]);
        add(a, scale(sub(b, a), f))
    };
    let mut best: Option<(f32, RoadPosition)> = None;
    for w in samples.windows(2) {
        let (a, b) = (&w[0], &w[1]);
        if a.rim.len() < 2 || b.rim.len() < 2 {
            continue;
        }
        let steps = a.rim.len().max(b.rim.len()) - 1;
        for k in 0..steps {
            let (l0, l1) = (2.0 * k as f32 / steps as f32 - 1.0, 2.0 * (k + 1) as f32 / steps as f32 - 1.0);
            let corners = [(rim_at(a, l0), a.distance, l0), (rim_at(a, l1), a.distance, l1), (rim_at(b, l1), b.distance, l1), (rim_at(b, l0), b.distance, l0)];
            for [i, j, m] in [[0, 1, 2], [0, 2, 3]] {
                let Some((t, u, v)) = ray_triangle_uv(origin, direction, [corners[i].0, corners[j].0, corners[m].0]) else { continue };
                if best.as_ref().is_some_and(|(bt, _)| *bt <= t) {
                    continue;
                }
                let mix = |f: fn(&(V3, f32, f32)) -> f32| f(&corners[i]) + u * (f(&corners[j]) - f(&corners[i])) + v * (f(&corners[m]) - f(&corners[i]));
                best = Some((t, RoadPosition { distance: mix(|c| c.1), lateral: mix(|c| c.2) }));
            }
        }
    }
    best
}

/// The road position under the mouse; crossings and overpasses resolve to
/// the section in front.
/// Where the ray under `mouse` meets the horizontal plane at height `y`
/// (in front of the camera, within 50,000 units).
pub fn ground_hit(camera: &Camera, size: [f32; 2], mouse: [f32; 2], y: f32) -> Option<V3> {
    let (origin, direction) = camera.ray(mouse, size);
    if direction[1].abs() < 1e-6 {
        return None;
    }
    let t = (y - origin[1]) / direction[1];
    (t > 0.0 && t < 50_000.0).then(|| [origin[0] + direction[0] * t, y, origin[2] + direction[2] * t])
}

/// `v` rounded to a multiple of `grid` (unchanged without one).
pub fn snap_to(v: f32, grid: Option<f32>) -> f32 {
    match grid {
        Some(g) if g > 0.0 => (v / g).round() * g,
        _ => v,
    }
}

pub fn road_under(camera: &Camera, size: [f32; 2], mouse: [f32; 2], samples: &[RoadSample]) -> Option<RoadPosition> {
    let (origin, direction) = camera.ray(mouse, size);
    road_hit(origin, direction, samples).map(|(_, at)| at)
}

/// The effect the ray meets first, unless road nearer than it (by more than
/// the effects' lift) hides it. `road` is [`road_hit`] for the same ray.
pub fn effect_under(origin: V3, direction: V3, groups: &[(EffectRef, Vec<Tri>)], road: Option<f32>) -> Option<EffectRef> {
    let (effect, t) = groups
        .iter()
        .filter_map(|(effect, tris)| nearest_hit(origin, direction, tris.iter().map(|t| t.v)).map(|(_, t)| (*effect, t)))
        .min_by(|a, b| a.1.total_cmp(&b.1))?;
    road.is_none_or(|r| t <= r + 2.0).then_some(effect)
}

/// A dash plate dragged from `grab` to `now`, keeping the grab's offset from
/// the plate centre, inside the lap and within the road edges.
pub fn drag_dash(start: &DashPlate, grab: RoadPosition, now: RoadPosition, lap: f32) -> DashPlate {
    let half = (start.length / 2.0).min(lap / 2.0);
    DashPlate {
        at: (start.at + now.distance - grab.distance).clamp(half, lap - half),
        lateral: (start.lateral + now.lateral - grab.lateral).clamp(-1.0, 1.0),
        ..start.clone()
    }
}

/// Shortest recover strip an end drag leaves.
pub const MIN_RECOVER: f32 = 16.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecoverPart {
    From,
    To,
    Body,
}

/// Which part of `strip` a grab at `distance` holds: an end within 24 units
/// (or a quarter of the strip, if shorter), else the body.
pub fn recover_part(strip: &RecoverStrip, distance: f32) -> RecoverPart {
    let grip = ((strip.to - strip.from) / 4.0).min(24.0);
    if distance - strip.from < grip {
        RecoverPart::From
    } else if strip.to - distance < grip {
        RecoverPart::To
    } else {
        RecoverPart::Body
    }
}

/// Where a recover body drag puts the lane across the road, from the
/// pointer's road lateral at the grab and now: `None` keeps the strip's
/// placement (edge lanes stay until dragged a third of the road sideways,
/// or a twentieth for a single edge lane), else one lane centred at its
/// current centre moved by the sideways travel, inside the road.
pub fn recover_lateral(strip: &RecoverStrip, grab: f32, now: f32) -> Option<f32> {
    let travel = now - grab;
    let (centre, threshold) = match (strip.lateral, strip.side) {
        (Some(lateral), _) => (lateral, 0.0),
        (None, Side::Both) => (0.0, 1.0 / 3.0),
        (None, Side::Left) => (-0.8, 0.05),
        (None, Side::Right) => (0.8, 0.05),
    };
    (travel.abs() > threshold || strip.lateral.is_some()).then(|| (centre + travel).clamp(-1.0, 1.0))
}

/// `strip` with `part` dragged from lap distance `grab` to `now`, inside the
/// lap; the body keeps its length, an end stops `MIN_RECOVER` short of the
/// other. A body dragged to road `lateral` becomes one lane centred there
/// ([`recover_lateral`]).
pub fn drag_recover(strip: &RecoverStrip, part: RecoverPart, grab: f32, now: f32, lateral: Option<f32>, lap: f32) -> RecoverStrip {
    let delta = now - grab;
    let (from, to) = match part {
        RecoverPart::Body => {
            let shift = delta.clamp(-strip.from, (lap - strip.to).max(-strip.from));
            (strip.from + shift, strip.to + shift)
        }
        RecoverPart::From => (strip.from + delta.clamp(-strip.from, strip.to - MIN_RECOVER - strip.from), strip.to),
        RecoverPart::To => (strip.from, strip.to + delta.clamp(strip.from + MIN_RECOVER - strip.to, lap - strip.to)),
    };
    let lateral = match (part, lateral) {
        (RecoverPart::Body, Some(lateral)) => Some(lateral),
        _ => strip.lateral,
    };
    RecoverStrip { from, to, lateral, ..strip.clone() }
}

/// A surface patch with `part` dragged from road position `grab` to `now`:
/// the body moves along the lap (keeping its length) and across the road;
/// an end resizes, stopping `MIN_RECOVER` short of the other.
pub fn drag_patch(patch: &SurfacePatch, part: RecoverPart, grab: RoadPosition, now: RoadPosition, lap: f32) -> SurfacePatch {
    let as_strip = RecoverStrip { from: patch.from, to: patch.to, side: Side::Both, width: None, lateral: None, hidden: false };
    let moved = drag_recover(&as_strip, part, grab.distance, now.distance, None, lap);
    let lateral = match part {
        RecoverPart::Body => (patch.lateral + now.lateral - grab.lateral).clamp(-1.0, 1.0),
        _ => patch.lateral,
    };
    SurfacePatch { from: moved.from, to: moved.to, lateral, ..patch.clone() }
}

#[cfg(test)]
mod ground_tests {
    use super::*;

    #[test]
    fn the_ground_under_the_centre_is_the_target_level() {
        let camera = Camera { target: [100.0, 50.0, -200.0], yaw: 0.4, pitch: 0.6, distance: 900.0, fov_y: 0.8 };
        let hit = ground_hit(&camera, [800.0, 600.0], [400.0, 300.0], 50.0).unwrap();
        assert!((hit[0] - 100.0).abs() < 0.1 && (hit[2] + 200.0).abs() < 0.1, "{hit:?}");
        assert!(ground_hit(&camera, [800.0, 600.0], [400.0, 0.0], 2000.0).is_none(), "a plane above the eye, seen from below the horizon");
        assert_eq!(snap_to(37.0, Some(25.0)), 25.0);
        assert_eq!(snap_to(37.0, None), 37.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::camera::{add, scale};
    use crate::scene::Tri;
    use crate::layout_doc::EffectRef;

    const SIZE: [f32; 2] = [800.0, 600.0];

    fn camera() -> Camera {
        Camera { target: [0.0, 600.0, 0.0], yaw: 0.3, pitch: 0.6, distance: 1500.0, fov_y: 0.8 }
    }

    /// A straight road along −z from the origin, 40 wide, 1000 long.
    fn straight() -> Vec<RoadSample> {
        (0..=100)
            .map(|i| {
                let z = -(i as f32) * 10.0;
                RoadSample {
                    distance: i as f32 * 10.0,
                    centre: [0.0, 600.0, z],
                    right: [1.0, 0.0, 0.0],
                    half_width: 20.0,
                    rim: vec![[-20.0, 600.0, z], [20.0, 600.0, z]],
                }
            })
            .collect()
    }

    /// A straight pipe of radius 60 along −z, floor at y 600: rim point i
    /// at lateral 2i/16 − 1 round the wall.
    fn pipe() -> Vec<RoadSample> {
        (0..=100)
            .map(|i| {
                let z = -(i as f32) * 10.0;
                let rim = (0..=16)
                    .map(|k| {
                        let angle = std::f32::consts::PI * (2.0 * k as f32 / 16.0 - 1.0);
                        [60.0 * angle.sin(), 600.0 + 60.0 * (1.0 - angle.cos()), z]
                    })
                    .collect();
                RoadSample { distance: i as f32 * 10.0, centre: [0.0, 600.0, z], right: [1.0, 0.0, 0.0], half_width: 94.2, rim }
            })
            .collect()
    }

    #[test]
    fn a_tube_wall_is_picked_where_the_ray_meets_it() {
        let samples = pipe();
        // From the axis toward +x: the right wall, a quarter turn round.
        let (t, at) = road_hit([0.0, 660.0, -405.0], [1.0, 0.0, 0.0], &samples).unwrap();
        assert!((t - 60.0).abs() < 1.0, "{t}");
        assert!((at.distance - 405.0).abs() < 0.5 && (at.lateral - 0.5).abs() < 0.02, "{at:?}");
        // Straight up: the ceiling, lateral ±1.
        let (_, top) = road_hit([0.0, 660.0, -205.0], [0.0, 1.0, 0.0], &samples).unwrap();
        assert!((top.lateral.abs() - 1.0).abs() < 0.05, "{top:?}");
        // Flat road still reads distance and lateral as before.
        let (_, flat) = road_hit([10.0, 700.0, -255.0], [0.0, -1.0, 0.0], &straight()).unwrap();
        assert!((flat.distance - 255.0).abs() < 1e-3 && (flat.lateral - 0.5).abs() < 1e-3, "{flat:?}");
    }

    #[test]
    fn ray_hits_a_triangle_from_either_side_and_misses_outside() {
        let tri = [[-1.0, 0.0, -1.0], [1.0, 0.0, -1.0], [0.0, 0.0, 1.0]];
        assert_eq!(ray_triangle([0.0, 10.0, 0.0], [0.0, -1.0, 0.0], tri), Some(10.0));
        assert_eq!(ray_triangle([0.0, -4.0, 0.0], [0.0, 1.0, 0.0], tri), Some(4.0));
        assert_eq!(ray_triangle([5.0, 10.0, 0.0], [0.0, -1.0, 0.0], tri), None);
        assert_eq!(ray_triangle([0.0, 10.0, 0.0], [0.0, 1.0, 0.0], tri), None, "behind the origin");
    }

    #[test]
    fn nearest_hit_picks_the_closest_triangle() {
        let at = |y: f32| [[-1.0, y, -1.0], [1.0, y, -1.0], [0.0, y, 1.0]];
        let tris = [at(0.0), at(5.0), at(-5.0)];
        assert_eq!(nearest_hit([0.0, 10.0, 0.0], [0.0, -1.0, 0.0], tris), Some((1, 5.0)));
        assert_eq!(nearest_hit([9.0, 10.0, 0.0], [0.0, -1.0, 0.0], tris), None);
    }

    #[test]
    fn pick_point_takes_the_nearest_on_screen_within_the_radius() {
        let c = camera();
        let points = [[0.0, 600.0, 0.0], [30.0, 600.0, 0.0], [500.0, 600.0, -500.0]];
        let px = c.project(points[1], SIZE).unwrap().0;
        assert_eq!(pick_point(&c, SIZE, &points, [px[0] + 3.0, px[1]], 12.0), Some(1));
        assert_eq!(pick_point(&c, SIZE, &points, [5.0, 5.0], 12.0), None);
    }

    #[test]
    fn road_under_the_mouse_uses_the_ray() {
        let samples = straight();
        let c = camera();
        let target = [8.0, 600.0, -400.0];
        let px = c.project(target, SIZE).unwrap().0;
        let p = road_under(&c, SIZE, px, &samples).unwrap();
        assert!((p.distance - 400.0).abs() < 1.0 && (p.lateral - 0.4).abs() < 0.02, "{p:?}");
        assert!(road_under(&c, SIZE, [1.0, 1.0], &samples).is_none());
    }

    #[test]
    fn a_dash_plate_follows_the_grab_without_jumping() {
        let start = DashPlate { at: 300.0, lateral: 0.0, length: 20.0, width: 20.0, hidden: false };
        let grab = RoadPosition { distance: 305.0, lateral: 0.2 };
        let same = drag_dash(&start, grab, grab, 1000.0);
        assert_eq!(same, start);
        let moved = drag_dash(&start, grab, RoadPosition { distance: 405.0, lateral: 0.5 }, 1000.0);
        assert!((moved.at - 400.0).abs() < 1e-4 && (moved.lateral - 0.3).abs() < 1e-4, "{moved:?}");
        let clamped = drag_dash(&start, grab, RoadPosition { distance: 2000.0, lateral: 5.0 }, 1000.0);
        assert_eq!((clamped.at, clamped.lateral), (990.0, 1.0));
        let low = drag_dash(&start, grab, RoadPosition { distance: -900.0, lateral: -5.0 }, 1000.0);
        assert_eq!((low.at, low.lateral), (10.0, -1.0));
    }

    #[test]
    fn a_recover_strip_moves_by_body_or_end() {
        let strip = RecoverStrip { from: 200.0, to: 500.0, side: Side::Left, width: None, lateral: None, hidden: false };
        assert_eq!(recover_part(&strip, 205.0), RecoverPart::From);
        assert_eq!(recover_part(&strip, 490.0), RecoverPart::To);
        assert_eq!(recover_part(&strip, 350.0), RecoverPart::Body);

        let body = drag_recover(&strip, RecoverPart::Body, 350.0, 400.0, None, 1000.0);
        assert_eq!((body.from, body.to, body.side), (250.0, 550.0, Side::Left));
        let pinned = drag_recover(&strip, RecoverPart::Body, 350.0, 2000.0, None, 1000.0);
        assert_eq!((pinned.from, pinned.to), (700.0, 1000.0), "the body keeps its length at the end");
        let from = drag_recover(&strip, RecoverPart::From, 200.0, 900.0, None, 1000.0);
        assert_eq!((from.from, from.to), (500.0 - MIN_RECOVER, 500.0));
        let to = drag_recover(&strip, RecoverPart::To, 500.0, -50.0, None, 1000.0);
        assert_eq!((to.from, to.to), (200.0, 200.0 + MIN_RECOVER));
    }

    #[test]
    fn a_recover_strip_dragged_across_the_road_moves_anywhere_across() {
        let both = RecoverStrip { from: 200.0, to: 500.0, side: Side::Both, width: None, lateral: None, hidden: false };
        // Along the lap, or a little sideways: two edge lanes stay two edge lanes.
        assert_eq!(recover_lateral(&both, -0.5, -0.45), None);
        // A third of the road sideways: one lane, where the pointer took it.
        assert_eq!(recover_lateral(&both, -0.5, 0.0), Some(0.5));
        let left = RecoverStrip { side: Side::Left, ..both.clone() };
        assert_eq!(recover_lateral(&left, 0.2, 0.21), None, "jitter keeps the edge lane");
        assert!((recover_lateral(&left, 0.2, 0.9).unwrap() - (-0.8 + 0.7)).abs() < 1e-5);
        let custom = RecoverStrip { lateral: Some(0.3), ..both.clone() };
        assert_eq!(recover_lateral(&custom, 0.0, 5.0), Some(1.0), "clamped to the right edge");
        assert!((recover_lateral(&custom, 0.0, -0.3).unwrap()).abs() < 1e-6, "to the centre");

        let moved = drag_recover(&both, RecoverPart::Body, 350.0, 360.0, Some(0.0), 1000.0);
        assert_eq!((moved.from, moved.lateral, moved.side), (210.0, Some(0.0), Side::Both));
        let end = drag_recover(&both, RecoverPart::To, 500.0, 520.0, Some(0.5), 1000.0);
        assert_eq!(end.lateral, None, "an end drag only resizes");
        assert_eq!(drag_recover(&custom, RecoverPart::Body, 350.0, 350.0, None, 1000.0).lateral, Some(0.3));
    }

    #[test]
    fn a_surface_patch_drags_along_and_across() {
        use gx_track::generate::SurfacePatch;
        let patch = SurfacePatch { layer: 4, from: 200.0, to: 320.0, lateral: 0.0, width: 20.0, hidden: false };
        let grab = RoadPosition { distance: 260.0, lateral: 0.1 };
        let moved = drag_patch(&patch, RecoverPart::Body, grab, RoadPosition { distance: 300.0, lateral: 0.6 }, 1000.0);
        assert_eq!((moved.from, moved.to), (240.0, 360.0));
        assert!((moved.lateral - 0.5).abs() < 1e-5, "{moved:?}");
        let end = drag_patch(&patch, RecoverPart::To, RoadPosition { distance: 320.0, lateral: 0.0 }, RoadPosition { distance: 400.0, lateral: 0.9 }, 1000.0);
        assert_eq!((end.from, end.to, end.lateral), (200.0, 400.0, 0.0), "an end drag only resizes");
        let edge = drag_patch(&patch, RecoverPart::Body, grab, RoadPosition { distance: 260.0, lateral: 3.0 }, 1000.0);
        assert_eq!(edge.lateral, 1.0);
    }

    #[test]
    fn an_effect_is_picked_unless_road_covers_it() {
        let c = camera();
        let samples = straight();
        let plate = |y: f32| Tri { v: [[-5.0, y, -300.0], [5.0, y, -300.0], [0.0, y, -310.0]], color: [0; 4], decal: true };
        let groups = vec![(EffectRef::Dash(0), vec![plate(600.6)])];
        let px = c.project([0.0, 600.6, -303.0], SIZE).unwrap().0;
        let (origin, direction) = c.ray(px, SIZE);
        let road = road_hit(origin, direction, &samples).map(|(t, _)| t);
        assert!(road.is_some());
        assert_eq!(effect_under(origin, direction, &groups, road), Some(EffectRef::Dash(0)));
        // A triangle on the same ray 100 units beyond the road: hidden by it.
        let beyond = add(origin, scale(direction, road.unwrap() + 100.0));
        let around = |dx: f32, dz: f32| [beyond[0] + dx, beyond[1], beyond[2] + dz];
        let hidden = vec![(EffectRef::Recover(0), vec![Tri { v: [around(-9.0, 9.0), around(9.0, 9.0), around(0.0, -9.0)], color: [0; 4], decal: true }])];
        assert_eq!(effect_under(origin, direction, &hidden, road), None);
        assert_eq!(effect_under(origin, direction, &hidden, None), Some(EffectRef::Recover(0)));
    }
}
