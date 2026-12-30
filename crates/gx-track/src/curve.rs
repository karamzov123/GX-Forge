//! Track-segment curve evaluation, matching `main.rel` `fn_1_9DDA8`.
//!
//! A channel is a 20-byte keyframe array
//! `{u32 interpolation, f32 time, f32 value, f32 tangent_in, f32 tangent_out}`.
//! The game clamps outside the key range and treats fewer than two keys as a
//! constant. Interpolation 0 is a step (previous value), 1 is linear, and
//! anything else is a cubic Hermite with tangents per unit time. Arithmetic
//! follows the disassembly's f32 order. The linear path is evaluated in f64
//! and rounded, as the game does.
//!
//! Evidence: working notes "2026-09-22-m4-rung3a-checkpoint-compiler-design".

use thiserror::Error;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Keyframe {
    pub interpolation: u32,
    pub time: f32,
    pub value: f32,
    pub tangent_in: f32,
    pub tangent_out: f32,
}

impl Keyframe {
    pub const SIZE: usize = 20;

    pub fn to_bytes(self) -> [u8; Self::SIZE] {
        let mut out = [0u8; Self::SIZE];
        out[0..4].copy_from_slice(&self.interpolation.to_be_bytes());
        out[4..8].copy_from_slice(&self.time.to_be_bytes());
        out[8..12].copy_from_slice(&self.value.to_be_bytes());
        out[12..16].copy_from_slice(&self.tangent_in.to_be_bytes());
        out[16..20].copy_from_slice(&self.tangent_out.to_be_bytes());
        out
    }
}

/// One animation channel. An empty channel evaluates to its default.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Channel {
    pub keys: Vec<Keyframe>,
}

impl Channel {
    pub fn constant(value: f32) -> Self {
        Self {
            keys: vec![Keyframe {
                interpolation: 2,
                time: 0.0,
                value,
                tangent_in: 0.0,
                tangent_out: 0.0,
            }],
        }
    }

    pub fn evaluate(&self, t: f32, default: f32) -> f32 {
        let keys = &self.keys;
        let (Some(first), Some(last)) = (keys.first(), keys.last()) else {
            return default;
        };
        if keys.len() < 2 || t <= first.time {
            return first.value;
        }
        if t >= last.time {
            return last.value;
        }
        // (Keys are in time order, in every retail course too.)
        let next = (1 + keys[1..].partition_point(|key| key.time <= t)).min(keys.len() - 1);
        let (a, b) = (keys[next - 1], keys[next]);
        let dt = b.time - a.time;
        let u = (t - a.time) / dt;
        match a.interpolation {
            0 => a.value,
            1 => ((1.0 - f64::from(u)) * f64::from(a.value) + f64::from(b.value * u)) as f32,
            _ => {
                let u2 = u * u;
                let u3 = u2 * u;
                let cubic = u3 - u2; // h11
                let m = 2.0 * cubic - u2; // -h01
                let h10 = u + (cubic - u2);
                let h00 = 1.0 + m;
                let tangents = a.tangent_out * h10 + cubic * b.tangent_in;
                (h00 * a.value - m * b.value) + dt * tangents
            }
        }
    }
}

/// The nine curve channels of a segment, in curve-config order. An empty
/// channel falls back to the segment's static transform value
/// (scale `+0x14`, rotation `+0x20`, translation `+0x2c`), per channel.
#[derive(Debug, Clone, PartialEq)]
pub struct SegmentCurves {
    /// sx sy sz rx ry rz tx ty tz
    pub channels: [Channel; 9],
    pub statics: [f32; 9],
}

impl Default for SegmentCurves {
    fn default() -> Self {
        Self {
            channels: Default::default(),
            statics: [1.0, 1.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
        }
    }
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum CurveError {
    #[error("curve read outside the COLI at {0:#x}")]
    OutOfBounds(usize),
}

fn word(bytes: &[u8], offset: usize) -> Result<u32, CurveError> {
    offset
        .checked_add(4)
        .and_then(|end| bytes.get(offset..end))
        .map(|w| u32::from_be_bytes([w[0], w[1], w[2], w[3]]))
        .ok_or(CurveError::OutOfBounds(offset))
}

impl SegmentCurves {
    /// Read the curve config of the segment at `segment` in decompressed COLI bytes.
    pub fn read(bytes: &[u8], segment: usize) -> Result<Self, CurveError> {
        let config = word(bytes, segment.checked_add(4).ok_or(CurveError::OutOfBounds(segment))?)? as usize;
        let mut curves = Self::default();
        for (index, value) in curves.statics.iter_mut().enumerate() {
            *value = f32::from_bits(word(bytes, segment + 0x14 + 4 * index)?);
        }
        if config == 0 {
            return Ok(curves);
        }
        for (index, channel) in curves.channels.iter_mut().enumerate() {
            let count = word(bytes, config + 4 * index)? as usize;
            let keys = word(bytes, config + 0x24 + 4 * index)? as usize;
            if keys == 0 {
                continue;
            }
            if count > bytes.len() / Keyframe::SIZE {
                return Err(CurveError::OutOfBounds(keys));
            }
            for key in 0..count {
                let at = keys + key * Keyframe::SIZE;
                let float = |field: usize| word(bytes, at + field).map(f32::from_bits);
                channel.keys.push(Keyframe {
                    interpolation: word(bytes, at)?,
                    time: float(4)?,
                    value: float(8)?,
                    tangent_in: float(12)?,
                    tangent_out: float(16)?,
                });
            }
        }
        Ok(curves)
    }

    fn value(&self, index: usize, t: f32) -> f32 {
        self.channels[index].evaluate(t, self.statics[index])
    }

    pub fn translation(&self, t: f32) -> [f32; 3] {
        [6, 7, 8].map(|i| self.value(i, t))
    }

    /// Rotation in degrees (rx, ry, rz).
    pub fn rotation(&self, t: f32) -> [f32; 3] {
        [3, 4, 5].map(|i| self.value(i, t))
    }

    /// Scale (sx is the road width).
    pub fn scale(&self, t: f32) -> [f32; 3] {
        [0, 1, 2].map(|i| self.value(i, t))
    }

    /// Forward direction `Rz·Ry·Rx·(0, 0, -1)`: the checkpoint start-plane
    /// normal (retail-matched, including roll).
    pub fn forward(&self, t: f32) -> [f32; 3] {
        self.rotate(t, [0.0, 0.0, -1.0])
    }

    /// Rotate `v` by the segment rotation `Rz·Ry·Rx` at `t` (degrees; Rx
    /// applied first). Right is `rotate(t, +x)` and up is `rotate(t, +y)`.
    pub fn rotate(&self, t: f32, v: [f32; 3]) -> [f32; 3] {
        let [rx, ry, rz] = self.rotation(t).map(f32::to_radians);
        let [x, y, z] = v;
        let (y, z) = (y * rx.cos() - z * rx.sin(), y * rx.sin() + z * rx.cos());
        let (x, z) = (x * ry.cos() + z * ry.sin(), -x * ry.sin() + z * ry.cos());
        [rz.cos() * x - rz.sin() * y, rz.sin() * x + rz.cos() * y, z]
    }
}

/// A track frame along curve time: the road centre, its unit axes and its width.
pub trait TrackFrame {
    fn translation(&self, t: f32) -> [f32; 3];
    /// Unit forward (the checkpoint start-plane normal).
    fn forward(&self, t: f32) -> [f32; 3];
    /// Unit right and up of the road surface.
    fn right(&self, t: f32) -> [f32; 3];
    fn up(&self, t: f32) -> [f32; 3];
    /// Road width (checkpoint `+0x48` takes the larger of t0 and t1).
    fn width(&self, t: f32) -> f32;
}

impl TrackFrame for SegmentCurves {
    fn translation(&self, t: f32) -> [f32; 3] {
        SegmentCurves::translation(self, t)
    }
    fn forward(&self, t: f32) -> [f32; 3] {
        SegmentCurves::forward(self, t)
    }
    fn right(&self, t: f32) -> [f32; 3] {
        self.rotate(t, [1.0, 0.0, 0.0])
    }
    fn up(&self, t: f32) -> [f32; 3] {
        self.rotate(t, [0.0, 1.0, 0.0])
    }
    fn width(&self, t: f32) -> f32 {
        self.scale(t)[0]
    }
}

/// A root-to-road chain of single-child segments, composed as
/// `M = Π (T·Rz·Ry·Rx·S)` from the root. The road is the last segment.
/// Retail match: every checkpoint on path→road and path→path→road chains
/// (working notes "2026-09-23-m4-rung3f-banking").
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SegmentChain {
    pub segments: Vec<SegmentCurves>,
    /// The leaf's flags when read from a COLI (0 for chains built here that
    /// are not tunnels). A [`TUNNEL_FLAGS`] leaf is a capsule tunnel.
    pub leaf_flags: u32,
}

/// Road type `0x00400000` (main.rel handler `fn_1_1EBD4`): a capsule tunnel
/// (Serial Gaps' `C03_TUNNEL*`, Meteor Stream). Its leaf's scale x is the
/// diameter of the rounded sides and its translation x is not a move but
/// the half-width of the flat floor and ceiling between them: retail
/// checkpoints sit on the axis, `sx + 2·tx` wide.
pub const TUNNEL_FLAGS: u32 = 0x0040_0000;

type Affine = ([[f64; 3]; 3], [f64; 3]);

impl SegmentCurves {
    fn affine(&self, t: f32) -> Affine {
        let [rx, ry, rz] = self.rotation(t).map(|v| f64::from(v).to_radians());
        let scale = self.scale(t).map(f64::from);
        let (cx, sx, cy, sy, cz, sz) = (rx.cos(), rx.sin(), ry.cos(), ry.sin(), rz.cos(), rz.sin());
        let rot_x = [[1.0, 0.0, 0.0], [0.0, cx, -sx], [0.0, sx, cx]];
        let rot_y = [[cy, 0.0, sy], [0.0, 1.0, 0.0], [-sy, 0.0, cy]];
        let rot_z = [[cz, -sz, 0.0], [sz, cz, 0.0], [0.0, 0.0, 1.0]];
        let mut m = mul(mul(rot_z, rot_y), rot_x);
        for row in &mut m {
            for (value, s) in row.iter_mut().zip(scale) {
                *value *= s;
            }
        }
        (m, self.translation(t).map(f64::from))
    }
}

/// `Rz·Ry·Rx` of the angles in degrees, as a segment applies them.
pub fn rotation_zyx(degrees: [f64; 3]) -> [[f64; 3]; 3] {
    let [rx, ry, rz] = degrees.map(f64::to_radians);
    let (cx, sx, cy, sy, cz, sz) = (rx.cos(), rx.sin(), ry.cos(), ry.sin(), rz.cos(), rz.sin());
    let rot_x = [[1.0, 0.0, 0.0], [0.0, cx, -sx], [0.0, sx, cx]];
    let rot_y = [[cy, 0.0, sy], [0.0, 1.0, 0.0], [-sy, 0.0, cy]];
    let rot_z = [[cz, -sz, 0.0], [sz, cz, 0.0], [0.0, 0.0, 1.0]];
    mul(mul(rot_z, rot_y), rot_x)
}

/// The angles `[rx, ry, rz]` in degrees with `rotation_zyx(angles) == m`
/// for a pure rotation `m` (ry within ±90; at ±90 rx is taken as 0).
pub fn euler_zyx(m: [[f64; 3]; 3]) -> [f64; 3] {
    let ry = (-m[2][0]).clamp(-1.0, 1.0).asin();
    let (rx, rz) = if ry.cos().abs() > 1e-9 {
        (m[2][1].atan2(m[2][2]), m[1][0].atan2(m[0][0]))
    } else {
        (0.0, (-m[0][1]).atan2(m[1][1]))
    };
    [rx, ry, rz].map(f64::to_degrees)
}

/// Transpose (the inverse of a rotation).
pub fn transpose(m: [[f64; 3]; 3]) -> [[f64; 3]; 3] {
    std::array::from_fn(|i| std::array::from_fn(|j| m[j][i]))
}

pub fn mul(a: [[f64; 3]; 3], b: [[f64; 3]; 3]) -> [[f64; 3]; 3] {
    std::array::from_fn(|i| std::array::from_fn(|j| (0..3).map(|k| a[i][k] * b[k][j]).sum()))
}

pub fn apply(m: [[f64; 3]; 3], v: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|i| (0..3).map(|k| m[i][k] * v[k]).sum())
}

fn unit(v: [f64; 3]) -> [f32; 3] {
    let length = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt().max(f64::MIN_POSITIVE);
    v.map(|x| (x / length) as f32)
}

/// Segment flag bits that select a collision shape (main.rel `fn_1_17098`
/// dispatches on `cntlzw(flags & SHAPE_MASK)`; see the road-shapes spec).
pub const SHAPE_MASK: u32 = 0x03FE_0000;

/// Flags of the leaf that [`SegmentChain::read`] stops at, or `None` when
/// the walk from `root` finds none.
pub fn leaf_flags(bytes: &[u8], root: usize) -> Result<Option<u32>, CurveError> {
    let mut segment = root;
    for _ in 0..64 {
        let flags = word(bytes, segment)?;
        if flags & SHAPE_MASK != 0 {
            return Ok(Some(flags));
        }
        if word(bytes, segment + 0xc)? != 1 {
            return Ok(None);
        }
        segment = word(bytes, segment + 0x10)? as usize;
    }
    Ok(None)
}

impl SegmentChain {
    /// Follow single children from the segment at `root` down to the first
    /// segment with a shape bit ([`SHAPE_MASK`]: road, pipe, cylinder, …). `None` when a segment on the
    /// way has no child or several (branches are not modelled).
    pub fn read(bytes: &[u8], root: usize) -> Result<Option<Self>, CurveError> {
        let mut segments = Vec::new();
        let mut segment = root;
        for _ in 0..64 {
            segments.push(SegmentCurves::read(bytes, segment)?);
            let flags = word(bytes, segment)?;
            if flags & SHAPE_MASK != 0 {
                return Ok(Some(Self { segments, leaf_flags: flags }));
            }
            if word(bytes, segment + 0xc)? != 1 {
                return Ok(None);
            }
            segment = word(bytes, segment + 0x10)? as usize;
        }
        Ok(None)
    }

    /// Whether the leaf is a capsule tunnel ([`TUNNEL_FLAGS`]).
    pub fn is_tunnel(&self) -> bool {
        self.leaf_flags & SHAPE_MASK == TUNNEL_FLAGS
    }

    /// The composed transform at `t`: world matrix (with scale) and origin.
    pub fn world(&self, t: f32) -> ([[f64; 3]; 3], [f64; 3]) {
        self.compose(t)
    }

    /// The way the road faces at `t`: the rotations alone. A path may be
    /// scaled as wide as its road (80 by 1 by 1), and through that a lane
    /// turned by one degree under it would seem to face sideways. The
    /// checkpoints of the retail courses agree (1456 of 1459 below such
    /// paths; 1232 with the scales).
    pub fn facing(&self, t: f32) -> [f64; 3] {
        let turned = self.segments.iter().rev().fold([0.0, 0.0, -1.0], |v, segment| apply(rotation_zyx(segment.rotation(t).map(f64::from)), v));
        // (A path scaled below nothing faces back.)
        let back = self.segments.iter().filter(|segment| segment.scale(t)[2] < 0.0).count() % 2 == 1;
        if back { turned.map(|v| -v) } else { turned }
    }

    /// Whether a path above the last segment is not scaled evenly.
    pub fn is_uneven(&self, t: f32) -> bool {
        let above = &self.segments[..self.segments.len().saturating_sub(1)];
        above.iter().map(|segment| segment.scale(t).map(f32::abs)).any(|[x, y, z]| (x - z).abs().max((y - z).abs()) > 1e-4 * z)
    }

    fn compose(&self, t: f32) -> Affine {
        let mut total: Affine = ([[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]], [0.0; 3]);
        let last = self.segments.len().saturating_sub(1);
        for (index, segment) in self.segments.iter().enumerate() {
            let (m, mut translation) = segment.affine(t);
            if index == last && self.is_tunnel() {
                translation[0] = 0.0;
            }
            let moved = apply(total.0, translation);
            total = (mul(total.0, m), std::array::from_fn(|i| total.1[i] + moved[i]));
        }
        total
    }

    /// Where the road is at `t`, its right and up, and its width: what the
    /// methods of [`TrackFrame`] say one by one, for the work of one.
    pub fn cross_section(&self, t: f32) -> ([f32; 3], [f32; 3], [f32; 3], f32) {
        if self.single().is_some() {
            return (TrackFrame::translation(self, t), self.right(t), self.up(t), self.width(t));
        }
        let (turn, at) = self.compose(t);
        let across = apply(turn, [1.0, 0.0, 0.0]);
        (at.map(|v| v as f32), unit(across), unit(apply(turn, [0.0, 1.0, 0.0])), self.width_of(across, t))
    }

    /// The width at `t`, where the unit across the road comes out as `across`.
    fn width_of(&self, [x, y, z]: [f64; 3], t: f32) -> f32 {
        let width = (x * x + y * y + z * z).sqrt() as f32;
        match self.segments.last() {
            Some(leaf) if self.is_tunnel() => {
                let (sx, tx) = (leaf.scale(t)[0], leaf.translation(t)[0]);
                if sx.abs() > f32::EPSILON { width * (1.0 + 2.0 * tx / sx) } else { width }
            }
            _ => width,
        }
    }

    fn single(&self) -> Option<&SegmentCurves> {
        match self.segments.as_slice() {
            [only] if !self.is_tunnel() => Some(only),
            _ => None,
        }
    }
}

impl TrackFrame for SegmentChain {
    fn translation(&self, t: f32) -> [f32; 3] {
        match self.single() {
            Some(only) => TrackFrame::translation(only, t),
            None => self.compose(t).1.map(|v| v as f32),
        }
    }
    fn forward(&self, t: f32) -> [f32; 3] {
        match self.single() {
            Some(only) => TrackFrame::forward(only, t),
            None if self.is_uneven(t) => unit(self.facing(t)),
            None => unit(apply(self.compose(t).0, [0.0, 0.0, -1.0])),
        }
    }
    fn right(&self, t: f32) -> [f32; 3] {
        match self.single() {
            Some(only) => only.right(t),
            None => unit(apply(self.compose(t).0, [1.0, 0.0, 0.0])),
        }
    }
    fn up(&self, t: f32) -> [f32; 3] {
        match self.single() {
            Some(only) => only.up(t),
            None => unit(apply(self.compose(t).0, [0.0, 1.0, 0.0])),
        }
    }
    fn width(&self, t: f32) -> f32 {
        match self.single() {
            Some(only) => only.width(t),
            None => self.width_of(apply(self.compose(t).0, [1.0, 0.0, 0.0]), t),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(interpolation: u32, time: f32, value: f32, tangent: f32) -> Keyframe {
        Keyframe { interpolation, time, value, tangent_in: tangent, tangent_out: tangent }
    }

    #[test]
    fn every_time_finds_the_two_keys_round_it() {
        // (Steps show which key was taken; two keys at one time are a jump.)
        let times = [0.0, 1.0, 1.0, 2.5, 4.0, 4.0, 4.0, 7.0];
        let channel = Channel { keys: times.iter().enumerate().map(|(i, &t)| key(0, t, i as f32, 0.0)).collect() };
        for step in 0..=80 {
            let t = step as f32 * 0.1 - 0.5;
            let next = times[1..].iter().position(|key| *key > t).map(|i| i as f32);
            let expected = if t <= 0.0 { 0.0 } else if t >= 7.0 { 7.0 } else { next.unwrap() };
            assert_eq!(channel.evaluate(t, 0.0), expected, "at {t}");
        }
        assert!(channel.evaluate(f32::NAN, 0.0).is_finite(), "no panic");
    }

    #[test]
    fn clamps_and_constants() {
        let channel = Channel { keys: vec![key(2, 1.0, 5.0, 0.0), key(2, 2.0, 9.0, 0.0)] };
        assert_eq!(channel.evaluate(0.0, 0.0), 5.0);
        assert_eq!(channel.evaluate(3.0, 0.0), 9.0);
        assert_eq!(Channel::constant(4.0).evaluate(10.0, 0.0), 4.0);
        assert_eq!(Channel::default().evaluate(1.0, 7.0), 7.0);
    }

    #[test]
    fn step_linear_and_hermite() {
        let step = Channel { keys: vec![key(0, 0.0, 1.0, 0.0), key(0, 1.0, 3.0, 0.0)] };
        assert_eq!(step.evaluate(0.5, 0.0), 1.0);
        let linear = Channel { keys: vec![key(1, 0.0, 1.0, 0.0), key(1, 2.0, 3.0, 0.0)] };
        assert_eq!(linear.evaluate(1.0, 0.0), 2.0);
        // Hermite with slope-matched tangents reproduces a straight line.
        let hermite = Channel { keys: vec![key(2, 0.0, 0.0, 2.0), key(2, 1.0, 2.0, 2.0)] };
        assert!((hermite.evaluate(0.25, 0.0) - 0.5).abs() < 1e-6);
        // Flat tangents give the smoothstep midpoint.
        let flat = Channel { keys: vec![key(2, 0.0, 0.0, 0.0), key(2, 1.0, 1.0, 0.0)] };
        assert!((flat.evaluate(0.5, 0.0) - 0.5).abs() < 1e-6);
        assert!((flat.evaluate(0.25, 0.0) - 0.15625).abs() < 1e-6);
    }

    #[test]
    fn forward_is_minus_z_at_zero_rotation() {
        let curves = SegmentCurves::default();
        let forward = curves.forward(0.0);
        assert!(forward[0].abs() < 1e-6 && forward[1].abs() < 1e-6 && (forward[2] + 1.0).abs() < 1e-6);
    }

    #[test]
    fn euler_extraction_inverts_the_segment_rotation() {
        for angles in [[10.0, 20.0, 30.0], [-170.0, 45.0, 179.0], [180.0, -30.0, 0.0], [0.0, 0.0, 0.0], [35.0, -89.0, -60.0]] {
            let m = rotation_zyx(angles);
            let back = rotation_zyx(euler_zyx(m));
            for i in 0..3 {
                for j in 0..3 {
                    assert!((m[i][j] - back[i][j]).abs() < 1e-9, "{angles:?}");
                }
            }
        }
        // Same matrix a segment builds.
        let mut segment = SegmentCurves::default();
        segment.statics[3..6].copy_from_slice(&[12.0, -34.0, 56.0]);
        let (m, _) = segment.affine(0.0);
        let e = euler_zyx(m);
        assert!((e[0] - 12.0).abs() < 1e-4 && (e[1] + 34.0).abs() < 1e-4 && (e[2] - 56.0).abs() < 1e-4, "{e:?}");
    }

    #[test]
    fn rotate_reproduces_the_retail_forward_formula() {
        let mut curves = SegmentCurves::default();
        curves.statics[3..6].copy_from_slice(&[12.0, -71.0, 3.0]);
        let [rx, ry, rz] = [12.0f32, -71.0, 3.0].map(f32::to_radians);
        let (x, y, z) = (-ry.sin() * rx.cos(), rx.sin(), -ry.cos() * rx.cos());
        let expected = [rz.cos() * x - rz.sin() * y, rz.sin() * x + rz.cos() * y, z];
        let forward = curves.forward(0.0);
        assert!((0..3).all(|i| (forward[i] - expected[i]).abs() < 1e-6), "{forward:?} {expected:?}");
        let (right, up) = (curves.rotate(0.0, [1.0, 0.0, 0.0]), curves.rotate(0.0, [0.0, 1.0, 0.0]));
        let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
        assert!(dot(right, up).abs() < 1e-6 && dot(right, forward).abs() < 1e-6 && dot(up, forward).abs() < 1e-6);
    }

    #[test]
    fn a_roll_child_banks_about_the_parent_forward_axis() {
        let mut path = SegmentCurves::default();
        path.statics[4] = -90.0; // heading +x
        path.statics[6..9].copy_from_slice(&[10.0, 20.0, 30.0]);
        let mut roll = SegmentCurves::default();
        roll.statics[5] = -30.0;
        let mut road = SegmentCurves::default();
        road.statics[0] = 64.0;
        let chain = SegmentChain { segments: vec![path, roll, road], leaf_flags: 0 };
        let close = |a: [f32; 3], b: [f32; 3]| (0..3).all(|i| (a[i] - b[i]).abs() < 1e-5);
        assert!(close(chain.translation(0.0), [10.0, 20.0, 30.0]));
        assert!(close(chain.forward(0.0), [1.0, 0.0, 0.0]), "{:?}", chain.forward(0.0));
        // Heading +x, right is +z; rolled -30° the right edge drops.
        let (s, c) = (30f32.to_radians().sin(), 30f32.to_radians().cos());
        assert!(close(chain.right(0.0), [0.0, -s, c]), "{:?}", chain.right(0.0));
        assert!(close(chain.up(0.0), [0.0, c, s]), "{:?}", chain.up(0.0));
        assert!((chain.width(0.0) - 64.0).abs() < 1e-4);
    }

    #[test]
    fn read_rejects_out_of_bounds_configs() {
        assert!(SegmentCurves::read(&[0u8; 8], 0x100).is_err());
        let mut bytes = vec![0u8; 0x100];
        bytes[4..8].copy_from_slice(&0x80u32.to_be_bytes());
        bytes[0x80..0x84].copy_from_slice(&u32::MAX.to_be_bytes());
        bytes[0xa4..0xa8].copy_from_slice(&0x10u32.to_be_bytes());
        assert!(SegmentCurves::read(&bytes, 0).is_err());
    }

    #[test]
    fn chains_stop_at_any_shape_leaf() {
        // Two 0x50 segments at 0x00 and 0x50: a path (one child, at 0x50)
        // and a pipe leaf. Curve config (+0x04) is 0, so statics apply.
        let mut bytes = vec![0u8; 0xa0];
        bytes[0x00..0x04].copy_from_slice(&0x0800_0000u32.to_be_bytes());
        bytes[0x0c..0x10].copy_from_slice(&1u32.to_be_bytes());
        bytes[0x10..0x14].copy_from_slice(&0x50u32.to_be_bytes());
        bytes[0x50..0x54].copy_from_slice(&0x0100_0000u32.to_be_bytes());
        let chain = SegmentChain::read(&bytes, 0).unwrap().expect("a pipe leaf ends the chain");
        assert_eq!(chain.segments.len(), 2);
        assert_eq!(leaf_flags(&bytes, 0).unwrap(), Some(0x0100_0000));
        // A chain with no shape leaf at all is still None.
        bytes[0x50..0x54].copy_from_slice(&0x0800_0000u32.to_be_bytes());
        assert_eq!(SegmentChain::read(&bytes, 0).unwrap(), None);
        assert_eq!(leaf_flags(&bytes, 0).unwrap(), None);
    }
}
