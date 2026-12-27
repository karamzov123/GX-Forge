//! The Track tab's asset library: Places (the track folder and the user's
//! own folders, listed lazily, `.glb` models and `.png` textures) and every
//! retail stage's placeable models (read from the Source ISO on workers),
//! with a preview; rows are dragged into the 3D view (left: place, right:
//! replace the selection; textures go onto the road or barriers).

use crate::asset_browser::{placed_tris, stage_label};
use crate::camera::Camera;
use crate::objects::{Asset, glb_preview};
use crate::places::{Entry, EntryKind, list_dir, places, set_places};
use eframe::egui;
use gx_project::scenery::{CatalogModel, PreviewTriangle, StageFiles};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};

type Mesh = Arc<Vec<PreviewTriangle>>;
type Listing = Result<(Vec<Entry>, usize), String>;
/// A thumbnail's source image: path and modified time (seconds).
type ThumbKey = (PathBuf, u64);

enum Loaded {
    Stage(u8, Result<Arc<(StageFiles, Vec<CatalogModel>)>, String>),
    Mesh(Asset, Result<(Mesh, Option<Arc<Vec<gx_project::scenery::TexturedSubmesh>>>), String>),
    Dir(PathBuf, Listing),
    /// A thumbnail shrunk on the worker: size and RGBA.
    Thumb(ThumbKey, Result<([usize; 2], Vec<u8>), String>),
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

/// Extracted primary road & barrier swatch for one retail stage.
#[derive(Clone)]
struct RoadSwatch {
    road: Option<(u16, egui::TextureHandle)>,
    barrier: Option<(u16, egui::TextureHandle)>,
}

const FAV_MODELS_PREF: crate::settings::Pref =
    crate::settings::Pref { name: "favorite_models", legacy: "gx_favorite_models" };
const FAV_TEXTURES_PREF: crate::settings::Pref =
    crate::settings::Pref { name: "favorite_textures", legacy: "gx_favorite_textures" };

/// Most search matches listed at once.
const MAX_MATCHES: usize = 300;

/// Infer a clear human-readable purpose tag from a retail model name.
pub fn texture_purpose_from_model(model_name: &str) -> &'static str {
    let u = model_name.to_ascii_uppercase();
    if u.contains("ROAD") || u.contains("COURSE") || u.contains("FLOOR") || u.contains("DECK") {
        "Road Deck"
    } else if u.contains("GUARD") || u.contains("RAIL") || u.contains("FENCE") || u.contains("WALL") {
        "Guardrail / Wall"
    } else if u.contains("DASH") || u.contains("BOOST") || u.contains("POWER") || u.contains("PIT") || u.contains("RECOVER") {
        "Pad / Boost"
    } else if u.contains("JUMP") || u.contains("SLIP") || u.contains("ICE") || u.contains("DIRT") || u.contains("LAVA") {
        "Surface Effect"
    } else if u.contains("GATE") || u.contains("ARCH") || u.contains("START") || u.contains("GOAL") || u.contains("SIGN") || u.contains("BOARD") || u.contains("MONI") {
        "Sign / Gate"
    } else if u.contains("LIGHT") || u.contains("LAMP") || u.contains("NEON") || u.contains("GLOW") {
        "Light / Glow"
    } else if u.contains("BLDG") || u.contains("BUILD") || u.contains("TOWER") || u.contains("CITY") || u.contains("HOUSE") {
        "Building"
    } else if u.contains("SKY") || u.contains("CLOUD") || u.contains("WATER") || u.contains("SEA") || u.contains("SAND") {
        "Backdrop / Env"
    } else {
        "Prop / Scenery"
    }
}

/// A decoded retail texture tile before it becomes a GPU texture.
struct DecodedTile {
    index: u16,
    width: u16,
    height: u16,
    format: u32,
    size: [usize; 2],
    rgba: Vec<u8>,
    purpose: &'static str,
    used_by: String,
}

/// One retail stage texture in the library grid.
#[derive(Clone)]
pub struct TextureTile {
    pub index: u16,
    pub width: u16,
    pub height: u16,
    pub format: u32,
    pub handle: egui::TextureHandle,
    pub rgba: Arc<Vec<u8>>,
    pub rgba_size: [u32; 2],
    pub purpose: &'static str,
    pub used_by: String,
}

/// Name of a stage texture format.
pub fn format_name(format: u32) -> &'static str {
    match format {
        0 => "I4",
        1 => "I8",
        4 => "RGB565",
        5 => "RGB5A3",
        14 => "CMPR",
        _ => "?",
    }
}

/// Largest retail texture tile side, pixels.
const TILE: usize = 128;

/// What a library panel lists: models (the Assets module) or textures (the
/// Textures module).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shelf {
    Models,
    Textures,
}

/// A texture dragged from the library.
#[derive(Clone, Debug, PartialEq)]
pub enum TextureDrag {
    /// A PNG file (absolute, or relative to the track folder).
    Png(PathBuf),
    /// Texture `texture` of retail stage TPL `stNN` `stage`.
    Retail { stage: u8, texture: u16 },
}

/// What a library row carries.
#[derive(Clone, Debug, PartialEq)]
pub enum Dragged {
    /// A model; `Asset::Glb` holds a path relative to the track folder, or
    /// an absolute one for files in the user's places.
    Model(Asset),
    Texture(TextureDrag),
}

/// A drag that started on a library row.
#[derive(Clone, Debug, PartialEq)]
pub struct LibraryDrag {
    pub item: Dragged,
    /// Started with the secondary button (models: replace the selection).
    pub replace: bool,
}

impl LibraryDrag {
    #[cfg(test)]
    pub fn model(asset: Asset, replace: bool) -> Self {
        Self { item: Dragged::Model(asset), replace }
    }

    pub fn label(&self) -> String {
        match &self.item {
            Dragged::Model(asset) => asset.label(),
            Dragged::Texture(TextureDrag::Png(path)) => path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned()),
            Dragged::Texture(TextureDrag::Retail { stage, texture }) => format!("{} texture #{texture}", stage_label(*stage)),
        }
    }
}

/// Read-only context passed from `TrackTab` into [`AssetLibrary::show_with_context`].
#[derive(Default)]
pub struct LibraryContext<'a> {
    pub used_textures: &'a [TextureDrag],
    pub placed_models: &'a [Asset],
    pub equipped_model: Option<&'a Asset>,
    pub equipped_texture: Option<&'a TextureDrag>,
    pub has_selected_objects: bool,
    pub has_selected_mesh: bool,
    pub has_marked_stretch: bool,
}

/// One-click actions emitted from the Assets / Textures library.
#[derive(Clone, Debug, PartialEq)]
pub enum LibraryAction {
    ImportFile(Shelf),
    EquipStamp(Asset),
    PlaceModel(Asset),
    SwapSelectedModels(Asset),
    ApplyRoadTexture(TextureDrag),
    ApplyBarrierTexture(TextureDrag),
    ApplySelectedMeshTexture(TextureDrag),
    PaintMarkedStretch(TextureDrag),
    EquipPaintBrush(TextureDrag),
    /// One-click multi-layer retail road design swap from `stage`.
    ApplyFullRoadDesign(u8),
}

/// Result of one frame of [`AssetLibrary::show_with_context`].
#[derive(Default)]
pub struct LibraryOutcome {
    pub drag: Option<LibraryDrag>,
    pub action: Option<LibraryAction>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
enum TextureFilter {
    #[default]
    All,
    RoadSwatches,
    TrackPalette,
    Recent,
    Favorites,
    Custom,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
enum ModelFilter {
    #[default]
    All,
    Placed,
    Recent,
    Favorites,
    Custom,
    VenueBg,
}

/// Venue filter prefixes matching `stage_label(stage)`.
const VENUES: &[&str] = &[
    "Mute City",
    "Big Blue",
    "Sand Ocean",
    "Lightning",
    "Aeropolis",
    "Fire Field",
    "Port Town",
    "Green Plant",
    "Casino Palace",
    "Phantom Road",
];

fn texture_key(tex: &TextureDrag) -> String {
    match tex {
        TextureDrag::Png(p) => format!("png:{}", p.display()),
        TextureDrag::Retail { stage, texture } => format!("retail:{stage}:{texture}"),
    }
}

fn model_key(asset: &Asset) -> String {
    match asset {
        Asset::Glb(p) => format!("glb:{p}"),
        Asset::Retail { stage, model } => format!("retail:{stage}:{model}"),
    }
}

/// A simple translucent Blue Falcon reference silhouette (~5 × 2 × 9 world units)
/// placed beside the previewed model so authors immediately feel real scale.
fn blue_falcon_reference_tris(offset_x: f32, ground_y: f32) -> Vec<crate::scene::Tri> {
    use crate::scene::Tri;
    let color = [55, 145, 255, 220];
    let (w, h, l) = (2.5f32, 2.0f32, 4.5f32);
    let y0 = ground_y;
    let y1 = ground_y + h;
    let x0 = offset_x - w;
    let x1 = offset_x + w;
    let z0 = -l;
    let z1 = l;
    let p = [
        [x0, y0, z0], [x1, y0, z0], [x1, y0, z1], [x0, y0, z1],
        [x0 * 0.8 + offset_x * 0.2, y1, z0 * 0.6], [x1 * 0.8 + offset_x * 0.2, y1, z0 * 0.6],
        [x1 * 0.9 + offset_x * 0.1, y1 * 0.75 + y0 * 0.25, z1], [x0 * 0.9 + offset_x * 0.1, y1 * 0.75 + y0 * 0.25, z1],
    ];
    let mut tris = Vec::new();
    let mut quad = |a: [f32; 3], b: [f32; 3], c: [f32; 3], d: [f32; 3], col: [u8; 4]| {
        tris.push(Tri { v: [a, b, c], color: col, decal: false });
        tris.push(Tri { v: [a, c, d], color: col, decal: false });
    };
    quad(p[4], p[5], p[6], p[7], [75, 175, 255, 235]); // top canopy
    quad(p[0], p[1], p[5], p[4], color);               // nose
    quad(p[2], p[3], p[7], p[6], [255, 120, 45, 235]); // booster rear
    quad(p[1], p[2], p[6], p[5], color);               // right hull
    quad(p[3], p[0], p[4], p[7], color);               // left hull
    tris
}

/// Largest thumbnail side, pixels.
const THUMB: usize = 64;

pub struct AssetLibrary {
    root: PathBuf,
    /// The person's own folders: models in them may be shown by a full path.
    places: Vec<PathBuf>,
    iso: PathBuf,
    search: String,
    stages: HashMap<u8, Arc<(StageFiles, Vec<CatalogModel>)>>,
    stage_errors: HashMap<u8, String>,
    stage_loading: HashSet<u8>,
    meshes: HashMap<Asset, Mesh>,
    textured_meshes: HashMap<Asset, Arc<Vec<gx_project::scenery::TexturedSubmesh>>>,
    mesh_errors: HashMap<Asset, String>,
    mesh_loading: HashSet<Asset>,
    dirs: HashMap<PathBuf, Listing>,
    dir_loading: HashSet<PathBuf>,
    thumbs: HashMap<ThumbKey, Result<egui::TextureHandle, String>>,
    thumb_loading: HashSet<ThumbKey>,
    /// The one thumbnail worker's queue (started on first use).
    thumb_queue: Option<Sender<ThumbKey>>,
    thumb_workers: usize,
    /// The "+ Add folder…" field while open.
    adding: Option<String>,
    textures: HashMap<u8, Result<Vec<TextureTile>, String>>,
    textures_loading: HashSet<u8>,
    /// Every stage's model names (filled by one background sweep).
    names: HashMap<u8, Vec<CatalogModel>>,
    names_pending: usize,
    names_started: bool,
    /// The selected search chip (index into `CATEGORIES`).
    category: Option<usize>,
    /// The system folder picker is open.
    picking: bool,
    /// A retail texture picked in the grid, shown in the preview pane.
    preview_texture: Option<(TextureTile, u8)>,
    /// A custom PNG picked in the list, shown in the preview pane.
    preview_png: Option<(PathBuf, Option<egui::TextureHandle>)>,
    /// Texture shelf filters & preview toggles.
    tex_filter: TextureFilter,
    tex_venue: Option<&'static str>,
    tex_category: Option<&'static str>,
    tile_size: f32,
    tex_tile_2x2: bool,
    tex_checker_alpha: bool,
    /// Model shelf filters & 3D turntable toggles.
    model_filter: ModelFilter,
    trait_coli: bool,
    trait_paired: bool,
    trait_moving: bool,
    model_grid_view: bool,
    preview_scale_ref: bool,
    preview_bounds: bool,
    preview_spin: bool,
    /// Favorites & recently used items (favorites persisted in settings.json).
    favorites_models: HashSet<String>,
    favorites_textures: HashSet<String>,
    favorites_loaded: bool,
    recents_models: Vec<Asset>,
    recents_textures: Vec<TextureDrag>,
    /// Primary road & barrier swatches per retail stage (for the Road Swatches gallery).
    road_swatches: HashMap<u8, RoadSwatch>,
    swatches_started: bool,
    swatches_pending: usize,
    /// Venue `bg/<stem>.gma.lz` archives & model lists (creatures & venue backdrops).
    bg_archives: HashMap<String, Result<(Arc<StageFiles>, Vec<(String, bool)>), String>>,
    bg_loading: HashSet<String>,
    /// Selected retail stage in the Textures 2-column directory browser.
    selected_tex_stage: Option<u8>,
    /// Whether the Retail section is expanded (accordion with "In this course").
    pub retail_open: bool,
    /// What the library lists just now ([`Shelf`]).
    shelf: Shelf,
    tx: Sender<Loaded>,
    rx: Receiver<Loaded>,
    preview: Option<Asset>,
    camera: Camera,
    gl: crate::gl_view::GlView,
    gl_key: u64,
    tex_view: crate::tex_view::TexView,
    /// Textures decoded on a worker waiting to be uploaded incrementally (avoids UI stalls).
    pending_tex_uploads: std::collections::VecDeque<(u8, Vec<TextureTile>, Vec<DecodedTile>)>,
    /// User-resizable preview sizes in the left bar.
    asset_preview_size: f32,
    tex_preview_size: f32,
    tex_split_frac: f32,
    /// Clean collapsible section states for Navigators, Directory, and Previews.
    nav_open: bool,
    dir_open: bool,
    model_preview_open: bool,
    tex_preview_open: bool,
    /// Selected surface/part (submesh index) of the currently previewed 3D model.
    selected_part: Option<usize>,
    /// Per-part texture overrides applied in the 3D preview (`(Asset, submesh_idx) -> (w, h, rgba)`).
    part_texture_overrides: HashMap<(Asset, usize), (u32, u32, Arc<Vec<u8>>)>,
    part_override_rev: u64,
    /// Separate floating pop-out preview windows for 3D Assets and Textures.
    model_popout_open: bool,
    tex_popout_open: bool,
    /// Compact movable portable Asset/Texture directory window.
    portable_dir_open: bool,
    portable_dir_shelf: Shelf,
    portable_search: String,
    popout_camera: Camera,
    popout_gl: crate::gl_view::GlView,
    popout_gl_key: u64,
    popout_tex_view: crate::tex_view::TexView,
}

/// Ray-triangle hit test (Möller–Trumbore) returning positive ray distance `t`.
fn ray_tri_hit(orig: [f32; 3], dir: [f32; 3], a: [f32; 3], b: [f32; 3], c: [f32; 3]) -> Option<f32> {
    use crate::camera::{cross, dot, sub};
    let e1 = sub(b, a);
    let e2 = sub(c, a);
    let h = cross(dir, e2);
    let det = dot(e1, h);
    if det.abs() < 1e-6 {
        return None;
    }
    let inv = 1.0 / det;
    let s = sub(orig, a);
    let u = inv * dot(s, h);
    if !(0.0..=1.0).contains(&u) {
        return None;
    }
    let q = cross(s, e1);
    let v = inv * dot(dir, q);
    if v < 0.0 || u + v > 1.0 {
        return None;
    }
    let t = inv * dot(e2, q);
    (t > 1e-4).then_some(t)
}

/// Pick the closest `TexturedSubmesh` index hit by a click at `pos` inside `rect`.
fn pick_submesh(
    subs: &[gx_project::scenery::TexturedSubmesh],
    camera: &Camera,
    rect: egui::Rect,
    pos: egui::Pos2,
) -> Option<usize> {
    let size = [rect.width().max(1.0), rect.height().max(1.0)];
    let mouse = [pos.x - rect.min.x, pos.y - rect.min.y];
    let (orig, dir) = camera.ray(mouse, size);
    let mut best: Option<(usize, f32)> = None;
    for (idx, sm) in subs.iter().enumerate() {
        for tri in &sm.triangles {
            if let Some(t) = ray_tri_hit(orig, dir, tri[0].0, tri[1].0, tri[2].0)
                && best.is_none_or(|(_, bt)| t < bt)
            {
                best = Some((idx, t));
            }
        }
    }
    best.map(|(idx, _)| idx)
}

/// Convert pivot-relative textured submeshes into `TexView` batches for the 3D turntable,
/// applying any per-part texture overrides and highlighting `selected_part`.
fn submeshes_to_batches(
    subs: &[gx_project::scenery::TexturedSubmesh],
    asset: &Asset,
    selected_part: Option<usize>,
    overrides: &HashMap<(Asset, usize), (u32, u32, Arc<Vec<u8>>)>,
) -> Vec<crate::tex_view::Batch> {
    use crate::camera::{cross, dot, norm, sub};
    let light = norm([0.3, 1.0, 0.2]);
    let mut batches = Vec::with_capacity(subs.len());
    for (idx, sm) in subs.iter().enumerate() {
        if sm.triangles.is_empty() {
            continue;
        }
        let highlight = match selected_part {
            Some(sel) if sel == idx => 1.35_f32,
            Some(_) => 0.52_f32,
            None => 1.0_f32,
        };
        let mut vertices = Vec::with_capacity(sm.triangles.len() * 3 * crate::tex_view::STRIDE);
        for tri in &sm.triangles {
            let (w0, w1, w2) = (tri[0].0, tri[1].0, tri[2].0);
            let n = norm(cross(sub(w1, w0), sub(w2, w0)));
            let shade = ((0.58 + 0.42 * dot(n, light).abs()) * highlight).clamp(0.15, 1.0);
            for (w, uv) in [(w0, tri[0].1), (w1, tri[1].1), (w2, tri[2].1)] {
                vertices.extend_from_slice(&[w[0], w[1], w[2], uv[0], uv[1], shade]);
            }
        }
        let (width, height, rgba) = if let Some((w, h, bytes)) = overrides.get(&(asset.clone(), idx)) {
            (*w, *h, (**bytes).clone())
        } else {
            (sm.width, sm.height, sm.rgba.clone())
        };
        let blend = if crate::tex_view::has_partial_alpha(&rgba) {
            crate::tex_view::BlendMode::AlphaBlend
        } else {
            crate::tex_view::BlendMode::Opaque
        };
        batches.push(crate::tex_view::Batch {
            rgba,
            width,
            height,
            vertices,
            blend,
        });
    }
    batches
}

/// Draw a subtle 5px interactive splitter handle for resizing docked previews.
fn resize_splitter(ui: &mut egui::Ui, id: &str, vertical_drag: bool, pal: crate::theme::Palette) -> f32 {
    let size = if vertical_drag {
        egui::vec2(ui.available_width().max(24.0), 6.0)
    } else {
        egui::vec2(6.0, ui.available_height().max(24.0))
    };
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::drag());
    let active = resp.hovered() || resp.dragged();
    if active {
        ui.ctx().set_cursor_icon(if vertical_drag {
            egui::CursorIcon::ResizeVertical
        } else {
            egui::CursorIcon::ResizeHorizontal
        });
    }
    let color = if active { pal.accent } else { pal.border };
    let mid = rect.center();
    if vertical_drag {
        ui.painter().line_segment(
            [egui::pos2(rect.left(), mid.y), egui::pos2(rect.right(), mid.y)],
            egui::Stroke::new(if active { 2.0_f32 } else { 1.0_f32 }, color),
        );
    } else {
        ui.painter().line_segment(
            [egui::pos2(mid.x, rect.top()), egui::pos2(mid.x, rect.bottom())],
            egui::Stroke::new(if active { 2.0_f32 } else { 1.0_f32 }, color),
        );
    }
    let _ = id;
    if resp.dragged() {
        if vertical_drag { resp.drag_delta().y } else { resp.drag_delta().x }
    } else {
        0.0
    }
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

impl AssetLibrary {
    pub fn new(root: PathBuf, iso: PathBuf) -> Self {
        let (tx, rx) = channel();
        Self {
            root,
            places: Vec::new(),
            iso,
            search: String::new(),
            stages: HashMap::new(),
            stage_errors: HashMap::new(),
            stage_loading: HashSet::new(),
            meshes: HashMap::new(),
            textured_meshes: HashMap::new(),
            mesh_errors: HashMap::new(),
            mesh_loading: HashSet::new(),
            dirs: HashMap::new(),
            dir_loading: HashSet::new(),
            thumbs: HashMap::new(),
            thumb_loading: HashSet::new(),
            thumb_queue: None,
            thumb_workers: 0,
            adding: None,
            textures: HashMap::new(),
            textures_loading: HashSet::new(),
            preview_texture: None,
            preview_png: None,
            tex_filter: TextureFilter::All,
            tex_venue: None,
            tex_category: None,
            tile_size: 56.0,
            tex_tile_2x2: false,
            tex_checker_alpha: true,
            model_filter: ModelFilter::All,
            trait_coli: false,
            trait_paired: false,
            trait_moving: false,
            model_grid_view: false,
            preview_scale_ref: true,
            preview_bounds: false,
            preview_spin: true,
            favorites_models: HashSet::new(),
            favorites_textures: HashSet::new(),
            favorites_loaded: false,
            recents_models: Vec::new(),
            recents_textures: Vec::new(),
            road_swatches: HashMap::new(),
            swatches_started: false,
            swatches_pending: 0,
            bg_archives: HashMap::new(),
            bg_loading: HashSet::new(),
            selected_tex_stage: Some(1),
            retail_open: true,
            shelf: Shelf::Models,
            names: HashMap::new(),
            names_pending: 0,
            names_started: false,
            category: None,
            picking: false,
            tx,
            rx,
            preview: None,
            camera: Camera::framing([-50.0; 3], [50.0; 3]),
            gl: Default::default(),
            gl_key: 0,
            tex_view: crate::tex_view::TexView::over_scene(),
            pending_tex_uploads: std::collections::VecDeque::new(),
            asset_preview_size: 168.0,
            tex_preview_size: 132.0,
            tex_split_frac: 0.40,
            nav_open: true,
            dir_open: true,
            model_preview_open: true,
            tex_preview_open: true,
            selected_part: None,
            part_texture_overrides: HashMap::new(),
            part_override_rev: 0,
            model_popout_open: false,
            tex_popout_open: false,
            portable_dir_open: false,
            portable_dir_shelf: Shelf::Textures,
            portable_search: String::new(),
            popout_camera: Camera::framing([-50.0; 3], [50.0; 3]),
            popout_gl: Default::default(),
            popout_gl_key: 0,
            popout_tex_view: crate::tex_view::TexView::over_scene(),
        }
    }

    /// Forget folder listings and `.glb` meshes (the "↻" button).
    pub fn refresh(&mut self) {
        self.dirs.clear();
        self.thumbs.clear();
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
    pub fn textures(&self, stage: u8) -> Option<&Result<Vec<TextureTile>, String>> {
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
    #[allow(dead_code)]
    pub fn matches(&self, category: Option<usize>, text: &str) -> Vec<(u8, CatalogModel)> {
        self.matches_filtered(category, text, |_| true)
    }

    /// Like [`Self::matches`], applying `pred` BEFORE the [`MAX_MATCHES`] cap
    /// so trait filters (`Moving`, `Paired`, `Coli`) scan all 37 stages.
    fn matches_filtered(&self, category: Option<usize>, text: &str, pred: impl Fn(&CatalogModel) -> bool) -> Vec<(u8, CatalogModel)> {
        let needle = text.trim().to_ascii_uppercase();
        let chip = category.and_then(|k| crate::categories::CATEGORIES.get(k));
        let mut out = Vec::new();
        for &stage in gx_track::RETAIL_COURSE_SLOTS {
            for m in self.names.get(&stage).into_iter().flatten() {
                if chip.is_none_or(|c| c.matches(&m.name))
                    && (needle.is_empty() || m.name.to_ascii_uppercase().contains(&needle))
                    && pred(m)
                {
                    out.push((stage, m.clone()));
                    if out.len() >= MAX_MATCHES {
                        return out;
                    }
                }
            }
        }
        out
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
    fn pick_folder(&mut self) {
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

    pub fn catalog(&self, stage: u8) -> Option<&[CatalogModel]> {
        self.stages.get(&stage).map(|s| s.1.as_slice())
    }

    pub fn failed(&self, asset: &Asset) -> Option<&str> {
        match asset {
            Asset::Retail { stage, .. } if self.stage_errors.contains_key(stage) => self.stage_errors.get(stage).map(String::as_str),
            _ => self.mesh_errors.get(asset).map(String::as_str),
        }
    }

    /// The file of a model: one of the track's own, or one in the person's
    /// places (a track that names such a path itself gets nothing else).
    fn model_file(&self, path: &str) -> Result<PathBuf, String> {
        let full = std::path::Path::new(path);
        let up = full.components().any(|c| c == std::path::Component::ParentDir);
        if full.is_absolute() && !up && self.places.iter().any(|place| full.starts_with(place)) {
            return Ok(full.to_path_buf());
        }
        gx_project::find_own(&self.root, path)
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
                            let tex = files.textured_preview(&name).ok().map(Arc::new);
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
                        let tex = files.0.textured_preview(&model).ok().map(Arc::new);
                        (Arc::new(m), tex)
                    }).map_err(|e| e.to_string());
                    let _ = tx.send(Loaded::Mesh(asset, result));
                });
            }
            Asset::Glb(path) => {
                let file = match self.model_file(path) {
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
                            let tex = crate::objects::glb_textured_preview(&bytes).ok().map(Arc::new);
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
                        let image = std::fs::metadata(&key.0)
                            .map_err(|e| e.to_string())
                            .and_then(|m| if m.len() > crate::places::MAX_PNG_BYTES { Err("too large to preview".to_string()) } else { Ok(()) })
                            .and_then(|()| std::fs::read(&key.0).map_err(|e| e.to_string()))
                            .and_then(|bytes| gx_formats::texture::decode_png(&bytes).map_err(|e| e.to_string()))
                            .map(|image| shrink(&image, THUMB));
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
                    let road = road.map(|(idx, size, rgba)| {
                        (
                            idx,
                            ctx.load_texture(
                                format!("swatch-road-{stage:02}-{idx}"),
                                egui::ColorImage::from_rgba_unmultiplied(size, &rgba),
                                egui::TextureOptions::LINEAR,
                            ),
                        )
                    });
                    let barrier = barrier.map(|(idx, size, rgba)| {
                        (
                            idx,
                            ctx.load_texture(
                                format!("swatch-rail-{stage:02}-{idx}"),
                                egui::ColorImage::from_rgba_unmultiplied(size, &rgba),
                                egui::TextureOptions::LINEAR,
                            ),
                        )
                    });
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
                self.textures.insert(stage, Ok(ready));
            } else {
                self.pending_tex_uploads.push_front((stage, ready, remaining));
            }
        }
        let uploading = !self.pending_tex_uploads.is_empty();
        if more_pending || uploading || !self.stage_loading.is_empty() || !self.mesh_loading.is_empty() || !self.dir_loading.is_empty() || !self.thumb_loading.is_empty() || !self.textures_loading.is_empty() || !self.bg_loading.is_empty() || self.names_pending > 0 || self.swatches_pending > 0 || self.picking {
            ctx.request_repaint_after(std::time::Duration::from_millis(if more_pending || uploading { 16 } else { 50 }));
        }
    }

    fn open_bg_archive(&mut self, stem: &str) {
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
    fn start_road_swatches(&mut self) {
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

    fn ensure_favorites_loaded(&mut self, ctx: &egui::Context) {
        if self.favorites_loaded {
            return;
        }
        self.favorites_loaded = true;
        if let Some(list) = crate::settings::get::<Vec<String>>(ctx, FAV_MODELS_PREF) {
            self.favorites_models = list.into_iter().collect();
        }
        if let Some(list) = crate::settings::get::<Vec<String>>(ctx, FAV_TEXTURES_PREF) {
            self.favorites_textures = list.into_iter().collect();
        }
    }

    fn save_favorites(&self, ctx: &egui::Context) {
        let mut m: Vec<String> = self.favorites_models.iter().cloned().collect();
        m.sort();
        let _ = crate::settings::set(ctx, FAV_MODELS_PREF, m);
        let mut t: Vec<String> = self.favorites_textures.iter().cloned().collect();
        t.sort();
        let _ = crate::settings::set(ctx, FAV_TEXTURES_PREF, t);
    }

    pub fn note_recent_model(&mut self, asset: &Asset) {
        self.recents_models.retain(|a| a != asset);
        self.recents_models.insert(0, asset.clone());
        self.recents_models.truncate(16);
    }

    pub fn note_recent_texture(&mut self, tex: &TextureDrag) {
        self.recents_textures.retain(|t| t != tex);
        self.recents_textures.insert(0, tex.clone());
        self.recents_textures.truncate(16);
    }

    pub fn select_model_preview(&mut self, asset: Asset) {
        self.note_recent_model(&asset);
        if self.preview.as_ref() != Some(&asset) {
            self.selected_part = None;
        }
        self.preview = Some(asset);
    }

    pub fn select_texture_preview(&mut self, tex: TextureDrag, handle: Option<egui::TextureHandle>) {
        self.note_recent_texture(&tex);
        match tex {
            TextureDrag::Png(path) => {
                self.preview_texture = None;
                self.preview_png = Some((path, handle));
            }
            TextureDrag::Retail { stage, texture } => {
                self.preview_png = None;
                self.open_textures(stage);
                if let Some(Ok(tiles)) = self.textures.get(&stage)
                    && let Some(tile) = tiles.iter().find(|t| t.index == texture).cloned()
                {
                    self.preview_texture = Some((tile, stage));
                }
            }
        }
    }

    /// Resolve RGBA pixels for a `TextureDrag` (from a decoded retail tile or a PNG file).
    fn resolve_texture_rgba(&self, tex: &TextureDrag) -> Option<(u32, u32, Arc<Vec<u8>>)> {
        match tex {
            TextureDrag::Retail { stage, texture } => {
                if let Some((tile, s)) = &self.preview_texture
                    && s == stage
                    && tile.index == *texture
                {
                    return Some((tile.rgba_size[0], tile.rgba_size[1], tile.rgba.clone()));
                }
                let tiles = self.textures.get(stage)?.as_ref().ok()?;
                let tile = tiles.iter().find(|t| t.index == *texture)?;
                Some((tile.rgba_size[0], tile.rgba_size[1], tile.rgba.clone()))
            }
            TextureDrag::Png(path) => {
                let full = if path.is_absolute() { path.clone() } else { self.root.join(path) };
                let bytes = std::fs::read(full).ok()?;
                let img = gx_formats::texture::decode_png(&bytes).ok()?;
                Some((img.width, img.height, Arc::new(img.rgba)))
            }
        }
    }

    /// Replace the currently selected 3D model part's texture with `tex`.
    fn replace_selected_part_with(&mut self, tex: &TextureDrag) -> bool {
        let (Some(asset), Some(part)) = (self.preview.clone(), self.selected_part) else {
            return false;
        };
        let Some(rgba) = self.resolve_texture_rgba(tex) else {
            return false;
        };
        self.part_texture_overrides.insert((asset, part), rgba);
        self.part_override_rev = self.part_override_rev.wrapping_add(1);
        self.note_recent_texture(tex);
        true
    }

    /// The texture currently selected in the Texture preview (if any).
    fn current_preview_texture_drag(&self) -> Option<TextureDrag> {
        if let Some((tile, stage)) = &self.preview_texture {
            Some(TextureDrag::Retail { stage: *stage, texture: tile.index })
        } else {
            self.preview_png.as_ref().map(|(p, _)| TextureDrag::Png(p.clone()))
        }
    }

    fn model_matches_traits(&self, m: &CatalogModel) -> bool {
        if self.trait_coli && m.coli_flags.is_none() {
            return false;
        }
        if self.trait_paired && m.paired_models.is_empty() {
            return false;
        }
        if self.trait_moving && !(m.is_moving || m.is_skeletal) {
            return false;
        }
        true
    }

    /// One draggable row (an optional thumbnail, then the label); returns a
    /// drag that started on it (and emits swap/equip actions via context menu).
    fn row(
        &mut self,
        ui: &mut egui::Ui,
        item: Dragged,
        label: String,
        hint: String,
        thumb: Option<egui::TextureHandle>,
        ctx: &LibraryContext<'_>,
        action: &mut Option<LibraryAction>,
    ) -> Option<LibraryDrag> {
        let selected = match &item {
            Dragged::Model(a) => self.preview.as_ref() == Some(a) || ctx.equipped_model == Some(a),
            Dragged::Texture(TextureDrag::Png(p)) => self.preview_png.as_ref().is_some_and(|(pp, _)| pp == p),
            Dragged::Texture(t) => ctx.equipped_texture == Some(t),
        };
        let is_fav = match &item {
            Dragged::Model(a) => self.favorites_models.contains(&model_key(a)),
            Dragged::Texture(t) => self.favorites_textures.contains(&texture_key(t)),
        };
        let display = if is_fav { format!("★ {label}") } else { label };
        let response = ui
            .horizontal(|ui| {
                if let Some(thumb) = &thumb {
                    ui.add(egui::Image::new(thumb).fit_to_exact_size(egui::vec2(18.0, 18.0)));
                }
                ui.add(
                    egui::Button::selectable(selected, display)
                        .wrap()
                        .sense(egui::Sense::click_and_drag()),
                )
            })
            .inner
            .on_hover_text(hint);
        if response.clicked() {
            match &item {
                Dragged::Model(asset) => {
                    if self.preview.as_ref() != Some(asset) {
                        self.selected_part = None;
                    }
                    self.preview = Some(asset.clone());
                }
                Dragged::Texture(TextureDrag::Png(path)) => {
                    self.preview_texture = None;
                    self.preview_png = Some((path.clone(), thumb.clone()));
                }
                Dragged::Texture(TextureDrag::Retail { stage, texture }) => {
                    self.select_texture_preview(TextureDrag::Retail { stage: *stage, texture: *texture }, None);
                }
            }
        }
        if response.double_clicked()
            && let Dragged::Texture(tex) = &item
            && self.selected_part.is_some()
        {
            self.replace_selected_part_with(tex);
        }
        response.context_menu(|ui| match &item {
            Dragged::Model(asset) => {
                if ui.button("✏ Equip Stamp Brush (B)").clicked() {
                    self.note_recent_model(asset);
                    *action = Some(LibraryAction::EquipStamp(asset.clone()));
                    ui.close();
                }
                if ui.button("Place at cursor").clicked() {
                    self.note_recent_model(asset);
                    *action = Some(LibraryAction::PlaceModel(asset.clone()));
                    ui.close();
                }
                if ui.add_enabled(ctx.has_selected_objects, egui::Button::new("Swap selected objects")).clicked() {
                    self.note_recent_model(asset);
                    *action = Some(LibraryAction::SwapSelectedModels(asset.clone()));
                    ui.close();
                }
                let key = model_key(asset);
                let fav_label = if self.favorites_models.contains(&key) { "Remove ★ Favorite" } else { "Add ★ Favorite" };
                if ui.button(fav_label).clicked() {
                    if !self.favorites_models.remove(&key) {
                        self.favorites_models.insert(key);
                    }
                    self.save_favorites(ui.ctx());
                    ui.close();
                }
            }
            Dragged::Texture(tex) => {
                if let Some(part) = self.selected_part {
                    if ui
                        .button(format!("Replace Part #{} with this texture", part + 1))
                        .clicked()
                    {
                        self.replace_selected_part_with(tex);
                        ui.close();
                    }
                    if let Some(cur) = self.current_preview_texture_drag()
                        && ui
                            .button(format!("Replace Part #{} with current selection", part + 1))
                            .clicked()
                    {
                        self.replace_selected_part_with(&cur);
                        ui.close();
                    }
                    ui.separator();
                }
                if ui.button("✏ Equip Paint Brush (B)").clicked() {
                    self.note_recent_texture(tex);
                    *action = Some(LibraryAction::EquipPaintBrush(tex.clone()));
                    ui.close();
                }
                if ui.button("Apply to Road").clicked() {
                    self.note_recent_texture(tex);
                    *action = Some(LibraryAction::ApplyRoadTexture(tex.clone()));
                    ui.close();
                }
                if ui.button("Apply to Barriers").clicked() {
                    self.note_recent_texture(tex);
                    *action = Some(LibraryAction::ApplyBarrierTexture(tex.clone()));
                    ui.close();
                }
                if ui.add_enabled(ctx.has_selected_mesh, egui::Button::new("Apply to Selected Mesh")).clicked() {
                    self.note_recent_texture(tex);
                    *action = Some(LibraryAction::ApplySelectedMeshTexture(tex.clone()));
                    ui.close();
                }
                if ui.add_enabled(ctx.has_marked_stretch, egui::Button::new("Paint Marked Stretch")).clicked() {
                    self.note_recent_texture(tex);
                    *action = Some(LibraryAction::PaintMarkedStretch(tex.clone()));
                    ui.close();
                }
                let key = texture_key(tex);
                let fav_label = if self.favorites_textures.contains(&key) { "Remove ★ Favorite" } else { "Add ★ Favorite" };
                if ui.button(fav_label).clicked() {
                    if !self.favorites_textures.remove(&key) {
                        self.favorites_textures.insert(key);
                    }
                    self.save_favorites(ui.ctx());
                    ui.close();
                }
            }
        });
        if response.drag_started_by(egui::PointerButton::Primary) {
            match &item {
                Dragged::Model(a) => self.note_recent_model(a),
                Dragged::Texture(t) => self.note_recent_texture(t),
            }
            return Some(LibraryDrag { item, replace: false });
        }
        None
    }

    /// A folder's rows (subfolders expand in place); a place's rows are the
    /// same with `path` its root.
    fn folder(
        &mut self,
        ui: &mut egui::Ui,
        path: &Path,
        needle: &str,
        ctx: &LibraryContext<'_>,
        drag: &mut Option<LibraryDrag>,
        action: &mut Option<LibraryAction>,
    ) {
        let listing = match self.dir(path) {
            None => {
                ui.spinner();
                return;
            }
            Some(Err(error)) => {
                ui.colored_label(egui::Color32::LIGHT_RED, error.clone());
                return;
            }
            Some(Ok(listing)) => listing.clone(),
        };
        let (entries, more) = listing;
        if entries.is_empty() {
            ui.weak("no folders, .png or .glb files here");
        }
        for entry in entries {
            match entry.kind {
                EntryKind::Dir => {
                    egui::CollapsingHeader::new(format!("📁 {}", entry.name))
                        .id_salt(("place_dir", &entry.path))
                        .default_open(entry.name == "textures" || entry.name == "models")
                        .show(ui, |ui| self.folder(ui, &entry.path, needle, ctx, drag, action));
                }
                _ if !needle.is_empty() && !entry.name.to_ascii_uppercase().contains(needle) => {}
                _ if self.shelf == Shelf::Models
                    && self.category.and_then(|k| crate::categories::CATEGORIES.get(k)).is_some_and(|c| !c.matches(&entry.name)) => {}
                EntryKind::Glb if self.shelf == Shelf::Textures => {}
                EntryKind::Png if self.shelf == Shelf::Models => {}
                EntryKind::Glb => {
                    let rel = entry.path.strip_prefix(&self.root).map_or_else(
                        |_| entry.path.display().to_string(),
                        |p| p.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/"),
                    );
                    let asset = Asset::Glb(rel);
                    let hint = self.failed(&asset).map_or_else(
                        || "glTF model (visual only) · drag to place · click to preview · right-click for Stamp / Swap".to_string(),
                        |e| format!("⚠ {e}"),
                    );
                    if let Some(d) = self.row(ui, Dragged::Model(asset), entry.name.clone(), hint, None, ctx, action) {
                        *drag = Some(d);
                    }
                }
                EntryKind::Png => {
                    let visible = ui.is_rect_visible(egui::Rect::from_min_size(ui.cursor().min, egui::vec2(ui.available_width(), 22.0)));
                    let thumb = if visible { self.thumb(&entry).and_then(|t| t.as_ref().ok()).cloned() } else { None };
                    let hint = "PNG texture · drag into 3D view or click to preview & apply (Texture mode F4)".to_string();
                    if let Some(d) = self.row(ui, Dragged::Texture(TextureDrag::Png(entry.path.clone())), entry.name.clone(), hint, thumb, ctx, action) {
                        *drag = Some(d);
                    }
                }
            }
        }
        if more > 0 {
            ui.weak(format!("… {more} more"));
        }
    }

    pub fn model_popout_open(&self) -> bool {
        self.model_popout_open
    }

    pub fn tex_popout_open(&self) -> bool {
        self.tex_popout_open
    }

    pub fn portable_dir_open(&self) -> bool {
        self.portable_dir_open
    }

    pub fn toggle_model_popout(&mut self) {
        self.model_popout_open = !self.model_popout_open;
    }

    pub fn toggle_tex_popout(&mut self) {
        self.tex_popout_open = !self.tex_popout_open;
    }

    pub fn toggle_portable_dir(&mut self) {
        self.portable_dir_open = !self.portable_dir_open;
    }

    #[allow(dead_code)]
    pub fn show(&mut self, ui: &mut egui::Ui, shelf: Shelf) -> Option<LibraryDrag> {
        self.show_with_context(ui, shelf, &LibraryContext::default()).drag
    }

    pub fn show_with_context(&mut self, ui: &mut egui::Ui, shelf: Shelf, ctx: &LibraryContext<'_>) -> LibraryOutcome {
        self.ensure_favorites_loaded(ui.ctx());
        self.shelf = shelf;
        let textures = shelf == Shelf::Textures;
        let mut drag = None;
        let mut action = None;
        let panel_w = ui.available_width().max(96.0);
        let ultra_narrow = panel_w < 200.0;
        let pal = crate::theme::palette(ui.ctx());

        // Top bar: Search + Direct Import + Refresh + Folder + View + Portable Dir (wraps cleanly down to 112px).
        ui.horizontal_wrapped(|ui| {
            let hint = if ultra_narrow {
                "search…"
            } else if textures {
                "search venues, stages, files"
            } else {
                "search models and files"
            };
            let search_w = if ultra_narrow {
                (panel_w - 28.0).clamp(64.0, 140.0)
            } else {
                (panel_w * 0.45).clamp(96.0, 145.0)
            };
            ui.add(egui::TextEdit::singleline(&mut self.search).hint_text(hint).desired_width(search_w));
            if !self.search.is_empty() && ui.small_button("✖").on_hover_text("Clear search").clicked() {
                self.search.clear();
            }
            let import_label = if ultra_narrow {
                "+"
            } else if textures {
                "+ PNG"
            } else {
                "+ GLB"
            };
            let import_hint = if textures {
                "Import .png texture(s) into track/textures/ (Ctrl+I)"
            } else {
                "Import .glb model(s) into track/models/ (Ctrl+I)"
            };
            if ui.small_button(import_label).on_hover_text(import_hint).clicked() {
                action = Some(LibraryAction::ImportFile(shelf));
            }
            if ui.small_button("↻").on_hover_text("Re-read folders").clicked() {
                self.refresh();
            }
            if textures {
                let (lbl, next) = if self.tile_size <= 46.0 {
                    ("S", 60.0)
                } else if self.tile_size <= 64.0 {
                    ("M", 80.0)
                } else {
                    ("L", 44.0)
                };
                if ui.small_button(lbl).on_hover_text("Cycle texture swatch size (S / M / L)").clicked() {
                    self.tile_size = next;
                }
            } else if ui
                .small_button(if self.model_grid_view { "⊞" } else { "☰" })
                .on_hover_text("Toggle compact grid / list view")
                .clicked()
            {
                self.model_grid_view = !self.model_grid_view;
            }
            let pick = ui.add_enabled(!self.picking, egui::Button::new("📂+").small()).on_hover_text("Add an external folder to Places");
            if pick.clicked() {
                self.pick_folder();
            }
            if ui.small_button("⌨").on_hover_text("Type a folder path instead").clicked() {
                self.adding = Some(String::new());
            }
            if ui
                .selectable_label(self.portable_dir_open, egui::RichText::new(if ultra_narrow { "↗" } else { "Dir ↗" }).small())
                .on_hover_text("Open compact portable Asset & Texture directory window")
                .clicked()
            {
                self.portable_dir_open = !self.portable_dir_open;
                self.portable_dir_shelf = shelf;
            }
        });

        // Clean collapsible Navigators strip (Filters, Venues / Traits / Categories).
        let nav_summary = if textures {
            let mut parts = Vec::new();
            if self.tex_filter != TextureFilter::All {
                parts.push(match self.tex_filter {
                    TextureFilter::All => "",
                    TextureFilter::RoadSwatches => "Swatches",
                    TextureFilter::TrackPalette => "Palette",
                    TextureFilter::Recent => "Recent",
                    TextureFilter::Favorites => "★",
                    TextureFilter::Custom => "PNG",
                });
            }
            if let Some(v) = self.tex_venue {
                parts.push(v);
            }
            if let Some(c) = self.tex_category {
                parts.push(c);
            }
            parts.join(" · ")
        } else {
            let mut parts = Vec::new();
            if self.model_filter != ModelFilter::All {
                parts.push(match self.model_filter {
                    ModelFilter::All => "",
                    ModelFilter::Placed => "Placed",
                    ModelFilter::Recent => "Recent",
                    ModelFilter::Favorites => "★",
                    ModelFilter::Custom => "GLB",
                    ModelFilter::VenueBg => "BG",
                });
            }
            if let Some(cat) = self.category.and_then(|k| crate::categories::CATEGORIES.get(k)) {
                parts.push(cat.name);
            }
            if self.trait_coli { parts.push("Solid"); }
            if self.trait_paired { parts.push("Grouped"); }
            if self.trait_moving { parts.push("Anim"); }
            parts.join(" · ")
        };
        ui.horizontal(|ui| {
            let arrow = if self.nav_open { "▾" } else { "▸" };
            let lbl = if nav_summary.is_empty() {
                format!("{arrow} Navigators")
            } else {
                format!("{arrow} Nav · {nav_summary}")
            };
            if ui
                .add(egui::Button::selectable(false, egui::RichText::new(lbl).small().color(pal.accent)).truncate())
                .on_hover_text("Collapse or expand filter navigators")
                .clicked()
            {
                self.nav_open = !self.nav_open;
            }
        });

        if self.nav_open {
            if textures {
                ui.horizontal_wrapped(|ui| {
                    for (f, name) in [
                        (TextureFilter::All, "All"),
                        (TextureFilter::RoadSwatches, "Road Swatches"),
                        (TextureFilter::TrackPalette, "Track Palette"),
                        (TextureFilter::Recent, "Recent"),
                        (TextureFilter::Favorites, "★ Fav"),
                        (TextureFilter::Custom, "Custom PNG"),
                    ] {
                        if ui.selectable_label(self.tex_filter == f, egui::RichText::new(name).small()).clicked() {
                            self.tex_filter = f;
                            if f == TextureFilter::RoadSwatches {
                                self.start_road_swatches();
                            }
                            if f != TextureFilter::All && f != TextureFilter::RoadSwatches {
                                self.tex_venue = None;
                            }
                        }
                    }
                });
                if matches!(self.tex_filter, TextureFilter::All | TextureFilter::RoadSwatches) {
                    ui.horizontal_wrapped(|ui| {
                        for &venue in VENUES {
                            let on = self.tex_venue == Some(venue);
                            if ui.selectable_label(on, egui::RichText::new(venue).small()).clicked() {
                                self.tex_venue = (!on).then_some(venue);
                            }
                        }
                    });
                }
                if self.tex_filter == TextureFilter::All {
                    ui.horizontal_wrapped(|ui| {
                        const TEX_CATS: [&str; 9] = [
                            "Road Deck",
                            "Guardrail / Wall",
                            "Pad / Boost",
                            "Surface Effect",
                            "Sign / Gate",
                            "Light / Glow",
                            "Building",
                            "Backdrop / Env",
                            "Prop / Scenery",
                        ];
                        for cat in TEX_CATS {
                            let on = self.tex_category == Some(cat);
                            if ui.selectable_label(on, egui::RichText::new(cat).small()).clicked() {
                                self.tex_category = (!on).then_some(cat);
                            }
                        }
                    });
                }
            } else {
                ui.horizontal_wrapped(|ui| {
                    for (f, name) in [
                        (ModelFilter::All, "All"),
                        (ModelFilter::Placed, "Placed"),
                        (ModelFilter::Recent, "Recent"),
                        (ModelFilter::Favorites, "★ Fav"),
                        (ModelFilter::Custom, "Custom GLB"),
                        (ModelFilter::VenueBg, "Creatures / BG"),
                    ] {
                        if ui.selectable_label(self.model_filter == f, egui::RichText::new(name).small()).clicked() {
                            self.model_filter = f;
                        }
                    }
                    ui.separator();
                    ui.toggle_value(&mut self.trait_coli, egui::RichText::new("Solid").small())
                        .on_hover_text("Filter: models with solid collision geometry");
                    ui.toggle_value(&mut self.trait_paired, egui::RichText::new("Grouped").small())
                        .on_hover_text("Filter: multi-part paired props");
                    ui.toggle_value(&mut self.trait_moving, egui::RichText::new("Animated").small())
                        .on_hover_text("Filter: moving or animated stage models");
                });
                ui.horizontal_wrapped(|ui| {
                    ui.weak("Type:");
                    for (k, category) in crate::categories::CATEGORIES.iter().enumerate() {
                        let on = self.category == Some(k);
                        if ui.selectable_label(on, egui::RichText::new(category.name).small()).clicked() {
                            self.category = (!on).then_some(k);
                        }
                    }
                });
            }
        }

        if let Some(mut text) = self.adding.take() {
            let mut keep = true;
            ui.horizontal(|ui| {
                let edit = ui.add(egui::TextEdit::singleline(&mut text).hint_text("/path/to/folder").desired_width(200.0));
                let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if (enter || ui.small_button("Add").clicked())
                    && let Some(path) = crate::places::normalize_place(&text)
                {
                    let mut list = places(ui.ctx());
                    if !list.contains(&path) {
                        list.push(path);
                        set_places(ui.ctx(), &list);
                    }
                    keep = false;
                }
                if ui.small_button("Cancel").clicked() {
                    keep = false;
                }
            });
            if keep {
                if crate::places::normalize_place(&text).is_none() && !text.trim().is_empty() {
                    ui.small("not a folder");
                }
                self.adding = Some(text);
            }
        }

        let needle = self.search.to_ascii_uppercase();
        let avail_w = ui.available_width().max(92.0);
        let avail_h = ui.available_height().max(180.0);

        if textures {
            let show_docked_tex = !self.tex_popout_open;
            let preview_canvas_h = self.tex_preview_size.clamp(68.0, (avail_h - 140.0).max(68.0));
            let preview_total_h = if !show_docked_tex {
                28.0
            } else if self.tex_preview_open {
                preview_canvas_h + 114.0
            } else {
                34.0
            };

            if avail_w < 280.0 {
                // Compact stacked collapse mode (down to 112px): clean collapsible Directory + Swatches + Preview.
                ui.horizontal(|ui| {
                    let arrow = if self.dir_open { "▾" } else { "▸" };
                    if ui.add(egui::Button::selectable(false, egui::RichText::new(format!("{arrow} Directory")).small().color(pal.accent))).clicked() {
                        self.dir_open = !self.dir_open;
                    }
                });
                let dir_h = if self.dir_open { ((avail_h - preview_total_h - 32.0) * 0.45).clamp(64.0, 180.0) } else { 0.0 };
                if self.dir_open {
                    egui::ScrollArea::vertical()
                        .id_salt(if self.tex_filter == TextureFilter::All { "tex_dir_left" } else { "tex_library" })
                        .auto_shrink([false, false])
                        .max_height(dir_h)
                        .show(ui, |ui| {
                            ui.set_max_width((avail_w - 8.0).max(60.0));
                            ui.spacing_mut().item_spacing.y = 1.5;
                            self.show_tex_directory_body(ui, &needle, pal, ctx, &mut drag, &mut action);
                        });
                }
                if self.tex_filter == TextureFilter::All {
                    let grid_h = (avail_h - dir_h - preview_total_h - 34.0).max(64.0);
                    egui::ScrollArea::vertical()
                        .id_salt("tex_grid_right")
                        .auto_shrink([false, false])
                        .max_height(grid_h)
                        .show(ui, |ui| {
                            if let Some(stage) = self.selected_tex_stage {
                                self.open_textures(stage);
                                ui.label(egui::RichText::new(stage_label(stage)).small().strong().color(pal.accent));
                                self.texture_grid(ui, stage, ctx, &mut drag, &mut action);
                            } else {
                                ui.weak("Pick a stage above.");
                            }
                        });
                }
                if show_docked_tex {
                    if self.tex_preview_open {
                        let v_delta = resize_splitter(ui, "tex_v_split_narrow", true, pal);
                        if v_delta != 0.0 {
                            self.tex_preview_size = (self.tex_preview_size - v_delta).clamp(68.0, (avail_h - 140.0).max(68.0));
                        }
                    }
                    self.texture_preview_pane(ui, preview_canvas_h, ctx, &mut action);
                } else {
                    ui.horizontal(|ui| {
                        ui.weak("Popped out");
                        if ui.small_button("Dock ↙").clicked() {
                            self.tex_popout_open = false;
                        }
                    });
                }
            } else {
                // Standard Textures layout: collapsible Directory on left, Swatches + resizable Preview on right.
                let left_w = if self.dir_open {
                    (avail_w * self.tex_split_frac).clamp(90.0, (avail_w - 110.0).max(90.0))
                } else {
                    22.0
                };
                let right_w = (avail_w - left_w - if self.dir_open { 8.0 } else { 4.0 }).max(90.0);
                let mut h_delta = 0.0_f32;
                let mut v_delta = 0.0_f32;
                ui.horizontal_top(|ui| {
                    if self.dir_open {
                        ui.allocate_ui_with_layout(
                            egui::vec2(left_w, avail_h),
                            egui::Layout::top_down(egui::Align::LEFT),
                            |ui| {
                                ui.set_max_width(left_w);
                                ui.spacing_mut().item_spacing.y = 1.5;
                                ui.horizontal(|ui| {
                                    if ui
                                        .add(egui::Button::selectable(false, egui::RichText::new("▾ Directory").small().color(pal.accent)))
                                        .on_hover_text("Collapse directory to the left")
                                        .clicked()
                                    {
                                        self.dir_open = false;
                                    }
                                });
                                egui::ScrollArea::vertical()
                                    .id_salt(if self.tex_filter == TextureFilter::All { "tex_dir_left" } else { "tex_library" })
                                    .auto_shrink([false, false])
                                    .max_height((avail_h - 22.0).max(60.0))
                                    .show(ui, |ui| {
                                        ui.set_max_width((left_w - 10.0).max(60.0));
                                        self.show_tex_directory_body(ui, &needle, pal, ctx, &mut drag, &mut action);
                                    });
                            },
                        );
                        h_delta = resize_splitter(ui, "tex_h_split", false, pal);
                    } else {
                        ui.allocate_ui_with_layout(
                            egui::vec2(left_w, avail_h),
                            egui::Layout::top_down(egui::Align::Center),
                            |ui| {
                                if ui.small_button("▸").on_hover_text("Expand Directory").clicked() {
                                    self.dir_open = true;
                                }
                                ui.weak("D");
                            },
                        );
                    }
                    ui.allocate_ui_with_layout(
                        egui::vec2(right_w, avail_h),
                        egui::Layout::top_down(egui::Align::LEFT),
                        |ui| {
                            ui.set_max_width(right_w);
                            if self.tex_filter == TextureFilter::All {
                                let grid_h = (avail_h - preview_total_h - 10.0).max(64.0);
                                egui::ScrollArea::vertical()
                                    .id_salt("tex_grid_right")
                                    .auto_shrink([false, false])
                                    .max_height(grid_h)
                                    .show(ui, |ui| {
                                        if let Some(stage) = self.selected_tex_stage {
                                            self.open_textures(stage);
                                            ui.label(egui::RichText::new(stage_label(stage)).strong().color(pal.accent));
                                            self.texture_grid(ui, stage, ctx, &mut drag, &mut action);
                                        } else {
                                            ui.weak("Pick a stage on the left.");
                                        }
                                    });
                                if show_docked_tex && self.tex_preview_open {
                                    v_delta = resize_splitter(ui, "tex_v_split", true, pal);
                                }
                            }
                            if show_docked_tex {
                                self.texture_preview_pane(ui, preview_canvas_h, ctx, &mut action);
                            } else {
                                ui.horizontal(|ui| {
                                    ui.weak("Texture preview popped out");
                                    if ui.small_button("Dock ↙").clicked() {
                                        self.tex_popout_open = false;
                                    }
                                });
                            }
                        },
                    );
                });
                if h_delta != 0.0 && self.dir_open {
                    self.tex_split_frac = ((left_w + h_delta) / avail_w).clamp(0.22, 0.68);
                }
                if v_delta != 0.0 {
                    self.tex_preview_size = (self.tex_preview_size - v_delta).clamp(68.0, (avail_h - 140.0).max(68.0));
                }
            }
        } else if self.model_popout_open {
            // Asset preview is popped out into its own window: collapsible Directory takes the left bar.
            ui.horizontal(|ui| {
                let arrow = if self.dir_open { "▾" } else { "▸" };
                if ui.add(egui::Button::selectable(false, egui::RichText::new(format!("{arrow} Directory")).small().color(pal.accent))).clicked() {
                    self.dir_open = !self.dir_open;
                }
            });
            if self.dir_open {
                let list_h = (avail_h - 50.0).max(80.0);
                egui::ScrollArea::vertical()
                    .id_salt("asset_library")
                    .auto_shrink([false, false])
                    .max_height(list_h)
                    .show(ui, |ui| {
                        ui.set_max_width((avail_w - 8.0).max(60.0));
                        ui.spacing_mut().item_spacing.y = 1.5;
                        self.show_models_list(ui, &needle, ctx, &mut drag, &mut action);
                    });
            }
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                ui.weak("Asset preview popped out");
                if ui.small_button("Dock ↙").clicked() {
                    self.model_popout_open = false;
                }
            });
        } else {
            // Assets (Models): collapsible Directory + collapsible/resizable 3D Preview.
            let chrome_h = 132.0;
            let right_w_user = self.asset_preview_size.clamp(130.0, (avail_w - 150.0).max(130.0));
            let left_w = (avail_w - right_w_user - 8.0).max(140.0);
            let right_w = (avail_w - left_w - 8.0).max(0.0);
            let side_canvas_w = (right_w - 16.0).max(0.0);
            let side_canvas_h = (avail_h - chrome_h).max(0.0);
            let side_size = side_canvas_w.min(side_canvas_h);

            let bottom_canvas_w = (avail_w - 16.0).max(0.0);
            let bottom_canvas_h = self.asset_preview_size.clamp(84.0, (avail_h - 110.0 - chrome_h).max(84.0));
            let bottom_size = bottom_canvas_w.min(bottom_canvas_h);

            let place_below = !self.dir_open || !self.model_preview_open || bottom_size > side_size || right_w < 130.0;
            if !place_below {
                let preview_canvas_h = side_size.clamp(96.0, 360.0);
                let mut h_delta = 0.0_f32;
                ui.horizontal_top(|ui| {
                    ui.allocate_ui_with_layout(
                        egui::vec2(left_w, avail_h),
                        egui::Layout::top_down(egui::Align::LEFT),
                        |ui| {
                            ui.set_max_width(left_w);
                            ui.spacing_mut().item_spacing.y = 1.5;
                            ui.horizontal(|ui| {
                                if ui
                                    .add(egui::Button::selectable(false, egui::RichText::new("▾ Directory").small().color(pal.accent)))
                                    .on_hover_text("Collapse directory")
                                    .clicked()
                                {
                                    self.dir_open = false;
                                }
                            });
                            egui::ScrollArea::vertical()
                                .id_salt("asset_library")
                                .auto_shrink([false, false])
                                .max_height((avail_h - 22.0).max(60.0))
                                .show(ui, |ui| {
                                    ui.set_max_width((left_w - 10.0).max(60.0));
                                    self.show_models_list(ui, &needle, ctx, &mut drag, &mut action);
                                });
                        },
                    );
                    h_delta = resize_splitter(ui, "asset_h_split", false, pal);
                    ui.allocate_ui_with_layout(
                        egui::vec2(right_w, avail_h),
                        egui::Layout::top_down(egui::Align::LEFT),
                        |ui| {
                            ui.set_max_width(right_w);
                            self.model_preview_pane(ui, preview_canvas_h, ctx, &mut action);
                        },
                    );
                });
                if h_delta != 0.0 {
                    self.asset_preview_size = (self.asset_preview_size - h_delta).clamp(130.0, (avail_w - 140.0).max(130.0));
                }
            } else {
                ui.horizontal(|ui| {
                    let arrow = if self.dir_open { "▾" } else { "▸" };
                    if ui
                        .add(egui::Button::selectable(false, egui::RichText::new(format!("{arrow} Directory")).small().color(pal.accent)))
                        .on_hover_text("Collapse or expand model directory")
                        .clicked()
                    {
                        self.dir_open = !self.dir_open;
                    }
                });
                let preview_h = if !self.dir_open {
                    (avail_h - chrome_h - 28.0).clamp(96.0, 360.0)
                } else {
                    bottom_canvas_h
                };
                if self.dir_open {
                    let reserved_preview = if self.model_preview_open { preview_h + chrome_h + 10.0 } else { 36.0 };
                    let list_height = (avail_h - reserved_preview - 22.0).max(72.0);
                    egui::ScrollArea::vertical()
                        .id_salt("asset_library")
                        .auto_shrink([false, false])
                        .max_height(list_height)
                        .show(ui, |ui| {
                            ui.set_max_width((avail_w - 8.0).max(60.0));
                            ui.spacing_mut().item_spacing.y = 1.5;
                            self.show_models_list(ui, &needle, ctx, &mut drag, &mut action);
                        });
                    if self.model_preview_open {
                        let v_delta = resize_splitter(ui, "asset_v_split", true, pal);
                        if v_delta != 0.0 {
                            self.asset_preview_size = (self.asset_preview_size - v_delta).clamp(72.0, (avail_h - 140.0).max(84.0));
                        }
                    }
                }
                self.model_preview_pane(ui, preview_h, ctx, &mut action);
            }
        }
        LibraryOutcome { drag, action }
    }

    fn show_tex_directory_body(
        &mut self,
        ui: &mut egui::Ui,
        needle: &str,
        pal: crate::theme::Palette,
        ctx: &LibraryContext<'_>,
        drag: &mut Option<LibraryDrag>,
        action: &mut Option<LibraryAction>,
    ) {
        if self.tex_filter == TextureFilter::All {
            let root = self.root.clone();
            egui::CollapsingHeader::new(egui::RichText::new("Track folder").strong())
                .id_salt("tex_dir_track_folder")
                .default_open(false)
                .show(ui, |ui| self.folder(ui, &root, needle, ctx, drag, action));
            ui.add_space(4.0);
            ui.label(egui::RichText::new("Retail Stages").strong().color(pal.accent));
            for &stage in gx_track::RETAIL_COURSE_SLOTS {
                let label = stage_label(stage);
                if let Some(venue) = self.tex_venue
                    && !label.to_ascii_lowercase().contains(&venue.to_ascii_lowercase())
                {
                    continue;
                }
                if !needle.is_empty() && !label.to_ascii_uppercase().contains(needle) {
                    continue;
                }
                let selected = self.selected_tex_stage == Some(stage);
                if ui
                    .add(egui::Button::selectable(selected, egui::RichText::new(label).small()).wrap())
                    .clicked()
                {
                    self.selected_tex_stage = Some(stage);
                    self.open_textures(stage);
                }
            }
        } else {
            self.show_textures_list(ui, needle, ctx, drag, action);
        }
    }

    fn show_textures_list(
        &mut self,
        ui: &mut egui::Ui,
        needle: &str,
        ctx: &LibraryContext<'_>,
        drag: &mut Option<LibraryDrag>,
        action: &mut Option<LibraryAction>,
    ) {
        match self.tex_filter {
            TextureFilter::RoadSwatches => {
                self.start_road_swatches();
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("Road Swatches").strong());
                    if self.swatches_pending > 0 {
                        ui.spinner();
                    }
                });
                ui.add_space(4.0);
                let mut applied_road: Option<TextureDrag> = None;
                let mut applied_barrier: Option<TextureDrag> = None;
                let mut applied_shader: Option<u8> = None;
                ui.horizontal_wrapped(|ui| {
                    for &stage in gx_track::RETAIL_COURSE_SLOTS {
                        let label = stage_label(stage);
                        if let Some(venue) = self.tex_venue
                            && !label.to_ascii_lowercase().contains(&venue.to_ascii_lowercase())
                        {
                            continue;
                        }
                        if !needle.is_empty() && !label.to_ascii_lowercase().contains(needle) {
                            continue;
                        }
                        let pal = crate::theme::palette(ui.ctx());
                        egui::Frame::NONE
                            .fill(pal.panel)
                            .stroke(egui::Stroke::new(1.0_f32, pal.border))
                            .corner_radius(egui::CornerRadius::same(pal.radius))
                            .inner_margin(egui::Margin::same(6))
                            .show(ui, |ui| {
                                ui.set_width(142.0);
                                ui.horizontal(|ui| {
                                    if let Some(sw) = self.road_swatches.get(&stage) {
                                        if let Some((_, handle)) = &sw.road {
                                            ui.image((handle.id(), egui::vec2(48.0, 48.0)));
                                        } else {
                                            let (r, _) = ui.allocate_exact_size(egui::vec2(48.0, 48.0), egui::Sense::hover());
                                            ui.painter().rect_filled(r, 3.0, egui::Color32::from_gray(42));
                                        }
                                        if let Some((_, bhandle)) = &sw.barrier {
                                            ui.image((bhandle.id(), egui::vec2(22.0, 48.0)));
                                        }
                                    } else {
                                        let (r, _) = ui.allocate_exact_size(egui::vec2(48.0, 48.0), egui::Sense::hover());
                                        ui.painter().rect_filled(r, 3.0, egui::Color32::from_gray(32));
                                    }
                                    ui.vertical(|ui| {
                                        ui.label(egui::RichText::new(label.clone()).small().strong());
                                        ui.weak(format!("st{stage:02}"));
                                    });
                                });
                                ui.add_space(3.0);
                                ui.horizontal(|ui| {
                                    let sw = self.road_swatches.get(&stage);
                                    let road_idx = sw.and_then(|s| s.road.as_ref().map(|r| r.0));
                                    let rail_idx = sw.and_then(|s| s.barrier.as_ref().map(|b| b.0));
                                    if ui
                                        .add_enabled(road_idx.is_some(), egui::Button::new(egui::RichText::new("Road").small()))
                                        .on_hover_text("Apply this course's primary road texture")
                                        .clicked()
                                        && let Some(texture) = road_idx
                                    {
                                        applied_road = Some(TextureDrag::Retail { stage, texture });
                                    }
                                    if ui
                                        .add_enabled(rail_idx.is_some(), egui::Button::new(egui::RichText::new("Rail").small()))
                                        .on_hover_text("Apply this course's primary barrier texture")
                                        .clicked()
                                        && let Some(texture) = rail_idx
                                    {
                                        applied_barrier = Some(TextureDrag::Retail { stage, texture });
                                    }
                                    if ui
                                        .small_button("Shader")
                                        .on_hover_text("Capture & apply this course's full multi-layer retail road design (including glow/scroll UVs)")
                                        .clicked()
                                    {
                                        applied_shader = Some(stage);
                                    }
                                });
                            });
                    }
                });
                if let Some(tex) = applied_road {
                    self.note_recent_texture(&tex);
                    *action = Some(LibraryAction::ApplyRoadTexture(tex));
                } else if let Some(tex) = applied_barrier {
                    self.note_recent_texture(&tex);
                    *action = Some(LibraryAction::ApplyBarrierTexture(tex));
                } else if let Some(stage) = applied_shader {
                    *action = Some(LibraryAction::ApplyFullRoadDesign(stage));
                }
                return;
            }
            TextureFilter::TrackPalette => {
                if ctx.used_textures.is_empty() {
                    ui.weak("No custom or retail textures applied to this track yet.");
                    return;
                }
                ui.label(egui::RichText::new(format!("Used in this track · {}", ctx.used_textures.len())).strong());
                for tex in ctx.used_textures {
                    let label = match tex {
                        TextureDrag::Png(p) => p.file_name().map_or_else(|| p.display().to_string(), |n| n.to_string_lossy().into_owned()),
                        TextureDrag::Retail { stage, texture } => format!("{} #{texture}", stage_label(*stage)),
                    };
                    if let Some(d) = self.row(ui, Dragged::Texture(tex.clone()), label, "Used in this track · click to preview or right-click to apply".into(), None, ctx, action) {
                        *drag = Some(d);
                    }
                }
                return;
            }
            TextureFilter::Recent => {
                let recents = self.recents_textures.clone();
                if recents.is_empty() {
                    ui.weak("No recent textures yet — click or drag a texture to populate.");
                    return;
                }
                for tex in recents {
                    let label = match &tex {
                        TextureDrag::Png(p) => p.file_name().map_or_else(|| p.display().to_string(), |n| n.to_string_lossy().into_owned()),
                        TextureDrag::Retail { stage, texture } => format!("{} #{texture}", stage_label(*stage)),
                    };
                    if let Some(d) = self.row(ui, Dragged::Texture(tex), label, "Recently used texture".into(), None, ctx, action) {
                        *drag = Some(d);
                    }
                }
                return;
            }
            TextureFilter::Favorites => {
                let favs: Vec<String> = self.favorites_textures.iter().cloned().collect();
                if favs.is_empty() {
                    ui.weak("No favorite textures yet — click ★ in the preview or right-click any swatch.");
                    return;
                }
                for key in favs {
                    if let Some(rest) = key.strip_prefix("png:") {
                        let p = PathBuf::from(rest);
                        let label = p.file_name().map_or_else(|| rest.to_string(), |n| n.to_string_lossy().into_owned());
                        if let Some(d) = self.row(ui, Dragged::Texture(TextureDrag::Png(p)), label, "Favorite PNG texture".into(), None, ctx, action) {
                            *drag = Some(d);
                        }
                    } else if let Some(rest) = key.strip_prefix("retail:")
                        && let Some((s, t)) = rest.split_once(':')
                        && let (Ok(stage), Ok(texture)) = (s.parse::<u8>(), t.parse::<u16>())
                    {
                        let label = format!("{} #{texture}", stage_label(stage));
                        if let Some(d) = self.row(ui, Dragged::Texture(TextureDrag::Retail { stage, texture }), label, "Favorite retail texture".into(), None, ctx, action) {
                            *drag = Some(d);
                        }
                    }
                }
                return;
            }
            TextureFilter::Custom => {
                let root = self.root.clone();
                egui::CollapsingHeader::new(egui::RichText::new("Track folder").strong())
                    .id_salt("place_track_custom_tex")
                    .default_open(true)
                    .show(ui, |ui| self.folder(ui, &root, needle, ctx, drag, action));
                self.show_user_places(ui, needle, ctx, drag, action);
                return;
            }
            TextureFilter::All => {}
        }

        // Pinned compact Track Palette strip when textures are in use.
        if !ctx.used_textures.is_empty() && needle.is_empty() && self.tex_venue.is_none() {
            egui::CollapsingHeader::new(egui::RichText::new(format!("Track Palette ({})", ctx.used_textures.len())).strong())
                .id_salt("tex_track_palette_strip")
                .default_open(true)
                .show(ui, |ui| {
                    for tex in ctx.used_textures {
                        let label = match tex {
                            TextureDrag::Png(p) => p.file_name().map_or_else(|| p.display().to_string(), |n| n.to_string_lossy().into_owned()),
                            TextureDrag::Retail { stage, texture } => format!("{} #{texture}", stage_label(*stage)),
                        };
                        if let Some(d) = self.row(ui, Dragged::Texture(tex.clone()), label, "Used in this track".into(), None, ctx, action) {
                            *drag = Some(d);
                        }
                    }
                });
        }

        if self.tex_venue.is_none() {
            let root = self.root.clone();
            egui::CollapsingHeader::new(egui::RichText::new("Track folder").strong())
                .id_salt("place_track")
                .default_open(true)
                .show(ui, |ui| self.folder(ui, &root, needle, ctx, drag, action));
            self.show_user_places(ui, needle, ctx, drag, action);
        }

        egui::CollapsingHeader::new(egui::RichText::new("Retail Stages").strong())
            .id_salt("place_retail")
            .default_open(true)
            .show(ui, |ui| {
                if !self.iso.is_file() {
                    ui.weak("Set Source ISO (the retail GFZE01 ISO) to browse retail textures");
                    return;
                }
                for &stage in gx_track::RETAIL_COURSE_SLOTS {
                    let label = stage_label(stage);
                    if let Some(venue) = self.tex_venue
                        && !label.to_ascii_uppercase().contains(&venue.to_ascii_uppercase())
                    {
                        continue;
                    }
                    if !needle.is_empty() && !label.to_ascii_uppercase().contains(needle) && !format!("{stage:02}").contains(needle) {
                        continue;
                    }
                    let auto_open = self.tex_venue.is_some();
                    let shown = egui::CollapsingHeader::new(label)
                        .id_salt(("retail_stage_textures", stage))
                        .default_open(auto_open)
                        .show(ui, |ui| self.texture_grid(ui, stage, ctx, drag, action));
                    if shown.body_returned.is_some() {
                        self.open_textures(stage);
                    }
                }
            });
    }

    fn show_models_list(
        &mut self,
        ui: &mut egui::Ui,
        needle: &str,
        ctx: &LibraryContext<'_>,
        drag: &mut Option<LibraryDrag>,
        action: &mut Option<LibraryAction>,
    ) {
        match self.model_filter {
            ModelFilter::Placed => {
                if ctx.placed_models.is_empty() {
                    ui.weak("No models placed in this track yet.");
                    return;
                }
                ui.label(egui::RichText::new(format!("Placed in track · {} unique", ctx.placed_models.len())).strong());
                for asset in ctx.placed_models {
                    if !needle.is_empty() && !asset.label().to_ascii_uppercase().contains(needle) {
                        continue;
                    }
                    if let Some(d) = self.row(ui, Dragged::Model(asset.clone()), asset.label(), "Placed in this track · click to preview · right-click for Stamp / Swap".into(), None, ctx, action) {
                        *drag = Some(d);
                    }
                }
                return;
            }
            ModelFilter::Recent => {
                let recents = self.recents_models.clone();
                if recents.is_empty() {
                    ui.weak("No recent models yet — click, stamp, or drag a model to populate.");
                    return;
                }
                for asset in recents {
                    if let Some(d) = self.row(ui, Dragged::Model(asset.clone()), asset.label(), "Recently used model".into(), None, ctx, action) {
                        *drag = Some(d);
                    }
                }
                return;
            }
            ModelFilter::Favorites => {
                let favs: Vec<String> = self.favorites_models.iter().cloned().collect();
                if favs.is_empty() {
                    ui.weak("No favorite models yet — click ★ in the 3D preview or right-click any model.");
                    return;
                }
                for key in favs {
                    if let Some(rel) = key.strip_prefix("glb:") {
                        let asset = Asset::Glb(rel.to_string());
                        if let Some(d) = self.row(ui, Dragged::Model(asset.clone()), asset.label(), "Favorite glTF model".into(), None, ctx, action) {
                            *drag = Some(d);
                        }
                    } else if let Some(rest) = key.strip_prefix("retail:")
                        && let Some((s, m)) = rest.split_once(':')
                        && let Ok(stage) = s.parse::<u8>()
                    {
                        let asset = Asset::Retail { stage, model: m.to_string() };
                        if let Some(d) = self.row(ui, Dragged::Model(asset.clone()), asset.label(), "Favorite retail model".into(), None, ctx, action) {
                            *drag = Some(d);
                        }
                    }
                }
                return;
            }
            ModelFilter::Custom => {
                let root = self.root.clone();
                egui::CollapsingHeader::new(egui::RichText::new("Track folder").strong())
                    .id_salt("place_track_custom_glb")
                    .default_open(true)
                    .show(ui, |ui| self.folder(ui, &root, needle, ctx, drag, action));
                self.show_user_places(ui, needle, ctx, drag, action);
                return;
            }
            ModelFilter::VenueBg => {
                let pal = crate::theme::palette(ui.ctx());
                ui.label(egui::RichText::new("Venue BG Archives & Living Creatures").strong().color(pal.accent));
                for venue in gx_track::atmosphere::VENUES {
                    let preset = venue.preset();
                    let stem = preset.bg_archive;
                    let header = egui::CollapsingHeader::new(format!("{} ({stem})", preset.label))
                        .id_salt(("bg_archive", stem))
                        .default_open(stem == "bg_san" || stem == "bg_big");
                    header.show(ui, |ui| {
                        self.open_bg_archive(stem);
                        match self.bg_archives.get(stem) {
                            None => {
                                ui.spinner();
                            }
                            Some(Err(e)) => {
                                ui.colored_label(egui::Color32::LIGHT_RED, e.clone());
                            }
                            Some(Ok((_, list))) => {
                                let list = list.clone();
                                let mut shown = 0usize;
                                let mut clicked_bg: Option<Asset> = None;
                                for (name, skinned) in &list {
                                    if !needle.is_empty() && !name.to_ascii_uppercase().contains(needle) {
                                        continue;
                                    }
                                    shown += 1;
                                    let is_creature = {
                                        let u = name.to_ascii_uppercase();
                                        u.contains("FISH") || u.contains("BIRD") || u.contains("WORM") || u.contains("CREATURE")
                                    };
                                    let bg_asset = Asset::Retail { stage: 0, model: format!("{stem}/{name}") };
                                    let selected = self.preview.as_ref() == Some(&bg_asset);
                                    let text = if is_creature {
                                        egui::RichText::new(format!("{name} [Creature]")).small().color(pal.accent)
                                    } else if *skinned {
                                        egui::RichText::new(format!("{name} [Skinned]")).small().color(pal.muted)
                                    } else {
                                        egui::RichText::new(name).small()
                                    };
                                    if ui
                                        .add(egui::Button::selectable(selected, text).wrap())
                                        .on_hover_text("Click to inspect in 3D preview")
                                        .clicked()
                                    {
                                        clicked_bg = Some(bg_asset);
                                    }
                                }
                                if let Some(a) = clicked_bg {
                                    self.select_model_preview(a);
                                }
                                if shown == 0 {
                                    ui.weak("No matches.");
                                }
                            }
                        }
                    });
                }
                return;
            }
            ModelFilter::All => {}
        }

        let root = self.root.clone();
        egui::CollapsingHeader::new(egui::RichText::new("Track folder").strong())
            .id_salt("place_track")
            .default_open(true)
            .show(ui, |ui| self.folder(ui, &root, needle, ctx, drag, action));
        self.show_user_places(ui, needle, ctx, drag, action);

        egui::CollapsingHeader::new(egui::RichText::new("Retail").strong())
            .id_salt("place_retail")
            .default_open(self.retail_open)
            .show(ui, |ui| {
                if !self.iso.is_file() {
                    ui.weak("Set Source ISO (the retail GFZE01 ISO) to browse retail models");
                    return;
                }
                let trait_filtering = self.trait_coli || self.trait_paired || self.trait_moving;
                if self.category.is_some() || !needle.is_empty() || trait_filtering {
                    self.sweep_names();
                    let matches = self.matches_filtered(self.category, needle, |m| self.model_matches_traits(m));
                    let more = if matches.len() >= MAX_MATCHES { "+" } else { "" };
                    ui.label(egui::RichText::new(format!("Matches · {}{more}", matches.len())).strong());
                    if !self.names_complete() {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.small(format!("reading stage names… {} left", self.names_pending));
                        });
                    }
                    self.render_catalog_items(ui, &matches, true, ctx, drag, action);
                    return;
                }
                for &stage in gx_track::RETAIL_COURSE_SLOTS {
                    let shown = egui::CollapsingHeader::new(stage_label(stage))
                        .id_salt(("retail_stage", stage))
                        .show(ui, |ui| {
                            if let Some(error) = self.stage_errors.get(&stage) {
                                ui.colored_label(egui::Color32::LIGHT_RED, error);
                            }
                            if self.catalog(stage).is_none() && !self.stage_errors.contains_key(&stage) {
                                ui.spinner();
                            }
                            let models: Vec<(u8, CatalogModel)> = self
                                .catalog(stage)
                                .map(|c| c.iter().cloned().map(|m| (stage, m)).collect())
                                .unwrap_or_default();
                            if models.len() > 8 {
                                // Group into clean category subfolders inside each retail stage.
                                let mut grouped: Vec<(&'static str, Vec<(u8, CatalogModel)>)> = Vec::new();
                                for cat in crate::categories::CATEGORIES {
                                    let items: Vec<(u8, CatalogModel)> = models
                                        .iter()
                                        .filter(|(_, m)| cat.matches(&m.name))
                                        .cloned()
                                        .collect();
                                    if !items.is_empty() {
                                        grouped.push((cat.name, items));
                                    }
                                }
                                let other: Vec<(u8, CatalogModel)> = models
                                    .iter()
                                    .filter(|(_, m)| !crate::categories::CATEGORIES.iter().any(|c| c.matches(&m.name)))
                                    .cloned()
                                    .collect();
                                if !other.is_empty() {
                                    grouped.push(("Other", other));
                                }
                                for (folder_name, items) in grouped {
                                    egui::CollapsingHeader::new(format!("📁 {folder_name} ({})", items.len()))
                                        .id_salt(("retail_stage_sub", stage, folder_name))
                                        .show(ui, |ui| self.render_catalog_items(ui, &items, false, ctx, drag, action));
                                }
                            } else {
                                self.render_catalog_items(ui, &models, false, ctx, drag, action);
                            }
                        });
                    if shown.body_returned.is_some() {
                        self.open_stage(stage);
                    }
                }
            });
    }

    fn render_catalog_items(
        &mut self,
        ui: &mut egui::Ui,
        items: &[(u8, CatalogModel)],
        show_stage: bool,
        ctx: &LibraryContext<'_>,
        drag: &mut Option<LibraryDrag>,
        action: &mut Option<LibraryAction>,
    ) {
        if self.model_grid_view {
            ui.horizontal_wrapped(|ui| {
                for (stage, m) in items {
                    let asset = Asset::Retail { stage: *stage, model: m.name.clone() };
                    let selected = self.preview.as_ref() == Some(&asset) || ctx.equipped_model == Some(&asset);
                    let mut badges = m.badge_summary();
                    let mut hint = m.detail_hint();
                    if let Some(hit) = gx_track::name_rules::inspect_model_name(&m.name, gx_track::atmosphere::Venue::SlotDefault) {
                        let tag = format!("[{}]", hit.rule.category.badge());
                        if badges.is_empty() {
                            badges = tag;
                        } else {
                            badges = format!("{badges} {tag}");
                        }
                        hint = format!("{hint}\n⚡ Engine hook: {}", hit.rule.detail);
                    }
                    let title = if badges.is_empty() {
                        format!("{}\n{:.0}×{:.0}×{:.0}", m.name, m.size[0], m.size[1], m.size[2])
                    } else {
                        format!("{}\n{badges}", m.name)
                    };
                    let btn = egui::Button::selectable(selected, egui::RichText::new(title).small())
                        .min_size(egui::vec2(128.0, 38.0));
                    let resp = ui.add(btn).on_hover_text(hint);
                    if resp.clicked() {
                        self.select_model_preview(asset.clone());
                    }
                    if resp.drag_started_by(egui::PointerButton::Primary) {
                        self.note_recent_model(&asset);
                        *drag = Some(LibraryDrag { item: Dragged::Model(asset.clone()), replace: false });
                    }
                    resp.context_menu(|ui| {
                        if ui.button("✏ Equip Stamp Brush (B)").clicked() {
                            self.note_recent_model(&asset);
                            *action = Some(LibraryAction::EquipStamp(asset.clone()));
                            ui.close();
                        }
                        if ui.add_enabled(ctx.has_selected_objects, egui::Button::new("Swap selected objects")).clicked() {
                            self.note_recent_model(&asset);
                            *action = Some(LibraryAction::SwapSelectedModels(asset.clone()));
                            ui.close();
                        }
                    });
                }
            });
            return;
        }
        for (stage, m) in items {
            let asset = Asset::Retail { stage: *stage, model: m.name.clone() };
            let mut badges = m.badge_summary();
            let mut hint = m.detail_hint();
            if let Some(hit) = gx_track::name_rules::inspect_model_name(&m.name, gx_track::atmosphere::Venue::SlotDefault) {
                let tag = format!("[{}]", hit.rule.category.badge());
                if badges.is_empty() {
                    badges = tag;
                } else {
                    badges = format!("{badges} {tag}");
                }
                hint = format!("{hint}\n⚡ Engine hook: {}", hit.rule.detail);
            }
            let tail = if show_stage {
                stage_label(*stage)
            } else {
                format!("{:.0}×{:.0}×{:.0}", m.size[0], m.size[1], m.size[2])
            };
            let label = if badges.is_empty() {
                format!("{}  ·  {tail}", m.name)
            } else {
                format!("{}  {badges}  ·  {tail}", m.name)
            };
            if let Some(d) = self.row(ui, Dragged::Model(asset), label, hint, None, ctx, action) {
                *drag = Some(d);
            }
        }
    }

    fn show_user_places(
        &mut self,
        ui: &mut egui::Ui,
        needle: &str,
        ctx: &LibraryContext<'_>,
        drag: &mut Option<LibraryDrag>,
        action: &mut Option<LibraryAction>,
    ) {
        let mut remove = None;
        for place in places(ui.ctx()) {
            let name = place.file_name().map_or_else(|| place.display().to_string(), |n| n.to_string_lossy().into_owned());
            let header = egui::CollapsingHeader::new(egui::RichText::new(format!("📂 {name}")).strong())
                .id_salt(("place", &place))
                .show(ui, |ui| self.folder(ui, &place, needle, ctx, drag, action));
            header.header_response.on_hover_text(place.display().to_string()).context_menu(|ui| {
                if ui.button("Remove from Places").clicked() {
                    remove = Some(place.clone());
                    ui.close();
                }
            });
        }
        if let Some(place) = remove {
            let list: Vec<PathBuf> = places(ui.ctx()).into_iter().filter(|p| *p != place).collect();
            set_places(ui.ctx(), &list);
        }
    }

    /// Stage `stage`'s textures as a grid of draggable, right-clickable tiles.
    fn texture_grid(
        &mut self,
        ui: &mut egui::Ui,
        stage: u8,
        ctx: &LibraryContext<'_>,
        drag: &mut Option<LibraryDrag>,
        action: &mut Option<LibraryAction>,
    ) {
        let tiles = match self.textures.get(&stage) {
            None => {
                ui.spinner();
                return;
            }
            Some(Err(error)) => {
                ui.colored_label(egui::Color32::LIGHT_RED, error.clone());
                return;
            }
            Some(Ok(tiles)) => tiles.clone(),
        };
        let side = self.tile_size;
        let needle = self.search.to_ascii_uppercase();
        let cat_filter = self.tex_category;
        let filtered: Vec<_> = tiles
            .into_iter()
            .filter(|tile| {
                if let Some(cat) = cat_filter
                    && tile.purpose != cat
                {
                    return false;
                }
                if !needle.is_empty() {
                    let hit = tile.purpose.to_ascii_uppercase().contains(&needle)
                        || tile.used_by.to_ascii_uppercase().contains(&needle)
                        || format!("#{}", tile.index).contains(&needle);
                    if !hit {
                        return false;
                    }
                }
                true
            })
            .collect();
        if filtered.is_empty() {
            ui.weak("No textures match this category/search filter.");
            return;
        }
        ui.horizontal_wrapped(|ui| {
            for tile in filtered {
                let tex = TextureDrag::Retail { stage, texture: tile.index };
                let is_fav = self.favorites_textures.contains(&texture_key(&tex));
                let is_selected = self
                    .preview_texture
                    .as_ref()
                    .is_some_and(|(t, s)| *s == stage && t.index == tile.index)
                    || ctx.equipped_texture == Some(&tex);
                let short_name = if tile.used_by.is_empty() {
                    tile.purpose.to_string()
                } else {
                    tile.used_by.clone()
                };
                let name_tag = if tile.used_by.is_empty() {
                    format!("{} (#{})", tile.purpose, tile.index)
                } else {
                    format!("{} · {} (#{})", tile.purpose, tile.used_by, tile.index)
                };
                let hint = format!(
                    "{name_tag}\n{}×{} {}{}",
                    tile.width,
                    tile.height,
                    format_name(tile.format),
                    if is_fav { " · ★" } else { "" },
                );
                let image = ui
                    .vertical(|ui| {
                        ui.set_max_width(side + 4.0);
                        let img = ui
                            .add(egui::Image::new(&tile.handle).fit_to_exact_size(egui::vec2(side, side)).sense(egui::Sense::click_and_drag()))
                            .on_hover_text(&hint);
                        ui.add(egui::Label::new(egui::RichText::new(&short_name).size(9.5).weak()).truncate())
                            .on_hover_text(&hint);
                        img
                    })
                    .inner;
                if is_selected {
                    ui.painter().rect_stroke(image.rect, 2.0_f32, egui::Stroke::new(2.0_f32, egui::Color32::from_rgb(90, 200, 255)), egui::StrokeKind::Outside);
                } else if is_fav {
                    ui.painter().rect_stroke(image.rect, 2.0_f32, egui::Stroke::new(1.5_f32, egui::Color32::from_rgb(245, 200, 70)), egui::StrokeKind::Outside);
                }
                if image.clicked() {
                    self.preview_png = None;
                    self.preview_texture = Some((tile.clone(), stage));
                }
                if image.double_clicked() && self.selected_part.is_some() {
                    self.preview_png = None;
                    self.preview_texture = Some((tile.clone(), stage));
                    self.replace_selected_part_with(&tex);
                }
                if image.drag_started_by(egui::PointerButton::Primary) {
                    self.note_recent_texture(&tex);
                    *drag = Some(LibraryDrag { item: Dragged::Texture(tex.clone()), replace: false });
                }
                image.context_menu(|ui| {
                    if let Some(part) = self.selected_part {
                        if ui
                            .button(format!("Replace Part #{} with this texture", part + 1))
                            .clicked()
                        {
                            self.preview_png = None;
                            self.preview_texture = Some((tile.clone(), stage));
                            self.replace_selected_part_with(&tex);
                            ui.close();
                        }
                        if let Some(cur) = self.current_preview_texture_drag()
                            && ui
                                .button(format!("Replace Part #{} with current selection", part + 1))
                                .clicked()
                        {
                            self.replace_selected_part_with(&cur);
                            ui.close();
                        }
                        ui.separator();
                    }
                    if ui.button("✏ Equip Paint Brush (B)").clicked() {
                        self.note_recent_texture(&tex);
                        *action = Some(LibraryAction::EquipPaintBrush(tex.clone()));
                        ui.close();
                    }
                    if ui.button("Apply to Road").clicked() {
                        self.note_recent_texture(&tex);
                        *action = Some(LibraryAction::ApplyRoadTexture(tex.clone()));
                        ui.close();
                    }
                    if ui.button("Apply to Barriers").clicked() {
                        self.note_recent_texture(&tex);
                        *action = Some(LibraryAction::ApplyBarrierTexture(tex.clone()));
                        ui.close();
                    }
                    if ui.add_enabled(ctx.has_selected_mesh, egui::Button::new("Apply to Selected Mesh")).clicked() {
                        self.note_recent_texture(&tex);
                        *action = Some(LibraryAction::ApplySelectedMeshTexture(tex.clone()));
                        ui.close();
                    }
                    if ui.add_enabled(ctx.has_marked_stretch, egui::Button::new("Paint Marked Stretch")).clicked() {
                        self.note_recent_texture(&tex);
                        *action = Some(LibraryAction::PaintMarkedStretch(tex.clone()));
                        ui.close();
                    }
                    let key = texture_key(&tex);
                    let fav_label = if self.favorites_textures.contains(&key) { "Remove ★ Favorite" } else { "Add ★ Favorite" };
                    if ui.button(fav_label).clicked() {
                        if !self.favorites_textures.remove(&key) {
                            self.favorites_textures.insert(key);
                        }
                        ui.close();
                    }
                });
            }
        });
    }

    fn draw_checkerboard(painter: &egui::Painter, rect: egui::Rect) {
        let cell = 10.0;
        let c0 = egui::Color32::from_rgb(38, 40, 48);
        let c1 = egui::Color32::from_rgb(56, 60, 70);
        let mut y = rect.min.y;
        let mut row = 0usize;
        while y < rect.max.y {
            let mut x = rect.min.x;
            let mut col = row % 2;
            while x < rect.max.x {
                let r = egui::Rect::from_min_max(
                    egui::pos2(x, y),
                    egui::pos2((x + cell).min(rect.max.x), (y + cell).min(rect.max.y)),
                );
                painter.rect_filled(r, 0.0, if col % 2 == 0 { c0 } else { c1 });
                x += cell;
                col += 1;
            }
            y += cell;
            row += 1;
        }
    }

    fn texture_preview_pane(
        &mut self,
        ui: &mut egui::Ui,
        canvas_h: f32,
        ctx: &LibraryContext<'_>,
        action: &mut Option<LibraryAction>,
    ) {
        let pal = crate::theme::palette(ui.ctx());
        let radius = egui::CornerRadius::same(pal.radius);
        egui::Frame::NONE
            .fill(pal.panel)
            .stroke(egui::Stroke::new(1.0_f32, pal.border))
            .corner_radius(radius)
            .inner_margin(egui::Margin::same(8))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                let active_tex: Option<(TextureDrag, Option<egui::TextureHandle>, f32, String, String)> =
                    if let Some((tile, stage)) = &self.preview_texture {
                        let title = if tile.used_by.is_empty() {
                            format!("{} #{}", tile.purpose, tile.index)
                        } else {
                            format!("{} (#{})", tile.used_by, tile.index)
                        };
                        let meta = format!("{} · {}×{} px", stage_label(*stage), tile.width, tile.height);
                        Some((
                            TextureDrag::Retail { stage: *stage, texture: tile.index },
                            Some(tile.handle.clone()),
                            f32::from(tile.width) / f32::from(tile.height.max(1)),
                            title,
                            meta,
                        ))
                    } else if let Some((path, handle)) = &self.preview_png {
                        let name = path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned());
                        let (aspect, meta) = handle.as_ref().map_or_else(
                            || (1.0, "PNG".to_string()),
                            |h| {
                                let s = h.size();
                                (s[0] as f32 / s[1].max(1) as f32, format!("PNG · {}×{} px", s[0], s[1]))
                            },
                        );
                        Some((TextureDrag::Png(path.clone()), handle.clone(), aspect, name, meta))
                    } else {
                        None
                    };

                let Some((tex, handle, aspect, title, meta)) = active_tex else {
                    ui.horizontal(|ui| {
                        let arrow = if self.tex_preview_open { "▾" } else { "▸" };
                        if ui.add(egui::Button::selectable(false, egui::RichText::new(format!("{arrow} Preview")).small().color(pal.accent))).clicked() {
                            self.tex_preview_open = !self.tex_preview_open;
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.small_button("↗").on_hover_text("Pop out texture preview").clicked() {
                                self.tex_popout_open = true;
                            }
                        });
                    });
                    if !self.tex_preview_open {
                        return;
                    }
                    let canvas_w = ui.available_width().max(48.0);
                    let (rect, _) = ui.allocate_exact_size(egui::vec2(canvas_w, canvas_h), egui::Sense::hover());
                    ui.painter().rect_filled(rect, radius, pal.bg);
                    ui.painter().rect_stroke(rect, radius, egui::Stroke::new(1.0_f32, pal.border), egui::StrokeKind::Inside);
                    ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, "click a swatch", egui::TextStyle::Small.resolve(ui.style()), pal.muted);
                    return;
                };

                ui.horizontal(|ui| {
                    let key = texture_key(&tex);
                    let mut fav = self.favorites_textures.contains(&key);
                    let arrow = if self.tex_preview_open { "▾" } else { "▸" };
                    if ui.small_button(arrow).on_hover_text("Collapse or expand preview").clicked() {
                        self.tex_preview_open = !self.tex_preview_open;
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let pop_lbl = if ui.available_width() < 150.0 { "↗" } else { "Pop out ↗" };
                        if ui.small_button(pop_lbl).on_hover_text("Pop out texture preview into a movable window").clicked() {
                            self.tex_popout_open = true;
                        }
                        if ui.toggle_value(&mut fav, egui::RichText::new("★").small()).on_hover_text("Favorite").clicked() {
                            if fav {
                                self.favorites_textures.insert(key);
                            } else {
                                self.favorites_textures.remove(&key);
                            }
                            self.save_favorites(ui.ctx());
                        }
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            ui.add(egui::Label::new(egui::RichText::new(&title).strong().small()).wrap())
                                .on_hover_text(format!("{title} — {meta}"));
                        });
                    });
                });
                if !self.tex_preview_open {
                    return;
                }
                ui.add_space(4.0);
                let canvas_w = ui.available_width().max(60.0);
                let (rect, _) = ui.allocate_exact_size(egui::vec2(canvas_w, canvas_h), egui::Sense::hover());
                ui.painter().rect_filled(rect, radius, pal.bg);
                ui.painter().rect_stroke(rect, radius, egui::Stroke::new(1.0_f32, pal.border), egui::StrokeKind::Inside);
                let inner = rect.shrink(8.0);
                let max_w = inner.width().max(8.0);
                let max_h = inner.height().max(8.0);
                let size = if self.tex_tile_2x2 {
                    let side = max_w.min(max_h);
                    egui::vec2(side, side)
                } else if aspect >= max_w / max_h {
                    egui::vec2(max_w, (max_w / aspect).max(1.0))
                } else {
                    egui::vec2((max_h * aspect).max(1.0), max_h)
                };
                let image_rect = egui::Rect::from_center_size(inner.center(), size);
                if self.tex_checker_alpha {
                    Self::draw_checkerboard(ui.painter(), image_rect);
                }
                if let Some(h) = &handle {
                    if self.tex_tile_2x2 {
                        let half = size * 0.5;
                        for gy in 0..2 {
                            for gx in 0..2 {
                                let sub = egui::Rect::from_min_size(
                                    image_rect.min + egui::vec2(gx as f32 * half.x, gy as f32 * half.y),
                                    half,
                                );
                                ui.painter().image(h.id(), sub, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), egui::Color32::WHITE);
                            }
                        }
                    } else {
                        ui.painter().image(h.id(), image_rect, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), egui::Color32::WHITE);
                    }
                } else {
                    ui.painter().text(image_rect.center(), egui::Align2::CENTER_CENTER, "loading…", egui::TextStyle::Small.resolve(ui.style()), pal.muted);
                }
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    ui.toggle_value(&mut self.tex_tile_2x2, egui::RichText::new("2×2").small())
                        .on_hover_text("Preview seamless 2×2 tiling");
                    ui.toggle_value(&mut self.tex_checker_alpha, egui::RichText::new("Alpha").small())
                        .on_hover_text("Show checkerboard behind transparent pixels");
                    ui.add(egui::Label::new(egui::RichText::new(&meta).small().color(pal.muted)).wrap());
                });
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    if let Some(part) = self.selected_part
                        && ui
                            .small_button(format!("Replace Part #{}", part + 1))
                            .on_hover_text("Apply this texture to the selected surface/part of the previewed 3D object")
                            .clicked()
                    {
                        self.replace_selected_part_with(&tex);
                    }
                    if ui.small_button("Road").on_hover_text("Replace this track's main road texture").clicked() {
                        self.note_recent_texture(&tex);
                        *action = Some(LibraryAction::ApplyRoadTexture(tex.clone()));
                    }
                    if ui.small_button("Barriers").on_hover_text("Replace this track's barrier texture").clicked() {
                        self.note_recent_texture(&tex);
                        *action = Some(LibraryAction::ApplyBarrierTexture(tex.clone()));
                    }
                    let armed = ctx.equipped_texture == Some(&tex);
                    if ui.selectable_label(armed, egui::RichText::new("Brush (B)").small()).on_hover_text("Equip Texture Paint Brush and click on road in 3D").clicked() {
                        self.note_recent_texture(&tex);
                        *action = Some(LibraryAction::EquipPaintBrush(tex.clone()));
                    }
                    if ui.add_enabled(ctx.has_selected_mesh, egui::Button::new("Mesh").small()).on_hover_text("Apply to the selected road design mesh").clicked() {
                        self.note_recent_texture(&tex);
                        *action = Some(LibraryAction::ApplySelectedMeshTexture(tex.clone()));
                    }
                    if ui.add_enabled(ctx.has_marked_stretch, egui::Button::new("Stretch").small()).on_hover_text("Paint across the marked stretch").clicked() {
                        self.note_recent_texture(&tex);
                        *action = Some(LibraryAction::PaintMarkedStretch(tex.clone()));
                    }
                });
            });
    }

    fn model_preview_pane(
        &mut self,
        ui: &mut egui::Ui,
        canvas_h: f32,
        ctx: &LibraryContext<'_>,
        action: &mut Option<LibraryAction>,
    ) {
        let pal = crate::theme::palette(ui.ctx());
        let radius = egui::CornerRadius::same(pal.radius);
        egui::Frame::NONE
            .fill(pal.panel)
            .stroke(egui::Stroke::new(1.0_f32, pal.border))
            .corner_radius(radius)
            .inner_margin(egui::Margin::same(8))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                let Some(asset) = self.preview.clone() else {
                    ui.horizontal(|ui| {
                        let arrow = if self.model_preview_open { "▾" } else { "▸" };
                        if ui.add(egui::Button::selectable(false, egui::RichText::new(format!("{arrow} Preview")).small().color(pal.accent))).clicked() {
                            self.model_preview_open = !self.model_preview_open;
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.small_button("↗").on_hover_text("Pop out 3D preview").clicked() {
                                self.model_popout_open = true;
                            }
                        });
                    });
                    if !self.model_preview_open {
                        return;
                    }
                    let canvas_w = ui.available_width().max(48.0);
                    let (rect, _) = ui.allocate_exact_size(egui::vec2(canvas_w, canvas_h), egui::Sense::hover());
                    ui.painter().rect_filled(rect, radius, pal.bg);
                    ui.painter().rect_stroke(rect, radius, egui::Stroke::new(1.0_f32, pal.border), egui::StrokeKind::Inside);
                    ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, "click a model", egui::TextStyle::Small.resolve(ui.style()), pal.muted);
                    return;
                };

                let asset_label = asset.label();
                ui.horizontal(|ui| {
                    let key = model_key(&asset);
                    let mut fav = self.favorites_models.contains(&key);
                    let arrow = if self.model_preview_open { "▾" } else { "▸" };
                    if ui.small_button(arrow).on_hover_text("Collapse or expand preview").clicked() {
                        self.model_preview_open = !self.model_preview_open;
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let pop_lbl = if ui.available_width() < 150.0 { "↗" } else { "Pop out ↗" };
                        if ui.small_button(pop_lbl).on_hover_text("Pop out 3D preview into a movable window").clicked() {
                            self.model_popout_open = true;
                        }
                        if ui.toggle_value(&mut fav, egui::RichText::new("★").small()).on_hover_text("Favorite").clicked() {
                            if fav {
                                self.favorites_models.insert(key);
                            } else {
                                self.favorites_models.remove(&key);
                            }
                            self.save_favorites(ui.ctx());
                        }
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            ui.add(egui::Label::new(egui::RichText::new(&asset_label).strong().small()).wrap())
                                .on_hover_text(&asset_label);
                        });
                    });
                });
                if !self.model_preview_open {
                    return;
                }
                ui.add_space(4.0);

                let canvas_w = ui.available_width().max(60.0);
                let (rect, response) = ui.allocate_exact_size(egui::vec2(canvas_w, canvas_h), egui::Sense::click_and_drag());
                ui.painter().rect_filled(rect, radius, pal.bg);
                ui.painter().rect_stroke(rect, radius, egui::Stroke::new(1.0_f32, pal.border), egui::StrokeKind::Inside);
                let Some(mesh) = self.mesh(&asset) else {
                    let text = self.failed(&asset).map_or_else(|| "loading…".to_string(), |e| format!("⚠ {e}"));
                    ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, text, egui::TextStyle::Small.resolve(ui.style()), pal.muted);
                    return;
                };
                let base_key = {
                    use std::hash::{Hash, Hasher};
                    let mut h = std::collections::hash_map::DefaultHasher::new();
                    asset.hash(&mut h);
                    self.preview_scale_ref.hash(&mut h);
                    self.preview_bounds.hash(&mut h);
                    h.finish()
                };
                if base_key != self.gl_key {
                    let mut tris = placed_tris(&mesh, [0.0; 3], 0.0, 1.0, None);
                    let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
                    for t in &tris {
                        for v in t.v {
                            for k in 0..3 {
                                lo[k] = lo[k].min(v[k]);
                                hi[k] = hi[k].max(v[k]);
                            }
                        }
                    }
                    if self.preview_scale_ref && lo[0].is_finite() {
                        let offset_x = hi[0] + 6.0;
                        let falcon = blue_falcon_reference_tris(offset_x, lo[1]);
                        for t in &falcon {
                            for v in t.v {
                                for k in 0..3 {
                                    lo[k] = lo[k].min(v[k]);
                                    hi[k] = hi[k].max(v[k]);
                                }
                            }
                        }
                        tris.extend(falcon);
                    }
                    if self.preview_bounds && lo[0].is_finite() {
                        let y = lo[1];
                        let c = [255, 200, 70, 90];
                        let (x0, x1, z0, z1) = (lo[0], hi[0], lo[2], hi[2]);
                        tris.push(crate::scene::Tri { v: [[x0, y, z0], [x1, y, z0], [x1, y, z1]], color: c, decal: false });
                        tris.push(crate::scene::Tri { v: [[x0, y, z0], [x1, y, z1], [x0, y, z1]], color: c, decal: false });
                    }
                    self.camera = Camera::framing(lo, hi);
                    self.gl.set(base_key, &tris);
                    self.gl_key = base_key;
                }
                let focused = ui.ctx().input(|i| i.viewport().focused.unwrap_or(true));
                if self.preview_spin && focused && !response.dragged() {
                    self.camera.orbit(0.6, 0.0);
                    ui.ctx().request_repaint_after(std::time::Duration::from_millis(16));
                }
                let inner_gl = rect.shrink(1.0);
                // Click on the 3D model to pick a surface/part.
                let subs_opt = self.textured_meshes.get(&asset).cloned();
                if response.clicked()
                    && let Some(pos) = response.interact_pointer_pos()
                    && let Some(subs) = &subs_opt
                {
                    self.selected_part = pick_submesh(subs, &self.camera, inner_gl, pos);
                }
                if response.dragged() {
                    let d = response.drag_delta();
                    self.camera.orbit(d.x, d.y);
                }
                if response.hovered() {
                    let scroll = ui.input(|i| i.smooth_scroll_delta.y);
                    if scroll != 0.0 {
                        self.camera.zoom((1.0 - scroll * 0.002).clamp(0.8, 1.25));
                    }
                }
                response.context_menu(|ui| {
                    if let Some(part) = self.selected_part {
                        if let Some(cur) = self.current_preview_texture_drag()
                            && ui.button(format!("Replace Part #{} with current texture", part + 1)).clicked()
                        {
                            self.replace_selected_part_with(&cur);
                            ui.close();
                        }
                        if ui.button("Clear part selection").clicked() {
                            self.selected_part = None;
                            ui.close();
                        }
                    } else {
                        ui.weak("Click a surface on the model to select a part");
                    }
                    if self.part_texture_overrides.keys().any(|(a, _)| a == &asset)
                        && ui.button("Reset replaced textures").clicked()
                    {
                        self.part_texture_overrides.retain(|(a, _), _| a != &asset);
                        self.part_override_rev = self.part_override_rev.wrapping_add(1);
                        ui.close();
                    }
                });

                ui.painter().add(self.gl.callback(inner_gl, &self.camera));
                if let Some(subs) = &subs_opt {
                    let tex_key = {
                        use std::hash::{Hash, Hasher};
                        let mut h = std::collections::hash_map::DefaultHasher::new();
                        base_key.hash(&mut h);
                        self.selected_part.hash(&mut h);
                        self.part_override_rev.hash(&mut h);
                        h.finish()
                    };
                    if !self.tex_view.has(tex_key) {
                        self.tex_view.set(tex_key, submeshes_to_batches(subs, &asset, self.selected_part, &self.part_texture_overrides));
                    }
                    if !self.tex_view.failed() {
                        ui.painter().add(self.tex_view.callback(inner_gl, &self.camera));
                    }
                    // Basic part/surface selection chips.
                    if !subs.is_empty() {
                        ui.add_space(4.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.label(egui::RichText::new("Parts:").small().color(pal.muted));
                            if ui.selectable_label(self.selected_part.is_none(), egui::RichText::new("All").small()).clicked() {
                                self.selected_part = None;
                            }
                            for idx in 0..subs.len().min(12) {
                                let has_ov = self.part_texture_overrides.contains_key(&(asset.clone(), idx));
                                let lbl = if has_ov { format!("P{}*", idx + 1) } else { format!("P{}", idx + 1) };
                                if ui
                                    .selectable_label(self.selected_part == Some(idx), egui::RichText::new(lbl).small())
                                    .on_hover_text("Select this surface/part, then double-click a texture to replace it")
                                    .clicked()
                                {
                                    self.selected_part = Some(idx);
                                }
                            }
                            if subs.len() > 12 {
                                ui.weak(format!("+{}", subs.len() - 12));
                            }
                        });
                    }
                }
                ui.add_space(4.0);
                let tris_count = mesh.len();
                ui.horizontal_wrapped(|ui| {
                    ui.toggle_value(&mut self.preview_scale_ref, egui::RichText::new("Scale").small())
                        .on_hover_text("Show Blue Falcon (~5×2×9 u) beside the model for scale reference");
                    ui.toggle_value(&mut self.preview_bounds, egui::RichText::new("Bounds").small())
                        .on_hover_text("Show bounding box around the model");
                    ui.toggle_value(&mut self.preview_spin, egui::RichText::new("Spin").small())
                        .on_hover_text("Auto-rotate turntable");
                    ui.label(egui::RichText::new(format!("{tris_count} tris")).small().color(pal.muted));
                });
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    let armed = ctx.equipped_model == Some(&asset);
                    if ui.selectable_label(armed, egui::RichText::new("Stamp (B)").small()).on_hover_text("Equip Stamp Brush: click in 3D to place copies ([ ] rotate, - = scale, A align, R randomize)").clicked() {
                        self.note_recent_model(&asset);
                        *action = Some(LibraryAction::EquipStamp(asset.clone()));
                    }
                    if ui.small_button("Place").on_hover_text("Place one copy at the cursor / road").clicked() {
                        self.note_recent_model(&asset);
                        *action = Some(LibraryAction::PlaceModel(asset.clone()));
                    }
                    if ui.add_enabled(ctx.has_selected_objects, egui::Button::new("Swap").small()).on_hover_text("Replace selected object(s)").clicked() {
                        self.note_recent_model(&asset);
                        *action = Some(LibraryAction::SwapSelectedModels(asset.clone()));
                    }
                });
            });
    }

    /// Separate floating pop-out windows for 3D Assets, Textures, and the compact Portable Directory.
    /// Each uses native `egui::Window` chrome scaled to 3/4 title-bar size and shrinks down to 1"×1" (~96×96 px).
    pub fn popout_window(&mut self, ctx: &egui::Context) {
        if self.model_popout_open {
            self.show_model_popout(ctx);
        }
        if self.tex_popout_open {
            self.show_texture_popout(ctx);
        }
        if self.portable_dir_open {
            self.show_portable_directory(ctx);
        }
    }

    fn compact_window_title(ctx: &egui::Context, win_id: egui::Id, full_title: &str) -> String {
        let prev_w = ctx.memory(|m| m.area_rect(win_id).map(|r| r.width())).unwrap_or(460.0);
        let max_chars = ((prev_w - 42.0).max(24.0) / 7.0) as usize;
        if full_title.chars().count() > max_chars && max_chars >= 4 {
            let mut s: String = full_title.chars().take(max_chars - 1).collect();
            s.push('…');
            s
        } else if max_chars < 4 {
            "…".into()
        } else {
            full_title.to_string()
        }
    }

    fn push_popout_style(ctx: &egui::Context) -> Arc<egui::Style> {
        let prev_style = ctx.style();
        let mut pop_style = (*prev_style).clone();
        if let Some(h) = pop_style.text_styles.get_mut(&egui::TextStyle::Heading) {
            h.size = (h.size * 0.75).max(8.0);
        }
        pop_style.spacing.interact_size.y = (pop_style.spacing.interact_size.y * 0.75).max(12.0);
        pop_style.spacing.window_margin = egui::Margin::same(6);
        ctx.set_style(pop_style);
        prev_style
    }

    fn show_model_popout(&mut self, ctx: &egui::Context) {
        let mut open = self.model_popout_open;
        let mut dock_now = false;
        let full_title = self
            .preview
            .as_ref()
            .map_or_else(|| "Asset Preview".into(), |a| format!("Asset — {}", a.label()));
        let win_id = egui::Id::new("gx_asset_popout_window");
        let title = Self::compact_window_title(ctx, win_id, &full_title);
        let prev_style = Self::push_popout_style(ctx);

        egui::Window::new(title)
            .id(win_id)
            .open(&mut open)
            .resizable(true)
            .min_size(egui::vec2(96.0, 96.0))
            .default_size(egui::vec2(420.0, 380.0))
            .show(ctx, |ui| {
                ui.set_style((*prev_style).clone());
                let compact = ui.available_width() < 170.0 || ui.available_height() < 120.0;
                if !compact {
                    ui.horizontal_wrapped(|ui| {
                        ui.toggle_value(&mut self.preview_scale_ref, egui::RichText::new("Scale").small());
                        ui.toggle_value(&mut self.preview_bounds, egui::RichText::new("Bounds").small());
                        ui.toggle_value(&mut self.preview_spin, egui::RichText::new("Spin").small());
                        if ui.small_button("Dir ↗").on_hover_text("Toggle compact portable directory").clicked() {
                            self.portable_dir_open = !self.portable_dir_open;
                        }
                        if ui.small_button("Dock ↙").on_hover_text("Return preview to the left bar").clicked() {
                            dock_now = true;
                        }
                    });
                }
                let Some(asset) = self.preview.clone() else {
                    let avail = ui.available_size().max(egui::vec2(32.0, 32.0));
                    let (rect, _) = ui.allocate_exact_size(avail, egui::Sense::hover());
                    ui.painter().rect_filled(rect, 4.0, crate::theme::SURFACE_BG);
                    ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, "No model selected", egui::FontId::proportional(12.0), egui::Color32::GRAY);
                    return;
                };
                let subs_opt = self.textured_meshes.get(&asset).cloned();
                let part_bar_h = if !compact && subs_opt.as_ref().is_some_and(|s| !s.is_empty()) { 24.0 } else { 0.0 };
                let avail = egui::vec2(ui.available_width(), (ui.available_height() - part_bar_h).max(32.0)).max(egui::vec2(32.0, 32.0));
                let (rect, resp) = ui.allocate_exact_size(avail, egui::Sense::click_and_drag());
                ui.painter().rect_filled(rect, 4.0, crate::theme::SURFACE_BG);
                if let Some(mesh) = self.mesh(&asset) {
                    let base_key = {
                        use std::hash::{Hash, Hasher};
                        let mut h = std::collections::hash_map::DefaultHasher::new();
                        asset.hash(&mut h);
                        self.preview_scale_ref.hash(&mut h);
                        self.preview_bounds.hash(&mut h);
                        h.finish()
                    };
                    if base_key != self.popout_gl_key {
                        let mut tris = crate::asset_browser::placed_tris(&mesh, [0.0; 3], 0.0, 1.0, None);
                        let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
                        for t in &tris {
                            for v in t.v {
                                for k in 0..3 {
                                    lo[k] = lo[k].min(v[k]);
                                    hi[k] = hi[k].max(v[k]);
                                }
                            }
                        }
                        if self.preview_scale_ref {
                            let offset_x = hi[0] + 6.0;
                            tris.extend(blue_falcon_reference_tris(offset_x, lo[1]));
                            hi[0] = hi[0].max(offset_x + 3.0);
                        }
                        self.popout_camera = Camera::framing(lo, hi);
                        self.popout_gl.set(base_key, &tris);
                        self.popout_gl_key = base_key;
                    }
                    let focused = ctx.input(|i| i.viewport().focused.unwrap_or(true));
                    if self.preview_spin && focused && !resp.dragged() {
                        self.popout_camera.orbit(0.6, 0.0);
                        ctx.request_repaint_after(std::time::Duration::from_millis(16));
                    }
                    if resp.clicked()
                        && let Some(pos) = resp.interact_pointer_pos()
                        && let Some(subs) = &subs_opt
                    {
                        self.selected_part = pick_submesh(subs, &self.popout_camera, rect, pos);
                    }
                    if resp.dragged() {
                        let d = resp.drag_delta();
                        self.popout_camera.orbit(d.x, d.y);
                    }
                    if resp.hovered() {
                        let scroll = ui.input(|i| i.smooth_scroll_delta.y);
                        if scroll != 0.0 {
                            self.popout_camera.zoom((1.0 - scroll * 0.002).clamp(0.8, 1.25));
                        }
                    }
                    resp.context_menu(|ui| {
                        if let Some(part) = self.selected_part {
                            if let Some(cur) = self.current_preview_texture_drag()
                                && ui.button(format!("Replace Part #{} with current texture", part + 1)).clicked()
                            {
                                self.replace_selected_part_with(&cur);
                                ui.close();
                            }
                            if ui.button("Clear part selection").clicked() {
                                self.selected_part = None;
                                ui.close();
                            }
                        } else {
                            ui.weak("Click a surface on the model to select a part");
                        }
                        if self.part_texture_overrides.keys().any(|(a, _)| a == &asset)
                            && ui.button("Reset replaced textures").clicked()
                        {
                            self.part_texture_overrides.retain(|(a, _), _| a != &asset);
                            self.part_override_rev = self.part_override_rev.wrapping_add(1);
                            ui.close();
                        }
                    });
                    ui.painter().add(self.popout_gl.callback(rect, &self.popout_camera));
                    if let Some(subs) = &subs_opt {
                        let tex_key = {
                            use std::hash::{Hash, Hasher};
                            let mut h = std::collections::hash_map::DefaultHasher::new();
                            base_key.hash(&mut h);
                            self.selected_part.hash(&mut h);
                            self.part_override_rev.hash(&mut h);
                            h.finish()
                        };
                        if !self.popout_tex_view.has(tex_key) {
                            self.popout_tex_view.set(tex_key, submeshes_to_batches(subs, &asset, self.selected_part, &self.part_texture_overrides));
                        }
                        if !self.popout_tex_view.failed() {
                            ui.painter().add(self.popout_tex_view.callback(rect, &self.popout_camera));
                        }
                        if !compact && !subs.is_empty() {
                            ui.horizontal_wrapped(|ui| {
                                ui.weak("Parts:");
                                if ui.selectable_label(self.selected_part.is_none(), egui::RichText::new("All").small()).clicked() {
                                    self.selected_part = None;
                                }
                                for idx in 0..subs.len().min(12) {
                                    let has_ov = self.part_texture_overrides.contains_key(&(asset.clone(), idx));
                                    let lbl = if has_ov { format!("P{}*", idx + 1) } else { format!("P{}", idx + 1) };
                                    if ui.selectable_label(self.selected_part == Some(idx), egui::RichText::new(lbl).small()).clicked() {
                                        self.selected_part = Some(idx);
                                    }
                                }
                            });
                        }
                    }
                } else {
                    ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, "loading…", egui::FontId::proportional(13.0), egui::Color32::GRAY);
                }
            });

        ctx.set_style(prev_style);
        self.model_popout_open = open && !dock_now;
    }

    fn show_texture_popout(&mut self, ctx: &egui::Context) {
        let mut open = self.tex_popout_open;
        let mut dock_now = false;
        let full_title = if let Some((tile, stage)) = &self.preview_texture {
            format!("Texture — {} #{}", stage_label(*stage), tile.index)
        } else if let Some((path, _)) = &self.preview_png {
            let name = path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned());
            format!("Texture — {name}")
        } else {
            "Texture Preview".into()
        };
        let win_id = egui::Id::new("gx_texture_popout_window");
        let title = Self::compact_window_title(ctx, win_id, &full_title);
        let prev_style = Self::push_popout_style(ctx);

        egui::Window::new(title)
            .id(win_id)
            .open(&mut open)
            .resizable(true)
            .min_size(egui::vec2(96.0, 96.0))
            .default_size(egui::vec2(340.0, 340.0))
            .show(ctx, |ui| {
                ui.set_style((*prev_style).clone());
                let compact = ui.available_width() < 160.0 || ui.available_height() < 110.0;
                let cur_tex = self.current_preview_texture_drag();
                let handle = self
                    .preview_texture
                    .as_ref()
                    .map(|(t, _)| t.handle.clone())
                    .or_else(|| self.preview_png.as_ref().and_then(|(_, h)| h.clone()));
                if !compact {
                    ui.horizontal_wrapped(|ui| {
                        ui.toggle_value(&mut self.tex_tile_2x2, egui::RichText::new("2×2").small());
                        ui.toggle_value(&mut self.tex_checker_alpha, egui::RichText::new("Alpha").small());
                        if let Some(part) = self.selected_part
                            && let Some(tex) = &cur_tex
                            && ui.small_button(format!("Replace Part #{}", part + 1)).clicked()
                        {
                            self.replace_selected_part_with(tex);
                        }
                        if ui.small_button("Dir ↗").on_hover_text("Toggle compact portable directory").clicked() {
                            self.portable_dir_open = !self.portable_dir_open;
                            self.portable_dir_shelf = Shelf::Textures;
                        }
                        if ui.small_button("Dock ↙").on_hover_text("Return preview to the left bar").clicked() {
                            dock_now = true;
                        }
                    });
                }
                let avail = ui.available_size().max(egui::vec2(32.0, 32.0));
                let (rect, resp) = ui.allocate_exact_size(avail, egui::Sense::click());
                ui.painter().rect_filled(rect, 4.0, crate::theme::SURFACE_BG);
                if resp.double_clicked()
                    && let Some(tex) = &cur_tex
                    && self.selected_part.is_some()
                {
                    self.replace_selected_part_with(tex);
                }
                if let Some(h) = handle {
                    let px = h.size();
                    let aspect = px[0] as f32 / px[1].max(1) as f32;
                    let pad = if compact { 4.0 } else { 14.0 };
                    let side = (rect.width().min(rect.height()) - pad).max(8.0);
                    let size = if self.tex_tile_2x2 {
                        egui::vec2(side, side)
                    } else if aspect >= 1.0 {
                        egui::vec2(side, (side / aspect).max(1.0))
                    } else {
                        egui::vec2((side * aspect).max(1.0), side)
                    };
                    let img_r = egui::Rect::from_center_size(rect.center(), size);
                    if self.tex_checker_alpha {
                        Self::draw_checkerboard(ui.painter(), img_r);
                    }
                    if self.tex_tile_2x2 {
                        let half = size * 0.5;
                        for gy in 0..2 {
                            for gx in 0..2 {
                                let sub = egui::Rect::from_min_size(img_r.min + egui::vec2(gx as f32 * half.x, gy as f32 * half.y), half);
                                ui.painter().image(h.id(), sub, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), egui::Color32::WHITE);
                            }
                        }
                    } else {
                        ui.painter().image(h.id(), img_r, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), egui::Color32::WHITE);
                    }
                } else {
                    ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, "No texture selected", egui::FontId::proportional(12.0), egui::Color32::GRAY);
                }
            });

        ctx.set_style(prev_style);
        self.tex_popout_open = open && !dock_now;
    }

    /// Small, compact movable Asset & Texture directory for browsing while replacing object textures.
    fn show_portable_directory(&mut self, ctx: &egui::Context) {
        let mut open = self.portable_dir_open;
        let win_id = egui::Id::new("gx_portable_dir_window");
        let title = Self::compact_window_title(ctx, win_id, "Quick Directory");
        let prev_style = Self::push_popout_style(ctx);

        egui::Window::new(title)
            .id(win_id)
            .open(&mut open)
            .resizable(true)
            .min_size(egui::vec2(150.0, 160.0))
            .default_size(egui::vec2(250.0, 340.0))
            .show(ctx, |ui| {
                ui.set_style((*prev_style).clone());
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut self.portable_dir_shelf, Shelf::Models, egui::RichText::new("Assets").small());
                    ui.selectable_value(&mut self.portable_dir_shelf, Shelf::Textures, egui::RichText::new("Textures").small());
                    if let Some(part) = self.selected_part {
                        ui.weak(format!("P{}", part + 1));
                    }
                });
                ui.add(
                    egui::TextEdit::singleline(&mut self.portable_search)
                        .hint_text("Filter…")
                        .desired_width(ui.available_width()),
                );
                ui.add_space(4.0);
                let needle = self.portable_search.trim().to_ascii_uppercase();
                egui::ScrollArea::vertical()
                    .id_salt("portable_dir_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 1.5;
                        match self.portable_dir_shelf {
                            Shelf::Models => {
                                if !self.recents_models.is_empty() {
                                    ui.weak("Recent");
                                    let recents = self.recents_models.clone();
                                    for asset in recents {
                                        if !needle.is_empty() && !asset.label().to_ascii_uppercase().contains(&needle) {
                                            continue;
                                        }
                                        let sel = self.preview.as_ref() == Some(&asset);
                                        if ui.add(egui::Button::selectable(sel, egui::RichText::new(asset.label()).small()).wrap()).clicked() {
                                            self.select_model_preview(asset);
                                        }
                                    }
                                    ui.separator();
                                }
                                for &stage in gx_track::RETAIL_COURSE_SLOTS {
                                    let sl = stage_label(stage);
                                    if !needle.is_empty() && !sl.to_ascii_uppercase().contains(&needle) {
                                        continue;
                                    }
                                    let shown = egui::CollapsingHeader::new(egui::RichText::new(sl).small())
                                        .id_salt(("portable_stage_m", stage))
                                        .show(ui, |ui| {
                                            if let Some(cat) = self.catalog(stage).map(|c| c.to_vec()) {
                                                for m in cat {
                                                    let asset = Asset::Retail { stage, model: m.name.clone() };
                                                    let sel = self.preview.as_ref() == Some(&asset);
                                                    if ui.add(egui::Button::selectable(sel, egui::RichText::new(&m.name).small()).wrap()).clicked() {
                                                        self.select_model_preview(asset);
                                                    }
                                                }
                                            } else {
                                                ui.spinner();
                                            }
                                        });
                                    if shown.body_returned.is_some() {
                                        self.open_stage(stage);
                                    }
                                }
                            }
                            Shelf::Textures => {
                                for &stage in gx_track::RETAIL_COURSE_SLOTS {
                                    let sl = stage_label(stage);
                                    if !needle.is_empty() && !sl.to_ascii_uppercase().contains(&needle) {
                                        continue;
                                    }
                                    let shown = egui::CollapsingHeader::new(egui::RichText::new(sl).small())
                                        .id_salt(("portable_stage_t", stage))
                                        .show(ui, |ui| {
                                            let Some(Ok(tiles)) = self.textures.get(&stage).cloned() else {
                                                ui.spinner();
                                                return;
                                            };
                                            ui.horizontal_wrapped(|ui| {
                                                for tile in tiles {
                                                    let tex = TextureDrag::Retail { stage, texture: tile.index };
                                                    let img = ui.add(
                                                        egui::Image::new(&tile.handle)
                                                            .fit_to_exact_size(egui::vec2(38.0, 38.0))
                                                            .sense(egui::Sense::click()),
                                                    );
                                                    if img.clicked() {
                                                        self.preview_png = None;
                                                        self.preview_texture = Some((tile.clone(), stage));
                                                    }
                                                    if img.double_clicked() && self.selected_part.is_some() {
                                                        self.preview_png = None;
                                                        self.preview_texture = Some((tile.clone(), stage));
                                                        self.replace_selected_part_with(&tex);
                                                    }
                                                    img.context_menu(|ui| {
                                                        if let Some(part) = self.selected_part {
                                                            if ui.button(format!("Replace Part #{} with this texture", part + 1)).clicked() {
                                                                self.replace_selected_part_with(&tex);
                                                                ui.close();
                                                            }
                                                            if let Some(cur) = self.current_preview_texture_drag()
                                                                && ui.button(format!("Replace Part #{} with current selection", part + 1)).clicked()
                                                            {
                                                                self.replace_selected_part_with(&cur);
                                                                ui.close();
                                                            }
                                                        } else {
                                                            ui.weak("Select a part in Asset Preview first");
                                                        }
                                                    });
                                                }
                                            });
                                        });
                                    if shown.body_returned.is_some() {
                                        self.open_textures(stage);
                                    }
                                }
                            }
                        }
                    });
            });

        ctx.set_style(prev_style);
        self.portable_dir_open = open;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(ctx: &egui::Context, library: &mut AssetLibrary) -> Option<LibraryDrag> {
        let mut out = None;
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            library.poll(ctx);
            egui::CentralPanel::default().show(ctx, |ui| out = library.show(ui, Shelf::Models));
        });
        out
    }

    #[test]
    fn places_list_lazily_and_a_junk_glb_or_a_gone_folder_reports_an_error() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("junk.glb"), b"glTF junk").unwrap();
        let mut library = AssetLibrary::new(dir.path().to_path_buf(), PathBuf::from("/nonexistent.iso"));
        let ctx = egui::Context::default();
        let root = dir.path().to_path_buf();
        let start = std::time::Instant::now();
        while library.dir(&root).is_none() && start.elapsed() < std::time::Duration::from_secs(10) {
            run(&ctx, &mut library);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let (entries, _) = library.dir(&root).unwrap().as_ref().unwrap().clone();
        assert_eq!(entries.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), ["junk.glb"]);
        for outside in ["//host/share/a.glb", "/etc/hosts", "../a.glb"] {
            let asset = Asset::Glb(outside.into());
            assert!(library.mesh(&asset).is_none() && library.failed(&asset).is_some_and(|e| e.contains("own folder")), "{outside}");
        }
        let junk = Asset::Glb("junk.glb".into());
        let start = std::time::Instant::now();
        while library.mesh(&junk).is_none() && library.failed(&junk).is_none() && start.elapsed() < std::time::Duration::from_secs(10) {
            run(&ctx, &mut library);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(library.failed(&junk).is_some(), "a broken .glb is an error, not a crash");
        let gone = dir.path().join("gone");
        let start = std::time::Instant::now();
        while library.dir(&gone).is_none() && start.elapsed() < std::time::Duration::from_secs(10) {
            run(&ctx, &mut library);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(library.dir_error(&gone).is_some(), "a missing place is an error row");
    }

    #[test]
    fn retail_models_load_on_demand_with_their_preview() {
        let Some(iso) = std::env::var_os("GX_RETAIL_ISO") else {
            assert_ne!(std::env::var("GX_REQUIRE_RETAIL").ok().as_deref(), Some("1"), "GX_RETAIL_ISO is required");
            return;
        };
        let dir = tempfile::tempdir().unwrap();
        let mut library = AssetLibrary::new(dir.path().to_path_buf(), PathBuf::from(iso));
        let ctx = egui::Context::default();
        let gate = Asset::Retail { stage: 25, model: "SAN_BIG_GATE".into() };
        let start = std::time::Instant::now();
        while library.mesh(&gate).is_none() && start.elapsed() < std::time::Duration::from_secs(60) {
            run(&ctx, &mut library);
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(library.mesh(&gate).is_some_and(|m| !m.is_empty()), "{:?}", library.failed(&gate));
        library.open_stage(25);
        let start = std::time::Instant::now();
        while library.catalog(25).is_none() && start.elapsed() < std::time::Duration::from_secs(60) {
            run(&ctx, &mut library);
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(library.catalog(25).unwrap().iter().any(|m| m.name == "SAN_BIG_GATE"));
    }

    #[test]
    fn a_stage_texture_grid_decodes_every_model_format_texture() {
        let Some(iso) = std::env::var_os("GX_RETAIL_ISO") else {
            assert_ne!(std::env::var("GX_REQUIRE_RETAIL").ok().as_deref(), Some("1"), "GX_RETAIL_ISO is required");
            return;
        };
        let dir = tempfile::tempdir().unwrap();
        let mut library = AssetLibrary::new(dir.path().to_path_buf(), PathBuf::from(iso));
        let ctx = egui::Context::default();
        library.open_textures(25);
        let start = std::time::Instant::now();
        while library.textures(25).is_none() && start.elapsed() < std::time::Duration::from_secs(60) {
            run(&ctx, &mut library);
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let grid = library.textures(25).expect("st25 textures").as_ref().expect("decoded");
        assert!(grid.len() > 20, "{}", grid.len());
        let first = &grid[0];
        assert!(first.width > 0 && first.handle.size()[0] <= 128 && first.handle.size()[1] <= 128);
        assert!(library.retail_thumb(25, first.index).is_some());
    }

    #[test]
    fn thumbnails_are_decoded_small_by_one_worker() {
        let dir = tempfile::tempdir().unwrap();
        let mut png = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut png, 300, 200);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            encoder.write_header().unwrap().write_image_data(&vec![200u8; 300 * 200 * 4]).unwrap();
        }
        for k in 0..20 {
            std::fs::write(dir.path().join(format!("t{k:02}.png")), &png).unwrap();
        }
        let mut library = AssetLibrary::new(dir.path().to_path_buf(), PathBuf::from("/nonexistent.iso"));
        let ctx = egui::Context::default();
        let root = dir.path().to_path_buf();
        let start = std::time::Instant::now();
        while library.dir(&root).is_none() && start.elapsed() < std::time::Duration::from_secs(10) {
            run(&ctx, &mut library);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let entries = library.dir(&root).unwrap().as_ref().unwrap().0.clone();
        for entry in &entries {
            library.thumb(entry);
        }
        assert!(library.thumb_workers() <= 1, "{} thumbnail threads", library.thumb_workers());
        let start = std::time::Instant::now();
        while entries.iter().any(|e| library.thumb(e).is_none()) && start.elapsed() < std::time::Duration::from_secs(20) {
            run(&ctx, &mut library);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let handle = library.thumb(&entries[0]).unwrap().as_ref().unwrap();
        assert!(handle.size()[0] <= 64 && handle.size()[1] <= 64, "{:?}", handle.size());
    }

    #[test]
    fn a_search_finds_retail_models_in_every_stage_without_opening_them() {
        let Some(iso) = std::env::var_os("GX_RETAIL_ISO") else {
            assert_ne!(std::env::var("GX_REQUIRE_RETAIL").ok().as_deref(), Some("1"), "GX_RETAIL_ISO is required");
            return;
        };
        let dir = tempfile::tempdir().unwrap();
        let mut library = AssetLibrary::new(dir.path().to_path_buf(), PathBuf::from(iso));
        let ctx = egui::Context::default();
        library.sweep_names();
        let start = std::time::Instant::now();
        while !library.names_complete() && start.elapsed() < std::time::Duration::from_secs(120) {
            run(&ctx, &mut library);
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let gates = library.matches(None, "GATE");
        assert!(gates.iter().any(|(stage, m)| *stage == 25 && m.name == "SAN_BIG_GATE"), "{}", gates.len());
        let structure = crate::categories::CATEGORIES.iter().position(|c| c.name == "Structure").unwrap();
        let big = library.matches(Some(structure), "big");
        assert!(big.iter().all(|(_, m)| m.name.to_ascii_uppercase().contains("BIG")) && big.iter().any(|(_, m)| m.name == "SAN_BIG_GATE"));
        assert!(!library.stages.contains_key(&25), "the sweep keeps names only, not stage files");
    }

    #[test]
    fn a_picked_folder_becomes_a_place_and_a_cancel_changes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let mut library = AssetLibrary::new(dir.path().to_path_buf(), PathBuf::from("/nonexistent.iso"));
        let ctx = egui::Context::default();
        library.folder_picked(&ctx, None);
        assert!(crate::places::places(&ctx).is_empty());
        library.folder_picked(&ctx, Some(dir.path().to_path_buf()));
        library.folder_picked(&ctx, Some(dir.path().to_path_buf()));
        assert_eq!(crate::places::places(&ctx), vec![std::path::absolute(dir.path()).unwrap()], "added once");
    }
}
