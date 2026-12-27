//! Bounded parser and writer for COLI track segment / curve transform nodes.
//!
//! Track nodes in COLI (`header.track_nodes`) reference an 80-byte (`0x50`)
//! `TrackSegmentNode` via pointer word `+0x08`. This node describes the segment's
//! spatial transform (translation, Euler rotation angles, scale), hierarchical tree
//! links (`child_count`, `child_offset`), road parameter dimensions, and points to a
//! 72-byte (`0x48`) `CurveConfig` holding keyframe table counts and offsets.

use crate::error::{Error, Result};

pub const TRACK_SEGMENT_NODE_SIZE: usize = 0x50;
pub const CURVE_CONFIG_SIZE: usize = 0x48;
pub const KEYFRAME_SIZE: usize = 0x14;

pub const FLAG_IS_TRACK: u32 = 0x0200_0000;

#[inline]
fn be_u32(slice: &[u8], at: usize, what: &'static str) -> Result<u32> {
    slice
        .get(at..at + 4)
        .and_then(|s| s.try_into().ok())
        .map(u32::from_be_bytes)
        .ok_or(Error::OutOfBounds {
            what,
            offset: at,
            len: 4,
            size: slice.len(),
        })
}

#[inline]
fn be_i32(slice: &[u8], at: usize, what: &'static str) -> Result<i32> {
    slice
        .get(at..at + 4)
        .and_then(|s| s.try_into().ok())
        .map(i32::from_be_bytes)
        .ok_or(Error::OutOfBounds {
            what,
            offset: at,
            len: 4,
            size: slice.len(),
        })
}

#[inline]
fn be_f32(slice: &[u8], at: usize, what: &'static str) -> Result<f32> {
    slice
        .get(at..at + 4)
        .and_then(|s| s.try_into().ok())
        .map(f32::from_be_bytes)
        .ok_or(Error::OutOfBounds {
            what,
            offset: at,
            len: 4,
            size: slice.len(),
        })
}

/// An 80-byte (`0x50`) track segment / curve node record referenced by `TrackNode+0x08`.
#[derive(Debug, Clone, PartialEq)]
pub struct TrackSegmentNode {
    pub flags: u32,
    pub curve_config_offset: u32,
    pub pad08: u32,
    pub child_count: i32,
    pub child_offset: u32,
    pub scale: [f32; 3],
    pub rotation: [f32; 3],
    pub translation: [f32; 3],
    pub control_mask: u32,
    pub half_width_start: f32,
    pub half_width_end: f32,
    pub field44: f32,
    pub field48: f32,
    pub branch_selector: u32,
}

impl TrackSegmentNode {
    pub const SIZE: usize = TRACK_SEGMENT_NODE_SIZE;

    /// Parse an 80-byte track segment node record.
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        if bytes.len() < Self::SIZE {
            return Err(Error::OutOfBounds {
                what: "track_segment_node",
                offset: 0,
                len: Self::SIZE,
                size: bytes.len(),
            });
        }

        let flags = be_u32(bytes, 0x00, "track_segment.flags")?;
        let curve_config_offset = be_u32(bytes, 0x04, "track_segment.curve_config_offset")?;
        let pad08 = be_u32(bytes, 0x08, "track_segment.pad08")?;
        let child_count = be_i32(bytes, 0x0C, "track_segment.child_count")?;
        let child_offset = be_u32(bytes, 0x10, "track_segment.child_offset")?;

        let scale = [
            be_f32(bytes, 0x14, "track_segment.scale_x")?,
            be_f32(bytes, 0x18, "track_segment.scale_y")?,
            be_f32(bytes, 0x1C, "track_segment.scale_z")?,
        ];
        let rotation = [
            be_f32(bytes, 0x20, "track_segment.rot_x")?,
            be_f32(bytes, 0x24, "track_segment.rot_y")?,
            be_f32(bytes, 0x28, "track_segment.rot_z")?,
        ];
        let translation = [
            be_f32(bytes, 0x2C, "track_segment.trans_x")?,
            be_f32(bytes, 0x30, "track_segment.trans_y")?,
            be_f32(bytes, 0x34, "track_segment.trans_z")?,
        ];

        let control_mask = be_u32(bytes, 0x38, "track_segment.control_mask")?;
        let half_width_start = be_f32(bytes, 0x3C, "track_segment.half_width_start")?;
        let half_width_end = be_f32(bytes, 0x40, "track_segment.half_width_end")?;
        let field44 = be_f32(bytes, 0x44, "track_segment.field44")?;
        let field48 = be_f32(bytes, 0x48, "track_segment.field48")?;
        let branch_selector = be_u32(bytes, 0x4C, "track_segment.branch_selector")?;

        Ok(Self {
            flags,
            curve_config_offset,
            pad08,
            child_count,
            child_offset,
            scale,
            rotation,
            translation,
            control_mask,
            half_width_start,
            half_width_end,
            field44,
            field48,
            branch_selector,
        })
    }

    /// Serialize into exact 80 big-endian bytes.
    pub fn to_bytes(&self) -> [u8; Self::SIZE] {
        let mut out = [0u8; Self::SIZE];
        out[0x00..0x04].copy_from_slice(&self.flags.to_be_bytes());
        out[0x04..0x08].copy_from_slice(&self.curve_config_offset.to_be_bytes());
        out[0x08..0x0C].copy_from_slice(&self.pad08.to_be_bytes());
        out[0x0C..0x10].copy_from_slice(&self.child_count.to_be_bytes());
        out[0x10..0x14].copy_from_slice(&self.child_offset.to_be_bytes());

        out[0x14..0x18].copy_from_slice(&self.scale[0].to_be_bytes());
        out[0x18..0x1C].copy_from_slice(&self.scale[1].to_be_bytes());
        out[0x1C..0x20].copy_from_slice(&self.scale[2].to_be_bytes());

        out[0x20..0x24].copy_from_slice(&self.rotation[0].to_be_bytes());
        out[0x24..0x28].copy_from_slice(&self.rotation[1].to_be_bytes());
        out[0x28..0x2C].copy_from_slice(&self.rotation[2].to_be_bytes());

        out[0x2C..0x30].copy_from_slice(&self.translation[0].to_be_bytes());
        out[0x30..0x34].copy_from_slice(&self.translation[1].to_be_bytes());
        out[0x34..0x38].copy_from_slice(&self.translation[2].to_be_bytes());

        out[0x38..0x3C].copy_from_slice(&self.control_mask.to_be_bytes());
        out[0x3C..0x40].copy_from_slice(&self.half_width_start.to_be_bytes());
        out[0x40..0x44].copy_from_slice(&self.half_width_end.to_be_bytes());
        out[0x44..0x48].copy_from_slice(&self.field44.to_be_bytes());
        out[0x48..0x4C].copy_from_slice(&self.field48.to_be_bytes());
        out[0x4C..0x50].copy_from_slice(&self.branch_selector.to_be_bytes());

        out
    }

    /// Whether bit 25 (`0x0200_0000`) is set, designating an active track segment.
    pub fn is_track(&self) -> bool {
        self.flags & FLAG_IS_TRACK != 0
    }

    /// Construct a narrow synthetic static road segment node.
    pub fn from_static_transform(
        translation: [f32; 3],
        rotation: [f32; 3],
        scale: [f32; 3],
        half_width: f32,
    ) -> Self {
        Self {
            flags: FLAG_IS_TRACK,
            curve_config_offset: 0,
            pad08: 0,
            child_count: 0,
            child_offset: 0,
            scale,
            rotation,
            translation,
            control_mask: 0,
            half_width_start: half_width,
            half_width_end: half_width,
            field44: 0.0,
            field48: 0.0,
            branch_selector: 0,
        }
    }
}

/// A 72-byte (`0x48`) curve animation config holding 9 channel counts and file offsets.
/// Channels: scale X/Y/Z (0..3), rotation X/Y/Z (3..6), translation X/Y/Z (6..9).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CurveConfig {
    pub counts: [u32; 9],
    pub ptrs: [u32; 9],
}

impl CurveConfig {
    pub const SIZE: usize = CURVE_CONFIG_SIZE;

    /// Create an empty curve configuration (all counts and pointers zero).
    pub fn empty() -> Self {
        Self {
            counts: [0; 9],
            ptrs: [0; 9],
        }
    }

    /// Parse a 72-byte curve config record.
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        if bytes.len() < Self::SIZE {
            return Err(Error::OutOfBounds {
                what: "curve_config",
                offset: 0,
                len: Self::SIZE,
                size: bytes.len(),
            });
        }

        let mut counts = [0u32; 9];
        for (i, count) in counts.iter_mut().enumerate() {
            *count = be_u32(bytes, i * 4, "curve_config.count")?;
        }

        let mut ptrs = [0u32; 9];
        for (i, ptr) in ptrs.iter_mut().enumerate() {
            *ptr = be_u32(bytes, 0x24 + i * 4, "curve_config.ptr")?;
        }

        Ok(Self { counts, ptrs })
    }

    /// Serialize into exact 72 big-endian bytes.
    pub fn to_bytes(&self) -> [u8; Self::SIZE] {
        let mut out = [0u8; Self::SIZE];
        for i in 0..9 {
            out[i * 4..i * 4 + 4].copy_from_slice(&self.counts[i].to_be_bytes());
            out[0x24 + i * 4..0x24 + i * 4 + 4].copy_from_slice(&self.ptrs[i].to_be_bytes());
        }
        out
    }

    /// Whether any of the 9 channels contains keyframe entries.
    pub fn has_curves(&self) -> bool {
        self.counts.iter().any(|&c| c > 0)
    }
}

/// A 20-byte (`0x14`) keyframe record for cubic Hermite interpolation.
#[derive(Debug, Clone, PartialEq)]
pub struct Keyframe {
    pub interp_type: u32,
    pub time: f32,
    pub value: f32,
    pub in_tangent: f32,
    pub out_tangent: f32,
}

impl Keyframe {
    pub const SIZE: usize = KEYFRAME_SIZE;

    pub fn parse(bytes: &[u8]) -> Result<Self> {
        if bytes.len() < Self::SIZE {
            return Err(Error::OutOfBounds {
                what: "keyframe",
                offset: 0,
                len: Self::SIZE,
                size: bytes.len(),
            });
        }

        Ok(Self {
            interp_type: be_u32(bytes, 0x00, "keyframe.interp_type")?,
            time: be_f32(bytes, 0x04, "keyframe.time")?,
            value: be_f32(bytes, 0x08, "keyframe.value")?,
            in_tangent: be_f32(bytes, 0x0C, "keyframe.in_tangent")?,
            out_tangent: be_f32(bytes, 0x10, "keyframe.out_tangent")?,
        })
    }

    pub fn to_bytes(&self) -> [u8; Self::SIZE] {
        let mut out = [0u8; Self::SIZE];
        out[0x00..0x04].copy_from_slice(&self.interp_type.to_be_bytes());
        out[0x04..0x08].copy_from_slice(&self.time.to_be_bytes());
        out[0x08..0x0C].copy_from_slice(&self.value.to_be_bytes());
        out[0x0C..0x10].copy_from_slice(&self.in_tangent.to_be_bytes());
        out[0x10..0x14].copy_from_slice(&self.out_tangent.to_be_bytes());
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn static_track_segment_node_roundtrips() {
        let node = TrackSegmentNode::from_static_transform(
            [100.0, -50.0, 300.0],
            [10.0, 20.0, 30.0],
            [1.0, 1.0, 1.0],
            35.0,
        );
        assert!(node.is_track());
        assert_eq!(node.half_width_start, 35.0);
        assert_eq!(node.half_width_end, 35.0);
        assert_eq!(node.translation, [100.0, -50.0, 300.0]);

        let bytes = node.to_bytes();
        assert_eq!(bytes.len(), 80);

        let parsed = TrackSegmentNode::parse(&bytes).unwrap();
        assert_eq!(parsed, node);
    }

    #[test]
    fn empty_curve_config_roundtrips() {
        let cfg = CurveConfig::empty();
        assert!(!cfg.has_curves());
        let bytes = cfg.to_bytes();
        assert_eq!(bytes.len(), 72);
        assert_eq!(bytes, [0u8; 72]);

        let parsed = CurveConfig::parse(&bytes).unwrap();
        assert_eq!(parsed, cfg);
    }

    #[test]
    fn keyframe_roundtrips() {
        let kf = Keyframe {
            interp_type: 2,
            time: 1.5,
            value: 45.0,
            in_tangent: 0.1,
            out_tangent: 0.2,
        };
        let bytes = kf.to_bytes();
        assert_eq!(bytes.len(), 20);

        let parsed = Keyframe::parse(&bytes).unwrap();
        assert_eq!(parsed, kf);
    }

    #[test]
    fn rejects_short_inputs() {
        assert!(TrackSegmentNode::parse(&[0u8; 79]).is_err());
        assert!(CurveConfig::parse(&[0u8; 71]).is_err());
        assert!(Keyframe::parse(&[0u8; 19]).is_err());
    }
}
