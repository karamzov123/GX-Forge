//! COLI_COURSE: per-course scene file (track curves, collision, objects,
//! triggers, fog). This module covers the GFZE01 header only; the sections it
//! points at are decoded in later milestones.

use crate::bin::{Reader, Writer};
use crate::{Error, Result};
use std::ops::Range;

/// GFZE01 header size (gfz-documentation's 0xD8 is wrong for GX; the header
/// pointer at 0x20 targets 0xE8 in all 37 retail courses).
pub const HEADER_SIZE: usize = 0xE8;

/// Stride of the `0x50`-byte records reached through TrackNode word `+0x04`,
/// proven by the retail consumers at `0x801d1454` and `0x801db4a4`.
pub const CHECKPOINT_RECORD_SIZE: usize = 0x50;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ArrayPtr {
    pub count: u32,
    pub ptr: u32,
}

impl ArrayPtr {
    fn read(r: &mut Reader, what: &'static str) -> Result<Self> {
        Ok::<Self, Error>(Self {
            count: r.u32(what)?,
            ptr: r.u32(what)?,
        })
    }

    fn write(&self, w: &mut Writer) {
        w.u32(self.count);
        w.u32(self.ptr);
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Header {
    /// Default fallback for `ColiObject.unk_108`/`unk_10C` when both are 0.0 (`fzgx` `stcoli.c:559`).
    pub unk_range: [f32; 2],                  // 0x00
    pub track_nodes: ArrayPtr,                // 0x08
    pub surface_attribute_areas: ArrayPtr,    // 0x10
    pub boost_plates_active: u32,             // 0x18, always 1 in retail (`ColiHeader.objectCount`)
    pub static_collider_meshes: u32,          // 0x1C (`ColiHeader.objects`)
    pub unk_ptr_0x20: u32,                    // 0x20, always 0xE8 in retail
    pub unknown_0x24: u32,                // 0x24, always 0xFC in retail
    pub zero_0x28: [u8; 0x20],                // 0x28
    pub dynamic_object_count: u32,            // 0x48 (`ColiHeader.sub54Count`)
    pub unk_count_0x4c: u32,                  // 0x4C
    pub unk_count_0x50: u32,                  // 0x50
    pub dynamic_objects: u32,                 // 0x54 (`ColiHeader.sub54`)
    pub unk_bool_0x58: u32,                   // 0x58, always 1 in retail
    pub unknown_colliders: ArrayPtr,          // 0x5C (`ColiHeader.rec24Count`/`rec24`, 0x24-byte records)
    pub static_objects: ArrayPtr,             // 0x64 (`ColiHeader.groupCount`/`groups`)
    pub origin_objects: ArrayPtr,             // 0x6C (`ColiHeader.wordCount`/`words`)
    /// `ColiHeader.rec70Count`/`rec70` (`stcoli.c:630`, 0x70-byte records; zero in all 37 retail courses).
    pub zero_0x74: [u32; 2],                  // 0x74
    pub circuit_type: u32,                    // 0x7C, 0 or 0x10000 in retail
    pub fog_curves: u32,                      // 0x80 (`ColiHeader.unk_80`: `ColiAnim*`, nullable)
    pub fog: u32,                             // 0x84
    /// `ColiHeader.recA0Count`/`recA0` (`stcoli.c:622`, 0xA0-byte records; zero in all 37 retail courses).
    pub zero_0x88: [u32; 2],                  // 0x88
    pub track_length: u32,                    // 0x90 (`f32*` lap length)
    pub unknown_triggers: ArrayPtr,           // 0x94
    pub visual_effect_triggers: ArrayPtr,     // 0x9C
    pub course_metadata_triggers: ArrayPtr,   // 0xA4
    pub arcade_checkpoint_triggers: ArrayPtr, // 0xAC
    pub story_object_triggers: ArrayPtr,      // 0xB4 (`ColiHeader.rec38Count`/`rec38`, 0x38-byte records)
    pub checkpoint_grid: u32,                 // 0xBC
    pub bounds: [f32; 4],                     // 0xC0
    pub grid_subdivisions: [u32; 2],          // 0xD0, always [8, 8] in retail
    pub zero_0xd8: [u8; 0x10],                // 0xD8
}

/// Decomp-verified bitflags from `fzgx/include/game/course_data.h`.
pub mod flags {
    // CourseTrackNode.flags
    pub const ROAD_FLAT: u32 = 0x1;
    pub const ROAD_CYLINDER: u32 = 0x2;
    pub const ROAD_OPEN_CYLINDER: u32 = 0x4;
    pub const ROAD_CAPSULE: u32 = 0x8;
    pub const ROAD_MODULATED: u32 = 0x10;
    pub const ROAD_OUTSIDE: u32 = 0x20;
    pub const ROAD_BRANCH: u32 = 0x40;
    pub const ROAD_NO_COLLISION: u32 = 0x80;
    pub const ROAD_LEFT_WALL_FRAME: u32 = 0x1000;
    pub const ROAD_RIGHT_WALL_FRAME: u32 = 0x2000;

    // CourseObject.flags (exact bitmasks from fzgx/include/game/course_data.h)
    /// Bit `n - 1`: drawn when the screen has `n` views (1 to 4 players).
    pub const OBJECT_VIEWS: u32 = 0xF;
    pub const OBJECT_LAPS_SHIFT: u32 = 5;
    pub const OBJECT_LAPS_MASK: u32 = 0xE0;
    pub const OBJECT_BILLBOARD: u32 = 0x300;
    pub const OBJECT_TOWARD_VIEW: u32 = 0x400;
    pub const OBJECT_NO_Z_WRITE: u32 = 0x800;
    pub const OBJECT_SKINNED: u32 = 0x1000;
    pub const OBJECT_UV_SCROLL: u32 = 0x2000; // tex0 bit of 0x1E000
    pub const OBJECT_MOVES: u32 = 0x20000;
    pub const OBJECT_TRIGGERED: u32 = 0x40000;
    pub const OBJECT_SEMI_OPAQUE: u32 = 0x80010;
    pub const OBJECT_WOBBLES: u32 = 0x100000;
    pub const OBJECT_VISIBLE: u32 = 0x800000;
    pub const OBJECT_ADD_COLOR: u32 = 0x1000000;
    pub const OBJECT_LIGHT_MASK: u32 = 0xE000000;
    pub const OBJECT_MINE_HIT: u32 = 0x2000_0000;
    pub const OBJECT_MINE_SPENT: u32 = 0x4000_0000;
    pub const OBJECT_HIDDEN: u32 = 0x8000_0000;

    // CourseVolume.flags
    pub const VOLUME_NO_MOTES: u32 = 0x1000;
    pub const VOLUME_DARK: u32 = 0x2000;
    pub const VOLUME_AREA_FOG: u32 = 0x4000;
    pub const VOLUME_ANIMATIONS_MASK: u32 = 0xFFFF_0000;

    // CourseSpawn.flags
    pub const SPAWN_SMOKE: u32 = 0x2;
    pub const SPAWN_FLAG0: u32 = 0x4000_0000;
    pub const SPAWN_ETANK: u32 = 0x8000_0000;
}

impl Header {
    /// Course animation frame range `[start, end]` (`CourseFile.start/end`).
    pub const fn course_anim_range(&self) -> [f32; 2] {
        self.unk_range
    }

    /// Pointer to `f32 min_y` (`CourseFile.min_y`): machines fall off at `*min_y - 900.0`.
    pub const fn min_y_ptr(&self) -> u32 {
        self.unknown_0x24
    }

    /// Index in `objects[]` where solid/collidable objects begin (`CourseFile.first_solid_object`).
    pub const fn first_solid_object(&self) -> u32 {
        self.unk_count_0x4c
    }

    /// Index in `objects[]` where triggered objects begin (`CourseFile.first_trigger_object`).
    pub const fn first_trigger_object(&self) -> u32 {
        self.unk_count_0x50
    }

    /// `CourseFile.model_records` (`0x5C`).
    pub const fn model_records(&self) -> ArrayPtr {
        self.unknown_colliders
    }

    /// `CourseFile.effect_volumes` (`0x94`): tunnel dark, area fog, no-motes boxes.
    pub const fn effect_volumes(&self) -> ArrayPtr {
        self.unknown_triggers
    }

    /// `CourseFile.trigger_volumes` (`0x9C`): animation-triggering boxes.
    pub const fn trigger_volumes(&self) -> ArrayPtr {
        self.visual_effect_triggers
    }

    /// `CourseFile.spawns` (`0xA4`): smoke emitters, Story E-tanks, physics flags.
    pub const fn spawns(&self) -> ArrayPtr {
        self.course_metadata_triggers
    }

    /// `CourseFile.gates` (`0xAC`): Story/sprint checkpoint gates.
    pub const fn gates(&self) -> ArrayPtr {
        self.arcade_checkpoint_triggers
    }

    /// `CourseFile.is_open` (byte `0x7D`): true for point-to-point tracks that do not loop.
    pub const fn is_open(&self) -> bool {
        ((self.circuit_type >> 16) & 0xff) != 0
    }
}

/// A header pointer and the names of fields that refer to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PointerTarget {
    pub offset: usize,
    pub references: Vec<&'static str>,
}

/// Opaque bytes beginning at a distinct pointer target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpaqueSpan {
    pub start: usize,
    pub end: usize,
    pub references: Vec<&'static str>,
}

/// A range whose extent is established by a checked format invariant.
///
/// This is deliberately separate from [`OpaqueSpan`]: an opaque span is an
/// inventory boundary, not proof that all bytes in it belong to the pointer
/// which starts the span.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnownRange {
    pub name: &'static str,
    pub start: usize,
    pub end: usize,
}

/// A distinct pointer target with more than one referring field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PointerAlias {
    pub offset: usize,
    pub references: Vec<&'static str>,
}

/// A raw field which resembles a pointer but has not been assigned a target
/// interpretation. The value is retained for diagnostics, never dereferenced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnresolvedPointerLikeField {
    pub field: &'static str,
    pub header_offset: Option<usize>,
    pub record_offset: Option<usize>,
    pub raw: u32,
    pub reason: &'static str,
}

/// Why this document cannot currently be safely relocated and serialized.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelocationBlocker {
    pub code: &'static str,
    pub detail: &'static str,
}

/// Conservative structural inventory for callers deciding whether edits can
/// be relocated. Unknown fields and bytes remain explicit; this report never
/// treats an opaque span as an ownership proof.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColiValidationReport {
    pub file_len: usize,
    pub known_ranges: Vec<KnownRange>,
    pub opaque_ranges: Vec<Range<usize>>,
    pub unowned_ranges: Vec<Range<usize>>,
    pub aliases: Vec<PointerAlias>,
    pub unresolved_pointer_like_fields: Vec<UnresolvedPointerLikeField>,
    pub relocation_blockers: Vec<RelocationBlocker>,
}

/// Lossless parsed COLI_COURSE document.
///
/// Only the header and two empirically established fixed-stride arrays are
/// interpreted. All other bytes remain opaque and are retained verbatim.
#[derive(Debug, Clone, PartialEq)]
pub struct ColiFile {
    header: Header,
    bytes: Vec<u8>,
    targets: Vec<PointerTarget>,
    spans: Vec<OpaqueSpan>,
    unowned_ranges: Vec<(usize, usize)>,
}

/// A copy-on-write transaction for conservative checkpoint-list edits.
#[derive(Debug, Clone)]
pub struct CheckpointRelocationTransaction {
    base: ColiFile,
    edits: Vec<(usize, Vec<u8>)>,
    plane_edits: Vec<(usize, [f32; 3])>,
}

impl CheckpointRelocationTransaction {
    /// Stage a raw replacement without mutating the source document.
    /// Variable-size edits are rejected because unresolved pointers and opaque
    /// span ownership make relocation unsafe until more format evidence exists.
    pub fn stage_checkpoint_list_raw(&mut self, cell: usize, raw: &[u8]) -> Result<()> {
        let original = &self.base;
        let entry = original.checkpoint_grid()?.get(cell).ok_or_else(|| {
            Error::Coli(format!(
                "checkpoint grid cell {cell} is null or out of range"
            ))
        })?;
        if raw.len() != entry.raw().len() {
            return Err(Error::Coli(format!(
                "checkpoint relocation rejected for cell {cell}: variable-length edit ({} bytes, expected {}) cannot prove all incoming references or opaque-span ownership; unresolved-pointer/ownership blockers remain",
                raw.len(),
                entry.raw().len()
            )));
        }
        if !raw.len().is_multiple_of(2) {
            return Err(Error::Coli(format!(
                "checkpoint grid cell {cell} replacement length {} is not even",
                raw.len()
            )));
        }
        self.edits.push((cell, raw.to_vec()));
        let candidate = match self.candidate_bytes() {
            Ok(candidate) => candidate,
            Err(error) => {
                self.edits.pop();
                return Err(error);
            }
        };
        let staged = match ColiFile::parse(&candidate) {
            Ok(staged) => staged,
            Err(error) => {
                self.edits.pop();
                return Err(error);
            }
        };
        if let Err(error) = staged.checkpoint_grid()?.get(cell).ok_or_else(|| {
            Error::Coli(format!(
                "checkpoint grid cell {cell} disappeared while staging"
            ))
        }) {
            self.edits.pop();
            return Err(error);
        }
        Ok(())
    }

    pub fn stage_checkpoint_list(&mut self, cell: usize, raw: &[u8]) -> Result<()> {
        self.stage_checkpoint_list_raw(cell, raw)
    }

    /// Stage one checkpoint plane position without changing the record width.
    /// The plane offset and its `d` value are derived from the proven normal;
    /// bounds are rebuilt before the edit is accepted.
    pub fn stage_checkpoint_plane_position(
        &mut self,
        node_index: usize,
        checkpoint_index: usize,
        plane: CheckpointPlaneKind,
        position: [f32; 3],
    ) -> Result<()> {
        if position.iter().any(|value| !value.is_finite()) {
            return Err(Error::Coli(
                "checkpoint plane position must contain only finite values".into(),
            ));
        }
        let original = &self.base;
        let Some(record) = original.checkpoint_record_range(node_index, checkpoint_index)? else {
            return Err(Error::Coli("checkpoint record is unavailable".into()));
        };
        let plane_base = record
            .start
            .checked_add(match plane {
                CheckpointPlaneKind::Start => 0x08,
                CheckpointPlaneKind::End => 0x24,
            })
            .ok_or_else(|| Error::Coli("checkpoint plane offset overflow".into()))?;
        let normal = original.plane_at(plane_base).normal;
        if normal.iter().any(|value| !value.is_finite()) {
            return Err(Error::Coli("checkpoint plane normal must contain only finite values".into()));
        }
        self.plane_edits.push((plane_base, position));
        let candidate = match self.candidate_bytes() {
            Ok(candidate) => candidate,
            Err(error) => {
                self.plane_edits.pop();
                return Err(error);
            }
        };
        let mut candidate = candidate;
        if let Err(error) = recompute_checkpoint_bounds(&mut candidate)
            .and_then(|_| ColiFile::parse(&candidate)?.validate_bounds())
        {
            self.plane_edits.pop();
            return Err(error);
        }
        // The candidate application recomputes `d` from this unchanged plane
        // normal; the normal check above keeps that operation finite.
        Ok(())
    }

    pub fn staged_edits(&self) -> usize {
        self.edits.len() + self.plane_edits.len()
    }

    pub fn candidate_bytes(&self) -> Result<Vec<u8>> {
        let mut candidate = self.base.bytes.clone();
        for (cell, raw) in &self.edits {
            apply_checkpoint_edit_in_place(&mut candidate, *cell, raw)?;
        }
        for (base, position) in &self.plane_edits {
            apply_checkpoint_plane_position(&mut candidate, *base, *position)?;
        }
        recompute_checkpoint_bounds(&mut candidate)?;
        Ok(candidate)
    }

    /// Reparse and validate the candidate, then publish all bytes and derived
    /// metadata in one replacement. Any error leaves `target` unchanged.
    pub fn commit(self, target: &mut ColiFile) -> Result<()> {
        if target.bytes != self.base.bytes {
            return Err(Error::Coli(
                "checkpoint transaction is stale: live file changed since begin".into(),
            ));
        }
        let candidate = self.candidate_bytes()?;
        let rebuilt = ColiFile::parse(&candidate)?;
        rebuilt.checkpoint_grid()?;
        rebuilt.validate_track_node_references()?;
        rebuilt.validate_dynamic_object_static_references()?;
        rebuilt.validation_report()?;
        *target = rebuilt;
        Ok(())
    }

    /// Discard staged edits; the source document was never mutated.
    pub fn rollback(self) {}
}

/// Convert a file-derived `u32` to `usize`, naming the field on failure.
fn usize_of(value: u32, what: impl std::fmt::Display) -> Result<usize> {
    usize::try_from(value).map_err(|_| Error::Coli(format!("{what} does not fit usize")))
}

fn apply_checkpoint_plane_position(
    bytes: &mut [u8],
    base: usize,
    position: [f32; 3],
) -> Result<()> {
    let end = base
        .checked_add(0x1c)
        .ok_or_else(|| Error::Coli("checkpoint plane offset overflow".into()))?;
    if end > bytes.len() {
        return Err(Error::Coli("checkpoint plane exceeds file size".into()));
    }
    let mut normal = [0.0; 3];
    for (index, value) in normal.iter_mut().enumerate() {
        let offset = base + 0x04 + index * 4;
        *value = f32::from_be_bytes(
            bytes[offset..offset + 4]
                .try_into()
                .map_err(|_| Error::Coli("checkpoint plane normal is truncated".into()))?,
        );
    }
    let d = -(normal[0] * position[0] + normal[1] * position[1] + normal[2] * position[2]);
    if !d.is_finite() {
        return Err(Error::Coli("checkpoint plane distance must be finite".into()));
    }
    bytes[base..base + 4].copy_from_slice(&d.to_be_bytes());
    for (index, value) in position.iter().enumerate() {
        let offset = base + 0x10 + index * 4;
        bytes[offset..offset + 4].copy_from_slice(&value.to_be_bytes());
    }
    Ok(())
}

/// Rewrite the header checkpoint bounds (`+0xc0..+0xd0`) from the checkpoint
/// plane positions and the existing grid subdivisions.
pub fn recompute_checkpoint_bounds(bytes: &mut [u8]) -> Result<()> {
    let file = ColiFile::parse(bytes)?;
    let positions = file.checkpoint_plane_positions()?;
    let Some(first) = positions.first() else {
        return Ok(());
    };
    let [sub_x, sub_z] = file.header.grid_subdivisions;
    let (mut min_x, mut max_x) = (first[0], first[0]);
    let (mut min_z, mut max_z) = (first[2], first[2]);
    for position in &positions {
        min_x = min_x.min(position[0]);
        max_x = max_x.max(position[0]);
        min_z = min_z.min(position[2]);
        max_z = max_z.max(position[2]);
    }
    let expected = [
        min_x,
        min_z,
        (max_x - min_x) / sub_x as f32,
        (max_z - min_z) / sub_z as f32,
    ];
    for (index, value) in expected.iter().enumerate() {
        let offset = 0xc0 + index * 4;
        bytes[offset..offset + 4].copy_from_slice(&value.to_be_bytes());
    }
    Ok(())
}

fn apply_checkpoint_edit_in_place(bytes: &mut [u8], cell: usize, raw: &[u8]) -> Result<()> {
    let file = ColiFile::parse(bytes)?;
    let entry = file.checkpoint_grid()?.get(cell).ok_or_else(|| {
        Error::Coli(format!(
            "checkpoint grid cell {cell} is null or out of range"
        ))
    })?;
    if raw.len() != entry.raw().len() {
        return Err(Error::Coli("checkpoint edit changed list length".into()));
    }
    let offset = usize_of(entry.raw_offset(), "checkpoint list offset")?;
    bytes[offset..offset + raw.len()].copy_from_slice(raw);
    Ok(())
}

/// A byte-preserving track-node record. Its fields are intentionally opaque.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TrackNode {
    raw: [u8; 12],
}

/// Read-only semantic view of the two retail checkpoint connection bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TrackNodeCheckpointConnectionFlags {
    pub connect_to_track_in: bool,
    pub connect_to_track_out: bool,
}

/// One checkpoint boundary plane, satisfying `dot(normal, x) + d == 0`.
///
/// `position` is a world-space point on the plane: component 0 is X,
/// 1 is vertical, 2 is Z.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CheckpointPlane {
    pub d: f32,
    pub normal: [f32; 3],
    pub position: [f32; 3],
}

/// Select one of the two proven boundary planes in a checkpoint record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckpointPlaneKind {
    Start,
    End,
}

/// Read-only checkpoint distance markers proven by retail interpolation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TrackNodeCheckpointDistanceRange {
    pub start_distance: f32,
    pub end_distance: f32,
}

/// The two track-node words that are only known to be file-relative
/// references. Their targets are intentionally not interpreted as structures.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrackNodeReferenceField {
    RawFileRelativeReference0x04,
    RawFileRelativeReference0x08,
}

/// A diagnostic track-node reference, retaining its raw big-endian value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TrackNodeReference {
    pub node_index: usize,
    pub field: TrackNodeReferenceField,
    pub raw_file_relative_offset: u32,
}

impl TrackNode {
    pub const SIZE: usize = 12;
    pub fn from_raw(raw: [u8; Self::SIZE]) -> Self {
        Self { raw }
    }
    pub fn raw(&self) -> &[u8; Self::SIZE] {
        &self.raw
    }
    pub fn into_raw(self) -> [u8; Self::SIZE] {
        self.raw
    }

    /// Number of fixed-stride records referenced by this node.
    pub fn checkpoint_count(&self) -> u32 {
        u32::from_be_bytes(self.raw[0..4].try_into().expect("fixed-size slice"))
    }

    /// Diagnostic raw big-endian word at byte offset 0x04.
    pub fn raw_file_relative_reference_0x04(&self) -> u32 {
        u32::from_be_bytes(self.raw[4..8].try_into().expect("fixed-size slice"))
    }

    /// Diagnostic raw big-endian word at byte offset 0x08.
    pub fn raw_file_relative_reference_0x08(&self) -> u32 {
        u32::from_be_bytes(self.raw[8..12].try_into().expect("fixed-size slice"))
    }

    pub fn raw_file_relative_reference(&self, field: TrackNodeReferenceField) -> u32 {
        match field {
            TrackNodeReferenceField::RawFileRelativeReference0x04 => {
                self.raw_file_relative_reference_0x04()
            }
            TrackNodeReferenceField::RawFileRelativeReference0x08 => {
                self.raw_file_relative_reference_0x08()
            }
        }
    }
}
/// A byte-preserving surface-attribute-area record. Its fields are opaque.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SurfaceAttributeArea {
    raw: [u8; 20],
}

impl SurfaceAttributeArea {
    pub const SIZE: usize = 20;
    pub fn from_raw(raw: [u8; Self::SIZE]) -> Self {
        Self { raw }
    }
    pub fn raw(&self) -> &[u8; Self::SIZE] {
        &self.raw
    }
    pub fn into_raw(self) -> [u8; Self::SIZE] {
        self.raw
    }

    fn f32_at(&self, offset: usize) -> f32 {
        let bytes: [u8; 4] = self.raw[offset..offset + 4]
            .try_into()
            .expect("fixed-size surface attribute field");
        f32::from_be_bytes(bytes)
    }

    /// Inclusive start distance along the track, in course units.
    pub fn start_distance(&self) -> f32 {
        self.f32_at(0x00)
    }

    /// End distance along the track, in course units.
    pub fn end_distance(&self) -> f32 {
        self.f32_at(0x04)
    }

    /// Start of the lateral range, in course units.
    pub fn lateral_start(&self) -> f32 {
        self.f32_at(0x08)
    }

    /// End of the lateral range, in course units.
    pub fn lateral_end(&self) -> f32 {
        self.f32_at(0x0c)
    }

    /// AI surface-attribute type byte at record offset 0x10.
    pub fn surface_type(&self) -> u8 {
        self.raw[0x10]
    }

    /// AI branch byte at record offset 0x11.
    pub fn branch(&self) -> u8 {
        self.raw[0x11]
    }

    /// Whether this record terminates the AI surface-attribute table.
    pub fn is_sentinel(&self) -> bool {
        self.end_distance() <= -1.0
    }
}

/// Checked, immutable fixed-record view over a byte slice.
#[derive(Debug, Clone, Copy)]
pub struct FixedRecords<'a, const N: usize> {
    bytes: &'a [u8],
}

impl<'a, const N: usize> FixedRecords<'a, N> {
    fn new(bytes: &'a [u8]) -> Self {
        debug_assert!(bytes.len().is_multiple_of(N));
        Self { bytes }
    }
    pub fn len(&self) -> usize {
        self.bytes.len() / N
    }
    pub fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }
    pub fn get(&self, index: usize) -> Option<&'a [u8; N]> {
        let start = index.checked_mul(N)?;
        self.bytes
            .get(start..start.checked_add(N)?)?
            .try_into()
            .ok()
    }
    pub fn iter(&self) -> impl ExactSizeIterator<Item = &'a [u8; N]> + DoubleEndedIterator {
        self.bytes.as_chunks::<N>().0.iter()
    }
}

/// Checked mutable fixed-record view over a byte slice.
#[derive(Debug)]
pub struct FixedRecordsMut<'a, const N: usize> {
    bytes: &'a mut [u8],
}

impl<'a, const N: usize> FixedRecordsMut<'a, N> {
    fn new(bytes: &'a mut [u8]) -> Self {
        debug_assert!(bytes.len().is_multiple_of(N));
        Self { bytes }
    }
    pub fn len(&self) -> usize {
        self.bytes.len() / N
    }
    pub fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }
    pub fn get(&self, index: usize) -> Option<&[u8; N]> {
        let start = index.checked_mul(N)?;
        self.bytes
            .get(start..start.checked_add(N)?)?
            .try_into()
            .ok()
    }
    pub fn replace_raw(&mut self, index: usize, raw: &[u8]) -> Result<()> {
        if raw.len() != N {
            return Err(Error::Coli(format!(
                "record has {} bytes, expected {N}",
                raw.len()
            )));
        }
        let start = index
            .checked_mul(N)
            .filter(|&start| {
                start
                    .checked_add(N)
                    .is_some_and(|end| end <= self.bytes.len())
            })
            .ok_or_else(|| Error::Coli(format!("record index {index} out of bounds")))?;
        self.bytes[start..start + N].copy_from_slice(raw);
        Ok(())
    }
    pub fn iter(&self) -> impl ExactSizeIterator<Item = &[u8; N]> + DoubleEndedIterator {
        self.bytes.as_chunks::<N>().0.iter()
    }
}

pub type StaticObjects<'a> = FixedRecords<'a, 16>;
pub type StaticObjectsMut<'a> = FixedRecordsMut<'a, 16>;
/// Opaque 36-byte records observed in the non-null retail
/// `unknown_colliders` array (COLI_COURSE25: six records spanning 0xD8 bytes).
pub type UnknownColliders<'a> = FixedRecords<'a, 36>;
pub type UnknownCollidersMut<'a> = FixedRecordsMut<'a, 36>;
/// Opaque 64-byte dynamic-object records. Retail evidence shows the counted
/// records precede a variable-size trailer, so the view is deliberately
/// bounded by the count rather than consuming the whole pointer span.
pub type DynamicObjects<'a> = FixedRecords<'a, 64>;
pub type DynamicObjectsMut<'a> = FixedRecordsMut<'a, 64>;

/// Opaque fog data: retail evidence establishes exactly one 0x24-byte record.
pub type Fog<'a> = FixedRecords<'a, 0x24>;
pub type FogMut<'a> = FixedRecordsMut<'a, 0x24>;

/// Opaque 0x24-byte trigger records. Their arrays are bounded by count * 0x24.
pub type UnknownTriggers<'a> = FixedRecords<'a, 0x24>;
pub type UnknownTriggersMut<'a> = FixedRecordsMut<'a, 0x24>;
pub type VisualEffectTriggers<'a> = FixedRecords<'a, 0x24>;
pub type VisualEffectTriggersMut<'a> = FixedRecordsMut<'a, 0x24>;
pub type CourseMetadataTriggers<'a> = FixedRecords<'a, 0x24>;
pub type CourseMetadataTriggersMut<'a> = FixedRecordsMut<'a, 0x24>;
pub type ArcadeCheckpointTriggers<'a> = FixedRecords<'a, 0x24>;
pub type ArcadeCheckpointTriggersMut<'a> = FixedRecordsMut<'a, 0x24>;
/// Animated story/course trigger records (`0x38` bytes each, proven by
/// `coli_relocation.rs` and `fzgx` `phys.c:1280`, with optional `ColiAnim*` at `+0x10`).
pub type StoryObjectTriggers<'a> = FixedRecords<'a, 0x38>;
pub type StoryObjectTriggersMut<'a> = FixedRecordsMut<'a, 0x38>;

/// A byte-preserving dynamic-object record. Only its word at offset 0x08 is
/// known to be a reference to a static-object record; all other bytes remain
/// opaque.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DynamicObject {
    raw: [u8; 64],
}

impl DynamicObject {
    pub const SIZE: usize = 64;

    pub fn from_raw(raw: [u8; Self::SIZE]) -> Self {
        Self { raw }
    }

    pub fn raw(&self) -> &[u8; Self::SIZE] {
        &self.raw
    }

    pub fn into_raw(self) -> [u8; Self::SIZE] {
        self.raw
    }

    /// Raw big-endian file-relative pointer at dynamic-record offset 0x08.
    pub fn raw_file_relative_reference_0x08(&self) -> u32 {
        u32::from_be_bytes(self.raw[8..12].try_into().expect("fixed-size slice"))
    }

    /// Alias emphasizing the proven static-object target.
    pub fn raw_static_object_reference(&self) -> u32 {
        self.raw_file_relative_reference_0x08()
    }
}

/// A checked dynamic-object reference to a static-object record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DynamicObjectStaticReference {
    pub dynamic_object_index: usize,
    raw: u32,
    static_object_index: usize,
}

impl DynamicObjectStaticReference {
    pub fn raw(&self) -> u32 {
        self.raw
    }

    pub fn raw_file_relative_offset(&self) -> u32 {
        self.raw
    }

    pub fn static_object_index(&self) -> usize {
        self.static_object_index
    }
}
pub struct TrackNodes<'a>(FixedRecords<'a, 12>);
pub struct TrackNodesMut<'a>(FixedRecordsMut<'a, 12>);
pub struct SurfaceAttributeAreas<'a>(FixedRecords<'a, 20>);

/// One origin-object entry. The value is retained exactly as its big-endian
/// file-relative pointer; `static_object_index` is the only interpretation
/// made by the checked view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OriginObjectPointer {
    raw: u32,
    static_object_index: usize,
}

impl OriginObjectPointer {
    pub fn raw(&self) -> u32 {
        self.raw
    }

    pub fn raw_file_relative_offset(&self) -> u32 {
        self.raw
    }

    pub fn static_object_index(&self) -> usize {
        self.static_object_index
    }
}

/// Checked view over the origin-object pointer array. Every entry is a
/// big-endian u32 pointing at the start of one static-object record.
#[derive(Debug, Clone)]
pub struct OriginObjects<'a> {
    bytes: &'a [u8],
    pointers: Vec<OriginObjectPointer>,
}

impl<'a> OriginObjects<'a> {
    fn new(bytes: &'a [u8], static_start: usize, static_count: usize) -> Result<Self> {
        let mut pointers = Vec::new();
        pointers.try_reserve(bytes.len() / 4).map_err(|e| {
            Error::Coli(format!(
                "origin_objects pointer view allocation failed: {e}"
            ))
        })?;
        for (entry, raw) in bytes.as_chunks::<4>().0.iter().enumerate() {
            let offset = u32::from_be_bytes(*raw);
            let offset = usize::try_from(offset).map_err(|_| {
                Error::Coli(format!(
                    "origin_objects entry {entry} pointer does not fit usize"
                ))
            })?;
            let relative = offset.checked_sub(static_start).ok_or_else(|| {
                Error::Coli(format!(
                    "origin_objects entry {entry} pointer {offset:#x} is before static_objects"
                ))
            })?;
            if !relative.is_multiple_of(16) {
                return Err(Error::Coli(format!(
                    "origin_objects entry {entry} pointer {offset:#x} is not a static-object record start"
                )));
            }
            let index = relative / 16;
            if index >= static_count {
                return Err(Error::Coli(format!(
                    "origin_objects entry {entry} pointer {offset:#x} is outside static_objects"
                )));
            }
            pointers.push(OriginObjectPointer {
                raw: u32::from_be_bytes(*raw),
                static_object_index: index,
            });
        }
        Ok(Self { bytes, pointers })
    }

    pub fn len(&self) -> usize {
        self.pointers.len()
    }
    pub fn is_empty(&self) -> bool {
        self.pointers.is_empty()
    }
    pub fn raw_bytes(&self) -> &'a [u8] {
        self.bytes
    }
    pub fn get(&self, index: usize) -> Option<OriginObjectPointer> {
        self.pointers.get(index).copied()
    }
    pub fn iter(
        &self,
    ) -> impl ExactSizeIterator<Item = OriginObjectPointer> + DoubleEndedIterator + '_ {
        self.pointers.iter().copied()
    }
}
/// Checked immutable view over the proven 64-cell checkpoint grid.
#[derive(Debug, Clone)]
pub struct CheckpointGrid<'a> {
    table: &'a [u8],
    entries: Vec<Option<CheckpointGridEntry<'a>>>,
}

/// One non-null checkpoint-grid cell. The raw list includes its `0xFFFF`
/// terminator so serialization remains entirely owned by `ColiFile`.
#[derive(Debug, Clone, Copy)]
pub struct CheckpointGridEntry<'a> {
    raw_offset: u32,
    raw: &'a [u8],
}

impl<'a> CheckpointGridEntry<'a> {
    pub fn raw_offset(&self) -> u32 {
        self.raw_offset
    }

    pub fn raw(&self) -> &'a [u8] {
        self.raw
    }

    pub fn indices(&self) -> impl ExactSizeIterator<Item = u16> + 'a {
        self.raw[..self.raw.len() - 2]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|bytes| u16::from_be_bytes(*bytes))
    }
}

impl<'a> CheckpointGrid<'a> {
    pub const CELL_COUNT: usize = 64;
    pub const TABLE_SIZE: usize = Self::CELL_COUNT * 4;

    pub fn len(&self) -> usize {
        Self::CELL_COUNT
    }

    pub fn is_empty(&self) -> bool {
        false
    }

    pub fn table_bytes(&self) -> &'a [u8] {
        self.table
    }

    pub fn get(&self, cell: usize) -> Option<CheckpointGridEntry<'a>> {
        self.entries.get(cell).copied().flatten()
    }

    pub fn iter(&self) -> impl ExactSizeIterator<Item = Option<CheckpointGridEntry<'a>>> + '_ {
        self.entries.iter().copied()
    }
}

pub struct SurfaceAttributeAreasMut<'a>(FixedRecordsMut<'a, 20>);

impl<'a> SurfaceAttributeAreasMut<'a> {
    fn set_f32(&mut self, index: usize, offset: usize, value: f32) -> Result<()> {
        if !value.is_finite() {
            return Err(Error::Coli(format!(
                "surface attribute area {index} value {value} must be finite"
            )));
        }
        let mut raw = *self
            .0
            .get(index)
            .ok_or_else(|| Error::Coli(format!("surface attribute area {index} out of bounds")))?;
        raw[offset..offset + 4].copy_from_slice(&value.to_be_bytes());
        self.0.replace_raw(index, &raw)
    }

    /// Replace the start distance without changing the record width.
    pub fn set_start_distance(&mut self, index: usize, value: f32) -> Result<()> {
        self.set_f32(index, 0x00, value)
    }

    /// Replace the end distance without changing the record width.
    pub fn set_end_distance(&mut self, index: usize, value: f32) -> Result<()> {
        self.set_f32(index, 0x04, value)
    }

    /// Replace the start of the lateral range without changing the record width.
    pub fn set_lateral_start(&mut self, index: usize, value: f32) -> Result<()> {
        self.set_f32(index, 0x08, value)
    }

    /// Replace the end of the lateral range without changing the record width.
    pub fn set_lateral_end(&mut self, index: usize, value: f32) -> Result<()> {
        self.set_f32(index, 0x0c, value)
    }
}

macro_rules! typed_view {
    ($view:ident, $inner:ident, $record:ident) => {
        impl<'a> $view<'a> {
            fn new(bytes: &'a [u8]) -> Self {
                Self(FixedRecords::new(bytes))
            }
            pub fn len(&self) -> usize {
                self.0.len()
            }
            pub fn is_empty(&self) -> bool {
                self.0.is_empty()
            }
            pub fn get(&self, index: usize) -> Option<$record> {
                self.0.get(index).map(|raw| $record::from_raw(*raw))
            }
            pub fn iter(&self) -> impl ExactSizeIterator<Item = $record> + DoubleEndedIterator {
                self.0.iter().map(|raw| $record::from_raw(*raw))
            }
        }
        impl<'a> $inner<'a> {
            fn new(bytes: &'a mut [u8]) -> Self {
                Self(FixedRecordsMut::new(bytes))
            }
            pub fn len(&self) -> usize {
                self.0.len()
            }
            pub fn is_empty(&self) -> bool {
                self.0.is_empty()
            }
            pub fn get(&self, index: usize) -> Option<$record> {
                self.0.get(index).map(|raw| $record::from_raw(*raw))
            }
            pub fn replace_raw(&mut self, index: usize, raw: &[u8]) -> Result<()> {
                self.0.replace_raw(index, raw)
            }
            pub fn iter(&self) -> impl ExactSizeIterator<Item = $record> + DoubleEndedIterator {
                self.0.iter().map(|raw| $record::from_raw(*raw))
            }
        }
    };
}

typed_view!(TrackNodes, TrackNodesMut, TrackNode);
typed_view!(SurfaceAttributeAreas, SurfaceAttributeAreasMut, SurfaceAttributeArea);

macro_rules! trigger_views {
    ($bytes:ident, $view:ident, $view_mut:ident, $pair:ident, $name:literal) => {
        pub fn $bytes(&self) -> Result<&[u8]> {
            self.fixed_array_bytes($name, self.header.$pair, 0x24)
        }
        pub fn $view(&self) -> Result<FixedRecords<'_, 0x24>> {
            Ok(FixedRecords::new(self.$bytes()?))
        }
        pub fn $view_mut(&mut self) -> Result<FixedRecordsMut<'_, 0x24>> {
            let range = self.fixed_array_range($name, self.header.$pair, 0x24)?;
            Ok(FixedRecordsMut::new(&mut self.bytes[range]))
        }
    };
}

impl ColiFile {
    /// Parse a complete, decompressed COLI_COURSE file.
    pub fn parse(data: &[u8]) -> Result<Self> {
        let header = Header::from_bytes(data)?;
        header
            .validate(data.len())
            .map_err(|e| e.context("COLI_COURSE"))?;
        let mut refs: Vec<(&'static str, usize)> = header
            .pointers()
            .into_iter()
            .map(|(name, ptr)| (name, ptr as usize))
            .chain(
                header
                    .array_ptrs()
                    .into_iter()
                    .filter(|(_, pair)| pair.ptr != 0)
                    .map(|(name, pair)| (name, pair.ptr as usize)),
            )
            .collect();
        refs.sort_unstable_by_key(|&(_, offset)| offset);
        let mut targets: Vec<PointerTarget> = Vec::new();
        for (name, offset) in refs {
            match targets.last_mut() {
                Some(target) if target.offset == offset => {
                    target.references.push(name);
                    continue;
                }
                _ => {}
            }
            targets.push(PointerTarget {
                offset,
                references: vec![name],
            });
        }
        let spans = targets
            .iter()
            .enumerate()
            .map(|(i, target)| OpaqueSpan {
                start: target.offset,
                end: targets.get(i + 1).map_or(data.len(), |next| next.offset),
                references: target.references.clone(),
            })
            .collect();
        let mut unowned_ranges = Vec::new();
        if let Some(first) = targets.first() {
            if first.offset > HEADER_SIZE {
                unowned_ranges.push((HEADER_SIZE, first.offset));
            }
        } else if data.len() > HEADER_SIZE {
            unowned_ranges.push((HEADER_SIZE, data.len()));
        }
        Ok(Self {
            header,
            bytes: data.to_vec(),
            targets,
            spans,
            unowned_ranges,
        })
    }

    /// Course length along the track, the big-endian f32 at the header
    /// `track_length` (0x90) offset, which is the end of the track-node array.
    ///
    /// Evidence: main.rel `fn_1_8A1B4` (text 0x8ACB8) loads `hdr->0x90` as a
    /// pointer and stores the f32 it points to at per-racer track state
    /// `+0xFC` beside progress `+0x100`; `fn_1_C4ABC` subtracts progress from
    /// it. All 37 retail courses hold 6,662–46,850 there.
    pub fn track_length_value(&self) -> Result<f32> {
        let range = self.track_length_value_range()?;
        let bytes: [u8; 4] = self.bytes[range]
            .try_into()
            .map_err(|_| Error::Coli("track length value is not 4 bytes".into()))?;
        Ok(f32::from_be_bytes(bytes))
    }

    /// Replace the course length f32 in place (finite and positive only).
    pub fn set_track_length_value(&mut self, value: f32) -> Result<()> {
        if !value.is_finite() || value <= 0.0 {
            return Err(Error::Coli(format!(
                "track length {value} must be finite and positive"
            )));
        }
        let range = self.track_length_value_range()?;
        self.bytes[range].copy_from_slice(&value.to_be_bytes());
        Ok(())
    }

    fn track_length_value_range(&self) -> Result<std::ops::Range<usize>> {
        let start = usize_of(self.header.track_length, "track_length offset")?;
        let end = start
            .checked_add(4)
            .filter(|end| *end <= self.bytes.len())
            .ok_or_else(|| {
                Error::Coli(format!(
                    "track length value at {start:#x} exceeds file size {:#x}",
                    self.bytes.len()
                ))
            })?;
        Ok(start..end)
    }

    /// Alias for callers that use the format modules' `from_bytes` convention.
    pub fn from_bytes(data: &[u8]) -> Result<Self> {
        Self::parse(data)
    }

    /// Begin a copy-on-write transaction from these exact bytes.
    pub fn begin_checkpoint_transaction(&self) -> CheckpointRelocationTransaction {
        CheckpointRelocationTransaction {
            base: self.clone(),
            edits: Vec::new(),
            plane_edits: Vec::new(),
        }
    }

    pub fn header(&self) -> &Header {
        &self.header
    }

    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    pub fn len(&self) -> usize {
        self.bytes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }

    pub fn pointer_targets(&self) -> &[PointerTarget] {
        &self.targets
    }

    pub fn opaque_spans(&self) -> &[OpaqueSpan] {
        &self.spans
    }

    pub fn unowned_ranges(&self) -> &[(usize, usize)] {
        &self.unowned_ranges
    }

    /// Return the evidence-backed checkpoint-grid span.
    ///
    /// The end is the next distinct proven pointer target (or the end of the
    /// file); no checkpoint-grid record layout is inferred.
    pub fn checkpoint_grid_range(&self) -> Result<Range<usize>> {
        let pointer = usize_of(self.header.checkpoint_grid, "checkpoint_grid pointer")?;
        if pointer == 0 {
            return Err(Error::Coli("checkpoint_grid pointer is null".into()));
        }
        self.spans
            .iter()
            .find(|span| span.start == pointer && span.references.contains(&"checkpoint_grid"))
            .map(|span| span.start..span.end)
            .ok_or_else(|| Error::Coli("checkpoint_grid span is not available".into()))
    }

    /// Decode the proven 64-entry checkpoint grid without taking ownership of
    /// or mutating any variable-size list bytes.
    pub fn checkpoint_grid(&self) -> Result<CheckpointGrid<'_>> {
        let span = self.checkpoint_grid_range()?;
        let table_end = span
            .start
            .checked_add(CheckpointGrid::TABLE_SIZE)
            .filter(|&end| end <= self.bytes.len())
            .ok_or_else(|| Error::Coli("checkpoint_grid table exceeds file".into()))?;
        let table = &self.bytes[span.start..table_end];
        let track_count = usize_of(self.header.track_nodes.count, "track_nodes count")?;
        let mut entries = Vec::with_capacity(CheckpointGrid::CELL_COUNT);
        let mut ranges: Vec<(usize, usize)> = Vec::new();
        for cell in 0..CheckpointGrid::CELL_COUNT {
            let table_offset = cell * 4;
            let raw_offset = u32::from_be_bytes(
                table[table_offset..table_offset + 4]
                    .try_into()
                    .expect("fixed-size checkpoint table entry"),
            );
            if raw_offset == 0 {
                entries.push(None);
                continue;
            }
            let start = usize::try_from(raw_offset).map_err(|_| {
                Error::Coli(format!(
                    "checkpoint grid cell {cell} pointer does not fit usize"
                ))
            })?;
            let list_limit = if start < span.start {
                span.start
            } else {
                span.end
            };
            if start < HEADER_SIZE
                || start >= span.end
                || (start >= span.start && start < table_end)
                || !start.is_multiple_of(2)
            {
                return Err(Error::Coli(format!(
                    "checkpoint grid cell {cell} list pointer {start:#x} is outside the table-adjacent list areas or is unaligned"
                )));
            }
            let mut cursor = start;
            let mut previous = None;
            let list_end = loop {
                let end = cursor
                    .checked_add(2)
                    .filter(|&end| end <= list_limit)
                    .ok_or_else(|| {
                        Error::Coli(format!(
                            "checkpoint grid cell {cell} list has no terminator within grid span"
                        ))
                    })?;
                let value =
                    u16::from_be_bytes(self.bytes[cursor..end].try_into().map_err(|_| {
                        Error::Coli(format!("checkpoint grid cell {cell} has truncated u16"))
                    })?);
                cursor = end;
                if value == 0xffff {
                    break cursor;
                }
                if usize::from(value) >= track_count {
                    return Err(Error::Coli(format!(
                        "checkpoint grid cell {cell} index {value} is outside track_nodes count {track_count}"
                    )));
                }
                if previous.is_some_and(|last| value <= last) {
                    return Err(Error::Coli(format!(
                        "checkpoint grid cell {cell} indices are not strictly increasing"
                    )));
                }
                previous = Some(value);
            };
            for &(other_start, other_end) in &ranges {
                if start < other_end
                    && other_start < list_end
                    && (start != other_start || list_end != other_end)
                {
                    return Err(Error::Coli(format!(
                        "checkpoint grid cell {cell} list partially overlaps another list"
                    )));
                }
            }
            ranges.push((start, list_end));
            entries.push(Some(CheckpointGridEntry {
                raw_offset,
                raw: &self.bytes[start..list_end],
            }));
        }
        Ok(CheckpointGrid { table, entries })
    }

    /// Replace one checkpoint list without changing its offset or length.
    ///
    /// The operation is transactional: every grid list is revalidated after
    /// the bytes are written, and the original bytes are restored on failure.
    /// Exact aliases therefore observe the same replacement naturally.
    pub fn replace_checkpoint_list_raw(&mut self, cell: usize, raw: &[u8]) -> Result<()> {
        let (offset, len) = {
            let grid = self.checkpoint_grid()?;
            let entry = grid.get(cell).ok_or_else(|| {
                Error::Coli(format!(
                    "checkpoint grid cell {cell} is null or out of range"
                ))
            })?;
            (
                usize_of(entry.raw_offset(), "checkpoint list offset")?,
                entry.raw().len(),
            )
        };
        if raw.len() != len || !raw.len().is_multiple_of(2) {
            return Err(Error::Coli(format!(
                "checkpoint grid cell {cell} replacement length {} does not match {len}",
                raw.len()
            )));
        }
        let mut old = Vec::new();
        old.try_reserve(len)
            .map_err(|e| Error::Coli(format!("checkpoint list backup allocation failed: {e}")))?;
        old.extend_from_slice(&self.bytes[offset..offset + len]);
        self.bytes[offset..offset + len].copy_from_slice(raw);
        if let Err(error) = self.checkpoint_grid() {
            self.bytes[offset..offset + len].copy_from_slice(&old);
            return Err(error.context(format!("COLI_COURSE.checkpoint_grid.cell[{cell}]")));
        }
        Ok(())
    }
    /// Validate the two raw file-relative words in every track node.
    pub fn validate_track_node_references(&self) -> Result<()> {
        let grid = self.checkpoint_grid_range()?;
        for (node_index, node) in self.track_nodes()?.iter().enumerate() {
            for field in [
                TrackNodeReferenceField::RawFileRelativeReference0x04,
                TrackNodeReferenceField::RawFileRelativeReference0x08,
            ] {
                let offset = node.raw_file_relative_reference(field);
                let offset = usize::try_from(offset).map_err(|_| {
                    Error::Coli(format!(
                        "track node {node_index} {field:?} reference does not fit usize"
                    ))
                })?;
                if !grid.contains(&offset) {
                    return Err(Error::Coli(format!(
                        "track node {node_index} {field:?} reference {offset:#x} is outside checkpoint_grid span {:#x}..{:#x}",
                        grid.start, grid.end
                    )));
                }
                if field == TrackNodeReferenceField::RawFileRelativeReference0x04
                    && self.checked_file_relative_range(node.raw_file_relative_reference(field), 0x48).is_none()
                {
                    return Err(Error::Coli(format!(
                        "track node {node_index} {field:?} target does not contain the proven 0x48-byte consumer range"
                    )));
                }
            }
        }
        Ok(())
    }

    pub fn static_objects_bytes(&self) -> Result<&[u8]> {
        self.fixed_array_bytes("static_objects", self.header.static_objects, 16)
    }

    pub fn static_objects(&self) -> Result<StaticObjects<'_>> {
        Ok(FixedRecords::new(self.static_objects_bytes()?))
    }

    /// Raw bytes for the opaque 36-byte `unknown_colliders` records.
    pub fn unknown_colliders_bytes(&self) -> Result<&[u8]> {
        self.fixed_array_bytes("unknown_colliders", self.header.unknown_colliders, 36)
    }

    pub fn unknown_colliders(&self) -> Result<UnknownColliders<'_>> {
        Ok(FixedRecords::new(self.unknown_colliders_bytes()?))
    }

    pub fn unknown_colliders_mut(&mut self) -> Result<UnknownCollidersMut<'_>> {
        let range =
            self.fixed_array_range("unknown_colliders", self.header.unknown_colliders, 36)?;
        Ok(FixedRecordsMut::new(&mut self.bytes[range]))
    }

    /// Raw bytes for the counted dynamic-object records. Bytes after the
    /// records remain opaque trailer data and are not included in this view.
    pub fn dynamic_objects_bytes(&self) -> Result<&[u8]> {
        let range = self.dynamic_objects_range()?;
        Ok(&self.bytes[range])
    }

    pub fn dynamic_objects(&self) -> Result<DynamicObjects<'_>> {
        Ok(FixedRecords::new(self.dynamic_objects_bytes()?))
    }

    pub fn dynamic_object(&self, index: usize) -> Result<Option<DynamicObject>> {
        Ok(self
            .dynamic_objects()?
            .get(index)
            .map(|raw| DynamicObject::from_raw(*raw)))
    }

    /// Resolve only the dynamic-record word at offset 0x08 as a static-object
    /// record pointer. A null word is an absent reference; no other dynamic
    /// record words or trailer bytes are interpreted.
    pub fn dynamic_object_static_reference(
        &self,
        index: usize,
    ) -> Result<Option<DynamicObjectStaticReference>> {
        let Some(object) = self.dynamic_object(index)? else {
            return Ok(None);
        };
        let raw = object.raw_static_object_reference();
        if raw == 0 {
            return Ok(None);
        }
        let static_range =
            self.fixed_array_range("static_objects", self.header.static_objects, 16)?;
        let target = usize::try_from(raw).map_err(|_| {
            Error::Coli(format!(
                "dynamic object {index} static reference does not fit usize"
            ))
        })?;
        let relative = target.checked_sub(static_range.start).ok_or_else(|| {
            Error::Coli(format!(
                "dynamic object {index} static reference {target:#x} is before static_objects"
            ))
        })?;
        if !relative.is_multiple_of(16) {
            return Err(Error::Coli(format!(
                "dynamic object {index} static reference {target:#x} is not a static-object record start"
            )));
        }
        let static_count = usize_of(self.header.static_objects.count, "static_objects count")?;
        let static_object_index = relative / 16;
        if static_object_index >= static_count
            || target
                .checked_add(16)
                .is_none_or(|end| end > static_range.end)
        {
            return Err(Error::Coli(format!(
                "dynamic object {index} static reference {target:#x} is outside static_objects"
            )));
        }
        Ok(Some(DynamicObjectStaticReference {
            dynamic_object_index: index,
            raw,
            static_object_index,
        }))
    }

    /// Alias for callers using the shorter reference terminology.
    pub fn dynamic_object_reference(
        &self,
        index: usize,
    ) -> Result<Option<DynamicObjectStaticReference>> {
        self.dynamic_object_static_reference(index)
    }

    /// Validate every non-null dynamic-object static reference.
    pub fn validate_dynamic_object_static_references(&self) -> Result<()> {
        for index in 0..self.dynamic_objects()?.len() {
            self.dynamic_object_static_reference(index)?;
        }
        Ok(())
    }

    pub fn dynamic_objects_mut(&mut self) -> Result<DynamicObjectsMut<'_>> {
        let range = self.dynamic_objects_range()?;
        Ok(FixedRecordsMut::new(&mut self.bytes[range]))
    }

    /// Return opaque bytes after the counted records and before the next
    /// proven pointer target. This is not asserted to be a semantic trailer;
    /// it may contain unrelated sections when the next target is distant.
    pub fn dynamic_objects_trailer_bytes(&self) -> Result<&[u8]> {
        let records = self.dynamic_objects_range()?;
        if records.start == 0 && records.end == 0 {
            return Ok(&self.bytes[0..0]);
        }
        let span_end = self.dynamic_objects_span_end()?;
        Ok(&self.bytes[records.end..span_end])
    }

    pub fn static_objects_mut(&mut self) -> Result<StaticObjectsMut<'_>> {
        let range = self.fixed_array_range("static_objects", self.header.static_objects, 16)?;
        Ok(FixedRecordsMut::new(&mut self.bytes[range]))
    }

    /// Raw bytes for the origin-object pointer entries.
    pub fn origin_objects_bytes(&self) -> Result<&[u8]> {
        self.fixed_array_bytes("origin_objects", self.header.origin_objects, 4)
    }

    /// Decode and validate every origin-object pointer. Pointers may alias,
    /// but each must identify the start of a checked static-object record.
    pub fn origin_objects(&self) -> Result<OriginObjects<'_>> {
        let static_range =
            self.fixed_array_range("static_objects", self.header.static_objects, 16)?;
        let static_count = usize_of(self.header.static_objects.count, "static_objects count")?;
        OriginObjects::new(
            self.origin_objects_bytes()?,
            static_range.start,
            static_count,
        )
    }

    /// Raw bytes for the proven 12-byte track-node records.
    pub fn track_nodes_bytes(&self) -> Result<&[u8]> {
        self.fixed_array_bytes("track_nodes", self.header.track_nodes, 12)
    }

    pub fn track_nodes(&self) -> Result<TrackNodes<'_>> {
        Ok(TrackNodes::new(self.track_nodes_bytes()?))
    }

    pub fn track_node(&self, index: usize) -> Result<Option<TrackNode>> {
        Ok(self.track_nodes()?.get(index))
    }

    /// Return one of the two diagnostic raw references without dereferencing it.
    pub fn track_node_reference(
        &self,
        index: usize,
        field: TrackNodeReferenceField,
    ) -> Result<Option<TrackNodeReference>> {
        Ok(self.track_node(index)?.map(|node| TrackNodeReference {
            node_index: index,
            field,
            raw_file_relative_offset: node.raw_file_relative_reference(field),
        }))
    }

    /// Read a big-endian `f32` at an offset the caller has already checked.
    fn f32_at(&self, offset: usize) -> f32 {
        f32::from_be_bytes(
            self.bytes[offset..offset + 4]
                .try_into()
                .expect("caller checked the record extent"),
        )
    }

    /// Check a raw file-relative reference against this file's byte extent.
    /// Zero is treated as a null reference; no target bytes are interpreted.
    pub fn checked_file_relative_target(&self, raw_offset: u32) -> Option<usize> {
        let offset = usize::try_from(raw_offset).ok()?;
        (raw_offset != 0 && offset < self.bytes.len()).then_some(offset)
    }

    /// Check a raw file-relative range without dereferencing or guessing its
    /// target structure layout.
    pub fn checked_file_relative_range(&self, raw_offset: u32, len: usize) -> Option<Range<usize>> {
        let start = self.checked_file_relative_target(raw_offset)?;
        let end = start.checked_add(len)?;
        (end <= self.bytes.len()).then_some(start..end)
    }

    pub fn track_node_reference_target(
        &self,
        index: usize,
        field: TrackNodeReferenceField,
    ) -> Result<Option<usize>> {
        Ok(self
            .track_node_reference(index, field)?
            .and_then(|reference| {
                self.checked_file_relative_target(reference.raw_file_relative_offset)
            }))
    }

    pub fn track_node_reference_range(
        &self,
        index: usize,
        field: TrackNodeReferenceField,
        len: usize,
    ) -> Result<Option<Range<usize>>> {
        Ok(self
            .track_node_reference(index, field)?
            .and_then(|reference| {
                self.checked_file_relative_range(reference.raw_file_relative_offset, len)
            }))
    }

    /// Checked byte range of one `0x50`-byte checkpoint record.
    ///
    /// Validates the node index, the node's own checkpoint count, and the
    /// record extent. No target bytes are interpreted here.
    fn checkpoint_record_range(
        &self,
        node_index: usize,
        checkpoint_index: usize,
    ) -> Result<Option<Range<usize>>> {
        let node = self
            .track_nodes()?
            .get(node_index)
            .ok_or_else(|| Error::Coli(format!("track node index out of range: {node_index}")))?;
        let count = usize_of(node.checkpoint_count(), "track node checkpoint count")?;
        if checkpoint_index >= count {
            return Err(Error::Coli(format!(
                "checkpoint index {checkpoint_index} out of range for track node {node_index}"
            )));
        }
        let Some(target) = self.track_node_0x04_target_record_range(node_index)? else {
            return Ok(None);
        };
        let offset = checkpoint_index
            .checked_mul(CHECKPOINT_RECORD_SIZE)
            .and_then(|delta| target.start.checked_add(delta))
            .ok_or_else(|| Error::Coli("checkpoint record offset overflow".into()))?;
        Ok(self.checked_file_relative_range(
            u32::try_from(offset)
                .map_err(|_| Error::Coli("checkpoint record offset does not fit u32".into()))?,
            CHECKPOINT_RECORD_SIZE,
        ))
    }

    pub fn track_node_0x04_checkpoint_connection_flags(
        &self,
        node_index: usize,
        checkpoint_index: usize,
    ) -> Result<Option<TrackNodeCheckpointConnectionFlags>> {
        let Some(record) = self.checkpoint_record_range(node_index, checkpoint_index)? else {
            return Ok(None);
        };
        Ok(Some(TrackNodeCheckpointConnectionFlags {
            connect_to_track_in: self.bytes[record.start + 0x4c] != 0,
            connect_to_track_out: self.bytes[record.start + 0x4d] != 0,
        }))
    }

    pub fn track_node_0x04_target_f32_pair_0x40_0x44(
        &self,
        node_index: usize,
        checkpoint_index: usize,
    ) -> Result<Option<(f32, f32)>> {
        let Some(record) = self.checkpoint_record_range(node_index, checkpoint_index)? else {
            return Ok(None);
        };
        Ok(Some((
            self.f32_at(record.start + 0x40),
            self.f32_at(record.start + 0x44),
        )))
    }

    /// Check the header `bounds` field against the checkpoint geometry.
    ///
    /// Retail evidence: on all 37 courses `bounds` is exactly the XZ
    /// axis-aligned bounding box of every checkpoint plane position, stored as
    /// `[min_x, min_z, x_span / subdivisions.0, z_span / subdivisions.1]`,
    /// with the vertical component excluded (worst relative mismatch 2.5e-7).
    /// The 64-entry `checkpoint_grid` is that same subdivision, so a stale
    /// `bounds` after a geometry edit would silently break the runtime's cell
    /// lookup with no other symptom. Courses with no checkpoint records are
    /// accepted unchecked.
    ///
    /// This is deliberately not part of `parse`: it is a geometry invariant,
    /// not a structural one, and synthetic or partially built files are
    /// allowed to fail it.
    pub fn validate_bounds(&self) -> Result<()> {
        let positions = self.checkpoint_plane_positions()?;
        let Some(first) = positions.first() else {
            return Ok(());
        };
        let [sub_x, sub_z] = self.header.grid_subdivisions;
        let cells = usize::try_from(sub_x)
            .ok()
            .zip(usize::try_from(sub_z).ok())
            .and_then(|(x, z)| x.checked_mul(z));
        if cells != Some(CheckpointGrid::CELL_COUNT) {
            return Err(Error::Coli(format!(
                "grid_subdivisions {sub_x}x{sub_z} do not match the {} checkpoint grid cells",
                CheckpointGrid::CELL_COUNT
            )));
        }
        let (mut min_x, mut max_x) = (first[0], first[0]);
        let (mut min_z, mut max_z) = (first[2], first[2]);
        for position in &positions {
            min_x = min_x.min(position[0]);
            max_x = max_x.max(position[0]);
            min_z = min_z.min(position[2]);
            max_z = max_z.max(position[2]);
        }
        let expected = [
            min_x,
            min_z,
            (max_x - min_x) / sub_x as f32,
            (max_z - min_z) / sub_z as f32,
        ];
        // Relative to the course extent: the retail files agree to 2.5e-7, so
        // this only fires on genuinely stale bounds, not on f32 rounding.
        let scale = (max_x - min_x).max(max_z - min_z).max(1.0);
        for (index, (actual, expected)) in self.header.bounds.iter().zip(expected).enumerate() {
            if !actual.is_finite() || (actual - expected).abs() / scale > 1e-4 {
                return Err(Error::Coli(format!(
                    "bounds[{index}] {actual} does not match the checkpoint extent {expected}"
                )));
            }
        }
        Ok(())
    }

    /// The two boundary planes of one checkpoint record.
    ///
    /// Retail evidence: the `0x1C` plane struct at record `+0x08` and `+0x24`
    /// is `d: f32`, unit `normal: [f32; 3]`, `position: [f32; 3]`. Scanning
    /// every float triple over 9,202 records, only `+0x0C` and `+0x28` are
    /// unit length in 100% of them (max `||n|-1| = 1.2e-7`), and
    /// `d == -dot(normal, position)` holds for all 18,404 planes. The
    /// consumers at `0x801d1454` and `0x801db4a4` evaluate
    /// `d + dot(normal, query)` as a signed point-to-plane distance and copy
    /// `+0x18` / `+0x34` as three-word vectors. All 55,212 position floats are
    /// byte-identical and unrelocated in MEM1 across the 37-course corpus.
    pub fn checkpoint_planes(
        &self,
        node_index: usize,
        checkpoint_index: usize,
    ) -> Result<Option<(CheckpointPlane, CheckpointPlane)>> {
        let Some(record) = self.checkpoint_record_range(node_index, checkpoint_index)? else {
            return Ok(None);
        };
        Ok(Some((
            self.plane_at(record.start + 0x08),
            self.plane_at(record.start + 0x24),
        )))
    }

    /// Read one `0x1C` plane struct at an offset inside a checked record.
    fn plane_at(&self, base: usize) -> CheckpointPlane {
        CheckpointPlane {
            d: self.f32_at(base),
            normal: [
                self.f32_at(base + 0x04),
                self.f32_at(base + 0x08),
                self.f32_at(base + 0x0c),
            ],
            position: [
                self.f32_at(base + 0x10),
                self.f32_at(base + 0x14),
                self.f32_at(base + 0x18),
            ],
        }
    }

    /// Every checkpoint plane position, in track-node order, start plane then
    /// end plane. No arc-length or ordering relation between nodes is implied:
    /// the chord between a record's two positions exceeds its `0x40`/`0x44`
    /// distance delta in 16.5% of single-record nodes.
    pub fn checkpoint_plane_positions(&self) -> Result<Vec<[f32; 3]>> {
        let mut out = Vec::new();
        let nodes = self.track_nodes()?;
        for node_index in 0..nodes.len() {
            let count = nodes
                .get(node_index)
                .map(|node| node.checkpoint_count())
                .unwrap_or(0);
            for checkpoint_index in 0..count as usize {
                // Bounded by the file: an inflated count stops at the first
                // record that does not fit.
                let Some((start, end)) = self.checkpoint_planes(node_index, checkpoint_index)?
                else {
                    break;
                };
                out.try_reserve(2).map_err(|e| {
                    Error::Coli(format!("checkpoint position allocation failed: {e}"))
                })?;
                out.push(start.position);
                out.push(end.position);
            }
        }
        Ok(out)
    }

    /// Read the proven active/valid state byte at checkpoint-record +0x4d.
    ///
    /// Retail evidence: `fn_1_17B5C` and `fn_1_17C6C` both gate checkpoint
    /// traversal on this byte being nonzero. It is intentionally read-only.
    pub fn track_node_0x04_checkpoint_active(
        &self,
        node_index: usize,
        checkpoint_index: usize,
    ) -> Result<Option<bool>> {
        let Some(record) = self.checkpoint_record_range(node_index, checkpoint_index)? else {
            return Ok(None);
        };
        Ok(Some(self.bytes[record.start + 0x4d] != 0))
    }

    pub fn track_node_0x04_checkpoint_distance_range(
        &self,
        node_index: usize,
        checkpoint_index: usize,
    ) -> Result<Option<TrackNodeCheckpointDistanceRange>> {
        Ok(self
            .track_node_0x04_target_f32_pair_0x40_0x44(node_index, checkpoint_index)?
            .map(|(start_distance, end_distance)| TrackNodeCheckpointDistanceRange {
                start_distance,
                end_distance,
            }))
    }

    /// Checked opaque range reached through TrackNode word `+0x04`.
    /// Retail consumer evidence proves a 0x50-byte indexed record stride.
    pub fn track_node_0x04_target_record_range(
        &self,
        index: usize,
    ) -> Result<Option<Range<usize>>> {
        self.track_node_reference_range(
            index,
            TrackNodeReferenceField::RawFileRelativeReference0x04,
            0x50,
        )
    }

    /// Checked opaque range reached through TrackNode word `+0x08`.
    /// Retail consumer evidence proves reads through byte `+0x4c`.
    pub fn track_node_0x08_target_range(&self, index: usize) -> Result<Option<Range<usize>>> {
        self.track_node_reference_range(
            index,
            TrackNodeReferenceField::RawFileRelativeReference0x08,
            0x50,
        )
    }

    pub fn track_node_0x08_control_mask(&self, index: usize) -> Result<Option<u32>> {
        let Some(range) = self.track_node_0x08_target_range(index)? else {
            return Ok(None);
        };
        let end = range.start + 0x3c;
        Ok(Some(u32::from_be_bytes(
            self.bytes[range.start + 0x38..end]
                .try_into()
                .expect("fixed-size control mask"),
        )))
    }

    pub fn track_node_0x08_is_track(&self, index: usize) -> Result<Option<bool>> {
        let Some(range) = self.track_node_0x08_target_range(index)? else {
            return Ok(None);
        };
        Ok(Some(self.bytes[range.start] & 0x02 != 0))
    }

    pub fn track_nodes_mut(&mut self) -> Result<TrackNodesMut<'_>> {
        let range =
            self.fixed_array_range("track_nodes", self.header.track_nodes, TrackNode::SIZE)?;
        Ok(TrackNodesMut::new(&mut self.bytes[range]))
    }

    /// Raw bytes for the proven 20-byte surface-attribute records.
    pub fn surface_attribute_area_bytes(&self) -> Result<&[u8]> {
        self.fixed_array_bytes(
            "surface_attribute_areas",
            self.header.surface_attribute_areas,
            20,
        )
    }

    pub fn surface_attribute_areas(&self) -> Result<SurfaceAttributeAreas<'_>> {
        Ok(SurfaceAttributeAreas::new(
            self.surface_attribute_area_bytes()?,
        ))
    }

    pub fn surface_attribute_area(&self, index: usize) -> Result<Option<SurfaceAttributeArea>> {
        Ok(self.surface_attribute_areas()?.get(index))
    }

    pub fn surface_attribute_areas_mut(&mut self) -> Result<SurfaceAttributeAreasMut<'_>> {
        let range = self.fixed_array_range(
            "surface_attribute_areas",
            self.header.surface_attribute_areas,
            SurfaceAttributeArea::SIZE,
        )?;
        Ok(SurfaceAttributeAreasMut::new(&mut self.bytes[range]))
    }

    /// Raw bytes for the evidence-backed single fog record.
    pub fn fog_bytes(&self) -> Result<&[u8]> {
        let range = self.fog_range()?;
        Ok(&self.bytes[range])
    }

    pub fn fog(&self) -> Result<Fog<'_>> {
        Ok(FixedRecords::new(self.fog_bytes()?))
    }

    pub fn fog_mut(&mut self) -> Result<FogMut<'_>> {
        let range = self.fog_range()?;
        Ok(FixedRecordsMut::new(&mut self.bytes[range]))
    }

    /// Update the proven fog type byte (`header.fog` +0x00) and, when
    /// `header.fog_curves` is non-null, write constant `[start, end, r, g, b]`
    /// values in-place across its 5 `BackgroundCurve` channels (`fzgx`
    /// `screen_effect_b.c:stage_calc_fog_anim`). Same-length, in-place mutation.
    /// Returns `Ok(true)` if any fog bytes were updated.
    pub fn set_fog_parameters(
        &mut self,
        fog_type: u8,
        start: f32,
        end: f32,
        color: [u8; 3],
    ) -> Result<bool> {
        let mut touched = false;
        if self.header.fog != 0 {
            let range = self.fog_range()?;
            self.bytes[range.start] = fog_type;
            touched = true;
        }
        if self.header.fog_curves != 0 {
            let curves_base = usize_of(self.header.fog_curves, "fog_curves pointer")?;
            let curves_end = curves_base
                .checked_add(5 * 8)
                .filter(|&e| e <= self.bytes.len())
                .ok_or_else(|| Error::Coli("fog_curves table exceeds file".into()))?;
            let _ = curves_end;
            let values = [
                start,
                end,
                f32::from(color[0]) / 255.0,
                f32::from(color[1]) / 255.0,
                f32::from(color[2]) / 255.0,
            ];
            for (ch, val) in values.into_iter().enumerate() {
                let entry = curves_base + ch * 8;
                let count = u32::from_be_bytes(self.bytes[entry..entry + 4].try_into().unwrap()) as usize;
                let keys_ptr = u32::from_be_bytes(self.bytes[entry + 4..entry + 8].try_into().unwrap()) as usize;
                if count == 0 || keys_ptr == 0 {
                    continue;
                }
                let byte_len = count
                    .checked_mul(20)
                    .ok_or_else(|| Error::Coli("fog curve key count overflow".into()))?;
                let keys_end = keys_ptr
                    .checked_add(byte_len)
                    .filter(|&e| e <= self.bytes.len())
                    .ok_or_else(|| Error::Coli("fog curve keys exceed file".into()))?;
                let _ = keys_end;
                for k in 0..count {
                    let key_off = keys_ptr + k * 20;
                    // BackgroundCurveKey: +0x08 value, +0x0C tanIn, +0x10 tanOut
                    self.bytes[key_off + 8..key_off + 12].copy_from_slice(&val.to_be_bytes());
                    self.bytes[key_off + 12..key_off + 16].copy_from_slice(&0.0f32.to_be_bytes());
                    self.bytes[key_off + 16..key_off + 20].copy_from_slice(&0.0f32.to_be_bytes());
                }
                touched = true;
            }
        }
        Ok(touched)
    }

    trigger_views!(unknown_triggers_bytes, unknown_triggers, unknown_triggers_mut, unknown_triggers, "unknown_triggers");
    trigger_views!(visual_effect_triggers_bytes, visual_effect_triggers, visual_effect_triggers_mut, visual_effect_triggers, "visual_effect_triggers");
    trigger_views!(course_metadata_triggers_bytes, course_metadata_triggers, course_metadata_triggers_mut, course_metadata_triggers, "course_metadata_triggers");
    trigger_views!(arcade_checkpoint_triggers_bytes, arcade_checkpoint_triggers, arcade_checkpoint_triggers_mut, arcade_checkpoint_triggers, "arcade_checkpoint_triggers");

    pub fn story_object_triggers_bytes(&self) -> Result<&[u8]> {
        self.fixed_array_bytes("story_object_triggers", self.header.story_object_triggers, 0x38)
    }
    pub fn story_object_triggers(&self) -> Result<StoryObjectTriggers<'_>> {
        Ok(FixedRecords::new(self.story_object_triggers_bytes()?))
    }
    pub fn story_object_triggers_mut(&mut self) -> Result<StoryObjectTriggersMut<'_>> {
        let range = self.fixed_array_range("story_object_triggers", self.header.story_object_triggers, 0x38)?;
        Ok(FixedRecordsMut::new(&mut self.bytes[range]))
    }

    fn fog_range(&self) -> Result<std::ops::Range<usize>> {
        let start = usize_of(self.header.fog, "fog pointer")?;
        if start == 0 {
            return Err(Error::Coli("fog pointer is null".into()));
        }
        if start < HEADER_SIZE || !start.is_multiple_of(4) {
            return Err(Error::Coli(format!(
                "fog pointer {start:#x} is not an aligned offset inside {HEADER_SIZE:#x}.."
            )));
        }
        let end = start
            .checked_add(0x24)
            .filter(|&end| end <= self.bytes.len())
            .ok_or_else(|| Error::Coli("fog record exceeds file".into()))?;
        Ok(start..end)
    }

    fn fixed_array_bytes(
        &self,
        name: &'static str,
        pair: ArrayPtr,
        stride: usize,
    ) -> Result<&[u8]> {
        let range = self.fixed_array_range(name, pair, stride)?;
        Ok(&self.bytes[range])
    }

    fn fixed_array_range(
        &self,
        name: &'static str,
        pair: ArrayPtr,
        stride: usize,
    ) -> Result<std::ops::Range<usize>> {
        let count = usize_of(pair.count, format!("{name} count"))?;
        let len = count
            .checked_mul(stride)
            .ok_or_else(|| Error::Coli(format!("{name} count * stride overflows")))?;
        let start = usize_of(pair.ptr, format!("{name} pointer"))?;
        let end = start
            .checked_add(len)
            .filter(|&end| end <= self.bytes.len())
            .ok_or_else(|| Error::Coli(format!("{name} range exceeds file")))?;
        Ok(start..end)
    }

    fn dynamic_objects_span_end(&self) -> Result<usize> {
        let start = usize_of(self.header.dynamic_objects, "dynamic_objects pointer")?;
        if start == 0 {
            return Err(Error::Coli("dynamic_objects pointer is null".into()));
        }
        Ok(self
            .spans
            .iter()
            .find(|span| span.start > start)
            .map_or(self.bytes.len(), |span| span.start))
    }

    fn dynamic_objects_range(&self) -> Result<std::ops::Range<usize>> {
        let count = usize_of(self.header.dynamic_object_count, "dynamic_object_count")?;
        let start = usize_of(self.header.dynamic_objects, "dynamic_objects pointer")?;
        if count == 0 && start == 0 {
            return Ok(0..0);
        }
        let span_end = self.dynamic_objects_span_end()?;
        let len = count
            .checked_mul(64)
            .ok_or_else(|| Error::Coli("dynamic_object_count * stride overflows".into()))?;
        let end = start
            .checked_add(len)
            .filter(|&end| end <= span_end)
            .ok_or_else(|| Error::Coli("dynamic_objects records exceed pointer span".into()))?;
        Ok(start..end)
    }

    /// Build a conservative structural inventory for validation and future
    /// relocation work. Opaque spans are reported as boundaries only; they do
    /// not establish ownership of the bytes between pointer targets.
    pub fn validation_report(&self) -> Result<ColiValidationReport> {
        let mut known_ranges = vec![KnownRange {
            name: "header",
            start: 0,
            end: HEADER_SIZE,
        }];
        let mut add_fixed = |name: &'static str, pair: ArrayPtr, stride: usize| -> Result<()> {
            let range = self.fixed_array_range(name, pair, stride)?;
            if !range.is_empty() {
                known_ranges.push(KnownRange {
                    name,
                    start: range.start,
                    end: range.end,
                });
            }
            Ok(())
        };
        add_fixed("track_nodes", self.header.track_nodes, TrackNode::SIZE)?;
        add_fixed(
            "surface_attribute_areas",
            self.header.surface_attribute_areas,
            SurfaceAttributeArea::SIZE,
        )?;
        add_fixed("unknown_colliders", self.header.unknown_colliders, 36)?;
        add_fixed("static_objects", self.header.static_objects, 16)?;
        add_fixed("origin_objects", self.header.origin_objects, 4)?;
        add_fixed("unknown_triggers", self.header.unknown_triggers, 0x24)?;
        add_fixed(
            "visual_effect_triggers",
            self.header.visual_effect_triggers,
            0x24,
        )?;
        add_fixed(
            "course_metadata_triggers",
            self.header.course_metadata_triggers,
            0x24,
        )?;
        add_fixed(
            "arcade_checkpoint_triggers",
            self.header.arcade_checkpoint_triggers,
            0x24,
        )?;
        add_fixed(
            "story_object_triggers",
            self.header.story_object_triggers,
            0x38,
        )?;
        if self.header.fog != 0 {
            let fog = self.fog_range()?;
            known_ranges.push(KnownRange {
                name: "fog",
                start: fog.start,
                end: fog.end,
            });
        }
        let dynamic = self.dynamic_objects_range()?;
        if !dynamic.is_empty() {
            known_ranges.push(KnownRange {
                name: "dynamic_objects.records",
                start: dynamic.start,
                end: dynamic.end,
            });
        }
        let grid = self.checkpoint_grid_range()?;
        let table_end = grid
            .start
            .checked_add(CheckpointGrid::TABLE_SIZE)
            .filter(|&end| end <= grid.end);
        if let Some(table_end) = table_end {
            known_ranges.push(KnownRange {
                name: "checkpoint_grid.table",
                start: grid.start,
                end: table_end,
            });
            if let Ok(checkpoint_grid) = self.checkpoint_grid() {
                for entry in checkpoint_grid.iter().flatten() {
                    let start = usize::try_from(entry.raw_offset()).map_err(|_| {
                        Error::Coli("checkpoint list offset does not fit usize".into())
                    })?;
                    known_ranges.push(KnownRange {
                        name: "checkpoint_grid.cell_list",
                        start,
                        end: start + entry.raw().len(),
                    });
                }
            }
        }

        let aliases = self
            .targets
            .iter()
            .filter(|target| target.references.len() > 1)
            .map(|target| PointerAlias {
                offset: target.offset,
                references: target.references.clone(),
            })
            .collect();
        let mut unresolved_pointer_like_fields: Vec<UnresolvedPointerLikeField> = vec![
            (
                "unk_ptr_0x20",
                Some(0x20),
                None,
                self.header.unk_ptr_0x20,
                "header field is retained as unknown; its target is not proven",
            ),
            (
                "fog_curves",
                Some(0x80),
                None,
                self.header.fog_curves,
                "header field is retained as unknown; its target is not proven",
            ),
            (
                "fog",
                Some(0x84),
                None,
                self.header.fog,
                "header field is retained as unknown; its target is not proven",
            ),
        ]
        .into_iter()
        .map(
            |(field, header_offset, record_offset, raw, reason)| UnresolvedPointerLikeField {
                field,
                header_offset,
                record_offset,
                raw,
                reason,
            },
        )
        .collect();
        for (index, raw) in self.dynamic_objects()?.iter().enumerate() {
            for (field, offset) in [
                ("dynamic_object.word_0x34", 0x34usize),
                ("dynamic_object.word_0x3c", 0x3cusize),
            ] {
                let record_offset = index * DynamicObject::SIZE + offset;
                unresolved_pointer_like_fields.push(UnresolvedPointerLikeField {
                    field,
                    header_offset: None,
                    record_offset: Some(record_offset),
                    raw: u32::from_be_bytes(raw[offset..offset + 4].try_into().expect("fixed-size dynamic word")),
                    reason: "dynamic record word is an unresolved raw offset; its target is not proven",
                });
            }
        }
        let mut relocation_blockers = vec![
            RelocationBlocker {
                code: "opaque-span-ownership",
                detail: "opaque spans end at pointer targets but do not prove section ownership",
            },
            RelocationBlocker {
                code: "unresolved-pointer-like-fields",
                detail: "unknown pointer-like fields must remain byte-preserved until their targets are proven",
            },
            RelocationBlocker {
                code: "variable-size-sections",
                detail: "checkpoint lists and dynamic trailers cannot be resized safely",
            },
        ];
        if !self.unowned_ranges.is_empty() {
            relocation_blockers.push(RelocationBlocker {
                code: "unowned-ranges",
                detail: "leading bytes have no established owner and must remain preserved",
            });
        }
        Ok(ColiValidationReport {
            file_len: self.bytes.len(),
            known_ranges,
            opaque_ranges: self.spans.iter().map(|span| span.start..span.end).collect(),
            unowned_ranges: self
                .unowned_ranges
                .iter()
                .map(|&(start, end)| start..end)
                .collect(),
            aliases,
            unresolved_pointer_like_fields,
            relocation_blockers,
        })
    }

    /// Return the original decompressed bytes unchanged.
    pub fn serialize(&self) -> Vec<u8> {
        self.bytes.clone()
    }

    /// Write the original decompressed bytes unchanged after checking geometry invariants.
    pub fn write(&self, w: &mut Writer) -> Result<()> {
        self.validate_bounds()?;
        w.bytes(&self.bytes);
        Ok(())
    }
}

impl Header {
    pub fn read(r: &mut Reader<'_>) -> Result<Self> {
        Ok::<Self, Error>(Self {
            unk_range: [r.f32("unk_range")?, r.f32("unk_range")?],
            track_nodes: ArrayPtr::read(r, "track_nodes")?,
            surface_attribute_areas: ArrayPtr::read(r, "surface_attribute_areas")?,
            boost_plates_active: r.u32("boost_plates_active")?,
            static_collider_meshes: r.u32("static_collider_meshes")?,
            unk_ptr_0x20: r.u32("unk_ptr_0x20")?,
            unknown_0x24: r.u32("unknown_0x24")?,
            zero_0x28: r.array("zero_0x28")?,
            dynamic_object_count: r.u32("dynamic_object_count")?,
            unk_count_0x4c: r.u32("unk_count_0x4c")?,
            unk_count_0x50: r.u32("unk_count_0x50")?,
            dynamic_objects: r.u32("dynamic_objects")?,
            unk_bool_0x58: r.u32("unk_bool_0x58")?,
            unknown_colliders: ArrayPtr::read(r, "unknown_colliders")?,
            static_objects: ArrayPtr::read(r, "static_objects")?,
            origin_objects: ArrayPtr::read(r, "origin_objects")?,
            zero_0x74: [r.u32("zero_0x74")?, r.u32("zero_0x74")?],
            circuit_type: r.u32("circuit_type")?,
            fog_curves: r.u32("fog_curves")?,
            fog: r.u32("fog")?,
            zero_0x88: [r.u32("zero_0x88")?, r.u32("zero_0x88")?],
            track_length: r.u32("track_length")?,
            unknown_triggers: ArrayPtr::read(r, "unknown_triggers")?,
            visual_effect_triggers: ArrayPtr::read(r, "visual_effect_triggers")?,
            course_metadata_triggers: ArrayPtr::read(r, "course_metadata_triggers")?,
            arcade_checkpoint_triggers: ArrayPtr::read(r, "arcade_checkpoint_triggers")?,
            story_object_triggers: ArrayPtr::read(r, "story_object_triggers")?,
            checkpoint_grid: r.u32("checkpoint_grid")?,
            bounds: [
                r.f32("bounds")?,
                r.f32("bounds")?,
                r.f32("bounds")?,
                r.f32("bounds")?,
            ],
            grid_subdivisions: [r.u32("grid_subdivisions")?, r.u32("grid_subdivisions")?],
            zero_0xd8: r.array("zero_0xd8")?,
        })
        .map_err(|e| e.context("COLI_COURSE.header"))
    }

    pub fn from_bytes(data: &[u8]) -> Result<Self> {
        Self::read(&mut Reader::new(data))
    }

    pub fn write(&self, w: &mut Writer) {
        self.unk_range.iter().for_each(|&v| w.f32(v));
        self.track_nodes.write(w);
        self.surface_attribute_areas.write(w);
        w.u32(self.boost_plates_active);
        w.u32(self.static_collider_meshes);
        w.u32(self.unk_ptr_0x20);
        w.u32(self.unknown_0x24);
        w.bytes(&self.zero_0x28);
        w.u32(self.dynamic_object_count);
        w.u32(self.unk_count_0x4c);
        w.u32(self.unk_count_0x50);
        w.u32(self.dynamic_objects);
        w.u32(self.unk_bool_0x58);
        self.unknown_colliders.write(w);
        self.static_objects.write(w);
        self.origin_objects.write(w);
        self.zero_0x74.iter().for_each(|&v| w.u32(v));
        w.u32(self.circuit_type);
        w.u32(self.fog_curves);
        w.u32(self.fog);
        self.zero_0x88.iter().for_each(|&v| w.u32(v));
        w.u32(self.track_length);
        self.unknown_triggers.write(w);
        self.visual_effect_triggers.write(w);
        self.course_metadata_triggers.write(w);
        self.arcade_checkpoint_triggers.write(w);
        self.story_object_triggers.write(w);
        w.u32(self.checkpoint_grid);
        self.bounds.iter().for_each(|&v| w.f32(v));
        self.grid_subdivisions.iter().for_each(|&v| w.u32(v));
        w.bytes(&self.zero_0xd8);
    }

    /// Evidence-backed non-array pointer fields. Other single words remain
    /// opaque until their target semantics are proven from retail/decomp data.
    pub fn pointers(&self) -> Vec<(&'static str, u32)> {
        [
            ("checkpoint_grid", self.checkpoint_grid),
            ("dynamic_objects", self.dynamic_objects),
        ]
        .into_iter()
        .filter(|&(_, p)| p != 0)
        .collect()
    }

    /// All (count, pointer) pairs, including empty ones.
    pub fn array_ptrs(&self) -> Vec<(&'static str, ArrayPtr)> {
        vec![
            ("track_nodes", self.track_nodes),
            ("surface_attribute_areas", self.surface_attribute_areas),
            ("unknown_colliders", self.unknown_colliders),
            ("static_objects", self.static_objects),
            ("origin_objects", self.origin_objects),
            ("unknown_triggers", self.unknown_triggers),
            ("visual_effect_triggers", self.visual_effect_triggers),
            ("course_metadata_triggers", self.course_metadata_triggers),
            (
                "arcade_checkpoint_triggers",
                self.arcade_checkpoint_triggers,
            ),
            ("story_object_triggers", self.story_object_triggers),
        ]
    }

    /// Structural checks that hold for every retail course.
    pub fn validate(&self, file_len: usize) -> Result<()> {
        let in_file = |name: &str, p: u32| -> Result<()> {
            let p = p as usize;
            if p < HEADER_SIZE || p >= file_len || !p.is_multiple_of(4) {
                return Err(Error::Coli(format!(
                    "{name} pointer {p:#x} is not an aligned offset inside {HEADER_SIZE:#x}..{file_len:#x}"
                )));
            }
            Ok(())
        };
        let track_start = usize_of(self.track_nodes.ptr, "track_nodes pointer")?;
        let track_len = usize::try_from(self.track_nodes.count)
            .ok()
            .and_then(|count| count.checked_mul(TrackNode::SIZE))
            .ok_or_else(|| Error::Coli("track_nodes count * stride overflows".into()))?;
        let track_end = track_start
            .checked_add(track_len)
            .ok_or_else(|| Error::Coli("track_nodes end overflows".into()))?;
        if track_end > file_len {
            return Err(Error::Coli(format!(
                "track_nodes end {track_end:#x} exceeds file size {file_len:#x}"
            )));
        }
        if track_end != usize::try_from(self.track_length).unwrap_or(usize::MAX) {
            return Err(Error::Coli(format!(
                "track_length {:#x} does not equal track_nodes end {track_end:#x}",
                self.track_length
            )));
        }
        for (name, p) in self.pointers() {
            in_file(name, p)?;
        }
        match (self.dynamic_object_count, self.dynamic_objects) {
            (0, 0) => {}
            (0, p) | (_, p) if p == 0 => {
                return Err(Error::Coli(format!(
                    "dynamic_objects: count {} with pointer {p:#x}",
                    self.dynamic_object_count
                )));
            }
            (_, p) => in_file("dynamic_objects", p)?,
        }
        for (name, a) in self.array_ptrs() {
            match (a.count, a.ptr) {
                (0, 0) => {}
                (0, _) | (_, 0) => {
                    return Err(Error::Coli(format!(
                        "{name}: count {} with pointer {:#x}",
                        a.count, a.ptr
                    )));
                }
                (_, p) => in_file(name, p)?,
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A synthetic header: every u32 slot holds its own offset, so a field
    /// read from the wrong place is caught.
    fn offset_pattern() -> Vec<u8> {
        (0..HEADER_SIZE as u32)
            .step_by(4)
            .flat_map(|o| o.to_be_bytes())
            .collect()
    }

    #[test]
    fn coli_file_parse_serialize_preserves_synthetic_bytes() {
        let mut data = vec![0u8; HEADER_SIZE + 7];
        data[HEADER_SIZE..].copy_from_slice(&[0xDE, 0xAD, 0xBE, 0xEF, 1, 2, 3]);

        let file = ColiFile::parse(&data).unwrap();
        assert_eq!(file.header().zero_0x28, [0; 0x20]);
        assert_eq!(file.bytes(), data.as_slice());
        assert_eq!(file.serialize(), data);

        let mut writer = Writer::new();
        file.write(&mut writer).unwrap();
        assert_eq!(writer.into_inner(), data);
    }

    #[test]
    fn coli_file_rejects_truncated_and_invalid_full_inputs() {
        assert!(ColiFile::parse(&[0; HEADER_SIZE - 1]).is_err());

        let mut data = vec![0u8; HEADER_SIZE];
        data[0xBC..0xC0].copy_from_slice(&0x100u32.to_be_bytes());
        let error = ColiFile::parse(&data).unwrap_err();
        assert!(error.to_string().contains("COLI_COURSE"));
    }

    #[test]
    fn fields_come_from_verified_offsets() {
        let h = Header::from_bytes(&offset_pattern()).unwrap();
        assert_eq!(
            h.track_nodes,
            ArrayPtr {
                count: 0x08,
                ptr: 0x0C
            }
        );
        assert_eq!(h.static_collider_meshes, 0x1C);
        assert_eq!(h.dynamic_objects, 0x54);
        assert_eq!(
            h.static_objects,
            ArrayPtr {
                count: 0x64,
                ptr: 0x68
            }
        );
        assert_eq!(h.fog, 0x84);
        assert_eq!(h.track_length, 0x90);
        assert_eq!(
            h.story_object_triggers,
            ArrayPtr {
                count: 0xB4,
                ptr: 0xB8
            }
        );
        assert_eq!(h.checkpoint_grid, 0xBC);
        assert_eq!(h.grid_subdivisions, [0xD0, 0xD4]);
    }

    #[test]
    fn write_reproduces_every_byte() {
        let data = offset_pattern();
        let mut w = Writer::new();
        Header::from_bytes(&data).unwrap().write(&mut w);
        assert_eq!(w.into_inner(), data);
    }

    #[test]
    fn short_file_is_an_error() {
        assert!(Header::from_bytes(&[0; 0x40]).is_err());
    }

    #[test]
    fn validate_rejects_pointer_past_end_and_count_without_pointer() {
        let mut h = Header::from_bytes(&vec![0; HEADER_SIZE]).unwrap();
        h.checkpoint_grid = 0x1000;
        assert!(h.validate(0x800).is_err());
        h.checkpoint_grid = 0x100;
        h.track_nodes = ArrayPtr { count: 3, ptr: 0 };
        assert!(h.validate(0x800).is_err());
        h.track_nodes = ArrayPtr {
            count: 3,
            ptr: 0x104,
        };
        h.track_length = 0x128;
        assert!(h.validate(0x800).is_ok());
        h.track_nodes = ArrayPtr {
            count: 1,
            ptr: 0x7f8,
        };
        h.track_length = 0x804;
        assert!(h.validate(0x800).is_err());
    }

    #[test]
    fn checkpoint_grid_span_and_track_references_are_checked_without_layout_inference() {
        let track_ptr = HEADER_SIZE;
        let surface_ptr = track_ptr + 24;
        let grid_ptr = surface_ptr + 40;
        let mut data = vec![0; grid_ptr + 0x48];
        data[0x08..0x0c].copy_from_slice(&2u32.to_be_bytes());
        data[0x0c..0x10].copy_from_slice(&(track_ptr as u32).to_be_bytes());
        data[0x10..0x14].copy_from_slice(&2u32.to_be_bytes());
        data[0x14..0x18].copy_from_slice(&(surface_ptr as u32).to_be_bytes());
        data[0x90..0x94].copy_from_slice(&(track_ptr as u32 + 24).to_be_bytes());
        data[0xbc..0xc0].copy_from_slice(&(grid_ptr as u32).to_be_bytes());
        data[track_ptr + 4..track_ptr + 8].copy_from_slice(&(grid_ptr as u32).to_be_bytes());
        data[track_ptr + 8..track_ptr + 12]
            .copy_from_slice(&((grid_ptr + 15) as u32).to_be_bytes());
        data[track_ptr + 16..track_ptr + 20].copy_from_slice(&(grid_ptr as u32).to_be_bytes());
        data[track_ptr + 20..track_ptr + 24]
            .copy_from_slice(&((grid_ptr + 15) as u32).to_be_bytes());

        let file = ColiFile::parse(&data).unwrap();
        let report = file.validation_report().unwrap();
        assert_eq!(report.file_len, data.len());
        assert!(
            report
                .known_ranges
                .iter()
                .any(|range| range.name == "header")
        );
        assert_eq!(report.opaque_ranges.len(), file.opaque_spans().len());
        assert!(
            report
                .relocation_blockers
                .iter()
                .any(|blocker| blocker.code == "opaque-span-ownership")
        );
        assert!(
            report
                .unresolved_pointer_like_fields
                .iter()
                .any(|field| field.field == "unk_ptr_0x20")
        );
        assert_eq!(file.checkpoint_grid_range().unwrap(), grid_ptr..data.len());
        assert!(file.validate_track_node_references().is_ok());

        let mut invalid = data;
        invalid[track_ptr + 8..track_ptr + 12].copy_from_slice(&(surface_ptr as u32).to_be_bytes());
        let invalid = ColiFile::parse(&invalid).unwrap();
        let error = invalid.validate_track_node_references().unwrap_err();
        assert!(error.to_string().contains("outside checkpoint_grid span"));
    }

    #[test]
    fn checkpoint_grid_view_decodes_lists_and_preserves_original_bytes() {
        let track_ptr = HEADER_SIZE;
        let grid_ptr = track_ptr + 24;
        let list_ptr = grid_ptr + 64 * 4;
        let mut data = vec![0; list_ptr + 6];
        data[0x08..0x0c].copy_from_slice(&2u32.to_be_bytes());
        data[0x0c..0x10].copy_from_slice(&(track_ptr as u32).to_be_bytes());
        data[0x90..0x94].copy_from_slice(&(track_ptr as u32 + 24).to_be_bytes());
        data[0xbc..0xc0].copy_from_slice(&(grid_ptr as u32).to_be_bytes());
        data[grid_ptr..grid_ptr + 4].copy_from_slice(&(list_ptr as u32).to_be_bytes());
        data[grid_ptr + 4..grid_ptr + 8].copy_from_slice(&(list_ptr as u32).to_be_bytes());
        data[list_ptr..list_ptr + 2].copy_from_slice(&0u16.to_be_bytes());
        data[list_ptr + 2..list_ptr + 4].copy_from_slice(&1u16.to_be_bytes());
        data[list_ptr + 4..list_ptr + 6].copy_from_slice(&0xffffu16.to_be_bytes());

        let file = ColiFile::parse(&data).unwrap();
        let grid = file.checkpoint_grid().unwrap();
        assert_eq!(grid.len(), 64);
        assert_eq!(grid.get(0).unwrap().indices().collect::<Vec<_>>(), [0, 1]);
        assert_eq!(grid.get(1).unwrap().indices().collect::<Vec<_>>(), [0, 1]);
        assert!(grid.get(2).is_none());
        assert_eq!(grid.get(0).unwrap().raw(), &data[list_ptr..list_ptr + 6]);
        assert_eq!(file.serialize(), data);
    }

    #[test]
    fn checkpoint_transaction_is_copy_on_write_and_rejects_resize() {
        let track_ptr = HEADER_SIZE;
        let grid_ptr = track_ptr + 24;
        let list_ptr = grid_ptr + 64 * 4;
        let mut data = vec![0; list_ptr + 6];
        data[0x08..0x0c].copy_from_slice(&2u32.to_be_bytes());
        data[0x0c..0x10].copy_from_slice(&(track_ptr as u32).to_be_bytes());
        data[0x90..0x94].copy_from_slice(&(track_ptr as u32 + 24).to_be_bytes());
        data[0xbc..0xc0].copy_from_slice(&(grid_ptr as u32).to_be_bytes());
        data[track_ptr + 4..track_ptr + 8].copy_from_slice(&(grid_ptr as u32).to_be_bytes());
        data[track_ptr + 8..track_ptr + 12].copy_from_slice(&(list_ptr as u32).to_be_bytes());
        data[track_ptr + 16..track_ptr + 20].copy_from_slice(&(grid_ptr as u32).to_be_bytes());
        data[track_ptr + 20..track_ptr + 24].copy_from_slice(&(list_ptr as u32).to_be_bytes());
        data[grid_ptr..grid_ptr + 4].copy_from_slice(&(list_ptr as u32).to_be_bytes());
        data[list_ptr..list_ptr + 2].copy_from_slice(&0u16.to_be_bytes());
        data[list_ptr + 2..list_ptr + 4].copy_from_slice(&1u16.to_be_bytes());
        data[list_ptr + 4..list_ptr + 6].copy_from_slice(&0xffffu16.to_be_bytes());

        let mut file = ColiFile::parse(&data).unwrap();
        let before = file.serialize();
        let mut tx = file.begin_checkpoint_transaction();
        let resize = tx.stage_checkpoint_list_raw(0, &[0, 0xff, 0xff, 0xff]);
        assert!(
            resize
                .unwrap_err()
                .to_string()
                .contains("unresolved-pointer/ownership")
        );
        assert_eq!(tx.staged_edits(), 0);
        tx.stage_checkpoint_list_raw(0, &[0, 0, 0xff, 0xff, 0, 0])
            .unwrap();
        assert_eq!(file.serialize(), before);
        tx.rollback();
        assert_eq!(file.serialize(), before);

        let mut tx = file.begin_checkpoint_transaction();
        tx.stage_checkpoint_list_raw(0, &[0, 1, 0xff, 0xff, 0, 0])
            .unwrap();
        tx.commit(&mut file).unwrap();
        assert_eq!(
            file.checkpoint_grid()
                .unwrap()
                .get(0)
                .unwrap()
                .indices()
                .collect::<Vec<_>>(),
            [1]
        );
        assert_eq!(file.len(), before.len());
    }

    #[test]
    fn checkpoint_grid_view_rejects_truncated_unterminated_and_out_of_range_lists() {
        let track_ptr = HEADER_SIZE;
        let grid_ptr = track_ptr + 12;
        let list_ptr = grid_ptr + 64 * 4;
        let mut data = vec![0; list_ptr + 4];
        data[0x08..0x0c].copy_from_slice(&1u32.to_be_bytes());
        data[0x0c..0x10].copy_from_slice(&(track_ptr as u32).to_be_bytes());
        data[0x90..0x94].copy_from_slice(&(track_ptr as u32 + 12).to_be_bytes());
        data[0xbc..0xc0].copy_from_slice(&(grid_ptr as u32).to_be_bytes());
        data[grid_ptr..grid_ptr + 4].copy_from_slice(&(list_ptr as u32).to_be_bytes());
        data[list_ptr..list_ptr + 2].copy_from_slice(&0u16.to_be_bytes());
        data[list_ptr + 2..list_ptr + 4].copy_from_slice(&0xffffu16.to_be_bytes());
        assert!(ColiFile::parse(&data).unwrap().checkpoint_grid().is_ok());

        let mut file = ColiFile::parse(&data).unwrap();
        let before = file.serialize();
        let error = file
            .replace_checkpoint_list_raw(0, &[0, 1, 0xff, 0xff])
            .unwrap_err();
        assert!(error.to_string().contains("outside track_nodes"));
        assert_eq!(file.serialize(), before);

        data[list_ptr + 2..list_ptr + 4].copy_from_slice(&2u16.to_be_bytes());
        let error = ColiFile::parse(&data)
            .unwrap()
            .checkpoint_grid()
            .unwrap_err();
        assert!(error.to_string().contains("outside track_nodes"));

        data[list_ptr + 2..list_ptr + 4].copy_from_slice(&0xffffu16.to_be_bytes());
        data.truncate(data.len() - 2);
        let error = ColiFile::parse(&data)
            .unwrap()
            .checkpoint_grid()
            .unwrap_err();
        assert!(error.to_string().contains("terminator"));
    }

    #[test]
    fn dynamic_object_view_is_counted_and_preserves_trailer() {
        let track_ptr = HEADER_SIZE;
        let dynamic_ptr = track_ptr + 12;
        let trailer = [0xD0, 0xD1, 0xD2, 0xD3, 0xD4, 0xD5, 0xD6];
        let mut data = vec![0; dynamic_ptr + 2 * 64 + trailer.len()];
        data[0x08..0x0c].copy_from_slice(&1u32.to_be_bytes());
        data[0x0c..0x10].copy_from_slice(&(track_ptr as u32).to_be_bytes());
        data[0x48..0x4c].copy_from_slice(&2u32.to_be_bytes());
        data[0x54..0x58].copy_from_slice(&(dynamic_ptr as u32).to_be_bytes());
        data[0x90..0x94].copy_from_slice(&(dynamic_ptr as u32).to_be_bytes());
        data[dynamic_ptr + 2 * 64..].copy_from_slice(&trailer);
        let mut file = ColiFile::parse(&data).unwrap();
        assert_eq!(file.dynamic_objects().unwrap().len(), 2);
        assert_eq!(file.dynamic_objects_bytes().unwrap().len(), 128);
        assert_eq!(file.dynamic_objects_trailer_bytes().unwrap(), trailer);
        file.dynamic_objects_mut()
            .unwrap()
            .replace_raw(1, &[0xA5; 64])
            .unwrap();
        assert_eq!(file.dynamic_objects_trailer_bytes().unwrap(), trailer);
        assert_eq!(&file.serialize()[dynamic_ptr + 128..], trailer);
        assert!(file.dynamic_objects().unwrap().get(2).is_none());
    }

    #[test]
    fn dynamic_object_static_references_are_checked_and_raw_bytes_preserved() {
        let static_ptr = HEADER_SIZE;
        let dynamic_ptr = static_ptr + 2 * 16;
        let mut data = vec![0u8; dynamic_ptr + 2 * DynamicObject::SIZE + 3];
        data[0x64..0x68].copy_from_slice(&2u32.to_be_bytes());
        data[0x68..0x6c].copy_from_slice(&(static_ptr as u32).to_be_bytes());
        data[0x48..0x4c].copy_from_slice(&2u32.to_be_bytes());
        data[0x54..0x58].copy_from_slice(&(dynamic_ptr as u32).to_be_bytes());
        data[0x90..0x94].copy_from_slice(&0u32.to_be_bytes());
        data[dynamic_ptr + 8..dynamic_ptr + 12]
            .copy_from_slice(&((static_ptr + 16) as u32).to_be_bytes());
        data[dynamic_ptr + DynamicObject::SIZE + 8..dynamic_ptr + DynamicObject::SIZE + 12]
            .copy_from_slice(&(static_ptr as u32).to_be_bytes());
        data[dynamic_ptr + 2 * DynamicObject::SIZE..].copy_from_slice(&[0xD0, 0xD1, 0xD2]);

        let file = ColiFile::parse(&data).unwrap();
        assert_eq!(
            file.dynamic_object(0)
                .unwrap()
                .unwrap()
                .raw_static_object_reference(),
            (static_ptr + 16) as u32
        );
        let first = file.dynamic_object_static_reference(0).unwrap().unwrap();
        assert_eq!(first.dynamic_object_index, 0);
        assert_eq!(first.raw_file_relative_offset(), (static_ptr + 16) as u32);
        assert_eq!(first.static_object_index(), 1);
        assert_eq!(
            file.dynamic_object_static_reference(1)
                .unwrap()
                .unwrap()
                .static_object_index(),
            0
        );
        assert!(file.validate_dynamic_object_static_references().is_ok());
        assert_eq!(file.serialize(), data);

        let mut invalid = data.clone();
        invalid[dynamic_ptr + 8..dynamic_ptr + 12]
            .copy_from_slice(&((static_ptr + 4) as u32).to_be_bytes());
        let error = ColiFile::parse(&invalid)
            .unwrap()
            .dynamic_object_static_reference(0)
            .unwrap_err();
        assert!(error.to_string().contains("record start"));
        invalid[dynamic_ptr + 8..dynamic_ptr + 12]
            .copy_from_slice(&((static_ptr + 32) as u32).to_be_bytes());
        let error = ColiFile::parse(&invalid)
            .unwrap()
            .dynamic_object_static_reference(0)
            .unwrap_err();
        assert!(error.to_string().contains("outside static_objects"));
    }

    #[test]
    fn fixed_record_views_preserve_bytes_and_checked_mutation() {
        let track_ptr = HEADER_SIZE;
        let surface_ptr = track_ptr + 24;
        let mut data = vec![0; surface_ptr + 40];
        data[0x08..0x0c].copy_from_slice(&2u32.to_be_bytes());
        data[0x0c..0x10].copy_from_slice(&(track_ptr as u32).to_be_bytes());
        data[0x10..0x14].copy_from_slice(&2u32.to_be_bytes());
        data[0x14..0x18].copy_from_slice(&(surface_ptr as u32).to_be_bytes());
        data[0x90..0x94].copy_from_slice(&(track_ptr as u32 + 24).to_be_bytes());
        for (i, byte) in data[track_ptr..track_ptr + 24].iter_mut().enumerate() {
            *byte = i as u8;
        }
        data[track_ptr + 4..track_ptr + 8].copy_from_slice(&(surface_ptr as u32).to_be_bytes());
        data[track_ptr + 8..track_ptr + 12]
            .copy_from_slice(&((surface_ptr + 4) as u32).to_be_bytes());
        for (i, byte) in data[surface_ptr..surface_ptr + 40].iter_mut().enumerate() {
            *byte = (0x80 + i) as u8;
        }

        let mut file = ColiFile::parse(&data).unwrap();
        let nodes = file.track_nodes().unwrap();
        assert_eq!(nodes.len(), 2);
        let expected_first: [u8; 12] = [0, 1, 2, 3, 0, 0, 1, 0, 0, 0, 1, 4];
        assert_eq!(nodes.get(0).unwrap().raw(), &expected_first);
        assert_eq!(nodes.get(2), None);
        assert_eq!(nodes.iter().count(), 2);
        let expected_node: [u8; 12] = (12..24)
            .map(|i| i as u8)
            .collect::<Vec<_>>()
            .try_into()
            .unwrap();
        assert_eq!(file.track_node(1).unwrap().unwrap().raw(), &expected_node);

        let replacement = [0xAA; 12];
        file.track_nodes_mut()
            .unwrap()
            .replace_raw(1, &replacement)
            .unwrap();
        assert_eq!(file.track_node(1).unwrap().unwrap().into_raw(), replacement);
        use TrackNodeReferenceField::*;
        assert_eq!(
            file.track_node(0)
                .unwrap()
                .unwrap()
                .raw_file_relative_reference_0x04(),
            surface_ptr as u32
        );
        assert_eq!(
            file.track_node_reference(0, RawFileRelativeReference0x08)
                .unwrap()
                .unwrap()
                .raw_file_relative_offset,
            (surface_ptr + 4) as u32
        );
        assert_eq!(
            file.track_node_reference_target(0, RawFileRelativeReference0x04)
                .unwrap(),
            Some(surface_ptr)
        );
        assert_eq!(
            file.track_node_reference_range(0, RawFileRelativeReference0x04, 20)
                .unwrap(),
            Some(surface_ptr..surface_ptr + 20)
        );
        assert_eq!(file.checked_file_relative_target(0), None);
        assert_eq!(file.checked_file_relative_target(u32::MAX), None);
        assert_eq!(
            file.checked_file_relative_range(surface_ptr as u32, 41),
            None
        );
        assert!(
            file.track_node_reference(2, RawFileRelativeReference0x04)
                .unwrap()
                .is_none()
        );
        assert!(
            file.track_nodes_mut()
                .unwrap()
                .replace_raw(2, &replacement)
                .is_err()
        );
        assert!(
            file.track_nodes_mut()
                .unwrap()
                .replace_raw(0, &[1, 2])
                .is_err()
        );

        let area = file.surface_attribute_area(0).unwrap().unwrap();
        let expected_area: [u8; 20] = (0x80..0x94).collect::<Vec<_>>().try_into().unwrap();
        assert_eq!(area.raw(), &expected_area);
        assert_eq!(file.surface_attribute_areas().unwrap().iter().count(), 2);
    }

    /// One node, one checkpoint record, planes at the proven offsets.
    fn one_checkpoint_course(
        start: ([f32; 3], [f32; 3]),
        end: ([f32; 3], [f32; 3]),
        bounds: [f32; 4],
        subdivisions: [u32; 2],
    ) -> Vec<u8> {
        let track_ptr = HEADER_SIZE;
        let record_ptr = track_ptr + TrackNode::SIZE;
        let mut data = vec![0; record_ptr + CHECKPOINT_RECORD_SIZE];
        data[0x08..0x0c].copy_from_slice(&1u32.to_be_bytes());
        data[0x0c..0x10].copy_from_slice(&(track_ptr as u32).to_be_bytes());
        data[0x90..0x94].copy_from_slice(&(record_ptr as u32).to_be_bytes());
        for (index, value) in bounds.iter().enumerate() {
            let at = 0xc0 + index * 4;
            data[at..at + 4].copy_from_slice(&value.to_be_bytes());
        }
        data[0xd0..0xd4].copy_from_slice(&subdivisions[0].to_be_bytes());
        data[0xd4..0xd8].copy_from_slice(&subdivisions[1].to_be_bytes());
        data[track_ptr..track_ptr + 4].copy_from_slice(&1u32.to_be_bytes());
        data[track_ptr + 4..track_ptr + 8].copy_from_slice(&(record_ptr as u32).to_be_bytes());
        data[track_ptr + 8..track_ptr + 12].copy_from_slice(&(record_ptr as u32).to_be_bytes());
        let mut put = |offset: usize, value: f32| {
            let at = record_ptr + offset;
            data[at..at + 4].copy_from_slice(&value.to_be_bytes());
        };
        for (plane, base) in [(start, 0x08usize), (end, 0x24)] {
            let (normal, position) = plane;
            let d = -(normal[0] * position[0] + normal[1] * position[1] + normal[2] * position[2]);
            put(base, d);
            for i in 0..3 {
                put(base + 0x04 + i * 4, normal[i]);
                put(base + 0x10 + i * 4, position[i]);
            }
        }
        data
    }

    #[test]
    fn checkpoint_planes_decode_at_the_proven_offsets() {
        let data = one_checkpoint_course(
            ([0.0, 0.0, -1.0], [1.0, 2.0, 3.0]),
            ([0.0, 0.0, 1.0], [4.0, 5.0, 6.0]),
            [1.0, 3.0, 3.0 / 8.0, 3.0 / 8.0],
            [8, 8],
        );
        let file = ColiFile::parse(&data).unwrap();
        let (start, end) = file.checkpoint_planes(0, 0).unwrap().unwrap();
        assert_eq!(start.normal, [0.0, 0.0, -1.0]);
        assert_eq!(start.position, [1.0, 2.0, 3.0]);
        assert_eq!(start.d, 3.0);
        assert_eq!(end.position, [4.0, 5.0, 6.0]);
        assert_eq!(end.d, -6.0);
        assert_eq!(
            file.checkpoint_plane_positions().unwrap(),
            vec![[1.0, 2.0, 3.0], [4.0, 5.0, 6.0]]
        );
        // Out-of-range checkpoint indices are rejected, not clamped.
        assert!(file.checkpoint_planes(0, 1).is_err());
        assert!(file.checkpoint_planes(1, 0).is_err());
    }

    #[test]
    fn checkpoint_plane_position_transaction_recomputes_bounds_and_rolls_back() {
        let mut data = one_checkpoint_course(
            ([0.0, 0.0, -1.0], [1.0, 2.0, 3.0]),
            ([0.0, 0.0, 1.0], [4.0, 5.0, 6.0]),
            [1.0, 3.0, 3.0 / 8.0, 3.0 / 8.0],
            [8, 8],
        );
        let grid_ptr = data.len();
        let old_record_ptr = HEADER_SIZE + TrackNode::SIZE;
        let record_ptr = grid_ptr + CheckpointGrid::TABLE_SIZE;
        let list_ptr = record_ptr + CHECKPOINT_RECORD_SIZE;
        let record = data[old_record_ptr..old_record_ptr + CHECKPOINT_RECORD_SIZE].to_vec();
        data.resize(list_ptr + 4, 0);
        data[record_ptr..record_ptr + CHECKPOINT_RECORD_SIZE].copy_from_slice(&record);
        data[0xbc..0xc0].copy_from_slice(&(grid_ptr as u32).to_be_bytes());
        data[0x90..0x94].copy_from_slice(&((HEADER_SIZE + TrackNode::SIZE) as u32).to_be_bytes());
        data[HEADER_SIZE + 4..HEADER_SIZE + 8]
            .copy_from_slice(&(record_ptr as u32).to_be_bytes());
        data[HEADER_SIZE + 8..HEADER_SIZE + 12]
            .copy_from_slice(&(list_ptr as u32).to_be_bytes());
        for cell in 0..CheckpointGrid::CELL_COUNT {
            let offset = grid_ptr + cell * 4;
            data[offset..offset + 4].copy_from_slice(&(list_ptr as u32).to_be_bytes());
        }
        data[list_ptr..list_ptr + 2].copy_from_slice(&0u16.to_be_bytes());
        data[list_ptr + 2..list_ptr + 4].copy_from_slice(&0xffffu16.to_be_bytes());
        let mut file = ColiFile::parse(&data).unwrap();
        let before = file.serialize();
        let mut tx = file.begin_checkpoint_transaction();
        assert!(tx
            .stage_checkpoint_plane_position(0, 0, CheckpointPlaneKind::Start, [f32::NAN, 2.0, 3.0])
            .is_err());
        assert_eq!(tx.staged_edits(), 0);
        assert!(tx
            .stage_checkpoint_plane_position(1, 0, CheckpointPlaneKind::Start, [10.0, 2.0, 3.0])
            .is_err());
        assert_eq!(file.serialize(), before);
        tx.stage_checkpoint_plane_position(0, 0, CheckpointPlaneKind::Start, [10.0, 2.0, 3.0])
            .unwrap();
        assert_eq!(file.serialize(), before);
        tx.commit(&mut file).unwrap();
        let (start, _) = file.checkpoint_planes(0, 0).unwrap().unwrap();
        assert_eq!(start.position, [10.0, 2.0, 3.0]);
        assert_eq!(start.d, 3.0);
        assert_eq!(file.header().bounds, [4.0, 3.0, 0.75, 0.375]);
        assert_eq!(file.len(), data.len());
        file.validate_bounds().unwrap();
    }

    #[test]
    fn checkpoint_plane_position_rejects_distance_overflow() {
        let normal = [std::f32::consts::FRAC_1_SQRT_2, std::f32::consts::FRAC_1_SQRT_2, 0.0];
        let data = one_checkpoint_course(
            (normal, [1.0, 2.0, 3.0]),
            ([0.0, 0.0, 1.0], [4.0, 5.0, 6.0]),
            [1.0, 3.0, 3.0 / 8.0, 3.0 / 8.0],
            [8, 8],
        );
        let file = ColiFile::parse(&data).unwrap();
        let mut tx = file.begin_checkpoint_transaction();
        let error = tx
            .stage_checkpoint_plane_position(
                0,
                0,
                CheckpointPlaneKind::Start,
                [f32::MAX, f32::MAX, 3.0],
            )
            .unwrap_err();
        assert!(error.to_string().contains("distance must be finite"));
        assert_eq!(tx.staged_edits(), 0);
        assert_eq!(file.bytes(), data);
    }

    #[test]
    fn validate_bounds_accepts_the_checkpoint_extent_and_rejects_stale_values() {
        // x spans 1.0..4.0 and z spans 3.0..6.0, so each cell is 3/8.
        let good = one_checkpoint_course(
            ([0.0, 0.0, -1.0], [1.0, 2.0, 3.0]),
            ([0.0, 0.0, 1.0], [4.0, 5.0, 6.0]),
            [1.0, 3.0, 3.0 / 8.0, 3.0 / 8.0],
            [8, 8],
        );
        ColiFile::parse(&good).unwrap().validate_bounds().unwrap();

        let mut stale = good.clone();
        stale[0xc0..0xc4].copy_from_slice(&2.0f32.to_be_bytes());
        let error = ColiFile::parse(&stale)
            .unwrap()
            .validate_bounds()
            .unwrap_err();
        assert!(error.to_string().contains("bounds[0]"));

        let wrong_grid = one_checkpoint_course(
            ([0.0, 0.0, -1.0], [1.0, 2.0, 3.0]),
            ([0.0, 0.0, 1.0], [4.0, 5.0, 6.0]),
            [1.0, 3.0, 3.0 / 8.0, 3.0 / 8.0],
            [4, 4],
        );
        let error = ColiFile::parse(&wrong_grid)
            .unwrap()
            .validate_bounds()
            .unwrap_err();
        assert!(error.to_string().contains("grid_subdivisions"));
    }

    #[test]
    fn write_rejects_stale_checkpoint_bounds() {
        let mut data = one_checkpoint_course(
            ([0.0, 0.0, -1.0], [1.0, 2.0, 3.0]),
            ([0.0, 0.0, 1.0], [4.0, 5.0, 6.0]),
            [2.0, 3.0, 3.0 / 8.0, 3.0 / 8.0],
            [8, 8],
        );
        let file = ColiFile::parse(&data).unwrap();
        let mut writer = Writer::new();
        let error = file.write(&mut writer).unwrap_err();
        assert!(error.to_string().contains("bounds[0]"));
        assert!(writer.into_inner().is_empty());

        data[0xc0..0xc4].copy_from_slice(&1.0f32.to_be_bytes());
        let file = ColiFile::parse(&data).unwrap();
        let mut writer = Writer::new();
        file.write(&mut writer).unwrap();
        assert_eq!(writer.into_inner(), data);
    }

    #[test]
    fn track_node_0x08_target_has_proven_opaque_extent() {
        let track_ptr = HEADER_SIZE;
        let target_ptr = track_ptr + TrackNode::SIZE;
        let mut data = vec![0; target_ptr + 0x50];
        data[0x08..0x0c].copy_from_slice(&1u32.to_be_bytes());
        data[0x0c..0x10].copy_from_slice(&(track_ptr as u32).to_be_bytes());
        data[0x90..0x94].copy_from_slice(&(target_ptr as u32).to_be_bytes());
        data[track_ptr..track_ptr + 4].copy_from_slice(&1u32.to_be_bytes());
        data[track_ptr + 4..track_ptr + 8]
            .copy_from_slice(&(target_ptr as u32).to_be_bytes());
        data[track_ptr + 8..track_ptr + 12]
            .copy_from_slice(&(target_ptr as u32).to_be_bytes());
        data[target_ptr + 0x4c] = 1;
        data[target_ptr + 0x4d] = 0;
        data[target_ptr] = 0x02;
        data[target_ptr + 0x38..target_ptr + 0x3c]
            .copy_from_slice(&0xa5a5_0003u32.to_be_bytes());
        data[target_ptr + 0x40..target_ptr + 0x44]
            .copy_from_slice(&1.5f32.to_be_bytes());
        data[target_ptr + 0x44..target_ptr + 0x48]
            .copy_from_slice(&2.5f32.to_be_bytes());
        let file = ColiFile::parse(&data).unwrap();
        assert_eq!(
            file.track_node_0x08_control_mask(0).unwrap(),
            Some(0xa5a5_0003)
        );
        assert_eq!(file.track_node_0x08_is_track(0).unwrap(), Some(true));
        assert_eq!(
            file.track_node_0x04_checkpoint_connection_flags(0, 0)
                .unwrap(),
            Some(TrackNodeCheckpointConnectionFlags {
                connect_to_track_in: true,
                connect_to_track_out: false,
            })
        );
        assert_eq!(file.track_node_0x04_checkpoint_active(0, 0).unwrap(), Some(false));
        assert_eq!(
            file.track_node_0x04_checkpoint_distance_range(0, 0)
                .unwrap(),
            Some(TrackNodeCheckpointDistanceRange {
                start_distance: 1.5,
                end_distance: 2.5,
            })
        );
        assert_eq!(
            file.track_node_0x08_target_range(0).unwrap(),
            Some(target_ptr..target_ptr + 0x50)
        );
    }

    #[test]
    fn fog_and_trigger_views_are_exact_opaque_records() {
        let fog_ptr = HEADER_SIZE;
        let trigger_names = [
            "unknown_triggers",
            "visual_effect_triggers",
            "course_metadata_triggers",
            "arcade_checkpoint_triggers",
            "story_object_triggers",
        ];
        let trigger_sizes = [0x24usize, 0x24, 0x24, 0x24, 0x38];
        let mut cursor = fog_ptr + 0x24;
        let mut trigger_ptrs = Vec::with_capacity(trigger_names.len());
        for &size in &trigger_sizes {
            trigger_ptrs.push(cursor);
            cursor += 2 * size;
        }
        let mut data = vec![0u8; cursor];
        data[0x84..0x88].copy_from_slice(&(fog_ptr as u32).to_be_bytes());
        for (index, (&ptr, &size)) in trigger_ptrs.iter().zip(&trigger_sizes).enumerate() {
            let header_offset = 0x94 + index * 8;
            data[header_offset..header_offset + 4].copy_from_slice(&2u32.to_be_bytes());
            data[header_offset + 4..header_offset + 8]
                .copy_from_slice(&(ptr as u32).to_be_bytes());
            for (record, byte) in data[ptr..ptr + 2 * size].iter_mut().enumerate() {
                *byte = (index as u8).wrapping_mul(0x20).wrapping_add(record as u8);
            }
        }
        data[fog_ptr..fog_ptr + 0x24].fill(0xF0);

        let mut file = ColiFile::parse(&data).unwrap();
        assert_eq!(file.fog_bytes().unwrap(), &[0xF0; 0x24]);
        assert_eq!(file.fog().unwrap().len(), 1);
        file.fog_mut()
            .unwrap()
            .replace_raw(0, &[0xF1; 0x24])
            .unwrap();
        assert_eq!(file.fog_bytes().unwrap(), &[0xF1; 0x24]);
        assert!(file.fog_mut().unwrap().replace_raw(0, &[0; 0x23]).is_err());

        let mut replace = [0xA5; 0x24];
        macro_rules! check_trigger {
            ($view:ident, $view_mut:ident, $bytes:ident) => {
                let view = file.$view().unwrap();
                assert_eq!(view.len(), 2);
                assert_eq!(view.get(2), None);
                assert_eq!(file.$bytes().unwrap().len(), 2 * 0x24);
                replace[0] = view.get(0).unwrap()[0].wrapping_add(1);
                file.$view_mut().unwrap().replace_raw(1, &replace).unwrap();
                assert_eq!(file.$view().unwrap().get(1).unwrap(), &replace);
                assert!(
                    file.$view_mut()
                        .unwrap()
                        .replace_raw(0, &[0; 0x23])
                        .is_err()
                );
            };
        }
        check_trigger!(
            unknown_triggers,
            unknown_triggers_mut,
            unknown_triggers_bytes
        );
        check_trigger!(
            visual_effect_triggers,
            visual_effect_triggers_mut,
            visual_effect_triggers_bytes
        );
        check_trigger!(
            course_metadata_triggers,
            course_metadata_triggers_mut,
            course_metadata_triggers_bytes
        );
        check_trigger!(
            arcade_checkpoint_triggers,
            arcade_checkpoint_triggers_mut,
            arcade_checkpoint_triggers_bytes
        );
        let story = file.story_object_triggers().unwrap();
        assert_eq!(story.len(), 2);
        assert_eq!(story.get(2), None);
        assert_eq!(file.story_object_triggers_bytes().unwrap().len(), 2 * 0x38);
        let mut replace_story = [0xA5; 0x38];
        replace_story[0] = story.get(0).unwrap()[0].wrapping_add(1);
        file.story_object_triggers_mut()
            .unwrap()
            .replace_raw(1, &replace_story)
            .unwrap();
        assert_eq!(
            file.story_object_triggers().unwrap().get(1).unwrap(),
            &replace_story
        );
        assert!(
            file.story_object_triggers_mut()
                .unwrap()
                .replace_raw(0, &[0; 0x37])
                .is_err()
        );
        assert_eq!(file.len(), data.len());
        assert_eq!(file.serialize().len(), data.len());
    }

    #[test]
    fn trigger_views_reject_count_pointer_mismatch_and_truncation() {
        let mut data = vec![0u8; HEADER_SIZE + 0x24];
        data[0x94..0x98].copy_from_slice(&1u32.to_be_bytes());
        assert!(ColiFile::parse(&data).is_err());
        data[0x98..0x9c].copy_from_slice(&(HEADER_SIZE as u32).to_be_bytes());
        assert!(ColiFile::parse(&data).is_ok());
        data[0x94..0x98].copy_from_slice(&2u32.to_be_bytes());
        assert!(ColiFile::parse(&data).unwrap().unknown_triggers().is_err());
    }

    #[test]
    fn unknown_colliders_are_opaque_fixed_records_with_exact_replacement() {
        let collider_ptr = HEADER_SIZE;
        let mut data = vec![0u8; collider_ptr + 72];
        data[0x5c..0x60].copy_from_slice(&2u32.to_be_bytes());
        data[0x60..0x64].copy_from_slice(&(collider_ptr as u32).to_be_bytes());
        for (index, byte) in data[collider_ptr..].iter_mut().enumerate() {
            *byte = (index as u8).wrapping_add(0x40);
        }

        let mut file = ColiFile::parse(&data).unwrap();
        let view = file.unknown_colliders().unwrap();
        assert_eq!(view.len(), 2);
        assert_eq!(view.iter().count(), 2);
        let first: [u8; 36] = (0x40..0x64).collect::<Vec<_>>().try_into().unwrap();
        assert_eq!(view.get(0), Some(&first));
        assert_eq!(view.get(2), None);
        assert_eq!(file.unknown_colliders_bytes().unwrap().len(), 72);

        let replacement = [0xA5; 36];
        file.unknown_colliders_mut()
            .unwrap()
            .replace_raw(1, &replacement)
            .unwrap();
        assert_eq!(file.unknown_colliders().unwrap().get(1), Some(&replacement));
        assert_eq!(file.len(), data.len());
        assert!(
            file.unknown_colliders_mut()
                .unwrap()
                .replace_raw(2, &replacement)
                .is_err()
        );
        assert!(
            file.unknown_colliders_mut()
                .unwrap()
                .replace_raw(0, &[0; 35])
                .is_err()
        );
    }

    #[test]
    fn origin_objects_decode_be_pointers_and_validate_record_starts() {
        let static_ptr = HEADER_SIZE;
        let origin_ptr = static_ptr + 32;
        let mut data = vec![0; origin_ptr + 12];
        data[0x64..0x68].copy_from_slice(&2u32.to_be_bytes());
        data[0x68..0x6c].copy_from_slice(&(static_ptr as u32).to_be_bytes());
        data[0x6c..0x70].copy_from_slice(&3u32.to_be_bytes());
        data[0x70..0x74].copy_from_slice(&(origin_ptr as u32).to_be_bytes());
        data[origin_ptr..origin_ptr + 4].copy_from_slice(&(static_ptr as u32).to_be_bytes());
        data[origin_ptr + 4..origin_ptr + 8]
            .copy_from_slice(&((static_ptr + 16) as u32).to_be_bytes());
        data[origin_ptr + 8..origin_ptr + 12].copy_from_slice(&(static_ptr as u32).to_be_bytes());

        let file = ColiFile::parse(&data).unwrap();
        let origins = file.origin_objects().unwrap();
        assert_eq!(origins.raw_bytes(), &data[origin_ptr..]);
        assert_eq!(
            origins
                .iter()
                .map(|p| p.static_object_index())
                .collect::<Vec<_>>(),
            [0, 1, 0]
        );
        assert_eq!(origins.get(1).unwrap().raw(), (static_ptr + 16) as u32);

        let mut invalid = data;
        invalid[origin_ptr + 4..origin_ptr + 8]
            .copy_from_slice(&((static_ptr + 4) as u32).to_be_bytes());
        let error = ColiFile::parse(&invalid)
            .unwrap()
            .origin_objects()
            .unwrap_err();
        assert!(error.to_string().contains("record start"));
    }

    fn one_node_course(length: f32) -> Vec<u8> {
        let mut data = vec![0u8; HEADER_SIZE];
        data[0x08..0x0C].copy_from_slice(&1u32.to_be_bytes());
        data[0x0C..0x10].copy_from_slice(&(HEADER_SIZE as u32).to_be_bytes());
        data[0x90..0x94].copy_from_slice(&((HEADER_SIZE + 12) as u32).to_be_bytes());
        data.extend_from_slice(&[0xA5; 12]);
        data.extend_from_slice(&length.to_be_bytes());
        data.extend_from_slice(&[0x5A; 4]);
        data
    }

    #[test]
    fn reads_and_replaces_track_length_value_in_place() {
        let data = one_node_course(7958.78);
        let mut file = ColiFile::parse(&data).unwrap();
        assert_eq!(file.track_length_value().unwrap(), 7958.78);
        file.set_track_length_value(9000.5).unwrap();
        assert_eq!(file.track_length_value().unwrap(), 9000.5);
        let expected = one_node_course(9000.5);
        assert_eq!(file.bytes(), expected.as_slice());
        assert_eq!(ColiFile::parse(file.bytes()).unwrap().bytes(), file.bytes());
    }

    #[test]
    fn rejects_invalid_track_length_values_without_mutation() {
        let mut file = ColiFile::parse(&one_node_course(100.0)).unwrap();
        for bad in [0.0, -1.0, f32::NAN, f32::INFINITY] {
            assert!(file.set_track_length_value(bad).is_err(), "{bad}");
        }
        assert_eq!(file.bytes(), one_node_course(100.0).as_slice());
    }

    #[test]
    fn track_length_value_requires_four_bytes_at_the_target() {
        let mut data = one_node_course(1.0);
        data.truncate(HEADER_SIZE + 12);
        let mut file = ColiFile::parse(&data).unwrap();
        assert!(file.track_length_value().is_err());
        assert!(file.set_track_length_value(5.0).is_err());
        assert_eq!(file.bytes(), data.as_slice());
    }

    #[test]
    fn surface_attribute_area_semantic_edits_are_checked_and_fixed_width() {
        let mut raw = [0_u8; SurfaceAttributeArea::SIZE];
        raw[0x00..0x04].copy_from_slice(&12.5_f32.to_be_bytes());
        let original = raw;
        {
            let mut view = SurfaceAttributeAreasMut::new(&mut raw);
            view.set_start_distance(0, 25.0).unwrap();
            assert_eq!(view.get(0).unwrap().start_distance(), 25.0);
            assert!(view.set_end_distance(0, f32::NAN).is_err());
            assert_eq!(view.get(0).unwrap().end_distance(), 0.0);
        }
        assert_eq!(raw.len(), original.len());
        assert_eq!(&raw[0x00..0x04], &25.0_f32.to_be_bytes());
    }
}
