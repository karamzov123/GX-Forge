//! Rain and floating particles, drawn over the 3D view (a picture of the
//! setting: they are not in the built track yet).

use eframe::egui;
use gx_track::stage_studio::{MotePreset, WeatherConfig};

/// Whether `weather` draws anything.
pub(super) fn any(weather: &WeatherConfig) -> bool {
    weather.rain_enabled || weather.mote_preset != MotePreset::None
}

/// Draw `weather` over `rect` at `t` seconds.
pub(super) fn paint(p: &egui::Painter, rect: egui::Rect, weather: &WeatherConfig, t: f32) {
    let p = p.with_clip_rect(rect);
    // A place for each particle that shows no pattern.
    let spread = |i: f32, salt: f32| ((i * 12.9898 + salt).sin() * 43758.547).rem_euclid(1.0) * 4096.0;
    if weather.rain_enabled {
        let count = (weather.rain_density / 3).clamp(18, 240);
        for i in 0..count {
            let fi = i as f32;
            let depth = 0.45 + ((i % 3) as f32) * 0.32; // 3 parallax layers
            let speed = weather.rain_speed * (120.0 + depth * 180.0);
            let x = rect.left() + ((spread(fi, 79.13) + t * 28.0 * depth * weather.rain_speed).rem_euclid(rect.width()));
            let y = rect.top() + ((spread(fi, 43.7) + t * speed).rem_euclid(rect.height()));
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
        }
    }

    match weather.mote_preset {
        MotePreset::None => {}
        MotePreset::Snow => {
            for i in 0..56 {
                let fi = i as f32;
                let depth = 0.45 + ((i % 3) as f32) * 0.3;
                let x = rect.left() + (spread(fi, 61.3) + (t * 1.4 + fi * 0.7).sin() * 18.0 * depth).rem_euclid(rect.width());
                let y = rect.top() + (spread(fi, 37.9) + t * 28.0 * depth).rem_euclid(rect.height());
                let r = 1.4 + depth * 1.9;
                p.circle_filled(egui::pos2(x, y), r * 1.9, egui::Color32::from_rgba_unmultiplied(weather.mote_color[0], weather.mote_color[1], weather.mote_color[2], 45));
                p.circle_filled(egui::pos2(x, y), r, egui::Color32::from_rgba_unmultiplied(weather.mote_color[0], weather.mote_color[1], weather.mote_color[2], 210));
            }
        }
        MotePreset::Dust => {
            for i in 0..48 {
                let fi = i as f32;
                let depth = 0.5 + ((i % 3) as f32) * 0.35;
                let x = rect.left() + (spread(fi, 83.1) + t * 115.0 * depth).rem_euclid(rect.width());
                let y = rect.top() + (spread(fi, 29.7) + (t * 1.8 + fi).sin() * 6.0).rem_euclid(rect.height());
                let col = egui::Color32::from_rgba_unmultiplied(weather.mote_color[0], weather.mote_color[1], weather.mote_color[2], (95.0 * depth) as u8);
                p.line_segment([egui::pos2(x, y), egui::pos2(x + 12.0 * depth, y + 1.5)], egui::Stroke::new(1.5 * depth, col));
            }
        }
        MotePreset::Sparks => {
            for i in 0..34 {
                let fi = i as f32;
                let x = rect.left() + (spread(fi, 71.7) + t * 65.0).rem_euclid(rect.width());
                let y = rect.top() + (spread(fi, 47.3) + (t * 5.0 + fi).sin() * 24.0).rem_euclid(rect.height());
                let col = egui::Color32::from_rgb(weather.mote_color[0], weather.mote_color[1], weather.mote_color[2]);
                p.line_segment([egui::pos2(x, y), egui::pos2(x + 5.0, y - 4.0)], egui::Stroke::new(1.6_f32, col));
                p.line_segment([egui::pos2(x + 5.0, y - 4.0), egui::pos2(x + 9.0, y + 2.0)], egui::Stroke::new(1.2_f32, egui::Color32::WHITE));
            }
        }
        MotePreset::Embers => {
            for i in 0..52 {
                let fi = i as f32;
                let depth = 0.5 + ((i % 3) as f32) * 0.32;
                let x = rect.left() + (spread(fi, 59.3) + (t * 2.1 + fi).sin() * 16.0).rem_euclid(rect.width());
                // Embers rise upward!
                let y = rect.bottom() - (spread(fi, 33.7) + t * 38.0 * depth).rem_euclid(rect.height());
                let r = 1.3 + depth * 1.4;
                p.circle_filled(egui::pos2(x, y), r * 2.6, egui::Color32::from_rgba_unmultiplied(weather.mote_color[0], weather.mote_color[1], weather.mote_color[2], 55));
                p.circle_filled(egui::pos2(x, y), r, egui::Color32::from_rgb(255, 225, 140));
            }
        }
        MotePreset::Starlight => {
            for i in 0..64 {
                let fi = i as f32;
                let x = rect.left() + (spread(fi, 97.3)).rem_euclid(rect.width());
                let y = rect.top() + (spread(fi, 53.1)).rem_euclid((rect.height() * 0.5).max(20.0));
                let twinkle = ((t * 3.2 + fi * 1.7).sin() * 0.5 + 0.5).powf(1.5);
                let a = (70.0 + 185.0 * twinkle) as u8;
                let col = egui::Color32::from_rgba_unmultiplied(weather.mote_color[0], weather.mote_color[1], weather.mote_color[2], a);
                let r = 1.0 + twinkle * 2.4;
                p.line_segment([egui::pos2(x - r, y), egui::pos2(x + r, y)], egui::Stroke::new(1.0_f32, col));
                p.line_segment([egui::pos2(x, y - r), egui::pos2(x, y + r)], egui::Stroke::new(1.0_f32, col));
            }
        }
    }
}
