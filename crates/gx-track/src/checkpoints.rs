//! Compile checkpoint records from track-segment curves.
//!
//! Layout of a 0x50-byte record (retail-matched on simple root segments):
//! `+0x00 t0`, `+0x04 t1`, start plane `+0x08 {d, normal, position}`, end plane
//! `+0x24 {d, normal, position}`, `+0x40/+0x44` cumulative distance at t0/t1,
//! `+0x48` the larger width (scale X) of t0 and t1, `+0x4c` flag bytes (kept from the caller).
//!
//! Evidence: working notes "2026-09-22-m4-rung3a-checkpoint-compiler-design".

use crate::curve::TrackFrame;

pub const RECORD_SIZE: usize = 0x50;

/// Chord samples per checkpoint when measuring arc length.
pub const ARC_SAMPLES: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Plane {
    pub d: f32,
    pub normal: [f32; 3],
    pub position: [f32; 3],
}

impl Plane {
    fn new(normal: [f32; 3], position: [f32; 3]) -> Self {
        let dot = normal[0] * position[0] + normal[1] * position[1] + normal[2] * position[2];
        Self { d: -dot, normal, position }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CompiledCheckpoint {
    pub t0: f32,
    pub t1: f32,
    pub start: Plane,
    pub end: Plane,
    pub distance_start: f32,
    pub distance_end: f32,
    pub width: f32,
}

fn distance(a: [f32; 3], b: [f32; 3]) -> f64 {
    let d: Vec<f64> = (0..3).map(|i| f64::from(b[i]) - f64::from(a[i])).collect();
    (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt()
}

/// Chord-sum arc length of the translation curve over `t0..t1`.
pub fn arc_length(curves: &impl TrackFrame, t0: f32, t1: f32) -> f64 {
    let mut total = 0.0;
    let mut previous = curves.translation(t0);
    for step in 1..=ARC_SAMPLES {
        let t = t0 + (t1 - t0) * step as f32 / ARC_SAMPLES as f32;
        let point = curves.translation(t);
        total += distance(previous, point);
        previous = point;
    }
    total
}

/// Compile one checkpoint spanning `t0..t1` that starts at cumulative
/// distance `distance_start`.
pub fn compile(curves: &impl TrackFrame, t0: f32, t1: f32, distance_start: f32) -> CompiledCheckpoint {
    let length = arc_length(curves, t0, t1);
    let backward = curves.forward(t1).map(|v| -v);
    CompiledCheckpoint {
        t0,
        t1,
        start: Plane::new(curves.forward(t0), curves.translation(t0)),
        end: Plane::new(backward, curves.translation(t1)),
        distance_start,
        distance_end: (f64::from(distance_start) + length) as f32,
        width: curves.width(t0).max(curves.width(t1)),
    }
}

impl CompiledCheckpoint {
    /// Encode `+0x00..+0x4c`; the caller supplies the four flag bytes.
    pub fn to_bytes(&self, flags: [u8; 4]) -> [u8; RECORD_SIZE] {
        let mut out = [0u8; RECORD_SIZE];
        let mut put = |offset: usize, value: f32| out[offset..offset + 4].copy_from_slice(&value.to_be_bytes());
        put(0x00, self.t0);
        put(0x04, self.t1);
        for (base, plane) in [(0x08, self.start), (0x24, self.end)] {
            put(base, plane.d);
            for i in 0..3 {
                put(base + 4 + 4 * i, plane.normal[i]);
                put(base + 0x10 + 4 * i, plane.position[i]);
            }
        }
        put(0x40, self.distance_start);
        put(0x44, self.distance_end);
        put(0x48, self.width);
        out[0x4c..0x50].copy_from_slice(&flags);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::curve::{Channel, Keyframe, SegmentCurves};

    fn straight() -> SegmentCurves {
        let mut curves = SegmentCurves::default();
        curves.channels[0] = Channel::constant(64.0);
        // tz from 0 to -100 over t 0..1, slope-matched Hermite (a straight line).
        curves.channels[8] = Channel {
            keys: vec![
                Keyframe { interpolation: 2, time: 0.0, value: 0.0, tangent_in: -100.0, tangent_out: -100.0 },
                Keyframe { interpolation: 2, time: 1.0, value: -100.0, tangent_in: -100.0, tangent_out: -100.0 },
            ],
        };
        curves
    }

    #[test]
    fn straight_segment_checkpoint() {
        let compiled = compile(&straight(), 0.25, 0.5, 10.0);
        assert_eq!(compiled.start.position, [0.0, 0.0, -25.0]);
        assert_eq!(compiled.end.position, [0.0, 0.0, -50.0]);
        assert_eq!(compiled.start.normal, [-0.0, 0.0, -1.0]);
        assert_eq!(compiled.start.d, -25.0);
        assert_eq!(compiled.end.d, 50.0);
        assert!((compiled.distance_end - 35.0).abs() < 1e-3);
        assert_eq!(compiled.width, 64.0);
    }

    #[test]
    fn encodes_fields_at_their_offsets() {
        let bytes = compile(&straight(), 0.0, 1.0, 0.0).to_bytes([1, 1, 0, 0]);
        let f = |o: usize| f32::from_be_bytes(bytes[o..o + 4].try_into().unwrap());
        assert_eq!((f(0x00), f(0x04)), (0.0, 1.0));
        assert_eq!(f(0x20), 0.0);
        assert_eq!(f(0x3c), -100.0);
        assert_eq!(f(0x48), 64.0);
        assert_eq!(&bytes[0x4c..], &[1, 1, 0, 0]);
    }
}
