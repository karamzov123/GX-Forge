//! Deterministic, lossless project-folder storage for one GX course.

use gx_formats::{
    disc::Disc,
    disc_writer::{DiscFile, write_same_size_replacements},
    lz,
};
use gx_track::{CourseSlot, OpaqueAsset};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    fs, io,
    io::Write,
    path::{Component, Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};
use thiserror::Error;

mod custom;
pub use custom::{
    BarrierTexture, CUSTOM_PREFIX, CustomAssets, CustomReport, CustomVisuals, MAX_PNG_BYTES, MAX_TEXTURE_SIDE, RoadTexture, SceneryModel,
    SceneryPart, TextureSource, find_own, no_links, own_file, read_own,
};
mod build;
pub use build::{BuildReport, GmaReport, SURFACE_ART, SurfaceArt, TrackVisuals};

mod workspace;
pub use workspace::{BuiltPcTrack, BuiltTrack, PcMapSet, TrackWorkspace, fzgx_pc_mods_dir};

pub mod capabilities;
pub use capabilities::{CapabilityGauge, CapabilityLevel, GcCapabilities};

pub mod follow;
mod goal;
mod lanes;
pub use follow::SceneryReport;

pub mod course;
mod lens;
pub use lens::{LENS_ASSET, LensReport};

pub mod designs;
pub mod looks;
pub mod road_art;
pub mod scenery;
pub mod sky;
mod own_sky;
pub mod pack;
pub mod replace;
pub use scenery::{PlacedModel, SCENERY_ASSET};

/// What [`ProjectFolder::edit_track_graph`] did: the track-graph edit and
/// the scenery that followed it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TrackEditReport {
    pub edit: gx_track::edit::EditReport,
    pub scenery: SceneryReport,
}

const MANIFEST_VERSION: u32 = 3;
const LEGACY_MANIFEST_VERSION: u32 = 1;
const PREVIOUS_MANIFEST_VERSION: u32 = 2;
const MANIFEST: &str = "project.json";
const COLI: &str = "coli.bin";
const ASSETS_DIR: &str = "assets";
const MAX_MANIFEST_BYTES: u64 = 4 * 1024 * 1024;
const MAX_ASSET_BYTES: u64 = 64 * 1024 * 1024;
const MAX_ASSETS: usize = 4096;
const MAX_PROJECT_BYTES: u64 = 512 * 1024 * 1024;
static SAVE_SEQUENCE: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Error)]
pub enum ProjectError {
    #[error("project I/O at {path}: {source}")]
    Io { path: PathBuf, source: io::Error },
    #[error("invalid project manifest: {0}")]
    Manifest(#[from] serde_json::Error),
    #[error("project input exceeds safety limit: {0}")]
    ManifestLimit(String),
    #[error("unsupported project version {0}")]
    Version(u32),
    #[error("invalid asset name: {0}")]
    InvalidAssetName(String),
    #[error("project contains unlisted or missing files: {0}")]
    UnlistedProjectEntry(String),
    #[error("{} already exists: choose another name", .0.display())]
    Exists(PathBuf),
    #[error("project verification failed: {0}")]
    Verification(String),
    #[error("project path is a symlink: {0}")]
    Symlink(PathBuf),
    #[error("invalid target slot: {0}")]
    Slot(#[from] gx_track::TrackError),
    #[error("invalid COLI data: {0}")]
    Coli(#[from] gx_formats::Error),
    #[error("required ISO asset missing: {0}")]
    MissingIsoAsset(String),
    #[error("project is missing exactly one COLI provenance asset: {0}")]
    MissingProjectColiAsset(String),
    #[error(
        "edited COLI is {edited} bytes but the source course is {original}; size changes are unsupported"
    )]
    ColiSizeChanged { original: usize, edited: usize },
    #[error("resized COLI exceeds the retail stage budget: {0}")]
    Budget(#[from] gx_track::budget::BudgetError),
    #[error(
        "{name} decompresses to {edited} bytes but the source file is {original}; size changes are unsupported"
    )]
    AssetSizeChanged {
        name: String,
        original: usize,
        edited: usize,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct ProjectFolder {
    pub target_slot: CourseSlot,
    pub coli: gx_formats::coli::ColiFile,
    pub assets: Vec<OpaqueAsset>,
}

#[derive(Debug, Deserialize)]
struct ManifestVersionEnvelope {
    version: u32,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    version: u32,
    target_slot: u8,
    #[serde(default)]
    coli: Option<FileDigest>,
    assets: Vec<ManifestAsset>,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ManifestAsset {
    name: String,
    #[serde(default)]
    byte_len: Option<u64>,
    #[serde(default)]
    sha256: Option<String>,
    #[serde(default)]
    origin: Option<AssetOrigin>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct FileDigest {
    byte_len: u64,
    sha256: String,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct AssetOrigin {
    kind: String,
    fst_path: String,
    course_slot: u8,
}

#[derive(Debug, Clone, Serialize)]
pub struct FileVerification {
    pub name: String,
    pub byte_len: u64,
    pub sha256: String,
    pub expected_sha256: String,
    pub matches: bool,
}
#[derive(Debug, Clone, Serialize)]
pub struct ProjectVerification {
    pub manifest_version: u32,
    pub target_slot: u8,
    pub coli: FileVerification,
    pub assets: Vec<FileVerification>,
    pub coli_provenance_matches: bool,
}

/// The game's own code (`main.rel`), packed and encrypted.
const MODULE: &str = "enemy_line/line__.bin";

/// The stage model of moving part `i`.
fn moving_model(i: usize) -> String {
    format!("GXF_MOVE{}", i + 1)
}

impl ProjectFolder {
    pub fn new(target_slot: CourseSlot, coli: gx_formats::coli::ColiFile) -> Self {
        Self {
            target_slot,
            coli,
            assets: Vec::new(),
        }
    }

    pub fn export_coli_bytes(&self) -> Vec<u8> {
        self.coli.bytes().to_vec()
    }

    /// Apply one checked checkpoint-plane position edit transactionally.
    pub fn set_checkpoint_plane_position(
        &mut self,
        node_index: usize,
        checkpoint_index: usize,
        plane: gx_formats::coli::CheckpointPlaneKind,
        position: [f32; 3],
    ) -> Result<(), ProjectError> {
        let mut transaction = self.coli.begin_checkpoint_transaction();
        transaction.stage_checkpoint_plane_position(
            node_index,
            checkpoint_index,
            plane,
            position,
        )?;
        transaction.commit(&mut self.coli)?;
        Ok(())
    }

    /// Recompile, from the segment curves, every checkpoint record on a
    /// childless root segment with one checkpoint. Its time range, start
    /// distance and flag bytes are kept. Bounds are recomputed. Returns the
    /// number of records rewritten. See `gx_track::checkpoints`.
    pub fn recompile_checkpoints(&mut self) -> Result<usize, ProjectError> {
        use gx_track::checkpoints::{RECORD_SIZE, compile};
        use gx_track::curve::SegmentCurves;
        let mut bytes = self.coli.bytes().to_vec();
        let word = |bytes: &[u8], offset: usize| -> Result<u32, ProjectError> {
            bytes
                .get(offset..offset + 4)
                .map(|w| u32::from_be_bytes([w[0], w[1], w[2], w[3]]))
                .ok_or_else(|| ProjectError::Verification(format!("COLI read at {offset:#x} out of range")))
        };
        let nodes = word(&bytes, 0x0c)? as usize;
        let mut rewritten = 0;
        for node in 0..word(&bytes, 0x08)? as usize {
            let entry = nodes + node * 12;
            let (count, record, segment) = (
                word(&bytes, entry)?,
                word(&bytes, entry + 4)? as usize,
                word(&bytes, entry + 8)? as usize,
            );
            if count != 1 || segment == 0 || (word(&bytes, segment + 0xc)? as i32) > 0 {
                continue;
            }
            let curves = SegmentCurves::read(&bytes, segment)
                .map_err(|error| ProjectError::Verification(error.to_string()))?;
            let float = |offset: usize| word(&bytes, offset).map(f32::from_bits);
            let compiled = compile(&curves, float(record)?, float(record + 4)?, float(record + 0x40)?);
            let target = record
                .checked_add(RECORD_SIZE)
                .and_then(|end| bytes.get_mut(record..end))
                .ok_or_else(|| ProjectError::Verification(format!("checkpoint record {record:#x} out of range")))?;
            let mut flags = [0u8; 4];
            flags.copy_from_slice(&target[0x4c..RECORD_SIZE]);
            target.copy_from_slice(&compiled.to_bytes(flags));
            rewritten += 1;
        }
        gx_formats::coli::recompute_checkpoint_bounds(&mut bytes)?;
        let coli = gx_formats::coli::ColiFile::from_bytes(&bytes)?;
        coli.validate_bounds()?;
        self.coli = coli;
        Ok(rewritten)
    }

    /// Move one COLI dynamic object (translation `+0x0c`), same length.
    pub fn set_dynamic_object_translation(&mut self, index: usize, translation: [f32; 3]) -> Result<(), ProjectError> {
        let bytes = gx_formats::coli_layout::set_dynamic_object_translation(self.coli.bytes(), index, translation)?;
        self.coli = gx_formats::coli::ColiFile::from_bytes(&bytes)?;
        Ok(())
    }

    /// Replace one keyframe value on a track node's root-segment curve.
    pub fn set_curve_keyframe_value(
        &mut self,
        node: usize,
        channel: usize,
        index: usize,
        value: f32,
    ) -> Result<(), ProjectError> {
        let bytes = gx_formats::coli_layout::set_curve_keyframe_value(
            self.coli.bytes(),
            node,
            channel,
            index,
            value,
        )?;
        self.coli = gx_formats::coli::ColiFile::from_bytes(&bytes)?;
        Ok(())
    }

    /// Rung 2a: append a copy of the whole track graph and repoint the header
    /// at it; `scrub` zeroes the old copy. See `gx_formats::coli_layout`.
    pub fn append_track_graph(&mut self, scrub: bool) -> Result<(), ProjectError> {
        let bytes = gx_formats::coli_layout::append_track_graph(self.coli.bytes(), scrub)?;
        self.coli = gx_formats::coli::ColiFile::from_bytes(&bytes)?;
        Ok(())
    }

    /// Milestone 4 exact import: decode the track graph into the tree model
    /// (`gx_formats::coli_layout::TrackGraph`) and write it back appended,
    /// keeping the header bounds. The course must race as before.
    pub fn reimport_track_graph(&mut self) -> Result<gx_formats::coli_layout::TrackGraph, ProjectError> {
        let graph = gx_formats::coli_layout::read_track_graph(self.coli.bytes())?;
        let bytes = gx_formats::coli_layout::write_track_graph(self.coli.bytes(), &graph, false)?;
        self.coli = gx_formats::coli::ColiFile::from_bytes(&bytes)?;
        Ok(graph)
    }

    /// Milestone 4 step 2: apply track edits (`gx_track::edit`) to the
    /// course's imported retail track graph and write it back appended,
    /// with checkpoint records, distances, bounds and grid recomputed. The
    /// project is unchanged on error.
    pub fn edit_track_graph(
        &mut self,
        ops: &[gx_track::edit::EditOp],
        options: gx_track::edit::EditOptions,
    ) -> Result<TrackEditReport, ProjectError> {
        let before = gx_formats::coli_layout::read_track_graph(self.coli.bytes())?;
        let (bytes, edit) = gx_track::edit::edit_track(self.coli.bytes(), ops, options)
            .map_err(|error| ProjectError::Verification(error.to_string()))?;
        let after = gx_formats::coli_layout::read_track_graph(&bytes)?;
        // The scenery built around the road follows it (`follow`).
        let name = format!("stage/st{:02}.gma.lz", self.target_slot.get());
        let stage = self.assets.iter().position(|asset| asset.name == name);
        let gma = match stage {
            Some(index) => lz::decompress(&self.assets[index].bytes)?,
            None => Vec::new(),
        };
        let followed = follow::follow_track_edit(&before, &after, &bytes, (!gma.is_empty()).then_some(gma.as_slice()))?;
        let coli = gx_formats::coli::ColiFile::from_bytes(&followed.coli)?;
        coli.validate_bounds()?;
        self.coli = coli;
        if let (Some(index), Some(moved)) = (stage, &followed.gma) {
            // Keep the art as it was before the first move (`apply_lens`
            // starts from it).
            self.keep_retail_stage();
            let index = self.assets.iter().position(|asset| asset.name == name).unwrap_or(index);
            self.assets[index].bytes = lz::compress(moved);
        }
        Ok(TrackEditReport { edit, scenery: followed.report })
    }

    /// The course's track graph as a readable tree ([`gx_track::edit::describe`]).
    pub fn describe_track_graph(&self) -> Result<String, ProjectError> {
        let graph = gx_formats::coli_layout::read_track_graph(self.coli.bytes())?;
        Ok(gx_track::edit::describe(&graph))
    }

    /// Replace the track graph with a generated track (Rung 3b onward: its
    /// segment chain, checkpoints compiled from its curves, an all-nodes grid,
    /// recomputed bounds). The old graph stays in place, unreferenced. The
    /// destination slot's node limit is checked when patching
    /// ([`generated_node_limit`]).
    pub fn generate_track(&mut self, track: &gx_track::generate::GeneratedTrack) -> Result<(), ProjectError> {
        let bytes = gx_formats::coli_layout::append_generated_track(self.coli.bytes(), &track.to_graph())?;
        let coli = gx_formats::coli::ColiFile::from_bytes(&bytes)?;
        coli.validate_bounds()?;
        self.coli = coli;
        Ok(())
    }

    /// Replace the course's static-collision surfaces with `effects` on the
    /// generated track (dash plates, recover strips). Every retail surface is
    /// dropped, so the old course leaves no boosts, pits or hazards behind.
    /// Returns the number of polygons written.
    pub fn generate_surfaces(
        &mut self,
        track: &gx_track::generate::GeneratedTrack,
        effects: &gx_track::generate::Effects,
    ) -> Result<usize, ProjectError> {
        self.generate_surfaces_beside(track, effects, &[], false)
    }

    /// [`Self::generate_surfaces`], with `kept` staying as they are, and with
    /// `own_boards` the course's boost boards too.
    pub(crate) fn generate_surfaces_beside(
        &mut self,
        track: &gx_track::generate::GeneratedTrack,
        effects: &gx_track::generate::Effects,
        kept: &[gx_formats::coli_layout::SurfacePolygon],
        own_boards: bool,
    ) -> Result<usize, ProjectError> {
        let mut polygons = track
            .surface_polygons(effects)
            .map_err(|error| ProjectError::Verification(error.to_string()))?;
        polygons.extend_from_slice(kept);
        let mut bytes = gx_formats::coli_layout::replace_static_surfaces(self.coli.bytes(), &polygons)?;
        if !own_boards {
            bytes = place_dash_boards(bytes, track, effects, self.dash_board().is_some())?;
        }
        let coli = gx_formats::coli::ColiFile::from_bytes(&bytes)?;
        coli.validate_bounds()?;
        self.coli = coli;
        Ok(polygons.len())
    }

    /// Give the course the moving parts of `track`, which are drawn with the
    /// models [`Self::generate_visuals`] made for them. Returns how many.
    fn add_moving_parts(&mut self, track: &gx_track::generate::GeneratedTrack) -> Result<usize, ProjectError> {
        let cells: Vec<_> = track
            .moving_parts()
            .into_iter()
            .enumerate()
            .map(|(i, part)| gx_formats::coli_layout::MovingCell { pivot: part.pivot, keys: part.movement.keys(part.pivot), once: part.movement.once(), polygons: part.polygons, model: moving_model(i) })
            .collect();
        if !cells.is_empty() {
            self.coli = gx_formats::coli::ColiFile::from_bytes(&gx_formats::coli_layout::append_moving_cells(self.coli.bytes(), &cells)?)?;
        }
        Ok(cells.len())
    }

    /// Rung 3m: redraw the in-race minimap for `track` as seen by the
    /// minimap camera of `destination` (the slot the course will be patched
    /// into; the camera is read from the project's main.rel). The `C??_MAP`
    /// model's textures in the stage TPL are replaced in place. Returns the
    /// track's extent in view units (−1..1 is on the map).
    pub fn generate_minimap(
        &mut self,
        track: &gx_track::generate::GeneratedTrack,
        destination: CourseSlot,
    ) -> Result<[f32; 4], ProjectError> {
        let camera = self.minimap_camera(destination)?;
        self.draw_minimap(track, &camera)
    }

    /// The same through `camera`.
    fn draw_minimap(
        &mut self,
        track: &gx_track::generate::GeneratedTrack,
        camera: &gx_formats::minimap::MinimapCamera,
    ) -> Result<[f32; 4], ProjectError> {
        let prefix = format!("{:02}", self.target_slot.get());
        let (gma_name, tpl_name) = (format!("stage/st{prefix}.gma.lz"), format!("stage/st{prefix}.tpl.lz"));
        let asset = |name: &str| {
            self.assets
                .iter()
                .find(|asset| asset.name == name)
                .ok_or_else(|| ProjectError::MissingProjectColiAsset(name.to_owned()))
        };
        let gma = lz::decompress(&asset(&gma_name)?.bytes)?;
        // The game's own match (fn_1_791B0): "C??_MAP".
        let (_, start, end) = gx_formats::gma::named_models(&gma)?
            .into_iter()
            .find(|(name, _, _)| name.len() == 7 && name.starts_with('C') && &name[3..] == "_MAP")
            .ok_or_else(|| ProjectError::Verification(format!("{gma_name} has no C??_MAP model")))?;
        let model = &gma[start..end];
        let configs = model.get(0x18..0x1a).map_or(0, |b| u16::from_be_bytes([b[0], b[1]]) as usize);
        let images = gx_track::minimap::render(track, camera);
        let mut tpl = lz::decompress(&asset(&tpl_name)?.bytes)?;
        for config in 0..configs {
            let at = 0x40 + 0x20 * config + 4;
            let index = model
                .get(at..at + 2)
                .map(|b| u16::from_be_bytes([b[0], b[1]]) as usize)
                .ok_or_else(|| ProjectError::Verification("C??_MAP texture config is truncated".into()))?;
            let slot = gx_formats::minimap::texture_slot(&tpl, index)?;
            if (slot.width, slot.height) != (gx_track::minimap::SIZE, gx_track::minimap::SIZE) {
                return Err(ProjectError::Verification(format!("map texture {index} is {}x{}, not 128x128", slot.width, slot.height)));
            }
            let size = gx_track::minimap::SIZE;
            let data = match slot.format {
                0 => gx_formats::minimap::i4_chain(size, size, &images.grey, slot.levels)?,
                14 => gx_formats::minimap::cmpr_chain(size, size, &images.rgba, slot.levels)?,
                other => return Err(ProjectError::Verification(format!("map texture {index} has unsupported format {other}"))),
            };
            tpl = gx_formats::minimap::replace_texture(&tpl, index, &data)?;
        }
        let compressed = lz::compress(&tpl);
        self.assets
            .iter_mut()
            .find(|asset| asset.name == tpl_name)
            .ok_or_else(|| ProjectError::MissingProjectColiAsset(tpl_name.clone()))?
            .bytes = compressed;
        Ok(images.extent)
    }

    /// The minimap camera of `slot`, read from the project's main.rel
    /// (`enemy_line/line__.bin`).
    pub fn minimap_camera(&self, slot: CourseSlot) -> Result<gx_formats::minimap::MinimapCamera, ProjectError> {
        Ok(gx_formats::minimap::camera(&self.main_rel()?, u16::from(slot.get()))?)
    }

    /// Take the game's module (`enemy_line/line__.bin`) from `disc`, with
    /// `camera` for `slot` when it has another: it keeps what other courses
    /// were given there. Its length on the disc stays.
    fn set_map_camera(&mut self, disc: &Disc, slot: CourseSlot, camera: Option<gx_formats::minimap::MinimapCamera>) -> Result<(), ProjectError> {
        use gx_formats::{line, minimap};
        let id = u16::from(slot.get());
        let Some(asset) = self.assets.iter_mut().find(|asset| asset.name == MODULE) else { return Ok(()) };
        let mut bytes = disc.read(MODULE)?;
        if let Some(camera) = camera.filter(|_| minimap::has_own_camera(id)) {
            let mut rel = line::decode_main_rel(&bytes, line::Region::Int)?;
            if minimap::camera(&rel, id).ok() != Some(camera) {
                minimap::set_camera(&mut rel, id, &camera)?;
                // The game reads the length of the stream from its header:
                // what is left of the file's place is never looked at.
                let mut packed = line::encode_main_rel(&rel, line::Region::Int);
                if packed.len() > bytes.len() {
                    return Err(ProjectError::Verification("the game's module with this track's map camera is larger than its place on the disc".into()));
                }
                packed.resize(bytes.len(), 0);
                bytes = packed;
            }
        }
        asset.bytes = bytes;
        Ok(())
    }

    /// Every retail slot with a usable minimap camera, decoding main.rel once.
    pub fn minimap_cameras(&self) -> Result<Vec<(CourseSlot, gx_formats::minimap::MinimapCamera)>, ProjectError> {
        let rel = self.main_rel()?;
        let mut cameras = Vec::new();
        for &id in gx_track::RETAIL_COURSE_SLOTS {
            if let Ok(camera) = gx_formats::minimap::camera(&rel, u16::from(id)) {
                cameras.push((CourseSlot::new(u16::from(id))?, camera));
            }
        }
        Ok(cameras)
    }

    fn main_rel(&self) -> Result<Vec<u8>, ProjectError> {
        let line = self
            .assets
            .iter()
            .find(|asset| asset.name == MODULE)
            .ok_or_else(|| ProjectError::MissingProjectColiAsset(MODULE.into()))?;
        Ok(gx_formats::line::decode_main_rel(&line.bytes, gx_formats::line::Region::Int)?)
    }

    /// Rungs 3c/3d: rebuild this project's stage GMA for the generated loop.
    /// The road model (and optionally a barrier model) is replaced by strips
    /// built from its own header, texture configs and chosen submesh (see
    /// `gx_formats::gcmf::strip_model_from_template`). Every model in `hide`
    /// becomes the retail header-only empty model. Models may change size
    /// (`gx_formats::gma::resize_model`); `patch_iso` packages a resized GMA
    /// within the retail stage budget. Returns the final GMA length.
    pub fn generate_visuals(
        &mut self,
        track: &gx_track::generate::GeneratedTrack,
        visuals: &LoopVisuals,
    ) -> Result<usize, ProjectError> {
        let name = format!("stage/st{:02}.gma.lz", self.target_slot.get());
        let asset = self
            .assets
            .iter_mut()
            .find(|asset| asset.name == name)
            .ok_or_else(|| ProjectError::MissingProjectColiAsset(name.clone()))?;
        let mut gma = lz::decompress(&asset.bytes)?;
        let template = |gma: &[u8], model: &str| -> Result<Vec<u8>, ProjectError> {
            let (_, start, end) = gx_formats::gma::named_models(gma)?
                .into_iter()
                .find(|entry| entry.0 == model)
                .ok_or_else(|| ProjectError::Verification(format!("{name} has no model {model}")))?;
            Ok(gma[start..end].to_vec())
        };
        let (road_model, road_submesh) = &visuals.road;
        // Road runs and tube walls share the road material; the walls are a
        // second, unlit submesh, as retail Long Pipe draws its pipes (the
        // lit walls rendered black in rungs 4c and 4d).
        let (mut lit, tube) = (track.road_strips_without(visuals.sections, &visuals.undrawn), track.tube_strips_without(visuals.sections, &visuals.tube_undrawn));
        let mut unlit = Vec::new();
        if visuals.road_unlit {
            unlit.append(&mut lit);
        }
        unlit.extend(tube);
        let mut road_template = template(&gma, road_model)?;
        if let Some(texture) = &visuals.custom.road_texture {
            // Custom road art: the template's base-colour config samples the
            // imported texture, and the strips repeat it at its own scale.
            road_template = gx_formats::gcmf::retexture_submesh(&road_template, *road_submesh, 0, texture.index)?;
            gx_track::generate::retile_road_strips(&mut lit, texture.across, texture.along);
            gx_track::generate::retile_road_strips(&mut unlit, texture.across, texture.along);
        }
        // (Retail looks may cover the whole road.)
        let road = if lit.is_empty() && unlit.is_empty() {
            gx_formats::gcmf::empty_model(&road_template)?
        } else {
            gx_formats::gcmf::strip_model_with_unlit(&road_template, *road_submesh, &lit, &unlit)?
        };
        gma = gx_formats::gma::resize_model(&gma, road_model, &road)?;
        // What moves is drawn as road, each part a model of its own.
        for (i, part) in track.moving_parts().iter().enumerate() {
            let mut strips = part.strips.clone();
            if let Some(texture) = &visuals.custom.road_texture {
                gx_track::generate::retile_road_strips(&mut strips, texture.across, texture.along);
            }
            let (lit, unlit) = if visuals.road_unlit { (Vec::new(), strips) } else { (strips, Vec::new()) };
            let model = gx_formats::gcmf::strip_model_with_unlit(&road_template, *road_submesh, &lit, &unlit)?;
            gma = gx_formats::gma::append_models(&gma, &[(moving_model(i).as_str(), model.as_slice())])?;
        }
        if let Some((barrier_model, barrier_submesh)) = &visuals.barrier {
            // Barriers line road runs only; a whole-lap tube has none, and the
            // model is emptied so the retail one does not show either.
            let mut strips = track.barrier_strips_without(visuals.sections, &visuals.barrier_undrawn);
            let barrier = if strips.is_empty() {
                gx_formats::gcmf::empty_model(&template(&gma, barrier_model)?)?
            } else {
                let mut barrier_template = template(&gma, barrier_model)?;
                if let Some(texture) = &visuals.custom.barrier_texture {
                    barrier_template = gx_formats::gcmf::retexture_submesh(&barrier_template, *barrier_submesh, 0, texture.index)?;
                    gx_track::generate::retile_barrier_strips(&mut strips, texture.along);
                }
                gx_formats::gcmf::strip_model_from_template(&barrier_template, *barrier_submesh, &strips)?
            };
            gma = gx_formats::gma::resize_model(&gma, barrier_model, &barrier)?;
        }
        if let Some(pit) = &visuals.pit {
            let source = template(&gma, &pit.template)?;
            let built = if pit.strips.is_empty() {
                gx_formats::gcmf::empty_model(&source)?
            } else {
                gx_formats::gcmf::strip_model_from_template(&source, pit.submesh, &pit.strips)?
            };
            gma = gx_formats::gma::resize_model(&gma, &pit.model, &built)?;
        }
        if !visuals.custom.scenery.is_empty() && visuals.surface.is_none() {
            return Err(ProjectError::Verification(
                "scenery is drawn through the surface carrier model (its object has the identity transform); \
                 this build has no surface model"
                    .into(),
            ));
        }
        if let Some(surface) = &visuals.surface {
            if visuals.pit.as_ref().is_some_and(|pit| pit.model == surface.model) {
                return Err(ProjectError::Verification(
                    "surface and recover visuals must use distinct carrier models".into(),
                ));
            }
            let carrier = template(&gma, &surface.model)?;
            // Scenery: world-space submeshes in the road's material form
            // (position, normal, one uv set), one per placed model, appended
            // after the surface art.
            let mut parts = surface.parts.clone();
            if !visuals.custom.scenery.is_empty() {
                let material = gx_formats::gcmf::SourceMaterial::from_model(&road_template, *road_submesh)?;
                if gx_formats::gcmf::vertex_floats(u32::from_be_bytes([material.header[0x1c], material.header[0x1d], material.header[0x1e], material.header[0x1f]])) != Some(8) {
                    return Err(ProjectError::Verification("scenery needs a road submesh with position, normal and one uv set".into()));
                }
                for item in &visuals.custom.scenery {
                    parts.push(gx_formats::gcmf::MaterialPart {
                        material: material.with_textures(&vec![item.texture; material.configs.len()])?,
                        strips: item.strips.clone(),
                        unlit: visuals.road_unlit,
                    });
                }
            }
            let built = if parts.iter().all(|part| part.strips.is_empty()) {
                gx_formats::gcmf::empty_model(&carrier)?
            } else {
                gx_formats::gcmf::material_model(&carrier, &parts)?
            };
            gma = gx_formats::gma::resize_model(&gma, &surface.model, &built)?;
        }
        for model in &visuals.hide {
            let empty = gx_formats::gcmf::empty_model(&template(&gma, model)?)?;
            gma = gx_formats::gma::resize_model(&gma, model, &empty)?;
        }
        asset.bytes = lz::compress(&gma);
        let len = gma.len();
        self.generate_course_preview(track)?;
        Ok(len)
    }

    /// Rebuild the course-select preview `SEL##_COURSE` in `selst##.gma`,
    /// which the race also draws as the minimap, as a double-sided road
    /// strip in world coordinates (retail previews are 1:1 copies of the
    /// course). The GMA keeps its decompressed length, so patching needs no
    /// resize: the strip is as fine as the retail model's size allows, and the
    /// file is zero-padded back to its length. Projects without the file
    /// (imported before it was, or slots 49/50) are left alone.
    pub fn generate_course_preview(&mut self, track: &gx_track::generate::GeneratedTrack) -> Result<(), ProjectError> {
        let prefix = format!("{:02}", self.target_slot.get());
        // (Course 21 names it the other way round.)
        let (name, names) = (format!("stage/selst{prefix}.gma.lz"), [format!("SEL{prefix}_COURSE"), format!("SEL_COURSE{prefix}")]);
        let Some(asset) = self.assets.iter_mut().find(|asset| asset.name == name) else {
            return Ok(());
        };
        let original = lz::decompress(&asset.bytes)?;
        let (model, start, end) = gx_formats::gma::named_models(&original)?
            .into_iter()
            .find(|entry| names.contains(&entry.0))
            .ok_or_else(|| ProjectError::Verification(format!("{name} has no model {}", names[0])))?;
        let template = &original[start..end];
        // 0x60 header, 0x60 submesh header, a NOP, then 4 vertices of 32
        // bytes per section (both sides) plus 3 bytes per strip.
        let mut sections = (end - start).saturating_sub(0x100) / 128;
        loop {
            if sections < 8 {
                return Err(ProjectError::Verification(format!("{model} is too small for a minimap strip")));
            }
            let strips: Vec<Vec<[f32; 8]>> = track
                .preview_strips(sections)
                .into_iter()
                .flat_map(|strip| {
                    let back = strip
                        .chunks(2)
                        .flat_map(|pair| {
                            let [left, right] = [pair[0], pair[1]];
                            let flip = |mut v: [f32; 8]| {
                                v[3..6].iter_mut().for_each(|n| *n = -*n);
                                v
                            };
                            [flip(right), flip(left)]
                        })
                        .collect();
                    [strip, back]
                })
                .collect();
            let built = gx_formats::gcmf::strip_model_from_template(template, 0, &strips)?;
            let mut gma = gx_formats::gma::resize_model(&original, &model, &built)?;
            if gma.len() <= original.len() {
                gma.resize(original.len(), 0);
                asset.bytes = lz::compress(&gma);
                return Ok(());
            }
            sections = sections * 9 / 10;
        }
    }

    /// Insert `gap` zero bytes after the COLI header, moving and rewriting
    /// every loader-relocated pointer. See `gx_formats::coli_layout`.
    pub fn insert_coli_gap(&mut self, gap: usize) -> Result<(), ProjectError> {
        let bytes = gx_formats::coli_layout::insert_gap(
            self.coli.bytes(),
            gx_formats::coli::HEADER_SIZE,
            gap,
        )?;
        self.coli = gx_formats::coli::ColiFile::from_bytes(&bytes)?;
        Ok(())
    }

    /// Replace one checkpoint-grid cell's node list without changing its
    /// length. The staged COLI is reparsed, so the list must stay strictly
    /// increasing and within the track-node count.
    pub fn set_checkpoint_grid_list(
        &mut self,
        cell: usize,
        indices: &[u16],
    ) -> Result<(), ProjectError> {
        let mut raw = Vec::new();
        raw.try_reserve_exact(indices.len().saturating_add(1).saturating_mul(2))
            .map_err(|_| gx_formats::Error::Coli("checkpoint grid list is too large".into()))?;
        for index in indices {
            raw.extend_from_slice(&index.to_be_bytes());
        }
        raw.extend_from_slice(&[0xff, 0xff]);
        let mut transaction = self.coli.begin_checkpoint_transaction();
        transaction.stage_checkpoint_list(cell, &raw)?;
        transaction.commit(&mut self.coli)?;
        Ok(())
    }

    /// Patch preserved opaque assets, and an edited `coli.bin`, into an
    /// existing source ISO without changing any file extent.
    ///
    /// An edited COLI must keep its decompressed length. It is recompressed and
    /// zero-padded to the original `COLI_COURSE##.lz` extent. This is sound only
    /// for COLI: `loadColiCourse` (main.rel 0x801CE5D4) reads the 0x20-byte LZ
    /// header, then reads and allocates `(payload + 8)` rounded up to 32 bytes,
    /// and its decoder (0x801CD2D8) stops at `payload + 8`, so bytes past the
    /// header-declared payload are never decoded. Output allocation follows the
    /// unchanged decompressed size.
    ///
    /// A replaced `stage/st##.gma.lz` or `stage/st##.tpl.lz` asset whose size
    /// differs from the source file is accepted under the same rule: its LZ
    /// header must describe the whole stream, it must fit the source extent,
    /// and it must decompress to the source file's length; it is zero-padded.
    /// `loadStage` loads both through 0x801CD9B4 → 0x801CDA88, a streaming
    /// decoder that stops once `payload + 8` bytes are consumed, and sizes the
    /// output buffer from the header's decompressed size.
    pub fn patch_iso(
        &self,
        source: impl AsRef<Path>,
        destination: impl AsRef<Path>,
    ) -> Result<(), ProjectError> {
        self.patch_iso_into_slot(source, destination, self.target_slot)
    }

    /// Patch this project's course into `slot` of an existing source ISO.
    ///
    /// The project's `COLI_COURSE##.lz`, `st##.gma.lz`, and `st##.tpl.lz`
    /// assets are renamed from the project's target slot to `slot`; other
    /// assets keep their names. Every course file is fitted with
    /// [`fit_course_file`]; when `slot` differs from the target slot
    /// (transplant), a decompressed size smaller than the file it replaces is
    /// allowed. Runtime evidence: course 36 in slot 1 loads and races.
    pub fn patch_iso_into_slot(
        &self,
        source: impl AsRef<Path>,
        destination: impl AsRef<Path>,
        slot: CourseSlot,
    ) -> Result<(), ProjectError> {
        self.patch_iso_into_slot_with_options(source, destination, slot, false)
    }

    /// Like [`Self::patch_iso_into_slot`], optionally permitting stages that
    /// exceed GameCube retail budgets (relocating larger files into unused ISO
    /// space even above [`gx_track::budget::RETAIL_LIMITS`]).
    pub fn patch_iso_into_slot_with_options(
        &self,
        source: impl AsRef<Path>,
        destination: impl AsRef<Path>,
        slot: CourseSlot,
        allow_over_budget: bool,
    ) -> Result<(), ProjectError> {
        self.coli.validate_bounds()?;
        let expected_coli = format!("stage/COLI_COURSE{:02}.lz", self.target_slot.get());
        let coli_count = self
            .assets
            .iter()
            .filter(|asset| asset.name == expected_coli)
            .count();
        if coli_count != 1 {
            return Err(ProjectError::MissingProjectColiAsset(expected_coli));
        }
        let transplant = slot != self.target_slot;
        let coli_edited = self
            .assets
            .iter()
            .find(|asset| asset.name == expected_coli)
            .and_then(|asset| lz::decompress(&asset.bytes).ok())
            .is_some_and(|raw| raw != self.coli.bytes());
        let disc = Disc::open(source.as_ref())?;
        if !allow_over_budget {
            self.check_node_limit(&disc, slot)?;
        }
        let replacements = self
            .assets
            .iter()
            // Custom sources (PNG, GLB) live in the project only.
            .filter(|asset| !asset.name.starts_with(CUSTOM_PREFIX))
            .map(|asset| {
                let Some(name) = course_file_name(&asset.name, self.target_slot, slot) else {
                    return Ok(Some((
                        false,
                        DiscFile {
                            raw_path: asset.name.as_bytes().to_vec(),
                            bytes: asset.bytes.clone(),
                        },
                    )));
                };
                if name.starts_with("enemy_line/line") && name.ends_with(".bin") {
                    let Some(entry) = disc.find_raw(name.as_bytes()) else {
                        // Some story-only slots have no enemy_line file on disc;
                        // the engine falls back to its built-in 4-lane defaults.
                        return Ok(None);
                    };
                    if asset.bytes.len() == entry.size as usize {
                        return Ok(Some((
                            false,
                            DiscFile {
                                raw_path: name.into_bytes(),
                                bytes: asset.bytes.clone(),
                            },
                        )));
                    }
                    return Ok(None);
                }
                let is_coli = name.starts_with("stage/COLI_COURSE");
                let edited = is_coli && lz::decompress(&asset.bytes)? != self.coli.bytes();
                let stream = if edited {
                    lz::compress(self.coli.bytes())
                } else {
                    asset.bytes.clone()
                };
                let is_stage_art = name.starts_with("stage/st") && (name.ends_with(".gma.lz") || name.ends_with(".tpl.lz"));
                let is_preview = name.starts_with("stage/selst") && name.ends_with(".gma.lz");
                let allow_resize = (edited && (allow_over_budget || self.coli_resize_allowed(&disc, &name, &stream)?))
                    || (is_stage_art && (!transplant || coli_edited) && (allow_over_budget || self.stage_resize_allowed(&disc, &name, &stream)?))
                    || (is_preview && (!transplant || coli_edited) && (allow_over_budget || preview_resize_allowed(&disc, &name, &stream)?));
                let extent = disc
                    .find_raw(name.as_bytes())
                    .ok_or_else(|| ProjectError::MissingIsoAsset(name.clone()))?
                    .size as usize;
                if allow_resize && stream.len() > extent {
                    // Budget-approved COLI or GMA that outgrew its extent: move
                    // its FST entry into unused zero space instead of padding.
                    return Ok(Some((true, DiscFile { raw_path: name.into_bytes(), bytes: stream })));
                }
                let bytes = match fit_course_file(&disc, &name, stream, transplant, allow_resize) {
                    // The course preview/minimap model is cosmetic: when it
                    // does not fit another slot, that slot keeps its own.
                    Err(ProjectError::AssetSizeChanged { .. } | ProjectError::Coli(gx_formats::Error::Lz(_)))
                        if transplant && name.starts_with("stage/selst") =>
                    {
                        disc.read_raw(name.as_bytes())?
                    }
                    other => other?,
                };
                Ok(Some((false, DiscFile { raw_path: name.into_bytes(), bytes })))
            })
            .collect::<Result<Vec<Option<_>>, ProjectError>>()?
            .into_iter()
            .flatten()
            .collect::<Vec<_>>();
        drop(disc);
        let (relocated, same_size): (Vec<_>, Vec<_>) =
            replacements.into_iter().partition(|(relocate, _)| *relocate);
        let same_size: Vec<DiscFile> = same_size.into_iter().map(|(_, file)| file).collect();
        let relocated: Vec<DiscFile> = relocated.into_iter().map(|(_, file)| file).collect();
        if relocated.is_empty() {
            write_same_size_replacements(source.as_ref(), &same_size, destination.as_ref())?;
        } else {
            gx_formats::disc_writer::write_with_relocations(
                source.as_ref(),
                &same_size,
                &relocated,
                destination.as_ref(),
            )?;
        }
        Ok(())
    }

    /// Reject a track graph with more nodes than `slot` allows
    /// ([`generated_node_limit`]), unless its nodes carry the same checkpoints
    /// as the ones already in that slot on `disc` (a retail course, even
    /// relaid out, keeps its own special cases).
    fn check_node_limit(&self, disc: &Disc, slot: CourseSlot) -> Result<(), ProjectError> {
        let Some((limit, why)) = generated_node_limit(slot) else {
            return Ok(());
        };
        let ours = self.coli.track_nodes_bytes()?;
        let nodes = ours.len() / 12;
        if nodes <= limit {
            return Ok(());
        }
        let name = format!("stage/COLI_COURSE{:02}.lz", slot.get());
        let entry = disc
            .find_raw(name.as_bytes())
            .ok_or_else(|| ProjectError::MissingIsoAsset(name.clone()))?;
        let original = gx_formats::coli::ColiFile::from_bytes(&lz::decompress(&disc.read_entry(entry)?)?)?;
        if same_checkpoints(&self.coli, &original)? || same_node_structure(&self.coli, &original) {
            return Ok(());
        }
        Err(ProjectError::Verification(format!(
            "slot {} allows at most {limit} track nodes ({nodes} in this project): main.rel {why}; \
             regenerate with --slot {} or patch into another slot",
            slot.get(),
            slot.get()
        )))
    }

    /// A stage GMA or TPL whose decompressed length differs from the disc's
    /// (or whose stream outgrew its extent) may be packaged only within the
    /// retail stage budget, measured with
    /// this project's COLI and other stage file. `loadStage` sizes both
    /// buffers from the LZ header (see [`ProjectFolder::patch_iso`]); models
    /// are found through the directory, whose offsets
    /// `gx_formats::gma::resize_model` rewrites, and textures through the TPL
    /// descriptor table, whose offsets `gx_formats::stage_tpl::import_textures`
    /// rewrites.
    fn stage_resize_allowed(&self, disc: &Disc, name: &str, stream: &[u8]) -> Result<bool, ProjectError> {
        let entry = disc
            .find_raw(name.as_bytes())
            .ok_or_else(|| ProjectError::MissingIsoAsset(name.to_owned()))?;
        let original_lz = disc.read_entry(entry)?;
        if original_lz == stream {
            return Ok(false);
        }
        let original = lz::decompress(&original_lz)?.len();
        let edited = lz::decompress(stream)?.len();
        // Same length: the old rule (pad into the extent) unless the new
        // stream compresses worse and no longer fits (moved scenery).
        if original == edited && stream.len() <= entry.size as usize {
            return Ok(false);
        }
        let other = |ext: &str| -> Result<usize, ProjectError> {
            let other_name = format!("stage/st{:02}.{ext}.lz", self.target_slot.get());
            let asset = self
                .assets
                .iter()
                .find(|asset| asset.name == other_name)
                .ok_or_else(|| ProjectError::MissingProjectColiAsset(other_name.clone()))?;
            Ok(lz::decompress(&asset.bytes)?.len())
        };
        let (gma, tpl) = if name.ends_with(".tpl.lz") { (other("gma")?, edited) } else { (edited, other("tpl")?) };
        let coli_stream = lz::compress(self.coli.bytes());
        let footprint = gx_track::budget::StageFootprint::measure(self.coli.bytes(), &coli_stream, gma, tpl)?;
        footprint.check(&gx_track::budget::RETAIL_LIMITS)?;
        Ok(true)
    }

    /// A COLI whose decompressed length differs from the disc's may be packaged
    /// only within the retail stage budget; the GMA/TPL sizes come from this
    /// project's stage assets. Same-length COLI edits keep the existing rule.
    fn coli_resize_allowed(
        &self,
        disc: &Disc,
        name: &str,
        stream: &[u8],
    ) -> Result<bool, ProjectError> {
        let entry = disc
            .find_raw(name.as_bytes())
            .ok_or_else(|| ProjectError::MissingIsoAsset(name.to_owned()))?;
        let original = lz::decompress(&disc.read_entry(entry)?)?.len();
        if original == self.coli.bytes().len() {
            return Ok(false);
        }
        let declared = |suffix: &str| -> Result<usize, ProjectError> {
            let asset_name = format!("stage/st{:02}.{suffix}.lz", self.target_slot.get());
            let asset = self
                .assets
                .iter()
                .find(|asset| asset.name == asset_name)
                .ok_or_else(|| ProjectError::MissingProjectColiAsset(asset_name.clone()))?;
            Ok(lz::decompress(&asset.bytes)?.len())
        };
        let footprint = gx_track::budget::StageFootprint::measure(
            self.coli.bytes(),
            stream,
            declared("gma")?,
            declared("tpl")?,
        )?;
        footprint.check(&gx_track::budget::RETAIL_LIMITS)?;
        Ok(true)
    }

    pub fn import_iso(
        iso: impl AsRef<Path>,
        destination: impl AsRef<Path>,
        slot: u8,
    ) -> Result<(), ProjectError> {
        let slot = CourseSlot::new(u16::from(slot))?;
        let disc = Disc::open(iso.as_ref())?;
        let prefix = format!("{:02}", slot.get());
        let coli_path = format!("stage/COLI_COURSE{prefix}.lz");
        let required = [
            format!("stage/st{prefix}.gma.lz"),
            format!("stage/st{prefix}.tpl.lz"),
        ];
        let coli_compressed = disc
            .read(&coli_path)
            .map_err(|_| ProjectError::MissingIsoAsset(coli_path.clone()))?;
        let coli_bytes = lz::decompress(&coli_compressed)?;
        let coli = gx_formats::coli::ColiFile::from_bytes(&coli_bytes)?;
        let mut assets = vec![OpaqueAsset {
            name: coli_path,
            bytes: coli_compressed,
        }];
        for path in required {
            let bytes = disc
                .read(&path)
                .map_err(|_| ProjectError::MissingIsoAsset(path.clone()))?;
            assets.push(OpaqueAsset { name: path, bytes });
        }
        // Course-select preview, also drawn as the in-race minimap
        // (`SEL##_COURSE`); retail slots 49 and 50 have none.
        for path in [
            format!("stage/selst{prefix}.gma.lz"),
            format!("stage/selst{prefix}.tpl.lz"),
        ] {
            if disc.files().iter().any(|entry| entry.path == path) {
                let bytes = disc.read(&path)?;
                assets.push(OpaqueAsset { name: path, bytes });
            }
        }
        if disc
            .files()
            .iter()
            .any(|entry| entry.path == "enemy_line/line__.bin")
        {
            assets.push(OpaqueAsset {
                name: "enemy_line/line__.bin".into(),
                bytes: disc.read("enemy_line/line__.bin")?,
            });
        }
        Self {
            target_slot: slot,
            coli,
            assets,
        }
        .save(destination)
    }

    pub fn save(&self, destination: impl AsRef<Path>) -> Result<(), ProjectError> {
        let destination = destination.as_ref();
        self.coli.validate_bounds()?;
        validate_assets(&self.assets)?;
        let parent = destination.parent().unwrap_or_else(|| Path::new("."));
        fs::create_dir_all(parent).map_err(|source| io_err(parent, source))?;
        let tag = destination
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("project");
        let nonce = SAVE_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let temporary = parent.join(format!(".{tag}.tmp-{}-{nonce}", std::process::id()));
        fs::create_dir(&temporary).map_err(|source| io_err(&temporary, source))?;
        if let Err(error) = self.write_directory(&temporary) {
            let _ = fs::remove_dir_all(&temporary);
            return Err(error);
        }
        if let Err(source) = publish_directory_noreplace(&temporary, destination) {
            let _ = fs::remove_dir_all(&temporary);
            return Err(io_err(destination, source));
        }
        gx_formats::disc_writer::settle(destination).map_err(|source| io_err(destination, source))
    }

    fn write_directory(&self, directory: &Path) -> Result<(), ProjectError> {
        let mut assets = self.assets.iter().collect::<Vec<_>>();
        assets.sort_by(|a, b| a.name.cmp(&b.name));
        let manifest = Manifest {
            version: MANIFEST_VERSION,
            target_slot: self.target_slot.get(),
            coli: Some(file_digest(self.coli.bytes())),
            assets: assets
                .iter()
                .map(|a| ManifestAsset {
                    name: a.name.clone(),
                    byte_len: Some(a.bytes.len() as u64),
                    sha256: Some(sha256_hex(&a.bytes)),
                    origin: Some(AssetOrigin {
                        kind: "imported".into(),
                        fst_path: a.name.clone(),
                        course_slot: self.target_slot.get(),
                    }),
                })
                .collect(),
        };
        write_file(
            &directory.join(MANIFEST),
            &serde_json::to_vec_pretty(&manifest)?,
        )?;
        write_file(&directory.join(COLI), self.coli.bytes())?;
        for asset in assets {
            write_file(&directory.join(ASSETS_DIR).join(&asset.name), &asset.bytes)?;
        }
        Ok(())
    }

    /// Replace an existing project directory atomically after staging a complete snapshot.
    ///
    /// This is intentionally separate from [`Self::save`], which rejects existing
    /// destinations. On Linux the exchange is performed with `RENAME_EXCHANGE`;
    /// the previous directory becomes an owned temporary path and is removed only
    /// after publication.
    pub fn replace_existing(&self, destination: impl AsRef<Path>) -> Result<(), ProjectError> {
        let destination = destination.as_ref();
        self.coli.validate_bounds()?;
        validate_assets(&self.assets)?;
        let metadata =
            fs::symlink_metadata(destination).map_err(|source| io_err(destination, source))?;
        if !metadata.is_dir() {
            return Err(io_err(
                destination,
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "existing project destination is not a directory",
                ),
            ));
        }
        let parent = destination.parent().unwrap_or_else(|| Path::new("."));
        let tag = destination
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("project");
        let nonce = SAVE_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let temporary = parent.join(format!(".{tag}.tmp-replace-{}-{nonce}", std::process::id()));
        fs::create_dir(&temporary).map_err(|source| io_err(&temporary, source))?;
        if let Err(error) = self.write_directory(&temporary) {
            let _ = fs::remove_dir_all(&temporary);
            return Err(error);
        }
        if let Err(source) = exchange_directory(&temporary, destination) {
            let _ = fs::remove_dir_all(&temporary);
            return Err(io_err(destination, source));
        }
        let _ = fs::remove_dir_all(&temporary);
        Ok(())
    }

    pub fn verify(source: impl AsRef<Path>) -> Result<ProjectVerification, ProjectError> {
        let source = source.as_ref();
        let manifest_bytes = read_project_file_limited(source, MANIFEST, MAX_MANIFEST_BYTES)?;
        let envelope: ManifestVersionEnvelope = serde_json::from_slice(&manifest_bytes)?;
        if envelope.version != MANIFEST_VERSION {
            return Err(ProjectError::Verification(
                "verification requires a version 3 manifest; save the project to upgrade it".into(),
            ));
        }
        let manifest: Manifest = serde_json::from_slice(&manifest_bytes)?;
        let project = Self::load(source)?;
        let coli_expected = manifest.coli.as_ref().ok_or_else(|| {
            ProjectError::Verification("manifest is missing coli digest metadata".into())
        })?;
        let coli = file_verification(COLI, project.coli.bytes(), coli_expected);
        let mut assets = Vec::with_capacity(manifest.assets.len());
        for item in &manifest.assets {
            let origin = item.origin.as_ref().ok_or_else(|| {
            ProjectError::Verification(format!("asset {} is missing provenance metadata", item.name))
        })?;
        if origin.kind != "imported"
            || origin.fst_path != item.name
            || origin.course_slot != project.target_slot.get()
        {
            return Err(ProjectError::Verification(format!(
                "asset {} has invalid provenance metadata",
                item.name
            )));
        }
        let expected = match (item.byte_len, item.sha256.as_deref()) {
                (Some(byte_len), Some(sha256)) => FileDigest {
                    byte_len,
                    sha256: sha256.into(),
                },
                _ => {
                    return Err(ProjectError::Verification(format!(
                        "asset {} is missing digest metadata",
                        item.name
                    )))
                }
            };
            let asset = project
                .assets
                .iter()
                .find(|asset| asset.name == item.name)
                .ok_or_else(|| ProjectError::Verification(format!("missing asset {}", item.name)))?;
            assets.push(file_verification(&item.name, &asset.bytes, &expected));
        }
        let expected_coli_name = format!("stage/COLI_COURSE{:02}.lz", project.target_slot.get());
        let coli_provenance_matches = project
            .assets
            .iter()
            .find(|asset| asset.name == expected_coli_name)
            .map(|asset| lz::decompress(&asset.bytes).map(|bytes| bytes == project.coli.bytes()))
            .transpose()?
            .unwrap_or(false);
        Ok(ProjectVerification {
            manifest_version: envelope.version,
            target_slot: project.target_slot.get(),
            coli,
            assets,
            coli_provenance_matches,
        })
    }
    pub fn load(source: impl AsRef<Path>) -> Result<Self, ProjectError> {
        let source = source.as_ref();
        let manifest_bytes = read_project_file_limited(source, MANIFEST, MAX_MANIFEST_BYTES)?;
        let envelope: ManifestVersionEnvelope = serde_json::from_slice(&manifest_bytes)?;
        if !matches!(
            envelope.version,
            LEGACY_MANIFEST_VERSION | PREVIOUS_MANIFEST_VERSION | MANIFEST_VERSION
        ) {
            return Err(ProjectError::Version(envelope.version));
        }
        let manifest: Manifest = serde_json::from_slice(&manifest_bytes)?;
        if manifest.assets.len() > MAX_ASSETS {
            return Err(ProjectError::ManifestLimit(
                "too many project assets".into(),
            ));
        }
        let asset_root = if manifest.version == LEGACY_MANIFEST_VERSION {
            source.to_owned()
        } else {
            source.join(ASSETS_DIR)
        };
        let expected_names = manifest
            .assets
            .iter()
            .map(|asset| asset.name.clone())
            .collect::<BTreeSet<_>>();
        let mut actual_names = BTreeSet::new();
        collect_project_files(&asset_root, Path::new(""), &mut actual_names)?;
        if manifest.version == LEGACY_MANIFEST_VERSION {
            actual_names.remove(MANIFEST);
            actual_names.remove(COLI);
        }
        if actual_names != expected_names {
            return Err(ProjectError::UnlistedProjectEntry(format!(
                "manifest assets differ from files: expected {}, found {}",
                expected_names.len(),
                actual_names.len()
            )));
        }
        let target_slot = CourseSlot::new(manifest.target_slot as u16)?;
        let coli = gx_formats::coli::ColiFile::from_bytes(&read_project_file_limited(
            source,
            COLI,
            MAX_ASSET_BYTES,
        )?)?;
        let mut assets = Vec::new();
        assets.try_reserve(manifest.assets.len()).map_err(|error| {
            ProjectError::ManifestLimit(format!("asset reservation failed: {error}"))
        })?;
        let mut total_bytes = 0u64;
        for item in manifest.assets {
            validate_name(&item.name)?;
            let asset = OpaqueAsset {
                bytes: read_project_file_limited(&asset_root, &item.name, MAX_ASSET_BYTES)?,
                name: item.name,
            };
            total_bytes = total_bytes
                .checked_add(asset.bytes.len() as u64)
                .ok_or_else(|| {
                    ProjectError::ManifestLimit("project asset byte total overflow".into())
                })?;
            if total_bytes > MAX_PROJECT_BYTES {
                return Err(ProjectError::ManifestLimit(
                    "project assets exceed memory limit".into(),
                ));
            }
            assets.push(asset);
        }
        assets.sort_by(|a, b| a.name.cmp(&b.name));
        validate_assets(&assets)?;
        Ok(Self {
            target_slot,
            coli,
            assets,
        })
    }
}

fn validate_assets(assets: &[OpaqueAsset]) -> Result<(), ProjectError> {
    let mut names = assets
        .iter()
        .map(|asset| {
            validate_name(&asset.name)?;
            let key = asset.name.to_lowercase();
            let components = Path::new(&asset.name)
                .components()
                .map(|component| component.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>();
            Ok::<_, ProjectError>((key, components, asset.name.as_str()))
        })
        .collect::<Result<Vec<_>, _>>()?;
    names.sort_by(|left, right| left.0.cmp(&right.0));
    for pair in names.windows(2) {
        let same_components = pair[0]
            .1
            .iter()
            .zip(&pair[1].1)
            .all(|(left, right)| left == right);
        let prefix = pair[0].1.len() < pair[1].1.len()
            && pair[0]
                .1
                .iter()
                .zip(&pair[1].1)
                .all(|(left, right)| left == right);
        if pair[0].0 == pair[1].0
            || (same_components && pair[0].1.len() != pair[1].1.len())
            || prefix
        {
            return Err(ProjectError::InvalidAssetName(pair[1].2.to_owned()));
        }
    }
    Ok(())
}
fn validate_name(name: &str) -> Result<(), ProjectError> {
    let path = Path::new(name);
    if name == MANIFEST || name == COLI {
        return Err(ProjectError::InvalidAssetName(name.to_owned()));
    }
    if name.is_empty()
        || name.contains('\\')
        || path.is_absolute()
        || path
            .components()
            .any(|c| !matches!(c, Component::Normal(_)))
    {
        return Err(ProjectError::InvalidAssetName(name.to_owned()));
    }
    let canonical = path
        .components()
        .map(|component| component.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/");
    if canonical != name {
        return Err(ProjectError::InvalidAssetName(name.to_owned()));
    }
    Ok(())
}
fn write_file(path: &Path, bytes: &[u8]) -> Result<(), ProjectError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|source| io_err(parent, source))?;
    }
    let mut file = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(path)
        .map_err(|source| io_err(path, source))?;
    file.write_all(bytes)
        .map_err(|source| io_err(path, source))?;
    file.sync_all().map_err(|source| io_err(path, source))
}
fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn file_digest(bytes: &[u8]) -> FileDigest {
    FileDigest {
        byte_len: bytes.len() as u64,
        sha256: sha256_hex(bytes),
    }
}

fn file_verification(name: &str, bytes: &[u8], expected: &FileDigest) -> FileVerification {
    let actual = file_digest(bytes);
    let matches = actual.byte_len == expected.byte_len && actual.sha256 == expected.sha256;
    FileVerification {
        name: name.into(),
        byte_len: actual.byte_len,
        sha256: actual.sha256,
        expected_sha256: expected.sha256.clone(),
        matches,
    }
}

fn collect_project_files(
    root: &Path,
    relative: &Path,
    output: &mut BTreeSet<String>,
) -> Result<(), ProjectError> {
    let directory = if relative.as_os_str().is_empty() {
        root.to_owned()
    } else {
        root.join(relative)
    };
    let entries = match fs::read_dir(&directory) {
        Ok(entries) => entries,
        Err(source) if source.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(source) => return Err(io_err(&directory, source)),
    };
    for entry in entries {
        let entry = entry.map_err(|source| io_err(&directory, source))?;
        let name = entry.file_name();
        let child_relative = relative.join(&name);
        let metadata =
            fs::symlink_metadata(entry.path()).map_err(|source| io_err(&entry.path(), source))?;
        if metadata.file_type().is_symlink() {
            return Err(ProjectError::Symlink(entry.path()));
        }
        if metadata.is_dir() {
            collect_project_files(root, &child_relative, output)?;
        } else if metadata.is_file() {
            let name = child_relative
                .to_str()
                .ok_or_else(|| {
                    ProjectError::InvalidAssetName(child_relative.display().to_string())
                })?
                .replace(std::path::MAIN_SEPARATOR, "/");
            output.insert(name);
        } else {
            return Err(ProjectError::UnlistedProjectEntry(
                entry.path().display().to_string(),
            ));
        }
    }
    Ok(())
}

fn read_file_limited(path: &Path, limit: u64) -> Result<Vec<u8>, ProjectError> {
    ensure_no_symlink_components(path)?;
    let metadata = fs::symlink_metadata(path).map_err(|source| io_err(path, source))?;
    if metadata.file_type().is_symlink() {
        return Err(ProjectError::Symlink(path.to_owned()));
    }
    if !metadata.is_file() {
        return Err(io_err(
            path,
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "project entry is not a regular file",
            ),
        ));
    }
    if metadata.len() > limit {
        return Err(ProjectError::ManifestLimit(format!(
            "{} exceeds {} bytes",
            path.display(),
            limit
        )));
    }
    fs::read(path).map_err(|source| io_err(path, source))
}

fn read_project_file_limited(
    root: &Path,
    relative: &str,
    limit: u64,
) -> Result<Vec<u8>, ProjectError> {
    ensure_no_symlink_components(root)?;
    let mut path = root.to_owned();
    for component in Path::new(relative).components() {
        let Component::Normal(part) = component else {
            return Err(ProjectError::InvalidAssetName(relative.to_owned()));
        };
        path.push(part);
        match fs::symlink_metadata(&path) {
            Ok(meta) if meta.file_type().is_symlink() => return Err(ProjectError::Symlink(path)),
            Ok(_) => {}
            Err(source) if source.kind() == io::ErrorKind::NotFound => {}
            Err(source) => return Err(io_err(&path, source)),
        }
    }
    read_file_limited(&path, limit)
}

fn ensure_no_symlink_components(path: &Path) -> Result<(), ProjectError> {
    let mut current = PathBuf::new();
    for component in path.components() {
        current.push(component);
        match fs::symlink_metadata(&current) {
            Ok(meta) if meta.file_type().is_symlink() => {
                return Err(ProjectError::Symlink(current));
            }
            Ok(_) => {}
            Err(source) if source.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(source) => return Err(io_err(&current, source)),
        }
    }
    Ok(())
}

/// main.rel code that tests the current track node index against constants
/// for one course id, on paths a generated track reaches (road segments
/// `0x02000c00` dispatch to `fn_1_19AE0`, plus type-independent code).
/// `(course, first special node, where)`: nodes below the first are safe.
/// Survey: working notes "2026-09-23-m4-node-index-survey".
const NODE_SPECIAL_CASES: &[(u8, usize, &str)] = &[
    (1, 107, "fn_1_19AE0 adds a collision contact at node 107 (text+0x1a910)"),
    (3, 62, "fn_1_892FC skips nodes 62-63; fn_1_19AE0 drops a wall flag at 124-139"),
    (7, 32, "fn_1_216F0 special-cases nodes 32-43"),
    (8, 34, "fn_1_25A14 flags racers at nodes 34-36 and 45-47"),
    (10, 127, "fn_1_15578 and fn_1_892FC special-case nodes 127-142"),
    (16, 95, "fn_1_192E8 and fn_1_25A14 special-case nodes 95-121"),
    (28, 116, "fn_1_192E8 and fn_1_25A14 special-case nodes 116-144 and 168-198"),
    (29, 19, "fn_1_20A5C never selects nodes 19-37, 107-222 or 241-305"),
    (35, 144, "fn_1_892FC skips node 144"),
];

/// Node-count limit for generated tracks in `slot`, with the main.rel special
/// case that sets it. Course 1's node-107 contact pushed the owner's machine
/// on a 114-node generated course
/// (working notes "2026-09-23-m4-rung3h-custom-layout").
pub fn generated_node_limit(slot: CourseSlot) -> Option<(usize, &'static str)> {
    NODE_SPECIAL_CASES
        .iter()
        .find(|(course, ..)| *course == slot.get())
        .map(|&(_, limit, why)| (limit, why))
}

/// Slots whose retail stage draws most of its opaque road submeshes (models
/// named `*ROAD*`) unlit, submesh flag bit 0 (`gx_formats::gcmf::SUBMESH_UNLIT`):
/// night and indoor venues such as Lightning (8, 9). Under their lighting a
/// lit borrowed road renders black (rungs 3m and 4d). Recomputed from every
/// retail stage by `unlit_road_slots_are_the_venues_that_draw_their_roads_unlit`.
const UNLIT_ROAD_SLOTS: &[u8] = &[8, 9, 11, 15, 16, 17, 29, 32, 33, 34, 35, 39, 40, 41, 42];

/// Whether generated roads patched into `slot` are drawn unlit, as that
/// slot's own retail roads mostly are.
pub fn road_unlit(slot: CourseSlot) -> bool {
    UNLIT_ROAD_SLOTS.contains(&slot.get())
}

/// Whether `a` and `b` have the same track nodes, compared by content: node
/// word `+0x00` and the 0x50-byte checkpoint record at `+0x04`. Node words
/// `+0x04/+0x08` are file offsets, which move when a COLI is relaid out.
fn same_checkpoints(a: &gx_formats::coli::ColiFile, b: &gx_formats::coli::ColiFile) -> Result<bool, ProjectError> {
    use gx_formats::coli::TrackNodeReferenceField::RawFileRelativeReference0x04 as CHECKPOINT;
    let (nodes_a, nodes_b) = (a.track_nodes_bytes()?, b.track_nodes_bytes()?);
    if nodes_a.len() != nodes_b.len() {
        return Ok(false);
    }
    for index in 0..nodes_a.len() / 12 {
        if nodes_a[index * 12..index * 12 + 4] != nodes_b[index * 12..index * 12 + 4] {
            return Ok(false);
        }
        let record = |coli: &gx_formats::coli::ColiFile| -> Result<Option<Vec<u8>>, ProjectError> {
            Ok(coli
                .track_node_reference_range(index, CHECKPOINT, 0x50)?
                .map(|range| coli.bytes()[range].to_vec()))
        };
        if record(a)? != record(b)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Whether `a` is `b` with its track edited (`gx_track::edit`): the same
/// nodes in the same order, on the same root runs, with the same record
/// counts and the same curve time ranges (`t0`/`t1`), which edits never
/// change. The node-index special cases of `main.rel` then still fall on the
/// stretches of road retail meant. (Not yet raced.)
fn same_node_structure(a: &gx_formats::coli::ColiFile, b: &gx_formats::coli::ColiFile) -> bool {
    use gx_formats::coli_layout::read_track_graph;
    let (Ok(a), Ok(b)) = (read_track_graph(a.bytes()), read_track_graph(b.bytes())) else {
        return false;
    };
    a.roots.len() == b.roots.len()
        && a.nodes.len() == b.nodes.len()
        && a.nodes.iter().zip(&b.nodes).all(|(x, y)| {
            x.root == y.root
                && x.checkpoints.len() == y.checkpoints.len()
                && x.checkpoints.iter().zip(&y.checkpoints).all(|(p, q)| p[..8] == q[..8])
        })
}

/// [`generated_node_limit`] without the reason.
pub fn max_generated_nodes(slot: CourseSlot) -> Option<usize> {
    generated_node_limit(slot).map(|(limit, _)| limit)
}

/// Move the course's retail dash-plate visuals onto the generated plates:
/// each `DASH01_BOARD` dynamic object, with the other `DASH*` objects within
/// 40 units of it (its signs), is moved rigidly so the board lies on the
/// road at the plate, its local y along the road's up and local z against
/// the direction of travel (as all four COURSE01 boards are). Boards beyond
/// the plate count are dropped 20,000 units below the course.
///
/// `DASH01_BOARD` and the sign models are not stage models: they are looked
/// up by name in the venue's archive (`bg/bg_*.gma`), and the venues name
/// them differently (Lightning has `DASH01_BOAD` and no
/// `DASH01_SIGN_CIRCLE_A_LOD`), so in another venue's slot a board object
/// draws nothing: in slot 9 only the four `DASH01_SIGN_A_LOD` signs showed
/// (races b1, b2). With `own_board` the project carries the board as a
/// stage model ([`ProjectFolder::append_dash_boards`] draws one per plate),
/// so here the retail boards are put away and only their signs are placed.
fn place_dash_boards(
    mut bytes: Vec<u8>,
    track: &gx_track::generate::GeneratedTrack,
    effects: &gx_track::generate::Effects,
    own_board: bool,
) -> Result<Vec<u8>, ProjectError> {
    use gx_formats::coli_layout::{dynamic_objects, set_dynamic_object_transform};
    type Rot = [[f32; 3]; 3];
    let objects = dynamic_objects(&bytes)?;
    let is_dash = |o: &gx_formats::coli_layout::DynamicObjectInfo| o.models.iter().any(|m| m.starts_with("DASH"));
    let shown = |o: &gx_formats::coli_layout::DynamicObjectInfo| o.flags & gx_formats::coli::flags::OBJECT_HIDDEN == 0;
    let boards: Vec<_> = objects.iter().filter(|o| shown(o) && o.models.iter().any(|m| m == "DASH01_BOARD")).collect();
    let rotation_of = |bytes: &[u8], index: usize| -> Result<Rot, ProjectError> {
        Ok(gx_formats::coli_layout::dynamic_object_rotation(bytes, index)?)
    };
    let mul = |a: &Rot, b: &Rot| -> Rot { std::array::from_fn(|r| std::array::from_fn(|c| (0..3).map(|k| a[r][k] * b[k][c]).sum())) };
    let apply = |a: &Rot, v: [f32; 3]| -> [f32; 3] { std::array::from_fn(|r| (0..3).map(|k| a[r][k] * v[k]).sum()) };
    let transpose = |a: &Rot| -> Rot { std::array::from_fn(|r| std::array::from_fn(|c| a[c][r])) };
    // The lap's plates, then each branch's route B plates.
    let frames = track.dash_frames(effects).map_err(|error| ProjectError::Verification(error.to_string()))?;
    for (k, board) in boards.iter().enumerate() {
        let board_rot = rotation_of(&bytes, board.index)?;
        let (new_rot, new_pos) = match frames.get(k) {
            Some(frame) => {
                let y = frame.up;
                // z: against travel, made orthogonal to up.
                let dot: f32 = (0..3).map(|i| frame.forward[i] * y[i]).sum();
                let z: [f32; 3] = std::array::from_fn(|i| -(frame.forward[i] - dot * y[i]));
                let n = z.iter().map(|v| v * v).sum::<f32>().sqrt().max(1e-6);
                let z = z.map(|v| v / n);
                let x = [y[1] * z[2] - y[2] * z[1], y[2] * z[0] - y[0] * z[2], y[0] * z[1] - y[1] * z[0]];
                let rot: Rot = std::array::from_fn(|r| [x[r], y[r], z[r]]);
                (rot, frame.position)
            }
            None => (board_rot, [board.translation[0], board.translation[1] - 20_000.0, board.translation[2]]),
        };
        let delta = mul(&new_rot, &transpose(&board_rot));
        let group: Vec<_> = objects
            .iter()
            .filter(|o| {
                o.index == board.index
                    || (is_dash(o)
                        && !boards.iter().any(|b| b.index == o.index)
                        && (0..3).map(|i| (o.translation[i] - board.translation[i]).powi(2)).sum::<f32>() < 40.0 * 40.0)
            })
            .collect();
        for member in group {
            let rot = rotation_of(&bytes, member.index)?;
            let offset: [f32; 3] = std::array::from_fn(|i| member.translation[i] - board.translation[i]);
            let moved = apply(&delta, offset);
            let mut position: [f32; 3] = std::array::from_fn(|i| new_pos[i] + moved[i]);
            if own_board && member.index == board.index {
                position = [board.translation[0], board.translation[1] - 20_000.0, board.translation[2]];
            }
            bytes = set_dynamic_object_transform(&bytes, member.index, mul(&delta, &rot), position)?;
        }
    }
    // More plates than the course has boards: each further plate gets a
    // board of its own, a copy of the first one's object (its flags, its
    // `+0x04`, its scale) drawing the same model. The owner counted 4
    // boards over a filled area before this (2026-10-07).
    if let Some(first) = boards.first()
        && frames.len() > boards.len()
        && !own_board
    {
        let scale: [f32; 3] = std::array::from_fn(|c| {
            let at = first.offset + 0x20 + 4 * c;
            f32::from_bits(u32::from_be_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]))
        });
        let scale = if scale.iter().all(|v| v.is_finite() && *v > 0.0) { scale } else { [1.0; 3] };
        // A board has flag 0x2000, and with it a `+0x34` block: boards
        // added without one were not drawn (race b1).
        let block_34 = gx_formats::coli_layout::object_block_34(&bytes, first.index)?;
        let added: Vec<gx_formats::coli_layout::NewObject> = frames[boards.len()..]
            .iter()
            .take(MAX_ADDED_BOARDS)
            .map(|frame| gx_formats::coli_layout::NewObject {
                flags: first.flags,
                field_04: first.field_04,
                model: "DASH01_BOARD".into(),
                translation: frame.position,
                angles: board_angles(frame),
                scale,
                block_34,
                anim: None,
                raw_anim: None,
            })
            .collect();
        bytes = gx_formats::coli_layout::append_objects(&bytes, &added)?;
    }
    Ok(bytes)
}

/// The most boost boards a build adds (one object each; this many added
/// objects is what has been tried, not a known limit).
pub const MAX_ADDED_BOARDS: usize = 1000;

/// A board object's angles on a plate: local y along the road's up, local
/// z against the direction of travel (as the retail boards lie).
pub(crate) fn board_angles(frame: &gx_track::generate::SurfaceFrame) -> [i16; 3] {
    let turn = |radians: f32| (radians / std::f32::consts::TAU * 65536.0).round() as i32 as i16;
    let y = frame.up;
    let dot: f32 = (0..3).map(|i| frame.forward[i] * y[i]).sum();
    let z: [f32; 3] = std::array::from_fn(|i| -(frame.forward[i] - dot * y[i]));
    let n = z.iter().map(|v| v * v).sum::<f32>().sqrt().max(1e-6);
    let z = z.map(|v| v / n);
    let x = [y[1] * z[2] - y[2] * z[1], y[2] * z[0] - y[0] * z[2], y[0] * z[1] - y[1] * z[0]];
    // Columns x, y, z = Rz·Ry·Rx: its angles.
    let (r00, r10, r20, r21, r22) = (x[0], x[1], x[2], y[2], z[2]);
    [turn(r21.atan2(r22)), turn((-r20).clamp(-1.0, 1.0).asin()), turn(r10.atan2(r00))]
}

/// Recover lanes drawn as model `model`, built from submesh `submesh` of
/// `template` (COURSE01: the pit surface of `C01_POWER_UP`, submesh 2, drawn
/// through `C01_ROAD02`: the `C01_POWER_UP` object is not drawn over a
/// generated course).
#[derive(Debug, Clone, PartialEq)]
pub struct PitVisual {
    pub model: String,
    pub template: String,
    pub submesh: usize,
    /// Lanes in the pit-surface vertex form (`gx_formats::gcmf::ATTR_POS_NRM_CLR_TEX01`).
    pub strips: Vec<Vec<[f32; 11]>>,
}

/// Surface-patch art: `model` is replaced by one submesh per part (retail
/// materials whose textures are already in the stage TPL), or emptied.
#[derive(Debug, Clone, PartialEq)]
pub struct SurfaceVisual {
    pub model: String,
    pub parts: Vec<gx_formats::gcmf::MaterialPart>,
}

/// One triangle strip of road-surface vertices (position, normal, uv).
pub type RoadStrip = Vec<[f32; 8]>;

/// Stage models used by [`ProjectFolder::generate_visuals`].
#[derive(Debug, Clone, PartialEq, Default)]
pub struct LoopVisuals {
    /// Road model and its road-top submesh (COURSE01: `C01_ROAD01`, 1).
    pub road: (String, usize),
    /// Barrier model and its barrier submesh (COURSE01: `C01_GUARDRAIL01`, 0).
    pub barrier: Option<(String, usize)>,
    /// Models replaced by empty models.
    pub hide: Vec<String>,
    /// Curve sections along the loop.
    pub sections: usize,
    /// Recover-lane visuals, if any.
    pub pit: Option<PitVisual>,
    /// Surface-patch visuals kept separate from recover-lane artwork.
    pub surface: Option<SurfaceVisual>,
    /// Draw the road unlit too ([`road_unlit`] of the destination slot).
    pub road_unlit: bool,
    /// Stretches of lap distance where the generated road is not drawn
    /// (a retail road's look is, see [`crate::looks`]).
    pub undrawn: Vec<(f32, f32)>,
    /// Stretches where the generated energy barriers are not drawn (a
    /// Like `undrawn`, for the walls of tubes.
    pub tube_undrawn: Vec<(f32, f32)>,
    /// design with barrier meshes draws them).
    pub barrier_undrawn: Vec<(f32, f32)>,
    /// Custom textures and scenery (already imported into the stage TPL).
    pub custom: CustomVisuals,
}

/// The name of a course file (`stage/COLI_COURSE##.lz`, `stage/st##.gma.lz`,
/// `stage/st##.tpl.lz`) of slot `from`, renamed to slot `to`.
fn course_file_name(name: &str, from: CourseSlot, to: CourseSlot) -> Option<String> {
    let (from, to) = (format!("{:02}", from.get()), format!("{:02}", to.get()));
    [
        ("stage/COLI_COURSE", ".lz"),
        ("stage/st", ".gma.lz"),
        ("stage/st", ".tpl.lz"),
        ("stage/selst", ".gma.lz"),
        ("stage/selst", ".tpl.lz"),
        ("enemy_line/line", ".bin"),
    ]
    .into_iter()
    .find(|(prefix, suffix)| name == format!("{prefix}{from}{suffix}"))
    .map(|(prefix, suffix)| format!("{prefix}{to}{suffix}"))
}

/// Bytes for a course file's existing extent on `disc`.
///
/// A stream identical to the disc file is used as-is. Otherwise its LZ header
/// must describe the whole stream, it must fit the extent, and it must
/// decompress to the replaced file's size (or no larger, for a transplant),
/// unless `allow_resize` (a COLI that passed [`gx_track::budget`]: the loader
/// sizes both COLI buffers from the LZ header); it is then zero-padded. Sound for these files only: `loadColiCourse`
/// (main.rel 0x801CE5D4; decoder 0x801CD2D8) and `loadStage`'s GMA/TPL path
/// (0x801CD9B4 → streaming decoder 0x801CDA88) read and decode exactly
/// `payload + 8` header-declared bytes and size output from the header.
fn fit_course_file(
    disc: &Disc,
    name: &str,
    stream: Vec<u8>,
    transplant: bool,
    allow_resize: bool,
) -> Result<Vec<u8>, ProjectError> {
    let entry = disc
        .find_raw(name.as_bytes())
        .ok_or_else(|| ProjectError::MissingIsoAsset(name.to_owned()))?;
    let original_lz = disc.read_entry(entry)?;
    if stream == original_lz {
        return Ok(stream);
    }
    let original = lz::decompress(&original_lz)?.len();
    let edited = lz::decompress(&stream)?.len();
    let fits = if allow_resize {
        true
    } else if transplant {
        edited <= original
    } else {
        edited == original
    };
    if !fits {
        return Err(if name.starts_with("stage/COLI_COURSE") {
            ProjectError::ColiSizeChanged { original, edited }
        } else {
            ProjectError::AssetSizeChanged {
                name: name.to_owned(),
                original,
                edited,
            }
        });
    }
    // A retail stream can be larger than another slot's extent (transplants);
    // our minimum-size parse is often smaller. Only a stream whose header
    // describes it exactly is recompressed; anything else is rejected below.
    let described = stream.len() >= 8
        && u32::from_le_bytes([stream[0], stream[1], stream[2], stream[3]]).checked_add(8)
            == u32::try_from(stream.len()).ok();
    let stream = if described && stream.len() > original_lz.len() {
        lz::compress(&lz::decompress(&stream)?)
    } else {
        stream
    };
    Ok(lz::pad_to_extent(stream, original_lz.len())?)
}

#[cfg(target_os = "linux")]
fn exchange_directory(first: &Path, second: &Path) -> io::Result<()> {
    use std::{ffi::CString, os::unix::ffi::OsStrExt};
    let first = CString::new(first.as_os_str().as_bytes())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "first path contains NUL"))?;
    let second = CString::new(second.as_os_str().as_bytes())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "second path contains NUL"))?;
    let result = unsafe {
        libc::renameat2(
            libc::AT_FDCWD,
            first.as_ptr(),
            libc::AT_FDCWD,
            second.as_ptr(),
            libc::RENAME_EXCHANGE,
        )
    };
    if result == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(not(target_os = "linux"))]
fn exchange_directory(first: &Path, second: &Path) -> io::Result<()> {
    // No single step swaps two folders here: the old one steps aside, and
    // comes back if the new one cannot take its place.
    let mut aside = first.as_os_str().to_owned();
    aside.push(".old");
    let aside = Path::new(&aside);
    fs::rename(second, aside)?;
    if let Err(error) = fs::rename(first, second) {
        fs::rename(aside, second)?;
        return Err(error);
    }
    fs::rename(aside, first)
}

#[cfg(target_os = "linux")]
fn publish_directory_noreplace(source: &Path, destination: &Path) -> io::Result<()> {
    use std::{ffi::CString, os::unix::ffi::OsStrExt};
    let source = CString::new(source.as_os_str().as_bytes())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "source path contains NUL"))?;
    let destination = CString::new(destination.as_os_str().as_bytes()).map_err(|_| {
        io::Error::new(io::ErrorKind::InvalidInput, "destination path contains NUL")
    })?;
    let result = unsafe {
        libc::renameat2(
            libc::AT_FDCWD,
            source.as_ptr(),
            libc::AT_FDCWD,
            destination.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    if result == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(not(target_os = "linux"))]
fn publish_directory_noreplace(source: &Path, destination: &Path) -> io::Result<()> {
    if fs::symlink_metadata(destination).is_ok() {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "destination exists",
        ));
    }
    // Windows calls a taken name "access denied".
    fs::rename(source, destination).map_err(|e| if destination.exists() { io::ErrorKind::AlreadyExists.into() } else { e })
}

fn io_err(path: &Path, source: io::Error) -> ProjectError {
    ProjectError::Io {
        path: path.to_owned(),
        source,
    }
}

/// A course-select preview (`selst##.gma`) moved with a reshaped road keeps
/// its decompressed length but may compress worse than its extent allows:
/// it is relocated like a stage GMA when its stream is no larger than the
/// largest retail preview stream on the disc (a size the loader already
/// reads for another course).
fn preview_resize_allowed(disc: &Disc, name: &str, stream: &[u8]) -> Result<bool, ProjectError> {
    let entry = disc.find_raw(name.as_bytes()).ok_or_else(|| ProjectError::MissingIsoAsset(name.to_owned()))?;
    if stream.len() <= entry.size as usize {
        return Ok(false);
    }
    let original = disc.read_entry(entry)?;
    if lz::decompress(&original)?.len() != lz::decompress(stream)?.len() {
        return Ok(false);
    }
    let largest = disc
        .files()
        .iter()
        .filter(|f| f.raw_path.starts_with(b"stage/selst") && f.raw_path.ends_with(b".gma.lz"))
        .map(|f| f.size as usize)
        .max()
        .unwrap_or(0);
    Ok(stream.len() <= largest)
}

#[cfg(test)]
mod tests {
    use super::*;
    use gx_formats::coli::HEADER_SIZE;
    use tempfile::tempdir;
    fn coli() -> gx_formats::coli::ColiFile {
        let mut bytes = vec![0; HEADER_SIZE];
        bytes[0x08..0x0c].copy_from_slice(&1u32.to_be_bytes());
        bytes[0x0c..0x10].copy_from_slice(&(HEADER_SIZE as u32).to_be_bytes());
        bytes[0x20..0x24].copy_from_slice(&(HEADER_SIZE as u32).to_be_bytes());
        bytes[0x24..0x28].copy_from_slice(&0xFCu32.to_be_bytes());
        bytes[0x58..0x5c].copy_from_slice(&1u32.to_be_bytes());
        bytes[0x90..0x94].copy_from_slice(&((HEADER_SIZE + 12) as u32).to_be_bytes());
        bytes.extend_from_slice(&[0; 12]);
        gx_formats::coli::ColiFile::from_bytes(&bytes).unwrap()
    }

    fn stale_checkpoint_coli() -> gx_formats::coli::ColiFile {
        let track_ptr = HEADER_SIZE;
        let record_ptr = track_ptr + 12;
        let mut bytes = vec![0; record_ptr + 0x50];
        bytes[0x08..0x0c].copy_from_slice(&1u32.to_be_bytes());
        bytes[0x0c..0x10].copy_from_slice(&(track_ptr as u32).to_be_bytes());
        bytes[0x90..0x94].copy_from_slice(&(record_ptr as u32).to_be_bytes());
        bytes[0xd0..0xd4].copy_from_slice(&8u32.to_be_bytes());
        bytes[0xd4..0xd8].copy_from_slice(&8u32.to_be_bytes());
        bytes[track_ptr..track_ptr + 4].copy_from_slice(&1u32.to_be_bytes());
        bytes[track_ptr + 4..track_ptr + 8].copy_from_slice(&(record_ptr as u32).to_be_bytes());
        bytes[track_ptr + 8..track_ptr + 12].copy_from_slice(&(record_ptr as u32).to_be_bytes());
        for (offset, value) in [
            (0x18, 1.0f32),
            (0x1c, 2.0),
            (0x20, 3.0),
            (0x34, 4.0),
            (0x38, 5.0),
            (0x3c, 6.0),
        ] {
            bytes[record_ptr + offset..record_ptr + offset + 4]
                .copy_from_slice(&value.to_be_bytes());
        }
        for (offset, value) in [(0xc0, 2.0f32), (0xc4, 3.0), (0xc8, 0.375), (0xcc, 0.375)] {
            bytes[offset..offset + 4].copy_from_slice(&value.to_be_bytes());
        }
        gx_formats::coli::ColiFile::from_bytes(&bytes).unwrap()
    }
    #[test]
    fn round_trip_is_sorted_and_exact() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("p");
        let mut p = ProjectFolder::new(CourseSlot::new(1).unwrap(), coli());
        p.assets = vec![
            OpaqueAsset {
                name: "z.gma".into(),
                bytes: vec![3],
            },
            OpaqueAsset {
                name: "a.tpl".into(),
                bytes: vec![1, 2],
            },
        ];
        p.save(&path).unwrap();
        assert!(path.join("assets/a.tpl").is_file());
        assert!(path.join("assets/z.gma").is_file());
        assert!(!path.join("a.tpl").exists());
        let loaded = ProjectFolder::load(&path).unwrap();
        assert_eq!(
            loaded
                .assets
                .iter()
                .map(|a| a.name.as_str())
                .collect::<Vec<_>>(),
            ["a.tpl", "z.gma"]
        );
        assert_eq!(loaded.coli.bytes(), p.coli.bytes());
    }
    #[test]
    fn save_rejects_stale_checkpoint_bounds_before_replacing_destination() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("p");
        let valid = ProjectFolder::new(CourseSlot::new(1).unwrap(), coli());
        valid.save(&path).unwrap();
        let before = fs::read(path.join(COLI)).unwrap();

        let stale = ProjectFolder::new(CourseSlot::new(1).unwrap(), stale_checkpoint_coli());
        let error = stale.save(&path).unwrap_err();
        assert!(matches!(error, ProjectError::Coli(_)));
        assert!(error.to_string().contains("bounds[0]"));
        assert_eq!(fs::read(path.join(COLI)).unwrap(), before);
    }
    #[test]
    fn verifies_v3_digests_and_coli_provenance() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("p");
        let mut project = ProjectFolder::new(CourseSlot::new(1).unwrap(), coli());
        project.assets = vec![
            OpaqueAsset {
                name: "stage/COLI_COURSE01.lz".into(),
                bytes: lz::compress(project.coli.bytes()),
            },
            OpaqueAsset {
                name: "opaque.bin".into(),
                bytes: vec![1, 2, 3],
            },
        ];
        project.save(&path).unwrap();
        let report = ProjectFolder::verify(&path).unwrap();
        assert!(report.coli.matches);
        assert!(report.assets.iter().all(|asset| asset.matches));
        assert!(report.coli_provenance_matches);

        fs::write(path.join("assets/opaque.bin"), [9, 2, 3]).unwrap();
        let report = ProjectFolder::verify(&path).unwrap();
        assert!(report.assets.iter().any(|asset| !asset.matches));
    }

    #[test]
    fn rejects_unlisted_project_files() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("p");
        ProjectFolder::new(CourseSlot::new(1).unwrap(), coli())
            .save(&path)
            .unwrap();
        fs::create_dir(path.join("assets")).unwrap();
        fs::write(path.join("assets/extra.bin"), [9, 8, 7]).unwrap();
        assert!(matches!(
            ProjectFolder::load(&path),
            Err(ProjectError::UnlistedProjectEntry(_))
        ));
    }

    #[test]
    fn loads_legacy_version_one_root_assets() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("p");
        let mut p = ProjectFolder::new(CourseSlot::new(1).unwrap(), coli());
        p.assets = vec![OpaqueAsset {
            name: "legacy.bin".into(),
            bytes: vec![4, 5, 6],
        }];
        p.save(&path).unwrap();
        fs::rename(path.join("assets/legacy.bin"), path.join("legacy.bin")).unwrap();
        let manifest = fs::read_to_string(path.join(MANIFEST))
            .unwrap()
            .replace("\"version\": 3", "\"version\": 1");
        fs::write(path.join(MANIFEST), manifest).unwrap();

        let loaded = ProjectFolder::load(&path).unwrap();
        assert_eq!(loaded.assets[0].bytes, [4, 5, 6]);
    }

    #[test]
    fn supported_manifest_rejects_unknown_fields_without_loading_assets() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("p");
        ProjectFolder::new(CourseSlot::new(1).unwrap(), coli())
            .save(&path)
            .unwrap();
        let mut manifest = fs::read_to_string(path.join(MANIFEST)).unwrap();
        manifest.insert(manifest.len() - 2, ',');
        manifest.insert_str(manifest.len() - 1, "\"future\":true");
        fs::write(path.join(MANIFEST), manifest).unwrap();
        assert!(matches!(
            ProjectFolder::load(&path),
            Err(ProjectError::Manifest(_))
        ));
    }

    #[cfg(unix)]
    #[test]
    fn load_rejects_a_symlinked_project_root() {
        use std::os::unix::fs::symlink;
        let dir = tempdir().unwrap();
        let real = dir.path().join("real");
        let link = dir.path().join("link");
        ProjectFolder::new(CourseSlot::new(1).unwrap(), coli())
            .save(&real)
            .unwrap();
        symlink(&real, &link).unwrap();
        assert!(matches!(
            ProjectFolder::load(&link),
            Err(ProjectError::Symlink(_))
        ));
    }

    #[test]
    fn concurrent_saves_use_independent_staging_paths() {
        use std::sync::{Arc, Barrier};
        use std::thread;

        let dir = tempdir().unwrap();
        let path = Arc::new(dir.path().join("p"));
        let project = Arc::new(ProjectFolder::new(CourseSlot::new(1).unwrap(), coli()));
        let barrier = Arc::new(Barrier::new(8));
        let handles = (0..8)
            .map(|_| {
                let path = Arc::clone(&path);
                let project = Arc::clone(&project);
                let barrier = Arc::clone(&barrier);
                thread::spawn(move || {
                    barrier.wait();
                    project.save(path.as_ref())
                })
            })
            .collect::<Vec<_>>();
        let results = handles
            .into_iter()
            .map(|handle| handle.join().unwrap())
            .collect::<Vec<_>>();
        assert_eq!(results.iter().filter(|result| result.is_ok()).count(), 1);
        assert_eq!(
            results
                .iter()
                .filter(|result| matches!(result, Err(ProjectError::Io { source, .. }) if source.kind() == io::ErrorKind::AlreadyExists))
                .count(),
            7
        );
        ProjectFolder::load(path.as_ref()).unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn concurrent_replacements_publish_complete_snapshots() {
        use std::sync::{Arc, Barrier};
        use std::thread;

        let dir = tempdir().unwrap();
        let path = Arc::new(dir.path().join("p"));
        ProjectFolder::new(CourseSlot::new(1).unwrap(), coli())
            .save(path.as_ref())
            .unwrap();
        let projects = (0..8)
            .map(|index| {
                let mut project = ProjectFolder::new(CourseSlot::new(1).unwrap(), coli());
                project.assets.push(OpaqueAsset {
                    name: format!("writer-{index}.bin"),
                    bytes: vec![index as u8; 16],
                });
                Arc::new(project)
            })
            .collect::<Vec<_>>();
        let barrier = Arc::new(Barrier::new(projects.len()));
        let handles = projects
            .iter()
            .map(|project| {
                let project = Arc::clone(project);
                let path = Arc::clone(&path);
                let barrier = Arc::clone(&barrier);
                thread::spawn(move || {
                    barrier.wait();
                    project.replace_existing(path.as_ref())
                })
            })
            .collect::<Vec<_>>();
        for handle in handles {
            handle.join().unwrap().unwrap();
        }

        let loaded = ProjectFolder::load(path.as_ref()).unwrap();
        assert_eq!(loaded.assets.len(), 1);
        assert!(loaded.assets[0].name.starts_with("writer-"));
        assert_eq!(loaded.assets[0].bytes.len(), 16);
    }

    #[test]
    fn patch_rejects_project_without_coli_provenance() {
        let dir = tempdir().unwrap();
        let iso = slot_one_iso(dir.path(), 0x400);
        let project = ProjectFolder::new(CourseSlot::new(1).unwrap(), coli());
        let error = project
            .patch_iso(&iso, dir.path().join("out.iso"))
            .unwrap_err();
        assert!(
            matches!(error, ProjectError::MissingProjectColiAsset(name) if name == "stage/COLI_COURSE01.lz")
        );
    }

    #[test]
    fn asset_validation_rejects_aliases_and_file_prefix_conflicts() {
        let aliases = [("a//b", "a/b"), ("A.bin", "a.bin"), ("dir", "dir/file.bin")];
        for (left, right) in aliases {
            let error = validate_assets(&[
                OpaqueAsset {
                    name: left.into(),
                    bytes: vec![1],
                },
                OpaqueAsset {
                    name: right.into(),
                    bytes: vec![2],
                },
            ])
            .unwrap_err();
            assert!(
                matches!(error, ProjectError::InvalidAssetName(_)),
                "{left} vs {right}: {error}"
            );
        }
    }

    #[test]
    fn rejects_version_and_traversal_without_replacing_existing() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("p");
        let p = ProjectFolder::new(CourseSlot::new(1).unwrap(), coli());
        p.save(&path).unwrap();
        let old = fs::read(path.join(COLI)).unwrap();
        let mut bad = p.clone();
        bad.assets.push(OpaqueAsset {
            name: "../escape".into(),
            bytes: vec![],
        });
        assert!(matches!(
            bad.save(&path),
            Err(ProjectError::InvalidAssetName(_))
        ));
        assert_eq!(fs::read(path.join(COLI)).unwrap(), old);
        fs::write(
            path.join(MANIFEST),
            br#"{"version":99,"target_slot":1,"assets":[]}"#,
        )
        .unwrap();
        assert!(matches!(
            ProjectFolder::load(&path),
            Err(ProjectError::Version(99))
        ));
    }

    #[test]
    fn same_slot_course_files_keep_identical_bytes_and_pad_same_size_edits() {
        let dir = tempdir().unwrap();
        let iso = slot_one_iso(dir.path(), 0x400);
        let disc = Disc::open(&iso).unwrap();
        let name = "stage/st01.gma.lz";
        let original = disc.read_raw(name.as_bytes()).unwrap();
        assert_eq!(
            fit_course_file(&disc, name, original.clone(), false, false).unwrap(),
            original
        );

        let mut edited = vec![0x22; 0x400];
        edited[7] = 0x99;
        let padded = fit_course_file(&disc, name, lz::compress(&edited), false, false).unwrap();
        assert_eq!(padded.len(), original.len());
        assert_eq!(lz::decompress(&padded).unwrap(), edited);

        // Trailing bytes the header does not describe are rejected.
        let undescribed = [loose_lz(&[0x77; 0x400]), vec![0; 4]].concat();
        assert!(matches!(
            fit_course_file(&disc, name, undescribed, false, false),
            Err(ProjectError::Coli(gx_formats::Error::Lz(_)))
        ));
        assert!(matches!(
            fit_course_file(&disc, name, lz::compress(&[0x22; 0x3FF]), false, false),
            Err(ProjectError::AssetSizeChanged { .. })
        ));
        assert!(matches!(
            fit_course_file(
                &disc,
                "stage/COLI_COURSE01.lz",
                lz::compress(&[1; 8]),
                false,
                false
            ),
            Err(ProjectError::ColiSizeChanged { .. })
        ));
        assert!(matches!(
            fit_course_file(&disc, "stage/st09.gma.lz", original, false, false),
            Err(ProjectError::MissingIsoAsset(_))
        ));
    }

    #[test]
    fn renames_only_course_files_of_the_source_slot() {
        let (three, one) = (CourseSlot::new(3).unwrap(), CourseSlot::new(1).unwrap());
        assert_eq!(
            course_file_name("stage/COLI_COURSE03.lz", three, one).as_deref(),
            Some("stage/COLI_COURSE01.lz")
        );
        assert_eq!(
            course_file_name("stage/st03.tpl.lz", three, one).as_deref(),
            Some("stage/st01.tpl.lz")
        );
        assert_eq!(course_file_name("stage/st05.gma.lz", three, one), None);
        assert_eq!(course_file_name("enemy_line/line__.bin", three, one), None);
    }

    /// A valid LZ stream of literal tokens only (larger than `lz::compress`).
    fn loose_lz(raw: &[u8]) -> Vec<u8> {
        let mut body = Vec::new();
        for chunk in raw.chunks(8) {
            body.push(0xFF >> (8 - chunk.len()));
            body.extend_from_slice(chunk);
        }
        let mut out = (body.len() as u32).to_le_bytes().to_vec();
        out.extend_from_slice(&(raw.len() as u32).to_le_bytes());
        out.extend_from_slice(&body);
        out
    }

    fn slot_one_iso(dir: &Path, gma_raw_len: usize) -> PathBuf {
        use gx_formats::disc_writer::{DiscFile, FstWriterOptions, write_synthetic_iso};
        let file = |path: &str, bytes: Vec<u8>| DiscFile {
            raw_path: path.as_bytes().to_vec(),
            bytes,
        };
        let iso = dir.join("source.iso");
        write_synthetic_iso(
            &[
                file("stage/COLI_COURSE01.lz", loose_lz(&[0x11; 0x400])),
                file("stage/st01.gma.lz", loose_lz(&vec![0x22; gma_raw_len])),
                file("stage/st01.tpl.lz", loose_lz(&[0x33; 0x400])),
                file("enemy_line/line__.bin", vec![1, 2, 3]),
            ],
            FstWriterOptions::default(),
            &iso,
        )
        .unwrap();
        iso
    }

    fn course_three_project() -> ProjectFolder {
        let mut project = ProjectFolder::new(CourseSlot::new(3).unwrap(), coli());
        let asset = |name: &str, bytes: Vec<u8>| OpaqueAsset {
            name: name.into(),
            bytes,
        };
        project.assets = vec![
            asset("enemy_line/line__.bin", vec![1, 2, 3]),
            asset("stage/COLI_COURSE03.lz", lz::compress(project.coli.bytes())),
            asset("stage/st03.gma.lz", lz::compress(&[0x44; 0x100])),
            asset("stage/st03.tpl.lz", lz::compress(&[0x55; 0x100])),
        ];
        project
    }

    #[test]
    fn transplant_renames_course_assets_and_pads_into_destination_extents() {
        let dir = tempdir().unwrap();
        let iso = slot_one_iso(dir.path(), 0x400);
        let output = dir.path().join("slot1.iso");
        let project = course_three_project();
        project
            .patch_iso_into_slot(&iso, &output, CourseSlot::new(1).unwrap())
            .unwrap();
        let (source, patched) = (Disc::open(&iso).unwrap(), Disc::open(&output).unwrap());
        for (path, raw) in [
            ("stage/COLI_COURSE01.lz", project.coli.bytes().to_vec()),
            ("stage/st01.gma.lz", vec![0x44; 0x100]),
            ("stage/st01.tpl.lz", vec![0x55; 0x100]),
        ] {
            let written = patched.read_raw(path.as_bytes()).unwrap();
            assert_eq!(
                written.len(),
                source.read_raw(path.as_bytes()).unwrap().len()
            );
            assert_eq!(lz::decompress(&written).unwrap(), raw, "{path}");
        }
        assert_eq!(
            patched.read_raw(b"enemy_line/line__.bin").unwrap(),
            [1, 2, 3]
        );
    }

    #[test]
    fn transplant_rejects_assets_larger_than_the_destination_file() {
        let dir = tempdir().unwrap();
        let iso = slot_one_iso(dir.path(), 0x80);
        let error = course_three_project()
            .patch_iso_into_slot(
                &iso,
                dir.path().join("out.iso"),
                CourseSlot::new(1).unwrap(),
            )
            .unwrap_err();
        assert!(
            matches!(&error, ProjectError::AssetSizeChanged { name, .. } if name == "stage/st01.gma.lz"),
            "{error}"
        );
        assert!(!dir.path().join("out.iso").exists());
    }

    #[test]
    fn same_slot_patch_still_requires_equal_decompressed_size() {
        let dir = tempdir().unwrap();
        let iso = slot_one_iso(dir.path(), 0x400);
        let mut project = course_three_project();
        project.target_slot = CourseSlot::new(1).unwrap();
        for asset in &mut project.assets {
            asset.name = asset.name.replace("03", "01");
        }
        let error = project
            .patch_iso_into_slot(
                &iso,
                dir.path().join("out.iso"),
                CourseSlot::new(1).unwrap(),
            )
            .unwrap_err();
        assert!(
            matches!(
                error,
                ProjectError::ColiSizeChanged { .. } | ProjectError::AssetSizeChanged { .. }
            ),
            "{error}"
        );
    }

    #[test]
    fn roads_are_unlit_where_the_venue_draws_them_unlit() {
        let unlit = |slot| road_unlit(CourseSlot::new(slot).unwrap());
        assert!(unlit(9), "Lightning: Half Pipe");
        assert!(!unlit(1), "Mute City");
        assert!(!unlit(13), "Long Pipe lights its road; only the pipes are unlit");
    }

    #[test]
    fn generated_node_limits_follow_the_main_rel_survey() {
        let limit = |slot| max_generated_nodes(CourseSlot::new(slot).unwrap());
        assert_eq!(limit(1), Some(107));
        assert_eq!(limit(29), Some(19));
        assert_eq!(limit(5), None);
        let (_, why) = generated_node_limit(CourseSlot::new(3).unwrap()).unwrap();
        assert!(why.contains("fn_1_892FC"), "{why}");
    }
}
