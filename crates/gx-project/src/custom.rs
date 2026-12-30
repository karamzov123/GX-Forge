//! Custom assets for a generated track: a PNG for the road surface, one for
//! the barriers, and static `.glb` scenery. Sources are read once
//! ([`CustomAssets`]), kept in the project as opaque `custom/` assets, and
//! turned into stage TPL textures and GMA geometry by
//! [`ProjectFolder::build_generated_track`].
//!
//! Plan and limits: working notes "2026-09-28-m5-custom-assets".

use crate::{ProjectError, ProjectFolder};
use gx_formats::{glb, lz, stage_tpl, texture};
use gx_track::{OpaqueAsset, generate::GeneratedTrack, layout::{Layout, TextureRef}};
use std::path::Path;

/// Prefix of the project assets that hold custom sources. They exist only in
/// the project: `patch_iso` never writes them to the disc.
pub const CUSTOM_PREFIX: &str = "custom/";

/// Largest PNG accepted (bytes).
pub const MAX_PNG_BYTES: u64 = 32 << 20;

/// Largest side of a fitted texture. Every stage texture is 128 or 256 in
/// retail; bigger costs TPL heap for no visible gain at race speed.
pub const MAX_TEXTURE_SIDE: u16 = 256;

/// One scenery placement with the model's `.glb` bytes.
#[derive(Debug, Clone, PartialEq)]
pub struct SceneryModel {
    /// File name of the source, for messages and the stored asset name.
    pub name: String,
    pub glb: Vec<u8>,
    pub position: [f32; 3],
    pub yaw_degrees: f32,
    pub scale: f32,
}

/// A road or barrier texture of one build: PNG bytes, or a retail stage
/// texture kept in the project library
/// ([`ProjectFolder::add_library_texture`]).
#[derive(Debug, Clone, PartialEq)]
pub enum TextureSource {
    Png(Vec<u8>),
    Retail { stage: u8, texture: u16 },
}

/// The custom sources of one build, read into memory.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CustomAssets {
    pub road_texture: Option<TextureSource>,
    /// World units per texture repeat, `[across, along]`; default: the road
    /// width both ways.
    pub road_tile: Option<[f32; 2]>,
    pub barrier_texture: Option<TextureSource>,
    /// World units per barrier-texture repeat along the barrier.
    pub barrier_tile: Option<f32>,
    pub scenery: Vec<SceneryModel>,
    /// Models copied from retail stages; each must be in the project library
    /// ([`ProjectFolder::add_library_model`]). Hidden ones are not built.
    pub retail_scenery: Vec<crate::PlacedModel>,
    /// Painted areas of the lap road, each with its texture read.
    pub paint: Vec<(gx_track::layout::Paint, TextureSource)>,
    /// Painted areas of branch roads: the branch's place among the built
    /// track's branches (the shown ones, in order of their forks), the
    /// area along its route B, its texture.
    pub route_paint: Vec<(usize, gx_track::layout::Paint, TextureSource)>,
    /// Stretches drawn as a retail road; each must be in the project
    /// library ([`ProjectFolder::add_library_look`]).
    pub looks: Vec<gx_track::layout::RoadLook>,
    /// The same on the free roads laid as solid ground, each with which of
    /// those it lies on ([`gx_track::generate::GeneratedTrack::ground_sampler`]).
    pub ground_looks: Vec<(usize, gx_track::layout::RoadLook)>,
    /// The layout's designs and where they are used on the lap road
    /// ([`crate::designs`]); drawn through the surface carrier model.
    pub designs: Vec<gx_track::layout::Design>,
    pub design_uses: Vec<gx_track::layout::DesignUse>,
    /// The textures the used designs' meshes name for themselves
    /// (`DesignPart::textures`), each read once.
    pub design_textures: Vec<(TextureRef, TextureSource)>,
}

/// Where the file `path` of a layout is: always inside the track folder
/// `root`. A track may come from a stranger, so an absolute path, a network
/// share, a drive letter or `..` names no file at all, on every system.
pub fn own_file(root: &Path, path: &str) -> Option<std::path::PathBuf> {
    let path = path.trim();
    let own = !path.is_empty() && !path.starts_with(['/', '\\', '~']) && !path.contains(':') && !path.split(['/', '\\']).any(|part| part == "..");
    own.then(|| path.split(['/', '\\']).fold(root.to_path_buf(), |file, part| file.join(part)))
}

/// [`own_file`] as it is on the disk: a link inside the track folder may
/// lead out of it, so none is followed.
pub fn find_own(root: &Path, path: &str) -> Result<std::path::PathBuf, String> {
    let file = own_file(root, path).ok_or_else(|| format!("{path}: only files inside the track's own folder can be used; copy it there"))?;
    no_links(root, &file)?;
    Ok(file)
}

/// That no part of `file` below `root` is a link.
pub fn no_links(root: &Path, file: &Path) -> Result<(), String> {
    let below = file.strip_prefix(root).map_err(|_| format!("{}: not in the track folder", file.display()))?;
    let mut at = root.to_path_buf();
    for part in below.components() {
        at.push(part);
        match std::fs::symlink_metadata(&at) {
            Ok(meta) if meta.file_type().is_symlink() => return Err(format!("{} is a link; put the file itself into the track folder", at.display())),
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(format!("{}: {e}", at.display())),
            _ => {}
        }
    }
    Ok(())
}

/// The bytes of a file a layout names ([`find_own`]), at most `limit`.
pub fn read_own(root: &Path, path: &str, limit: u64, what: &str) -> Result<Vec<u8>, ProjectError> {
    let file = find_own(root, path).map_err(|e| ProjectError::Verification(format!("{what} {e}")))?;
    read_limited(&file, limit, what)
}

fn read_limited(path: &Path, limit: u64, what: &str) -> Result<Vec<u8>, ProjectError> {
    let meta = std::fs::metadata(path).map_err(|e| ProjectError::Verification(format!("{what} {}: {e}", path.display())))?;
    if !meta.is_file() {
        return Err(ProjectError::Verification(format!("{what} {} is not a file", path.display())));
    }
    if meta.len() > limit {
        return Err(ProjectError::Verification(format!("{what} {} is {} bytes; at most {limit}", path.display(), meta.len())));
    }
    std::fs::read(path).map_err(|e| ProjectError::Verification(format!("{what} {}: {e}", path.display())))
}

impl CustomAssets {
    pub fn is_empty(&self) -> bool {
        !self.replaces_art() && self.retail_scenery.is_empty() && self.looks.is_empty() && self.ground_looks.is_empty() && self.design_uses.is_empty()
    }

    /// The retail textures the build needs in the project library.
    pub fn retail_textures(&self) -> Vec<(u8, u16)> {
        [&self.road_texture, &self.barrier_texture]
            .into_iter()
            .flatten()
            .chain(self.paint.iter().map(|(_, source)| source))
            .chain(self.route_paint.iter().map(|(_, _, source)| source))
            .chain(self.design_textures.iter().map(|(_, source)| source))
            .filter_map(|t| match t {
                TextureSource::Retail { stage, texture } => Some((*stage, *texture)),
                TextureSource::Png(_) => None,
            })
            .collect()
    }

    /// Whether the build draws its own textures or `.glb` scenery, which
    /// need the generated road models to carry them (retail scenery does not).
    pub fn replaces_art(&self) -> bool {
        self.road_texture.is_some() || self.barrier_texture.is_some() || !self.scenery.is_empty() || !self.paint.is_empty() || !self.route_paint.is_empty()
    }

    /// Read every file a layout names; relative paths resolve against
    /// `base` (the folder holding the layout file). Fails on a missing or
    /// oversized file and on the layout's own asset problems.
    pub fn from_layout(layout: &Layout, base: &Path) -> Result<Self, ProjectError> {
        let problems = layout.asset_problems();
        if !problems.is_empty() {
            return Err(ProjectError::Verification(problems.join("; ")));
        }
        let mut assets = Self {
            road_tile: layout.road_texture_tile,
            barrier_tile: layout.barrier_texture_tile,
            retail_scenery: layout.retail_scenery.clone(),
            looks: layout.looks.iter().filter(|l| !l.hidden).cloned().collect(),
            ground_looks: {
                let ground = layout.roads.iter().filter(|road| road.ground && !road.hidden).enumerate();
                ground.flat_map(|(k, road)| road.items.looks.iter().filter(|l| !l.hidden).map(move |l| (k, l.clone()))).collect()
            },
            designs: layout.designs.clone(),
            design_uses: layout.design_uses.iter().filter(|u| !u.hidden).cloned().collect(),
            ..Self::default()
        };
        let png = |texture: &Option<TextureRef>, what: &str| -> Result<Option<TextureSource>, ProjectError> {
            match texture {
                None => Ok(None),
                Some(TextureRef::Png(path)) => Ok(Some(TextureSource::Png(read_own(base, path, MAX_PNG_BYTES, what)?))),
                Some(TextureRef::Retail { stage, texture }) => Ok(Some(TextureSource::Retail { stage: *stage, texture: *texture })),
            }
        };
        assets.road_texture = png(&layout.road_texture, "road texture")?;
        assets.barrier_texture = png(&layout.barrier_texture, "barrier texture")?;
        for paint in layout.paint.iter().filter(|p| !p.hidden) {
            if let Some(source) = png(&Some(paint.texture.clone()), "painted area texture")? {
                assets.paint.push((paint.clone(), source));
            }
        }
        for used in &assets.design_uses {
            let own = assets.designs.iter().filter(|d| d.name == used.design).flat_map(|d| d.parts.iter().filter(|p| !p.hidden)).flat_map(|p| p.textures.iter().flatten());
            for texture in own {
                if !assets.design_textures.iter().any(|(known, _)| known == texture)
                    && let Some(source) = png(&Some(texture.clone()), "design texture")?
                {
                    assets.design_textures.push((texture.clone(), source));
                }
            }
        }
        // The track's branches are the shown ones sorted by their forks
        // (`Layout::track`).
        let mut shown: Vec<&gx_track::generate::Branch> = layout.branches.iter().filter(|b| !b.hidden).collect();
        shown.sort_by(|a, b| a.from.total_cmp(&b.from));
        for (k, branch) in shown.into_iter().enumerate() {
            for paint in branch.paint.iter().filter(|p| !p.hidden) {
                if let Some(source) = png(&Some(paint.texture.clone()), "painted area texture")? {
                    assets.route_paint.push((k, paint.clone(), source));
                }
            }
        }
        for item in &layout.scenery {
            let name = Path::new(item.model.trim()).file_name().map_or_else(|| "model.glb".to_owned(), |n| n.to_string_lossy().into_owned());
            assets.scenery.push(SceneryModel {
                name,
                glb: read_own(base, &item.model, glb::MAX_GLB_BYTES as u64, "scenery model")?,
                position: item.position,
                yaw_degrees: item.yaw,
                scale: item.scale,
            });
        }
        Ok(assets)
    }

    /// Use the PNG at `path` for the road (the CLI flag).
    pub fn set_road_texture_file(&mut self, path: &Path) -> Result<(), ProjectError> {
        self.road_texture = Some(TextureSource::Png(read_limited(path, MAX_PNG_BYTES, "road texture")?));
        Ok(())
    }

    /// Use the PNG at `path` for the barriers (the CLI flag).
    pub fn set_barrier_texture_file(&mut self, path: &Path) -> Result<(), ProjectError> {
        self.barrier_texture = Some(TextureSource::Png(read_limited(path, MAX_PNG_BYTES, "barrier texture")?));
        Ok(())
    }
}

/// A road texture ready for the generator: TPL index and tiling.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct RoadTexture {
    pub index: u16,
    pub across: f32,
    pub along: f32,
}

/// A barrier texture ready for the generator.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct BarrierTexture {
    pub index: u16,
    pub along: f32,
}

/// One placed scenery model ready for the generator: its texture's TPL index
/// and world-space strips of position, normal and uv.
#[derive(Debug, Clone, PartialEq)]
pub struct SceneryPart {
    pub texture: u16,
    pub strips: Vec<Vec<Vec<f32>>>,
}

/// [`CustomAssets`] after import: everything [`crate::LoopVisuals`] needs.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CustomVisuals {
    pub road_texture: Option<RoadTexture>,
    pub barrier_texture: Option<BarrierTexture>,
    pub scenery: Vec<SceneryPart>,
}

/// What the custom-asset step of a build did.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CustomReport {
    /// (stage TPL index, width, height) of each imported texture, road first.
    pub textures: Vec<(u16, u16, u16)>,
    pub scenery_models: usize,
    pub scenery_triangles: usize,
    pub gma_bytes: usize,
    pub tpl_bytes: usize,
}

impl ProjectFolder {
    pub(crate) fn asset_bytes(&self, name: &str) -> Result<Vec<u8>, ProjectError> {
        let asset = self
            .assets
            .iter()
            .find(|asset| asset.name == name)
            .ok_or_else(|| ProjectError::MissingProjectColiAsset(name.to_owned()))?;
        Ok(lz::decompress(&asset.bytes)?)
    }

    /// Fit, encode and import one PNG into an already-decompressed stage TPL buffer.
    fn import_png_into_tpl(
        tpl: &mut Vec<u8>,
        png: &[u8],
        what: &str,
        report: &mut CustomReport,
    ) -> Result<u16, ProjectError> {
        let fitted = texture::fit_power_of_two(
            &texture::decode_png(png).map_err(|e| ProjectError::Verification(format!("{what}: {e}")))?,
            MAX_TEXTURE_SIDE,
        )?;
        let chain = texture::encode_chain(&fitted)?;
        let (imported, index) = stage_tpl::import_cmpr(tpl, &chain)?;
        let index = u16::try_from(index)
            .map_err(|_| ProjectError::Verification("stage TPL texture index overflow".into()))?;
        *tpl = imported;
        report.textures.push((index, chain.width, chain.height));
        Ok(index)
    }

    /// The pixels of `source`, fitted as the build draws them.
    pub(crate) fn source_pixels(&self, source: &TextureSource, what: &str) -> Result<texture::RgbaImage, ProjectError> {
        match source {
            TextureSource::Png(png) => Ok(texture::fit_power_of_two(&texture::decode_png(png).map_err(|e| ProjectError::Verification(format!("{what}: {e}")))?, MAX_TEXTURE_SIDE)?),
            TextureSource::Retail { stage, texture } => stage_tpl::decode_rgba(&stage_tpl::File::parse(&self.library_texture(*stage, *texture)?)?, 0).ok_or_else(|| ProjectError::Verification(format!("{what}: its pixels cannot be read to be adjusted"))),
        }
    }

    fn import_adjusted_into_tpl(
        tpl: &mut Vec<u8>,
        mut image: texture::RgbaImage,
        adjust: &[&gx_track::layout::Adjust],
        report: &mut CustomReport,
    ) -> Result<u16, ProjectError> {
        for adjust in adjust {
            adjust.apply(&mut image.rgba);
        }
        if !texture::is_fitted(&image, 1024) {
            image = texture::fit_power_of_two(&image, 1024)?;
        }
        let chain = texture::encode_chain(&image)?;
        let (imported, index) = stage_tpl::import_cmpr(tpl, &chain)?;
        let index = u16::try_from(index)
            .map_err(|_| ProjectError::Verification("stage TPL texture index overflow".into()))?;
        *tpl = imported;
        report.textures.push((index, chain.width, chain.height));
        Ok(index)
    }

    fn import_texture_into_tpl(
        &self,
        tpl: &mut Vec<u8>,
        source: &TextureSource,
        what: &str,
        report: &mut CustomReport,
    ) -> Result<u16, ProjectError> {
        match source {
            TextureSource::Png(png) => Self::import_png_into_tpl(tpl, png, what, report),
            TextureSource::Retail { stage, texture } => {
                let library = self.library_texture(*stage, *texture)?;
                let (imported, map) = stage_tpl::import_textures(tpl, &library, &[0])?;
                let index = map
                    .first()
                    .copied()
                    .ok_or_else(|| ProjectError::Verification(format!("{what}: nothing imported")))?;
                let file = stage_tpl::File::parse(&library)?;
                let d = file
                    .descriptors()
                    .first()
                    .ok_or_else(|| ProjectError::Verification(format!("{what}: empty library texture")))?
                    .clone();
                *tpl = imported;
                let index = u16::try_from(index)
                    .map_err(|_| ProjectError::Verification("stage TPL texture index overflow".into()))?;
                report.textures.push((index, d.width, d.height));
                Ok(index)
            }
        }
    }

    fn import_painted_into_tpl(
        &self,
        tpl: &mut Vec<u8>,
        source: &TextureSource,
        adjust: Option<&gx_track::layout::Adjust>,
        what: &str,
        report: &mut CustomReport,
    ) -> Result<u16, ProjectError> {
        match gx_track::layout::Adjust::some(adjust) {
            Some(adjust) => {
                let image = self.source_pixels(source, what)?;
                Self::import_adjusted_into_tpl(tpl, image, &[adjust], report)
            }
            None => self.import_texture_into_tpl(tpl, source, what, report),
        }
    }

    pub(crate) fn import_texture(&mut self, source: &TextureSource, what: &str, report: &mut CustomReport) -> Result<u16, ProjectError> {
        let name = format!("stage/st{:02}.tpl.lz", self.target_slot.get());
        let mut tpl = self.asset_bytes(&name)?;
        let index = self.import_texture_into_tpl(&mut tpl, source, what, report)?;
        if let Some(asset) = self.assets.iter_mut().find(|asset| asset.name == name) {
            asset.bytes = lz::compress(&tpl);
        }
        Ok(index)
    }

    /// Replace the project's custom asset sources (textures, scenery) with
    /// those of `assets`; other `custom/` files (the refit lens, the retail
    /// stage copy) stay.
    fn store_custom_sources(&mut self, assets: &CustomAssets) {
        self.assets.retain(|asset| {
            let Some(rest) = asset.name.strip_prefix(CUSTOM_PREFIX) else { return true };
            !(rest == "road_texture.png" || rest == "barrier_texture.png" || rest.starts_with("scenery/"))
        });
        let mut add = |name: String, bytes: &[u8]| self.assets.push(OpaqueAsset { name, bytes: bytes.to_vec() });
        if let Some(TextureSource::Png(png)) = &assets.road_texture {
            add(format!("{CUSTOM_PREFIX}road_texture.png"), png);
        }
        if let Some(TextureSource::Png(png)) = &assets.barrier_texture {
            add(format!("{CUSTOM_PREFIX}barrier_texture.png"), png);
        }
        for (i, item) in assets.scenery.iter().enumerate() {
            let safe: String = item.name.chars().map(|c| if c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_' { c } else { '_' }).collect();
            add(format!("{CUSTOM_PREFIX}scenery/{:02}-{safe}", i + 1), &item.glb);
        }
    }

    /// Store the sources and import their textures and geometry. The road
    /// width is the default texture tile. Errors name the asset at fault.
    pub(crate) fn import_custom(
        &mut self,
        track: &GeneratedTrack,
        assets: &CustomAssets,
    ) -> Result<(CustomVisuals, CustomReport), ProjectError> {
        self.store_custom_sources(assets);
        let (mut visuals, mut report) = (CustomVisuals::default(), CustomReport::default());
        let tpl_name = format!("stage/st{:02}.tpl.lz", self.target_slot.get());
        let needs_tpl = assets.road_texture.is_some()
            || assets.barrier_texture.is_some()
            || !assets.scenery.is_empty()
            || !assets.paint.is_empty()
            || !assets.route_paint.is_empty();
        let mut tpl = if needs_tpl { Some(self.asset_bytes(&tpl_name)?) } else { None };
        let width = track.road_samples().first().map_or(96.0, |s| 2.0 * s.half_width).max(1.0);
        if let Some(source) = &assets.road_texture {
            let index = self.import_texture_into_tpl(tpl.as_mut().expect("tpl"), source, "road texture", &mut report)?;
            let [across, along] = assets.road_tile.unwrap_or([width, width]);
            visuals.road_texture = Some(RoadTexture { index, across, along });
        }
        if let Some(source) = &assets.barrier_texture {
            let index = self.import_texture_into_tpl(tpl.as_mut().expect("tpl"), source, "barrier texture", &mut report)?;
            visuals.barrier_texture = Some(BarrierTexture { index, along: assets.barrier_tile.unwrap_or(gx_track::layout::DEFAULT_BARRIER_TILE) });
        }
        for item in &assets.scenery {
            let mesh = glb::parse_glb(&item.glb).map_err(|e| ProjectError::Verification(format!("scenery {}: {e}", item.name)))?;
            let index = Self::import_png_into_tpl(tpl.as_mut().expect("tpl"), &mesh.texture_png, &format!("scenery {} texture", item.name), &mut report)?;
            let strips = mesh
                .placed_strips(item.position, item.yaw_degrees, item.scale)
                .map_err(|e| ProjectError::Verification(format!("scenery {}: {e}", item.name)))?;
            report.scenery_triangles += mesh.triangles.len();
            visuals.scenery.push(SceneryPart { texture: index, strips });
        }
        // Painted areas: the road's material with another texture over part
        // of the road, as a retail road model's extra submeshes are; drawn
        // through the same carrier as scenery.
        for (n, (paint, source)) in assets.paint.iter().enumerate() {
            let index = self.import_painted_into_tpl(tpl.as_mut().expect("tpl"), source, paint.adjust.as_ref(), &format!("painted area {} texture", n + 1), &mut report)?;
            let strips = track.paint_strips(paint, gx_track::layout::PAINT_LIFT);
            if strips.is_empty() {
                return Err(ProjectError::Verification(format!("painted area {}: it does not lie on the lap road", n + 1)));
            }
            visuals.scenery.push(SceneryPart { texture: index, strips });
        }
        for (n, (route, paint, source)) in assets.route_paint.iter().enumerate() {
            let index = self.import_painted_into_tpl(tpl.as_mut().expect("tpl"), source, paint.adjust.as_ref(), &format!("branch painted area {} texture", n + 1), &mut report)?;
            let strips = track.route_paint_strips(*route, paint, gx_track::layout::PAINT_LIFT);
            if strips.is_empty() {
                return Err(ProjectError::Verification(format!("painted area {} of a branch's road does not lie on that road", n + 1)));
            }
            visuals.scenery.push(SceneryPart { texture: index, strips });
        }
        if let Some(tpl) = tpl
            && let Some(asset) = self.assets.iter_mut().find(|asset| asset.name == tpl_name)
        {
            asset.bytes = lz::compress(&tpl);
        }
        report.scenery_models = assets.scenery.len();
        Ok((visuals, report))
    }

    /// Refuse a stage whose decompressed COLI, GMA or TPL exceeds what any
    /// retail course ships (`gx_track::budget::RETAIL_LIMITS`; the loader's
    /// heap capacity is not proven, so the retail maximum is the bound).
    /// The message says what to shrink. `patch_iso` re-checks, and also
    /// bounds each compressed file by its slot.
    pub fn check_stage_budget(&self) -> Result<(usize, usize), ProjectError> {
        self.stage_budget_sizes(true)
    }

    /// Measure stage GMA/TPL sizes, optionally enforcing [`gx_track::budget::RETAIL_LIMITS`].
    pub(crate) fn stage_budget_sizes(&self, enforce: bool) -> Result<(usize, usize), ProjectError> {
        let slot = self.target_slot.get();
        let (gma, tpl) = (
            self.asset_bytes(&format!("stage/st{slot:02}.gma.lz"))?.len(),
            self.asset_bytes(&format!("stage/st{slot:02}.tpl.lz"))?.len(),
        );
        if enforce {
            let footprint = gx_track::budget::StageFootprint::measure(self.coli.bytes(), &lz::compress(self.coli.bytes()), gma, tpl)?;
            footprint.check(&gx_track::budget::RETAIL_LIMITS).map_err(|e| {
                ProjectError::Verification(format!(
                    "the custom assets do not fit the stage budget: {e}; use smaller textures or simpler scenery"
                ))
            })?;
        }
        Ok((gma, tpl))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_layout_reads_files_of_its_own_folder_only() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.png"), b"1234").unwrap();
        assert_eq!(read_own(dir.path(), " a.png ", 4, "x").unwrap(), b"1234");
        assert!(read_own(dir.path(), "a.png", 3, "x").is_err(), "too large");
        for bad in ["", "/etc/hosts", "//host/share/a.png", r"\\host\share\a.png", r"\a.png", r"C:\a.png", "C:a.png", "../a.png", r"b\..\..\a.png", "~/a.png"] {
            assert_eq!(own_file(dir.path(), bad), None, "{bad}");
        }
        #[cfg(unix)]
        {
            let other = tempfile::tempdir().unwrap();
            std::fs::write(other.path().join("b.png"), b"1").unwrap();
            std::os::unix::fs::symlink(other.path(), dir.path().join("art")).unwrap();
            std::os::unix::fs::symlink(other.path().join("b.png"), dir.path().join("b.png")).unwrap();
            assert!(read_own(dir.path(), "b.png", 4, "x").unwrap_err().to_string().contains("is a link"));
            assert!(read_own(dir.path(), "art/b.png", 4, "x").unwrap_err().to_string().contains("is a link"));
            // A name with a backslash is opened as the same path that was checked.
            std::os::unix::fs::symlink(other.path().join("b.png"), dir.path().join(r"x\b.png")).unwrap();
            assert!(read_own(dir.path(), r"x\b.png", 4, "x").is_err());
            assert!(no_links(dir.path(), &dir.path().join(r"x\b.png")).is_err());
        }
    }
}
