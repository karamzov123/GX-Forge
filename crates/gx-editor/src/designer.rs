//! Texture mode's side panel: the track's designs — how its roads are
//! drawn — and where each is used
//! (working notes "2026-10-08-texture-mode-design").

use super::{TrackTab, group};
use crate::camera::Camera;
use crate::scene::Line;
use crate::tex_view::{Batch, TexView};
use eframe::egui;
use gx_track::layout::{Adjust, Design, DesignPart, DesignUse, Layout, MaterialRef, SectionPoint, TextureRef};
use std::collections::HashMap;

/// The preview's piece of road: this long, a cross-section every so far.
const PIECE: f32 = 240.0;
const ROW: f32 = 20.0;

/// One retail stage's models and textures, read for the preview.
pub(super) struct StageArt {
    pub gma: Vec<u8>,
    pub tpl: gx_formats::stage_tpl::File,
}

/// A design's meshes as textured triangles on a straight, level piece of
/// road `width` wide, centred on the origin and running toward −z. Each
/// mesh is drawn with its material's first texture (`texture(i)`: the
/// pixels for the design's mesh `i`, or `None` to leave it out). `apart` (0 to 1) pulls the
/// meshes away from one another: sideways from the middle and upward in
/// order of height, so each is seen on its own.
pub(super) fn preview_batches(design: &Design, width: f32, apart: f32, lit: Option<usize>, mut texture: impl FnMut(usize) -> Option<gx_formats::texture::RgbaImage>) -> Vec<Batch> {
    let rows = (PIECE / ROW) as usize;
    let mut batches = Vec::new();
    for (place, shift, _) in mesh_places(design, width, apart) {
        let part = &design.parts[place];
        let Some(image) = texture(place) else { continue };
        // With a mesh picked, the others are dimmed.
        let dim = if lit.is_some_and(|lit| lit != place) { 0.4 } else { 1.0 };
        // The 11-float form has a colour before its texture coordinates.
        let uv_at = usize::from(part.along.len() == 5);
        if part.along.len() < uv_at + 2 {
            continue;
        }
        let vertex = |point: &gx_track::layout::SectionPoint, row: usize| -> [f32; 6] {
            let along = row as f32 * ROW;
            let n = point.normal;
            let length = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt().max(1e-6);
            // Lit from above and a little to the side, never black.
            let shade = 0.5 + 0.5 * ((n[0] * 0.3 + n[1] * 0.95) / length).abs();
            [
                // (`across` counts toward the driver's left; the piece runs toward −z.)
                -point.across * width - shift[0],
                point.above + shift[1],
                PIECE / 2.0 - along,
                point.tail[uv_at] + part.along[uv_at] * along,
                point.tail[uv_at + 1] + part.along[uv_at + 1] * along,
                shade * dim,
            ]
        };
        let mut vertices = Vec::new();
        for pair in part.points.windows(2) {
            for row in 0..rows {
                let quad = [vertex(&pair[0], row), vertex(&pair[1], row), vertex(&pair[0], row + 1), vertex(&pair[1], row + 1)];
                for i in [0, 1, 2, 1, 3, 2] {
                    vertices.extend_from_slice(&quad[i]);
                }
            }
        }
        let blend = if part.barrier || crate::tex_view::has_partial_alpha(&image.rgba) {
            crate::tex_view::BlendMode::AlphaBlend
        } else {
            crate::tex_view::BlendMode::Opaque
        };
        batches.push(Batch { rgba: image.rgba, width: image.width, height: image.height, vertices, blend });
    }
    batches
}

/// The shown meshes of `design` in the preview: each one's index, how far
/// it is pulled away (sideways, upward) when the meshes are `apart`, and
/// its middle on the preview's piece of road.
pub(super) fn mesh_places(design: &Design, width: f32, apart: f32) -> Vec<(usize, [f32; 2], [f32; 3])> {
    let places: Vec<usize> = (0..design.parts.len()).filter(|&i| !design.parts[i].hidden && design.parts[i].points.len() >= 2).collect();
    let mean = |i: usize, f: fn(&SectionPoint) -> f32| design.parts[i].points.iter().map(f).sum::<f32>() / design.parts[i].points.len() as f32;
    // Lowest first: the rank a mesh is lifted by when pulled apart.
    let mut order = places.clone();
    order.sort_by(|&a, &b| mean(a, |p| p.above).total_cmp(&mean(b, |p| p.above)));
    places
        .iter()
        .map(|&i| {
            let rank = order.iter().position(|&o| o == i).unwrap_or(0) as f32;
            let shift = [apart * mean(i, |p| p.across) * width * 0.6, apart * 9.0 * rank];
            (i, shift, [-mean(i, |p| p.across) * width - shift[0], mean(i, |p| p.above) + shift[1], 0.0])
        })
        .collect()
}

/// What the designer panel remembers between frames.
pub(super) struct Designer {
    /// The design shown (index into the layout's).
    pub selected: Option<usize>,
    /// The mesh picked to edit: (design, mesh).
    pub mesh: Option<(usize, usize)>,
    /// Where the preview was drawn this frame (a texture dropped there
    /// goes on the picked mesh).
    pub preview_rect: Option<egui::Rect>,
    /// "New from a course's road": the course and the spot of its lap.
    pub stage: u8,
    pub at: f32,
    /// The live preview: its view, how far the meshes are pulled apart
    /// (0 to 1), and the retail art read for it (`None`: unreadable).
    view: TexView,
    camera: Camera,
    pub apart: f32,
    art: HashMap<u8, Option<StageArt>>,
    /// The chosen course's road is what the preview shows (it is looked at
    /// before it is added), at this settled course and spot.
    pub looking: bool,
    look: (u8, f32),
    /// The spot of road the preview last followed (see `spot_key`).
    spot: (Option<usize>, u32),
    /// Retail road designs captured for the preview, by course and spot.
    captures: HashMap<(u8, u32), Result<Design, String>>,
    /// The road drawn with its textures in the main 3D view, and the
    /// pixels read for the meshes so far (by material and own texture).
    road_view: TexView,
    pub(super) images: HashMap<String, Option<gx_formats::texture::RgbaImage>>,
    /// Whose adjustment slider is held (its changes are one undo step).
    adjusting: Option<&'static str>,
    /// The textured section of road picked (a painted area, a design's
    /// stretch or a retail look): see `sections.rs`.
    pub piece: Option<super::sections::Piece>,
}

/// How far the textured road is drawn above the road's own surface in the
/// main view, and how far apart its cross-sections are.
const ROAD_LIFT: f32 = 0.12;
const ROAD_ROW: f32 = 16.0;

/// `part` swept over `rows` (how far along the design each is, and the
/// road's cross-section there) as textured triangles, `lift` above the road.
pub(super) fn swept(part: &DesignPart, rows: &[(f32, gx_track::generate::CrossSection)], lift: f32, out: &mut Vec<f32>) {
    let uv_at = usize::from(part.along.len() == 5);
    if part.along.len() < uv_at + 2 || part.points.iter().any(|p| p.tail.len() < uv_at + 2) {
        return;
    }
    for pair in part.points.windows(2) {
        let line: Vec<[[f32; 6]; 2]> = rows
            .iter()
            .map(|(along, section)| {
                [0, 1].map(|k| {
                    let v = gx_project::designs::section_vertex(part, *along, section, &pair[k]);
                    let shade = 0.5 + 0.5 * (v[3] * 0.3 + v[4] * 0.95).abs().min(1.0);
                    [v[0] + lift * section.up[0], v[1] + lift * section.up[1], v[2] + lift * section.up[2], v[6 + uv_at], v[7 + uv_at], shade]
                })
            })
            .collect();
        for two in line.windows(2) {
            let quad = [two[0][0], two[0][1], two[1][0], two[1][1]];
            for i in [0, 1, 2, 1, 3, 2] {
                out.extend_from_slice(&quad[i]);
            }
        }
    }
}

/// The plain road of `layout` as a design, for the preview: the generated
/// road's surface and its two energy barriers, with the textures the game
/// draws them with (the template's own, or the track's road and barrier
/// textures at their tiling).
pub(super) fn plain_design(layout: &Layout) -> Design {
    use gx_track::generate::{BARRIER_BANDS, BARRIER_U_UNITS, U_UNITS, V_UNITS};
    let width = layout.width.max(1.0);
    let [across, along] = match layout.road_texture {
        Some(_) => layout.road_texture_tile.unwrap_or([width; 2]),
        None => [U_UNITS, V_UNITS],
    };
    let point = |across: f32, above: f32, normal: [f32; 3], tail: [f32; 2]| SectionPoint { across, above, normal, tail: tail.to_vec() };
    let own = |texture: &Option<TextureRef>| texture.iter().map(|t| Some(t.clone())).collect::<Vec<_>>();
    let mut parts = vec![DesignPart {
        name: "Driving surface".into(),
        material: MaterialRef { stage: 1, model: "C01_ROAD01".into(), submesh: 1 },
        points: vec![point(0.5, 0.0, [0.0, 1.0, 0.0], [width / across, 0.0]), point(-0.5, 0.0, [0.0, 1.0, 0.0], [0.0, 0.0])],
        along: vec![0.0, -1.0 / along],
        textures: own(&layout.road_texture),
        adjust: Vec::new(),
        barrier: false,
        hidden: false,
    }];
    let tile = match layout.barrier_texture {
        Some(_) => layout.barrier_texture_tile.unwrap_or(gx_track::layout::DEFAULT_BARRIER_TILE),
        None => BARRIER_U_UNITS,
    };
    for (side, name) in [(0.5, "Left barrier"), (-0.5, "Right barrier")] {
        for (band, (bottom, top, v_bottom, v_top)) in BARRIER_BANDS.into_iter().enumerate() {
            let inward = [if side > 0.0 { 1.0 } else { -1.0 }, 0.0, 0.0];
            parts.push(DesignPart {
                name: format!("{name}, {} band", if band == 0 { "lower" } else { "upper" }),
                material: MaterialRef { stage: 1, model: "C01_GUARDRAIL01".into(), submesh: 0 },
                points: vec![point(side, bottom, inward, [0.0, v_bottom]), point(side, top, inward, [0.0, v_top])],
                along: vec![-1.0 / tile, 0.0],
                textures: own(&layout.barrier_texture),
                adjust: Vec::new(),
                barrier: true,
                hidden: false,
            });
        }
    }
    Design { name: "the plain road".into(), parts }
}

/// The rows of a colour adjustment (hue, saturation, brightness, contrast,
/// tint, invert). Returns whether a slider is held or the colour picker is
/// open: its changes are then one undo step.
pub(super) fn adjust_rows(ui: &mut egui::Ui, id: impl std::hash::Hash, now: &mut Adjust) -> bool {
    let mut held = false;
    super::fields(ui, id, |ui| {
        ui.label("Hue").on_hover_text("Turn every colour round the colour wheel");
        held |= ui.add(egui::Slider::new(&mut now.hue, -180.0..=180.0).suffix("°").fixed_decimals(0)).dragged();
        ui.end_row();
        ui.label("Saturation").on_hover_text("0 is grey, 1 is as it is, 2 is twice as strong");
        held |= ui.add(egui::Slider::new(&mut now.saturation, 0.0..=2.0).fixed_decimals(2)).dragged();
        ui.end_row();
        ui.label("Brightness").on_hover_text("Below 0 darkens, above 0 lightens");
        held |= ui.add(egui::Slider::new(&mut now.brightness, -1.0..=1.0).fixed_decimals(2)).dragged();
        ui.end_row();
        ui.label("Contrast").on_hover_text("0 is flat grey, 1 is as it is");
        held |= ui.add(egui::Slider::new(&mut now.contrast, 0.0..=2.0).fixed_decimals(2)).dragged();
        ui.end_row();
        ui.label("Tint").on_hover_text("A colour multiplied into the texture (white: none)");
        let picker = ui.auto_id_with("popup");
        ui.color_edit_button_srgb(&mut now.tint);
        held |= egui::Popup::is_id_open(ui.ctx(), picker);
        ui.end_row();
        ui.label("Invert").on_hover_text("Every colour turned into its opposite, before the rest");
        ui.checkbox(&mut now.invert, "");
        ui.end_row();
    });
    held
}

/// The colour design `index` is marked with in the 3D view and the list.
pub(super) fn design_colour(index: usize) -> [u8; 3] {
    const COLOURS: [[u8; 3]; 8] = [[190, 130, 255], [90, 210, 255], [255, 190, 70], [120, 230, 140], [255, 120, 160], [240, 240, 110], [130, 160, 255], [255, 150, 90]];
    COLOURS[index % COLOURS.len()]
}

/// A mesh's name as shown: what it is, when its stored name is the old
/// model-and-number form.
fn mesh_label(part: &gx_track::layout::DesignPart) -> String {
    if part.name.contains(" · ") || part.name.trim().is_empty() { part.describe() } else { part.name.clone() }
}

impl Default for Designer {
    fn default() -> Self {
        let camera = Camera::looking([105.0, 55.0, 185.0], [0.0, 4.0, 0.0], 0.7);
        Self { selected: None, mesh: None, preview_rect: None, stage: 1, at: 200.0, view: TexView::default(), camera, apart: 0.0, art: HashMap::new(), looking: false, look: (1, 200.0), spot: (None, u32::MAX), captures: HashMap::new(), road_view: TexView::over_scene(), images: HashMap::new(), adjusting: None, piece: None }
    }
}

impl TrackTab {
    /// A name no design has yet, starting from `base`.
    fn free_design_name(&self, base: &str) -> String {
        let taken = |name: &str| self.doc.layout.designs.iter().any(|d| d.name == name);
        if !taken(base) {
            return base.to_string();
        }
        (2..).map(|n| format!("{base} {n}")).find(|name| !taken(name)).unwrap_or_else(|| base.to_string())
    }

    /// Capture the road design of the chosen course at the chosen spot and
    /// add it to the track's designs, selected.
    pub(super) fn capture_design(&mut self) -> Result<(), String> {
        let (stage, at) = (self.designer.stage, self.designer.at);
        let course = gx_track::courses::course_name(stage).map_or_else(|| format!("stage {stage}"), |(_, course)| course.to_string());
        let name = self.free_design_name(&course);
        let (design, notes) = gx_project::designs::capture(&self.retail_iso, stage, at, &name).map_err(|e| e.to_string())?;
        let parts = design.parts.len();
        self.doc.add_design(design)?;
        self.designer.selected = Some(self.doc.layout.designs.len() - 1);
        self.designer.looking = false;
        self.status = format!("design {name:?}: {parts} meshes of {course}'s road{}", if notes.is_empty() { String::new() } else { format!(" · {}", notes.join("; ")) });
        Ok(())
    }

    /// Use the selected design on the marked stretch of the lap road, or
    /// (`whole`) on the whole lap.
    pub(super) fn use_design(&mut self, whole: bool) -> Result<(), String> {
        let design = self.designer.selected.and_then(|i| self.doc.layout.designs.get(i)).ok_or("Select a design first")?.name.clone();
        let lap = self.lap_length();
        let (from, to) = match self.timeline.range.filter(|_| !whole && self.timeline.route.is_none()) {
            Some(range) => range,
            None if whole => (0.0, lap),
            None => return Err("Mark a stretch of the road first (click the road, then Shift+click further on)".into()),
        };
        self.doc.add_design_use(DesignUse { design, from, to, adjust: None, hidden: false })
    }

    /// A retail stage's models and textures, from the source ISO (each
    /// stage is read once).
    pub(super) fn stage_art(&mut self, stage: u8) -> Option<&StageArt> {
        let iso = self.retail_iso.clone();
        let art = self.designer.art.entry(stage).or_insert_with(|| {
            let disc = gx_formats::disc::Disc::open(&iso).ok()?;
            let read = |ext: &str| gx_formats::lz::decompress(&disc.read_raw(format!("stage/st{stage:02}.{ext}.lz").as_bytes()).ok()?).ok();
            Some(StageArt { gma: read("gma")?, tpl: gx_formats::stage_tpl::File::parse(&read("tpl")?).ok()? })
        });
        art.as_ref()
    }

    /// The pixels of a texture named by the layout: a PNG of the track
    /// folder or a retail stage's texture.
    fn ref_texture(&mut self, texture: &TextureRef) -> Option<gx_formats::texture::RgbaImage> {
        match texture {
            TextureRef::Png(path) => {
                gx_formats::texture::decode_png(&gx_project::read_own(self.workspace.root(), path, gx_project::MAX_PNG_BYTES, "texture").ok()?).ok()
            }
            TextureRef::Retail { stage, texture } => gx_formats::stage_tpl::decode_rgba(&self.stage_art(*stage)?.tpl, usize::from(*texture)),
        }
    }

    /// The pixels `part`'s first layer is drawn with: its own texture when
    /// it has one, else the first texture of its material.
    pub(super) fn part_texture(&mut self, part: &DesignPart) -> Option<gx_formats::texture::RgbaImage> {
        let key = format!("{:?} {:?}", part.material, part.textures.first());
        if let Some(image) = self.designer.images.get(&key) {
            return image.clone();
        }
        let image = self.read_part_texture(part);
        self.designer.images.insert(key, image.clone());
        image
    }

    /// [`Self::part_texture`] as the mesh is drawn: with the first layer's
    /// adjustment (hue, saturation, …) applied.
    pub(super) fn drawn_texture(&mut self, part: &DesignPart) -> Option<gx_formats::texture::RgbaImage> {
        let mut image = self.part_texture(part)?;
        if let Some(adjust) = part.adjustment(0) {
            adjust.apply(&mut image.rgba);
        }
        Some(image)
    }

    fn read_part_texture(&mut self, part: &DesignPart) -> Option<gx_formats::texture::RgbaImage> {
        if let Some(Some(texture)) = part.textures.first() {
            return self.ref_texture(&texture.clone());
        }
        let art = self.stage_art(part.material.stage)?;
        let (_, start, end) = gx_formats::gma::named_models(&art.gma).ok()?.into_iter().find(|m| m.0 == part.material.model)?;
        let material = gx_formats::gcmf::SourceMaterial::from_model(&art.gma[start..end], part.material.submesh).ok()?;
        gx_formats::stage_tpl::decode_rgba(&art.tpl, usize::from(*material.textures().first()?))
    }

    /// The live preview of `design`: a piece of road with its meshes and
    /// their textures. Drag turns it, the wheel zooms; the slider pulls the
    /// meshes apart.
    /// `lit` is the mesh picked (the others are dimmed); a click on a mesh
    /// returns it.
    fn design_preview(&mut self, ui: &mut egui::Ui, design: &Design, lit: Option<usize>) -> Option<usize> {
        use std::hash::{Hash, Hasher};
        let width = self.doc.layout.width;
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        (serde_json::to_string(design).unwrap_or_default(), width.to_bits(), self.designer.apart.to_bits(), lit).hash(&mut hasher);
        let key = hasher.finish();
        if !self.designer.view.has(key) {
            let apart = self.designer.apart;
            let batches = preview_batches(design, width, apart, lit, |i| self.drawn_texture(&design.parts[i]));
            self.designer.view.set(key, batches);
        }
        let (rect, response) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 190.0), egui::Sense::click_and_drag());
        self.designer.preview_rect = Some(rect);
        // A click picks the mesh whose middle line passes nearest.
        let mut picked = None;
        if let Some(pos) = response.interact_pointer_pos().filter(|_| response.clicked()) {
            let (size, at) = ([rect.width(), rect.height()], [pos.x - rect.left(), pos.y - rect.top()]);
            let mut best = 40.0f32;
            for (i, _, middle) in mesh_places(design, width, self.designer.apart) {
                for step in 0..=12 {
                    let z = PIECE / 2.0 - PIECE * step as f32 / 12.0;
                    if let Some((pixel, _)) = self.designer.camera.project([middle[0], middle[1], z], size) {
                        let far = (pixel[0] - at[0]).hypot(pixel[1] - at[1]);
                        if far < best {
                            (best, picked) = (far, Some(i));
                        }
                    }
                }
            }
        }
        // Subtle studio backdrop gradient for the Texture Preview.
        let top_col = egui::Color32::from_rgb(20, 26, 38);
        let bot_col = egui::Color32::from_rgb(10, 12, 18);
        ui.painter().rect_filled(rect, 4.0, bot_col);
        ui.painter().rect_filled(
            egui::Rect::from_min_max(rect.min, egui::pos2(rect.max.x, rect.center().y)),
            4.0,
            top_col,
        );
        if self.designer.view.failed() {
            ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, "the preview needs OpenGL", egui::FontId::proportional(13.0), egui::Color32::GRAY);
        } else {
            let resolved = self.doc.layout.atmosphere.resolve(self.slot);
            let mut atmo_gl = crate::gl_view::AtmosphereGl::from_resolved(&resolved);
            atmo_gl.fog_enabled = false;
            ui.painter().add(self.designer.view.callback_with_atmosphere(rect, &self.designer.camera, Some(atmo_gl)));
        }
        if response.dragged() {
            let d = response.drag_delta();
            self.designer.camera.orbit(d.x, d.y);
        }
        if response.hovered() {
            let scroll = ui.input(|i| i.smooth_scroll_delta.y);
            if scroll != 0.0 {
                self.designer.camera.zoom((1.0 - scroll * 0.002).clamp(0.8, 1.25));
            }
        }
        response.on_hover_text("drag: turn · wheel: zoom · click a mesh: pick it");
        ui.horizontal(|ui| {
            ui.label("Pull the meshes apart");
            let resp = ui.add(egui::Slider::new(&mut self.designer.apart, 0.0..=1.0).show_value(false));
            // Draw a crisp thin white rail line so the slider track is always clearly visible on black.
            let y = resp.rect.center().y;
            ui.painter().line_segment(
                [egui::pos2(resp.rect.left() + 6.0, y), egui::pos2(resp.rect.right() - 6.0, y)],
                egui::Stroke::new(1.0_f32, egui::Color32::from_gray(220)),
            );
        });
        picked
    }

    /// The picked mesh's fields: where it lies, how big it is and how its
    /// textures repeat. Each change is one undo step.
    fn mesh_fields(&mut self, ui: &mut egui::Ui, design: usize, k: usize, part: &DesignPart) -> Option<Result<(), String>> {
        let mut result = None;
        let width = self.doc.layout.width;
        let (centre, wide) = part.span();
        let low = part.points.iter().fold(f32::MAX, |l, p| l.min(p.above));
        super::fields(ui, ("mesh_fields", design, k), |ui| {
            ui.label("Across").on_hover_text("Where its middle lies across the road, in units from the road's middle (toward the driver's left)");
            let mut at = centre * width;
            if crate::fields::resettable(ui, &mut at, |v| egui::DragValue::new(v).speed(0.25).range(-2.0 * width..=2.0 * width).suffix(" u")).changed() {
                result = Some(self.doc.edit_design_part(design, k, |p| p.place(at / width, wide)));
            }
            ui.end_row();
            if wide > 1e-6 {
                ui.label("Width").on_hover_text("How wide it is across the road");
                let mut units = wide * width;
                if crate::fields::resettable(ui, &mut units, |v| egui::DragValue::new(v).speed(0.25).range(0.1..=4.0 * width).suffix(" u")).changed() {
                    result = Some(self.doc.edit_design_part(design, k, |p| p.place(centre, units / width)));
                }
                ui.end_row();
            }
            ui.label("Height").on_hover_text("How far its lowest edge lies above the road (below it when negative)");
            let mut height = low;
            if crate::fields::resettable(ui, &mut height, |v| egui::DragValue::new(v).speed(0.1).range(-200.0..=200.0).suffix(" u")).changed() {
                result = Some(self.doc.edit_design_part(design, k, |p| p.raise(height - low)));
            }
            ui.end_row();
            ui.label("Texture").on_hover_text("With this mesh picked, drag a texture from the Textures module onto the 3D view (or onto the preview): it replaces the first layer's texture");
            ui.horizontal(|ui| match part.textures.first().and_then(Option::as_ref) {
                Some(texture) => {
                    ui.label(match texture {
                        TextureRef::Png(path) => path.clone(),
                        TextureRef::Retail { stage, texture } => format!("{} #{texture}", crate::asset_browser::stage_label(*stage)),
                    });
                    if ui.small_button("Clear").on_hover_text("Back to its material's own texture").clicked() {
                        result = Some(self.doc.edit_design_part(design, k, |p| p.textures.clear()));
                    }
                }
                None => {
                    ui.weak("its material's own · drag one here");
                }
            });
            ui.end_row();
            if let Some(tile) = part.tile_along() {
                ui.label("Texture along").on_hover_text("The length of road one repeat of its texture covers");
                let mut units = tile;
                if crate::fields::resettable(ui, &mut units, |v| egui::DragValue::new(v).speed(0.5).range(0.5..=100_000.0).suffix(" u")).changed() {
                    result = Some(self.doc.edit_design_part(design, k, |p| p.set_tile_along(units)));
                }
                ui.end_row();
            }
            if let Some(repeats) = part.repeats_across() {
                ui.label("Texture across").on_hover_text("How many times its texture repeats from one side of the mesh to the other");
                let mut times = repeats;
                if crate::fields::resettable(ui, &mut times, |v| egui::DragValue::new(v).speed(0.02).range(0.01..=1000.0).suffix(" ×")).changed() {
                    result = Some(self.doc.edit_design_part(design, k, |p| p.set_repeats_across(times)));
                }
                ui.end_row();
            }
        });
        if let Some(change) = self.adjust_fields(ui, design, k, part) {
            result = Some(change);
        }
        result
    }

    /// The picked mesh's texture adjustments: its texture recoloured
    /// without changing the texture itself (the build makes the adjusted
    /// one). The previews follow each change.
    fn adjust_fields(&mut self, ui: &mut egui::Ui, design: usize, k: usize, part: &DesignPart) -> Option<Result<(), String>> {
        let was = part.adjust.first().copied().flatten().unwrap_or_default();
        let mut now = was;
        ui.horizontal(|ui| {
            ui.strong("Adjust its texture").on_hover_text("Recolours this mesh's texture. The texture itself is not changed: the adjusted one is made when the track is built, so every value can be changed or reset later");
            if ui.add_enabled(!was.is_identity(), egui::Button::new("Reset").small()).on_hover_text("The texture as it is").clicked() {
                now = Adjust::default();
            }
        });
        let held = adjust_rows(ui, ("mesh_adjust", design, k), &mut now);
        self.adjusted("mesh", held, (now != was).then_some(move |doc: &mut crate::layout_doc::LayoutDoc| doc.edit_design_part(design, k, |p| p.set_adjustment(0, now))))
    }

    /// Carry out an adjustment's change: while a slider is held (or the
    /// colour picker is open) every change belongs to one undo step.
    pub(super) fn adjusted(&mut self, who: &'static str, held: bool, edit: Option<impl FnOnce(&mut crate::layout_doc::LayoutDoc) -> Result<(), String>>) -> Option<Result<(), String>> {
        let mut result = None;
        if let Some(edit) = edit {
            if held {
                self.doc.begin_gesture();
                self.designer.adjusting = Some(who);
            }
            result = Some(edit(&mut self.doc));
        }
        if !held && self.designer.adjusting == Some(who) {
            self.designer.adjusting = None;
            self.doc.end_gesture();
        }
        result
    }

    /// The road design of retail course `stage` at lap distance `at`, for
    /// the preview (captured once).
    fn captured(&mut self, stage: u8, at: f32) -> Result<Design, String> {
        let key = (stage, at.to_bits());
        if !self.designer.captures.contains_key(&key) {
            if self.designer.captures.len() >= 64 {
                self.designer.captures.clear();
            }
            let course = gx_track::courses::course_name(stage).map_or_else(|| format!("stage {stage}"), |(_, course)| course.to_string());
            let result = gx_project::designs::capture(&self.retail_iso, stage, at, &format!("{course} at {at:.0}")).map(|(design, _)| design).map_err(|e| e.to_string());
            self.designer.captures.insert(key, result);
        }
        self.designer.captures[&key].clone()
    }

    /// The pixels read for the previews are read again (a PNG may have
    /// changed on disk): done on entering Texture mode.
    pub(super) fn forget_textures(&mut self) {
        self.designer.images.clear();
    }

    /// The lap road as the game draws it, for the main 3D view: every
    /// stretch with the meshes and textures of what it is drawn with — a
    /// design, a retail look's road (as it is at the look's middle) or the
    /// plain road's surface. Tube stretches and gaps are left out.
    pub(super) fn road_batches(&mut self) -> Vec<Batch> {
        let layout = self.doc.layout.clone();
        let Some(track) = self.samples().filter(|_| !layout.open) else { return Vec::new() };
        let (sampler, samples) = (&track.0, &track.1);
        let lap = sampler.length();
        let mut cuts = vec![0.0, lap];
        cuts.extend(layout.design_uses.iter().filter(|u| !u.hidden).flat_map(|u| [u.from, u.to]));
        cuts.extend(layout.looks.iter().filter(|l| !l.hidden).flat_map(|l| [l.span().0, l.span().1]));
        cuts.iter_mut().for_each(|c| *c = c.clamp(0.0, lap));
        cuts.sort_by(f32::total_cmp);
        // Render the plain road surface AND its textured energy barriers so the 3D viewport
        // matches in-game barrier visuals.
        let plain = plain_design(&layout);
        let drawable = |d: f32| {
            let i = samples.partition_point(|s| s.distance < d).min(samples.len().saturating_sub(1));
            samples.get(i).is_some_and(|s| s.rim.len() <= 2) && !layout.gaps.iter().any(|g| (g.from..=g.to).contains(&d))
        };
        let mut batches: Vec<Batch> = Vec::new();
        let mut places: HashMap<String, Option<usize>> = HashMap::new();
        for cut in cuts.windows(2) {
            let (from, to) = (cut[0], cut[1]);
            if to - from < 1.0 {
                continue;
            }
            let middle = (from + to) / 2.0;
            let stretch = layout.design_uses.iter().find(|u| !u.hidden && (u.from..=u.to).contains(&middle));
            let used = stretch.and_then(|u| layout.designs.iter().find(|d| d.name == u.design));
            // (A stretch's own colours, on top of each mesh's.)
            let recolour = stretch.filter(|_| used.is_some()).and_then(|u| Adjust::some(u.adjust.as_ref()).copied());
            let look = layout.looks.iter().find(|l| !l.hidden && (l.span().0..=l.span().1).contains(&middle));
            let (design, absolute) = match (used, look) {
                (Some(design), _) => (design.clone(), false),
                (None, Some(look)) => {
                    let source = (((look.source_from + look.source_to) / 2.0) / 25.0).round() * 25.0;
                    match self.captured(look.stage, source) {
                        Ok(design) => (design, false),
                        Err(_) => continue,
                    }
                }
                (None, None) => (plain.clone(), true),
            };
            // Runs of cross-sections the road is drawn over.
            let count = ((to - from) / ROAD_ROW).ceil().max(1.0) as usize;
            let mut runs: Vec<Vec<(f32, gx_track::generate::CrossSection)>> = vec![Vec::new()];
            for r in 0..=count {
                let d = from + (to - from) * r as f32 / count as f32;
                match sampler.cross_section(d).filter(|_| drawable(d)) {
                    Some(section) => runs.last_mut().expect("one run").push((if absolute { d } else { d - from }, section)),
                    None => runs.push(Vec::new()),
                }
            }
            for part in design.parts.iter().filter(|p| !p.hidden) {
                let key = format!("{:?} {:?} {:?} {recolour:?}", part.material, part.textures.first(), part.adjustment(0));
                let place = match places.get(&key) {
                    Some(place) => *place,
                    None => {
                        let place = self.drawn_texture(part).map(|mut image| {
                            if let Some(recolour) = &recolour {
                                recolour.apply(&mut image.rgba);
                            }
                            let blend = if part.barrier || crate::tex_view::has_partial_alpha(&image.rgba) {
                                crate::tex_view::BlendMode::AlphaBlend
                            } else {
                                crate::tex_view::BlendMode::Opaque
                            };
                            batches.push(Batch { rgba: image.rgba, width: image.width, height: image.height, vertices: Vec::new(), blend });
                            batches.len() - 1
                        });
                        places.insert(key, place);
                        place
                    }
                };
                let Some(place) = place else { continue };
                for run in runs.iter().filter(|run| run.len() >= 2) {
                    swept(part, run, ROAD_LIFT, &mut batches[place].vertices);
                }
            }
        }
        // The lap road's painted areas over it, each with its texture and its colours.
        for paint in layout.paint.iter().filter(|p| !p.hidden) {
            let key = format!("paint {:?}", paint.texture);
            let image = match self.designer.images.get(&key) {
                Some(image) => image.clone(),
                None => {
                    let image = self.ref_texture(&paint.texture);
                    self.designer.images.insert(key, image.clone());
                    image
                }
            };
            let Some(mut image) = image else { continue };
            if let Some(adjust) = Adjust::some(paint.adjust.as_ref()) {
                adjust.apply(&mut image.rgba);
            }
            let mut vertices = Vec::new();
            for strip in gx_track::generate::GeneratedTrack::paint_strips_on(sampler, paint, 2.5 * ROAD_LIFT) {
                for three in strip.windows(3).filter(|three| three.iter().all(|v| v.len() >= 8)) {
                    for v in three {
                        vertices.extend_from_slice(&[v[0], v[1], v[2], v[6], v[7], 1.0]);
                    }
                }
            }
            let blend = if crate::tex_view::has_partial_alpha(&image.rgba) {
                crate::tex_view::BlendMode::AlphaBlend
            } else {
                crate::tex_view::BlendMode::Opaque
            };
            batches.push(Batch { rgba: image.rgba, width: image.width, height: image.height, vertices, blend });
        }
        batches.retain(|batch| !batch.vertices.is_empty());
        batches
    }

    /// Texture mode's main view: the road drawn with its textures over the
    /// scene (`rect` and the camera are the 3D view's).
    pub(super) fn textured_road(&mut self, painter: &egui::Painter, rect: egui::Rect) {
        let key = self.doc.revision().wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ self.preview.scenes.wrapping_mul(0xC2B2_AE3D_27D4_EB4F) ^ self.designer.images.len() as u64;
        if !self.designer.road_view.has(key) {
            let batches = self.road_batches();
            // (Reading textures grew the cache: the key that holds from now on.)
            let key = self.doc.revision().wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ self.preview.scenes.wrapping_mul(0xC2B2_AE3D_27D4_EB4F) ^ self.designer.images.len() as u64;
            self.designer.road_view.set(key, batches);
        }
        if !self.designer.road_view.failed() {
            let atmo_gl = self.view3d.show_skybox.then(|| {
                let resolved = self.doc.layout.atmosphere.resolve(self.slot);
                crate::gl_view::AtmosphereGl::from_resolved(&resolved).with_game_lighting(self.view3d.game_lighting)
            });
            painter.add(self.designer.road_view.callback_with_atmosphere(rect, &self.camera, atmo_gl));
        }
    }

    /// The lap distance the designer is about: the marked stretch's start,
    /// else the cursor, else the start of the lap.
    fn spot(&self) -> f32 {
        self.timeline.range.map(|(from, _)| from + 0.5).or(self.timeline.cursor).unwrap_or(0.0)
    }

    /// What tells one selected spot of road from another.
    fn spot_key(&self) -> (Option<usize>, u32) {
        (self.timeline.route, self.spot().to_bits())
    }

    /// What the road at the selection is drawn with, as a design to show:
    /// the design used there, a retail look's own road there, or the plain
    /// road with the track's textures.
    pub(super) fn road_design(&mut self) -> Result<Design, String> {
        let at = self.spot();
        let layout = &self.doc.layout;
        if self.timeline.route.is_some() {
            return Ok(plain_design(layout));
        }
        if let Some(design) = layout.design_uses.iter().find(|u| !u.hidden && (u.from..=u.to).contains(&at)).and_then(|u| layout.designs.iter().find(|d| d.name == u.design)) {
            return Ok(design.clone());
        }
        if let Some(look) = layout.looks.iter().find(|l| !l.hidden && (l.span().0..=l.span().1).contains(&at)) {
            // (Every 25 units of the look's own lap: a click a little further on is the same road.)
            let into = at - look.span().0;
            let source = if look.reversed { look.source_to - into } else { look.source_from + into };
            let source = ((source / 25.0).round() * 25.0).clamp(look.source_from, look.source_to);
            let stage = look.stage;
            return self.captured(stage, source);
        }
        Ok(plain_design(layout))
    }

    /// With a spot or a stretch of the lap road selected in Texture mode:
    /// the design drawn there becomes the one shown, in the Inspect module.
    pub(super) fn design_under_selection(&mut self) {
        let at = self.spot();
        let layout = &self.doc.layout;
        let used = layout.design_uses.iter().find(|u| self.timeline.route.is_none() && !u.hidden && (u.from..=u.to).contains(&at));
        // (A road drawn another way is shown as it is: see `road_design`.)
        self.designer.selected = used.and_then(|u| layout.designs.iter().position(|d| d.name == u.design));
        self.designer.looking = false;
        self.designer.spot = self.spot_key();
        if !self.tab_shown(super::SideTab::Inspect) {
            self.show_tab(super::SideTab::Inspect);
        }
    }

    /// What the selected spot or stretch of the lap road is drawn with now.
    fn drawn_here(&mut self, ui: &mut egui::Ui) {
        let (at, title) = match (self.timeline.range, self.timeline.cursor) {
            (Some((from, to)), _) => (from + 0.5, format!("Road {from:.0} – {to:.0}")),
            (None, Some(at)) => (at, format!("Road at {at:.0}")),
            (None, None) => (0.0, "The road at the start (click a road to see another spot)".to_string()),
        };
        let layout = self.doc.layout.clone();
        if let Some(k) = self.timeline.route {
            egui::Frame::new().fill(ui.visuals().faint_bg_color).inner_margin(6.0).corner_radius(4.0).show(ui, |ui| {
                ui.strong(format!("Branch {}'s road", k + 1));
                ui.label("drawn as the plain road:");
                self.texture_fields(ui);
            });
            ui.add_space(4.0);
            return;
        }
        egui::Frame::new().fill(ui.visuals().faint_bg_color).inner_margin(6.0).corner_radius(4.0).show(ui, |ui| {
            ui.strong(title);
            let used = layout.design_uses.iter().find(|u| !u.hidden && (u.from..=u.to).contains(&at));
            let look = layout.looks.iter().find(|l| !l.hidden && (l.span().0..=l.span().1).contains(&at));
            let paint = layout.paint.iter().filter(|p| !p.hidden && (p.from..=p.to).contains(&at)).count();
            match (used, look) {
                (Some(used), _) => {
                    let index = layout.designs.iter().position(|d| d.name == used.design);
                    let c = design_colour(index.unwrap_or(0));
                    ui.horizontal(|ui| {
                        ui.colored_label(egui::Color32::from_rgb(c[0], c[1], c[2]), "■");
                        ui.label(format!("drawn with the design {:?} ({:.0} – {:.0})", used.design, used.from, used.to));
                    });
                }
                (None, Some(look)) => {
                    ui.label(format!("drawn as {}'s own road ({:.0} – {:.0} of its lap)", crate::asset_browser::stage_label(look.stage), look.source_from, look.source_to));
                }
                (None, None) => {
                    ui.label("drawn as the plain road:");
                    self.texture_fields(ui);
                    // A marked stretch takes a design right here.
                    if let (Some((from, to)), false) = (self.timeline.range, layout.designs.is_empty()) {
                        ui.menu_button(format!("Draw {from:.0} – {to:.0} with a design"), |ui| {
                            for design in &layout.designs {
                                if ui.button(&design.name).clicked() {
                                    let result = self.doc.add_design_use(DesignUse { design: design.name.clone(), from, to, adjust: None, hidden: false });
                                    self.edited(result);
                                    self.designer.spot = (None, u32::MAX);
                                    ui.close();
                                }
                            }
                        });
                    }
                }
            }
            if paint > 0 {
                ui.weak(format!("{paint} painted area(s) lie over it here (click one on the road to pick it; the Sections module lists them all)"));
            }
        });
        ui.add_space(4.0);
        // The picked section is edited here when the Sections module is not open.
        if self.designer.piece.is_some() && !self.tab_shown(super::SideTab::Sections) {
            self.piece_editor(ui);
            ui.add_space(4.0);
        }
    }

    /// Texture mode's panel.
    pub(super) fn designer_panel(&mut self, ui: &mut egui::Ui) {
        let mut result: Option<Result<(), String>> = None;
        let designs = self.doc.layout.designs.clone();
        if self.designer.selected.is_some_and(|i| i >= designs.len()) {
            self.designer.selected = None;
        }
        self.designer.preview_rect = None;
        // Another spot of road: the preview follows it.
        if self.designer.spot != self.spot_key() {
            self.design_under_selection();
        }
        self.drawn_here(ui);
        // The preview: the design picked in the list, the other course's
        // road being looked at, or else what this road is drawn with.
        let pointer_down = ui.input(|i| i.pointer.any_down());
        if !pointer_down {
            self.designer.look = (self.designer.stage, self.designer.at);
        }
        let (title, shown) = match self.designer.selected.and_then(|i| designs.get(i)) {
            Some(design) => (format!("Preview · {}", design.name), Ok(design.clone())),
            None if self.designer.looking => {
                let (stage, at) = self.designer.look;
                (format!("Preview · {} at {at:.0} (not added yet)", crate::asset_browser::stage_label(stage)), self.captured(stage, at))
            }
            None => ("Preview · this road".to_string(), self.road_design()),
        };
        let lit = self.designer.selected.and_then(|i| self.designer.mesh.filter(|m| m.0 == i).map(|m| m.1));
        group(ui, &title, true, |ui| match &shown {
            Ok(design) => {
                let picked = self.design_preview(ui, design, lit);
                if let (Some(i), Some(k)) = (self.designer.selected, picked) {
                    // (A click on the picked mesh lets go of it.)
                    self.designer.mesh = (lit != Some(k)).then_some((i, k));
                }
                if self.designer.selected.is_none() {
                    ui.weak(design.parts.iter().map(mesh_label).collect::<Vec<_>>().join(" · "));
                }
                if self.designer.selected.is_none() && self.designer.looking && ui.button("Add it to the track's designs").clicked() {
                    result = Some(self.capture_design());
                }
            }
            Err(error) => {
                ui.colored_label(egui::Color32::from_rgb(230, 120, 90), error);
            }
        });
        group(ui, &format!("Designs · {}", designs.len()), true, |ui| {
            if designs.is_empty() {
                ui.weak("No designs yet.");
            }
            for (i, design) in designs.iter().enumerate() {
                ui.horizontal(|ui| {
                    let used = self.doc.layout.design_uses.iter().filter(|u| u.design == design.name).count();
                    let c = design_colour(i);
                    ui.colored_label(egui::Color32::from_rgb(c[0], c[1], c[2]), "■").on_hover_text("Its colour in the 3D view: where it starts and ends on the road");
                    if ui.selectable_label(self.designer.selected == Some(i), format!("{} · {} meshes", design.name, design.parts.len())).on_hover_text(format!("used in {used} place(s)")).clicked() {
                        // (A second click lets go of it: the road's own look again.)
                        self.designer.selected = if self.designer.selected == Some(i) { None } else { Some(i) };
                        self.designer.looking = false;
                    }
                    if ui.small_button("✖").on_hover_text("Delete this design and take it off the road wherever it is used").clicked() {
                        result = Some(self.doc.remove_design(i));
                    }
                });
            }
            ui.separator();
            ui.label("New from a course's road").on_hover_text("Pick a course and a spot of its lap: its road shows in the preview at once");
            let before = (self.designer.stage, self.designer.at);
            ui.horizontal(|ui| {
                egui::ComboBox::from_id_salt("design_stage").selected_text(crate::asset_browser::stage_label(self.designer.stage)).height(320.0).show_ui(ui, |ui| {
                    for stage in super::roads_ui::COURSE_STAGES {
                        // (Picking the course already shown brings its road up again.)
                        if ui.selectable_value(&mut self.designer.stage, stage, crate::asset_browser::stage_label(stage)).clicked() {
                            (self.designer.looking, self.designer.selected) = (true, None);
                        }
                    }
                });
                ui.label("at");
                crate::fields::resettable(ui, &mut self.designer.at, |v| egui::DragValue::new(v).range(0.0..=100_000.0).speed(10.0)).on_hover_text("How far round that course's lap its road is looked at: the meshes that make up the road there become the design");
            });
            if before != (self.designer.stage, self.designer.at) {
                (self.designer.looking, self.designer.selected) = (true, None);
            }
            ui.horizontal_wrapped(|ui| {
                if ui.button("Apply to Road").on_hover_text("Capture this retail course's road design and apply it to the marked stretch (or whole lap)").clicked() {
                    let stage = self.designer.stage;
                    let at = self.designer.at;
                    let name = gx_track::courses::course_name(stage)
                        .map_or_else(|| format!("Stage {stage:02} Road"), |(_, c)| format!("{c} Road"));
                    result = Some(match gx_project::designs::capture(&self.retail_iso, stage, at, &name) {
                        Ok((design, _)) => {
                            let lap = self.lap_length().max(100.0);
                            let (from, to) = self.timeline.range.unwrap_or((0.0, lap));
                            let dname = design.name.clone();
                            let added = if !self.doc.layout.designs.iter().any(|d| d.name == dname) {
                                self.doc.add_design(design)
                            } else {
                                Ok(())
                            };
                            added.and_then(|()| {
                                self.doc.add_design_use(DesignUse { design: dname, from, to, adjust: None, hidden: false })
                            })
                        }
                        Err(e) => Err(e.to_string()),
                    });
                }
                if ui.button("Add to Library").on_hover_text("Add this design to the track's list without applying yet").clicked() {
                    result = Some(self.capture_design());
                }
            });
        });
        if let Some((i, design)) = self.designer.selected.and_then(|i| Some((i, designs.get(i)?))) {
            group(ui, &format!("Meshes of {}", design.name), true, |ui| {
                let mut name = design.name.clone();
                ui.horizontal(|ui| {
                    ui.label("Name");
                    if ui.text_edit_singleline(&mut name).lost_focus() && name != design.name && !name.trim().is_empty() {
                        result = Some(self.doc.rename_design(i, name.trim()));
                    }
                });
                for (k, part) in design.parts.iter().enumerate() {
                    ui.horizontal(|ui| {
                        let mut shown = !part.hidden;
                        if ui.checkbox(&mut shown, "").on_hover_text("Draw this mesh").changed() {
                            result = Some(self.doc.set_design_part_hidden(i, k, !shown));
                        }
                        let (low, high) = part.points.iter().fold((f32::MAX, f32::MIN), |(l, h), p| (l.min(p.across), h.max(p.across)));
                        let (down, up) = part.points.iter().fold((f32::MAX, f32::MIN), |(l, h), p| (l.min(p.above), h.max(p.above)));
                        let layers = part.along.len() / 2;
                        if ui.selectable_label(lit == Some(k), mesh_label(part)).on_hover_text(format!(
                            "across {:.0}% to {:.0}% of the road's width, {down:.1} to {up:.1} above it · {layers} texture layer(s) · material of {} mesh {} ({})",
                            low * 100.0,
                            high * 100.0,
                            part.material.model,
                            part.material.submesh,
                            crate::asset_browser::stage_label(part.material.stage)
                        )).clicked() {
                            self.designer.mesh = (lit != Some(k)).then_some((i, k));
                        }
                    });
                    if lit == Some(k)
                        && let Some(change) = self.mesh_fields(ui, i, k, part)
                    {
                        result = Some(change);
                    }
                }
                if lit.is_none() {
                    ui.weak("Select a mesh to edit.");
                }
            });
            group(ui, "Covers", true, |ui| {
                let uses: Vec<(usize, DesignUse)> = self.doc.layout.design_uses.iter().cloned().enumerate().filter(|(_, u)| u.design == design.name).collect();
                if uses.is_empty() {
                    ui.weak("Not on the road yet.");
                }
                for (n, used) in uses {
                    ui.horizontal(|ui| {
                        if ui.link(format!("lap road {:.0} – {:.0}", used.from, used.to)).on_hover_text("Go there").clicked() {
                            self.timeline.cursor = Some(used.from);
                            self.timeline.range = Some((used.from, used.to));
                        }
                        if ui.small_button("✖").on_hover_text("Take the design off this stretch (the plain road is drawn again)").clicked() {
                            result = Some(self.doc.remove_design_use(n));
                        }
                    });
                }
                let marked = self.timeline.range.filter(|_| self.timeline.route.is_none());
                let label = marked.map_or("Use on the marked stretch".to_string(), |(from, to)| format!("Use on the marked stretch ({from:.0} – {to:.0})"));
                if ui.add_enabled(marked.is_some(), egui::Button::new(label)).on_disabled_hover_text("Mark a stretch first: click the road, then Shift+click further on").clicked() {
                    result = Some(self.use_design(false));
                }
                if ui.button("Use on the whole lap").clicked() {
                    result = Some(self.use_design(true));
                }
                ui.weak("Drawn in the game (Build & Test); the 3D view marks where it starts and ends in its colour.");
            });
        }
        group(ui, "Plain road and barrier textures", false, |ui| self.texture_fields(ui));
        match result {
            Some(Ok(())) => self.last_edit = std::time::Instant::now(),
            Some(Err(error)) => self.status = error,
            None => {}
        }
    }

    /// Where each design starts and ends on the lap road: a line across
    /// the road at each end, in the design's colour, with a short tick
    /// along each edge pointing into the stretch it covers.
    pub(super) fn design_lines(&self) -> Vec<Line> {
        if self.doc.layout.open {
            return Vec::new();
        }
        let Some(track) = self.samples() else { return Vec::new() };
        let samples = &track.1;
        let layout = &self.doc.layout;
        let mut lines = Vec::new();
        for used in layout.design_uses.iter().filter(|u| !u.hidden) {
            let c = design_colour(layout.designs.iter().position(|d| d.name == used.design).unwrap_or(0));
            let color = [c[0], c[1], c[2], 255];
            let nearest = |d: f32| samples.iter().min_by(|a, b| (a.distance - d).abs().total_cmp(&(b.distance - d).abs()));
            let edge = |s: &gx_track::generate::RoadSample, side: f32| -> [f32; 3] {
                let r = s.half_width * side;
                [s.centre[0] + s.right[0] * r, s.centre[1] + s.right[1] * r + 1.4, s.centre[2] + s.right[2] * r]
            };
            for (end, inward) in [(used.from, 24.0), (used.to, -24.0)] {
                let (Some(at), Some(tick)) = (nearest(end), nearest(end + inward)) else { continue };
                lines.push(Line { a: edge(at, -1.0), b: edge(at, 1.0), color });
                for side in [-1.0, 1.0] {
                    lines.push(Line { a: edge(at, side), b: edge(tick, side), color });
                }
            }
        }
        lines
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_plain_road_is_a_design_of_its_surface_and_barriers_with_the_tracks_textures() {
        let mut layout: Layout = serde_json::from_str(r#"{"points": [{"x":0,"y":0,"z":0}], "width": 80}"#).unwrap();
        let plain = plain_design(&layout);
        assert_eq!(plain.parts.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["Driving surface", "Left barrier, lower band", "Left barrier, upper band", "Right barrier, lower band", "Right barrier, upper band"]);
        // The template's own road art: one repeat every U_UNITS across, V_UNITS along.
        let surface = &plain.parts[0];
        assert!(surface.textures.is_empty() && (surface.material.model.as_str(), surface.material.submesh) == ("C01_ROAD01", 1));
        assert!((surface.points[0].tail[0] - 80.0 / gx_track::generate::U_UNITS).abs() < 1e-5 && (surface.along[1] + 1.0 / gx_track::generate::V_UNITS).abs() < 1e-6);
        assert_eq!((plain.parts[1].points[0].across, plain.parts[3].points[0].across), (0.5, -0.5), "barriers at the road's edges");
        // The track's own textures, at their tiling.
        layout.road_texture = Some(TextureRef::Png("road.png".into()));
        layout.road_texture_tile = Some([40.0, 20.0]);
        layout.barrier_texture = Some(TextureRef::Retail { stage: 25, texture: 3 });
        let plain = plain_design(&layout);
        assert_eq!(plain.parts[0].textures, [Some(TextureRef::Png("road.png".into()))]);
        assert_eq!((plain.parts[0].points[0].tail[0], plain.parts[0].along[1]), (2.0, -0.05));
        assert_eq!(plain.parts[4].textures, [Some(TextureRef::Retail { stage: 25, texture: 3 })]);
        assert_eq!(plain.parts[4].along[0], -1.0 / gx_track::layout::DEFAULT_BARRIER_TILE);
        // Every mesh is drawn when it has pixels.
        let batches = preview_batches(&plain, 80.0, 0.0, None, |_| Some(gx_formats::texture::RgbaImage { width: 1, height: 1, rgba: vec![255; 4] }));
        assert_eq!(batches.len(), 5);
    }

    #[test]
    fn the_preview_draws_each_shown_mesh_with_its_texture_and_pulls_them_apart() {
        let point = |across: f32, above: f32| SectionPoint { across, above, normal: [0.0, 1.0, 0.0], tail: vec![across, 0.0] };
        let part = |name: &str, points: Vec<SectionPoint>, hidden: bool| DesignPart { name: name.into(), material: MaterialRef { stage: 1, model: "M".into(), submesh: 0 }, points, along: vec![0.0, 0.05], textures: Vec::new(), adjust: Vec::new(), barrier: false, hidden };
        let design = Design {
            name: "d".into(),
            parts: vec![part("surface", vec![point(-0.5, 0.0), point(0.0, 0.0), point(0.5, 0.0)], false), part("hidden", vec![point(-0.5, 2.0), point(0.5, 2.0)], true), part("underside", vec![point(-0.5, -1.0), point(0.5, -1.0)], false), part("untextured", vec![point(0.4, 0.0), point(0.5, 0.0)], false)],
        };
        let image = |shade: u8| gx_formats::texture::RgbaImage { width: 2, height: 2, rgba: vec![shade; 16] };
        let mut asked = Vec::new();
        let batches = preview_batches(&design, 100.0, 0.0, None, |i| {
            asked.push(i);
            (i != 3).then(|| image(i as u8))
        });
        assert_eq!(asked, [0, 2, 3], "hidden meshes are not asked for");
        assert_eq!(batches.len(), 2, "a mesh without a texture is left out");
        // Two quads across, twelve rows, two triangles each.
        let rows = (PIECE / ROW) as usize;
        assert_eq!(batches[0].vertices.len(), 2 * rows * 6 * crate::tex_view::STRIDE);
        assert_eq!((batches[0].rgba[0], batches[1].rgba[0]), (0, 2));
        let extent = |b: &Batch, k: usize| b.vertices.chunks(crate::tex_view::STRIDE).fold((f32::MAX, f32::MIN), |(l, h), v| (l.min(v[k]), h.max(v[k])));
        assert_eq!((extent(&batches[0], 0), extent(&batches[0], 2)), ((-50.0, 50.0), (-PIECE / 2.0, PIECE / 2.0)));
        // The texture runs on along the road: v from 0 to 0.05 × the piece.
        assert!((extent(&batches[0], 4).1 - 0.05 * PIECE).abs() < 1e-3);
        // A picked mesh keeps its light; the others are dimmed.
        let lit = preview_batches(&design, 100.0, 0.0, Some(2), |_| Some(image(0)));
        assert!(lit[0].vertices[5] < 0.5 && lit[1].vertices[5] > 0.9, "{} {}", lit[0].vertices[5], lit[1].vertices[5]);
        // Each shown mesh has its middle on the piece of road (left of the driver is −x).
        let places = mesh_places(&design, 100.0, 0.0);
        assert_eq!(places.iter().map(|p| p.0).collect::<Vec<_>>(), [0, 2, 3]);
        assert_eq!(places[2].2, [-45.0, 0.0, 0.0]);
        // Pulled apart, the higher mesh rises above the lower one.
        let apart = preview_batches(&design, 100.0, 1.0, None, |i| (i != 3).then(|| image(0)));
        assert!(extent(&apart[0], 1).0 - extent(&apart[1], 1).1 > 5.0, "{:?} {:?}", extent(&apart[0], 1), extent(&apart[1], 1));
    }
}
