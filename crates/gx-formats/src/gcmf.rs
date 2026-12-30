//! Lossless parser and narrow synthetic writer for F-Zero GX GCMF model containers.
//!
//! GCMF (magic `GCMF`) is the GameCube model format container embedded within
//! stage GMA (`st##.gma`) archives. Every model payload in retail stage archives
//! is an in-file `GCMF` container.
//!
//! This module provides:
//! 1. Bounded, safe parsing of retail GCMF containers;
//! 2. Exact serialization;
//! 3. A narrow synthetic road-mesh constructor for M4 track authoring.
//!
//! **Correction (2026-09-22, Rung 3c):** retail bytes show a different layout
//! than [`GcmfModel`] assumes. Header `+0x18/+0x1a/+0x1c` are the texture,
//! opaque-submesh and translucent-submesh counts, and `+0x20` is the header
//! size (`0x40 + textures * 0x20`). The 0x20-byte records at `+0x40` are
//! texture configs, not submeshes. Each submesh is a 0x60-byte header
//! (`+0x1c` vertex attributes, `+0x28/+0x2c` display-list sizes, `+0x30`
//! origin) followed by its display lists. [`GcmfModel`] round-trips bytes but
//! its field names are unreliable, and [`GcmfModel::synthetic_road_strip`] was
//! never validated in game. Use [`strip_model_from_template`] for generated
//! geometry.

use crate::bin::Writer;
use crate::{Error, Result};

pub const GCMF_MAGIC: [u8; 4] = *b"GCMF";
pub const HEADER_SIZE: usize = 0x40;
pub const SUBMESH_DESCRIPTOR_SIZE: usize = 0x20;
pub const MATERIAL_RECORD_SIZE: usize = 0x40;
pub const MAX_SUBMESHES: usize = 256;
pub const MAX_MATERIALS: usize = 256;

/// GX primitive command opcode for triangle strips.
pub const GX_DRAW_TRIANGLE_STRIP: u8 = 0x98;

/// Bounding sphere definition enclosing model geometry.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BoundingSphere {
    pub center: [f32; 3],
    pub radius: f32,
}

impl BoundingSphere {
    pub fn from_points(points: &[[f32; 3]]) -> Self {
        if points.is_empty() {
            return Self {
                center: [0.0, 0.0, 0.0],
                radius: 0.0,
            };
        }
        let mut min = points[0];
        let mut max = points[0];
        for p in points.iter().skip(1) {
            for i in 0..3 {
                if p[i] < min[i] {
                    min[i] = p[i];
                }
                if p[i] > max[i] {
                    max[i] = p[i];
                }
            }
        }
        let center = [
            (min[0] + max[0]) * 0.5,
            (min[1] + max[1]) * 0.5,
            (min[2] + max[2]) * 0.5,
        ];
        let mut max_dist_sq: f32 = 0.0;
        for p in points {
            let dx = p[0] - center[0];
            let dy = p[1] - center[1];
            let dz = p[2] - center[2];
            let dist_sq = dx * dx + dy * dy + dz * dz;
            if dist_sq > max_dist_sq {
                max_dist_sq = dist_sq;
            }
        }
        Self {
            center,
            radius: max_dist_sq.sqrt(),
        }
    }
}

/// A submesh descriptor record within a GCMF model (32 bytes).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubmeshDescriptor {
    pub flags: u32,
    pub texture_index: u16,
    pub pad06: u16,
    pub dl_ptr: u32,
    pub unk0c: u32,
    pub dl_len: u32,
    pub material_ptr: u32,
    pub unk18: u32,
    pub unk1c: u32,
}

/// A material record within a GCMF material table (64 bytes).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Material {
    pub flags: u32,
    pub diffuse: [u8; 4],
    pub ambient: [u8; 4],
    pub specular: [u8; 4],
    pub raw_params: [u8; 48],
}

impl Default for Material {
    fn default() -> Self {
        Self {
            flags: 0,
            diffuse: [178, 178, 178, 255],
            ambient: [127, 127, 127, 255],
            specular: [255, 255, 255, 255],
            raw_params: [0u8; 48],
        }
    }
}

/// A parsed or constructed GCMF model container.
#[derive(Debug, Clone, PartialEq)]
pub struct GcmfModel {
    pub format_flags: u32,
    pub bounding_sphere: BoundingSphere,
    pub submeshes: Vec<SubmeshDescriptor>,
    pub materials: Vec<Material>,
    pub trans_material_count: u16,
    pub opaque_payload: Vec<u8>,
}

impl GcmfModel {
    /// Parse a GCMF model from a byte buffer.
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        if bytes.len() < HEADER_SIZE {
            return Err(Error::OutOfBounds {
                what: "gcmf.header",
                offset: 0,
                len: HEADER_SIZE,
                size: bytes.len(),
            });
        }
        if bytes[0..4] != GCMF_MAGIC {
            return Err(Error::Gcmf(format!(
                "invalid GCMF magic {:02x?}",
                &bytes[0..4]
            )));
        }

        let format_flags = be_u32(bytes, 4, "gcmf.format_flags")?;
        let center_x = be_f32(bytes, 8, "gcmf.center_x")?;
        let center_y = be_f32(bytes, 12, "gcmf.center_y")?;
        let center_z = be_f32(bytes, 16, "gcmf.center_z")?;
        let radius = be_f32(bytes, 20, "gcmf.radius")?;

        let submesh_count = be_u16(bytes, 24, "gcmf.submesh_count")? as usize;
        let material_count = be_u16(bytes, 26, "gcmf.material_count")? as usize;
        let trans_material_count = be_u16(bytes, 28, "gcmf.trans_material_count")?;

        let total_materials = material_count
            .checked_add(trans_material_count as usize)
            .ok_or_else(|| Error::Gcmf("material count overflow".into()))?;

        if submesh_count > MAX_SUBMESHES {
            return Err(Error::Gcmf(format!(
                "submesh count {submesh_count} exceeds safe limit {MAX_SUBMESHES}"
            )));
        }
        if total_materials > MAX_MATERIALS {
            return Err(Error::Gcmf(format!(
                "material count {total_materials} exceeds safe limit {MAX_MATERIALS}"
            )));
        }

        let material_offset = be_u32(bytes, 32, "gcmf.material_offset")? as usize;
        let min_material_offset = HEADER_SIZE
            .checked_add(
                submesh_count
                    .checked_mul(SUBMESH_DESCRIPTOR_SIZE)
                    .ok_or_else(|| Error::Gcmf("submesh table size overflow".into()))?,
            )
            .ok_or_else(|| Error::Gcmf("material offset calculation overflow".into()))?;

        if material_offset < min_material_offset {
            return Err(Error::Gcmf(format!(
                "material offset {material_offset:#x} precedes submesh table end {min_material_offset:#x}"
            )));
        }

        let material_table_len = total_materials
            .checked_mul(MATERIAL_RECORD_SIZE)
            .ok_or_else(|| Error::Gcmf("material table size overflow".into()))?;

        let payload_start = material_offset
            .checked_add(material_table_len)
            .ok_or_else(|| Error::Gcmf("payload start calculation overflow".into()))?;

        if payload_start > bytes.len() {
            return Err(Error::OutOfBounds {
                what: "gcmf.material_table",
                offset: material_offset,
                len: material_table_len,
                size: bytes.len(),
            });
        }

        // Parse submeshes
        let mut submeshes = Vec::new();
        submeshes
            .try_reserve(submesh_count)
            .map_err(|e| Error::Gcmf(format!("submesh allocation failed: {e}")))?;

        for i in 0..submesh_count {
            let at = HEADER_SIZE + i * SUBMESH_DESCRIPTOR_SIZE;
            submeshes.push(SubmeshDescriptor {
                flags: be_u32(bytes, at, "gcmf.submesh.flags")?,
                texture_index: be_u16(bytes, at + 4, "gcmf.submesh.texture_index")?,
                pad06: be_u16(bytes, at + 6, "gcmf.submesh.pad06")?,
                dl_ptr: be_u32(bytes, at + 8, "gcmf.submesh.dl_ptr")?,
                unk0c: be_u32(bytes, at + 12, "gcmf.submesh.unk0c")?,
                dl_len: be_u32(bytes, at + 16, "gcmf.submesh.dl_len")?,
                material_ptr: be_u32(bytes, at + 20, "gcmf.submesh.material_ptr")?,
                unk18: be_u32(bytes, at + 24, "gcmf.submesh.unk18")?,
                unk1c: be_u32(bytes, at + 28, "gcmf.submesh.unk1c")?,
            });
        }

        // Parse materials
        let mut materials = Vec::new();
        materials
            .try_reserve(total_materials)
            .map_err(|e| Error::Gcmf(format!("material allocation failed: {e}")))?;

        for i in 0..total_materials {
            let at = material_offset + i * MATERIAL_RECORD_SIZE;
            let flags = be_u32(bytes, at, "gcmf.material.flags")?;
            let mut diffuse = [0u8; 4];
            let mut ambient = [0u8; 4];
            let mut specular = [0u8; 4];
            let mut raw_params = [0u8; 48];

            diffuse.copy_from_slice(&bytes[at + 4..at + 8]);
            ambient.copy_from_slice(&bytes[at + 8..at + 12]);
            specular.copy_from_slice(&bytes[at + 12..at + 16]);
            raw_params.copy_from_slice(&bytes[at + 16..at + 64]);

            materials.push(Material {
                flags,
                diffuse,
                ambient,
                specular,
                raw_params,
            });
        }

        // Opaque payload
        let payload_len = bytes.len() - payload_start;
        let mut opaque_payload = Vec::new();
        opaque_payload
            .try_reserve(payload_len)
            .map_err(|e| Error::Gcmf(format!("payload allocation failed: {e}")))?;
        opaque_payload.extend_from_slice(&bytes[payload_start..]);

        Ok(Self {
            format_flags,
            bounding_sphere: BoundingSphere {
                center: [center_x, center_y, center_z],
                radius,
            },
            submeshes,
            materials,
            trans_material_count,
            opaque_payload,
        })
    }

    /// Serialize this GCMF model into its canonical binary layout.
    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        let mut writer = Writer::new();

        let submesh_table_len = self
            .submeshes
            .len()
            .checked_mul(SUBMESH_DESCRIPTOR_SIZE)
            .ok_or_else(|| Error::Gcmf("submesh table size overflow".into()))?;

        let unaligned_mat_off = HEADER_SIZE
            .checked_add(submesh_table_len)
            .ok_or_else(|| Error::Gcmf("material offset calculation overflow".into()))?;

        let material_offset = unaligned_mat_off
            .checked_next_multiple_of(16)
            .ok_or_else(|| Error::Gcmf("material alignment overflow".into()))?;

        let trans_count = self.trans_material_count as usize;
        if self.materials.len() < trans_count {
            return Err(Error::Gcmf(format!(
                "material count {} is less than trans_material_count {}",
                self.materials.len(),
                trans_count
            )));
        }
        let mat_count = self.materials.len() - trans_count;

        // 1. Header (0x40 bytes)
        writer.bytes(&GCMF_MAGIC);
        writer.u32(self.format_flags);
        writer.f32(self.bounding_sphere.center[0]);
        writer.f32(self.bounding_sphere.center[1]);
        writer.f32(self.bounding_sphere.center[2]);
        writer.f32(self.bounding_sphere.radius);

        writer.u16(u16::try_from(self.submeshes.len()).map_err(|_| {
            Error::Gcmf("submesh count does not fit u16".into())
        })?);
        writer.u16(u16::try_from(mat_count).map_err(|_| {
            Error::Gcmf("material count does not fit u16".into())
        })?);
        writer.u16(self.trans_material_count);
        writer.u16(0); // reserved

        writer.u32(u32::try_from(material_offset).map_err(|_| {
            Error::Gcmf("material offset does not fit u32".into())
        })?);
        writer.u32(0); // runtime display list pointer
        writer.u32(0xFFFF_FFFF);
        writer.u32(0xFFFF_FFFF);
        writer.bytes(&[0u8; 16]); // reserved padding

        // 2. Submesh descriptors
        for sub in &self.submeshes {
            writer.u32(sub.flags);
            writer.u16(sub.texture_index);
            writer.u16(sub.pad06);
            writer.u32(sub.dl_ptr);
            writer.u32(sub.unk0c);
            writer.u32(sub.dl_len);
            writer.u32(sub.material_ptr);
            writer.u32(sub.unk18);
            writer.u32(sub.unk1c);
        }

        // 3. Align to material offset
        while writer.pos() < material_offset {
            writer.u8(0);
        }

        // 4. Materials
        for mat in &self.materials {
            writer.u32(mat.flags);
            writer.bytes(&mat.diffuse);
            writer.bytes(&mat.ambient);
            writer.bytes(&mat.specular);
            writer.bytes(&mat.raw_params);
        }

        // 5. Payload
        writer.bytes(&self.opaque_payload);

        Ok(writer.into_inner())
    }

    /// Construct a narrow synthetic road segment GCMF model.
    ///
    /// Produces a single-submesh, color-only (`0x00200000`) road strip connecting
    /// cross-section (left0, right0) to (left1, right1).
    pub fn synthetic_road_strip(
        left0: [f32; 3],
        right0: [f32; 3],
        left1: [f32; 3],
        right1: [f32; 3],
    ) -> Result<Self> {
        let points = [left0, right0, left1, right1];
        let bounding_sphere = BoundingSphere::from_points(&points);

        // Compute upward normal from cross product of edges
        let e0 = [right0[0] - left0[0], right0[1] - left0[1], right0[2] - left0[2]];
        let e1 = [left1[0] - left0[0], left1[1] - left0[1], left1[2] - left0[2]];
        let nx = e0[1] * e1[2] - e0[2] * e1[1];
        let ny = e0[2] * e1[0] - e0[0] * e1[2];
        let nz = e0[0] * e1[1] - e0[1] * e1[0];
        let n_len = (nx * nx + ny * ny + nz * nz).sqrt();
        let normal = if n_len > 1e-6 {
            [nx / n_len, ny / n_len, nz / n_len]
        } else {
            [0.0, 1.0, 0.0]
        };

        // Build GX triangle strip display list:
        // Byte 0: 0x00 (NOP padding)
        // Byte 1: 0x98 (GX_DRAW_TRIANGLE_STRIP)
        // Bytes 2..3: 0x0004 (4 vertices)
        // 4 vertices of 40 bytes each: pos(3xf32), norm(3xf32), uv0(2xf32), uv1(2xf32)
        let mut dl = Writer::new();
        dl.u8(0);
        dl.u8(GX_DRAW_TRIANGLE_STRIP);
        dl.u16(4);

        let vertices = [
            (left0, [0.0f32, 0.0f32]),
            (right0, [1.0f32, 0.0f32]),
            (left1, [0.0f32, 1.0f32]),
            (right1, [1.0f32, 1.0f32]),
        ];

        for (pos, uv) in vertices {
            dl.f32(pos[0]);
            dl.f32(pos[1]);
            dl.f32(pos[2]);
            dl.f32(normal[0]);
            dl.f32(normal[1]);
            dl.f32(normal[2]);
            dl.f32(uv[0]);
            dl.f32(uv[1]);
            dl.f32(uv[0]);
            dl.f32(uv[1]);
        }

        // Align display list to 32 bytes
        dl.align(32)
            .map_err(|e| Error::Gcmf(format!("dl alignment failed: {e}")))?;
        let dl_bytes = dl.into_inner();
        let dl_len = dl_bytes.len() as u32;

        let submesh = SubmeshDescriptor {
            // Bit 10 (0x00200000) indicates color-only/untextured in fn_80071C04
            flags: 0x0020_0780,
            texture_index: 0,
            pad06: 0,
            dl_ptr: 0,
            unk0c: 0,
            dl_len,
            material_ptr: 0,
            unk18: 0,
            unk1c: 0,
        };

        let material = Material {
            flags: 0x0000_0001,
            diffuse: [180, 180, 180, 255],
            ambient: [120, 120, 120, 255],
            specular: [255, 255, 255, 255],
            raw_params: [0u8; 48],
        };

        Ok(Self {
            format_flags: 0,
            bounding_sphere,
            submeshes: vec![submesh],
            materials: vec![material],
            trans_material_count: 0,
            opaque_payload: dl_bytes,
        })
    }
}

/// Submesh vertex attributes of retail road surfaces: position, normal and
/// texture coordinate 0, each as f32 (32 bytes per vertex).
pub const ATTR_POS_NRM_TEX0: u32 = 0x2600;
/// Retail guardrail energy barriers: position, normal and texture
/// coordinates 0..2, each as f32 (48 bytes per vertex; `C01_GUARDRAIL01`).
pub const ATTR_POS_NRM_TEX012: u32 = 0xe600;
/// Retail pit surfaces (`C01_POWER_UP` submesh 2): position, normal, a u32
/// RGBA colour, texture coordinates 0 and 1 (44 bytes per vertex). The
/// writer takes the colour as the f32 with the same bits.
pub const ATTR_POS_NRM_CLR_TEX01: u32 = 0x6e00;
/// Retail two-layer surfaces (e.g. `C44_ROAD01` submesh 0, `C39_JUMP01`
/// submesh 1): position, normal, texture coordinates 0 and 1 (40 bytes).
pub const ATTR_POS_NRM_TEX01: u32 = 0x6600;
pub const SUBMESH_HEADER_SIZE: usize = 0x60;
/// One road vertex: position, normal, texture coordinate.
pub type StripVertex = [f32; 8];

/// f32 values per vertex for the attribute sets this writer supports.
pub fn vertex_floats(attributes: u32) -> Option<usize> {
    match attributes {
        ATTR_POS_NRM_TEX0 => Some(8),
        ATTR_POS_NRM_TEX012 => Some(12),
        ATTR_POS_NRM_TEX01 => Some(10),
        ATTR_POS_NRM_CLR_TEX01 => Some(11),
        _ => None,
    }
}

/// A model that draws nothing, in the retail header-only form (e.g.
/// `st13.gma` `C13_ROAD45`): the template's first 0x40 bytes with every
/// texture/submesh/matrix count zero and header size 0x40.
pub fn empty_model(template: &[u8]) -> Result<Vec<u8>> {
    if template.len() < HEADER_SIZE || template[0..4] != GCMF_MAGIC {
        return Err(Error::Gcmf("template is not a GCMF model".into()));
    }
    let mut model = template[..HEADER_SIZE].to_vec();
    model[0x18..0x20].fill(0);
    model[0x20..0x24].copy_from_slice(&(HEADER_SIZE as u32).to_be_bytes());
    Ok(model)
}

/// Byte range of each submesh (header plus both display lists) in a retail GCMF.
pub fn submesh_ranges(model: &[u8]) -> Result<Vec<std::ops::Range<usize>>> {
    if model.get(0..4) != Some(&GCMF_MAGIC[..]) {
        return Err(Error::Gcmf("template is not a GCMF model".into()));
    }
    let textures = be_u16(model, 0x18, "gcmf.textures")? as usize;
    let submeshes = be_u16(model, 0x1a, "gcmf.opaque")? as usize + be_u16(model, 0x1c, "gcmf.translucent")? as usize;
    let header = be_u32(model, 0x20, "gcmf.header_size")? as usize;
    let min_header = HEADER_SIZE + textures * 0x20;
    if header < min_header || header > model.len() {
        return Err(Error::Gcmf(format!("header size {header:#x} does not match {textures} texture configs")));
    }
    let mut ranges = Vec::new();
    let mut at = header;
    for _ in 0..submeshes {
        let d0 = be_u32(model, at + 0x28, "gcmf.submesh.dl0")? as usize;
        let d1 = be_u32(model, at + 0x2c, "gcmf.submesh.dl1")? as usize;
        let end = at
            .checked_add(SUBMESH_HEADER_SIZE)
            .and_then(|v| v.checked_add(d0))
            .and_then(|v| v.checked_add(d1))
            .filter(|&end| end <= model.len())
            .ok_or_else(|| Error::Gcmf(format!("submesh at {at:#x} exceeds the model")))?;
        ranges.push(at..end);
        at = end;
    }
    Ok(ranges)
}

/// Build a one-submesh GCMF from a retail `template`. The result keeps the
/// template's header and texture configs and copies the header of submesh
/// `submesh`, whose attributes must have `N` floats per vertex
/// ([`vertex_floats`]). Its geometry is
/// replaced by `strips`: GX triangle strips in the template's display-list
/// form (a leading NOP, back-to-back `0x98` primitives, zero padding to 32
/// bytes). The bounding sphere and submesh origin enclose the new vertices.
pub fn strip_model_from_template<const N: usize>(
    template: &[u8],
    submesh: usize,
    strips: &[Vec<[f32; N]>],
) -> Result<Vec<u8>> {
    strip_model_with_unlit(template, submesh, strips, &[])
}

/// Submesh flag bit 0: drawn unlit. main.rel `fn_80075908` sends such
/// submeshes down `fn_80077488` (the TEV takes a register colour instead of
/// the lit channel); retail Long Pipe draws its pipe interiors this way
/// (`C13_ROAD09`/`10`/`13` submesh 0: flags 1, material and ambient white).
pub const SUBMESH_UNLIT: u32 = 1;
/// Submesh flag bit 1 (`0x002`): disable backface culling (`GX_CULL_NONE`),
/// proven from `avdisp_mat.c` (`fn_80075908`). Avoids duplicating triangle
/// strips just to render both sides.
pub const SUBMESH_DOUBLE_SIDED: u32 = 2;

/// `model` with every submesh drawn unlit ([`SUBMESH_UNLIT`] set; the
/// material colours are kept), same length.
pub fn with_unlit_submeshes(model: &[u8]) -> Result<Vec<u8>> {
    let mut out = model.to_vec();
    for range in submesh_ranges(model)? {
        let flags = be_u32(model, range.start, "gcmf.submesh.flags")? | SUBMESH_UNLIT;
        out[range.start..range.start + 4].copy_from_slice(&flags.to_be_bytes());
    }
    Ok(out)
}

/// [`strip_model_from_template`] plus `unlit` strips in a second submesh:
/// the same template submesh header with [`SUBMESH_UNLIT`] set and white
/// material and ambient colours. Without unlit strips the output equals
/// [`strip_model_from_template`]; empty `lit` strips leave only the unlit
/// submesh.
pub fn strip_model_with_unlit<const N: usize>(
    template: &[u8],
    submesh: usize,
    lit: &[Vec<[f32; N]>],
    unlit: &[Vec<[f32; N]>],
) -> Result<Vec<u8>> {
    let ranges = submesh_ranges(template)?;
    let range = ranges
        .get(submesh)
        .ok_or_else(|| Error::Gcmf(format!("template has no submesh {submesh}")))?;
    let attributes = be_u32(template, range.start + 0x1c, "gcmf.submesh.attributes")?;
    if vertex_floats(attributes) != Some(N) {
        return Err(Error::Gcmf(format!(
            "template submesh attributes {attributes:#x} do not take {N}-float vertices"
        )));
    }
    let parts: Vec<(&[Vec<[f32; N]>], bool)> = [(lit, false), (unlit, true)].into_iter().filter(|(strips, _)| !strips.is_empty()).collect();
    let points: Vec<[f32; 3]> = parts.iter().flat_map(|(strips, _)| strips.iter().flatten()).map(|v| [v[0], v[1], v[2]]).collect();
    let all = || parts.iter().flat_map(|(strips, _)| strips.iter());
    if points.is_empty() || all().any(|strip| strip.len() < 3 || strip.len() > usize::from(u16::MAX)) {
        return Err(Error::Gcmf("every strip needs 3..=65535 vertices".into()));
    }
    if all().flatten().flatten().any(|value| !value.is_finite()) {
        return Err(Error::Gcmf("strip vertices must be finite".into()));
    }
    let sphere = BoundingSphere::from_points(&points);

    let header = be_u32(template, 0x20, "gcmf.header_size")? as usize;
    let mut out = Writer::new();
    out.bytes(&template[..header]);
    for (strips, unlit) in &parts {
        let mut dl = Writer::new();
        dl.u8(0);
        for strip in strips.iter() {
            dl.u8(GX_DRAW_TRIANGLE_STRIP);
            dl.u16(strip.len() as u16);
            for vertex in strip {
                for value in vertex {
                    dl.f32(*value);
                }
            }
        }
        dl.align(32).map_err(|e| Error::Gcmf(format!("display list alignment failed: {e}")))?;
        let dl = dl.into_inner();
        let origin = if parts.len() == 1 {
            sphere.center
        } else {
            BoundingSphere::from_points(&strips.iter().flatten().map(|v| [v[0], v[1], v[2]]).collect::<Vec<_>>()).center
        };
        let mut sub = template[range.start..range.start + SUBMESH_HEADER_SIZE].to_vec();
        if *unlit {
            let flags = be_u32(&sub, 0, "gcmf.submesh.flags")? | SUBMESH_UNLIT;
            sub[0..4].copy_from_slice(&flags.to_be_bytes());
            sub[4..12].fill(0xff);
        }
        sub[0x13] = 1; // display list 0 only
        sub[0x28..0x2c].copy_from_slice(&u32::try_from(dl.len()).map_err(|_| Error::Gcmf("display list too large".into()))?.to_be_bytes());
        sub[0x2c..0x30].copy_from_slice(&0u32.to_be_bytes());
        for (index, value) in origin.iter().enumerate() {
            sub[0x30 + 4 * index..0x34 + 4 * index].copy_from_slice(&value.to_be_bytes());
        }
        out.bytes(&sub);
        out.bytes(&dl);
    }
    let mut bytes = out.into_inner();
    for (index, value) in sphere.center.iter().chain([&sphere.radius]).enumerate() {
        bytes[8 + 4 * index..12 + 4 * index].copy_from_slice(&value.to_be_bytes());
    }
    bytes[0x1a..0x1c].copy_from_slice(&(parts.len() as u16).to_be_bytes());
    bytes[0x1c..0x1e].copy_from_slice(&0u16.to_be_bytes());
    submesh_ranges(&bytes)?;
    Ok(bytes)
}

/// One retail submesh's material: its header and, in slot order, the texture
/// configs it samples (header `+0x12` count, config indices at `+0x16`,
/// `+0x18`, `+0x1a`, -1 unused; each config holds its TPL texture index at
/// `+0x04` and its own index at `+0x0e`, as in every retail stage model).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceMaterial {
    pub header: [u8; SUBMESH_HEADER_SIZE],
    pub configs: Vec<[u8; 0x20]>,
}

impl SourceMaterial {
    /// Submesh `submesh` of retail model `model`; the header's config
    /// indices are renumbered to 0..configs.len().
    pub fn from_model(model: &[u8], submesh: usize) -> Result<Self> {
        let range = submesh_ranges(model)?
            .into_iter()
            .nth(submesh)
            .ok_or_else(|| Error::Gcmf(format!("model has no submesh {submesh}")))?;
        let textures = be_u16(model, 0x18, "gcmf.textures")? as usize;
        let mut header = [0u8; SUBMESH_HEADER_SIZE];
        header.copy_from_slice(&model[range.start..range.start + SUBMESH_HEADER_SIZE]);
        let mut configs = Vec::new();
        for slot in 0..3 {
            let at = 0x16 + 2 * slot;
            let index = u16::from_be_bytes([header[at], header[at + 1]]);
            if index == u16::MAX {
                continue;
            }
            let index = usize::from(index);
            if index >= textures {
                return Err(Error::Gcmf(format!("submesh {submesh} samples missing texture config {index}")));
            }
            let start = HEADER_SIZE + 0x20 * index;
            let mut config = [0u8; 0x20];
            config.copy_from_slice(&model[start..start + 0x20]);
            header[at..at + 2].copy_from_slice(&(configs.len() as u16).to_be_bytes());
            configs.push(config);
        }
        if configs.len() != usize::from(header[0x12]) {
            return Err(Error::Gcmf(format!("submesh {submesh} texture count does not match its config indices")));
        }
        Ok(Self { header, configs })
    }

    /// TPL texture index of each config.
    pub fn textures(&self) -> Vec<u16> {
        self.configs.iter().map(|c| u16::from_be_bytes([c[4], c[5]])).collect()
    }

    /// The same material sampling TPL textures `textures` (one per config).
    pub fn with_textures(&self, textures: &[u16]) -> Result<Self> {
        if textures.len() != self.configs.len() {
            return Err(Error::Gcmf("one TPL index per texture config is required".into()));
        }
        let mut out = self.clone();
        for (config, texture) in out.configs.iter_mut().zip(textures) {
            config[4..6].copy_from_slice(&texture.to_be_bytes());
        }
        Ok(out)
    }

    /// Return a copy of this material with `bits` ORed into submesh flags (`+0x00`).
    pub fn with_flag_bits(&self, bits: u32) -> Self {
        let mut out = self.clone();
        let flags = u32::from_be_bytes([out.header[0], out.header[1], out.header[2], out.header[3]]) | bits;
        out.header[0..4].copy_from_slice(&flags.to_be_bytes());
        out
    }

    fn attributes(&self) -> u32 {
        u32::from_be_bytes([self.header[0x1c], self.header[0x1d], self.header[0x1e], self.header[0x1f]])
    }
}

/// One submesh of a [`material_model`]: a material, its triangle strips
/// (vertices in the material's attribute form, [`vertex_floats`] each) and
/// whether to draw it unlit ([`SUBMESH_UNLIT`], material colours kept).
#[derive(Debug, Clone, PartialEq)]
pub struct MaterialPart {
    pub material: SourceMaterial,
    pub strips: Vec<Vec<Vec<f32>>>,
    pub unlit: bool,
}

/// Build an opaque GCMF from `template`'s 0x40-byte header and one submesh
/// per part with strips; the parts' texture configs are concatenated and
/// renumbered (`+0x0e` and the submesh indices). Parts without strips are
/// left out; at least one part must have strips.
pub fn material_model(template: &[u8], parts: &[MaterialPart]) -> Result<Vec<u8>> {
    if template.len() < HEADER_SIZE || template[0..4] != GCMF_MAGIC {
        return Err(Error::Gcmf("template is not a GCMF model".into()));
    }
    let parts: Vec<&MaterialPart> = parts.iter().filter(|p| !p.strips.is_empty()).collect();
    if parts.is_empty() {
        return Err(Error::Gcmf("a material model needs at least one strip".into()));
    }
    let mut points = Vec::new();
    for part in &parts {
        let floats = vertex_floats(part.material.attributes()).ok_or_else(|| {
            Error::Gcmf(format!("material attributes {:#x} are not supported", part.material.attributes()))
        })?;
        for strip in &part.strips {
            if strip.len() < 3 || strip.len() > usize::from(u16::MAX) {
                return Err(Error::Gcmf("every strip needs 3..=65535 vertices".into()));
            }
            for vertex in strip {
                if vertex.len() != floats || vertex.iter().any(|v| !v.is_finite()) {
                    return Err(Error::Gcmf(format!("vertices must be {floats} finite floats")));
                }
                points.push([vertex[0], vertex[1], vertex[2]]);
            }
        }
    }
    let configs: usize = parts.iter().map(|p| p.material.configs.len()).sum();
    if configs > MAX_MATERIALS || parts.len() > MAX_SUBMESHES {
        return Err(Error::Gcmf("too many texture configs or submeshes".into()));
    }
    let sphere = BoundingSphere::from_points(&points);
    let mut out = Writer::new();
    out.bytes(&template[..HEADER_SIZE]);
    let mut first = Vec::new();
    let mut index = 0u16;
    for part in &parts {
        first.push(index);
        for config in &part.material.configs {
            let mut config = *config;
            config[0x0e..0x10].copy_from_slice(&index.to_be_bytes());
            out.bytes(&config);
            index += 1;
        }
    }
    for (part, first) in parts.iter().zip(first) {
        let mut dl = Writer::new();
        dl.u8(0);
        for strip in &part.strips {
            dl.u8(GX_DRAW_TRIANGLE_STRIP);
            dl.u16(strip.len() as u16);
            for value in strip.iter().flatten() {
                dl.f32(*value);
            }
        }
        dl.align(32).map_err(|e| Error::Gcmf(format!("display list alignment failed: {e}")))?;
        let dl = dl.into_inner();
        let mut sub = part.material.header;
        for slot in 0..3 {
            let at = 0x16 + 2 * slot;
            let index = u16::from_be_bytes([sub[at], sub[at + 1]]);
            if index != u16::MAX {
                sub[at..at + 2].copy_from_slice(&(index + first).to_be_bytes());
            }
        }
        if part.unlit {
            let flags = u32::from_be_bytes([sub[0], sub[1], sub[2], sub[3]]) | SUBMESH_UNLIT;
            sub[0..4].copy_from_slice(&flags.to_be_bytes());
        }
        sub[0x13] = 1; // display list 0 only
        sub[0x28..0x2c].copy_from_slice(&u32::try_from(dl.len()).map_err(|_| Error::Gcmf("display list too large".into()))?.to_be_bytes());
        sub[0x2c..0x30].copy_from_slice(&0u32.to_be_bytes());
        let local: Vec<[f32; 3]> = part.strips.iter().flatten().map(|v| [v[0], v[1], v[2]]).collect();
        for (index, value) in BoundingSphere::from_points(&local).center.iter().enumerate() {
            sub[0x30 + 4 * index..0x34 + 4 * index].copy_from_slice(&value.to_be_bytes());
        }
        out.bytes(&sub);
        out.bytes(&dl);
    }
    let mut bytes = out.into_inner();
    for (index, value) in sphere.center.iter().chain([&sphere.radius]).enumerate() {
        bytes[8 + 4 * index..12 + 4 * index].copy_from_slice(&value.to_be_bytes());
    }
    bytes[0x18..0x1a].copy_from_slice(&(configs as u16).to_be_bytes());
    bytes[0x1a..0x1c].copy_from_slice(&(parts.len() as u16).to_be_bytes());
    bytes[0x1c..0x1e].copy_from_slice(&0u16.to_be_bytes());
    bytes[0x20..0x24].copy_from_slice(&((HEADER_SIZE + 0x20 * configs) as u32).to_be_bytes());
    submesh_ranges(&bytes)?;
    Ok(bytes)
}

/// A copy of `model` whose texture config `k` samples TPL texture
/// `textures[k]` (`+0x04`), one per config; every other byte is kept.
pub fn retexture_configs(model: &[u8], textures: &[u16]) -> Result<Vec<u8>> {
    submesh_ranges(model)?;
    let count = usize::from(be_u16(model, 0x18, "gcmf.textures")?);
    if textures.len() != count {
        return Err(Error::Gcmf(format!("{} TPL indices for {count} texture configs", textures.len())));
    }
    let mut out = model.to_vec();
    for (k, texture) in textures.iter().enumerate() {
        let at = HEADER_SIZE + 0x20 * k + 4;
        out[at..at + 2].copy_from_slice(&texture.to_be_bytes());
    }
    Ok(out)
}

/// TPL texture index of each texture config of `model`.
pub fn config_textures(model: &[u8]) -> Result<Vec<u16>> {
    submesh_ranges(model)?;
    let count = usize::from(be_u16(model, 0x18, "gcmf.textures")?);
    (0..count).map(|k| be_u16(model, HEADER_SIZE + 0x20 * k + 4, "gcmf.config.texture")).collect()
}

/// `carrier` with every submesh of `model` added, so one model (one COLI
/// object) draws both: texture configs concatenated (`model`'s renumbered
/// at `+0x0e` and in its submesh headers' config slots `+0x16/+0x18/+0x1a`),
/// submeshes in draw order carrier opaque, `model` opaque, carrier
/// translucent, `model` translucent (header counts `+0x1a/+0x1c`), and the
/// bounding sphere enclosing both. The carrier's header is kept otherwise.
/// Both must keep their vertices in the same form (the header's flags): the
/// game reads that once for the whole model.
pub fn append_model(carrier: &[u8], model: &[u8]) -> Result<Vec<u8>> {
    let form = |m: &[u8]| be_u32(m, 4, "gcmf.flags");
    if form(carrier)? != form(model)? {
        return Err(Error::Gcmf("the two models keep their vertices in different forms".into()));
    }
    let (carrier_ranges, model_ranges) = (submesh_ranges(carrier)?, submesh_ranges(model)?);
    let points: Vec<[f32; 3]> = vertex_positions(carrier)?.into_iter().chain(vertex_positions(model)?).collect();
    let counts = |m: &[u8]| -> Result<(usize, usize, usize)> {
        Ok((
            usize::from(be_u16(m, 0x18, "gcmf.textures")?),
            usize::from(be_u16(m, 0x1a, "gcmf.opaque")?),
            usize::from(be_u16(m, 0x1c, "gcmf.translucent")?),
        ))
    };
    let ((ct, co, cl), (mt, mo, ml)) = (counts(carrier)?, counts(model)?);
    let (textures, opaque, translucent) = (ct + mt, co + mo, cl + ml);
    if textures > MAX_MATERIALS || opaque + translucent > MAX_SUBMESHES {
        return Err(Error::Gcmf(format!("the merged model would have {textures} texture configs and {} submeshes", opaque + translucent)));
    }
    let mut out = Writer::new();
    out.bytes(&carrier[..HEADER_SIZE]);
    out.bytes(&carrier[HEADER_SIZE..HEADER_SIZE + 0x20 * ct]);
    for k in 0..mt {
        let mut config = [0u8; 0x20];
        config.copy_from_slice(&model[HEADER_SIZE + 0x20 * k..HEADER_SIZE + 0x20 * (k + 1)]);
        config[0x0e..0x10].copy_from_slice(&((ct + k) as u16).to_be_bytes());
        out.bytes(&config);
    }
    let shifted = |range: &std::ops::Range<usize>| -> Vec<u8> {
        let mut sub = model[range.clone()].to_vec();
        for slot in 0..3 {
            let at = 0x16 + 2 * slot;
            let index = u16::from_be_bytes([sub[at], sub[at + 1]]);
            if index != u16::MAX {
                sub[at..at + 2].copy_from_slice(&(index + ct as u16).to_be_bytes());
            }
        }
        sub
    };
    for range in &carrier_ranges[..co] {
        out.bytes(&carrier[range.clone()]);
    }
    for range in &model_ranges[..mo] {
        out.bytes(&shifted(range));
    }
    for range in &carrier_ranges[co..] {
        out.bytes(&carrier[range.clone()]);
    }
    for range in &model_ranges[mo..] {
        out.bytes(&shifted(range));
    }
    let mut bytes = out.into_inner();
    let sphere = BoundingSphere::from_points(&points);
    for (index, value) in sphere.center.iter().chain([&sphere.radius]).enumerate() {
        bytes[8 + 4 * index..12 + 4 * index].copy_from_slice(&value.to_be_bytes());
    }
    bytes[0x18..0x1a].copy_from_slice(&(textures as u16).to_be_bytes());
    bytes[0x1a..0x1c].copy_from_slice(&(opaque as u16).to_be_bytes());
    bytes[0x1c..0x1e].copy_from_slice(&(translucent as u16).to_be_bytes());
    bytes[0x20..0x24].copy_from_slice(&((HEADER_SIZE + 0x20 * textures) as u32).to_be_bytes());
    submesh_ranges(&bytes)?;
    Ok(bytes)
}

/// A copy of `model` whose submesh `submesh` samples TPL texture `texture`
/// in texture slot `slot` (slot 0 is the base colour): the texture config
/// that slot names has its TPL index (`+0x04`) replaced. Every other byte,
/// including the config's wrap flags, is kept. Submeshes that share the
/// config change with it.
pub fn retexture_submesh(model: &[u8], submesh: usize, slot: usize, texture: u16) -> Result<Vec<u8>> {
    let range = submesh_ranges(model)?
        .into_iter()
        .nth(submesh)
        .ok_or_else(|| Error::Gcmf(format!("model has no submesh {submesh}")))?;
    if slot >= 3 {
        return Err(Error::Gcmf(format!("texture slot {slot} is out of range (0..3)")));
    }
    let textures = be_u16(model, 0x18, "gcmf.textures")? as usize;
    let index = usize::from(be_u16(model, range.start + 0x16 + 2 * slot, "gcmf.submesh.config")?);
    if index == usize::from(u16::MAX) || index >= textures {
        return Err(Error::Gcmf(format!("submesh {submesh} has no texture in slot {slot}")));
    }
    let at = HEADER_SIZE + 0x20 * index + 4;
    let mut out = model.to_vec();
    out.get_mut(at..at + 2)
        .ok_or_else(|| Error::Gcmf("texture config is outside the model".into()))?
        .copy_from_slice(&texture.to_be_bytes());
    Ok(out)
}

/// [`decode_strips`] over both of the submesh's display lists (the second
/// holds the faces culled the other way; retail road surfaces are often
/// there alone).
pub fn decode_all_strips(model: &[u8], submesh: usize) -> Result<Vec<Vec<Vec<f32>>>> {
    let range = submesh_ranges(model)?
        .into_iter()
        .nth(submesh)
        .ok_or_else(|| Error::Gcmf(format!("model has no submesh {submesh}")))?;
    let attributes = be_u32(model, range.start + 0x1c, "gcmf.submesh.attributes")?;
    let floats = vertex_floats(attributes).ok_or_else(|| Error::Gcmf(format!("attributes {attributes:#x} are not supported")))?;
    let len0 = be_u32(model, range.start + 0x28, "gcmf.submesh.dl0")? as usize;
    let len1 = be_u32(model, range.start + 0x2c, "gcmf.submesh.dl1")? as usize;
    let list = model
        .get(range.start + SUBMESH_HEADER_SIZE..range.start + SUBMESH_HEADER_SIZE + len0 + len1)
        .ok_or_else(|| Error::Gcmf("display list is outside the model".into()))?;
    let mut strips = Vec::new();
    for list in [&list[..len0], &list[len0..]] {
        let mut at = 0;
        while at < list.len() {
            match list[at] {
                0 => at += 1,
                GX_DRAW_TRIANGLE_STRIP => {
                    let count = usize::from(be_u16(list, at + 1, "gcmf.strip.count")?);
                    at += 3;
                    let bytes = list.get(at..at + 4 * floats * count).ok_or_else(|| Error::Gcmf("strip is cut short".into()))?;
                    strips.push(bytes.chunks_exact(4 * floats).map(|v| v.as_chunks::<4>().0.iter().map(|f| f32::from_be_bytes(*f)).collect()).collect());
                    at += 4 * floats * count;
                }
                command => return Err(Error::Gcmf(format!("unsupported display list command {command:#x}"))),
            }
        }
    }
    Ok(strips)
}

/// Read back the triangle strips of submesh `submesh` of a model written in
/// one of the supported vertex forms ([`vertex_floats`]), display list 0
/// only, every vertex as its floats. The inverse of the strip writers, used
/// to verify what they wrote.
pub fn decode_strips(model: &[u8], submesh: usize) -> Result<Vec<Vec<Vec<f32>>>> {
    let range = submesh_ranges(model)?
        .into_iter()
        .nth(submesh)
        .ok_or_else(|| Error::Gcmf(format!("model has no submesh {submesh}")))?;
    let attributes = be_u32(model, range.start + 0x1c, "gcmf.submesh.attributes")?;
    let floats = vertex_floats(attributes).ok_or_else(|| Error::Gcmf(format!("attributes {attributes:#x} are not supported")))?;
    let len0 = be_u32(model, range.start + 0x28, "gcmf.submesh.dl0")? as usize;
    let list = model
        .get(range.start + SUBMESH_HEADER_SIZE..range.start + SUBMESH_HEADER_SIZE + len0)
        .ok_or_else(|| Error::Gcmf("display list is outside the model".into()))?;
    let mut strips = Vec::new();
    let mut at = 0;
    while at < list.len() {
        match list[at] {
            0 => at += 1,
            GX_DRAW_TRIANGLE_STRIP => {
                let count = usize::from(be_u16(list, at + 1, "gcmf.strip.count")?);
                at += 3;
                let mut strip = Vec::new();
                for _ in 0..count {
                    let mut vertex = Vec::with_capacity(floats);
                    for _ in 0..floats {
                        let bytes = list.get(at..at + 4).ok_or_else(|| Error::Gcmf("strip is cut short".into()))?;
                        vertex.push(f32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]));
                        at += 4;
                    }
                    strip.push(vertex);
                }
                strips.push(strip);
            }
            command => return Err(Error::Gcmf(format!("unsupported display list command {command:#x}"))),
        }
    }
    Ok(strips)
}

fn be_u16(bytes: &[u8], offset: usize, what: &'static str) -> Result<u16> {
    let end = offset
        .checked_add(2)
        .ok_or_else(|| Error::Gcmf(format!("{what} offset overflow")))?;
    let slice = bytes.get(offset..end).ok_or(Error::OutOfBounds {
        what,
        offset,
        len: 2,
        size: bytes.len(),
    })?;
    Ok(u16::from_be_bytes(slice.try_into().unwrap()))
}

fn be_u32(bytes: &[u8], offset: usize, what: &'static str) -> Result<u32> {
    let end = offset
        .checked_add(4)
        .ok_or_else(|| Error::Gcmf(format!("{what} offset overflow")))?;
    let slice = bytes.get(offset..end).ok_or(Error::OutOfBounds {
        what,
        offset,
        len: 4,
        size: bytes.len(),
    })?;
    Ok(u32::from_be_bytes(slice.try_into().unwrap()))
}

fn be_f32(bytes: &[u8], offset: usize, what: &'static str) -> Result<f32> {
    let bits = be_u32(bytes, offset, what)?;
    Ok(f32::from_bits(bits))
}

/// GX vertex attribute bits of a submesh header `+0x1c`, in the order the
/// attributes follow each other inside a vertex.
/// 1-byte position/normal matrix index prefix (present on skinned `flags & 4` models).
pub const ATTR_PNMTXIDX: u32 = 0x0001;
pub const ATTR_POSITION: u32 = 0x200;
pub const ATTR_NORMAL: u32 = 0x400;
/// Normal, binormal and tangent (three f32 vectors, 36 bytes).
pub const ATTR_NBT: u32 = 0x0200_0000;
pub const ATTR_COLOR0: u32 = 0x800;
pub const ATTR_COLOR1: u32 = 0x1000;
pub const ATTR_TEX0: u32 = 0x2000;
pub const ATTR_TEX1: u32 = 0x4000;
pub const ATTR_TEX2: u32 = 0x8000;

const GX_DRAW_TRIANGLE_STRIP_16: u8 = 0x99;
const GX_DRAW_TRIANGLES: u8 = 0x90;
const GX_DRAW_TRIANGLES_16: u8 = 0x91;
const QUANT_SCALE: f32 = 1.0 / 8192.0;

/// Where one direct (inline, f32) vertex keeps its position and direction
/// vectors. Every retail stage display list with model header flags 0
/// parses exactly with these strides (all 37 stages; the 3 models with
/// flag 1 and the one with flag 8 use other vertex forms and are refused).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VertexLayout {
    pub stride: usize,
    /// Direction vectors after the position: 1 (normal), 3 (normal,
    /// binormal, tangent) or 0.
    pub directions: usize,
}

/// The vertex layout of `attributes` (position required, only the bits
/// above), or `None`.
pub fn vertex_layout(attributes: u32) -> Option<VertexLayout> {
    const KNOWN: u32 = ATTR_POSITION | ATTR_NORMAL | ATTR_NBT | ATTR_COLOR0 | ATTR_COLOR1 | ATTR_TEX0 | ATTR_TEX1 | ATTR_TEX2;
    if attributes & ATTR_POSITION == 0 || attributes & !KNOWN != 0 || attributes & ATTR_NORMAL != 0 && attributes & ATTR_NBT != 0 {
        return None;
    }
    let directions = if attributes & ATTR_NBT != 0 { 3 } else { usize::from(attributes & ATTR_NORMAL != 0) };
    let colors = [ATTR_COLOR0, ATTR_COLOR1].iter().filter(|&&bit| attributes & bit != 0).count();
    let textures = [ATTR_TEX0, ATTR_TEX1, ATTR_TEX2].iter().filter(|&&bit| attributes & bit != 0).count();
    Some(VertexLayout { stride: 12 + 12 * directions + 4 * colors + 8 * textures, directions })
}

/// Byte offset of every vertex of every submesh (both display lists) of a
/// retail-layout GCMF, with its layout. Errors on a model that is not in the
/// direct-f32 form or whose display lists do not parse exactly.
fn vertex_offsets(model: &[u8]) -> Result<Vec<(usize, VertexLayout)>> {
    Ok(vertex_strips(model)?.into_iter().flat_map(|(strip, layout)| strip.step_by(layout.stride).map(move |at| (at, layout))).collect())
}

/// [`vertex_offsets`], as the bytes of each strip's vertices.
fn vertex_strips(model: &[u8]) -> Result<Vec<(std::ops::Range<usize>, VertexLayout)>> {
    let flags = be_u32(model, 4, "gcmf.flags")?;
    let ranges = submesh_ranges(model)?;
    if flags != 0 && !ranges.is_empty() {
        return Err(Error::Gcmf(format!("model flags {flags:#x} (quantized or skinned vertices) are not supported")));
    }
    let mut out = Vec::new();
    for range in ranges {
        let attributes = be_u32(model, range.start + 0x1c, "gcmf.submesh.attributes")?;
        let layout = vertex_layout(attributes).ok_or_else(|| Error::Gcmf(format!("attributes {attributes:#x} are not supported")))?;
        let mut list_start = range.start + SUBMESH_HEADER_SIZE;
        for field in [0x28, 0x2c] {
            let len = be_u32(model, range.start + field, "gcmf.submesh.dl")? as usize;
            let list_end = list_start + len; // within `range` (submesh_ranges checked)
            let mut at = list_start;
            while at < list_end {
                match model[at] {
                    0 => at += 1,
                    GX_DRAW_TRIANGLE_STRIP => {
                        let count = usize::from(be_u16(model, at + 1, "gcmf.strip.count")?);
                        at += 3;
                        let end = count
                            .checked_mul(layout.stride)
                            .and_then(|size| size.checked_add(at))
                            .filter(|&end| end <= list_end)
                            .ok_or_else(|| Error::Gcmf("strip runs past its display list".into()))?;
                        out.push((at..end, layout));
                        at = end;
                    }
                    command => return Err(Error::Gcmf(format!("unsupported display list command {command:#x}"))),
                }
            }
            list_start = list_end;
        }
    }
    Ok(out)
}

fn vec3_at(bytes: &[u8], at: usize) -> [f32; 3] {
    std::array::from_fn(|k| f32::from_be_bytes(bytes[at + 4 * k..at + 4 * k + 4].try_into().unwrap()))
}

fn put_vec3(bytes: &mut [u8], at: usize, value: [f32; 3]) {
    for (k, v) in value.iter().enumerate() {
        bytes[at + 4 * k..at + 4 * k + 4].copy_from_slice(&v.to_be_bytes());
    }
}

fn i16_be(bytes: &[u8], at: usize) -> i16 {
    i16::from_be_bytes([bytes[at], bytes[at + 1]])
}

/// Decoded vertex stride & field offsets for either f32 (VTXFMT0) or 16-bit quantized (VTXFMT1),
/// with optional 1-byte `ATTR_PNMTXIDX` prefix for skinned models (`flags & 4`).
#[derive(Debug, Clone, Copy)]
struct DecodedVertexSpec {
    stride: usize,
    pos_off: usize,
    tex0_off: Option<usize>,
    /// The first of its directions: the normal.
    normal_off: Option<usize>,
    /// Whether it has the two others too.
    tangents: bool,
    color0_off: Option<usize>,
    /// Which of the three texture coordinates it has, one after another.
    coordinates: [bool; 3],
    quantized: bool,
}

fn decoded_vertex_spec(attributes: u32, quantized: bool) -> Option<DecodedVertexSpec> {
    const KNOWN: u32 = ATTR_PNMTXIDX | ATTR_POSITION | ATTR_NORMAL | ATTR_NBT | ATTR_COLOR0 | ATTR_COLOR1 | ATTR_TEX0 | ATTR_TEX1 | ATTR_TEX2;
    if attributes & ATTR_POSITION == 0 || attributes & !KNOWN != 0 || (attributes & ATTR_NORMAL != 0 && attributes & ATTR_NBT != 0) {
        return None;
    }
    let prefix = usize::from(attributes & ATTR_PNMTXIDX != 0);
    let directions = if attributes & ATTR_NBT != 0 { 3 } else { usize::from(attributes & ATTR_NORMAL != 0) };
    let colors = [ATTR_COLOR0, ATTR_COLOR1].iter().filter(|&&bit| attributes & bit != 0).count();
    let textures = [ATTR_TEX0, ATTR_TEX1, ATTR_TEX2].iter().filter(|&&bit| attributes & bit != 0).count();
    let (pos_bytes, dir_bytes, uv_bytes) = if quantized { (6, 6, 4) } else { (12, 12, 8) };
    let tex0_off = (attributes & ATTR_TEX0 != 0).then_some(prefix + pos_bytes + dir_bytes * directions + 4 * colors);
    let stride = prefix + pos_bytes + dir_bytes * directions + 4 * colors + uv_bytes * textures;
    Some(DecodedVertexSpec {
        stride,
        pos_off: prefix,
        tex0_off,
        normal_off: (directions > 0).then_some(prefix + pos_bytes),
        tangents: directions == 3,
        color0_off: (attributes & ATTR_COLOR0 != 0).then_some(prefix + pos_bytes + dir_bytes * directions),
        coordinates: [ATTR_TEX0, ATTR_TEX1, ATTR_TEX2].map(|bit| attributes & bit != 0),
        quantized,
    })
}

fn read_vertex(model: &[u8], base: usize, spec: DecodedVertexSpec, list_end: usize) -> ([f32; 3], [f32; 2]) {
    let p = base + spec.pos_off;
    let pos = if spec.quantized {
        [
            f32::from(i16_be(model, p)) * QUANT_SCALE,
            f32::from(i16_be(model, p + 2)) * QUANT_SCALE,
            f32::from(i16_be(model, p + 4)) * QUANT_SCALE,
        ]
    } else {
        vec3_at(model, p)
    };
    let uv = match spec.tex0_off {
        Some(off) if !spec.quantized && base + off + 8 <= list_end => [
            f32::from_be_bytes(model[base + off..base + off + 4].try_into().unwrap()),
            f32::from_be_bytes(model[base + off + 4..base + off + 8].try_into().unwrap()),
        ],
        Some(off) if spec.quantized && base + off + 4 <= list_end => [
            f32::from(i16_be(model, base + off)) * QUANT_SCALE,
            f32::from(i16_be(model, base + off + 2)) * QUANT_SCALE,
        ],
        _ => [0.0, 0.0],
    };
    (pos, uv)
}

/// Every triangle of a GCMF model (direct f32, quantized 16-bit `flags & 1`,
/// or skinned `flags & 4`), both display lists of every submesh, with its
/// submesh index. For previews and bounds.
pub fn triangles(model: &[u8]) -> Result<Vec<(usize, [[f32; 3]; 3])>> {
    Ok(textured_triangles(model)?
        .into_iter()
        .map(|(sub, tri)| (sub, tri.map(|(p, _)| p)))
        .collect())
}

/// How the game draws a submesh, from its header (`+0x00` flags, `+0x11`
/// alpha, `+0x40` blend factors; decomp `avmaterial.c`, `avdisp.c`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SubmeshLook {
    /// Drawn after the solid ones, without hiding what is behind it.
    pub translucent: bool,
    /// Added to the picture as light (destination factor `ONE`).
    pub added: bool,
    /// The texture's alpha counts (source factor `SRCALPHA`).
    pub by_alpha: bool,
    /// Seen from both sides. Otherwise a triangle is seen from the side its
    /// corners run anticlockwise on (as [`textured_triangles`] orders them).
    pub two_sided: bool,
    pub fogged: bool,
    pub alpha: u8,
}

/// One texture of a submesh: its header lists up to three, combined in turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextureLayer {
    /// TPL index.
    pub texture: u16,
    pub flags: u32,
    /// `+0x10`: how its colour (bits 0-3) and alpha (4-7) join the layers
    /// before it; 0 multiplies, 3 leaves them as they are.
    pub blend: u32,
}

impl TextureLayer {
    /// Its colour multiplies what is there.
    pub fn colours(&self) -> bool {
        self.flags & 0x2003 == 0 && self.blend & 0xf == 0
    }

    /// Its alpha multiplies what is there.
    pub fn masks(&self) -> bool {
        self.flags & 0x2000 != 0 || (self.flags & 3 == 0 && self.blend >> 4 & 0xf == 0)
    }
}

/// The [`TextureLayer`]s of each submesh.
pub fn submesh_layers(model: &[u8]) -> Result<Vec<Vec<TextureLayer>>> {
    let configs = usize::from(be_u16(model, 0x18, "gcmf.textures")?);
    submesh_ranges(model)?
        .into_iter()
        .map(|range| {
            (0..usize::from(model[range.start + 0x12]).min(3))
                .map(|k| be_u16(model, range.start + 0x16 + 2 * k, "gcmf.submesh.config").map(usize::from))
                .filter(|config| config.as_ref().map_or(true, |&c| c < configs))
                .map(|config| {
                    let at = HEADER_SIZE + 0x20 * config?;
                    Ok(TextureLayer { texture: be_u16(model, at + 4, "gcmf.config.texture")?, flags: be_u32(model, at, "gcmf.config.flags")?, blend: be_u32(model, at + 0x10, "gcmf.config.blend")? })
                })
                .collect()
        })
        .collect()
}

/// The [`SubmeshLook`] of each submesh.
pub fn submesh_looks(model: &[u8]) -> Result<Vec<SubmeshLook>> {
    let solid = usize::from(be_u16(model, 0x1a, "gcmf.opaque")?);
    submesh_ranges(model)?
        .into_iter()
        .enumerate()
        .map(|(k, range)| {
            let flags = be_u32(model, range.start, "gcmf.submesh.flags")?;
            let blend = be_u32(model, range.start + 0x40, "gcmf.submesh.blend")?;
            let source = if flags & 0x20 != 0 { blend & 0xf } else { 4 };
            let dest = if flags & 0x40 != 0 { blend >> 4 & 0xf } else { 5 };
            Ok(SubmeshLook {
                translucent: k >= solid,
                added: dest == 1,
                by_alpha: source == 4,
                two_sided: flags & 2 != 0,
                fogged: flags & 4 == 0,
                alpha: model[range.start + 0x11],
            })
        })
        .collect()
}

/// Every triangle of a retail-layout GCMF (direct f32, quantized 16-bit `flags & 1`,
/// or skinned `flags & 4`) with its submesh index and `(position, uv0)` per vertex.
/// The second display list is seen from the other side, so its triangles are
/// turned: all run anticlockwise on the side they are seen from.
pub fn textured_triangles(model: &[u8]) -> Result<Vec<(usize, [([f32; 3], [f32; 2]); 3])>> {
    triangles_of(model, read_vertex)
}

/// A vertex with all that the game draws it by.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DrawnVertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    /// Its two other directions, which a bump map goes by (0 where it has
    /// none): how far the bumps' shadow moves across and down the texture.
    pub tangents: [[f32; 3]; 2],
    pub color: [u8; 4],
    /// Texture coordinates 0 to 2 (0 where it has none).
    pub uv: [[f32; 2]; 3],
}

fn read_drawn_vertex(model: &[u8], base: usize, spec: DecodedVertexSpec, list_end: usize) -> DrawnVertex {
    let (position, _) = read_vertex(model, base, spec, list_end);
    let number = |at: usize, k: usize| if spec.quantized { f32::from(i16_be(model, at + 2 * k)) * QUANT_SCALE } else { f32::from_be_bytes(model[at + 4 * k..at + 4 * k + 4].try_into().unwrap()) };
    let normal = spec.normal_off.map_or([0.0, 1.0, 0.0], |at| [0, 1, 2].map(|k| number(base + at, k)));
    let size = if spec.quantized { 6 } else { 12 };
    let tangents = [1, 2].map(|n| spec.normal_off.filter(|_| spec.tangents).map_or([0.0; 3], |at| [0, 1, 2].map(|k| number(base + at + n * size, k))));
    let color = spec.color0_off.map_or([255; 4], |at| model[base + at..base + at + 4].try_into().unwrap());
    let size = if spec.quantized { 4 } else { 8 };
    // (The coordinates are the last thing in a vertex.)
    let mut at = base + spec.stride - size * spec.coordinates.iter().filter(|c| **c).count();
    let uv = spec.coordinates.map(|has| {
        if !has {
            return [0.0; 2];
        }
        at += size;
        [0, 1].map(|k| number(at - size, k))
    });
    DrawnVertex { position, normal, tangents, color, uv }
}

/// One texture of a material, by the game's rules (decomp `avmaterial.c`):
/// layer `k` takes the vertices' coordinate `k`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DrawnLayer {
    /// TPL index.
    pub texture: u16,
    /// Bit 0 a reflection (looked up by the view, not by coordinates), 1 a
    /// bump map, 13 only its alpha counts, from the channel in 18-19; the
    /// ways it repeats in 2-3 and 4-5 (0 clamped, 1 repeated, 2 mirrored).
    pub flags: u32,
    pub strength: u8,
    /// How it joins what is before it: colour in bits 0-3, alpha in 4-7.
    pub blend: u32,
}

/// How the game draws a submesh.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DrawnMaterial {
    pub flags: u32,
    pub color: [u8; 4],
    pub alpha: u8,
    /// Source (bits 0-3) and destination (4-7) factor, where `flags` say so.
    pub blend: u32,
    pub translucent: bool,
    pub layers: Vec<DrawnLayer>,
}

/// Every submesh of a model with its material and its triangles (as
/// [`textured_triangles`] orders them).
pub fn drawn_submeshes(model: &[u8]) -> Result<Vec<(DrawnMaterial, Vec<[DrawnVertex; 3]>)>> {
    let solid = usize::from(be_u16(model, 0x1a, "gcmf.opaque")?);
    let configs = usize::from(be_u16(model, 0x18, "gcmf.textures")?);
    let mut out = Vec::new();
    for (k, range) in submesh_ranges(model)?.into_iter().enumerate() {
        let layers = (0..usize::from(model[range.start + 0x12]).min(3)).map(|k| be_u16(model, range.start + 0x16 + 2 * k, "gcmf.submesh.config").map(usize::from));
        let layers = layers.filter(|config| config.as_ref().map_or(true, |&c| c < configs)).map(|config| {
            let at = HEADER_SIZE + 0x20 * config?;
            Ok(DrawnLayer {
                texture: be_u16(model, at + 4, "gcmf.config.texture")?,
                flags: be_u32(model, at, "gcmf.config.flags")?,
                strength: be_u32(model, at + 0xc, "gcmf.config.strength")?.to_be_bytes()[0],
                blend: be_u32(model, at + 0x10, "gcmf.config.blend")?,
            })
        });
        let material = DrawnMaterial {
            flags: be_u32(model, range.start, "gcmf.submesh.flags")?,
            color: be_u32(model, range.start + 4, "gcmf.submesh.color")?.to_be_bytes(),
            alpha: model[range.start + 0x11],
            blend: be_u32(model, range.start + 0x40, "gcmf.submesh.blend")?,
            translucent: k >= solid,
            layers: layers.collect::<Result<_>>()?,
        };
        out.push((material, Vec::new()));
    }
    for (k, triangle) in triangles_of(model, read_drawn_vertex)? {
        out[k].1.push(triangle);
    }
    Ok(out)
}

/// Every triangle with its submesh, its vertices read by `read`.
fn triangles_of<V: Copy>(model: &[u8], read: impl Fn(&[u8], usize, DecodedVertexSpec, usize) -> V) -> Result<Vec<(usize, [V; 3])>> {
    let flags = be_u32(model, 4, "gcmf.flags")?;
    let ranges = submesh_ranges(model)?;
    const SUPPORTED_FLAGS: u32 = 0x1 | 0x4;
    if (flags & !SUPPORTED_FLAGS) != 0 && !ranges.is_empty() {
        return Err(Error::Gcmf(format!("model flags {flags:#x} are not supported")));
    }
    let mut out = Vec::new();
    for (submesh, range) in ranges.into_iter().enumerate() {
        let attributes = be_u32(model, range.start + 0x1c, "gcmf.submesh.attributes")?;
        let mut list_start = range.start + SUBMESH_HEADER_SIZE;
        for field in [0x28, 0x2c] {
            let first = out.len();
            let len = be_u32(model, range.start + field, "gcmf.submesh.dl")? as usize;
            let list_end = list_start + len;
            let mut at = list_start;
            while at < list_end {
                let cmd = model[at];
                match cmd {
                    0 => at += 1,
                    GX_DRAW_TRIANGLE_STRIP | GX_DRAW_TRIANGLE_STRIP_16 | GX_DRAW_TRIANGLES | GX_DRAW_TRIANGLES_16 => {
                        let quantized = matches!(cmd, GX_DRAW_TRIANGLE_STRIP_16 | GX_DRAW_TRIANGLES_16) || (flags & 1 != 0 && cmd == GX_DRAW_TRIANGLE_STRIP_16);
                        let is_strip = matches!(cmd, GX_DRAW_TRIANGLE_STRIP | GX_DRAW_TRIANGLE_STRIP_16);
                        let spec = decoded_vertex_spec(attributes, quantized)
                            .ok_or_else(|| Error::Gcmf(format!("attributes {attributes:#x} are not supported")))?;
                        let count = usize::from(be_u16(model, at + 1, "gcmf.strip.count")?);
                        at += 3;
                        let end = count
                            .checked_mul(spec.stride)
                            .and_then(|size| size.checked_add(at))
                            .filter(|&end| end <= list_end)
                            .ok_or_else(|| Error::Gcmf("strip runs past its display list".into()))?;
                        let v = |i: usize| read(model, at + i * spec.stride, spec, list_end);
                        if is_strip {
                            out.try_reserve(count.saturating_sub(2)).map_err(|_| Error::Gcmf("triangle list allocation failed".into()))?;
                            for i in 2..count {
                                let tri = if i % 2 == 0 { [v(i - 2), v(i - 1), v(i)] } else { [v(i - 1), v(i - 2), v(i)] };
                                out.push((submesh, tri));
                            }
                        } else {
                            out.try_reserve(count / 3).map_err(|_| Error::Gcmf("triangle list allocation failed".into()))?;
                            for i in (0..count).step_by(3) {
                                if i + 2 < count {
                                    out.push((submesh, [v(i), v(i + 1), v(i + 2)]));
                                }
                            }
                        }
                        at = end;
                    }
                    command => return Err(Error::Gcmf(format!("unsupported display list command {command:#x}"))),
                }
            }
            if field == 0x2c {
                out[first..].iter_mut().for_each(|(_, tri)| tri.swap(1, 2));
            }
            list_start = list_end;
        }
    }
    Ok(out)
}

/// TPL index of the base (slot 0) texture of each submesh, if it has one.
pub fn submesh_base_textures(model: &[u8]) -> Result<Vec<Option<u16>>> {
    let textures = config_textures(model)?;
    submesh_ranges(model)?
        .into_iter()
        .map(|range| {
            let config = be_u16(model, range.start + 0x16, "gcmf.submesh.config")?;
            Ok(textures.get(usize::from(config)).copied())
        })
        .collect()
}

/// Every vertex position of a model (direct f32, quantized 16-bit, or skinned).
pub fn vertex_positions(model: &[u8]) -> Result<Vec<[f32; 3]>> {
    if let Ok(offsets) = vertex_offsets(model) {
        return Ok(offsets.into_iter().map(|(at, _)| vec3_at(model, at)).collect());
    }
    Ok(triangles(model)?
        .into_iter()
        .flat_map(|(_, tri)| tri)
        .collect())
}

/// Rewrite every vertex of a retail-layout GCMF in place: `map` gets the
/// position and the direction vectors (normal, or normal/binormal/tangent)
/// and returns the new ones. Display lists, materials and every other byte
/// keep their place, so the model keeps its length. When a position
/// changed, the model bounding sphere (`+0x08`) and each submesh origin
/// (`+0x30`) are recomputed from the new positions; `Ok(None)` when nothing
/// changed. A non-finite position, or a changed non-finite direction, is
/// refused.
pub fn map_vertices(model: &[u8], mut map: impl FnMut([f32; 3], &mut [[f32; 3]]) -> [f32; 3]) -> Result<Option<Vec<u8>>> {
    map_strips(model, |strip| {
        for v in strip {
            v.position = map(v.position, &mut v.directions[..v.count]);
        }
    })
}

/// A vertex as [`map_strips`] hands it over.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ModelVertex {
    pub position: [f32; 3],
    /// The first `count` are there: normal, or normal/binormal/tangent.
    pub directions: [[f32; 3]; 3],
    pub count: usize,
}

/// [`map_vertices`], a whole strip at a time.
pub fn map_strips(model: &[u8], mut map: impl FnMut(&mut [ModelVertex])) -> Result<Option<Vec<u8>>> {
    let offsets = vertex_offsets(model)?;
    let mut out = model.to_vec();
    let mut changed = false;
    for (strip, layout) in vertex_strips(model)? {
        let before: Vec<ModelVertex> = strip
            .clone()
            .step_by(layout.stride)
            .map(|at| ModelVertex { position: vec3_at(model, at), directions: std::array::from_fn(|k| if k < layout.directions { vec3_at(model, at + 12 + 12 * k) } else { [0.0; 3] }), count: layout.directions })
            .collect();
        let mut after = before.clone();
        map(&mut after);
        for ((at, was), now) in strip.step_by(layout.stride).zip(&before).zip(&after) {
            // Retail keeps non-finite normals and tangents in a few road models
            // (st07, st10, st11); only a changed vector must be finite.
            let bits = |v: &[f32; 3]| v.map(f32::to_bits);
            let directions = || now.directions.iter().zip(&was.directions).take(layout.directions);
            if now.position.iter().any(|v| !v.is_finite()) || directions().any(|(d, b)| bits(d) != bits(b) && d.iter().any(|v| !v.is_finite())) {
                return Err(Error::Gcmf("mapped vertex is not finite".into()));
            }
            if bits(&now.position) != bits(&was.position) || directions().any(|(d, b)| bits(d) != bits(b)) {
                changed = true;
                put_vec3(&mut out, at, now.position);
                for (k, (direction, _)) in directions().enumerate() {
                    put_vec3(&mut out, at + 12 + 12 * k, *direction);
                }
            }
        }
    }
    if !changed {
        return Ok(None);
    }
    let all: Vec<[f32; 3]> = offsets.iter().map(|&(at, _)| vec3_at(&out, at)).collect();
    if !all.is_empty() {
        let sphere = BoundingSphere::from_points(&all);
        for (k, value) in sphere.center.iter().chain([&sphere.radius]).enumerate() {
            out[8 + 4 * k..12 + 4 * k].copy_from_slice(&value.to_be_bytes());
        }
    }
    for range in submesh_ranges(&out)? {
        let inside: Vec<[f32; 3]> = offsets.iter().filter(|(at, _)| range.contains(at)).map(|&(at, _)| vec3_at(&out, at)).collect();
        if !inside.is_empty() {
            put_vec3(&mut out, range.start + 0x30, BoundingSphere::from_points(&inside).center);
        }
    }
    Ok(Some(out))
}

/// Cut road out of a retail-layout GCMF: `along` says how far along its road
/// each vertex of a strip is (`None`: it is not on it), on a road `lap` round, and what
/// lies in one of the `out` stretches goes. Triangles across a stretch's end
/// are cut there, with all that their vertices carry. A strip that keeps all
/// of its triangles keeps its bytes. `Ok(None)`: nothing is cut.
pub fn cut_along(model: &[u8], mut along: impl FnMut(&[[f32; 3]]) -> Vec<Option<f64>>, out: &[(f64, f64)], lap: f64) -> Result<Option<Vec<u8>>> {
    vertex_strips(model)?; // (what follows needs it whole)
    let ranges = submesh_ranges(model)?;
    let Some(first) = ranges.first() else { return Ok(None) };
    let mut bytes = model[..first.start].to_vec();
    let mut changed = false;
    for range in ranges {
        let attributes = be_u32(model, range.start + 0x1c, "gcmf.submesh.attributes")?;
        let layout = vertex_layout(attributes).ok_or_else(|| Error::Gcmf(format!("attributes {attributes:#x} are not supported")))?;
        // (Colours are bytes, everything else is a number.)
        let colours = 4 * [ATTR_COLOR0, ATTR_COLOR1].iter().filter(|&&bit| attributes & bit != 0).count();
        let colours = 12 + 12 * layout.directions..12 + 12 * layout.directions + colours;
        let between = |a: &[u8], b: &[u8], f: f64| -> Vec<u8> {
            let mut v = Vec::with_capacity(layout.stride);
            let mut at = 0;
            while at < layout.stride {
                if colours.contains(&at) {
                    v.push((f64::from(a[at]) + (f64::from(b[at]) - f64::from(a[at])) * f).round() as u8);
                    at += 1;
                } else {
                    let (x, y) = (vec1_at(a, at), vec1_at(b, at));
                    v.extend(((f64::from(x) + (f64::from(y) - f64::from(x)) * f) as f32).to_be_bytes());
                    at += 4;
                }
            }
            v
        };
        let header = bytes.len();
        bytes.extend_from_slice(&model[range.start..range.start + SUBMESH_HEADER_SIZE]);
        let mut list_start = range.start + SUBMESH_HEADER_SIZE;
        for field in [0x28, 0x2c] {
            let len = be_u32(model, range.start + field, "gcmf.submesh.dl")? as usize;
            let list = &model[list_start..list_start + len];
            list_start += len;
            let mut next: Vec<u8> = Vec::with_capacity(len);
            let (mut at, mut cut) = (0, false);
            while at < list.len() {
                if list[at] == 0 {
                    at += 1;
                    continue;
                }
                let count = usize::from(be_u16(list, at + 1, "gcmf.strip.count")?);
                let vertices = &list[at + 3..at + 3 + count * layout.stride];
                let whole = &list[at..at + 3 + count * layout.stride];
                at += whole.len();
                let vertex = |i: usize| &vertices[i * layout.stride..(i + 1) * layout.stride];
                let places: Vec<Option<f64>> = along(&(0..count).map(|i| vec3_at(vertex(i), 0)).collect::<Vec<_>>());
                if places.len() != count {
                    return Err(Error::Gcmf("a place for each vertex is needed".into()));
                }
                // What is left of each triangle: `None`: all of it.
                type Piece = Vec<Vec<u8>>;
                let mut left: Vec<Option<Vec<Piece>>> = Vec::with_capacity(count.saturating_sub(2));
                for i in 2..count {
                    let of = if i % 2 == 0 { [i - 2, i - 1, i] } else { [i - 1, i - 2, i] };
                    let (Some(a), Some(b), Some(c)) = (places[of[0]], places[of[1]], places[of[2]]) else {
                        left.push(None);
                        continue;
                    };
                    let near = |s: f64| a + (s - a + lap / 2.0).rem_euclid(lap) - lap / 2.0;
                    let s = [a, near(b), near(c)];
                    let (low, high) = (s[0].min(s[1]).min(s[2]), s[0].max(s[1]).max(s[2]));
                    let hit: Vec<(f64, f64)> = out.iter().flat_map(|&(x, y)| [-lap, 0.0, lap].map(|turn| (x + turn, y + turn))).filter(|&(x, y)| x < high - 0.01 && y > low + 0.01).collect();
                    if hit.is_empty() {
                        left.push(None);
                        continue;
                    }
                    let mut pieces: Vec<Vec<(f64, Vec<u8>)>> = vec![(0..3).map(|k| (s[k], vertex(of[k]).to_vec())).collect()];
                    for (x, y) in hit {
                        let side = |piece: &Vec<(f64, Vec<u8>)>, edge: f64, below: bool| -> Vec<(f64, Vec<u8>)> {
                            let inside = |s: f64| if below { s <= edge } else { s >= edge };
                            let mut kept = Vec::new();
                            for (k, p) in piece.iter().enumerate() {
                                let q = &piece[(k + 1) % piece.len()];
                                if inside(p.0) {
                                    kept.push(p.clone());
                                }
                                if inside(p.0) != inside(q.0) {
                                    kept.push((edge, between(&p.1, &q.1, (edge - p.0) / (q.0 - p.0))));
                                }
                            }
                            kept
                        };
                        pieces = pieces.iter().flat_map(|piece| [side(piece, x, true), side(piece, y, false)]).filter(|p| p.len() >= 3).collect();
                    }
                    left.push(Some(pieces.into_iter().map(|p| p.into_iter().map(|v| v.1).collect()).collect()));
                }
                if left.iter().all(Option::is_none) {
                    next.extend_from_slice(whole);
                    continue;
                }
                cut = true;
                let mut strip = |vertices: &[&[u8]]| {
                    next.push(GX_DRAW_TRIANGLE_STRIP);
                    next.extend((vertices.len() as u16).to_be_bytes());
                    next.extend(vertices.iter().copied().flatten());
                };
                let mut i = 0;
                while i < left.len() {
                    match &left[i] {
                        None => {
                            let from = i;
                            while i < left.len() && left[i].is_none() {
                                i += 1;
                            }
                            // (Every second triangle of a strip is turned
                            // round: one more vertex first keeps them so.)
                            let odd = (from % 2 == 1).then(|| vertex(from));
                            strip(&odd.into_iter().chain((from..i + 2).map(vertex)).collect::<Vec<_>>());
                        }
                        Some(pieces) => {
                            for piece in pieces {
                                // A polygon as a strip: round it from both ends.
                                let n = piece.len();
                                let order: Vec<&[u8]> = (0..n).map(|k| if k % 2 == 0 { (n - k / 2) % n } else { k.div_ceil(2) }).map(|k| piece[k].as_slice()).collect();
                                strip(&order);
                            }
                            i += 1;
                        }
                    }
                }
            }
            if !cut {
                bytes.extend_from_slice(list);
                continue;
            }
            changed = true;
            let start = bytes.len();
            if !next.is_empty() {
                bytes.push(0);
                bytes.extend(&next);
                let size = (bytes.len() - start).next_multiple_of(32);
                bytes.resize(start + size, 0);
            }
            let size = u32::try_from(bytes.len() - start).map_err(|_| Error::Gcmf("display list grows past 4 GiB".into()))?;
            bytes[header + field..header + field + 4].copy_from_slice(&size.to_be_bytes());
        }
    }
    if !changed {
        return Ok(None);
    }
    vertex_offsets(&bytes)?;
    Ok(Some(bytes))
}

fn vec1_at(bytes: &[u8], at: usize) -> f32 {
    f32::from_be_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}

#[cfg(test)]
mod strip_tests {
    use super::*;

    /// Two texture configs and two submeshes sampling (1) and (0, 1).
    fn two_material_source() -> Vec<u8> {
        let mut t = vec![0u8; HEADER_SIZE];
        t[0..4].copy_from_slice(&GCMF_MAGIC);
        t[0x18..0x1a].copy_from_slice(&2u16.to_be_bytes());
        t[0x1a..0x1c].copy_from_slice(&2u16.to_be_bytes());
        t[0x20..0x24].copy_from_slice(&0x80u32.to_be_bytes());
        for (index, texture) in [(0u16, 40u16), (1, 41)] {
            let mut config = [0u8; 0x20];
            config[4..6].copy_from_slice(&texture.to_be_bytes());
            config[0x0e..0x10].copy_from_slice(&index.to_be_bytes());
            config[0x1f] = 0x77;
            t.extend(config);
        }
        for (count, refs, attributes) in [(1u8, [1u16, 0xffff, 0xffff], ATTR_POS_NRM_TEX0), (2, [0, 1, 0xffff], ATTR_POS_NRM_TEX01)] {
            let mut sub = vec![0u8; SUBMESH_HEADER_SIZE];
            sub[4..8].copy_from_slice(&0x88531bffu32.to_be_bytes());
            sub[0x12] = count;
            sub[0x13] = 1;
            for (slot, index) in refs.iter().enumerate() {
                sub[0x16 + 2 * slot..0x18 + 2 * slot].copy_from_slice(&index.to_be_bytes());
            }
            sub[0x1c..0x20].copy_from_slice(&attributes.to_be_bytes());
            sub[0x28..0x2c].copy_from_slice(&0x20u32.to_be_bytes());
            t.extend(sub);
            t.extend([0u8; 0x20]);
        }
        t
    }

    #[test]
    fn a_stretch_is_cut_out_of_a_road_model_exactly() {
        let source = two_material_source();
        let material = SourceMaterial::from_model(&source, 0).unwrap();
        // A road along z, 4 wide, with a cross-section every 10: its texture
        // runs with it. And one far beside it.
        let road = |x: f32| (0..11).flat_map(|k| [x, x + 4.0].map(|x| vec![x, 0.0, 10.0 * k as f32, 0.0, 1.0, 0.0, x / 4.0, k as f32])).collect::<Vec<_>>();
        let model = material_model(&source, &[MaterialPart { material, strips: vec![road(0.0), road(500.0)], unlit: false }]).unwrap();
        let along = |strip: &[[f32; 3]]| strip.iter().map(|p| (p[0] < 100.0).then_some(f64::from(p[2]))).collect::<Vec<_>>();
        assert_eq!(cut_along(&model, along, &[], 1000.0).unwrap(), None);
        assert_eq!(cut_along(&model, along, &[(200.0, 300.0)], 1000.0).unwrap(), None);
        for out in [(33.0, 58.0), (30.0, 50.0), (-5.0, 12.0), (0.0, 1000.0)] {
            let cut = cut_along(&model, along, &[out], 1000.0).unwrap().unwrap();
            let triangles = triangles(&cut).unwrap().into_iter().map(|t| t.1).collect::<Vec<_>>();
            let (mut near, mut far) = (0.0f64, 0.0f64);
            for t in &triangles {
                let area = f64::from((t[1][0] - t[0][0]) * (t[2][2] - t[0][2]) - (t[2][0] - t[0][0]) * (t[1][2] - t[0][2])) / 2.0;
                if t[0][0] > 100.0 {
                    far += area;
                    continue;
                }
                near += area;
                for p in t {
                    assert!(f64::from(p[2]) <= out.0 + 1e-3 || f64::from(p[2]) >= out.1 - 1e-3, "{out:?}: {t:?}");
                }
            }
            let left = 100.0 - (out.1.min(100.0) - out.0.max(0.0));
            // (Signed: every triangle still faces the way it did.)
            assert!((near.abs() - 4.0 * left).abs() < 0.01 && (far.abs() - 400.0).abs() < 0.01, "{out:?}: {near} {far}");
        }
    }

    #[test]
    fn source_materials_carry_their_configs_and_renumber_them() {
        let source = two_material_source();
        let a = SourceMaterial::from_model(&source, 0).unwrap();
        assert_eq!(a.textures(), vec![41]);
        assert_eq!(&a.header[0x16..0x1c], &[0, 0, 0xff, 0xff, 0xff, 0xff]);
        let b = SourceMaterial::from_model(&source, 1).unwrap();
        assert_eq!(b.textures(), vec![40, 41]);
        assert!(SourceMaterial::from_model(&source, 2).is_err());
        assert!(b.with_textures(&[1]).is_err());
        assert_eq!(b.with_textures(&[7, 8]).unwrap().textures(), vec![7, 8]);
        for len in [0, 4, HEADER_SIZE, 0x90] {
            let _ = SourceMaterial::from_model(&source[..len.min(source.len())], 0);
        }
    }

    #[test]
    fn material_models_concatenate_configs_and_offset_submesh_indices() {
        let source = two_material_source();
        let a = SourceMaterial::from_model(&source, 0).unwrap().with_textures(&[3]).unwrap();
        let b = SourceMaterial::from_model(&source, 1).unwrap().with_textures(&[4, 5]).unwrap();
        let v8 = |y: f32| (0..4).map(|i| vec![i as f32, y, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0]).collect::<Vec<_>>();
        let v10 = |y: f32| (0..4).map(|i| vec![i as f32, y, 1.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.5, 0.5]).collect::<Vec<_>>();
        let parts = [
            MaterialPart { material: a.clone(), strips: vec![v8(1.0)], unlit: false },
            MaterialPart { material: a.clone(), strips: vec![], unlit: false },
            MaterialPart { material: b.clone(), strips: vec![v10(2.0), v10(3.0)], unlit: true },
        ];
        let model = material_model(&two_material_source(), &parts).unwrap();
        assert_eq!(be_u16(&model, 0x18, "t").unwrap(), 3);
        assert_eq!(be_u16(&model, 0x1a, "o").unwrap(), 2);
        let tex = |i: usize| (be_u16(&model, 0x44 + 0x20 * i, "x").unwrap(), be_u16(&model, 0x4e + 0x20 * i, "n").unwrap());
        assert_eq!([tex(0), tex(1), tex(2)], [(3, 0), (4, 1), (5, 2)]);
        let ranges = submesh_ranges(&model).unwrap();
        assert_eq!(ranges.len(), 2);
        let (s0, s1) = (&model[ranges[0].clone()], &model[ranges[1].clone()]);
        assert_eq!(&s0[0x16..0x18], &[0, 0]);
        assert_eq!(&s1[0x16..0x1c], &[0, 1, 0, 2, 0xff, 0xff]);
        assert_eq!(be_u32(s1, 0, "f").unwrap(), SUBMESH_UNLIT);
        assert_eq!(be_u32(s1, 4, "m").unwrap(), 0x88531bff, "unlit keeps the material colour");
        assert_eq!(&s1[0x60..0x64], &[0, 0x98, 0, 4]);
        assert_eq!(s1.len(), 0x60 + (1 + 2 * (3 + 4 * 40usize)).next_multiple_of(32));
        // Wrong vertex width, empty input and a bad template are errors.
        let wide = [MaterialPart { material: a.clone(), strips: vec![v10(1.0)], unlit: false }];
        assert!(material_model(&source, &wide).is_err());
        assert!(material_model(&source, &parts[1..2]).is_err());
        assert!(material_model(&[0u8; 8], &parts).is_err());
    }

    /// A minimal template in the retail layout: 1 texture config, 1 opaque
    /// submesh with one 4-vertex strip.
    fn template() -> Vec<u8> {
        let mut t = vec![0u8; 0x60];
        t[0..4].copy_from_slice(&GCMF_MAGIC);
        t[0x18..0x1a].copy_from_slice(&1u16.to_be_bytes());
        t[0x1a..0x1c].copy_from_slice(&1u16.to_be_bytes());
        t[0x20..0x24].copy_from_slice(&0x60u32.to_be_bytes());
        let mut sub = vec![0u8; SUBMESH_HEADER_SIZE];
        sub[0x13] = 3;
        sub[0x1c..0x20].copy_from_slice(&ATTR_POS_NRM_TEX0.to_be_bytes());
        sub[0x28..0x2c].copy_from_slice(&0x20u32.to_be_bytes());
        sub[0x2c..0x30].copy_from_slice(&0x20u32.to_be_bytes());
        t.extend(sub);
        t.extend([0u8; 0x40]);
        t
    }

    #[test]
    fn vertex_layouts_match_the_retail_strides() {
        let stride = |a| vertex_layout(a).map(|l| (l.stride, l.directions));
        assert_eq!(stride(ATTR_POS_NRM_TEX0), Some((32, 1)));
        assert_eq!(stride(ATTR_POS_NRM_TEX012), Some((48, 1)));
        assert_eq!(stride(ATTR_POS_NRM_CLR_TEX01), Some((44, 1)));
        assert_eq!(stride(ATTR_POS_NRM_TEX01), Some((40, 1)));
        assert_eq!(stride(0x0200_e200), Some((72, 3)));
        assert_eq!(stride(0x600), Some((24, 1)));
        assert_eq!(stride(0x2400), None, "no position");
        assert_eq!(stride(0x2601), None, "matrix index bit");
        assert_eq!(stride(0x0200_0600), None, "normal and NBT");
    }

    #[test]
    fn map_vertices_moves_positions_and_bounds_in_place() {
        let strip: Vec<StripVertex> = (0..4).map(|i| [i as f32, 1.0, -(i as f32), 0.0, 1.0, 0.0, 0.5, 0.5]).collect();
        let model = strip_model_from_template(&template(), 0, &[strip.clone(), strip]).unwrap();
        assert_eq!(vertex_positions(&model).unwrap().len(), 8);
        assert_eq!(map_vertices(&model, |p, _| p).unwrap(), None, "identity changes nothing");
        let moved = map_vertices(&model, |p, n| {
            n[0] = [1.0, 0.0, 0.0];
            [p[0] + 10.0, p[1], p[2]]
        })
        .unwrap()
        .unwrap();
        assert_eq!(moved.len(), model.len());
        let positions = vertex_positions(&moved).unwrap();
        assert!(positions.iter().all(|p| p[0] >= 10.0 && p[1] == 1.0));
        assert_eq!(decode_strips(&moved, 0).unwrap()[0][1][3..6], [1.0, 0.0, 0.0]);
        let centre = |m: &[u8]| vec3_at(m, 8);
        assert_eq!(centre(&moved)[0], centre(&model)[0] + 10.0);
        let origin = submesh_ranges(&moved).unwrap()[0].start + 0x30;
        assert_eq!(vec3_at(&moved, origin)[0], vec3_at(&model, origin)[0] + 10.0);
        // Uv bytes are untouched.
        assert_eq!(decode_strips(&moved, 0).unwrap()[0][2][6..8], [0.5, 0.5]);
        assert!(map_vertices(&model, |_, _| [f32::NAN, 0.0, 0.0]).is_err());
    }

    #[test]
    fn vertex_walk_refuses_other_forms_and_never_panics() {
        let strip: Vec<StripVertex> = (0..3).map(|i| [i as f32, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0]).collect();
        let model = strip_model_from_template(&template(), 0, &[strip]).unwrap();
        let mut flagged = model.clone();
        flagged[7] = 1;
        assert!(map_vertices(&flagged, |p, _| p).is_err(), "in-place f32 rewrite refuses 16-bit positions");
        flagged[7] = 0x80;
        assert!(vertex_positions(&flagged).is_err(), "unsupported model flags");
        let mut long = model.clone();
        let count = submesh_ranges(&model).unwrap()[0].start + SUBMESH_HEADER_SIZE + 2;
        long[count] = 0xff; // strip count far beyond the list
        assert!(vertex_positions(&long).is_err());
        for len in 0..model.len() {
            let _ = vertex_positions(&model[..len]);
            let _ = map_vertices(&model[..len], |p, _| p);
        }
    }

    #[test]
    fn writes_a_retail_layout_strip_model() {
        let strip: Vec<StripVertex> = (0..4)
            .map(|i| [i as f32, 1.0, -(i as f32), 0.0, 1.0, 0.0, 0.0, 0.0])
            .collect();
        let model = strip_model_from_template(&template(), 0, &[strip.clone(), strip]).unwrap();
        let ranges = submesh_ranges(&model).unwrap();
        assert_eq!(ranges, vec![0x60..model.len()]);
        assert_eq!(&model[0x60 + 0x60..0x60 + 0x64], &[0, 0x98, 0, 4]);
        assert_eq!(model[0x60 + 0x13], 1);
        assert_eq!((model.len() - 0xc0) % 32, 0);
        let radius = f32::from_be_bytes(model[0x14..0x18].try_into().unwrap());
        assert!(radius > 2.0);
    }

    #[test]
    fn unlit_strips_become_a_second_submesh_like_retail_pipe_walls() {
        let strip = |y: f32| -> Vec<StripVertex> { (0..4).map(|i| [i as f32, y, -(i as f32), 0.0, 1.0, 0.0, 0.0, 0.0]).collect() };
        let t = template();
        // Without unlit strips the model is byte-identical to the one-submesh form.
        assert_eq!(strip_model_with_unlit(&t, 0, &[strip(1.0)], &[]).unwrap(), strip_model_from_template(&t, 0, &[strip(1.0)]).unwrap());
        let model = strip_model_with_unlit(&t, 0, &[strip(1.0)], &[strip(50.0), strip(60.0)]).unwrap();
        let ranges = submesh_ranges(&model).unwrap();
        assert_eq!(ranges.len(), 2);
        assert_eq!(be_u16(&model, 0x1a, "opaque").unwrap(), 2);
        let (lit, unlit) = (&model[ranges[0].clone()], &model[ranges[1].clone()]);
        assert_eq!(&lit[0..0x10], &t[0x60..0x70], "the lit submesh keeps the template's flags and colours");
        // Retail Long Pipe interiors (C13_ROAD09/10/13 sub0): flag bit 0
        // selects the unlit TEV path; material and ambient white.
        assert_eq!(be_u32(unlit, 0, "flags").unwrap(), be_u32(&t, 0x60, "flags").unwrap() | 1);
        assert_eq!(&unlit[4..12], &[0xff; 8]);
        assert_eq!(&unlit[0x60..0x64], &[0, 0x98, 0, 4]);
        // Each submesh origin is its own centre; the model sphere holds both.
        let f = |b: &[u8], at: usize| f32::from_be_bytes(b[at..at + 4].try_into().unwrap());
        assert!((f(lit, 0x34) - 1.0).abs() < 1e-3 && (f(unlit, 0x34) - 55.0).abs() < 1e-3);
        assert!(f(&model, 0x14) > 29.0);
        // Only unlit strips (a whole-lap tube) is one unlit submesh.
        let only = strip_model_with_unlit(&t, 0, &[], &[strip(5.0)]).unwrap();
        assert_eq!(submesh_ranges(&only).unwrap().len(), 1);
        assert_eq!(only[0x63] & 1, 1);
        assert!(strip_model_with_unlit::<8>(&t, 0, &[], &[]).is_err());
    }

    /// [`template`] with a proper single-texture material.
    fn textured_template(texture: u16) -> Vec<u8> {
        let mut t = template();
        t[0x40 + 4..0x40 + 6].copy_from_slice(&texture.to_be_bytes());
        t[0x60 + 0x12] = 1;
        t[0x60 + 0x16..0x60 + 0x1c].copy_from_slice(&[0, 0, 0xff, 0xff, 0xff, 0xff]);
        t
    }

    #[test]
    fn retexturing_changes_one_config_and_survives_the_strip_writers() {
        let t = textured_template(3);
        assert_eq!(SourceMaterial::from_model(&t, 0).unwrap().textures(), vec![3]);
        let changed = retexture_submesh(&t, 0, 0, 41).unwrap();
        assert_eq!(SourceMaterial::from_model(&changed, 0).unwrap().textures(), vec![41]);
        let diff: Vec<usize> = (0..t.len()).filter(|&i| t[i] != changed[i]).collect();
        assert_eq!(diff, vec![0x40 + 5], "only the TPL index byte changed");
        assert!(retexture_submesh(&t, 0, 1, 9).is_err(), "no texture in slot 1");
        assert!(retexture_submesh(&t, 0, 3, 9).is_err());
        assert!(retexture_submesh(&t, 4, 0, 9).is_err());
        assert!(retexture_submesh(&[0u8; 4], 0, 0, 9).is_err());
        // The strip writers keep the template's configs, so the new index
        // survives into the built model, lit and unlit submesh alike.
        let strip: Vec<StripVertex> = (0..4).map(|i| [i as f32, 1.0, 0.0, 0.0, 1.0, 0.0, 0.5, 0.25]).collect();
        let model = strip_model_with_unlit(&changed, 0, std::slice::from_ref(&strip), std::slice::from_ref(&strip)).unwrap();
        for submesh in 0..2 {
            assert_eq!(SourceMaterial::from_model(&model, submesh).unwrap().textures(), vec![41]);
        }
    }

    #[test]
    fn decoded_strips_equal_the_written_ones() {
        let strip = |y: f32| -> Vec<StripVertex> { (0..5).map(|i| [i as f32, y, -(i as f32), 0.0, 1.0, 0.0, 0.125 * i as f32, 0.5]).collect() };
        let model = strip_model_from_template(&textured_template(1), 0, &[strip(1.0), strip(2.0)]).unwrap();
        let back = decode_strips(&model, 0).unwrap();
        assert_eq!(back.len(), 2);
        for (got, want) in back.iter().zip([strip(1.0), strip(2.0)]) {
            assert_eq!(got, &want.iter().map(|v| v.to_vec()).collect::<Vec<_>>());
        }
        assert!(decode_strips(&model, 1).is_err());
        let mut cut = model.clone();
        cut.truncate(model.len() - 40);
        assert!(decode_strips(&cut, 0).is_err());
        let mut odd = model.clone();
        odd[0x60 + 0x60 + 1] = 0x90;
        assert!(decode_strips(&odd, 0).is_err(), "only strips are understood");
    }

    #[test]
    fn rejects_bad_templates_and_strips() {
        let strip = vec![[0.0; 8]; 3];
        assert!(strip_model_from_template(&[0u8; 8], 0, std::slice::from_ref(&strip)).is_err());
        assert!(strip_model_from_template(&template(), 0, &[vec![[0.0f32; 12]; 3]]).is_err());
        let empty = empty_model(&template()).unwrap();
        assert_eq!(empty.len(), HEADER_SIZE);
        assert_eq!(submesh_ranges(&empty).unwrap(), vec![]);
        assert!(empty_model(&[0u8; 8]).is_err());
        assert!(strip_model_from_template(&template(), 1, std::slice::from_ref(&strip)).is_err());
        assert!(strip_model_from_template(&template(), 0, &[vec![[0.0; 8]; 2]]).is_err());
        assert!(strip_model_from_template(&template(), 0, &[vec![[f32::NAN; 8]; 3]]).is_err());
        let mut short = template();
        short.truncate(0x90);
        assert!(submesh_ranges(&short).is_err());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn synthetic_road_strip_creates_valid_and_roundtripping_model() {
        let left0 = [-10.0, 0.0, 0.0];
        let right0 = [10.0, 0.0, 0.0];
        let left1 = [-10.0, 0.0, 50.0];
        let right1 = [10.0, 0.0, 50.0];

        let model = GcmfModel::synthetic_road_strip(left0, right0, left1, right1).unwrap();
        assert_eq!(model.submeshes.len(), 1);
        assert_eq!(model.materials.len(), 1);
        assert_eq!(model.submeshes[0].flags & 0x0020_0000, 0x0020_0000);
        assert!(model.bounding_sphere.radius > 25.0);

        let bytes = model.to_bytes().unwrap();
        assert_eq!(&bytes[0..4], b"GCMF");

        let reparsed = GcmfModel::parse(&bytes).unwrap();
        assert_eq!(reparsed.submeshes.len(), 1);
        assert_eq!(reparsed.materials.len(), 1);
        assert_eq!(reparsed.bounding_sphere.center, model.bounding_sphere.center);
        assert_eq!(reparsed.bounding_sphere.radius, model.bounding_sphere.radius);
        assert_eq!(reparsed.opaque_payload, model.opaque_payload);

        let roundtrip_bytes = reparsed.to_bytes().unwrap();
        assert_eq!(bytes, roundtrip_bytes);
    }

    #[test]
    fn rejects_short_and_bad_magic() {
        assert!(GcmfModel::parse(&[]).is_err());
        assert!(GcmfModel::parse(&[0u8; 63]).is_err());
        assert!(GcmfModel::parse(&[0u8; 64]).is_err()); // bad magic
    }

    #[test]
    fn rejects_out_of_bounds_material_offset() {
        let left0 = [-5.0, 0.0, 0.0];
        let right0 = [5.0, 0.0, 0.0];
        let left1 = [-5.0, 0.0, 10.0];
        let right1 = [5.0, 0.0, 10.0];

        let mut bytes = GcmfModel::synthetic_road_strip(left0, right0, left1, right1)
            .unwrap()
            .to_bytes()
            .unwrap();

        // Corrupt material offset to point before submesh table
        bytes[32..36].copy_from_slice(&20u32.to_be_bytes());
        assert!(GcmfModel::parse(&bytes).is_err());

        // Corrupt material offset to point past end
        bytes[32..36].copy_from_slice(&100_000u32.to_be_bytes());
        assert!(GcmfModel::parse(&bytes).is_err());
    }

    #[test]
    fn rejects_invalid_trans_material_count_on_serialize() {
        let mut model = GcmfModel::synthetic_road_strip(
            [-5.0, 0.0, 0.0],
            [5.0, 0.0, 0.0],
            [-5.0, 0.0, 10.0],
            [5.0, 0.0, 10.0],
        )
        .unwrap();
        model.trans_material_count = 5; // more than materials.len() (1)
        assert!(model.to_bytes().is_err());
    }

    #[test]
    fn decodes_retail_skinned_and_quantized_gcmf_creatures() {
        let Some(iso) = std::env::var_os("GX_RETAIL_ISO") else {
            assert_ne!(std::env::var("GX_REQUIRE_RETAIL").ok().as_deref(), Some("1"), "GX_RETAIL_ISO is required");
            return;
        };
        let disc = crate::disc::Disc::open(std::path::Path::new(&iso)).unwrap();
        for (path, expected_names) in [
            ("bg/bg_san.gma.lz", &["SAND_BIRD_SKL0", "SAND_FISH_SKL0", "WORM_SKL0", "S_BOARD"][..]),
            ("bg/bg_big.gma.lz", &["BIGFISH01_SKL0", "FISH02", "FISH03"][..]),
        ] {
            let raw = disc.read_raw(path.as_bytes()).unwrap();
            let gma = crate::lz::decompress(&raw).unwrap();
            let models = crate::gma::named_models(&gma).unwrap();
            for &target in expected_names {
                let (_, s, e) = models
                    .iter()
                    .find(|(n, _, _)| n == target)
                    .unwrap_or_else(|| panic!("{path} missing {target}"));
                let tris = textured_triangles(&gma[*s..*e])
                    .unwrap_or_else(|err| panic!("failed decoding {path}:{target}: {err}"));
                assert!(!tris.is_empty(), "{path}:{target} decoded 0 triangles");
                assert!(
                    tris.iter().all(|(_, tri)| tri.iter().all(|(p, _)| p.iter().all(|v| v.is_finite()))),
                    "{path}:{target} had non-finite positions"
                );
                // The whole vertices are the same ones, in the same order.
                let whole = drawn_submeshes(&gma[*s..*e]).unwrap();
                let whole = whole.iter().enumerate().flat_map(|(k, (_, tris))| tris.iter().map(move |t| (k, t.map(|v| (v.position, v.uv[0])))));
                assert!(whole.eq(tris), "{path}:{target}");
                // Broken models are refused, not a crash.
                for end in (0..e - s).step_by(((e - s) / 200).max(1)) {
                    let _ = drawn_submeshes(&gma[*s..s + end]);
                    let mut bent = gma[*s..*e].to_vec();
                    bent[end] ^= 0xff;
                    let _ = drawn_submeshes(&bent);
                }
            }
        }
    }
}
