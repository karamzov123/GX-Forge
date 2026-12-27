//! Stage Studio: a dedicated, viewport-free workspace for authoring course-wide
//! F-Zero GX systems with plain-English explanations, 1-click presets, a live
//! 3D Animation Studio with keyframe timeline, and an interactive top-down
//! track map for placing zones, hazards, and wall sections.

use super::TrackTab;
use crate::objects::Asset;
use eframe::egui;
use gx_project::scenery::PreviewTriangle;
use gx_track::atmosphere::{VENUES, Venue};
use gx_track::layout::PlacedModel;
use gx_track::stage_studio::{
    AnimKeyframe, CourseGateDef, CourseSpawnDef, CourseVolumeDef, FogKeyframe, MotePreset,
    MovingCellDef, ObjectAnimation, SpawnKind, SpotlightColorMode, SpotlightDef, SunFlareDef,
    VolumeKind, WallFrameDef,
};

/// Active top-level workspace inside Stage Studio.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum StudioSection {
    #[default]
    AnimationStudio,
    WorldAtmosphere,
    ZonesHazardsRules,
    WallsLights,
}

impl StudioSection {
    const ALL: [StudioSection; 4] = [
        StudioSection::AnimationStudio,
        StudioSection::WorldAtmosphere,
        StudioSection::ZonesHazardsRules,
        StudioSection::WallsLights,
    ];

    fn label(self) -> &'static str {
        match self {
            StudioSection::AnimationStudio => "🎬 Animation Studio",
            StudioSection::WorldAtmosphere => "☁ World & Atmosphere",
            StudioSection::ZonesHazardsRules => "🗺 Zones, Hazards & Rules",
            StudioSection::WallsLights => "〰 Walls & Show Lights",
        }
    }

    fn summary(self) -> &'static str {
        match self {
            StudioSection::AnimationStudio => {
                "Animate placed props and moving platforms with a live 3D stage, 60 fps keyframe timeline, lap rules, and scrolling textures."
            }
            StudioSection::WorldAtmosphere => {
                "Control the sky, distance fog, animated fog transitions, rain & floating particles, and separate track vs. racer lighting."
            }
            StudioSection::ZonesHazardsRules => {
                "Click on your track map to place tunnel darkness, fog zones, animation triggers, landmines, spawners, gates, and course rules."
            }
            StudioSection::WallsLights => {
                "Customize guardrail heights or ghost-road sections along your track, and place colored spotlights and sun lens flares."
            }
        }
    }
}

/// Which target is currently open in the Animation Studio.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AnimTarget {
    Retail(usize),
    Glb(usize),
    MovingCell(usize),
}

/// Which item is selected on the Zones & Hazards track map.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MapSelection {
    Volume(usize),
    Spawn(usize),
    Gate(usize),
}

/// Interactive UI state for Stage Studio (playhead, orbit camera, selections).
#[derive(Debug, Clone)]
pub(crate) struct StudioState {
    pub anim_target: Option<AnimTarget>,
    pub playing: bool,
    pub playhead_frame: f32,
    pub last_tick_time: Option<f64>,
    pub selected_keyframe: Option<usize>,
    pub stage_yaw: f32,
    pub stage_pitch: f32,
    pub stage_zoom: f32,
    pub map_selection: Option<MapSelection>,
    pub map_place_frac: f32,
    pub map_zoom: f32,
    pub map_pan: [f32; 2],
}

impl Default for StudioState {
    fn default() -> Self {
        Self {
            anim_target: None,
            playing: true,
            playhead_frame: 0.0,
            last_tick_time: None,
            selected_keyframe: Some(0),
            stage_yaw: 0.65,
            stage_pitch: 0.35,
            stage_zoom: 1.0,
            map_selection: None,
            map_place_frac: 0.25,
            map_zoom: 1.0,
            map_pan: [0.0, 0.0],
        }
    }
}

fn studio_card(ui: &mut egui::Ui, title: &str, why: &str, body: impl FnOnce(&mut egui::Ui)) {
    let pal = crate::theme::palette(ui.ctx());
    egui::Frame::NONE
        .fill(pal.panel)
        .stroke(egui::Stroke::new(1.0_f32, pal.border))
        .corner_radius(egui::CornerRadius::same(8))
        .inner_margin(egui::Margin::same(14))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(egui::RichText::new(title).strong().size(13.5));
            if !why.is_empty() {
                ui.add(egui::Label::new(egui::RichText::new(why).small().weak()).wrap());
            }
            ui.add_space(8.0);
            body(ui);
        });
    ui.add_space(10.0);
}

fn rgb_edit(ui: &mut egui::Ui, rgb: &mut [u8; 3]) -> bool {
    let mut c = egui::Color32::from_rgb(rgb[0], rgb[1], rgb[2]);
    let changed = ui.color_edit_button_srgba(&mut c).changed();
    if changed {
        *rgb = [c.r(), c.g(), c.b()];
    }
    changed
}

fn rgba_edit(ui: &mut egui::Ui, rgba: &mut [u8; 4]) -> bool {
    let mut c = egui::Color32::from_rgba_unmultiplied(rgba[0], rgba[1], rgba[2], rgba[3]);
    let changed = ui.color_edit_button_srgba(&mut c).changed();
    if changed {
        *rgba = [c.r(), c.g(), c.b(), c.a()];
    }
    changed
}

/// Build a simple 3D platform prism for previewing Moving Collision Cells.
fn moving_cell_prism() -> Vec<PreviewTriangle> {
    let (hx, hy, hz) = (40.0_f32, 8.0_f32, 26.0_f32);
    let c = [
        [-hx, -hy, -hz], [hx, -hy, -hz], [hx, hy, -hz], [-hx, hy, -hz],
        [-hx, -hy, hz], [hx, -hy, hz], [hx, hy, hz], [-hx, hy, hz],
    ];
    let top = [95, 200, 255];
    let side = [55, 130, 185];
    let bot = [35, 70, 105];
    vec![
        ([c[3], c[2], c[6]], top), ([c[3], c[6], c[7]], top),
        ([c[0], c[5], c[1]], bot), ([c[0], c[4], c[5]], bot),
        ([c[0], c[1], c[2]], side), ([c[0], c[2], c[3]], side),
        ([c[4], c[6], c[5]], side), ([c[4], c[7], c[6]], side),
        ([c[0], c[3], c[7]], side), ([c[0], c[7], c[4]], side),
        ([c[1], c[5], c[6]], side), ([c[1], c[6], c[2]], side),
    ]
}

/// Interactive 3D object animation stage painter (drag to orbit, scroll to zoom).
fn draw_animation_stage(
    ui: &mut egui::Ui,
    state: &mut StudioState,
    mesh: &[PreviewTriangle],
    pose: &AnimKeyframe,
    wobble: bool,
    additive_glow: bool,
    uv_scroll: [f32; 2],
    playhead: f32,
    label: &str,
) {
    let desired = egui::vec2(ui.available_width(), 240.0);
    let (rect, resp) = ui.allocate_exact_size(desired, egui::Sense::click_and_drag());
    if resp.dragged() {
        state.stage_yaw += resp.drag_delta().x * 0.01;
        state.stage_pitch = (state.stage_pitch + resp.drag_delta().y * 0.01).clamp(-1.25, 1.25);
    }
    if resp.hovered() {
        let scroll = ui.input(|i| i.smooth_scroll_delta.y);
        if scroll.abs() > 0.1 {
            state.stage_zoom = (state.stage_zoom * (1.0 + scroll * 0.002)).clamp(0.35, 3.0);
        }
    }

    let p = ui.painter_at(rect);
    p.rect_filled(rect, 8.0, egui::Color32::from_rgb(14, 17, 24));

    // Compute mesh bounds for auto-framing
    let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
    for (tri, _) in mesh {
        for v in tri {
            for k in 0..3 {
                lo[k] = lo[k].min(v[k]);
                hi[k] = hi[k].max(v[k]);
            }
        }
    }
    let center = if lo[0].is_finite() {
        [(lo[0] + hi[0]) * 0.5, (lo[1] + hi[1]) * 0.5, (lo[2] + hi[2]) * 0.5]
    } else {
        [0.0; 3]
    };
    let radius = if lo[0].is_finite() {
        ((hi[0] - lo[0]).powi(2) + (hi[1] - lo[1]).powi(2) + (hi[2] - lo[2]).powi(2))
            .sqrt()
            .max(20.0)
            * 0.55
    } else {
        50.0
    };

    let (cy, sy) = (state.stage_yaw.cos(), state.stage_yaw.sin());
    let (cp, sp) = (state.stage_pitch.cos(), state.stage_pitch.sin());
    let cam_dist = (radius * 2.8) / state.stage_zoom;
    let focal = rect.height().min(rect.width()) * 0.92;

    let project = |pt: [f32; 3]| -> Option<(egui::Pos2, f32)> {
        let rx = pt[0] * cy - pt[2] * sy;
        let rz0 = pt[0] * sy + pt[2] * cy;
        let ry = pt[1] * cp - rz0 * sp;
        let rz = pt[1] * sp + rz0 * cp + cam_dist;
        if rz <= 1.0 {
            return None;
        }
        let sx = rect.center().x + (rx / rz) * focal;
        let sy = rect.center().y - (ry / rz) * focal;
        Some((egui::pos2(sx, sy), rz))
    };

    // Draw reference floor grid so translation/elevation changes are immediately obvious
    let grid_r = radius * 1.4;
    let grid_y = lo[1].min(-radius * 0.4) - center[1];
    let grid_col = egui::Color32::from_rgba_unmultiplied(110, 130, 165, 48);
    for i in -4..=4 {
        let f = i as f32 * (grid_r * 0.25);
        if let (Some((a, _)), Some((b, _))) = (project([-grid_r, grid_y, f]), project([grid_r, grid_y, f])) {
            p.line_segment([a, b], egui::Stroke::new(1.0_f32, grid_col));
        }
        if let (Some((a, _)), Some((b, _))) = (project([f, grid_y, -grid_r]), project([f, grid_y, grid_r])) {
            p.line_segment([a, b], egui::Stroke::new(1.0_f32, grid_col));
        }
    }

    // Apply animated pose + optional wobble
    let wobble_deg = if wobble { (playhead * 0.12).sin() * 8.0 } else { 0.0 };
    let (sx_a, cx_a) = (pose.rot_deg[0] + wobble_deg).to_radians().sin_cos();
    let (sy_a, cy_a) = pose.rot_deg[1].to_radians().sin_cos();
    let (sz_a, cz_a) = (pose.rot_deg[2] + wobble_deg * 0.6).to_radians().sin_cos();

    let xform = |v: [f32; 3]| -> [f32; 3] {
        let local = [
            (v[0] - center[0]) * pose.scale[0],
            (v[1] - center[1]) * pose.scale[1],
            (v[2] - center[2]) * pose.scale[2],
        ];
        let px = local[0];
        let py = cx_a * local[1] - sx_a * local[2];
        let pz = sx_a * local[1] + cx_a * local[2];
        let yx = cy_a * px + sy_a * pz;
        let yy = py;
        let yz = -sy_a * px + cy_a * pz;
        let rx = cz_a * yx - sz_a * yy;
        let ry = sz_a * yx + cz_a * yy;
        let rz = yz;
        [rx + pose.offset[0], ry + pose.offset[1], rz + pose.offset[2]]
    };

    let alpha = (pose.opacity.clamp(0.0, 1.0) * 255.0) as u8;
    if alpha > 4 {
        let mut draw_tris: Vec<(f32, [egui::Pos2; 3], egui::Color32)> = Vec::with_capacity(mesh.len().min(1800));
        let stride = (mesh.len() / 1600).max(1);
        for (tri, rgb) in mesh.iter().step_by(stride) {
            let a = xform(tri[0]);
            let b = xform(tri[1]);
            let c = xform(tri[2]);
            let (Some((pa, za)), Some((pb, zb)), Some((pc, zc))) = (project(a), project(b), project(c)) else {
                continue;
            };
            // Simple directional shading
            let e1 = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
            let e2 = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
            let n = [
                e1[1] * e2[2] - e1[2] * e2[1],
                e1[2] * e2[0] - e1[0] * e2[2],
                e1[0] * e2[1] - e1[1] * e2[0],
            ];
            let nlen = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt().max(1e-5);
            let ndl = ((n[0] * 0.4 + n[1] * 0.8 + n[2] * 0.45) / nlen).abs();
            let shade = 0.45 + 0.55 * ndl;
            let boost = if additive_glow { 1.35 } else { 1.0 };
            let col = egui::Color32::from_rgba_unmultiplied(
                (f32::from(rgb[0]) * shade * boost).clamp(0.0, 255.0) as u8,
                (f32::from(rgb[1]) * shade * boost).clamp(0.0, 255.0) as u8,
                (f32::from(rgb[2]) * shade * boost).clamp(0.0, 255.0) as u8,
                alpha,
            );
            draw_tris.push(((za + zb + zc) / 3.0, [pa, pb, pc], col));
        }
        draw_tris.sort_by(|a, b| b.0.total_cmp(&a.0));
        for (_, pts, col) in draw_tris {
            p.add(egui::Shape::convex_polygon(pts.to_vec(), col, egui::Stroke::NONE));
        }
    }

    // UV scroll flow indicator badge if active
    if uv_scroll[0].abs() > 1e-5 || uv_scroll[1].abs() > 1e-5 {
        let badge = egui::Rect::from_min_size(rect.right_top() + egui::vec2(-118.0, 8.0), egui::vec2(110.0, 24.0));
        p.rect_filled(badge, 4.0, egui::Color32::from_rgba_unmultiplied(20, 45, 70, 210));
        p.text(
            badge.center(),
            egui::Align2::CENTER_CENTER,
            format!("UV ({:+.3}, {:+.3})", uv_scroll[0], uv_scroll[1]),
            egui::FontId::monospace(10.5),
            egui::Color32::from_rgb(110, 220, 255),
        );
    }

    p.text(
        rect.left_top() + egui::vec2(10.0, 8.0),
        egui::Align2::LEFT_TOP,
        format!("{label}  ·  Drag to orbit, scroll to zoom"),
        egui::FontId::proportional(11.5),
        egui::Color32::from_gray(190),
    );
    p.rect_stroke(rect, 8.0, egui::Stroke::new(1.0_f32, egui::Color32::from_white_alpha(32)), egui::StrokeKind::Inside);
}

/// Interactive keyframe timeline scrubber with diamond markers.
fn draw_keyframe_timeline(
    ui: &mut egui::Ui,
    anim: &mut ObjectAnimation,
    playhead: &mut f32,
    selected_kf: &mut Option<usize>,
) -> bool {
    let mut changed = false;
    let dur = anim.duration();
    let desired = egui::vec2(ui.available_width(), 86.0);
    let (rect, resp) = ui.allocate_exact_size(desired, egui::Sense::click_and_drag());
    let p = ui.painter_at(rect);
    p.rect_filled(rect, 6.0, egui::Color32::from_rgb(18, 21, 29));

    let pad_l = 78.0;
    let pad_r = 14.0;
    let track_l = rect.left() + pad_l;
    let track_r = (rect.right() - pad_r).max(track_l + 40.0);
    let track_w = track_r - track_l;
    let frame_to_x = |f: f32| track_l + (f / dur).clamp(0.0, 1.0) * track_w;
    let x_to_frame = |x: f32| ((x - track_l) / track_w).clamp(0.0, 1.0) * dur;

    // Ruler ticks every 30 frames (0.5 s at 60 fps)
    let ruler_h = 20.0;
    let step = if dur > 360.0 { 60.0 } else { 30.0 };
    for tick in 0..=(dur / step) as u32 {
        let f = tick as f32 * step;
        let x = frame_to_x(f);
        p.line_segment(
            [egui::pos2(x, rect.top() + 2.0), egui::pos2(x, rect.bottom() - 2.0)],
            egui::Stroke::new(1.0_f32, egui::Color32::from_white_alpha(18)),
        );
        p.text(
            egui::pos2(x + 2.0, rect.top() + 3.0),
            egui::Align2::LEFT_TOP,
            format!("{:.1}s", f / 60.0),
            egui::FontId::monospace(9.5),
            egui::Color32::from_gray(145),
        );
    }

    // Track lanes
    let lanes = [
        ("Position", egui::Color32::from_rgb(95, 210, 255)),
        ("Rotation", egui::Color32::from_rgb(255, 190, 90)),
        ("Scale / Vis", egui::Color32::from_rgb(155, 235, 130)),
    ];
    let lane_h = (rect.height() - ruler_h) / lanes.len() as f32;
    for (li, (name, col)) in lanes.iter().enumerate() {
        let y0 = rect.top() + ruler_h + li as f32 * lane_h;
        let ym = y0 + lane_h * 0.5;
        p.line_segment(
            [egui::pos2(rect.left(), y0), egui::pos2(rect.right(), y0)],
            egui::Stroke::new(1.0_f32, egui::Color32::from_white_alpha(14)),
        );
        p.text(
            egui::pos2(rect.left() + 8.0, ym),
            egui::Align2::LEFT_CENTER,
            *name,
            egui::FontId::proportional(11.0),
            *col,
        );
    }

    // Keyframe diamonds
    let mut clicked_kf = None;
    if resp.clicked()
        && let Some(pos) = resp.interact_pointer_pos()
    {
        for (i, kf) in anim.keyframes.iter().enumerate() {
            let x = frame_to_x(kf.frame);
            if (pos.x - x).abs() <= 8.0 && pos.y >= rect.top() + ruler_h {
                clicked_kf = Some(i);
                break;
            }
        }
    }
    if let Some(i) = clicked_kf {
        *selected_kf = Some(i);
        *playhead = anim.keyframes[i].frame;
    } else if (resp.clicked() || resp.dragged())
        && let Some(pos) = resp.interact_pointer_pos()
        && pos.x >= track_l - 6.0 {
            *playhead = x_to_frame(pos.x).round();
        }

    for (i, kf) in anim.keyframes.iter().enumerate() {
        let x = frame_to_x(kf.frame);
        let sel = *selected_kf == Some(i);
        for (li, (_, col)) in lanes.iter().enumerate() {
            let ym = rect.top() + ruler_h + (li as f32 + 0.5) * lane_h;
            let r = if sel { 5.5 } else { 4.2 };
            let diamond = vec![
                egui::pos2(x, ym - r),
                egui::pos2(x + r, ym),
                egui::pos2(x, ym + r),
                egui::pos2(x - r, ym),
            ];
            let fill = if sel { egui::Color32::WHITE } else { *col };
            p.add(egui::Shape::convex_polygon(diamond, fill, egui::Stroke::new(1.0_f32, egui::Color32::BLACK)));
        }
    }

    // Playhead line
    let px = frame_to_x(*playhead);
    p.line_segment(
        [egui::pos2(px, rect.top()), egui::pos2(px, rect.bottom())],
        egui::Stroke::new(2.0_f32, egui::Color32::from_rgb(255, 95, 110)),
    );
    p.rect_stroke(rect, 6.0, egui::Stroke::new(1.0_f32, egui::Color32::from_white_alpha(28)), egui::StrokeKind::Inside);
    changed |= false;
    changed
}

/// Shaded sphere preview for Course vs. Racer lighting.
fn draw_light_sphere(ui: &mut egui::Ui, label: &str, dir: [f32; 3], light_rgb: [u8; 3], amb_rgb: [u8; 3]) {
    ui.vertical(|ui| {
        let (rect, _) = ui.allocate_exact_size(egui::vec2(78.0, 78.0), egui::Sense::hover());
        let p = ui.painter_at(rect);
        p.rect_filled(rect, 8.0, egui::Color32::from_rgb(14, 17, 24));
        let len = (dir[0] * dir[0] + dir[1] * dir[1] + dir[2] * dir[2]).sqrt().max(1e-4);
        let (lx, ly, lz) = (-dir[0] / len, -dir[1] / len, -dir[2] / len);
        let (cx, cy, r, step) = (rect.center().x, rect.center().y, 28.0_f32, 4.0_f32);
        let mut py = -r;
        while py <= r {
            let mut px = -r;
            while px <= r {
                let d2 = px * px + py * py;
                if d2 <= r * r {
                    let (nx, ny, nz) = (px / r, -py / r, (1.0 - d2 / (r * r)).max(0.0).sqrt());
                    let ndl = (nx * lx + ny * ly + nz * lz).max(0.0);
                    let spec = ndl.powi(8) * 0.35;
                    let c = |a: u8, l: u8| (f32::from(a) * 0.55 + f32::from(l) * ndl * 0.85 + 255.0 * spec).clamp(0.0, 255.0) as u8;
                    p.rect_filled(
                        egui::Rect::from_center_size(egui::pos2(cx + px, cy + py), egui::vec2(step + 0.5, step + 0.5)),
                        0.0,
                        egui::Color32::from_rgb(c(amb_rgb[0], light_rgb[0]), c(amb_rgb[1], light_rgb[1]), c(amb_rgb[2], light_rgb[2])),
                    );
                }
                px += step;
            }
            py += step;
        }
        p.circle_stroke(rect.center(), r, egui::Stroke::new(1.0_f32, egui::Color32::from_white_alpha(38)));
        ui.label(egui::RichText::new(label).small());
    });
}

/// Believable live sky + fog + perspective highway + realistic particles preview.
fn draw_sky_weather_preview(
    ui: &mut egui::Ui,
    zenith: [u8; 3],
    horizon: [u8; 3],
    fog_rgb: [u8; 3],
    fog_start: f32,
    fog_end: f32,
    weather: &gx_track::stage_studio::WeatherConfig,
    spotlights: &[SpotlightDef],
) {
    let desired = egui::vec2(ui.available_width(), 220.0);
    let (rect, _) = ui.allocate_exact_size(desired, egui::Sense::hover());
    let p = ui.painter_at(rect);
    let lerp_rgb = |a: [u8; 3], b: [u8; 3], t: f32| -> egui::Color32 {
        let t = t.clamp(0.0, 1.0);
        egui::Color32::from_rgb(
            (f32::from(a[0]) + (f32::from(b[0]) - f32::from(a[0])) * t) as u8,
            (f32::from(a[1]) + (f32::from(b[1]) - f32::from(a[1])) * t) as u8,
            (f32::from(a[2]) + (f32::from(b[2]) - f32::from(a[2])) * t) as u8,
        )
    };

    // 1. Smooth 24-band sky gradient + ground abyss
    let horizon_y = rect.top() + rect.height() * 0.54;
    let sky_bands = 24usize;
    let band_h = (horizon_y - rect.top()) / sky_bands as f32;
    for i in 0..sky_bands {
        let t = i as f32 / (sky_bands - 1) as f32;
        let col = lerp_rgb(zenith, horizon, t.powf(1.35));
        let y0 = rect.top() + i as f32 * band_h;
        p.rect_filled(egui::Rect::from_min_max(egui::pos2(rect.left(), y0), egui::pos2(rect.right(), y0 + band_h + 1.0)), 0.0, col);
    }
    let ground_bands = 14usize;
    let g_band_h = (rect.bottom() - horizon_y) / ground_bands as f32;
    let deep_ground = [
        (f32::from(horizon[0]) * 0.22) as u8,
        (f32::from(horizon[1]) * 0.24) as u8,
        (f32::from(horizon[2]) * 0.30) as u8,
    ];
    for i in 0..ground_bands {
        let t = i as f32 / (ground_bands - 1) as f32;
        let col = lerp_rgb(fog_rgb, deep_ground, t.powf(0.8));
        let y0 = horizon_y + i as f32 * g_band_h;
        p.rect_filled(egui::Rect::from_min_max(egui::pos2(rect.left(), y0), egui::pos2(rect.right(), y0 + g_band_h + 1.0)), 0.0, col);
    }

    // 2. Soft sun/moon halo + distant skyline silhouette
    let sun_pos = egui::pos2(rect.left() + rect.width() * 0.72, rect.top() + rect.height() * 0.28);
    for (r, a) in [(48.0, 18u8), (28.0, 34), (14.0, 75), (6.5, 165)] {
        p.circle_filled(sun_pos, r, egui::Color32::from_rgba_unmultiplied(255, 245, 220, a));
    }
    let sil_col = lerp_rgb(deep_ground, fog_rgb, 0.55);
    let towers = [
        (0.05, 0.09, 26.0), (0.11, 0.16, 44.0), (0.17, 0.22, 18.0), (0.24, 0.28, 36.0),
        (0.62, 0.67, 30.0), (0.69, 0.75, 48.0), (0.78, 0.84, 24.0), (0.87, 0.93, 38.0),
    ];
    for (x0, x1, h) in towers {
        let tr = egui::Rect::from_min_max(
            egui::pos2(rect.left() + rect.width() * x0, horizon_y - h),
            egui::pos2(rect.left() + rect.width() * x1, horizon_y + 2.0),
        );
        p.rect_filled(tr, 1.0, sil_col);
    }

    // 3. Perspective F-Zero highway with fog-blended slices, lane dashes, and glowing energy rails
    let cx = rect.center().x;
    let fog_density = (1.0 - ((fog_end - fog_start).max(200.0) / 22000.0)).clamp(0.15, 0.92);
    let slices = 18usize;
    let base_deck = if spotlights.is_empty() { [36u8, 42, 54] } else { [20, 24, 34] };
    let rail_base = [85u8, 195, 255];
    let t = ui.input(|i| i.time) as f32;
    for s in 0..slices {
        let u0 = s as f32 / slices as f32;
        let u1 = (s + 1) as f32 / slices as f32;
        let y0 = horizon_y + u0 * u0 * (rect.bottom() - horizon_y);
        let y1 = horizon_y + u1 * u1 * (rect.bottom() - horizon_y);
        let w0 = 8.0 + u0 * u0 * (rect.width() * 0.34);
        let w1 = 8.0 + u1 * u1 * (rect.width() * 0.34);
        let fog_f = ((1.0 - u0).powf(1.6) * fog_density).clamp(0.0, 0.95);
        let deck_col = lerp_rgb(base_deck, fog_rgb, fog_f);
        let quad = vec![
            egui::pos2(cx - w0, y0),
            egui::pos2(cx + w0, y0),
            egui::pos2(cx + w1, y1 + 0.5),
            egui::pos2(cx - w1, y1 + 0.5),
        ];
        p.add(egui::Shape::convex_polygon(quad, deck_col, egui::Stroke::NONE));
        let rail_col = lerp_rgb(rail_base, fog_rgb, fog_f * 0.75);
        let rail_w = 1.0 + u1 * 2.2;
        p.line_segment([egui::pos2(cx - w0, y0), egui::pos2(cx - w1, y1)], egui::Stroke::new(rail_w, rail_col));
        p.line_segment([egui::pos2(cx + w0, y0), egui::pos2(cx + w1, y1)], egui::Stroke::new(rail_w, rail_col));
        if ((s as f32 + (t * 8.0)) as i32) % 3 == 0 {
            let dash_col = lerp_rgb([235, 240, 255], fog_rgb, fog_f);
            p.line_segment([egui::pos2(cx, y0), egui::pos2(cx, y1)], egui::Stroke::new(1.0 + u1 * 1.4, dash_col));
        }
    }

    // 4. Spotlight glow pools on the highway when spotlights are configured
    for (idx, sp) in spotlights.iter().take(4).enumerate() {
        let rgb = match sp.color_mode {
            SpotlightColorMode::White => [255, 250, 225],
            SpotlightColorMode::Red => [255, 85, 85],
            SpotlightColorMode::Blue => [90, 175, 255],
            SpotlightColorMode::ColorCycle => {
                let h = (t * 1.4 + idx as f32 * 1.6).sin() * 0.5 + 0.5;
                [(255.0 * h) as u8, 120, (255.0 * (1.0 - h)) as u8]
            }
        };
        let u = 0.35 + (idx as f32 * 0.18).min(0.55);
        let sy = horizon_y + u * (rect.bottom() - horizon_y);
        let sx = cx + ((idx as f32 - 1.5) * 26.0) * u;
        let r = (22.0 + u * 26.0) * sp.intensity.clamp(0.4, 1.8);
        p.circle_filled(egui::pos2(sx, sy), r, egui::Color32::from_rgba_unmultiplied(rgb[0], rgb[1], rgb[2], 55));
        p.circle_filled(egui::pos2(sx, sy), r * 0.45, egui::Color32::from_rgba_unmultiplied(rgb[0], rgb[1], rgb[2], 110));
    }

    // 5. Realistic multi-layer weather particles
    if weather.rain_enabled {
        let count = (weather.rain_density / 6).clamp(18, 120);
        for i in 0..count {
            let fi = i as f32;
            let depth = 0.45 + ((i % 3) as f32) * 0.32; // 3 parallax layers
            let speed = weather.rain_speed * (120.0 + depth * 180.0);
            let x = rect.left() + ((fi * 79.13 + t * 28.0 * depth * weather.rain_speed).rem_euclid(rect.width()));
            let y = rect.top() + ((fi * 43.7 + t * speed).rem_euclid(rect.height()));
            let len = 9.0 + depth * 14.0;
            let tail = egui::Color32::from_rgba_unmultiplied(
                weather.rain_end_color[0], weather.rain_end_color[1], weather.rain_end_color[2],
                (f32::from(weather.rain_end_color[3].max(45)) * depth) as u8,
            );
            let head = egui::Color32::from_rgba_unmultiplied(
                weather.rain_start_color[0], weather.rain_start_color[1], weather.rain_start_color[2],
                (f32::from(weather.rain_start_color[3].max(110)) * depth).min(240.0) as u8,
            );
            let mid = egui::pos2(x - len * 0.14, y + len * 0.55);
            p.line_segment([egui::pos2(x, y), mid], egui::Stroke::new(0.8 * depth, tail));
            p.line_segment([mid, egui::pos2(x - len * 0.26, y + len)], egui::Stroke::new(1.35 * depth, head));
            // Subtle road splash glint near bottom
            if y > horizon_y + 18.0 && (i % 7 == 0) {
                p.circle_stroke(egui::pos2(x - len * 0.26, y + len), 2.2 * depth, egui::Stroke::new(0.8_f32, tail));
            }
        }
    }

    match weather.mote_preset {
        MotePreset::None => {}
        MotePreset::Snow => {
            for i in 0..56 {
                let fi = i as f32;
                let depth = 0.45 + ((i % 3) as f32) * 0.3;
                let x = rect.left() + (fi * 61.3 + (t * 1.4 + fi * 0.7).sin() * 18.0 * depth).rem_euclid(rect.width());
                let y = rect.top() + (fi * 37.9 + t * 28.0 * depth).rem_euclid(rect.height());
                let r = 1.4 + depth * 1.9;
                p.circle_filled(egui::pos2(x, y), r * 1.9, egui::Color32::from_rgba_unmultiplied(weather.mote_color[0], weather.mote_color[1], weather.mote_color[2], 45));
                p.circle_filled(egui::pos2(x, y), r, egui::Color32::from_rgba_unmultiplied(weather.mote_color[0], weather.mote_color[1], weather.mote_color[2], 210));
            }
        }
        MotePreset::Dust => {
            for i in 0..48 {
                let fi = i as f32;
                let depth = 0.5 + ((i % 3) as f32) * 0.35;
                let x = rect.left() + (fi * 83.1 + t * 115.0 * depth).rem_euclid(rect.width());
                let y = rect.top() + (fi * 29.7 + (t * 1.8 + fi).sin() * 6.0).rem_euclid(rect.height());
                let col = egui::Color32::from_rgba_unmultiplied(weather.mote_color[0], weather.mote_color[1], weather.mote_color[2], (95.0 * depth) as u8);
                p.line_segment([egui::pos2(x, y), egui::pos2(x + 12.0 * depth, y + 1.5)], egui::Stroke::new(1.5 * depth, col));
            }
        }
        MotePreset::Sparks => {
            for i in 0..34 {
                let fi = i as f32;
                let x = rect.left() + (fi * 71.7 + t * 65.0).rem_euclid(rect.width());
                let y = rect.top() + (fi * 47.3 + (t * 5.0 + fi).sin() * 24.0).rem_euclid(rect.height());
                let col = egui::Color32::from_rgb(weather.mote_color[0], weather.mote_color[1], weather.mote_color[2]);
                p.line_segment([egui::pos2(x, y), egui::pos2(x + 5.0, y - 4.0)], egui::Stroke::new(1.6_f32, col));
                p.line_segment([egui::pos2(x + 5.0, y - 4.0), egui::pos2(x + 9.0, y + 2.0)], egui::Stroke::new(1.2_f32, egui::Color32::WHITE));
            }
        }
        MotePreset::Embers => {
            for i in 0..52 {
                let fi = i as f32;
                let depth = 0.5 + ((i % 3) as f32) * 0.32;
                let x = rect.left() + (fi * 59.3 + (t * 2.1 + fi).sin() * 16.0).rem_euclid(rect.width());
                // Embers rise upward!
                let y = rect.bottom() - (fi * 33.7 + t * 38.0 * depth).rem_euclid(rect.height());
                let r = 1.3 + depth * 1.4;
                p.circle_filled(egui::pos2(x, y), r * 2.6, egui::Color32::from_rgba_unmultiplied(weather.mote_color[0], weather.mote_color[1], weather.mote_color[2], 55));
                p.circle_filled(egui::pos2(x, y), r, egui::Color32::from_rgb(255, 225, 140));
            }
        }
        MotePreset::Starlight => {
            for i in 0..64 {
                let fi = i as f32;
                let x = rect.left() + (fi * 97.3).rem_euclid(rect.width());
                let y = rect.top() + (fi * 53.1).rem_euclid((horizon_y - rect.top()).max(20.0));
                let twinkle = ((t * 3.2 + fi * 1.7).sin() * 0.5 + 0.5).powf(1.5);
                let a = (70.0 + 185.0 * twinkle) as u8;
                let col = egui::Color32::from_rgba_unmultiplied(weather.mote_color[0], weather.mote_color[1], weather.mote_color[2], a);
                let r = 1.0 + twinkle * 2.4;
                p.line_segment([egui::pos2(x - r, y), egui::pos2(x + r, y)], egui::Stroke::new(1.0_f32, col));
                p.line_segment([egui::pos2(x, y - r), egui::pos2(x, y + r)], egui::Stroke::new(1.0_f32, col));
            }
        }
    }

    p.rect_stroke(rect, 8.0, egui::Stroke::new(1.0_f32, egui::Color32::from_white_alpha(32)), egui::StrokeKind::Inside);
    if ui.ctx().input(|i| i.focused) {
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(33));
    }
}

impl TrackTab {
    /// Sample a world position along the track at fraction `frac` (`0.0..1.0`).
    fn studio_sample_pos(&self, frac: f32) -> [f32; 3] {
        if let Some(track) = &self.preview.track {
            let samples = &track.1;
            if !samples.is_empty() {
                let idx = ((frac.clamp(0.0, 0.999) * samples.len() as f32) as usize).min(samples.len() - 1);
                return samples[idx].centre;
            }
        }
        self.doc
            .layout
            .points
            .first()
            .map(|p| [p.x, p.y, p.z])
            .unwrap_or([0.0, 0.0, 0.0])
    }

    /// Gather track 2D XZ outline points for the interactive top-down Studio map.
    fn studio_track_outline(&self) -> Vec<[f32; 3]> {
        if let Some(track) = &self.preview.track {
            let samples = &track.1;
            if !samples.is_empty() {
                let step = (samples.len() / 160).max(1);
                return samples.iter().step_by(step).map(|s| s.centre).collect();
            }
        }
        self.doc.layout.points.iter().map(|p| [p.x, p.y, p.z]).collect()
    }

    /// Paint an expansive, zoomable/pannable terrain-colored top-down track map
    /// plus a synchronized Elevation Profile strip underneath.
    fn draw_studio_track_map(&mut self, ui: &mut egui::Ui, show_walls: bool) -> Option<([f32; 3], f32)> {
        let outline = self.studio_track_outline();
        let mut clicked_out: Option<([f32; 3], f32)> = None;

        ui.horizontal(|ui| {
            ui.weak(format!("Zoom: {:.1}×", self.studio_state.map_zoom));
            if ui.small_button("+").clicked() {
                self.studio_state.map_zoom = (self.studio_state.map_zoom * 1.25).min(6.0);
            }
            if ui.small_button("−").clicked() {
                self.studio_state.map_zoom = (self.studio_state.map_zoom / 1.25).max(0.5);
            }
            if ui.small_button("Reset View").clicked() {
                self.studio_state.map_zoom = 1.0;
                self.studio_state.map_pan = [0.0, 0.0];
            }
            ui.weak("· Scroll to zoom, right-drag to pan, left-click to place");
        });
        ui.add_space(4.0);

        let desired = egui::vec2(ui.available_width(), 410.0);
        let (rect, resp) = ui.allocate_exact_size(desired, egui::Sense::click_and_drag());
        if resp.hovered() {
            let scroll = ui.input(|i| i.smooth_scroll_delta.y);
            if scroll.abs() > 0.1 {
                self.studio_state.map_zoom = (self.studio_state.map_zoom * (1.0 + scroll * 0.0025)).clamp(0.5, 6.0);
            }
        }
        if resp.dragged_by(egui::PointerButton::Secondary) || resp.dragged_by(egui::PointerButton::Middle) {
            let d = resp.drag_delta();
            self.studio_state.map_pan[0] += d.x;
            self.studio_state.map_pan[1] += d.y;
        }

        let p = ui.painter_at(rect);
        p.rect_filled(rect, 8.0, egui::Color32::from_rgb(12, 15, 22));

        // Subtle coordinate grid
        let grid_col = egui::Color32::from_white_alpha(12);
        let step = 40.0_f32;
        let mut gx = rect.left() + (self.studio_state.map_pan[0].rem_euclid(step));
        while gx < rect.right() {
            p.line_segment([egui::pos2(gx, rect.top()), egui::pos2(gx, rect.bottom())], egui::Stroke::new(1.0_f32, grid_col));
            gx += step;
        }
        let mut gy = rect.top() + (self.studio_state.map_pan[1].rem_euclid(step));
        while gy < rect.bottom() {
            p.line_segment([egui::pos2(rect.left(), gy), egui::pos2(rect.right(), gy)], egui::Stroke::new(1.0_f32, grid_col));
            gy += step;
        }

        if outline.len() < 2 {
            p.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                "Build a track with at least 2 points to see the interactive terrain map",
                egui::FontId::proportional(12.0),
                egui::Color32::from_gray(150),
            );
            return None;
        }

        let (mut min_x, mut max_x, mut min_y, mut max_y, mut min_z, mut max_z) =
            (f32::MAX, f32::MIN, f32::MAX, f32::MIN, f32::MAX, f32::MIN);
        for pt in &outline {
            min_x = min_x.min(pt[0]);
            max_x = max_x.max(pt[0]);
            min_y = min_y.min(pt[1]);
            max_y = max_y.max(pt[1]);
            min_z = min_z.min(pt[2]);
            max_z = max_z.max(pt[2]);
        }
        let span_x = (max_x - min_x).max(100.0);
        let span_z = (max_z - min_z).max(100.0);
        let y_span = (max_y - min_y).max(1.0);
        let base_scale = ((rect.width() - 64.0) / span_x).min((rect.height() - 64.0) / span_z);
        let scale = base_scale * self.studio_state.map_zoom;
        let cx = (min_x + max_x) * 0.5;
        let cz = (min_z + max_z) * 0.5;
        let pan = self.studio_state.map_pan;
        let to_screen = |wx: f32, wz: f32| -> egui::Pos2 {
            egui::pos2(
                rect.center().x + pan[0] + (wx - cx) * scale,
                rect.center().y + pan[1] + (wz - cz) * scale,
            )
        };

        // Elevation-to-color helper: low = deep teal-blue, mid = cyan-slate, high = warm gold
        let elev_color = |y: f32| -> egui::Color32 {
            let t = ((y - min_y) / y_span).clamp(0.0, 1.0);
            if t < 0.5 {
                let u = t * 2.0;
                egui::Color32::from_rgb(
                    (42.0 + 48.0 * u) as u8,
                    (115.0 + 85.0 * u) as u8,
                    (190.0 + 35.0 * u) as u8,
                )
            } else {
                let u = (t - 0.5) * 2.0;
                egui::Color32::from_rgb(
                    (90.0 + 165.0 * u) as u8,
                    (200.0 - 25.0 * u) as u8,
                    (225.0 - 155.0 * u) as u8,
                )
            }
        };

        let road_px = (self.doc.layout.width * scale).clamp(5.0, 26.0);
        let n = outline.len();
        let seg_count = if self.doc.layout.open { n - 1 } else { n };

        // 1. Road dark casing + terrain elevation-colored deck segments
        for i in 0..seg_count {
            let a = outline[i];
            let b = outline[(i + 1) % n];
            let pa = to_screen(a[0], a[2]);
            let pb = to_screen(b[0], b[2]);
            p.line_segment([pa, pb], egui::Stroke::new(road_px + 3.0, egui::Color32::from_rgb(28, 34, 46)));
        }
        for i in 0..seg_count {
            let a = outline[i];
            let b = outline[(i + 1) % n];
            let pa = to_screen(a[0], a[2]);
            let pb = to_screen(b[0], b[2]);
            let mid_y = (a[1] + b[1]) * 0.5;
            p.line_segment([pa, pb], egui::Stroke::new(road_px, elev_color(mid_y)));
        }

        // 2. Direction chevrons + elevation badges every ~12% along lap
        let step_mark = (n / 8).max(1);
        for i in (0..n).step_by(step_mark) {
            let a = outline[i];
            let b = outline[(i + 1) % n];
            let pa = to_screen(a[0], a[2]);
            let pb = to_screen(b[0], b[2]);
            let dir = (pb - pa).normalized();
            if dir.length_sq() > 0.5 {
                let perp = egui::vec2(-dir.y, dir.x);
                let tip = pa + dir * 6.0;
                p.line_segment([tip, pa - dir * 2.0 + perp * 4.0], egui::Stroke::new(1.4_f32, egui::Color32::from_white_alpha(180)));
                p.line_segment([tip, pa - dir * 2.0 - perp * 4.0], egui::Stroke::new(1.4_f32, egui::Color32::from_white_alpha(180)));
            }
            if i > 0 && y_span > 5.0 {
                p.text(
                    pa + egui::vec2(8.0, -8.0),
                    egui::Align2::LEFT_BOTTOM,
                    format!("{:+.0}", a[1]),
                    egui::FontId::monospace(9.0),
                    egui::Color32::from_white_alpha(165),
                );
            }
        }

        // 3. Tube sections & pads overlays (so terrain features are obvious!)
        let lap_len = self.preview.track.as_ref().and_then(|t| t.1.last().map(|s| s.distance)).unwrap_or(1000.0).max(1.0);
        for sec in self.doc.layout.sections.iter().filter(|s| !s.hidden) {
            let i0 = ((sec.from / lap_len).clamp(0.0, 1.0) * (n - 1) as f32) as usize;
            let i1 = ((sec.to / lap_len).clamp(0.0, 1.0) * (n - 1) as f32) as usize;
            let (lo, hi) = if i0 <= i1 { (i0, i1) } else { (i1, i0) };
            let pts: Vec<egui::Pos2> = outline[lo..=hi].iter().map(|pt| to_screen(pt[0], pt[2])).collect();
            if pts.len() >= 2 {
                p.add(egui::Shape::line(pts, egui::Stroke::new(road_px + 6.0, egui::Color32::from_rgba_unmultiplied(165, 110, 255, 90))));
            }
        }
        for dash in self.doc.layout.effects.dash.iter().filter(|d| !d.hidden) {
            let pt = self.studio_sample_pos((dash.at / lap_len).clamp(0.0, 0.999));
            p.circle_filled(to_screen(pt[0], pt[2]), 3.5, egui::Color32::from_rgb(80, 245, 255));
        }
        for rec in &self.doc.layout.effects.recover {
            let i0 = ((rec.from / lap_len).clamp(0.0, 1.0) * (n - 1) as f32) as usize;
            let i1 = ((rec.to / lap_len).clamp(0.0, 1.0) * (n - 1) as f32) as usize;
            let (lo, hi) = if i0 <= i1 { (i0, i1) } else { (i1, i0) };
            let pts: Vec<egui::Pos2> = outline[lo..=hi].iter().map(|pt| to_screen(pt[0], pt[2])).collect();
            if pts.len() >= 2 {
                p.add(egui::Shape::line(pts, egui::Stroke::new(road_px * 0.55, egui::Color32::from_rgb(255, 105, 180))));
            }
        }

        // Start/Finish marker
        let start_pt = to_screen(outline[0][0], outline[0][2]);
        p.circle_filled(start_pt, 5.5, egui::Color32::from_rgb(90, 235, 130));
        p.text(start_pt + egui::vec2(8.0, -6.0), egui::Align2::LEFT_TOP, "START", egui::FontId::monospace(10.0), egui::Color32::from_rgb(90, 235, 130));

        // 4. Placed Studio overlays (Walls/Spotlights OR Volumes/Spawners/Gates/Mines)
        let studio = &self.doc.layout.studio;
        if show_walls {
            for wf in &studio.wall_frames {
                let a = ((wf.start_frac.clamp(0.0, 1.0) * (n - 1) as f32) as usize).min(n - 1);
                let b = ((wf.end_frac.clamp(0.0, 1.0) * (n - 1) as f32) as usize).min(n - 1);
                let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
                let seg: Vec<egui::Pos2> = outline[lo..=hi].iter().map(|pt| to_screen(pt[0], pt[2])).collect();
                if seg.len() >= 2 {
                    let col = if wf.no_collision { egui::Color32::from_rgb(200, 120, 255) } else { egui::Color32::from_rgb(255, 195, 80) };
                    p.add(egui::Shape::line(seg, egui::Stroke::new(road_px + 4.0, col)));
                }
            }
            for sp in &studio.spotlights {
                let pos = to_screen(sp.position[0], sp.position[2]);
                let rad = (sp.radius * scale).clamp(8.0, 72.0);
                p.circle_filled(pos, rad, egui::Color32::from_rgba_unmultiplied(255, 240, 130, 48));
                p.circle_stroke(pos, rad, egui::Stroke::new(1.5_f32, egui::Color32::from_rgb(255, 235, 110)));
                p.circle_filled(pos, 4.0, egui::Color32::WHITE);
            }
        } else {
            for (i, v) in studio.volumes.iter().enumerate() {
                let pos = to_screen(v.position[0], v.position[2]);
                let col = if v.kind == VolumeKind::Trigger {
                    egui::Color32::from_rgb(190, 115, 255)
                } else if v.dark {
                    egui::Color32::from_rgb(95, 165, 255)
                } else {
                    egui::Color32::from_rgb(100, 225, 210)
                };
                let sel = self.studio_state.map_selection == Some(MapSelection::Volume(i));
                let w = (v.size[0] * scale).clamp(16.0, 120.0);
                let h = (v.size[2] * scale).clamp(16.0, 120.0);
                let r = egui::Rect::from_center_size(pos, egui::vec2(w, h));
                p.rect_filled(r, 4.0, egui::Color32::from_rgba_unmultiplied(col.r(), col.g(), col.b(), 85));
                p.rect_stroke(r, 4.0, egui::Stroke::new(if sel { 2.0_f32 } else { 1.2_f32 }, if sel { egui::Color32::WHITE } else { col }), egui::StrokeKind::Outside);
                p.text(pos, egui::Align2::CENTER_CENTER, &v.name, egui::FontId::proportional(9.5), egui::Color32::WHITE);
            }
            for (i, sp) in studio.spawns.iter().enumerate() {
                let pos = to_screen(sp.position[0], sp.position[2]);
                let sel = self.studio_state.map_selection == Some(MapSelection::Spawn(i));
                p.circle_filled(pos, 5.5, egui::Color32::from_rgb(255, 175, 70));
                if sel { p.circle_stroke(pos, 8.5, egui::Stroke::new(1.5_f32, egui::Color32::WHITE)); }
            }
            for (i, g) in studio.gates.iter().enumerate() {
                let pos = to_screen(g.position[0], g.position[2]);
                let sel = self.studio_state.map_selection == Some(MapSelection::Gate(i));
                p.circle_filled(pos, 6.0, egui::Color32::from_rgb(95, 235, 155));
                if sel { p.circle_stroke(pos, 9.0, egui::Stroke::new(1.5_f32, egui::Color32::WHITE)); }
            }
            for m in self.doc.layout.retail_scenery.iter().filter(|m| m.behavior.landmine) {
                p.circle_filled(to_screen(m.position[0], m.position[2]), 4.0, egui::Color32::from_rgb(255, 85, 85));
            }
        }

        // Placement cursor ring
        let cursor_world = self.studio_sample_pos(self.studio_state.map_place_frac);
        let cursor_screen = to_screen(cursor_world[0], cursor_world[2]);
        p.circle_stroke(cursor_screen, 10.0, egui::Stroke::new(2.0_f32, egui::Color32::from_rgb(255, 230, 90)));

        // Elevation color legend in top-right corner
        p.text(
            rect.right_top() + egui::vec2(-10.0, 8.0),
            egui::Align2::RIGHT_TOP,
            format!("Elevation: Low {:.0} (Blue) → High {:.0} (Gold)", min_y, max_y),
            egui::FontId::monospace(9.5),
            egui::Color32::from_gray(185),
        );

        // Hover readout
        if let Some(hover) = resp.hover_pos() {
            let mut best = (0usize, f32::MAX);
            for (i, pt) in outline.iter().enumerate() {
                let d = to_screen(pt[0], pt[2]).distance(hover);
                if d < best.1 { best = (i, d); }
            }
            let pt = outline[best.0];
            let frac = best.0 as f32 / (n - 1).max(1) as f32;
            p.text(
                rect.left_bottom() + egui::vec2(10.0, -8.0),
                egui::Align2::LEFT_BOTTOM,
                format!("Lap {:.1}% · Pos ({:.0}, Y={:.0}, {:.0})", frac * 100.0, pt[0], pt[1], pt[2]),
                egui::FontId::monospace(10.5),
                egui::Color32::from_rgb(230, 235, 245),
            );
            if resp.clicked() {
                clicked_out = Some((pt, frac));
            }
        }
        p.rect_stroke(rect, 8.0, egui::Stroke::new(1.0_f32, egui::Color32::from_white_alpha(30)), egui::StrokeKind::Inside);

        // 5. Synchronized Elevation Profile Strip underneath (clickable!)
        ui.add_space(6.0);
        let (prof_rect, prof_resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 84.0), egui::Sense::click_and_drag());
        let pp = ui.painter_at(prof_rect);
        pp.rect_filled(prof_rect, 6.0, egui::Color32::from_rgb(14, 17, 24));
        let prof_pts: Vec<egui::Pos2> = outline
            .iter()
            .enumerate()
            .map(|(i, pt)| {
                let u = i as f32 / (n - 1).max(1) as f32;
                let v = 1.0 - ((pt[1] - min_y) / y_span).clamp(0.0, 1.0);
                egui::pos2(
                    prof_rect.left() + 8.0 + u * (prof_rect.width() - 16.0),
                    prof_rect.top() + 14.0 + v * (prof_rect.height() - 24.0),
                )
            })
            .collect();
        if prof_pts.len() >= 2 {
            for w in prof_pts.windows(2) {
                let mid_y = min_y + (1.0 - ((w[0].y - prof_rect.top() - 14.0) / (prof_rect.height() - 24.0).max(1.0))) * y_span;
                pp.line_segment([w[0], w[1]], egui::Stroke::new(2.2_f32, elev_color(mid_y)));
            }
        }
        let cx_prof = prof_rect.left() + 8.0 + self.studio_state.map_place_frac.clamp(0.0, 1.0) * (prof_rect.width() - 16.0);
        pp.line_segment(
            [egui::pos2(cx_prof, prof_rect.top()), egui::pos2(cx_prof, prof_rect.bottom())],
            egui::Stroke::new(2.0_f32, egui::Color32::from_rgb(255, 230, 90)),
        );
        pp.text(
            prof_rect.left_top() + egui::vec2(8.0, 3.0),
            egui::Align2::LEFT_TOP,
            format!("Elevation Profile (0% → 100%) · Min {:.0} / Max {:.0} · Click to jump to hills or valleys", min_y, max_y),
            egui::FontId::proportional(10.0),
            egui::Color32::from_gray(165),
        );
        pp.rect_stroke(prof_rect, 6.0, egui::Stroke::new(1.0_f32, egui::Color32::from_white_alpha(28)), egui::StrokeKind::Inside);
        if (prof_resp.clicked() || prof_resp.dragged())
            && let Some(pos) = prof_resp.interact_pointer_pos()
        {
            let frac = ((pos.x - (prof_rect.left() + 8.0)) / (prof_rect.width() - 16.0).max(1.0)).clamp(0.0, 1.0);
            let idx = ((frac * (n - 1) as f32).round() as usize).min(n - 1);
            clicked_out = Some((outline[idx], frac));
        }

        clicked_out
    }

    /// Main entry point for the redesigned Stage Studio view.
    pub(super) fn show_studio_view(&mut self, ctx: &egui::Context) {
        let pal = crate::theme::palette(ctx);

        // Left navigation rail
        egui::SidePanel::left("stage_studio_nav")
            .resizable(false)
            .exact_width(225.0)
            .frame(
                egui::Frame::NONE
                    .fill(pal.panel)
                    .stroke(egui::Stroke::new(1.0_f32, pal.border))
                    .inner_margin(egui::Margin::same(12)),
            )
            .show(ctx, |ui| {
                ui.label(egui::RichText::new("🎬 STAGE STUDIO").strong().size(15.0));
                ui.weak(egui::RichText::new("Course-wide visuals, animation & rules").small());
                ui.add_space(10.0);

                for section in StudioSection::ALL {
                    let selected = self.studio_section == section;
                    if ui
                        .add_sized(
                            [ui.available_width(), 32.0],
                            egui::Button::selectable(selected, egui::RichText::new(section.label()).size(12.5)),
                        )
                        .clicked()
                    {
                        self.studio_section = section;
                    }
                    ui.add_space(4.0);
                }

                ui.add_space(12.0);
                ui.separator();
                ui.add_space(8.0);
                if ui
                    .add_sized([ui.available_width(), 28.0], egui::Button::new("↩ Back to 3D Track"))
                    .clicked()
                {
                    self.studio_open = false;
                }
            });

        // Main Studio workspace
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(pal.bg).inner_margin(egui::Margin::same(16)))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.heading(self.studio_section.label());
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let (cup, name) = gx_track::courses::course_name(self.slot).unwrap_or(("", "Custom Slot"));
                        ui.weak(format!("Slot {:02} · {name} ({cup})", self.slot));
                    });
                });
                ui.add(egui::Label::new(egui::RichText::new(self.studio_section.summary()).weak()).wrap());
                ui.add_space(10.0);

                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| match self.studio_section {
                    StudioSection::AnimationStudio => self.studio_animation_workspace(ui),
                    StudioSection::WorldAtmosphere => self.studio_world_atmosphere(ui),
                    StudioSection::ZonesHazardsRules => self.studio_zones_hazards_rules(ui),
                    StudioSection::WallsLights => self.studio_walls_lights(ui),
                });
            });
    }

    // -------------------------------------------------------------------------
    // 1. ANIMATION STUDIO
    // -------------------------------------------------------------------------
    fn studio_animation_workspace(&mut self, ui: &mut egui::Ui) {
        // Auto-select first available object if none selected
        if self.studio_state.anim_target.is_none() {
            if !self.doc.layout.retail_scenery.is_empty() {
                self.studio_state.anim_target = Some(AnimTarget::Retail(0));
            } else if !self.doc.layout.scenery.is_empty() {
                self.studio_state.anim_target = Some(AnimTarget::Glb(0));
            } else if !self.doc.layout.studio.moving_cells.is_empty() {
                self.studio_state.anim_target = Some(AnimTarget::MovingCell(0));
            }
        }

        // Advance playhead at 60 fps while playing (paused when window unfocused to save CPU).
        let focused = ui.ctx().input(|i| i.focused);
        let now = ui.input(|i| i.time);
        if self.studio_state.playing && focused {
            if let Some(prev) = self.studio_state.last_tick_time {
                let dt = (now - prev).clamp(0.0, 0.1) as f32;
                self.studio_state.playhead_frame += dt * 60.0;
            }
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(16));
        }
        self.studio_state.last_tick_time = Some(now);

        ui.columns(2, |cols| {
            // LEFT COLUMN: Object picker + Live 3D Stage + Timeline
            let left = &mut cols[0];
            studio_card(
                left,
                "1. Pick an Object or Moving Platform to Animate",
                "Select any prop placed in Decorate mode, or create a Moving Platform Cell that carries racers.",
                |ui| {
                    ui.horizontal_wrapped(|ui| {
                        for (i, m) in self.doc.layout.retail_scenery.iter().enumerate() {
                            let sel = self.studio_state.anim_target == Some(AnimTarget::Retail(i));
                            let mark = if m.behavior.animation.enabled || m.behavior.has_uv_scroll() || m.behavior.wobbles { "● " } else { "" };
                            if ui.selectable_label(sel, format!("{mark}#{i} {}", m.model)).clicked() {
                                self.studio_state.anim_target = Some(AnimTarget::Retail(i));
                                self.studio_state.selected_keyframe = Some(0);
                            }
                        }
                        for (i, s) in self.doc.layout.scenery.iter().enumerate() {
                            let sel = self.studio_state.anim_target == Some(AnimTarget::Glb(i));
                            if ui.selectable_label(sel, format!("GLB #{i} {}", s.model)).clicked() {
                                self.studio_state.anim_target = Some(AnimTarget::Glb(i));
                                self.studio_state.selected_keyframe = Some(0);
                            }
                        }
                        for (i, c) in self.doc.layout.studio.moving_cells.iter().enumerate() {
                            let sel = self.studio_state.anim_target == Some(AnimTarget::MovingCell(i));
                            if ui.selectable_label(sel, format!("▦ {}", c.name)).clicked() {
                                self.studio_state.anim_target = Some(AnimTarget::MovingCell(i));
                            }
                        }
                        if ui.button("+ New Moving Platform").clicked() {
                            let mut st = self.doc.layout.studio.clone();
                            let idx = st.moving_cells.len();
                            st.moving_cells.push(MovingCellDef {
                                name: format!("Moving Bridge {}", idx + 1),
                                position: self.studio_sample_pos(0.35),
                                amplitude: [0.0, 28.0, 0.0],
                                period_frames: 180.0,
                                rot_deg_per_sec: [0.0; 3],
                                no_repeat: false,
                            });
                            let _ = self.doc.set_studio(st);
                            self.studio_state.anim_target = Some(AnimTarget::MovingCell(idx));
                        }
                    });
                },
            );

            // Resolve active preview mesh + pose
            let prism = moving_cell_prism();
            match self.studio_state.anim_target {
                Some(AnimTarget::Retail(idx)) if idx < self.doc.layout.retail_scenery.len() => {
                    let mut item = self.doc.layout.retail_scenery[idx].clone();
                    let dur = item.behavior.animation.duration();
                    self.studio_state.playhead_frame = self.studio_state.playhead_frame.rem_euclid(dur);
                    let pose = item.behavior.animation.sample(self.studio_state.playhead_frame);
                    let asset = Asset::Retail { stage: item.stage, model: item.model.clone() };
                    let mesh: &[PreviewTriangle] = self.meshes.get(&asset).map(|m| m.as_slice()).unwrap_or(&prism);

                    let playhead = self.studio_state.playhead_frame;
                    draw_animation_stage(
                        left,
                        &mut self.studio_state,
                        mesh,
                        &pose,
                        item.behavior.wobbles,
                        item.behavior.additive_glow,
                        item.behavior.uv_scroll,
                        playhead,
                        &item.model,
                    );
                    left.add_space(8.0);

                    // Playback transport & timeline
                    let mut changed = false;
                    studio_card(
                        left,
                        "2. Animation Timeline (60 fps)",
                        "Click anywhere on the timeline to scrub, or click a diamond to edit that keyframe.",
                        |ui| {
                            ui.horizontal_wrapped(|ui| {
                                if ui.button(if self.studio_state.playing { "⏸ Pause" } else { "▶ Play" }).clicked() {
                                    self.studio_state.playing = !self.studio_state.playing;
                                }
                                if ui.button("⏮ 0").clicked() {
                                    self.studio_state.playhead_frame = 0.0;
                                }
                                ui.monospace(format!(
                                    "Frame {:.0} / {:.0} ({:.2}s)",
                                    self.studio_state.playhead_frame,
                                    dur,
                                    self.studio_state.playhead_frame / 60.0
                                ));
                                ui.separator();
                                changed |= ui.checkbox(&mut item.behavior.animation.enabled, "Enable Keyframes").changed();
                                changed |= ui.checkbox(&mut item.behavior.animation.looping, "Loop").changed();
                                changed |= ui
                                    .add(egui::DragValue::new(&mut item.behavior.animation.duration_frames).speed(5.0).range(15.0..=3600.0).prefix("Len ").suffix(" f"))
                                    .changed();
                            });
                            ui.add_space(4.0);
                            draw_keyframe_timeline(
                                ui,
                                &mut item.behavior.animation,
                                &mut self.studio_state.playhead_frame,
                                &mut self.studio_state.selected_keyframe,
                            );
                            ui.add_space(6.0);
                            ui.horizontal_wrapped(|ui| {
                                if ui.button("+ Add Keyframe at Playhead").clicked() {
                                    let mut kf = item.behavior.animation.sample(self.studio_state.playhead_frame);
                                    kf.frame = self.studio_state.playhead_frame.round();
                                    item.behavior.animation.enabled = true;
                                    item.behavior.animation.keyframes.push(kf);
                                    self.studio_state.selected_keyframe = Some(item.behavior.animation.keyframes.len() - 1);
                                    changed = true;
                                }
                                ui.weak("1-Click Presets:");
                                if ui.small_button("Hover Bob").clicked() {
                                    item.behavior.animation = ObjectAnimation {
                                        enabled: true,
                                        duration_frames: 120.0,
                                        looping: true,
                                        keyframes: vec![
                                            AnimKeyframe { frame: 0.0, ..Default::default() },
                                            AnimKeyframe { frame: 60.0, offset: [0.0, 24.0, 0.0], ..Default::default() },
                                            AnimKeyframe { frame: 120.0, ..Default::default() },
                                        ],
                                    };
                                    self.studio_state.selected_keyframe = Some(1);
                                    changed = true;
                                }
                                if ui.small_button("Spin 360°").clicked() {
                                    item.behavior.animation = ObjectAnimation {
                                        enabled: true,
                                        duration_frames: 180.0,
                                        looping: true,
                                        keyframes: vec![
                                            AnimKeyframe { frame: 0.0, rot_deg: [0.0, 0.0, 0.0], ..Default::default() },
                                            AnimKeyframe { frame: 180.0, rot_deg: [0.0, 360.0, 0.0], ..Default::default() },
                                        ],
                                    };
                                    self.studio_state.selected_keyframe = Some(1);
                                    changed = true;
                                }
                                if ui.small_button("Swing Gate").clicked() {
                                    item.behavior.animation = ObjectAnimation {
                                        enabled: true,
                                        duration_frames: 150.0,
                                        looping: true,
                                        keyframes: vec![
                                            AnimKeyframe { frame: 0.0, rot_deg: [0.0, 0.0, -35.0], ..Default::default() },
                                            AnimKeyframe { frame: 75.0, rot_deg: [0.0, 0.0, 35.0], ..Default::default() },
                                            AnimKeyframe { frame: 150.0, rot_deg: [0.0, 0.0, -35.0], ..Default::default() },
                                        ],
                                    };
                                    self.studio_state.selected_keyframe = Some(1);
                                    changed = true;
                                }
                                if ui.small_button("Pulse Size").clicked() {
                                    item.behavior.animation = ObjectAnimation {
                                        enabled: true,
                                        duration_frames: 90.0,
                                        looping: true,
                                        keyframes: vec![
                                            AnimKeyframe { frame: 0.0, scale: [1.0; 3], ..Default::default() },
                                            AnimKeyframe { frame: 45.0, scale: [1.35; 3], ..Default::default() },
                                            AnimKeyframe { frame: 90.0, scale: [1.0; 3], ..Default::default() },
                                        ],
                                    };
                                    self.studio_state.selected_keyframe = Some(1);
                                    changed = true;
                                }
                            });
                        },
                    );

                    // RIGHT COLUMN: Selected Keyframe Editor + Plain-English Behaviors
                    let right = &mut cols[1];
                    if let Some(kfi) = self.studio_state.selected_keyframe
                        && kfi < item.behavior.animation.keyframes.len()
                    {
                        studio_card(
                            right,
                            &format!("3. Edit Keyframe #{} (at {:.2}s)", kfi + 1, item.behavior.animation.keyframes[kfi].frame / 60.0),
                            "Adjust how far this object moves, rotates, scales, or fades at this point in time.",
                            |ui| {
                                let kf = &mut item.behavior.animation.keyframes[kfi];
                                egui::Grid::new("kf_edit_grid").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
                                    ui.label("Time (Frame)");
                                    changed |= ui.add(egui::DragValue::new(&mut kf.frame).speed(1.0).range(0.0..=dur).suffix(" f")).changed();
                                    ui.end_row();
                                    ui.label("Move Offset");
                                    ui.horizontal(|ui| {
                                        for (a, p) in ["X ", "Y ", "Z "].into_iter().enumerate() {
                                            changed |= ui.add(egui::DragValue::new(&mut kf.offset[a]).speed(1.0).prefix(p)).changed();
                                        }
                                    });
                                    ui.end_row();
                                    ui.label("Rotate (°)");
                                    ui.horizontal(|ui| {
                                        for (a, p) in ["Pitch ", "Yaw ", "Roll "].into_iter().enumerate() {
                                            changed |= ui.add(egui::DragValue::new(&mut kf.rot_deg[a]).speed(1.0).prefix(p)).changed();
                                        }
                                    });
                                    ui.end_row();
                                    ui.label("Scale");
                                    ui.horizontal(|ui| {
                                        for (a, p) in ["X ", "Y ", "Z "].into_iter().enumerate() {
                                            changed |= ui.add(egui::DragValue::new(&mut kf.scale[a]).speed(0.02).range(0.05..=10.0).prefix(p)).changed();
                                        }
                                    });
                                    ui.end_row();
                                    ui.label("Opacity");
                                    changed |= ui.add(egui::Slider::new(&mut kf.opacity, 0.0..=1.0)).changed();
                                    ui.end_row();
                                });
                                ui.add_space(4.0);
                                if ui.small_button("🗑 Delete This Keyframe").clicked() {
                                    item.behavior.animation.keyframes.remove(kfi);
                                    self.studio_state.selected_keyframe = None;
                                    changed = true;
                                }
                            },
                        );
                    }

                    studio_card(
                        right,
                        "4. In-Game Behavior, Laps & Surface Scroll",
                        "Choose how this object interacts with racers and which laps it appears on.",
                        |ui| {
                            ui.horizontal_wrapped(|ui| {
                                changed |= ui.checkbox(&mut item.behavior.solid, "Solid Obstacle")
                                    .on_hover_text("Racers collide with this object instead of passing through it").changed();
                                changed |= ui.checkbox(&mut item.behavior.landmine, "Explosive Landmine")
                                    .on_hover_text("Detonates on contact and turns into a burning hazard").changed();
                                changed |= ui.checkbox(&mut item.behavior.billboard, "Always Face Camera")
                                    .on_hover_text("Rotates to face the player camera (great for signs, flares, and sprites)").changed();
                                changed |= ui.checkbox(&mut item.behavior.wobbles, "Gentle Wobble")
                                    .on_hover_text("Adds an automatic engine sway without needing keyframes").changed();
                                changed |= ui.checkbox(&mut item.behavior.additive_glow, "Neon Additive Glow")
                                    .on_hover_text("Renders brightly over the background like holograms or energy beams").changed();
                            });
                            ui.add_space(6.0);
                            ui.horizontal(|ui| {
                                ui.strong("Visible on Laps:");
                                for lap in 0..3u8 {
                                    let bit = 1u8 << lap;
                                    let on = (item.behavior.lap_mask & bit) != 0;
                                    if ui.selectable_label(on, format!("Lap {}", lap + 1)).clicked() {
                                        let next = item.behavior.lap_mask ^ bit;
                                        item.behavior.lap_mask = if next == 0 { 0x7 } else { next };
                                        changed = true;
                                    }
                                }
                                ui.weak("(Uncheck Lap 1–2 for a Final-Lap surprise!)");
                            });
                            ui.add_space(6.0);
                            ui.horizontal(|ui| {
                                ui.strong("Texture Scroll:");
                                changed |= ui.add(egui::DragValue::new(&mut item.behavior.uv_scroll[0]).speed(0.002).prefix("U ")).changed();
                                changed |= ui.add(egui::DragValue::new(&mut item.behavior.uv_scroll[1]).speed(0.002).prefix("V ")).changed();
                                ui.weak("Scrolls the texture (waterfalls, conveyors, neon signs)");
                            });
                            ui.add_space(6.0);
                            ui.horizontal(|ui| {
                                ui.strong("Trigger Channel:");
                                let mut uses_trig = item.behavior.trigger_channel.is_some();
                                if ui.checkbox(&mut uses_trig, "Wait for Trigger Zone").changed() {
                                    item.behavior.trigger_channel = uses_trig.then_some(0);
                                    changed = true;
                                }
                                if let Some(ch) = &mut item.behavior.trigger_channel {
                                    changed |= ui.add(egui::DragValue::new(ch).range(0..=15).prefix("CH ")).changed();
                                }
                            });
                        },
                    );

                    if changed {
                        let _ = self.doc.set_retail_scenery(idx, item);
                    }
                }
                Some(AnimTarget::MovingCell(idx)) if idx < self.doc.layout.studio.moving_cells.len() => {
                    let mut studio = self.doc.layout.studio.clone();
                    let cell = &mut studio.moving_cells[idx];
                    let period = cell.period_frames.max(10.0);
                    let phase = (self.studio_state.playhead_frame / period) * std::f32::consts::TAU;
                    let pose = AnimKeyframe {
                        frame: self.studio_state.playhead_frame,
                        offset: [cell.amplitude[0] * phase.sin(), cell.amplitude[1] * phase.sin(), cell.amplitude[2] * phase.sin()],
                        rot_deg: [
                            cell.rot_deg_per_sec[0] * self.studio_state.playhead_frame / 60.0,
                            cell.rot_deg_per_sec[1] * self.studio_state.playhead_frame / 60.0,
                            cell.rot_deg_per_sec[2] * self.studio_state.playhead_frame / 60.0,
                        ],
                        scale: [1.0; 3],
                        opacity: 1.0,
                    };
                    let playhead = self.studio_state.playhead_frame;
                    draw_animation_stage(
                        left,
                        &mut self.studio_state,
                        &prism,
                        &pose,
                        false,
                        false,
                        [0.0, 0.0],
                        playhead,
                        &cell.name,
                    );
                    let right = &mut cols[1];
                    let mut changed = false;
                    let mut delete = false;
                    studio_card(
                        right,
                        "Moving Platform Settings",
                        "A solid collision platform that oscillates or rotates and carries machines smoothly.",
                        |ui| {
                            egui::Grid::new("moving_cell_grid").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
                                ui.label("Name");
                                changed |= ui.text_edit_singleline(&mut cell.name).changed();
                                ui.end_row();
                                ui.label("Travel Distance");
                                ui.horizontal(|ui| {
                                    for (a, p) in ["X ", "Y ", "Z "].into_iter().enumerate() {
                                        changed |= ui.add(egui::DragValue::new(&mut cell.amplitude[a]).speed(1.0).prefix(p)).changed();
                                    }
                                });
                                ui.end_row();
                                ui.label("Cycle Duration");
                                changed |= ui.add(egui::DragValue::new(&mut cell.period_frames).speed(5.0).range(15.0..=3600.0).suffix(" frames (60/s)")).changed();
                                ui.end_row();
                                ui.label("Spin (°/sec)");
                                ui.horizontal(|ui| {
                                    for (a, p) in ["X ", "Y ", "Z "].into_iter().enumerate() {
                                        changed |= ui.add(egui::DragValue::new(&mut cell.rot_deg_per_sec[a]).speed(1.0).prefix(p)).changed();
                                    }
                                });
                                ui.end_row();
                            });
                            changed |= ui.checkbox(&mut cell.no_repeat, "Play once instead of looping").changed();
                            ui.add_space(6.0);
                            if ui.small_button("🗑 Delete Moving Platform").clicked() {
                                delete = true;
                            }
                        },
                    );
                    if delete {
                        studio.moving_cells.remove(idx);
                        self.studio_state.anim_target = None;
                        let _ = self.doc.set_studio(studio);
                    } else if changed {
                        let _ = self.doc.set_studio(studio);
                    }
                }
                _ => {
                    studio_card(
                        left,
                        "Ready to Animate",
                        "Place a prop in Decorate mode (F3) or click '+ New Moving Platform' above to open it in the live 3D Animation Stage.",
                        |ui| {
                            if ui.button("Go to Decorate Mode (F3) to place props").clicked() {
                                self.studio_open = false;
                                self.set_mode(super::commands::Mode::Decorate);
                            }
                        },
                    );
                }
            }
        });
    }

    // -------------------------------------------------------------------------
    // 2. WORLD & ATMOSPHERE
    // -------------------------------------------------------------------------
    fn studio_world_atmosphere(&mut self, ui: &mut egui::Ui) {
        let mut atmo = self.doc.layout.atmosphere.clone();
        let mut atmo_changed = false;
        let mut studio = self.doc.layout.studio.clone();
        let mut studio_changed = false;
        let resolved = atmo.resolve(self.slot);

        // 1-Click Mood Presets bar
        studio_card(
            ui,
            "Quick Mood Presets",
            "Instantly configure sky, fog, rain/particles, and lighting to see how they work together—then fine-tune below.",
            |ui| {
                ui.horizontal_wrapped(|ui| {
                    if ui.button("☀ Clear Mute City Day").clicked() {
                        atmo.venue = Venue::MuteCity;
                        studio.weather = Default::default();
                        studio.lighting.custom_enabled = false;
                        atmo_changed = true;
                        studio_changed = true;
                    }
                    if ui.button("⚡ Midnight Rainstorm").clicked() {
                        atmo.venue = Venue::Lightning;
                        studio.weather.rain_enabled = true;
                        studio.weather.rain_density = 420;
                        studio.weather.rain_speed = 1.6;
                        studio.weather.mote_preset = MotePreset::Sparks;
                        atmo_changed = true;
                        studio_changed = true;
                    }
                    if ui.button("☀ Blinding Desert Dust").clicked() {
                        atmo.venue = Venue::SandOcean;
                        studio.weather.rain_enabled = false;
                        studio.weather.mote_preset = MotePreset::Dust;
                        studio.weather.mote_color = [245, 200, 140];
                        atmo_changed = true;
                        studio_changed = true;
                    }
                    if ui.button("🌋 Volcanic Embers").clicked() {
                        atmo.venue = Venue::FireField;
                        studio.weather.rain_enabled = false;
                        studio.weather.mote_preset = MotePreset::Embers;
                        studio.weather.mote_color = [255, 120, 45];
                        atmo_changed = true;
                        studio_changed = true;
                    }
                    if ui.button("🌌 Deep Space Starlight").clicked() {
                        atmo.venue = Venue::Space;
                        studio.weather.rain_enabled = false;
                        studio.weather.mote_preset = MotePreset::Starlight;
                        studio.weather.mote_color = [190, 220, 255];
                        atmo_changed = true;
                        studio_changed = true;
                    }
                });
            },
        );

        ui.columns(2, |cols| {
            // LEFT: Skybox + Weather + Lighting controls
            let left = &mut cols[0];
            studio_card(
                left,
                "Venue Skybox & Horizon",
                "Selects which F-Zero GX world backdrop and distant skyline surrounds your track.",
                |ui| {
                    ui.horizontal_wrapped(|ui| {
                        if ui.selectable_label(atmo.venue == Venue::SlotDefault, "Slot Default").clicked() {
                            atmo.venue = Venue::SlotDefault;
                            atmo_changed = true;
                        }
                        for v in VENUES {
                            if ui.selectable_label(atmo.venue == v, v.label()).clicked() {
                                atmo.venue = v;
                                atmo_changed = true;
                            }
                        }
                    });
                },
            );

            studio_card(
                left,
                "Rain & Floating Particles",
                "Adds falling rain streaks or drifting dust/snow/embers around the camera. Automatically hidden inside 'No Rain' indoor zones.",
                |ui| {
                    ui.horizontal_wrapped(|ui| {
                        studio_changed |= ui.checkbox(&mut studio.weather.rain_enabled, "Enable Rain").changed();
                        if studio.weather.rain_enabled {
                            studio_changed |= ui.add(egui::Slider::new(&mut studio.weather.rain_density, 32..=1024).text("Density")).changed();
                            studio_changed |= ui.add(egui::Slider::new(&mut studio.weather.rain_speed, 0.2..=3.0).text("Speed")).changed();
                            ui.label("Streak Color");
                            studio_changed |= rgba_edit(ui, &mut studio.weather.rain_start_color);
                        }
                    });
                    ui.add_space(6.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.label("Floating Particles:");
                        for preset in MotePreset::ALL {
                            if ui.selectable_label(studio.weather.mote_preset == preset, preset.label()).clicked() {
                                studio.weather.mote_preset = preset;
                                studio_changed = true;
                            }
                        }
                        if studio.weather.mote_preset != MotePreset::None {
                            ui.label("Tint");
                            studio_changed |= rgb_edit(ui, &mut studio.weather.mote_color);
                        }
                    });
                },
            );

            studio_card(
                left,
                "Track vs. Racer Lighting",
                "F-Zero GX lights the road and the racing machines separately—brighten racers on dark tracks so they stay readable.",
                |ui| {
                    studio_changed |= ui.checkbox(&mut studio.lighting.custom_enabled, "Use custom lighting instead of venue defaults").changed();
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        draw_light_sphere(ui, "Road & Props", studio.lighting.course_light_dir, studio.lighting.course_light_color, studio.lighting.course_ambient);
                        ui.vertical(|ui| {
                            ui.horizontal(|ui| {
                                ui.label("Sun");
                                studio_changed |= rgb_edit(ui, &mut studio.lighting.course_light_color);
                                ui.label("Shadow");
                                studio_changed |= rgb_edit(ui, &mut studio.lighting.course_ambient);
                            });
                            ui.horizontal(|ui| {
                                for (a, l) in ["X ", "Y ", "Z "].into_iter().enumerate() {
                                    studio_changed |= ui.add(egui::DragValue::new(&mut studio.lighting.course_light_dir[a]).speed(0.05).range(-1.0..=1.0).prefix(l)).changed();
                                }
                            });
                        });
                    });
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        draw_light_sphere(ui, "Racers", studio.lighting.car_light_dir, studio.lighting.car_light_color, studio.lighting.car_ambient);
                        ui.vertical(|ui| {
                            ui.horizontal(|ui| {
                                ui.label("Key");
                                studio_changed |= rgb_edit(ui, &mut studio.lighting.car_light_color);
                                ui.label("Ambient");
                                studio_changed |= rgb_edit(ui, &mut studio.lighting.car_ambient);
                            });
                            ui.horizontal(|ui| {
                                for (a, l) in ["X ", "Y ", "Z "].into_iter().enumerate() {
                                    studio_changed |= ui.add(egui::DragValue::new(&mut studio.lighting.car_light_dir[a]).speed(0.05).range(-1.0..=1.0).prefix(l)).changed();
                                }
                            });
                        });
                    });
                },
            );

            // RIGHT: Live Horizon Preview + Animated Fog Curves
            let right = &mut cols[1];
            studio_card(
                right,
                "Live Atmosphere Preview",
                "Real-time preview of your venue sky, horizon fog tint, and active rain/particles.",
                |ui| {
                    draw_sky_weather_preview(
                        ui,
                        resolved.sky_zenith,
                        resolved.sky_horizon,
                        resolved.fog_color,
                        resolved.fog_start,
                        resolved.fog_end,
                        &studio.weather,
                        &studio.spotlights,
                    );
                },
            );

            studio_card(
                right,
                "Animated Distance Fog",
                "Shift fog color and visibility over time (for storms rolling in, day-to-night transitions, or pulsing atmosphere).",
                |ui| {
                    ui.horizontal_wrapped(|ui| {
                        studio_changed |= ui.checkbox(&mut studio.fog_curves.enabled, "Animate Fog").changed();
                        ui.separator();
                        ui.label("Falloff:");
                        for (code, name) in [(2u8, "Linear"), (4, "Smooth (Exp)"), (5, "Dense (Exp2)")] {
                            if ui.selectable_label(studio.fog_curves.fog_type == code, name).clicked() {
                                studio.fog_curves.fog_type = code;
                                studio_changed = true;
                            }
                        }
                        if ui.button("+ Add Fog Key").clicked() {
                            let next_f = studio.fog_curves.keyframes.last().map_or(0.0, |k| k.frame + 180.0);
                            studio.fog_curves.keyframes.push(FogKeyframe {
                                frame: next_f,
                                start: resolved.fog_start,
                                end: resolved.fog_end,
                                color: resolved.fog_color,
                            });
                            studio.fog_curves.enabled = true;
                            studio_changed = true;
                        }
                    });
                    ui.add_space(6.0);
                    let mut remove_idx = None;
                    for (i, kf) in studio.fog_curves.keyframes.iter_mut().enumerate() {
                        ui.horizontal_wrapped(|ui| {
                            ui.weak(format!("#{} ({:.1}s)", i + 1, kf.frame / 60.0));
                            studio_changed |= ui.add(egui::DragValue::new(&mut kf.frame).speed(5.0).range(0.0..=36000.0).prefix("Frame ")).changed();
                            studio_changed |= ui.add(egui::DragValue::new(&mut kf.start).speed(25.0).range(0.0..=50000.0).prefix("Near ")).changed();
                            studio_changed |= ui.add(egui::DragValue::new(&mut kf.end).speed(50.0).range(100.0..=100000.0).prefix("Far ")).changed();
                            studio_changed |= rgb_edit(ui, &mut kf.color);
                            if ui.small_button("✖").clicked() {
                                remove_idx = Some(i);
                            }
                        });
                    }
                    if let Some(i) = remove_idx {
                        studio.fog_curves.keyframes.remove(i);
                        studio_changed = true;
                    }
                },
            );
        });

        if atmo_changed {
            let _ = self.doc.set_atmosphere_live(atmo);
        }
        if studio_changed {
            let _ = self.doc.set_studio_live(studio);
        }
    }

    // -------------------------------------------------------------------------
    // 3. ZONES, HAZARDS & RULES (WITH INTERACTIVE TRACK MAP)
    // -------------------------------------------------------------------------
    fn studio_zones_hazards_rules(&mut self, ui: &mut egui::Ui) {
        let mut studio = self.doc.layout.studio.clone();
        let mut changed = false;

        ui.columns(2, |cols| {
            // LEFT COLUMN: Quick-place buttons + Course Rules + Active list
            let left = &mut cols[0];
            studio_card(
                left,
                "Place on Track (at yellow ring on the map →)",
                "Click anywhere on the track map on the right, or drag the track % slider, then click what you want to place there.",
                |ui| {
                    ui.add(egui::Slider::new(&mut self.studio_state.map_place_frac, 0.0..=1.0).text("Track Position").custom_formatter(|v, _| format!("{:.0}%", v * 100.0)));
                    ui.add_space(6.0);
                    let pos = self.studio_sample_pos(self.studio_state.map_place_frac);
                    ui.horizontal_wrapped(|ui| {
                        if ui.button("🌑 + Tunnel Dark Zone").on_hover_text("Darkens machines & blocks rain inside tunnels").clicked() {
                            let idx = studio.volumes.len();
                            studio.volumes.push(CourseVolumeDef {
                                name: format!("Tunnel Zone {}", idx + 1),
                                kind: VolumeKind::Effect,
                                position: pos,
                                angles_deg: [0.0; 3],
                                size: [140.0, 80.0, 300.0],
                                dark: true,
                                area_fog: false,
                                no_motes: true,
                                trigger_channels: 0,
                            });
                            self.studio_state.map_selection = Some(MapSelection::Volume(idx));
                            changed = true;
                        }
                        if ui.button("☁ + Secondary Fog Zone").on_hover_text("Transitions into a localized fog bank when driving through").clicked() {
                            let idx = studio.volumes.len();
                            studio.volumes.push(CourseVolumeDef {
                                name: format!("Fog Bank {}", idx + 1),
                                kind: VolumeKind::Effect,
                                position: pos,
                                angles_deg: [0.0; 3],
                                size: [200.0, 120.0, 360.0],
                                dark: false,
                                area_fog: true,
                                no_motes: false,
                                trigger_channels: 0,
                            });
                            self.studio_state.map_selection = Some(MapSelection::Volume(idx));
                            changed = true;
                        }
                        if ui.button("⚡ + Animation Trigger").on_hover_text("Fires any Animation Studio object listening on this channel when a racer enters").clicked() {
                            let idx = studio.volumes.len();
                            studio.volumes.push(CourseVolumeDef {
                                name: format!("Trigger {}", idx + 1),
                                kind: VolumeKind::Trigger,
                                position: pos,
                                angles_deg: [0.0; 3],
                                size: [160.0, 80.0, 120.0],
                                dark: false,
                                area_fog: false,
                                no_motes: false,
                                trigger_channels: 1,
                            });
                            self.studio_state.map_selection = Some(MapSelection::Volume(idx));
                            changed = true;
                        }
                        if ui.button("💣 + 5-Landmine Strip").on_hover_text("Places 5 explosive mines across the road at this point").clicked() {
                            for k in 0..5 {
                                let mut p = self.studio_sample_pos((self.studio_state.map_place_frac + k as f32 * 0.01).min(0.99));
                                p[0] += (k as f32 - 2.0) * 14.0;
                                let mut item = PlacedModel {
                                    stage: 1,
                                    model: "C01_MINE01".into(),
                                    position: p,
                                    yaw: 0.0,
                                    pitch: 0.0,
                                    roll: 0.0,
                                    scale: 1.0,
                                    scale_xyz: None,
                                    behavior: Default::default(),
                                    hidden: false,
                                };
                                item.behavior.solid = true;
                                item.behavior.landmine = true;
                                let _ = self.doc.add_retail_scenery(item);
                            }
                            self.status = "Placed 5 explosive landmines on track".into();
                        }
                        if ui.button("💨 + Smoke Plume").clicked() {
                            let idx = studio.spawns.len();
                            studio.spawns.push(CourseSpawnDef {
                                name: format!("Smoke {}", idx + 1),
                                kind: SpawnKind::Smoke,
                                position: pos,
                                angles_deg: [0.0; 3],
                                scale: [1.0; 3],
                            });
                            self.studio_state.map_selection = Some(MapSelection::Spawn(idx));
                            changed = true;
                        }
                        if ui.button("🔋 + Energy Capsule").clicked() {
                            let idx = studio.spawns.len();
                            studio.spawns.push(CourseSpawnDef {
                                name: format!("E-Tank {}", idx + 1),
                                kind: SpawnKind::ETank,
                                position: pos,
                                angles_deg: [0.0; 3],
                                scale: [1.0; 3],
                            });
                            self.studio_state.map_selection = Some(MapSelection::Spawn(idx));
                            changed = true;
                        }
                        if ui.button("🏁 + Sprint Gate").clicked() {
                            let idx = studio.gates.len();
                            studio.gates.push(CourseGateDef {
                                name: format!("Gate {}", idx + 1),
                                position: pos,
                                angles_deg: [0.0; 3],
                                width: 120.0,
                                height: 60.0,
                                round: idx as u32 + 1,
                            });
                            self.studio_state.map_selection = Some(MapSelection::Gate(idx));
                            changed = true;
                        }
                    });
                },
            );

            // Course Rules
            let lowest_y = self.doc.layout.points.iter().map(|p| p.y).fold(f32::INFINITY, f32::min);
            let eff_min_y = studio.rules.min_y_override.unwrap_or(if lowest_y.is_finite() { lowest_y } else { 0.0 });
            studio_card(
                left,
                "Course Rules & Fall-Off Safety Floor",
                "Controls whether the course loops or ends as a point-to-point sprint, and how far a racer can fall before retiring.",
                |ui| {
                    changed |= ui.checkbox(&mut studio.rules.point_to_point_open, "Point-to-Point Course (does not loop back to start)").changed();
                    ui.horizontal_wrapped(|ui| {
                        changed |= ui.checkbox(&mut studio.rules.auto_min_y, "Auto-fit fall-off floor to lowest track dip").changed();
                        let mut manual = studio.rules.min_y_override.is_some();
                        if ui.checkbox(&mut manual, "Manual Y:").changed() {
                            studio.rules.min_y_override = manual.then_some(eff_min_y);
                            changed = true;
                        }
                        if let Some(v) = &mut studio.rules.min_y_override {
                            changed |= ui.add(egui::DragValue::new(v).speed(10.0)).changed();
                        }
                    });
                    ui.weak(format!("Racers retire when falling below Y = {:.0} (floor − 900 units).", eff_min_y - 900.0));
                },
            );

            // Placed Zones / Spawners / Gates Inspector
            studio_card(
                left,
                "Placed Zones, Spawners & Gates",
                "Click any item to highlight it on the map and edit its size or behavior.",
                |ui| {
                    if studio.volumes.is_empty() && studio.spawns.is_empty() && studio.gates.is_empty() {
                        ui.weak("Nothing placed yet—use the buttons above to add your first zone, hazard, or gate.");
                    }
                    let mut del_vol = None;
                    for (i, v) in studio.volumes.iter_mut().enumerate() {
                        let sel = self.studio_state.map_selection == Some(MapSelection::Volume(i));
                        ui.group(|ui| {
                            ui.horizontal(|ui| {
                                if ui.selectable_label(sel, format!("📦 {}", v.name)).clicked() {
                                    self.studio_state.map_selection = Some(MapSelection::Volume(i));
                                }
                                changed |= ui.text_edit_singleline(&mut v.name).changed();
                                if ui.small_button("✖").clicked() {
                                    del_vol = Some(i);
                                }
                            });
                            if sel {
                                ui.horizontal_wrapped(|ui| {
                                    ui.label("Box Size:");
                                    for (a, l) in ["W ", "H ", "D "].into_iter().enumerate() {
                                        changed |= ui.add(egui::DragValue::new(&mut v.size[a]).speed(2.0).range(10.0..=20000.0).prefix(l)).changed();
                                    }
                                });
                                ui.horizontal_wrapped(|ui| {
                                    changed |= ui.checkbox(&mut v.dark, "Darken Machines").changed();
                                    changed |= ui.checkbox(&mut v.area_fog, "Area Fog").changed();
                                    changed |= ui.checkbox(&mut v.no_motes, "Block Rain/Particles").changed();
                                });
                                if v.kind == VolumeKind::Trigger {
                                    ui.horizontal_wrapped(|ui| {
                                        ui.label("Fires Channels:");
                                        for ch in 0..8u16 {
                                            let on = (v.trigger_channels & (1 << ch)) != 0;
                                            if ui.selectable_label(on, format!("CH{ch}")).clicked() {
                                                v.trigger_channels ^= 1 << ch;
                                                changed = true;
                                            }
                                        }
                                    });
                                }
                            }
                        });
                    }
                    if let Some(i) = del_vol {
                        studio.volumes.remove(i);
                        self.studio_state.map_selection = None;
                        changed = true;
                    }

                    let mut del_sp = None;
                    for (i, sp) in studio.spawns.iter_mut().enumerate() {
                        ui.horizontal(|ui| {
                            let sel = self.studio_state.map_selection == Some(MapSelection::Spawn(i));
                            if ui.selectable_label(sel, format!("✨ {}", sp.kind.label())).clicked() {
                                self.studio_state.map_selection = Some(MapSelection::Spawn(i));
                            }
                            changed |= ui.text_edit_singleline(&mut sp.name).changed();
                            if ui.small_button("✖").clicked() {
                                del_sp = Some(i);
                            }
                        });
                    }
                    if let Some(i) = del_sp {
                        studio.spawns.remove(i);
                        changed = true;
                    }

                    let mut del_gate = None;
                    for (i, g) in studio.gates.iter_mut().enumerate() {
                        ui.horizontal(|ui| {
                            let sel = self.studio_state.map_selection == Some(MapSelection::Gate(i));
                            if ui.selectable_label(sel, "🏁 Gate").clicked() {
                                self.studio_state.map_selection = Some(MapSelection::Gate(i));
                            }
                            changed |= ui.text_edit_singleline(&mut g.name).changed();
                            changed |= ui.add(egui::DragValue::new(&mut g.width).speed(2.0).prefix("W ")).changed();
                            changed |= ui.add(egui::DragValue::new(&mut g.height).speed(2.0).prefix("H ")).changed();
                            if ui.small_button("✖").clicked() {
                                del_gate = Some(i);
                            }
                        });
                    }
                    if let Some(i) = del_gate {
                        studio.gates.remove(i);
                        changed = true;
                    }
                },
            );

            // RIGHT COLUMN: Interactive Top-Down Track Map
            let right = &mut cols[1];
            studio_card(
                right,
                "Interactive Track Map",
                "Blue = Tunnel/Fog · Purple = Trigger · Red = Landmines · Orange = Spawner · Green = Gate.",
                |ui| {
                    if let Some((clicked_pos, frac)) = self.draw_studio_track_map(ui, false) {
                        self.studio_state.map_place_frac = frac;
                        // If an item is selected, also offer quick reposition
                        match self.studio_state.map_selection {
                            Some(MapSelection::Volume(i)) if i < studio.volumes.len() => {
                                studio.volumes[i].position = clicked_pos;
                                changed = true;
                            }
                            Some(MapSelection::Spawn(i)) if i < studio.spawns.len() => {
                                studio.spawns[i].position = clicked_pos;
                                changed = true;
                            }
                            Some(MapSelection::Gate(i)) if i < studio.gates.len() => {
                                studio.gates[i].position = clicked_pos;
                                changed = true;
                            }
                            _ => {}
                        }
                    }
                },
            );
        });

        if changed {
            let _ = self.doc.set_studio(studio);
        }
    }

    // -------------------------------------------------------------------------
    // 4. WALLS & SHOW LIGHTS
    // -------------------------------------------------------------------------
    fn studio_walls_lights(&mut self, ui: &mut egui::Ui) {
        let mut studio = self.doc.layout.studio.clone();
        let mut changed = false;

        ui.columns(2, |cols| {
            let left = &mut cols[0];
            studio_card(
                left,
                "Custom Guardrail Heights & Ghost Road Sections",
                "Override left/right wall heights along any stretch of your track, or mark a visual-only 'Ghost Road' with no collision.",
                |ui| {
                    if ui.button("+ Add Wall Section").clicked() {
                        let start = self.studio_state.map_place_frac;
                        studio.wall_frames.push(WallFrameDef {
                            name: format!("Wall Stretch {}", studio.wall_frames.len() + 1),
                            start_frac: start,
                            end_frac: (start + 0.15).min(1.0),
                            left_height: Some(24.0),
                            right_height: Some(24.0),
                            no_collision: false,
                        });
                        changed = true;
                    }
                    ui.add_space(6.0);
                    let mut del = None;
                    for (i, wf) in studio.wall_frames.iter_mut().enumerate() {
                        ui.group(|ui| {
                            ui.horizontal(|ui| {
                                changed |= ui.text_edit_singleline(&mut wf.name).changed();
                                changed |= ui.checkbox(&mut wf.no_collision, "Ghost Road (No Collision)").changed();
                                if ui.small_button("✖").clicked() {
                                    del = Some(i);
                                }
                            });
                            ui.horizontal(|ui| {
                                changed |= ui.add(egui::Slider::new(&mut wf.start_frac, 0.0..=1.0).text("From")).changed();
                                changed |= ui.add(egui::Slider::new(&mut wf.end_frac, 0.0..=1.0).text("To")).changed();
                            });
                            ui.horizontal(|ui| {
                                let mut lh = wf.left_height.unwrap_or(18.0);
                                if ui.add(egui::DragValue::new(&mut lh).speed(1.0).range(0.0..=200.0).prefix("Left Wall H ")).changed() {
                                    wf.left_height = Some(lh);
                                    changed = true;
                                }
                                let mut rh = wf.right_height.unwrap_or(18.0);
                                if ui.add(egui::DragValue::new(&mut rh).speed(1.0).range(0.0..=200.0).prefix("Right Wall H ")).changed() {
                                    wf.right_height = Some(rh);
                                    changed = true;
                                }
                            });
                        });
                    }
                    if let Some(i) = del {
                        studio.wall_frames.remove(i);
                        changed = true;
                    }
                },
            );

            studio_card(
                left,
                "Dynamic Spotlights & Sun Flares",
                "Add colored/cycling stadium spotlights along the track and lens flares that glint past buildings.",
                |ui| {
                    ui.horizontal(|ui| {
                        if ui.button("🔦 + Spotlight at Map Point").clicked() {
                            studio.spotlights.push(SpotlightDef {
                                name: format!("Spotlight {}", studio.spotlights.len() + 1),
                                color_mode: SpotlightColorMode::ColorCycle,
                                position: self.studio_sample_pos(self.studio_state.map_place_frac),
                                attach_to_object: None,
                                radius: 140.0,
                                intensity: 1.0,
                            });
                            changed = true;
                        }
                        if ui.button("☀ + Sun Flare").clicked() {
                            studio.sun_flares.push(SunFlareDef {
                                name: format!("Sun Flare {}", studio.sun_flares.len() + 1),
                                position: [0.0, 2400.0, -4000.0],
                                color: [255, 240, 195],
                                intensity: 1.0,
                            });
                            changed = true;
                        }
                    });
                    ui.add_space(6.0);
                    let mut del_sp = None;
                    for (i, sp) in studio.spotlights.iter_mut().enumerate() {
                        ui.horizontal_wrapped(|ui| {
                            changed |= ui.text_edit_singleline(&mut sp.name).changed();
                            for (m, lbl) in [(SpotlightColorMode::White, "White"), (SpotlightColorMode::Red, "Red"), (SpotlightColorMode::Blue, "Blue"), (SpotlightColorMode::ColorCycle, "Rainbow")] {
                                if ui.selectable_label(sp.color_mode == m, lbl).clicked() {
                                    sp.color_mode = m;
                                    changed = true;
                                }
                            }
                            changed |= ui.add(egui::DragValue::new(&mut sp.radius).speed(5.0).prefix("Radius ")).changed();
                            if ui.small_button("✖").clicked() {
                                del_sp = Some(i);
                            }
                        });
                    }
                    if let Some(i) = del_sp {
                        studio.spotlights.remove(i);
                        changed = true;
                    }
                    let mut del_fl = None;
                    for (i, fl) in studio.sun_flares.iter_mut().enumerate() {
                        ui.horizontal_wrapped(|ui| {
                            changed |= ui.text_edit_singleline(&mut fl.name).changed();
                            changed |= rgb_edit(ui, &mut fl.color);
                            changed |= ui.add(egui::Slider::new(&mut fl.intensity, 0.1..=3.0).text("Glow")).changed();
                            if ui.small_button("✖").clicked() {
                                del_fl = Some(i);
                            }
                        });
                    }
                    if let Some(i) = del_fl {
                        studio.sun_flares.remove(i);
                        changed = true;
                    }
                },
            );

            let right = &mut cols[1];
            studio_card(
                right,
                "Wall Sections & Spotlights Map",
                "Gold = Custom Wall Height · Purple = Ghost Road (No Collision) · Yellow dots = Spotlights.",
                |ui| {
                    if let Some((_, frac)) = self.draw_studio_track_map(ui, true) {
                        self.studio_state.map_place_frac = frac;
                    }
                },
            );
        });

        if changed {
            let _ = self.doc.set_studio(studio);
        }
    }
}
