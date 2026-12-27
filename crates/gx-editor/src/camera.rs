//! An orbit camera for the track view: perspective projection to screen
//! pixels and pixel rays back into the world. Pure math, no egui.

pub type V3 = [f32; 3];

pub fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
pub fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
pub fn scale(a: V3, s: f32) -> V3 {
    [a[0] * s, a[1] * s, a[2] * s]
}
pub fn dot(a: V3, b: V3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
pub fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
pub fn norm_len(a: V3) -> f32 {
    dot(a, a).sqrt()
}
pub fn norm(a: V3) -> V3 {
    scale(a, 1.0 / norm_len(a).max(1e-9))
}

/// Nearest depth drawn.
const NEAR: f32 = 1.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera {
    pub target: V3,
    /// Radians about +y; 0 looks toward −z from +z.
    pub yaw: f32,
    /// Radians above the horizon, within ±1.55.
    pub pitch: f32,
    pub distance: f32,
    /// Vertical field of view in radians.
    pub fov_y: f32,
}

impl Camera {
    /// A camera looking down at the box `min..max` from the south-east.
    pub fn framing(min: V3, max: V3) -> Camera {
        let centre = scale(add(min, max), 0.5);
        let radius = norm_len(sub(max, min)) * 0.5;
        Camera { target: centre, yaw: 0.6, pitch: 0.6, distance: (radius * 2.2).max(50.0), fov_y: 0.8 }
    }

    /// A camera at `eye` looking at `target`.
    pub fn looking(eye: V3, target: V3, fov_y: f32) -> Camera {
        let offset = sub(eye, target);
        let distance = norm_len(offset).max(1.0);
        let pitch = (offset[1] / distance).clamp(-1.0, 1.0).asin().clamp(-1.55, 1.55);
        let yaw = offset[0].atan2(offset[2]);
        Camera { target, yaw, pitch, distance, fov_y }
    }

    pub fn eye(&self) -> V3 {
        let (sy, cy) = self.yaw.sin_cos();
        let (sp, cp) = self.pitch.sin_cos();
        add(self.target, scale([cp * sy, sp, cp * cy], self.distance))
    }

    /// Unit forward, right and up vectors.
    pub fn basis(&self) -> (V3, V3, V3) {
        let forward = norm(sub(self.target, self.eye()));
        let right = norm(cross(forward, [0.0, 1.0, 0.0]));
        (forward, right, cross(right, forward))
    }

    /// Pixel (from the view's top-left) and depth of `point`, or `None` when
    /// it is behind the near plane.
    pub fn project(&self, point: V3, size: [f32; 2]) -> Option<([f32; 2], f32)> {
        let (forward, right, up) = self.basis();
        let d = sub(point, self.eye());
        let depth = dot(d, forward);
        if depth < NEAR {
            return None;
        }
        let t = (self.fov_y / 2.0).tan() * depth;
        let half = size[1] / 2.0;
        Some(([size[0] / 2.0 + dot(d, right) / t * half, size[1] / 2.0 - dot(d, up) / t * half], depth))
    }

    /// World ray (eye, unit direction) through `pixel`.
    pub fn ray(&self, pixel: [f32; 2], size: [f32; 2]) -> (V3, V3) {
        let (forward, right, up) = self.basis();
        let half = size[1] / 2.0;
        let t = (self.fov_y / 2.0).tan();
        let x = (pixel[0] - size[0] / 2.0) / half * t;
        let y = (size[1] / 2.0 - pixel[1]) / half * t;
        (self.eye(), norm(add(forward, add(scale(right, x), scale(up, y)))))
    }

    /// World units one screen pixel spans at `depth` in a view `height`
    /// pixels tall (how far a lift drag moves per pixel).
    pub fn per_pixel(&self, depth: f32, height: f32) -> f32 {
        2.0 * (self.fov_y / 2.0).tan() * depth / height.max(1.0)
    }

    pub fn orbit(&mut self, dx: f32, dy: f32) {
        self.yaw -= dx * 0.01;
        self.pitch = (self.pitch + dy * 0.01).clamp(-1.55, 1.55);
    }

    /// Move the target with the view plane so the scene follows the mouse.
    pub fn pan(&mut self, dx: f32, dy: f32, size: [f32; 2]) {
        let (_, right, up) = self.basis();
        let per_pixel = self.per_pixel(self.distance, size[1]);
        self.target = add(self.target, add(scale(right, -dx * per_pixel), scale(up, dy * per_pixel)));
    }

    pub fn zoom(&mut self, factor: f32) {
        self.distance = (self.distance * factor).clamp(10.0, 100_000.0);
    }

    /// Free look: turn the view about the eye (the eye stays put) by the
    /// mouse motion `dx`, `dy` in pixels; dragging right turns right,
    /// dragging up looks up.
    pub fn look(&mut self, dx: f32, dy: f32) {
        let eye = self.eye();
        self.yaw -= dx * 0.005;
        self.pitch = (self.pitch + dy * 0.005).clamp(-1.55, 1.55);
        let (sy, cy) = self.yaw.sin_cos();
        let (sp, cp) = self.pitch.sin_cos();
        self.target = sub(eye, scale([cp * sy, sp, cp * cy], self.distance));
    }

    /// Free flight like a game camera: `forward` along the view (pitch
    /// included), `right` across it, `up` along world y, in world units.
    pub fn fly_view(&mut self, forward: f32, right: f32, up: f32) {
        let (ahead, side, _) = self.basis();
        self.target = add(self.target, add(add(scale(ahead, forward), scale(side, right)), [0.0, up, 0.0]));
    }

    /// Orbit `centre`: the target moves there, then the eye circles it by
    /// `yaw` and `pitch` radians and moves in by `zoom` (< 1 is closer).
    pub fn orbit_about(&mut self, centre: V3, yaw: f32, pitch: f32, zoom: f32) {
        self.target = centre;
        self.yaw += yaw;
        self.pitch = (self.pitch + pitch).clamp(-1.55, 1.55);
        self.zoom(zoom);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn camera() -> Camera {
        Camera { target: [0.0, 600.0, 0.0], yaw: 0.6, pitch: 0.5, distance: 2000.0, fov_y: 0.8 }
    }

    #[test]
    fn target_projects_to_the_centre() {
        let (pixel, depth) = camera().project([0.0, 600.0, 0.0], [800.0, 600.0]).unwrap();
        assert!((pixel[0] - 400.0).abs() < 1e-3 && (pixel[1] - 300.0).abs() < 1e-3);
        assert!((depth - 2000.0).abs() < 1e-2);
    }

    #[test]
    fn ray_through_a_projected_point_hits_it() {
        let c = camera();
        let size = [800.0, 600.0];
        let point = [150.0, 640.0, -300.0];
        let (pixel, depth) = c.project(point, size).unwrap();
        let (origin, direction) = c.ray(pixel, size);
        let along = dot(sub(point, origin), direction);
        let closest = add(origin, scale(direction, along));
        assert!(norm_len(sub(closest, point)) < 1e-2 * depth);
    }

    #[test]
    fn points_behind_are_not_projected() {
        let c = camera();
        let behind = add(c.eye(), scale(c.basis().0, -10.0));
        assert!(c.project(behind, [800.0, 600.0]).is_none());
    }

    #[test]
    fn free_look_turns_about_the_eye_and_flies_along_the_view() {
        let mut c = camera();
        let eye = c.eye();
        let (forward, right, _) = c.basis();
        c.look(40.0, 0.0);
        assert!(norm_len(sub(c.eye(), eye)) < 1e-2, "the eye stays put");
        assert!(dot(c.basis().0, right) > 0.0, "dragging right turns right");
        let mut up = camera();
        up.look(0.0, -40.0);
        assert!(up.basis().0[1] > forward[1], "dragging up looks up");
        let mut f = camera();
        f.fly_view(100.0, 0.0, 0.0);
        assert!((dot(sub(f.eye(), eye), forward) - 100.0).abs() < 1e-2, "W follows the view, pitch included");
    }

    #[test]
    fn looking_puts_the_eye_where_asked() {
        let (eye, target) = ([100.0, 50.0, 300.0], [0.0, 0.0, 0.0]);
        let c = Camera::looking(eye, target, 0.8);
        assert!(norm_len(sub(c.eye(), eye)) < 1e-2, "{:?}", c.eye());
        assert_eq!(c.target, target);
    }

    #[test]
    fn orbiting_a_point_keeps_it_centred() {
        let mut c = camera();
        let node = [500.0, 620.0, -200.0];
        c.orbit_about(node, 0.3, 0.1, 0.5);
        assert_eq!(c.target, node);
        assert!((c.distance - 1000.0).abs() < 1e-3);
        let (pixel, _) = c.project(node, [800.0, 600.0]).unwrap();
        assert!((pixel[0] - 400.0).abs() < 1e-2 && (pixel[1] - 300.0).abs() < 1e-2);
        c.orbit_about(node, 0.0, 10.0, 1.0);
        assert!(c.pitch <= 1.55);
    }

    #[test]
    fn controls_stay_in_range() {
        let mut c = camera();
        c.orbit(0.0, 10_000.0);
        assert!(c.pitch <= 1.55);
        c.zoom(1e-9);
        assert!(c.distance >= 10.0);
        let before = c.target;
        c.pan(100.0, 0.0, [800.0, 600.0]);
        assert_ne!(c.target, before);
        let f = Camera::framing([-100.0, 590.0, -1300.0], [1100.0, 730.0, 900.0]);
        assert!(f.project([1100.0, 730.0, 900.0], [800.0, 600.0]).is_some());
    }
}
