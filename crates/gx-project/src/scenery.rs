//! Retail scenery from any stage, placed in this course (visual only, as
//! retail scenery is).
//!
//! A model is taken from its source stage together with only the textures it
//! samples and the flags of the object that draws it there
//! ([`LibraryModel`]), and kept in the project under `custom/library/`, so
//! builds need no ISO. Placements ([`PlacedModel`]) are kept in
//! [`SCENERY_ASSET`]. Every lens apply starts again from the retail art,
//! bends it, then adds each placed model once to the stage GMA (its
//! textures imported into the stage TPL) and one COLI object per placement
//! (`coli_layout::append_objects`), drawn like in its home stage but from
//! everywhere (`+0x04` = `0xffffffff`). Race s1–s3 (2026-09-30): scenery
//! baked into existing road objects instead drew only in some zones
//! (`0x8000xxxx` objects) or see-through (road objects, flags `0x80000`).

use gx_track::atmosphere::venue_for_slot;
use crate::{CUSTOM_PREFIX, OpaqueAsset, ProjectError, ProjectFolder};
use gx_formats::{gcmf, gma, lz, stage_tpl};


/// Where the placements are kept.
pub const SCENERY_ASSET: &str = "custom/scenery.json";

/// One retail model placed in the course (shared with generated layouts).
pub use gx_track::layout::PlacedModel;

/// A retail model with its own textures: `tpl` is a stage TPL holding only
/// the textures `model`'s configs sample (renumbered 0..); `flags` are those
/// of the first COLI object drawing it in its stage (3, retail's most common
/// scenery flags, when none does).
#[derive(Debug, Clone, PartialEq)]
pub struct LibraryModel {
    pub model: Vec<u8>,
    pub tpl: Vec<u8>,
    pub flags: u32,
    /// That object's `+0x34` block (every retail object with flag `0x2000`
    /// has one; a board added without it was not drawn).
    pub block_34: Option<gx_formats::coli_layout::Block34>,
}

/// A library model's object fields as stored: the flags, then (when the
/// object has a `+0x34` block) a presence byte and 8 bytes per record.
pub(crate) fn encode_object_fields(flags: u32, block_34: Option<&gx_formats::coli_layout::Block34>) -> Vec<u8> {
    let mut bytes = flags.to_be_bytes().to_vec();
    for record in block_34.into_iter().flatten() {
        bytes.push(u8::from(record.is_some()));
        bytes.extend_from_slice(&record.unwrap_or_default());
    }
    bytes
}

/// [`encode_object_fields`] read back; four bytes alone (older projects)
/// are the flags without a block.
pub(crate) fn decode_object_fields(bytes: &[u8]) -> (u32, Option<gx_formats::coli_layout::Block34>) {
    let Some(flags) = bytes.get(..4).and_then(|b| <[u8; 4]>::try_from(b).ok()).map(u32::from_be_bytes) else {
        return (DEFAULT_OBJECT_FLAGS, None);
    };
    let block = (bytes.len() == 40).then(|| {
        std::array::from_fn(|k| {
            let at = 4 + 9 * k;
            (bytes[at] != 0).then(|| <[u8; 8]>::try_from(&bytes[at + 1..at + 9]).unwrap_or_default())
        })
    });
    (flags, block)
}

/// Object flags for a model no source object draws.
pub const DEFAULT_OBJECT_FLAGS: u32 = 3;

/// Runtime-only or external-pointer `ColiSub54` flags (`fzgx` `background.c:2019-2030,2857`)
/// that must be cleared when placing a retail model as static scenery without
/// its source `+0x30` (`ColiSub54Anim`) or `+0x38` (`ColiSub54C`/`.skl`) blocks:
/// - `0x8000_0000`: permanently hidden
/// - `0x4000_0000`: replaces model pointer with global `lbl_1_bss_38460[2]`
/// - `0x0004_0000`: path/spline animated (`fn_1_9AF80`)
/// - `0x0000_1000`: skeletal animator (`fn_1_9D420`, dereferences `+0x38`)
const UNSAFE_STATIC_FLAGS: u32 = 0x8000_0000 | 0x4000_0000 | 0x0004_0000 | 0x0000_1000;

/// Match a stage GMA model name against a `ColiElem` name using the exact
/// retail loader rule in `fzgx` `stcoli.c:320` (`fn_1_1384C`): GMA models
/// prefixed with `MV_` match the unprefixed COLI element name.
pub fn coli_model_name_matches(gma_name: &str, coli_name: &str) -> bool {
    if let Some(stripped) = gma_name.strip_prefix("MV_") {
        stripped == coli_name || gma_name == coli_name
    } else {
        gma_name == coli_name
    }
}

/// Strip runtime/external-pointer flags so an extracted retail object draws
/// safely as static scenery.
pub fn sanitize_static_object_flags(flags: u32) -> u32 {
    let cleaned = flags & !UNSAFE_STATIC_FLAGS;
    if cleaned == 0 { DEFAULT_OBJECT_FLAGS } else { cleaned }
}

/// Retail skeletal creature model prefixes (`fzgx` `background.c:1189`, `lbl_1_data_2C830`).
const SKELETAL_PREFIXES: [&str; 5] = ["BIGFISH01", "WORM", "KING_COBRA", "SAND_FISH", "SAND_BIRD"];

/// Retail physical/colliding prop names (`fzgx` `phys.c:295,2914-2934,3042,5964-6068`).
const PHYSICS_PROP_KEYWORDS: [&str; 13] = [
    "PYLON", "FLAG0", "ROCK", "SROCK", "IWA", "BIGROCK", "COIN", "ETANK", "POD",
    "ENEBALL", "ENERING", "ENELING", "ENEFLASH",
];

fn is_skeletal_model_name(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    upper.ends_with("_SKL")
        || upper.ends_with("_SKL0")
        || SKELETAL_PREFIXES.iter().any(|p| upper.starts_with(p))
}

fn is_physics_prop_name(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    PHYSICS_PROP_KEYWORDS.iter().any(|k| upper.contains(k))
}

/// A stage TPL with no textures (retail counting-byte padding).
pub fn empty_stage_tpl() -> Vec<u8> {
    let mut bytes = vec![0u8; 4];
    bytes.extend((0..28).map(|i| i as u8));
    bytes
}

/// The flags and the `+0x34` block a placed copy of model `name` gets: those
/// of the first object that shows it.
pub(crate) fn object_fields(coli: &[u8], name: &str) -> Result<(u32, Option<gx_formats::coli_layout::Block34>), ProjectError> {
    let source = gx_formats::coli_layout::dynamic_objects(coli)?
        .into_iter()
        .find(|o| o.models.iter().any(|m| coli_model_name_matches(name, m)));
    Ok(match source {
        Some(object) => (sanitize_static_object_flags(object.flags), gx_formats::coli_layout::object_block_34(coli, object.index)?),
        None => (DEFAULT_OBJECT_FLAGS, None),
    })
}

/// Take `name` out of a decompressed stage GMA, TPL and COLI.
pub fn extract(stage_gma: &[u8], stage_tpl_bytes: &[u8], coli: &[u8], name: &str) -> Result<LibraryModel, ProjectError> {
    let (_, start, end) = gma::named_models(stage_gma)?
        .into_iter()
        .find(|(n, _, _)| n == name)
        .ok_or_else(|| ProjectError::Verification(format!("the stage has no model {name}")))?;
    let model = &stage_gma[start..end];
    let positions = gcmf::vertex_positions(model).map_err(|e| ProjectError::Verification(format!("{name}: {e}")))?;
    if positions.is_empty() {
        return Err(ProjectError::Verification(format!("{name} has no geometry")));
    }
    let textures: Vec<usize> = gcmf::config_textures(model)?.into_iter().map(usize::from).collect();
    let (tpl, map) = stage_tpl::import_textures(&empty_stage_tpl(), stage_tpl_bytes, &textures)?;
    let map: Vec<u16> = map.into_iter().map(|i| i as u16).collect();
    let (flags, block_34) = object_fields(coli, name)?;
    Ok(LibraryModel { model: gcmf::retexture_configs(model, &map)?, tpl, flags, block_34 })
}

/// The model's pivot: bounding-box centre across, lowest point up.
pub fn pivot(model: &[u8]) -> Result<[f32; 3], ProjectError> {
    let points = gcmf::vertex_positions(model)?;
    let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
    for p in &points {
        for k in 0..3 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    Ok([(lo[0] + hi[0]) / 2.0, lo[1], (lo[2] + hi[2]) / 2.0])
}

/// A retail stage's model, texture, and optional COLI files (decompressed), for browsing.
#[derive(Debug, Clone)]
pub struct StageFiles {
    pub stage: u8,
    pub gma: Vec<u8>,
    pub tpl: Vec<u8>,
    pub coli: Option<Vec<u8>>,
    /// Where the venue's archive can be read from, and the archive once it was.
    iso: Option<std::path::PathBuf>,
    venue: std::sync::OnceLock<Option<Archive>>,
}

/// A decompressed GMA with its TPL.
type Archive = (Vec<u8>, Vec<u8>);

/// The archive with the models of the venue of course `stage`.
fn venue_archive(disc: &gx_formats::disc::Disc, stage: u8) -> Result<Option<Archive>, ProjectError> {
    let Some(stem) = gx_track::atmosphere::bg_archive_for_slot(stage) else { return Ok(None) };
    let read = |ext: &str| -> Result<Vec<u8>, ProjectError> { Ok(lz::decompress(&disc.read_raw(format!("bg/{stem}.{ext}.lz").as_bytes())?)?) };
    Ok(Some((read("gma")?, read("tpl")?)))
}

fn has_model(gma: &[u8], name: &str) -> Result<bool, ProjectError> {
    Ok(gma::named_models(gma)?.iter().any(|m| m.0 == name))
}

/// One placeable model of a stage, enriched with `fzgx` decomp metadata
/// (`stcoli.c`, `background.c`, `phys.c`).
#[derive(Debug, Clone, PartialEq)]
pub struct CatalogModel {
    pub name: String,
    pub vertices: usize,
    /// Bounding-box size (x, y, z).
    pub size: [f32; 3],
    pub textures: usize,
    pub bytes: usize,
    /// `MV_` moving/animated model (`stcoli.c:320`).
    pub is_moving: bool,
    /// `_LOD` level-of-detail variant.
    pub is_lod: bool,
    /// Skeletal animated creature/prop (`background.c:1189` / `_SKL`).
    pub is_skeletal: bool,
    /// Retail `phys.c` physical/colliding prop name (visual-only when placed as scenery).
    pub is_physics_prop: bool,
    /// Retail `ColiSub54` object flags from `COLI_COURSE##.lz`, if referenced.
    pub coli_flags: Option<u32>,
    /// Sibling GMA models paired in the same retail `ColiGroup` (`ColiSub54+0x08`).
    pub paired_models: Vec<String>,
}

impl CatalogModel {
    /// Short bracketed tags summarizing decomp-derived traits for list rows.
    pub fn badge_summary(&self) -> String {
        let mut tags = Vec::new();
        if self.is_physics_prop {
            tags.push("[PHYS]".to_string());
        }
        if self.is_moving {
            tags.push("[MV]".to_string());
        }
        if self.is_skeletal {
            tags.push("[SKL]".to_string());
        }
        if self.is_lod {
            tags.push("[LOD]".to_string());
        }
        if !self.paired_models.is_empty() {
            tags.push(format!("[+{} paired]", self.paired_models.len()));
        }
        tags.join(" ")
    }

    /// Detailed hover tooltip combining geometry stats with retail COLI/pairing info.
    pub fn detail_hint(&self) -> String {
        let mut lines = vec![format!(
            "{:.0}×{:.0}×{:.0} · {} vertices, {} textures, {} bytes",
            self.size[0], self.size[1], self.size[2], self.vertices, self.textures, self.bytes
        )];
        if self.is_physics_prop {
            lines.push("Retail phys.c colliding prop (visual-only when placed as scenery)".into());
        }
        if self.is_moving {
            lines.push("Retail MV_ moving object (stcoli.c strips MV_ to match COLI)".into());
        }
        if self.is_skeletal {
            lines.push("Retail skeletal animated model (background.c .skl/.mta)".into());
        }
        if let Some(flags) = self.coli_flags {
            let extra = if flags & 0x2000 != 0 { " (has +0x34 draw block)" } else { "" };
            lines.push(format!("Retail COLI flags: {flags:#x}{extra}"));
        }
        if !self.paired_models.is_empty() {
            lines.push(format!("Paired in retail ColiGroup: {}", self.paired_models.join(", ")));
        }
        lines.join("\n")
    }
}

/// A triangle of a preview mesh, relative to the model's pivot, with the
/// average colour of its submesh's base texture.
pub type PreviewTriangle = ([[f32; 3]; 3], [u8; 3]);

/// Whether models of `stage` placed in `raced` are built unlit: in a dark
/// venue's light a model of another one is black or red.
pub fn placed_unlit(stage: u8, raced: gx_track::CourseSlot) -> bool {
    crate::road_unlit(raced) && venue_for_slot(stage) != venue_for_slot(raced.get())
}

/// One textured submesh of a preview model: RGBA8 base texture + triangles
/// relative to the model's pivot with `(position, uv)` per vertex.
#[derive(Clone, Debug)]
pub struct TexturedSubmesh {
    pub rgba: std::sync::Arc<Vec<u8>>,
    pub width: u32,
    pub height: u32,
    pub triangles: Vec<[([f32; 3], [f32; 2]); 3]>,
    pub look: gcmf::SubmeshLook,
    /// What the textures over the first one multiply it by on average.
    pub over: [f32; 4],
}

/// The mean of texture `index`, 0 to 1.
fn mean(file: &stage_tpl::File, index: u16) -> Option<[f32; 4]> {
    let image = stage_tpl::decode_rgba(file, usize::from(index))?;
    let pixels = image.rgba.as_chunks::<4>().0;
    let sum = pixels.iter().fold([0u64; 4], |sum, p| std::array::from_fn(|k| sum[k] + u64::from(p[k])));
    (!pixels.is_empty()).then(|| sum.map(|s| s as f32 / pixels.len() as f32 / 255.0))
}

fn layers_over(file: &stage_tpl::File, layers: &[gcmf::TextureLayer]) -> [f32; 4] {
    let mut over = [1.0; 4];
    for layer in layers.iter().skip(1).filter(|l| l.colours() || l.masks()) {
        let Some(mean) = mean(file, layer.texture) else { continue };
        if layer.colours() {
            (0..3).for_each(|k| over[k] *= mean[k]);
        }
        if layer.masks() {
            // (A layer read for its alpha alone keeps it in its colour.)
            over[3] *= if layer.flags & 0x2000 != 0 { mean[0] } else { mean[3] };
        }
    }
    over
}

impl StageFiles {
    /// A project's own stage files, decompressed.
    pub(crate) fn of_project(stage: u8, gma: Vec<u8>, tpl: Vec<u8>, coli: Vec<u8>, iso: &std::path::Path) -> Self {
        Self { stage, gma, tpl, coli: Some(coli), iso: Some(iso.to_owned()), venue: Default::default() }
    }

    /// Model `name` in its own coordinates, with its textures.
    pub fn textured(&self, name: &str) -> Result<Vec<TexturedSubmesh>, ProjectError> {
        let (model, tpl) = self.model(name)?;
        textured_mesh(model, tpl)
    }

    /// Read stage `stage`'s `stNN.gma.lz`, `stNN.tpl.lz`, and optional
    /// `COLI_COURSE##.lz` from a retail ISO.
    pub fn read(iso: &std::path::Path, stage: u8) -> Result<Self, ProjectError> {
        let disc = gx_formats::disc::Disc::open(iso)?;
        let read = |path: String| -> Result<Vec<u8>, ProjectError> {
            Ok(lz::decompress(&disc.read_raw(path.as_bytes())?)?)
        };
        let gma = read(format!("stage/st{stage:02}.gma.lz"))?;
        let tpl = read(format!("stage/st{stage:02}.tpl.lz"))?;
        let coli = read(format!("stage/COLI_COURSE{stage:02}.lz")).ok();
        Ok(Self { stage, gma, tpl, coli, iso: Some(iso.to_owned()), venue: Default::default() })
    }

    /// Read a venue background archive (`bg/<stem>.gma.lz` and `bg/<stem>.tpl.lz`,
    /// e.g. `"bg_san"` for Sand Ocean creatures/props or `"bg_big"` for Big Blue).
    pub fn read_bg_archive(iso: &std::path::Path, stem: &str) -> Result<Self, ProjectError> {
        let disc = gx_formats::disc::Disc::open(iso)?;
        let read = |path: String| -> Result<Vec<u8>, ProjectError> {
            Ok(lz::decompress(&disc.read_raw(path.as_bytes())?)?)
        };
        let gma = read(format!("bg/{stem}.gma.lz"))?;
        let tpl = read(format!("bg/{stem}.tpl.lz"))?;
        Ok(Self { stage: 0, gma, tpl, coli: None, iso: None, venue: Default::default() })
    }

    /// List every named model in this archive alongside whether a skeleton
    /// moves it (creatures like `SAND_FISH`, `SAND_BIRD`, `WORM`, `BIGFISH01`), so that a track cannot place it.
    pub fn bg_model_names(&self) -> Result<Vec<(String, bool)>, ProjectError> {
        let mut out = Vec::new();
        for (name, start, end) in gma::named_models(&self.gma)? {
            let model = &self.gma[start..end];
            let skinned = model.len() >= 8 && u32::from_be_bytes(model[4..8].try_into().unwrap()) & !1 != 0;
            out.push((name, skinned));
        }
        Ok(out)
    }

    /// The models that can be placed (direct vertices, some geometry), in
    /// GMA order, enriched with retail COLI flags and paired `ColiGroup` siblings.
    pub fn catalog(&self) -> Result<Vec<CatalogModel>, ProjectError> {
        let dyn_objs = self
            .coli
            .as_deref()
            .and_then(|c| gx_formats::coli_layout::dynamic_objects(c).ok())
            .unwrap_or_default();
        let mut out = Vec::new();
        for (name, start, end) in gma::named_models(&self.gma)? {
            let model = &self.gma[start..end];
            let Ok(points) = gcmf::vertex_positions(model) else { continue };
            if points.is_empty() {
                continue;
            }
            let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
            for p in &points {
                for k in 0..3 {
                    lo[k] = lo[k].min(p[k]);
                    hi[k] = hi[k].max(p[k]);
                }
            }
            let textures = gcmf::config_textures(model).map_or(0, |t| t.len());
            let mut coli_flags = None;
            let mut paired_models = Vec::new();
            if let Some(obj) = dyn_objs
                .iter()
                .find(|o| o.models.iter().any(|m| coli_model_name_matches(&name, m)))
            {
                coli_flags = Some(obj.flags);
                for sib in &obj.models {
                    if !sib.is_empty()
                        && !coli_model_name_matches(&name, sib)
                        && !paired_models.contains(sib)
                    {
                        paired_models.push(sib.clone());
                    }
                }
            }
            let is_moving = name.starts_with("MV_");
            let is_lod = name.to_ascii_uppercase().ends_with("_LOD");
            let is_skeletal = is_skeletal_model_name(&name);
            let is_physics_prop = is_physics_prop_name(&name);
            out.push(CatalogModel {
                name,
                vertices: points.len(),
                size: std::array::from_fn(|k| hi[k] - lo[k]),
                textures,
                bytes: model.len(),
                is_moving,
                is_lod,
                is_skeletal,
                is_physics_prop,
                coli_flags,
                paired_models,
            });
        }
        Ok(out)
    }

    /// Model `name` with its textures: the stage's, else its venue's.
    pub(crate) fn model(&self, name: &str) -> Result<(&[u8], &[u8]), ProjectError> {
        let find = |gma: &[u8]| -> Result<Option<std::ops::Range<usize>>, ProjectError> { Ok(gma::named_models(gma)?.into_iter().find(|m| m.0 == name).map(|m| m.1..m.2)) };
        if let Some(range) = find(&self.gma)? {
            return Ok((&self.gma[range], &self.tpl));
        }
        let venue = self.venue.get_or_init(|| venue_archive(&gx_formats::disc::Disc::open(self.iso.as_ref()?).ok()?, self.stage).ok()?);
        if let Some((gma, tpl)) = venue
            && let Some(range) = find(gma)?
        {
            return Ok((&gma[range], tpl));
        }
        Err(ProjectError::Verification(format!("st{:02} has no model {name}", self.stage)))
    }

    /// Preview triangles of model `name` (see [`preview_mesh`]).
    pub fn preview(&self, name: &str) -> Result<Vec<PreviewTriangle>, ProjectError> {
        let (model, tpl) = self.model(name)?;
        preview_mesh(model, tpl)
    }

    /// Textured preview submeshes of model `name` (see [`textured_preview_mesh`]).
    pub fn textured_preview(&self, name: &str) -> Result<Vec<TexturedSubmesh>, ProjectError> {
        let (model, tpl) = self.model(name)?;
        textured_preview_mesh(model, tpl)
    }
}

/// Textured preview submeshes of `model` relative to its [`pivot`], with each
/// submesh's decoded base texture from `tpl`.
pub fn textured_preview_mesh(model: &[u8], tpl: &[u8]) -> Result<Vec<TexturedSubmesh>, ProjectError> {
    let pivot = pivot(model)?;
    let mut meshes = textured_mesh(model, tpl)?;
    for (p, _) in meshes.iter_mut().flat_map(|m| &mut m.triangles).flatten() {
        *p = std::array::from_fn(|k| p[k] - pivot[k]);
    }
    Ok(meshes)
}

/// [`textured_preview_mesh`] in the model's own coordinates.
pub fn textured_mesh(model: &[u8], tpl: &[u8]) -> Result<Vec<TexturedSubmesh>, ProjectError> {
    let file = stage_tpl::File::parse(tpl)?;
    let base_textures = gcmf::submesh_base_textures(model)?;
    let tris = gcmf::textured_triangles(model)?;
    let looks = gcmf::submesh_looks(model)?;
    let layers = gcmf::submesh_layers(model)?;
    let mut by_submesh: Vec<Vec<[([f32; 3], [f32; 2]); 3]>> = vec![Vec::new(); base_textures.len().max(1)];
    for (sub, tri) in tris {
        if sub >= by_submesh.len() {
            by_submesh.resize_with(sub + 1, Vec::new);
        }
        by_submesh[sub].push(tri);
    }
    let mut out = Vec::new();
    for (sub, triangles) in by_submesh.into_iter().enumerate() {
        if triangles.is_empty() {
            continue;
        }
        let decoded = base_textures
            .get(sub)
            .copied()
            .flatten()
            .and_then(|idx| stage_tpl::decode_rgba(&file, usize::from(idx)));
        let (rgba, width, height) = match decoded {
            Some(img) if img.width > 0 && img.height > 0 => (img.rgba, img.width, img.height),
            _ => (vec![168, 174, 186, 255], 1, 1),
        };
        out.push(TexturedSubmesh { rgba: std::sync::Arc::new(rgba), width, height, triangles, look: looks[sub], over: layers_over(&file, &layers[sub]) });
    }
    Ok(out)
}

/// The triangles of `model` relative to its [`pivot`], each coloured with
/// the average colour of its submesh's base texture in `tpl` (grey when it
/// has none).
pub fn preview_mesh(model: &[u8], tpl: &[u8]) -> Result<Vec<PreviewTriangle>, ProjectError> {
    let pivot = pivot(model)?;
    let file = stage_tpl::File::parse(tpl)?;
    let colours: Vec<[u8; 3]> = gcmf::submesh_base_textures(model)?
        .into_iter()
        .map(|t| t.and_then(|t| stage_tpl::average_color(&file, usize::from(t))).unwrap_or([160, 160, 160]))
        .collect();
    Ok(gcmf::triangles(model)?
        .into_iter()
        .map(|(submesh, tri)| (tri.map(|v| [v[0] - pivot[0], v[1] - pivot[1], v[2] - pivot[2]]), colours.get(submesh).copied().unwrap_or([160, 160, 160])))
        .collect())
}

fn library_texture_name(stage: u8, texture: u16) -> String {
    format!("{CUSTOM_PREFIX}library/st{stage:02}-tex{texture:04}.tpl")
}

/// The venue archive and model the boost board is copied from (Mute City's;
/// every venue has its own board under its own name, or none).
const BOARD_ARCHIVE: &str = "bg/bg_mut";
const BOARD_SOURCE: &str = "DASH01_BOARD";
/// The board's name as a stage model of a built course.
pub const BOARD_MODEL: &str = "GXF_DASH_BOARD";

/// The boost board on the retail ISO at `iso`; `course` is its course 1's
/// layout, if that is at hand.
pub(crate) fn read_board(iso: &std::path::Path, course: Option<&[u8]>) -> Result<LibraryModel, ProjectError> {
    let disc = gx_formats::disc::Disc::open(iso)?;
    let read = |path: &str| -> Result<Vec<u8>, ProjectError> { Ok(lz::decompress(&disc.read_raw(path.as_bytes())?)?) };
    let read_course;
    let course = match course {
        Some(course) => course,
        None => {
            read_course = read("stage/COLI_COURSE01.lz")?;
            &read_course
        }
    };
    extract(&read(&format!("{BOARD_ARCHIVE}.gma.lz"))?, &read(&format!("{BOARD_ARCHIVE}.tpl.lz"))?, course, BOARD_SOURCE)
}

/// A board model's own size across (x) and along (z).
pub(crate) fn board_size(model: &[u8]) -> Result<[f32; 2], ProjectError> {
    let points = gcmf::vertex_positions(model)?;
    Ok([0, 2].map(|k| {
        let (low, high) = points.iter().fold((f32::MAX, f32::MIN), |(low, high), p| (low.min(p[k]), high.max(p[k])));
        (high - low).max(1e-3)
    }))
}

/// The object that draws a board of size `own` on the pad at `frame`,
/// `plate` wide and long.
pub(crate) fn board_object(frame: &gx_track::generate::SurfaceFrame, plate: [f32; 2], own: [f32; 2]) -> gx_formats::coli_layout::NewObject {
    gx_formats::coli_layout::NewObject {
        flags: 0,
        field_04: u32::MAX,
        model: BOARD_MODEL.into(),
        translation: frame.position,
        angles: crate::board_angles(frame),
        scale: [(plate[0] / own[0]).max(1e-3), 1.0, (plate[1] / own[1]).max(1e-3)],
        block_34: None,
        anim: None,
        raw_anim: None,
    }
}

/// Asset names of the library's boost board: model, textures, object fields.
fn board_names() -> [String; 3] {
    let base = format!("{CUSTOM_PREFIX}library/dash-board");
    [format!("{base}.gcmf"), format!("{base}.tpl"), format!("{base}.flags")]
}

/// Asset names of a library model: model, textures, object flags.
fn library_names(stage: u8, model: &str) -> [String; 3] {
    let base = format!("{CUSTOM_PREFIX}library/st{stage:02}-{model}");
    [format!("{base}.gcmf"), format!("{base}.tpl"), format!("{base}.flags")]
}

/// The object placing `placed` (a model whose pivot is `pivot`): the pivot
/// lands on `position` after `Ry(yaw)·scale`.
fn object_for(
    placed: &PlacedModel,
    pivot: [f32; 3],
    name: &str,
    flags: u32,
    block_34: Option<gx_formats::coli_layout::Block34>,
) -> Result<gx_formats::coli_layout::NewObject, ProjectError> {
    let scale_xyz = placed.effective_scale();
    if scale_xyz.iter().any(|&s| !(s.is_finite() && s > 0.0))
        || !placed.yaw.is_finite()
        || !placed.pitch.is_finite()
        || !placed.roll.is_finite()
        || placed.position.iter().any(|v| !v.is_finite())
    {
        return Err(ProjectError::Verification(format!("{}: position, yaw, pitch, roll and positive scale must be finite", placed.model)));
    }
    let turns_y = (placed.yaw / 360.0).rem_euclid(1.0);
    let ry = ((turns_y * 65536.0).round() as i64 & 0xffff) as u16 as i16;
    let turns_x = (placed.pitch / 360.0).rem_euclid(1.0);
    let rx = ((turns_x * 65536.0).round() as i64 & 0xffff) as u16 as i16;
    let turns_z = (placed.roll / 360.0).rem_euclid(1.0);
    let rz = ((turns_z * 65536.0).round() as i64 & 0xffff) as u16 as i16;
    let (sy, cy) = (f64::from(ry) / 65536.0 * std::f64::consts::TAU).sin_cos();
    let (sx, cx) = (f64::from(rx) / 65536.0 * std::f64::consts::TAU).sin_cos();
    let (sz, cz) = (f64::from(rz) / 65536.0 * std::f64::consts::TAU).sin_cos();
    let local = [
        f64::from(pivot[0] * scale_xyz[0]),
        f64::from(pivot[1] * scale_xyz[1]),
        f64::from(pivot[2] * scale_xyz[2]),
    ];
    let pitched = [local[0], cx * local[1] - sx * local[2], sx * local[1] + cx * local[2]];
    let yawed = [cy * pitched[0] + sy * pitched[2], pitched[1], -sy * pitched[0] + cy * pitched[2]];
    let rolled = [cz * yawed[0] - sz * yawed[1], sz * yawed[0] + cz * yawed[1], yawed[2]];
    let translation = std::array::from_fn(|k| (f64::from(placed.position[k]) - rolled[k]) as f32);
    let mut final_flags = placed.behavior.apply_to_flags(flags);
    let final_block_34 = if placed.behavior.has_uv_scroll() {
        Some(gx_formats::coli_layout::uv_scroll_block_34(
            placed.behavior.uv_scroll[0],
            placed.behavior.uv_scroll[1],
        ))
    } else {
        block_34
    };
    let anim = if placed.behavior.animation.enabled && !placed.behavior.animation.keyframes.is_empty() {
        // (Not `OBJECT_MOVES`: that is for solid objects, and the game then
        // writes to a record this one does not have.)
        let base_pos = translation;
        let base_scale = scale_xyz;
        let keyframes = placed
            .behavior
            .animation
            .keyframes
            .iter()
            .map(|k| gx_formats::coli_layout::ObjectAnimKey {
                frame: k.frame,
                pos: [base_pos[0] + k.offset[0], base_pos[1] + k.offset[1], base_pos[2] + k.offset[2]],
                rot_deg: [placed.pitch + k.rot_deg[0], placed.yaw + k.rot_deg[1], placed.roll + k.rot_deg[2]],
                scale: [base_scale[0] * k.scale[0], base_scale[1] * k.scale[1], base_scale[2] * k.scale[2]],
                opacity: k.opacity,
            })
            .collect();
        let trigger_mask = placed.behavior.trigger_channel.map_or(0, |ch| 1u32 << (16 + u32::from(ch & 15)));
        Some(gx_formats::coli_layout::ObjectAnimBlock {
            start: 0.0,
            end: placed.behavior.animation.duration(),
            no_repeat: !placed.behavior.animation.looping,
            trigger_mask,
            keyframes,
        })
    } else {
        // The game starts the keys of an object with this flag, unasked
        // whether there are any.
        final_flags &= !gx_formats::coli::flags::OBJECT_TRIGGERED;
        None
    };
    if final_block_34.is_none() {
        final_flags &= !gx_formats::coli::flags::OBJECT_MOVES;
    }
    Ok(gx_formats::coli_layout::NewObject {
        flags: final_flags,
        field_04: u32::MAX,
        model: name.to_owned(),
        translation,
        angles: [rx, ry, rz],
        scale: scale_xyz,
        block_34: final_block_34,
        anim,
        raw_anim: None,
    })
}

/// What [`ProjectFolder::bake_scenery`] did.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SceneryBake {
    /// Placements (one COLI object each).
    pub objects: usize,
    /// Distinct models added to the stage GMA, with their names there.
    pub models: Vec<String>,
    pub textures: usize,
    /// Decompressed stage GMA, TPL and COLI sizes after the bake.
    pub gma: usize,
    pub tpl: usize,
    pub coli: usize,
}

impl ProjectFolder {
    pub(crate) fn set_custom_asset(&mut self, name: &str, bytes: Vec<u8>) {
        match self.assets.iter_mut().find(|a| a.name == name) {
            Some(asset) => asset.bytes = bytes,
            None => {
                self.assets.push(OpaqueAsset { name: name.into(), bytes });
                self.assets.sort_by(|a, b| a.name.cmp(&b.name));
            }
        }
    }

    /// Copy model `model` of stage `stage`, or of its venue's archive when
    /// the stage has none of the name, from the retail ISO at `iso` into the
    /// project library (once).
    pub fn add_library_model(&mut self, iso: &std::path::Path, stage: u8, model: &str) -> Result<(), ProjectError> {
        let names = library_names(stage, model);
        if names.iter().all(|n| self.assets.iter().any(|a| a.name == *n)) {
            return Ok(());
        }
        let disc = gx_formats::disc::Disc::open(iso)?;
        let read = |path: String| -> Result<Vec<u8>, ProjectError> { Ok(lz::decompress(&disc.read_raw(path.as_bytes())?)?) };
        let mut files = (read(format!("stage/st{stage:02}.gma.lz"))?, read(format!("stage/st{stage:02}.tpl.lz"))?);
        if !has_model(&files.0, model)?
            && let Some(venue) = venue_archive(&disc, stage)?
        {
            files = venue;
        }
        let library = extract(&files.0, &files.1, &read(format!("stage/COLI_COURSE{stage:02}.lz"))?, model)?;
        let [gcmf_name, tpl_name, flags_name] = names;
        self.set_custom_asset(&gcmf_name, library.model);
        self.set_custom_asset(&tpl_name, library.tpl);
        self.set_custom_asset(&flags_name, encode_object_fields(library.flags, library.block_34.as_ref()));
        Ok(())
    }

    /// Copy texture `texture` of stage `stage` from the retail ISO into the
    /// project library as a one-texture stage TPL (once).
    pub fn add_library_texture(&mut self, iso: &std::path::Path, stage: u8, texture: u16) -> Result<(), ProjectError> {
        let name = library_texture_name(stage, texture);
        if self.assets.iter().any(|a| a.name == name) {
            return Ok(());
        }
        let disc = gx_formats::disc::Disc::open(iso)?;
        let source = lz::decompress(&disc.read_raw(format!("stage/st{stage:02}.tpl.lz").as_bytes())?)?;
        let (tpl, _) = stage_tpl::import_textures(&empty_stage_tpl(), &source, &[usize::from(texture)])?;
        self.set_custom_asset(&name, tpl);
        Ok(())
    }

    /// A library texture added with [`ProjectFolder::add_library_texture`].
    pub fn library_texture(&self, stage: u8, texture: u16) -> Result<Vec<u8>, ProjectError> {
        let name = library_texture_name(stage, texture);
        self.assets.iter().find(|a| a.name == name).map(|a| a.bytes.clone()).ok_or_else(|| {
            ProjectError::Verification(format!("st{stage:02} texture #{texture} is not in the project library (copy it from a retail ISO first: `--retail-iso`)"))
        })
    }

    /// A library model added with [`ProjectFolder::add_library_model`].
    pub fn library_model(&self, stage: u8, model: &str) -> Result<LibraryModel, ProjectError> {
        let [gcmf_name, tpl_name, flags_name] = library_names(stage, model);
        let get = |name: &str| {
            self.assets
                .iter()
                .find(|a| a.name == name)
                .map(|a| a.bytes.clone())
                .ok_or_else(|| ProjectError::Verification(format!("st{stage:02} {model} is not in the project library (copy it from a retail ISO first: `--retail-iso` for generated layouts, `gx project scenery add` for retail courses)")))
        };
        let (flags, block_34) = decode_object_fields(&get(&flags_name)?);
        Ok(LibraryModel { model: get(&gcmf_name)?, tpl: get(&tpl_name)?, flags, block_34 })
    }

    /// Copy the boost board into the project library (once): Mute City's
    /// `DASH01_BOARD` with its textures, from the venue archive
    /// `bg/bg_mut` of the retail ISO at `iso`, and the fields of the first
    /// object of this course that draws a `DASH01_BOARD`. A build then
    /// draws one on every boost pad in any slot
    /// ([`ProjectFolder::append_dash_boards`]).
    pub fn add_dash_board(&mut self, iso: &std::path::Path) -> Result<(), ProjectError> {
        let names = board_names();
        if names.iter().all(|n| self.assets.iter().any(|a| a.name == *n)) {
            return Ok(());
        }
        // (Its object's fields are those of course 1's boards.)
        let library = read_board(iso, (self.target_slot.get() == 1).then(|| self.coli.bytes()))?;
        let [gcmf_name, tpl_name, flags_name] = names;
        self.set_custom_asset(&gcmf_name, library.model);
        self.set_custom_asset(&tpl_name, library.tpl);
        self.set_custom_asset(&flags_name, encode_object_fields(library.flags, library.block_34.as_ref()));
        Ok(())
    }

    /// The board copied by [`ProjectFolder::add_dash_board`], if it was.
    pub(crate) fn dash_board(&self) -> Option<LibraryModel> {
        let [gcmf_name, tpl_name, flags_name] = board_names();
        let get = |name: &str| self.assets.iter().find(|a| a.name == name).map(|a| a.bytes.clone());
        let (flags, block_34) = decode_object_fields(&get(&flags_name)?);
        Some(LibraryModel { model: get(&gcmf_name)?, tpl: get(&tpl_name)?, flags, block_34 })
    }

    /// Draw a board on every boost pad of `track` (at most
    /// [`crate::MAX_ADDED_BOARDS`]): the library board goes into the stage
    /// GMA as [`BOARD_MODEL`] with its textures, and one object per pad
    /// draws it, sized to the pad. Nothing without a library board. Returns
    /// the number of boards.
    pub(crate) fn append_dash_boards_with_budget(&mut self, track: &gx_track::generate::GeneratedTrack, effects: &gx_track::generate::Effects, enforce_budget: bool) -> Result<usize, ProjectError> {
        let Some(library) = self.dash_board() else { return Ok(0) };
        let frames = track.dash_frames(effects).map_err(|error| ProjectError::Verification(error.to_string()))?;
        if frames.is_empty() {
            return Ok(0);
        }
        let slot = self.target_slot.get();
        let (gma_name, tpl_name) = (format!("stage/st{slot:02}.gma.lz"), format!("stage/st{slot:02}.tpl.lz"));
        let asset = |name: &str| -> Result<Vec<u8>, ProjectError> {
            let a = self.assets.iter().find(|a| a.name == name).ok_or_else(|| ProjectError::MissingProjectColiAsset(name.to_owned()))?;
            Ok(lz::decompress(&a.bytes)?)
        };
        let (stage_gma, tpl) = (asset(&gma_name)?, asset(&tpl_name)?);
        let count = stage_tpl::File::parse(&library.tpl)?.descriptors().len();
        let (tpl, map) = stage_tpl::import_textures(&tpl, &library.tpl, &(0..count).collect::<Vec<_>>())?;
        let own = gcmf::config_textures(&library.model)?;
        let remapped: Vec<u16> = own.iter().map(|&t| map.get(usize::from(t)).map_or(t, |&i| i as u16)).collect();
        let model = gcmf::retexture_configs(&library.model, &remapped)?;
        let own_size = board_size(&model)?;
        let stage_gma = gma::append_models(&stage_gma, &[(BOARD_MODEL, model.as_slice())])?;
        let objects: Vec<gx_formats::coli_layout::NewObject> = frames
            .iter()
            .zip(track.dash_sizes(effects))
            .take(crate::MAX_ADDED_BOARDS)
            .map(|(frame, plate)| gx_formats::coli_layout::NewObject { flags: library.flags, block_34: library.block_34, ..board_object(frame, plate, own_size) })
            .collect();
        let coli = gx_formats::coli_layout::append_objects(self.coli.bytes(), &objects)?;
        self.coli = gx_formats::coli::ColiFile::from_bytes(&coli)?;
        self.set_asset(&gma_name, &stage_gma);
        self.set_asset(&tpl_name, &tpl);
        if enforce_budget {
            self.check_stage_budget()?;
        }
        Ok(objects.len())
    }

    /// The placed scenery (empty when none was placed).
    pub fn scenery(&self) -> Result<Vec<PlacedModel>, ProjectError> {
        match self.assets.iter().find(|a| a.name == SCENERY_ASSET) {
            Some(asset) => Ok(serde_json::from_slice(&asset.bytes)?),
            None => Ok(Vec::new()),
        }
    }

    /// Keep `items` as the placed scenery (every model must be in the
    /// library). The stage art changes on the next [`ProjectFolder::apply_lens`]
    /// (or [`ProjectFolder::rebuild_stage_art`]).
    pub fn set_scenery(&mut self, items: &[PlacedModel]) -> Result<(), ProjectError> {
        for item in items {
            self.library_model(item.stage, &item.model)?;
        }
        let json = serde_json::to_vec_pretty(items)?;
        self.set_custom_asset(SCENERY_ASSET, json);
        Ok(())
    }

    /// Add the placed scenery to the current stage GMA, TPL and COLI
    /// (called by the lens apply after it rebuilt them from retail).
    pub(crate) fn bake_scenery(&mut self) -> Result<SceneryBake, ProjectError> {
        if self.scenery()?.iter().all(|item| item.hidden) {
            return Ok(SceneryBake::default());
        }
        self.keep_retail_stage();
        self.keep_retail(&format!("stage/st{:02}.tpl.lz", self.target_slot.get()));
        self.append_scenery()
    }

    /// Append the placed scenery (hidden items left out) to the current
    /// stage GMA, TPL and COLI, whatever built them.
    pub(crate) fn append_scenery(&mut self) -> Result<SceneryBake, ProjectError> {
        self.append_scenery_with_budget(self.target_slot, true)
    }

    /// [`Self::append_scenery`] for a race in `raced`, whose light it has.
    pub(crate) fn append_scenery_with_budget(&mut self, raced: gx_track::CourseSlot, enforce_budget: bool) -> Result<SceneryBake, ProjectError> {
        let items: Vec<PlacedModel> = self.scenery()?.into_iter().filter(|item| !item.hidden).collect();
        if items.is_empty() {
            return Ok(SceneryBake::default());
        }
        let slot = self.target_slot.get();
        let (gma_name, tpl_name) = (format!("stage/st{slot:02}.gma.lz"), format!("stage/st{slot:02}.tpl.lz"));
        let asset = |name: &str| -> Result<Vec<u8>, ProjectError> {
            let a = self.assets.iter().find(|a| a.name == name).ok_or_else(|| ProjectError::MissingProjectColiAsset(name.to_owned()))?;
            Ok(lz::decompress(&a.bytes)?)
        };
        let (stage_gma, mut tpl) = (asset(&gma_name)?, asset(&tpl_name)?);
        let taken: Vec<String> = gma::named_models(&stage_gma)?.into_iter().map(|m| m.0).collect();
        // Each distinct model once: textures imported, a free name.
        struct Added {
            source: (u8, String),
            name: String,
            model: Vec<u8>,
            pivot: [f32; 3],
            flags: u32,
            block_34: Option<gx_formats::coli_layout::Block34>,
        }
        let mut added: Vec<Added> = Vec::new();
        let mut textures = 0;
        for item in &items {
            if added.iter().any(|a| a.source == (item.stage, item.model.clone())) {
                continue;
            }
            let library = self.library_model(item.stage, &item.model)?;
            let count = stage_tpl::File::parse(&library.tpl)?.descriptors().len();
            let (next, map) = stage_tpl::import_textures(&tpl, &library.tpl, &(0..count).collect::<Vec<_>>())?;
            tpl = next;
            let own = gcmf::config_textures(&library.model)?;
            let remapped: Vec<u16> = own.iter().map(|&t| map.get(usize::from(t)).map_or(t, |&i| i as u16)).collect();
            textures += own.len();
            let mut model = gcmf::retexture_configs(&library.model, &remapped)?;
            if placed_unlit(item.stage, raced) {
                model = gcmf::with_unlit_submeshes(&model)?;
            }
            let mut name = item.model.clone();
            let mut n = 1;
            while taken.contains(&name) || added.iter().any(|a| a.name == name) {
                name = format!("{}_{}{}", item.model, item.stage, if n > 1 { format!("_{n}") } else { String::new() });
                n += 1;
            }
            let pivot = pivot(&model)?;
            added.push(Added { source: (item.stage, item.model.clone()), name, model, pivot, flags: library.flags, block_34: library.block_34 });
        }
        let models: Vec<(&str, &[u8])> = added.iter().map(|a| (a.name.as_str(), a.model.as_slice())).collect();
        let stage_gma = gma::append_models(&stage_gma, &models)?;
        let objects = items
            .iter()
            .map(|item| {
                let a = added.iter().find(|a| a.source == (item.stage, item.model.clone())).expect("every placed model was added");
                object_for(item, a.pivot, &a.name, a.flags, a.block_34)
            })
            .collect::<Result<Vec<_>, _>>()?;
        let coli = gx_formats::coli_layout::append_objects(self.coli.bytes(), &objects)?;
        self.coli = gx_formats::coli::ColiFile::from_bytes(&coli)?;
        let (gma_len, tpl_len) = (stage_gma.len(), tpl.len());
        self.set_asset(&gma_name, &stage_gma);
        self.set_asset(&tpl_name, &tpl);
        if enforce_budget {
            self.check_stage_budget()?;
        }
        Ok(SceneryBake { objects: objects.len(), models: added.into_iter().map(|a| a.name).collect(), textures, gma: gma_len, tpl: tpl_len, coli: coli.len() })
    }
}

#[cfg(test)]
mod decomp_tests {
    use super::*;

    #[test]
    fn mv_prefix_matches_unprefixed_coli_name_like_stcoli() {
        assert!(coli_model_name_matches("MV_GATE01", "GATE01"));
        assert!(coli_model_name_matches("MV_GATE01", "MV_GATE01"));
        assert!(coli_model_name_matches("C01_ROAD01", "C01_ROAD01"));
        assert!(!coli_model_name_matches("GATE01", "MV_GATE01"));
    }

    #[test]
    fn sanitize_static_flags_strips_unsafe_runtime_and_animator_bits() {
        assert_eq!(sanitize_static_object_flags(0x0000_2003 | 0x8000_0000 | 0x0000_1000 | 0x0004_0000), 0x2003);
        assert_eq!(sanitize_static_object_flags(0x8000_0000 | 0x4000_0000), DEFAULT_OBJECT_FLAGS);
    }

    /// The game writes to the block of an object with `OBJECT_MOVES` and
    /// starts the keys of one with `OBJECT_TRIGGERED`, and stops when they
    /// are not there.
    #[test]
    fn an_animated_object_has_all_that_its_flags_promise() {
        use gx_formats::coli::flags;
        let mut placed: PlacedModel = serde_json::from_value(serde_json::json!({ "stage": 5, "model": "TOWER", "position": [10.0, 0.0, 0.0] })).unwrap();
        placed.behavior.trigger_channel = Some(2);
        let still = object_for(&placed, [0.0; 3], "T", 0xe3 | flags::OBJECT_MOVES, None).unwrap();
        assert!(still.anim.is_none());
        assert_eq!(still.flags & (flags::OBJECT_MOVES | flags::OBJECT_TRIGGERED), 0);
        placed.behavior.animation.enabled = true;
        placed.behavior.animation.keyframes = vec![Default::default()];
        let moving = object_for(&placed, [0.0; 3], "T", 0xe3, None).unwrap();
        assert!(moving.anim.is_some());
        assert_eq!(moving.flags & (flags::OBJECT_MOVES | flags::OBJECT_TRIGGERED), flags::OBJECT_TRIGGERED);
    }

    #[test]
    fn model_badges_and_hints_reflect_decomp_traits() {
        let m = CatalogModel {
            name: "MV_BIGROCK01_LOD".into(),
            vertices: 120,
            size: [10.0, 20.0, 30.0],
            textures: 2,
            bytes: 4096,
            is_moving: true,
            is_lod: true,
            is_skeletal: false,
            is_physics_prop: true,
            coli_flags: Some(0x2003),
            paired_models: vec!["BIGROCK01".into()],
        };
        assert_eq!(m.badge_summary(), "[PHYS] [MV] [LOD] [+1 paired]");
        let hint = m.detail_hint();
        assert!(hint.contains("Retail phys.c colliding prop"));
        assert!(hint.contains("0x2003"));
        assert!(hint.contains("BIGROCK01"));
    }
}
