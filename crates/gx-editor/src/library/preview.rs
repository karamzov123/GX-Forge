//! The previews: a 3D turntable for models, the picture for textures. Each
//! is docked under its list or floats in a window of its own; both show the
//! same model and texture, and the same buttons.

use super::*;
use crate::camera::Camera;
use crate::game_view::{GameView, How, Prepared};
use crate::kit;
use std::hash::{Hash, Hasher};

/// A 3D preview on the screen: its camera and what the graphics card holds.
pub(super) struct ModelView {
    camera: Camera,
    gl: crate::gl_view::GlView,
    textured: GameView,
    /// The model and settings the mesh was made for.
    key: u64,
    /// The model the camera was set up for.
    framed: Option<Asset>,
}

#[cfg(test)]
impl ModelView {
    pub(super) fn turned_to(&self) -> Camera {
        self.camera
    }
}

impl Default for ModelView {
    fn default() -> Self {
        Self {
            camera: Camera::framing([-50.0; 3], [50.0; 3]),
            gl: Default::default(),
            textured: Default::default(),
            key: 0,
            framed: None,
        }
    }
}

const DOCKED: usize = 0;
const FLOATING: usize = 1;

fn hash(of: impl Hash) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    of.hash(&mut hasher);
    hasher.finish()
}

/// The box around `tris`.
fn bounds(tris: &[crate::scene::Tri]) -> ([f32; 3], [f32; 3]) {
    tris.iter().flat_map(|t| t.v).fold(([f32::MAX; 3], [f32::MIN; 3]), |(lo, hi), v| {
        (std::array::from_fn(|k| lo[k].min(v[k])), std::array::from_fn(|k| hi[k].max(v[k])))
    })
}

/// What the texture preview shows.
struct Picture {
    title: String,
    /// Where it is from and how large.
    about: String,
    handle: Option<egui::TextureHandle>,
    aspect: f32,
    error: Option<String>,
}

impl AssetLibrary {
    /// The preview under a shelf's list; true when its canvas was drawn.
    pub(super) fn docked_preview(&mut self, ui: &mut egui::Ui, shelf: Shelf, canvas: f32, desk: &mut Desk) -> bool {
        let pal = crate::theme::palette(ui.ctx());
        let models = shelf == Shelf::Models;
        if if models { self.look.model_window } else { self.look.texture_window } {
            ui.horizontal(|ui| {
                ui.weak("The preview floats");
                if ui.small_button("Dock ↙").clicked() {
                    *(if models { &mut self.look.model_window } else { &mut self.look.texture_window }) = false;
                }
            });
            return false;
        }
        let item = if models { self.preview.clone().map(Dragged::Model) } else { self.preview_texture.clone().map(Dragged::Texture) };
        let picture = if let Some(Dragged::Texture(texture)) = &item { Some(self.picture(texture)) } else { None };
        let title = match (&item, &picture) {
            (_, Some(picture)) => picture.title.clone(),
            (Some(item), None) => item.label(),
            (None, None) => "Preview".into(),
        };
        let mut open = if models { self.look.model_preview_open } else { self.look.texture_preview_open };
        kit::fold_row(ui, &mut open, &title, |ui| {
            if ui.small_button("↗").on_hover_text("Float the preview in a window").clicked() {
                *(if models { &mut self.look.model_window } else { &mut self.look.texture_window }) = true;
            }
            if let Some(item) = &item {
                self.star(ui, item);
            }
        });
        *(if models { &mut self.look.model_preview_open } else { &mut self.look.texture_preview_open }) = open;
        if !open {
            return false;
        }
        let (rect, response) = ui.allocate_exact_size(egui::vec2(ui.available_width(), canvas), egui::Sense::click_and_drag());
        ui.painter().rect(rect, egui::CornerRadius::same(pal.radius), pal.bg, egui::Stroke::new(1.0_f32, pal.border), egui::StrokeKind::Inside);
        let Some(item) = item else {
            let text = if models { "pick a model" } else { "pick a texture" };
            ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, text, egui::TextStyle::Small.resolve(ui.style()), pal.muted);
            return true;
        };
        match (&item, picture) {
            (Dragged::Model(asset), _) => {
                self.model_canvas(ui, DOCKED, asset, rect.shrink(1.0), &response);
                self.model_options(ui, asset);
            }
            (_, Some(picture)) => {
                self.draw_picture(ui, rect.shrink(8.0), &picture);
                self.texture_options(ui, &picture);
            }
            _ => {}
        }
        self.item_buttons(ui, &item, desk);
        true
    }

    fn star(&mut self, ui: &mut egui::Ui, item: &Dragged) {
        let naming = self.naming.as_ref().is_some_and(|n| n.0 == *item);
        if ui.selectable_label(naming, egui::RichText::new("✏").small()).on_hover_text("Name and tags").clicked() {
            self.naming = if naming { None } else { Some(Self::name_it(item)) };
        }
        if ui.selectable_label(self.is_favorite(item), egui::RichText::new("★").small()).on_hover_text("Favorite").clicked() {
            self.toggle_favorite(ui.ctx(), item);
        }
    }

    /// The name and tags of `item` as they are typed.
    pub(super) fn name_it(item: &Dragged) -> (Dragged, String, String) {
        let card = crate::names::card(&item.key());
        (item.clone(), card.name, card.tags.join(", "))
    }

    /// Keep the name and tags as they are typed now.
    pub(super) fn keep_naming(&mut self) {
        if let Some((item, name, tags)) = &self.naming {
            let card = crate::names::Card { name: name.clone(), tags: tags.split(',').map(str::to_string).collect() };
            self.naming_error = crate::names::set(&item.key(), card).err().map(|error| format!("not saved: {error}"));
        }
    }

    /// The fields for a name and tags of the user's own, for `item`.
    pub(super) fn naming_fields(&mut self, ui: &mut egui::Ui, item: &Dragged) {
        let Some((_, name, tags)) = self.naming.as_mut().filter(|n| n.0 == *item) else { return };
        let mut changed = false;
        for (what, text, hint) in [("Name", name, "as on the disc"), ("Tags", tags, "red, my city, …")] {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(what).small());
                changed |= ui.add(egui::TextEdit::singleline(text).hint_text(hint).desired_width(f32::INFINITY)).lost_focus();
            });
        }
        if changed {
            self.keep_naming();
        }
        if let Some(error) = &self.naming_error {
            ui.colored_label(egui::Color32::LIGHT_RED, error);
        }
    }

    // ── Textures ────────────────────────────────────────────────────────

    fn picture(&mut self, texture: &TextureDrag) -> Picture {
        let mut picture = Picture { title: texture.label(), about: String::new(), handle: None, aspect: 1.0, error: None };
        match texture {
            TextureDrag::Retail { stage, texture } => match self.tile(*stage, *texture) {
                Some(Ok(tile)) => {
                    let name = tile.name(*stage);
                    picture.title = if tile.used_by.is_empty() { name } else { format!("{name} #{}", tile.index) };
                    picture.about = format!("{} · {}×{} px", stage_label(*stage), tile.width, tile.height);
                    picture.aspect = f32::from(tile.width) / f32::from(tile.height.max(1));
                    picture.handle = Some(tile.handle);
                }
                Some(Err(error)) => picture.error = Some(error),
                None if !self.iso.is_file() => picture.error = Some("needs the Source ISO".into()),
                None => {}
            },
            TextureDrag::Png(path) => match self.png(path) {
                Some(Ok(png)) => {
                    picture.about = format!("PNG · {}×{} px", png.size[0], png.size[1]);
                    picture.aspect = png.size[0] as f32 / png.size[1].max(1) as f32;
                    picture.handle = Some(png.handle);
                }
                Some(Err(error)) => picture.error = Some(error),
                None => {}
            },
        }
        picture
    }

    fn draw_picture(&self, ui: &egui::Ui, rect: egui::Rect, picture: &Picture) {
        let pal = crate::theme::palette(ui.ctx());
        let Some(handle) = &picture.handle else {
            let text = picture.error.as_ref().map_or_else(|| "loading…".to_string(), |e| format!("⚠ {e}"));
            message(ui, rect, text, pal.muted);
            return;
        };
        let frame = kit::fit(rect, picture.aspect);
        if self.look.checkerboard {
            kit::checkerboard(ui.painter(), frame);
        }
        if self.look.tile_2x2 {
            let half = frame.size() / 2.0;
            for at in [egui::vec2(0.0, 0.0), egui::vec2(half.x, 0.0), egui::vec2(0.0, half.y), half] {
                ui.painter().image(handle.id(), egui::Rect::from_min_size(frame.min + at, half), kit::WHOLE, egui::Color32::WHITE);
            }
        } else {
            ui.painter().image(handle.id(), frame, kit::WHOLE, egui::Color32::WHITE);
        }
    }

    fn texture_options(&mut self, ui: &mut egui::Ui, picture: &Picture) {
        ui.horizontal_wrapped(|ui| {
            ui.toggle_value(&mut self.look.tile_2x2, egui::RichText::new("2×2").small()).on_hover_text("Four of them together: see how it repeats");
            ui.toggle_value(&mut self.look.checkerboard, egui::RichText::new("Alpha").small()).on_hover_text("A checkerboard behind transparent pixels");
            if !picture.about.is_empty() {
                ui.label(egui::RichText::new(&picture.about).small().color(crate::theme::palette(ui.ctx()).muted));
            }
        });
    }

    // ── Models ──────────────────────────────────────────────────────────

    /// The turntable: drag to turn, wheel to zoom, click to pick a part.
    pub(super) fn model_canvas(&mut self, ui: &egui::Ui, which: usize, asset: &Asset, rect: egui::Rect, response: &egui::Response) {
        let mut view = std::mem::take(&mut self.views[which]);
        self.draw_model(ui, &mut view, asset, rect, response);
        self.views[which] = view;
    }

    fn draw_model(&mut self, ui: &egui::Ui, view: &mut ModelView, asset: &Asset, rect: egui::Rect, response: &egui::Response) {
        let Some(mesh) = self.mesh(asset) else {
            let text = self.failed(asset).map_or_else(|| "loading…".to_string(), |e| format!("⚠ {e}"));
            message(ui, rect, text, crate::theme::palette(ui.ctx()).muted);
            return;
        };
        let key = hash((asset, self.look.scale_reference, self.look.bounds, mesh.len()));
        if key != view.key {
            let mut tris = crate::asset_browser::placed_tris(&mesh, [0.0; 3], 0.0, 1.0, None);
            let (mut lo, mut hi) = bounds(&tris);
            if self.look.bounds && !tris.is_empty() {
                let (y, color) = (lo[1], [255, 200, 70, 90]);
                let corner = |x: f32, z: f32| [x, y, z];
                let [a, b, c, d] = [corner(lo[0], lo[2]), corner(hi[0], lo[2]), corner(hi[0], hi[2]), corner(lo[0], hi[2])];
                tris.extend([[a, b, c], [a, c, d]].map(|v| crate::scene::Tri { v, color, decal: false }));
            }
            if self.look.scale_reference && !tris.is_empty() {
                tris.extend(blue_falcon_reference_tris(hi[0] + 6.0, lo[1]));
                (lo, hi) = bounds(&tris);
            }
            // (The same model with other options keeps the view it was turned to.)
            if view.framed.as_ref() != Some(asset) && !tris.is_empty() {
                view.camera = Camera::framing(lo, hi);
                view.framed = Some(asset.clone());
            }
            view.gl.set(key, &tris);
            view.key = key;
        }
        let parts = self.textured_meshes.get(asset).cloned();
        if response.dragged() {
            let d = response.drag_delta();
            view.camera.orbit(d.x, d.y);
        } else if self.look.spin && !response.is_pointer_button_down_on() {
            // The same speed at any frame rate.
            view.camera.orbit(36.0 * ui.input(|i| i.stable_dt).min(0.1), 0.0);
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(33));
        }
        let scroll = crate::kit::wheel(ui, response);
        if scroll != 0.0 {
            view.camera.zoom((-scroll * 0.002).exp());
        }
        if response.clicked()
            && let (Some(pos), Some(parts)) = (response.interact_pointer_pos(), &parts)
        {
            self.selected_part = pick_submesh(parts, &view.camera, rect, pos);
        }
        response.context_menu(|ui| self.part_menu(ui, asset));

        ui.painter().add(view.gl.callback(rect, &view.camera));
        if let Some(parts) = &parts {
            let key = hash((key, self.selected_part, self.part_textures_rev));
            if !view.textured.has(key) {
                view.textured.set(key, parts_drawn(parts, asset, self.selected_part, &self.part_textures));
            }
            if !view.textured.failed() {
                // (Its textures run as in the race, while the window is in front.)
                let seconds = ui.input(|i| i.time);
                ui.painter().add(view.textured.callback(rect, &view.camera, None, seconds, 0.0));
                if view.textured.moves() && ui.input(|i| i.focused) {
                    ui.ctx().request_repaint_after(std::time::Duration::from_millis(33));
                }
            }
        }
    }

    fn part_menu(&mut self, ui: &mut egui::Ui, asset: &Asset) {
        if let Some(part) = self.selected_part {
            if let Some(texture) = self.preview_texture.clone()
                && ui.button(format!("Show the previewed texture on part {}", part + 1)).clicked()
            {
                self.replace_part(&texture);
                ui.close();
            }
            if ui.button("Select no part").clicked() {
                self.selected_part = None;
                ui.close();
            }
        } else {
            ui.weak("Click a surface of the model to select that part");
        }
        if self.part_textures.keys().any(|(a, _)| a == asset) && ui.button("Put its own textures back").clicked() {
            self.part_textures.retain(|(a, _), _| a != asset);
            self.part_textures_rev = self.part_textures_rev.wrapping_add(1);
            ui.close();
        }
    }

    fn model_options(&mut self, ui: &mut egui::Ui, asset: &Asset) {
        /// Part choices listed at most.
        const MOST: usize = 12;
        let pal = crate::theme::palette(ui.ctx());
        ui.horizontal_wrapped(|ui| {
            ui.toggle_value(&mut self.look.scale_reference, egui::RichText::new("Scale").small()).on_hover_text("A machine (~5×2×9 units) beside the model");
            ui.toggle_value(&mut self.look.bounds, egui::RichText::new("Base").small()).on_hover_text("The ground the model takes up");
            ui.toggle_value(&mut self.look.spin, egui::RichText::new("Spin").small()).on_hover_text("Turn by itself; it waits while you hold or drag the model");
            if let Some(mesh) = self.meshes.get(asset) {
                ui.label(egui::RichText::new(format!("{} triangles", mesh.len())).small().color(pal.muted));
            }
        });
        let parts = self.textured_meshes.get(asset).map_or(0, |parts| parts.len());
        if parts < 2 {
            return;
        }
        ui.horizontal_wrapped(|ui| {
            ui.label(egui::RichText::new("Parts").small().color(pal.muted)).on_hover_text("Select a surface, then double-click a texture to see it there (in this preview only)");
            if kit::chip(ui, self.selected_part.is_none(), "All") {
                self.selected_part = None;
            }
            for part in 0..parts.min(MOST) {
                let changed = if self.part_textures.contains_key(&(asset.clone(), part)) { "*" } else { "" };
                if kit::chip(ui, self.selected_part == Some(part), &format!("{}{changed}", part + 1)) {
                    self.selected_part = Some(part);
                }
            }
            if parts > MOST {
                ui.weak(format!("+{}", parts - MOST));
            }
        });
    }

    // ── Floating windows ────────────────────────────────────────────────

    pub(super) fn show_windows(&mut self, ctx: &egui::Context, desk: &mut Desk) {
        if self.look.model_window {
            let item = self.preview.clone().map(Dragged::Model);
            self.look.model_window = self.float(ctx, "model", "Model", egui::vec2(420.0, 420.0), |library, ui| library.floating_preview(ui, item, "No model selected", desk));
        }
        if self.look.texture_window {
            let item = self.preview_texture.clone().map(Dragged::Texture);
            self.look.texture_window = self.float(ctx, "texture", "Texture", egui::vec2(340.0, 380.0), |library, ui| library.floating_preview(ui, item, "No texture selected", desk));
        }
        if self.look.quick_window {
            self.look.quick_window = self.float(ctx, "quick", "Quick directory", egui::vec2(250.0, 340.0), |library, ui| library.quick_directory(ui, desk));
        }
    }

    /// One floating window; false when it was closed.
    fn float(&mut self, ctx: &egui::Context, id: &str, title: &str, size: egui::Vec2, add: impl FnOnce(&mut Self, &mut egui::Ui)) -> bool {
        let mut open = true;
        egui::Window::new(title).id(egui::Id::new(("gx_library_window", id))).open(&mut open).resizable(true).min_size([150.0, 120.0]).default_size(size).show(ctx, |ui| {
            kit::fill(ui, id, |ui| add(self, ui));
        });
        open
    }

    /// A preview that takes all of its window; the buttons go when it is small.
    fn floating_preview(&mut self, ui: &mut egui::Ui, item: Option<Dragged>, empty: &str, desk: &mut Desk) {
        let pal = crate::theme::palette(ui.ctx());
        let Some(item) = item else {
            message(ui, ui.max_rect(), empty.into(), pal.muted);
            return;
        };
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.small_button("Dock ↙").on_hover_text("Back under its list").clicked() {
                    *(if matches!(item, Dragged::Model(_)) { &mut self.look.model_window } else { &mut self.look.texture_window }) = false;
                }
                self.star(ui, &item);
                ui.add(egui::Label::new(egui::RichText::new(item.label()).small().strong()).truncate());
            });
        });
        let small = ui.available_height() < 200.0;
        let footer = kit::Footer { canvas: 0.0, canvas_min: 0.0, body_min: 60.0 };
        let draw = |library: &mut Self, ui: &mut egui::Ui| {
            let rect = ui.max_rect();
            let response = ui.allocate_rect(rect, egui::Sense::click_and_drag());
            ui.painter().rect_filled(rect, egui::CornerRadius::same(pal.radius), pal.bg);
            match &item {
                Dragged::Model(asset) => library.model_canvas(ui, FLOATING, asset, rect, &response),
                Dragged::Texture(texture) => {
                    let picture = library.picture(texture);
                    library.draw_picture(ui, rect.shrink(4.0), &picture);
                }
            }
        };
        if small {
            kit::fill(ui, "canvas", |ui| draw(self, ui));
            return;
        }
        kit::body_and_footer(ui, "floating", footer, &mut (&mut *self, desk), |(library, _), ui| draw(library, ui), |(library, desk), ui, _| {
            match &item {
                Dragged::Model(asset) => library.model_options(ui, asset),
                Dragged::Texture(texture) => {
                    let picture = library.picture(texture);
                    library.texture_options(ui, &picture);
                }
            }
            library.item_buttons(ui, &item, desk);
            false
        });
    }

    /// Models and textures by stage in little room, to browse beside the view.
    fn quick_directory(&mut self, ui: &mut egui::Ui, desk: &mut Desk) {
        ui.horizontal(|ui| {
            for (shelf, name) in [(Shelf::Models, "Models"), (Shelf::Textures, "Textures")] {
                ui.selectable_value(&mut self.look.quick_shelf, shelf, egui::RichText::new(name).small());
            }
        });
        ui.add(egui::TextEdit::singleline(&mut self.search_quick).hint_text("stage").desired_width(f32::INFINITY));
        let needle = self.search_quick.trim().to_ascii_uppercase();
        let shelf = self.look.quick_shelf;
        egui::ScrollArea::vertical().id_salt(("quick", shelf == Shelf::Models)).auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 1.5;
            for &stage in gx_track::RETAIL_COURSE_SLOTS {
                let name = stage_label(stage);
                if !name.to_ascii_uppercase().contains(&needle) {
                    continue;
                }
                egui::CollapsingHeader::new(egui::RichText::new(name).small()).id_salt(("quick", shelf == Shelf::Models, stage)).show(ui, |ui| match shelf {
                    Shelf::Models => self.stage_models(ui, stage, "", desk),
                    Shelf::Textures => self.swatches(ui, stage, "", 38.0, false, desk),
                });
            }
        });
    }
}

/// `text` in the middle of `rect`, wrapped to it.
fn message(ui: &egui::Ui, rect: egui::Rect, text: String, color: egui::Color32) {
    let galley = ui.painter().layout(text, egui::TextStyle::Small.resolve(ui.style()), color, (rect.width() - 12.0).max(20.0));
    ui.painter().with_clip_rect(rect).galley(rect.center() - galley.size() / 2.0, galley, color);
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

/// Pick the closest part's index hit by a click at `pos` inside `rect`.
fn pick_submesh(
    subs: &[GameMesh],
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
            if let Some(t) = ray_tri_hit(orig, dir, tri[0].position, tri[1].position, tri[2].position)
                && best.is_none_or(|(_, bt)| t < bt)
            {
                best = Some((idx, t));
            }
        }
    }
    best.map(|(idx, _)| idx)
}

/// The parts of a model for the turntable, some with another texture in the
/// place of their first; with one picked the others are dimmed.
fn parts_drawn(parts: &[GameMesh], asset: &Asset, picked: Option<usize>, textures: &HashMap<(Asset, usize), (u32, u32, Arc<Vec<u8>>)>) -> Prepared {
    let mut drawn = Prepared::default();
    for (k, part) in parts.iter().enumerate() {
        let bright = picked.map_or(1.0, |picked| if picked == k { 1.35 } else { 0.52 });
        let mut part = std::borrow::Cow::Borrowed(part);
        if let Some((width, height, rgba)) = textures.get(&(asset.clone(), k))
            && !part.textures.is_empty()
        {
            part.to_mut().textures[0] = Some(Arc::new(gx_formats::texture::RgbaImage { width: *width, height: *height, rgba: rgba.to_vec() }));
        }
        drawn.add(&part, How { bright, ..How::default() }, std::iter::once(|v| v));
    }
    drawn.sorted()
}
