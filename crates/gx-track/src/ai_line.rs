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

use crate::generate::{Effects, GeneratedTrack, RailSection, Rails, Side, SurfaceSampler};

pub const AI_LINE_LANES: usize = 4;
pub const AI_LINE_SAMPLES: usize = 512;
pub const AI_LINE_BYTES: usize = AI_LINE_LANES * AI_LINE_SAMPLES;

/// Says that a line has no point here: the game's racers steer for the next
/// one there is.
pub const NO_POINT: i8 = -128;

/// A jump plate this far before a gap is there to jump it.
const JUMP_REACH: f32 = 150.0;

/// A square corner: the road turns this much at least (degrees), with a radius
/// of less than this many times its half width.
const SQUARE_TURN: f32 = 50.0;
const SQUARE_RADIUS: f32 = 2.2;
/// How far before and after it racers have no point to steer for, and over
/// what length they come to its inside before that and leave it after.
const SQUARE_BEFORE: f32 = 20.0;
const SQUARE_AFTER: f32 = 20.0;
const SQUARE_GATHER: f32 = 150.0;
const SQUARE_SPREAD: f32 = 80.0;
/// How far inside, as a share of the way to the margin.
const SQUARE_INSIDE: f32 = 0.6;

/// The square corners of a road with an open edge on their outside: (from,
/// to, 1 to the right or -1), lap distances. (Along a barrier racers slide
/// round; past an open edge they fall.)
fn square_corners(sampler: &SurfaceSampler, lap: f32, rails: &[RailSection]) -> Vec<(f32, f32, f32)> {
    let step = 10.0f32;
    let count = (lap / step) as usize;
    let mut found: Vec<(f32, f32, f32)> = Vec::new();
    let mut last = sampler.cross_section(0.0);
    for k in 1..=count {
        let s = k as f32 * step;
        let next = sampler.cross_section(s);
        if let (Some(a), Some(b)) = (last, next) {
            let ([ax, ay, az], [bx, by, bz]) = (a.forward, b.forward);
            let turned = -((ay * bz - az * by) * b.up[0] + (az * bx - ax * bz) * b.up[1] + (ax * by - ay * bx) * b.up[2]);
            let turn = turned.atan2(ax * bx + ay * by + az * bz).to_degrees();
            let sharp = turn.abs() > (step / (SQUARE_RADIUS * b.half_width).max(1.0)).to_degrees();
            if sharp && !sampler.in_tube(s) && b.half_width > crate::generate::GAP_WIDTH {
                match found.last_mut() {
                    Some(corner) if s - step - corner.1 < 30.0 && corner.2 * turn > 0.0 => (corner.1, corner.2) = (s, corner.2 + turn),
                    _ => found.push((s - step, s, turn)),
                }
            }
        }
        last = next;
    }
    found.retain(|&(from, to, turn)| {
        let outside = if turn > 0.0 { Rails::Right } else { Rails::Left };
        let open = |r: &RailSection| !r.hidden && r.from < to + 100.0 && r.to > from - 100.0 && (r.rails == Rails::None || r.rails == outside);
        turn.abs() > SQUARE_TURN && rails.iter().any(open)
    });
    found.into_iter().map(|(from, to, turn)| (from, to, turn.signum())).collect()
}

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

/// A place on the road that a line was laid along, and where its four lanes
/// lie there (`-1.0` left edge .. `+1.0` right edge). `None`: no point there,
/// racers steer for the next.
#[derive(Debug, Clone, Copy, PartialEq, serde::Deserialize, serde::Serialize)]
pub struct LaidPoint {
    pub place: [f32; 3],
    pub lanes: [Option<f32>; AI_LINE_LANES],
}

/// A laid line counts where the road is within this of it, and between two of
/// its places that are not farther apart than that.
const LAID_NEAR: f32 = 12.0;
const LAID_APART: f32 = 160.0;

/// Where the lanes of a laid line lie at a place on the road (`-0.5..0.5`),
/// if it was laid there.
fn laid_at(laid: &[LaidPoint], centre: [f32; 3], forward: [f32; 3], tube: bool) -> Option<[Option<f32>; AI_LINE_LANES]> {
    let sub = |a: [f32; 3], b: [f32; 3]| -> [f32; 3] { std::array::from_fn(|k| a[k] - b[k]) };
    let dot = |a: [f32; 3], b: [f32; 3]| (0..3).map(|k| a[k] * b[k]).sum::<f32>();
    let mut best: Option<(f32, usize, f32)> = None;
    for (i, a) in laid.iter().enumerate() {
        let way = sub(laid[(i + 1) % laid.len()].place, a.place);
        let long = dot(way, way);
        // (Another road may cross here.)
        if !(1e-3..LAID_APART * LAID_APART).contains(&long) || dot(way, forward) < 0.5 * long.sqrt() {
            continue;
        }
        let share = (dot(sub(centre, a.place), way) / long).clamp(0.0, 1.0);
        let off = sub(centre, std::array::from_fn(|k| a.place[k] + way[k] * share));
        let off = dot(off, off);
        if off < LAID_NEAR * LAID_NEAR && best.is_none_or(|b| off < b.0) {
            best = Some((off, i, share));
        }
    }
    let (_, i, share) = best?;
    let (a, b) = (laid[i].lanes, laid[(i + 1) % laid.len()].lanes);
    Some(std::array::from_fn(|lane| match (a[lane], b[lane]) {
        // (Round a tube the way on may be over its edge, which is one.)
        (Some(a), Some(b)) if tube && (b - a).abs() > 1.0 => {
            let v = a + (b - a - 2.0 * (b - a).signum()) * share;
            Some((if v.abs() > 1.0 { v - 2.0 * v.signum() } else { v }) * 0.5)
        }
        (Some(a), Some(b)) => Some((a + (b - a) * share) * 0.5),
        (a, b) => (if share < 0.5 { a } else { b }).map(|v| v * 0.5),
    }))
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
    /// A line that came with the road: an in-game course's own. Followed
    /// wherever the road is still where it was, in place of a made one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub laid: Vec<LaidPoint>,
}

impl AiLineSettings {
    pub fn is_default(&self) -> bool {
        self.config.is_default() && self.points.is_empty() && self.laid.is_empty()
    }
}

/// Sample a single lane (`0..AI_LINE_LANES`) of an encoded `lineNN.bin` buffer
/// at normalized lap progress `fraction` (`0.0..1.0`), returning layout lateral
/// coordinates in `[-1.0, +1.0]` (`-1` = driver's left, `+1` = driver's right).
pub fn sample_ai_lane(bytes: &[u8; AI_LINE_BYTES], lane: usize, fraction: f32) -> f32 {
    let lane = lane.min(AI_LINE_LANES - 1);
    let f = fraction.rem_euclid(1.0) * AI_LINE_SAMPLES as f32;
    let i = (f.floor() as usize) % AI_LINE_SAMPLES;
    let value = |i: usize| bytes[lane * AI_LINE_SAMPLES + i % AI_LINE_SAMPLES] as i8;
    // The points before and after it: some places have none.
    let back = (0..AI_LINE_SAMPLES).find(|k| value(i + AI_LINE_SAMPLES - k) != NO_POINT).unwrap_or(0);
    let on = (1..=AI_LINE_SAMPLES).find(|k| value(i + k) != NO_POINT).unwrap_or(1);
    let t = (back as f32 + f - f.floor()) / (back + on) as f32;
    let (v0, v1) = (f32::from(value(i + AI_LINE_SAMPLES - back)) / 128.0, f32::from(value(i + on)) / 128.0);
    // (Over the edge of a tube: not through its middle.)
    if (v1 - v0).abs() > 1.0 {
        return if t < 0.5 { v0 } else { v1 };
    }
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
    generate_ai_lines_from_sampler_with_settings(&sampler, lap, effects, track.rail_sections(), settings)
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
        ..Default::default()
    };
    generate_ai_lines_from_sampler_with_settings(sampler, lap_length, effects, &[], &settings)
}

/// Generate a 2,048-byte `enemy_line/line%02d.bin` buffer directly from a
/// [`SurfaceSampler`], lap length, effects, and user-authored [`AiLineSettings`].
pub fn generate_ai_lines_from_sampler_with_settings(
    sampler: &SurfaceSampler,
    lap_length: f32,
    effects: &Effects,
    rails: &[RailSection],
    settings: &AiLineSettings,
) -> [u8; AI_LINE_BYTES] {
    let config = &settings.config;
    let lap = lap_length.max(1.0);
    let step = lap / AI_LINE_SAMPLES as f32;

    // Sample road cross-sections along the lap to compute signed horizontal turn rate.
    let mut sections = Vec::with_capacity(AI_LINE_SAMPLES);
    for i in 0..AI_LINE_SAMPLES {
        let s = (i as f32 * step).min(lap);
        sections.push(
            sampler
                .cross_section(s)
                .expect("sample distance within 0..=lap"),
        );
    }
    let in_tube: Vec<bool> = (0..AI_LINE_SAMPLES).map(|i| sampler.in_tube((i as f32 * step).min(lap))).collect();
    let laid: Vec<_> = sections.iter().zip(&in_tube).map(|(at, &tube)| laid_at(&settings.laid, at.centre, at.forward, tube)).collect();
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

    // Whether a gap begins soon after `s`: as far as a plate carries.
    let gap_after = |s: f32| {
        let near = (0..=(JUMP_REACH / 10.0) as usize).map(|k| (s + 10.0 * k as f32) % lap);
        near.filter_map(|s| sampler.cross_section(s)).any(|road| road.half_width <= crate::generate::GAP_WIDTH)
    };
    // Around square corners, unless the line does not lean at all: how much
    // racers are drawn to a side there, and where they have no point.
    let corners = if config.apex_strength > 0.0 { square_corners(sampler, lap, rails) } else { Vec::new() };
    let gathered = |s: f32| -> (f32, f32, bool) {
        let near = corners.iter().map(|&(from, to, side)| {
            // How far before or after it, the short way round the lap.
            let before = (from - s).rem_euclid(lap);
            let after = (s - to).rem_euclid(lap);
            if to - from >= lap || (s - from).rem_euclid(lap) <= to - from {
                return (1.0, side, true);
            }
            let (off, clear, over) = if before < after { (before, SQUARE_BEFORE, SQUARE_GATHER) } else { (after, SQUARE_AFTER, SQUARE_SPREAD) };
            let w = (1.0 - (off - clear - 2.0 * step).max(0.0) / over).clamp(0.0, 1.0);
            (w * w * (3.0 - 2.0 * w), side, off <= clear)
        });
        near.max_by(|a, b| a.0.total_cmp(&b.0).then(a.2.cmp(&b.2))).unwrap_or((0.0, 0.0, false))
    };
    let margin = config.edge_margin.clamp(0.05, 0.48);
    let mut out = [0u8; AI_LINE_BYTES];

    for lane in 0..AI_LINE_LANES {
        let base = config.base_lanes[lane];
        for i in 0..AI_LINE_SAMPLES {
            let s = i as f32 * step;
            // Inside apex lean: `right` is the driver's right, as positive is in
            // `enemy_line` (retail lines go to the inside of corners the same way).
            // Not in a tube: machines ride up its wall by themselves, and one
            // drawn to the inside falls off it.
            let lean = if in_tube[i] { 0.0 } else { smoothed[i] };
            let mut lat = base + lean * config.apex_strength;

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
                    // (Elsewhere a plate throws them off the road.)
                    if !gap_after(surf.to) {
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

            // Into a square corner all come from its inside, and look past it.
            let (pull, side, mut blank) = gathered(s);
            lat += (side * margin * SQUARE_INSIDE + base * 0.2 - lat) * pull;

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

            // A line that came with the road knows all this already.
            if let Some(own) = laid[i] {
                blank = own[lane].is_none();
                lat = own[lane].unwrap_or(0.0);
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
                    blank = false;
                    let blend = max_w.clamp(0.0, 1.0);
                    lat = lat * (1.0 - blend) + (target_sum / w_sum) * blend;
                }
            }

            let margin = if laid[i].is_some() { 0.5 } else { margin };
            let clamped = lat.clamp(-margin, margin);
            let encoded = if blank { NO_POINT } else { (clamped * 256.0).round().clamp(-127.0, 127.0) as i8 };
            out[lane * AI_LINE_SAMPLES + i] = encoded as u8;
        }
        // (The game looks for a point until it finds one.)
        let own = &mut out[lane * AI_LINE_SAMPLES..][..AI_LINE_SAMPLES];
        if own.iter().all(|&v| v as i8 == NO_POINT) {
            own.fill((base * 256.0) as i8 as u8);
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

    /// The mean way of the four lanes round `track`, against its centre line.
    fn way_round(sampler: &SurfaceSampler, bytes: &[u8; AI_LINE_BYTES]) -> (f32, f32) {
        let lap = sampler.length();
        let place = |i: usize, share: f32| {
            let s = (i % AI_LINE_SAMPLES) as f32 + 0.5;
            let road = sampler.cross_section(s / AI_LINE_SAMPLES as f32 * lap).unwrap();
            let mean = (0..AI_LINE_LANES).map(|l| f32::from(bytes[l * AI_LINE_SAMPLES + i % AI_LINE_SAMPLES] as i8)).sum::<f32>() / AI_LINE_LANES as f32;
            let across = share * mean / 128.0 * road.half_width;
            std::array::from_fn::<f32, 3, _>(|k| road.centre[k] + across * road.right[k])
        };
        let long = |share: f32| -> f32 { (0..AI_LINE_SAMPLES).map(|i| { let (a, b) = (place(i, share), place(i + 1, share)); (0..3).map(|k| (a[k] - b[k]).powi(2)).sum::<f32>().sqrt() }).sum() };
        (long(1.0), long(0.0))
    }

    #[test]
    fn the_line_leans_to_the_inside_of_corners() {
        // Whichever way round: the inside is the shorter way.
        for mirror in [1.0, -1.0] {
            let corners = [[0.0, 0.0], [0.0, -600.0], [700.0, -600.0], [700.0, 500.0], [0.0, 500.0]];
            let points = corners.map(|[x, z]| crate::layout::LayoutPoint { x: mirror * x, y: 0.0, z, bank: 0.0, width: None, pitch: None, turn: None }).to_vec();
            let sampler = crate::layout::Layout::bare(points, 90.0).track().unwrap().surface_sampler();
            let bytes = generate_ai_lines_from_sampler(&sampler, sampler.length(), &Effects::default(), &AiLineConfig::default());
            let (line, centre) = way_round(&sampler, &bytes);
            assert!(line < centre - 5.0, "{line} round, {centre} along the centre");
        }
    }

    /// A lap with a square corner to the right at (0, -900).
    fn square_corner() -> SurfaceSampler {
        let points = [[0.0, 0.0], [0.0, -450.0], [0.0, -800.0], [0.0, -895.0], [5.0, -900.0], [100.0, -900.0], [600.0, -900.0], [1500.0, -300.0], [1500.0, 900.0], [600.0, 1200.0], [0.0, 700.0]];
        let points = points.map(|[x, z]| crate::layout::LayoutPoint { x, y: 0.0, z, bank: 0.0, width: None, pitch: None, turn: None }).to_vec();
        let mut layout = crate::layout::Layout::bare(points, 90.0);
        layout.fine = true;
        layout.track().unwrap().surface_sampler()
    }

    const OPEN: [RailSection; 1] = [RailSection { from: 600.0, to: 1300.0, rails: Rails::None, hidden: false }];

    #[test]
    fn a_laid_line_is_followed_where_the_road_still_is() {
        let sampler = square_corner();
        let lap = sampler.length();
        // Laid along the whole lap, a little left of the middle; no point
        // for the first lane between 800 and 1000.
        let laid = |sampler: &SurfaceSampler| -> Vec<LaidPoint> {
            (0..(sampler.length() / 40.0) as usize)
                .map(|k| (k as f32 * 40.0, sampler.cross_section(k as f32 * 40.0).unwrap().centre))
                .map(|(s, place)| LaidPoint { place, lanes: [(!(800.0..1000.0).contains(&s)).then_some(-0.25), Some(-0.25), Some(-0.25), Some(-0.25)] })
                .collect()
        };
        let mut settings = AiLineSettings { laid: laid(&sampler), ..Default::default() };
        let made = |settings: &AiLineSettings| generate_ai_lines_from_sampler_with_settings(&sampler, lap, &Effects::default(), &[], settings);
        let at = |bytes: &[u8], lane: usize, s: f32| bytes[lane * AI_LINE_SAMPLES + (s / lap * AI_LINE_SAMPLES as f32) as usize] as i8;
        let bytes = made(&settings);
        for s in [100.0, 700.0, 900.0, 1500.0, lap - 100.0] {
            assert_eq!(at(&bytes, 1, s), -32, "at {s}");
            assert_eq!(at(&bytes, 0, s), if s == 900.0 { NO_POINT } else { -32 }, "at {s}");
        }
        // Points of one's own count more than it does.
        settings.points = vec![AiLinePoint { at: 900.0, lateral: 0.6, lane: None, radius: 100.0 }];
        assert!(at(&made(&settings), 0, 900.0) > 20);
        settings.points.clear();
        // Where the road was elsewhere, a line is made.
        for p in settings.laid.iter_mut().filter(|p| p.place[2] < -600.0) {
            p.place[1] += 40.0;
        }
        let (bytes, plain) = (made(&settings), made(&AiLineSettings::default()));
        let far = (0..AI_LINE_SAMPLES).filter(|&i| sampler.cross_section(i as f32 / AI_LINE_SAMPLES as f32 * lap).unwrap().centre[2] < -700.0).collect::<Vec<_>>();
        assert!(!far.is_empty() && far.iter().all(|&i| bytes[i] == plain[i]));
        assert_eq!(at(&bytes, 1, 100.0), -32);
    }

    #[test]
    fn a_line_that_runs_round_a_tube_does_not_cut_through_its_middle() {
        let lanes = |v: f32| [Some(v), Some(0.0), None, Some(v)];
        let laid = [LaidPoint { place: [0.0, 0.0, 0.0], lanes: lanes(0.9) }, LaidPoint { place: [0.0, 0.0, -100.0], lanes: lanes(-0.9) }];
        let at = |z: f32, tube: bool| laid_at(&laid, [0.0, 0.0, z], [0.0, 0.0, -1.0], tube).unwrap()[0].unwrap() * 2.0;
        // Its edges are one: 0.9 to 1.0, which is -1.0, to -0.9.
        assert!((at(-25.0, true) - 0.95).abs() < 0.01 && (at(-75.0, true) + 0.95).abs() < 0.01);
        assert!((at(-50.0, false)).abs() < 0.01, "a road has two edges");
        // The line as it is shown, too.
        let mut bytes = [0u8; AI_LINE_BYTES];
        (bytes[10], bytes[11]) = (120, -120i8 as u8);
        assert!((sample_ai_lane(&bytes, 0, 10.4 / AI_LINE_SAMPLES as f32) - 0.9375).abs() < 0.01);
    }

    #[test]
    fn racers_gather_inside_a_square_corner_and_look_past_it() {
        let sampler = square_corner();
        let lap = sampler.length();
        let settings = AiLineSettings::default();
        // With barriers they slide along them; past an open edge they fall.
        let railed = generate_ai_lines_from_sampler_with_settings(&sampler, lap, &Effects::default(), &[], &settings);
        assert!(railed.iter().all(|&v| v as i8 != NO_POINT));
        let bytes = generate_ai_lines_from_sampler_with_settings(&sampler, lap, &Effects::default(), &OPEN, &settings);
        for lane in 0..AI_LINE_LANES {
            let value = |i: usize| bytes[lane * AI_LINE_SAMPLES + i] as i8;
            let blank: Vec<usize> = (0..AI_LINE_SAMPLES).filter(|&i| value(i) == NO_POINT).collect();
            let (first, last) = (blank[0], blank[blank.len() - 1]);
            assert_eq!(last - first + 1, blank.len(), "one corner, one gap");
            let at = |i: usize| (i as f32 + 0.5) / AI_LINE_SAMPLES as f32 * lap;
            assert!((820.0..890.0).contains(&at(first)) && (910.0..1020.0).contains(&at(last)), "{} to {}", at(first), at(last));
            // Inside, on the right, before it and after it.
            assert!(value(first - 1) > 40 && value(last + 1) > 40, "{} {}", value(first - 1), value(last + 1));
            // And across the road's lane again farther off.
            let far = |d: f32| value((d / lap * AI_LINE_SAMPLES as f32) as usize) as f32 / 256.0;
            assert!((far(500.0) - settings.config.base_lanes[lane]).abs() < 0.08);
            // What shows the line goes straight across the gap.
            assert!(sample_ai_lane(&bytes, lane, (first + last) as f32 / 2.0 / AI_LINE_SAMPLES as f32) > 0.3);
        }
    }

    #[test]
    fn a_point_of_ones_own_in_a_square_corner_is_kept() {
        let sampler = square_corner();
        let own = AiLineSettings { points: vec![AiLinePoint { at: 900.0, lateral: -0.5, lane: None, radius: 160.0 }], ..Default::default() };
        let bytes = generate_ai_lines_from_sampler_with_settings(&sampler, sampler.length(), &Effects::default(), &OPEN, &own);
        let at = (900.0 / sampler.length() * AI_LINE_SAMPLES as f32) as usize;
        assert!((-100..-20).contains(&(bytes[at] as i8)), "{}", bytes[at] as i8);
    }

    #[test]
    fn the_line_keeps_its_way_inside_a_tube() {
        // Machines ride up the wall by themselves there: one that is drawn to
        // the inside falls off it.
        let corners = [[0.0, 0.0], [0.0, -900.0], [1200.0, -900.0], [1200.0, 900.0], [0.0, 900.0]];
        let points = corners.map(|[x, z]| crate::layout::LayoutPoint { x, y: 0.0, z, bank: 0.0, width: None, pitch: None, turn: None }).to_vec();
        let mut layout = crate::layout::Layout::bare(points, 90.0);
        layout.sections.push(crate::generate::ShapeSection { from: 1200.0, to: 3600.0, shape: crate::generate::Shape::Pipe { radius: 45.0 }, transition: 100.0, hidden: false, sizes: Vec::new() });
        let sampler = layout.track().unwrap().surface_sampler();
        let bytes = generate_ai_lines_from_sampler(&sampler, sampler.length(), &Effects::default(), &AiLineConfig::default());
        let lane = |i: usize| bytes[i] as i8;
        let inside = |i: &usize| (1015.0..3785.0).contains(&(*i as f32 / AI_LINE_SAMPLES as f32 * sampler.length()));
        assert!((0..AI_LINE_SAMPLES).filter(inside).all(|i| lane(i) == -75));
        assert!((0..AI_LINE_SAMPLES).any(|i| lane(i) != -75), "the bends on the road still lean");
    }

    #[test]
    fn racers_go_for_a_jump_plate_only_where_there_is_a_gap_to_jump() {
        let corners = [[0.0, 0.0], [0.0, -900.0], [900.0, -900.0], [900.0, 500.0], [0.0, 500.0]];
        let points = corners.map(|[x, z]| crate::layout::LayoutPoint { x, y: 0.0, z, bank: 0.0, width: None, pitch: None, turn: None }).to_vec();
        let mut layout = crate::layout::Layout::bare(points, 90.0);
        let plate = crate::generate::SurfacePatch { layer: gx_formats::coli_layout::SURFACE_JUMP, from: 380.0, to: 450.0, lateral: 0.7, width: 20.0, hidden: false };
        let effects = Effects { surfaces: vec![plate], ..Effects::default() };
        let pulled = |layout: &crate::layout::Layout| {
            let sampler = layout.track().unwrap().surface_sampler();
            let line = |effects: &Effects| generate_ai_lines_from_sampler(&sampler, sampler.length(), effects, &AiLineConfig::default())[(415.0 / sampler.length() * AI_LINE_SAMPLES as f32) as usize] as i8;
            i32::from(line(&effects)) - i32::from(line(&Effects::default()))
        };
        assert_eq!(pulled(&layout), 0, "it throws them off the road");
        layout.gaps.push(crate::generate::GapSection { from: 455.0, to: 655.0 });
        assert!(pulled(&layout) > 60, "it carries them over: {}", pulled(&layout));
    }
}
