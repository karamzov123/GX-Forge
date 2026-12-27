//! AI racing line (`enemy_line/lineNN.bin`) and `surface_attribute_areas`
//! generation, derived from the `fzgx` decompilation (`fn_1_C3A0C` in
//! `memcard.c` / `enemy_ctrl.c`).
//!
//! Format proven by `fzgx`:
//! - `enemy_line/line%02d.bin` is exactly **2,048 bytes (`s8[4][512]`)**:
//!   4 parallel AI racing lines × 512 longitudinal samples spaced at
//!   `track_length / 512.0` (`stcoli.c:739`).
//! - Each `s8` sample maps to normalized road width via `offset / 256.0`
//!   (`[-0.5, +0.496]`, where negative is driver's left and positive is
//!   driver's right, matching `MakePoint`).
//! - `ColiHeader+0x14` (`surface_attribute_areas`) is an array of 20-byte
//!   `LineEntry` records `{ f32 dist_start, f32 dist_end, f32 lat_start,
//!   f32 lat_end, u8 kind, u8 lane, u8 pad[2] }` terminated by a sentinel
//!   record with `dist_end <= -1.0`. `kind = 1` is recover, `kind = 3` is
//!   dash; entries with `kind != 1` guide AI targeting.

use crate::generate::{Effects, GeneratedTrack, Side, SurfaceSampler};

pub const AI_LINE_LANES: usize = 4;
pub const AI_LINE_SAMPLES: usize = 512;
pub const AI_LINE_BYTES: usize = AI_LINE_LANES * AI_LINE_SAMPLES;

/// Tunable parameters for generating the 4 parallel AI racing lines.
#[derive(Debug, Clone, Copy, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(default)]
pub struct AiLineConfig {
    /// Base normalized lateral offset (`-0.5..+0.5`) for each of the 4 lanes.
    /// Defaults match the game's built-in fallback (`[-75, -25, +25, +75] / 256`).
    pub base_lanes: [f32; AI_LINE_LANES],
    /// How strongly AI cuts toward the inside apex of corners (`0.0..0.35`).
    pub apex_strength: f32,
    /// Longitudinal window (world units) over which AI steers toward a dash plate.
    pub dash_pull_window: f32,
    /// Maximum lateral magnitude (`<= 0.48`) so AI stays clear of guardrails.
    pub edge_margin: f32,
}

impl AiLineConfig {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

impl Default for AiLineConfig {
    fn default() -> Self {
        Self {
            base_lanes: [-75.0 / 256.0, -25.0 / 256.0, 25.0 / 256.0, 75.0 / 256.0],
            apex_strength: 0.18,
            // Retail `enemy_ctrl.c:1389` (`z->start - 150.0 > prog->unk_100`) looks
            // 150.0 world units ahead for surface_attribute_areas targets.
            dash_pull_window: 150.0,
            edge_margin: 0.40,
        }
    }
}

/// A user-authored waypoint that pulls one or all AI racing lines toward a
/// chosen lateral position (`-1.0` left edge .. `+1.0` right edge) at lap
/// distance `at`, smoothly blended over `radius` world units.
#[derive(Debug, Clone, PartialEq, serde::Deserialize, serde::Serialize)]
pub struct AiLinePoint {
    /// Distance along the lap.
    pub at: f32,
    /// Target lateral position across the road (`-1.0` left .. `+1.0` right).
    pub lateral: f32,
    /// Which lane (`0..=3`) this point overrides, or `None` to shift all 4
    /// lanes together while preserving relative spacing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lane: Option<u8>,
    /// Longitudinal influence radius in world units (smoothstep falloff).
    #[serde(default = "default_ai_point_radius")]
    pub radius: f32,
}

fn default_ai_point_radius() -> f32 {
    160.0
}

/// Editable AI racing line settings stored in `layout.json` and exported into
/// `enemy_line/lineNN.bin`.
#[derive(Debug, Clone, PartialEq, Default, serde::Deserialize, serde::Serialize)]
#[serde(default)]
pub struct AiLineSettings {
    #[serde(default, skip_serializing_if = "AiLineConfig::is_default")]
    pub config: AiLineConfig,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub points: Vec<AiLinePoint>,
}

impl AiLineSettings {
    pub fn is_default(&self) -> bool {
        self.config.is_default() && self.points.is_empty()
    }
}

/// Sample a single lane (`0..AI_LINE_LANES`) of an encoded `lineNN.bin` buffer
/// at normalized lap progress `fraction` (`0.0..1.0`), returning layout lateral
/// coordinates in `[-1.0, +1.0]` (`-1` = driver's left, `+1` = driver's right).
pub fn sample_ai_lane(bytes: &[u8; AI_LINE_BYTES], lane: usize, fraction: f32) -> f32 {
    let lane = lane.min(AI_LINE_LANES - 1);
    let f = fraction.rem_euclid(1.0) * AI_LINE_SAMPLES as f32;
    let i0 = (f.floor() as usize) % AI_LINE_SAMPLES;
    let i1 = (i0 + 1) % AI_LINE_SAMPLES;
    let t = f - f.floor();
    let base = lane * AI_LINE_SAMPLES;
    let v0 = bytes[base + i0] as i8 as f32 / 128.0;
    let v1 = bytes[base + i1] as i8 as f32 / 128.0;
    v0 + (v1 - v0) * t
}

/// Generate a 2,048-byte `enemy_line/line%02d.bin` buffer for `track` and `effects`.
pub fn generate_ai_lines(
    track: &GeneratedTrack,
    effects: &Effects,
    config: &AiLineConfig,
) -> [u8; AI_LINE_BYTES] {
    let sampler = track.surface_sampler();
    let lap = track.lap_length().max(1.0);
    generate_ai_lines_from_sampler(&sampler, lap, effects, config)
}

/// Generate a 2,048-byte `enemy_line/line%02d.bin` buffer applying user-authored
/// [`AiLineSettings`] (config + manual waypoints).
pub fn generate_ai_lines_with_settings(
    track: &GeneratedTrack,
    effects: &Effects,
    settings: &AiLineSettings,
) -> [u8; AI_LINE_BYTES] {
    let sampler = track.surface_sampler();
    let lap = track.lap_length().max(1.0);
    generate_ai_lines_from_sampler_with_settings(&sampler, lap, effects, settings)
}

/// Generate a 2,048-byte `enemy_line/line%02d.bin` buffer directly from a
/// [`SurfaceSampler`] and lap length (used by both the build pipeline and the
/// editor's ghost race simulator).
pub fn generate_ai_lines_from_sampler(
    sampler: &SurfaceSampler,
    lap_length: f32,
    effects: &Effects,
    config: &AiLineConfig,
) -> [u8; AI_LINE_BYTES] {
    let settings = AiLineSettings {
        config: *config,
        points: Vec::new(),
    };
    generate_ai_lines_from_sampler_with_settings(sampler, lap_length, effects, &settings)
}

/// Generate a 2,048-byte `enemy_line/line%02d.bin` buffer directly from a
/// [`SurfaceSampler`], lap length, effects, and user-authored [`AiLineSettings`].
pub fn generate_ai_lines_from_sampler_with_settings(
    sampler: &SurfaceSampler,
    lap_length: f32,
    effects: &Effects,
    settings: &AiLineSettings,
) -> [u8; AI_LINE_BYTES] {
    let config = &settings.config;
    let lap = lap_length.max(1.0);
    let step = lap / AI_LINE_SAMPLES as f32;

    // Sample road cross-sections along the lap to compute signed horizontal turn rate.
    let mut sections = Vec::with_capacity(AI_LINE_SAMPLES);
    for i in 0..AI_LINE_SAMPLES {
        let s = ((i as f32 + 0.5) * step).min(lap);
        sections.push(
            sampler
                .cross_section(s)
                .expect("sample distance within 0..=lap"),
        );
    }
    let mut curvature = vec![0.0f32; AI_LINE_SAMPLES];
    for i in 0..AI_LINE_SAMPLES {
        let prev = &sections[(i + AI_LINE_SAMPLES - 1) % AI_LINE_SAMPLES];
        let curr = &sections[i];
        let next = &sections[(i + 1) % AI_LINE_SAMPLES];
        // Delta forward projected onto the road's right axis gives turn sign.
        let df = [
            next.forward[0] - prev.forward[0],
            next.forward[1] - prev.forward[1],
            next.forward[2] - prev.forward[2],
        ];
        let turn = df[0] * curr.right[0] + df[1] * curr.right[1] + df[2] * curr.right[2];
        // Normalize gently with tanh so hairpins saturate smoothly.
        curvature[i] = (turn * 3.5).tanh();
    }

    // Light 5-tap box smoothing on curvature so AI steering is fluid.
    let smoothed: Vec<f32> = (0..AI_LINE_SAMPLES)
        .map(|i| {
            let mut sum = 0.0f32;
            for d in -2isize..=2 {
                let idx = (i as isize + d).rem_euclid(AI_LINE_SAMPLES as isize) as usize;
                sum += curvature[idx];
            }
            sum / 5.0
        })
        .collect();

    let margin = config.edge_margin.clamp(0.05, 0.48);
    let mut out = [0u8; AI_LINE_BYTES];

    for lane in 0..AI_LINE_LANES {
        let base = config.base_lanes[lane];
        for i in 0..AI_LINE_SAMPLES {
            let s = (i as f32 + 0.5) * step;
            // Inside apex lean: `curr.right` points toward driver's left in gx-track's
            // right-handed frame, while `enemy_line` uses negative = left, positive = right.
            let mut lat = base - smoothed[i] * config.apex_strength;

            // Pull AI smoothly toward the nearest dash plate or jump plate within the pull window.
            if config.dash_pull_window > 0.0 {
                let mut best_weight = 0.0f32;
                let mut target_lat = lat;
                for dash in &effects.dash {
                    if dash.hidden {
                        continue;
                    }
                    let mut ds = (s - dash.at).abs();
                    ds = ds.min(lap - ds);
                    if ds < config.dash_pull_window {
                        let w = 1.0 - ds / config.dash_pull_window;
                        // Smoothstep weight; inner lanes commit more strongly than outer lanes.
                        let sw = w * w * (3.0 - 2.0 * w) * 0.75;
                        if sw > best_weight {
                            best_weight = sw;
                            // Layout lateral is -1..+1; enemy_line is -0.5..+0.5.
                            target_lat = dash.lateral * 0.5;
                        }
                    }
                }
                for surf in &effects.surfaces {
                    if surf.hidden || surf.layer != gx_formats::coli_layout::SURFACE_JUMP {
                        continue;
                    }
                    let mid = 0.5 * (surf.from + surf.to);
                    let mut ds = (s - mid).abs();
                    ds = ds.min(lap - ds);
                    if ds < config.dash_pull_window {
                        let w = 1.0 - ds / config.dash_pull_window;
                        let sw = w * w * (3.0 - 2.0 * w) * 0.80;
                        if sw > best_weight {
                            best_weight = sw;
                            target_lat = surf.lateral * 0.5;
                        }
                    }
                }
                if best_weight > 0.0 {
                    lat = lat * (1.0 - best_weight) + target_lat * best_weight;
                }
            }

            // Gently steer AI clear of partial-width dirt/damage hazards (`SURFACE_DIRT`, `SURFACE_DAMAGE`).
            let road_hw = sections[i].half_width.max(1.0);
            for surf in &effects.surfaces {
                if surf.hidden
                    || (surf.layer != gx_formats::coli_layout::SURFACE_DIRT
                        && surf.layer != gx_formats::coli_layout::SURFACE_DAMAGE)
                {
                    continue;
                }
                let pad = 60.0;
                if s >= surf.from - pad && s <= surf.to + pad && surf.width < road_hw * 1.4 {
                    let h_lat = surf.lateral * 0.5;
                    let h_half = (surf.width / (4.0 * road_hw)).clamp(0.05, 0.35);
                    let diff = lat - h_lat;
                    if diff.abs() < h_half + 0.08 {
                        let push_dir = if h_lat >= 0.0 { -1.0 } else { 1.0 };
                        let safe = (h_lat + push_dir * (h_half + 0.12)).clamp(-margin, margin);
                        let edge_w = if s < surf.from {
                            1.0 - (surf.from - s) / pad
                        } else if s > surf.to {
                            1.0 - (s - surf.to) / pad
                        } else {
                            1.0
                        };
                        let sw = edge_w * edge_w * (3.0 - 2.0 * edge_w) * 0.7;
                        lat = lat * (1.0 - sw) + safe * sw;
                    }
                }
            }

            // Apply user-authored AI racing line waypoints (smoothstep blend).
            if !settings.points.is_empty() {
                let mean_base =
                    config.base_lanes.iter().sum::<f32>() / AI_LINE_LANES as f32;
                let mut w_sum = 0.0f32;
                let mut target_sum = 0.0f32;
                let mut max_w = 0.0f32;
                for pt in &settings.points {
                    if let Some(l) = pt.lane
                        && l as usize != lane
                    {
                        continue;
                    }
                    let radius = pt.radius.max(10.0);
                    let mut ds = (s - pt.at.rem_euclid(lap)).abs();
                    ds = ds.min(lap - ds);
                    if ds < radius {
                        let w = 1.0 - ds / radius;
                        let sw = w * w * (3.0 - 2.0 * w);
                        let pt_target = if pt.lane.is_some() {
                            pt.lateral.clamp(-1.0, 1.0) * 0.5
                        } else {
                            pt.lateral.clamp(-1.0, 1.0) * 0.5 + (base - mean_base) * 0.45
                        };
                        w_sum += sw;
                        target_sum += pt_target * sw;
                        max_w = max_w.max(sw);
                    }
                }
                if w_sum > 0.0 {
                    let blend = max_w.clamp(0.0, 1.0);
                    lat = lat * (1.0 - blend) + (target_sum / w_sum) * blend;
                }
            }

            let clamped = lat.clamp(-margin, margin);
            let encoded = (clamped * 256.0).round().clamp(-128.0, 127.0) as i8;
            out[lane * AI_LINE_SAMPLES + i] = encoded as u8;
        }
    }
    out
}

/// Build retail-format 20-byte `surface_attribute_areas` (`LineEntry`) records
/// plus the mandatory trailing sentinel (`dist_end = -1.0`), as read by
/// `fn_1_C3A0C` (`ColiHeader+0x14`), using `sampler` to compute exact road-width
/// normalized lateral spans.
pub fn generate_surface_attribute_areas_with_sampler(
    sampler: Option<&SurfaceSampler>,
    effects: &Effects,
    lap_length: f32,
) -> Vec<[u8; 20]> {
    let mut records = Vec::new();
    let emit = |records: &mut Vec<[u8; 20]>,
                start: f32,
                end: f32,
                lat_start: f32,
                lat_end: f32,
                kind: u8,
                lane: u8| {
        let mut rec = [0u8; 20];
        rec[0..4].copy_from_slice(&start.to_be_bytes());
        rec[4..8].copy_from_slice(&end.to_be_bytes());
        rec[8..12].copy_from_slice(&lat_start.to_be_bytes());
        rec[12..16].copy_from_slice(&lat_end.to_be_bytes());
        rec[16] = kind;
        rec[17] = lane;
        records.push(rec);
    };

    for dash in &effects.dash {
        if dash.hidden {
            continue;
        }
        let half_len = (dash.length * 0.5).max(1.0);
        let start = (dash.at - half_len).max(0.0);
        let end = (dash.at + half_len).min(lap_length);
        let center = (dash.lateral * 0.5).clamp(-0.45, 0.45);
        let half_w = sampler
            .and_then(|s| s.cross_section(dash.at.clamp(0.0, lap_length)))
            .map(|sec| (dash.width / (4.0 * sec.half_width.max(1.0))).clamp(0.04, 0.45))
            .unwrap_or(0.08);
        emit(
            &mut records,
            start,
            end,
            (center - half_w).max(-0.5),
            (center + half_w).min(0.5),
            3,
            0,
        );
    }

    for recover in &effects.recover {
        if recover.hidden {
            continue;
        }
        let start = recover.from.max(0.0);
        let end = recover.to.min(lap_length);
        if end <= start {
            continue;
        }
        let mid = 0.5 * (start + end);
        let norm_w = sampler
            .and_then(|s| s.cross_section(mid.clamp(0.0, lap_length)))
            .and_then(|sec| recover.width.map(|w| (w / (2.0 * sec.half_width.max(1.0))).clamp(0.08, 0.90)))
            .unwrap_or(0.20);
        if let Some(lat) = recover.lateral {
            let center = (lat * 0.5).clamp(-0.45, 0.45);
            let half = norm_w * 0.5;
            emit(
                &mut records,
                start,
                end,
                (center - half).max(-0.5),
                (center + half).min(0.5),
                1,
                0,
            );
        } else {
            match recover.side {
                Side::Left => emit(&mut records, start, end, -0.5, (-0.5 + norm_w).min(0.5), 1, 0),
                Side::Right => emit(&mut records, start, end, (0.5 - norm_w).max(-0.5), 0.5, 1, 0),
                Side::Both => {
                    emit(&mut records, start, end, -0.5, (-0.5 + norm_w).min(0.5), 1, 0);
                    emit(&mut records, start, end, (0.5 - norm_w).max(-0.5), 0.5, 1, 0);
                }
            }
        }
    }

    // Mandatory terminator record (`dist_end <= -1.0f`).
    emit(&mut records, -1.0, -1.0, 0.0, 0.0, 0, 0);
    records
}

/// Build retail-format 20-byte `surface_attribute_areas` (`LineEntry`) records
/// plus the mandatory trailing sentinel (`dist_end = -1.0`), as read by
/// `fn_1_C3A0C` (`ColiHeader+0x14`).
pub fn generate_surface_attribute_areas(effects: &Effects, lap_length: f32) -> Vec<[u8; 20]> {
    generate_surface_attribute_areas_with_sampler(None, effects, lap_length)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::generate::{DashPlate, LoopParams, RecoverStrip};

    #[test]
    fn generates_valid_2048_byte_ai_lines_and_attracts_to_dash() {
        let track = LoopParams::default().stadium().unwrap();
        let effects = Effects {
            dash: vec![DashPlate {
                at: 400.0,
                lateral: 0.6,
                length: 20.0,
                width: 20.0,
                hidden: false,
            }],
            recover: vec![RecoverStrip {
                from: 1000.0,
                to: 1400.0,
                side: Side::Both,
                lateral: None,
                width: None,
                hidden: false,
            }],
            surfaces: vec![],
        };
        let bytes = generate_ai_lines(&track, &effects, &AiLineConfig::default());
        assert_eq!(bytes.len(), AI_LINE_BYTES);

        // Verify lane ordering near start (far from dash at 400).
        let lane0 = bytes[0] as i8;
        let lane3 = bytes[3 * AI_LINE_SAMPLES] as i8;
        assert!(lane0 < lane3, "lane 0 ({lane0}) should start left of lane 3 ({lane3})");

        // At s ≈ 400 (dash at lateral +0.6 => +0.3 in enemy_line => +77),
        // even lane 0 should be pulled rightward compared to its base (-75).
        let idx = ((400.0 / track.lap_length()) * AI_LINE_SAMPLES as f32) as usize;
        let pulled = bytes[idx] as i8;
        assert!(pulled > -50, "lane 0 should pull toward right dash plate, got {pulled}");

        // Verify surface_attribute_areas ends with sentinel (-1.0).
        let areas = generate_surface_attribute_areas(&effects, track.lap_length());
        assert_eq!(areas.len(), 4); // 1 dash + 2 recover (Both) + 1 sentinel
        let last_end = f32::from_be_bytes(areas.last().unwrap()[4..8].try_into().unwrap());
        assert!(last_end <= -1.0);
    }
}
