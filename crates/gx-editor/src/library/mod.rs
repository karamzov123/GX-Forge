//! The library: every model and texture there is to use — the track's own
//! files, the person's folders (Places) and everything on the retail disc —
//! searched, filtered, previewed, and put on the track by a drag or a button.
//!
//! - `load`: reading, on worker threads;
//! - `browse`: the search line, the filters and the lists;
//! - `uses`: what can be done with a model or a texture. One table each; the
//!   menus and the buttons everywhere are made from it;
//! - `preview`: the 3D and the texture preview, docked or floating.
//!
//! It is drawn as two modules, one per [`Shelf`], and as floating windows;
//! all of them show the same state and answer with a [`LibraryOutcome`].

mod browse;
mod load;
mod preview;
mod uses;

use crate::asset_browser::stage_label;
use crate::objects::Asset;
use crate::places::{Entry, EntryKind, places};
use eframe::egui;
use gx_track::atmosphere::{VENUES, Venue, venue_for_slot};
use gx_project::road_art::{GameMesh, StageModels};
use gx_project::scenery::{CatalogModel, PreviewTriangle, StageFiles};
use load::{DecodedTile, Loaded};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};

type Mesh = Arc<Vec<PreviewTriangle>>;
type Listing = Result<(Vec<Entry>, usize), String>;
/// A thumbnail's source image: path and modified time (seconds).
type ThumbKey = (PathBuf, u64);

/// Extracted primary road & barrier swatch for one retail stage.
#[derive(Clone)]
struct RoadSwatch {
    road: Option<(u16, egui::TextureHandle)>,
    barrier: Option<(u16, egui::TextureHandle)>,
}

const FAV_MODELS_PREF: crate::settings::Pref = crate::settings::Pref { name: "favorite_models", legacy: "gx_favorite_models" };
const FAV_TEXTURES_PREF: crate::settings::Pref = crate::settings::Pref { name: "favorite_textures", legacy: "gx_favorite_textures" };
const LOOK_PREF: crate::settings::Pref = crate::settings::Pref { name: "library", legacy: "gx_library_look" };

/// What a stage texture is for, as far as a model that uses it tells by its
/// name; the same words are the texture filters.
pub const PURPOSES: [&str; 9] =
    ["Road Deck", "Guardrail / Wall", "Pad / Boost", "Surface Effect", "Sign / Gate", "Light / Glow", "Building", "Backdrop / Env", "Prop / Scenery"];

/// Infer a clear human-readable purpose tag from a retail model name.
pub fn texture_purpose_from_model(model_name: &str) -> &'static str {
    const WORDS: [&[&str]; 8] = [
        &["ROAD", "COURSE", "FLOOR", "DECK"],
        &["GUARD", "RAIL", "FENCE", "WALL"],
        &["DASH", "BOOST", "POWER", "PIT", "RECOVER"],
        &["JUMP", "SLIP", "ICE", "DIRT", "LAVA"],
        &["GATE", "ARCH", "START", "GOAL", "SIGN", "BOARD", "MONI"],
        &["LIGHT", "LAMP", "NEON", "GLOW"],
        &["BLDG", "BUILD", "TOWER", "CITY", "HOUSE"],
        &["SKY", "CLOUD", "WATER", "SEA", "SAND"],
    ];
    let name = model_name.to_ascii_uppercase();
    let found = WORDS.iter().position(|words| words.iter().any(|w| name.contains(w)));
    PURPOSES[found.unwrap_or(WORDS.len())]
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

impl TextureTile {
    /// What it is called: the name it was given, else the model it is on.
    fn name(&self, stage: u8) -> String {
        let given = crate::names::card(&TextureDrag::Retail { stage, texture: self.index }.key()).name;
        match (given.is_empty(), self.used_by.is_empty()) {
            (false, _) => given,
            (true, false) => crate::names::in_words(&self.used_by),
            (true, true) => format!("Texture {}", self.index),
        }
    }
}

/// What the textures of `stage` are called, in their order: several on one
/// model are numbered.
fn tile_names(stage: u8, tiles: &[TextureTile]) -> Vec<String> {
    tell_apart(tiles.iter().map(|tile| tile.name(stage)).collect())
}

fn tell_apart(names: Vec<String>) -> Vec<String> {
    let mut count = std::collections::HashMap::<&str, (usize, usize)>::new();
    names.iter().for_each(|name| count.entry(name).or_default().1 += 1);
    names
        .iter()
        .map(|name| match count.get_mut(name.as_str()) {
            Some((nth, all)) if *all > 1 => {
                *nth += 1;
                format!("{name} ({nth})")
            }
            _ => name.clone(),
        })
        .collect()
}

/// A PNG as the preview shows it.
#[derive(Clone)]
struct PngPicture {
    /// The file's own size.
    size: [u32; 2],
    handle: egui::TextureHandle,
    rgba: Arc<Vec<u8>>,
    rgba_size: [u32; 2],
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

/// What a library panel lists: models (the Assets module) or textures (the
/// Textures module).
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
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

impl TextureDrag {
    /// What it is known by in the settings and in `names.json`. (No
    /// model's name is a number alone, so the two do not meet.)
    fn key(&self) -> String {
        match self {
            TextureDrag::Png(path) => format!("png:{}", path.display()),
            TextureDrag::Retail { stage, texture } => format!("retail:{stage}:{texture}"),
        }
    }

    pub fn label(&self) -> String {
        let given = crate::names::card(&self.key()).name;
        if !given.is_empty() {
            return given;
        }
        match self {
            TextureDrag::Png(path) => path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned()),
            TextureDrag::Retail { stage, texture } => format!("{} #{texture}", stage_label(*stage)),
        }
    }
}

/// What a library row carries.
#[derive(Clone, Debug, PartialEq)]
pub enum Dragged {
    /// A model; `Asset::Glb` holds a path relative to the track folder, or
    /// an absolute one for files in the user's places.
    Model(Asset),
    Texture(TextureDrag),
}

impl Dragged {
    pub fn label(&self) -> String {
        match self {
            Dragged::Model(asset) => asset.label(),
            Dragged::Texture(texture) => texture.label(),
        }
    }

    /// The name it has among the favorites in the settings file.
    fn key(&self) -> String {
        match self {
            Dragged::Model(asset) => asset.key(),
            Dragged::Texture(texture) => texture.key(),
        }
    }

    /// Everything it is called, for a closer look.
    fn hint(&self) -> String {
        let mut lines = vec![self.label()];
        lines.push(match self {
            Dragged::Model(Asset::Retail { model, .. }) => format!("on the disc: {model}"),
            Dragged::Texture(TextureDrag::Retail { texture, .. }) => format!("on the disc: texture #{texture}"),
            Dragged::Model(Asset::Glb(path)) => format!("file: {path}"),
            Dragged::Texture(TextureDrag::Png(path)) => format!("file: {}", path.display()),
        });
        let tags = crate::names::card(&self.key()).tags;
        if !tags.is_empty() {
            lines.push(format!("tags: {}", tags.join(", ")));
        }
        lines.join("\n")
    }

    /// Whether every word searched for (in capitals) is in what is known
    /// of it: its name, its tags, the disc's name, its kind and its place.
    fn has(&self, needle: &str) -> bool {
        self.rank(needle).is_some()
    }

    /// How well it answers a search: 0 when its own names or tags have
    /// every word, 1 when its kind or its venue is needed for it.
    fn rank(&self, needle: &str) -> Option<u8> {
        if needle.is_empty() {
            return Some(0);
        }
        let card = crate::names::card(&self.key());
        let mut texts = vec![self.label()];
        texts.extend(card.tags);
        let (stage, model) = match self {
            Dragged::Model(Asset::Retail { stage, model }) => (*stage, Some(model)),
            Dragged::Texture(TextureDrag::Retail { stage, .. }) => (*stage, None),
            Dragged::Model(Asset::Glb(path)) => {
                texts.push(path.clone());
                (0, None)
            }
            Dragged::Texture(TextureDrag::Png(path)) => {
                texts.push(path.display().to_string());
                (0, None)
            }
        };
        texts.extend(model.cloned());
        // (A name of the user's own does not say the course.)
        texts.extend((stage > 0).then(|| stage_label(stage)));
        let all = |texts: &[String]| crate::names::found(needle, &texts.iter().map(String::as_str).collect::<Vec<_>>());
        if all(&texts) {
            return Some(0);
        }
        if let Some(model) = model {
            texts.extend(crate::presets::all().categories.iter().filter(|c| c.matches(model)).map(|c| c.name.clone()));
        }
        if stage > 0 {
            texts.push(venue_for_slot(stage).preset().label.to_string());
        }
        all(&texts).then_some(1)
    }

    /// What [`Self::key`] names on `shelf`.
    fn from_key(shelf: Shelf, key: &str) -> Option<Dragged> {
        let (kind, rest) = key.split_once(':')?;
        Some(match (shelf, kind) {
            (Shelf::Models, "glb") => Dragged::Model(Asset::Glb(rest.to_string())),
            (Shelf::Textures, "png") => Dragged::Texture(TextureDrag::Png(rest.into())),
            (_, "retail") => {
                let (stage, name) = rest.split_once(':')?;
                let stage = stage.parse().ok()?;
                match shelf {
                    Shelf::Models => Dragged::Model(Asset::Retail { stage, model: name.to_string() }),
                    Shelf::Textures => Dragged::Texture(TextureDrag::Retail { stage, texture: name.parse().ok()? }),
                }
            }
            _ => return None,
        })
    }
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
        self.item.label()
    }
}

/// What the library knows of the track it is shown beside.
#[derive(Clone, Default)]
pub struct LibraryContext {
    pub used_textures: Vec<TextureDrag>,
    pub placed_models: Vec<Asset>,
    pub equipped_model: Option<Asset>,
    pub equipped_texture: Option<TextureDrag>,
    pub has_selected_objects: bool,
    pub has_selected_mesh: bool,
    pub has_marked_stretch: bool,
}

/// One-click actions emitted from the library.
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

/// What came of one frame of the library.
#[derive(Debug, Default)]
pub struct LibraryOutcome {
    pub drag: Option<LibraryDrag>,
    pub action: Option<LibraryAction>,
}

/// One frame of the library: the track it is beside and what comes of it.
struct Desk<'a> {
    track: &'a LibraryContext,
    out: LibraryOutcome,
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

impl TextureFilter {
    const NAMES: [(Self, &'static str); 6] = [
        (Self::All, "All"),
        (Self::RoadSwatches, "Road swatches"),
        (Self::TrackPalette, "In this track"),
        (Self::Recent, "Recent"),
        (Self::Favorites, "★ Favorites"),
        (Self::Custom, "PNG files"),
    ];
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

impl ModelFilter {
    const NAMES: [(Self, &'static str); 6] = [
        (Self::All, "All"),
        (Self::Placed, "In this track"),
        (Self::Recent, "Recent"),
        (Self::Favorites, "★ Favorites"),
        (Self::Custom, "GLB files"),
        (Self::VenueBg, "Venues"),
    ];
}

/// Which models the filters let through; `None` lets everything through.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
struct Traits {
    solid: bool,
    grouped: bool,
    animated: bool,
}

impl Traits {
    fn any(self) -> bool {
        self != Self::default()
    }

    fn allow(self, m: &CatalogModel) -> bool {
        !(self.solid && m.coli_flags.is_none()) && !(self.grouped && m.paired_models.is_empty()) && !(self.animated && !m.is_moving && !m.is_skeletal)
    }
}

/// How the library is arranged: kept in the settings file (`"library"`), so
/// it is the next time as it was left.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct Look {
    filters_open: bool,
    stages_open: bool,
    swatches_open: bool,
    models_open: bool,
    model_preview_open: bool,
    texture_preview_open: bool,
    /// Heights of the preview pictures.
    model_canvas: f32,
    texture_canvas: f32,
    /// The stage list's share of the Textures list.
    stages_share: f32,
    swatch: f32,
    model_grid: bool,
    tile_2x2: bool,
    checkerboard: bool,
    scale_reference: bool,
    bounds: bool,
    spin: bool,
    model_window: bool,
    texture_window: bool,
    quick_window: bool,
    quick_shelf: Shelf,
}

impl Default for Look {
    fn default() -> Self {
        Self {
            filters_open: false,
            stages_open: true,
            swatches_open: true,
            models_open: true,
            model_preview_open: true,
            texture_preview_open: true,
            model_canvas: 190.0,
            texture_canvas: 150.0,
            stages_share: 0.36,
            swatch: 56.0,
            model_grid: false,
            tile_2x2: false,
            checkerboard: true,
            scale_reference: true,
            bounds: false,
            spin: true,
            model_window: false,
            texture_window: false,
            quick_window: false,
            quick_shelf: Shelf::Textures,
        }
    }
}

/// The filters and the pending count a list of search matches was made for.
type MatchKey = (Option<usize>, String, Traits, usize, u64);

pub struct AssetLibrary {
    root: PathBuf,
    /// The person's own folders: models in them may be shown by a full path.
    places: Vec<PathBuf>,
    iso: PathBuf,
    stages: HashMap<u8, Arc<(StageFiles, Vec<CatalogModel>)>>,
    stage_errors: HashMap<u8, String>,
    stage_loading: HashSet<u8>,
    meshes: HashMap<Asset, Mesh>,
    textured_meshes: HashMap<Asset, Arc<Vec<GameMesh>>>,
    mesh_errors: HashMap<Asset, String>,
    mesh_loading: HashSet<Asset>,
    dirs: HashMap<PathBuf, Listing>,
    dir_loading: HashSet<PathBuf>,
    thumbs: HashMap<ThumbKey, Result<egui::TextureHandle, String>>,
    thumb_loading: HashSet<ThumbKey>,
    /// The one thumbnail worker's queue (started on first use).
    thumb_queue: Option<Sender<ThumbKey>>,
    thumb_workers: usize,
    /// PNGs shown in the preview, at up to 1024 pixels a side.
    pngs: HashMap<PathBuf, Result<PngPicture, String>>,
    png_loading: HashSet<PathBuf>,
    textures: HashMap<u8, Result<Arc<Vec<TextureTile>>, String>>,
    textures_loading: HashSet<u8>,
    /// Textures decoded on a worker waiting to be uploaded incrementally (avoids UI stalls).
    pending_tex_uploads: std::collections::VecDeque<(u8, Vec<TextureTile>, Vec<DecodedTile>)>,
    /// Every stage's model names (filled by one background sweep).
    names: HashMap<u8, Vec<CatalogModel>>,
    names_pending: usize,
    names_started: bool,
    /// The last search and what it found.
    matched: Option<(MatchKey, Arc<Vec<(u8, CatalogModel)>>)>,
    /// Primary road & barrier swatches per retail stage (for the Road Swatches gallery).
    road_swatches: HashMap<u8, RoadSwatch>,
    swatches_started: bool,
    swatches_pending: usize,
    /// Venue `bg/<stem>.gma.lz` archives & model lists (creatures & venue backdrops).
    bg_archives: HashMap<String, Result<(Arc<StageFiles>, Vec<(String, bool)>), String>>,
    bg_loading: HashSet<String>,
    /// The system folder picker is open.
    picking: bool,
    tx: Sender<Loaded>,
    rx: Receiver<Loaded>,

    /// The "Type a folder path" field while open.
    adding: Option<String>,
    /// What is searched for on each shelf, and in the quick window.
    search_models: String,
    search_textures: String,
    search_quick: String,
    /// The selected model type (index into the categories of `presets`).
    category: Option<usize>,
    model_filter: ModelFilter,
    traits: Traits,
    texture_filter: TextureFilter,
    /// Only what has this tag of the user's (on both shelves).
    tag: Option<String>,
    /// The item whose name and tags are being typed, and the tags as typed.
    naming: Option<(Dragged, String, String)>,
    naming_error: Option<String>,
    venue: Option<Venue>,
    purpose: Option<&'static str>,
    /// The retail stage whose textures are listed.
    texture_stage: u8,

    look: Look,
    /// The arrangement as the settings file has it.
    stored_look: Look,
    /// The favorites and the arrangement were read from the settings.
    settings_read: bool,
    /// Favorites by [`Dragged::key`], models then textures.
    favorites: [std::collections::BTreeSet<String>; 2],
    recent_models: Vec<Asset>,
    recent_textures: Vec<TextureDrag>,

    /// The model and the texture picked in the lists.
    preview: Option<Asset>,
    preview_texture: Option<TextureDrag>,
    /// The 3D preview as docked, and as floating.
    views: [preview::ModelView; 2],
    /// Selected surface/part (submesh index) of the currently previewed 3D model.
    selected_part: Option<usize>,
    /// Per-part texture overrides applied in the 3D preview (`(Asset, submesh_idx) -> (w, h, rgba)`).
    part_textures: HashMap<(Asset, usize), (u32, u32, Arc<Vec<u8>>)>,
    part_textures_rev: u64,
}

impl AssetLibrary {
    pub fn new(root: PathBuf, iso: PathBuf) -> Self {
        let (tx, rx) = channel();
        Self {
            root,
            places: Vec::new(),
            iso,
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
            pngs: HashMap::new(),
            png_loading: HashSet::new(),
            textures: HashMap::new(),
            textures_loading: HashSet::new(),
            pending_tex_uploads: std::collections::VecDeque::new(),
            names: HashMap::new(),
            names_pending: 0,
            names_started: false,
            matched: None,
            road_swatches: HashMap::new(),
            swatches_started: false,
            swatches_pending: 0,
            bg_archives: HashMap::new(),
            bg_loading: HashSet::new(),
            picking: false,
            tx,
            rx,
            adding: None,
            search_models: String::new(),
            search_textures: String::new(),
            search_quick: String::new(),
            category: None,
            model_filter: ModelFilter::All,
            traits: Traits::default(),
            texture_filter: TextureFilter::All,
            tag: None,
            naming: None,
            naming_error: None,
            venue: None,
            purpose: None,
            texture_stage: 1,
            look: Look::default(),
            stored_look: Look::default(),
            settings_read: false,
            favorites: Default::default(),
            recent_models: Vec::new(),
            recent_textures: Vec::new(),
            preview: None,
            preview_texture: None,
            views: Default::default(),
            selected_part: None,
            part_textures: HashMap::new(),
            part_textures_rev: 0,
        }
    }

    /// One shelf, filling `ui`.
    pub fn show(&mut self, ui: &mut egui::Ui, shelf: Shelf, track: &LibraryContext) -> LibraryOutcome {
        self.read_settings(ui.ctx());
        let mut desk = Desk { track, out: LibraryOutcome::default() };
        self.show_shelf(ui, shelf, &mut desk);
        self.keep_look(ui.ctx());
        desk.out
    }

    /// The floating windows that are open.
    pub fn windows(&mut self, ctx: &egui::Context, track: &LibraryContext) -> LibraryOutcome {
        self.read_settings(ctx);
        let mut desk = Desk { track, out: LibraryOutcome::default() };
        self.show_windows(ctx, &mut desk);
        self.keep_look(ctx);
        desk.out
    }

    /// The floating windows by name, each with its switch.
    pub fn window_switches(&mut self) -> [(&'static str, &'static str, &mut bool); 3] {
        [
            ("M", "Floating model preview", &mut self.look.model_window),
            ("P", "Floating texture preview", &mut self.look.texture_window),
            ("D", "Quick directory: a small floating list of models and textures", &mut self.look.quick_window),
        ]
    }

    fn read_settings(&mut self, ctx: &egui::Context) {
        if std::mem::replace(&mut self.settings_read, true) {
            return;
        }
        for (at, pref) in [FAV_MODELS_PREF, FAV_TEXTURES_PREF].into_iter().enumerate() {
            self.favorites[at] = crate::settings::get::<Vec<String>>(ctx, pref).unwrap_or_default().into_iter().collect();
        }
        if let Some(look) = crate::settings::get::<Look>(ctx, LOOK_PREF) {
            self.look = look.clone();
            self.stored_look = look;
        }
    }

    /// Write a changed arrangement to the settings (not while a handle is
    /// still being dragged).
    fn keep_look(&mut self, ctx: &egui::Context) {
        if self.look != self.stored_look && !ctx.input(|i| i.pointer.any_down()) {
            self.stored_look = self.look.clone();
            let _ = crate::settings::set(ctx, LOOK_PREF, self.look.clone());
        }
    }

    fn is_favorite(&self, item: &Dragged) -> bool {
        self.favorites[usize::from(matches!(item, Dragged::Texture(_)))].contains(&item.key())
    }

    /// Add `item` to the favorites or take it out, in the settings too.
    fn toggle_favorite(&mut self, ctx: &egui::Context, item: &Dragged) {
        let (at, pref) = if matches!(item, Dragged::Texture(_)) { (1, FAV_TEXTURES_PREF) } else { (0, FAV_MODELS_PREF) };
        let key = item.key();
        if !self.favorites[at].remove(&key) {
            self.favorites[at].insert(key);
        }
        let _ = crate::settings::set(ctx, pref, self.favorites[at].iter().cloned().collect::<Vec<String>>());
    }

    fn note_recent(&mut self, item: &Dragged) {
        fn first<T: PartialEq + Clone>(list: &mut Vec<T>, item: &T) {
            list.retain(|other| other != item);
            list.insert(0, item.clone());
            list.truncate(16);
        }
        match item {
            Dragged::Model(asset) => first(&mut self.recent_models, asset),
            Dragged::Texture(texture) => first(&mut self.recent_textures, texture),
        }
    }

    /// Show `item` in its preview.
    fn select(&mut self, item: &Dragged) {
        // What was being typed is kept, and the fields go on to this one.
        if self.naming.as_ref().is_some_and(|n| n.0 != *item) {
            self.keep_naming();
            self.naming = Some(Self::name_it(item));
        }
        match item {
            Dragged::Model(asset) => {
                if self.preview.as_ref() != Some(asset) {
                    self.selected_part = None;
                }
                self.preview = Some(asset.clone());
            }
            Dragged::Texture(texture) => self.preview_texture = Some(texture.clone()),
        }
    }

    pub fn select_model_preview(&mut self, asset: Asset) {
        let item = Dragged::Model(asset);
        self.note_recent(&item);
        self.select(&item);
    }

    pub fn select_texture_preview(&mut self, texture: TextureDrag) {
        let item = Dragged::Texture(texture);
        self.note_recent(&item);
        self.select(&item);
    }

    /// The tile of a retail texture, reading its stage if needed.
    fn tile(&mut self, stage: u8, texture: u16) -> Option<Result<TextureTile, String>> {
        self.open_textures(stage);
        Some(match self.textures.get(&stage)? {
            Ok(tiles) => tiles.iter().find(|t| t.index == texture).cloned().ok_or_else(|| "this stage has no such texture".to_string()),
            Err(error) => Err(error.clone()),
        })
    }

    /// The pixels of `texture`, once it is read: width, height, RGBA.
    fn pixels(&mut self, texture: &TextureDrag) -> Option<(u32, u32, Arc<Vec<u8>>)> {
        let (size, rgba) = match texture {
            TextureDrag::Retail { stage, texture } => self.tile(*stage, *texture)?.ok().map(|t| (t.rgba_size, t.rgba))?,
            TextureDrag::Png(path) => self.png(path)?.ok().map(|p| (p.rgba_size, p.rgba))?,
        };
        Some((size[0], size[1], rgba))
    }

    /// Show the previewed model's selected part with `texture` (in the
    /// preview only). Says whether there was a part and the texture is read.
    fn replace_part(&mut self, texture: &TextureDrag) -> bool {
        let (Some(asset), Some(part)) = (self.preview.clone(), self.selected_part) else { return false };
        let Some(pixels) = self.pixels(texture) else { return false };
        self.part_textures.insert((asset, part), pixels);
        self.part_textures_rev = self.part_textures_rev.wrapping_add(1);
        self.note_recent(&Dragged::Texture(texture.clone()));
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(ctx: &egui::Context, library: &mut AssetLibrary) -> Option<LibraryDrag> {
        let mut out = None;
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            library.poll(ctx);
            egui::CentralPanel::default().show(ctx, |ui| out = library.show(ui, Shelf::Models, &LibraryContext::default()).drag);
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
        let structure = crate::presets::all().categories.iter().position(|c| c.name == "Structure").unwrap();
        let big = library.matches(Some(structure), "big");
        // What is called so comes before what is only from there (Big Blue).
        let called = big.iter().take_while(|(_, m)| m.name.to_ascii_uppercase().contains("BIG")).count();
        assert!(called > 0 && big[called..].iter().all(|(_, m)| !m.name.to_ascii_uppercase().contains("BIG")) && big.iter().any(|(_, m)| m.name == "SAN_BIG_GATE"));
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

    /// A window of `size` with the library in a right side panel, as the
    /// editor has it; what came of it and how wide the panel is.
    fn window(ctx: &egui::Context, library: &mut AssetLibrary, shelf: Shelf, size: [f32; 2], events: Vec<egui::Event>) -> (LibraryOutcome, f32) {
        let mut out = LibraryOutcome::default();
        let mut width = 0.0;
        let track = LibraryContext { used_textures: vec![TextureDrag::Retail { stage: 1, texture: 0 }], ..Default::default() };
        let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size.into())), events, ..Default::default() };
        let _ = ctx.run(input, |ctx| {
            library.poll(ctx);
            let panel = egui::SidePanel::right("panel").default_width(size[0] - 40.0).width_range(100.0..=size[0] - 20.0);
            width = panel.show(ctx, |ui| crate::kit::fill(ui, "panel", |ui| out = library.show(ui, shelf, &track))).response.rect.width();
        });
        (out, width)
    }

    #[test]
    fn textures_of_one_model_are_told_apart() {
        let names = ["Road 1", "Sign", "Road 1"].map(String::from).to_vec();
        assert_eq!(tell_apart(names), ["Road 1 (1)", "Sign", "Road 1 (2)"]);
    }

    #[test]
    fn a_whole_word_can_be_typed_into_the_search() {
        for shelf in [Shelf::Models, Shelf::Textures] {
            let mut library = AssetLibrary::new(PathBuf::from("/nowhere"), PathBuf::from("/nonexistent.iso"));
            let ctx = egui::Context::default();
            let size = [500.0, 600.0];
            window(&ctx, &mut library, shelf, size, vec![]);
            let typed = |library: &AssetLibrary| if shelf == Shelf::Models { library.search_models.clone() } else { library.search_textures.clone() };
            // Tab goes from one control to the next, till one takes the letter.
            for _ in 0..40 {
                window(&ctx, &mut library, shelf, size, vec![egui::Event::Text("t".into())]);
                window(&ctx, &mut library, shelf, size, vec![]);
                if !typed(&library).is_empty() {
                    break;
                }
                let tab = egui::Event::Key { key: egui::Key::Tab, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() };
                window(&ctx, &mut library, shelf, size, vec![tab]);
                window(&ctx, &mut library, shelf, size, vec![]);
            }
            for letter in ["o", "w"] {
                window(&ctx, &mut library, shelf, size, vec![egui::Event::Text(letter.into())]);
                window(&ctx, &mut library, shelf, size, vec![]);
            }
            assert_eq!(typed(&library), "tow");
        }
    }

    /// Stage 1 with forty textures, as if read from a disc.
    fn with_tiles(ctx: &egui::Context) -> (tempfile::TempDir, AssetLibrary) {
        let dir = tempfile::tempdir().unwrap();
        // (Never read: the tiles are here already.)
        let iso = dir.path().join("game.iso");
        std::fs::write(&iso, b"").unwrap();
        let mut library = AssetLibrary::new(dir.path().to_path_buf(), iso);
        let handle = ctx.load_texture("t", egui::ColorImage::filled([8, 8], egui::Color32::RED), Default::default());
        let tile = |index: u16| TextureTile {
            index,
            width: 64,
            height: 32,
            format: 14,
            handle: handle.clone(),
            rgba: Arc::new(vec![255; 8 * 8 * 4]),
            rgba_size: [8, 8],
            purpose: "Road Deck",
            used_by: format!("C01_A_LONG_MODEL_NAME_{index:02}"),
        };
        library.textures.insert(1, Ok(Arc::new((0..40).map(tile).collect())));
        (dir, library)
    }

    #[test]
    fn the_library_keeps_to_its_panel_at_every_size_and_fold() {
        for shelf in [Shelf::Textures, Shelf::Models] {
            for size in [[160.0, 500.0], [300.0, 420.0], [340.0, 900.0], [560.0, 700.0], [860.0, 1000.0]] {
                for folds in 0..8 {
                    let ctx = egui::Context::default();
                    let (_dir, mut library) = with_tiles(&ctx);
                    library.look.filters_open = folds & 1 != 0;
                    (library.look.stages_open, library.look.models_open) = (folds & 2 != 0, folds & 2 != 0);
                    library.look.swatches_open = folds & 4 != 0;
                    library.select_texture_preview(TextureDrag::Retail { stage: 1, texture: 3 });
                    for _ in 0..4 {
                        let (_, width) = window(&ctx, &mut library, shelf, size, vec![]);
                        assert!(width <= size[0] - 38.0, "{shelf:?} {size:?} {folds}: the panel grew to {width}");
                    }
                    let over = crate::kit::overflow::take(&ctx);
                    assert!(size[0] < 200.0 || over.is_empty(), "{shelf:?} {size:?} folds {folds}: {over:?}");
                }
            }
        }
    }

    #[test]
    fn a_swatch_is_shown_favored_and_dragged() {
        let ctx = egui::Context::default();
        let settings = tempfile::tempdir().unwrap();
        crate::settings::use_file(&ctx, Some(settings.path().join("settings.json")));
        let (_dir, mut library) = with_tiles(&ctx);
        (library.look.stages_open, library.look.texture_preview_open) = (false, false);
        for _ in 0..3 {
            window(&ctx, &mut library, Shelf::Textures, [340.0, 600.0], vec![]);
        }
        // Into the first swatch: below the search line, the filters and the two headers.
        let at = egui::pos2(60.0, 130.0);
        let press = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        window(&ctx, &mut library, Shelf::Textures, [340.0, 600.0], vec![egui::Event::PointerMoved(at)]);
        window(&ctx, &mut library, Shelf::Textures, [340.0, 600.0], vec![press(true)]);
        window(&ctx, &mut library, Shelf::Textures, [340.0, 600.0], vec![press(false)]);
        let Some(TextureDrag::Retail { stage: 1, texture }) = library.preview_texture.clone() else { panic!("a click shows the texture: {:?}", library.preview_texture) };
        window(&ctx, &mut library, Shelf::Textures, [340.0, 600.0], vec![press(true)]);
        let mut dragged = None;
        for step in 1..4 {
            let to = at + egui::vec2(-12.0 * step as f32, 0.0);
            dragged = dragged.or(window(&ctx, &mut library, Shelf::Textures, [340.0, 600.0], vec![egui::Event::PointerMoved(to)]).0.drag);
        }
        assert_eq!(dragged, Some(LibraryDrag { item: Dragged::Texture(TextureDrag::Retail { stage: 1, texture }), replace: false }));
        // A favorite is kept in the settings whichever way it was made one.
        let item = Dragged::Texture(TextureDrag::Retail { stage: 1, texture });
        library.toggle_favorite(&ctx, &item);
        let kept = crate::settings::load(&settings.path().join("settings.json"));
        assert_eq!(kept["editor"]["favorite_textures"], serde_json::json!([item.key()]));
    }

    #[test]
    fn a_name_and_tags_typed_under_the_preview_find_the_texture() {
        let ctx = egui::Context::default();
        let (_dir, mut library) = with_tiles(&ctx);
        let picked = TextureDrag::Retail { stage: 1, texture: 3 };
        let item = Dragged::Texture(picked.clone());
        // Found by the disc's words, and not by a name nobody gave.
        assert!(item.has("TWIST ROAD") && !item.has("NEON FLOOR"));
        library.select_texture_preview(picked);
        library.naming = Some(AssetLibrary::name_it(&item));
        let size = [340.0, 700.0];
        let (_, wide) = window(&ctx, &mut library, Shelf::Textures, size, vec![]);
        assert!(wide <= size[0] + 1.0, "{wide}");
        library.naming = Some((item.clone(), "Neon floor".into(), "library-test-tag, blue".into()));
        // Picking another keeps what was typed and goes on to that one.
        library.select_texture_preview(TextureDrag::Retail { stage: 1, texture: 4 });
        assert!(library.naming.as_ref().is_some_and(|n| n.0 != item && n.1.is_empty()));
        assert_eq!(crate::names::card(&item.key()), crate::names::Card { name: "Neon floor".into(), tags: vec!["library-test-tag".into(), "blue".into()] });
        assert!(item.has("NEON") && item.has("BLUE TWIST") && item.label() == "Neon floor");
        // Names someone else gave may point anywhere: only the track's own
        // files and those in the user's places are listed.
        let outside = tempfile::tempdir().unwrap();
        std::fs::write(outside.path().join("private.png"), b"x").unwrap();
        std::fs::write(library.root.join("mine.png"), b"x").unwrap();
        let png = |path: PathBuf| Dragged::Texture(TextureDrag::Png(path));
        let (private, up, mine) = (png(outside.path().join("private.png")), png(library.root.join("../private.png")), png(library.root.join("mine.png")));
        for each in [&private, &up, &mine] {
            crate::names::set(&each.key(), crate::names::Card { name: "Neon floor".into(), tags: vec!["library-test-tag".into()] }).unwrap();
        }
        let listed = library.tagged_items(Shelf::Textures, "library-test-tag");
        assert!(listed.contains(&mine) && listed.contains(&item) && !listed.contains(&private) && !listed.contains(&up), "{listed:?}");
        assert!(private.hint().contains("private.png"), "a name does not hide the file");
        for each in [&private, &up, &mine] {
            crate::names::set(&each.key(), Default::default()).unwrap();
        }
        // Its tag is a filter of its own.
        library.tag = Some("library-test-tag".into());
        let (_, wide) = window(&ctx, &mut library, Shelf::Textures, size, vec![]);
        assert!(wide <= size[0] + 1.0, "{wide}");
        crate::names::set(&item.key(), Default::default()).unwrap();
    }

    #[test]
    fn a_favorite_is_named_and_found_again() {
        for item in [
            Dragged::Model(Asset::Glb("models/a:b.glb".into())),
            Dragged::Model(Asset::Retail { stage: 25, model: "SAN_BIG_GATE".into() }),
        ] {
            assert_eq!(Dragged::from_key(Shelf::Models, &item.key()), Some(item));
        }
        for item in [TextureDrag::Png("/a/b.png".into()), TextureDrag::Retail { stage: 3, texture: 12 }].map(Dragged::Texture) {
            assert_eq!(Dragged::from_key(Shelf::Textures, &item.key()), Some(item));
        }
        assert_eq!(Dragged::from_key(Shelf::Textures, "retail:x:y"), None);
    }

    #[test]
    fn a_png_is_previewed_at_its_own_size_from_any_list() {
        let dir = tempfile::tempdir().unwrap();
        let mut png = Vec::new();
        let mut encoder = png::Encoder::new(&mut png, 300, 200);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.write_header().unwrap().write_image_data(&vec![200u8; 300 * 200 * 4]).unwrap();
        let file = dir.path().join("t.png");
        std::fs::write(&file, &png).unwrap();
        let mut library = AssetLibrary::new(dir.path().to_path_buf(), PathBuf::from("/nonexistent.iso"));
        let ctx = egui::Context::default();
        let start = std::time::Instant::now();
        while library.png(&file).is_none() && start.elapsed() < std::time::Duration::from_secs(10) {
            run(&ctx, &mut library);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(library.png(&file).unwrap().unwrap().size, [300, 200]);
        // A file outside the track and the person's folders is not read.
        let outside = tempfile::tempdir().unwrap();
        std::fs::write(outside.path().join("t.png"), &png).unwrap();
        assert!(library.png(&outside.path().join("t.png")).unwrap().is_err());
    }

    #[test]
    fn a_model_turns_under_the_mouse_until_it_is_dragged_or_spin_is_off() {
        let mut library = AssetLibrary::new(PathBuf::from("/nowhere"), PathBuf::from("/nonexistent.iso"));
        let asset = Asset::Glb("box.glb".into());
        library.meshes.insert(asset.clone(), std::sync::Arc::new(vec![([[0.0; 3], [9.0, 0.0, 0.0], [0.0, 9.0, 0.0]], [255; 3])]));
        let ctx = egui::Context::default();
        let mut time = 0.0;
        let mut turned = |library: &mut AssetLibrary, focused: bool, events: Vec<egui::Event>| {
            time += 0.05;
            let before = library.views[1].turned_to();
            let mut input = egui::RawInput { events, time: Some(time), ..Default::default() };
            input.viewports.entry(egui::ViewportId::ROOT).or_default().focused = Some(focused);
            let _ = ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let (rect, response) = ui.allocate_exact_size(egui::vec2(200.0, 200.0), egui::Sense::click_and_drag());
                    library.model_canvas(ui, 1, &asset, rect, &response);
                });
            });
            library.views[1].turned_to() != before
        };
        let at = egui::pos2(100.0, 100.0);
        let button = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        turned(&mut library, true, vec![]);
        assert!(turned(&mut library, true, vec![]));
        turned(&mut library, true, vec![egui::Event::PointerMoved(at)]);
        assert!(turned(&mut library, true, vec![]), "pointed at");
        assert!(turned(&mut library, false, vec![]), "with another window in front");
        turned(&mut library, true, vec![button(true)]);
        assert!(!turned(&mut library, true, vec![]), "held");
        assert!(turned(&mut library, true, vec![egui::Event::PointerMoved(at + egui::vec2(30.0, 0.0))]), "dragged");
        assert!(!turned(&mut library, true, vec![]), "held where it was dragged to");
        turned(&mut library, true, vec![button(false)]);
        assert!(turned(&mut library, true, vec![]), "let go");
        library.look.spin = false;
        assert!(!turned(&mut library, true, vec![]), "Spin off");
    }

    #[test]
    fn a_search_narrows_the_stages_whatever_its_case() {
        let mut library = AssetLibrary::new(PathBuf::from("/nowhere"), PathBuf::from("/nonexistent.iso"));
        assert_eq!(library.stages_found("TWIST"), [1]);
        assert_eq!(library.stages_found("NO STAGE IS CALLED THIS").len(), gx_track::RETAIL_COURSE_SLOTS.len());
        library.venue = Some(Venue::MuteCity);
        let mute = library.stages_found("");
        assert!(mute.contains(&1) && mute.len() < 12, "{mute:?}");
        library.venue = None;
        assert_eq!(library.stages_found("MUTE CITY"), mute, "a venue can be searched for by name");
    }
}
