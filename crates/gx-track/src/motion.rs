//! Ground that moves while a race runs: free roads laid as solid ground that
//! have a [`Motion`], and the Stage Studio's platforms
//! ([`MovingCellDef`]). The game moves such a part itself, by curves
//! (`gx_formats::coli_layout::append_moving_cells`); here is where it is when,
//! for those curves and for the editor.

use crate::stage_studio::MovingCellDef;
use gx_formats::coli_layout::{CellKey, SurfacePolygon};
use serde::{Deserialize, Serialize};

fn is_zero(v: &[f32; 3]) -> bool {
    *v == [0.0; 3]
}

/// How a road laid as solid ground moves: from where it lies to its far end
/// and back, over and over.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Motion {
    /// To its far end.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub travel: [f32; 3],
    /// There and back, waits included, in frames (60 a second).
    pub period_frames: f32,
    /// How long it stands still at each end, in frames.
    #[serde(default)]
    pub wait_frames: f32,
    /// How fast it turns round its middle, on x, y and z.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub rot_deg_per_sec: [f32; 3],
    /// Go to the far end once, and stay.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub no_repeat: bool,
}

impl Default for Motion {
    fn default() -> Motion {
        Motion { travel: [0.0, 40.0, 0.0], period_frames: 600.0, wait_frames: 120.0, rot_deg_per_sec: [0.0; 3], no_repeat: false }
    }
}

/// Most turns of the way in one round of the curves, when a part turns too.
const MOST_ROUNDS: u32 = 32;

/// A part's way in time, as the game is given it.
#[derive(Debug, Clone, PartialEq)]
pub struct Movement {
    travel: [f32; 3],
    /// Seconds there and back.
    period: f32,
    wait: f32,
    /// Swings both ways round its place, as a platform does.
    sways: bool,
    /// Degrees a second. The curves begin again after `rounds` periods, so a
    /// part that repeats turns whole turns in that time: as near to what was
    /// asked for as that goes.
    spin: [f32; 3],
    rounds: u32,
    once: bool,
}

impl Movement {
    fn new(travel: [f32; 3], period_frames: f32, wait_frames: f32, spin: [f32; 3], once: bool, sways: bool) -> Option<Movement> {
        let sound = |v: &[f32; 3], most: f32| v.iter().all(|v| v.is_finite() && v.abs() <= most);
        if !sound(&travel, 1e6) || !sound(&spin, 3600.0) || !(10.0..=36_000.0).contains(&period_frames) || !wait_frames.is_finite() || wait_frames < 0.0 {
            return None;
        }
        let mut period = period_frames / 60.0;
        let mut own = Movement { travel, period, wait: (wait_frames / 60.0).min(0.45 * period), sways, spin, rounds: 1, once };
        let fastest = spin.iter().fold(0.0f32, |most, v| most.max(v.abs()));
        if once || fastest == 0.0 {
            return Some(own);
        }
        if is_zero(&travel) {
            // It only turns: a round is a turn on its fastest axis.
            period = 360.0 / fastest;
            own.period = period;
        }
        let turns = |rounds: u32, v: f32| v * period * rounds as f32 / 360.0;
        let off = |rounds: u32| spin.iter().filter(|v| **v != 0.0).map(|&v| {
            let t = turns(rounds, v);
            // (Never none at all: it was asked to turn.)
            (t.abs().round().max(1.0) / t.abs() - 1.0).abs()
        }).fold(0.0f32, f32::max);
        let near = (1..=MOST_ROUNDS).find(|&n| off(n) < 0.01);
        own.rounds = near.unwrap_or_else(|| (1..=MOST_ROUNDS).min_by(|&a, &b| off(a).total_cmp(&off(b))).unwrap_or(1));
        own.spin = spin.map(|v| if v == 0.0 { 0.0 } else { turns(own.rounds, v).abs().round().max(1.0).copysign(v) * 360.0 / (period * own.rounds as f32) });
        Some(own)
    }

    /// `None`: a number in it is out of range.
    pub fn of_road(motion: &Motion) -> Option<Movement> {
        Movement::new(motion.travel, motion.period_frames, motion.wait_frames, motion.rot_deg_per_sec, motion.no_repeat, false)
    }

    pub fn of_platform(cell: &MovingCellDef) -> Option<Movement> {
        Movement::new(cell.amplitude, cell.period_frames, 0.0, cell.rot_deg_per_sec, cell.no_repeat, true)
    }

    /// Seconds after which the way begins again, or ends.
    fn end(&self) -> f32 {
        if self.once && !self.sways { self.period / 2.0 } else { self.period * self.rounds as f32 }
    }

    /// The seconds, within a period, at which the curves have a key, and
    /// there how far along [`Self::travel`] it is and how fast it goes.
    fn legs(&self) -> Vec<(f32, f32, f32)> {
        if self.sways {
            const KEYS: u32 = 8;
            return (0..=KEYS)
                .map(|k| {
                    let (sin, cos) = (std::f32::consts::TAU * k as f32 / KEYS as f32).sin_cos();
                    (self.period * k as f32 / KEYS as f32, sin, cos * std::f32::consts::TAU / self.period)
                })
                .collect();
        }
        let half = self.period / 2.0;
        let mut legs = vec![(0.0, 0.0, 0.0), (self.wait, 0.0, 0.0), (half, 1.0, 0.0), (half + self.wait, 1.0, 0.0), (self.period, 0.0, 0.0)];
        legs.dedup_by(|next, last| next.0 - last.0 < 1e-3);
        legs
    }

    /// Where it is `seconds` into the race: moved by, and turned
    /// (`Rz·Ry·Rx`, degrees).
    pub fn at(&self, seconds: f32) -> ([f32; 3], [f32; 3]) {
        let end = self.end();
        let t = if self.once { seconds.clamp(0.0, end) } else { seconds.rem_euclid(end) };
        let within = if t >= end { if self.once && !self.sways { end } else { self.period } } else { t.rem_euclid(self.period) };
        let legs = self.legs();
        let next = legs.partition_point(|leg| leg.0 <= within).clamp(1, legs.len() - 1);
        let ((t0, a, da), (t1, b, db)) = (legs[next - 1], legs[next]);
        // The game's curve between two keys.
        let (length, u) = (t1 - t0, (within - t0) / (t1 - t0));
        let share = (2.0 * u.powi(3) - 3.0 * u * u + 1.0) * a + (u.powi(3) - 2.0 * u * u + u) * length * da + (3.0 * u * u - 2.0 * u.powi(3)) * b + (u.powi(3) - u * u) * length * db;
        (self.travel.map(|v| v * share), self.spin.map(|v| v * t))
    }

    /// The game's curves of a part whose middle is at `pivot`.
    pub fn keys(&self, pivot: [f32; 3]) -> Vec<CellKey> {
        let end = self.end();
        let mut keys: Vec<CellKey> = Vec::new();
        for round in 0..self.rounds {
            for (t, share, speed) in self.legs() {
                let seconds = self.period * round as f32 + t;
                if seconds > end + 1e-3 || keys.last().is_some_and(|last| seconds - last.seconds < 1e-3) {
                    continue;
                }
                keys.push(CellKey {
                    seconds,
                    position: std::array::from_fn(|k| pivot[k] + self.travel[k] * share),
                    angles_deg: self.spin.map(|v| v * seconds),
                    speed: self.travel.map(|v| v * speed),
                    spin_deg: self.spin,
                });
            }
        }
        keys
    }

    pub fn once(&self) -> bool {
        self.once
    }

    /// The far ends of its way, from its place.
    pub fn reach(&self) -> Vec<[f32; 3]> {
        if self.sways { vec![self.travel, self.travel.map(|v| -v)] } else { vec![self.travel] }
    }
}

/// A part of the track that moves, where it lies at the start of its way.
#[derive(Debug, Clone, PartialEq)]
pub struct MovingPart {
    pub pivot: [f32; 3],
    pub movement: Movement,
    pub polygons: Vec<SurfacePolygon>,
    /// Drawn as road ([`crate::generate::GeneratedTrack::road_strips`]' form).
    pub strips: Vec<Vec<[f32; 8]>>,
}

impl MovingPart {
    /// A platform: the box `cell` says, driven on its top.
    pub fn platform(cell: &MovingCellDef) -> Option<MovingPart> {
        use crate::generate::{U_UNITS, V_UNITS};
        let sound = cell.position.iter().all(|v| v.is_finite() && v.abs() <= 1e6) && cell.size.iter().all(|v| (1.0..=10_000.0).contains(v));
        let movement = Movement::of_platform(cell).filter(|_| sound)?;
        let [x, y, z] = cell.size.map(|v| v / 2.0);
        let at = |sign: [f32; 3]| -> [f32; 3] { std::array::from_fn(|k| cell.position[k] + sign[k] * [x, y, z][k]) };
        // Each face by its near left, near right, far left and far right
        // corner, seen from outside; far is to −z on the top.
        let faces: [([[f32; 3]; 4], [f32; 3]); 6] = [
            ([[-1., 1., 1.], [1., 1., 1.], [-1., 1., -1.], [1., 1., -1.]], [0., 1., 0.]),
            ([[1., -1., 1.], [-1., -1., 1.], [1., -1., -1.], [-1., -1., -1.]], [0., -1., 0.]),
            ([[-1., -1., 1.], [1., -1., 1.], [-1., 1., 1.], [1., 1., 1.]], [0., 0., 1.]),
            ([[1., -1., -1.], [-1., -1., -1.], [1., 1., -1.], [-1., 1., -1.]], [0., 0., -1.]),
            ([[1., -1., 1.], [1., -1., -1.], [1., 1., 1.], [1., 1., -1.]], [1., 0., 0.]),
            ([[-1., -1., -1.], [-1., -1., 1.], [-1., 1., -1.], [-1., 1., 1.]], [-1., 0., 0.]),
        ];
        let strips = faces
            .iter()
            .map(|(corners, n)| {
                let c = corners.map(at);
                let length = |a: [f32; 3], b: [f32; 3]| (0..3).map(|k| (a[k] - b[k]).powi(2)).sum::<f32>().sqrt();
                let (u, v) = (length(c[0], c[1]) / U_UNITS, length(c[0], c[2]) / V_UNITS);
                std::array::from_fn::<_, 4, _>(|i| [c[i][0], c[i][1], c[i][2], n[0], n[1], n[2], if i % 2 == 0 { u } else { 0.0 }, if i < 2 { 1.0 } else { 1.0 - v }]).to_vec()
            })
            .collect();
        let [a, b, c, d] = faces[0].0.map(at);
        let polygons = [vec![a, b, d], vec![a, d, c]].map(|vertices| SurfacePolygon { layer: gx_formats::coli_layout::SURFACE_GROUND, vertices }).to_vec();
        Some(MovingPart { pivot: cell.position, movement, polygons, strips })
    }
}

/// `p` of a part that turns round `pivot`, at a time of its way
/// ([`Movement::at`]).
pub fn moved(p: [f32; 3], pivot: [f32; 3], (by, angles): ([f32; 3], [f32; 3])) -> [f32; 3] {
    let [(sx, cx), (sy, cy), (sz, cz)] = angles.map(|a| a.to_radians().sin_cos());
    let v: [f32; 3] = std::array::from_fn(|k| p[k] - pivot[k]);
    let v = [v[0], v[1] * cx - v[2] * sx, v[1] * sx + v[2] * cx];
    let v = [v[0] * cy + v[2] * sy, v[1], v[2] * cy - v[0] * sy];
    let v = [v[0] * cz - v[1] * sz, v[0] * sz + v[1] * cz, v[2]];
    std::array::from_fn(|k| pivot[k] + by[k] + v[k])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: [f32; 3], b: [f32; 3]) -> bool {
        (0..3).all(|k| (a[k] - b[k]).abs() < 0.02)
    }

    #[test]
    fn a_road_waits_at_both_ends_and_its_keys_say_the_same() {
        let movement = Movement::of_road(&Motion { travel: [0.0, 60.0, 30.0], period_frames: 600.0, wait_frames: 60.0, ..Motion::default() }).unwrap();
        for (seconds, share) in [(0.0, 0.0), (0.9, 0.0), (3.0, 0.5), (5.0, 1.0), (5.9, 1.0), (8.0, 0.5), (10.0, 0.0), (13.0, 0.5)] {
            let (by, turned) = movement.at(seconds);
            assert!(near(by, [0.0, 60.0 * share, 30.0 * share]) && turned == [0.0; 3], "{seconds}: {by:?}");
        }
        let keys = movement.keys([1.0, 2.0, 3.0]);
        assert_eq!(keys.iter().map(|k| k.seconds).collect::<Vec<_>>(), [0.0, 1.0, 5.0, 6.0, 10.0]);
        assert_eq!(keys[2].position, [1.0, 62.0, 33.0]);
        assert_eq!(keys[0].position, keys[4].position);
    }

    #[test]
    fn a_road_that_goes_once_stays_at_its_far_end() {
        let movement = Movement::of_road(&Motion { travel: [0.0, 60.0, 0.0], period_frames: 600.0, wait_frames: 0.0, no_repeat: true, ..Motion::default() }).unwrap();
        assert!(near(movement.at(100.0).0, [0.0, 60.0, 0.0]) && near(movement.at(2.5).0, [0.0, 30.0, 0.0]));
        let keys = movement.keys([0.0; 3]);
        assert_eq!((keys.len(), keys[1].seconds, keys[1].position[1]), (2, 5.0, 60.0));
    }

    fn platform() -> MovingCellDef {
        MovingCellDef { name: "P".into(), position: [100.0, 50.0, -200.0], amplitude: [0.0, 30.0, 0.0], period_frames: 180.0, rot_deg_per_sec: [0.0; 3], no_repeat: false, size: [80.0, 16.0, 52.0] }
    }

    #[test]
    fn a_platform_swings_round_its_place_as_a_sine() {
        let movement = Movement::of_platform(&platform()).unwrap();
        for i in 0..50 {
            let t = i as f32 * 0.17;
            assert!((movement.at(t).0[1] - 30.0 * (t / 3.0 * std::f32::consts::TAU).sin()).abs() < 0.1, "{t}");
        }
    }

    #[test]
    fn what_turns_ends_its_round_on_whole_turns() {
        for (spin, amplitude) in [([0.0, 45.0, 0.0], 30.0), ([0.0, 45.0, 0.0], 0.0), ([10.0, 0.0, -70.0], 30.0), ([0.0, 0.5, 0.0], 30.0)] {
            let movement = Movement::of_platform(&MovingCellDef { rot_deg_per_sec: spin, amplitude: [0.0, amplitude, 0.0], ..platform() }).unwrap();
            let last = *movement.keys([0.0; 3]).last().unwrap();
            for (asked, end) in spin.iter().zip(last.angles_deg) {
                assert!((end / 360.0 - (end / 360.0).round()).abs() < 1e-3 && (*asked == 0.0) == (end == 0.0), "{spin:?}: {end}");
                assert!(end * asked >= 0.0);
            }
        }
        // 45° a second in 3 s rounds: a turn in 8 s, so 24 s.
        let movement = Movement::of_platform(&MovingCellDef { rot_deg_per_sec: [0.0, 45.0, 0.0], ..platform() }).unwrap();
        assert_eq!((movement.spin[1], movement.end()), (45.0, 24.0));
    }

    #[test]
    fn a_platforms_top_faces_up_and_every_face_outwards() {
        let part = MovingPart::platform(&platform()).unwrap();
        let normal = |a: [f32; 3], b: [f32; 3], c: [f32; 3]| {
            let (u, v): ([f32; 3], [f32; 3]) = (std::array::from_fn(|k| b[k] - a[k]), std::array::from_fn(|k| c[k] - a[k]));
            [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]]
        };
        for polygon in &part.polygons {
            assert!(polygon.vertices.iter().all(|v| v[1] == 58.0));
        }
        let p = |v: &[f32; 8]| [v[0], v[1], v[2]];
        let sides: Vec<bool> = part.strips.iter().map(|s| { let n = normal(p(&s[0]), p(&s[1]), p(&s[2])); (0..3).map(|k| n[k] * s[0][3 + k]).sum::<f32>() > 0.0 }).collect();
        assert_eq!(sides, [true; 6]);
        assert!(MovingPart::platform(&MovingCellDef { size: [0.0, 1.0, 1.0], ..platform() }).is_none());
    }

    #[test]
    fn a_turn_is_the_games() {
        assert!(near(moved([10.0, 0.0, 0.0], [0.0; 3], ([0.0, 5.0, 0.0], [0.0, 90.0, 0.0])), [0.0, 5.0, -10.0]));
        assert!(near(moved([0.0, 0.0, 10.0], [0.0; 3], ([0.0; 3], [90.0, 0.0, 0.0])), [0.0, -10.0, 0.0]));
    }
}
