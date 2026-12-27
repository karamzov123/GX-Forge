//! Bounded parser, exact serializer, and narrow synthetic writer for COLI road collision records.
//!
//! # Proven Retail Architecture
//!
//! In retail GFZE01, course COLI files contain static collision representations
//! referenced by `header.static_collider_meshes` (offset `0x1C`), with count at
//! `header.boost_plates_active` (offset `0x18`, which is 1 in all 37 retail courses).
//!
//! Each static collision source record is 1200 bytes (`0x4b0`), initialized by the
//! engine into a runtime array of 160-byte (`0xa0`) records at `text+0x07ae98`:
//! - `src+0x00`: translation vec3 `[f32; 3]`
//! - `src+0x0c`: rotation angles `[u16; 3]` (s16 binary angles)
//! - `src+0x12`: flags `u16`
//! - `src+0x14`: channel table pointer (null in all 37 courses)
//! - `src+0x18`: origin diff vec3 `[f32; 3]`
//! - `src+0x24`: pointer to Group A triangle records (88 bytes / `0x58` each)
//! - `src+0x28..0x60`: 14 pointer offsets to Group A 2D spatial grid layers
//! - `src+0x60`: grid origin `[origin_x, origin_z]` (`[f32; 2]`)
//! - `src+0x68`: grid step `[step_x, step_z]` (`[f32; 2]`)
//! - `src+0x70`: grid width `u32` (16 in retail)
//! - `src+0x74`: grid height `u32` (16 in retail)
//! - `src+0x78`: pointer to Group B quad records (112 bytes / `0x70` each)
//! - `src+0x7c..0xb4`: 14 pointer offsets to Group B 2D spatial grid layers
//! - `src+0xb4..0xf4`: 64 bytes of secondary metadata
//! - `src+0xf4`: pointer to bounding sphere (`center: [f32; 3]`, `radius: f32`)
//! - `src+0xf8..0x120`: 40 bytes (zeroes in almost all courses)
//! - `src+0x120..0x4b0`: 896 zero bytes in 100% of retail courses
//!
//! # Polygon Record Invariants
//!
//! Triangle records (88 bytes / `0x58`):
//! - `0x00`: plane constant `d: f32`
//! - `0x04`: unit normal `[f32; 3]`
//! - `0x10`: 3 vertices `[[f32; 3]; 3]` (36 bytes)
//! - `0x34`: 3 paired vectors `[[f32; 3]; 3]` (36 bytes)
//!
//! Quad records (112 bytes / `0x70`):
//! - `0x00`: plane constant `d: f32`
//! - `0x04`: unit normal `[f32; 3]`
//! - `0x10`: 4 vertices `[[f32; 3]; 4]` (48 bytes)
//! - `0x40`: 4 paired vectors `[[f32; 3]; 4]` (48 bytes)
//!
//! Every vertex satisfies `dot(normal, vertex) + d == 0`.
//! Each paired vector is parallel to `cross(normal, next_vertex - vertex)` with
//! positive magnitude, pointing into the polygon interior.
//!
//! Each spatial grid cell points to an array of big-endian `i16` polygon indices
//! terminated by `-1` (`0xFFFF`), or null (0) if the cell is empty.

use crate::bin::Writer;
use crate::error::{Error, Result};

pub const TRIANGLE_RECORD_SIZE: usize = 0x58; // 88 bytes
pub const QUAD_RECORD_SIZE: usize = 0x70;     // 112 bytes
pub const STATIC_COLLISION_RECORD_SIZE: usize = 0x4b0; // 1200 bytes
pub const GRID_LAYER_COUNT: usize = 14;
pub const BOUNDING_SPHERE_SIZE: usize = 16;
pub const GRID_TERMINATOR: i16 = -1;

#[inline]
fn be_u16(slice: &[u8], at: usize, what: &'static str) -> Result<u16> {
    slice
        .get(at..at + 2)
        .and_then(|s| s.try_into().ok())
        .map(u16::from_be_bytes)
        .ok_or(Error::OutOfBounds {
            what,
            offset: at,
            len: 2,
            size: slice.len(),
        })
}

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

#[inline]
fn be_vec3(slice: &[u8], at: usize, what: &'static str) -> Result<[f32; 3]> {
    Ok([
        be_f32(slice, at, what)?,
        be_f32(slice, at + 4, what)?,
        be_f32(slice, at + 8, what)?,
    ])
}

fn cross_product(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn dot_product(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn vec_length(v: [f32; 3]) -> f32 {
    (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt()
}

fn normalize(v: [f32; 3]) -> Result<[f32; 3]> {
    let len = vec_length(v);
    if len < 1e-6 {
        return Err(Error::Collision("degenerate vector cannot be normalized".into()));
    }
    Ok([v[0] / len, v[1] / len, v[2] / len])
}

/// An 88-byte (`0x58`) triangle collision polygon record (Group A).
#[derive(Debug, Clone, PartialEq)]
pub struct TrianglePolygonRecord {
    pub d: f32,
    pub normal: [f32; 3],
    pub vertices: [[f32; 3]; 3],
    pub paired_vectors: [[f32; 3]; 3],
}

impl TrianglePolygonRecord {
    pub const SIZE: usize = TRIANGLE_RECORD_SIZE;

    /// Parse an 88-byte triangle record.
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        if bytes.len() < Self::SIZE {
            return Err(Error::OutOfBounds {
                what: "triangle_polygon_record",
                offset: 0,
                len: Self::SIZE,
                size: bytes.len(),
            });
        }
        let d = be_f32(bytes, 0x00, "triangle.d")?;
        let normal = be_vec3(bytes, 0x04, "triangle.normal")?;
        let v0 = be_vec3(bytes, 0x10, "triangle.v0")?;
        let v1 = be_vec3(bytes, 0x1C, "triangle.v1")?;
        let v2 = be_vec3(bytes, 0x28, "triangle.v2")?;
        let p0 = be_vec3(bytes, 0x34, "triangle.p0")?;
        let p1 = be_vec3(bytes, 0x40, "triangle.p1")?;
        let p2 = be_vec3(bytes, 0x4C, "triangle.p2")?;

        Ok(Self {
            d,
            normal,
            vertices: [v0, v1, v2],
            paired_vectors: [p0, p1, p2],
        })
    }

    /// Construct a triangle record from 3 vertices.
    pub fn from_vertices(v0: [f32; 3], v1: [f32; 3], v2: [f32; 3]) -> Result<Self> {
        let e0 = [v1[0] - v0[0], v1[1] - v0[1], v1[2] - v0[2]];
        let e1 = [v2[0] - v1[0], v2[1] - v1[1], v2[2] - v1[2]];
        let raw_normal = cross_product(e0, e1);
        let normal = normalize(raw_normal)?;
        let d = -dot_product(normal, v0);

        let centroid = [
            (v0[0] + v1[0] + v2[0]) / 3.0,
            (v0[1] + v1[1] + v2[1]) / 3.0,
            (v0[2] + v1[2] + v2[2]) / 3.0,
        ];

        let edges = [
            e0,
            e1,
            [v0[0] - v2[0], v0[1] - v2[1], v0[2] - v2[2]],
        ];
        let vertices = [v0, v1, v2];
        let mut paired_vectors = [[0.0f32; 3]; 3];
        // Retail scales every paired vector by |(v1 - v0) x (v2 - v0)|
        // (all 14,771 retail triangles).
        let scale = vec_length(raw_normal);

        for i in 0..3 {
            let p = cross_product(normal, edges[i]).map(|value| value * scale);
            let to_centroid = [
                centroid[0] - vertices[i][0],
                centroid[1] - vertices[i][1],
                centroid[2] - vertices[i][2],
            ];
            if dot_product(p, to_centroid) < 0.0 {
                return Err(Error::Collision(
                    "triangle winding produces outward-pointing paired vector".into(),
                ));
            }
            paired_vectors[i] = p;
        }

        Ok(Self {
            d,
            normal,
            vertices,
            paired_vectors,
        })
    }

    /// Serialize this record to exactly 88 bytes.
    pub fn to_bytes(&self) -> [u8; Self::SIZE] {
        let mut w = Writer::new();
        self.write(&mut w);
        let out = w.into_inner();
        let mut arr = [0u8; Self::SIZE];
        arr.copy_from_slice(&out[..Self::SIZE]);
        arr
    }

    /// Write binary fields to a Writer.
    pub fn write(&self, w: &mut Writer) {
        w.f32(self.d);
        w.f32(self.normal[0]);
        w.f32(self.normal[1]);
        w.f32(self.normal[2]);
        for v in &self.vertices {
            w.f32(v[0]);
            w.f32(v[1]);
            w.f32(v[2]);
        }
        for p in &self.paired_vectors {
            w.f32(p[0]);
            w.f32(p[1]);
            w.f32(p[2]);
        }
    }

    /// Check if vertices satisfy coplanarity, unit normal, and positive inward paired vectors.
    pub fn is_valid(&self, tol: f32) -> bool {
        if !self.d.is_finite()
            || !self.normal[0].is_finite()
            || !self.normal[1].is_finite()
            || !self.normal[2].is_finite()
        {
            return false;
        }
        for v in &self.vertices {
            if !v[0].is_finite() || !v[1].is_finite() || !v[2].is_finite() {
                return false;
            }
        }
        for p in &self.paired_vectors {
            if !p[0].is_finite() || !p[1].is_finite() || !p[2].is_finite() {
                return false;
            }
        }
        let norm_len = vec_length(self.normal);
        if (norm_len - 1.0).abs() > tol {
            return false;
        }
        for v in &self.vertices {
            let dist = dot_product(self.normal, *v) + self.d;
            let scale = 1.0f32.max(v[0].abs().max(v[1].abs().max(v[2].abs())));
            if dist.abs() / scale > tol {
                return false;
            }
        }
        for i in 0..3 {
            let next_i = (i + 1) % 3;
            let edge = [
                self.vertices[next_i][0] - self.vertices[i][0],
                self.vertices[next_i][1] - self.vertices[i][1],
                self.vertices[next_i][2] - self.vertices[i][2],
            ];
            let expected_cross = cross_product(self.normal, edge);
            let c_len = vec_length(expected_cross);
            let p_len = vec_length(self.paired_vectors[i]);
            if c_len < 1e-6 || p_len < 1e-6 {
                return false;
            }
            let cos = dot_product(expected_cross, self.paired_vectors[i]) / (c_len * p_len);
            if cos < 1.0 - tol {
                return false;
            }
        }
        true
    }
}

/// A 112-byte (`0x70`) quad collision polygon record (Group B).
#[derive(Debug, Clone, PartialEq)]
pub struct QuadPolygonRecord {
    pub d: f32,
    pub normal: [f32; 3],
    pub vertices: [[f32; 3]; 4],
    pub paired_vectors: [[f32; 3]; 4],
}

impl QuadPolygonRecord {
    pub const SIZE: usize = QUAD_RECORD_SIZE;

    /// Parse a 112-byte quad record.
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        if bytes.len() < Self::SIZE {
            return Err(Error::OutOfBounds {
                what: "quad_polygon_record",
                offset: 0,
                len: Self::SIZE,
                size: bytes.len(),
            });
        }
        let d = be_f32(bytes, 0x00, "quad.d")?;
        let normal = be_vec3(bytes, 0x04, "quad.normal")?;
        let v0 = be_vec3(bytes, 0x10, "quad.v0")?;
        let v1 = be_vec3(bytes, 0x1C, "quad.v1")?;
        let v2 = be_vec3(bytes, 0x28, "quad.v2")?;
        let v3 = be_vec3(bytes, 0x34, "quad.v3")?;
        let p0 = be_vec3(bytes, 0x40, "quad.p0")?;
        let p1 = be_vec3(bytes, 0x4C, "quad.p1")?;
        let p2 = be_vec3(bytes, 0x58, "quad.p2")?;
        let p3 = be_vec3(bytes, 0x64, "quad.p3")?;

        Ok(Self {
            d,
            normal,
            vertices: [v0, v1, v2, v3],
            paired_vectors: [p0, p1, p2, p3],
        })
    }

    /// Construct a quad record from 4 vertices ordered so that looking against the normal,
    /// vertices traverse clockwise and paired vectors point inward.
    pub fn from_vertices(
        v0: [f32; 3],
        v1: [f32; 3],
        v2: [f32; 3],
        v3: [f32; 3],
    ) -> Result<Self> {
        let e0 = [v1[0] - v0[0], v1[1] - v0[1], v1[2] - v0[2]];
        let e3 = [v3[0] - v0[0], v3[1] - v0[1], v3[2] - v0[2]];
        let raw_normal = cross_product(e0, e3);
        let normal = normalize(raw_normal)?;
        let d = -dot_product(normal, v0);

        let vertices = [v0, v1, v2, v3];
        for (i, v) in vertices.iter().enumerate() {
            let dist = dot_product(normal, *v) + d;
            let scale = 1.0f32.max(v[0].abs().max(v[1].abs().max(v[2].abs())));
            if dist.abs() / scale > 1e-4 {
                return Err(Error::Collision(format!(
                    "vertex {i} is not coplanar with quad plane: residual {dist}"
                )));
            }
        }

        let centroid = [
            (v0[0] + v1[0] + v2[0] + v3[0]) / 4.0,
            (v0[1] + v1[1] + v2[1] + v3[1]) / 4.0,
            (v0[2] + v1[2] + v2[2] + v3[2]) / 4.0,
        ];

        let edges = [
            e0,
            [v2[0] - v1[0], v2[1] - v1[1], v2[2] - v1[2]],
            [v3[0] - v2[0], v3[1] - v2[1], v3[2] - v2[2]],
            [v0[0] - v3[0], v0[1] - v3[1], v0[2] - v3[2]],
        ];
        let mut paired_vectors = [[0.0f32; 3]; 4];
        // Retail scales paired vector i by the corner area at vertex i,
        // |(v[i+1] - v[i]) x (v[i-1] - v[i])| (all 2,274 retail quads).
        let corner = |i: usize| {
            let (a, b, c) = (vertices[i], vertices[(i + 1) % 4], vertices[(i + 3) % 4]);
            vec_length(cross_product(
                [b[0] - a[0], b[1] - a[1], b[2] - a[2]],
                [c[0] - a[0], c[1] - a[1], c[2] - a[2]],
            ))
        };
        let scales = [corner(0), corner(1), corner(2), corner(3)];

        for i in 0..4 {
            let p = cross_product(normal, edges[i]).map(|value| value * scales[i]);
            let to_centroid = [
                centroid[0] - vertices[i][0],
                centroid[1] - vertices[i][1],
                centroid[2] - vertices[i][2],
            ];
            if dot_product(p, to_centroid) < 0.0 {
                return Err(Error::Collision(
                    "quad winding produces outward-pointing paired vector".into(),
                ));
            }
            paired_vectors[i] = p;
        }

        Ok(Self {
            d,
            normal,
            vertices,
            paired_vectors,
        })
    }

    /// Construct a road surface quad record matching the quad vertices of `Gcmf::synthetic_road_strip`.
    ///
    /// Takes `left0`, `right0`, `left1`, `right1` and forms an upward-facing road quad.
    pub fn from_road_strip(
        left0: [f32; 3],
        right0: [f32; 3],
        left1: [f32; 3],
        right1: [f32; 3],
    ) -> Result<Self> {
        // Looking down (+Y):
        // v0 = left0, v1 = left1, v2 = right1, v3 = right0
        // gives upward normal (+Y) and inward-pointing edge tangent paired vectors
        Self::from_vertices(left0, left1, right1, right0)
    }

    /// Serialize this record to exactly 112 bytes.
    pub fn to_bytes(&self) -> [u8; Self::SIZE] {
        let mut w = Writer::new();
        self.write(&mut w);
        let out = w.into_inner();
        let mut arr = [0u8; Self::SIZE];
        arr.copy_from_slice(&out[..Self::SIZE]);
        arr
    }

    /// Write binary fields to a Writer.
    pub fn write(&self, w: &mut Writer) {
        w.f32(self.d);
        w.f32(self.normal[0]);
        w.f32(self.normal[1]);
        w.f32(self.normal[2]);
        for v in &self.vertices {
            w.f32(v[0]);
            w.f32(v[1]);
            w.f32(v[2]);
        }
        for p in &self.paired_vectors {
            w.f32(p[0]);
            w.f32(p[1]);
            w.f32(p[2]);
        }
    }

    /// Check if vertices satisfy coplanarity, unit normal, and positive inward paired vectors.
    pub fn is_valid(&self, tol: f32) -> bool {
        if !self.d.is_finite()
            || !self.normal[0].is_finite()
            || !self.normal[1].is_finite()
            || !self.normal[2].is_finite()
        {
            return false;
        }
        for v in &self.vertices {
            if !v[0].is_finite() || !v[1].is_finite() || !v[2].is_finite() {
                return false;
            }
        }
        for p in &self.paired_vectors {
            if !p[0].is_finite() || !p[1].is_finite() || !p[2].is_finite() {
                return false;
            }
        }
        let norm_len = vec_length(self.normal);
        if (norm_len - 1.0).abs() > tol {
            return false;
        }
        for v in &self.vertices {
            let dist = dot_product(self.normal, *v) + self.d;
            let scale = 1.0f32.max(v[0].abs().max(v[1].abs().max(v[2].abs())));
            if dist.abs() / scale > tol {
                return false;
            }
        }
        for i in 0..4 {
            let next_i = (i + 1) % 4;
            let edge = [
                self.vertices[next_i][0] - self.vertices[i][0],
                self.vertices[next_i][1] - self.vertices[i][1],
                self.vertices[next_i][2] - self.vertices[i][2],
            ];
            let expected_cross = cross_product(self.normal, edge);
            let c_len = vec_length(expected_cross);
            let p_len = vec_length(self.paired_vectors[i]);
            if c_len < 1e-6 || p_len < 1e-6 {
                return false;
            }
            let cos = dot_product(expected_cross, self.paired_vectors[i]) / (c_len * p_len);
            if cos < 1.0 - tol {
                return false;
            }
        }
        true
    }
}

/// A bounding sphere (`center: [f32; 3]`, `radius: f32`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BoundingSphere {
    pub center: [f32; 3],
    pub radius: f32,
}

impl BoundingSphere {
    pub const SIZE: usize = BOUNDING_SPHERE_SIZE;

    pub fn parse(bytes: &[u8]) -> Result<Self> {
        if bytes.len() < Self::SIZE {
            return Err(Error::OutOfBounds {
                what: "bounding_sphere",
                offset: 0,
                len: Self::SIZE,
                size: bytes.len(),
            });
        }
        Ok(Self {
            center: be_vec3(bytes, 0, "bounding_sphere.center")?,
            radius: be_f32(bytes, 12, "bounding_sphere.radius")?,
        })
    }

    pub fn to_bytes(&self) -> [u8; Self::SIZE] {
        let mut out = [0u8; Self::SIZE];
        out[0..4].copy_from_slice(&self.center[0].to_be_bytes());
        out[4..8].copy_from_slice(&self.center[1].to_be_bytes());
        out[8..12].copy_from_slice(&self.center[2].to_be_bytes());
        out[12..16].copy_from_slice(&self.radius.to_be_bytes());
        out
    }

    pub fn from_points(points: &[[f32; 3]]) -> Self {
        if points.is_empty() {
            return Self {
                center: [0.0; 3],
                radius: 0.0,
            };
        }
        let mut min = points[0];
        let mut max = points[0];
        for pt in points {
            for i in 0..3 {
                min[i] = min[i].min(pt[i]);
                max[i] = max[i].max(pt[i]);
            }
        }
        let center = [
            (min[0] + max[0]) * 0.5,
            (min[1] + max[1]) * 0.5,
            (min[2] + max[2]) * 0.5,
        ];
        let mut radius: f32 = 0.0;
        for pt in points {
            let dist = vec_length([
                pt[0] - center[0],
                pt[1] - center[1],
                pt[2] - center[2],
            ]);
            radius = radius.max(dist);
        }
        Self { center, radius }
    }
}

/// A 2D spatial grid containing multiple layers of cell lists.
#[derive(Debug, Clone, PartialEq)]
pub struct SpatialGrid2D {
    pub origin: [f32; 2],
    pub step: [f32; 2],
    pub width: u32,
    pub height: u32,
    pub layers: Vec<Vec<Vec<i16>>>, // [layer][cell_index] -> list of polygon indices
}

impl SpatialGrid2D {
    /// Create an empty grid with specified dimensions and number of layers.
    pub fn new(
        origin: [f32; 2],
        step: [f32; 2],
        width: u32,
        height: u32,
        layer_count: usize,
    ) -> Result<Self> {
        if layer_count > GRID_LAYER_COUNT {
            return Err(Error::Collision(format!(
                "layer_count {layer_count} exceeds maximum {GRID_LAYER_COUNT}"
            )));
        }
        if width > 256 || height > 256 {
            return Err(Error::Collision(format!(
                "grid dimensions {width}x{height} exceed maximum 256x256"
            )));
        }
        let cell_count = (width as usize)
            .checked_mul(height as usize)
            .ok_or_else(|| Error::Collision("grid cell count overflow".into()))?;
        if cell_count > 65536 {
            return Err(Error::Collision("grid cell count exceeds 65536".into()));
        }

        let mut layers = Vec::new();
        layers
            .try_reserve(layer_count)
            .map_err(|e| Error::Collision(format!("layer reservation failed: {e}")))?;
        for _ in 0..layer_count {
            let mut layer_cells = Vec::new();
            layer_cells
                .try_reserve(cell_count)
                .map_err(|e| Error::Collision(format!("cell reservation failed: {e}")))?;
            layer_cells.resize(cell_count, Vec::new());
            layers.push(layer_cells);
        }
        Ok(Self {
            origin,
            step,
            width,
            height,
            layers,
        })
    }

    /// Compute cell coordinates (col, row) for a world point (x, z).
    pub fn cell_coords(&self, x: f32, z: f32) -> Option<(u32, u32)> {
        if !x.is_finite()
            || !z.is_finite()
            || self.step[0] <= 0.0
            || self.step[1] <= 0.0
            || self.width == 0
            || self.height == 0
        {
            return None;
        }
        let fx = ((x - self.origin[0]) / self.step[0]).floor();
        let fz = ((z - self.origin[1]) / self.step[1]).floor();
        if fx < 0.0 || fz < 0.0 {
            return None;
        }
        let col = fx as u32;
        let row = fz as u32;
        if col < self.width && row < self.height {
            Some((col, row))
        } else {
            None
        }
    }

    /// Compute flat cell index `z * width + x` for a world point (x, z).
    pub fn cell_index(&self, x: f32, z: f32) -> Option<usize> {
        let (col, row) = self.cell_coords(x, z)?;
        Some((row * self.width + col) as usize)
    }

    /// Add a polygon index to a specific layer and cell corresponding to (x, z).
    pub fn add_polygon_at(
        &mut self,
        layer: usize,
        poly_idx: i16,
        x: f32,
        z: f32,
    ) -> Result<bool> {
        let Some(cell_idx) = self.cell_index(x, z) else {
            return Ok(false);
        };
        let Some(layer_cells) = self.layers.get_mut(layer) else {
            return Err(Error::Collision(format!("layer {layer} out of range")));
        };
        if let Some(list) = layer_cells.get_mut(cell_idx) {
            if !list.contains(&poly_idx) {
                list.push(poly_idx);
            }
            Ok(true)
        } else {
            Ok(false)
        }
    }
}

/// The 1200-byte (`0x4b0`) static collision source record and its associated data.
#[derive(Debug, Clone, PartialEq)]
pub struct StaticCollisionRecord {
    pub translation: [f32; 3],
    pub rotation: [u16; 3],
    pub flags: u16,
    pub channel_table_ptr: u32,
    pub origin_diff: [f32; 3],
    pub grid_origin: [f32; 2],
    pub grid_step: [f32; 2],
    pub grid_width: u32,
    pub grid_height: u32,
    pub raw_unk_b4: [u8; 64],
    pub raw_unk_f8: [u8; 40],
    pub bounding_sphere: BoundingSphere,
    pub triangles: Vec<TrianglePolygonRecord>,
    pub quads: Vec<QuadPolygonRecord>,
    pub grid_a: SpatialGrid2D,
    pub grid_b: SpatialGrid2D,
}

impl StaticCollisionRecord {
    pub const SIZE: usize = STATIC_COLLISION_RECORD_SIZE;

    /// Parse a static collision record and its referenced geometry from raw COLI bytes.
    pub fn parse_from_coli(coli_bytes: &[u8], record_offset: usize) -> Result<Self> {
        let rec = coli_bytes
            .get(record_offset..record_offset + Self::SIZE)
            .ok_or(Error::OutOfBounds {
                what: "static_collision_record",
                offset: record_offset,
                len: Self::SIZE,
                size: coli_bytes.len(),
            })?;

        let translation = be_vec3(rec, 0x00, "collision.translation")?;
        let rotation = [
            be_u16(rec, 0x0C, "collision.rot_x")?,
            be_u16(rec, 0x0E, "collision.rot_y")?,
            be_u16(rec, 0x10, "collision.rot_z")?,
        ];
        let flags = be_u16(rec, 0x12, "collision.flags")?;
        let channel_table_ptr = be_u32(rec, 0x14, "collision.channel_table_ptr")?;
        let origin_diff = be_vec3(rec, 0x18, "collision.origin_diff")?;

        let a_array_ptr = be_u32(rec, 0x24, "collision.a_array_ptr")? as usize;
        let mut a_grid_ptrs = [0u32; GRID_LAYER_COUNT];
        for (i, ptr) in a_grid_ptrs.iter_mut().enumerate() {
            *ptr = be_u32(rec, 0x28 + i * 4, "collision.a_grid_ptr")?;
        }

        let grid_origin = [
            be_f32(rec, 0x60, "collision.grid_origin_x")?,
            be_f32(rec, 0x64, "collision.grid_origin_z")?,
        ];
        let grid_step = [
            be_f32(rec, 0x68, "collision.grid_step_x")?,
            be_f32(rec, 0x6C, "collision.grid_step_z")?,
        ];
        let grid_width = be_u32(rec, 0x70, "collision.grid_width")?;
        let grid_height = be_u32(rec, 0x74, "collision.grid_height")?;

        let b_array_ptr = be_u32(rec, 0x78, "collision.b_array_ptr")? as usize;
        let mut b_grid_ptrs = [0u32; GRID_LAYER_COUNT];
        for (i, ptr) in b_grid_ptrs.iter_mut().enumerate() {
            *ptr = be_u32(rec, 0x7C + i * 4, "collision.b_grid_ptr")?;
        }

        let mut raw_unk_b4 = [0u8; 64];
        raw_unk_b4.copy_from_slice(&rec[0xB4..0xF4]);

        let tail_ptr = be_u32(rec, 0xF4, "collision.tail_ptr")? as usize;

        let mut raw_unk_f8 = [0u8; 40];
        raw_unk_f8.copy_from_slice(&rec[0xF8..0x120]);

        // Parse bounding sphere
        let bounding_sphere = if tail_ptr > 0
            && tail_ptr
                .checked_add(BoundingSphere::SIZE)
                .is_some_and(|end| end <= coli_bytes.len())
        {
            BoundingSphere::parse(&coli_bytes[tail_ptr..tail_ptr + BoundingSphere::SIZE])?
        } else {
            BoundingSphere {
                center: [0.0; 3],
                radius: 0.0,
            }
        };

        // Parse Group A triangles
        let mut triangles = Vec::new();
        if a_array_ptr > 0 && a_array_ptr < coli_bytes.len() {
            let next_offset = a_grid_ptrs
                .iter()
                .copied()
                .map(|p| p as usize)
                .filter(|&p| p > a_array_ptr && p <= coli_bytes.len())
                .min();
            if let Some(next_offset) = next_offset {
                let a_cap = (next_offset - a_array_ptr) / TRIANGLE_RECORD_SIZE;
                triangles
                    .try_reserve(a_cap)
                    .map_err(|e| Error::Collision(format!("triangles allocation failed: {e}")))?;
                for i in 0..a_cap {
                    let off = a_array_ptr + i * TRIANGLE_RECORD_SIZE;
                    if off + TRIANGLE_RECORD_SIZE <= coli_bytes.len() {
                        triangles.push(TrianglePolygonRecord::parse(
                            &coli_bytes[off..off + TRIANGLE_RECORD_SIZE],
                        )?);
                    }
                }
            }
        }

        // Parse Group B quads
        let mut quads = Vec::new();
        if b_array_ptr > 0 && b_array_ptr < coli_bytes.len() {
            let next_offset = b_grid_ptrs
                .iter()
                .copied()
                .map(|p| p as usize)
                .filter(|&p| p > b_array_ptr && p <= coli_bytes.len())
                .min();
            if let Some(next_offset) = next_offset {
                let b_cap = (next_offset - b_array_ptr) / QUAD_RECORD_SIZE;
                quads
                    .try_reserve(b_cap)
                    .map_err(|e| Error::Collision(format!("quads allocation failed: {e}")))?;
                for i in 0..b_cap {
                    let off = b_array_ptr + i * QUAD_RECORD_SIZE;
                    if off + QUAD_RECORD_SIZE <= coli_bytes.len() {
                        quads.push(QuadPolygonRecord::parse(
                            &coli_bytes[off..off + QUAD_RECORD_SIZE],
                        )?);
                    }
                }
            }
        }

        // Parse grid layers
        let grid_a = Self::parse_grid_layers(
            coli_bytes,
            grid_origin,
            grid_step,
            grid_width,
            grid_height,
            &a_grid_ptrs,
        )?;
        let grid_b = Self::parse_grid_layers(
            coli_bytes,
            grid_origin,
            grid_step,
            grid_width,
            grid_height,
            &b_grid_ptrs,
        )?;

        Ok(Self {
            translation,
            rotation,
            flags,
            channel_table_ptr,
            origin_diff,
            grid_origin,
            grid_step,
            grid_width,
            grid_height,
            raw_unk_b4,
            raw_unk_f8,
            bounding_sphere,
            triangles,
            quads,
            grid_a,
            grid_b,
        })
    }

    fn parse_grid_layers(
        bytes: &[u8],
        origin: [f32; 2],
        step: [f32; 2],
        width: u32,
        height: u32,
        ptrs: &[u32; GRID_LAYER_COUNT],
    ) -> Result<SpatialGrid2D> {
        let mut grid = SpatialGrid2D::new(origin, step, width, height, GRID_LAYER_COUNT)?;
        let cell_count = (width as usize) * (height as usize);
        if cell_count == 0 {
            return Ok(grid);
        }

        for (layer, &grid_ptr) in ptrs.iter().enumerate() {
            let base = grid_ptr as usize;
            if base == 0 || base + cell_count * 4 > bytes.len() {
                continue;
            }
            for (cell_idx, cell) in grid.layers[layer].iter_mut().enumerate().take(cell_count) {
                let cell_ptr = be_u32(bytes, base + cell_idx * 4, "cell_ptr")? as usize;
                if cell_ptr == 0 || cell_ptr >= bytes.len() {
                    continue;
                }
                let mut pos = cell_ptr;
                let max_entries = ((bytes.len() - pos) / 2).min(32768);
                let mut list = Vec::new();
                while pos + 2 <= bytes.len() && list.len() < max_entries {
                    let idx = i16::from_be_bytes(bytes[pos..pos + 2].try_into().unwrap());
                    if idx < 0 {
                        break;
                    }
                    list.push(idx);
                    pos += 2;
                }
                *cell = list;
            }
        }
        Ok(grid)
    }

    /// Construct a narrow synthetic static collision record covering a single road strip quad.
    pub fn synthetic_road_strip(
        left0: [f32; 3],
        right0: [f32; 3],
        left1: [f32; 3],
        right1: [f32; 3],
    ) -> Result<Self> {
        let quad = QuadPolygonRecord::from_road_strip(left0, right0, left1, right1)?;
        let pts = [left0, right0, left1, right1];
        let bounding_sphere = BoundingSphere::from_points(&pts);

        // Compute XZ bounds to initialize a 16x16 grid
        let min_x = left0[0].min(right0[0]).min(left1[0]).min(right1[0]);
        let max_x = left0[0].max(right0[0]).max(left1[0]).max(right1[0]);
        let min_z = left0[2].min(right0[2]).min(left1[2]).min(right1[2]);
        let max_z = left0[2].max(right0[2]).max(left1[2]).max(right1[2]);

        let span_x = (max_x - min_x).max(100.0);
        let span_z = (max_z - min_z).max(100.0);
        let margin_x = span_x * 0.1;
        let margin_z = span_z * 0.1;

        let origin = [min_x - margin_x, min_z - margin_z];
        let step = [
            (span_x + margin_x * 2.0) / 16.0,
            (span_z + margin_z * 2.0) / 16.0,
        ];

        let grid_a = SpatialGrid2D::new(origin, step, 16, 16, GRID_LAYER_COUNT)?;
        let mut grid_b = SpatialGrid2D::new(origin, step, 16, 16, GRID_LAYER_COUNT)?;

        // Place the quad index 0 into layer 3 (standard road surface layer in GFZE01)
        // for all 4 corners and centroid
        let centroid_x = (left0[0] + right0[0] + left1[0] + right1[0]) * 0.25;
        let centroid_z = (left0[2] + right0[2] + left1[2] + right1[2]) * 0.25;
        let sample_pts = [
            (left0[0], left0[2]),
            (right0[0], right0[2]),
            (left1[0], left1[2]),
            (right1[0], right1[2]),
            (centroid_x, centroid_z),
        ];
        for (sx, sz) in sample_pts {
            grid_b.add_polygon_at(3, 0, sx, sz)?;
        }

        let mut raw_unk_b4 = [0u8; 64];
        // Standard count/ptr markers at 0x2A..0x34 of unk_b4 (offset 0xDE..0xE8 of record)
        raw_unk_b4[0x2A] = 0x01; // count = 1

        Ok(Self {
            translation: [0.0; 3],
            rotation: [0; 3],
            flags: 0,
            channel_table_ptr: 0,
            origin_diff: [0.0; 3],
            grid_origin: origin,
            grid_step: step,
            grid_width: 16,
            grid_height: 16,
            raw_unk_b4,
            raw_unk_f8: [0u8; 40],
            bounding_sphere,
            triangles: Vec::new(),
            quads: vec![quad],
            grid_a,
            grid_b,
        })
    }

    /// Serialize the entire static collision block (1200-byte record header,
    /// bounding sphere, polygon arrays, grid tables, and cell index lists)
    /// assuming the record begins at `base_file_offset`.
    pub fn build_collision_data(&self, base_file_offset: u32) -> Result<Vec<u8>> {
        let mut buffer = vec![0u8; Self::SIZE];

        // 1. Append bounding sphere (16 bytes aligned)
        let sphere_offset = base_file_offset
            .checked_add(buffer.len() as u32)
            .ok_or_else(|| Error::Collision("offset overflow".into()))?;
        buffer.extend_from_slice(&self.bounding_sphere.to_bytes());

        // 2. Append Group A triangles
        while buffer.len() % 16 != 0 {
            buffer.push(0);
        }
        let a_array_ptr = base_file_offset + buffer.len() as u32;
        for tri in &self.triangles {
            buffer.extend_from_slice(&tri.to_bytes());
        }

        // Group A grid pointer tables (14 * 256 * 4 bytes for 16x16)
        while buffer.len() % 16 != 0 {
            buffer.push(0);
        }
        let cell_count = (self.grid_width as usize) * (self.grid_height as usize);
        let mut a_grid_ptrs = [0u32; GRID_LAYER_COUNT];

        // We will write index lists after all grid tables
        let a_grids_start = buffer.len();
        let a_tables_size = GRID_LAYER_COUNT * cell_count * 4;
        buffer.resize(a_grids_start + a_tables_size, 0u8);

        for (layer, ptr) in a_grid_ptrs.iter_mut().enumerate() {
            *ptr = base_file_offset + a_grids_start as u32 + (layer * cell_count * 4) as u32;
        }

        // Write Group A cell lists and patch grid table entries
        for layer in 0..GRID_LAYER_COUNT {
            for cell_idx in 0..cell_count {
                let list = self.grid_a.layers.get(layer).and_then(|l| l.get(cell_idx));
                if let Some(indices) = list.filter(|idx| !idx.is_empty()) {
                    while buffer.len() % 4 != 0 {
                        buffer.push(0);
                    }
                    let list_ptr = base_file_offset + buffer.len() as u32;
                    for &idx in indices {
                        buffer.extend_from_slice(&idx.to_be_bytes());
                    }
                    buffer.extend_from_slice(&GRID_TERMINATOR.to_be_bytes());

                    let table_entry_off = a_grids_start + (layer * cell_count + cell_idx) * 4;
                    buffer[table_entry_off..table_entry_off + 4]
                        .copy_from_slice(&list_ptr.to_be_bytes());
                }
            }
        }

        // 3. Append Group B quads
        while buffer.len() % 16 != 0 {
            buffer.push(0);
        }
        let b_array_ptr = base_file_offset + buffer.len() as u32;
        for quad in &self.quads {
            buffer.extend_from_slice(&quad.to_bytes());
        }

        // Group B grid pointer tables
        while buffer.len() % 16 != 0 {
            buffer.push(0);
        }
        let mut b_grid_ptrs = [0u32; GRID_LAYER_COUNT];
        let b_grids_start = buffer.len();
        let b_tables_size = GRID_LAYER_COUNT * cell_count * 4;
        buffer.resize(b_grids_start + b_tables_size, 0u8);

        for (layer, ptr) in b_grid_ptrs.iter_mut().enumerate() {
            *ptr = base_file_offset + b_grids_start as u32 + (layer * cell_count * 4) as u32;
        }

        // Write Group B cell lists and patch grid table entries
        for layer in 0..GRID_LAYER_COUNT {
            for cell_idx in 0..cell_count {
                let list = self.grid_b.layers.get(layer).and_then(|l| l.get(cell_idx));
                if let Some(indices) = list.filter(|idx| !idx.is_empty()) {
                    while buffer.len() % 4 != 0 {
                        buffer.push(0);
                    }
                    let list_ptr = base_file_offset + buffer.len() as u32;
                    for &idx in indices {
                        buffer.extend_from_slice(&idx.to_be_bytes());
                    }
                    buffer.extend_from_slice(&GRID_TERMINATOR.to_be_bytes());

                    let table_entry_off = b_grids_start + (layer * cell_count + cell_idx) * 4;
                    buffer[table_entry_off..table_entry_off + 4]
                        .copy_from_slice(&list_ptr.to_be_bytes());
                }
            }
        }

        // Align total size to 16 bytes
        while buffer.len() % 16 != 0 {
            buffer.push(0);
        }

        // 4. Fill header in first 1200 bytes
        let mut w = Writer::new();
        w.f32(self.translation[0]);
        w.f32(self.translation[1]);
        w.f32(self.translation[2]);
        w.u16(self.rotation[0]);
        w.u16(self.rotation[1]);
        w.u16(self.rotation[2]);
        w.u16(self.flags);
        w.u32(self.channel_table_ptr);
        w.f32(self.origin_diff[0]);
        w.f32(self.origin_diff[1]);
        w.f32(self.origin_diff[2]);
        w.u32(a_array_ptr);
        for &ptr in &a_grid_ptrs {
            w.u32(ptr);
        }
        w.f32(self.grid_origin[0]);
        w.f32(self.grid_origin[1]);
        w.f32(self.grid_step[0]);
        w.f32(self.grid_step[1]);
        w.u32(self.grid_width);
        w.u32(self.grid_height);
        w.u32(b_array_ptr);
        for &ptr in &b_grid_ptrs {
            w.u32(ptr);
        }
        w.bytes(&self.raw_unk_b4);
        w.u32(sphere_offset);
        w.bytes(&self.raw_unk_f8);

        // Pad rest of header up to 1200 bytes with zeroes
        while w.pos() < Self::SIZE {
            w.u8(0);
        }
        let header_bytes = w.into_inner();
        buffer[..Self::SIZE].copy_from_slice(&header_bytes[..Self::SIZE]);

        Ok(buffer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn triangle_from_vertices_and_roundtrip() {
        let v0 = [0.0, 0.0, 0.0];
        let v1 = [10.0, 0.0, 0.0];
        let v2 = [0.0, 0.0, 10.0];
        let tri = TrianglePolygonRecord::from_vertices(v0, v1, v2).unwrap();
        assert!(tri.is_valid(1e-4));
        assert_eq!(tri.normal, [0.0, -1.0, 0.0]); // upward vs downward depends on winding
        assert_eq!(tri.d, 0.0);

        let bytes = tri.to_bytes();
        assert_eq!(bytes.len(), 88);
        let parsed = TrianglePolygonRecord::parse(&bytes).unwrap();
        assert_eq!(parsed, tri);
    }

    #[test]
    fn quad_from_road_strip_and_roundtrip() {
        let left0 = [-10.0, 0.0, 0.0];
        let right0 = [10.0, 0.0, 0.0];
        let left1 = [-10.0, 0.0, 50.0];
        let right1 = [10.0, 0.0, 50.0];

        let quad = QuadPolygonRecord::from_road_strip(left0, right0, left1, right1).unwrap();
        assert!(quad.is_valid(1e-4));
        assert_eq!(quad.normal, [0.0, 1.0, 0.0]); // points directly UP
        assert_eq!(quad.d, 0.0);

        let bytes = quad.to_bytes();
        assert_eq!(bytes.len(), 112);
        let parsed = QuadPolygonRecord::parse(&bytes).unwrap();
        assert_eq!(parsed, quad);
    }

    #[test]
    fn synthetic_road_strip_builds_and_reparses() {
        let left0 = [-10.0, 0.0, 0.0];
        let right0 = [10.0, 0.0, 0.0];
        let left1 = [-10.0, 0.0, 50.0];
        let right1 = [10.0, 0.0, 50.0];

        let record = StaticCollisionRecord::synthetic_road_strip(left0, right0, left1, right1).unwrap();
        assert_eq!(record.quads.len(), 1);
        assert_eq!(record.triangles.len(), 0);

        let base_offset = 0x1000;
        let data = record.build_collision_data(base_offset).unwrap();
        assert!(data.len() >= StaticCollisionRecord::SIZE);

        // Prepend padding to simulate COLI file
        let mut coli_bytes = vec![0u8; base_offset as usize];
        coli_bytes.extend_from_slice(&data);

        let parsed = StaticCollisionRecord::parse_from_coli(&coli_bytes, base_offset as usize).unwrap();
        assert_eq!(parsed.quads.len(), 1);
        assert_eq!(parsed.quads[0], record.quads[0]);
        assert_eq!(parsed.bounding_sphere, record.bounding_sphere);
        assert_eq!(parsed.grid_origin, record.grid_origin);
        assert_eq!(parsed.grid_step, record.grid_step);
    }

    #[test]
    fn rejects_short_and_degenerate_inputs() {
        assert!(TrianglePolygonRecord::parse(&[0u8; 87]).is_err());
        assert!(QuadPolygonRecord::parse(&[0u8; 111]).is_err());
        assert!(BoundingSphere::parse(&[0u8; 15]).is_err());

        // Collinear triangle
        let v0 = [0.0, 0.0, 0.0];
        let v1 = [1.0, 0.0, 0.0];
        let v2 = [2.0, 0.0, 0.0];
        assert!(TrianglePolygonRecord::from_vertices(v0, v1, v2).is_err());
    }

    #[test]
    fn nan_and_null_edge_cases_are_handled_safely() {
        let grid = SpatialGrid2D::new([0.0, 0.0], [10.0, 10.0], 10, 10, 1).unwrap();
        assert!(grid.cell_coords(f32::NAN, 0.0).is_none());
        assert!(grid.cell_coords(0.0, f32::NAN).is_none());

        let tri = TrianglePolygonRecord {
            d: f32::NAN,
            normal: [0.0, 1.0, 0.0],
            vertices: [[0.0; 3]; 3],
            paired_vectors: [[0.0; 3]; 3],
        };
        assert!(!tri.is_valid(1e-3));

        let quad = QuadPolygonRecord {
            d: 0.0,
            normal: [f32::NAN, 1.0, 0.0],
            vertices: [[0.0; 3]; 4],
            paired_vectors: [[0.0; 3]; 4],
        };
        assert!(!quad.is_valid(1e-3));

        let zero_record = vec![0u8; StaticCollisionRecord::SIZE];
        let parsed = StaticCollisionRecord::parse_from_coli(&zero_record, 0).unwrap();
        assert_eq!(parsed.triangles.len(), 0);
        assert_eq!(parsed.quads.len(), 0);
    }
}
