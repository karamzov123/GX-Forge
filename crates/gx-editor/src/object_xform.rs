//! Track-relative object coordinates, surface/guardrail snapping, drop-shadow
//! stem projection, and multi-object pivot/distribution/mirroring math.

use crate::camera::{V3, add, cross, dot, norm, scale, sub};
use gx_track::generate::RoadSample;

/// Coordinate space for object transforms and the 3D object gizmo.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum TransformSpace {
    #[default]
    World,
    RoadRelative,
}

/// Pivot mode when rotating or scaling multiple selected objects.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum PivotMode {
    #[default]
    SharedCenter,
    Individual,
}

/// Snap target along the nearest road cross-section.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SnapTarget {
    RoadSurface,
    LeftGuardrail,
    RightGuardrail,
    Centerline,
}

/// An object's position and heading expressed relative to the nearest lap-road sample.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RoadCoords {
    /// Distance along the lap centerline.
    pub s: f32,
    /// Lateral offset from centerline (+ right, - left) in world units.
    pub t: f32,
    /// Height above the road surface along road `up`.
    pub h: f32,
    /// Yaw in degrees relative to the road's forward heading.
    pub rel_yaw: f32,
    /// Nearest point on the road surface directly under/above the object.
    pub surface_pos: V3,
    /// Road basis vectors at `s`: `(right, up, forward)`.
    pub basis: [V3; 3],
}

fn road_heading_deg(forward: V3) -> f32 {
    forward[0].atan2(forward[2]).to_degrees()
}

fn wrap_deg(deg: f32) -> f32 {
    (deg + 180.0).rem_euclid(360.0) - 180.0
}

/// Compute `(right, up, forward)` orthonormal basis for `samples[idx]`.
fn sample_basis(samples: &[RoadSample], idx: usize) -> [V3; 3] {
    let n = samples.len();
    let prev = samples[idx.saturating_sub(1)].centre;
    let next = samples[(idx + 1).min(n - 1)].centre;
    let fwd_raw = sub(next, prev);
    let forward = if dot(fwd_raw, fwd_raw) > 1e-8 {
        norm(fwd_raw)
    } else {
        [0.0, 0.0, -1.0]
    };
    let right = norm(samples[idx].right);
    let up_raw = cross(right, forward);
    let up = if dot(up_raw, up_raw) > 1e-8 {
        norm(up_raw)
    } else {
        [0.0, 1.0, 0.0]
    };
    [right, up, forward]
}

/// Find the index of the nearest road sample to `pos` by Euclidean distance.
pub fn nearest_sample_idx(pos: V3, samples: &[RoadSample]) -> Option<usize> {
    samples
        .iter()
        .enumerate()
        .min_by(|(_, a), (_, b)| {
            let da = sub(pos, a.centre);
            let db = sub(pos, b.centre);
            dot(da, da).total_cmp(&dot(db, db))
        })
        .map(|(i, _)| i)
}

/// Convert world `(pos, yaw_deg)` into road-relative `(s, t, h, rel_yaw)`.
pub fn world_to_road(pos: V3, yaw_deg: f32, samples: &[RoadSample]) -> Option<RoadCoords> {
    let idx = nearest_sample_idx(pos, samples)?;
    let sample = &samples[idx];
    let [right, up, forward] = sample_basis(samples, idx);
    let d = sub(pos, sample.centre);
    let t = dot(d, right);
    let h = dot(d, up);
    let surface_pos = add(sample.centre, scale(right, t));
    let heading = road_heading_deg(forward);
    let rel_yaw = wrap_deg(yaw_deg - heading);
    Some(RoadCoords {
        s: sample.distance,
        t,
        h,
        rel_yaw,
        surface_pos,
        basis: [right, up, forward],
    })
}

/// Sample `(centre, right, up, forward)` at along-track distance `s` (wrapping over lap length).
fn frame_at_s(s: f32, samples: &[RoadSample]) -> Option<(V3, [V3; 3])> {
    let last = samples.last()?;
    let lap = last.distance.max(1.0);
    let s = s.rem_euclid(lap);
    let idx = samples.partition_point(|sample| sample.distance < s).min(samples.len() - 1);
    if idx == 0 {
        return Some((samples[0].centre, sample_basis(samples, 0)));
    }
    let a = &samples[idx - 1];
    let b = &samples[idx];
    let span = (b.distance - a.distance).max(1e-5);
    let f = ((s - a.distance) / span).clamp(0.0, 1.0);
    let lerp3 = |u: V3, v: V3| [u[0] + (v[0] - u[0]) * f, u[1] + (v[1] - u[1]) * f, u[2] + (v[2] - u[2]) * f];
    let centre = lerp3(a.centre, b.centre);
    let ba = sample_basis(samples, idx - 1);
    let bb = sample_basis(samples, idx);
    let right = norm(lerp3(ba[0], bb[0]));
    let forward = norm(lerp3(ba[2], bb[2]));
    let up = norm(cross(right, forward));
    Some((centre, [right, up, forward]))
}

/// Convert road-relative `(s, t, h, rel_yaw)` back to world `(pos, yaw_deg)`.
pub fn road_to_world(s: f32, t: f32, h: f32, rel_yaw: f32, samples: &[RoadSample]) -> Option<(V3, f32)> {
    let (centre, [right, up, forward]) = frame_at_s(s, samples)?;
    let pos = add(centre, add(scale(right, t), scale(up, h)));
    let yaw = wrap_deg(road_heading_deg(forward) + rel_yaw);
    Some((pos, yaw))
}

/// Snap an object at `pos` onto the nearest road surface, guardrail, or centerline.
/// Returns `(snapped_pos, road_aligned_yaw_deg)`.
pub fn snap_to_surface(
    pos: V3,
    samples: &[RoadSample],
    target: SnapTarget,
) -> Option<(V3, f32)> {
    let idx = nearest_sample_idx(pos, samples)?;
    let sample = &samples[idx];
    let [right, _, forward] = sample_basis(samples, idx);
    let d = sub(pos, sample.centre);
    let hw = sample.half_width.max(10.0);
    let t = match target {
        SnapTarget::RoadSurface => dot(d, right).clamp(-hw, hw),
        SnapTarget::LeftGuardrail => -hw,
        SnapTarget::RightGuardrail => hw,
        SnapTarget::Centerline => 0.0,
    };
    let snapped = add(sample.centre, scale(right, t));
    let yaw = wrap_deg(road_heading_deg(forward));
    Some((snapped, yaw))
}

/// Mirror `(pos, yaw)` across the nearest road centerline (`t -> -t`, `rel_yaw -> -rel_yaw`).
pub fn mirror_across_road(pos: V3, yaw_deg: f32, samples: &[RoadSample]) -> Option<(V3, f32)> {
    let rc = world_to_road(pos, yaw_deg, samples)?;
    road_to_world(rc.s, -rc.t, rc.h, -rc.rel_yaw, samples)
}

/// Compute the shared centroid of `positions`.
pub fn shared_pivot(positions: &[V3]) -> Option<V3> {
    if positions.is_empty() {
        return None;
    }
    let n = positions.len() as f32;
    let sum = positions.iter().fold([0.0f32; 3], |acc, p| [acc[0] + p[0], acc[1] + p[1], acc[2] + p[2]]);
    Some([sum[0] / n, sum[1] / n, sum[2] / n])
}

/// Rotate `positions` and `yaws` by `delta_deg` around `pivot` (or individually).
pub fn rotate_around_pivot(
    positions: &[V3],
    yaws: &[f32],
    pivot: V3,
    delta_deg: f32,
    mode: PivotMode,
) -> Vec<(V3, f32)> {
    let rad = delta_deg.to_radians();
    let (s, c) = (rad.sin(), rad.cos());
    positions
        .iter()
        .zip(yaws.iter())
        .map(|(&p, &yaw)| {
            let new_yaw = wrap_deg(yaw + delta_deg);
            let new_pos = match mode {
                PivotMode::Individual => p,
                PivotMode::SharedCenter => {
                    let dx = p[0] - pivot[0];
                    let dz = p[2] - pivot[2];
                    [pivot[0] + dx * c + dz * s, p[1], pivot[2] - dx * s + dz * c]
                }
            };
            (new_pos, new_yaw)
        })
        .collect()
}

/// Scale `positions` and `scales` by `factor` around `pivot` (or individually).
pub fn scale_around_pivot(
    positions: &[V3],
    scales: &[f32],
    pivot: V3,
    factor: f32,
    mode: PivotMode,
) -> Vec<(V3, f32)> {
    let factor = factor.clamp(0.01, 100.0);
    positions
        .iter()
        .zip(scales.iter())
        .map(|(&p, &sc)| {
            let new_scale = (sc * factor).clamp(0.01, 1000.0);
            let new_pos = match mode {
                PivotMode::Individual => p,
                PivotMode::SharedCenter => [
                    pivot[0] + (p[0] - pivot[0]) * factor,
                    pivot[1] + (p[1] - pivot[1]) * factor,
                    pivot[2] + (p[2] - pivot[2]) * factor,
                ],
            };
            (new_pos, new_scale)
        })
        .collect()
}

/// Distribute 3+ objects evenly along the line from the first to the last object.
pub fn distribute_evenly(positions: &[V3]) -> Vec<V3> {
    if positions.len() < 3 {
        return positions.to_vec();
    }
    let first = positions[0];
    let last = *positions.last().unwrap();
    let steps = (positions.len() - 1) as f32;
    (0..positions.len())
        .map(|i| {
            let f = i as f32 / steps;
            [
                first[0] + (last[0] - first[0]) * f,
                first[1] + (last[1] - first[1]) * f,
                first[2] + (last[2] - first[2]) * f,
            ]
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn straight_samples() -> Vec<RoadSample> {
        (0..=10)
            .map(|i| RoadSample {
                distance: i as f32 * 100.0,
                centre: [0.0, 10.0, -(i as f32) * 100.0],
                right: [1.0, 0.0, 0.0],
                half_width: 40.0,
                rim: Vec::new(),
            })
            .collect()
    }

    #[test]
    fn road_relative_round_trip_and_mirror() {
        let samples = straight_samples();
        let rc = world_to_road([25.0, 18.0, -300.0], 195.0, &samples).unwrap();
        assert!((rc.s - 300.0).abs() < 1e-3);
        assert!((rc.t - 25.0).abs() < 1e-3);
        assert!((rc.h - 8.0).abs() < 1e-3);
        let (pos, yaw) = road_to_world(rc.s, rc.t, rc.h, rc.rel_yaw, &samples).unwrap();
        assert!((pos[0] - 25.0).abs() < 1e-3 && (pos[1] - 18.0).abs() < 1e-3 && (pos[2] + 300.0).abs() < 1e-3);
        assert!((wrap_deg(yaw - 195.0)).abs() < 1e-3);

        let (mpos, _) = mirror_across_road([25.0, 18.0, -300.0], 195.0, &samples).unwrap();
        assert!((mpos[0] + 25.0).abs() < 1e-3 && (mpos[1] - 18.0).abs() < 1e-3);
    }

    #[test]
    fn snap_to_guardrails_and_distribute() {
        let samples = straight_samples();
        let (left, _) = snap_to_surface([12.0, 50.0, -200.0], &samples, SnapTarget::LeftGuardrail).unwrap();
        assert!((left[0] + 40.0).abs() < 1e-3 && (left[1] - 10.0).abs() < 1e-3);
        let (right, _) = snap_to_surface([-12.0, 50.0, -200.0], &samples, SnapTarget::RightGuardrail).unwrap();
        assert!((right[0] - 40.0).abs() < 1e-3 && (right[1] - 10.0).abs() < 1e-3);

        let dist = distribute_evenly(&[[0.0, 0.0, 0.0], [10.0, 5.0, 0.0], [100.0, 0.0, 0.0]]);
        assert!((dist[1][0] - 50.0).abs() < 1e-3 && dist[1][1].abs() < 1e-3);
    }
}
