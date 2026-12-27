//! Scenery from other stages: a window that lists every retail stage's
//! placeable models (read from the Source ISO on a worker thread), previews
//! the selected one in 3D, coloured by its textures, and hands the chosen
//! model to the tab that opened it (`gx_project::scenery`).

use crate::camera::{Camera, V3};
use crate::scene::Tri;
use eframe::egui;
use gx_project::scenery::{CatalogModel, PreviewTriangle, StageFiles};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};

/// The model a user chose to place, with its preview mesh.
#[derive(Debug, Clone)]
pub struct Pick {
    pub stage: u8,
    pub model: String,
    pub mesh: Arc<Vec<PreviewTriangle>>,
}

/// "01 Twist Road" style label of a stage.
pub fn stage_label(stage: u8) -> String {
    match gx_track::courses::course_name(stage) {
        Some((_, course)) => format!("{stage:02} {course}"),
        None => format!("{stage:02} (stage st{stage:02})"),
    }
}

/// Coloured triangles of `mesh` placed at `position` with `yaw` (degrees)
/// and `scale`, as the game places them (`Ry(yaw)·scale`, pivot on the
/// position).
pub fn placed_tris(mesh: &[PreviewTriangle], position: [f32; 3], yaw: f32, scale: f32, tint: Option<[u8; 3]>) -> Vec<Tri> {
    placed_tris_xform(mesh, position, yaw, 0.0, scale, tint)
}

/// Coloured triangles of `mesh` placed at `position` with `yaw` (about +Y),
/// `pitch` (vertical tilt about local +X), and `scale`.
pub fn placed_tris_xform(
    mesh: &[PreviewTriangle],
    position: [f32; 3],
    yaw: f32,
    pitch: f32,
    scale: f32,
    tint: Option<[u8; 3]>,
) -> Vec<Tri> {
    placed_tris_full(mesh, position, [pitch, yaw, 0.0], [scale; 3], tint)
}

/// Preview triangles with full 3-axis `[pitch, yaw, roll]` (degrees) and non-uniform `scale_xyz`.
pub fn placed_tris_full(
    mesh: &[PreviewTriangle],
    position: [f32; 3],
    angles_deg: [f32; 3],
    scale_xyz: [f32; 3],
    tint: Option<[u8; 3]>,
) -> Vec<Tri> {
    let (sx, cx) = angles_deg[0].to_radians().sin_cos();
    let (sy, cy) = angles_deg[1].to_radians().sin_cos();
    let (sz, cz) = angles_deg[2].to_radians().sin_cos();
    let at = |v: [f32; 3]| -> V3 {
        let (x, y, z) = (v[0] * scale_xyz[0], v[1] * scale_xyz[1], v[2] * scale_xyz[2]);
        let (px, py, pz) = (x, cx * y - sx * z, sx * y + cx * z);
        let (yx, yy, yz) = (cy * px + sy * pz, py, -sy * px + cy * pz);
        let (rx, ry, rz) = (cz * yx - sz * yy, sz * yx + cz * yy, yz);
        [position[0] + rx, position[1] + ry, position[2] + rz]
    };
    mesh.iter()
        .map(|(tri, rgb)| {
            let c = tint.map_or(*rgb, |t| std::array::from_fn(|k| ((u16::from(rgb[k]) + u16::from(t[k])) / 2) as u8));
            Tri { v: tri.map(at), color: [c[0], c[1], c[2], 255], decal: false }
        })
        .collect()
}

type Loaded = (u8, Result<(StageFiles, Vec<CatalogModel>), String>);

pub struct AssetBrowser {
    iso: PathBuf,
    pub stage: u8,
    stages: HashMap<u8, Arc<(StageFiles, Vec<CatalogModel>)>>,
    loading: Option<(u8, Receiver<Loaded>)>,
    error: Option<String>,
    filter: String,
    selected: Option<String>,
    mesh: Option<Arc<Vec<PreviewTriangle>>>,
    camera: Camera,
    gl: crate::gl_view::GlView,
    key: u64,
    pub open: bool,
}

impl AssetBrowser {
    pub fn new(iso: PathBuf) -> Self {
        let mut browser = Self {
            iso,
            stage: 1,
            stages: HashMap::new(),
            loading: None,
            error: None,
            filter: String::new(),
            selected: None,
            mesh: None,
            camera: Camera::framing([-50.0; 3], [50.0; 3]),
            gl: Default::default(),
            key: 0,
            open: true,
        };
        browser.load(1);
        browser
    }

    fn load(&mut self, stage: u8) {
        self.stage = stage;
        self.selected = None;
        self.mesh = None;
        self.error = None;
        if self.stages.contains_key(&stage) {
            return;
        }
        let (tx, rx) = channel();
        let iso = self.iso.clone();
        std::thread::spawn(move || {
            let result = StageFiles::read(&iso, stage).and_then(|files| files.catalog().map(|c| (files, c))).map_err(|e| e.to_string());
            let _ = tx.send((stage, result));
        });
        self.loading = Some((stage, rx));
    }

    fn poll(&mut self, ctx: &egui::Context) {
        if let Some((_, rx)) = &self.loading {
            match rx.try_recv() {
                Ok((stage, Ok(loaded))) => {
                    self.stages.insert(stage, Arc::new(loaded));
                    self.loading = None;
                }
                Ok((stage, Err(error))) => {
                    self.error = Some(format!("{}: {error}", stage_label(stage)));
                    self.loading = None;
                }
                Err(_) => ctx.request_repaint_after(std::time::Duration::from_millis(50)),
            }
        }
    }

    fn select(&mut self, name: &str) {
        let Some(stage) = self.stages.get(&self.stage).cloned() else { return };
        match stage.0.preview(name) {
            Ok(mesh) => {
                let tris = placed_tris(&mesh, [0.0; 3], 0.0, 1.0, None);
                let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
                for t in &tris {
                    for v in t.v {
                        for k in 0..3 {
                            lo[k] = lo[k].min(v[k]);
                            hi[k] = hi[k].max(v[k]);
                        }
                    }
                }
                self.camera = Camera::framing(lo, hi);
                self.key += 1;
                self.gl.set(self.key, &tris);
                self.mesh = Some(Arc::new(mesh));
                self.selected = Some(name.to_owned());
                self.error = None;
            }
            Err(error) => self.error = Some(error.to_string()),
        }
    }

    /// Draw the window; returns the model the user chose to place.
    pub fn show(&mut self, ctx: &egui::Context) -> Option<Pick> {
        self.poll(ctx);
        let mut pick = None;
        let mut open = self.open;
        egui::Window::new("Scenery from other stages").open(&mut open).default_size([760.0, 480.0]).show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label("Stage");
                let mut stage = self.stage;
                egui::ComboBox::from_id_salt("asset_stage").selected_text(stage_label(stage)).height(400.0).show_ui(ui, |ui| {
                    for &id in gx_track::RETAIL_COURSE_SLOTS {
                        ui.selectable_value(&mut stage, id, stage_label(id));
                    }
                });
                if stage != self.stage {
                    self.load(stage);
                }
                ui.label("Filter");
                ui.add(egui::TextEdit::singleline(&mut self.filter).desired_width(140.0).hint_text("TREE, GATE…"));
            });
            if let Some(error) = &self.error {
                ui.colored_label(egui::Color32::LIGHT_RED, error);
            }
            ui.separator();
            ui.horizontal_top(|ui| {
                let mut chosen = None;
                ui.vertical(|ui| {
                    ui.set_width(300.0);
                    match self.stages.get(&self.stage) {
                        None => {
                            ui.spinner();
                            ui.small("reading the stage from the Source ISO…");
                        }
                        Some(stage) => {
                            let filter = self.filter.to_ascii_uppercase();
                            let models: Vec<&CatalogModel> = stage.1.iter().filter(|m| filter.is_empty() || m.name.to_ascii_uppercase().contains(&filter)).collect();
                            ui.small(format!("{} of {} models", models.len(), stage.1.len()));
                            egui::ScrollArea::vertical().max_height(380.0).show(ui, |ui| {
                                for m in models {
                                    let badges = m.badge_summary();
                                    let label = if badges.is_empty() {
                                        format!("{}  ·  {:.0}×{:.0}×{:.0}", m.name, m.size[0], m.size[1], m.size[2])
                                    } else {
                                        format!("{}  {badges}  ·  {:.0}×{:.0}×{:.0}", m.name, m.size[0], m.size[1], m.size[2])
                                    };
                                    let hint = m.detail_hint();
                                    if ui.selectable_label(self.selected.as_deref() == Some(&m.name), label).on_hover_text(hint).clicked() {
                                        chosen = Some(m.name.clone());
                                    }
                                }
                            });
                        }
                    }
                });
                if let Some(name) = chosen {
                    self.select(&name);
                }
                ui.vertical(|ui| {
                    let (rect, response) = ui.allocate_exact_size(egui::vec2(420.0, 360.0), egui::Sense::drag());
                    ui.painter().rect_filled(rect, 0.0, egui::Color32::from_rgb(18, 20, 26));
                    if self.mesh.is_some() {
                        ui.painter().add(self.gl.callback(rect, &self.camera));
                        if response.dragged() {
                            let d = response.drag_delta();
                            self.camera.orbit(d.x, d.y);
                        }
                        let scroll = ui.input(|i| i.smooth_scroll_delta.y);
                        if response.hovered() && scroll != 0.0 {
                            self.camera.zoom((-scroll * 0.002).exp());
                        }
                    } else {
                        ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, "select a model", egui::FontId::proportional(14.0), egui::Color32::GRAY);
                    }
                    ui.horizontal(|ui| {
                        let ready = self.selected.is_some() && self.mesh.is_some();
                        if ui.add_enabled(ready, egui::Button::new("Place in course")).on_hover_text("then click the road or ground in the 3D view").clicked()
                            && let (Some(model), Some(mesh)) = (self.selected.clone(), self.mesh.clone())
                        {
                            pick = Some(Pick { stage: self.stage, model, mesh });
                        }
                        ui.small("drag to turn, wheel to zoom; visual only (no collision)");
                    });
                });
            });
        });
        self.open = open;
        pick
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placed_triangles_turn_scale_and_move_like_the_game() {
        let mesh = vec![([[1.0, 0.0, 0.0], [0.0, 2.0, 0.0], [0.0, 0.0, 1.0]], [10, 20, 30])];
        let tris = placed_tris(&mesh, [100.0, 5.0, -50.0], 90.0, 2.0, None);
        let v = tris[0].v;
        // Ry(90°): x → −z, z → +x.
        assert!((v[0][0] - 100.0).abs() < 1e-4 && (v[0][2] + 52.0).abs() < 1e-4, "{v:?}");
        assert!((v[1][1] - 9.0).abs() < 1e-4);
        assert!((v[2][0] - 102.0).abs() < 1e-4 && (v[2][2] + 50.0).abs() < 1e-4, "{v:?}");
        assert_eq!(tris[0].color, [10, 20, 30, 255]);
        assert!(stage_label(1).contains("Twist Road"));
    }

    /// The window lists Twist Road's models from the retail ISO, previews
    /// one and hands it over.
    #[test]
    fn the_browser_lists_previews_and_picks_a_retail_model() {
        let Some(iso) = std::env::var_os("GX_RETAIL_ISO") else {
            assert_ne!(std::env::var("GX_REQUIRE_RETAIL").ok().as_deref(), Some("1"), "GX_RETAIL_ISO is required");
            return;
        };
        let mut browser = AssetBrowser::new(PathBuf::from(iso));
        let ctx = egui::Context::default();
        let start = std::time::Instant::now();
        while !browser.stages.contains_key(&1) && start.elapsed() < std::time::Duration::from_secs(60) {
            let _ = ctx.run(egui::RawInput::default(), |ctx| {
                browser.show(ctx);
            });
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let catalog = &browser.stages[&1].1;
        assert!(catalog.iter().any(|m| m.name == "C01_ROAD01"), "{}", catalog.len());
        browser.select("C01_ROAD01");
        assert!(browser.mesh.as_ref().is_some_and(|m| !m.is_empty()) && browser.error.is_none(), "{:?}", browser.error);
        assert_eq!(browser.selected.as_deref(), Some("C01_ROAD01"));
    }
}
