//! 3D view tools around the camera: the drive-through preview (Play),
//! camera bookmarks, the top view, fly speed, the overlay bar and the
//! shortcuts window.

use crate::kit::Choices as _;
use super::TrackTab;
use crate::camera::{Camera, V3, add, cross, norm, norm_len, scale, sub};
use eframe::egui;
use gx_track::generate::RoadSample;

/// Base drive-through speed in lap units per second (retail laps of
/// 5,000–15,000 units take roughly 20–45 s).
pub const PLAY_SPEED: f32 = 300.0;
/// Base free-camera speed in world units per second (the wheel scales it).
pub const FLY_SPEED: f32 = 1800.0;
/// E / Q (or Space / C): up and down at this share of the flying speed.
pub const RISE_SHARE: f32 = 0.65;
/// Shift held while flying: fast boost multiplier.
pub const FAST: f32 = 2.5;
/// Ctrl held while flying: precision slow multiplier.
pub const SLOW: f32 = 1.0 / 3.0;

pub(super) const ALWAYS_WASD_FLY: crate::settings::Pref =
    crate::settings::Pref { name: "always_wasd_fly", legacy: "gx_always_wasd_fly" };

/// Whether `W/A/S/D` + `E/Q` fly without holding the right mouse button.
/// Default is `false` (hold RMB to fly, keeping bare letters free for tools).
pub(super) fn always_wasd_fly(ctx: &egui::Context) -> bool {
    crate::settings::get(ctx, ALWAYS_WASD_FLY).unwrap_or(false)
}

pub(super) struct ViewState {
    /// Alt+1…9 (or Ctrl+1…9) saves, 1…9 recalls.
    pub bookmarks: [Option<Camera>; 9],
    /// The bookmark the camera is at (cleared as soon as the camera moves).
    pub current_bookmark: Option<usize>,
    /// The camera before T switched to the top view.
    pub before_top: Option<Camera>,
    /// Free-camera speed multiplier (wheel while free).
    pub fly_speed: f32,
    /// The drive-through: lap distance and speed multiplier.
    pub play: Option<Play>,
    /// Lightweight 5-car ghost CPU race simulation.
    pub sim: Option<crate::simulate::SimState>,
    pub play_rate: f32,
    pub help_open: bool,
    /// What is looked for in the shortcuts window.
    pub help_find: String,
    /// Draw the game's checkpoint nodes across the road.
    pub show_nodes: bool,
    /// Show the textured road preview even outside Texture mode (`Alt+T`).
    pub show_textures: Option<bool>,
    /// Show the venue skybox dome and distance fog in the 3D viewport.
    pub show_skybox: bool,
    /// Preview the track with full in-game venue lighting & road shader contrast.
    pub game_lighting: bool,
    /// Textures that move in the race stand still.
    pub still_textures: bool,
    /// How long they have moved, in seconds.
    pub texture_clock: f64,
    /// Grid for dragged points (world units), when snapping.
    pub point_grid: Option<f32>,
    /// The last control point or route point selected (a double-click on
    /// the ground adds the next point after it).
    pub last_picked: Option<crate::branch_edit::PointRef>,
    /// The timeline item under the pointer last frame (outlined in 3D).
    pub timeline_hover: Option<crate::layout_doc::EffectRef>,
    /// Where each saved view's box was drawn last frame (slot, screen rect).
    pub bookmark_boxes: Vec<(usize, egui::Rect)>,
    /// The work plane (Ctrl+arrows shift it) and the point it lies through
    /// when nothing is selected (where the camera looked when it was shifted).
    pub plane: crate::work_plane::Plane,
    pub plane_at: V3,
    /// The camera swinging to face a shifted plane: from, to, when it began.
    pub swing: Option<(Camera, Camera, std::time::Instant)>,
    /// The keyboard camera's held keys.
    pub keys: KeyCamera,
    /// Open `Shift+A` Quick-Add popup anchored at this screen position.
    pub quick_add_at: Option<egui::Pos2>,
    /// Open `V` View & Guides popup anchored at this screen position.
    pub guides_menu_at: Option<egui::Pos2>,
    /// Timestamp of the last scroll wheel change to `fly_speed`, for the fading HUD pill.
    pub fly_speed_shown: Option<std::time::Instant>,
    /// The options as they were last read or kept (`None`: not read yet).
    pub remembered: Option<Options>,
    /// Flying with no button held (`Z`), until `Z` or Esc.
    pub flying: bool,
    /// The camera was free before it flew.
    pub was_free: bool,
    /// The last scrolling was a trackpad's.
    pub trackpad: bool,
}

/// The keyboard camera of the 3D views (Track and Reshape):
/// What scrolling with two fingers does in a 3D view. Trackpads scroll in
/// pixels and mouse wheels in lines, on Wayland and macOS; X11 and Windows
/// call both lines, and a trackpad has to be chosen there.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) enum TwoFingers {
    #[default]
    Guess,
    Trackpad,
    Wheel,
}

const TWO_FINGERS: crate::settings::Pref = crate::settings::Pref { name: "two_fingers", legacy: "gx_two_fingers" };
/// Whether the camera was ever moved: until then the view says how.
const CAMERA_MOVED: crate::settings::Pref = crate::settings::Pref { name: "camera_moved", legacy: "gx_camera_moved" };

pub(super) fn camera_was_moved(ctx: &egui::Context) -> bool {
    crate::settings::get(ctx, CAMERA_MOVED).unwrap_or(false)
}

pub(super) fn camera_moved(ctx: &egui::Context) {
    let _ = crate::settings::set(ctx, CAMERA_MOVED, true);
}

impl TwoFingers {
    pub const ALL: [TwoFingers; 3] = [TwoFingers::Guess, TwoFingers::Trackpad, TwoFingers::Wheel];

    pub fn label(self) -> &'static str {
        match self {
            TwoFingers::Guess => "tell by itself",
            TwoFingers::Trackpad => "a trackpad",
            TwoFingers::Wheel => "a mouse wheel",
        }
    }

    pub fn get(ctx: &egui::Context) -> TwoFingers {
        crate::settings::get(ctx, TWO_FINGERS).unwrap_or_default()
    }

    pub fn set(ctx: &egui::Context, to: TwoFingers) {
        let _ = crate::settings::set(ctx, TWO_FINGERS, to);
    }
}

/// A movement of the fingers on a trackpad.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Finger {
    /// Orbit, or look around when flying.
    Look(egui::Vec2),
    Slide(egui::Vec2),
    /// How many times nearer.
    Zoom(f32),
}

impl Finger {
    pub fn apply(self, camera: &mut Camera, free: bool, size: [f32; 2]) {
        match self {
            Finger::Look(d) if free => camera.look(d.x, d.y),
            Finger::Look(d) => camera.orbit(d.x, d.y),
            Finger::Slide(d) => camera.pan(d.x, d.y, size),
            Finger::Zoom(nearer) => camera.zoom(1.0 / nearer),
        }
    }
}

/// This frame's scrolling in a 3D view: what a trackpad did, and the wheel's
/// (smoothed) scroll. `trackpad`: whether the last scrolling was one's.
pub(crate) fn scrolling(ctx: &egui::Context, trackpad: &mut bool) -> (Vec<Finger>, f32) {
    let kind = TwoFingers::get(ctx);
    let line = ctx.options(|o| o.input_options.line_scroll_speed);
    let (mut fingers, mut wheel) = (Vec::new(), 0.0);
    ctx.input(|i| {
        for event in &i.events {
            match *event {
                egui::Event::Zoom(nearer) if nearer > 0.0 => fingers.push(Finger::Zoom(nearer)),
                egui::Event::MouseWheel { unit, delta, modifiers } => {
                    let pixels = unit == egui::MouseWheelUnit::Point;
                    *trackpad = kind == TwoFingers::Trackpad || (kind == TwoFingers::Guess && pixels);
                    let d = if pixels { delta } else { delta * line };
                    if *trackpad {
                        fingers.push(if modifiers.command || modifiers.ctrl {
                            Finger::Zoom((d.y * 0.005).exp())
                        } else if modifiers.shift {
                            Finger::Slide(d)
                        } else {
                            Finger::Look(d)
                        });
                    }
                }
                _ => {}
            }
        }
        if !*trackpad {
            wheel = i.smooth_scroll_delta.y;
        }
    });
    (fingers, wheel)
}

/// While the camera flies, these keys are its own (with Shift or without).
pub(super) fn flies_with(key: egui::Key) -> bool {
    matches!(key, egui::Key::W | egui::Key::A | egui::Key::S | egui::Key::D | egui::Key::E | egui::Key::Q | egui::Key::C | egui::Key::Space)
}

/// Hold Right Mouse Button (or tap `Z`, or enable "Always-on WASD fly" in Preferences) +
/// `W/A/S/D` to fly forward/back/strafe, `E/Q` (or `Space/C`) to rise/sink,
/// `Shift` for 2.5× fast fly, and `Ctrl` for 1/3× precision fly.
#[derive(Default)]
pub(crate) struct KeyCamera {
    /// W A S D E Q held as camera keys.
    moving: Vec<egui::Key>,
    /// Keys pressed with Ctrl as shortcuts (Ctrl+A/S/D): they do not move
    /// the camera until released.
    shortcut: Vec<egui::Key>,
}

impl KeyCamera {
    /// Note which of W A S D E Q are held as camera keys. Every frame, wherever
    /// the pointer is.
    pub fn track(&mut self, ctx: &egui::Context) {
        let (down, ctrl, rmb) = ctx.input(|i| {
            (
                [egui::Key::W, egui::Key::A, egui::Key::S, egui::Key::D, egui::Key::E, egui::Key::Q]
                    .map(|k| (k, i.key_down(k))),
                i.modifiers.ctrl || i.modifiers.command,
                i.pointer.secondary_down(),
            )
        });
        for (key, held) in down {
            if !held {
                self.moving.retain(|&k| k != key);
                self.shortcut.retain(|&k| k != key);
            } else if !self.moving.contains(&key) && !self.shortcut.contains(&key) {
                if ctrl && !rmb && key != egui::Key::W {
                    self.shortcut.push(key);
                } else {
                    self.moving.push(key);
                }
            }
        }
    }

    /// Whether Ctrl+`key` should run its shortcut: not while `key` is held
    /// to move the camera (its key repeats would run it again and again).
    pub fn shortcut_free(&self, key: egui::Key) -> bool {
        !self.moving.contains(&key)
    }

    /// Move `camera` for the keys held this frame (`busy`: a non-orbit drag is on);
    /// `flying`: it was told to fly, with no button held; `centre` is what the
    /// orbit turns about. True when it moved.
    #[allow(clippy::too_many_arguments)]
    pub fn fly(&self, ctx: &egui::Context, camera: &mut Camera, free: &mut bool, fly_speed: f32, centre: V3, busy: bool, flying: bool) -> bool {
        if ctx.wants_keyboard_input() {
            return false;
        }
        let (dt, space, key_c, m, rmb) = ctx.input(|i| {
            (
                i.stable_dt.min(0.1),
                i.key_down(egui::Key::Space),
                i.key_down(egui::Key::C),
                i.modifiers,
                i.pointer.secondary_down() || flying,
            )
        });
        let active = rmb || (always_wasd_fly(ctx) && !busy);
        if !active {
            return false;
        }
        let held = |key: egui::Key| self.moving.contains(&key);
        let axis = |plus: bool, minus: bool| f32::from(u8::from(plus)) - f32::from(u8::from(minus));
        let rise_up = held(egui::Key::E) || (rmb && space);
        let rise_down = held(egui::Key::Q) || (rmb && key_c);
        let (ahead, side, rise) = (
            axis(held(egui::Key::W), held(egui::Key::S)),
            axis(held(egui::Key::D), held(egui::Key::A)),
            axis(rise_up, rise_down),
        );
        if ahead == 0.0 && side == 0.0 && rise == 0.0 {
            return false;
        }
        if side != 0.0 || rise != 0.0 || rmb {
            *free = true;
        }
        let mult = if m.ctrl || m.command {
            SLOW
        } else if m.shift {
            FAST
        } else {
            1.0
        };
        if *free {
            let speed = FLY_SPEED * fly_speed * mult * dt;
            camera.fly_view(ahead * speed, side * speed, rise * speed * RISE_SHARE);
        } else {
            camera.orbit_about(centre, 0.0, 0.0, (-ahead * 2.5 * mult * dt).exp());
        }
        ctx.request_repaint();
        true
    }
}

impl Default for ViewState {
    fn default() -> Self {
        ViewState {
            bookmarks: [None; 9],
            current_bookmark: None,
            before_top: None,
            fly_speed: 1.0,
            play: None,
            sim: None,
            play_rate: 1.0,
            help_open: false,
            help_find: String::new(),
            show_nodes: false,
            show_textures: None,
            show_skybox: true,
            game_lighting: false,
            still_textures: false,
            texture_clock: 0.0,
            bookmark_boxes: Vec::new(),
            point_grid: None,
            last_picked: None,
            timeline_hover: None,
            plane: Default::default(),
            plane_at: [0.0; 3],
            swing: None,
            keys: KeyCamera::default(),
            quick_add_at: None,
            guides_menu_at: None,
            fly_speed_shown: None,
            remembered: None,
            flying: false,
            was_free: false,
            trackpad: false,
        }
    }
}

const BOOKMARK_COLOUR: crate::settings::Pref = crate::settings::Pref { name: "bookmark_colour", legacy: "gx_bookmark_colour" };
const MODE_BORDER: crate::settings::Pref = crate::settings::Pref { name: "mode_border", legacy: "gx_mode_border" };

/// Whether the view is outlined in the mode's colour (View options; off
/// unless turned on).
pub(super) fn mode_border(ctx: &egui::Context) -> bool {
    crate::settings::get(ctx, MODE_BORDER).unwrap_or(false)
}
/// Material Design "numeric-N-box" in Nerd Fonts, N = 1…9: a solid rounded
/// box with the number knocked out (the owner's rmpc rating glyphs).
const NUMBER_BOXES: [char; 9] = ['\u{f03a4}', '\u{f03a7}', '\u{f03aa}', '\u{f03ad}', '\u{f03b1}', '\u{f03b3}', '\u{f03b6}', '\u{f03b9}', '\u{f03bc}'];
/// Height of a camera view's box, in points.
const BOOKMARK_SIZE: f32 = 22.0;
/// The boxes' distance from the view's top and right edges.
const BOOKMARK_MARGIN: f32 = 10.0;

/// The colour of the current camera view's box (View options; remembered).
pub(super) fn bookmark_colour(ctx: &egui::Context) -> [u8; 3] {
    crate::settings::get(ctx, BOOKMARK_COLOUR).unwrap_or([60, 140, 255])
}

/// 3×5 digits 1…9, one row per entry, bit 2 = the left column.
const DIGITS: [[u8; 5]; 9] = [
    [0b010, 0b110, 0b010, 0b010, 0b111],
    [0b111, 0b001, 0b111, 0b100, 0b111],
    [0b111, 0b001, 0b111, 0b001, 0b111],
    [0b101, 0b101, 0b111, 0b001, 0b001],
    [0b111, 0b100, 0b111, 0b001, 0b111],
    [0b111, 0b100, 0b111, 0b101, 0b111],
    [0b111, 0b001, 0b010, 0b010, 0b010],
    [0b111, 0b101, 0b111, 0b101, 0b111],
    [0b111, 0b101, 0b111, 0b001, 0b111],
];

/// The rectangles of a rounded `cell`-grid box (5 columns, 7 rows at
/// `origin`) with digit `number` (1…9) left out of it, so the view shows
/// through the number. Each rectangle comes with its corner rounding.
pub(super) fn number_box(origin: egui::Pos2, cell: f32, number: usize) -> Vec<(egui::Rect, egui::CornerRadius)> {
    let glyph = DIGITS[(number.clamp(1, 9)) - 1];
    let round = (cell * 0.9).round() as u8;
    let mut out = Vec::new();
    for row in 0..7usize {
        for col in 0..5usize {
            let inside = (1..=5).contains(&row) && (1..=3).contains(&col);
            if inside && glyph[row - 1] & (0b100 >> (col - 1)) != 0 {
                continue;
            }
            let corner = |on: bool| if on { round } else { 0 };
            let radius = egui::CornerRadius { nw: corner(row == 0 && col == 0), ne: corner(row == 0 && col == 4), sw: corner(row == 6 && col == 0), se: corner(row == 6 && col == 4) };
            // A hair of overlap hides seams between cells.
            let rect = egui::Rect::from_min_size(origin + egui::vec2(col as f32 * cell, row as f32 * cell), egui::vec2(cell + 0.5, cell + 0.5));
            out.push((rect, radius));
        }
    }
    out
}

impl super::TrackTab {
    /// The saved view whose box is at `pos` (screen).
    pub(super) fn bookmark_at(&self, pos: egui::Pos2) -> Option<usize> {
        self.view3d.bookmark_boxes.iter().find(|(_, rect)| rect.expand(2.0).contains(pos)).map(|&(k, _)| k)
    }

    /// Go to saved camera view `k`.
    pub(super) fn go_to_view(&mut self, k: usize) {
        if let Some(camera) = self.view3d.bookmarks.get(k).copied().flatten() {
            self.camera = camera;
            self.view3d.current_bookmark = Some(k);
            self.view3d.play = None;
            if let Some(sim) = &mut self.view3d.sim {
                sim.follow = crate::simulate::FollowCam::Free;
            }
            self.free_camera = true;
        }
    }

    /// Delete saved camera view `k`.
    pub(super) fn forget_view(&mut self, k: usize) {
        if self.view3d.bookmarks.get_mut(k).and_then(Option::take).is_some() {
            if self.view3d.current_bookmark == Some(k) {
                self.view3d.current_bookmark = None;
            }
            self.status = format!("camera view {} deleted", k + 1);
        }
    }

    /// The right-click menu of saved camera view `k`'s box.
    pub(super) fn view_menu(&mut self, ui: &mut egui::Ui, k: usize, result: &mut Option<Result<(), String>>) {
        ui.strong(format!("Camera view {}", k + 1));
        ui.separator();
        if ui.add(egui::Button::new("Go to it").shortcut_text(format!("{}", k + 1))).clicked() {
            self.go_to_view(k);
            *result = Some(Ok(()));
        }
        if ui.add(egui::Button::new("Replace with this camera").shortcut_text(format!("Alt+{}", k + 1))).clicked() {
            self.view3d.bookmarks[k] = Some(self.camera);
            self.view3d.current_bookmark = Some(k);
            *result = Some(Ok(()));
        }
        ui.separator();
        if ui.add(egui::Button::new("Delete").shortcut_text(format!("Alt+Shift+{}", k + 1))).clicked() {
            self.forget_view(k);
            *result = Some(Ok(()));
        }
    }

    /// The saved camera views as numbered boxes down the view's top right
    /// (click: go there; right-click: replace or delete): the one the
    /// camera is at in the chosen colour, the others grey.
    pub(super) fn paint_bookmarks(&mut self, painter: &egui::Painter, rect: egui::Rect) {
        // Moving away from a saved view, however little, leaves it.
        if let Some(k) = self.view3d.current_bookmark
            && self.view3d.bookmarks[k] != Some(self.camera)
        {
            self.view3d.current_bookmark = None;
        }
        self.view3d.bookmark_boxes.clear();
        let [r, g, b] = bookmark_colour(painter.ctx());
        let colour_of = |current: bool| if current { egui::Color32::from_rgb(r, g, b) } else { egui::Color32::from_rgba_unmultiplied(150, 150, 158, 150) };
        // The icon font's "number in a box" glyphs (a solid rounded box
        // with the number knocked out), when the font is there.
        if crate::has_symbols(painter.ctx()) {
            let font = egui::FontId::new(BOOKMARK_SIZE, egui::FontFamily::Name(crate::SYMBOLS.into()));
            let mut y = rect.top() + BOOKMARK_MARGIN;
            for k in (0..9).filter(|&k| self.view3d.bookmarks[k].is_some()) {
                let glyph = NUMBER_BOXES[k];
                let drawn = painter.text(egui::pos2(rect.right() - BOOKMARK_MARGIN, y), egui::Align2::RIGHT_TOP, glyph, font.clone(), colour_of(self.view3d.current_bookmark == Some(k)));
                self.view3d.bookmark_boxes.push((k, drawn));
                y += BOOKMARK_SIZE + 3.0;
            }
            return;
        }
        let cell = 3.0;
        let (width, height, gap) = (5.0 * cell, 7.0 * cell, 5.0);
        let mut y = rect.top() + BOOKMARK_MARGIN;
        for k in (0..9).filter(|&k| self.view3d.bookmarks[k].is_some()) {
            let colour = if self.view3d.current_bookmark == Some(k) { egui::Color32::from_rgb(r, g, b) } else { egui::Color32::from_rgba_unmultiplied(150, 150, 158, 150) };
            let corner = egui::pos2(rect.right() - width - BOOKMARK_MARGIN, y);
            self.view3d.bookmark_boxes.push((k, egui::Rect::from_min_size(corner, egui::vec2(width, height))));
            for (cell_rect, radius) in number_box(corner, cell, k + 1) {
                painter.rect_filled(cell_rect, radius, colour);
            }
            y += height + gap;
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Play {
    pub distance: f32,
}

/// Where a track project keeps the editor's own state (not track data):
/// its saved camera views.
pub(super) fn views_path(root: &std::path::Path) -> std::path::PathBuf {
    root.join("editor.json")
}

/// The camera views saved in a track project (none when the file is
/// missing or unreadable; a slot that does not read is empty).
pub(super) fn load_views(root: &std::path::Path) -> [Option<Camera>; 9] {
    let mut views = [None; 9];
    let Some(json) = std::fs::read_to_string(views_path(root)).ok().and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok()) else { return views };
    for (slot, view) in views.iter_mut().zip(json["camera_views"].as_array().map(Vec::as_slice).unwrap_or_default()) {
        let number = |key: &str| view[key].as_f64().map(|v| v as f32).filter(|v| v.is_finite());
        let target = [0, 1, 2].map(|k| view["target"][k].as_f64().map(|v| v as f32).filter(|v| v.is_finite()));
        if let ([Some(x), Some(y), Some(z)], Some(yaw), Some(pitch), Some(distance), Some(fov_y)) = (target, number("yaw"), number("pitch"), number("distance"), number("fov_y")) {
            *slot = Some(Camera { target: [x, y, z], yaw, pitch: pitch.clamp(-1.55, 1.55), distance: distance.max(1.0), fov_y: fov_y.clamp(0.1, 2.5) });
        }
    }
    views
}

/// The Outliner's arrangement saved in a track project.
pub(super) fn load_filter(root: &std::path::Path) -> super::filter::FilterState {
    let json = std::fs::read_to_string(views_path(root)).ok().and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok()).unwrap_or_default();
    super::filter::FilterState::from_json(&json["filter"])
}

/// Write the editor's state for this project beside the layout (through a
/// sibling temporary file): the camera views and the Outliner's arrangement.
pub(super) fn save_views(root: &std::path::Path, views: &[Option<Camera>; 9], filter: &super::filter::FilterState) -> std::io::Result<()> {
    let slots: Vec<serde_json::Value> = views
        .iter()
        .map(|view| match view {
            Some(c) => serde_json::json!({ "target": c.target, "yaw": c.yaw, "pitch": c.pitch, "distance": c.distance, "fov_y": c.fov_y }),
            None => serde_json::Value::Null,
        })
        .collect();
    let text = serde_json::to_string_pretty(&serde_json::json!({ "camera_views": slots, "filter": filter.to_json() })).map_err(std::io::Error::other)?;
    let staging = root.join(".editor.json.tmp");
    std::fs::write(&staging, text + "\n")?;
    std::fs::rename(&staging, views_path(root))
}

pub(super) const VIEW_SHORTCUTS: &[(&str, &str)] = &[
    ("Camera", ""),
    ("Z", "fly with W/A/S/D, E/Q (up, down) and no button held; Z or Esc stops"),
    ("Hold RMB + W/A/S/D", "fly forward / strafe (optional Always-on WASD in Preferences → View)"),
    ("Hold RMB + E / Q (or Space / C)", "fly straight up / down"),
    ("Hold RMB + Shift / Ctrl", "2.5× fast fly / 1/3× precision fly"),
    ("RMB drag / MMB drag", "orbit (look around when flying) / pan (Shift+MMB orbits)"),
    ("Two fingers on a trackpad", "orbit (look around when flying) · with Shift: slide · with Ctrl, or a pinch: zoom"),
    ("Wheel (or RMB + Wheel)", "zoom in orbit · adjust fly speed when flying"),
    ("F / Home / T", "frame selection · frame whole track · top view (toggle)"),
    ("1…9 / Alt+1…9 / Alt+Shift+1…9", "recall / save / delete camera view"),
    ("Playtest & Build (every mode)", ""),
    ("P / Shift+P", "drive the lap (chase cam) · simulate 5-car ghost CPU race"),
    ("In Sim: Space / R / Tab / C / A", "pause · restart · cycle retail machine pack · follow cam · AI lines"),
    ("F5 / Shift+F5 / Ctrl+Shift+B", "Build & Test (PC port / Dolphin) · stop game · Export"),
    ("Editing & Sculpting in 3D", ""),
    ("Left-drag empty space", "box-select items and points (Shift adds)"),
    ("Click a point, drag it", "move on work plane (Alt: lift off work plane)"),
    ("Ctrl+arrows / Ctrl+Space", "shift work plane (floor ↔ walls) · reset work plane to floor"),
    ("Shift+A / V", "Quick-Add palette (pads, surfaces, pipes, rails, gap, branch) · View & Guides popup"),
    ("N / E / K / J / Shift+J", "draw road · add node · split road · connect ends · splice road into lap"),
    ("M / B / G / O", "Shapes & turns · draw branch · open gap · close lap"),
    ("[ ] / \\ / - =", "bank or turn 1° (Shift: 15°) · reset bank/yaw to 0° · narrow/widen road or shrink/grow objects"),
    ("Alt+S / Alt+L / Alt+M", "smooth points · level points (or snap objects to road) · mirror points"),
    ("S / H / Alt+H / Delete", "toggle snap · hide selection · unhide all · delete"),
    ("Alt+drag / Shift+drag / Ctrl+drag an object", "height · turn · drag a copy (Ctrl+D: a copy beside it)"),
    ("Decorate (F3) & Texture (F4) Tools", ""),
    ("B / I / Esc", "Stamp Brush (F3) or Paint Brush (F4) · Eyedropper · exit brush"),
    ("A / R / Shift+R", "F3: Align to Road · Randomize · Array Along Road | F4: Full Width · Flip/Rot UV · Reset Adj"),
    ("Alt+T / Ctrl+I", "toggle textured road in F1–F3 · import .png or .glb into track"),
    ("Ctrl+Z / Ctrl+Shift+Z / Ctrl+S", "undo / redo / save"),
    ("F1 / F2 / F3 / F4", "Track / Surface / Decorate / Texture mode"),
    ("; / ?", "command palette · this list"),
];

/// Road centre, unit forward and unit up at lap distance `d`.
pub fn road_frame(samples: &[RoadSample], d: f32) -> Option<(V3, V3, V3)> {
    if samples.len() < 2 {
        return None;
    }
    let i = samples.partition_point(|s| s.distance < d).clamp(1, samples.len() - 1);
    let (a, b) = (&samples[i - 1], &samples[i]);
    let f = if b.distance > a.distance { ((d - a.distance) / (b.distance - a.distance)).clamp(0.0, 1.0) } else { 0.0 };
    let centre = add(a.centre, scale(sub(b.centre, a.centre), f));
    let forward = norm(sub(b.centre, a.centre));
    let up = norm(cross(a.right, forward));
    (norm_len(forward) > 0.5).then_some((centre, forward, up))
}

/// Lines along both road edges from `from` to `to` (lifted), closed at
/// both ends: how stretches, tubes and rail changes are outlined in 3D.
pub fn span_outline(samples: &[RoadSample], from: f32, to: f32, color: [u8; 4]) -> Vec<crate::scene::Line> {
    let inside: Vec<&RoadSample> = samples.iter().filter(|s| (from..=to).contains(&s.distance)).collect();
    let edge = |s: &RoadSample, side: f32| {
        // On road the rim is the two edges, raised with a profile; tubes keep
        // the flat width (their rim runs round the wall).
        if let [left, right] = s.rim[..] {
            let p = if side < 0.0 { left } else { right };
            return [p[0], p[1] + 1.5, p[2]];
        }
        let r = s.half_width * side;
        [s.centre[0] + s.right[0] * r, s.centre[1] + s.right[1] * r + 1.5, s.centre[2] + s.right[2] * r]
    };
    let mut lines = Vec::new();
    for pair in inside.windows(2) {
        for side in [-1.0, 1.0] {
            lines.push(crate::scene::Line { a: edge(pair[0], side), b: edge(pair[1], side), color });
        }
    }
    if let (Some(first), Some(last)) = (inside.first(), inside.last()) {
        for s in [first, last] {
            lines.push(crate::scene::Line { a: edge(s, -1.0), b: edge(s, 1.0), color });
        }
    }
    lines
}

/// A short line across the road at each lap distance in `at`.
pub fn ticks_across(samples: &[RoadSample], at: &[f32], color: [u8; 4]) -> Vec<crate::scene::Line> {
    at.iter()
        .filter_map(|&d| {
            let (centre, forward, up) = road_frame(samples, d)?;
            let right = norm(cross(forward, up));
            let s = samples.get(samples.partition_point(|s| s.distance < d).min(samples.len() - 1))?;
            let half = s.half_width * 1.1;
            let lift = scale(up, 1.2);
            Some(crate::scene::Line { a: add(add(centre, scale(right, -half)), lift), b: add(add(centre, scale(right, half)), lift), color })
        })
        .collect()
}

/// The toolbar's Snap and View options, and the free camera's speed.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(super) struct Options {
    snap: Option<f32>,
    nodes: bool,
    game_lighting: bool,
    still_textures: bool,
    speed: f32,
}

impl Default for Options {
    fn default() -> Self {
        Options { snap: None, nodes: false, game_lighting: false, still_textures: false, speed: 1.0 }
    }
}

const OPTIONS: crate::settings::Pref = crate::settings::Pref { name: "view", legacy: "gx_view_options" };

impl ViewState {
    fn options(&self) -> Options {
        Options { snap: self.point_grid, nodes: self.show_nodes, game_lighting: self.game_lighting, still_textures: self.still_textures, speed: self.fly_speed }
    }

    /// Take up the last session's options in the first frame, and keep what
    /// is changed after it (once the mouse is let go).
    pub fn remember(&mut self, ctx: &egui::Context) {
        if self.remembered.is_none()
            && let Some(o) = crate::settings::get::<Options>(ctx, OPTIONS)
        {
            (self.point_grid, self.show_nodes, self.game_lighting, self.fly_speed) = (o.snap, o.nodes, o.game_lighting, o.speed.clamp(0.1, 20.0));
            self.still_textures = o.still_textures;
        }
        let now = self.options();
        if self.remembered.is_some_and(|last| last != now) && !ctx.input(|i| i.pointer.any_down()) {
            let _ = crate::settings::set(ctx, OPTIONS, now);
            self.remembered = Some(now);
        }
        self.remembered.get_or_insert(now);
    }
}

/// The camera's saved views and the border (Preferences → View).
pub(super) fn view_options(ui: &mut egui::Ui) {
    let mut colour = bookmark_colour(ui.ctx());
    ui.horizontal(|ui| {
        ui.label("Camera view boxes");
        if ui.color_edit_button_srgb(&mut colour).changed() {
            let _ = crate::settings::set(ui.ctx(), BOOKMARK_COLOUR, colour);
        }
    });
    ui.weak("Alt+1…9 saves the camera here; 1…9 returns to it.");
    let mut border = mode_border(ui.ctx());
    if ui.check(&mut border, "Mode-coloured border round the view").changed() {
        let _ = crate::settings::set(ui.ctx(), MODE_BORDER, border);
    }
}

impl TrackTab {
    /// Scroll the strip so item `id` is in view (when it is not); the cursor
    /// goes to the road it is on.
    pub(super) fn reveal_in_timeline(&mut self, id: crate::layout_doc::EffectRef) {
        // (A branch itself is on both roads: the cursor stays.)
        if !matches!(id, crate::layout_doc::EffectRef::Branch(_)) {
            self.show_route(id.branch());
        }
        let (Some((from, to)), Some(track)) = (self.strip_span(id), self.samples()) else { return };
        let lap = track.1.last().map_or(0.0, |s| s.distance);
        let Some(view) = self.timeline.view else { return };
        if from < view.0 || to > view.1 {
            let half = (view.1 - view.0) / 2.0;
            let mid = (from + to) / 2.0;
            self.timeline.view = Some(crate::timeline::clamp_view((mid - half, mid + half), lap));
        }
    }
}

/// A chase camera behind and above the road at lap distance `d`, looking a
/// little ahead.
pub fn chase_camera(samples: &[RoadSample], d: f32, fov_y: f32) -> Option<Camera> {
    let (centre, forward, up) = road_frame(samples, d)?;
    let eye = add(centre, add(scale(forward, -45.0), scale(up, 18.0)));
    let target = add(centre, add(scale(forward, 60.0), scale(up, 6.0)));
    Some(Camera::looking(eye, target, fov_y))
}

/// On the road at lap distance `d`, looking along it and a little up: half
/// of what is seen is the sky.
pub fn sky_camera(samples: &[RoadSample], d: f32, fov_y: f32) -> Option<Camera> {
    let (centre, forward, _) = road_frame(samples, d)?;
    let up = [0.0, 1.0, 0.0];
    let level = [forward[0], 0.0, forward[2]];
    // (In a loop the road can go straight up.)
    let ahead = if crate::camera::norm_len(level) < 0.01 { [0.0, 0.0, -1.0] } else { crate::camera::norm(level) };
    Some(Camera::looking(add(centre, scale(up, 20.0)), add(centre, add(scale(ahead, 100.0), scale(up, 28.0))), fov_y))
}

/// Over the road at lap distance `d`, looking along it: near enough that
/// what stands beside the road does not hide it.
pub fn over_road_camera(samples: &[RoadSample], d: f32, fov_y: f32) -> Option<Camera> {
    let (centre, forward, up) = road_frame(samples, d)?;
    Some(Camera::looking(add(centre, add(scale(forward, -70.0), scale(up, 60.0))), add(centre, scale(forward, 110.0)), fov_y))
}

impl TrackTab {
    /// Put the camera over the road at lap distance `d`.
    pub(super) fn see_road(&mut self, d: f32) {
        if let Some(camera) = self.samples().and_then(|track| over_road_camera(&track.1, d, self.camera.fov_y)) {
            self.camera = camera;
            self.free_camera = false;
            self.view3d.play = None;
        }
    }

    /// Advance the drive-through by `dt` seconds; the timeline cursor
    /// follows and the lap loops.
    pub(super) fn tick_play(&mut self, ctx: &egui::Context) {
        let Some(play) = self.view3d.play else { return };
        let Some(track) = self.samples() else {
            self.view3d.play = None;
            return;
        };
        let lap = track.1.last().map_or(0.0, |s| s.distance);
        if lap <= 0.0 {
            self.view3d.play = None;
            return;
        }
        let dt = ctx.input(|i| i.stable_dt).min(0.1);
        let distance = (play.distance + PLAY_SPEED * self.view3d.play_rate * dt).rem_euclid(lap);
        self.view3d.play = Some(Play { distance });
        self.timeline.cursor = Some(distance);
        if let Some(camera) = chase_camera(&track.1, distance, self.camera.fov_y) {
            self.camera = camera;
        }
        ctx.request_repaint();
    }

    /// Fly with W A S D and no button held, or stop: the camera is then again
    /// of the kind it was.
    pub(super) fn toggle_fly(&mut self) {
        self.view3d.flying = !self.view3d.flying;
        if self.view3d.flying {
            self.view3d.was_free = self.free_camera;
            self.free_camera = true;
            self.view3d.swing = None;
        } else {
            self.free_camera = self.view3d.was_free;
        }
    }

    pub(super) fn toggle_play(&mut self) {
        if self.view3d.flying {
            self.toggle_fly();
        }
        if self.view3d.play.take().is_some() {
            // Leave the camera where the drive stopped, flying free.
            self.free_camera = true;
        } else {
            self.view3d.play = Some(Play { distance: self.timeline.cursor.unwrap_or(0.0) });
        }
    }

    /// Toggle the lightweight 5-car ghost CPU race simulation.
    pub(super) fn toggle_sim(&mut self) {
        if let Some(prev) = self.view3d.sim.take() {
            if prev.follow != crate::simulate::FollowCam::Free {
                self.free_camera = true;
            }
            return;
        }
        if let Some(track) = self.samples()
            && let Some(mut sim) = crate::simulate::SimState::spawn(&track.1)
        {
            sim.sync_ai_lines(&track.0, &track.1, &self.doc.layout, self.doc.revision());
            self.view3d.sim = Some(sim);
        }
    }

    /// Restart the ghost simulation grid while keeping pack, camera follow & overlay choices.
    pub(super) fn restart_sim(&mut self) {
        let pack = self
            .view3d
            .sim
            .as_ref()
            .map_or(crate::simulate::MachinePack::Classic, |s| s.pack);
        self.switch_sim_pack(pack);
    }

    /// Switch the ghost simulation to a different curated 5-machine retail pack.
    pub(super) fn switch_sim_pack(&mut self, pack: crate::simulate::MachinePack) {
        let Some(track) = self.samples() else {
            return;
        };
        if let Some(sim) = &mut self.view3d.sim {
            sim.switch_pack(&track.1, pack);
            sim.sync_ai_lines(&track.0, &track.1, &self.doc.layout, self.doc.revision());
        } else if let Some(mut sim) = crate::simulate::SimState::spawn_pack(&track.1, pack) {
            sim.sync_ai_lines(&track.0, &track.1, &self.doc.layout, self.doc.revision());
            self.view3d.sim = Some(sim);
        }
    }

    /// Advance the ghost-car race simulation by `dt` seconds.
    pub(super) fn tick_sim(&mut self, ctx: &egui::Context) {
        if self.view3d.sim.is_none() {
            return;
        }
        let Some(track) = self.samples() else {
            self.view3d.sim = None;
            return;
        };
        let dt = ctx.input(|i| i.stable_dt).min(0.05) * self.view3d.play_rate;
        let rev = self.doc.revision();
        let mut follow_cam = None;
        let mut active = false;
        if let Some(sim) = &mut self.view3d.sim {
            sim.sync_ai_lines(&track.0, &track.1, &self.doc.layout, rev);
            sim.tune(&crate::machines_page::tuned(ctx));
            sim.step(&track.1, &self.doc.layout, dt);
            follow_cam = sim.follow_camera(self.camera.fov_y);
            active = !sim.paused;
        }
        if let Some(camera) = follow_cam {
            self.view3d.play = None;
            self.camera = camera;
        }
        if active {
            ctx.request_repaint();
        }
    }

    /// Top view of the whole track, or back to the camera before it.
    pub(super) fn toggle_top_view(&mut self) {
        if let Some(before) = self.view3d.before_top.take() {
            self.camera = before;
            return;
        }
        self.view3d.before_top = Some(self.camera);
        self.reset_camera();
        self.camera.yaw = 0.0;
        self.camera.pitch = 1.55;
    }

    /// Hotkeys active while the Ghost CPU Race Simulator is running over the 3D view.
    pub(super) fn sim_keys(&mut self, ctx: &egui::Context) {
        if ctx.wants_keyboard_input() || self.view3d.sim.is_none() {
            return;
        }
        let (mods, space, key_r, tab, key_c, key_a) = ctx.input(|i| {
            (
                i.modifiers,
                i.key_pressed(egui::Key::Space),
                i.key_pressed(egui::Key::R),
                i.key_pressed(egui::Key::Tab),
                i.key_pressed(egui::Key::C),
                i.key_pressed(egui::Key::A),
            )
        });
        if mods.ctrl || mods.command || mods.alt || mods.shift {
            return;
        }
        if space && let Some(sim) = &mut self.view3d.sim {
            sim.paused = !sim.paused;
        } else if key_r {
            self.restart_sim();
        } else if tab {
            if let Some(next_pack) = self.view3d.sim.as_ref().map(|s| s.pack.next()) {
                self.switch_sim_pack(next_pack);
                self.status = format!("sim pack: {}", next_pack.label());
            }
        } else if key_c && let Some(sim) = &mut self.view3d.sim {
            use crate::simulate::FollowCam;
            sim.follow = match sim.follow {
                FollowCam::Free => FollowCam::Lead,
                FollowCam::Lead => FollowCam::Car(0),
                FollowCam::Car(i) if i + 1 < sim.cars.len() => FollowCam::Car(i + 1),
                FollowCam::Car(_) => FollowCam::Free,
            };
        } else if key_a && let Some(sim) = &mut self.view3d.sim {
            sim.show_ai_lines = !sim.show_ai_lines;
            if !sim.show_ai_lines {
                sim.edit_ai_line = false;
            }
        }
    }

    /// Floating `Shift+A` Quick-Add palette and `V` View & Guides popup.
    pub(super) fn paint_quick_popups(&mut self, ctx: &egui::Context) {
        if let Some(pos) = self.view3d.quick_add_at {
            let mut picked: Option<&'static str> = None;
            let mut close = ctx.input(|i| i.key_pressed(egui::Key::Escape));
            let quick_items: [(&str, egui::Key, &str, &str); 11] = [
                ("1", egui::Key::Num1, "Boost pad", "add.boost"),
                ("2", egui::Key::Num2, "Recover strip", "add.recover"),
                ("3", egui::Key::Num3, "Jump plate", "add.jump"),
                ("4", egui::Key::Num4, "Ice", "add.ice"),
                ("5", egui::Key::Num5, "Dirt", "add.dirt"),
                ("6", egui::Key::Num6, "Damage", "add.damage"),
                ("7", egui::Key::Num7, "Pipe section", "add.pipe"),
                ("8", egui::Key::Num8, "No-rails", "add.rails"),
                ("9", egui::Key::Num9, "Road profile", "add.profile"),
                ("0", egui::Key::Num0, "Open gap", "road.gap"),
                ("B", egui::Key::B, "Draw branch", "road.draw_branch"),
            ];
            if !ctx.wants_keyboard_input() {
                for &(_, key, _, id) in &quick_items {
                    if ctx.input(|i| i.key_pressed(key) && !i.modifiers.ctrl && !i.modifiers.alt) {
                        picked = Some(id);
                        close = true;
                        break;
                    }
                }
            }
            let frame = egui::Frame::popup(&ctx.style())
                .fill(crate::theme::palette(ctx).shade)
                .stroke(egui::Stroke::new(1.2_f32, egui::Color32::from_rgb(90, 200, 120)));
            let area = egui::Area::new(egui::Id::new("quick_add_popup"))
                .order(egui::Order::Foreground)
                .fixed_pos(pos)
                .constrain(true)
                .show(ctx, |ui| {
                    frame.show(ui, |ui| {
                        ui.strong("Quick Add (press key or click)");
                        ui.separator();
                        ui.horizontal_top(|ui| {
                            ui.vertical(|ui| {
                                ui.weak("Pads & Surfaces");
                                for &(k, _, lbl, id) in &quick_items[0..6] {
                                    if ui.button(format!("[{k}] {lbl}")).clicked() {
                                        picked = Some(id);
                                        close = true;
                                    }
                                }
                            });
                            ui.separator();
                            ui.vertical(|ui| {
                                ui.weak("Track & Sections");
                                for &(k, _, lbl, id) in &quick_items[6..] {
                                    if ui.button(format!("[{k}] {lbl}")).clicked() {
                                        picked = Some(id);
                                        close = true;
                                    }
                                }
                            });
                        });
                    });
                });
            if ctx.input(|i| i.pointer.any_pressed())
                && ctx.pointer_interact_pos().is_some_and(|p| !area.response.rect.contains(p))
            {
                close = true;
            }
            if close {
                self.view3d.quick_add_at = None;
            }
            if let Some(id) = picked {
                if self.timeline.cursor.is_none()
                    && let Some(lap_at) = self.pointer_lap
                {
                    self.timeline.cursor = Some(lap_at);
                }
                let res = self.run_command(id);
                self.edited(res);
            }
        }

        if let Some(pos) = self.view3d.guides_menu_at {
            let mut close = ctx.input(|i| i.key_pressed(egui::Key::Escape));
            let frame = egui::Frame::popup(&ctx.style())
                .fill(crate::theme::palette(ctx).shade)
                .stroke(egui::Stroke::new(1.2_f32, egui::Color32::from_rgb(80, 200, 235)));
            let area = egui::Area::new(egui::Id::new("guides_quick_popup"))
                .order(egui::Order::Foreground)
                .fixed_pos(pos)
                .constrain(true)
                .show(ctx, |ui| {
                    frame.show(ui, |ui| {
                        ui.strong("View & Guides (V)");
                        ui.separator();
                        self.guides_menu(ui);
                        ui.separator();
                        ui.check(&mut self.view3d.show_nodes, "Checkpoint nodes");
                        let mut textured = self.road_is_textured();
            if ui.check(&mut textured, "Textured road (Alt+T)").changed() {
                self.view3d.show_textures = Some(textured);
            }
                        let mut snap = self.timeline.snap;
                        if ui.check(&mut snap, "Snap grid & lap strip (S)").changed() {
                            let _ = self.run_command("view.snap");
                        }
                    });
                });
            if ctx.input(|i| i.pointer.any_pressed())
                && ctx.pointer_interact_pos().is_some_and(|p| !area.response.rect.contains(p))
            {
                close = true;
            }
            if close {
                self.view3d.guides_menu_at = None;
            }
        }

        // Transient base fly-speed indicator when scrolling (fades out after ~1.2 s).
        if let (Some(shown_at), Some(rect)) = (self.view3d.fly_speed_shown, self.view_rect) {
            let age = shown_at.elapsed().as_secs_f32();
            const HOLD: f32 = 0.85;
            const FADE: f32 = 0.35;
            if age >= HOLD + FADE {
                self.view3d.fly_speed_shown = None;
            } else {
                let alpha = if age <= HOLD { 1.0 } else { (1.0 - (age - HOLD) / FADE).clamp(0.0, 1.0) };
                let a_bg = (220.0 * alpha) as u8;
                let a_fg = (255.0 * alpha) as u8;
                let speed = self.view3d.fly_speed;
                // Logarithmic 0..1 bar over 0.1..=20.0.
                let frac = ((speed.ln() - 0.1_f32.ln()) / (20.0_f32.ln() - 0.1_f32.ln())).clamp(0.0, 1.0);
                let pill_w = 152.0_f32;
                let pos = egui::pos2(rect.center().x - pill_w * 0.5, rect.bottom() - 44.0);
                egui::Area::new(egui::Id::new("fly_speed_indicator"))
                    .order(egui::Order::Foreground)
                    .interactable(false)
                    .fixed_pos(pos)
                    .show(ctx, |ui| {
                        egui::Frame::NONE
                            .fill(egui::Color32::from_rgba_unmultiplied(16, 22, 32, a_bg))
                            .stroke(egui::Stroke::new(1.0_f32, egui::Color32::from_rgba_unmultiplied(80, 200, 235, a_bg)))
                            .corner_radius(crate::theme::palette(ctx).corners())
                            .inner_margin(egui::Margin::symmetric(10, 5))
                            .show(ui, |ui| {
                                ui.set_width(pill_w - 20.0);
                                ui.horizontal(|ui| {
                                    ui.label(
                                        egui::RichText::new(format!("Fly speed  ×{speed:.2}"))
                                            .monospace()
                                            .strong()
                                            .small()
                                            .color(egui::Color32::from_rgba_unmultiplied(220, 245, 255, a_fg)),
                                    );
                                });
                                let (bar_rect, _) = ui.allocate_exact_size(egui::vec2(pill_w - 20.0, 4.0), egui::Sense::hover());
                                ui.painter().rect_filled(bar_rect, 2.0, egui::Color32::from_rgba_unmultiplied(45, 60, 80, a_bg));
                                let fill = egui::Rect::from_min_size(bar_rect.min, egui::vec2(bar_rect.width() * frac, bar_rect.height()));
                                ui.painter().rect_filled(fill, 2.0, egui::Color32::from_rgba_unmultiplied(80, 210, 255, a_fg));
                            });
                    });
                ctx.request_repaint();
            }
        }
    }

    /// Unhide every hidden pad, strip, surface, section, rail, profile, road and scenery item.
    pub(super) fn unhide_all(&mut self) -> Result<(), String> {
        let mut next = self.doc.layout.clone();
        let mut count = 0usize;
        for d in &mut next.effects.dash { if d.hidden { d.hidden = false; count += 1; } }
        for r in &mut next.effects.recover { if r.hidden { r.hidden = false; count += 1; } }
        for s in &mut next.effects.surfaces { if s.hidden { s.hidden = false; count += 1; } }
        for s in &mut next.sections { if s.hidden { s.hidden = false; count += 1; } }
        for r in &mut next.rails { if r.hidden { r.hidden = false; count += 1; } }
        for p in &mut next.profiles { if p.hidden { p.hidden = false; count += 1; } }
        for r in &mut next.roads { if r.hidden { r.hidden = false; count += 1; } }
        for o in &mut next.retail_scenery { if o.hidden { o.hidden = false; count += 1; } }
        if count == 0 {
            self.status = "nothing was hidden".into();
            return Ok(());
        }
        self.doc.set_layout(next)?;
        self.status = format!("unhid {count} item(s)");
        Ok(())
    }

    /// Context-aware `=` / `-`:
    /// - Objects selected: scale them up/down.
    /// - Multiple control points selected: raise/lower all selected nodes' height (`±10` units).
    /// - A lap point selected that has its own width: widen/narrow the road there.
    /// - Otherwise: widen/narrow the road all along (`±8` units).
    pub(super) fn scale_or_widen(&mut self, up: bool) -> Result<(), String> {
        if let Some(stamp) = &mut self.stamp {
            let factor = if up { 1.15 } else { 1.0 / 1.15 };
            stamp.scale = (stamp.scale * factor).clamp(0.05, 1000.0);
            self.status = format!("Stamp scale: {:.2}×", stamp.scale);
            return Ok(());
        }
        if !self.objects.is_empty() {
            return self.run_command(if up { "object.bigger" } else { "object.smaller" });
        }
        if let Some(group) = &self.group
            && group.points.len() >= 2
        {
            let dy = if up { 10.0 } else { -10.0 };
            let mut next = self.doc.layout.clone();
            let mut touched = 0usize;
            for &i in &group.points {
                match group.road {
                    gx_track::roads::RoadId::Lap => {
                        if let Some(p) = next.points.get_mut(i) {
                            p.y += dy;
                            touched += 1;
                        }
                    }
                    gx_track::roads::RoadId::Free(r) => {
                        if let Some(p) = next.roads.get_mut(r).and_then(|rd| rd.points.get_mut(i)) {
                            p.y += dy;
                            touched += 1;
                        }
                    }
                }
            }
            self.doc.set_layout(next)?;
            self.status = format!("shifted {touched} nodes by {dy:+.0} y");
            return Ok(());
        }
        let step = if up { 8.0 } else { -8.0 };
        let wider = |width: f32| (width + step).clamp(24.0, 400.0).max(width.min(24.0)).min(width.max(400.0));
        let mut next = self.doc.layout.clone();
        let picked = self.doc.selection();
        let mut own: Vec<&mut f32> = match next.course.as_mut().and_then(|course| course.road.as_mut()) {
            Some(road) => road.widths.iter_mut().collect(),
            None => next.points.iter_mut().filter_map(|p| p.width.as_mut()).collect(),
        };
        let at = match picked {
            Some(i) if self.doc.layout.is_course_road() => Some(i),
            Some(i) if self.doc.layout.points[i].width.is_some() => Some(self.doc.layout.points[..i].iter().filter(|p| p.width.is_some()).count()),
            _ => None,
        };
        if let Some(width) = at.and_then(|at| own.get_mut(at)) {
            **width = wider(**width);
            self.status = format!("the road is {:.0} wide here", **width);
            return self.doc.set_layout(next);
        }
        own.into_iter().for_each(|width| *width = wider(*width));
        if self.doc.layout.is_course_road() {
            self.status = format!("the road is {step:+.0} wider all along");
            return self.doc.set_layout(next);
        }
        next.width = (next.width + step).clamp(24.0, 400.0);
        let width = next.width;
        self.doc.set_layout(next)?;
        self.status = format!("road width: {width:.0}");
        Ok(())
    }

    /// `\` — Reset selected object(s) yaw or selected point(s) bank to 0°.
    pub(super) fn reset_bank_or_yaw(&mut self) -> Result<(), String> {
        if let Some(stamp) = &mut self.stamp {
            stamp.yaw = 0.0;
            stamp.scale = 1.0;
            self.status = "Reset stamp yaw to 0° and scale to 1.0×".into();
            return Ok(());
        }
        if !self.objects.is_empty() {
            let objs = self.objects.clone();
            return self.doc.edit_objects(&objs, |_, yaw, _| *yaw = 0.0);
        }
        let mut next = self.doc.layout.clone();
        let mut touched = 0usize;
        if let Some(group) = &self.group {
            for &i in &group.points {
                match group.road {
                    gx_track::roads::RoadId::Lap => if let Some(p) = next.points.get_mut(i) { p.bank = 0.0; touched += 1; },
                    gx_track::roads::RoadId::Free(r) => if let Some(p) = next.roads.get_mut(r).and_then(|rd| rd.points.get_mut(i)) { p.bank = 0.0; touched += 1; },
                }
            }
        } else if let Some(picked) = self.doc.point() {
            match picked {
                crate::branch_edit::PointRef::Main(i) => if let Some(p) = next.points.get_mut(i) { p.bank = 0.0; touched += 1; },
                crate::branch_edit::PointRef::Road(r, i) => if let Some(p) = next.roads.get_mut(r).and_then(|rd| rd.points.get_mut(i)) { p.bank = 0.0; touched += 1; },
                crate::branch_edit::PointRef::Route(k, i) => if let Some(p) = next.branches.get_mut(k).and_then(|b| b.points.get_mut(i)) { p.bank = 0.0; touched += 1; },
            }
        }
        if touched == 0 {
            return Err("Select a point or object first".into());
        }
        self.doc.set_layout(next)?;
        self.status = format!("reset bank to 0° on {touched} point(s)");
        Ok(())
    }

    /// `Alt+S` — Smooth position and bank of selected point(s).
    pub(super) fn smooth_selected_points(&mut self) -> Result<(), String> {
        let mut next = self.doc.layout.clone();
        let (road, indices) = self.selected_point_indices()?;
        let closed = match road {
            gx_track::roads::RoadId::Lap => !next.open,
            gx_track::roads::RoadId::Free(r) => next.roads.get(r).is_some_and(|rd| rd.closed),
        };
        let pts = match road {
            gx_track::roads::RoadId::Lap => &mut next.points,
            gx_track::roads::RoadId::Free(r) => &mut next.roads.get_mut(r).ok_or("no road")?.points,
        };
        let n = pts.len();
        if n < 3 {
            return Err("Need at least 3 points to smooth".into());
        }
        let orig = pts.clone();
        let start = if road == gx_track::roads::RoadId::Lap { Some(next.start) } else { None };
        for i in indices {
            if !closed && (i == 0 || i + 1 >= n) {
                continue;
            }
            let prev = &orig[(i + n - 1) % n];
            let curr = &orig[i];
            let nxt = &orig[(i + 1) % n];
            if start != Some(i) {
                pts[i].x = 0.5 * curr.x + 0.25 * (prev.x + nxt.x);
                pts[i].z = 0.5 * curr.z + 0.25 * (prev.z + nxt.z);
            }
            pts[i].y = 0.5 * curr.y + 0.25 * (prev.y + nxt.y);
            pts[i].bank = 0.5 * curr.bank + 0.25 * (prev.bank + nxt.bank);
        }
        self.doc.set_layout(next)?;
        self.status = "smoothed selected point(s)".into();
        Ok(())
    }

    /// `Alt+L` — Level selected points to their average height (or single point to neighbors' average).
    pub(super) fn level_selected_points(&mut self) -> Result<(), String> {
        let mut next = self.doc.layout.clone();
        let (road, indices) = self.selected_point_indices()?;
        let pts = match road {
            gx_track::roads::RoadId::Lap => &mut next.points,
            gx_track::roads::RoadId::Free(r) => &mut next.roads.get_mut(r).ok_or("no road")?.points,
        };
        let n = pts.len();
        if n == 0 {
            return Err("No points".into());
        }
        let avg_y = if indices.len() == 1 {
            let i = indices[0];
            0.5 * (pts[(i + n - 1) % n].y + pts[(i + 1) % n].y)
        } else {
            indices.iter().map(|&i| pts[i].y).sum::<f32>() / indices.len() as f32
        };
        for &i in &indices {
            pts[i].y = avg_y;
        }
        self.doc.set_layout(next)?;
        self.status = format!("leveled {} point(s) to y = {avg_y:.1}", indices.len());
        Ok(())
    }

    /// `Alt+M` — Mirror selected points across the chord joining their first and last point.
    pub(super) fn mirror_selected_points(&mut self) -> Result<(), String> {
        let mut next = self.doc.layout.clone();
        let (road, indices) = self.selected_point_indices()?;
        if indices.len() < 3 {
            return Err("Select at least 3 points (Shift+click range) to mirror".into());
        }
        let start = if road == gx_track::roads::RoadId::Lap { Some(next.start) } else { None };
        let pts = match road {
            gx_track::roads::RoadId::Lap => &mut next.points,
            gx_track::roads::RoadId::Free(r) => &mut next.roads.get_mut(r).ok_or("no road")?.points,
        };
        let a = pts[indices[0]];
        let b = pts[*indices.last().unwrap()];
        let (dx, dz) = (b.x - a.x, b.z - a.z);
        let len = dx.hypot(dz);
        if len < 1e-3 {
            return Err("Selected endpoints coincide; cannot mirror".into());
        }
        let (nx, nz) = (-dz / len, dx / len);
        for &i in &indices {
            if start == Some(i) {
                continue;
            }
            let (px, pz) = (pts[i].x - a.x, pts[i].z - a.z);
            let dist = px * nx + pz * nz;
            pts[i].x -= 2.0 * dist * nx;
            pts[i].z -= 2.0 * dist * nz;
            pts[i].bank = -pts[i].bank;
        }
        self.doc.set_layout(next)?;
        self.status = format!("mirrored {} point(s)", indices.len());
        Ok(())
    }

    fn selected_point_indices(&self) -> Result<(gx_track::roads::RoadId, Vec<usize>), String> {
        if let Some(group) = &self.group
            && !group.points.is_empty()
        {
            return Ok((group.road, group.points.clone()));
        }
        if let Some((road, i)) = self.doc.picked() {
            return Ok((road, vec![i]));
        }
        Err("Select one or more control points first".into())
    }

    /// View-only keys while the pointer is over the 3D view: Esc stops
    /// Play/Sim; 1…9 recall, save and delete camera views.
    pub(super) fn view_keys(&mut self, ctx: &egui::Context) {
        if ctx.wants_keyboard_input() {
            return;
        }
        let digits = [
            egui::Key::Num1,
            egui::Key::Num2,
            egui::Key::Num3,
            egui::Key::Num4,
            egui::Key::Num5,
            egui::Key::Num6,
            egui::Key::Num7,
            egui::Key::Num8,
            egui::Key::Num9,
        ];
        // (P, T, ?, Home and Ctrl+arrows are in the keymap: `commands::GLOBAL_KEYS`.)
        let (m, esc, digit) = ctx.input(|i| (i.modifiers, i.key_pressed(egui::Key::Escape), digits.iter().position(|&k| i.key_pressed(k))));
        if esc && self.view3d.play.is_some() {
            self.toggle_play();
        } else if esc && self.view3d.sim.is_some() {
            self.toggle_sim();
        }
        if let Some(k) = digit {
            if m.shift && (m.alt || m.command) {
                self.forget_view(k);
            } else if m.alt || m.command {
                self.view3d.bookmarks[k] = Some(self.camera);
                self.view3d.current_bookmark = Some(k);
                self.status = format!("camera view {} saved (press {} to return to it)", k + 1, k + 1);
            } else if self.view3d.bookmarks[k].is_some() {
                self.go_to_view(k);
            } else {
                self.status = format!("no camera view {} yet (Alt+{} saves one)", k + 1, k + 1);
            }
        }
    }

    /// Zones 4 & 5 at the right end of the toolbar (laid out right to left,
    /// uniform 22px height, crisp text with zero emoji baseline jitter):
    /// `?`, `⚙`, `;`, `View ▾`, `Snap`, `Sim`, `Play`.
    pub(super) fn view_toggles(&mut self, ui: &mut egui::Ui) {
        if crate::theme::icon_button(ui, crate::theme::Icon::Help, true, None, "Shortcuts (?)").clicked() {
            self.view3d.help_open = !self.view3d.help_open;
        }
        crate::theme::bar_divider(ui);
        if crate::theme::icon_button(ui, crate::theme::Icon::Gear, true, None, "Preferences (Ctrl+,)").clicked() {
            self.prefs.open = !self.prefs.open;
        }
        crate::theme::bar_divider(ui);
        if crate::theme::icon_button(ui, crate::theme::Icon::Search, true, None, "Command Palette (;)").clicked() {
            self.bar = Some(super::commands::CommandBar::default());
        }
        crate::theme::bar_divider(ui);
        let non_default_view = self.view3d.show_nodes
            || self.view3d.show_textures.is_some()
            || self.view3d.game_lighting
            || self.view3d.plane != crate::work_plane::Plane::Floor;
        let view_label = if non_default_view { "View●" } else { "View" };
        ui.menu_button(view_label, |ui| {
            let cam_mode = if self.view3d.play.is_some() {
                "Driving (chase cam)".to_string()
            } else if self.free_camera {
                format!("Free fly · ×{:.1}", self.view3d.fly_speed)
            } else {
                "Orbit camera".to_string()
            };
            ui.weak(cam_mode);
            let mut flying = self.view3d.flying;
            if ui.check(&mut flying, "Fly with W A S D (Z)").changed() {
                self.toggle_fly();
            }
            ui.separator();
            ui.weak("Work Plane (Ctrl+Arrows)");
            let plane = self.view3d.plane;
            let mut picked = plane;
            for p in crate::work_plane::Plane::ALL {
                ui.pick_value(&mut picked, p, p.name());
            }
            if picked != plane {
                self.face_plane(picked);
            }
            ui.separator();
            ui.check(&mut self.view3d.show_nodes, "Checkpoint nodes");
            let mut textured = self.road_is_textured();
            if ui.check(&mut textured, "Textured road (Alt+T)").changed() {
                self.view3d.show_textures = Some(textured);
            }
            ui.check(&mut self.view3d.game_lighting, "Game lighting").on_hover_text("Light and fog as strong as in the game");
            let mut moving = !self.view3d.still_textures;
            if ui.check(&mut moving, "Moving textures").on_hover_text("Boost boards, signs and lights run as in the race; off, the view is drawn only when something changes").changed() {
                self.view3d.still_textures = !moving;
            }
            ui.separator();
            self.guides_menu(ui);
        })
        .response
        .on_hover_text("Work plane, checkpoint nodes, textured road (Alt+T), game lighting and guides (V)");

        let snap_on = self.view3d.point_grid.is_some();
        let snap_label = self.view3d.point_grid.map_or("Snap".to_string(), |g| format!("Snap {g:.0}"));
        let snap_btn = ui.menu_button(
            if snap_on { format!("● {snap_label}") } else { snap_label },
            |ui| {
                ui.weak("Grid Snap (S toggles)");
                ui.selectable_value(&mut self.view3d.point_grid, None, "Off");
                for g in [5.0, 10.0, 25.0, 50.0, 100.0] {
                    ui.selectable_value(&mut self.view3d.point_grid, Some(g), format!("{g:.0} u"));
                }
            },
        );
        snap_btn.response.on_hover_text("Grid snap for dragged points & roads (S toggles)");

        crate::theme::bar_divider(ui);

        let simulating = self.view3d.sim.is_some();
        let sim_btn = if simulating {
            egui::Button::new(egui::RichText::new("■ Sim").color(crate::theme::palette(ui.ctx()).text)).min_size(egui::vec2(0.0, 22.0)).fill(crate::theme::palette(ui.ctx()).accent_fill)
        } else {
            egui::Button::new("Sim").min_size(egui::vec2(0.0, 22.0))
        };
        let sim = ui
            .add(sim_btn)
            .on_hover_text("Simulate 5 ghost CPU machines racing the track (Shift+P)");
        if sim.clicked() {
            self.toggle_sim();
        }
        sim.surrender_focus();

        let playing = self.view3d.play.is_some();
        if playing || simulating {
            egui::ComboBox::from_id_salt("play_rate")
                .selected_text(format!("×{}", self.view3d.play_rate))
                .width(46.0)
                .show_ui(ui, |ui| {
                    for rate in [0.25, 0.5, 1.0, 2.0, 4.0] {
                        ui.selectable_value(&mut self.view3d.play_rate, rate, format!("×{rate}"));
                    }
                })
                .response
                .on_hover_text("Play / simulation speed");
        }
        let play_btn = if playing {
            egui::Button::new(egui::RichText::new("■ Stop").strong()).min_size(egui::vec2(0.0, 22.0)).fill(crate::theme::palette(ui.ctx()).go)
        } else {
            egui::Button::new("▶ Play").min_size(egui::vec2(0.0, 22.0))
        };
        let play = ui.add(play_btn).on_hover_text("Drive the lap with chase camera (P)");
        if play.clicked() {
            self.toggle_play();
        }
        play.surrender_focus();
    }

    /// The shortcuts window (?).
    pub(super) fn help_window(&mut self, ctx: &egui::Context) {
        let mut open = self.view3d.help_open;
        crate::kit::dialog(ctx, "Shortcuts", &mut open).resizable(true).default_width(520.0).show(ctx, |ui| {
            ui.add(egui::TextEdit::singleline(&mut self.view3d.help_find).hint_text("Find a key or what it does…").desired_width(f32::INFINITY));
            let find = self.view3d.help_find.trim().to_lowercase();
            let wanted = |key: &str, what: &str| find.is_empty() || (!what.is_empty() && format!("{key} {what}").to_lowercase().contains(&find));
            egui::ScrollArea::vertical().max_height(520.0).show(ui, |ui| {
                egui::Grid::new("view_shortcuts").num_columns(2).striped(true).show(ui, |ui| {
                    // Commands by name too, with the owner's keys.
                    if !find.is_empty() {
                        for command in super::commands::COMMANDS.iter().filter(|c| c.label.to_lowercase().contains(&find)) {
                            if let Some((key, mode)) = self.key_of_anywhere(command.id) {
                                ui.monospace(key);
                                ui.label(if mode == self.mode { command.label.to_string() } else { format!("{} ({} mode)", command.label, mode.name().to_lowercase()) });
                                ui.end_row();
                            }
                        }
                    }
                    for (key, what) in VIEW_SHORTCUTS.iter().filter(|(key, what)| wanted(key, what)) {
                        if what.is_empty() {
                            ui.strong(*key);
                        } else {
                            ui.monospace(*key);
                            ui.label(*what);
                        }
                        ui.end_row();
                    }
                });
                if find.is_empty() || super::timeline_ui::SHORTCUTS.to_lowercase().contains(&find) {
                    ui.separator();
                    ui.strong("Lap strip");
                    ui.label(super::timeline_ui::SHORTCUTS);
                }
            });
        });
        self.view3d.help_open = open;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::camera::dot;

    fn straight() -> Vec<RoadSample> {
        (0..=100)
            .map(|i| RoadSample { distance: i as f32 * 10.0, centre: [0.0, 0.0, -(i as f32) * 10.0], right: [1.0, 0.0, 0.0], half_width: 20.0, rim: Vec::new() })
            .collect()
    }

    #[test]
    fn the_road_frame_points_along_the_lap_with_up_above() {
        let (centre, forward, up) = road_frame(&straight(), 255.0).unwrap();
        assert!((centre[2] + 255.0).abs() < 1e-3);
        assert!((forward[2] + 1.0).abs() < 1e-4 && (up[1] - 1.0).abs() < 1e-4, "{forward:?} {up:?}");
        assert!(road_frame(&straight()[..1], 0.0).is_none());
    }

    #[test]
    fn outlines_and_ticks_lie_across_the_road() {
        let lines = span_outline(&straight(), 100.0, 200.0, [255; 4]);
        // 11 samples → 10 segments × 2 edges + 2 ends.
        assert_eq!(lines.len(), 22);
        assert!(lines.iter().all(|l| l.a[0].abs() <= 20.0 + 1e-3));
        let ticks = ticks_across(&straight(), &[50.0, 350.0], [255; 4]);
        assert_eq!(ticks.len(), 2);
        assert!((ticks[0].a[2] + 50.0).abs() < 1e-3 && (ticks[0].b[0] - ticks[0].a[0] - 44.0).abs() < 1e-3, "{:?}", ticks[0]);
    }

    #[test]
    fn the_chase_camera_sits_behind_and_above_looking_ahead() {
        let c = chase_camera(&straight(), 500.0, 0.8).unwrap();
        let eye = c.eye();
        assert!(eye[2] > -500.0 && eye[1] > 0.0, "behind and above: {eye:?}");
        assert!(dot(c.basis().0, [0.0, 0.0, -1.0]) > 0.9, "looking down the road");
        let (px, _) = c.project([0.0, 0.0, -600.0], [800.0, 600.0]).unwrap();
        assert!((px[0] - 400.0).abs() < 1.0, "the road ahead is centred");
    }
}
