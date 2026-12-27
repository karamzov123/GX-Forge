//! Interactive authoring brushes, eyedropper, OS drag-and-drop asset import,
//! and Array Along Road for Decorate (`F3`) and Texture (`F4`) modes.

use super::TrackTab;
use crate::assets_tab::{AssetLibrary, LibraryAction, Shelf, TextureDrag};
use crate::objects::{Asset, ObjectId, object_asset};
use eframe::egui;
use gx_track::layout::{Adjust, Paint, PlacedModel, Scenery, TextureRef};
use std::path::{Path, PathBuf};

/// Active Stamp Placement Brush in Decorate (`F3`) mode.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct StampBrush {
    pub asset: Asset,
    pub yaw: f32,
    pub scale: f32,
    pub align_road: bool,
    pub randomize: bool,
    pub seed: u64,
}

impl StampBrush {
    pub fn new(asset: Asset, align_road: bool, randomize: bool) -> Self {
        Self { asset, yaw: 0.0, scale: 1.0, align_road, randomize, seed: 0x5EED_F301 }
    }

    fn next_rand(&mut self) -> f32 {
        // Simple deterministic xorshift64* in [0, 1).
        self.seed ^= self.seed >> 12;
        self.seed ^= self.seed << 25;
        self.seed ^= self.seed >> 27;
        let v = self.seed.wrapping_mul(0x2545_F491_4F6C_DD1D);
        ((v >> 40) as f32) / ((1u64 << 24) as f32)
    }
}

/// Active Texture Paint Brush in Texture (`F4`) mode.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct PaintBrush {
    pub texture: TextureDrag,
    pub full_width: bool,
    pub length: f32,
}

impl PaintBrush {
    pub fn new(texture: TextureDrag, full_width: bool) -> Self {
        Self { texture, full_width, length: 120.0 }
    }
}

/// State for the `Shift+R` Array Along Road dialog in Decorate (`F3`) mode.
#[derive(Clone, Debug)]
pub(super) struct ArrayRoadDialog {
    pub asset: Asset,
    pub spacing: f32,
    pub edge_offset: f32,
    pub both_sides: bool,
    pub align_road: bool,
    pub scale: f32,
    pub yaw_offset: f32,
}

fn copy_unique_into(src: &Path, dest_dir: &Path) -> Result<PathBuf, String> {
    std::fs::create_dir_all(dest_dir).map_err(|e| format!("{}: {e}", dest_dir.display()))?;
    let name = src
        .file_name()
        .ok_or_else(|| format!("{} has no file name", src.display()))?;
    let mut dest = dest_dir.join(name);
    if dest.exists() {
        let same = std::fs::canonicalize(src).ok() == std::fs::canonicalize(&dest).ok();
        if same {
            return Ok(dest);
        }
        let stem = Path::new(name).file_stem().and_then(|s| s.to_str()).unwrap_or("asset");
        let ext = Path::new(name).extension().and_then(|s| s.to_str()).unwrap_or("");
        for n in 2..1000 {
            let candidate = if ext.is_empty() {
                dest_dir.join(format!("{stem}_{n}"))
            } else {
                dest_dir.join(format!("{stem}_{n}.{ext}"))
            };
            if !candidate.exists() {
                dest = candidate;
                break;
            }
        }
    }
    std::fs::copy(src, &dest).map_err(|e| format!("copying {} -> {}: {e}", src.display(), dest.display()))?;
    Ok(dest)
}

impl TrackTab {
    /// Convert a library [`TextureDrag`] into a layout [`TextureRef`] (relative to
    /// the track folder when inside it).
    pub(super) fn texture_ref_of(&self, tex: &TextureDrag) -> TextureRef {
        match tex {
            TextureDrag::Png(path) => {
                let rel = path.strip_prefix(self.workspace.root()).map_or_else(
                    |_| path.display().to_string(),
                    |p| p.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/"),
                );
                TextureRef::Png(rel)
            }
            TextureDrag::Retail { stage, texture } => TextureRef::Retail { stage: *stage, texture: *texture },
        }
    }

    pub(super) fn texture_drag_of(&self, tex: &TextureRef) -> TextureDrag {
        match tex {
            TextureRef::Png(p) => {
                // One outside the folder is no picture: the folder itself.
                TextureDrag::Png(gx_project::find_own(self.workspace.root(), p).unwrap_or_else(|_| self.workspace.root().to_path_buf()))
            }
            TextureRef::Retail { stage, texture } => TextureDrag::Retail { stage: *stage, texture: *texture },
        }
    }

    /// Collect all distinct textures currently used anywhere in the track
    /// (plain road, barriers, designs, painted areas) for the Track Palette.
    pub(super) fn used_textures(&self) -> Vec<TextureDrag> {
        let layout = &self.doc.layout;
        let mut refs: Vec<TextureRef> = Vec::new();
        let mut push = |t: &TextureRef| {
            if !refs.contains(t) {
                refs.push(t.clone());
            }
        };
        if let Some(t) = &layout.road_texture {
            push(t);
        }
        if let Some(t) = &layout.barrier_texture {
            push(t);
        }
        for p in &layout.paint {
            push(&p.texture);
        }
        for b in &layout.branches {
            for p in &b.paint {
                push(&p.texture);
            }
        }
        for d in &layout.designs {
            for part in &d.parts {
                for t in part.textures.iter().flatten() {
                    push(t);
                }
            }
        }
        refs.iter().map(|t| self.texture_drag_of(t)).collect()
    }

    /// Open a native file picker on a background thread to import `.png` textures
    /// into `track/textures/` or `.glb` models into `track/models/`.
    pub(super) fn import_asset_dialog(&mut self, shelf: Shelf) {
        if self.file_dialog_rx.is_some() {
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let picked = match shelf {
                Shelf::Textures => rfd::FileDialog::new()
                    .set_title("Import PNG texture(s) into track/textures/")
                    .add_filter("PNG image", &["png", "PNG"])
                    .pick_files(),
                Shelf::Models => rfd::FileDialog::new()
                    .set_title("Import glTF (.glb) model(s) into track/models/")
                    .add_filter("glTF Binary", &["glb", "GLB"])
                    .pick_files(),
            };
            let _ = tx.send(picked.map(super::TrackDialogResult::ImportFiles));
        });
        self.file_dialog_rx = Some(rx);
    }

    /// Handle OS files dragged and dropped onto the editor window.
    pub(super) fn handle_os_dropped_files(&mut self, ctx: &egui::Context) {
        let paths: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .filter_map(|f| f.path.clone())
                .collect()
        });
        if !paths.is_empty() {
            self.import_external_files(&paths);
        }
    }

    /// Copy `.png` files into `<track>/textures/` and `.glb` files into
    /// `<track>/models/`, refresh the library, and equip/preview the last imported item.
    pub(super) fn import_external_files(&mut self, paths: &[PathBuf]) {
        let mut imported_pngs = Vec::new();
        let mut imported_glbs = Vec::new();
        let mut errors = Vec::new();
        for src in paths {
            let ext = src.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
            match ext.as_str() {
                "png" => match copy_unique_into(src, &self.workspace.root().join("textures")) {
                    Ok(dest) => imported_pngs.push(dest),
                    Err(e) => errors.push(e),
                },
                "glb" => match copy_unique_into(src, &self.workspace.root().join("models")) {
                    Ok(dest) => imported_glbs.push(dest),
                    Err(e) => errors.push(e),
                },
                _ => errors.push(format!("{}: unsupported file (drop .png textures or .glb models)", src.display())),
            }
        }
        if !imported_pngs.is_empty() || !imported_glbs.is_empty() {
            let library = self
                .library
                .get_or_insert_with(|| AssetLibrary::new(self.workspace.root().to_path_buf(), self.retail_iso.clone()));
            library.refresh();
            if let Some(last_png) = imported_pngs.last() {
                let tex = TextureDrag::Png(last_png.clone());
                library.select_texture_preview(tex.clone(), None);
                self.paint_brush = Some(PaintBrush::new(tex, self.paint_full_width_default));
                self.stamp = None;
                self.eyedropper = false;
            }
            if let Some(last_glb) = imported_glbs.last() {
                let rel = last_glb
                    .strip_prefix(self.workspace.root())
                    .map_or_else(|_| last_glb.display().to_string(), |p| p.display().to_string());
                let asset = Asset::Glb(rel);
                library.select_model_preview(asset.clone());
                self.stamp = Some(StampBrush::new(asset, self.stamp_align_default, self.stamp_rand_default));
                self.paint_brush = None;
                self.eyedropper = false;
            }
            let total = imported_pngs.len() + imported_glbs.len();
            self.status = format!(
                "Imported {total} file(s) into track folder ({} PNG, {} GLB)",
                imported_pngs.len(),
                imported_glbs.len()
            );
        } else if !errors.is_empty() {
            self.status = errors.join(" · ");
        }
    }

    /// Dispatch a one-click action from [`AssetLibrary::show_with_context`].
    pub(super) fn handle_library_action(&mut self, action: LibraryAction) {
        match action {
            LibraryAction::ImportFile(shelf) => self.import_asset_dialog(shelf),
            LibraryAction::EquipStamp(asset) => {
                if self.stamp.as_ref().is_some_and(|s| s.asset == asset) {
                    self.stamp = None;
                    self.status = "Stamp brush off".into();
                } else {
                    self.stamp = Some(StampBrush::new(asset.clone(), self.stamp_align_default, self.stamp_rand_default));
                    self.paint_brush = None;
                    self.eyedropper = false;
                    if self.mode != super::commands::Mode::Decorate {
                        self.set_mode(super::commands::Mode::Decorate);
                    }
                    self.status = format!("Stamp brush: {} · click in 3D to place ([ ] rotate, - = scale, A align, R random, Esc exit)", asset.label());
                }
            }
            LibraryAction::PlaceModel(asset) => {
                let at = self
                    .pointer_lap
                    .and_then(|d| self.samples().and_then(|t| t.0.cross_section(d)).map(|s| s.centre))
                    .unwrap_or(self.camera.target);
                let result = self.add_model_instance(&asset, at, 0.0, 1.0);
                self.edited(result);
            }
            LibraryAction::SwapSelectedModels(asset) => {
                if self.objects.is_empty() {
                    self.status = "Select one or more objects first".into();
                    return;
                }
                let ids = self.objects.clone();
                match self.doc.replace_objects(&ids, &asset) {
                    Ok(new_ids) => {
                        self.objects = new_ids;
                        self.last_edit = std::time::Instant::now();
                        self.status = format!("Swapped {} object(s) to {}", ids.len(), asset.label());
                    }
                    Err(e) => self.status = e,
                }
            }
            LibraryAction::ApplyRoadTexture(tex) => {
                let r = self.texture_ref_of(&tex);
                let res = self.doc.set_road_texture_ref(Some(r));
                self.edited(res);
                self.forget_textures();
                self.status = "Applied texture to road".into();
            }
            LibraryAction::ApplyBarrierTexture(tex) => {
                let r = self.texture_ref_of(&tex);
                let res = self.doc.set_barrier_texture_ref(Some(r));
                self.edited(res);
                self.forget_textures();
                self.status = "Applied texture to barriers".into();
            }
            LibraryAction::ApplySelectedMeshTexture(tex) => {
                if let Some((design, part)) = self.designer.mesh {
                    let r = self.texture_ref_of(&tex);
                    let res = self.doc.edit_design_part(design, part, |p| {
                        if p.textures.is_empty() {
                            p.textures.push(Some(r));
                        } else {
                            p.textures[0] = Some(r);
                        }
                    });
                    self.edited(res);
                    self.forget_textures();
                    self.status = "Applied texture to selected design mesh".into();
                } else {
                    self.status = "Pick a design mesh in the left panel first".into();
                }
            }
            LibraryAction::PaintMarkedStretch(tex) => {
                if let Some((from, to)) = self.timeline.range {
                    let r = self.texture_ref_of(&tex);
                    let paint = Paint {
                        from,
                        to,
                        left: -1.0,
                        right: 1.0,
                        texture: r,
                        tile: None,
                        adjust: None,
                        hidden: false,
                    };
                    let res = self.doc.add_paint(vec![(self.timeline.route, paint)]);
                    self.edited(res);
                    self.forget_textures();
                    self.status = format!("Painted stretch {from:.0} – {to:.0}");
                } else {
                    self.status = "Mark a stretch first (Shift+click along the road)".into();
                }
            }
            LibraryAction::EquipPaintBrush(tex) => {
                if self.paint_brush.as_ref().is_some_and(|b| b.texture == tex) {
                    self.paint_brush = None;
                    self.status = "Paint brush off".into();
                } else {
                    self.paint_brush = Some(PaintBrush::new(tex, self.paint_full_width_default));
                    self.stamp = None;
                    self.eyedropper = false;
                    if self.mode != super::commands::Mode::Texture {
                        self.set_mode(super::commands::Mode::Texture);
                    }
                    self.status = "Texture Paint Brush armed · click on the road in 3D to paint (A full/half width, [ ] length, Esc exit)".into();
                }
            }
            LibraryAction::ApplyFullRoadDesign(stage) => {
                let name = gx_track::courses::course_name(stage)
                    .map_or_else(|| format!("Stage {stage:02} Road"), |(_, c)| format!("{c} Road"));
                match gx_project::designs::capture(&self.retail_iso, stage, 200.0, &name) {
                    Ok((design, _)) => {
                        let lap = self.lap_length().max(100.0);
                        let (from, to) = self.timeline.range.unwrap_or((0.0, lap));
                        let design_name = design.name.clone();
                        let res = if !self.doc.layout.designs.iter().any(|d| d.name == design_name) {
                            self.doc.add_design(design)
                        } else {
                            Ok(())
                        }
                        .and_then(|()| {
                            self.doc.add_design_use(gx_track::layout::DesignUse {
                                design: design_name.clone(),
                                from,
                                to,
                                adjust: None,
                                hidden: false,
                            })
                        });
                        self.edited(res);
                        self.forget_textures();
                        self.status = format!("Applied full multi-layer road shader '{design_name}' ({from:.0}..{to:.0})");
                    }
                    Err(e) => self.status = format!("Could not capture road shader from st{stage:02}: {e}"),
                }
            }
        }
    }

    pub(super) fn add_model_instance(&mut self, asset: &Asset, position: [f32; 3], yaw: f32, scale: f32) -> Result<(), String> {
        match asset {
            Asset::Retail { stage, model } => {
                let idx = self.doc.add_retail_scenery(PlacedModel {
                    stage: *stage,
                    model: model.clone(),
                    position,
                    yaw,
                    pitch: 0.0,
                    roll: 0.0,
                    scale,
                    scale_xyz: None,
                    behavior: Default::default(),
                    hidden: false,
                })?;
                self.objects = vec![ObjectId::Retail(idx)];
                Ok(())
            }
            Asset::Glb(path) => {
                let idx = self.doc.add_scenery(Scenery {
                    model: path.clone(),
                    position,
                    yaw,
                    pitch: 0.0,
                    roll: 0.0,
                    scale,
                    scale_xyz: None,
                    bake_collision: false,
                    behavior: Default::default(),
                })?;
                self.objects = vec![ObjectId::Glb(idx)];
                Ok(())
            }
        }
    }

    pub(super) fn toggle_stamp_brush(&mut self) {
        if self.stamp.is_some() {
            self.stamp = None;
            self.status = "Stamp brush off".into();
            return;
        }
        // Pick from selected object, or last placed object.
        let asset = self
            .objects
            .first()
            .and_then(|&id| object_asset(&self.doc.layout, id).map(|o| o.0))
            .or_else(|| self.placed_assets().into_iter().next());
        if let Some(asset) = asset {
            self.stamp = Some(StampBrush::new(asset.clone(), self.stamp_align_default, self.stamp_rand_default));
            self.eyedropper = false;
            self.status = format!("Stamp brush: {} · click in 3D to place (Esc exits)", asset.label());
        } else {
            self.status = "Pick a model in the Assets panel (right) first to equip Stamp Brush".into();
        }
    }

    pub(super) fn toggle_paint_brush(&mut self) {
        if self.paint_brush.is_some() {
            self.paint_brush = None;
            self.status = "Paint brush off".into();
            return;
        }
        if let Some(tex) = self.used_textures().into_iter().next() {
            self.paint_brush = Some(PaintBrush::new(tex, self.paint_full_width_default));
            self.eyedropper = false;
            self.status = "Texture Paint Brush armed · click on the road in 3D to paint (Esc exits)".into();
        } else {
            self.status = "Click a texture swatch in the Textures panel (right) to equip Paint Brush".into();
        }
    }

    pub(super) fn stamp_at(&mut self, position: [f32; 3], road_yaw: Option<f32>) {
        let Some(mut stamp) = self.stamp.clone() else { return };
        let mut yaw = if stamp.align_road {
            road_yaw.unwrap_or(0.0) + stamp.yaw
        } else {
            stamp.yaw
        };
        let mut scale = stamp.scale;
        if stamp.randomize {
            let r1 = stamp.next_rand();
            let r2 = stamp.next_rand();
            yaw += (r1 - 0.5) * 30.0;
            scale = (scale * (0.85 + r2 * 0.30)).clamp(0.05, 1000.0);
        }
        let asset = stamp.asset.clone();
        self.stamp = Some(stamp);
        let res = self.add_model_instance(&asset, position, yaw, scale);
        self.edited(res);
    }

    pub(super) fn paint_brush_at(&mut self, route: Option<usize>, distance: f32, lateral: f32) {
        let Some(brush) = self.paint_brush.clone() else { return };
        let lap = self.samples().map_or(10_000.0, |t| t.0.length());
        let half = (brush.length * 0.5).max(5.0);
        let from = (distance - half).max(0.0);
        let to = (distance + half).min(lap);
        if to <= from + 1.0 {
            return;
        }
        let (left, right) = if brush.full_width {
            (-1.0, 1.0)
        } else {
            let c = lateral.clamp(-0.6, 0.6);
            ((c - 0.4).max(-1.0), (c + 0.4).min(1.0))
        };
        let paint = Paint {
            from,
            to,
            left,
            right,
            texture: self.texture_ref_of(&brush.texture),
            tile: None,
            adjust: None,
            hidden: false,
        };
        let res = self.doc.add_paint(vec![(route, paint)]);
        self.edited(res);
        self.forget_textures();
        self.status = format!("Painted {from:.0} – {to:.0}");
    }

    pub(super) fn eyedropper_pick_object(&mut self, id: ObjectId) {
        self.eyedropper = false;
        if let Some((asset, _, yaw, scale, _)) = object_asset(&self.doc.layout, id) {
            self.stamp = Some(StampBrush {
                asset: asset.clone(),
                yaw,
                scale,
                align_road: self.stamp_align_default,
                randomize: self.stamp_rand_default,
                seed: 0x5EED_F301,
            });
            if let Some(lib) = &mut self.library {
                lib.select_model_preview(asset.clone());
            }
            self.status = format!("Eyedropper equipped {} (yaw {yaw:.0}°, scale {scale:.2}×)", asset.label());
        }
    }

    pub(super) fn eyedropper_pick_road(&mut self, route: Option<usize>, distance: f32, lateral: f32) {
        self.eyedropper = false;
        let sampled = if let Some(super::sections::Piece::Paint(r, idx)) = self.piece_at(route, distance, lateral) {
            match r {
                None => self.doc.layout.paint.get(idx).map(|p| p.texture.clone()),
                Some(k) => self.doc.layout.branches.get(k).and_then(|b| b.paint.get(idx)).map(|p| p.texture.clone()),
            }
        } else {
            self.doc.layout.road_texture.clone()
        };
        if let Some(tex_ref) = sampled {
            let drag = self.texture_drag_of(&tex_ref);
            if let Some(lib) = &mut self.library {
                lib.select_texture_preview(drag.clone(), None);
            }
            self.paint_brush = Some(PaintBrush::new(drag, self.paint_full_width_default));
            self.status = format!("Eyedropper sampled {} → Paint Brush armed", super::sections::texture_name(&tex_ref));
        } else {
            self.status = "No custom texture at that spot (plain default road)".into();
        }
    }

    pub(super) fn flip_selected_mesh_uv(&mut self) -> Result<(), String> {
        let Some((design, part)) = self.designer.mesh else {
            return Err("Pick a design mesh in the left panel first".into());
        };
        let res = self.doc.edit_design_part(design, part, |p| {
            if let Some(reps) = p.repeats_across() {
                p.set_repeats_across(-reps);
            }
        });
        self.forget_textures();
        self.status = "Flipped texture UV across selected mesh".into();
        res
    }

    pub(super) fn reset_selected_texture_adjust(&mut self) -> Result<(), String> {
        if let Some((design, part)) = self.designer.mesh {
            let res = self.doc.edit_design_part(design, part, |p| p.set_adjustment(0, Adjust::default()));
            self.forget_textures();
            self.status = "Reset texture adjustments on selected mesh".into();
            return res;
        }
        Err("Pick a design mesh first to reset its adjustments".into())
    }

    pub(super) fn open_array_dialog(&mut self) {
        let asset = self
            .stamp
            .as_ref()
            .map(|s| s.asset.clone())
            .or_else(|| self.objects.first().and_then(|&id| object_asset(&self.doc.layout, id).map(|o| o.0)));
        let Some(asset) = asset else {
            self.status = "Select an object or equip a Stamp Brush first to Array Along Road".into();
            return;
        };
        let scale = self.stamp.as_ref().map_or(1.0, |s| s.scale);
        self.array_dialog = Some(ArrayRoadDialog {
            asset,
            spacing: 160.0,
            edge_offset: 18.0,
            both_sides: true,
            align_road: true,
            scale,
            yaw_offset: 0.0,
        });
    }

    /// Array Along Road dialog (`Shift+R` in Decorate mode).
    pub(super) fn array_dialog_window(&mut self, ctx: &egui::Context) {
        let Some(mut dlg) = self.array_dialog.clone() else { return };
        let mut open = true;
        let mut cancel = false;
        let mut apply = false;
        let stretch = self.timeline.range;
        egui::Window::new("Array Along Road")
            .open(&mut open)
            .resizable(false)
            .default_width(320.0)
            .show(ctx, |ui| {
                ui.strong(format!("Model: {}", dlg.asset.label()));
                let span_text = match stretch {
                    Some((from, to)) => format!("Marked stretch: {from:.0} – {to:.0} u"),
                    None => "Whole lap (mark a stretch with Shift+click to limit)".into(),
                };
                ui.weak(span_text);
                ui.add_space(4.0);
                egui::Grid::new("array_road_grid").num_columns(2).spacing([8.0, 6.0]).show(ui, |ui| {
                    ui.label("Spacing");
                    ui.add(egui::DragValue::new(&mut dlg.spacing).range(15.0..=2000.0).speed(5.0).suffix(" u"));
                    ui.end_row();
                    ui.label("Edge offset");
                    ui.add(egui::DragValue::new(&mut dlg.edge_offset).range(-100.0..=300.0).speed(1.0).suffix(" u"))
                        .on_hover_text("Distance outside the road edge (0 = right on the guardrail)");
                    ui.end_row();
                    ui.label("Scale");
                    ui.add(egui::DragValue::new(&mut dlg.scale).range(0.05..=20.0).speed(0.05));
                    ui.end_row();
                    ui.label("Yaw offset");
                    ui.add(egui::DragValue::new(&mut dlg.yaw_offset).range(-180.0..=180.0).speed(1.0).suffix("°"));
                    ui.end_row();
                });
                ui.checkbox(&mut dlg.both_sides, "Place on both sides of the road");
                ui.checkbox(&mut dlg.align_road, "Align yaw to road heading");
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui.button(egui::RichText::new("Place Array").strong()).clicked() {
                        apply = true;
                    }
                    if ui.button("Cancel").clicked() {
                        cancel = true;
                    }
                });
            });
        if apply {
            let res = self.apply_array_along_road(&dlg);
            self.edited(res);
            self.array_dialog = None;
        } else if open && !cancel {
            self.array_dialog = Some(dlg);
        } else {
            self.array_dialog = None;
        }
    }

    fn apply_array_along_road(&mut self, dlg: &ArrayRoadDialog) -> Result<(), String> {
        let Some(track) = self.samples() else {
            return Err("No generated road to array along".into());
        };
        let lap = track.0.length();
        let (from, to) = self.timeline.range.unwrap_or((0.0, lap));
        let spacing = dlg.spacing.max(15.0);
        let mut placements: Vec<([f32; 3], f32)> = Vec::new();
        let mut d = from;
        while d < to - 1.0 && placements.len() < 400 {
            if let Some(sec) = track.0.cross_section(d) {
                let fwd = sec.forward;
                let base_yaw = if dlg.align_road {
                    fwd[0].atan2(fwd[2]).to_degrees()
                } else {
                    0.0
                };
                let right = sec.right;
                let dist = sec.half_width + dlg.edge_offset;
                let pos_r = [
                    sec.centre[0] + right[0] * dist,
                    sec.centre[1] + right[1] * dist,
                    sec.centre[2] + right[2] * dist,
                ];
                placements.push((pos_r, base_yaw + dlg.yaw_offset));
                if dlg.both_sides {
                    let pos_l = [
                        sec.centre[0] - right[0] * dist,
                        sec.centre[1] - right[1] * dist,
                        sec.centre[2] - right[2] * dist,
                    ];
                    placements.push((pos_l, base_yaw + 180.0 + dlg.yaw_offset));
                }
            }
            d += spacing;
        }
        if placements.is_empty() {
            return Err("No valid road samples in that range".into());
        }
        self.doc.begin_gesture();
        let count = placements.len();
        for (pos, yaw) in placements {
            self.add_model_instance(&dlg.asset, pos, yaw, dlg.scale)?;
        }
        self.doc.end_gesture();
        self.status = format!("Placed {count} × {} along road", dlg.asset.label());
        Ok(())
    }

    /// Sleek bottom-center HUD pill whenever Stamp Brush, Paint Brush, or Eyedropper is active.
    pub(super) fn draw_active_brush_hud(&self, ctx: &egui::Context, rect: egui::Rect) {
        let text = if self.eyedropper {
            if self.mode == super::commands::Mode::Texture {
                Some("💧 EYEDROPPER · Click road or painted area to sample texture · Esc to cancel".to_string())
            } else {
                Some("💧 EYEDROPPER · Click any placed object to equip as Stamp · Esc to cancel".to_string())
            }
        } else if let Some(stamp) = &self.stamp {
            Some(format!(
                "✏ STAMP: {} · Yaw {:.0}° ([ ]) · Scale {:.2}× (- =) · Align: {} (A) · Rand: {} (R) · Esc exit",
                stamp.asset.label(),
                stamp.yaw,
                stamp.scale,
                if stamp.align_road { "ON" } else { "OFF" },
                if stamp.randomize { "ON" } else { "OFF" },
            ))
        } else if let Some(brush) = &self.paint_brush {
            let name = match &brush.texture {
                TextureDrag::Png(p) => p.file_name().map_or_else(|| p.display().to_string(), |n| n.to_string_lossy().into_owned()),
                TextureDrag::Retail { stage, texture } => format!("{} #{texture}", crate::asset_browser::stage_label(*stage)),
            };
            Some(format!(
                "✏ PAINT: {name} · {} (A) · Length {:.0}u ([ ]) · Click road in 3D · Esc exit",
                if brush.full_width { "Full width" } else { "Half strip" },
                brush.length,
            ))
        } else {
            None
        };
        let Some(text) = text else { return };
        egui::Area::new(egui::Id::new("gx_active_brush_hud"))
            .order(egui::Order::Foreground)
            .fixed_pos(egui::pos2(rect.center().x, rect.max.y - 34.0))
            .pivot(egui::Align2::CENTER_BOTTOM)
            .interactable(false)
            .show(ctx, |ui| {
                egui::Frame::new()
                    .fill(egui::Color32::from_rgba_unmultiplied(18, 28, 42, 232))
                    .stroke(egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(80, 175, 245)))
                    .corner_radius(6.0)
                    .inner_margin(egui::Margin::symmetric(12, 6))
                    .show(ui, |ui| {
                        ui.label(egui::RichText::new(text).strong().color(egui::Color32::from_rgb(225, 242, 255)));
                    });
            });
    }
}
