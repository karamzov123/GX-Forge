//! Move and bank handles for the selected control point: x/y/z arrows and a
//! ring about the road's forward axis. Pure screen-space math.

use crate::camera::{Camera, V3, add, cross, norm, norm_len, scale, sub};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Handle {
    /// 0 = x (or right), 1 = y (or up), 2 = z (or forward).
    Axis(usize),
    /// Two-axis translation plane square (e.g. (0, 2) = XZ ground plane).
    Plane(usize, usize),
    /// Rotate / bank ring (horizontal yaw ring on object gizmos).
    Bank,
    /// Vertical pitch rotation ring (tilts objects up/down).
    Pitch,
    /// Uniform scale handle.
    Scale,
}

const ARROW_PIXELS: f32 = 80.0;
const HIT_PIXELS: f32 = 8.0;

#[derive(Clone, Debug)]
pub struct Gizmo {
    pub origin: V3,
    /// Unit forward of the road at the point (the bank/rotate axis).
    pub forward: V3,
    /// Unit basis vectors for the 3 translation arrows (default: world X, Y, Z).
    pub axes: [V3; 3],
    /// World length of an arrow.
    pub length: f32,
    /// The ring's radius, in arrows (0.7: inside the arrows' reach).
    pub ring: f32,
    /// Whether XY/XZ/YZ plane handles and the uniform Scale handle are active (object gizmo).
    pub object_handles: bool,
}

fn segment_distance(p: [f32; 2], a: [f32; 2], b: [f32; 2]) -> f32 {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let len2 = dx * dx + dy * dy;
    let t = if len2 > 0.0 { (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / len2).clamp(0.0, 1.0) } else { 0.0 };
    ((p[0] - a[0] - t * dx).powi(2) + (p[1] - a[1] - t * dy).powi(2)).sqrt()
}

impl Gizmo {
    /// A gizmo whose arrows are about 80 pixels long, or `None` if `origin`
    /// is behind the camera.
    pub fn new(camera: &Camera, origin: V3, forward: V3, size: [f32; 2]) -> Option<Gizmo> {
        Self::with_axes(camera, origin, forward, [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]], size)
    }

    /// Like [`Self::new`], using custom orthogonal basis `axes` (e.g. road-relative right/up/forward).
    pub fn with_axes(camera: &Camera, origin: V3, forward: V3, axes: [V3; 3], size: [f32; 2]) -> Option<Gizmo> {
        let (_, depth) = camera.project(origin, size)?;
        let world_per_pixel = camera.per_pixel(depth, size[1]);
        Some(Gizmo {
            origin,
            forward: norm(forward),
            axes: [norm(axes[0]), norm(axes[1]), norm(axes[2])],
            length: ARROW_PIXELS * world_per_pixel,
            ring: 0.7,
            object_handles: false,
        })
    }

    pub fn with_object_handles(mut self) -> Self {
        self.object_handles = true;
        self.ring = 1.15;
        self
    }

    pub fn axis_dir(&self, axis: usize) -> V3 {
        self.axes[axis.min(2)]
    }

    pub fn axis_end(&self, axis: usize) -> V3 {
        add(self.origin, scale(self.axis_dir(axis), self.length))
    }

    /// World-space 4 corners of the translation plane square between `a` and `b`.
    pub fn plane_quad(&self, a: usize, b: usize) -> [V3; 4] {
        let (f0, f1) = (0.24 * self.length, 0.48 * self.length);
        let da = self.axis_dir(a);
        let db = self.axis_dir(b);
        [
            add(self.origin, add(scale(da, f0), scale(db, f0))),
            add(self.origin, add(scale(da, f1), scale(db, f0))),
            add(self.origin, add(scale(da, f1), scale(db, f1))),
            add(self.origin, add(scale(da, f0), scale(db, f1))),
        ]
    }

    /// World-space center of the uniform scale handle.
    pub fn scale_handle_pos(&self) -> V3 {
        add(
            self.origin,
            scale(norm(add(add(self.axes[0], self.axes[1]), self.axes[2])), 0.82 * self.length),
        )
    }

    /// Points on the ring (radius `ring` arrows, about `forward`).
    pub fn ring_points(&self, count: usize) -> Vec<V3> {
        let helper = if self.forward[1].abs() < 0.9 { [0.0, 1.0, 0.0] } else { [1.0, 0.0, 0.0] };
        let u = norm(cross(self.forward, helper));
        let v = cross(self.forward, u);
        let radius = self.ring * self.length;
        (0..count)
            .map(|k| {
                let a = std::f32::consts::TAU * k as f32 / count as f32;
                add(self.origin, add(scale(u, radius * a.cos()), scale(v, radius * a.sin())))
            })
            .collect()
    }

    /// Points on the vertical pitch ring (standing upright about `axes[0]`, the local right axis).
    pub fn pitch_ring_points(&self, count: usize) -> Vec<V3> {
        let axis = self.axis_dir(0);
        let u = self.axis_dir(1);
        let v = norm(cross(axis, u));
        let radius = self.ring * self.length;
        (0..count)
            .map(|k| {
                let a = std::f32::consts::TAU * k as f32 / count as f32;
                add(self.origin, add(scale(u, radius * a.cos()), scale(v, radius * a.sin())))
            })
            .collect()
    }

    pub fn hit(&self, camera: &Camera, size: [f32; 2], mouse: [f32; 2]) -> Option<Handle> {
        let project = |p: V3| camera.project(p, size).map(|(pixel, _)| pixel);
        if self.object_handles {
            if let Some(sp) = project(self.scale_handle_pos())
                && (mouse[0] - sp[0]).hypot(mouse[1] - sp[1]) < HIT_PIXELS + 3.0 {
                    return Some(Handle::Scale);
                }
            for (a, b) in [(0, 2), (0, 1), (1, 2)] {
                let q = self.plane_quad(a, b);
                let center = [
                    (q[0][0] + q[1][0] + q[2][0] + q[3][0]) * 0.25,
                    (q[0][1] + q[1][1] + q[2][1] + q[3][1]) * 0.25,
                    (q[0][2] + q[1][2] + q[2][2] + q[3][2]) * 0.25,
                ];
                if let Some(cp) = project(center)
                    && (mouse[0] - cp[0]).hypot(mouse[1] - cp[1]) < HIT_PIXELS + 2.0 {
                        return Some(Handle::Plane(a, b));
                    }
            }
        }
        let ring_hit = if self.object_handles { HIT_PIXELS + 3.0 } else { HIT_PIXELS };
        if self.object_handles {
            let pring: Vec<[f32; 2]> = self.pitch_ring_points(48).into_iter().filter_map(project).collect();
            let pclosed = pring.iter().zip(pring.iter().cycle().skip(1));
            if pclosed.clone().any(|(a, b)| segment_distance(mouse, *a, *b) < ring_hit) {
                return Some(Handle::Pitch);
            }
        }
        let ring: Vec<[f32; 2]> = self.ring_points(48).into_iter().filter_map(project).collect();
        let closed = ring.iter().zip(ring.iter().cycle().skip(1));
        if closed.clone().any(|(a, b)| segment_distance(mouse, *a, *b) < ring_hit) {
            return Some(Handle::Bank);
        }
        let origin = project(self.origin)?;
        (0..3)
            .filter_map(|axis| {
                let start = if self.object_handles {
                    project(add(self.origin, scale(self.axis_dir(axis), 0.18 * self.length)))?
                } else {
                    origin
                };
                project(self.axis_end(axis)).map(|end| (axis, segment_distance(mouse, start, end)))
            })
            .filter(|&(_, d)| d < HIT_PIXELS)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(axis, _)| Handle::Axis(axis))
    }

    /// World distance along `axis` for a mouse drag `from` → `to`: the drag is
    /// projected on the arrow's screen direction.
    pub fn axis_delta(&self, camera: &Camera, size: [f32; 2], axis: usize, from: [f32; 2], to: [f32; 2]) -> f32 {
        let (Some((a, _)), Some((b, _))) = (camera.project(self.origin, size), camera.project(self.axis_end(axis), size)) else {
            return 0.0;
        };
        let screen = [b[0] - a[0], b[1] - a[1]];
        let len2 = screen[0] * screen[0] + screen[1] * screen[1];
        if len2 < 4.0 {
            return 0.0; // arrow points at the camera: not draggable from this view
        }
        let mouse = [to[0] - from[0], to[1] - from[1]];
        (mouse[0] * screen[0] + mouse[1] * screen[1]) / len2 * self.length
    }

    /// World displacement along `axis` for a mouse drag `from` → `to`.
    pub fn axis_world_delta(&self, camera: &Camera, size: [f32; 2], axis: usize, from: [f32; 2], to: [f32; 2]) -> V3 {
        let d = self.axis_delta(camera, size, axis, from, to);
        scale(self.axis_dir(axis), d)
    }

    /// World displacement in the plane spanned by `axes[a]` and `axes[b]`.
    pub fn plane_world_delta(&self, camera: &Camera, size: [f32; 2], a: usize, b: usize, from: [f32; 2], to: [f32; 2]) -> V3 {
        let da = self.axis_world_delta(camera, size, a, from, to);
        let db = self.axis_world_delta(camera, size, b, from, to);
        add(da, db)
    }

    /// Degrees swept around the gizmo's screen centre, counter-clockwise on
    /// screen positive.
    pub fn bank_delta(&self, camera: &Camera, size: [f32; 2], from: [f32; 2], to: [f32; 2]) -> f32 {
        let Some((c, _)) = camera.project(self.origin, size) else { return 0.0 };
        let angle = |p: [f32; 2]| (-(p[1] - c[1])).atan2(p[0] - c[0]);
        let delta = (angle(to) - angle(from)).to_degrees();
        (delta + 180.0).rem_euclid(360.0) - 180.0
    }

    /// Degrees rotated around the vertical (+Y) axis for a mouse drag `from` → `to`.
    /// Uses 3D ray intersection with the horizontal plane `y = origin[1]` when not
    /// viewing edge-on, and falls back smoothly to horizontal mouse motion otherwise.
    pub fn yaw_delta(&self, camera: &Camera, size: [f32; 2], from: [f32; 2], to: [f32; 2]) -> f32 {
        let hit_xz = |p: [f32; 2]| -> Option<[f32; 2]> {
            let (orig, dir) = camera.ray(p, size);
            if dir[1].abs() < 0.12 {
                return None;
            }
            let t = (self.origin[1] - orig[1]) / dir[1];
            if !t.is_finite() || t <= 0.0 {
                return None;
            }
            let x = orig[0] + dir[0] * t - self.origin[0];
            let z = orig[2] + dir[2] * t - self.origin[2];
            if x * x + z * z < 1e-4 {
                return None;
            }
            Some([x, z])
        };
        if let (Some(a), Some(b)) = (hit_xz(from), hit_xz(to)) {
            let ang = |v: [f32; 2]| (-v[1]).atan2(v[0]);
            let delta = (ang(b) - ang(a)).to_degrees();
            return (delta + 180.0).rem_euclid(360.0) - 180.0;
        }
        (to[0] - from[0]) * 0.6
    }

    /// Degrees tilted vertically (pitch about `axes[0]`) for a mouse drag `from` → `to`.
    /// Uses 3D ray intersection with the vertical ring plane when not viewing edge-on,
    /// and falls back smoothly to vertical mouse motion otherwise.
    pub fn pitch_delta(&self, camera: &Camera, size: [f32; 2], from: [f32; 2], to: [f32; 2]) -> f32 {
        use crate::camera::dot;
        let axis = self.axis_dir(0);
        let u = self.axis_dir(1);
        let v = norm(cross(axis, u));
        let hit_plane = |p: [f32; 2]| -> Option<[f32; 2]> {
            let (orig, dir) = camera.ray(p, size);
            let denom = dot(dir, axis);
            if denom.abs() < 0.14 {
                return None;
            }
            let t = dot(sub(self.origin, orig), axis) / denom;
            if !t.is_finite() || t <= 0.0 {
                return None;
            }
            let hit = add(orig, scale(dir, t));
            let rel = sub(hit, self.origin);
            let cu = dot(rel, u);
            let cv = dot(rel, v);
            if cu * cu + cv * cv < 1e-4 {
                return None;
            }
            Some([cu, cv])
        };
        if let (Some(a), Some(b)) = (hit_plane(from), hit_plane(to)) {
            let ang = |w: [f32; 2]| w[1].atan2(w[0]);
            let delta = (ang(b) - ang(a)).to_degrees();
            return (delta + 180.0).rem_euclid(360.0) - 180.0;
        }
        (from[1] - to[1]) * 0.6
    }
}

/// An arrow drag, measured against the gizmo as it was when the drag began
/// (rebuilding it at the moving point would feed its size back into the
/// delta).
#[derive(Clone, Debug)]
pub struct AxisDrag {
    gizmo: Gizmo,
    axis: usize,
    start: [f32; 2],
}

impl AxisDrag {
    pub fn start(camera: &Camera, size: [f32; 2], origin: V3, forward: V3, axis: usize, start: [f32; 2]) -> Option<AxisDrag> {
        Gizmo::new(camera, origin, forward, size).map(|gizmo| AxisDrag { gizmo, axis: axis.min(2), start })
    }

    pub fn axis(&self) -> usize {
        self.axis
    }

    /// Where the point goes for the mouse at `now`.
    pub fn target(&self, camera: &Camera, size: [f32; 2], now: [f32; 2]) -> V3 {
        let mut target = self.gizmo.origin;
        target[self.axis] += self.gizmo.axis_delta(camera, size, self.axis, self.start, now);
        target
    }
}

/// Unit horizontal forward of a closed layout at point `index`, from its
/// neighbours.
pub fn point_forward(points: &[V3], index: usize) -> V3 {
    let n = points.len();
    let (prev, next) = (points[(index + n - 1) % n], points[(index + 1) % n]);
    let d = sub(next, prev);
    let flat = [d[0], 0.0, d[2]];
    if norm_len(flat) < 1e-6 { [0.0, 0.0, -1.0] } else { norm(flat) }
}


#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: [f32; 2] = [800.0, 600.0];

    fn setup() -> (Camera, Gizmo) {
        let camera = Camera { target: [0.0, 600.0, 0.0], yaw: 0.0, pitch: 0.4, distance: 1500.0, fov_y: 0.8 };
        let gizmo = Gizmo::new(&camera, [0.0, 600.0, 0.0], [0.0, 0.0, -1.0], SIZE).unwrap();
        (camera, gizmo)
    }

    fn pixel(camera: &Camera, p: V3) -> [f32; 2] {
        camera.project(p, SIZE).unwrap().0
    }

    #[test]
    fn gizmo_is_about_80_pixels() {
        let (camera, gizmo) = setup();
        let a = pixel(&camera, gizmo.origin);
        let b = pixel(&camera, gizmo.axis_end(1));
        let len = ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt();
        assert!((60.0..100.0).contains(&len), "{len}");
    }

    #[test]
    fn hits_axes_and_ring_with_ring_first() {
        let (camera, gizmo) = setup();
        let x_end = pixel(&camera, gizmo.axis_end(0));
        let origin = pixel(&camera, gizmo.origin);
        let mid_x = [(x_end[0] + origin[0]) / 2.0, (x_end[1] + origin[1]) / 2.0];
        assert_eq!(gizmo.hit(&camera, SIZE, mid_x), Some(Handle::Axis(0)));
        let y_tip = pixel(&camera, gizmo.axis_end(1));
        assert_eq!(gizmo.hit(&camera, SIZE, y_tip), Some(Handle::Axis(1)));
        let ring = pixel(&camera, gizmo.ring_points(32)[8]);
        assert_eq!(gizmo.hit(&camera, SIZE, ring), Some(Handle::Bank));
        assert_eq!(gizmo.hit(&camera, SIZE, [5.0, 5.0]), None);
    }

    #[test]
    fn dragging_along_an_axis_moves_that_far_in_the_world() {
        let (camera, gizmo) = setup();
        let from = pixel(&camera, gizmo.origin);
        let to = pixel(&camera, add(gizmo.origin, [0.0, 25.0, 0.0]));
        let delta = gizmo.axis_delta(&camera, SIZE, 1, from, to);
        assert!((delta - 25.0).abs() < 1.0, "{delta}");
        assert!(gizmo.axis_delta(&camera, SIZE, 0, from, to).abs() < 1.0);
    }

    #[test]
    fn bank_follows_the_swept_angle() {
        let (camera, gizmo) = setup();
        let c = pixel(&camera, gizmo.origin);
        let right = [c[0] + 50.0, c[1]];
        let above = [c[0], c[1] - 50.0];
        assert!((gizmo.bank_delta(&camera, SIZE, right, above) - 90.0).abs() < 1e-3);
        assert!((gizmo.bank_delta(&camera, SIZE, above, right) + 90.0).abs() < 1e-3);
    }

    #[test]
    fn a_drag_uses_the_gizmo_captured_at_its_start() {
        // Dragging the z arrow away from the camera: if the gizmo were
        // rebuilt at the moved point each frame, its growing length would
        // feed back into the delta and the point would run away.
        let camera = Camera { target: [0.0, 600.0, 0.0], yaw: 0.0, pitch: 0.25, distance: 1500.0, fov_y: 0.8 };
        let origin = [0.0, 600.0, 0.0];
        let drag = AxisDrag::start(&camera, SIZE, origin, [0.0, 0.0, -1.0], 2, [400.0, 300.0]).unwrap();
        let now = [400.0, 250.0];
        let first = drag.target(&camera, SIZE, now);
        for _ in 0..20 {
            assert_eq!(drag.target(&camera, SIZE, now), first);
        }
        let frozen = Gizmo::new(&camera, origin, [0.0, 0.0, -1.0], SIZE).unwrap();
        let expected = frozen.axis_delta(&camera, SIZE, 2, [400.0, 300.0], now);
        assert!((first[2] - expected).abs() < 1e-3, "{first:?} vs {expected}");
    }

    #[test]
    fn yaw_delta_rotates_around_vertical_axis_from_any_view() {
        // Angled 3D camera viewing the horizontal XZ ring around vertical +Y.
        let camera = Camera { target: [0.0, 400.0, 0.0], yaw: 0.0, pitch: 0.45, distance: 1200.0, fov_y: 0.8 };
        let gizmo = Gizmo::new(&camera, [0.0, 400.0, 0.0], [0.0, 1.0, 0.0], SIZE)
            .unwrap()
            .with_object_handles();
        let from = pixel(&camera, [100.0, 400.0, 0.0]);
        let to = pixel(&camera, [0.0, 400.0, -100.0]);
        let deg = gizmo.yaw_delta(&camera, SIZE, from, to);
        assert!((deg - 90.0).abs() < 1.0, "expected +90° about +Y, got {deg}");

        // Eye-level camera (nearly edge-on to XZ plane): falls back smoothly to horizontal drag.
        let flat_cam = Camera { target: [0.0, 400.0, 0.0], yaw: 0.0, pitch: 0.01, distance: 1200.0, fov_y: 0.8 };
        let flat_gizmo = Gizmo::new(&flat_cam, [0.0, 400.0, 0.0], [0.0, 1.0, 0.0], SIZE)
            .unwrap()
            .with_object_handles();
        let flat_deg = flat_gizmo.yaw_delta(&flat_cam, SIZE, [400.0, 300.0], [450.0, 300.0]);
        assert!(flat_deg > 20.0, "expected positive yaw on edge-on horizontal drag, got {flat_deg}");
    }

    #[test]
    fn point_forward_follows_neighbours() {
        let points = [[0.0, 600.0, 0.0], [0.0, 600.0, -700.0], [400.0, 600.0, 0.0]];
        let f = point_forward(&points, 0);
        assert!(f[2] < -0.5 && f[1] == 0.0);
    }
}
