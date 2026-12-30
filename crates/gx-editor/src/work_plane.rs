//! The work plane: the flat that the grid lies on and that point, road and
//! object drags (and new points) keep to. It is the floor (x, z) until it
//! is shifted (Ctrl+arrows): then it stands up as a wall (x, y or z, y) and
//! the camera swings round to face it. Pure math, no egui.

use crate::camera::{Camera, V3};
use std::f32::consts::{FRAC_PI_2, PI};

/// Which world plane the work plane is (it lies through a point: the
/// selection, else where it was when it was shifted).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Plane {
    /// x and z move, y stays (the ground).
    #[default]
    Floor,
    /// A wall facing ±z: x and y move, z stays.
    WallZ,
    /// A wall facing ±x: z and y move, x stays.
    WallX,
}

impl Plane {
    pub const ALL: [Plane; 3] = [Plane::Floor, Plane::WallZ, Plane::WallX];

    /// The axis that stays put on the plane.
    pub fn normal(self) -> usize {
        match self {
            Plane::Floor => 1,
            Plane::WallZ => 2,
            Plane::WallX => 0,
        }
    }

    /// The two axes that move on the plane (the across one first).
    pub fn axes(self) -> [usize; 2] {
        match self {
            Plane::Floor => [0, 2],
            Plane::WallZ => [0, 1],
            Plane::WallX => [2, 1],
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Plane::Floor => "floor (x, z)",
            Plane::WallZ => "wall (x, y)",
            Plane::WallX => "wall (z, y)",
        }
    }

    /// `p` with its two on-plane coordinates rounded to `grid`.
    pub fn snap(self, mut p: V3, grid: Option<f32>) -> V3 {
        for a in self.axes() {
            p[a] = crate::pick::snap_to(p[a], grid);
        }
        p
    }
}

/// "x", "y" or "z".
pub fn axis_name(axis: usize) -> &'static str {
    ["x", "y", "z"][axis.min(2)]
}

/// Which way the plane is shifted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shift {
    Up,
    Down,
    Left,
    Right,
}

/// How far above the horizon the camera looks at a wall, and at the floor.
pub const WALL_PITCH: f32 = 0.15;
pub const FLOOR_PITCH: f32 = 1.0;

/// `yaw` rounded to the nearest quarter turn.
fn quarter(yaw: f32) -> f32 {
    (yaw / FRAC_PI_2).round() * FRAC_PI_2
}

/// The wall a camera at `yaw` (a quarter turn) looks straight at.
fn facing(yaw: f32) -> Plane {
    if yaw.sin().abs() > 0.5 { Plane::WallX } else { Plane::WallZ }
}

/// Where a shift takes the plane and the camera's turn (yaw, pitch).
///
/// On the floor an arrow stands a wall up on that side of the view (Up:
/// ahead, Down: behind, Left and Right: beside) and the camera turns to
/// face it. On a wall, Left and Right go round to the next wall; Up or Down
/// lay it back down as the floor, seen from above.
pub fn shift(plane: Plane, camera: &Camera, dir: Shift) -> (Plane, f32, f32) {
    let yaw = quarter(camera.yaw);
    let turn = match dir {
        Shift::Up => 0.0,
        Shift::Down => PI,
        // Looking toward −z (yaw 0), +x is on the right: turning right lowers yaw.
        Shift::Left => FRAC_PI_2,
        Shift::Right => -FRAC_PI_2,
    };
    match (plane, dir) {
        (Plane::Floor, _) => (facing(yaw + turn), yaw + turn, WALL_PITCH),
        (_, Shift::Up | Shift::Down) => (Plane::Floor, yaw, FLOOR_PITCH),
        (_, _) => (facing(yaw + turn), yaw + turn, WALL_PITCH),
    }
}

/// The camera turn (yaw, pitch) that faces `plane` from about where `camera` is.
pub fn facing_turn(plane: Plane, camera: &Camera) -> (f32, f32) {
    let yaw = quarter(camera.yaw);
    match plane {
        Plane::Floor => (yaw, FLOOR_PITCH),
        wall if facing(yaw) == wall => (yaw, WALL_PITCH),
        _ => (yaw + FRAC_PI_2, WALL_PITCH),
    }
}

/// Where the ray under `mouse` meets `plane` through `through` (in front
/// of the camera, within 50,000 units).
pub fn hit(camera: &Camera, size: [f32; 2], mouse: [f32; 2], plane: Plane, through: V3) -> Option<V3> {
    let n = plane.normal();
    let (origin, direction) = camera.ray(mouse, size);
    if direction[n].abs() < 1e-6 {
        return None;
    }
    let t = (through[n] - origin[n]) / direction[n];
    (t > 0.0 && t < 50_000.0).then(|| {
        let mut p = [origin[0] + direction[0] * t, origin[1] + direction[1] * t, origin[2] + direction[2] * t];
        p[n] = through[n];
        p
    })
}

/// A camera part-way (`t` from 0 to 1, eased) from `from` to `to`, turning
/// the shorter way round.
pub fn swing(from: &Camera, to: &Camera, t: f32) -> Camera {
    let t = t.clamp(0.0, 1.0);
    let s = t * t * (3.0 - 2.0 * t);
    let lerp = |a: f32, b: f32| a + (b - a) * s;
    let dyaw = (to.yaw - from.yaw + PI).rem_euclid(2.0 * PI) - PI;
    Camera {
        target: [lerp(from.target[0], to.target[0]), lerp(from.target[1], to.target[1]), lerp(from.target[2], to.target[2])],
        yaw: from.yaw + dyaw * s,
        pitch: lerp(from.pitch, to.pitch),
        distance: lerp(from.distance, to.distance),
        fov_y: to.fov_y,
    }
}

/// The world axis to turn an object about so that its top goes where an arrow
/// key points, as the camera sees it (snapped to world axes, like
/// [`nudge_step`]).
pub fn tip_axis(camera: &Camera, key: Shift) -> V3 {
    let way = nudge_step(camera, Plane::Floor, key, None, false);
    [way[2], 0.0, -way[0]]
}

/// World step for an arrow/page key on `plane`, relative to the camera and
/// snapped to world axes; 1 unit, 10 with Shift. On the floor the arrows
/// move along the ground and PageUp/PageDown up and down; on a wall Up and
/// Down move up and down it, Left and Right across it, and PageUp/PageDown
/// out of it toward the camera and back.
pub fn nudge_step(camera: &Camera, plane: Plane, key: Shift, page: Option<bool>, shift: bool) -> [f32; 3] {
    let amount = if shift { 10.0 } else { 1.0 };
    let (forward, right, _) = camera.basis();
    let mut dir = [0.0; 3];
    let n = plane.normal();
    if let Some(up) = page {
        // Toward the camera's side of the plane (on the floor: up).
        let side = if n == 1 { 1.0 } else { -forward[n].signum() };
        dir[n] = if up { side } else { -side };
    } else if plane == Plane::Floor {
        // Forward on the ground, snapped to ±x or ±z.
        let ahead: V3 = if forward[0].abs() > forward[2].abs() { [forward[0].signum(), 0.0, 0.0] } else { [0.0, 0.0, forward[2].signum()] };
        let side = [-ahead[2], 0.0, ahead[0]];
        dir = match key {
            Shift::Up => ahead,
            Shift::Down => ahead.map(|v| -v),
            Shift::Right => side,
            Shift::Left => side.map(|v| -v),
        };
    } else {
        let across = plane.axes()[0];
        let sign = if right[across] < 0.0 { -1.0 } else { 1.0 };
        match key {
            Shift::Up => dir[1] = 1.0,
            Shift::Down => dir[1] = -1.0,
            Shift::Right => dir[across] = sign,
            Shift::Left => dir[across] = -sign,
        }
    }
    dir.map(|v| if v == 0.0 { 0.0 } else { v * amount })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::camera::{dot, norm_len, sub};

    fn camera(yaw: f32, pitch: f32) -> Camera {
        Camera { target: [100.0, 600.0, -300.0], yaw, pitch, distance: 1500.0, fov_y: 0.8 }
    }

    fn turned(c: &Camera, (yaw, pitch): (f32, f32)) -> Camera {
        Camera { yaw, pitch, ..*c }
    }

    #[test]
    fn up_from_the_floor_stands_a_wall_ahead_and_faces_it() {
        // Looking toward −z, a little off the axis.
        let c = camera(0.2, 0.9);
        let (plane, yaw, pitch) = shift(Plane::Floor, &c, Shift::Up);
        assert_eq!(plane, Plane::WallZ);
        let after = turned(&c, (yaw, pitch));
        let (forward, _, _) = after.basis();
        assert!(forward[2] < -0.95, "looks straight at the wall: {forward:?}");
        assert!(after.pitch < 0.3);
    }

    #[test]
    fn left_and_right_go_round_the_walls_and_down_lays_it_flat() {
        let c = camera(0.0, 0.9);
        let (plane, yaw, pitch) = shift(Plane::Floor, &c, Shift::Right);
        assert_eq!(plane, Plane::WallX, "the wall on the right faces x");
        let right = turned(&c, (yaw, pitch));
        assert!(right.basis().0[0] > 0.95, "turned right, toward +x");
        let (plane, yaw, pitch) = shift(Plane::WallX, &right, Shift::Left);
        assert_eq!(plane, Plane::WallZ);
        let back = turned(&right, (yaw, pitch));
        assert!(back.basis().0[2] < -0.95, "back to looking toward −z");
        let (plane, _, pitch) = shift(Plane::WallZ, &back, Shift::Down);
        assert_eq!((plane, pitch), (Plane::Floor, FLOOR_PITCH));
        let (plane, yaw, _) = shift(Plane::Floor, &c, Shift::Down);
        assert_eq!(plane, Plane::WallZ);
        assert!(turned(&c, (yaw, WALL_PITCH)).basis().0[2] > 0.95, "Down turns round to the wall behind");
    }

    #[test]
    fn the_pointer_meets_the_wall_through_the_anchor() {
        let c = turned(&camera(0.0, 0.0), facing_turn(Plane::WallZ, &camera(0.0, 0.0)));
        let size = [800.0, 600.0];
        let through = [0.0, 0.0, -300.0];
        let p = hit(&c, size, [400.0, 300.0], Plane::WallZ, through).unwrap();
        assert_eq!(p[2], -300.0);
        assert!(norm_len(sub(p, c.target)) < 1.0, "the middle of the view is the target on the wall: {p:?}");
        let up = hit(&c, size, [400.0, 100.0], Plane::WallZ, through).unwrap();
        assert!(up[1] > p[1] + 100.0, "higher on screen is higher on the wall");
        assert!(hit(&c, size, [400.0, 300.0], Plane::WallX, [1e5, 0.0, 0.0]).is_none(), "parallel or out of reach");
        assert_eq!(Plane::WallX.snap([12.0, 13.0, 17.0], Some(5.0)), [12.0, 15.0, 15.0], "x stays on a wall facing x");
    }

    #[test]
    fn a_swing_ends_where_asked_and_turns_the_short_way() {
        let from = camera(3.0, 0.9);
        let to = Camera { yaw: -3.0, pitch: 0.15, target: [0.0; 3], ..from };
        assert_eq!(swing(&from, &to, 0.0), from);
        let end = swing(&from, &to, 1.0);
        assert!((end.yaw - (3.0 + (2.0 * PI - 6.0))).abs() < 1e-4, "{}", end.yaw);
        assert!(norm_len(sub(end.eye(), to.eye())) < 1e-2);
        let mid = swing(&from, &to, 0.5);
        assert!(mid.yaw > 3.0, "the short way round, through π");
    }

    #[test]
    fn arrows_move_on_the_plane_and_page_keys_off_it() {
        let floor = camera(0.0, 0.9);
        assert_eq!(nudge_step(&floor, Plane::Floor, Shift::Up, None, false), [0.0, 0.0, -1.0]);
        assert_eq!(nudge_step(&floor, Plane::Floor, Shift::Right, None, true), [10.0, 0.0, 0.0]);
        assert_eq!(nudge_step(&floor, Plane::Floor, Shift::Up, Some(true), false), [0.0, 1.0, 0.0]);
        assert_eq!(nudge_step(&floor, Plane::Floor, Shift::Up, Some(false), true), [0.0, -10.0, 0.0]);
        // Looking along +x: Up moves +x.
        let along_x = Camera::looking([-500.0, 100.0, 0.0], [0.0, 0.0, 0.0], 0.8);
        assert_eq!(nudge_step(&along_x, Plane::Floor, Shift::Up, None, false), [1.0, 0.0, 0.0]);
        let wall = camera(0.0, WALL_PITCH);
        assert_eq!(nudge_step(&wall, Plane::WallZ, Shift::Up, None, false), [0.0, 1.0, 0.0]);
        assert_eq!(nudge_step(&wall, Plane::WallZ, Shift::Right, None, false), [1.0, 0.0, 0.0]);
        // Out of the wall toward the camera (at +z).
        let out = nudge_step(&wall, Plane::WallZ, Shift::Up, Some(true), false);
        assert!(dot(out, sub(wall.eye(), wall.target)) > 0.0, "{out:?}");
        let side = camera(FRAC_PI_2, WALL_PITCH);
        let right = nudge_step(&side, Plane::WallX, Shift::Right, None, false);
        assert!(dot(right, side.basis().1) > 0.9, "Right is to the right on screen: {right:?}");
    }
}
