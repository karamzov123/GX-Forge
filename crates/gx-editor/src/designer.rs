//! Texture mode's panel, "Road look": what each stretch of road looks
//! like. A look is a `Design` in the layout: a road's cross-section of meshes
//! (working notes "2026-10-08-texture-mode-design").

use crate::kit::Choices as _;
use super::sections::Piece;
use super::{TrackTab, group};
use crate::camera::Camera;
use crate::scene::Line;
use crate::game_view::{GameView, How, Prepared, has_partial_alpha};
use eframe::egui;
use gx_formats::gcmf::{DrawnLayer, DrawnMaterial, DrawnVertex, SUBMESH_DOUBLE_SIDED, SUBMESH_UNLIT};
use gx_formats::texture::RgbaImage;
use gx_project::road_art::{GameMesh, Textures, of_strips, vertex_of};
use gx_track::layout::{Adjust, Design, DesignPart, Layout, MaterialRef, SectionPoint, TextureRef};
use std::collections::HashMap;
use std::sync::Arc;

/// The preview's piece of road: this long, a cross-section every so far.
const PIECE: f32 = 240.0;
const ROW: f32 = 20.0;

/// One retail stage's models and textures, read for the preview.
pub(super) struct StageArt {
    pub gma: Vec<u8>,
    pub tpl: gx_formats::stage_tpl::File,
    textures: Textures,
}

/// The material of a mesh whose own cannot be read: `image`, as it is.
fn plain_material(image: RgbaImage, barrier: bool) -> GameMesh {
    let translucent = barrier || has_partial_alpha(&image.rgba);
    let flags = SUBMESH_DOUBLE_SIDED | if barrier { SUBMESH_UNLIT } else { 0 };
    // (Repeated both ways; what is behind shows through its alpha.)
    let layers = vec![DrawnLayer { texture: 0, flags: 0x14, strength: 0, blend: 0 }];
    GameMesh { material: DrawnMaterial { flags, color: [255; 4], alpha: 255, blend: 0, translucent, layers }, textures: vec![Some(Arc::new(image))], triangles: Vec::new(), speeds: [[0.0; 2]; 4] }
}

/// The triangles between two lines of points, one after another along a road.
fn between(line: &[[DrawnVertex; 2]], out: &mut Vec<[DrawnVertex; 3]>) {
    for two in line.windows(2) {
        let [[a, b], [c, d]] = [two[0], two[1]];
        out.extend([[a, b, c], [b, d, c]]);
    }
}

/// A design's meshes on a straight, level piece of road `width` wide, centred
/// on the origin and running toward −z, each in its material (`art(i)`: the
/// one of the design's mesh `i` without triangles, or `None` to leave it out)
/// and with how bright it is. `apart` (0 to 1) pulls the meshes away from one
/// another: sideways from the middle and upward in order of height, so each
/// is seen on its own.
pub(super) fn preview_meshes(design: &Design, width: f32, apart: f32, lit: Option<usize>, mut art: impl FnMut(usize) -> Option<GameMesh>) -> Vec<(GameMesh, f32)> {
    let rows = (PIECE / ROW) as usize;
    let mut meshes = Vec::new();
    for (place, shift, _) in mesh_places(design, width, apart) {
        let part = &design.parts[place];
        let Some(mut mesh) = art(place) else { continue };
        let vertex = |point: &SectionPoint, row: usize| {
            let along = row as f32 * ROW;
            let [x, y, z] = point.normal;
            // (`across` counts toward the driver's left; the piece runs toward −z.)
            let mut v = vec![-point.across * width - shift[0], point.above + shift[1], PIECE / 2.0 - along, -x, y, -z];
            let coloured = part.along.len() == 5;
            v.extend(point.tail.iter().zip(&part.along).enumerate().map(|(k, (value, per))| if coloured && k == 0 { *value } else { value + per * along }));
            vertex_of(&v)
        };
        for pair in part.points.windows(2) {
            between(&(0..=rows).map(|row| [vertex(&pair[0], row), vertex(&pair[1], row)]).collect::<Vec<_>>(), &mut mesh.triangles);
        }
        // With a mesh picked, the others are dimmed.
        meshes.push((mesh, if lit.is_some_and(|lit| lit != place) { 0.4 } else { 1.0 }));
    }
    meshes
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
    /// The course a look was last taken from, and the spot of its lap.
    pub last_course: Option<(u8, f32)>,
    /// Looks taken from a course while the editor is open, by name: the
    /// course, the spot, and the parts as they were read.
    pub tried: HashMap<String, (u8, f32, Vec<DesignPart>)>,
    /// The spot being typed or dragged in "Taken at".
    spot_edit: Option<f32>,
    /// The live preview: its view, how far the meshes are pulled apart
    /// (0 to 1), and the retail art read for it (`None`: unreadable).
    view: GameView,
    camera: Camera,
    pub apart: f32,
    art: HashMap<u8, Option<StageArt>>,
    /// The spot of road the preview last followed (see `spot_key`).
    spot: (Option<usize>, u32),
    /// Retail road designs captured for the preview, by course and spot.
    captures: HashMap<(u8, u32), Result<Design, String>>,
    /// The road drawn with its textures in the main 3D view, and the
    /// pixels read for the meshes so far (by material and own texture).
    pub(super) road_view: GameView,
    /// The materials read so far, without triangles, by stage, model and submesh.
    materials: HashMap<(u8, String, usize), Option<GameMesh>>,
    pub(super) images: HashMap<String, Option<gx_formats::texture::RgbaImage>>,
    /// Whose adjustment slider is held (its changes are one undo step).
    adjusting: Option<&'static str>,
    /// The textured section of road picked (a painted area, a design's
    /// stretch or a retail look): see `sections.rs`.
    pub piece: Option<super::sections::Piece>,
}

/// Where on a course's lap its road is looked for, in order.
const LOOK_SPOTS: [f32; 6] = [200.0, 600.0, 1200.0, 2400.0, 4000.0, 6000.0];

/// The courses whose road cannot be taken as a look (their road's models
/// have no cross-section to copy): not offered.
const NO_LOOK: [u8; 4] = [14, 29, 36, 49];

/// What the stretch is to look like.
enum LookChoice {
    Plain,
    /// One of the track's looks.
    Kept(usize),
    /// A course's road, from a spot of its lap.
    Course(u8, Option<f32>),
}

/// A course's road read for the stretch `from`–`to`.
pub(super) struct CourseLook {
    pub design: Design,
    pub stage: u8,
    pub at: f32,
    pub from: f32,
    pub to: f32,
}

/// The road of course `stage` as a look, from the spot `at` of its lap
/// (`None`: the first of [`LOOK_SPOTS`] that can be read), and that spot.
fn course_road(iso: &std::path::Path, stage: u8, at: Option<f32>, name: &str) -> Result<(Design, f32), String> {
    let mut why = String::new();
    for spot in at.map_or_else(|| LOOK_SPOTS.to_vec(), |at| vec![at]) {
        match gx_project::designs::capture(iso, stage, spot, name) {
            Ok((design, _)) => return Ok((design, spot)),
            // (The first spot's reason: the others may be past the lap's end.)
            Err(error) if why.is_empty() => why = error.to_string(),
            Err(_) => {}
        }
    }
    Err(format!("{name}'s road could not be read: {why}"))
}

/// How far the textured road is drawn above the road's own surface in the
/// main view, and how far apart its cross-sections are.
const ROAD_LIFT: f32 = 0.12;
const ROAD_ROW: f32 = 16.0;

/// `part` swept over `rows` (how far along the design each is, and the
/// road's cross-section there) as triangles, `lift` above the road.
pub(super) fn swept(part: &DesignPart, rows: &[(f32, gx_track::generate::CrossSection)], lift: f32, out: &mut Vec<[DrawnVertex; 3]>) {
    for pair in part.points.windows(2) {
        let vertex = |(along, section): &(f32, gx_track::generate::CrossSection), k: usize| {
            let mut v = vertex_of(&gx_project::designs::section_vertex(part, *along, section, &pair[k]));
            v.position = std::array::from_fn(|a| v.position[a] + lift * section.up[a]);
            v
        };
        between(&rows.iter().map(|row| [vertex(row, 0), vertex(row, 1)]).collect::<Vec<_>>(), out);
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
        ui.check(&mut now.invert, "");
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
        Self { selected: None, mesh: None, preview_rect: None, last_course: None, tried: HashMap::new(), spot_edit: None, view: GameView::alone(), camera, apart: 0.0, art: HashMap::new(), spot: (None, u32::MAX), captures: HashMap::new(), road_view: GameView::default(), materials: HashMap::new(), images: HashMap::new(), adjusting: None, piece: None }
    }
}

/// How long a part of the road is to begin with.
const PART: f32 = 600.0;

/// How strongly Texture mode shows the road behind buildings (0 to 1): what
/// is being textured is never out of sight.
pub(super) const HIDDEN_ROAD: f32 = 0.7;

impl TrackTab {
    /// The stretch of the lap road a look goes on: the marked stretch, else
    /// the marked area's, else the picked look's, else the whole lap (`true`).
    pub(super) fn look_target(&self) -> Result<(f32, f32, bool), String> {
        if self.timeline.route.is_some() {
            return Err("A look goes on the lap road only. On a branch, drag a texture onto the road".into());
        }
        let lap = self.lap_length();
        if self.doc.layout.open || lap <= 0.0 {
            return Err("Close the lap first: a look goes on a whole lap road".into());
        }
        let area = self.areas.first().filter(|a| a.route.is_none()).map(|a| (a.from, a.to));
        let picked = self.designer.piece.filter(|p| !matches!(p, Piece::Paint(..))).and_then(|p| self.piece_area(p)).map(|a| (a.from, a.to));
        Ok(match self.timeline.range.or(area).or(picked).map(|(from, to)| (from.max(0.0), to.min(lap))) {
            Some((from, to)) if from > 1.0 || to < lap - 1.0 => (from, to, false),
            _ => (0.0, lap, true),
        })
    }

    /// Draw the marked stretch (or the whole lap) as retail course `stage`
    /// draws its road, at lap distance `at` of it (`None`: the first spot
    /// that can be read). The disc is read on a worker;
    /// [`Self::poll_course_look`] draws with what it finds.
    pub(super) fn look_like_course(&mut self, stage: u8, at: Option<f32>) {
        let (from, to) = match self.look_target() {
            _ if self.look_rx.is_some() => {
                self.status = "A course's road is still being read".into();
                return;
            }
            Ok((from, to, _)) => (from, to),
            Err(reason) => {
                self.status = reason;
                return;
            }
        };
        let name = gx_track::courses::course_name(stage).map_or_else(|| format!("Stage {stage:02}"), |(_, course)| course.to_string());
        self.status = format!("Reading {name}'s road from the disc…");
        let iso = self.retail_iso.clone();
        self.look_rx = Some(crate::jobs::start(move || {
            let (design, at) = course_road(&iso, stage, at, &name)?;
            Ok(CourseLook { design, stage, at, from, to })
        }));
    }

    pub(super) fn poll_course_look(&mut self, ctx: &egui::Context) {
        let Some(ended) = crate::jobs::poll(&mut self.look_rx) else {
            if self.look_rx.is_some() {
                ctx.request_repaint_after(std::time::Duration::from_millis(50));
            }
            return;
        };
        match ended.result("Reading the course's road").and_then(|look| self.draw_course_look(look)) {
            Ok(done) => self.edited_as(Ok(()), done),
            Err(error) => self.fail(error),
        }
    }

    /// Draw the stretch a course's road was read for with it.
    pub(super) fn draw_course_look(&mut self, look: CourseLook) -> Result<String, String> {
        let CourseLook { design, stage, at, from, to } = look;
        let parts = design.parts.clone();
        // (A look the track had already is the user's: it is not one tried out.)
        let kept = self.doc.layout.designs.iter().any(|d| d.parts == parts && !self.designer.tried.contains_key(&d.name));
        let name = self.draw_stretch(Some(design), from, to)?.unwrap_or_default();
        self.designer.last_course = Some((stage, at));
        if !kept {
            self.designer.tried.insert(name, (stage, at, parts));
        }
        Ok(format!("{from:.0} – {to:.0} looks like {}", crate::asset_browser::stage_label(stage)))
    }

    /// Draw `from`–`to` with `design` (`None`: the plain road) in place of
    /// what is there. A course's look that was only tried out, and is on no
    /// road any more, goes from the track's looks again.
    pub(super) fn draw_stretch(&mut self, design: Option<Design>, from: f32, to: f32) -> Result<Option<String>, String> {
        let layout = &self.doc.layout;
        let spare: Vec<String> = layout.designs.iter().filter(|d| self.designer.tried.get(&d.name).is_some_and(|t| t.2 == d.parts)).map(|d| d.name.clone()).collect();
        let name = self.doc.draw_stretch(design, from, to, &spare)?;
        // What was drawn is picked, and the preview goes to it.
        self.designer.piece = name.is_some().then(|| Piece::Use(self.doc.layout.design_uses.len() - 1));
        self.designer.mesh = None;
        if self.timeline.range.is_none() && !(from..=to).contains(&self.timeline.cursor.unwrap_or(0.0)) {
            self.timeline.cursor = Some(from + 0.5);
        }
        // The preview shows what is drawn there now.
        self.designer.spot = (None, u32::MAX);
        self.forget_textures();
        Ok(name)
    }

    /// A retail stage's models and textures, from the source ISO (each
    /// stage is read once).
    pub(super) fn stage_art(&mut self, stage: u8) -> Option<&StageArt> {
        let iso = self.retail_iso.clone();
        let art = self.designer.art.entry(stage).or_insert_with(|| {
            let disc = gx_formats::disc::Disc::open(&iso).ok()?;
            let read = |ext: &str| gx_formats::lz::decompress(&disc.read_raw(format!("stage/st{stage:02}.{ext}.lz").as_bytes()).ok()?).ok();
            let tpl = read("tpl")?;
            Some(StageArt { gma: read("gma")?, tpl: gx_formats::stage_tpl::File::parse(&tpl).ok()?, textures: Textures::new(&tpl).ok()? })
        });
        art.as_ref()
    }

    /// The material `of` names, as the game draws it, without triangles.
    fn material_art(&mut self, of: &MaterialRef) -> Option<GameMesh> {
        let key = (of.stage, of.model.clone(), of.submesh);
        if let Some(known) = self.designer.materials.get(&key) {
            return known.clone();
        }
        self.stage_art(of.stage);
        let art = self.designer.art.get_mut(&of.stage).and_then(Option::as_mut);
        let read = art.and_then(|art| {
            let (_, start, end) = gx_formats::gma::named_models(&art.gma).ok()?.into_iter().find(|m| m.0 == of.model)?;
            let mut mesh = art.textures.meshes(&art.gma[start..end]).ok()?.into_iter().nth(of.submesh)?;
            mesh.triangles = Vec::new();
            Some(mesh)
        });
        self.designer.materials.insert(key, read.clone());
        read
    }

    /// How a build draws `part`, without triangles: its material with the
    /// textures and colours of its own, and `recolour` over them all.
    fn part_art(&mut self, part: &DesignPart, recolour: Option<&Adjust>) -> Option<GameMesh> {
        let Some(mut mesh) = self.material_art(&part.material) else {
            let mut image = self.drawn_texture(part)?;
            if let Some(recolour) = recolour {
                recolour.apply(&mut image.rgba);
            }
            return Some(plain_material(image, part.barrier));
        };
        for k in 0..mesh.textures.len() {
            if let Some(Some(texture)) = part.textures.get(k) {
                mesh.textures[k] = self.kept_texture(&format!("own {texture:?}"), texture).map(Arc::new);
            }
            let steps: Vec<&Adjust> = part.adjustment(k).into_iter().chain(recolour).collect();
            if let (Some(image), false) = (&mut mesh.textures[k], steps.is_empty()) {
                let image = Arc::make_mut(image);
                steps.into_iter().for_each(|step| step.apply(&mut image.rgba));
            }
        }
        // (A build draws designs from both sides.)
        mesh.material.flags |= SUBMESH_DOUBLE_SIDED;
        Some(mesh)
    }

    /// The pixels of `texture`, read once and kept as `key`.
    fn kept_texture(&mut self, key: &str, texture: &TextureRef) -> Option<RgbaImage> {
        if let Some(image) = self.designer.images.get(key) {
            return image.clone();
        }
        let image = self.ref_texture(texture);
        self.designer.images.insert(key.to_string(), image.clone());
        image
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
            let unlit = self.roads_are_unlit();
            let mut drawn = Prepared::default();
            for (mesh, bright) in preview_meshes(design, width, apart, lit, |i| self.part_art(&design.parts[i], None)) {
                drawn.add(&mesh, How { bright, unlit, ..How::default() }, std::iter::once(|v| v));
            }
            self.designer.view.set(key, drawn.sorted());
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
            ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, "the preview needs OpenGL", crate::theme::words(ui.painter().ctx()), egui::Color32::GRAY);
        } else {
            let resolved = self.doc.layout.atmosphere.resolve(self.sky_slot());
            let mut atmo_gl = crate::gl_view::AtmosphereGl::from_resolved(&resolved, self.slot);
            atmo_gl.fog_enabled = false;
            ui.painter().add(self.designer.view.callback(rect, &self.designer.camera, Some(atmo_gl), 0.0, 0.0));
        }
        if response.dragged() {
            let d = response.drag_delta();
            self.designer.camera.orbit(d.x, d.y);
        }
        let scroll = crate::kit::wheel(ui, &response);
        if scroll != 0.0 {
            self.designer.camera.zoom((1.0 - scroll * 0.002).clamp(0.8, 1.25));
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
    /// design or the plain road's surface (an imported look is drawn by
    /// `crate::road_art`). Tube stretches and gaps are left out.
    pub(super) fn road_meshes(&mut self) -> Vec<GameMesh> {
        let layout = self.doc.layout.clone();
        let Some(track) = self.samples() else { return Vec::new() };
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
        let mut meshes: Vec<GameMesh> = Vec::new();
        let mut places: HashMap<String, Option<usize>> = HashMap::new();
        for cut in cuts.windows(2) {
            let (from, to) = (cut[0], cut[1]);
            // (Looks need a closed lap; what is painted shows on any road.)
            if to - from < 1.0 || layout.open {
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
                // (The look itself is `road_art`'s; a build has the plain
                // road's barriers beside it.)
                (None, Some(_)) => {
                    let mut barriers = plain.clone();
                    barriers.parts.retain(|p| p.barrier);
                    (barriers, true)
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
                let key = format!("{:?} {:?} {:?} {recolour:?}", part.material, part.textures, part.adjust);
                let place = match places.get(&key) {
                    Some(place) => *place,
                    None => {
                        let place = self.part_art(part, recolour.as_ref()).map(|mesh| {
                            meshes.push(mesh);
                            meshes.len() - 1
                        });
                        places.insert(key, place);
                        place
                    }
                };
                let Some(place) = place else { continue };
                for run in runs.iter().filter(|run| run.len() >= 2) {
                    swept(part, run, ROAD_LIFT, &mut meshes[place].triangles);
                }
            }
        }
        // The painted areas over the lap road and the branches' roads, each with its texture and its colours.
        let routes = self.preview.routes.clone();
        let on_branches = crate::branch_edit::live_routes(&routes, &layout).filter_map(|r| Some((r.sampler.as_ref()?, &layout.branches[r.k].paint)));
        let painted = std::iter::once((sampler, &layout.paint)).chain(on_branches).flat_map(|(on, paint)| paint.iter().map(move |p| (on, p)));
        for (sampler, paint) in painted.filter(|(_, p)| !p.hidden) {
            let Some(mut image) = self.kept_texture(&format!("paint {:?}", paint.texture), &paint.texture) else { continue };
            if let Some(adjust) = Adjust::some(paint.adjust.as_ref()) {
                adjust.apply(&mut image.rgba);
            }
            // A build draws them in the template road's material, every layer
            // of it with the area's texture.
            let mut mesh = plain.parts.first().and_then(|road| self.material_art(&road.material)).unwrap_or_else(|| plain_material(image.clone(), false));
            let image = Arc::new(image);
            mesh.textures.iter_mut().for_each(|t| *t = Some(image.clone()));
            let strips = gx_track::generate::GeneratedTrack::paint_strips_on(sampler, paint, 2.5 * ROAD_LIFT);
            mesh.triangles = of_strips(strips.into_iter().map(|strip| strip.iter().map(|v| vertex_of(v)).collect()));
            meshes.push(mesh);
        }
        meshes.retain(|mesh| !mesh.triangles.is_empty());
        meshes
    }

    /// Whether the slot's venue draws its roads unlit.
    fn roads_are_unlit(&self) -> bool {
        gx_track::CourseSlot::new(u16::from(self.slot)).is_ok_and(gx_project::road_unlit)
    }

    /// Texture mode's main view: the road drawn with its textures over the
    /// scene (`rect` and the camera are the 3D view's).
    pub(super) fn textured_road(&mut self, painter: &egui::Painter, rect: egui::Rect) {
        let key = self.doc.revision().wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ self.preview.scenes.wrapping_mul(0xC2B2_AE3D_27D4_EB4F) ^ self.designer.images.len() as u64 ^ u64::from(self.slot) << 32;
        if !self.designer.road_view.has(key) {
            let unlit = self.roads_are_unlit();
            let mut drawn = Prepared::default();
            for mesh in self.road_meshes() {
                drawn.add(&mesh, How { unlit, ..How::default() }, std::iter::once(|v| v));
            }
            // (Reading textures grew the cache: the key that holds from now on.)
            let key = self.doc.revision().wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ self.preview.scenes.wrapping_mul(0xC2B2_AE3D_27D4_EB4F) ^ self.designer.images.len() as u64 ^ u64::from(self.slot) << 32;
            self.designer.road_view.set(key, drawn.sorted());
        }
        if !self.designer.road_view.failed() {
            let atmo_gl = self.live_atmosphere();
            painter.add(self.designer.road_view.callback(rect, &self.camera, atmo_gl, self.view3d.texture_clock, if self.mode == super::commands::Mode::Texture { HIDDEN_ROAD } else { 0.0 }));
        }
    }

    /// Whether the view draws the road with its textures: in Texture mode
    /// and the Studio always; elsewhere when the track has some of its own,
    /// unless the View menu says otherwise.
    pub(super) fn road_is_textured(&self) -> bool {
        let l = &self.doc.layout;
        let own = l.road_texture.is_some() || l.barrier_texture.is_some() || l.paint.iter().chain(l.branches.iter().flat_map(|b| &b.paint)).any(|p| !p.hidden) || l.looks.iter().any(|k| !k.hidden) || l.design_uses.iter().any(|u| !u.hidden);
        self.mode == super::commands::Mode::Texture || self.studio_open || self.view3d.show_textures.unwrap_or(own)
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
        self.designer.spot = self.spot_key();
        if !self.tab_shown(super::SideTab::Inspect) {
            self.show_tab(super::SideTab::Inspect);
        }
    }

    /// The look the stretch `from`–`to` has: a design's or an imported
    /// road's piece that covers it, the plain road (`Ok(None)`), or several
    /// of them (`Err`).
    fn look_on(&self, from: f32, to: f32) -> Result<Option<Piece>, ()> {
        let layout = &self.doc.layout;
        let uses = layout.design_uses.iter().enumerate().filter(|(_, u)| !u.hidden).map(|(i, u)| (Piece::Use(i), (u.from, u.to)));
        let looks = layout.looks.iter().enumerate().filter(|(_, l)| !l.hidden).map(|(i, l)| (Piece::Look(i), l.span()));
        let over: Vec<_> = uses.chain(looks).filter(|(_, (a, b))| *a < to - 0.5 && from + 0.5 < *b).collect();
        match over[..] {
            [] => Ok(None),
            [(piece, (a, b))] if a <= from + 1.0 && to - 1.0 <= b => Ok(Some(piece)),
            _ => Err(()),
        }
    }

    /// The stretch the panel is about, and the one thing to choose for it:
    /// what its road looks like.
    /// The whole lap, or one part of it and where that lies: the same
    /// stretch as the one marked on the road and the timeline.
    fn stretch_chooser(&mut self, ui: &mut egui::Ui, mut from: f32, mut to: f32, whole: bool) -> (f32, f32) {
        let lap = self.lap_length();
        ui.horizontal_wrapped(|ui| {
            if crate::kit::chip(ui, whole, "The whole lap") && !whole {
                self.areas.clear();
                self.designer.piece = None;
                self.timeline.range = None;
                (from, to) = (0.0, lap);
            }
            if crate::kit::chip(ui, !whole, "One part") && whole {
                // From the spot last clicked, as long as there is lap left.
                let length = PART.min(lap / 2.0);
                from = self.spot().clamp(0.0, lap - length);
                to = from + length;
                self.timeline.range = Some((from, to));
                self.see_road(from);
            }
        });
        if !whole {
            let before = (from, to);
            ui.horizontal_wrapped(|ui| {
                ui.label("From");
                ui.add(egui::DragValue::new(&mut from).range(0.0..=(to - 10.0).max(0.0)).speed(5.0).max_decimals(0));
                ui.label("to");
                ui.add(egui::DragValue::new(&mut to).range((from + 10.0).min(lap)..=lap).speed(5.0).max_decimals(0));
                if ui.small_button("See it").on_hover_text("Put the camera over the road where this part begins").clicked() {
                    self.see_road(from);
                }
            });
            if (from, to) != before {
                self.areas.clear();
                self.designer.piece = None;
                self.timeline.range = Some((from, to));
            }
            ui.weak("Drag the numbers, or click the road and Shift+click further on.");
        }
        (from, to)
    }

    fn look_chooser(&mut self, ui: &mut egui::Ui) {
        if let Some(k) = self.timeline.route {
            ui.strong(format!("Branch {}'s road", k + 1));
            ui.weak("A branch is drawn as the plain road. Drag a texture onto it to paint it; course looks go on the lap road.");
            return;
        }
        let (from, to, whole) = match self.look_target() {
            Ok(target) => target,
            Err(reason) => {
                ui.weak(reason);
                return;
            }
        };
        let (from, to) = self.stretch_chooser(ui, from, to, whole);
        let now = self.look_on(from, to);
        let used = match now {
            Ok(Some(Piece::Use(i))) => self.doc.layout.design_uses.get(i).map(|u| u.design.clone()),
            _ => None,
        };
        let shown = match (now, &used) {
            (Err(()), _) => "Several looks".to_string(),
            (_, Some(name)) => name.clone(),
            (Ok(Some(piece)), _) => self.piece_words(piece).map_or_else(String::new, |w| w.1),
            (Ok(None), _) => "The plain road".to_string(),
        };
        let reading = self.look_rx.is_some();
        let mut choice = None;
        ui.horizontal(|ui| {
            ui.label("Looks like");
            ui.add_enabled_ui(!reading, |ui| {
                egui::ComboBox::from_id_salt("looks_like").selected_text(shown).width((ui.available_width() - 30.0).clamp(80.0, 220.0)).truncate().height(360.0).show_ui(ui, |ui| {
                    if ui.selectable_label(now == Ok(None), "The plain road").clicked() {
                        choice = Some(LookChoice::Plain);
                    }
                    for (i, design) in self.doc.layout.designs.iter().enumerate() {
                        if i == 0 {
                            ui.weak("This track's looks");
                        }
                        if ui.selectable_label(used.as_ref() == Some(&design.name), &design.name).clicked() {
                            choice = Some(LookChoice::Kept(i));
                        }
                    }
                    ui.weak("Courses");
                    for stage in super::roads_ui::COURSE_STAGES.into_iter().filter(|s| !NO_LOOK.contains(s)) {
                        if ui.selectable_label(false, crate::asset_browser::stage_label(stage)).clicked() {
                            choice = Some(LookChoice::Course(stage, None));
                        }
                    }
                });
            });
            if reading {
                ui.spinner();
            }
        });
        // A course's road changes along its lap: take it from another spot.
        if let Some((stage, at, _)) = used.as_ref().and_then(|name| self.designer.tried.get(name)) {
            let (stage, at) = (*stage, *at);
            ui.horizontal(|ui| {
                ui.label("Taken at").on_hover_text("How far round that course's lap its road is copied from. Its road changes along the way: try another spot");
                let mut spot = self.designer.spot_edit.unwrap_or(at);
                let field = ui.add_enabled(!reading, egui::DragValue::new(&mut spot).range(0.0..=100_000.0).speed(10.0).max_decimals(0));
                if spot != at {
                    self.designer.spot_edit = Some(spot);
                }
                if !field.dragged() && !field.has_focus() && self.designer.spot_edit.take().is_some() && spot != at {
                    choice = Some(LookChoice::Course(stage, Some(spot)));
                }
            });
        }
        if !whole
            && !self.paint_targets().is_empty()
            && ui.button("Recolour the plain road here").on_hover_text("Paints the marked part with the road's present texture, as a piece of its own: its colours can then be changed without touching the rest of the road. A texture dragged onto the road does the same with that texture").clicked()
        {
            let result = self.paint_marked_as_it_is();
            self.edited(result);
        }
        let design = match choice {
            None => return,
            Some(LookChoice::Course(stage, at)) => return self.look_like_course(stage, at),
            Some(LookChoice::Plain) => None,
            Some(LookChoice::Kept(i)) => self.doc.layout.designs.get(i).cloned(),
        };
        match self.draw_stretch(design, from, to) {
            Ok(name) => self.edited_as(Ok(()), format!("{from:.0} – {to:.0} looks like {}", name.as_deref().unwrap_or("the plain road"))),
            Err(error) => self.fail(error),
        }
    }

    /// Texture mode's panel, "Road look": what the marked stretch (or the
    /// lap) looks like, the picked piece of road, the preview, everything
    /// the road is drawn with, and the track's looks with their meshes.
    pub(super) fn road_look_panel(&mut self, ui: &mut egui::Ui) {
        if self.designer.selected.is_some_and(|i| i >= self.doc.layout.designs.len()) {
            self.designer.selected = None;
        }
        self.designer.preview_rect = None;
        // Another spot of road: the preview follows it.
        if self.designer.spot != self.spot_key() {
            self.design_under_selection();
        }
        egui::Frame::new().fill(ui.visuals().faint_bg_color).inner_margin(6.0).corner_radius(crate::theme::palette(ui.ctx()).corners()).show(ui, |ui| self.look_chooser(ui));
        ui.add_space(4.0);
        if self.designer.piece.is_some() {
            self.piece_editor(ui);
            ui.add_space(4.0);
        }
        // (Read after the parts above: they may have changed the looks.)
        let mut result: Option<Result<(), String>> = None;
        let designs = self.doc.layout.designs.clone();
        let (title, shown) = match self.designer.selected.and_then(|i| designs.get(i)) {
            Some(design) => (format!("Preview · {}", design.name), Ok(design.clone())),
            None => ("Preview · this road".to_string(), self.road_design()),
        };
        let picked = self.designer.selected.and_then(|i| Some((i, designs.get(i)?)));
        let lit = picked.and_then(|(i, _)| self.designer.mesh.filter(|m| m.0 == i).map(|m| m.1));
        group(ui, &title, true, |ui| match &shown {
            Ok(design) => {
                let clicked = self.design_preview(ui, design, lit);
                if let (Some((i, _)), Some(k)) = (picked, clicked) {
                    // (A click on the picked mesh lets go of it.)
                    self.designer.mesh = (lit != Some(k)).then_some((i, k));
                }
                match (picked, lit) {
                    (Some((i, design)), Some(k)) if k < design.parts.len() => {
                        ui.strong(mesh_label(&design.parts[k]));
                        result = self.mesh_fields(ui, i, k, &design.parts[k]);
                    }
                    (Some(_), _) => {
                        ui.weak("Click a mesh to change it.");
                    }
                    (None, _) => {
                        ui.weak(design.parts.iter().map(mesh_label).collect::<Vec<_>>().join(" · "));
                    }
                }
            }
            Err(error) => {
                ui.colored_label(crate::theme::palette(ui.ctx()).bad, error);
            }
        });
        self.pieces_list(ui);
        if !designs.is_empty() {
            group(ui, &format!("This track's looks · {}", designs.len()), false, |ui| {
                if let Some(change) = self.looks_list(ui, &designs, lit) {
                    result = Some(change);
                }
            });
        }
        group(ui, "Plain road and barrier textures", false, |ui| self.texture_fields(ui));
        match result {
            Some(Ok(())) => self.last_edit = std::time::Instant::now(),
            Some(Err(error)) => self.fail(error),
            None => {}
        }
    }

    /// The track's looks: pick one to see it, name it and show or hide its
    /// meshes; delete one.
    fn looks_list(&mut self, ui: &mut egui::Ui, designs: &[Design], lit: Option<usize>) -> Option<Result<(), String>> {
        let mut result = None;
        for (i, design) in designs.iter().enumerate() {
            let on = self.designer.selected == Some(i);
            ui.horizontal(|ui| {
                let used = self.doc.layout.design_uses.iter().filter(|u| u.design == design.name).count();
                let c = design_colour(i);
                ui.colored_label(egui::Color32::from_rgb(c[0], c[1], c[2]), "■").on_hover_text("Its colour in the 3D view: where it starts and ends on the road");
                if ui.small_button("✖").on_hover_text("Delete this look and take it off the road wherever it is used").clicked() {
                    result = Some(self.doc.remove_design(i));
                }
                if ui.add(egui::Button::selectable(on, &design.name).truncate()).on_hover_text(format!("{} meshes · used in {used} place(s). Click to see and change it", design.parts.len())).clicked() {
                    self.designer.selected = (!on).then_some(i);
                    self.designer.mesh = None;
                }
            });
            if !on {
                continue;
            }
            ui.indent(("look_meshes", i), |ui| {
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
                        if ui.check(&mut shown, "").on_hover_text("Draw this mesh").changed() {
                            result = Some(self.doc.set_design_part_hidden(i, k, !shown));
                        }
                        let span = |of: fn(&SectionPoint) -> f32| part.points.iter().map(of).fold((f32::MAX, f32::MIN), |(l, h), v| (l.min(v), h.max(v)));
                        let ((low, high), (down, up)) = (span(|p| p.across), span(|p| p.above));
                        let about = format!(
                            "across {:.0}% to {:.0}% of the road's width, {down:.1} to {up:.1} above it · {} texture layer(s) · material of {} mesh {} ({})",
                            low * 100.0,
                            high * 100.0,
                            part.along.len() / 2,
                            part.material.model,
                            part.material.submesh,
                            crate::asset_browser::stage_label(part.material.stage)
                        );
                        if ui.selectable_label(lit == Some(k), mesh_label(part)).on_hover_text(about).clicked() {
                            self.designer.mesh = (lit != Some(k)).then_some((i, k));
                        }
                    });
                }
            });
        }
        result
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
    fn every_course_offered_as_a_look_can_be_read() {
        let Some(iso) = std::env::var_os("GX_RETAIL_ISO").map(std::path::PathBuf::from) else {
            assert!(std::env::var_os("GX_REQUIRE_RETAIL").is_none(), "GX_RETAIL_ISO is not set");
            return;
        };
        let courses = crate::track_tab::roads_ui::COURSE_STAGES;
        let failed: Vec<u8> = std::thread::scope(|scope| {
            let shares: Vec<_> = courses.chunks(10).map(|share| {
                let iso = &iso;
                scope.spawn(move || {
                    share.iter().filter_map(|&stage| course_road(iso, stage, None, "look").err().map(|_| stage)).collect::<Vec<_>>()
                })
            }).collect();
            shares.into_iter().flat_map(|share| share.join().unwrap()).collect()
        });
        assert_eq!(failed, NO_LOOK);
    }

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
        let white = |barrier: bool| plain_material(RgbaImage { width: 1, height: 1, rgba: vec![255; 4] }, barrier);
        let meshes = preview_meshes(&plain, 80.0, 0.0, None, |i| Some(white(plain.parts[i].barrier)));
        assert_eq!(meshes.len(), 5);
        // Barriers are not lit: as bright on every side as their texture.
        assert!(meshes[1..].iter().all(|m| m.0.material.flags & SUBMESH_UNLIT != 0 && m.1 == 1.0));
        let demo: Layout = serde_json::from_str(include_str!("../../../examples/layouts/demo-effects.json")).unwrap();
        let sampler = demo.track().unwrap().surface_sampler();
        let rows: Vec<_> = [100.0, 116.0].iter().map(|&d| (d, sampler.cross_section(d).unwrap())).collect();
        let mut vertices = Vec::new();
        swept(&plain.parts[1], &rows, 0.0, &mut vertices);
        assert_eq!(vertices.len(), 2);
    }

    #[test]
    fn the_preview_draws_each_shown_mesh_with_its_texture_and_pulls_them_apart() {
        let point = |across: f32, above: f32| SectionPoint { across, above, normal: [0.0, 1.0, 0.0], tail: vec![across, 0.0] };
        let part = |name: &str, points: Vec<SectionPoint>, hidden: bool| DesignPart { name: name.into(), material: MaterialRef { stage: 1, model: "M".into(), submesh: 0 }, points, along: vec![0.0, 0.05], textures: Vec::new(), adjust: Vec::new(), barrier: false, hidden };
        let design = Design {
            name: "d".into(),
            parts: vec![part("surface", vec![point(-0.5, 0.0), point(0.0, 0.0), point(0.5, 0.0)], false), part("hidden", vec![point(-0.5, 2.0), point(0.5, 2.0)], true), part("underside", vec![point(-0.5, -1.0), point(0.5, -1.0)], false), part("untextured", vec![point(0.4, 0.0), point(0.5, 0.0)], false)],
        };
        let image = |shade: u8| plain_material(RgbaImage { width: 2, height: 2, rgba: vec![shade; 16] }, false);
        let mut asked = Vec::new();
        let meshes = preview_meshes(&design, 100.0, 0.0, None, |i| {
            asked.push(i);
            (i != 3).then(|| image(i as u8))
        });
        assert_eq!(asked, [0, 2, 3], "hidden meshes are not asked for");
        assert_eq!(meshes.len(), 2, "a mesh without a texture is left out");
        // Two quads across, twelve rows, two triangles each.
        let rows = (PIECE / ROW) as usize;
        assert_eq!(meshes[0].0.triangles.len(), 2 * rows * 2);
        assert_eq!([0, 1].map(|k: usize| meshes[k].0.textures[0].as_ref().unwrap().rgba[0]), [0, 2]);
        let extent = |m: &(GameMesh, f32), of: fn(&DrawnVertex) -> f32| m.0.triangles.iter().flatten().map(of).fold((f32::MAX, f32::MIN), |(l, h), v| (l.min(v), h.max(v)));
        assert_eq!((extent(&meshes[0], |v| v.position[0]), extent(&meshes[0], |v| v.position[2])), ((-50.0, 50.0), (-PIECE / 2.0, PIECE / 2.0)));
        // The texture runs on along the road: v from 0 to 0.05 × the piece.
        assert!((extent(&meshes[0], |v| v.uv[0][1]).1 - 0.05 * PIECE).abs() < 1e-3);
        // A picked mesh keeps its light; the others are dimmed.
        let lit = preview_meshes(&design, 100.0, 0.0, Some(2), |_| Some(image(0)));
        assert_eq!((lit[0].1, lit[1].1), (0.4, 1.0));
        // Each shown mesh has its middle on the piece of road (left of the driver is −x).
        let places = mesh_places(&design, 100.0, 0.0);
        assert_eq!(places.iter().map(|p| p.0).collect::<Vec<_>>(), [0, 2, 3]);
        assert_eq!(places[2].2, [-45.0, 0.0, 0.0]);
        // Pulled apart, the higher mesh rises above the lower one.
        let apart = preview_meshes(&design, 100.0, 1.0, None, |i| (i != 3).then(|| image(0)));
        assert!(extent(&apart[0], |v| v.position[1]).0 - extent(&apart[1], |v| v.position[1]).1 > 5.0);
    }
}
