//! Minimal lossless track project model.
//!
//! This crate intentionally does not assign geometry semantics to COLI data.
//! Exact imports retain the parsed [`gx_formats::coli::ColiFile`] alongside
//! opaque assets for future editor work.

use gx_formats::coli::ColiFile;
use thiserror::Error;

pub mod ai_line;
pub mod atmosphere;
pub mod courses;
pub mod budget;
pub mod checkpoints;
pub mod curve;
pub mod edit;
pub mod generate;
pub mod layout;
pub mod lens;
pub mod machines;
pub mod maneuver;
pub mod look;
pub mod minimap;
pub mod name_rules;
pub mod refit;
pub mod roads;
pub mod stage_studio;
pub mod warp;

const MAX_CENTERLINE_SAMPLES: usize = 1_000_000;

/// A small, format-independent 3D vector used by generated centerlines.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Vec3 {
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

impl Vec3 {
    pub const fn new(x: f64, y: f64, z: f64) -> Self {
        Self { x, y, z }
    }

    pub fn dot(self, other: Self) -> f64 {
        self.x * other.x + self.y * other.y + self.z * other.z
    }

    pub fn length(self) -> f64 {
        self.dot(self).sqrt()
    }
}

/// A sampled point and forward direction on a closed centerline.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CenterlinePoint {
    pub position: Vec3,
    pub tangent: Vec3,
}

/// Errors from constructing a mathematical centerline model.
#[derive(Debug, Error, Clone, Copy, PartialEq, Eq)]
pub enum GeometryError {
    #[error("oval radii must be finite and positive")]
    InvalidOvalRadius,
    #[error("centerline sample count {0} is outside the supported range 3..=1000000")]
    InvalidCenterlineSampleCount(usize),
    #[error("centerline sample allocation failed")]
    CenterlineAllocationFailed,
}

/// Builder for a deterministic sampled oval in the XZ plane.
#[derive(Debug, Clone, Copy)]
pub struct OvalCenterlineBuilder {
    center_xz: [f64; 2],
    radii_xz: [f64; 2],
    elevation: f64,
    samples: usize,
}

impl Default for OvalCenterlineBuilder {
    fn default() -> Self {
        Self {
            center_xz: [0.0, 0.0],
            radii_xz: [1.0, 1.0],
            elevation: 0.0,
            samples: 64,
        }
    }
}

impl OvalCenterlineBuilder {
    pub fn new() -> Self {
        Self::default()
    }

    pub const fn center_xz(mut self, center: [f64; 2]) -> Self {
        self.center_xz = center;
        self
    }

    pub const fn radii_xz(mut self, radii: [f64; 2]) -> Self {
        self.radii_xz = radii;
        self
    }

    pub const fn elevation(mut self, elevation: f64) -> Self {
        self.elevation = elevation;
        self
    }

    pub const fn samples(mut self, samples: usize) -> Self {
        self.samples = samples;
        self
    }

    pub fn build(self) -> Result<OvalCenterline, GeometryError> {
        OvalCenterline::from_parts(self.center_xz, self.radii_xz, self.elevation, self.samples)
    }
}

/// Deterministic sampled oval centerline.
///
/// This is deliberately a geometry-model primitive only. Its normalized
/// parameter is mathematical and is not a GX progress or track-length claim.
/// It does not assign meanings to COLI records and cannot be serialized into a
/// game asset yet.
#[derive(Debug, Clone, PartialEq)]
pub struct OvalCenterline {
    center_xz: [f64; 2],
    radii_xz: [f64; 2],
    elevation: f64,
    samples: Vec<CenterlinePoint>,
}

impl OvalCenterline {
    pub fn new(radius_x: f32, radius_z: f32, sample_count: usize) -> Result<Self, GeometryError> {
        OvalCenterlineBuilder::new()
            .radii_xz([f64::from(radius_x), f64::from(radius_z)])
            .samples(sample_count)
            .build()
    }

    fn from_parts(
        center_xz: [f64; 2],
        radii_xz: [f64; 2],
        elevation: f64,
        sample_count: usize,
    ) -> Result<Self, GeometryError> {
        if center_xz
            .iter()
            .chain(radii_xz.iter())
            .copied()
            .chain([elevation])
            .any(|value| !value.is_finite())
            || radii_xz.iter().any(|radius| *radius <= 0.0)
        {
            return Err(GeometryError::InvalidOvalRadius);
        }
        if !(3..=MAX_CENTERLINE_SAMPLES).contains(&sample_count) {
            return Err(GeometryError::InvalidCenterlineSampleCount(sample_count));
        }
        let mut samples = Vec::new();
        samples
            .try_reserve_exact(sample_count)
            .map_err(|_| GeometryError::CenterlineAllocationFailed)?;
        let step = std::f64::consts::TAU / sample_count as f64;
        for index in 0..sample_count {
            samples.push(Self::point_and_tangent(
                center_xz,
                radii_xz,
                elevation,
                index as f64 * step,
            ));
        }
        Ok(Self {
            center_xz,
            radii_xz,
            elevation,
            samples,
        })
    }

    fn point_and_tangent(
        center_xz: [f64; 2],
        radii_xz: [f64; 2],
        elevation: f64,
        angle: f64,
    ) -> CenterlinePoint {
        let (sin, cos) = angle.sin_cos();
        let raw_tangent = Vec3::new(-radii_xz[0] * sin, 0.0, radii_xz[1] * cos);
        let length = raw_tangent.length();
        CenterlinePoint {
            position: Vec3::new(
                center_xz[0] + radii_xz[0] * cos,
                elevation,
                center_xz[1] + radii_xz[1] * sin,
            ),
            tangent: Vec3::new(raw_tangent.x / length, 0.0, raw_tangent.z / length),
        }
    }

    pub fn point_at(&self, normalized: f64) -> Vec3 {
        Self::point_and_tangent(
            self.center_xz,
            self.radii_xz,
            self.elevation,
            normalized.rem_euclid(1.0) * std::f64::consts::TAU,
        )
        .position
    }

    pub fn tangent_at(&self, normalized: f64) -> Vec3 {
        Self::point_and_tangent(
            self.center_xz,
            self.radii_xz,
            self.elevation,
            normalized.rem_euclid(1.0) * std::f64::consts::TAU,
        )
        .tangent
    }

    pub fn samples(&self) -> &[CenterlinePoint] {
        &self.samples
    }
}

/// Course slots currently proven to exist in the GFZE01 retail course table.
pub const RETAIL_COURSE_SLOTS: &[u8] = &[
    1, 3, 5, 7, 8, 9, 10, 11, 13, 14, 15, 16, 17, 21, 24, 25, 26, 27, 28, 29, 31, 32, 33, 34, 35,
    36, 37, 38, 39, 40, 41, 42, 43, 44, 45, 49, 50,
];

#[derive(Debug, Error)]
pub enum TrackError {
    #[error("course slot {0} is not a proven GFZE01 retail slot")]
    InvalidCourseSlot(u16),
    #[error("invalid COLI_COURSE: {0}")]
    Coli(#[from] gx_formats::Error),
}

/// A validated existing retail course slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CourseSlot(u8);

impl CourseSlot {
    pub fn new(course_id: u16) -> Result<Self, TrackError> {
        let id = u8::try_from(course_id).map_err(|_| TrackError::InvalidCourseSlot(course_id))?;
        if RETAIL_COURSE_SLOTS.contains(&id) {
            Ok(Self(id))
        } else {
            Err(TrackError::InvalidCourseSlot(course_id))
        }
    }

    pub const fn get(self) -> u8 {
        self.0
    }
}

/// An asset whose format is intentionally opaque at this milestone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpaqueAsset {
    pub name: String,
    pub bytes: Vec<u8>,
}

/// Lossless project container for one target course slot.
#[derive(Debug, Clone, PartialEq)]
pub struct TrackProject {
    pub target_slot: CourseSlot,
    pub coli: ColiFile,
    pub opaque_assets: Vec<OpaqueAsset>,
}

impl TrackProject {
    /// Parse a decompressed COLI_COURSE while retaining its exact bytes.
    pub fn from_coli_bytes(course_id: u16, bytes: &[u8]) -> Result<Self, TrackError> {
        let target_slot = CourseSlot::new(course_id)?;
        let coli = ColiFile::from_bytes(bytes)?;
        Ok(Self {
            target_slot,
            coli,
            opaque_assets: Vec::new(),
        })
    }

    /// Export the unchanged COLI attachment exactly as imported.
    pub fn export_coli_bytes(&self) -> Vec<u8> {
        self.coli.bytes().to_vec()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gx_formats::coli::HEADER_SIZE;

    fn synthetic_coli() -> Vec<u8> {
        let mut bytes = vec![0; HEADER_SIZE];
        let track_end = HEADER_SIZE + 12;
        bytes[0x08..0x0c].copy_from_slice(&1u32.to_be_bytes());
        bytes[0x0c..0x10].copy_from_slice(&(HEADER_SIZE as u32).to_be_bytes());
        bytes[0x20..0x24].copy_from_slice(&(HEADER_SIZE as u32).to_be_bytes());
        bytes[0x24..0x28].copy_from_slice(&0xFCu32.to_be_bytes());
        bytes[0x58..0x5c].copy_from_slice(&1u32.to_be_bytes());
        bytes[0x90..0x94].copy_from_slice(&(track_end as u32).to_be_bytes());
        bytes.extend_from_slice(&[0; 12]);
        bytes.extend_from_slice(b"opaque-tail");
        bytes
    }

    #[test]
    fn oval_centerline_has_cardinal_points_and_periodic_parameter() {
        let oval = OvalCenterlineBuilder::new()
            .center_xz([3.0, -4.0])
            .radii_xz([10.0, 5.0])
            .elevation(2.0)
            .samples(16)
            .build()
            .unwrap();
        assert_eq!(oval.point_at(0.0), oval.point_at(1.0));
        assert_eq!(oval.point_at(-0.25), oval.point_at(0.75));
        let close = |actual: Vec3, expected: Vec3| {
            assert!((actual.x - expected.x).abs() < 1e-12);
            assert!((actual.y - expected.y).abs() < 1e-12);
            assert!((actual.z - expected.z).abs() < 1e-12);
        };
        close(oval.point_at(0.0), Vec3::new(13.0, 2.0, -4.0));
        close(oval.point_at(0.25), Vec3::new(3.0, 2.0, 1.0));
        close(oval.point_at(0.5), Vec3::new(-7.0, 2.0, -4.0));
        close(oval.point_at(0.75), Vec3::new(3.0, 2.0, -9.0));
        assert!((oval.tangent_at(0.0).length() - 1.0).abs() < 1e-12);
    }

    #[test]
    fn oval_centerline_is_closed_and_tangents_are_unit_length() {
        let oval = OvalCenterline::new(20.0, 10.0, 64).unwrap();
        let samples = oval.samples();
        assert_eq!(samples.len(), 64);
        assert!((samples[0].position.x - samples[63].position.x).abs() < 2.0);
        assert!((samples[0].position.z - samples[63].position.z).abs() < 2.0);
        for sample in samples {
            assert!((sample.tangent.length() - 1.0).abs() < 1e-12);
            assert!(sample.tangent.y.abs() < 1e-12);
        }
    }

    #[test]
    fn oval_centerline_rejects_invalid_dimensions_and_counts() {
        assert!(matches!(
            OvalCenterline::new(0.0, 1.0, 8),
            Err(GeometryError::InvalidOvalRadius)
        ));
        assert!(matches!(
            OvalCenterline::new(1.0, 1.0, 2),
            Err(GeometryError::InvalidCenterlineSampleCount(2))
        ));
        assert!(matches!(
            OvalCenterline::new(f32::NAN, 1.0, 8),
            Err(GeometryError::InvalidOvalRadius)
        ));
        assert!(matches!(
            OvalCenterlineBuilder::new()
                .elevation(f64::INFINITY)
                .build(),
            Err(GeometryError::InvalidOvalRadius)
        ));
    }

    #[test]
    fn exact_import_export_is_identity() {
        let input = synthetic_coli();
        let project = TrackProject::from_coli_bytes(1, &input).unwrap();
        assert_eq!(project.target_slot.get(), 1);
        assert_eq!(project.export_coli_bytes(), input);
    }

    #[test]
    fn invalid_target_slot_is_rejected_explicitly() {
        let error = TrackProject::from_coli_bytes(2, &synthetic_coli()).unwrap_err();
        assert!(matches!(error, TrackError::InvalidCourseSlot(2)));
    }
}
