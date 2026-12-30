//! Reading for the library, all of it on worker threads: folders, models,
//! textures, stages. [`AssetLibrary::poll`] takes what has arrived.

use super::*;
use crate::objects::glb_preview;
use crate::places::{list_dir, set_places};
use std::path::Path;

/// Most search matches listed at once.
pub(super) const MAX_MATCHES: usize = 300;
/// Largest thumbnail side, pixels.
const THUMB: usize = 64;
/// Largest side of a PNG in the preview, pixels.
const PICTURE: usize = 1024;
/// Largest retail texture tile side, pixels.
const TILE: usize = 128;

pub(super) enum Loaded {
    Stage(u8, Result<Arc<(StageFiles, Vec<CatalogModel>)>, String>),
    Mesh(Asset, Result<(Mesh, Option<Arc<Vec<GameMesh>>>), String>),
    Dir(PathBuf, Listing),
    /// A thumbnail shrunk on the worker: size and RGBA.
    Thumb(ThumbKey, Result<([usize; 2], Vec<u8>), String>),
    /// A PNG for the preview: its own size, then the size and RGBA kept.
    Png(PathBuf, Result<([u32; 2], [usize; 2], Vec<u8>), String>),
    Textures(u8, Result<Vec<DecodedTile>, String>),
    /// One stage's model names for search (its files are not kept).
    Names(u8, Result<Vec<CatalogModel>, String>),
    /// The system folder picker closed (`None`: cancelled).
    Picked(Option<PathBuf>),
    /// Primary road & barrier texture swatch extracted for a retail stage.
    RoadSwatch {
        stage: u8,
        road: Option<(u16, [usize; 2], Vec<u8>)>,
        barrier: Option<(u16, [usize; 2], Vec<u8>)>,
    },
    /// Venue background archive (`bg/<stem>.gma.lz`) files & model list (including creatures).
    BgArchive(String, Result<(Arc<StageFiles>, Vec<(String, bool)>), String>),
}

/// A decoded retail texture tile before it becomes a GPU texture.
pub(super) struct DecodedTile {
    index: u16,
    width: u16,
    height: u16,
    format: u32,
    size: [usize; 2],
    rgba: Vec<u8>,
    purpose: &'static str,
    used_by: String,
}

/// Downscale `image` (nearest) so its longer side is at most `side`.
fn shrink(image: &gx_formats::texture::RgbaImage, side: usize) -> ([usize; 2], Vec<u8>) {
    let (w, h) = (image.width as usize, image.height as usize);
    let step = w.max(h).div_ceil(side).max(1);
    let (tw, th) = (w.div_ceil(step).max(1), h.div_ceil(step).max(1));
    let mut out = Vec::with_capacity(tw * th * 4);
    for y in 0..th {
        for x in 0..tw {
            let at = ((y * step).min(h.saturating_sub(1)) * w + (x * step).min(w.saturating_sub(1))) * 4;
            out.extend_from_slice(image.rgba.get(at..at + 4).unwrap_or(&[0, 0, 0, 0]));
        }
    }
    ([tw, th], out)
}

fn read_png(file: &Path) -> Result<gx_formats::texture::RgbaImage, String> {
    let size = std::fs::metadata(file).map_err(|e| e.to_string())?.len();
    if size > crate::places::MAX_PNG_BYTES {
        return Err("too large to preview".into());
    }
    let bytes = std::fs::read(file).map_err(|e| e.to_string())?;
    gx_formats::texture::decode_png(&bytes).map_err(|e| e.to_string())
}

impl AssetLibrary {
    /// Forget folder listings and `.glb` meshes (the "↻" button).
    pub fn refresh(&mut self) {
        self.dirs.clear();
        self.thumbs.clear();
        self.pngs.clear();
        self.meshes.retain(|a, _| !matches!(a, Asset::Glb(_)));
        self.textured_meshes.retain(|a, _| !matches!(a, Asset::Glb(_)));
        self.mesh_errors.retain(|a, _| !matches!(a, Asset::Glb(_)));
    }

    /// The listing of `dir`, reading it on a worker the first time.
    pub fn dir(&mut self, dir: &Path) -> Option<&Listing> {
        if !self.dirs.contains_key(dir) && !self.dir_loading.contains(dir) {
            self.dir_loading.insert(dir.to_path_buf());
            let (tx, dir) = (self.tx.clone(), dir.to_path_buf());
            std::thread::spawn(move || {
                let listing = list_dir(&dir);
                let _ = tx.send(Loaded::Dir(dir, listing));
            });
        }
        self.dirs.get(dir)
    }

    #[cfg(test)]
    pub fn dir_error(&self, dir: &Path) -> Option<&str> {
        match self.dirs.get(dir) {
            Some(Err(error)) => Some(error),
            _ => None,
        }
    }

    /// Start reading stage `stage`'s catalog (once).
    pub fn open_stage(&mut self, stage: u8) {
        if self.stages.contains_key(&stage) || self.stage_loading.contains(&stage) || self.stage_errors.contains_key(&stage) {
            return;
        }
        self.stage_loading.insert(stage);
        let (tx, iso) = (self.tx.clone(), self.iso.clone());
        std::thread::spawn(move || {
            let result = StageFiles::read(&iso, stage).and_then(|f| f.catalog().map(|c| Arc::new((f, c)))).map_err(|e| e.to_string());
            let _ = tx.send(Loaded::Stage(stage, result));
        });
    }

    /// Start decoding stage `stage`'s texture tiles (once).
    pub fn open_textures(&mut self, stage: u8) {
        if self.textures.contains_key(&stage)
            || self.textures_loading.contains(&stage)
            || self.pending_tex_uploads.iter().any(|(s, _, _)| *s == stage)
            || !self.iso.is_file()
        {
            return;
        }
        self.textures_loading.insert(stage);
        let (tx, iso) = (self.tx.clone(), self.iso.clone());
        std::thread::spawn(move || {
            let result = StageFiles::read(&iso, stage).map_err(|e| e.to_string()).and_then(|files| {
                let tpl = gx_formats::stage_tpl::File::parse(&files.tpl).map_err(|e| e.to_string())?;
                // Map each TPL index to the first stage GMA model that uses it so users see clear names & purposes.
                let mut owners: HashMap<u16, String> = HashMap::new();
                if let Ok(models) = gx_formats::gma::named_models(&files.gma) {
                    for (name, start, end) in models {
                        if let Ok(texs) = gx_formats::gcmf::submesh_base_textures(&files.gma[start..end]) {
                            for idx in texs.into_iter().flatten() {
                                owners.entry(idx).or_insert_with(|| name.clone());
                            }
                        }
                    }
                }
                let mut tiles = Vec::new();
                for (index, d) in tpl.descriptors().iter().enumerate() {
                    let Some(image) = gx_formats::stage_tpl::decode_rgba(&tpl, index) else { continue };
                    let Ok(index) = u16::try_from(index) else { break };
                    let (size, rgba) = shrink(&image, TILE);
                    let used_by = owners.get(&index).cloned().unwrap_or_default();
                    let purpose = if used_by.is_empty() { "Stage Texture" } else { texture_purpose_from_model(&used_by) };
                    tiles.push(DecodedTile { index, width: d.width, height: d.height, format: d.format, size, rgba, purpose, used_by });
                }
                Ok(tiles)
            });
            let _ = tx.send(Loaded::Textures(stage, result));
        });
    }

    /// Stage `stage`'s texture tiles, once decoded.
    #[cfg(test)]
    pub fn textures(&self, stage: u8) -> Option<&Result<Arc<Vec<TextureTile>>, String>> {
        self.textures.get(&stage)
    }

    /// The tile of retail texture `index` of `stage`, decoding the stage's
    /// textures if needed.
    pub fn retail_thumb(&mut self, stage: u8, index: u16) -> Option<egui::TextureHandle> {
        self.open_textures(stage);
        self.textures.get(&stage)?.as_ref().ok()?.iter().find(|t| t.index == index).map(|t| t.handle.clone())
    }

    /// Read every retail stage's model names on one worker (once), for
    /// search across stages.
    pub fn sweep_names(&mut self) {
        if self.names_started || !self.iso.is_file() {
            return;
        }
        self.names_started = true;
        self.names_pending = gx_track::RETAIL_COURSE_SLOTS.len();
        let (tx, iso) = (self.tx.clone(), self.iso.clone());
        std::thread::spawn(move || {
            for &stage in gx_track::RETAIL_COURSE_SLOTS {
                let names = StageFiles::read(&iso, stage).and_then(|files| files.catalog()).map_err(|e| e.to_string());
                if tx.send(Loaded::Names(stage, names)).is_err() {
                    break;
                }
            }
        });
    }

    /// Whether the name sweep has finished.
    pub fn names_complete(&self) -> bool {
        self.names_started && self.names_pending == 0
    }

    /// Retail models whose names match chip `category` and contain `text`
    /// (case ignored), in stage order; at most [`MAX_MATCHES`].
    #[cfg(test)]
    pub fn matches(&self, category: Option<usize>, text: &str) -> Vec<(u8, CatalogModel)> {
        self.matches_filtered(category, text, |_| true)
    }

    /// Like [`Self::matches`], applying `pred` BEFORE the [`MAX_MATCHES`] cap
    /// so trait filters (`Moving`, `Paired`, `Coli`) scan all 37 stages.
    pub(super) fn matches_filtered(&self, category: Option<usize>, text: &str, pred: impl Fn(&CatalogModel) -> bool) -> Vec<(u8, CatalogModel)> {
        let needle = text.trim().to_ascii_uppercase();
        let presets = crate::presets::all();
        let chip = category.and_then(|k| presets.categories.get(k));
        // What is called so first, then what only is of that kind or from there.
        let mut out: [Vec<(u8, CatalogModel)>; 2] = Default::default();
        'stages: for &stage in gx_track::RETAIL_COURSE_SLOTS {
            for m in self.names.get(&stage).into_iter().flatten() {
                if !chip.is_none_or(|c| c.matches(&m.name)) || !pred(m) {
                    continue;
                }
                let Some(rank) = Dragged::Model(Asset::Retail { stage, model: m.name.clone() }).rank(&needle) else { continue };
                out[usize::from(rank)].push((stage, m.clone()));
                if out[0].len() >= MAX_MATCHES {
                    break 'stages;
                }
            }
        }
        let [mut found, more] = out;
        found.extend(more);
        found.truncate(MAX_MATCHES);
        found
    }

    /// The system folder picker's answer: a folder becomes a place (once).
    pub fn folder_picked(&mut self, ctx: &egui::Context, folder: Option<PathBuf>) {
        self.picking = false;
        let Some(path) = folder.and_then(|f| crate::places::normalize_place(&f.to_string_lossy())) else { return };
        let mut list = places(ctx);
        if !list.contains(&path) {
            list.push(path);
            set_places(ctx, &list);
        }
    }

    /// Open the system folder picker (the XDG portal) on a worker.
    pub(super) fn pick_folder(&mut self) {
        if self.picking {
            return;
        }
        self.picking = true;
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let folder = rfd::FileDialog::new().set_title("Add a folder to Places").pick_folder();
            let _ = tx.send(Loaded::Picked(folder));
        });
    }

    /// Stage `stage`'s files and models, once read.
    pub(super) fn stage_files(&self, stage: u8) -> Option<Arc<(StageFiles, Vec<CatalogModel>)>> {
        self.stages.get(&stage).cloned()
    }

    #[cfg(test)]
    pub fn catalog(&self, stage: u8) -> Option<&[CatalogModel]> {
        self.stages.get(&stage).map(|s| s.1.as_slice())
    }

    pub fn failed(&self, asset: &Asset) -> Option<&str> {
        match asset {
            Asset::Retail { stage, .. } if self.stage_errors.contains_key(stage) => self.stage_errors.get(stage).map(String::as_str),
            _ => self.mesh_errors.get(asset).map(String::as_str),
        }
    }

    /// The file of a model or a picture: one of the track's own, or one in
    /// the person's places (a track that names such a path itself gets
    /// nothing else).
    pub(super) fn own_file(&self, path: &Path) -> Result<PathBuf, String> {
        let up = path.components().any(|c| c == std::path::Component::ParentDir);
        if path.is_absolute() && !up {
            if path.starts_with(&self.root) {
                gx_project::no_links(&self.root, path)?;
                return Ok(path.to_path_buf());
            }
            if self.places.iter().any(|place| path.starts_with(place)) {
                return Ok(path.to_path_buf());
            }
        }
        gx_project::find_own(&self.root, &path.to_string_lossy())
    }

    /// The PNG at `path` for the preview, read and decoded on a worker the
    /// first time.
    pub(super) fn png(&mut self, path: &Path) -> Option<Result<PngPicture, String>> {
        if !self.pngs.contains_key(path) && !self.png_loading.contains(path) {
            match self.own_file(path) {
                Err(error) => {
                    self.pngs.insert(path.to_path_buf(), Err(error));
                }
                Ok(file) => {
                    self.png_loading.insert(path.to_path_buf());
                    let (tx, path) = (self.tx.clone(), path.to_path_buf());
                    std::thread::spawn(move || {
                        let picture = read_png(&file).map(|image| {
                            let own = [image.width, image.height];
                            let (size, rgba) = shrink(&image, PICTURE);
                            (own, size, rgba)
                        });
                        let _ = tx.send(Loaded::Png(path, picture));
                    });
                }
            }
        }
        self.pngs.get(path).cloned()
    }

    /// The preview mesh of `asset`, loading it if needed.
    pub fn mesh(&mut self, asset: &Asset) -> Option<Mesh> {
        if let Some(mesh) = self.meshes.get(asset) {
            return Some(mesh.clone());
        }
        if self.mesh_loading.contains(asset) || self.failed(asset).is_some() {
            return None;
        }
        match asset {
            Asset::Retail { stage: 0, model } => {
                let (stem, name) = model.split_once('/')?;
                let Some(Ok((files, _))) = self.bg_archives.get(stem).cloned() else {
                    self.open_bg_archive(stem);
                    return None;
                };
                self.mesh_loading.insert(asset.clone());
                let (tx, asset, name) = (self.tx.clone(), asset.clone(), name.to_string());
                std::thread::spawn(move || {
                    let result = files
                        .preview(&name)
                        .map(|m| {
                            let tex = StageModels::new(&files).placed(&name).ok().map(Arc::new);
                            (Arc::new(m), tex)
                        })
                        .map_err(|e| e.to_string());
                    let _ = tx.send(Loaded::Mesh(asset, result));
                });
            }
            Asset::Retail { stage, model } => {
                let Some(files) = self.stages.get(stage).cloned() else {
                    self.open_stage(*stage);
                    return None;
                };
                self.mesh_loading.insert(asset.clone());
                let (tx, asset, model) = (self.tx.clone(), asset.clone(), model.clone());
                std::thread::spawn(move || {
                    let result = files.0.preview(&model).map(|m| {
                        let tex = StageModels::new(&files.0).placed(&model).ok().map(Arc::new);
                        (Arc::new(m), tex)
                    }).map_err(|e| e.to_string());
                    let _ = tx.send(Loaded::Mesh(asset, result));
                });
            }
            Asset::Glb(path) => {
                let file = match self.own_file(Path::new(path)) {
                    Ok(file) => file,
                    Err(error) => {
                        self.mesh_errors.insert(asset.clone(), error);
                        return None;
                    }
                };
                self.mesh_loading.insert(asset.clone());
                let (tx, asset) = (self.tx.clone(), asset.clone());
                std::thread::spawn(move || {
                    let result = std::fs::metadata(&file)
                        .map_err(|e| e.to_string())
                        .and_then(|m| if m.len() as usize > gx_formats::glb::MAX_GLB_BYTES { Err(format!("larger than {} bytes", gx_formats::glb::MAX_GLB_BYTES)) } else { Ok(()) })
                        .and_then(|()| std::fs::read(&file).map_err(|e| e.to_string()))
                        .and_then(|bytes| {
                            let flat = glb_preview(&bytes)?;
                            let tex = crate::objects::glb_drawn(&bytes).ok().map(|mesh| Arc::new(vec![mesh]));
                            Ok((Arc::new(flat), tex))
                        });
                    let _ = tx.send(Loaded::Mesh(asset, result));
                });
            }
        }
        None
    }

    /// A PNG's thumbnail, queued for the one thumbnail worker the first
    /// time (decoded and shrunk there).
    pub fn thumb(&mut self, entry: &Entry) -> Option<&Result<egui::TextureHandle, String>> {
        let key = (entry.path.clone(), entry.modified);
        if entry.path.starts_with(&self.root)
            && let Err(error) = gx_project::no_links(&self.root, &entry.path)
        {
            return Some(self.thumbs.entry(key).or_insert(Err(error)));
        }
        if !self.thumbs.contains_key(&key) && !self.thumb_loading.contains(&key) {
            if self.thumb_queue.is_none() {
                let (queue, jobs) = channel::<ThumbKey>();
                let tx = self.tx.clone();
                self.thumb_workers += 1;
                std::thread::spawn(move || {
                    while let Ok(key) = jobs.recv() {
                        let image = read_png(&key.0).map(|image| shrink(&image, THUMB));
                        if tx.send(Loaded::Thumb(key, image)).is_err() {
                            break;
                        }
                    }
                });
                self.thumb_queue = Some(queue);
            }
            if self.thumb_queue.as_ref().is_some_and(|q| q.send(key.clone()).is_ok()) {
                self.thumb_loading.insert(key.clone());
            }
        }
        self.thumbs.get(&key)
    }

    /// Thumbnail worker threads started (one at most).
    #[cfg(test)]
    pub fn thumb_workers(&self) -> usize {
        self.thumb_workers
    }

    pub fn poll(&mut self, ctx: &egui::Context) {
        self.places = places(ctx);
        let mut processed = 0usize;
        let mut more_pending = false;
        while let Ok(loaded) = self.rx.try_recv() {
            processed += 1;
            match loaded {
                Loaded::Stage(stage, Ok(files)) => {
                    self.stage_loading.remove(&stage);
                    self.stages.insert(stage, files);
                }
                Loaded::Stage(stage, Err(error)) => {
                    self.stage_loading.remove(&stage);
                    self.stage_errors.insert(stage, error);
                }
                Loaded::Mesh(asset, result) => {
                    self.mesh_loading.remove(&asset);
                    match result {
                        Ok((mesh, tex)) => {
                            self.meshes.insert(asset.clone(), mesh);
                            if let Some(tex) = tex {
                                self.textured_meshes.insert(asset, tex);
                            }
                        }
                        Err(error) => {
                            self.mesh_errors.insert(asset, error);
                        }
                    }
                }
                Loaded::Dir(dir, listing) => {
                    self.dir_loading.remove(&dir);
                    self.dirs.insert(dir, listing);
                }
                Loaded::Thumb(key, image) => {
                    self.thumb_loading.remove(&key);
                    let handle = image.map(|(size, rgba)| ctx.load_texture(key.0.display().to_string(), egui::ColorImage::from_rgba_unmultiplied(size, &rgba), egui::TextureOptions::NEAREST));
                    // An older version of the same file is dropped.
                    self.thumbs.retain(|old, _| old.0 != key.0);
                    self.thumbs.insert(key, handle);
                }
                Loaded::Png(path, picture) => {
                    self.png_loading.remove(&path);
                    let picture = picture.map(|(own, size, rgba)| PngPicture {
                        size: own,
                        handle: ctx.load_texture(path.display().to_string(), egui::ColorImage::from_rgba_unmultiplied(size, &rgba), egui::TextureOptions::LINEAR),
                        rgba_size: size.map(|side| side as u32),
                        rgba: Arc::new(rgba),
                    });
                    self.pngs.insert(path, picture);
                }
                Loaded::Textures(stage, result) => {
                    self.textures_loading.remove(&stage);
                    match result {
                        Ok(tiles) => {
                            let cap = tiles.len();
                            self.pending_tex_uploads.push_back((stage, Vec::with_capacity(cap), tiles));
                        }
                        Err(e) => {
                            self.textures.insert(stage, Err(e));
                        }
                    }
                }
                Loaded::Names(stage, names) => {
                    self.names_pending = self.names_pending.saturating_sub(1);
                    self.names.insert(stage, names.unwrap_or_default());
                }
                Loaded::Picked(folder) => self.folder_picked(ctx, folder),
                Loaded::RoadSwatch { stage, road, barrier } => {
                    self.swatches_pending = self.swatches_pending.saturating_sub(1);
                    let upload = |kind: &str, swatch: Option<(u16, [usize; 2], Vec<u8>)>| {
                        swatch.map(|(index, size, rgba)| {
                            let image = egui::ColorImage::from_rgba_unmultiplied(size, &rgba);
                            (index, ctx.load_texture(format!("swatch-{kind}-{stage:02}-{index}"), image, egui::TextureOptions::LINEAR))
                        })
                    };
                    let (road, barrier) = (upload("road", road), upload("rail", barrier));
                    self.road_swatches.insert(stage, RoadSwatch { road, barrier });
                }
                Loaded::BgArchive(stem, res) => {
                    self.bg_loading.remove(&stem);
                    self.bg_archives.insert(stem, res);
                }
            }
            ctx.request_repaint();
            if processed >= 8 {
                more_pending = true;
                break;
            }
        }
        // Upload at most 8 decoded stage textures per frame so large stages never stall the UI thread.
        let mut uploaded = 0usize;
        while uploaded < 8 {
            let Some((stage, mut ready, mut remaining)) = self.pending_tex_uploads.pop_front() else {
                break;
            };
            let take = (8 - uploaded).min(remaining.len());
            for t in remaining.drain(..take) {
                let handle = ctx.load_texture(
                    format!("st{stage:02}-tex{}", t.index),
                    egui::ColorImage::from_rgba_unmultiplied(t.size, &t.rgba),
                    egui::TextureOptions::NEAREST,
                );
                let rgba_size = [t.size[0] as u32, t.size[1] as u32];
                ready.push(TextureTile {
                    index: t.index,
                    width: t.width,
                    height: t.height,
                    format: t.format,
                    handle,
                    rgba: Arc::new(t.rgba),
                    rgba_size,
                    purpose: t.purpose,
                    used_by: t.used_by,
                });
                uploaded += 1;
            }
            if remaining.is_empty() {
                self.textures.insert(stage, Ok(Arc::new(ready)));
            } else {
                self.pending_tex_uploads.push_front((stage, ready, remaining));
            }
        }
        let uploading = !self.pending_tex_uploads.is_empty();
        if more_pending || uploading || !self.stage_loading.is_empty() || !self.mesh_loading.is_empty() || !self.dir_loading.is_empty() || !self.thumb_loading.is_empty() || !self.png_loading.is_empty() || !self.textures_loading.is_empty() || !self.bg_loading.is_empty() || self.names_pending > 0 || self.swatches_pending > 0 || self.picking {
            ctx.request_repaint_after(std::time::Duration::from_millis(if more_pending || uploading { 16 } else { 50 }));
        }
    }

    pub(super) fn open_bg_archive(&mut self, stem: &str) {
        if self.bg_archives.contains_key(stem) || self.bg_loading.contains(stem) || !self.iso.is_file() {
            return;
        }
        self.bg_loading.insert(stem.to_string());
        let (tx, iso, stem_owned) = (self.tx.clone(), self.iso.clone(), stem.to_string());
        std::thread::spawn(move || {
            let res = StageFiles::read_bg_archive(&iso, &stem_owned)
                .and_then(|f| {
                    let names = f.bg_model_names()?;
                    Ok((Arc::new(f), names))
                })
                .map_err(|e| e.to_string());
            let _ = tx.send(Loaded::BgArchive(stem_owned, res));
        });
    }

    /// Start background extraction of primary road & barrier swatches across all 37 retail stages.
    pub(super) fn start_road_swatches(&mut self) {
        if self.swatches_started {
            return;
        }
        self.swatches_started = true;
        let slots: Vec<u8> = gx_track::RETAIL_COURSE_SLOTS.to_vec();
        self.swatches_pending = slots.len();
        let iso = self.iso.clone();
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let Ok(disc) = gx_formats::disc::Disc::open(&iso) else {
                for stage in slots {
                    let _ = tx.send(Loaded::RoadSwatch { stage, road: None, barrier: None });
                }
                return;
            };
            for stage in slots {
                let mut road_swatch = None;
                let mut barrier_swatch = None;
                if let Ok(gma_lz) = disc.read_raw(format!("stage/st{stage:02}.gma.lz").as_bytes())
                    && let Ok(tpl_lz) = disc.read_raw(format!("stage/st{stage:02}.tpl.lz").as_bytes())
                    && let Ok(gma_bytes) = gx_formats::lz::decompress(&gma_lz)
                    && let Ok(tpl_bytes) = gx_formats::lz::decompress(&tpl_lz)
                    && let Ok(tpl) = gx_formats::stage_tpl::File::parse(&tpl_bytes)
                    && let Ok(models) = gx_formats::gma::named_models(&gma_bytes)
                {
                    let find_tex = |needles: &[&str]| -> Option<(u16, [usize; 2], Vec<u8>)> {
                        for (name, start, end) in &models {
                            let upper = name.to_ascii_uppercase();
                            if !needles.iter().any(|n| upper.contains(n)) {
                                continue;
                            }
                            for sub in 0..4 {
                                if let Ok(mat) = gx_formats::gcmf::SourceMaterial::from_model(&gma_bytes[*start..*end], sub)
                                    && let Some(&idx) = mat.textures().first()
                                        && let Some(img) = gx_formats::stage_tpl::decode_rgba(&tpl, usize::from(idx))
                                    {
                                        let (sz, rgba) = shrink(&img, 96);
                                        return Some((idx, sz, rgba));
                                    }
                            }
                        }
                        None
                    };
                    road_swatch = find_tex(&["ROAD", "COURSE", "FLOOR"]);
                    barrier_swatch = find_tex(&["GUARD", "RAIL", "WALL", "FENCE"]);
                }
                let _ = tx.send(Loaded::RoadSwatch { stage, road: road_swatch, barrier: barrier_swatch });
            }
        });
    }
}
