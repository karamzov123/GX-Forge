//! Generated track graphs.
//!
//! [`LoopParams::stadium`] builds one childless root segment for a flat,
//! closed stadium loop: a straight along −z from `(0, h, 0)`, a right-hand
//! semicircle, a straight back along +z, and a second semicircle that closes
//! at the start. Curve time runs `0..LOOP_TIME` in proportion to arc length.
//! Nodes are equal time intervals with one checkpoint each.
//!
//! Evidence: working notes "2026-09-22-m4-rung3b-generated-loop-design".

use crate::checkpoints::{CompiledCheckpoint, compile};
use crate::curve::{Channel, Keyframe, SegmentChain, SegmentCurves, TrackFrame};
use gx_formats::coli_layout::{GeneratedGraph, GeneratedSegment};
use std::f64::consts::PI;
use thiserror::Error;

pub(crate) mod branch;
pub(crate) mod ground;
pub use branch::{BRANCH_EASE, Branch, BranchStyle, MIN_BRANCH, ROADS_BESIDE, ROUTE_FLAGS, ROUTE_LEAF_FLAGS, RoutePoint, laid_as_ground};
use branch::RouteChain;

/// Curve time span of the generated root segment (COURSE01 root 0 also spans 0..8).
pub const LOOP_TIME: f32 = 8.0;

/// Arc keys per semicircle (every 22.5°).
const ARC_STEPS: usize = 8;

/// Hermite interpolation for every generated key.
const HERMITE: u32 = 2;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LoopParams {
    pub straight: f32,
    pub radius: f32,
    pub height: f32,
    pub width: f32,
    pub nodes: usize,
    /// Hill height: ty = height + hill·(1 − cos(2π·hills·t/T))/2, with the
    /// matching pitch rx = atan(dy/ds). 0 keeps the loop flat.
    pub hill: f32,
    /// Hills per lap.
    pub hills: u32,
    /// Bank angle in the turns, in degrees (inside edge down). 0 keeps a
    /// single road segment; otherwise a roll segment carries rz.
    pub bank: f32,
    /// Roll along the back straight, in degrees: a multiple of 360 (a barrel
    /// roll that ends upright), eased in and out over the whole straight.
    pub twist: f32,
}

impl Default for LoopParams {
    fn default() -> Self {
        Self { straight: 800.0, radius: 250.0, height: 600.0, width: 96.0, nodes: 64, hill: 0.0, hills: 2, bank: 0.0, twist: 0.0 }
    }
}

#[derive(Debug, Error, PartialEq)]
pub enum GenerateError {
    #[error("{0}: value missing or out of range")]
    Parameter(&'static str),
    #[error("The start line {0}. It must be at x = 0, z = 0 with the road heading toward -z (within 60°), or the racers do not line up behind it")]
    GridStart(String),
    #[error("the lap road has two ends (use Layout::drivable to race it with gaps)")]
    OpenLap,
    #[error("{0} road(s) are not joined to the lap (use Layout::drivable)")]
    LooseRoads(usize),
    #[error("the road is still the in-game course's own (bent, not generated)")]
    CourseRoad,
}

/// A stretch of the lap with no road: the course data runs on (the game
/// needs a closed lap) but only [`GAP_WIDTH`] wide, without rails and
/// undrawn, so a machine cannot stay on it. Not raced yet (2026-10-06).
#[derive(Debug, Clone, Copy, PartialEq, serde::Deserialize, serde::Serialize)]
pub struct GapSection {
    pub from: f32,
    pub to: f32,
}

/// Width of the course data across a gap.
pub const GAP_WIDTH: f32 = 2.0;
/// Distance over which the road narrows into a gap and widens out of it.
pub const GAP_TAPER: f32 = 24.0;
/// Road narrower than this is not drawn (a gap's sliver).
pub const UNDRAWN_WIDTH: f32 = 2.0 * GAP_WIDTH;

/// A generated segment chain and its node time boundaries (`nodes + 1`
/// values). Flat or hilly loops are one road segment; banked loops are
/// path → roll → road, as on COURSE01's banked roots.
#[derive(Debug, Clone, PartialEq)]
pub struct GeneratedTrack {
    pub chain: SegmentChain,
    pub times: Vec<f32>,
    /// Cross-section of the leaf segment (see [`GeneratedTrack::with_shape`]).
    pub shape: Shape,
    /// Tube sections along a road lap (see [`GeneratedTrack::with_sections`]).
    pub(crate) sections: Vec<ShapeSection>,
    /// Road stretches with fewer rails (see [`GeneratedTrack::with_rails`]).
    pub(crate) rails: Vec<RailSection>,
    /// Road stretches with a raised cross-section (see [`GeneratedTrack::with_profiles`]).
    pub(crate) profiles: Vec<ProfileSection>,
    /// Second routes (see [`GeneratedTrack::with_branches`]).
    pub(crate) branches: Vec<Branch>,
    /// Per branch, the lap distances between which its two roads no longer
    /// overlap (and both keep both rails).
    pub(crate) branch_apart: Vec<(f32, f32)>,
    /// Per branch, the rails of route A and route B while apart.
    pub(crate) branch_rails: Vec<[Rails; 2]>,
    /// Per branch, (curve time, distance along route B from the fork): how
    /// far along route B each node is, for the branch's own rail stretches.
    pub(crate) branch_route: Vec<Vec<(f32, f32)>>,
    /// The branches laid as solid ground, and which rails of the real roads
    /// are open towards them (see `branch.rs`).
    pub(crate) ground: Vec<branch::Ground>,
    /// Free roads laid as solid ground, and the rails that are open to them.
    pub(crate) ground_roads: Vec<ground::GroundRoad>,
    pub(crate) ground_open: Vec<ground::Opened>,
    /// The Stage Studio's platforms ([`GeneratedTrack::moving_parts`]).
    pub(crate) platforms: Vec<crate::motion::MovingPart>,
    /// Custom per-side wall height overrides from Stage Studio.
    pub(crate) wall_frames: Vec<crate::stage_studio::WallFrameDef>,
    /// Its roads follow their points closely ([`crate::fine`]).
    pub(crate) fine: bool,
}

/// One key position along the loop: time, position (x, z), unit heading
/// (x, z), heading ry in degrees, and ry rates in/out (degrees per time).
struct Sample {
    t: f64,
    x: f64,
    z: f64,
    dx: f64,
    dz: f64,
    ry: f64,
    ry_in: f64,
    ry_out: f64,
}

impl LoopParams {
    fn check(&self) -> Result<(), GenerateError> {
        let positive = |v: f32| v.is_finite() && v > 0.0;
        if !(self.straight.is_finite() && self.straight >= 0.0) {
            return Err(GenerateError::Parameter("straight"));
        }
        if !positive(self.radius) {
            return Err(GenerateError::Parameter("radius"));
        }
        if !self.height.is_finite() {
            return Err(GenerateError::Parameter("height"));
        }
        if !positive(self.width) {
            return Err(GenerateError::Parameter("width"));
        }
        if !(4..=4096).contains(&self.nodes) {
            return Err(GenerateError::Parameter("nodes"));
        }
        if !self.hill.is_finite() || self.hill.abs() > 1000.0 {
            return Err(GenerateError::Parameter("hill"));
        }
        if !(1..=16).contains(&self.hills) {
            return Err(GenerateError::Parameter("hills"));
        }
        if !self.bank.is_finite() || self.bank.abs() > 60.0 {
            return Err(GenerateError::Parameter("bank"));
        }
        // Whole turns only: the lap seam must return to the start's roll.
        if !self.twist.is_finite()
            || self.twist.abs() > 720.0
            || self.twist % 360.0 != 0.0
            || (self.twist != 0.0 && self.straight < 100.0)
        {
            return Err(GenerateError::Parameter("twist"));
        }
        Ok(())
    }

    /// Centerline length of one lap: `2L + 2πR`.
    pub fn lap_length(&self) -> f64 {
        2.0 * f64::from(self.straight) + 2.0 * PI * f64::from(self.radius)
    }

    pub fn stadium(&self) -> Result<GeneratedTrack, GenerateError> {
        self.check()?;
        let (l, r) = (f64::from(self.straight), f64::from(self.radius));
        let speed = self.lap_length() / f64::from(LOOP_TIME);
        let turn = -(180.0 / PI) / r * speed; // ry rate on an arc, degrees per time
        let mut samples = vec![Sample { t: 0.0, x: 0.0, z: 0.0, dx: 0.0, dz: -1.0, ry: 0.0, ry_in: 0.0, ry_out: 0.0 }];
        // Straight then arc, twice; the second pass is the first rotated by 180° about (R, -L/2).
        for pass in 0..2 {
            let base_s = pass as f64 * (l + PI * r);
            for step in 0..=ARC_STEPS {
                let phi = PI * step as f64 / ARC_STEPS as f64;
                // First arc: center (R, -L), from (0, -L) heading -z.
                let (x, z) = (r - r * phi.cos(), -l - r * phi.sin());
                let (dx, dz) = (phi.sin(), -phi.cos());
                let (x, z, dx, dz) = if pass == 0 { (x, z, dx, dz) } else { (2.0 * r - x, -l - z, -dx, -dz) };
                let s = base_s + l + r * phi;
                let first = step == 0;
                let last = step == ARC_STEPS;
                samples.push(Sample {
                    t: s / speed,
                    x,
                    z,
                    dx,
                    dz,
                    ry: -180.0 * pass as f64 - phi.to_degrees(),
                    ry_in: if first { 0.0 } else { turn },
                    ry_out: if last { 0.0 } else { turn },
                });
            }
        }
        if let Some(last) = samples.last_mut() {
            last.t = f64::from(LOOP_TIME);
        }

        let key = |t: f64, value: f64, tan_in: f64, tan_out: f64| Keyframe {
            interpolation: HERMITE,
            time: t as f32,
            value: value as f32,
            tangent_in: tan_in as f32,
            tangent_out: tan_out as f32,
        };
        let mut curves = SegmentCurves::default();
        curves.channels[0] = constant(self.width);
        if self.hill == 0.0 {
            curves.channels[7] = constant(self.height);
        } else {
            let (ty, rx) = self.hill_channels(speed);
            curves.channels[7] = ty;
            curves.channels[3] = rx;
        }
        curves.channels[4] = Channel { keys: samples.iter().map(|s| key(s.t, s.ry, s.ry_in, s.ry_out)).collect() };
        curves.channels[6] = Channel {
            keys: samples.iter().map(|s| key(s.t, s.x, s.dx * speed, s.dx * speed)).collect(),
        };
        curves.channels[8] = Channel {
            keys: samples.iter().map(|s| key(s.t, s.z, s.dz * speed, s.dz * speed)).collect(),
        };
        // Clean exact zeros (e.g. -0.0, 1e-14 from sin π) out of the key values.
        for channel in &mut curves.channels {
            for key in &mut channel.keys {
                for value in [&mut key.value, &mut key.tangent_in, &mut key.tangent_out] {
                    if value.abs() < 1e-4 {
                        *value = 0.0;
                    }
                }
            }
        }
        let times = (0..=self.nodes)
            .map(|i| if i == self.nodes { LOOP_TIME } else { LOOP_TIME * i as f32 / self.nodes as f32 })
            .collect();
        let chain = if self.bank == 0.0 && self.twist == 0.0 {
            SegmentChain { segments: vec![curves], leaf_flags: 0 }
        } else {
            let mut road = SegmentCurves::default();
            road.channels[0] = std::mem::take(&mut curves.channels[0]);
            let mut roll = SegmentCurves::default();
            roll.channels[5] = self.roll_channel(speed);
            SegmentChain { segments: vec![curves, roll, road], leaf_flags: 0 }
        };
        Ok(GeneratedTrack { chain, times, shape: Shape::Road, sections: Vec::new(), rails: Vec::new(), profiles: Vec::new(), branches: Vec::new(), branch_apart: Vec::new(), branch_rails: Vec::new(), branch_route: Vec::new(), ground: Vec::new(), ground_roads: Vec::new(), ground_open: Vec::new(), platforms: Vec::new(), wall_frames: Vec::new(), fine: false })
    }
}

impl LoopParams {
    /// rz of the roll segment: 0 on the straights, −bank through each
    /// semicircle (a right turn), smoothstep ramps over its first and last
    /// quarter. A twist rolls by −twist along the back straight (Hermite
    /// with zero end tangents, i.e. smoothstep); later keys carry the offset.
    fn roll_channel(&self, speed: f64) -> Channel {
        let (l, r) = (f64::from(self.straight), f64::from(self.radius));
        let key = |t: f64, value: f32| Keyframe {
            interpolation: HERMITE,
            time: t as f32,
            value,
            tangent_in: 0.0,
            tangent_out: 0.0,
        };
        let mut keys = vec![key(0.0, 0.0)];
        let mut offset = 0.0f32;
        for pass in 0..2 {
            let start = (pass as f64 * (l + PI * r) + l) / speed;
            let span = PI * r / speed;
            if pass == 1 && self.twist != 0.0 {
                // The back straight runs from the first arc's end to `start`.
                keys.push(key(start - l / speed, 0.0));
                offset = -self.twist;
            }
            keys.push(key(start, offset));
            keys.push(key(start + 0.25 * span, offset - self.bank));
            keys.push(key(start + 0.75 * span, offset - self.bank));
            keys.push(key(start + span, offset));
        }
        keys.push(key(f64::from(LOOP_TIME), offset));
        keys.dedup_by(|a, b| a.time == b.time);
        Channel { keys }
    }
}

/// Hill keys per hill (Hermite with exact tangents).
const HILL_KEYS: usize = 32;

impl LoopParams {
    /// ty and rx channels for the hill profile over curve time, given the
    /// horizontal speed (units per unit time).
    fn hill_channels(&self, speed: f64) -> (Channel, Channel) {
        let total = f64::from(LOOP_TIME);
        let omega = 2.0 * PI * f64::from(self.hills) / total;
        let amplitude = f64::from(self.hill) / 2.0;
        let y = |t: f64| f64::from(self.height) + amplitude * (1.0 - (omega * t).cos());
        let dy = |t: f64| amplitude * omega * (omega * t).sin();
        let ddy = |t: f64| amplitude * omega * omega * (omega * t).cos();
        // rx = atan(g), g = dy/ds = dy/dt / speed; drx/dt = g' / (1 + g²).
        let rx = |t: f64| (dy(t) / speed).atan().to_degrees();
        let drx = |t: f64| {
            let g = dy(t) / speed;
            (ddy(t) / speed / (1.0 + g * g)).to_degrees()
        };
        let keys = HILL_KEYS * self.hills as usize;
        let key = |t: f64, value: f64, tangent: f64| Keyframe {
            interpolation: HERMITE,
            time: t as f32,
            value: value as f32,
            tangent_in: tangent as f32,
            tangent_out: tangent as f32,
        };
        let times: Vec<f64> = (0..=keys).map(|i| total * i as f64 / keys as f64).collect();
        (
            Channel { keys: times.iter().map(|&t| key(t, y(t), dy(t))).collect() },
            Channel { keys: times.iter().map(|&t| key(t, rx(t), drx(t))).collect() },
        )
    }
}

fn constant(value: f32) -> Channel {
    let key = |time| Keyframe { interpolation: HERMITE, time, value, tangent_in: 0.0, tangent_out: 0.0 };
    Channel { keys: vec![key(0.0), key(LOOP_TIME)] }
}

/// COURSE01 root 0 segment fields the generated segment copies: flags
/// `+0x00`, control mask `+0x38`, and `+0x3c/+0x40`.
pub const SEGMENT_FLAGS: u32 = 0x0200_0c00;
/// Path and roll segments of a chain (COURSE01 roots 3 and 5 and their first child).
pub const PATH_SEGMENT_FLAGS: u32 = 0x0800_0000;
pub const SEGMENT_CONTROL_MASK: u32 = 4;
pub const SEGMENT_FIELD_3C_40: f32 = 6.0;
/// Checkpoint flag bytes `+0x4c` on every COURSE01 root-0 node.
pub const CHECKPOINT_FLAGS: [u8; 4] = [1, 1, 0, 0];

/// Leaf flags of retail tubes: Long Pipe (driven inside) and Cylinder Knot
/// (driven outside); main.rel dispatches both to `fn_1_1D0CC`.
pub const PIPE_FLAGS: u32 = 0x0100_0000;
pub const CYLINDER_FLAGS: u32 = 0x0100_0001;
/// Retail tube radii: half the leaf scale x/y of Long Pipe (58) and
/// Cylinder Knot (60). The scale is the diameter, as a road's is its width:
/// in rung 4a the machine rode 15-30 from the axis of a scale-58 pipe.
pub const PIPE_RADIUS: f32 = 29.0;
pub const CYLINDER_RADIUS: f32 = 30.0;
/// Serial Gaps' tunnel (`C03_TUNNEL*`, leaf scale 60 with translation x 40):
/// rounded sides of radius 30 either side of a flat floor and ceiling 80 wide.
pub const TUNNEL_RADIUS: f32 = 30.0;
pub const TUNNEL_FLAT: f32 = 40.0;

fn default_tunnel_flat() -> f32 {
    TUNNEL_FLAT
}

/// Cross-section of a generated track's leaf segment. Tubes follow the
/// retail leaves of Long Pipe (`0x01000000`, scale 58,58,1) and Cylinder
/// Knot (`0x01000001`, 60,60,1): the path's curve is the tube axis and the
/// leaf's x/y scale is the diameter (495/495 retail tube checkpoints compile
/// this way; see the road-shapes spec).
#[derive(Debug, Clone, Copy, PartialEq, Default, serde::Serialize, serde::Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Shape {
    #[default]
    Road,
    Pipe { radius: f32 },
    Cylinder { radius: f32 },
    /// A capsule tunnel ([`crate::curve::TUNNEL_FLAGS`]): sides of `radius`
    /// either side of a flat floor and ceiling `2·flat` wide; driven inside.
    Tunnel {
        radius: f32,
        #[serde(default = "default_tunnel_flat")]
        flat: f32,
    },
    /// An open trough: half a tube, driven in its floor and up its walls
    /// (retail Half Pipe, `0x00800c00`), or over the top of it (`outside`,
    /// Undulation, `0x00800c01`).
    HalfPipe {
        radius: f32,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        outside: bool,
    },
}

/// How big a tube is at one place of its section ([`ShapeSection::sizes`]).
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct TubeSize {
    /// Where, from 0 (the section's start) to 1 (its end). Two at one place
    /// make a step.
    pub at: f32,
    pub radius: f32,
    /// A half pipe's depth, as a share of its width: 1 (when left out) is
    /// round, 0 flat road.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub depth: Option<f32>,
    /// How much of the circle a half pipe has: 0.5 (when left out) to 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub closed: Option<f32>,
    /// Straight to the next size, not eased.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub straight: bool,
}

/// A tube's cross-section at one place.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cut {
    /// 0: as wide as the road there.
    pub width: f32,
    pub depth: f32,
    /// How much of the circle.
    pub closed: f32,
}

/// A tube for part of a road lap: lap distances `from..to` (see
/// [`GeneratedTrack::with_sections`]), entered and left through half-pipe
/// stages `transition` long each (two per end, as retail Long Pipe; 0 =
/// straight from road).
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ShapeSection {
    pub from: f32,
    pub to: f32,
    pub shape: Shape,
    #[serde(default = "default_transition")]
    pub transition: f32,
    /// Kept in the layout but left off the track (the editor's Hide).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
    /// How it grows and narrows, in order; empty: the shape's radius all the
    /// way. Not for tunnels.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sizes: Vec<TubeSize>,
}
impl ShapeSection {
    /// Whether its shape and sizes can be built.
    pub fn check(&self) -> Result<(), GenerateError> {
        self.shape.check()?;
        let half = matches!(self.shape, Shape::HalfPipe { .. });
        let mut last = 0.0;
        for size in &self.sizes {
            let ordered = (last..=1.0).contains(&size.at);
            let shaped = size.depth.is_none_or(|d| half && (0.0..=1.5).contains(&d)) && size.closed.is_none_or(|c| half && (0.5..=1.0).contains(&c));
            if !ordered || !(10.0..=MAX_RADIUS).contains(&size.radius) || !shaped || matches!(self.shape, Shape::Tunnel { .. }) {
                return Err(GenerateError::Parameter("sizes (in order from 0 to 1, radius 10 to 1000; depth and closed only in a half pipe, sizes not in a tunnel)"));
            }
            last = size.at;
        }
        Ok(())
    }

    /// This section with another shape: what its sizes have that the shape
    /// cannot goes.
    pub fn reshaped(mut self, shape: Shape) -> ShapeSection {
        self.shape = shape;
        match shape {
            Shape::HalfPipe { .. } => {}
            Shape::Pipe { .. } | Shape::Cylinder { .. } => self.sizes.iter_mut().for_each(|s| (s.depth, s.closed) = (None, None)),
            Shape::Tunnel { .. } | Shape::Road => self.sizes.clear(),
        }
        if matches!(shape, Shape::Tunnel { .. }) {
            self.transition = 0.0;
        }
        self
    }

    /// Whether one plain tube of the shape's radius says it all.
    fn is_even(&self) -> bool {
        self.sizes.is_empty() && !matches!(self.shape, Shape::HalfPipe { .. })
    }

    fn cut(&self, size: &TubeSize) -> Cut {
        let whole = if matches!(self.shape, Shape::HalfPipe { .. }) { 0.5 } else { 1.0 };
        Cut { width: 2.0 * size.radius, depth: 2.0 * size.radius * size.depth.unwrap_or(1.0), closed: size.closed.unwrap_or(whole) }
    }

    /// The pieces between its sizes: where (0 to 1), from which cut to which,
    /// and whether straight.
    pub fn pieces(&self) -> Vec<(f32, f32, Cut, Cut, bool)> {
        let size = |at: f32, of: &TubeSize| TubeSize { at, ..*of };
        let own = TubeSize { at: 0.0, radius: self.shape.radius().unwrap_or(0.0), depth: None, closed: None, straight: false };
        let mut sizes = vec![size(0.0, self.sizes.first().unwrap_or(&own))];
        sizes.extend(self.sizes.iter().copied());
        sizes.push(size(1.0, self.sizes.last().unwrap_or(&own)));
        let mut out: Vec<(f32, f32, Cut, Cut, bool)> = Vec::new();
        for pair in sizes.windows(2).filter(|pair| pair[1].at > pair[0].at) {
            let (a, b) = (self.cut(&pair[0]), self.cut(&pair[1]));
            match out.last_mut() {
                // (One even piece after another is one.)
                Some(last) if last.1 == pair[0].at && last.2 == last.3 && a == b && last.3 == a => last.1 = pair[1].at,
                _ => out.push((pair[0].at, pair[1].at, a, b, pair[0].straight)),
            }
        }
        out
    }

    /// How many stages it is, ramps and all: each needs a node.
    pub(crate) fn stage_count(&self) -> usize {
        section_stages(std::slice::from_ref(self)).len()
    }

    /// Length of each half-pipe stage around this section (0 for tunnels).
    pub fn ramp(&self) -> f32 {
        self.shape.ramp(self.transition)
    }
}

fn default_transition() -> f32 {
    DEFAULT_TRANSITION
}

/// Which road-edge rails (invisible walls) a road leaf has: bits `0x400`
/// and `0x800` of its flags. main.rel `fn_1_19AE0` tests each bit before
/// its wall check (`fn_1_192E8`; contact bits `0x80000000` and
/// `0x40000000`), comparing the machine's segment-local x against the two
/// edges; retail road is almost all `0x0c00` (4212 of 4212+612+48+32
/// nodes), and plain `0x02000000` (no rails) runs on 8 courses. Raced
/// (2026-09-24, one-rail stretches): `0x400` is the left rail and `0x800`
/// the right, i.e. the machine's left and right, and the visual barriers'
/// -x and +x.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Rails {
    #[default]
    Both,
    Right,
    Left,
    None,
}

/// Leaf flag bit of the rail on the +x (`right`) road edge.
pub const RAIL_RIGHT: u32 = 0x800;
/// Leaf flag bit of the rail on the -x (`left`) road edge.
pub const RAIL_LEFT: u32 = 0x400;

impl Rails {
    /// The rails both `self` and `other` have.
    pub fn and(self, other: Rails) -> Rails {
        match self.bits() & other.bits() {
            bits if bits == RAIL_RIGHT | RAIL_LEFT => Rails::Both,
            RAIL_RIGHT => Rails::Right,
            RAIL_LEFT => Rails::Left,
            _ => Rails::None,
        }
    }

    pub fn bits(self) -> u32 {
        match self {
            Rails::Both => RAIL_RIGHT | RAIL_LEFT,
            Rails::Right => RAIL_RIGHT,
            Rails::Left => RAIL_LEFT,
            Rails::None => 0,
        }
    }

    /// Whether the edge on `side` (+1 right, -1 left) has a rail.
    pub fn has(self, side: f32) -> bool {
        self.bits() & if side > 0.0 { RAIL_RIGHT } else { RAIL_LEFT } != 0
    }
}

/// Road with other rails for lap distances `from..to` (see
/// [`GeneratedTrack::with_rails`]).
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct RailSection {
    pub from: f32,
    pub to: f32,
    pub rails: Rails,
    /// Kept in the layout but left off the track (the editor's Hide).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
}
/// Default length of each half-pipe stage around a tube section.
pub const DEFAULT_TRANSITION: f32 = 150.0;


/// Half-pipe leaf of retail Long Pipe's transitions (`0x00800c01` on
/// Cylinder Knot), and the child under it whose sy is the circle fraction
/// drawn (0.5 half, 1 whole). 134/134 retail half-pipe checkpoints compile
/// from the chain down to the half-pipe leaf; the child is not in the frame.
pub const HALF_PIPE_FLAGS: u32 = 0x0080_0c00;
pub const HALF_CYLINDER_FLAGS: u32 = 0x0080_0c01;
pub const HALF_PIPE_CHILD_FLAGS: u32 = 0x0000_0002;
/// Half-pipe leaves carry `+0x3c/+0x40` = 3.0 like retail road.
pub const HALF_PIPE_FIELD_3C_40: f32 = 3.0;

/// What a run of nodes is along a lap with shape sections.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum StageKind {
    Road,
    /// Half-pipe deepening from flat road (entering) or flattening out.
    Trough { entering: bool },
    /// Half-pipe closing from half a circle into the whole tube, or opening.
    Close { entering: bool },
    Tube,
    /// From one cut to another; the lap's surface `outside` or inside it.
    Cuts { from: Cut, to: Cut, straight: bool },
}

impl StageKind {
    /// The cut a fraction `u` along [`StageKind::Cuts`], on a road
    /// `road_width` wide.
    fn cut(self, u: f32, road_width: f32) -> Option<Cut> {
        let StageKind::Cuts { from, to, straight } = self else { return None };
        let u = if straight { u } else { u * u * (3.0 - 2.0 * u) };
        let width = |cut: Cut| if cut.width > 0.0 { cut.width } else { road_width };
        Some(Cut { width: width(from) + (width(to) - width(from)) * u, depth: from.depth + (to.depth - from.depth) * u, closed: from.closed + (to.closed - from.closed) * u })
    }
}

/// A stretch of lap distance with one kind of cross-section.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stage {
    pub from: f32,
    pub to: f32,
    /// The section's tube shape (road for road).
    pub shape: Shape,
    pub kind: StageKind,
    /// Road rails (both on tube stages).
    pub rails: Rails,
    /// Index of the profile stretch on this road stage, if any.
    pub profile: Option<u16>,
    /// The branches whose roads run beside this one here, in the order of
    /// their forks: at most two, the game follows three roads at one place.
    pub routes: [Option<RouteStage>; 2],
}

/// What a branch's own road (route B) is on a run of nodes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RouteStage {
    /// Index into [`GeneratedTrack::branch_sections`].
    pub branch: u16,
    /// Which part of the branch: 0 entry, 1 apart, 2 exit.
    pub part: u8,
    /// Its rails (`Branch::rails`; both elsewhere and while the roads overlap).
    pub rails: Rails,
    /// Index of its own profile stretch (`Branch::profiles`), if any.
    pub profile: Option<u16>,
    /// Its own tube stage (`Branch::sections`): road when it has none.
    pub kind: StageKind,
    /// That stage's tube shape (road for road).
    pub shape: Shape,
}

impl Stage {
    /// Plain road, both rails.
    fn plain(from: f32, to: f32, shape: Shape, kind: StageKind) -> Stage {
        Stage { from, to, shape, kind, rails: Rails::Both, profile: None, routes: [None; 2] }
    }

    /// Whether another road runs beside the lap's here.
    pub fn forked(&self) -> bool {
        self.routes[0].is_some()
    }

    /// Branch `index`'s road here.
    pub fn route(&self, index: usize) -> Option<&RouteStage> {
        self.routes.iter().flatten().find(|r| usize::from(r.branch) == index)
    }

    /// What of a stage makes the lap road's cross-section.
    fn own_road(&self) -> (Shape, StageKind, Option<u16>, f32) {
        (self.shape, self.kind, self.profile, if self.kind == StageKind::Road { 0.0 } else { self.from })
    }
}

/// Road leaf of a custom cross-section (main.rel `fn_1_1B2A4`; 674 retail
/// nodes on Loop Cross, Mobius Ring, Undulation, Surface Slide, Slim-line
/// Slits, Thunder Road, Spiral and Sonic Oval). The leaf is not a transform:
/// retail checkpoints compile from the chain above it (480/480). Its ty
/// channel, keyed over times 0…1000 for lateral −0.5…0.5 (tx), is the floor
/// height across the road, scaled by the parent chain's scale y, which
/// retail eases in and out along the stretch (Sonic Oval 0 → 10).
pub const PROFILE_FLAGS: u32 = 0x0020_0c00;

/// Retail profile leaves' `+0x3c/+0x40` (3.0 on most courses).
pub const PROFILE_FIELD_3C_40: f32 = 3.0;

/// A cross-section preset for [`ProfileSection`], as unit heights across the
/// road (lateral −0.5 left … 0.5 right, height 0 … 1).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProfileKind {
    /// The right edge rises (Sonic Oval's banked turns).
    #[default]
    BankRight,
    BankLeft,
    /// Both edges rise.
    Bowl,
    /// The middle rises (Mobius Ring).
    Hump,
    /// The middle sinks below the edges: a hump upside down.
    Valley,
}

impl ProfileKind {
    /// Keyframes of the unit profile over leaf time 0…1000 (lateral −0.5 … 0.5).
    fn keys(self) -> Vec<(f32, f32)> {
        match self {
            // Flat to the middle, then rising; retail Sonic Oval: 0 at 500, 0.8 at 1000.
            ProfileKind::BankRight => vec![(0.0, 0.0), (400.0, 0.0), (1000.0, 1.0)],
            ProfileKind::BankLeft => vec![(0.0, 1.0), (600.0, 0.0), (1000.0, 0.0)],
            ProfileKind::Bowl => vec![(0.0, 1.0), (300.0, 0.0), (700.0, 0.0), (1000.0, 1.0)],
            // Retail Mobius Ring: flat edges, plateau 450..550.
            ProfileKind::Hump => vec![(0.0, 0.0), (200.0, 0.0), (450.0, 1.0), (550.0, 1.0), (800.0, 0.0), (1000.0, 0.0)],
            ProfileKind::Valley => ProfileKind::Hump.keys().into_iter().map(|(t, h)| (t, -h)).collect(),
        }
    }

    /// The leaf's ty channel: the unit profile, smooth (Hermite) with
    /// tangents that keep each piece monotone.
    pub fn channel(self) -> Channel {
        let points = self.keys();
        let slope = |i: usize| {
            let (a, b) = (points[i.saturating_sub(1)], points[(i + 1).min(points.len() - 1)]);
            let (l, r) = (points[i].1 - a.1, b.1 - points[i].1);
            // Zero at plateaus and extrema; otherwise the chord slope.
            if i == 0 || i + 1 == points.len() || l * r <= 0.0 { 0.0 } else { (b.1 - a.1) / (b.0 - a.0) }
        };
        let keys = (0..points.len())
            .map(|i| Keyframe { interpolation: HERMITE, time: points[i].0, value: points[i].1, tangent_in: slope(i), tangent_out: slope(i) })
            .collect();
        Channel { keys }
    }

    /// Every kind, in the editor's order, with its name.
    pub const ALL: [(ProfileKind, &'static str); 5] = [
        (ProfileKind::BankRight, "bank right"),
        (ProfileKind::BankLeft, "bank left"),
        (ProfileKind::Bowl, "bowl"),
        (ProfileKind::Hump, "ridge"),
        (ProfileKind::Valley, "valley"),
    ];

    pub fn name(self) -> &'static str {
        Self::ALL.iter().find(|(k, _)| *k == self).map_or("?", |(_, n)| n)
    }

    /// Unit height at `lateral` (−0.5 left … 0.5 right).
    pub fn height(self, lateral: f32) -> f32 {
        self.channel().evaluate((lateral + 0.5).clamp(0.0, 1.0) * PROFILE_TIME, 0.0)
    }
}

/// Leaf time span of a profile's lateral −0.5…0.5, as retail.
const PROFILE_TIME: f32 = 1000.0;

/// A stretch of road `from..to` (lap distance) with a raised cross-section:
/// `kind` scaled to `height` units, eased in and out over `blend` at each end.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ProfileSection {
    pub from: f32,
    pub to: f32,
    #[serde(default)]
    pub kind: ProfileKind,
    pub height: f32,
    #[serde(default = "default_profile_blend")]
    pub blend: f32,
    /// Kept in the layout but left off the track (the editor's Hide).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
}

fn default_profile_blend() -> f32 {
    DEFAULT_PROFILE_BLEND
}

/// Default ease length at each end of a profile stretch.
pub const DEFAULT_PROFILE_BLEND: f32 = 100.0;

/// Tallest profile, in units (retail peaks: Sonic Oval 0.8 × 40 = 32).
pub const MAX_PROFILE_HEIGHT: f32 = 250.0;

impl ProfileSection {
    /// Profile strength (the scale y under the leaf) at lap distance `d`:
    /// 0 outside, `height` inside, smoothstep over `blend` at the ends.
    pub fn strength(&self, d: f32) -> f32 {
        let blend = self.blend.clamp(0.0, (self.to - self.from) / 2.0).max(1e-3);
        let edge = ((d - self.from).min(self.to - d) / blend).clamp(0.0, 1.0);
        self.height * edge * edge * (3.0 - 2.0 * edge)
    }
}

/// Consecutive nodes of one stage: their curve times and lap distances.
#[derive(Debug, Clone, PartialEq)]
pub struct Run {
    pub stage: Stage,
    pub nodes: std::ops::Range<usize>,
    pub times: (f32, f32),
    pub distances: (f32, f32),
    /// Where the lap road's tube stage or raised stretch in this run begins
    /// and ends, over all the runs it is cut into: curve times and distances.
    pub own: ((f32, f32), (f32, f32)),
    /// The same for each of `stage.routes`' stretches, in curve times.
    pub route_times: [(f32, f32); 2],
}

/// A run's segment chain: the frame (path [, roll], leaf) the checkpoints
/// follow, the leaf's flags and `+0x3c/+0x40`, and a half-pipe's child.
struct StageChain {
    frame: SegmentChain,
    leaf_flags: u32,
    leaf_tail: f32,
    child: Option<SegmentCurves>,
    /// A profile road's strength segment (scale y) and profile leaf, under
    /// the frame; the frame's last segment is then a path segment.
    profile: Option<(SegmentCurves, SegmentCurves)>,
    /// A junction's routes under the path (the frame's width then moves to
    /// their leaves; see `branch.rs`).
    routes: Vec<RouteChain>,
}

/// Shortest stretch of anything along a road, in lap units: a stretch needs
/// a node of its own, and nodes are about this far apart.
pub const MIN_SECTION: f32 = 50.0;
/// [`MIN_SECTION`] less what a sum of two distances rounds away.
pub(crate) const SHORTEST: f32 = MIN_SECTION - 0.01;

/// Largest tube radius: a sanity check, as the widest road is.
pub const MAX_RADIUS: f32 = 1000.0;

impl Shape {
    /// What a section can be, each at `radius` (a tunnel at retail's size).
    pub fn choices(radius: f32) -> [Shape; 5] {
        [
            Shape::Pipe { radius },
            Shape::Cylinder { radius },
            Shape::Tunnel { radius: TUNNEL_RADIUS, flat: TUNNEL_FLAT },
            Shape::HalfPipe { radius, outside: false },
            Shape::HalfPipe { radius, outside: true },
        ]
    }

    pub fn name(&self) -> &'static str {
        match self {
            Shape::Road => "Road",
            Shape::Pipe { .. } => "Pipe",
            Shape::Cylinder { .. } => "Cylinder",
            Shape::Tunnel { .. } => "Tunnel",
            Shape::HalfPipe { outside: false, .. } => "Half pipe",
            Shape::HalfPipe { outside: true, .. } => "Half cylinder",
        }
    }

    /// The same shape at another radius.
    pub fn sized(self, radius: f32) -> Shape {
        match self {
            Shape::Road => Shape::Road,
            Shape::Pipe { .. } => Shape::Pipe { radius },
            Shape::Cylinder { .. } => Shape::Cylinder { radius },
            Shape::Tunnel { flat, .. } => Shape::Tunnel { radius, flat },
            Shape::HalfPipe { outside, .. } => Shape::HalfPipe { radius, outside },
        }
    }

    /// Leaf translation that puts the driving surface on the layout curve:
    /// a pipe's axis is raised by r (driven on its floor), a cylinder's
    /// lowered by r (driven on its top).
    fn floor_offset(&self) -> f32 {
        match *self {
            Shape::Road => 0.0,
            Shape::Pipe { radius } | Shape::Tunnel { radius, .. } => radius,
            Shape::Cylinder { radius } => -radius,
            Shape::HalfPipe { radius, outside } => if outside { -radius } else { radius },
        }
    }

    /// Half-width of a tunnel's flat floor and ceiling; 0 otherwise.
    pub fn flat(&self) -> f32 {
        match *self {
            Shape::Tunnel { flat, .. } => flat,
            _ => 0.0,
        }
    }

    pub fn leaf_flags(&self) -> u32 {
        match self {
            Shape::Road => SEGMENT_FLAGS,
            Shape::Pipe { .. } => PIPE_FLAGS,
            Shape::Cylinder { .. } => CYLINDER_FLAGS,
            Shape::Tunnel { .. } => crate::curve::TUNNEL_FLAGS,
            Shape::HalfPipe { outside, .. } => if *outside { HALF_CYLINDER_FLAGS } else { HALF_PIPE_FLAGS },
        }
    }

    /// Whether it is driven on the outside.
    pub fn outside(&self) -> bool {
        matches!(self, Shape::Cylinder { .. } | Shape::HalfPipe { outside: true, .. })
    }

    /// Leaf `+0x3c/+0x40`: 6.0 on generated road, 0 on retail tubes.
    pub fn field_3c_40(&self) -> f32 {
        match self {
            Shape::Road => SEGMENT_FIELD_3C_40,
            Shape::HalfPipe { .. } => HALF_PIPE_FIELD_3C_40,
            _ => 0.0,
        }
    }

    /// Tube radius; `None` for road.
    pub fn radius(&self) -> Option<f32> {
        match *self {
            Shape::Road => None,
            Shape::Pipe { radius } | Shape::Cylinder { radius } | Shape::Tunnel { radius, .. } | Shape::HalfPipe { radius, .. } => Some(radius),
        }
    }

    /// `road`, `pipe`, `cylinder` or `tunnel`; the radius defaults to the
    /// retail one (a tunnel's flat part to Serial Gaps').
    pub fn parse(kind: &str, radius: Option<f32>) -> Result<Shape, GenerateError> {
        let shape = match kind {
            "road" => return Ok(Shape::Road),
            "pipe" => Shape::Pipe { radius: radius.unwrap_or(PIPE_RADIUS) },
            "cylinder" => Shape::Cylinder { radius: radius.unwrap_or(CYLINDER_RADIUS) },
            "tunnel" => Shape::Tunnel { radius: radius.unwrap_or(TUNNEL_RADIUS), flat: TUNNEL_FLAT },
            _ => return Err(GenerateError::Parameter("shape (road, pipe, cylinder or tunnel)")),
        };
        shape.check()?;
        Ok(shape)
    }

    /// A tube's radius lies in 10..=[`MAX_RADIUS`]; a tunnel's flat half-width in 0..=the same.
    pub fn check(&self) -> Result<(), GenerateError> {
        match self.radius() {
            Some(r) if !(r.is_finite() && (10.0..=MAX_RADIUS).contains(&r)) => Err(GenerateError::Parameter("radius (10 to 1000)")),
            _ if !(self.flat().is_finite() && (0.0..=MAX_RADIUS).contains(&self.flat())) => Err(GenerateError::Parameter("tunnel flat (0 to 1000)")),
            _ => Ok(()),
        }
    }

    /// Length of each half-pipe stage for a section with `transition`:
    /// tunnels are entered straight from road, as Serial Gaps' is.
    pub fn ramp(&self, transition: f32) -> f32 {
        if matches!(self, Shape::Tunnel { .. }) { 0.0 } else { transition }
    }
}

impl GeneratedTrack {
    /// Byte form for `gx_formats::coli_layout::append_generated_track`.
    /// The root carries control mask 4 (COURSE01 root 0); the road segment
    /// carries `SEGMENT_FLAGS` and `+0x3c/+0x40` = 6.0; path and roll
    /// segments are `PATH_SEGMENT_FLAGS` with zero `+0x3c/+0x40`.
    /// This track with its leaf segment given `shape`. Road keeps the chain
    /// as it is. A tube moves the road width off the leaf and ends the chain
    /// with a keyless leaf of scale (2·radius, 2·radius, 1): a single-segment
    /// track becomes path → leaf, path → roll → road becomes path → roll → leaf.
    /// A track is shaped once: reshaping a tube, or a chain the generator
    /// did not build (a road segment with more than a width channel), is
    /// refused.
    pub fn with_shape(mut self, shape: Shape) -> Result<GeneratedTrack, GenerateError> {
        shape.check()?;
        if shape == Shape::Road && self.shape == Shape::Road {
            return Ok(self);
        }
        if self.shape != Shape::Road || !self.sections.is_empty() {
            return Err(GenerateError::Parameter("shape (a track is shaped once)"));
        }
        if matches!(shape, Shape::Tunnel { .. } | Shape::HalfPipe { .. }) {
            return Err(GenerateError::Parameter("shape (a tunnel or half pipe is a section of a road lap)"));
        }
        self.chain = shaped_chain(&self.chain, shape)?;
        self.shape = shape;
        Ok(self)
    }

    /// This road track with tube `sections` (sorted, apart including their
    /// transitions, each at least [`MIN_SECTION`] long). Nodes take the
    /// stage holding their midpoint; the first and the last node must stay
    /// road (every retail lap starts and ends on road, where laps are
    /// counted), and every stage must hold a node.
    pub fn with_sections(mut self, sections: &[ShapeSection]) -> Result<GeneratedTrack, GenerateError> {
        if sections.is_empty() {
            return Ok(self);
        }
        if self.shape != Shape::Road || !self.sections.is_empty() {
            return Err(GenerateError::Parameter("sections (only on a road track, once)"));
        }
        let mut previous_end = 0.0;
        for section in sections {
            if section.shape.radius().is_none() {
                return Err(GenerateError::Parameter("section shape (pipe, cylinder, tunnel or half_pipe)"));
            }
            section.check()?;
            let ramp = 2.0 * section.shape.ramp(section.transition);
            let ordered = section.from.is_finite()
                && section.to.is_finite()
                && section.transition.is_finite()
                && section.transition >= 0.0
                && section.from - ramp > previous_end
                && section.to - section.from >= SHORTEST;
            if !ordered {
                return Err(GenerateError::Parameter(
                    "sections (sorted, apart including their transitions, at least 50 long, after the start)",
                ));
            }
            previous_end = section.to + ramp;
        }
        self.sections = sections.to_vec();
        let runs = self.runs();
        let stages: usize = sections.iter().map(ShapeSection::stage_count).sum();
        let ends_on_road = runs.first().is_some_and(|r| r.stage.kind == StageKind::Road)
            && runs.last().is_some_and(|r| r.stage.kind == StageKind::Road);
        if !ends_on_road || runs.iter().filter(|r| r.stage.kind != StageKind::Road).count() != stages {
            return Err(GenerateError::Parameter(
                "sections (every stage needs a node, and the first and last nodes must stay road)",
            ));
        }
        for run in &runs {
            self.stage_chain(run)?;
        }
        Ok(self)
    }

    /// The tube sections (see [`GeneratedTrack::with_sections`]).
    pub fn shape_sections(&self) -> &[ShapeSection] {
        &self.sections
    }

    /// This road track with other rails on stretches of road (sorted, apart,
    /// each at least [`MIN_SECTION`] long, clear of tube sections and their
    /// transitions). The first and the last node keep both rails: every
    /// retail lap ends on a `0x02000c00` road node.
    pub fn with_rails(mut self, rails: &[RailSection]) -> Result<GeneratedTrack, GenerateError> {
        if rails.is_empty() {
            return Ok(self);
        }
        if self.shape != Shape::Road || !self.rails.is_empty() {
            return Err(GenerateError::Parameter("rails (only on a road track, once)"));
        }
        let lap = self.lap_length();
        let stages = self.stages();
        let mut previous_end = 0.0;
        for rail in rails {
            let ordered = rail.from.is_finite()
                && rail.to.is_finite()
                && rail.from > previous_end
                && rail.to <= lap
                && rail.to - rail.from >= SHORTEST;
            if !ordered {
                return Err(GenerateError::Parameter("rails (sorted, apart, at least 50 long, within the lap)"));
            }
            if stages.iter().any(|s| s.from < rail.to && rail.from < s.to) {
                return Err(GenerateError::Parameter("rails (only on road, clear of tube sections)"));
            }
            previous_end = rail.to;
        }
        self.rails = rails.to_vec();
        let runs = self.runs();
        let ends = runs.first().is_some_and(|r| r.stage.rails == Rails::Both) && runs.last().is_some_and(|r| r.stage.rails == Rails::Both);
        let expected = rails.iter().filter(|r| r.rails != Rails::Both).count();
        if !ends || runs.iter().filter(|r| r.stage.rails != Rails::Both).count() != expected {
            return Err(GenerateError::Parameter("rails (every stretch needs a node, and the first and last nodes keep both rails)"));
        }
        Ok(self)
    }

    /// The rail stretches (see [`GeneratedTrack::with_rails`]).
    pub fn rail_sections(&self) -> &[RailSection] {
        &self.rails
    }

    /// Raise the road's cross-section over `profiles` (sorted, apart, each
    /// at least [`MIN_SECTION`] long, on road clear of tube sections, and
    /// leaving the first and last nodes plain road). Each stretch becomes
    /// its own COLI chain: path → strength (scale y) → [`PROFILE_FLAGS`] leaf.
    pub fn with_profiles(mut self, profiles: &[ProfileSection]) -> Result<GeneratedTrack, GenerateError> {
        if profiles.is_empty() {
            return Ok(self);
        }
        if self.shape != Shape::Road || !self.profiles.is_empty() {
            return Err(GenerateError::Parameter("profiles (only on a road track, once)"));
        }
        let lap = self.lap_length();
        let stages = self.stages();
        let mut previous_end = 0.0;
        for profile in profiles {
            let ordered = profile.from.is_finite()
                && profile.to.is_finite()
                && profile.from > previous_end
                && profile.to < lap
                && profile.to - profile.from >= SHORTEST;
            if !ordered {
                return Err(GenerateError::Parameter("profiles (sorted, apart, at least 50 long, inside the lap)"));
            }
            if !(profile.height.is_finite() && profile.height.abs() <= MAX_PROFILE_HEIGHT && profile.blend.is_finite() && profile.blend >= 0.0) {
                return Err(GenerateError::Parameter("profiles (height within ±250, blend ≥ 0)"));
            }
            if stages.iter().any(|s| s.from < profile.to && profile.from < s.to) {
                return Err(GenerateError::Parameter("profiles (only on road, clear of tube sections)"));
            }
            previous_end = profile.to;
        }
        self.profiles = profiles.to_vec();
        let runs = self.runs();
        let ends = runs.first().is_some_and(|r| r.stage.profile.is_none()) && runs.last().is_some_and(|r| r.stage.profile.is_none());
        let mut seen: Vec<u16> = runs.iter().filter_map(|r| r.stage.profile).collect();
        seen.dedup();
        if !ends || seen.len() != profiles.len() {
            return Err(GenerateError::Parameter("profiles (every stretch needs a node, and the first and last nodes stay plain road)"));
        }
        Ok(self)
    }

    /// The profile stretches (see [`GeneratedTrack::with_profiles`]).
    pub fn profile_sections(&self) -> &[ProfileSection] {
        &self.profiles
    }

    /// The profile stretches as built: `from..to` snapped to the lap
    /// distances of their node runs, so each eases in from and out to flat
    /// road exactly where its COLI chain starts and ends.
    pub fn built_profiles(&self) -> Vec<ProfileSection> {
        if self.profiles.is_empty() {
            return Vec::new();
        }
        let mut built: Vec<ProfileSection> = self.runs().iter().filter_map(|run| self.built_profile(run)).collect();
        built.dedup();
        built
    }

    /// The raised stretch of the lap road `run` lies in, as built.
    fn built_profile(&self, run: &Run) -> Option<ProfileSection> {
        let profile = self.profiles.get(usize::from(run.stage.profile?))?;
        let (from, to) = run.own.1;
        Some(ProfileSection { from, to, ..*profile })
    }

    /// A profile run's strength segment and leaf: the strength keyed at
    /// the run's node times (Hermite, slopes from neighbouring nodes), and
    /// the leaf's lateral (tx) and unit profile (ty) over 0…1000, as retail.
    fn profile_segments(&self, profile: &ProfileSection, run: &Run) -> (SegmentCurves, SegmentCurves) {
        let road = self.road_checkpoints();
        let mut points: Vec<(f32, f32)> = vec![(run.times.0, run.distances.0)];
        points.extend(road[run.nodes.clone()].iter().map(|r| (r.t1, r.distance_end)));
        let built = ProfileSection { from: run.own.1.0, to: run.own.1.1, ..*profile };
        let values: Vec<f32> = points.iter().map(|&(_, d)| built.strength(d)).collect();
        let keys = (0..points.len())
            .map(|i| {
                let (a, b) = (i.saturating_sub(1), (i + 1).min(points.len() - 1));
                let dt = (points[b].0 - points[a].0).max(1e-6);
                let slope = (values[b] - values[a]) / dt;
                Keyframe { interpolation: HERMITE, time: points[i].0, value: values[i], tangent_in: slope, tangent_out: slope }
            })
            .collect();
        let mut strength = SegmentCurves::default();
        strength.channels[1] = Channel { keys };
        let mut leaf = SegmentCurves::default();
        let linear = |time, value| Keyframe { interpolation: 1, time, value, tangent_in: 0.0, tangent_out: 0.0 };
        leaf.channels[6] = Channel { keys: vec![linear(0.0, -0.5), linear(PROFILE_TIME, 0.5)] };
        leaf.channels[7] = profile.kind.channel();
        (strength, leaf)
    }

    /// Each node's shape: its stage's section shape (road on road).
    pub fn node_shapes(&self) -> Vec<Shape> {
        let mut shapes = vec![Shape::Road; self.times.len().saturating_sub(1)];
        for run in self.runs() {
            for k in run.nodes.clone() {
                shapes[k] = if run.stage.kind == StageKind::Road { self.shape } else { run.stage.shape };
            }
        }
        shapes
    }

    fn road_checkpoints(&self) -> Vec<CompiledCheckpoint> {
        let mut distance = 0.0;
        self.times
            .windows(2)
            .map(|pair| {
                let record = compile(&self.chain, pair[0], pair[1], distance);
                distance = record.distance_end;
                record
            })
            .collect()
    }

    /// The stages of the lap, in order, not counting road.
    fn stages(&self) -> Vec<Stage> {
        section_stages(&self.sections)
    }
}

/// The tube stages of `sections` (two half-pipe stages, the tube, two more;
/// a tunnel is its tube alone), in order, in the sections' own distances.
pub(crate) fn section_stages(sections: &[ShapeSection]) -> Vec<Stage> {
    {
        let mut stages = Vec::new();
        for section in sections {
            let (t, shape) = (section.shape.ramp(section.transition), section.shape);
            let stage = |from: f32, to: f32, kind| Stage::plain(from, to, shape, kind);
            if !section.is_even() {
                let pieces = section.pieces();
                let cuts = |stages: &mut Vec<Stage>, from: f32, to: f32, a: Cut, b: Cut, straight: bool| stages.push(stage(from, to, StageKind::Cuts { from: a, to: b, straight }));
                let half = |cut: Cut| Cut { closed: 0.5, ..cut };
                let flat = Cut { width: 0.0, depth: 0.0, closed: 0.5 };
                // (A half pipe that is open where it begins has one ramp, as
                // long as the two of a tube.)
                if let (true, Some(first)) = (t > 0.0, pieces.first()) {
                    if first.2.closed > 0.5 {
                        cuts(&mut stages, section.from - 2.0 * t, section.from - t, flat, half(first.2), true);
                        cuts(&mut stages, section.from - t, section.from, half(first.2), first.2, true);
                    } else {
                        cuts(&mut stages, section.from - 2.0 * t, section.from, flat, first.2, true);
                    }
                }
                let at = |f: f32| section.from + (section.to - section.from) * f;
                for (from, to, a, b, straight) in &pieces {
                    // (All of one size, it is the plain tube of that size.)
                    let plain = shape.sized(a.width / 2.0);
                    if a == b && !matches!(shape, Shape::HalfPipe { .. }) {
                        stages.push(Stage::plain(at(*from), at(*to), plain, StageKind::Tube));
                        continue;
                    }
                    cuts(&mut stages, at(*from), at(*to), *a, *b, *straight);
                }
                if let (true, Some(last)) = (t > 0.0, pieces.last()) {
                    if last.3.closed > 0.5 {
                        cuts(&mut stages, section.to, section.to + t, last.3, half(last.3), true);
                        cuts(&mut stages, section.to + t, section.to + 2.0 * t, half(last.3), flat, true);
                    } else {
                        cuts(&mut stages, section.to, section.to + 2.0 * t, last.3, flat, true);
                    }
                }
                continue;
            }
            if t > 0.0 {
                stages.push(stage(section.from - 2.0 * t, section.from - t, StageKind::Trough { entering: true }));
                stages.push(stage(section.from - t, section.from, StageKind::Close { entering: true }));
            }
            stages.push(stage(section.from, section.to, StageKind::Tube));
            if t > 0.0 {
                stages.push(stage(section.to, section.to + t, StageKind::Close { entering: false }));
                stages.push(stage(section.to + t, section.to + 2.0 * t, StageKind::Trough { entering: false }));
            }
        }
        stages
    }
}

/// What a tube stage's leaf is under its frame: the path segment lifting a
/// tunnel's axis, the leaf, its flags and `+0x3c/+0x40`, and a half-pipe's
/// child. The same segments as the lap's tube stages
/// ([`GeneratedTrack::stage_chain`]), for a route B stage over curve times
/// `times` on a road `width` wide.
pub(crate) struct TubeLeaf {
    pub lift: Option<SegmentCurves>,
    pub leaf: SegmentCurves,
    pub flags: u32,
    pub tail: f32,
    pub child: Option<SegmentCurves>,
}

pub(crate) fn tube_leaf(kind: StageKind, shape: Shape, times: (f32, f32), width: f32) -> Option<TubeLeaf> {
    let radius = shape.radius()?;
    let (t0, t1) = times;
    let key = |t: f32, value: f32, slope: f32| Keyframe { interpolation: 1, time: t, value, tangent_in: slope, tangent_out: slope };
    let ramp = |from: f32, to: f32| {
        let slope = (to - from) / (t1 - t0).max(1e-6);
        Channel { keys: vec![key(t0, from, slope), key(t1, to, slope)] }
    };
    let half_flags = if shape.outside() { HALF_CYLINDER_FLAGS } else { HALF_PIPE_FLAGS };
    let child = |fraction: Channel| {
        let mut child = SegmentCurves { statics: [1.0, 0.5, 1.0, 0.0, 0.0, 0.0, 0.0, -0.5, 0.0], ..Default::default() };
        child.channels[1] = fraction;
        child
    };
    let (depth, offset) = (2.0 * radius, shape.floor_offset());
    let mut leaf = SegmentCurves::default();
    Some(match kind {
        StageKind::Road => return None,
        StageKind::Cuts { straight, .. } => {
            let (a, b) = (kind.cut(0.0, width)?, kind.cut(1.0, width)?);
            // Set where it stays, keyed where it changes: Hermite keys with
            // level ends are the ease of `StageKind::cut`.
            let put = |segment: &mut SegmentCurves, channel: usize, from: f32, to: f32| {
                if from == to {
                    segment.statics[channel] = from;
                } else if straight {
                    segment.channels[channel] = ramp(from, to);
                } else {
                    segment.channels[channel] = Channel { keys: vec![key(t0, from, 0.0), key(t1, to, 0.0)] };
                }
            };
            let side = if shape.outside() { -0.5 } else { 0.5 };
            put(&mut leaf, 0, a.width, b.width);
            put(&mut leaf, 1, a.depth, b.depth);
            put(&mut leaf, 7, side * a.depth, side * b.depth);
            let whole = !matches!(shape, Shape::HalfPipe { .. }) && a.closed == 1.0 && b.closed == 1.0;
            if whole {
                return Some(TubeLeaf { lift: None, leaf, flags: shape.leaf_flags(), tail: shape.field_3c_40(), child: None });
            }
            let mut open = child(Channel::default());
            put(&mut open, 1, a.closed, b.closed);
            TubeLeaf { lift: None, leaf, flags: half_flags, tail: HALF_PIPE_FIELD_3C_40, child: Some(open) }
        }
        StageKind::Tube => {
            if let Shape::Tunnel { flat, .. } = shape {
                let mut lift = SegmentCurves::default();
                lift.statics[7] = radius;
                leaf.statics[..3].fill(depth);
                leaf.statics[6] = flat;
                TubeLeaf { lift: Some(lift), leaf, flags: crate::curve::TUNNEL_FLAGS, tail: shape.field_3c_40(), child: None }
            } else {
                leaf.statics[0] = depth;
                leaf.statics[1] = depth;
                leaf.statics[2] = 1.0;
                leaf.statics[7] = offset;
                TubeLeaf { lift: None, leaf, flags: shape.leaf_flags(), tail: shape.field_3c_40(), child: None }
            }
        }
        StageKind::Trough { entering } => {
            let (a, b) = if entering { (0.0, 1.0) } else { (1.0, 0.0) };
            leaf.channels[0] = ramp(width + (depth - width) * a, width + (depth - width) * b);
            leaf.channels[1] = ramp(depth * a, depth * b);
            leaf.channels[7] = ramp(offset * a, offset * b);
            TubeLeaf { lift: None, leaf, flags: half_flags, tail: HALF_PIPE_FIELD_3C_40, child: Some(child(Channel::default())) }
        }
        StageKind::Close { entering } => {
            leaf.statics[0] = depth;
            leaf.statics[1] = depth;
            leaf.statics[7] = offset;
            let fraction = if entering { ramp(0.5, 1.0) } else { ramp(1.0, 0.5) };
            TubeLeaf { lift: None, leaf, flags: half_flags, tail: HALF_PIPE_FIELD_3C_40, child: Some(child(fraction)) }
        }
    })
}

/// The cross-section of tube stage `kind` of `shape`, a fraction `u` along
/// it, on a road `road_width` wide, with the floor `lift` below the frame.
fn tube_profile(kind: StageKind, shape: Shape, u: f32, road_width: f32, lift: f32) -> Option<Profile> {
    let radius = shape.radius()?;
    let diameter = 2.0 * radius;
    let (width, depth, fraction) = match kind {
        StageKind::Road => return None,
        StageKind::Cuts { .. } => kind.cut(u, road_width).map(|c| (c.width, c.depth, c.closed))?,
        StageKind::Trough { entering } => {
            let u = if entering { u } else { 1.0 - u };
            (road_width + (diameter - road_width) * u, diameter * u, 0.5)
        }
        StageKind::Close { entering } => (diameter, diameter, 0.5 + 0.5 * if entering { u } else { 1.0 - u }),
        StageKind::Tube => (diameter, diameter, 1.0),
    };
    Some(Profile { width, depth, fraction, around: if shape.outside() { -1.0 } else { 1.0 }, lift, flat: shape.flat() })
}

impl GeneratedTrack {
    /// Node runs of one stage, in order, by node midpoint on the road curve.
    /// Without sections, the whole lap is one run of the track's shape.
    pub fn runs(&self) -> Vec<Run> {
        let road = self.road_checkpoints();
        let whole = Stage::plain(0.0, f32::INFINITY, self.shape, if self.shape == Shape::Road { StageKind::Road } else { StageKind::Tube });
        let stages = self.stages();
        let road_stage = Stage::plain(0.0, 0.0, Shape::Road, StageKind::Road);
        let mut runs: Vec<Run> = Vec::new();
        for (k, record) in road.iter().enumerate() {
            let mid = (record.distance_start + record.distance_end) / 2.0;
            let mut stage = if self.sections.is_empty() {
                whole
            } else {
                stages.iter().copied().find(|s| (s.from..s.to).contains(&mid)).unwrap_or(road_stage)
            };
            if stage.kind == StageKind::Road {
                stage.rails = self.rails.iter().find(|r| (r.from..r.to).contains(&mid)).map_or(Rails::Both, |r| r.rails);
                stage.profile = self.profiles.iter().position(|p| (p.from..p.to).contains(&mid)).map(|i| i as u16);
            }
            // The branches whose roads run here (those laid as ground are
            // no part of the course's graph).
            let real = self.branches.iter().enumerate().filter(|(i, b)| (b.from..b.to).contains(&mid) && !self.is_ground(*i));
            for (slot, (i, branch)) in stage.routes.iter_mut().zip(real) {
                let (a, b) = self.branch_apart.get(i).copied().unwrap_or((f32::INFINITY, f32::INFINITY));
                let mut route = RouteStage { branch: i as u16, part: if mid < a { 0 } else if mid < b { 1 } else { 2 }, rails: Rails::Both, profile: None, kind: StageKind::Road, shape: Shape::Road };
                // Its own stretches, where the roads are apart: by how far
                // along it this node's middle is.
                if route.part == 1
                    && let Some(d) = self.route_distance(i, (record.t0 + record.t1) / 2.0)
                {
                    route.rails = branch.rails.iter().find(|r| (r.from..r.to).contains(&d)).map_or(Rails::Both, |r| r.rails);
                    // A gap has no rails either.
                    if branch.gaps.iter().any(|g| (g.from..g.to).contains(&d)) {
                        route.rails = Rails::None;
                    }
                    route.profile = branch.profiles.iter().position(|p| (p.from..p.to).contains(&d)).map(|p| p as u16);
                    if let Some(tube) = section_stages(&branch.sections).into_iter().find(|s| (s.from..s.to).contains(&d)) {
                        (route.kind, route.shape) = (tube.kind, tube.shape);
                    }
                }
                route.rails = route.rails.and(self.open_to_ground(Some(i), mid)).and(self.open_to_roads(Some(i), (record.distance_start, record.distance_end)));
                *slot = Some(route);
            }
            if stage.kind == StageKind::Road {
                stage.rails = stage.rails.and(self.open_to_ground(None, mid));
                // (The lap's first and last node keep both: laps do not
                // count otherwise.)
                if k > 0 && k + 1 < road.len() {
                    stage.rails = stage.rails.and(self.open_to_roads(None, (record.distance_start, record.distance_end)));
                }
            }
            match runs.last_mut() {
                Some(run) if run.stage == stage => {
                    run.nodes.end = k + 1;
                    run.times.1 = record.t1;
                    run.distances.1 = record.distance_end;
                }
                _ => runs.push(Run {
                    stage,
                    nodes: k..k + 1,
                    times: (record.t0, record.t1),
                    distances: (record.distance_start, record.distance_end),
                    own: Default::default(),
                    route_times: Default::default(),
                }),
            }
        }
        // A tube stage or raised stretch may be cut into several runs by
        // what happens on another road: it eases over its whole length.
        for i in 0..runs.len() {
            let span = |same: &dyn Fn(&Stage) -> bool| {
                let first = (0..i).rev().take_while(|&j| same(&runs[j].stage)).last().unwrap_or(i);
                let last = (i + 1..runs.len()).take_while(|&j| same(&runs[j].stage)).last().unwrap_or(i);
                ((runs[first].times.0, runs[last].times.1), (runs[first].distances.0, runs[last].distances.1))
            };
            let stage = runs[i].stage;
            let own = if stage.kind == StageKind::Road && stage.profile.is_none() { (runs[i].times, runs[i].distances) } else { span(&|s| s.own_road() == stage.own_road()) };
            let route_times = stage.routes.map(|route| match route {
                Some(r) if r.kind != StageKind::Road || r.profile.is_some() => {
                    span(&|s| s.route(usize::from(r.branch)).is_some_and(|o| (o.kind, o.shape, o.profile) == (r.kind, r.shape, r.profile))).0
                }
                _ => runs[i].times,
            });
            (runs[i].own, runs[i].route_times) = (own, route_times);
        }
        runs
    }

    /// The chain a run's nodes follow.
    fn stage_chain(&self, run: &Run) -> Result<StageChain, GenerateError> {
        let shape = run.stage.shape;
        let key = |t: f32, value: f32, slope: f32| Keyframe { interpolation: 1, time: t, value, tangent_in: slope, tangent_out: slope };
        let (t0, t1) = run.own.0;
        let ramp = |from: f32, to: f32| {
            let slope = (to - from) / (t1 - t0).max(1e-6);
            Channel { keys: vec![key(t0, from, slope), key(t1, to, slope)] }
        };
        let half_flags = if shape.outside() { HALF_CYLINDER_FLAGS } else { HALF_PIPE_FLAGS };
        let child = |fraction: Channel| {
            let mut child = SegmentCurves { statics: [1.0, 0.5, 1.0, 0.0, 0.0, 0.0, 0.0, -0.5, 0.0], ..Default::default() };
            child.channels[1] = fraction;
            child
        };
        if run.stage.forked() {
            return Ok(StageChain {
                frame: self.chain.clone(),
                leaf_flags: ROUTE_LEAF_FLAGS,
                leaf_tail: self.shape.field_3c_40(),
                child: None,
                profile: None,
                routes: self.route_chains_for(run)?,
            });
        }
        Ok(match run.stage.kind {
            StageKind::Road => match run.stage.profile.and_then(|i| self.profiles.get(usize::from(i))) {
                Some(profile) => StageChain {
                    frame: self.chain.clone(),
                    leaf_flags: PROFILE_FLAGS & !Rails::Both.bits() | run.stage.rails.bits(),
                    leaf_tail: PROFILE_FIELD_3C_40,
                    child: None,
                    profile: Some(self.profile_segments(profile, run)),
                    routes: Vec::new(),
                },
                None => StageChain {
                    frame: self.chain.clone(),
                    leaf_flags: self.shape.leaf_flags() & !Rails::Both.bits() | run.stage.rails.bits(),
                    leaf_tail: self.shape.field_3c_40(),
                    child: None,
                    profile: None,
                    routes: Vec::new(),
                },
            },
            StageKind::Tube if self.sections.is_empty() => StageChain {
                frame: self.chain.clone(),
                leaf_flags: shape.leaf_flags(),
                leaf_tail: shape.field_3c_40(),
                child: None,
                profile: None,
                    routes: Vec::new(),
            },
            StageKind::Tube => StageChain {
                frame: shaped_chain(&self.chain, shape)?,
                leaf_flags: shape.leaf_flags(),
                leaf_tail: shape.field_3c_40(),
                child: None,
                profile: None,
                    routes: Vec::new(),
            },
            StageKind::Cuts { .. } => {
                let tube = tube_leaf(run.stage.kind, shape, run.own.0, self.chain.width(t0)).ok_or(GenerateError::Parameter("section shape"))?;
                let mut frame = path_of(&self.chain)?;
                frame.segments.push(tube.leaf);
                StageChain { frame, leaf_flags: tube.flags, leaf_tail: tube.tail, child: tube.child, profile: None, routes: Vec::new() }
            }
            StageKind::Trough { entering } => {
                let (width, depth, offset) = (self.chain.width(t0), 2.0 * shape.radius().unwrap_or(0.0), shape.floor_offset());
                let (a, b) = if entering { (0.0, 1.0) } else { (1.0, 0.0) };
                let mut leaf = SegmentCurves::default();
                leaf.channels[0] = ramp(width + (depth - width) * a, width + (depth - width) * b);
                leaf.channels[1] = ramp(depth * a, depth * b);
                leaf.channels[7] = ramp(offset * a, offset * b);
                let mut frame = path_of(&self.chain)?;
                frame.segments.push(leaf);
                StageChain { frame, leaf_flags: half_flags, leaf_tail: HALF_PIPE_FIELD_3C_40, child: Some(child(Channel::default())), profile: None, routes: Vec::new() }
            }
            StageKind::Close { entering } => {
                let (depth, offset) = (2.0 * shape.radius().unwrap_or(0.0), shape.floor_offset());
                let mut leaf = SegmentCurves::default();
                leaf.statics[0] = depth;
                leaf.statics[1] = depth;
                leaf.statics[7] = offset;
                let mut frame = path_of(&self.chain)?;
                frame.segments.push(leaf);
                let fraction = if entering { ramp(0.5, 1.0) } else { ramp(1.0, 0.5) };
                StageChain { frame, leaf_flags: half_flags, leaf_tail: HALF_PIPE_FIELD_3C_40, child: Some(child(fraction)), profile: None, routes: Vec::new() }
            }
        })
    }

    pub fn to_graph(&self) -> GeneratedGraph {
        let (records, track_length) = self.checkpoints();
        let runs = self.runs();
        // with_sections checked every stage chain.
        let stages: Vec<StageChain> = runs.iter().map(|run| self.stage_chain(run).expect("stage chains are checked by with_sections")).collect();
        let mut chains: Vec<Vec<GeneratedSegment>> = stages.iter().map(stage_segments).collect();
        let mut routes: Vec<Vec<Vec<GeneratedSegment>>> = stages.iter().map(route_segments).collect();
        let mut flags = vec![CHECKPOINT_FLAGS; records.len()];
        if self.has_ground() {
            for ((run, chain), routes) in runs.iter().zip(&mut chains).zip(&mut routes) {
                if run.stage.forked() {
                    let roads = routes.len();
                    let Some(floor) = self.hover_floor_beside(run, roads) else { continue };
                    routes.insert(roads - 1, floor);
                } else if run.stage.kind == StageKind::Road && run.stage.profile.is_some() {
                    // Beside its road, which comes after it: for the game the
                    // last piece is where the road is.
                    routes.push(chain.split_off(chain.len() - 2));
                    routes.insert(0, ground::hover_floor(1));
                } else if run.stage.kind == StageKind::Road {
                    chain.extend(ground::hover_floor(chain.len()));
                } else {
                    continue;
                }
                // (And the node after them, for a machine that comes from there.)
                let to = (run.nodes.end + 1).min(flags.len());
                flags[run.nodes.start..to].fill(ground::HOVER_CHECKPOINT_FLAGS);
            }
        }
        let (records, extra) = self.junction_records(records);
        let segments = chains.remove(0);
        let node_chains = if runs.len() == 1 {
            Vec::new()
        } else {
            runs.iter().enumerate().flat_map(|(index, run)| std::iter::repeat_n(index as u16, run.nodes.len())).collect()
        };
        let graph = GeneratedGraph {
            segments,
            grid: grid_lists(&records, &extra),
            checkpoints: records.iter().zip(&flags).map(|(record, flags)| record.to_bytes(*flags)).collect(),
            track_length,
            extra_chains: chains,
            node_chains,
            routes: if routes.iter().any(|r| !r.is_empty()) { routes } else { Vec::new() },
            extra_checkpoints: if extra.iter().any(|e| !e.is_empty()) {
                extra.iter().zip(&flags).map(|(e, flags)| e.iter().map(|record| record.to_bytes(*flags)).collect()).collect()
            } else {
                Vec::new()
            },
        };
        self.in_short_chains(graph)
    }

    /// `graph` with no more curve keys in a channel than were ever raced
    /// ([`crate::layout::MAX_CURVE_KEYS`]): a chain with more keeps only the
    /// keys its own nodes need, and is repeated for the next nodes when that
    /// is not enough, as retail courses are made of many short chains. The
    /// road is the same.
    fn in_short_chains(&self, graph: GeneratedGraph) -> GeneratedGraph {
        const MOST: usize = crate::layout::MAX_CURVE_KEYS;
        let keys = |chain: &[GeneratedSegment]| chain.iter().flat_map(|s| &s.channels).map(Vec::len).max().unwrap_or(0);
        let all = std::iter::once(&graph.segments).chain(&graph.extra_chains);
        if all.clone().all(|chain| keys(chain) <= MOST) {
            return graph;
        }
        let time = |key: &[u8; 20]| f32::from_be_bytes([key[4], key[5], key[6], key[7]]);
        let cut = |chain: &[GeneratedSegment], t0: f32, t1: f32| -> Vec<GeneratedSegment> {
            let mut chain = chain.to_vec();
            for segment in &mut chain {
                // (A raised leaf's curves run across the road.)
                let flags = u32::from_be_bytes([segment.fields[0], segment.fields[1], segment.fields[2], segment.fields[3]]);
                if flags & PROFILE_FLAGS & crate::curve::SHAPE_MASK != 0 {
                    continue;
                }
                for channel in &mut segment.channels {
                    let from = channel.partition_point(|k| time(k) <= t0).saturating_sub(1);
                    let to = (channel.partition_point(|k| time(k) < t1) + 1).min(channel.len());
                    *channel = channel[from..to.max(from)].to_vec();
                }
            }
            chain
        };
        let chains: Vec<&Vec<GeneratedSegment>> = all.collect();
        let of = |node: usize| graph.node_chains.get(node).map_or(0, |&c| usize::from(c));
        let nodes = graph.checkpoints.len();
        let (mut out, mut routes, mut node_chains) = (Vec::new(), Vec::new(), Vec::with_capacity(nodes));
        let mut from = 0;
        while from < nodes {
            let chain = of(from);
            let end = (from..nodes).find(|&n| of(n) != chain).unwrap_or(nodes);
            // As many of the chain's nodes as its keys allow.
            let made = |to: usize| {
                let (t0, t1) = (self.times[from], self.times[to]);
                let own: Vec<Vec<GeneratedSegment>> = graph.routes.get(chain).map_or(Vec::new(), |r| r.iter().map(|route| cut(route, t0, t1)).collect());
                (cut(chains[chain], t0, t1), own)
            };
            let fits = |to: usize| {
                let (main, own) = made(to);
                keys(&main) <= MOST && own.iter().all(|route| keys(route) <= MOST)
            };
            let mut to = end;
            while to > from + 1 && !fits(to) {
                to = from + (to - from).div_ceil(2);
            }
            let (main, own) = made(to);
            node_chains.extend(std::iter::repeat_n(out.len() as u16, to - from));
            out.push(main);
            routes.push(own);
            from = to;
        }
        let first = out.remove(0);
        GeneratedGraph {
            segments: first,
            node_chains: if out.is_empty() { Vec::new() } else { node_chains },
            extra_chains: out,
            routes: if graph.routes.is_empty() { Vec::new() } else { routes },
            ..graph
        }
    }

    pub fn checkpoints(&self) -> (Vec<CompiledCheckpoint>, f32) {
        if self.sections.is_empty() {
            let records = self.road_checkpoints();
            let distance = records.last().map_or(0.0, |record| record.distance_end);
            return (records, distance);
        }
        let mut distance = 0.0;
        let mut records = Vec::with_capacity(self.times.len());
        for run in self.runs() {
            let frame = self.stage_chain(&run).expect("stage chains are checked by with_sections").frame;
            for k in run.nodes {
                let record = compile(&frame, self.times[k], self.times[k + 1], distance);
                distance = record.distance_end;
                records.push(record);
            }
        }
        (records, distance)
    }
}

/// The path (and roll) of a generated road chain: its width moved off the
/// leaf, or the width-only road segment of a banked chain dropped.
fn path_of(chain: &SegmentChain) -> Result<SegmentChain, GenerateError> {
    let mut chain = chain.clone();
    if chain.segments.len() == 1 {
        chain.segments[0].channels[0] = Channel::default();
    } else {
        // Both constructors give the banked road segment only a width channel.
        let width_only = chain.segments.last().is_some_and(|road| road.channels[1..].iter().all(|c| c.keys.is_empty()));
        if !width_only {
            return Err(GenerateError::Parameter("shape (the road segment carries more than its width)"));
        }
        chain.segments.pop();
    }
    Ok(chain)
}

/// `chain` with its leaf given `shape`: road keeps it; a tube ends the path
/// with a keyless leaf of scale (2r, 2r, 1) and floor translation (see
/// [`Shape`]): path → leaf, or path → roll → leaf.
fn shaped_chain(chain: &SegmentChain, shape: Shape) -> Result<SegmentChain, GenerateError> {
    let Some(radius) = shape.radius() else { return Ok(chain.clone()) };
    let mut chain = path_of(chain)?;
    if let Shape::Tunnel { flat, .. } = shape {
        // The axis is lifted by a path segment (a proven translation); the
        // leaf's translation x is the flat half-width, as in Serial Gaps.
        let mut lift = SegmentCurves::default();
        lift.statics[7] = radius;
        chain.segments.push(lift);
        let mut leaf = SegmentCurves::default();
        leaf.statics[..3].fill(2.0 * radius);
        leaf.statics[6] = flat;
        chain.segments.push(leaf);
        chain.leaf_flags = crate::curve::TUNNEL_FLAGS;
        return Ok(chain);
    }
    let mut leaf = SegmentCurves::default();
    leaf.statics[0] = 2.0 * radius;
    leaf.statics[1] = 2.0 * radius;
    leaf.statics[2] = 1.0;
    leaf.statics[7] = shape.floor_offset();
    chain.segments.push(leaf);
    Ok(chain)
}

/// Byte form of a stage chain: the root carries control mask 4 (COURSE01
/// root 0); the leaf its flags and `+0x3c/+0x40`; path and roll segments
/// are `PATH_SEGMENT_FLAGS`; a half-pipe child follows the leaf.
/// One segment's bytes: `flags`, statics, `+0x3c/+0x40` = `tail`, and the
/// control mask on a chain's root (`index` 0).
fn emit(index: usize, curves: &SegmentCurves, flags: u32, tail: f32) -> GeneratedSegment {
    let mut fields = [0u8; 0x50];
    let mut put = |offset: usize, value: u32| fields[offset..offset + 4].copy_from_slice(&value.to_be_bytes());
    put(0x00, flags);
    for (i, value) in curves.statics.iter().enumerate() {
        put(0x14 + 4 * i, value.to_bits());
    }
    if index == 0 {
        put(0x38, SEGMENT_CONTROL_MASK);
    }
    put(0x3c, tail.to_bits());
    put(0x40, tail.to_bits());
    GeneratedSegment { fields, channels: curves.channels.clone().map(|channel| channel.keys.into_iter().map(Keyframe::to_bytes).collect()) }
}

fn stage_segments(stage: &StageChain) -> Vec<GeneratedSegment> {
    if !stage.routes.is_empty() {
        // A junction: the unscaled path only; the routes hang under it.
        let path = path_of(&stage.frame).expect("branch runs are checked by with_branches");
        return path.segments.iter().enumerate().map(|(index, curves)| emit(index, curves, PATH_SEGMENT_FLAGS, 0.0)).collect();
    }
    let last = stage.frame.segments.len() - 1;
    let segment = emit;
    let mut segments: Vec<GeneratedSegment> = stage
        .frame
        .segments
        .iter()
        .enumerate()
        .map(|(index, curves)| {
            if index == last && stage.profile.is_none() {
                segment(index, curves, stage.leaf_flags, stage.leaf_tail)
            } else {
                segment(index, curves, PATH_SEGMENT_FLAGS, 0.0)
            }
        })
        .collect();
    if let Some(child) = &stage.child {
        segments.push(segment(last + 1, child, HALF_PIPE_CHILD_FLAGS, 0.0));
    }
    if let Some((strength, leaf)) = &stage.profile {
        segments.push(segment(last + 1, strength, PATH_SEGMENT_FLAGS, 0.0));
        segments.push(segment(last + 2, leaf, stage.leaf_flags, stage.leaf_tail));
    }
    segments
}

/// A junction's route chains (route segment, road leaf), in child order.
/// Both carry the route's branch selector at `+0x4c`: its checkpoint
/// record index (1, 2, …). main.rel `fn_1_18B40` walks a segment only when
/// its selector is 0 or equals the record the machine was found in, so each
/// route's road and rails apply only on that route (retail: every junction
/// route and leaf, selectors 1..3).
fn route_segments(stage: &StageChain) -> Vec<Vec<GeneratedSegment>> {
    stage
        .routes
        .iter()
        .enumerate()
        .map(|(k, r)| {
            // A profiled route: the route segment carries the width and the
            // profile's strength, its leaf is the profile (retail COURSE17).
            let (route, leaf) = r.profile.as_ref().map_or((&r.route, &r.leaf), |(route, leaf)| (route, leaf));
            // A tube stage: [lift →] tube or half-pipe leaf [→ child].
            let mut chain = vec![emit(1, route, ROUTE_FLAGS, 0.0)];
            if let Some(lift) = &r.lift {
                chain.push(emit(2, lift, PATH_SEGMENT_FLAGS, 0.0));
            }
            chain.push(emit(3, leaf, r.leaf_flags, r.tail.unwrap_or(stage.leaf_tail)));
            if let Some(child) = &r.child {
                chain.push(emit(4, child, HALF_PIPE_CHILD_FLAGS, 0.0));
            }
            for segment in &mut chain {
                segment.fields[0x4c..0x50].copy_from_slice(&(k as u32 + 1).to_be_bytes());
            }
            chain
        })
        .collect()
}

/// Checkpoint grid subdivisions per axis (retail header `+0xd0/+0xd4`).
pub const GRID_CELLS: usize = 8;

/// Local checkpoint-grid lists, like retail's: cell `z * 8 + x` lists every
/// node whose checkpoint chord passes within 1.5 road widths of the cell
/// (edge cells extend to infinity, matching the consumer's clamped indices).
///
/// All-nodes lists are wrong for a circuit: `fn_1_20A5C` skips node 0's
/// start-plane test and the last node's end-plane test when header `+0x7d`
/// is set, so those two nodes qualify over half the course and can win the
/// selection wherever the true node momentarily fails its plane tests
/// (working notes "2026-09-23-m4-rung3h-custom-layout").
pub fn grid_lists(records: &[CompiledCheckpoint], extra: &[Vec<CompiledCheckpoint>]) -> Vec<Vec<u16>> {
    // Every record of a node counts (the bounds cover them all).
    let all = |node: usize| std::iter::once(&records[node]).chain(extra.get(node).into_iter().flatten());
    let positions: Vec<[f32; 3]> = (0..records.len()).flat_map(all).flat_map(|r| [r.start.position, r.end.position]).collect();
    let (mut min_x, mut max_x, mut min_z, mut max_z) = (f32::MAX, f32::MIN, f32::MAX, f32::MIN);
    for p in &positions {
        min_x = min_x.min(p[0]);
        max_x = max_x.max(p[0]);
        min_z = min_z.min(p[2]);
        max_z = max_z.max(p[2]);
    }
    // Same arithmetic as `gx_formats::coli::recompute_checkpoint_bounds`.
    let cell_x = (max_x - min_x) / GRID_CELLS as f32;
    let cell_z = (max_z - min_z) / GRID_CELLS as f32;
    let edge = |index: usize, min: f32, size: f32| -> (f32, f32) {
        let low = if index == 0 { f32::NEG_INFINITY } else { min + size * index as f32 };
        let high = if index == GRID_CELLS - 1 { f32::INFINITY } else { min + size * (index + 1) as f32 };
        (low, high)
    };
    let mut lists = vec![Vec::new(); GRID_CELLS * GRID_CELLS];
    for (node, record) in (0..records.len()).flat_map(|node| all(node).map(move |record| (node, record))) {
        let reach = 1.5 * record.width;
        let (a, b) = (record.start.position, record.end.position);
        for z in 0..GRID_CELLS {
            let (z0, z1) = edge(z, min_z, cell_z);
            for x in 0..GRID_CELLS {
                let (x0, x1) = edge(x, min_x, cell_x);
                let near = (0..=8).any(|step| {
                    let f = step as f32 / 8.0;
                    let (px, pz) = (a[0] + (b[0] - a[0]) * f, a[2] + (b[2] - a[2]) * f);
                    let dx = (x0 - px).max(px - x1).max(0.0);
                    let dz = (z0 - pz).max(pz - z1).max(0.0);
                    (dx * dx + dz * dz).sqrt() <= reach
                });
                let list = &mut lists[z * GRID_CELLS + x];
                if near && list.last() != Some(&(node as u16)) {
                    list.push(node as u16);
                }
            }
        }
    }
    lists
}

/// Road cross-sections per display-list strip, as in retail road models
/// (26-vertex strips).
pub const QUADS_PER_STRIP: usize = 12;
/// Texture repeat lengths measured on COURSE01's road top (`C01_ROAD01`
/// submesh 1): about 19 units per u across and 29.2 per v along.
pub const U_UNITS: f32 = 19.0;
pub const V_UNITS: f32 = 29.2;

impl GeneratedTrack {
    /// Flat road-top strips over the whole lap, whatever the shape: the
    /// course-select preview, the minimap and the editor draw these.
    pub fn preview_strips(&self, sections: usize) -> Vec<Vec<[f32; 8]>> {
        let samples = self.sections(sections);
        strip_ranges(samples.len() - 1)
            .map(|range| {
                samples[range]
                    .iter()
                    .flat_map(|section| {
                        let v = 1.0 - section.distance / V_UNITS;
                        let [left, right] = [-1.0, 1.0].map(|side| section.edge(side, 0.0));
                        let up = section.up;
                        [
                            [left[0], left[1], left[2], up[0], up[1], up[2], 2.0 * section.half_width / U_UNITS, v],
                            [right[0], right[1], right[2], up[0], up[1], up[2], 0.0, v],
                        ]
                    })
                    .collect()
            })
            .collect()
    }

    /// Flat road-top triangle strips along the curve for
    /// `gx_formats::gcmf::strip_model_from_template`: `sections` equal time
    /// steps, left/right edges at ±sx/2 across the heading, normal +y, pairs
    /// ordered (left, right) moving forward, as in retail. Only over road:
    /// tube sections are left out (and a whole-lap tube has none).
    pub fn road_strips(&self, sections: usize) -> Vec<Vec<[f32; 8]>> {
        self.road_strips_without(sections, &[])
    }

    /// [`Self::road_strips`] with the lap road left undrawn strictly inside
    /// each `undrawn` stretch of lap distance (something else is drawn
    /// there: a retail road's look). The road is drawn up to the last
    /// cross-section before a stretch and from the first one after it.
    pub fn road_strips_without(&self, sections: usize, undrawn: &[(f32, f32)]) -> Vec<Vec<[f32; 8]>> {
        let mut strips = self.followed_strips_without(sections, undrawn);
        strips.extend(self.ground_strips(sections));
        strips
    }

    /// [`Self::road_strips_without`] but for solid ground
    /// ([`Self::ground_strips`]): the roads that the game follows.
    pub fn followed_strips_without(&self, sections: usize, undrawn: &[(f32, f32)]) -> Vec<Vec<[f32; 8]>> {
        let samples = self.sections(sections);
        let lap_samples = samples.as_ptr();
        let per = self.lap_length() / sections.max(1) as f32;
        // Junction runs draw their routes instead of the main road.
        let routes = self.route_sections(per);
        // (A route's tube stages are walls: `tube_strips` draws them.)
        let route_ranges: Vec<(&[Section], std::ops::RangeInclusive<usize>)> = routes
            .iter()
            .map(|strip| &strip.sections)
            .filter(|route| route.iter().all(|s| s.profile.is_none()))
            .flat_map(|route| strip_ranges(route.len() - 1).map(move |range| (route.as_slice(), range)))
            .collect();
        self.ranges_where(&samples, true)
            .into_iter()
            .filter(|(run, _)| !run.stage.forked())
            .flat_map(|(_, ranges)| ranges)
            .map(|range| (samples.as_slice(), range))
            .chain(route_ranges)
            // A gap's sliver of road is not drawn: split the strips around it.
            .flat_map(|(samples, range)| {
                let mut pieces = Vec::new();
                let mut first = None;
                for i in range.clone() {
                    let covered = std::ptr::eq(samples.as_ptr(), lap_samples) && undrawn.iter().any(|&(from, to)| samples[i].distance >= from && samples[i].distance <= to);
                    let drawn = 2.0 * samples[i].half_width >= UNDRAWN_WIDTH && !covered;
                    match (first, drawn) {
                        (None, true) => first = Some(i),
                        (Some(a), false) => {
                            pieces.push(a..=i - 1);
                            first = None;
                        }
                        _ => {}
                    }
                }
                if let Some(a) = first {
                    pieces.push(a..=*range.end());
                }
                // The road runs right up to an undrawn stretch and starts
                // again right after it: a cross-section at each end.
                let lap = std::ptr::eq(samples.as_ptr(), lap_samples);
                pieces
                    .into_iter()
                    .map(move |piece| {
                        let (a, b) = (*piece.start(), *piece.end());
                        let mut own: Vec<Section> = samples[a..=b].to_vec();
                        for &(from, to) in undrawn.iter().filter(|_| lap) {
                            if samples[b].distance < from && samples.get(b + 1).is_some_and(|next| next.distance > from) {
                                own.push(section_at(samples, from));
                            }
                            if samples[a].distance > to && a > 0 && samples[a - 1].distance < to {
                                own.insert(0, section_at(samples, to));
                            }
                        }
                        own
                    })
                    .filter(|piece| piece.len() > 1)
            })
            .flat_map(|samples| section_strips(&samples))
            .collect()
    }

    /// Strip index ranges over `samples` inside `distances` (a run's node
    /// span, so strips switch where the collision does), widened by one
    /// sample so neighbouring runs meet, and split every `QUADS_PER_STRIP`
    /// quads like `strip_ranges`. A road track's one run equals
    /// `strip_ranges`.
    fn sample_ranges(samples: &[Section], distances: (f32, f32), whole_lap: bool) -> Vec<std::ops::RangeInclusive<usize>> {
        let last = samples.len().saturating_sub(1);
        let inside: Vec<usize> = (0..samples.len())
            .filter(|&i| whole_lap || (distances.0..distances.1).contains(&samples[i].distance))
            .collect();
        let (Some(&a), Some(&b)) = (inside.first(), inside.last()) else { return Vec::new() };
        let (a, b) = if whole_lap { (a, b) } else { (a.saturating_sub(1), (b + 1).min(last)) };
        (a..b).step_by(QUADS_PER_STRIP).map(move |first| first..=(first + QUADS_PER_STRIP).min(b)).collect()
    }

    /// Strip ranges over `samples` for every run of `kind`-matching stages.
    fn ranges_where(&self, samples: &[Section], road: bool) -> Vec<(Run, Vec<std::ops::RangeInclusive<usize>>)> {
        let runs = self.runs();
        let whole = runs.len() == 1;
        runs.into_iter()
            .filter(|run| (run.stage.kind == StageKind::Road) == road)
            .map(|run| {
                let ranges = Self::sample_ranges(samples, run.distances, whole);
                (run, ranges)
            })
            .collect()
    }

    /// Tube walls for pipe and cylinder tracks: `TUBE_SIDES` strips around
    /// the curve axis at the shape radius, each split like `road_strips`.
    /// Faces show a pipe's inside and a cylinder's outside; normals point at
    /// the driven side, and the walls are drawn unlit (see
    /// `gx_formats::gcmf::strip_model_with_unlit`). u runs around the tube in
    /// `U_UNITS`, v along it in `V_UNITS`.
    /// Empty for road.
    pub fn tube_strips(&self, sections: usize) -> Vec<Vec<[f32; 8]>> {
        self.tube_strips_without(sections, &[])
    }

    /// [`Self::tube_strips`] with the lap's tubes left undrawn inside each
    /// `undrawn` stretch of lap distance; they run right up to it. A branch's
    /// routes keep theirs.
    pub fn tube_strips_without(&self, sections: usize, undrawn: &[(f32, f32)]) -> Vec<Vec<[f32; 8]>> {
        let samples = self.sections(sections);
        let mut strips = Vec::new();
        for (run, ranges) in self.ranges_where(&samples, false) {
            // (A fork inside a tube draws its two routes' tubes, below.)
            if run.stage.shape.radius().is_none() || run.stage.forked() {
                continue;
            }
            // Pair order sets the visible face, as (left, right) does for
            // road. One order serves both: a cylinder's cross-section is the
            // pipe's mirrored about the floor (`Profile::around`), which
            // already turns its faces outward. Retail Long Pipe's walls
            // (C13_ROAD09 sub0) point their normals at the axis; the walls
            // are drawn unlit (`gx_formats::gcmf::strip_model_with_unlit`).
            let pieces: Vec<Vec<(Section, f32)>> = ranges.iter().flat_map(|range| drawn_pieces(&samples, range.clone(), undrawn)).map(|piece| piece.into_iter().map(|(s, index)| (s, LOOP_TIME * index / sections.max(1) as f32)).collect()).collect();
            for side in 0..TUBE_SIDES {
                for piece in &pieces {
                    strips.push(
                        piece
                            .iter()
                            .flat_map(|(section, t)| {
                                let mut s = section.clone();
                                s.profile = self.stage_profile(&run, *t);
                                let v = 1.0 - s.distance / V_UNITS;
                                let vertex = |k: usize| {
                                    let across = s.half_across() * (2.0 * k as f32 / TUBE_SIDES as f32 - 1.0);
                                    let (p, n) = s.surface(across);
                                    [p[0], p[1], p[2], n[0], n[1], n[2], across / U_UNITS, v]
                                };
                                [vertex(side), vertex(side + 1)]
                            })
                            .collect(),
                    );
                }
            }
        }
        // The routes' tube stages (route B's own, or both routes of a fork
        // inside a lap tube).
        let per = self.lap_length() / sections.max(1) as f32;
        let routes = self.route_sections(per);
        // A whole round tube's axis and radius over all the runs that `road`
        // (`None`: the lap road) and `beside` share.
        let round = |road: Option<usize>, beside: Option<usize>| -> Option<(Vec<[f32; 3]>, f32)> {
            let parts: Vec<&Vec<Section>> = routes.iter().filter(|r| r.road == road && beside.is_none_or(|b| r.roads.contains(&Some(b)))).map(|r| &r.sections).collect();
            let p = parts.first()?.first()?.profile?;
            let whole = parts.iter().all(|route| route.iter().all(|s| s.profile.is_some_and(|q| q.fraction >= 1.0 && q.flat == 0.0)));
            whole.then(|| {
                (parts.iter().flat_map(|route| route.iter()).map(|s| std::array::from_fn(|k| s.center[k] + (p.around * p.radius() - p.lift) * s.up[k])).collect(), p.radius())
            })
        };
        for strip in routes.iter().filter(|r| r.sections.iter().any(|s| s.profile.is_some())) {
            // Inside a forked tube the roads' tubes overlap as they part
            // and rejoin: a wall is left out where it lies inside another
            // road's tube (raced b17: a wall across the pipe). Where two
            // still coincide only the earlier one is drawn (raced b19:
            // mangled textures at the fork, two walls in one place).
            let own = strip.roads.iter().position(|r| *r == strip.road).unwrap_or(0);
            let others: Vec<(Vec<[f32; 3]>, f32, f32)> = strip
                .roads
                .iter()
                .enumerate()
                .filter(|(i, _)| *i != own)
                .filter_map(|(i, &other)| {
                    round(strip.road, other.or(strip.road))?;
                    let (axis, radius) = round(other, strip.road.or(other))?;
                    Some((axis, radius, if own > i { -1.0 } else { 1.0 }))
                })
                .collect();
            let route = &strip.sections;
            let inside = |p: [f32; 3]| -> bool {
                others.iter().any(|(axis, radius, slack)| {
                    let near = axis
                        .windows(2)
                        .map(|w| {
                            let d: [f32; 3] = std::array::from_fn(|k| w[1][k] - w[0][k]);
                            let t = ((0..3).map(|k| (p[k] - w[0][k]) * d[k]).sum::<f32>() / d.iter().map(|v| v * v).sum::<f32>().max(1e-9)).clamp(0.0, 1.0);
                            (0..3).map(|k| (p[k] - w[0][k] - t * d[k]).powi(2)).sum::<f32>()
                        })
                        .fold(f32::INFINITY, f32::min);
                    near.sqrt() < radius - slack
                })
            };
            let vertex = |s: &Section, k: usize| {
                let across = s.half_across() * (2.0 * k as f32 / TUBE_SIDES as f32 - 1.0);
                let (p, n) = s.surface(across);
                [p[0], p[1], p[2], n[0], n[1], n[2], across / U_UNITS, 1.0 - s.distance / V_UNITS]
            };
            for side in 0..TUBE_SIDES {
                // Runs of quads that are kept, at most QUADS_PER_STRIP long.
                let mut strip: Vec<[f32; 8]> = Vec::new();
                for pair in route.windows(2) {
                    let corners = [vertex(&pair[0], side), vertex(&pair[0], side + 1), vertex(&pair[1], side), vertex(&pair[1], side + 1)];
                    let hidden = corners.iter().all(|v| inside([v[0], v[1], v[2]]));
                    if hidden || strip.len() >= 2 * (QUADS_PER_STRIP + 1) {
                        if strip.len() >= 4 {
                            strips.push(std::mem::take(&mut strip));
                        }
                        strip.clear();
                    }
                    if !hidden {
                        if strip.is_empty() {
                            strip.extend([corners[0], corners[1]]);
                        }
                        strip.extend([corners[2], corners[3]]);
                    }
                }
                if strip.len() >= 4 {
                    strips.push(strip);
                }
            }
        }
        strips
    }

    /// Frames at `sections + 1` equal curve-time steps, with chord-sum distance.
    fn sections(&self, sections: usize) -> Vec<Section> {
        let mut samples = sample_chain(&self.chain, sections);
        let built = self.built_profiles();
        for sample in &mut samples {
            sample.raise = built
                .iter()
                .find(|p| (p.from..=p.to).contains(&sample.distance))
                .map(|p| (p.kind, p.strength(sample.distance)));
        }
        samples
    }

    /// The cross-section of `run` at curve time `t`: `None` on road; in a
    /// tube stage, the trough deepening W → 2r (entering), the half-pipe
    /// closing 0.5 → 1 of the circle, or the whole tube.
    fn stage_profile(&self, run: &Run, t: f32) -> Option<Profile> {
        let radius = run.stage.shape.radius()?;
        if run.stage.kind == StageKind::Road {
            return None;
        }
        let diameter = 2.0 * radius;
        let (t0, t1) = run.own.0;
        let u = ((t - t0) / (t1 - t0).max(1e-6)).clamp(0.0, 1.0);
        let (width, depth, fraction) = match run.stage.kind {
            StageKind::Trough { entering } => {
                let u = if entering { u } else { 1.0 - u };
                let road_width = self.chain.width(t0);
                (road_width + (diameter - road_width) * u, diameter * u, 0.5)
            }
            StageKind::Close { entering } => (diameter, diameter, 0.5 + 0.5 * if entering { u } else { 1.0 - u }),
            StageKind::Cuts { .. } => run.stage.kind.cut(u, self.chain.width(t0)).map(|c| (c.width, c.depth, c.closed))?,
            _ => (diameter, diameter, 1.0),
        };
        Some(Profile {
            width,
            depth,
            fraction,
            around: if run.stage.shape.outside() { -1.0 } else { 1.0 },
            // A whole-lap tube's chain is the raised axis; sections sample the floor.
            lift: if self.sections.is_empty() { self.shape.floor_offset() } else { 0.0 },
            flat: run.stage.shape.flat(),
        })
    }

    /// [`Self::sections`] with each tube-stage sample's cross-section, for
    /// placing surfaces on the driven side of tube walls.
    fn surface_sections(&self, sections: usize) -> Vec<Section> {
        let mut samples = self.sections(sections);
        let runs = self.runs();
        let count = sections.max(1);
        for (index, sample) in samples.iter_mut().enumerate() {
            let t = LOOP_TIME * index as f32 / count as f32;
            sample.profile = runs
                .iter()
                .find(|run| (run.times.0..=run.times.1).contains(&t))
                .and_then(|run| self.stage_profile(run, t));
        }
        samples
    }
}

/// Frames of `chain` at `sections + 1` equal curve-time steps, with chord-sum distance.
fn sample_chain(chain: &SegmentChain, sections: usize) -> Vec<Section> {
    let sections = sections.max(1);
    let mut distance = 0.0f64;
    let mut previous = chain.translation(0.0);
    (0..=sections)
        .map(|i| {
            let t = LOOP_TIME * i as f32 / sections as f32;
            let (center, right, up, width) = chain.cross_section(t);
            distance += (0..3).map(|k| f64::from(center[k] - previous[k]).powi(2)).sum::<f64>().sqrt();
            previous = center;
            Section {
                center,
                right,
                up,
                half_width: width * 0.5,
                distance: distance as f32,
                profile: None,
                raise: None,
            }
        })
        .collect()
}

/// The cross-sections of `range` outside the `undrawn` distances, in runs,
/// with one more right at each end of what is left out; and their places
/// among the samples.
fn drawn_pieces(samples: &[Section], range: std::ops::RangeInclusive<usize>, undrawn: &[(f32, f32)]) -> Vec<Vec<(Section, f32)>> {
    let mut left = vec![(samples[*range.start()].distance, samples[*range.end()].distance)];
    // (One that runs backwards leaves out nothing: cut there, both parts
    // would stay and overlap, twice as many with each.)
    for &(from, to) in undrawn.iter().filter(|(from, to)| to > from) {
        left = left.into_iter().flat_map(|(a, b)| if to <= a || from >= b { vec![(a, b)] } else { vec![(a, from), (to, b)] }).filter(|(a, b)| b - a > 0.05).collect();
    }
    let place = |d: f32| {
        let i = samples.partition_point(|s| s.distance <= d).clamp(1, samples.len() - 1);
        let (a, b) = (samples[i - 1].distance, samples[i].distance);
        (i - 1) as f32 + ((d - a) / (b - a).max(1e-6)).clamp(0.0, 1.0)
    };
    left.into_iter()
        .map(|(a, b)| {
            let inside = range.clone().filter(|&i| samples[i].distance > a + 0.01 && samples[i].distance < b - 0.01).map(|i| (samples[i].clone(), i as f32));
            std::iter::once((section_at(samples, a), place(a))).chain(inside).chain(std::iter::once((section_at(samples, b), place(b)))).collect()
        })
        .collect()
}

/// One cross-section of the generated road.
#[derive(Debug, Clone, PartialEq)]
struct Section {
    center: [f32; 3],
    /// Unit right and up vectors of the curve frame.
    right: [f32; 3],
    up: [f32; 3],
    half_width: f32,
    /// Chord-sum distance from the start.
    distance: f32,
    /// The tube cross-section here, when surfaces are placed in a tube
    /// stage (see [`GeneratedTrack::surface_sections`]); `None` on road.
    profile: Option<Profile>,
    /// A profile road's cross-section here: its kind and strength (see
    /// [`GeneratedTrack::with_profiles`]); `None` on flat road.
    raise: Option<(ProfileKind, f32)>,
}

/// A tube stage's cross-section: an elliptical arc `width` wide and `depth`
/// deep drawn over `fraction` of the circle (0.5 half-pipe … 1 whole tube)
/// around the floor, which lies `lift` below the chain's centre. `around`
/// is +1 for pipes (arcing up from the floor) and −1 for cylinders (arcing
/// down round the top).
#[derive(Debug, Clone, Copy, PartialEq)]
struct Profile {
    width: f32,
    depth: f32,
    fraction: f32,
    around: f32,
    lift: f32,
    /// A tunnel's flat half-width: the circle is split and its halves set
    /// `flat` either side of the centre, joined by a flat floor and ceiling.
    flat: f32,
}

impl Profile {
    /// Arc radius used to turn distance round the wall into an angle.
    fn radius(&self) -> f32 {
        (self.width.max(self.depth) / 2.0).max(1e-3)
    }

    /// Distance round the wall from the floor to either edge of the arc.
    fn half_arc(&self) -> f32 {
        std::f32::consts::PI * self.fraction * self.radius() + 2.0 * self.flat * self.fraction
    }

    fn mix(a: Profile, b: Profile, f: f32) -> Profile {
        let m = |x: f32, y: f32| x + (y - x) * f;
        Profile {
            width: m(a.width, b.width),
            depth: m(a.depth, b.depth),
            fraction: m(a.fraction, b.fraction),
            around: if f < 0.5 { a.around } else { b.around },
            lift: m(a.lift, b.lift),
            flat: m(a.flat, b.flat),
        }
    }
}

impl Section {
    /// The road edge on `side` (+1 right, −1 left), raised `height` along up.
    fn edge(&self, side: f32, height: f32) -> [f32; 3] {
        let height = height + self.raised(side * 0.5);
        std::array::from_fn(|k| self.center[k] + side * self.half_width * self.right[k] + height * self.up[k])
    }

    /// Height of a profile road at `lateral` (−0.5 left … 0.5 right); 0 on flat road.
    fn raised(&self, lateral: f32) -> f32 {
        self.raise.map_or(0.0, |(kind, strength)| strength * kind.height(lateral))
    }

    /// How far the driving surface reaches either side of its centre line:
    /// the road's half width, or the distance round a tube's wall to the
    /// arc's edge (so lateral ±1 is the edge of the road or of the arc).
    fn half_across(&self) -> f32 {
        self.profile.map_or(self.half_width, |p| p.half_arc())
    }

    /// The surface point `across` units right of the centre line (round
    /// the wall in a tube) and the unit normal on the driven side there.
    fn surface(&self, across: f32) -> ([f32; 3], [f32; 3]) {
        let Some(p) = self.profile else {
            let width = (2.0 * self.half_width).max(1e-3);
            let lateral = across / width;
            let height = self.raised(lateral);
            let point = std::array::from_fn(|k| self.center[k] + across * self.right[k] + height * self.up[k]);
            if self.raise.is_none() {
                return (point, self.up);
            }
            // Slope across from a central difference; normal = up − slope·right.
            let slope = (self.raised(lateral + 0.01) - self.raised(lateral - 0.01)) / (0.02 * width);
            let n: [f32; 3] = std::array::from_fn(|k| self.up[k] - slope * self.right[k]);
            let length = n.iter().map(|v| v * v).sum::<f32>().sqrt();
            return (point, n.map(|v| v / length));
        };
        if p.flat > 0.0 {
            return self.capsule(&p, across);
        }
        let angle = across / p.radius();
        let (sin, cos) = angle.sin_cos();
        let floor: [f32; 3] = std::array::from_fn(|k| self.center[k] - p.lift * self.up[k]);
        let point = std::array::from_fn(|k| {
            floor[k] + p.around * p.depth / 2.0 * (1.0 - cos) * self.up[k] + sin * p.width / 2.0 * self.right[k]
        });
        // Normal of the ellipse (half-width w/2, half-depth d/2); a flat
        // trough end faces up.
        let n: [f32; 3] = std::array::from_fn(|k| cos * p.width / 2.0 * self.up[k] - p.around * sin * p.depth / 2.0 * self.right[k]);
        let length = n.iter().map(|v| v * v).sum::<f32>().sqrt();
        let normal = if length > 1e-3 * p.width.max(p.depth) { n.map(|v| v / length) } else { self.up };
        (point, normal)
    }
}

impl Section {
    /// [`Section::surface`] in a tunnel: along the floor, round a side of
    /// radius r centred `flat` out and r up, then back along the ceiling.
    /// Normals face the axis.
    fn capsule(&self, p: &Profile, across: f32) -> ([f32; 3], [f32; 3]) {
        let r = p.radius();
        let (sign, a) = (across.signum(), across.abs().min(p.half_arc()));
        let floor: [f32; 3] = std::array::from_fn(|k| self.center[k] - p.lift * self.up[k]);
        let at = |x: f32, y: f32| -> [f32; 3] { std::array::from_fn(|k| floor[k] + x * self.right[k] + y * self.up[k]) };
        let arc = std::f32::consts::PI * r;
        if a <= p.flat {
            (at(sign * a, 0.0), self.up)
        } else if a <= p.flat + arc {
            let (sin, cos) = ((a - p.flat) / r).sin_cos();
            let n = std::array::from_fn(|k| cos * self.up[k] - sign * sin * self.right[k]);
            (at(sign * (p.flat + r * sin), r - r * cos), n)
        } else {
            (at(sign * (p.flat - (a - p.flat - arc)), 2.0 * r), self.up.map(|v| -v))
        }
    }
}

/// A road's drawn strips over `samples`, in [`GeneratedTrack::road_strips`]'
/// form: in columns across where it is raised, one quad wide where flat.
fn section_strips(samples: &[Section]) -> Vec<Vec<[f32; 8]>> {
    let columns = if samples.iter().any(|s| s.raise.is_some()) { PROFILE_COLUMNS } else { 1 };
    (0..columns)
        .map(|column| {
            samples
                .iter()
                .flat_map(|section| {
                    let v = 1.0 - section.distance / V_UNITS;
                    let width = 2.0 * section.half_width;
                    let vertex = |k: usize| {
                        let across = width * (k as f32 / columns as f32 - 0.5);
                        let (p, n) = section.surface(across);
                        [p[0], p[1], p[2], n[0], n[1], n[2], (section.half_width - across) / U_UNITS, v]
                    };
                    [vertex(column), vertex(column + 1)]
                })
                .collect()
        })
        .collect()
}

/// Section index ranges of consecutive strips, sharing their end sections.
fn strip_ranges(sections: usize) -> impl Iterator<Item = std::ops::RangeInclusive<usize>> {
    (0..sections).step_by(QUADS_PER_STRIP).map(move |first| first..=(first + QUADS_PER_STRIP).min(sections))
}

/// Columns across a profile road's strips.
pub const PROFILE_COLUMNS: usize = 8;

/// Sides around a generated tube.
pub const TUBE_SIDES: usize = 16;

/// Energy-barrier bands measured on `C01_GUARDRAIL01` (translucent submesh,
/// 48-byte vertices): (bottom height, top height, v at bottom, v at top)
/// above the road at the road edge, and u falling about 1 per 600 units.
pub const BARRIER_BANDS: [(f32, f32, f32, f32); 2] = [(1.14, 2.9, 1.0, 0.649), (4.39, 6.15, 0.351, 0.0)];
pub const BARRIER_U_UNITS: f32 = 600.0;

impl GeneratedTrack {
    /// Attach Stage Studio custom wall height sections (`WallFrameDef`) so
    /// barrier geometry reflects per-side left/right height overrides.
    pub fn with_wall_frames(mut self, wall_frames: &[crate::stage_studio::WallFrameDef]) -> Self {
        self.wall_frames = wall_frames.to_vec();
        self
    }

    /// Barrier strips at the road edges (±sx/2) that have rails, two bands each, normals
    /// facing the road. The winding agrees with the normal, as in retail
    /// display list 0. Vertex: position, normal, uv0, uv1, uv2 (all uv equal).
    pub fn barrier_strips(&self, sections: usize) -> Vec<Vec<[f32; 12]>> {
        self.barrier_strips_without(sections, &[])
    }

    /// How far along the road, as its strips of `sections` cross-sections
    /// count it, curve time `t` is.
    pub fn distance_in(&self, sections: usize, t: f32) -> f32 {
        let samples = sample_chain(&self.chain, sections);
        let x = (t / LOOP_TIME).clamp(0.0, 1.0) * (samples.len() - 1) as f32;
        let i = (x as usize).min(samples.len() - 2);
        samples[i].distance + (samples[i + 1].distance - samples[i].distance) * (x - i as f32)
    }

    /// The rails of the plain lap road `distance` along it: none on a tube
    /// stage and none where a branch's routes run (their barriers are
    /// their own).
    pub fn rails_at(&self, distance: f32) -> Rails {
        self.rails_along(&[distance])[0]
    }

    /// [`Self::rails_at`] for each of `distances`.
    pub fn rails_along(&self, distances: &[f32]) -> Vec<Rails> {
        let runs = self.runs();
        let whole = runs.len() == 1;
        distances
            .iter()
            .map(|distance| {
                runs.iter()
                    .find(|run| whole || (run.distances.0..run.distances.1).contains(distance))
                    .filter(|run| run.stage.kind == StageKind::Road && !run.stage.forked())
                    .map_or(Rails::None, |run| run.stage.rails)
            })
            .collect()
    }

    /// [`Self::barrier_strips`] with the lap road's barriers left undrawn
    /// inside each `undrawn` stretch of lap distance (a design draws its own
    /// barrier there); they run right up to it and on from its end. A
    /// branch's routes keep theirs.
    pub fn barrier_strips_without(&self, sections: usize, undrawn: &[(f32, f32)]) -> Vec<Vec<[f32; 12]>> {
        let samples = self.sections(sections);
        let per = self.lap_length() / sections.max(1) as f32;
        let routes = self.route_barrier_sections(per);
        let mut strips = Vec::new();
        for side in [1.0f32, -1.0] {
            for (bottom, top, v_bottom, v_top) in BARRIER_BANDS {
                // Junction runs: both routes keep both rails.
                let railed = self
                    .ranges_where(&samples, true)
                    .into_iter()
                    .filter(|(run, _)| run.stage.rails.has(side) && !run.stage.forked())
                    .flat_map(|(_, ranges)| ranges)
                    .map(|range| (samples.as_slice(), range))
                    .chain(
                        routes
                            .iter()
                            .filter(|(rails, _)| rails.has(side))
                            .flat_map(|(_, route)| strip_ranges(route.len() - 1).map(move |range| (route.as_slice(), range))),
                    );
                // The lap's own barriers stop at an undrawn stretch and start again after it.
                let lap_samples = samples.as_ptr();
                let pieces = railed.flat_map(|(samples, range)| {
                    let lap = std::ptr::eq(samples.as_ptr(), lap_samples);
                    let covered = |i: usize| lap && undrawn.iter().any(|&(from, to)| samples[i].distance >= from && samples[i].distance <= to);
                    let mut pieces: Vec<Vec<Section>> = Vec::new();
                    let mut first = None;
                    for i in range.clone().chain(std::iter::once(usize::MAX)) {
                        let drawn = i != usize::MAX && !covered(i);
                        match (first, drawn) {
                            (None, true) => first = Some(i),
                            (Some(a), false) => {
                                let b = if i == usize::MAX { *range.end() } else { i - 1 };
                                let mut own: Vec<Section> = samples[a..=b].to_vec();
                                for &(from, to) in undrawn.iter().filter(|_| lap) {
                                    if samples[b].distance < from && samples.get(b + 1).is_some_and(|next| next.distance > from) {
                                        own.push(section_at(samples, from));
                                    }
                                    if samples[a].distance > to && a > 0 && samples[a - 1].distance < to {
                                        own.insert(0, section_at(samples, to));
                                    }
                                }
                                pieces.push(own);
                                first = None;
                            }
                            _ => {}
                        }
                    }
                    pieces.into_iter().filter(|piece| piece.len() > 1)
                });
                let lap_len = self.lap_length().max(1.0);
                for piece in pieces {
                    let strip = piece
                        .iter()
                        .flat_map(|section| {
                            let normal = section.right.map(|v| -side * v);
                            let u = 1.0 - section.distance / BARRIER_U_UNITS;
                            let frac = (section.distance / lap_len).clamp(0.0, 1.0);
                            let mut h_scale = 1.0_f32;
                            for wf in &self.wall_frames {
                                let (lo, hi) = if wf.start_frac <= wf.end_frac {
                                    (wf.start_frac, wf.end_frac)
                                } else {
                                    (wf.end_frac, wf.start_frac)
                                };
                                if frac >= lo && frac <= hi {
                                    let custom_h = if side < 0.0 { wf.left_height } else { wf.right_height };
                                    if let Some(h) = custom_h {
                                        // Retail BARRIER_BANDS top is 6.15 units; scale relative to 18.0 default or raw height.
                                        h_scale = (h / 6.15).clamp(0.0, 32.0);
                                    }
                                }
                            }
                            let vertex = |height: f32, v: f32| {
                                let p = section.edge(side, height * h_scale);
                                [p[0], p[1], p[2], normal[0], normal[1], normal[2], u, v, u, v, u, v]
                            };
                            let (low, high) = (vertex(bottom, v_bottom), vertex(top, v_top));
                            // Right wall: (bottom, top); left wall: (top, bottom).
                            if side > 0.0 { [low, high] } else { [high, low] }
                        })
                        .collect();
                    strips.push(strip);
                }
            }
        }
        strips
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tunnel_section_is_a_capsule_on_the_road_curve() {
        let track = LoopParams::default().stadium().unwrap();
        let tunnel = Shape::Tunnel { radius: TUNNEL_RADIUS, flat: TUNNEL_FLAT };
        // Tunnels ignore the half-pipe transition (entered straight from road).
        let section = ShapeSection { from: 1500.0, to: 2100.0, shape: tunnel, transition: 150.0, hidden: false, sizes: Vec::new() };
        let shaped = track.clone().with_sections(&[section]).unwrap();
        let runs = shaped.runs();
        assert_eq!(runs.iter().map(|r| r.stage.kind).collect::<Vec<_>>(), [StageKind::Road, StageKind::Tube, StageKind::Road]);
        let chain = shaped.stage_chain(&runs[1]).unwrap();
        assert_eq!(chain.leaf_flags, crate::curve::TUNNEL_FLAGS);
        let leaf = chain.frame.segments.last().unwrap();
        assert_eq!((leaf.statics[0], leaf.statics[6], leaf.statics[7]), (60.0, 40.0, 0.0));
        // Checkpoints sit on the axis, r above the road curve, 140 wide.
        let t = (runs[1].times.0 + runs[1].times.1) / 2.0;
        let c = crate::checkpoints::compile(&chain.frame, t, t + 0.01, 0.0);
        let floor = track.chain.translation(t);
        let up = track.chain.up(t);
        let axis: [f32; 3] = std::array::from_fn(|k| floor[k] + TUNNEL_RADIUS * up[k]);
        assert!(close(c.start.position, axis, 1e-2), "{:?} vs {axis:?}", c.start.position);
        assert!((c.width - 140.0).abs() < 1e-3);
        // The wall runs flat along the floor, round the sides, over the ceiling.
        let d = (runs[1].distances.0 + runs[1].distances.1) / 2.0;
        let floor_mid = shaped.surface_frame(d, 0.0).unwrap();
        assert!(close(floor_mid.position, shaped.surface_frame(d, 0.0).unwrap().position, 1e-4));
        let half = TUNNEL_FLAT + std::f32::consts::PI * TUNNEL_RADIUS / 2.0;
        let arc = |lateral: f32| shaped.surface_frame(d, lateral).unwrap();
        let full = 2.0 * TUNNEL_FLAT + std::f32::consts::PI * TUNNEL_RADIUS;
        let side = arc(half / full);
        let height: f32 = (0..3).map(|k| (side.position[k] - floor_mid.position[k]) * floor_mid.up[k]).sum();
        let out: f32 = (0..3).map(|k| (side.position[k] - floor_mid.position[k]).powi(2)).sum::<f32>().sqrt();
        assert!((height - TUNNEL_RADIUS).abs() < 0.5, "side point is r up: {height}");
        assert!((out - (TUNNEL_FLAT + TUNNEL_RADIUS).hypot(TUNNEL_RADIUS)).abs() < 0.5, "and flat + r out: {out}");
        let ceiling = arc(1.0);
        let top: f32 = (0..3).map(|k| (ceiling.position[k] - floor_mid.position[k]) * floor_mid.up[k]).sum();
        assert!((top - 2.0 * TUNNEL_RADIUS).abs() < 0.5, "ceiling is 2r up: {top}");
        assert!(!shaped.tube_strips(256).is_empty());
        assert!(track.clone().with_shape(tunnel).is_err(), "tunnels are sections");
        assert!(Shape::Tunnel { radius: 30.0, flat: -1.0 }.check().is_err());
        let json: ShapeSection = serde_json::from_str(r#"{"from": 1, "to": 200, "shape": {"kind": "tunnel", "radius": 30}}"#).unwrap();
        assert_eq!(json.shape, tunnel);
    }

    #[test]
    fn rail_stretches_clear_their_leaf_bits_and_barriers() {
        let track = LoopParams::default().stadium().unwrap();
        let lap = track.lap_length();
        let stretch = |from: f32, rails| RailSection { from, to: from + 300.0, rails, hidden: false };
        let railed = track
            .clone()
            .with_rails(&[stretch(lap * 0.2, Rails::None), stretch(lap * 0.5, Rails::Right), stretch(lap * 0.7, Rails::Left)])
            .unwrap();
        let runs = railed.runs();
        assert_eq!(runs.iter().map(|r| r.stage.rails).collect::<Vec<_>>(), [Rails::Both, Rails::None, Rails::Both, Rails::Right, Rails::Both, Rails::Left, Rails::Both]);
        let flags: Vec<u32> = runs.iter().map(|run| railed.stage_chain(run).unwrap().leaf_flags).collect();
        assert_eq!(flags, [0x0200_0c00, 0x0200_0000, 0x0200_0c00, 0x0200_0800, 0x0200_0c00, 0x0200_0400, 0x0200_0c00], "raced: 0x800 right, 0x400 left");
        // No barrier vertex beside a missing rail.
        let none = &runs[1];
        let (a, b) = (none.distances.0 + 5.0, none.distances.1 - 5.0);
        let (mid, _) = railed.surface_frame((a + b) / 2.0, 0.0).map(|f| (f.position, f.up)).unwrap();
        let near = |strips: &[Vec<[f32; 12]>]| strips.iter().flatten().filter(|v| (0..3).map(|k| (v[k] - mid[k]).powi(2)).sum::<f32>().sqrt() < 60.0).count();
        assert!(near(&track.barrier_strips(256)) > 0);
        assert_eq!(near(&railed.barrier_strips(256)), 0);
        // A one-rail stretch keeps the barrier on that edge only.
        let strips = railed.barrier_strips(256);
        for (run, side) in [(&runs[3], 1.0f32), (&runs[5], -1.0)] {
            let d = (run.distances.0 + run.distances.1) / 2.0;
            let edge = |lateral: f32| railed.surface_frame(d, lateral).unwrap().position;
            let count = |p: [f32; 3]| strips.iter().flatten().filter(|v| (0..3).map(|k| (v[k] - p[k]).powi(2)).sum::<f32>().sqrt() < 12.0).count();
            assert!(count(edge(side)) > 0, "{:?}: barrier on the railed edge", run.stage.rails);
            assert_eq!(count(edge(-side)), 0, "{:?}: no barrier on the open edge", run.stage.rails);
        }
    }

    #[test]
    fn rail_stretches_must_be_road_sorted_and_leave_the_line_railed() {
        let track = LoopParams::default().stadium().unwrap();
        let lap = track.lap_length();
        let rail = |from: f32, to: f32| RailSection { from, to, rails: Rails::None, hidden: false };
        assert!(track.clone().with_rails(&[rail(0.0, 300.0)]).is_err(), "must start after the line");
        assert!(track.clone().with_rails(&[rail(lap - 300.0, lap)]).is_err(), "the last node keeps its rails");
        assert!(track.clone().with_rails(&[rail(900.0, 940.0)]).is_err(), "too short");
        assert!(track.clone().with_rails(&[rail(900.0, 1300.0), rail(1200.0, 1600.0)]).is_err(), "overlapping");
        assert!(track.clone().with_rails(&[rail(f32::NAN, 1300.0)]).is_err());
        let piped = track
            .clone()
            .with_sections(&[ShapeSection { from: 1500.0, to: 2000.0, shape: Shape::Pipe { radius: PIPE_RADIUS }, transition: 150.0, hidden: false, sizes: Vec::new() }])
            .unwrap();
        assert!(piped.clone().with_rails(&[rail(1100.0, 1500.0)]).is_err(), "clear of the transitions");
        assert!(piped.with_rails(&[rail(400.0, 900.0)]).is_ok());
        assert_eq!(track.clone().with_rails(&[]).unwrap(), track);
    }

    #[test]
    fn profile_stretches_add_a_strength_segment_and_a_profile_leaf() {
        let track = LoopParams::default().stadium().unwrap();
        let lap = track.lap_length();
        let bank = ProfileSection { from: lap * 0.3, to: lap * 0.5, kind: ProfileKind::BankRight, height: 30.0, blend: 100.0, hidden: false };
        let profiled = track.clone().with_profiles(&[bank]).unwrap();
        // Checkpoints follow the chain above the leaf: unchanged (as retail, 480/480).
        assert_eq!(profiled.checkpoints(), track.checkpoints());
        let runs = profiled.runs();
        assert_eq!(runs.iter().map(|r| r.stage.profile).collect::<Vec<_>>(), [None, Some(0), None]);
        let stage = profiled.stage_chain(&runs[1]).unwrap();
        assert_eq!(stage.leaf_flags, PROFILE_FLAGS);
        let segments = stage_segments(&stage);
        let flags = |s: &GeneratedSegment| u32::from_be_bytes(s.fields[0..4].try_into().unwrap());
        assert_eq!(segments.iter().map(flags).collect::<Vec<_>>(), [PATH_SEGMENT_FLAGS, PATH_SEGMENT_FLAGS, PROFILE_FLAGS]);
        // The strength (sy) eases from 0 to the height and back to 0 at the run's ends.
        let (strength, leaf) = stage.profile.unwrap();
        let (t0, t1) = runs[1].times;
        assert!(strength.scale(t0)[1].abs() < 1e-3 && strength.scale(t1)[1].abs() < 1e-3);
        assert!((strength.scale((t0 + t1) / 2.0)[1] - 30.0).abs() < 1e-3);
        assert_eq!(leaf.translation(0.0)[0], -0.5);
        assert_eq!(leaf.translation(1000.0), [0.5, 1.0, 0.0]);
        // The road surface and the right barrier rise; the left edge stays down.
        let d = (runs[1].distances.0 + runs[1].distances.1) / 2.0;
        let up = |lateral: f32| {
            let (flat, raised) = (track.surface_frame(d, lateral).unwrap(), profiled.surface_frame(d, lateral).unwrap());
            (0..3).map(|k| (raised.position[k] - flat.position[k]) * flat.up[k]).sum::<f32>()
        };
        assert!((up(1.0) - 30.0).abs() < 0.5, "{}", up(1.0));
        assert!(up(-1.0).abs() < 1e-3 && (0.0..5.0).contains(&up(0.0)), "{} {}", up(-1.0), up(0.0));
        let road = profiled.road_strips(256);
        assert!(road.len() > track.road_strips(256).len(), "profile road is drawn in columns");
        let top = road.iter().flatten().map(|v| v[1]).fold(f32::MIN, f32::max);
        assert!(top > track.road_strips(256).iter().flatten().map(|v| v[1]).fold(f32::MIN, f32::max) + 25.0);
    }

    /// The shortest stretch builds wherever it is put.
    #[test]
    fn the_shortest_stretch_of_each_kind_has_a_node_of_its_own() {
        let track = LoopParams::default().stadium().unwrap();
        let whole = |t: &GeneratedTrack| {
            let (points, lap) = t.checkpoints();
            t.runs().iter().all(|r| r.distances.1 > r.distances.0) && points.len() == t.to_graph().checkpoints.len() && lap > 0.0
        };
        for k in 0..40 {
            let (from, to) = (900.0 + 7.3 * k as f32, 900.0 + 7.3 * k as f32 + MIN_SECTION);
            let railed = track.clone().with_rails(&[RailSection { from, to, rails: Rails::None, hidden: false }]).unwrap();
            assert!(railed.runs().iter().any(|r| r.stage.rails == Rails::None), "{from}");
            assert!(whole(&railed), "{from}");
            let raised = track.clone().with_profiles(&[ProfileSection { from, to, kind: ProfileKind::Hump, height: 5.0, blend: 20.0, hidden: false }]).unwrap();
            assert!(whole(&raised), "{from}");
            let tube = track.clone().with_sections(&[ShapeSection { from, to, shape: Shape::Pipe { radius: 40.0 }, transition: 0.0, hidden: false, sizes: Vec::new() }]).unwrap();
            assert!(whole(&tube), "{from}");
        }
    }

    #[test]
    fn profile_stretches_are_checked() {
        let track = LoopParams::default().stadium().unwrap();
        let lap = track.lap_length();
        let p = |from: f32, to: f32, height: f32| ProfileSection { from, to, kind: ProfileKind::Bowl, height, blend: 100.0, hidden: false };
        assert!(track.clone().with_profiles(&[p(0.0, 300.0, 20.0)]).is_err(), "must start after the line");
        assert!(track.clone().with_profiles(&[p(lap - 300.0, lap, 20.0)]).is_err(), "ends before the line");
        assert!(track.clone().with_profiles(&[p(900.0, 940.0, 20.0)]).is_err(), "too short");
        assert!(track.clone().with_profiles(&[p(900.0, 1300.0, 20.0), p(1200.0, 1600.0, 20.0)]).is_err(), "overlapping");
        assert!(track.clone().with_profiles(&[p(900.0, 1300.0, 251.0)]).is_err(), "too tall");
        assert!(track.clone().with_profiles(&[p(900.0, 1300.0, -20.0)]).is_ok(), "a dip");
        let json: ProfileSection = serde_json::from_str(r#"{"from": 900, "to": 1300, "kind": "hump", "height": 8}"#).unwrap();
        assert_eq!((json.kind, json.blend), (ProfileKind::Hump, DEFAULT_PROFILE_BLEND));
        // Unit shapes: 0 on the flat side, 1 at the raised edge or middle.
        assert_eq!((ProfileKind::BankRight.height(-0.5), ProfileKind::BankRight.height(0.5)), (0.0, 1.0));
        assert_eq!((ProfileKind::BankLeft.height(-0.5), ProfileKind::BankLeft.height(0.5)), (1.0, 0.0));
        assert_eq!((ProfileKind::Bowl.height(0.0), ProfileKind::Hump.height(0.0), ProfileKind::Valley.height(0.0)), (0.0, 1.0, -1.0));
        for (kind, _) in ProfileKind::ALL {
            let range = if kind == ProfileKind::Valley { -1.0 - 1e-4..=1e-4 } else { -1e-4..=1.0 + 1e-4 };
            assert!((0..=100).all(|i| range.contains(&kind.height(i as f32 / 100.0 - 0.5))), "{kind:?} stays in its unit range");
        }
    }

    fn close(a: [f32; 3], b: [f32; 3], tolerance: f32) -> bool {
        a.iter().zip(b).all(|(x, y)| (x - y).abs() <= tolerance)
    }

    #[test]
    fn stadium_is_closed_continuous_and_on_the_centerline() {
        let params = LoopParams::default();
        let track = params.stadium().unwrap();
        let curves = &track.chain;
        assert!(close(curves.translation(0.0), [0.0, 600.0, 0.0], 1e-3));
        assert!(close(curves.translation(LOOP_TIME), [0.0, 600.0, 0.0], 1e-3));
        assert!(close(curves.forward(0.0), curves.forward(LOOP_TIME), 1e-4));
        assert_eq!(curves.width(3.3), 96.0);
        let (r, l) = (250.0f32, 800.0f32);
        let speed = params.lap_length() as f32 / LOOP_TIME;
        for i in 0..=4000 {
            let t = LOOP_TIME * i as f32 / 4000.0;
            let p = curves.translation(t);
            assert!((p[1] - 600.0).abs() < 1e-3);
            // Distance from the stadium's centerline.
            let (x, z) = (p[0], p[2]);
            let off = if (-l..=0.0).contains(&z) {
                x.abs().min((x - 2.0 * r).abs())
            } else {
                let cz = if z < -l { -l } else { 0.0 };
                (((x - r).powi(2) + (z - cz).powi(2)).sqrt() - r).abs()
            };
            assert!(off < 0.05, "t={t} p={p:?} off={off}");
            // Heading follows the curve tangent, at constant speed.
            let h = 1e-3;
            if t < h || t > LOOP_TIME - h {
                continue;
            }
            let (a, b) = (curves.translation(t - h), curves.translation(t + h));
            let len = ((b[0] - a[0]).powi(2) + (b[2] - a[2]).powi(2)).sqrt();
            let tangent = [(b[0] - a[0]) / len, 0.0, (b[2] - a[2]) / len];
            assert!(close(curves.forward(t), tangent, 2e-3), "t={t}");
            assert!((len / (2.0 * h) - speed).abs() < speed * 0.02, "t={t} speed {}", len / (2.0 * h));
        }
    }

    #[test]
    fn a_cross_section_is_what_its_parts_say_and_the_lap_is_as_long_as_its_sections() {
        let mut layout: crate::layout::Layout = serde_json::from_str(include_str!("../../../examples/layouts/demo-effects.json")).unwrap();
        for bank in [0.0, 25.0] {
            layout.points[2].bank = bank;
            let track = layout.track().unwrap();
            for i in 0..200 {
                let t = LOOP_TIME * i as f32 / 199.0;
                assert_eq!(track.chain.cross_section(t), (track.chain.translation(t), track.chain.right(t), track.chain.up(t), track.chain.width(t)));
            }
            assert!([1024, 8192].iter().any(|&steps| track.sections(steps).last().unwrap().distance == track.lap_length()));
        }
    }

    #[test]
    fn checkpoints_chain_to_the_lap_length() {
        let params = LoopParams::default();
        let track = params.stadium().unwrap();
        let (records, length) = track.checkpoints();
        assert_eq!(records.len(), 64);
        assert!((f64::from(length) - params.lap_length()).abs() < 0.5, "{length}");
        for pair in records.windows(2) {
            assert_eq!(pair[0].distance_end, pair[1].distance_start);
            assert_eq!(pair[0].t1, pair[1].t0);
        }
        assert_eq!((records[0].t0, records[63].t1), (0.0, LOOP_TIME));
        assert!(records.iter().all(|r| r.width == 96.0));
    }

    #[test]
    fn road_strips_cover_the_loop_with_upward_winding() {
        let track = LoopParams::default().stadium().unwrap();
        let strips = track.road_strips(192);
        assert_eq!(strips.len(), 16);
        assert!(strips.iter().all(|strip| strip.len() == 26));
        let first = &strips[0];
        // Left edge at x = -48, right at +48 on the first straight.
        assert!((first[0][0] + 48.0).abs() < 1e-3 && (first[1][0] - 48.0).abs() < 1e-3);
        for strip in &strips {
            for tri in strip.windows(3).step_by(2) {
                let a = [tri[1][0] - tri[0][0], tri[1][2] - tri[0][2]];
                let b = [tri[2][0] - tri[0][0], tri[2][2] - tri[0][2]];
                // y of (a × b) with a = (ax, 0, az), b = (bx, 0, bz): az*bx - ax*bz.
                assert!(a[1] * b[0] - a[0] * b[1] > 0.0, "downward triangle");
            }
        }
        let end = strips.last().unwrap();
        let closing = end[end.len() - 2];
        assert!((closing[0] + 48.0).abs() < 1e-2 && closing[2].abs() < 1e-2);
    }

    #[test]
    fn barriers_are_left_undrawn_over_a_stretch_and_rails_are_read_by_distance() {
        let track = LoopParams::default().stadium().unwrap();
        let all = track.barrier_strips(256);
        let cut = track.barrier_strips_without(256, &[(1000.0, 1400.0)]);
        let sampler = track.surface_sampler();
        let inside = |strips: &[Vec<[f32; 12]>]| {
            let middle = sampler.cross_section(1200.0).unwrap().centre;
            strips.iter().flatten().filter(|v| (0..3).map(|k| (v[k] - middle[k]).powi(2)).sum::<f32>().sqrt() < 120.0).count()
        };
        assert!(inside(&all) > 0 && inside(&cut) == 0, "{} {}", inside(&all), inside(&cut));
        // They run right up to the stretch's ends.
        let near = |strips: &[Vec<[f32; 12]>], d: f32| {
            let c = sampler.cross_section(d).unwrap().centre;
            strips.iter().flatten().map(|v| (0..3).map(|k| (v[k] - c[k]).powi(2)).sum::<f32>().sqrt()).fold(f32::MAX, f32::min)
        };
        let half = sampler.cross_section(1000.0).unwrap().half_width;
        assert!(near(&cut, 1000.0) < half + 8.0 && near(&cut, 1400.0) < half + 8.0, "{} {}", near(&cut, 1000.0), near(&cut, 1400.0));
        assert_eq!(track.rails_at(1200.0), Rails::Both);
        let railed = track.clone().with_rails(&[RailSection { from: 1000.0, to: 1400.0, rails: Rails::Left, hidden: false }]).unwrap();
        assert_eq!((railed.rails_at(1200.0), railed.rails_at(2000.0)), (Rails::Left, Rails::Both));
        let tube = ShapeSection { from: 1500.0, to: 2100.0, shape: Shape::Tunnel { radius: TUNNEL_RADIUS, flat: TUNNEL_FLAT }, transition: 0.0, hidden: false, sizes: Vec::new() };
        assert_eq!(track.clone().with_sections(&[tube]).unwrap().rails_at(1800.0), Rails::None);
    }

    #[test]
    fn barrier_strips_face_the_road_at_its_edges() {
        let track = LoopParams::default().stadium().unwrap();
        let strips = track.barrier_strips(192);
        assert_eq!(strips.len(), 2 * 2 * 16);
        // Right wall on the first straight is at x = +48 facing -x.
        let v = strips[0][0];
        assert!((v[0] - 48.0).abs() < 1e-3 && (v[1] - 601.14).abs() < 1e-3 && (v[3] + 1.0).abs() < 1e-6);
        for strip in &strips {
            for (index, tri) in strip.windows(3).enumerate() {
                let a = [tri[1][0] - tri[0][0], tri[1][1] - tri[0][1], tri[1][2] - tri[0][2]];
                let b = [tri[2][0] - tri[0][0], tri[2][1] - tri[0][1], tri[2][2] - tri[0][2]];
                let cross = [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
                let dot: f32 = (0..3).map(|k| cross[k] * tri[0][3 + k]).sum();
                // GX strips alternate winding; even triangles carry the strip's facing.
                if index % 2 == 0 {
                    assert!(dot > 0.0, "triangle faces away from its normal");
                }
            }
        }
    }

    #[test]
    fn hills_follow_the_profile_with_matching_pitch() {
        let params = LoopParams { hill: 80.0, hills: 2, ..Default::default() };
        let track = params.stadium().unwrap();
        let curves = &track.chain;
        let speed = params.lap_length() as f32 / LOOP_TIME;
        let mut top: f32 = 0.0;
        for i in 1..4000 {
            let t = LOOP_TIME * i as f32 / 4000.0;
            let expected = 600.0 + 40.0 * (1.0 - (std::f32::consts::TAU * 2.0 * t / LOOP_TIME).cos());
            let p = curves.translation(t);
            assert!((p[1] - expected).abs() < 0.02, "t={t} y={} expected {expected}", p[1]);
            top = top.max(p[1]);
            // Forward matches the 3D tangent.
            let h = 1e-3;
            if t < h || t > LOOP_TIME - h {
                continue;
            }
            let (a, b) = (curves.translation(t - h), curves.translation(t + h));
            let d: [f32; 3] = std::array::from_fn(|k| b[k] - a[k]);
            let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
            let tangent = d.map(|v| v / len);
            assert!(close(curves.forward(t), tangent, 3e-3), "t={t} {:?} vs {tangent:?}", curves.forward(t));
            let horizontal = (d[0] * d[0] + d[2] * d[2]).sqrt() / (2.0 * h);
            assert!((horizontal - speed).abs() < speed * 0.02);
        }
        assert!((top - 680.0).abs() < 0.1);
        // Road and barrier normals are the curve's up vector, not +y.
        let strips = track.road_strips(192);
        assert!(strips.iter().flatten().any(|v| v[4] < 0.99));
        assert!(strips.iter().flatten().all(|v| v[4] > 0.9));
        let (records, length) = track.checkpoints();
        assert!(f64::from(length) > params.lap_length());
        assert_eq!(records.len(), 64);
    }

    #[test]
    fn banked_turns_roll_the_road_inward() {
        let params = LoopParams { bank: 20.0, ..Default::default() };
        let track = params.stadium().unwrap();
        assert_eq!(track.chain.segments.len(), 3);
        let flat = LoopParams::default().stadium().unwrap();
        // Same centreline and heading as the flat loop.
        for i in 0..=400 {
            let t = LOOP_TIME * i as f32 / 400.0;
            assert!(close(track.chain.translation(t), flat.chain.translation(t), 1e-3));
            assert!(close(track.chain.forward(t), flat.chain.forward(t), 1e-4));
        }
        // Mid first turn (heading +x, turning right toward +z): the right
        // edge (+z side, inside) is lower, by the full bank.
        let mid = (800.0 + std::f32::consts::PI * 125.0) / (params.lap_length() as f32 / LOOP_TIME);
        let right = track.chain.right(mid);
        assert!((right[1] + 20f32.to_radians().sin()).abs() < 1e-3, "{right:?}");
        assert!(track.chain.right(0.5)[1].abs() < 1e-6, "straights stay flat");
        assert_eq!(track.chain.width(mid), 96.0);
        let graph = track.to_graph();
        assert_eq!(graph.segments.len(), 3);
        assert_eq!(graph.checkpoints.len(), 64);
        assert_eq!(graph.grid.len(), 64);
    }

    #[test]
    fn a_twist_rolls_the_back_straight_and_ends_upright() {
        let params = LoopParams { twist: 360.0, ..Default::default() };
        let track = params.stadium().unwrap();
        let speed = params.lap_length() as f32 / LOOP_TIME;
        let back_start = (800.0 + std::f32::consts::PI * 250.0) / speed;
        let back_end = back_start + 800.0 / speed;
        let mid = 0.5 * (back_start + back_end);
        // Upside down halfway along the back straight, upright at both ends.
        assert!((track.chain.up(mid)[1] + 1.0).abs() < 1e-4, "{:?}", track.chain.up(mid));
        for t in [0.0, back_start, back_end, LOOP_TIME - 1e-3] {
            assert!((track.chain.up(t)[1] - 1.0).abs() < 1e-4, "t={t} {:?}", track.chain.up(t));
        }
        let flat = LoopParams::default().stadium().unwrap();
        for i in 0..=400 {
            let t = LOOP_TIME * i as f32 / 400.0;
            assert!(close(track.chain.translation(t), flat.chain.translation(t), 1e-3));
        }
    }

    #[test]
    fn local_grid_lists_cover_the_road_and_keep_node_0_local() {
        let track = LoopParams::default().stadium().unwrap();
        let (records, _) = track.checkpoints();
        let grid = grid_lists(&records, &[]);
        let positions: Vec<[f32; 3]> = records.iter().flat_map(|r| [r.start.position, r.end.position]).collect();
        let min_x = positions.iter().map(|p| p[0]).fold(f32::MAX, f32::min);
        let max_x = positions.iter().map(|p| p[0]).fold(f32::MIN, f32::max);
        let min_z = positions.iter().map(|p| p[2]).fold(f32::MAX, f32::min);
        let max_z = positions.iter().map(|p| p[2]).fold(f32::MIN, f32::max);
        let cell = |x: f32, z: f32| {
            let cx = (((x - min_x) / ((max_x - min_x) / 8.0)).floor() as i32).clamp(0, 7) as usize;
            let cz = (((z - min_z) / ((max_z - min_z) / 8.0)).floor() as i32).clamp(0, 7) as usize;
            cz * 8 + cx
        };
        // Every point on the road surface lies in a cell listing its node.
        for (node, record) in records.iter().enumerate() {
            for step in 0..=10 {
                let t = record.t0 + (record.t1 - record.t0) * step as f32 / 10.0;
                let c = track.chain.translation(t);
                let r = track.chain.right(t);
                for lateral in [-48.0, -24.0, 0.0, 24.0, 48.0] {
                    let (x, z) = (c[0] + lateral * r[0], c[2] + lateral * r[2]);
                    assert!(grid[cell(x, z)].contains(&(node as u16)), "node {node} t {t} lateral {lateral}");
                }
            }
        }
        // Node 0 is not listed across the course.
        let with_zero = grid.iter().filter(|list| list.contains(&0)).count();
        assert!(with_zero <= 8, "node 0 in {with_zero} cells");
        assert!(grid.iter().all(|list| list.windows(2).all(|w| w[0] < w[1])));
    }

    #[test]
    fn rejects_bad_parameters() {
        for params in [
            LoopParams { radius: 0.0, ..Default::default() },
            LoopParams { straight: -1.0, ..Default::default() },
            LoopParams { height: f32::NAN, ..Default::default() },
            LoopParams { width: f32::INFINITY, ..Default::default() },
            LoopParams { nodes: 3, ..Default::default() },
            LoopParams { hill: f32::NAN, ..Default::default() },
            LoopParams { hills: 0, ..Default::default() },
            LoopParams { bank: 90.0, ..Default::default() },
            LoopParams { twist: 1080.0, ..Default::default() },
            LoopParams { twist: 180.0, ..Default::default() },
        ] {
            assert!(params.stadium().is_err(), "{params:?}");
        }
    }
}

/// Gameplay surfaces on a generated track, by distance along the lap from the
/// start line (the game's own progress measure; see Rung 3h).
#[derive(Debug, Clone, Default, PartialEq, serde::Deserialize, serde::Serialize)]
pub struct Effects {
    #[serde(default)]
    pub dash: Vec<DashPlate>,
    #[serde(default)]
    pub recover: Vec<RecoverStrip>,
    /// Patches on other static-collision surface layers, for surfaces not
    /// yet named (jump, slip, drag candidates: layers 4–9; see
    /// working notes "2026-09-24-m5-surface-layer-survey").
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub surfaces: Vec<SurfacePatch>,
}

impl Effects {
    pub fn is_empty(&self) -> bool {
        self.dash.is_empty() && self.recover.is_empty() && self.surfaces.is_empty()
    }
}

/// A patch of static-collision surface `layer`, from `from` to `to` along
/// the lap, centred `lateral` across the road (round the wall in a tube)
/// and `width` wide.
#[derive(Debug, Clone, PartialEq, serde::Deserialize, serde::Serialize)]
pub struct SurfacePatch {
    pub layer: usize,
    pub from: f32,
    pub to: f32,
    #[serde(default)]
    pub lateral: f32,
    pub width: f32,
    /// Kept in the layout but left off the track (the editor's Hide).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
}
/// A dash plate centred `at` along the lap and `lateral` across the road
/// (−1 left edge, 0 centre, +1 right edge).
#[derive(Debug, Clone, PartialEq, serde::Deserialize, serde::Serialize)]
pub struct DashPlate {
    pub at: f32,
    #[serde(default)]
    pub lateral: f32,
    #[serde(default = "default_dash_size")]
    pub length: f32,
    #[serde(default = "default_dash_size")]
    pub width: f32,
    /// Kept in the layout but left off the track (the editor's Hide).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
}
fn default_dash_size() -> f32 {
    20.0
}

/// Which road edges carry a recover strip.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Side {
    #[default]
    Both,
    Left,
    Right,
}

/// A recover (pit) lane from `from` to `to` along the lap, `width` wide
/// (default 40% of the half width, like COURSE01's lanes): inward from the
/// `side` road edges, or, with `lateral`, one lane centred there (−1 left
/// edge … +1 right edge, like [`DashPlate::lateral`]; `side` is then unused).
#[derive(Debug, Clone, PartialEq, serde::Deserialize, serde::Serialize)]
pub struct RecoverStrip {
    pub from: f32,
    pub to: f32,
    #[serde(default)]
    pub side: Side,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lateral: Option<f32>,
    /// Kept in the layout but left off the track (the editor's Hide).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
}
/// The lanes of `strip` across a road `half_width` wide: (left, right)
/// offsets from the centre, each lane inside the road.
pub fn recover_lanes(strip: &RecoverStrip, half_width: f32) -> Vec<(f32, f32)> {
    let hw = half_width.max(0.0);
    let lane = strip.width.unwrap_or(0.4 * hw).clamp(1.0_f32.min(hw), hw);
    match strip.lateral {
        Some(lateral) => {
            let left = (lateral * hw - lane / 2.0).clamp(-hw, hw - lane);
            vec![(left, left + lane)]
        }
        None => {
            let mut lanes = Vec::new();
            if matches!(strip.side, Side::Both | Side::Left) {
                lanes.push((-hw, -hw + lane));
            }
            if matches!(strip.side, Side::Both | Side::Right) {
                lanes.push((hw - lane, hw));
            }
            lanes
        }
    }
}

/// Linear interpolation of the road frame at `distance`.
fn section_at(sections: &[Section], distance: f32) -> Section {
    let i = sections.partition_point(|s| s.distance < distance).clamp(1, sections.len() - 1);
    let (a, b) = (&sections[i - 1], &sections[i]);
    let f = ((distance - a.distance) / (b.distance - a.distance).max(1e-6)).clamp(0.0, 1.0);
    let mix = |x: [f32; 3], y: [f32; 3]| std::array::from_fn(|k| x[k] + (y[k] - x[k]) * f);
    Section {
        center: mix(a.center, b.center),
        right: mix(a.right, b.right),
        up: mix(a.up, b.up),
        half_width: a.half_width + (b.half_width - a.half_width) * f,
        distance,
        profile: match (a.profile, b.profile) {
            (Some(pa), Some(pb)) => Some(Profile::mix(pa, pb, f)),
            (pa, pb) => if f < 0.5 { pa } else { pb },
        },
        raise: match (a.raise, b.raise) {
            (Some((kind, ha)), Some((_, hb))) => Some((kind, ha + (hb - ha) * f)),
            (Some((kind, h)), None) => Some((kind, h * (1.0 - f))),
            (None, Some((kind, h))) => Some((kind, h * f)),
            (None, None) => None,
        },
    }
}

/// One cross-section of the road, as surfaces are placed: centre, unit right
/// vector and half width at `distance` along the lap.
#[derive(Debug, Clone, PartialEq)]
pub struct RoadSample {
    pub distance: f32,
    pub centre: [f32; 3],
    pub right: [f32; 3],
    pub half_width: f32,
    /// Surface points at evenly spaced laterals from −1 to +1: the two road
    /// edges, or 17 points round a tube stage's arc (for picking).
    pub rim: Vec<[f32; 3]>,
}

/// A point on the road surface with its unit forward and up directions.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SurfaceFrame {
    pub position: [f32; 3],
    pub forward: [f32; 3],
    pub up: [f32; 3],
}

/// A road's cross-section: its centre on the surface, the unit vectors
/// across (towards the right edge), up and along it, and half its width.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CrossSection {
    pub centre: [f32; 3],
    pub right: [f32; 3],
    pub up: [f32; 3],
    pub forward: [f32; 3],
    pub half_width: f32,
}

/// Pit-stripe repeat along a lane: `C01_POWER_UP` submesh 2 runs uv0 v over
/// 13 units across ~286 units of lane.
pub const PIT_V_UNITS: f32 = 22.0;

/// Section spacing used to place surfaces, in course units.
pub(crate) const SURFACE_STEP: f32 = 8.0;

/// The length of the road's drawn quads that painted areas allow for: the
/// builder's plain road and looks have a row every 16 units, rounded to the
/// lap.
const DRAWN_ROW: f32 = 17.0;

/// A surface effect's rectangle on the road: collision `layer`, lap
/// distances `from..to` and lateral units `left..right` from the centre line
/// (round the wall in a tube).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SurfaceRect {
    pub layer: usize,
    pub from: f32,
    pub to: f32,
    pub left: f32,
    pub right: f32,
}

/// A generated lap, or one branch's route B, sampled for surface placement
/// (see [`GeneratedTrack::surface_sampler`] and
/// [`GeneratedTrack::route_sampler`]). Distances run from the start line, or
/// along route B from the fork.
#[derive(Debug, Clone, PartialEq)]
pub struct SurfaceSampler {
    lap: f32,
    sections: Vec<Section>,
}

impl SurfaceSampler {
    /// The road through `frames` (first to last, once round), flat across.
    pub fn of_frames(frames: &[crate::warp::Frame]) -> Option<SurfaceSampler> {
        let mut distance = 0.0;
        let mut before: Option<[f64; 3]> = None;
        let sections: Vec<Section> = frames
            .iter()
            .map(|f| {
                distance += before.map_or(0.0, |b| (0..3).map(|k| (f.origin[k] - b[k]).powi(2)).sum::<f64>().sqrt());
                before = Some(f.origin);
                let single = |v: [f64; 3]| v.map(|v| v as f32);
                Section { center: single(f.origin), right: single(f.right), up: single(f.up), half_width: f.width as f32 / 2.0, distance: distance as f32, profile: None, raise: None }
            })
            .collect();
        (sections.len() > 1 && distance.is_finite() && distance > 0.0).then_some(SurfaceSampler { lap: distance as f32, sections })
    }

    /// Same as [`GeneratedTrack::surface_polygons`]: each of
    /// [`SurfaceSampler::rects`] as two triangles.
    pub fn polygons(&self, effects: &Effects) -> Result<Vec<gx_formats::coli_layout::SurfacePolygon>, GenerateError> {
        use gx_formats::coli_layout::SurfacePolygon;
        // Two triangles per rectangle (banked and twisted road is not
        // planar), wound counter-clockwise seen from above the road like
        // retail dash plates.
        Ok(self
            .rects(effects)?
            .into_iter()
            .flat_map(|r| {
                let (s0, s1) = (self.at(r.from), self.at(r.to));
                let v = [s0.surface(r.left).0, s0.surface(r.right).0, s1.surface(r.right).0, s1.surface(r.left).0];
                [SurfacePolygon { layer: r.layer, vertices: vec![v[0], v[1], v[2]] }, SurfacePolygon { layer: r.layer, vertices: vec![v[0], v[2], v[3]] }]
            })
            .collect())
    }

    fn at(&self, distance: f32) -> Section {
        section_at(&self.sections, distance)
    }

    /// The surface point `across` units right of the centre line (round the
    /// wall in a tube, over a raised profile) at lap `distance`, and the
    /// unit normal on the driven side there.
    pub fn point(&self, distance: f32, across: f32) -> ([f32; 3], [f32; 3]) {
        self.at(distance).surface(across)
    }

    /// Each dash plate, recover lane piece and surface patch as a
    /// rectangle on the road surface, in the order and pieces the
    /// collision polygons use.
    pub fn rects(&self, effects: &Effects) -> Result<Vec<SurfaceRect>, GenerateError> {
        use gx_formats::coli_layout::{SURFACE_DASH, SURFACE_RECOVER};
        let lap = self.lap;
        let in_lap = |d: f32| d.is_finite() && (0.0..=lap).contains(&d);
        let rect = |layer, from, to, left, right| SurfaceRect { layer, from, to, left, right };
        let mut rects = Vec::new();
        for dash in &effects.dash {
            let (d0, d1) = (dash.at - dash.length / 2.0, dash.at + dash.length / 2.0);
            if !in_lap(d0) || !in_lap(d1) || dash.width <= 0.0 || !dash.lateral.is_finite() {
                return Err(GenerateError::Parameter("dash plate position"));
            }
            let centre = dash.lateral * self.at(dash.at).half_across();
            rects.push(rect(SURFACE_DASH, d0, d1, centre - dash.width / 2.0, centre + dash.width / 2.0));
        }
        for strip in &effects.recover {
            if !in_lap(strip.from) || !in_lap(strip.to) || strip.to <= strip.from || strip.lateral.is_some_and(|l| !l.is_finite()) {
                return Err(GenerateError::Parameter("recover strip range"));
            }
            let pieces = ((strip.to - strip.from) / (2.0 * SURFACE_STEP)).ceil().max(1.0) as usize;
            for piece in 0..pieces {
                let d0 = strip.from + (strip.to - strip.from) * piece as f32 / pieces as f32;
                let d1 = strip.from + (strip.to - strip.from) * (piece + 1) as f32 / pieces as f32;
                for (left, right) in recover_lanes(strip, self.at((d0 + d1) / 2.0).half_across()) {
                    rects.push(rect(SURFACE_RECOVER, d0, d1, left, right));
                }
            }
        }
        for patch in &effects.surfaces {
            let fits = patch.layer < gx_formats::coli_layout::SURFACE_LAYERS
                && in_lap(patch.from)
                && in_lap(patch.to)
                && patch.to > patch.from
                && patch.lateral.is_finite()
                && patch.width.is_finite()
                && patch.width > 0.0;
            if !fits {
                return Err(GenerateError::Parameter("surface patch"));
            }
            let pieces = ((patch.to - patch.from) / (2.0 * SURFACE_STEP)).ceil().max(1.0) as usize;
            for piece in 0..pieces {
                let d0 = patch.from + (patch.to - patch.from) * piece as f32 / pieces as f32;
                let d1 = patch.from + (patch.to - patch.from) * (piece + 1) as f32 / pieces as f32;
                let centre = patch.lateral * self.at((d0 + d1) / 2.0).half_across();
                rects.push(rect(patch.layer, d0, d1, centre - patch.width / 2.0, centre + patch.width / 2.0));
            }
        }
        Ok(rects)
    }

    /// Whether the road is a tube, a pipe or a tunnel there, or a mouth of one.
    pub fn in_tube(&self, distance: f32) -> bool {
        section_at(&self.sections, distance).profile.is_some()
    }

    /// The road's cross-section `distance` along it, or `None` outside it.
    pub fn cross_section(&self, distance: f32) -> Option<CrossSection> {
        let lap = self.lap;
        if !distance.is_finite() || !(0.0..=lap).contains(&distance) {
            return None;
        }
        let sections = &self.sections;
        let s = section_at(sections, distance);
        let (a, b) = (section_at(sections, (distance - 1.0).max(0.0)), section_at(sections, (distance + 1.0).min(lap)));
        let d: [f32; 3] = std::array::from_fn(|k| b.center[k] - a.center[k]);
        let length = d.iter().map(|v| v * v).sum::<f32>().sqrt().max(1e-6);
        Some(CrossSection { centre: s.center, right: s.right, up: s.up, forward: d.map(|v| v / length), half_width: s.half_width })
    }

    /// The road frame `distance` along the lap and `lateral` across it
    /// (−1 left edge … +1 right edge), or `None` outside the lap.
    pub fn frame(&self, distance: f32, lateral: f32) -> Option<SurfaceFrame> {
        let lap = self.lap;
        if !distance.is_finite() || !lateral.is_finite() || !(0.0..=lap).contains(&distance) {
            return None;
        }
        let sections = &self.sections;
        let s = section_at(sections, distance);
        let (a, b) = (section_at(sections, (distance - 1.0).max(0.0)), section_at(sections, (distance + 1.0).min(lap)));
        let d: [f32; 3] = std::array::from_fn(|k| b.center[k] - a.center[k]);
        let length = d.iter().map(|v| v * v).sum::<f32>().sqrt().max(1e-6);
        let (position, up) = s.surface(lateral * s.half_across());
        let up_length = up.iter().map(|v| v * v).sum::<f32>().sqrt().max(1e-6);
        Some(SurfaceFrame { position, forward: d.map(|v| v / length), up: up.map(|v| v / up_length) })
    }

    /// How far the road's drawn quads can lie above its true surface at
    /// `section`. They are flat and [`DRAWN_ROW`] long, so where the road
    /// twists or climbs in a curve they cut through it, by this much.
    fn drawn_above(&self, section: &Section) -> f32 {
        let near = |by: f32| section_at(&self.sections, (section.distance + by).clamp(0.0, self.lap));
        let (a, b) = (near(-DRAWN_ROW / 2.0), near(DRAWN_ROW / 2.0));
        let dot = |x: [f32; 3], y: [f32; 3]| (0..3).map(|k| x[k] * y[k]).sum::<f32>();
        // A quad whose ends are turned against each other, cut along its
        // diagonal: a quarter of the turn at its middle. (Half as much again
        // for the paint's own, shorter quads.)
        let twist = dot(b.right, a.up).abs() * 2.0 * section.half_width / 4.0 * 1.5;
        let middle: [f32; 3] = std::array::from_fn(|k| (a.center[k] + b.center[k]) / 2.0 - section.center[k]);
        (twist + dot(middle, section.up).abs()).min(3.0)
    }

    /// The patches of surface `layer` as triangle strips in a retail
    /// two/three-UV vertex form: position, normal, then one value per entry
    /// of `uv`, each `c · (across, across 0..1, along, along 0..1)` in world
    /// units from the patch's first edge and start. Each patch follows its
    /// road frame (tube walls too), is raised by `lift` on the driven side
    /// and is emitted in both windings.
    pub fn surface_layer_strips(&self, effects: &Effects, layer: usize, uv: &[[f32; 4]], lift: f32) -> Vec<Vec<Vec<f32>>> {
        let lap = self.lap;
        let sections = &self.sections;
        let mut strips = Vec::new();
        for patch in effects.surfaces.iter().filter(|p| p.layer == layer) {
            if patch.layer >= gx_formats::coli_layout::SURFACE_LAYERS
                || !patch.from.is_finite()
                || !patch.to.is_finite()
                || patch.from < 0.0
                || patch.to > lap
                || patch.to <= patch.from
                || !patch.lateral.is_finite()
                || !patch.width.is_finite()
                || patch.width <= 0.0
                || !lift.is_finite()
            {
                continue;
            }
            let mut rows = Vec::new();
            rows.push(section_at(sections, patch.from));
            rows.extend(sections.iter().filter(|s| patch.from < s.distance && s.distance < patch.to).cloned());
            rows.push(section_at(sections, patch.to));
            let span = patch.to - patch.from;
            let strip: Vec<Vec<f32>> = rows
                .iter()
                .flat_map(|s| {
                    let centre = patch.lateral * s.half_across();
                    let vertex = |edge: f32| {
                        let (p, n) = s.surface(centre + (edge - 0.5) * patch.width);
                        let along = s.distance - patch.from;
                        let terms = [edge * patch.width, edge, along, along / span];
                        let mut v: Vec<f32> = (0..3).map(|k| p[k] + lift * n[k]).chain(n).collect();
                        v.extend(uv.iter().map(|c| (0..4).map(|k| c[k] * terms[k]).sum::<f32>()));
                        v
                    };
                    [vertex(1.0), vertex(0.0)]
                })
                .collect();
            if strip.len() >= 4 {
                strips.push(strip.clone());
                strips.push(strip.as_chunks::<2>().0.iter().flat_map(|pair| [pair[1].clone(), pair[0].clone()]).collect());
            }
        }
        strips
    }

    /// Visible recover lanes for `gx_formats::gcmf::strip_model_from_template`:
    /// one triangle strip per lane from end to end, raised `lift` above the
    /// road so it draws over it, pairs ordered (left, right) moving forward like
    /// [`Self::road_strips`], u across the lane 0..1, v along it.
    pub fn recover_strips(&self, effects: &Effects, lift: f32) -> Vec<Vec<[f32; 8]>> {
        self.recover_columns(effects, lift, 1)
    }

    /// [`GeneratedTrack::pit_strips`] of this road alone.
    pub fn pit_strips(&self, effects: &Effects, lift: f32, columns: usize) -> Vec<Vec<[f32; 11]>> {
        pit_lanes(self.recover_columns(effects, lift, columns).into_iter())
    }

    /// [`Self::recover_strips`] with each lane as `columns` strips side by side.
    fn recover_columns(&self, effects: &Effects, lift: f32, columns: usize) -> Vec<Vec<[f32; 8]>> {
        let sections = &self.sections;
        let mut strips = Vec::new();
        for strip in &effects.recover {
            let mut rows = vec![section_at(sections, strip.from)];
            rows.extend(sections.iter().filter(|s| (strip.from + 0.1..strip.to - 0.1).contains(&s.distance)).cloned());
            rows.push(section_at(sections, strip.to));
            for (lane_index, column) in (0..recover_lanes(strip, 1.0).len()).flat_map(|lane| (0..columns).map(move |column| (lane, column))) {
                let [near, far] = [column, column + 1].map(|c| c as f32 / columns as f32);
                let lane: Vec<[f32; 8]> = rows
                    .iter()
                    .flat_map(|s| {
                        let (left, right) = recover_lanes(strip, s.half_across())[lane_index];
                        let v = s.distance / V_UNITS;
                        // Raised `lift` off the surface on its driven side.
                        let at = |across: f32| -> ([f32; 3], [f32; 3]) {
                            let (p, n) = s.surface(across);
                            (std::array::from_fn(|k| p[k] + lift * n[k]), n)
                        };
                        let ((l, nl), (r, nr)) = (at(left + (right - left) * near), at(left + (right - left) * far));
                        [[l[0], l[1], l[2], nl[0], nl[1], nl[2], 1.0 - near, v], [r[0], r[1], r[2], nr[0], nr[1], nr[2], 1.0 - far, v]]
                    })
                    .collect();
                // strip_model_from_template takes at most 65535 vertices per
                // strip. Each lane is drawn in both windings: retail
                // C01_POWER_UP keeps its geometry in the reversed display list,
                // and a single road-winding copy was not visible in game.
                for chunk in lane.chunks(2 * 4096) {
                    if chunk.len() >= 4 {
                        strips.push(chunk.to_vec());
                        strips.push(chunk.chunks(2).flat_map(|pair| [pair[1], pair[0]]).collect());
                    }
                }
            }
        }
        strips
    }

    /// The length sampled: the lap's, or route B's from fork to merge.
    pub fn length(&self) -> f32 {
        self.lap
    }

    /// The sampled cross-sections, start line to end of lap.
    pub fn road_samples(&self) -> Vec<RoadSample> {
        self.sections
            .iter()
            .map(|s| {
                let steps = if s.profile.is_some() { TUBE_SIDES } else { 1 };
                let rim = (0..=steps)
                    .map(|k| s.surface(s.half_across() * (2.0 * k as f32 / steps as f32 - 1.0)).0)
                    .collect();
                RoadSample { distance: s.distance, centre: s.surface(0.0).0, right: s.right, half_width: s.half_width, rim }
            })
            .collect()
    }
}

impl GeneratedTrack {
    /// Lap length as chord-sum distance.
    pub fn lap_length(&self) -> f32 {
        // (A road with more keys than one channel ever had follows sharper
        // bends: steps of 1024 to the lap would cut them.)
        let keys = self.chain.segments.iter().flat_map(|s| &s.channels).map(|c| c.keys.len()).max().unwrap_or(0);
        let steps = if keys > crate::layout::MAX_CURVE_KEYS { 8192 } else { 1024 };
        // (The last of `sections`' distances, without its cross-sections.)
        let mut previous = self.chain.translation(0.0);
        let mut distance = 0.0f64;
        for i in 0..=steps {
            let at = self.chain.translation(LOOP_TIME * i as f32 / steps as f32);
            distance += (0..3).map(|k| f64::from(at[k] - previous[k]).powi(2)).sum::<f64>().sqrt();
            previous = at;
        }
        distance as f32
    }

    /// Collision polygons for `effects`: dash plates on
    /// [`gx_formats::coli_layout::SURFACE_DASH`] and recover lanes on
    /// [`gx_formats::coli_layout::SURFACE_RECOVER`], lying on the road
    /// surface in the curve frame (so they follow banks and twists). Each
    /// branch's own effects follow, on its route B.
    pub fn surface_polygons(&self, effects: &Effects) -> Result<Vec<gx_formats::coli_layout::SurfacePolygon>, GenerateError> {
        let mut polygons = Vec::new();
        for (sampler, effects) in self.effect_sets(effects) {
            polygons.extend(sampler.polygons(effects)?);
        }
        polygons.extend(self.ground_polygons());
        Ok(polygons)
    }

    /// The lap sampled once for placing surfaces; reuse it to place many
    /// effects without re-sampling the curve.
    pub fn surface_sampler(&self) -> SurfaceSampler {
        let lap = self.lap_length();
        SurfaceSampler { lap, sections: self.surface_sections(((lap / SURFACE_STEP).ceil() as usize).max(64)) }
    }


    /// Cross-sections every ~8 units from the start line to the end of the
    /// lap, sampled like [`Self::surface_polygons`].
    pub fn road_samples(&self) -> Vec<RoadSample> {
        self.surface_sampler().road_samples()
    }

    /// Road-centre positions at each of `distances` (skipping those outside
    /// the lap), equal to `surface_frame(d, 0.0).position` but sampling the
    /// curve once for all of them.
    pub fn centre_positions(&self, distances: &[f32]) -> Vec<[f32; 3]> {
        let lap = self.lap_length();
        let sections = self.surface_sections(((lap / SURFACE_STEP).ceil() as usize).max(64));
        distances
            .iter()
            .filter(|d| d.is_finite() && (0.0..=lap).contains(*d))
            .map(|&d| section_at(&sections, d).surface(0.0).0)
            .collect()
    }

    /// The road frame `distance` along the lap and `lateral` across it
    /// (−1 left edge … +1 right edge), or `None` outside the lap.
    pub fn surface_frame(&self, distance: f32, lateral: f32) -> Option<SurfaceFrame> {
        self.surface_sampler().frame(distance, lateral)
    }

    /// The lap with `effects`, then each branch's route B with that
    /// branch's own effects, then the roads laid as ground: every place
    /// pads lie.
    fn effect_sets<'a>(&'a self, effects: &'a Effects) -> Vec<(SurfaceSampler, &'a Effects)> {
        let mut sets = vec![(self.surface_sampler(), effects)];
        for (index, branch) in self.branches.iter().enumerate() {
            if !branch.effects.is_empty()
                && let Some(sampler) = self.route_sampler(index)
            {
                sets.push((sampler, &branch.effects));
            }
        }
        sets.extend(self.ground_effects());
        sets
    }

    /// Where each dash plate's board stands: the lap's plates in order, then
    /// each branch's route B plates.
    pub fn dash_frames(&self, effects: &Effects) -> Result<Vec<SurfaceFrame>, GenerateError> {
        let mut frames = Vec::new();
        for (sampler, effects) in self.effect_sets(effects) {
            for plate in &effects.dash {
                frames.push(sampler.frame(plate.at, plate.lateral).ok_or(GenerateError::Parameter("dash plate position"))?);
            }
        }
        Ok(frames)
    }

    /// Each dash plate's (width across, length along), in
    /// [`GeneratedTrack::dash_frames`]' order.
    pub fn dash_sizes(&self, effects: &Effects) -> Vec<[f32; 2]> {
        self.effect_sets(effects).into_iter().flat_map(|(_, effects)| effects.dash.iter().map(|plate| [plate.width, plate.length])).collect()
    }

    /// A painted area of the lap road as triangle strips (position, normal,
    /// one uv set: the road's vertex form), raised `lift` above the road and
    /// drawn in both windings; the texture repeats every `tile` units
    /// (across, along; default: the area's width both ways). Empty when the
    /// area is not on the lap.
    pub fn paint_strips(&self, paint: &crate::layout::Paint, lift: f32) -> Vec<Vec<Vec<f32>>> {
        Self::paint_strips_on(&self.surface_sampler(), paint, lift)
    }

    /// [`Self::paint_strips`] for an area of branch `index`'s route B
    /// (distances along route B from the fork). Empty when the area is not
    /// on that road.
    pub fn route_paint_strips(&self, index: usize, paint: &crate::layout::Paint, lift: f32) -> Vec<Vec<Vec<f32>>> {
        self.route_sampler(index).map_or_else(Vec::new, |sampler| Self::paint_strips_on(&sampler, paint, lift))
    }

    /// [`Self::paint_strips`] on the road `sampler` runs along.
    pub fn paint_strips_on(sampler: &SurfaceSampler, paint: &crate::layout::Paint, lift: f32) -> Vec<Vec<Vec<f32>>> {
        let middle = (paint.from + paint.to) / 2.0;
        if !(middle.is_finite() && (0.0..=sampler.lap).contains(&middle)) {
            return Vec::new();
        }
        let half = section_at(&sampler.sections, middle).half_across();
        let width = (paint.right - paint.left) * half;
        let [across, along] = paint.tile.unwrap_or([width.max(1.0), width.max(1.0)]);
        let (left, right) = (paint.left * half, paint.right * half);
        let (from, to) = (paint.from, paint.to);
        // (One that runs off its road is refused, not cut short.)
        if !(0.0 <= from && from < to && to <= sampler.lap && left < right && lift.is_finite()) {
            return Vec::new();
        }
        let mut rows = vec![section_at(&sampler.sections, from)];
        rows.extend(sampler.sections.iter().filter(|s| from < s.distance && s.distance < to).cloned());
        rows.push(section_at(&sampler.sections, to));
        // On a raised road or in a tube it bends with the road's own columns.
        let columns = if rows.iter().any(|s| s.profile.is_some()) {
            TUBE_SIDES
        } else if rows.iter().any(|s| s.raise.is_some()) {
            PROFILE_COLUMNS
        } else {
            1
        };
        let mut edges = vec![left];
        edges.extend((1..columns).map(|k| half * (2.0 * k as f32 / columns as f32 - 1.0)).filter(|e| left + 0.01 < *e && *e < right - 0.01));
        edges.push(right);
        let lifts: Vec<f32> = rows.iter().map(|s| lift + sampler.drawn_above(s)).collect();
        let mut strips = Vec::new();
        for pair in edges.windows(2) {
            let strip: Vec<Vec<f32>> = rows
                .iter()
                .zip(&lifts)
                .flat_map(|(s, lift)| {
                    [pair[1], pair[0]].map(|at| {
                        let (p, n) = s.surface(at);
                        let mut v: Vec<f32> = (0..3).map(|k| p[k] + lift * n[k]).chain(n).collect();
                        v.extend([(at - left) / across, (s.distance - from) / along]);
                        v
                    })
                })
                .collect();
            strips.push(strip.clone());
            strips.push(strip.as_chunks::<2>().0.iter().flat_map(|pair| [pair[1].clone(), pair[0].clone()]).collect());
        }
        strips
    }

    /// [`SurfaceSampler::surface_layer_strips`] over the lap and every
    /// branch's route B.
    pub fn surface_layer_strips(&self, effects: &Effects, layer: usize, uv: &[[f32; 4]], lift: f32) -> Vec<Vec<Vec<f32>>> {
        self.effect_sets(effects).into_iter().flat_map(|(sampler, effects)| sampler.surface_layer_strips(effects, layer, uv, lift)).collect()
    }

    /// Recover lanes in the retail pit-surface vertex form
    /// (`gx_formats::gcmf::ATTR_POS_NRM_CLR_TEX01`, `C01_POWER_UP` submesh 2):
    /// colour `0xb2b2b2ff`; uv0 u across the lane 0..1 and v falling 1 per
    /// [`PIT_V_UNITS`] along it; uv1 u across and v 0..1 over the lane's length.
    /// Lanes that go on where another ends are one lane in this. Each lane is
    /// drawn in both windings, as `columns` strips side by side.
    pub fn pit_strips(&self, effects: &Effects, lift: f32, columns: usize) -> Vec<Vec<[f32; 11]>> {
        pit_lanes(self.effect_sets(effects).into_iter().flat_map(|(sampler, effects)| sampler.recover_columns(effects, lift, columns)))
    }

    /// [`SurfaceSampler::recover_strips`] over the lap and every branch's
    /// route B.
    pub fn recover_strips(&self, effects: &Effects, lift: f32) -> Vec<Vec<[f32; 8]>> {
        self.effect_sets(effects).into_iter().flat_map(|(sampler, effects)| sampler.recover_strips(effects, lift)).collect()
    }
}

/// [`GeneratedTrack::pit_strips`] of the lanes `both`, each there in one
/// winding and then the other.
fn pit_lanes(both: impl Iterator<Item = Vec<[f32; 8]>>) -> Vec<Vec<[f32; 11]>> {
    let colour = f32::from_bits(0xb2b2_b2ff);
    // One winding; both are rebuilt below.
    let lanes: Vec<Vec<[f32; 8]>> = both.step_by(2).collect();
    // Whether `b` begins where `a` ends (their widths may differ a little).
    let goes_on = |a: &[[f32; 8]], b: &[[f32; 8]]| {
        let end = &a[a.len() - 2..];
        (0..2).all(|i| (end[i][7] - b[i][7]).abs() * V_UNITS < 0.5 && (0..3).map(|k| (end[i][k] - b[i][k]).powi(2)).sum::<f32>() < 16.0)
    };
    lanes
        .iter()
        .flat_map(|strip| {
            let (mut begin, mut end) = (strip, strip);
            // (Always farther back, then farther on: a very short one
            // touches itself.)
            while let Some(before) = lanes.iter().find(|l| l[0][7] < begin[0][7] && goes_on(l, begin)) {
                begin = before;
            }
            while let Some(after) = lanes.iter().find(|l| l[l.len() - 1][7] > end[end.len() - 1][7] && goes_on(end, l)) {
                end = after;
            }
            let (first, last) = (begin[0][7] * V_UNITS, end[end.len() - 1][7] * V_UNITS);
            let span = (last - first).abs().max(1e-3);
            let lane: Vec<[f32; 11]> = strip
                .iter()
                .map(|v| {
                    let along = v[7] * V_UNITS - first;
                    [v[0], v[1], v[2], v[3], v[4], v[5], colour, v[6], -along / PIT_V_UNITS, v[6], along / span]
                })
                .collect();
            let back = lane.chunks(2).flat_map(|pair| [pair[1], pair[0]]).collect();
            [lane, back]
        })
        .collect()
}

#[cfg(test)]
mod surface_tests {
    use super::*;

    fn normal(v: &[[f32; 3]]) -> [f32; 3] {
        let (a, b) = (
            [v[1][0] - v[0][0], v[1][1] - v[0][1], v[1][2] - v[0][2]],
            [v[2][0] - v[0][0], v[2][1] - v[0][1], v[2][2] - v[0][2]],
        );
        [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
    }

    #[test]
    fn surfaces_face_up_and_sit_on_the_road() {
        for params in [LoopParams::default(), LoopParams { bank: 20.0, ..LoopParams::default() }] {
            let track = params.stadium().unwrap();
            let lap = track.lap_length();
            let effects = Effects {
                dash: (1..8).map(|i| DashPlate { at: lap * i as f32 / 8.0, lateral: 0.3, length: 20.0, width: 20.0, hidden: false }).collect(),
                recover: vec![RecoverStrip { from: 100.0, to: lap - 100.0, side: Side::Both, width: None, lateral: None, hidden: false }],
                ..Default::default()
            };
            let polygons = track.surface_polygons(&effects).unwrap();
            assert!(polygons.len() > 7);
            for polygon in &polygons {
                let n = normal(&polygon.vertices);
                // Upward in world terms on a loop whose bank stays under 90°.
                assert!(n[1] > 0.0, "normal {n:?} at {:?}", polygon.vertices[0]);
                let [a, b, c] = [0, 1, 2].map(|i| polygon.vertices[i]);
                gx_formats::collision::TrianglePolygonRecord::from_vertices(a, b, c).unwrap();
            }
        }
    }

    /// On a road that twists as it curves, the road's own flat quads never
    /// come through what is painted on it.
    #[test]
    fn paint_lies_above_the_drawn_road_where_it_twists() {
        let track = LoopParams { bank: 20.0, width: 88.0, ..LoopParams::default() }.stadium().unwrap();
        let lap = track.lap_length();
        let paint = |left, right| crate::layout::Paint { from: 10.0, to: lap - 10.0, left, right, texture: crate::layout::TextureRef::Retail { stage: 1, texture: 3 }, tile: None, adjust: None, hidden: false };
        let road = track.road_strips((lap / 16.0) as usize);
        let quads: Vec<[[f32; 3]; 3]> = road.iter().flat_map(|s| s.windows(3).map(|t| [0, 1, 2].map(|i| [t[i][0], t[i][1], t[i][2]]))).collect();
        for area in [paint(-1.0, 1.0), paint(-0.3, 0.6)] {
            let strips = track.paint_strips(&area, crate::layout::PAINT_LIFT);
            let mut checked = 0;
            for t in strips[0].windows(3) {
                // The middle of each painted triangle, seen straight down.
                let c: [f32; 3] = std::array::from_fn(|k| (t[0][k] + t[1][k] + t[2][k]) / 3.0);
                for q in &quads {
                    let side = |a: [f32; 3], b: [f32; 3]| (b[0] - a[0]) * (c[2] - a[2]) - (b[2] - a[2]) * (c[0] - a[0]);
                    let (w0, w1, w2) = (side(q[1], q[2]), side(q[2], q[0]), side(q[0], q[1]));
                    let sum = w0 + w1 + w2;
                    if sum.abs() < 1e-3 || [w0, w1, w2].iter().any(|w| w / sum < 0.0) {
                        continue;
                    }
                    let height = (w0 * q[0][1] + w1 * q[1][1] + w2 * q[2][1]) / sum;
                    assert!(c[1] > height && c[1] < height + 5.0, "{} over {height} at {c:?}", c[1]);
                    checked += 1;
                }
            }
            assert!(checked > 100, "{checked}");
        }
    }

    #[test]
    fn surface_layer_strips_carry_one_value_per_uv_term() {
        let track = LoopParams::default().stadium().unwrap();
        let lap = track.lap_length();
        let patch = |layer, from: f32| SurfacePatch { layer, from, to: from + 100.0, lateral: 0.0, width: 24.0, hidden: false };
        let effects = Effects {
            surfaces: vec![patch(gx_formats::coli_layout::SURFACE_DIRT, lap * 0.2), patch(gx_formats::coli_layout::SURFACE_JUMP, lap * 0.5)],
            ..Effects::default()
        };
        let uv = [[1.0 / 8.0, 0.0, 0.0, 0.0], [0.0, 0.0, 0.0, -1.0], [0.0, 2.0, 0.0, 0.0], [0.0, 0.0, 0.1, 0.0]];
        let strips = track.surface_layer_strips(&effects, gx_formats::coli_layout::SURFACE_DIRT, &uv, 0.5);
        assert_eq!(strips.len(), 2, "one patch, one strip in each winding");
        assert!(track.surface_layer_strips(&effects, gx_formats::coli_layout::SURFACE_SLIP, &uv, 0.5).is_empty());
        let first = &strips[0];
        assert!(first.iter().all(|v| v.len() == 10));
        // First row: across edge 1 then 0; along 0 at the start, 1 at the end.
        assert_eq!(&first[0][6..], &[3.0, -0.0, 2.0, 0.0]);
        assert_eq!(&first[1][6..], &[0.0, -0.0, 0.0, 0.0]);
        let last = &first[first.len() - 1];
        assert!((last[7] + 1.0).abs() < 1e-4 && (last[9] - 10.0).abs() < 1e-3, "{last:?}");
        let width: f32 = (0..3).map(|k| (first[0][k] - first[1][k]).powi(2)).sum::<f32>().sqrt();
        assert!((width - 24.0).abs() < 1e-3);
    }

    #[test]
    fn surfaces_outside_the_lap_are_rejected() {
        let track = LoopParams::default().stadium().unwrap();
        let effects = Effects { dash: vec![DashPlate { at: -50.0, lateral: 0.0, length: 20.0, width: 20.0, hidden: false }], recover: vec![], ..Default::default() };
        assert!(track.surface_polygons(&effects).is_err());
    }
    #[test]
    fn a_recover_lane_can_sit_anywhere_across_the_road() {
        // Edge lanes as before; a lateral gives one lane centred there,
        // kept inside the road.
        let edge = |side| RecoverStrip { from: 0.0, to: 1.0, side, width: None, lateral: None, hidden: false };
        assert_eq!(recover_lanes(&edge(Side::Both), 10.0), vec![(-10.0, -6.0), (6.0, 10.0)]);
        assert_eq!(recover_lanes(&edge(Side::Right), 10.0), vec![(6.0, 10.0)]);
        let centred = RecoverStrip { width: Some(6.0), lateral: Some(0.0), ..edge(Side::Both) };
        assert_eq!(recover_lanes(&centred, 10.0), vec![(-3.0, 3.0)]);
        let far = RecoverStrip { lateral: Some(1.0), ..centred.clone() };
        assert_eq!(recover_lanes(&far, 10.0), vec![(4.0, 10.0)], "clamped inside the right edge");

        let track = LoopParams::default().stadium().unwrap();
        let strip = RecoverStrip { from: 100.0, to: 400.0, side: Side::Both, width: Some(20.0), lateral: Some(0.0), hidden: false };
        let effects = Effects { dash: vec![], recover: vec![strip.clone()], ..Default::default() };
        let samples = track.road_samples();
        let polygons = track.surface_polygons(&effects).unwrap();
        assert!(!polygons.is_empty());
        for v in polygons.iter().flat_map(|p| &p.vertices) {
            let s = samples.iter().min_by(|a, b| {
                let d = |x: &RoadSample| (0..3).map(|k| (x.centre[k] - v[k]).powi(2)).sum::<f32>();
                d(a).total_cmp(&d(b))
            }).unwrap();
            let across: f32 = (0..3).map(|k| (v[k] - s.centre[k]) * s.right[k]).sum();
            assert!(across.abs() <= 10.5, "a centre lane vertex {across} across");
        }
        // The visible lane is one strip pair, centred too.
        assert_eq!(track.recover_strips(&effects, 0.5).len(), 2);
        let bad = RecoverStrip { lateral: Some(f32::NAN), ..strip };
        assert!(track.surface_polygons(&Effects { dash: vec![], recover: vec![bad], ..Default::default() }).is_err());
        // Layouts without a lateral read and write as before.
        let json = r#"{"from":1.0,"to":2.0}"#;
        let old: RecoverStrip = serde_json::from_str(json).unwrap();
        assert_eq!(old.lateral, None);
        assert!(!serde_json::to_string(&old).unwrap().contains("lateral"));
    }

    #[test]
    fn lanes_end_to_end_are_drawn_as_one() {
        let track = LoopParams::default().stadium().unwrap();
        let strip = |from, to, lateral| RecoverStrip { from, to, side: Side::Both, width: Some(20.0), lateral: Some(lateral), hidden: false };
        let drawn = |recover: Vec<RecoverStrip>| track.pit_strips(&Effects { recover, ..Default::default() }, 0.5, 1);
        // The colour runs once from the first end to the last (uv1's v), and
        // the picture along the lane does not start again (uv0's v).
        let parts = drawn(vec![strip(100.0, 203.0, 0.0), strip(203.0, 251.0, 0.0), strip(251.0, 400.0, 0.0)]);
        assert_eq!(parts.len(), 6);
        let ends = |s: &Vec<[f32; 11]>| (s[0], s[s.len() - 1]);
        for (at, pair) in [(103.0, [&parts[0], &parts[2]]), (151.0, [&parts[2], &parts[4]])] {
            let ((_, a), (b, _)) = (ends(pair[0]), ends(pair[1]));
            assert!((a[10] - at / 300.0).abs() < 0.01 && (b[10] - at / 300.0).abs() < 0.01, "{a:?} {b:?}");
            assert!((a[8] - b[8]).abs() < 0.01, "{a:?} {b:?}");
            // No road shows between them.
            let (last, first) = (&pair[0][pair[0].len() - 2..], &pair[1][..2]);
            assert!((0..2).all(|i| (0..3).all(|k| (last[i][k] - first[i][k]).abs() < 0.01)), "{last:?} {first:?}");
        }
        assert_eq!((parts[0][0][10], ends(&parts[4]).1[10]), (0.0, 1.0));
        // One hardly longer than nothing does not go on from itself.
        let mut tiny = strip(100.0, 100.2, 0.0);
        tiny.width = Some(2.0);
        assert_eq!(drawn(vec![tiny]).len(), 2);
        // Lanes that are apart, along or across, each have their own.
        for other in [strip(260.0, 400.0, 0.0), strip(203.0, 400.0, 0.9)] {
            let parts = drawn(vec![strip(100.0, 203.0, 0.0), other]);
            assert!(parts.iter().step_by(2).all(|s| s[0][10] == 0.0 && (ends(s).1[10] - 1.0).abs() < 1e-4));
        }
    }

    #[test]
    fn pads_in_a_tube_lie_on_its_wall_facing_the_driven_side() {
        use gx_formats::coli_layout::SURFACE_RECOVER;
        let base = LoopParams::default().stadium().unwrap();
        for shape in [Shape::Pipe { radius: 60.0 }, Shape::Cylinder { radius: 60.0 }] {
            let section = ShapeSection { from: 1000.0, to: 2000.0, shape, transition: 150.0, hidden: false, sizes: Vec::new() };
            let track = base.clone().with_sections(&[section]).unwrap();
            let floor = track.surface_frame(1500.0, 0.0).unwrap();
            // On this flat loop the floor faces +y; the axis is r above a
            // pipe's floor and r below a cylinder's.
            let sign = if matches!(shape, Shape::Pipe { .. }) { 1.0 } else { -1.0 };
            assert!(floor.up[1] > 0.99, "{shape:?}: the floor faces up");
            let axis = [floor.position[0], floor.position[1] + sign * 60.0, floor.position[2]];
            for lateral in [0.5f32, 1.0, -0.5] {
                let frame = track.surface_frame(1500.0, lateral).unwrap();
                let r = (0..3).map(|k| (frame.position[k] - axis[k]).powi(2)).sum::<f32>().sqrt();
                assert!((r - 60.0).abs() < 2.0, "{shape:?} lateral {lateral}: {r} from the axis");
                // up is the driven side: toward the axis in a pipe, away on a cylinder.
                let toward: f32 = (0..3).map(|k| frame.up[k] * sign * (axis[k] - frame.position[k]) / r).sum();
                assert!(toward > 0.95, "{shape:?} lateral {lateral}: up {:?}", frame.up);
            }
            let ceiling = track.surface_frame(1500.0, 1.0).unwrap();
            assert!((ceiling.position[1] - (floor.position[1] + sign * 120.0)).abs() < 2.0, "{shape:?}: lateral 1 is the far side");

            // A dash plate on the wall and a recover lane on the floor are
            // accepted, and their polygons face the driven side.
            let effects = Effects {
                dash: vec![DashPlate { at: 1500.0, lateral: 0.5, length: 20.0, width: 20.0, hidden: false }],
                recover: vec![RecoverStrip { from: 1300.0, to: 1700.0, side: Side::Both, width: Some(30.0), lateral: Some(0.0), hidden: false }],
                ..Default::default()
            };
            let polygons = track.surface_polygons(&effects).unwrap();
            for polygon in &polygons {
                let v = &polygon.vertices;
                let (a, b): ([f32; 3], [f32; 3]) = (std::array::from_fn(|k| v[1][k] - v[0][k]), std::array::from_fn(|k| v[2][k] - v[0][k]));
                let n = [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
                let centre: [f32; 3] = std::array::from_fn(|k| v.iter().map(|p| p[k]).sum::<f32>() / v.len() as f32);
                let frame = track.surface_frame(1500.0, 0.0).unwrap();
                let axis = [frame.position[0], frame.position[1] + sign * 60.0, frame.position[2]];
                let r = (0..3).map(|k| (centre[k] - axis[k]).powi(2)).sum::<f32>().sqrt();
                if polygon.layer == SURFACE_RECOVER {
                    assert!(n[1] > 0.0, "{shape:?}: the floor lane faces up");
                } else {
                    assert!((r - 60.0).abs() < 3.0, "{shape:?}: plate {r} from the axis");
                    let toward: f32 = (0..3).map(|k| n[k] * sign * (axis[k] - centre[k])).sum();
                    assert!(toward > 0.0, "{shape:?}: plate faces the driven side");
                }
            }
            let visual_effects = Effects {
                surfaces: vec![SurfacePatch {
                    layer: gx_formats::coli_layout::SURFACE_DIRT,
                    from: 1450.0,
                    to: 1550.0,
                    lateral: 0.5,
                    width: 20.0, hidden: false,
                }],
                ..Default::default()
            };
            let visual_strips = track.surface_layer_strips(&visual_effects, gx_formats::coli_layout::SURFACE_DIRT, &[[0.0; 4], [0.0, 0.0, 0.0, 1.0]], 0.5);
            assert_eq!(visual_strips.len(), 2, "two wall-following windings");
            for vertex in &visual_strips[0] {
                let distance = 1450.0 + vertex[7] * 100.0;
                let frame = track.surface_frame(distance, 0.5).unwrap();
                let facing: f32 = (0..3).map(|k| vertex[3 + k] * frame.up[k]).sum();
                assert!(facing > 0.9, "{shape:?}: visual strip follows the tube wall: {facing}");
            }
        }
        // Road pads are where they were.
        let road = base.surface_frame(500.0, 0.5).unwrap();
        assert!(road.up[1] > 0.99);
    }

    #[test]
    fn a_surface_patch_goes_on_its_layer_where_placed() {
        let track = LoopParams::default().stadium().unwrap();
        let patch = SurfacePatch { layer: 4, from: 300.0, to: 340.0, lateral: 0.5, width: 20.0, hidden: false };
        let effects = Effects { surfaces: vec![patch.clone()], ..Effects::default() };
        let polygons = track.surface_polygons(&effects).unwrap();
        assert!(!polygons.is_empty() && polygons.iter().all(|p| p.layer == 4));
        let frame = track.surface_frame(320.0, 0.5).unwrap();
        let near = polygons.iter().flat_map(|p| &p.vertices).all(|v| (0..3).map(|k| (v[k] - frame.position[k]).powi(2)).sum::<f32>().sqrt() < 30.0);
        assert!(near, "the patch sits around lap 320, lateral 0.5");
        for bad in [
            SurfacePatch { layer: gx_formats::coli_layout::SURFACE_LAYERS, ..patch.clone() },
            SurfacePatch { to: 300.0, ..patch.clone() },
            SurfacePatch { lateral: f32::NAN, ..patch.clone() },
            SurfacePatch { width: 0.0, ..patch.clone() },
        ] {
            assert!(track.surface_polygons(&Effects { surfaces: vec![bad.clone()], ..Effects::default() }).is_err(), "{bad:?}");
        }
        // Layouts without surfaces read and write as before.
        let json = serde_json::to_string(&Effects::default()).unwrap();
        assert!(!json.contains("surfaces"), "{json}");
    }

    #[test]
    fn road_samples_carry_their_surface_rim() {
        let base = LoopParams::default().stadium().unwrap();
        let flat = &base.road_samples()[40];
        assert_eq!(flat.rim.len(), 2, "road: its two edges");
        let edge: [f32; 3] = std::array::from_fn(|k| flat.centre[k] + flat.half_width * flat.right[k]);
        assert!((0..3).all(|k| (flat.rim[1][k] - edge[k]).abs() < 1e-3));
        let section = ShapeSection { from: 1000.0, to: 2000.0, shape: Shape::Pipe { radius: 60.0 }, transition: 150.0, hidden: false, sizes: Vec::new() };
        let track = base.with_sections(&[section]).unwrap();
        let tube = track.road_samples().into_iter().find(|s| (s.distance - 1500.0).abs() < 8.0).unwrap();
        assert_eq!(tube.rim.len(), 17, "a tube: round its arc");
        let axis = [tube.centre[0], tube.centre[1] + 60.0, tube.centre[2]];
        for p in &tube.rim {
            let r = (0..3).map(|k| (p[k] - axis[k]).powi(2)).sum::<f32>().sqrt();
            assert!((r - 60.0).abs() < 1.0, "{r}");
        }
    }

    #[test]
    fn road_samples_match_the_surface_frame() {
        let track = LoopParams { bank: 20.0, ..LoopParams::default() }.stadium().unwrap();
        let samples = track.road_samples();
        let lap = track.lap_length();
        assert!(samples.len() > 64);
        assert_eq!(samples[0].distance, 0.0);
        // Fewer sections than lap_length (1024) give a slightly shorter chord sum.
        assert!((samples.last().unwrap().distance - lap).abs() < lap * 1e-3);
        assert!(samples.windows(2).all(|w| w[1].distance > w[0].distance));
        let s = &samples[samples.len() / 3];
        let frame = track.surface_frame(s.distance, 0.5).unwrap();
        let expected: [f32; 3] = std::array::from_fn(|k| s.centre[k] + 0.5 * s.half_width * s.right[k]);
        assert!((0..3).all(|k| (frame.position[k] - expected[k]).abs() < 0.05), "{frame:?} vs {expected:?}");
    }
}

#[cfg(test)]
mod shape_tests {
    use super::*;
    use gx_formats::coli_layout::GeneratedSegment;

    fn flags(segment: &GeneratedSegment) -> u32 {
        u32::from_be_bytes(segment.fields[0..4].try_into().unwrap())
    }

    fn f32_at(segment: &GeneratedSegment, offset: usize) -> f32 {
        f32::from_be_bytes(segment.fields[offset..offset + 4].try_into().unwrap())
    }

    #[test]
    fn road_shape_changes_nothing() {
        for params in [LoopParams::default(), LoopParams { bank: 20.0, ..LoopParams::default() }] {
            let track = params.stadium().unwrap();
            let graph = track.to_graph();
            let same = track.clone().with_shape(Shape::Road).unwrap();
            assert_eq!(same.to_graph(), graph);
        }
    }

    #[test]
    fn a_pipe_is_path_then_tube_leaf() {
        // Rung 4a: the machine rode 15-30 from the axis of a scale-58 pipe, so
        // the leaf scale is the diameter: radius 29 gives retail's 58.
        let track = LoopParams::default().stadium().unwrap().with_shape(Shape::Pipe { radius: 29.0 }).unwrap();
        assert_eq!(track.chain.segments.len(), 2, "path then leaf");
        let leaf = track.chain.segments.last().unwrap();
        assert_eq!(leaf.statics[0..3], [58.0, 58.0, 1.0]);
        assert_eq!(leaf.statics[6..9], [0.0, 29.0, 0.0], "raised by r: the tube floor is the layout curve");
        assert!(leaf.channels.iter().all(|c| c.keys.is_empty()), "the leaf has no keys");
        assert!(track.chain.segments[0].channels[0].keys.is_empty(), "the path has no width channel");
        let graph = track.to_graph();
        assert_eq!(flags(&graph.segments[0]), PATH_SEGMENT_FLAGS);
        assert_eq!(flags(&graph.segments[1]), PIPE_FLAGS);
        assert_eq!((f32_at(&graph.segments[1], 0x3c), f32_at(&graph.segments[1], 0x40)), (0.0, 0.0));
        // The checkpoint width is the tube scale (retail: checkpoint +0x48 = sx).
        let (records, _) = track.checkpoints();
        assert!(records.iter().all(|r| (r.width - 58.0).abs() < 1e-3));
    }

    #[test]
    fn a_banked_cylinder_keeps_its_roll() {
        let track = LoopParams { bank: 20.0, ..LoopParams::default() }
            .stadium()
            .unwrap()
            .with_shape(Shape::Cylinder { radius: 60.0 })
            .unwrap();
        assert_eq!(track.chain.segments.len(), 3, "path, roll, leaf");
        assert!(!track.chain.segments[1].channels[5].keys.is_empty(), "roll keeps rz");
        let graph = track.to_graph();
        assert_eq!(flags(&graph.segments[2]), CYLINDER_FLAGS);
    }

    #[test]
    fn bad_radii_are_refused() {
        for radius in [f32::NAN, 0.0, 5.0, 10_000.0] {
            assert!(Shape::parse("pipe", Some(radius)).is_err(), "{radius}");
            let track = LoopParams::default().stadium().unwrap();
            assert!(track.with_shape(Shape::Cylinder { radius }).is_err(), "{radius}");
        }
        assert_eq!(Shape::parse("pipe", None).unwrap(), Shape::Pipe { radius: PIPE_RADIUS });
        assert_eq!((PIPE_RADIUS, CYLINDER_RADIUS), (29.0, 30.0), "retail scales 58 and 60 are diameters");
        assert!(Shape::parse("pipe", Some(12.0)).is_ok());
        assert_eq!(Shape::parse("cylinder", None).unwrap(), Shape::Cylinder { radius: CYLINDER_RADIUS });
        assert_eq!(Shape::parse("road", None).unwrap(), Shape::Road);
        assert!(Shape::parse("half_pipe", None).is_err(), "the start needs road: only for part of a lap");
    }

    /// A half pipe and a pipe that grow, close and step: what the game gets,
    /// what the ribs draw and what machines meet are one surface.
    #[test]
    fn sizes_along_a_tube_reach_the_leaf_the_ribs_and_the_checkpoints() {
        let size = |at, radius, depth, closed| TubeSize { at, radius, depth, closed, straight: false };
        let base = LoopParams::default().stadium().unwrap();
        let section = |shape, sizes| ShapeSection { from: 700.0, to: 2400.0, shape, transition: 150.0, hidden: false, sizes };
        for shape in [Shape::HalfPipe { radius: 60.0, outside: false }, Shape::HalfPipe { radius: 60.0, outside: true }] {
            let half = section(shape, vec![size(0.0, 60.0, None, None), size(0.5, 90.0, Some(0.5), Some(0.75)), size(1.0, 60.0, None, None)]);
            let track = base.clone().with_sections(&[half]).unwrap();
            let runs = track.runs();
            // Ramp, two pieces, ramp.
            let flags: Vec<u32> = runs.iter().filter(|r| r.stage.kind != StageKind::Road).map(|r| track.stage_chain(r).unwrap().leaf_flags).collect();
            assert_eq!(flags, vec![shape.leaf_flags(); 4]);
            let sampler = track.surface_sampler();
            let p = section_at(&sampler.sections, 1550.0).profile.unwrap();
            assert!((p.width - 180.0).abs() < 2.0 && (p.depth - 90.0).abs() < 2.0 && (p.fraction - 0.75).abs() < 0.02, "{p:?}");
            assert!(track.tube_strips(64).iter().flatten().flatten().all(|v| v.is_finite()));
        }
        // A step: two sizes at one place.
        let pipe = section(Shape::Pipe { radius: 60.0 }, vec![size(0.0, 60.0, None, None), size(0.5, 60.0, None, None), size(0.5, 120.0, None, None), size(1.0, 120.0, None, None)]);
        assert_eq!(pipe.pieces().len(), 2);
        let track = base.clone().with_sections(std::slice::from_ref(&pipe)).unwrap();
        let sampler = track.surface_sampler();
        let radius = |d| section_at(&sampler.sections, d).profile.unwrap().width / 2.0;
        assert!((radius(1000.0) - 60.0).abs() < 0.5 && (radius(2100.0) - 120.0).abs() < 0.5);
        // What cannot be is refused.
        for bad in [vec![size(0.6, 60.0, None, None), size(0.5, 60.0, None, None)], vec![size(0.0, 5.0, None, None)], vec![size(0.0, 60.0, Some(0.5), None)], vec![size(f32::NAN, 60.0, None, None)]] {
            assert!(base.clone().with_sections(&[ShapeSection { sizes: bad, ..pipe.clone() }]).is_err());
        }
        // A layout without sizes reads and writes as before.
        let plain = section(Shape::Pipe { radius: 60.0 }, Vec::new());
        assert!(!serde_json::to_string(&plain).unwrap().contains("sizes"));
    }

    #[test]
    fn tube_strips_ring_the_axis_at_the_radius() {
        let base = LoopParams::default().stadium().unwrap();
        assert!(base.tube_strips(64).is_empty(), "road has no tube");
        let flat = base.preview_strips(64);
        let samples = base.road_samples();
        for shape in [Shape::Pipe { radius: 58.0 }, Shape::Cylinder { radius: 60.0 }] {
            let track = base.clone().with_shape(shape).unwrap();
            let strips = track.tube_strips(64);
            assert!(strips.len() >= TUBE_SIDES);
            let r = shape.radius().unwrap();
            for v in strips.iter().flatten() {
                // On this flat loop the frame's up is +y and the axis sits
                // floor_offset above the floor samples.
                let (axis_gap, axis) = samples
                    .iter()
                    .map(|s| {
                        let axis = [s.centre[0], s.centre[1] + shape.floor_offset(), s.centre[2]];
                        (((v[0] - axis[0]).powi(2) + (v[1] - axis[1]).powi(2) + (v[2] - axis[2]).powi(2)).sqrt(), axis)
                    })
                    .fold((f32::MAX, [0.0; 3]), |best, next| if next.0 < best.0 { next } else { best });
                assert!((axis_gap - r).abs() < 1.0, "vertex {axis_gap} from the axis, radius {r}");
                // As retail Long Pipe's walls (C13_ROAD09 sub0): pipe normals
                // point at the axis, cylinder normals away from it. The walls
                // are drawn unlit, so normals do not light them.
                let sign = if matches!(shape, Shape::Pipe { .. }) { 1.0 } else { -1.0 };
                let radial: f32 = (0..3).map(|k| v[3 + k] * sign * (axis[k] - v[k]) / axis_gap).sum();
                assert!(radial > 0.99, "normal {:?} is not radial ({radial})", &v[3..6]);
            }
            // The minimap, course preview and editor keep the flat strip.
            assert_eq!(track.preview_strips(64).len(), flat.len());
        }
    }

    #[test]
    fn tube_faces_show_the_driven_side_like_road_faces_show_the_top() {
        // A strip's first triangle winds like road's, whose cross product
        // points up (the visible face): for tubes it must point along the
        // vertex normal, the driven side (inside a pipe, outside a cylinder;
        // rung 4e showed a cylinder from its inside only).
        let cross = |s: &[[f32; 8]]| {
            let (a, b): ([f32; 3], [f32; 3]) = (std::array::from_fn(|k| s[1][k] - s[0][k]), std::array::from_fn(|k| s[2][k] - s[0][k]));
            [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
        };
        let base = LoopParams::default().stadium().unwrap();
        let road = &base.road_strips(64)[0];
        assert!(cross(road)[1] > 0.0, "road's first triangle faces up");
        for shape in [Shape::Pipe { radius: 60.0 }, Shape::Cylinder { radius: 60.0 }] {
            let section = ShapeSection { from: 1000.0, to: 2000.0, shape, transition: DEFAULT_TRANSITION, hidden: false, sizes: Vec::new() };
            for track in [base.clone().with_shape(shape).unwrap(), base.clone().with_sections(&[section]).unwrap()] {
                for strip in track.tube_strips(256) {
                    let n = cross(&strip);
                    let facing: f32 = (0..3).map(|k| n[k] * strip[0][3 + k]).sum();
                    assert!(facing > 0.0, "{shape:?}: strip faces away from its driven side ({facing})");
                }
            }
        }
    }

    #[test]
    fn tube_meshes_stay_bounded() {
        let track = LoopParams { straight: 2000.0, radius: 400.0, ..LoopParams::default() }
            .stadium()
            .unwrap()
            .with_shape(Shape::Pipe { radius: 58.0 })
            .unwrap();
        let sections = ((track.lap_length() / 16.0).round() as usize).max(16);
        let vertices: usize = track.tube_strips(sections).iter().map(Vec::len).sum();
        assert!(vertices <= 2 * (sections + 1 + sections / QUADS_PER_STRIP) * TUBE_SIDES, "{vertices}");
    }

    #[test]
    fn a_shape_is_given_once_and_only_to_generated_chains() {
        let pipe = LoopParams::default().stadium().unwrap().with_shape(Shape::Pipe { radius: 58.0 }).unwrap();
        assert!(pipe.clone().with_shape(Shape::Road).is_err(), "no reshaping a tube back to road");
        assert!(pipe.with_shape(Shape::Cylinder { radius: 60.0 }).is_err());
        // A banked chain whose road segment carries more than its width is
        // not one the generator built: refused, not silently trimmed.
        let mut odd = LoopParams { bank: 20.0, ..LoopParams::default() }.stadium().unwrap();
        odd.chain.segments.last_mut().unwrap().channels[7] = Channel::constant(5.0);
        assert!(odd.with_shape(Shape::Pipe { radius: 58.0 }).is_err());
    }
}

#[cfg(test)]
mod section_tests {
    use super::*;
    use gx_formats::coli_layout::GeneratedSegment;

    fn flags(segment: &GeneratedSegment) -> u32 {
        u32::from_be_bytes(segment.fields[0..4].try_into().unwrap())
    }

    fn f32_at(segment: &GeneratedSegment, offset: usize) -> f32 {
        f32::from_be_bytes(segment.fields[offset..offset + 4].try_into().unwrap())
    }

    fn pipe(from: f32, to: f32) -> ShapeSection {
        ShapeSection { from, to, shape: Shape::Pipe { radius: 60.0 }, transition: 0.0, hidden: false, sizes: Vec::new() }
    }

    fn ramped(from: f32, to: f32) -> ShapeSection {
        ShapeSection { transition: 150.0, ..pipe(from, to) }
    }

    #[test]
    fn no_sections_changes_nothing() {
        for params in [LoopParams::default(), LoopParams { bank: 20.0, ..LoopParams::default() }] {
            let track = params.stadium().unwrap();
            assert_eq!(track.clone().with_sections(&[]).unwrap().to_graph(), track.to_graph());
        }
    }

    #[test]
    fn a_pipe_section_puts_its_nodes_on_their_own_chain() {
        let track = LoopParams::default().stadium().unwrap().with_sections(&[pipe(1000.0, 2000.0)]).unwrap();
        let shapes = track.node_shapes();
        let (road, _) = LoopParams::default().stadium().unwrap().checkpoints();
        for (k, record) in road.iter().enumerate() {
            let mid = (record.distance_start + record.distance_end) / 2.0;
            let inside = (1000.0..2000.0).contains(&mid);
            assert_eq!(shapes[k] != Shape::Road, inside, "node {k} at {mid}");
        }
        assert_eq!((shapes[0], *shapes.last().unwrap()), (Shape::Road, Shape::Road));
        let graph = track.to_graph();
        // road → pipe → road: three chains, one contiguous run each.
        assert_eq!(graph.extra_chains.len(), 2);
        let pipe_chain = &graph.extra_chains[0];
        let leaf = pipe_chain.last().unwrap();
        assert_eq!(flags(leaf), PIPE_FLAGS);
        assert_eq!(f32_at(leaf, 0x14 + 4 * 7), 60.0, "the pipe axis is raised by r: its floor is the curve");
        assert_eq!(flags(graph.extra_chains[1].last().unwrap()), SEGMENT_FLAGS);
        for (k, &chain) in graph.node_chains.iter().enumerate() {
            let expected = if shapes[k] == Shape::Road { if k < shapes.len() / 2 { 0 } else { 2 } } else { 1 };
            assert_eq!(chain, expected, "node {k}");
        }
        let (records, _) = track.checkpoints();
        assert!(records.iter().zip(&shapes).all(|(r, s)| (r.width - if *s == Shape::Road { 96.0 } else { 120.0 }).abs() < 1e-3));
    }

    #[test]
    fn checkpoint_planes_stay_continuous_at_a_boundary() {
        let track = LoopParams::default().stadium().unwrap().with_sections(&[pipe(1000.0, 2000.0)]).unwrap();
        let shapes = track.node_shapes();
        let (records, _) = track.checkpoints();
        let k = shapes.iter().position(|s| *s != Shape::Road).unwrap() - 1;
        let (a, b) = (&records[k], &records[k + 1]);
        let dot = |x: [f32; 3], y: [f32; 3]| x[0] * y[0] + x[1] * y[1] + x[2] * y[2];
        assert!((0..3).all(|i| (a.end.normal[i] + b.start.normal[i]).abs() < 1e-4), "{:?} {:?}", a.end.normal, b.start.normal);
        let gap: [f32; 3] = std::array::from_fn(|i| b.start.position[i] - a.end.position[i]);
        assert!(dot(gap, b.start.normal).abs() < 1e-3, "planes coincide: {gap:?}");
        assert!(dot(gap, gap).sqrt() > 50.0, "but the pipe axis sits r above the road");
    }

    #[test]
    fn bad_sections_are_refused() {
        let track = LoopParams::default().stadium().unwrap();
        let lap = track.checkpoints().1;
        for sections in [
            vec![pipe(100.0, 500.0), pipe(400.0, 800.0)],
            vec![pipe(0.0, 500.0)],
            vec![pipe(1000.0, lap - 10.0)],
            vec![pipe(1000.0, 1040.0)],
            vec![ShapeSection { from: 1000.0, to: 2000.0, shape: Shape::Road, transition: 0.0, hidden: false, sizes: Vec::new() }],
            vec![ShapeSection { from: 1000.0, to: 2000.0, shape: Shape::Pipe { radius: f32::NAN }, transition: 0.0, hidden: false, sizes: Vec::new() }],
            vec![pipe(f32::NAN, 2000.0)],
            vec![pipe(1.0, 500.0)],
        ] {
            assert!(track.clone().with_sections(&sections).is_err(), "{sections:?}");
        }
        let many: Vec<ShapeSection> = (0..7).map(|k| pipe(300.0 + 300.0 * k as f32, 450.0 + 300.0 * k as f32)).collect();
        assert!(track.clone().with_sections(&many).is_ok(), "any number of them");
        let whole = track.clone().with_shape(Shape::Pipe { radius: 29.0 }).unwrap();
        assert!(whole.with_sections(&[pipe(1000.0, 2000.0)]).is_err(), "a whole-lap tube takes no sections");
        // Road is no shape at all: the CLI applies it to every layout.
        let sectioned = track.clone().with_sections(&[pipe(1000.0, 2000.0)]).unwrap();
        assert_eq!(sectioned.clone().with_shape(Shape::Road).unwrap(), sectioned);
    }

    /// Lap distance of the road sample nearest to `p`.
    fn distance_at(samples: &[RoadSample], p: [f32; 3]) -> f32 {
        let d2 = |s: &RoadSample| (0..3).map(|k| (s.centre[k] - p[k]).powi(2)).sum::<f32>();
        samples.iter().min_by(|a, b| d2(a).total_cmp(&d2(b))).unwrap().distance
    }

    #[test]
    fn strips_follow_the_sections() {
        let track = LoopParams::default().stadium().unwrap().with_sections(&[pipe(1000.0, 2000.0)]).unwrap();
        let samples = track.road_samples();
        let n = (track.lap_length() / 8.0) as usize; // one sample per ~8 units
        let road: Vec<[f32; 3]> = track.road_strips(n).iter().flatten().map(|v| [v[0], v[1], v[2]]).collect();
        let barrier: Vec<[f32; 3]> = track.barrier_strips(n).iter().flatten().map(|v| [v[0], v[1], v[2]]).collect();
        let tube: Vec<[f32; 3]> = track.tube_strips(n).iter().flatten().map(|v| [v[0], v[1], v[2]]).collect();
        assert!(!road.is_empty() && !barrier.is_empty() && !tube.is_empty());
        // Strips switch where the collision does: at the pipe run's node span.
        let run = track.runs().into_iter().find(|r| r.stage.kind == StageKind::Tube).unwrap();
        let (a, b) = run.distances;
        for p in road.iter().chain(&barrier) {
            let d = distance_at(&samples, *p);
            assert!(!(a + 16.0..b - 16.0).contains(&d), "road/barrier inside the pipe at {d} ({a}..{b})");
        }
        for p in &tube {
            let d = distance_at(&samples, *p);
            assert!((a - 16.0..=b + 16.0).contains(&d), "tube outside its run at {d} ({a}..{b})");
        }
        // The flat preview still covers the whole lap.
        let preview = track.preview_strips(n).iter().map(Vec::len).sum::<usize>();
        let plain = LoopParams::default().stadium().unwrap().preview_strips(n).iter().map(Vec::len).sum::<usize>();
        assert_eq!(preview, plain);
    }

    #[test]
    fn a_whole_lap_tube_has_no_road_or_barrier_strips() {
        let track = LoopParams::default().stadium().unwrap().with_shape(Shape::Pipe { radius: 29.0 }).unwrap();
        assert!(track.road_strips(64).is_empty() && track.barrier_strips(64).is_empty());
        assert!(!track.tube_strips(64).is_empty() && !track.preview_strips(64).is_empty());
        let road = LoopParams::default().stadium().unwrap();
        assert_eq!(road.road_strips(64), road.preview_strips(64), "road tracks: the stage strip is the preview strip");
        // An undrawn stretch: the road stops exactly at its start and
        // starts again exactly at its end.
        let lap = road.lap_length();
        let (from, to) = (lap * 0.31, lap * 0.47);
        let cut = road.road_strips_without(64, &[(from, to)]);
        let sampler = road.surface_sampler();
        let near = |d: f32| {
            let c = sampler.cross_section(d).unwrap().centre;
            cut.iter().flatten().map(|v| (0..3).map(|k| (v[k] - c[k]).powi(2)).sum::<f32>().sqrt()).fold(f32::MAX, f32::min)
        };
        let half = sampler.cross_section(from).unwrap().half_width;
        assert!((near(from) - half).abs() < 1.5 && (near(to) - half).abs() < 1.5, "an edge vertex at each end: {} {} (half width {half})", near(from), near(to));
        assert!(near((from + to) / 2.0) > half + 20.0, "nothing drawn inside: {}", near((from + to) / 2.0));
        assert!(cut.iter().flatten().count() < road.road_strips(64).iter().flatten().count());
    }

    #[test]
    fn transitions_ramp_into_and_out_of_the_tube() {
        let track = LoopParams::default().stadium().unwrap().with_sections(&[ramped(1000.0, 2000.0)]).unwrap();
        let kinds: Vec<StageKind> = track.runs().iter().map(|run| run.stage.kind).collect();
        use StageKind::*;
        assert_eq!(
            kinds,
            [Road, Trough { entering: true }, Close { entering: true }, Tube, Close { entering: false }, Trough { entering: false }, Road]
        );
        let graph = track.to_graph();
        let chains: Vec<&Vec<GeneratedSegment>> = std::iter::once(&graph.segments).chain(&graph.extra_chains).collect();
        assert_eq!(chains.len(), 7);
        // Leaf flags, and the circle-fraction child under each half-pipe.
        let leaf = |chain: &Vec<GeneratedSegment>| chain.iter().map(flags).find(|f| f & crate::curve::SHAPE_MASK != 0).unwrap();
        let expected = [SEGMENT_FLAGS, HALF_PIPE_FLAGS, HALF_PIPE_FLAGS, PIPE_FLAGS, HALF_PIPE_FLAGS, HALF_PIPE_FLAGS, SEGMENT_FLAGS];
        assert_eq!(chains.iter().map(|c| leaf(c)).collect::<Vec<_>>(), expected);
        for chain in &chains[1..3] {
            assert_eq!(flags(chain.last().unwrap()), HALF_PIPE_CHILD_FLAGS, "the child ends a half-pipe chain");
            assert_eq!(f32_at(chain.last().unwrap(), 0x14 + 4 * 7), -0.5);
        }
        // Trough in: width 96 → 120 and depth 0 → 120, keyed over the stage.
        let key_values = |segment: &GeneratedSegment, channel: usize| -> Vec<f32> {
            segment.channels[channel].iter().map(|k| f32::from_be_bytes(k[8..12].try_into().unwrap())).collect()
        };
        let trough = &chains[1][chains[1].len() - 2];
        assert_eq!(key_values(trough, 0), [96.0, 120.0]);
        assert_eq!(key_values(trough, 1), [0.0, 120.0]);
        assert_eq!(key_values(trough, 7), [0.0, 60.0], "the floor stays on the curve while the trough deepens");
        // Close in: the child's circle fraction goes 0.5 → 1.
        assert_eq!(key_values(chains[2].last().unwrap(), 1), [0.5, 1.0]);
        assert_eq!(key_values(chains[4].last().unwrap(), 1), [1.0, 0.5]);
        assert_eq!(key_values(&chains[5][chains[5].len() - 2], 1), [120.0, 0.0]);
    }

    #[test]
    fn checkpoint_widths_follow_the_trough() {
        let track = LoopParams::default().stadium().unwrap().with_sections(&[ramped(1000.0, 2000.0)]).unwrap();
        let (records, _) = track.checkpoints();
        let runs = track.runs();
        let widths: Vec<f32> = runs[1].nodes.clone().map(|k| records[k].width).collect();
        assert!(widths.windows(2).all(|w| w[1] >= w[0]) && widths[0] > 96.0 && *widths.last().unwrap() <= 120.0, "{widths:?}");
        assert!(runs[2].nodes.clone().all(|k| (records[k].width - 120.0).abs() < 1e-3));
    }

    #[test]
    fn every_stage_needs_nodes() {
        let track = LoopParams::default().stadium().unwrap();
        let short = ShapeSection { transition: 10.0, ..ramped(1000.0, 2000.0) };
        assert!(track.clone().with_sections(&[short]).is_err());
        let late = ramped(1000.0, track.checkpoints().1 - 200.0);
        assert!(track.clone().with_sections(&[late]).is_err(), "the exit ramp must end before the line");
        let tight = [ramped(700.0, 1000.0), ramped(1200.0, 1500.0)];
        assert!(track.with_sections(&tight).is_err(), "ramps may not overlap the next section");
    }

    #[test]
    fn transition_zero_is_direct_entry() {
        let track = LoopParams::default().stadium().unwrap().with_sections(&[pipe(1000.0, 2000.0)]).unwrap();
        assert_eq!(track.to_graph().extra_chains.len(), 2);
    }

    #[test]
    fn troughs_grow_from_the_road_into_the_tube() {
        let track = LoopParams::default().stadium().unwrap().with_sections(&[ramped(1000.0, 2000.0)]).unwrap();
        let n = (track.lap_length() / 8.0) as usize;
        let strips = track.tube_strips(n);
        let ys: Vec<f32> = strips.iter().flatten().map(|v| v[1]).collect();
        // On the flat 600 loop the floor stays on the curve, the top at 2r.
        assert!(ys.iter().all(|&y| (599.5..=720.5).contains(&y)), "{:?}", ys.iter().fold((f32::MAX, f32::MIN), |m, &y| (m.0.min(y), m.1.max(y))));
        assert!(ys.iter().any(|&y| y > 719.5), "the closed tube reaches its top");
        // Where the entering trough meets the road it is flat and road-wide.
        let first = &strips[0];
        assert!(first[..2].iter().all(|v| (v[1] - 600.0).abs() < 0.5), "{:?}", &first[..2]);
        // Normals stay unit and radial through the troughs: the floor faces up.
        for v in strips.iter().flatten() {
            assert!(((v[3] * v[3] + v[4] * v[4] + v[5] * v[5]).sqrt() - 1.0).abs() < 1e-3, "{:?}", &v[3..6]);
            if (v[1] - 600.0).abs() < 1e-3 {
                assert!(v[4] > 0.99, "floor normal {:?}", &v[3..6]);
            }
        }
    }
}

/// Rescale road (and tube wall) strip texture coordinates from the retail
/// road art (`U_UNITS` across, `V_UNITS` along, per repeat) to a custom
/// texture that repeats every `across` x `along` world units.
pub fn retile_road_strips(strips: &mut [Vec<[f32; 8]>], across: f32, along: f32) {
    let (u, v) = (U_UNITS / across, V_UNITS / along);
    for vertex in strips.iter_mut().flatten() {
        vertex[6] *= u;
        vertex[7] *= v;
    }
}

/// Rescale barrier strip u (all three coordinate sets) from the retail
/// `BARRIER_U_UNITS` per repeat to `along` world units per repeat. The
/// bands' v ranges are left alone: each band spans the whole texture height.
pub fn retile_barrier_strips(strips: &mut [Vec<[f32; 12]>], along: f32) {
    let u = BARRIER_U_UNITS / along;
    for vertex in strips.iter_mut().flatten() {
        for k in [6, 8, 10] {
            vertex[k] *= u;
        }
    }
}

#[cfg(test)]
mod retile {
    use super::*;

    #[test]
    fn retiling_sets_the_world_length_of_one_texture_repeat() {
        let track = LoopParams::default().stadium().unwrap();
        let original = track.road_strips(64);
        let mut tiled = original.clone();
        retile_road_strips(&mut tiled, 50.0, 100.0);
        let (a, b) = (&original[0], &tiled[0]);
        // Two vertices `dz` apart along the road differ by dz / 100 in v now.
        let (d_old, d_new) = (a[0][7] - a[a.len() - 1][7], b[0][7] - b[b.len() - 1][7]);
        assert!((d_new / d_old - V_UNITS / 100.0).abs() < 1e-4);
        // Across the road (left/right pair) u spans width / 50.
        let (span_old, span_new) = (a[0][6] - a[1][6], b[0][6] - b[1][6]);
        assert!((span_new / span_old - U_UNITS / 50.0).abs() < 1e-4);
        assert!((span_new - 2.0 * track.sections(64)[0].half_width / 50.0).abs() < 1e-3, "one repeat per 50 units across");
        let barrier = track.barrier_strips(64);
        let mut tiled = barrier.clone();
        retile_barrier_strips(&mut tiled, 60.0);
        let (o, t) = (&barrier[0], &tiled[0]);
        let (du_old, du_new) = (o[0][6] - o[o.len() - 1][6], t[0][6] - t[t.len() - 1][6]);
        assert!((du_new / du_old - 10.0).abs() < 1e-3);
        assert_eq!((o[0][7], o[0][9], o[0][11]), (t[0][7], t[0][9], t[0][11]), "v is untouched");
        assert!((t[3][8] - t[3][6]).abs() < 1e-6 && (t[3][10] - t[3][6]).abs() < 1e-6, "all sets keep equal u");
    }
}

#[cfg(test)]
mod winding {
    use super::*;

    /// (p1 - p0) x (p2 - p0) . n of every triangle of a strip, taken in
    /// source order (odd strip triangles are read with their first two
    /// vertices swapped).
    fn facing(strip: &[[f32; 8]]) -> Vec<f32> {
        (0..strip.len() - 2)
            .map(|i| {
                let (a, b, c) = if i % 2 == 0 { (strip[i], strip[i + 1], strip[i + 2]) } else { (strip[i + 1], strip[i], strip[i + 2]) };
                let (e1, e2) = (std::array::from_fn::<f32, 3, _>(|k| b[k] - a[k]), std::array::from_fn::<f32, 3, _>(|k| c[k] - a[k]));
                let g = [e1[1] * e2[2] - e1[2] * e2[1], e1[2] * e2[0] - e1[0] * e2[2], e1[0] * e2[1] - e1[1] * e2[0]];
                g[0] * a[3] + g[1] * a[4] + g[2] * a[5]
            })
            .collect()
    }

    /// Retail winding (the generator copies it, raced): the geometric
    /// normal of each triangle in source order points the way its vertex
    /// normals do. `gx_formats::glb` builds scenery to the same rule.
    #[test]
    fn generated_road_and_barrier_strips_face_along_their_normals() {
        let track = LoopParams::default().stadium().unwrap();
        let road: Vec<f32> = track.road_strips(64).iter().flat_map(|s| facing(s)).collect();
        assert!(!road.is_empty() && road.iter().all(|&d| d > 0.0));
        let barrier: Vec<f32> = track
            .barrier_strips(64)
            .iter()
            .flat_map(|s| facing(&s.iter().map(|v| [v[0], v[1], v[2], v[3], v[4], v[5], v[6], v[7]]).collect::<Vec<_>>()))
            .collect();
        assert!(!barrier.is_empty() && barrier.iter().all(|&d| d > 0.0));
    }
}
