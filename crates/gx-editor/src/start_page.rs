//! Start Page & Community Track Browser — even, responsive layout styled
//! with the active GX Forge theme (Editorial Black by default, Slate Studio optional).

use crate::jobs;
use crate::theme::{self, Palette};
use eframe::egui;
use crate::presets::Starter;
use gx_track::layout::Layout;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const RECENT_TRACKS_PREF: crate::settings::Pref =
    crate::settings::Pref { name: "recent_tracks", legacy: "gx_recent_tracks" };
const GP_MOD_PREF: crate::settings::Pref =
    crate::settings::Pref { name: "gp_mod_builder", legacy: "gx_gp_mod_builder" };

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct SavedGpMod {
    name: String,
    slots: Vec<(u8, String)>,
}

const MAX_CONTENT_WIDTH: f32 = 1040.0;
const GRID_GAP: f32 = 12.0;
const MIN_CARD_WIDTH: f32 = 220.0;
const CARD_PADDING: i8 = 12;
const CARD_BORDER: f32 = 1.0;
const VERTICAL_CARD_HEIGHT: f32 = 184.0;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecentTrackEntry {
    pub path: String,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub last_opened_secs: u64,
}

/// The picture on "Blank": a start line and a little road, with nothing
/// round it.
const START_LINE: &[[f32; 2]] = &[[0.0, 0.0], [0.0, -20.0]];

#[derive(Clone, Debug)]
struct ProjectSummary {
    name: String,
    nodes: usize,
    venue: &'static str,
    width: f32,
    modified_secs: u64,
    outline: Vec<[f32; 2]>,
    exists: bool,
}

#[derive(Clone, Debug)]
struct PackCard {
    path: PathBuf,
    name: String,
    author: String,
    course: u8,
    lap: f32,
    outline: Vec<[f32; 2]>,
    has_layout: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
enum HubTab {
    #[default]
    Home,
    Community,
    GrandPrixMods,
    Machines,
}

#[derive(Clone, Debug)]
pub enum StartAction {
    OpenTrack(PathBuf),
    NewTrack(Box<Layout>),
    /// A track that is this in-game course.
    NewFromCourse(u8),
    OpenTrackDialog,
    ImportRetailIso,
    OpenCommunityPack(PathBuf),
    BuildGrandPrixMod {
        name: String,
        assignments: Vec<(u8, PathBuf)>,
        bgm: Vec<(u8, PathBuf)>,
    },
    ExportGrandPrixIso {
        name: String,
        assignments: Vec<(u8, PathBuf)>,
    },
    LaunchFzgxPc,
}

struct Deleting {
    path: String,
    contents: Result<crate::trash::Contents, String>,
    /// Why the trash did not take it.
    problem: Option<String>,
}

/// The folder whose packs are listed.
const PACKS_FOLDER: crate::settings::Pref = crate::settings::Pref { name: "packs_folder", legacy: "" };

#[derive(Default)]
pub struct StartPageState {
    /// The track to be deleted, while that is asked.
    deleting: Option<Deleting>,
    tab: HubTab,
    loaded_recents: bool,
    stale: bool,
    recents: Vec<RecentTrackEntry>,
    summaries: HashMap<String, ProjectSummary>,
    community_dir: String,
    /// Where the chooser of a pack, or of the folder of packs, answers.
    pack_browse_rx: Option<std::sync::mpsc::Receiver<PathBuf>>,
    community_packs: Vec<PackCard>,
    community_scanned: bool,
    search: String,
    gp_cup: usize,
    gp_mod_name: String,
    gp_slots: HashMap<u8, PathBuf>,
    gp_bgm: HashMap<u8, PathBuf>,
    gp_browse_rx: Option<std::sync::mpsc::Receiver<(u8, PathBuf)>>,
    gp_bgm_rx: Option<std::sync::mpsc::Receiver<(u8, PathBuf)>>,
    pub gp_build_rx: Option<std::sync::mpsc::Receiver<Result<String, String>>>,
    pub gp_status: Option<Result<String, String>>,
    new_track: crate::new_track::NewTrack,
    machine_selected: usize,
}

#[derive(Clone, Copy, Debug)]
struct LayoutMetrics {
    content_w: f32,
    side_margin: f32,
    cols: usize,
    card_w: f32,
}

impl LayoutMetrics {
    fn for_width(viewport_w: f32) -> Self {
        let viewport_w = viewport_w.max(0.0);
        let pad_x = if viewport_w >= 760.0 {
            24.0
        } else if viewport_w >= 480.0 {
            16.0
        } else {
            10.0
        };
        let usable = (viewport_w - 2.0 * pad_x).max(0.0);
        let content_w = usable.min(MAX_CONTENT_WIDTH);
        let side_margin = ((viewport_w - content_w) * 0.5).max(0.0);
        let cols = (((content_w + GRID_GAP) / (MIN_CARD_WIDTH + GRID_GAP)).floor() as usize).clamp(1, 3);
        let card_w = ((content_w - (cols as f32 - 1.0) * GRID_GAP) / cols as f32).max(1.0);
        Self { content_w, side_margin, cols, card_w }
    }
}

fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn format_ago(secs: u64) -> String {
    if secs == 0 {
        return "—".into();
    }
    let diff = now_secs().saturating_sub(secs);
    if diff < 60 {
        "just now".into()
    } else if diff < 3600 {
        format!("{}m ago", diff / 60)
    } else if diff < 86_400 {
        format!("{}h ago", diff / 3600)
    } else {
        format!("{}d ago", diff / 86_400)
    }
}

fn read_project_summary(path: &Path) -> ProjectSummary {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string());
    let layout_path = path.join("layout.json");
    if !layout_path.is_file() {
        return ProjectSummary {
            name,
            nodes: 0,
            venue: "Missing",
            width: 0.0,
            modified_secs: 0,
            outline: Vec::new(),
            exists: false,
        };
    }
    let modified_secs = std::fs::metadata(&layout_path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let parsed: Option<Layout> = std::fs::read_to_string(&layout_path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok());
    if let Some(layout) = parsed {
        let outline = crate::presets::outline_of(&layout);
        ProjectSummary {
            name,
            nodes: layout.points.len(),
            venue: match (&layout.course, layout.atmosphere.venue) {
                (Some(course), gx_track::atmosphere::Venue::SlotDefault) => gx_track::courses::course_name(course.stage).map_or("In-game course", |c| c.1),
                (_, gx_track::atmosphere::Venue::SlotDefault) => "Your own",
                (_, venue) => venue.label(),
            },
            width: layout.width,
            modified_secs,
            outline,
            exists: true,
        }
    } else {
        ProjectSummary {
            name,
            nodes: 0,
            venue: "Custom",
            width: 0.0,
            modified_secs,
            outline: Vec::new(),
            exists: true,
        }
    }
}

/// `outline` with its first point again at its end, as a closed lap is drawn.
pub fn closed(mut outline: Vec<[f32; 2]>) -> Vec<[f32; 2]> {
    if outline.len() >= 3 && outline.first() != outline.last() {
        outline.push(outline[0]);
    }
    outline
}

/// The road through `outline`, from its start; a lap comes [`closed`].
pub fn paint_minimap(painter: &egui::Painter, rect: egui::Rect, outline: &[[f32; 2]], accent: egui::Color32, pal: Palette) {
    let radius = egui::CornerRadius::same(pal.radius);
    painter.rect_filled(rect, radius, pal.bg);
    painter.rect_stroke(rect, radius, egui::Stroke::new(1.0_f32, pal.border), egui::StrokeKind::Inside);
    if outline.len() < 2 {
        return;
    }
    let pad = rect.width().min(rect.height()).min(28.0) * 0.16;
    let inner = rect.shrink(pad.clamp(4.0, 10.0));
    if inner.width() <= 1.0 || inner.height() <= 1.0 {
        return;
    }
    let (mut min_x, mut max_x) = (f32::MAX, f32::MIN);
    let (mut min_z, mut max_z) = (f32::MAX, f32::MIN);
    for &[x, z] in outline {
        min_x = min_x.min(x);
        max_x = max_x.max(x);
        min_z = min_z.min(z);
        max_z = max_z.max(z);
    }
    // (Two points are no lap: a short line, not one that fills the picture.)
    let least = if outline.len() == 2 { 50.0 } else { 1.0 };
    let dx = (max_x - min_x).max(1.0);
    let dz = (max_z - min_z).max(least);
    let scale = (inner.width() / dx).min(inner.height() / dz);
    let cx = (min_x + max_x) * 0.5;
    let cz = (min_z + max_z) * 0.5;
    let to_screen = |[x, z]: [f32; 2]| {
        egui::pos2(inner.center().x + (x - cx) * scale, inner.center().y + (z - cz) * scale)
    };
    let pts: Vec<egui::Pos2> = outline.iter().copied().map(to_screen).collect();
    painter.add(egui::Shape::line(pts.clone(), egui::Stroke::new(2.0_f32, accent)));
    if let Some(&start) = pts.first() {
        painter.circle_filled(start, 3.0, egui::Color32::from_rgb(72, 168, 96));
    }
}

pub fn record_recent_track(ctx: &egui::Context, path: &Path) {
    let key = path.to_string_lossy().into_owned();
    let mut list: Vec<RecentTrackEntry> = crate::settings::get(ctx, RECENT_TRACKS_PREF).unwrap_or_default();
    let was_pinned = list.iter().find(|e| e.path == key).is_some_and(|e| e.pinned);
    list.retain(|e| e.path != key);
    list.insert(0, RecentTrackEntry { path: key, pinned: was_pinned, last_opened_secs: now_secs() });
    list.truncate(24);
    let _ = crate::settings::set(ctx, RECENT_TRACKS_PREF, list);
}

/// Where a person keeps their tracks: beside the one opened last.
pub fn tracks_folder(ctx: &egui::Context) -> Option<PathBuf> {
    let list: Vec<RecentTrackEntry> = crate::settings::get(ctx, RECENT_TRACKS_PREF).unwrap_or_default();
    let beside = list.iter().filter_map(|e| Path::new(&e.path).parent()).find(|p| p.is_dir()).map(Path::to_path_buf);
    beside.or_else(|| {
        let home = crate::paths::home()?;
        Some(home.join("Documents")).filter(|d| d.is_dir()).or(Some(home))
    })
}

fn card_frame(pal: Palette) -> egui::Frame {
    egui::Frame::NONE
        .fill(pal.panel)
        .stroke(egui::Stroke::new(1.0_f32, pal.border))
        .corner_radius(egui::CornerRadius::same(pal.radius))
        .inner_margin(egui::Margin::same(CARD_PADDING))
}

/// One of the three ways to begin: a picture, a name, a few words, a button.
/// A click anywhere on it counts.
fn start_card(ui: &mut egui::Ui, width: f32, lying: bool, picture: &[[f32; 2]], words: [&str; 3], open: bool, pal: Palette) -> bool {
    let (clicked, whole) = whole_card(ui, pal, |ui| start_card_contents(ui, width, lying, picture, words, open, pal));
    clicked || whole
}

/// A card that is one large button, with smaller ones on it; whether it was
/// clicked beside those.
fn whole_card<R>(ui: &mut egui::Ui, pal: Palette, card: impl FnOnce(&mut egui::Ui) -> R) -> (R, bool) {
    let whole = ui.scope_builder(egui::UiBuilder::new().sense(egui::Sense::click()), card);
    if whole.response.contains_pointer() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        ui.painter().rect_stroke(whole.response.rect, egui::CornerRadius::same(pal.radius), egui::Stroke::new(1.0_f32, pal.accent), egui::StrokeKind::Inside);
    }
    (whole.inner, whole.response.clicked())
}

fn start_card_contents(ui: &mut egui::Ui, width: f32, lying: bool, picture: &[[f32; 2]], words: [&str; 3], open: bool, pal: Palette) -> bool {
    let [name, about, button] = words;
    let mut clicked = false;
    let edge = if open { pal.accent } else { pal.border };
    if lying {
        card_box(ui, width, 80.0, pal, edge, |ui| {
            ui.horizontal(|ui| {
                let (rect, resp) = ui.allocate_exact_size(egui::vec2(96.0, 56.0), egui::Sense::click());
                paint_minimap(ui.painter(), rect, picture, pal.accent, pal);
                ui.add_space(10.0);
                let text_w = (ui.available_width() - 78.0 - ui.spacing().item_spacing.x).max(1.0);
                ui.allocate_ui_with_layout(egui::vec2(text_w, 56.0), egui::Layout::top_down(egui::Align::LEFT), |ui| {
                    ui.set_max_width(text_w);
                    ui.add_space(8.0);
                    truncated_title(ui, name, None);
                    truncated_meta(ui, about, pal);
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    clicked = ui.button(button).clicked() || resp.clicked();
                });
            });
        });
    } else {
        card_box(ui, width, VERTICAL_CARD_HEIGHT, pal, edge, |ui| {
            let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 72.0), egui::Sense::click());
            paint_minimap(ui.painter(), rect, picture, pal.accent, pal);
            ui.add_space(8.0);
            truncated_title(ui, name, None);
            truncated_meta(ui, about, pal);
            ui.add_space(8.0);
            clicked = ui.button(button).clicked() || resp.clicked();
        });
    }
    clicked
}

/// `cards` of them, `m.cols` to a row.
fn card_rows(ui: &mut egui::Ui, m: LayoutMetrics, cards: usize, mut card: impl FnMut(&mut egui::Ui, usize)) {
    for row in (0..cards).collect::<Vec<_>>().chunks(m.cols) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = GRID_GAP;
            row.iter().for_each(|&k| card(ui, k));
        });
        ui.add_space(GRID_GAP);
    }
}

/// A track to begin with, standing or `lying`.
fn starter_card(ui: &mut egui::Ui, width: f32, lying: bool, starter: &Starter, outline: &[[f32; 2]], pal: Palette, action: &mut Option<StartAction>) {
    if start_card(ui, width, lying, outline, [&starter.name, &starter.about, "Create"], false, pal) {
        *action = Some(StartAction::NewTrack(Box::new(starter.layout.clone())));
    }
}

/// The tracks that are ready to race.
fn ready_tracks(ui: &mut egui::Ui, m: LayoutMetrics, lying: bool, presets: &crate::presets::Presets, pal: Palette, action: &mut Option<StartAction>) {
    if presets.tracks.is_empty() {
        return;
    }
    ui.weak("Or a track that is ready:");
    ui.add_space(6.0);
    card_rows(ui, m, presets.tracks.len(), |ui, k| {
        let starter = &presets.tracks[k];
        starter_card(ui, m.card_w, lying, starter, &starter.outline(), pal, action);
    });
}

fn centered_block<R>(ui: &mut egui::Ui, m: LayoutMetrics, add_contents: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let theme_spacing_x = ui.ctx().style().spacing.item_spacing.x;
    let mut ret = None;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        if m.side_margin > 0.0 {
            ui.add_space(m.side_margin);
        }
        ui.allocate_ui_with_layout(
            egui::vec2(m.content_w, 0.0),
            egui::Layout::top_down(egui::Align::LEFT),
            |ui| {
                ui.spacing_mut().item_spacing.x = theme_spacing_x;
                ui.set_min_width(m.content_w);
                ui.set_max_width(m.content_w);
                ret = Some(add_contents(ui));
            },
        );
    });
    ret.expect("centered_block closure always executes")
}

fn card_box(
    ui: &mut egui::Ui,
    width: f32,
    min_height: f32,
    pal: Palette,
    border_color: egui::Color32,
    add_contents: impl FnOnce(&mut egui::Ui),
) -> egui::Response {
    let theme_spacing_x = ui.ctx().style().spacing.item_spacing.x;
    let inset = f32::from(CARD_PADDING) + CARD_BORDER;
    let inner_w = (width - 2.0 * inset).max(1.0);
    let inner_h = (min_height - 2.0 * inset).max(0.0);
    ui.allocate_ui_with_layout(
        egui::vec2(width, min_height),
        egui::Layout::top_down(egui::Align::LEFT),
        |ui| {
            ui.spacing_mut().item_spacing.x = theme_spacing_x;
            ui.set_min_width(width);
            ui.set_max_width(width);
            card_frame(pal)
                .stroke(egui::Stroke::new(CARD_BORDER, border_color))
                .show(ui, |ui| {
                    ui.set_min_width(inner_w);
                    ui.set_max_width(inner_w);
                    if inner_h > 0.0 {
                        ui.set_min_height(inner_h);
                    }
                    add_contents(ui);
                })
                .response
        },
    )
    .inner
}

fn truncated_title(ui: &mut egui::Ui, text: &str, size: Option<f32>) -> egui::Response {
    let mut rt = egui::RichText::new(text).strong();
    if let Some(sz) = size {
        rt = rt.size(sz);
    }
    ui.add(egui::Label::new(rt).selectable(false).truncate())
}

fn truncated_meta(ui: &mut egui::Ui, text: &str, pal: Palette) -> egui::Response {
    ui.add(egui::Label::new(egui::RichText::new(text).small().color(pal.muted)).selectable(false).truncate())
}

impl StartPageState {
    /// A track was opened or left: the list and its pictures are read again.
    pub fn tracks_changed(&mut self) {
        self.stale = true;
    }

    fn ensure_loaded(&mut self, ctx: &egui::Context) {
        if std::mem::take(&mut self.stale) {
            self.recents = crate::settings::get(ctx, RECENT_TRACKS_PREF).unwrap_or_default();
            self.summaries.clear();
        }
        if !self.loaded_recents {
            self.loaded_recents = true;
            self.recents = crate::settings::get(ctx, RECENT_TRACKS_PREF).unwrap_or_default();
            if let Some(saved) = crate::settings::get::<SavedGpMod>(ctx, GP_MOD_PREF) {
                self.gp_mod_name = saved.name;
                self.gp_slots = saved.slots.into_iter().map(|(s, p)| (s, PathBuf::from(p))).collect();
            }
        }
        if self.community_dir.is_empty()
            && let Some(home) = crate::paths::home()
        {
            self.community_dir = home.join("gx-forge-packs").display().to_string();
        }
    }

    fn save_gp_mod(&self, ctx: &egui::Context) {
        let mut slots: Vec<(u8, String)> = self
            .gp_slots
            .iter()
            .map(|(&s, p)| (s, p.display().to_string()))
            .collect();
        slots.sort_by_key(|(s, _)| *s);
        let _ = crate::settings::set(ctx, GP_MOD_PREF, SavedGpMod { name: self.gp_mod_name.clone(), slots });
    }

    fn save_recents(&self, ctx: &egui::Context) {
        let _ = crate::settings::set(ctx, RECENT_TRACKS_PREF, self.recents.clone());
    }

    fn summary(&mut self, path: &str) -> ProjectSummary {
        self.summaries
            .entry(path.to_string())
            .or_insert_with(|| read_project_summary(Path::new(path)))
            .clone()
    }

    fn scan_community_dir(&mut self) {
        self.community_scanned = true;
        self.community_packs.clear();
        let Ok(entries) = std::fs::read_dir(Path::new(&self.community_dir)) else { return };
        for entry in entries.flatten() {
            let p = entry.path();
            if p.extension().and_then(|e| e.to_str()) != Some("fzcourse") {
                continue;
            }
            if p.metadata().is_ok_and(|m| m.len() <= gx_project::pack::MAX_PACK as u64)
                && let Ok(text) = std::fs::read(&p)
                && let Ok(pack) = gx_project::pack::CoursePack::read(&text)
            {
                self.community_packs.push(PackCard {
                    path: p,
                    name: pack.name,
                    author: pack.author,
                    course: pack.course,
                    lap: pack.track.lap,
                    outline: closed(pack.track.outline),
                    has_layout: pack.layout.is_some(),
                });
            }
        }
    }

    /// The three ways to begin, side by side, and what the opened one asks.
    fn show_starts(&mut self, ui: &mut egui::Ui, m: LayoutMetrics, pal: Palette, iso: Option<&Path>, presets: &crate::presets::Presets, action: &mut Option<StartAction>) {
        use crate::new_track::{self, Kind, LOOP_SIZE};
        // (One to a row they lie, if there is room for the words.)
        let lying = m.cols == 1 && m.content_w >= 380.0;
        let loop_picture: Vec<[f32; 2]> = Starter { name: String::new(), about: String::new(), layout: self.new_track.layout() }.outline();
        let course_picture = iso.map(|iso| self.new_track.outline(ui.ctx(), iso, 1).to_vec()).unwrap_or_default();
        card_rows(ui, m, 3, |ui, k| {
            let open = self.new_track.open;
            let mut toggle = |kind: Kind| self.new_track.open = if open == Some(kind) { None } else { Some(kind) };
            match k {
                0 => {
                    let blank = Starter::draw_your_own();
                    starter_card(ui, m.card_w, lying, &blank, START_LINE, pal, action);
                }
                1 => {
                    if start_card(ui, m.card_w, lying, &loop_picture, ["Circle or oval", "a closed lap, ready to shape and race", "Choose"], open == Some(Kind::Loop), pal) {
                        toggle(Kind::Loop);
                    }
                }
                _ => {
                    if start_card(ui, m.card_w, lying, &course_picture, ["An in-game course", "complete, exactly as in the game", "Choose"], open == Some(Kind::Course), pal) {
                        toggle(Kind::Course);
                    }
                }
            }
        });
        match self.new_track.open {
            None => {}
            Some(Kind::Loop) => {
                let new = &mut self.new_track;
                ui.horizontal_wrapped(|ui| {
                    ui.selectable_value(&mut new.round, true, "Circle");
                    ui.selectable_value(&mut new.round, false, "Oval");
                    ui.separator();
                    ui.label(if new.round { "Size" } else { "Across" });
                    ui.add(egui::DragValue::new(&mut new.size[0]).range(LOOP_SIZE).speed(10.0).max_decimals(0));
                    if !new.round {
                        ui.label("Along");
                        ui.add(egui::DragValue::new(&mut new.size[1]).range(LOOP_SIZE).speed(10.0).max_decimals(0));
                    }
                    ui.label("Road width");
                    ui.add(egui::DragValue::new(&mut new.width).range(20.0..=300.0).speed(1.0).max_decimals(0));
                    if ui.button(egui::RichText::new("Create").strong()).clicked() {
                        *action = Some(StartAction::NewTrack(Box::new(new.layout())));
                    }
                });
                ui.add_space(GRID_GAP);
                ready_tracks(ui, m, lying, presets, pal, action);
            }
            Some(Kind::Course) => {
                let Some(iso) = iso else {
                    ui.weak("The courses are read from your game disc: choose it with “Choose the disc and the game…” first.");
                    ui.add_space(GRID_GAP);
                    return;
                };
                ui.horizontal_wrapped(|ui| {
                    for (k, cup) in gx_track::courses::CUPS.iter().enumerate() {
                        ui.selectable_value(&mut self.new_track.cup, Some(k), *cup);
                    }
                    ui.selectable_value(&mut self.new_track.cup, None, "Story").on_hover_text("The story's courses");
                });
                ui.add_space(6.0);
                let courses = new_track::courses(self.new_track.cup);
                card_rows(ui, m, courses.len(), |ui, k| {
                    let course = courses[k];
                    let outline = self.new_track.outline(ui.ctx(), iso, course).to_vec();
                    if start_card(ui, m.card_w, lying, &outline, [&new_track::title(course), &new_track::about(course), "Create"], false, pal) {
                        *action = Some(StartAction::NewFromCourse(course));
                    }
                });
            }
        }
    }

    /// The ways to begin a track, in a window of their own (File → New track).
    pub fn new_track_window(&mut self, ctx: &egui::Context, open: &mut bool, iso: Option<&Path>) -> Option<StartAction> {
        let mut action = None;
        let room = ctx.content_rect().size();
        crate::kit::dialog(ctx, "New track", open)
            .resizable(false)
            .fixed_size([(room.x - 60.0).clamp(280.0, 820.0), (room.y - 120.0).clamp(200.0, 620.0)])
            .show(ctx, |ui| {
                let pal = theme::palette(ui.ctx());
                ui.label("How do you want to begin?");
                ui.add_space(6.0);
                egui::ScrollArea::vertical().auto_shrink([false, true]).show(ui, |ui| {
                    let m = LayoutMetrics::for_width(ui.available_width());
                    let presets = crate::presets::all();
                    centered_block(ui, m, |ui| {
                        self.show_starts(ui, m, pal, iso, &presets, &mut action);
                        if self.new_track.open.is_none() {
                            ready_tracks(ui, m, m.cols == 1 && m.content_w >= 380.0, &presets, pal, &mut action);
                        }
                    });
                });
            });
        action
    }

    /// The question before a track is deleted, and its answer.
    fn delete_window(&mut self, ctx: &egui::Context) {
        let Some(mut asked) = self.deleting.take() else { return };
        let trash = crate::trash::home_trash().filter(|_| asked.problem.is_none());
        let (mut go, mut cancel) = (false, false);
        // (Nothing behind it can be clicked while it asks.)
        let modal = egui::Modal::new(egui::Id::new("delete_track")).frame(egui::Frame::window(&ctx.style()).inner_margin(14)).show(ctx, |ui| {
            ui.set_width(440.0);
            let pal = theme::palette(ui.ctx());
            ui.heading("Delete this track?");
            ui.add_space(6.0);
            ui.strong(Path::new(&asked.path).file_name().map_or(asked.path.clone(), |n| n.to_string_lossy().into_owned()));
            ui.add(egui::Label::new(egui::RichText::new(&asked.path).weak()).wrap());
            ui.add_space(6.0);
            match &asked.contents {
                Ok(there) => {
                    ui.add(egui::Label::new(format!("The whole folder goes: {} files, {:.0} MB. Course packs and game discs you exported elsewhere stay.", there.files, there.bytes as f64 / 1e6)).wrap());
                    if !there.other.is_empty() {
                        ui.add(egui::Label::new(egui::RichText::new(format!("It also holds what is not part of the track: {}.", there.other.join(", "))).color(pal.amber)).wrap());
                    }
                }
                Err(why) => {
                    ui.add(egui::Label::new(egui::RichText::new(why).color(pal.amber)).wrap());
                }
            }
            if let Some(problem) = &asked.problem {
                ui.add(egui::Label::new(egui::RichText::new(format!("It is still there: {problem}.")).color(pal.amber)).wrap());
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if asked.contents.is_ok() {
                    let (label, hint) = if trash.is_some() { ("Move to the trash", "You can take it out of the trash again") } else { ("Delete for good", "It cannot be brought back") };
                    go = ui.button(label).on_hover_text(hint).clicked();
                }
                cancel = ui.button("Keep it").clicked();
            });
        });
        if go {
            let folder = Path::new(&asked.path);
            match trash.map_or_else(|| crate::trash::for_good(folder), |trash| crate::trash::to_trash(folder, &trash)) {
                Ok(()) => {
                    self.recents.retain(|e| e.path != asked.path);
                    self.summaries.remove(&asked.path);
                    self.save_recents(ctx);
                }
                Err(problem) => {
                    asked.problem = Some(problem);
                    self.deleting = Some(asked);
                }
            }
        } else if !cancel && !modal.should_close() {
            self.deleting = Some(asked);
        }
    }

    pub fn ui(&mut self, ui: &mut egui::Ui, iso: Option<&Path>) -> Option<StartAction> {
        self.delete_window(ui.ctx());
        self.ensure_loaded(ui.ctx());
        let source_iso_ready = iso.is_some();
        let pal = theme::palette(ui.ctx());
        let mut action: Option<StartAction> = None;

        // Clean full-width top header bar with centered inner controls matching the page column.
        let header_metrics = LayoutMetrics::for_width(ui.available_width());
        let bar_resp = egui::Frame::NONE
            .fill(pal.bar)
            .inner_margin(egui::Margin::symmetric(0, 10))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                centered_block(ui, header_metrics, |ui| {
                    self.show_header_contents(ui, header_metrics, pal, source_iso_ready, &mut action);
                });
            });
        let bar_rect = bar_resp.response.rect;
        ui.painter().line_segment(
            [bar_rect.left_bottom(), bar_rect.right_bottom()],
            egui::Stroke::new(1.0_f32, pal.border),
        );

        // Poll background Grand Prix mod folder picker & build worker.
        if let Some((slot, path)) = jobs::poll(&mut self.gp_browse_rx).and_then(jobs::Ended::answer) {
            self.gp_slots.insert(slot, path);
            self.save_gp_mod(ui.ctx());
        }
        if let Some((slot, path)) = jobs::poll(&mut self.gp_bgm_rx).and_then(jobs::Ended::answer) {
            self.gp_bgm.insert(slot, path);
        }
        if let Some(ended) = jobs::poll(&mut self.gp_build_rx) {
            self.gp_status = Some(ended.result("The build"));
        }
        if self.gp_browse_rx.is_some() || self.gp_bgm_rx.is_some() || self.gp_build_rx.is_some() {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(80));
        }

        // Scrollable, centered content column that adapts cleanly to any window size.
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            let m = LayoutMetrics::for_width(ui.available_width());
            ui.add_space(18.0);
            centered_block(ui, m, |ui| match self.tab {
                HubTab::Home => self.show_home_tab(ui, m, pal, iso, &mut action),
                HubTab::Community => self.show_community_tab(ui, m, pal, &mut action),
                HubTab::GrandPrixMods => self.show_grand_prix_tab(ui, m, pal, source_iso_ready, &mut action),
                HubTab::Machines => crate::machines_page::show(ui, &mut self.machine_selected, |ui, picked, add| {
                    card_box(ui, m.content_w, 0.0, pal, if picked { pal.accent } else { pal.border }, |ui| add(ui));
                }),
            });
            ui.add_space(20.0);
        });

        action
    }

    fn show_header_contents(
        &mut self,
        ui: &mut egui::Ui,
        m: LayoutMetrics,
        pal: Palette,
        source_iso_ready: bool,
        action: &mut Option<StartAction>,
    ) {
        if m.content_w >= 640.0 {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("GX FORGE").strong().color(pal.accent));
                ui.separator();
                ui.selectable_value(&mut self.tab, HubTab::Home, "Tracks");
                ui.selectable_value(&mut self.tab, HubTab::Community, "Packs");
                ui.selectable_value(&mut self.tab, HubTab::GrandPrixMods, "Grand Prix Mods");
                ui.selectable_value(&mut self.tab, HubTab::Machines, "Machines");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Paths…").clicked() {
                        *action = Some(StartAction::ImportRetailIso);
                    }
                    if ui.button("Open…").clicked() {
                        *action = Some(StartAction::OpenTrackDialog);
                    }
                    if !source_iso_ready {
                        ui.colored_label(pal.amber, "No game disc");
                    }
                });
            });
        } else {
            // Compact 2-row header for narrow windows — never overlaps or clips.
            ui.horizontal_wrapped(|ui| {
                ui.label(egui::RichText::new("GX FORGE").strong().color(pal.accent));
                ui.separator();
                ui.selectable_value(&mut self.tab, HubTab::Home, "Tracks");
                ui.selectable_value(&mut self.tab, HubTab::Community, "Packs");
                let gp_lbl = if m.content_w < 440.0 { "GP Mods" } else { "Grand Prix Mods" };
                ui.selectable_value(&mut self.tab, HubTab::GrandPrixMods, gp_lbl);
                ui.selectable_value(&mut self.tab, HubTab::Machines, "Machines");
                if !source_iso_ready && m.content_w >= 460.0 {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.colored_label(pal.amber, "No game disc");
                    });
                }
            });
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                if ui.button("Open…").clicked() {
                    *action = Some(StartAction::OpenTrackDialog);
                }
                if ui.button("Paths…").clicked() {
                    *action = Some(StartAction::ImportRetailIso);
                }
                if !source_iso_ready && m.content_w < 400.0 {
                    ui.colored_label(pal.amber, "No game disc");
                }
            });
        }
    }

    fn show_home_tab(&mut self, ui: &mut egui::Ui, m: LayoutMetrics, pal: Palette, iso: Option<&Path>, action: &mut Option<StartAction>) {
        // 0. Nothing can be made without the disc: that comes first.
        if iso.is_none() {
            card_box(ui, m.content_w, 0.0, pal, pal.accent, |ui| {
                ui.strong("First: your game disc");
                ui.add(egui::Label::new(egui::RichText::new("Tracks are built from your own F-Zero GX disc (USA, GFZE01) as an .iso file. It is only read, never changed.").weak()).wrap());
                ui.add_space(6.0);
                if ui.button("Choose the disc and the game…").clicked() {
                    *action = Some(StartAction::ImportRetailIso);
                }
            });
            ui.add_space(18.0);
        }

        // 1. Continue last track (full content_w banner, responsive inner layout)
        if let Some(latest) = self.recents.first().cloned() {
            let sum = self.summary(&latest.path);
            if sum.exists {
                ui.label(egui::RichText::new("CONTINUE").strong().color(pal.accent));
                ui.add_space(6.0);
                let meta = format!(
                    "{} pts · {} · {:.0}u · {}",
                    sum.nodes,
                    sum.venue,
                    sum.width,
                    format_ago(sum.modified_secs.max(latest.last_opened_secs)),
                );
                let (_, open) = whole_card(ui, pal, |ui| card_box(ui, m.content_w, 0.0, pal, pal.accent, |ui| {
                    let inner_w = ui.available_width();
                    if inner_w >= 420.0 {
                        ui.horizontal(|ui| {
                            let (rect, resp) = ui.allocate_exact_size(egui::vec2(140.0, 76.0), egui::Sense::click());
                            paint_minimap(ui.painter(), rect, &sum.outline, pal.accent, pal);
                            if resp.clicked() {
                                *action = Some(StartAction::OpenTrack(PathBuf::from(&latest.path)));
                            }
                            ui.add_space(12.0);
                            let text_w = ui.available_width().max(1.0);
                            ui.allocate_ui_with_layout(
                                egui::vec2(text_w, 76.0),
                                egui::Layout::top_down(egui::Align::LEFT),
                                |ui| {
                                    ui.set_max_width(text_w);
                                    truncated_title(ui, &sum.name, Some(15.0)).on_hover_text(&latest.path);
                                    truncated_meta(ui, &meta, pal);
                                    ui.add_space(8.0);
                                    ui.horizontal(|ui| {
                                        if ui.button("Open").clicked() {
                                            *action = Some(StartAction::OpenTrack(PathBuf::from(&latest.path)));
                                        }
                                        if ui.button("Folder").clicked() {
                                            crate::paths::show_folder(Path::new(&latest.path));
                                        }
                                    });
                                },
                            );
                        });
                    } else {
                        let (rect, resp) = ui.allocate_exact_size(egui::vec2(inner_w, 72.0), egui::Sense::click());
                        paint_minimap(ui.painter(), rect, &sum.outline, pal.accent, pal);
                        if resp.clicked() {
                            *action = Some(StartAction::OpenTrack(PathBuf::from(&latest.path)));
                        }
                        ui.add_space(8.0);
                        truncated_title(ui, &sum.name, Some(15.0)).on_hover_text(&latest.path);
                        truncated_meta(ui, &meta, pal);
                        ui.add_space(8.0);
                        ui.horizontal(|ui| {
                            if ui.button("Open").clicked() {
                                *action = Some(StartAction::OpenTrack(PathBuf::from(&latest.path)));
                            }
                            if ui.button("Folder").clicked() {
                                crate::paths::show_folder(Path::new(&latest.path));
                            }
                        });
                    }
                }));
                if open {
                    *action = Some(StartAction::OpenTrack(PathBuf::from(&latest.path)));
                }
                ui.add_space(18.0);
            }
        }

        // 2. New track: draw one, or begin with a ready-made one.
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new("NEW TRACK").strong().color(pal.accent));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.small_button("⟳").on_hover_text("Read the presets folder again").clicked() {
                    crate::presets::reload();
                }
                if ui.small_button("Presets folder").on_hover_text("Starter tracks, moods, motions and kinds of model, yours and what others gave you").clicked()
                    && let Ok(folder) = crate::presets::folder()
                {
                    crate::paths::show_folder(&folder);
                }
            });
        });
        ui.add_space(6.0);
        let presets = crate::presets::all();
        self.show_starts(ui, m, pal, iso, &presets, action);
        if !presets.problems.is_empty() {
            ui.add_space(GRID_GAP);
            for problem in &presets.problems {
                ui.add(egui::Label::new(egui::RichText::new(format!("⚠ {problem}")).small().color(pal.amber)).wrap());
            }
        }

        ui.add_space(20.0);

        // 3. Recent tracks header + filter (aligned to left & right edges of content_w)
        if m.content_w >= 420.0 {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("RECENT TRACKS").strong().color(pal.accent));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add(egui::TextEdit::singleline(&mut self.search).hint_text("Filter…").desired_width(200.0));
                });
            });
        } else {
            ui.label(egui::RichText::new("RECENT TRACKS").strong().color(pal.accent));
            ui.add_space(4.0);
            ui.add(egui::TextEdit::singleline(&mut self.search).hint_text("Filter…").desired_width(m.content_w));
        }
        ui.add_space(6.0);

        if self.recents.is_empty() {
            card_box(ui, m.content_w, 0.0, pal, pal.border, |ui| {
                ui.weak("No tracks yet. Begin one above, or click Open… for one you have.");
            });
            return;
        }
        let needle = self.search.trim().to_ascii_lowercase();
        let mut order: Vec<RecentTrackEntry> = self.recents.clone();
        order.sort_by(|a, b| b.pinned.cmp(&a.pinned).then_with(|| b.last_opened_secs.cmp(&a.last_opened_secs)));
        let filtered: Vec<(RecentTrackEntry, ProjectSummary)> = order
            .into_iter()
            .filter_map(|e| {
                let sum = self.summary(&e.path);
                if !needle.is_empty() && !sum.name.to_ascii_lowercase().contains(&needle) {
                    return None;
                }
                Some((e, sum))
            })
            .collect();

        if filtered.is_empty() {
            card_box(ui, m.content_w, 0.0, pal, pal.border, |ui| {
                ui.weak("No tracks match the current filter.");
            });
            return;
        }

        let mut toggle_pin: Option<String> = None;
        let mut remove_path: Option<String> = None;
        let mut delete: Option<String> = None;
        for (row_idx, row) in filtered.chunks(m.cols).enumerate() {
            if row_idx > 0 {
                ui.add_space(GRID_GAP);
            }
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = GRID_GAP;
                for (entry, sum) in row {
                    let meta = format!(
                        "{} pts · {} · {}",
                        sum.nodes,
                        sum.venue,
                        format_ago(sum.modified_secs.max(entry.last_opened_secs))
                    );
                    let border = if entry.pinned { pal.accent } else { pal.border };
                    let (_, open) = whole_card(ui, pal, |ui| card_box(ui, m.card_w, VERTICAL_CARD_HEIGHT, pal, border, |ui| {
                        let inner_w = ui.available_width();
                        let (rect, resp) = ui.allocate_exact_size(egui::vec2(inner_w, 72.0), egui::Sense::click());
                        paint_minimap(ui.painter(), rect, &sum.outline, if entry.pinned { pal.accent } else { pal.text }, pal);
                        ui.add_space(8.0);
                        truncated_title(ui, &sum.name, None).on_hover_text(&entry.path);
                        truncated_meta(ui, &meta, pal);
                        ui.add_space(8.0);
                        ui.horizontal(|ui| {
                            if ui.add_enabled(sum.exists, egui::Button::new("Open")).clicked() || (sum.exists && resp.clicked()) {
                                *action = Some(StartAction::OpenTrack(PathBuf::from(&entry.path)));
                            }
                            if ui.button(if entry.pinned { "Unpin" } else { "Pin" }).clicked() {
                                toggle_pin = Some(entry.path.clone());
                            }
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if ui.button("×").on_hover_text("Take it off this list; the track stays on your disk").clicked() {
                                    remove_path = Some(entry.path.clone());
                                }
                                if ui.add_enabled(sum.exists, egui::Button::new("Delete…")).on_hover_text("Delete the track itself: you are asked first").clicked() {
                                    delete = Some(entry.path.clone());
                                }
                            });
                        });
                    }));
                    if open && sum.exists {
                        *action = Some(StartAction::OpenTrack(PathBuf::from(&entry.path)));
                    }
                }
            });
        }
        if let Some(p) = toggle_pin {
            if let Some(e) = self.recents.iter_mut().find(|e| e.path == p) {
                e.pinned = !e.pinned;
            }
            self.save_recents(ui.ctx());
        }
        if let Some(path) = delete {
            let contents = crate::trash::contents(Path::new(&path));
            self.deleting = Some(Deleting { path, contents, problem: None });
        }
        if let Some(p) = remove_path {
            self.recents.retain(|e| e.path != p);
            self.save_recents(ui.ctx());
        }
    }

    fn show_community_tab(&mut self, ui: &mut egui::Ui, m: LayoutMetrics, pal: Palette, action: &mut Option<StartAction>) {
        if !self.community_scanned {
            if let Some(folder) = crate::settings::get::<String>(ui.ctx(), PACKS_FOLDER) {
                self.community_dir = folder;
            }
            self.scan_community_dir();
        }
        if let Some(rx) = &self.pack_browse_rx {
            match rx.try_recv() {
                Ok(picked) if picked.is_dir() => {
                    self.community_dir = picked.display().to_string();
                    let _ = crate::settings::set(ui.ctx(), PACKS_FOLDER, self.community_dir.clone());
                    self.scan_community_dir();
                    self.pack_browse_rx = None;
                }
                Ok(picked) => {
                    *action = Some(StartAction::OpenCommunityPack(picked));
                    self.pack_browse_rx = None;
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => self.pack_browse_rx = None,
                Err(std::sync::mpsc::TryRecvError::Empty) => ui.ctx().request_repaint_after(std::time::Duration::from_millis(80)),
            }
        }
        let mut browse = None;
        ui.label(egui::RichText::new("PACKS").strong().color(pal.accent));
        ui.add_space(4.0);
        ui.label(egui::RichText::new("Tracks that others share (.fzcourse). Importing one makes a track of your own from it. To share yours: Export… in the track.").small().color(pal.muted));
        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            let field = ui.add(egui::TextEdit::singleline(&mut self.community_dir).desired_width((m.content_w - 290.0).clamp(100.0, 520.0)));
            if field.on_hover_text("The folder whose packs are listed here").changed() {
                self.scan_community_dir();
            }
            if ui.button("Folder…").on_hover_text("List the packs of another folder").clicked() {
                browse = Some(true);
            }
            if ui.button("⟳").on_hover_text("Look in the folder again").clicked() {
                self.scan_community_dir();
            }
            if ui.button("Open a pack…").on_hover_text("Import a pack from anywhere").clicked() {
                browse = Some(false);
            }
        });
        if let Some(folder) = browse.filter(|_| self.pack_browse_rx.is_none()) {
            let (tx, rx) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                let dialog = rfd::FileDialog::new();
                let picked = if folder { dialog.set_title("Choose the folder of your packs").pick_folder() } else { dialog.set_title("Open a course pack").add_filter("Course pack", &["fzcourse"]).pick_file() };
                if let Some(picked) = picked {
                    let _ = tx.send(picked);
                }
            });
            self.pack_browse_rx = Some(rx);
        }
        ui.add_space(10.0);
        if self.community_packs.is_empty() {
            card_box(ui, m.content_w, 0.0, pal, pal.border, |ui| {
                ui.weak("No packs in this folder yet.");
            });
            return;
        }
        for (row_idx, row) in self.community_packs.chunks(m.cols).enumerate() {
            if row_idx > 0 {
                ui.add_space(GRID_GAP);
            }
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = GRID_GAP;
                for pack in row {
                    let by = if pack.author.is_empty() { "Community" } else { &pack.author };
                    let meta = format!("{by} · slot {:02} · {:.0}u", pack.course, pack.lap);
                    card_box(ui, m.card_w, VERTICAL_CARD_HEIGHT, pal, pal.border, |ui| {
                        let inner_w = ui.available_width();
                        let (rect, resp) = ui.allocate_exact_size(egui::vec2(inner_w, 72.0), egui::Sense::click());
                        paint_minimap(ui.painter(), rect, &pack.outline, pal.accent, pal);
                        ui.add_space(8.0);
                        truncated_title(ui, &pack.name, None);
                        truncated_meta(ui, &meta, pal);
                        ui.add_space(8.0);
                        if ui.add_enabled(pack.has_layout, egui::Button::new("Import")).clicked() || (pack.has_layout && resp.clicked()) {
                            *action = Some(StartAction::OpenCommunityPack(pack.path.clone()));
                        }
                    });
                }
            });
        }
    }

    fn show_grand_prix_tab(
        &mut self,
        ui: &mut egui::Ui,
        m: LayoutMetrics,
        pal: Palette,
        source_iso_ready: bool,
        action: &mut Option<StartAction>,
    ) {
        if self.gp_mod_name.is_empty() {
            self.gp_mod_name = "My Grand Prix Mod".into();
        }
        let prev_gp_name = self.gp_mod_name.clone();
        let prev_gp_slots = self.gp_slots.clone();
        ui.label(egui::RichText::new("GRAND PRIX MOD BUILDER").strong().color(pal.accent));
        ui.add_space(4.0);
        ui.label(
            egui::RichText::new("Pair your custom GX Forge tracks to specific F-Zero GX Grand Prix courses, then install them together as one clean FZGX-Native mod.")
                .small()
                .color(pal.muted),
        );
        ui.add_space(10.0);

        let busy = self.gp_build_rx.is_some();
        let paired_total = self.gp_slots.len();

        card_box(ui, m.content_w, 0.0, pal, pal.border, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label("Mod Name");
                let name_w = (ui.available_width() - 80.0).clamp(110.0, 210.0);
                ui.add(egui::TextEdit::singleline(&mut self.gp_mod_name).desired_width(name_w));
                ui.label(egui::RichText::new(format!("{paired_total} / 26 replaced")).strong());
                if paired_total > 0 && ui.small_button("Clear All").clicked() {
                    self.gp_slots.clear();
                }
            });
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                let can_build = source_iso_ready && paired_total > 0 && !busy && !self.gp_mod_name.trim().is_empty();
                let tip = if !source_iso_ready {
                    "Set your retail USA ISO first (Paths…)"
                } else if paired_total == 0 {
                    "Pair at least one custom track to a Grand Prix course below"
                } else {
                    "Build all paired courses into one mod in FZGX-Native's mods folder"
                };
                if ui
                    .add_enabled(can_build, egui::Button::new(egui::RichText::new("Install as a mod").strong()))
                    .on_hover_text(tip)
                    .on_disabled_hover_text(tip)
                    .clicked()
                {
                    let mut assignments: Vec<(u8, PathBuf)> = self.gp_slots.iter().map(|(&s, p)| (s, p.clone())).collect();
                    assignments.sort_by_key(|(s, _)| *s);
                    let bgm: Vec<(u8, PathBuf)> = self.gp_bgm.iter().map(|(&s, p)| (s, p.clone())).collect();
                    *action = Some(StartAction::BuildGrandPrixMod {
                        name: self.gp_mod_name.trim().to_string(),
                        assignments,
                        bgm,
                    });
                }
                if ui
                    .add_enabled(can_build, egui::Button::new("Export GC ISO…"))
                    .on_hover_text("Patch all paired courses into a single GameCube .iso for Dolphin / console")
                    .clicked()
                {
                    let mut assignments: Vec<(u8, PathBuf)> = self.gp_slots.iter().map(|(&s, p)| (s, p.clone())).collect();
                    assignments.sort_by_key(|(s, _)| *s);
                    *action = Some(StartAction::ExportGrandPrixIso {
                        name: self.gp_mod_name.trim().to_string(),
                        assignments,
                    });
                }
                if ui.button("▶ Start FZGX-Native").on_hover_text("Start the game with your enabled mods").clicked() {
                    *action = Some(StartAction::LaunchFzgxPc);
                }
                if busy {
                    ui.spinner();
                    ui.weak("Building Grand Prix mod…");
                }
            });
            if let Some(status) = &self.gp_status {
                ui.add_space(6.0);
                match status {
                    Ok(msg) => {
                        ui.colored_label(pal.good, format!("✔ {msg}"));
                    }
                    Err(err) => {
                        ui.colored_label(pal.bad, format!("⛔ {err}"));
                    }
                }
            }
        });
        ui.add_space(12.0);

        ui.horizontal_wrapped(|ui| {
            for (idx, cup) in gx_track::courses::CUPS.iter().enumerate() {
                let courses = gx_track::courses::cup_courses(cup);
                let replaced = courses.iter().filter(|(s, _)| self.gp_slots.contains_key(s)).count();
                let lbl = if replaced > 0 {
                    format!("{cup} ({replaced}/{})", courses.len())
                } else {
                    (*cup).to_string()
                };
                if ui.selectable_label(self.gp_cup == idx, egui::RichText::new(lbl).strong()).clicked() {
                    self.gp_cup = idx;
                }
            }
        });
        ui.add_space(10.0);

        let active_cup = gx_track::courses::CUPS[self.gp_cup.min(gx_track::courses::CUPS.len() - 1)];
        let cup_courses = gx_track::courses::cup_courses(active_cup);

        let mut recent_choices: Vec<(String, PathBuf)> = Vec::new();
        for entry in self.recents.clone() {
            let sum = self.summary(&entry.path);
            if sum.exists {
                recent_choices.push((sum.name, PathBuf::from(entry.path)));
            }
        }

        for (i, (slot, course_name)) in cup_courses.into_iter().enumerate() {
            let assigned = self.gp_slots.get(&slot).cloned();
            let border = if assigned.is_some() { pal.accent } else { pal.border };
            let assigned_summary = assigned
                .as_ref()
                .map(|p| self.summary(&p.display().to_string()));
            card_box(ui, m.content_w, 0.0, pal, border, |ui| {
                let narrow_card = ui.available_width() < 420.0;
                let mut show_body = |ui: &mut egui::Ui| {
                    ui.vertical(|ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(egui::RichText::new(format!("{}. {course_name}", i + 1)).strong());
                            ui.label(egui::RichText::new(format!("Slot {:02}", slot)).small().color(pal.muted));
                            if let Some(note) = gx_track::courses::course_quirks(slot).summary() {
                                ui.label(egui::RichText::new("⚠").color(pal.amber)).on_hover_text(note);
                            }
                        });
                        match &assigned_summary {
                            Some(sum) => {
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(format!("Replaced by: {} ({} pts · {})", sum.name, sum.nodes, sum.venue))
                                            .small()
                                            .color(pal.accent),
                                    )
                                    .truncate(),
                                );
                            }
                            None => {
                                ui.label(egui::RichText::new("Original game track").small().color(pal.muted));
                            }
                        }
                        ui.add_space(4.0);
                        ui.horizontal_wrapped(|ui| {
                            let current_label = assigned_summary
                                .as_ref()
                                .map(|s| s.name.as_str())
                                .unwrap_or("Pick a track…");
                            let combo_w = if narrow_card { (ui.available_width() - 12.0).clamp(110.0, 180.0) } else { 200.0 };
                            egui::ComboBox::from_id_salt(("gp_slot_pick", slot))
                                .selected_text(current_label)
                                .width(combo_w)
                                .show_ui(ui, |ui| {
                                    if ui.selectable_label(assigned.is_none(), "— Original Game Track —").clicked() {
                                        self.gp_slots.remove(&slot);
                                    }
                                    for (name, path) in &recent_choices {
                                        let is_sel = assigned.as_ref() == Some(path);
                                        if ui.selectable_label(is_sel, name).clicked() {
                                            self.gp_slots.insert(slot, path.clone());
                                        }
                                    }
                                });
                            if ui.small_button("Browse…").clicked() && self.gp_browse_rx.is_none() {
                                let (tx, rx) = std::sync::mpsc::channel();
                                std::thread::spawn(move || {
                                    if let Some(dir) = rfd::FileDialog::new()
                                        .set_title(format!("Choose GX Forge track folder for {course_name} (Slot {slot:02})"))
                                        .pick_folder()
                                    {
                                        let _ = tx.send((slot, dir));
                                    }
                                });
                                self.gp_browse_rx = Some(rx);
                            }
                            if assigned.is_some() && ui.small_button("Reset").clicked() {
                                self.gp_slots.remove(&slot);
                            }
                            let bgm_lbl = self
                                .gp_bgm
                                .get(&slot)
                                .and_then(|p| p.file_name())
                                .map(|n| format!("Music: {}", n.to_string_lossy()))
                                .unwrap_or_else(|| "Music…".into());
                            if ui
                                .small_button(&bgm_lbl)
                                .on_hover_text("Optional custom .adx music file for this course slot")
                                .clicked()
                                && self.gp_bgm_rx.is_none()
                            {
                                let (tx, rx) = std::sync::mpsc::channel();
                                std::thread::spawn(move || {
                                    if let Some(file) = rfd::FileDialog::new()
                                        .set_title(format!("Choose .adx BGM for {course_name} (Slot {slot:02})"))
                                        .add_filter("ADX Audio", &["adx"])
                                        .pick_file()
                                    {
                                        let _ = tx.send((slot, file));
                                    }
                                });
                                self.gp_bgm_rx = Some(rx);
                            }
                            if self.gp_bgm.contains_key(&slot) && ui.small_button("✖").on_hover_text("Clear custom BGM").clicked() {
                                self.gp_bgm.remove(&slot);
                            }
                        });
                    });
                };
                if narrow_card {
                    show_body(ui);
                } else {
                    ui.horizontal(|ui| {
                        let (rect, _) = ui.allocate_exact_size(egui::vec2(104.0, 58.0), egui::Sense::hover());
                        if let Some(sum) = &assigned_summary {
                            paint_minimap(ui.painter(), rect, &sum.outline, pal.accent, pal);
                        } else {
                            ui.painter().rect_filled(rect, 4.0, pal.bg);
                            ui.painter().rect_stroke(rect, 4.0, egui::Stroke::new(1.0_f32, pal.border), egui::StrokeKind::Inside);
                            ui.painter().text(
                                rect.center(),
                                egui::Align2::CENTER_CENTER,
                                format!("SLOT {slot:02}"),
                                crate::theme::small(ui.painter().ctx()),
                                pal.muted,
                            );
                        }
                        ui.add_space(8.0);
                        show_body(ui);
                    });
                }
            });
            ui.add_space(8.0);
        }
        if self.gp_mod_name != prev_gp_name || self.gp_slots != prev_gp_slots {
            self.save_gp_mod(ui.ctx());
        }

        // Installed FZGX-Native mods Manager
        ui.add_space(10.0);
        ui.label(egui::RichText::new("INSTALLED FZGX-NATIVE MODS").strong().color(pal.accent));
        ui.add_space(6.0);
        card_box(ui, m.content_w, 0.0, pal, pal.border, |ui| {
            let Some(mods_dir) = gx_project::fzgx_pc_mods_dir() else {
                ui.weak("FZGX-Native's mods folder was not found.");
                return;
            };
            let mut entries: Vec<(String, PathBuf, bool)> = std::fs::read_dir(&mods_dir)
                .ok()
                .into_iter()
                .flatten()
                .flatten()
                .filter_map(|e| {
                    let p = e.path();
                    if !p.is_dir() {
                        return None;
                    }
                    let name = e.file_name().to_string_lossy().into_owned();
                    let enabled = !name.starts_with('.');
                    Some((name, p, enabled))
                })
                .collect();
            entries.sort_by(|a, b| a.0.cmp(&b.0));
            if entries.is_empty() {
                ui.weak(format!("No installed mods in {} yet.", mods_dir.display()));
                return;
            }
            for (name, path, enabled) in entries {
                ui.horizontal_wrapped(|ui| {
                    let display = name.trim_start_matches('.');
                    let badge = if enabled { "● Enabled" } else { "○ Disabled" };
                    let col = if enabled { pal.good } else { pal.muted };
                    ui.colored_label(col, badge);
                    ui.strong(display);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        // Gone for good: asked twice.
                        let asked = egui::Id::new(("delete_mod", &path));
                        let sure = ui.data(|d| d.get_temp::<bool>(asked).unwrap_or(false));
                        if ui.small_button(if sure { "Really delete it?" } else { "🗑 Delete…" }).clicked() {
                            if sure
                                && let Err(error) = std::fs::remove_dir_all(&path) {
                                    self.gp_status = Some(Err(format!("{}: {error}", path.display())));
                                }
                            ui.data_mut(|d| d.insert_temp(asked, !sure));
                        }
                        if sure && ui.small_button("Keep").clicked() {
                            ui.data_mut(|d| d.insert_temp(asked, false));
                        }
                        if ui.small_button(if enabled { "Disable" } else { "Enable" }).clicked() {
                            let target = if enabled {
                                mods_dir.join(format!(".{display}"))
                            } else {
                                mods_dir.join(display)
                            };
                            // (Never onto a mod of the same name in the other state.)
                            let moved = if target.exists() { Err(std::io::ErrorKind::AlreadyExists.into()) } else { std::fs::rename(&path, &target) };
                            if let Err(error) = moved {
                                self.gp_status = Some(Err(format!("{}: {error}", target.display())));
                            }
                        }
                    });
                });
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_metrics_are_even_and_bounded_at_any_width() {
        for width in [260.0, 320.0, 420.0, 480.0, 600.0, 720.0, 900.0, 1088.0, 1440.0, 1920.0, 2560.0] {
            let m = LayoutMetrics::for_width(width);
            assert!(m.content_w <= width, "content_w overflowed at {width}");
            assert!(m.content_w <= MAX_CONTENT_WIDTH, "content_w exceeded max at {width}");
            let total_with_margins = m.side_margin * 2.0 + m.content_w;
            assert!(
                (total_with_margins - width).abs() < 0.01,
                "asymmetric margins at {width}: side={} content={}",
                m.side_margin,
                m.content_w
            );
            let grid_total = m.card_w * m.cols as f32 + GRID_GAP * (m.cols as f32 - 1.0);
            assert!(
                (grid_total - m.content_w).abs() < 0.01,
                "cards do not evenly span content_w at {width}: grid={grid_total} content={}",
                m.content_w
            );
        }
    }

    #[test]
    fn the_start_page_offers_the_three_starts() {
        let ctx = egui::Context::default();
        let mut state = StartPageState { loaded_recents: true, ..Default::default() };
        let texts = |state: &mut StartPageState| {
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 1800.0))), ..Default::default() };
            let output = ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let _ = state.ui(ui, None);
                });
            });
            fn text(shape: &egui::Shape, out: &mut Vec<String>) {
                match shape {
                    egui::Shape::Text(t) => out.push(t.galley.text().to_owned()),
                    egui::Shape::Vec(v) => v.iter().for_each(|s| text(s, out)),
                    _ => {}
                }
            }
            let mut out = Vec::new();
            output.shapes.iter().for_each(|s| text(&s.shape, &mut out));
            out
        };
        let shown = texts(&mut state);
        for name in ["Blank", "Circle or oval", "An in-game course"] {
            assert!(shown.iter().any(|t| t == name), "{name}: {shown:?}");
        }
        assert!(!shown.iter().any(|t| t == "Oval"), "what a loop asks comes when it is chosen");
        state.new_track.open = Some(crate::new_track::Kind::Loop);
        assert!(texts(&mut state).iter().any(|t| t == "Oval"));
    }

    #[test]
    fn a_track_is_deleted_only_after_the_question() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("Loop");
        std::fs::create_dir_all(folder.join("template")).unwrap();
        std::fs::write(folder.join("template/project.json"), "{}").unwrap();
        std::fs::write(folder.join("layout.json"), "{}").unwrap();
        let path = folder.display().to_string();
        let ctx = egui::Context::default();
        let mut state = StartPageState { loaded_recents: true, deleting: Some(Deleting { contents: crate::trash::contents(&folder), path, problem: None }), ..Default::default() };
        for _ in 0..3 {
            let _ = ctx.run(egui::RawInput::default(), |ctx| state.delete_window(ctx));
        }
        assert!(folder.is_dir() && state.deleting.is_some());
        let key = |key, pressed| egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Default::default() };
        let input = egui::RawInput { events: vec![key(egui::Key::Escape, true)], ..Default::default() };
        let _ = ctx.run(input, |ctx| state.delete_window(ctx));
        assert!(folder.is_dir() && state.deleting.is_none(), "Escape keeps it");
    }

    #[test]
    fn start_page_renders_evenly_across_window_sizes() {
        let make_summary = |name: &str| ProjectSummary {
            name: name.into(),
            nodes: 12,
            venue: "Mute City",
            width: 140.0,
            modified_secs: 100,
            outline: vec![[0.0, 0.0], [100.0, 0.0], [100.0, 60.0], [0.0, 60.0]],
            exists: true,
        };

        for app_theme in theme::AppTheme::ALL {
            for tab in [HubTab::Home, HubTab::Community, HubTab::GrandPrixMods] {
                for (w, h) in [
                    (300.0, 1400.0),
                    (420.0, 1400.0),
                    (580.0, 1400.0),
                    (740.0, 1400.0),
                    (960.0, 1400.0),
                    (1280.0, 1400.0),
                    (1920.0, 1400.0),
                ] {
                    let ctx = egui::Context::default();
                    theme::apply_theme(&ctx, app_theme);
                    let mut summaries = HashMap::new();
                    let paths = [
                        ("/tmp/very-long-custom-track-name-for-testing-truncation-in-cards", "very-long-custom-track-name-for-testing-truncation-in-cards"),
                        ("/tmp/short", "short"),
                        ("/tmp/another-circuit", "another-circuit"),
                        ("/tmp/fourth-track", "fourth-track"),
                    ];
                    for (p, name) in paths {
                        summaries.insert(p.to_string(), make_summary(name));
                    }
                    let mut state = StartPageState {
                        tab,
                        loaded_recents: true,
                        recents: paths
                            .iter()
                            .enumerate()
                            .map(|(i, (p, _))| RecentTrackEntry {
                                path: (*p).into(),
                                pinned: i == 0,
                                last_opened_secs: 100 - i as u64,
                            })
                            .collect(),
                        summaries,
                        community_dir: "/tmp/packs".into(),
                        community_scanned: true,
                        community_packs: vec![
                            PackCard {
                                path: PathBuf::from("/tmp/packs/a.fzcourse"),
                                name: "Very Long Community Course Pack Name That Should Truncate Cleanly".into(),
                                author: "CreatorOne".into(),
                                course: 1,
                                lap: 4200.0,
                                outline: vec![[0.0, 0.0], [100.0, 0.0], [100.0, 80.0]],
                                has_layout: true,
                            },
                            PackCard {
                                path: PathBuf::from("/tmp/packs/b.fzcourse"),
                                name: "Short".into(),
                                author: "".into(),
                                course: 2,
                                lap: 3100.0,
                                outline: vec![[0.0, 0.0], [80.0, 20.0], [40.0, 90.0]],
                                has_layout: true,
                            },
                            PackCard {
                                path: PathBuf::from("/tmp/packs/c.fzcourse"),
                                name: "Third Pack".into(),
                                author: "Author".into(),
                                course: 3,
                                lap: 5000.0,
                                outline: vec![[0.0, 0.0], [120.0, 0.0], [60.0, 60.0]],
                                has_layout: false,
                            },
                            PackCard {
                                path: PathBuf::from("/tmp/packs/d.fzcourse"),
                                name: "Fourth Pack".into(),
                                author: "Author".into(),
                                course: 4,
                                lap: 2800.0,
                                outline: vec![[0.0, 0.0], [60.0, 0.0], [60.0, 60.0]],
                                has_layout: true,
                            },
                        ],
                        search: String::new(),
                        ..Default::default()
                    };
                    let input = egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(w, h))),
                        ..Default::default()
                    };
                    let mut output = None;
                    for _ in 0..2 {
                        output = Some(ctx.run(input.clone(), |ctx| {
                            egui::CentralPanel::default()
                                .frame(egui::Frame::NONE.inner_margin(egui::Margin::ZERO))
                                .show(ctx, |ui| {
                                    let _ = state.ui(ui, None);
                                });
                        }));
                    }
                    let output = output.unwrap();
                    let m = LayoutMetrics::for_width(w);
                    fn collect_rects(shape: &egui::Shape, out: &mut Vec<egui::Rect>) {
                        match shape {
                            egui::Shape::Rect(r) => out.push(r.rect),
                            egui::Shape::Vec(v) => {
                                for s in v {
                                    collect_rects(s, out);
                                }
                            }
                            _ => {}
                        }
                    }
                    let mut all_rects = Vec::new();
                    for clipped in &output.shapes {
                        collect_rects(&clipped.shape, &mut all_rects);
                    }
                    // Collect all card-sized vertical rectangles painted by card_box (height ~= VERTICAL_CARD_HEIGHT).
                    let mut vertical_cards: Vec<egui::Rect> = Vec::new();
                    for r in &all_rects {
                        // Every painted shape inside the start page must stay within the viewport width.
                        assert!(
                            r.left() >= -1.0 && r.right() <= w + 1.0,
                            "shape overflowed horizontally ({app_theme:?}, {tab:?}, {w}x{h}): {r:?}"
                        );
                        if (r.height() - VERTICAL_CARD_HEIGHT).abs() < 2.0 && r.width() > 50.0 {
                            vertical_cards.push(*r);
                        }
                    }
                    let checked_cards: Vec<egui::Rect> = if tab == HubTab::GrandPrixMods {
                        let gp_cards: Vec<egui::Rect> = all_rects
                            .iter()
                            .copied()
                            .filter(|r| (r.width() - m.content_w).abs() < 1.5 && r.height() >= 70.0 && r.height() < 300.0)
                            .collect();
                        assert!(
                            gp_cards.len() >= 5,
                            "expected Grand Prix course cards ({app_theme:?}, {w}x{h}), got {}",
                            gp_cards.len()
                        );
                        gp_cards
                    } else {
                        assert!(
                            !vertical_cards.is_empty(),
                            "expected vertical cards to be rendered ({app_theme:?}, {tab:?}, {w}x{h}); large rects: {:?}",
                            all_rects.iter().filter(|r| r.width() > 80.0 && r.height() > 80.0).collect::<Vec<_>>()
                        );
                        for card in &vertical_cards {
                            assert!(
                                (card.width() - m.card_w).abs() < 1.5,
                                "card width uneven ({app_theme:?}, {tab:?}, {w}x{h}): got {}, expected {}",
                                card.width(),
                                m.card_w
                            );
                            assert!(
                                (card.height() - VERTICAL_CARD_HEIGHT).abs() < 1.5,
                                "card height uneven ({app_theme:?}, {tab:?}, {w}x{h}): got {}, expected {}",
                                card.height(),
                                VERTICAL_CARD_HEIGHT
                            );
                        }
                        vertical_cards
                    };
                    // Verify left/right symmetry of rendered cards.
                    let min_left = checked_cards.iter().map(|r| r.left()).fold(f32::INFINITY, f32::min);
                    let max_right = checked_cards.iter().map(|r| r.right()).fold(f32::NEG_INFINITY, f32::max);
                    assert!(
                        (min_left - m.side_margin).abs() < 1.5,
                        "left margin mismatch ({app_theme:?}, {tab:?}, {w}x{h}): got {min_left}, expected {}",
                        m.side_margin
                    );
                    assert!(
                        ((w - max_right) - m.side_margin).abs() < 1.5,
                        "right margin mismatch ({app_theme:?}, {tab:?}, {w}x{h}): right={max_right} w={w} expected side={}",
                        m.side_margin
                    );
                }
            }
        }
    }
}
