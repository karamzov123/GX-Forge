//! "Import road from a course": the whole road of an in-game course in place
//! of this track's own.

use super::roads_ui::{COURSE_STAGES, Course, read_course};
use super::*;

/// The window.
pub(super) struct ImportRoad {
    pub stage: u8,
    /// Draw it with the course's own road models.
    pub look: bool,
    /// The course's lap from above, or why it could not be read.
    course: Option<(u8, Result<Course, String>)>,
    /// Being read, to be put into the track.
    job: Option<Receiver<Result<(Layout, Vec<String>), String>>>,
}

impl Default for ImportRoad {
    fn default() -> Self {
        Self { stage: 1, look: true, course: None, job: None }
    }
}

/// The course that draws its road without road models: no look to bring.
const NO_MODELS: u8 = 49;

/// `track` with `road`'s road and all that lies on it. The sky, scenery,
/// objects and designs of `track` stay.
pub(super) fn with_road_of(track: &Layout, road: Layout, look: bool) -> Layout {
    let mut next = road;
    next.course = track.course.as_ref().map(|course| gx_track::course::CourseStart { road: None, converted: None, ..course.clone() });
    next.max_nodes = None;
    if !look {
        next.looks.clear();
    }
    next.looks.retain(|look| look.stage != NO_MODELS);
    next.scenery = track.scenery.clone();
    next.retail_scenery = track.retail_scenery.clone();
    next.designs = track.designs.clone();
    next.atmosphere = track.atmosphere.clone();
    next.studio = track.studio.clone();
    next.studio.wall_frames.clear();
    next.studio.rules.point_to_point_open = false;
    next.road_texture = track.road_texture.clone();
    next.road_texture_tile = track.road_texture_tile;
    next.barrier_texture = track.barrier_texture.clone();
    next.barrier_texture_tile = track.barrier_texture_tile;
    // (A chapter that does not come round to its start brings its goal.)
    next
}

impl TrackTab {
    pub fn open_import(&mut self) {
        self.import.get_or_insert_with(Default::default);
    }

    pub(super) fn import_window(&mut self, ctx: &egui::Context) {
        let Some(mut import) = self.import.take() else { return };
        if import.course.as_ref().map(|c| c.0) != Some(import.stage) {
            import.course = Some((import.stage, read_course(&self.retail_iso, import.stage)));
        }
        if let Some(ended) = crate::jobs::poll(&mut import.job) {
            match ended.result("reading the course's road") {
                Ok((road, left)) => {
                    self.replace_road(import.stage, road, &left, import.look);
                    return;
                }
                Err(error) => self.fail(format!("This course's road cannot be brought over: {error}")),
            }
        }
        let mut open = true;
        let mut go = false;
        crate::kit::dialog(ctx, "Import road from a course", &mut open).resizable(false).show(ctx, |ui| {
            ui.set_max_width(360.0);
            egui::ComboBox::from_id_salt("import_stage").selected_text(crate::asset_browser::stage_label(import.stage)).height(360.0).show_ui(ui, |ui| {
                for stage in COURSE_STAGES {
                    ui.selectable_value(&mut import.stage, stage, crate::asset_browser::stage_label(stage));
                }
            });
            let Some((_, course)) = &import.course else { return };
            let (map, outline) = match course {
                Ok(course) => course,
                Err(error) => {
                    ui.colored_label(crate::theme::palette(ui.ctx()).bad, format!("This course cannot be read: {error}"));
                    return;
                }
            };
            // From above; the start is a dot.
            let (response, painter) = ui.allocate_painter(egui::vec2(340.0, 240.0), egui::Sense::hover());
            let rect = response.rect.shrink(12.0);
            painter.rect_filled(response.rect, 4.0, egui::Color32::from_rgb(18, 20, 26));
            let (lo, hi) = outline.iter().fold(([f32::MAX; 2], [f32::MIN; 2]), |(lo, hi), p| ([lo[0].min(p[0]), lo[1].min(p[1])], [hi[0].max(p[0]), hi[1].max(p[1])]));
            let scale = (rect.width() / (hi[0] - lo[0]).max(1.0)).min(rect.height() / (hi[1] - lo[1]).max(1.0));
            let px = |p: [f32; 2]| rect.center() + egui::vec2((p[0] - (lo[0] + hi[0]) / 2.0) * scale, (p[1] - (lo[1] + hi[1]) / 2.0) * scale);
            painter.add(egui::Shape::line(outline.iter().map(|&p| px(p)).collect(), egui::Stroke::new(3.0_f32, egui::Color32::from_rgb(120, 220, 255))));
            if let Some(&first) = outline.first() {
                painter.circle_filled(px(first), 4.0, egui::Color32::from_rgb(90, 230, 120));
            }
            ui.weak(format!("{:.0} units a lap", map.length()));
            ui.add(egui::Label::new("This road takes the place of your whole road, with its pads, pits, tubes and jumps. What was on your road goes with it. Your sky, scenery, objects and settings stay. Undo brings your road back.").wrap());
            ui.choice(true, egui::Checkbox::new(&mut import.look, "With the course's own look")).on_hover_text("Drawn in the game with the course's road models: its surface, edges, side walls and painted lines. Without it, it looks as your road does");
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                go = ui.add_enabled(import.job.is_none(), egui::Button::new("Replace my road")).clicked();
                if import.job.is_some() {
                    ui.spinner();
                    ui.label("Following the course's road…");
                }
            });
        });
        if go {
            ctx.request_repaint();
            let (iso, stage, repaint) = (self.retail_iso.clone(), import.stage, ctx.clone());
            import.job = Some(crate::jobs::start(move || {
                let made = gx_project::course::road_of(&iso, stage).map_err(|e| e.to_string());
                repaint.request_repaint();
                made
            }));
        }
        if open {
            self.import = Some(import);
        }
    }

    /// One undo step: `road` instead of the track's own.
    fn replace_road(&mut self, stage: u8, road: Layout, left: &[String], look: bool) {
        let next = with_road_of(&self.doc.layout, road, look);
        let result = self.doc.set_layout(next);
        if result.is_ok() {
            self.whole_road = None;
            self.objects.clear();
            (self.timeline.cursor, self.timeline.range, self.timeline.view) = (None, None, None);
            self.free_camera = false;
            // (The scene is still the old road's.)
            let points = &self.doc.layout.points;
            let ends = |pick: fn(f32, f32) -> f32, from: f32| points.iter().fold([from; 3], |a, p| [pick(a[0], p.x), pick(a[1], p.y), pick(a[2], p.z)]);
            self.camera = Camera::framing(ends(f32::min, f32::MAX), ends(f32::max, f32::MIN));
        }
        let without = if left.is_empty() { String::new() } else { format!(" Not brought over: {}", left.join("; ")) };
        self.edited_as(result, format!("Your road is that of {} now. Ctrl+Z brings the old one back.{without}", crate::asset_browser::stage_label(stage)));
    }
}
