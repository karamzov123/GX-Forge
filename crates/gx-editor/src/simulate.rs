//! Lightweight CPU ghost-car race simulation for the 3D viewport, built on
//! decompilation-derived F-Zero GX (GFZE01) 60 Hz momentum physics.
//!
//! Physics provenance (`fzgx/src/rel/main_rel/coli_b.c`, `enemy_ctrl.c`, `data/lbl_1_data_27E20.c`):
//! - **41 Retail Machines (`lbl_1_data_28060`, `fn_1_22E8C`)**: exact weight,
//!   acceleration, max speed, grip, boost strength (`0.57 * raw`), boost duration
//!   (`60 * dur` manual, `30 * dur` dash plate), turn decel, drag, and body damage multiplier.
//! - **Units**: 1.0 world unit = 1 meter, 60 Hz fixed tick; `km/h = 216.0 * (|P| / mass)`
//!   (`60 fps * 3.6 = 216.0`, `coli_b.c:5275,7701`).
//! - **Engine & Boost (`fn_1_26F34`)**: `boost_energy` accumulator with
//!   diminishing-returns stacking (`1 - E / (9 * boost_strength)`), smooth decay
//!   (`-(2 + 0.5*E)/60`), and `v44 = 36 + 40 * max_speed + 2 * boost_energy`.
//! - **Weight-dependent gravity (`fn_1_290E8`)**: `k = 1.5 + mass / 4000`,
//!   clamped via `if k < 1.8 { k = 3.6 - k } else if k > 2.0 { k = 2.0 }`;
//!   scaled by `1.3` when grounded or rising airborne and `0.6` when falling
//!   (the asymmetric glide arc); downward momentum impulse `-0.09 * mass * k` per frame.
//! - **Aerodynamic drag (`fn_1_294D0`)**: quadratic momentum drag `8.0 * v^2`
//!   (`dv = -8.0 * v^2 / mass`), scaled by `clamp(0.01 * (boost_frames - 4), 0, 1)`
//!   while boosting so heavier machines retain speed better after boosts & climbs.
//! - **Jump plates (`fn_1_25480:5665-5678`)**: triggers when speed > 200 km/h
//!   (`200 / 216` u/f) with upward launch velocity `v_up = 1.13 * v_fwd` along road up.
//! - **AI Recover Seeking (`enemy_ctrl.c:1392`)**: CPUs steer into recover strips
//!   within 150.0 world units ahead whenever shield energy drops below 95%.
//! - **Walls & Energy**: momentum-based guardrail bounce with restitution,
//!   retail `body`-weighted speed & energy loss, recover-strip recharge, and
//!   open-edge fall-offs with respawn.
//!
//! Also hosts interactive **AI racing line editing**: click/drag waypoints on
//! the 3D road or tune apex/dash-pull/edge-margin in the HUD, updating both the
//! live simulation and the `enemy_line/lineNN.bin` built into the ISO.

use std::collections::VecDeque;

use crate::camera::{Camera, V3, add, cross, norm, scale};
use eframe::egui;
use gx_track::ai_line::{
    AI_LINE_BYTES, AI_LINE_LANES, AiLineConfig, AiLinePoint, AiLineSettings,
    generate_ai_lines_from_sampler_with_settings, sample_ai_lane,
};
use gx_track::generate::{Rails, RecoverStrip, RoadSample, Side, SurfaceSampler};
use gx_track::layout::Layout;
pub use gx_track::machines::{MachinePack, MachineSpec};

const FRAME_DT: f32 = 1.0 / 60.0;
const KMH_PER_UNIT_FRAME: f32 = 216.0;
const TRAIL_LEN: usize = 20;
const RAIL_LIMIT: f32 = 0.88;
const FALL_EDGE: f32 = 1.06;
const RESPAWN_FRAMES: u16 = 58;
/// Exact retail jump-plate upward launch multiplier (`fn_1_25480` in `coli_b.c:5672`).
const JUMP_RATIO: f32 = 1.13;
/// Minimum speed required for a jump plate to launch (`200 km/h`, `coli_b.c:5665`).
const JUMP_MIN_SPEED_UPF: f32 = 200.0 / KMH_PER_UNIT_FRAME;
const GRAVITY_BASE: f32 = 0.09;
/// Retail AI lookahead for `surface_attribute_areas` (`enemy_ctrl.c:1389`).
const AI_ZONE_LOOKAHEAD: f32 = 150.0;

const LANE_COLORS: [egui::Color32; AI_LINE_LANES] = [
    egui::Color32::from_rgb(255, 85, 175),
    egui::Color32::from_rgb(70, 210, 255),
    egui::Color32::from_rgb(255, 210, 50),
    egui::Color32::from_rgb(90, 235, 120),
];

const PACK_COLORS: [[u8; 3]; 5] = [
    [70, 210, 255],
    [255, 210, 50],
    [255, 85, 175],
    [90, 235, 120],
    [220, 225, 255],
];

const PACK_AI_LANES: [Option<usize>; 5] = [Some(1), Some(2), Some(0), Some(3), None];
const PACK_BASE_LANES: [f32; 5] = [-0.18, 0.22, -0.52, 0.54, 0.0];

#[derive(Clone, Copy, Debug)]
struct MachineProfile {
    spec: MachineSpec,
    color: [u8; 3],
    ai_lane: Option<usize>,
    base_lane: f32,
}

impl MachineProfile {
    fn from_pack_slot(pack: MachinePack, slot: usize) -> Self {
        let id = pack.machine_ids()[slot];
        let spec = *gx_track::machines::machine_by_id(id)
            .expect("pack references valid retail machine index");
        Self {
            spec,
            color: PACK_COLORS[slot],
            ai_lane: PACK_AI_LANES[slot],
            base_lane: PACK_BASE_LANES[slot],
        }
    }

    fn lateral_grip(&self) -> f32 {
        // Combine retail grip_1..3 and drift_slip into a stable viewport steering gain.
        let base = 0.115 + (self.spec.grip_1.min(1.5) * 0.025) + (self.spec.grip_2 * 0.08)
            - (self.spec.drift_slip * 0.012);
        base.clamp(0.095, 0.195)
    }
}

/// Which camera target the ghost simulator is tracking, if any.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum FollowCam {
    #[default]
    Free,
    Lead,
    Car(usize),
}

/// Actions triggered by the interactive simulation HUD overlay.
#[derive(Clone, Debug, PartialEq)]
pub enum SimHudAction {
    None,
    Restart,
    SwitchPack(MachinePack),
    Stop,
    /// Commit a discrete AI racing line change (one undo step).
    SetAiLine(AiLineSettings),
}

#[derive(Clone, Debug)]
pub struct GhostCar {
    profile: MachineProfile,
    pub distance: f32,
    pub total_distance: f32,
    pub lap_count: u32,
    pub lap_time: f32,
    pub last_lap: Option<f32>,
    pub best_lap: Option<f32>,
    /// Forward momentum (`mass * v_fwd`, where `v_fwd` is world units / 60 Hz frame).
    pub mom_fwd: f32,
    /// Lateral velocity in normalized road-width units per 60 Hz frame.
    pub lat_vel: f32,
    /// Current forward speed in world units / 60 Hz frame (`mom_fwd / mass`).
    pub speed_upf: f32,
    /// Peak speed recorded in km/h.
    pub top_speed_kmh: f32,
    /// Machine shield energy (`0.0..=100.0`).
    pub energy: f32,
    pub lateral: f32,
    pub air_height: f32,
    /// Vertical velocity in world units per 60 Hz frame.
    pub air_vel: f32,
    /// Remaining boost frames (60 Hz).
    pub boost_frames: u16,
    /// Retail `CarBody+0x228` boost energy accumulator (`fn_1_26F34`).
    pub boost_energy: f32,
    /// Cooldown frames before the CPU may fire another manual boost.
    manual_boost_cd: u16,
    pub recover_glow: f32,
    pub wall_spark: f32,
    pub off_track_frames: u16,
    pub drafting: bool,
    pub wall_hits: u32,
    pub fall_offs: u32,
    pub slip_angle: f32,
    pub world_pos: V3,
    pub forward: V3,
    pub right: V3,
    pub up: V3,
    trail: VecDeque<(V3, bool)>,
}

impl GhostCar {
    /// Current speed in km/h (`216.0 * (|P| / mass)`).
    pub fn speed_kmh(&self) -> f32 {
        self.speed_upf * KMH_PER_UNIT_FRAME
    }
}

#[derive(Clone, Debug)]
pub struct SimState {
    pub pack: MachinePack,
    pub cars: Vec<GhostCar>,
    pub elapsed: f32,
    accum: f32,
    pub paused: bool,
    pub follow: FollowCam,
    pub show_ai_lines: bool,
    /// When true, clicking/dragging on the 3D road adds/moves AI racing line waypoints.
    pub edit_ai_line: bool,
    /// Which lane new waypoints target (`None` = all 4 lanes together, `Some(0..4)` = one lane).
    pub edit_lane: Option<u8>,
    /// Currently selected AI waypoint index in `layout.ai_line.points`.
    pub selected_ai_point: Option<usize>,
    /// Index of the AI waypoint currently being dragged in the 3D viewport.
    pub dragging_ai_point: Option<usize>,
    pub ai_lines: Option<[u8; AI_LINE_BYTES]>,
    ai_lines_rev: u64,
}

impl SimState {
    /// Race the machines as they are tuned on Home's Machines page (at the
    /// speed they have now).
    pub fn tune(&mut self, tuned: &crate::machines_page::Tuned) {
        for car in &mut self.cars {
            let id = car.profile.spec.id;
            let Some(spec) = tuned.get(&id).or_else(|| gx_track::machines::machine_by_id(id.into())) else { continue };
            if car.profile.spec != *spec {
                car.mom_fwd *= spec.weight / car.profile.spec.weight;
                car.profile.spec = *spec;
            }
        }
    }

    /// Spawn the default 5-car Classic pack staggered behind the start line.
    pub fn spawn(samples: &[RoadSample]) -> Option<Self> {
        Self::spawn_pack(samples, MachinePack::Classic)
    }

    /// Spawn a curated 5-car retail [`MachinePack`] staggered behind the start line
    /// (like the GP grid), starting from a standing launch so weight & acceleration
    /// differences are visible.
    pub fn spawn_pack(samples: &[RoadSample], pack: MachinePack) -> Option<Self> {
        let lap = samples.last()?.distance;
        if lap <= 1.0 {
            return None;
        }
        let mut cars = Vec::with_capacity(5);
        for i in 0..5 {
            let profile = MachineProfile::from_pack_slot(pack, i);
            let start_d = (lap - 18.0 - i as f32 * 18.0).rem_euclid(lap);
            let frame = sample_at(samples, start_d);
            let pos = road_point(&frame, profile.base_lane, 2.2);
            // Launch off the grid at ~220 km/h (~1.0 u/f) so acceleration curves play out naturally.
            let init_upf = 1.0 + i as f32 * 0.05;
            cars.push(GhostCar {
                profile,
                distance: start_d,
                total_distance: -(18.0 + i as f32 * 18.0),
                lap_count: 1,
                lap_time: 0.0,
                last_lap: None,
                best_lap: None,
                mom_fwd: init_upf * profile.spec.weight,
                lat_vel: 0.0,
                speed_upf: init_upf,
                top_speed_kmh: init_upf * KMH_PER_UNIT_FRAME,
                energy: 100.0,
                lateral: profile.base_lane,
                air_height: 0.0,
                air_vel: 0.0,
                boost_frames: 0,
                boost_energy: 0.0,
                manual_boost_cd: 90,
                recover_glow: 0.0,
                wall_spark: 0.0,
                off_track_frames: 0,
                drafting: false,
                wall_hits: 0,
                fall_offs: 0,
                slip_angle: 0.0,
                world_pos: pos,
                forward: frame.forward,
                right: frame.right,
                up: frame.up,
                trail: VecDeque::with_capacity(TRAIL_LEN),
            });
        }
        Some(Self {
            pack,
            cars,
            elapsed: 0.0,
            accum: 0.0,
            paused: false,
            follow: FollowCam::Free,
            show_ai_lines: false,
            edit_ai_line: false,
            edit_lane: None,
            selected_ai_point: None,
            dragging_ai_point: None,
            ai_lines: None,
            ai_lines_rev: u64::MAX,
        })
    }

    /// Switch the active 5-car retail [`MachinePack`] in place and reset the grid.
    pub fn switch_pack(&mut self, samples: &[RoadSample], pack: MachinePack) {
        if let Some(mut next) = Self::spawn_pack(samples, pack) {
            next.paused = self.paused;
            next.follow = self.follow;
            next.show_ai_lines = self.show_ai_lines;
            next.edit_ai_line = self.edit_ai_line;
            next.edit_lane = self.edit_lane;
            next.selected_ai_point = self.selected_ai_point;
            next.ai_lines = self.ai_lines;
            next.ai_lines_rev = self.ai_lines_rev;
            *self = next;
        }
    }

    /// Recompute cached `enemy_line` AI racing lines whenever `revision` changes.
    pub fn sync_ai_lines(
        &mut self,
        sampler: &SurfaceSampler,
        samples: &[RoadSample],
        layout: &Layout,
        revision: u64,
    ) {
        if self.ai_lines.is_some() && self.ai_lines_rev == revision {
            return;
        }
        let Some(lap) = samples.last().map(|s| s.distance) else {
            return;
        };
        if lap <= 1.0 {
            return;
        }
        self.ai_lines = Some(generate_ai_lines_from_sampler_with_settings(
            sampler,
            lap,
            &layout.effects,
            &layout.rails,
            &layout.ai_line,
        ));
        self.ai_lines_rev = revision;
        if let Some(sel) = self.selected_ai_point
            && sel >= layout.ai_line.points.len()
        {
            self.selected_ai_point = None;
        }
    }

    /// Advance the simulation by `dt` seconds using fixed 60 Hz GFZE01 physics frames.
    pub fn step(&mut self, samples: &[RoadSample], layout: &Layout, dt: f32) {
        if self.paused || dt <= 0.0 {
            return;
        }
        self.accum = (self.accum + dt.min(0.1)).min(FRAME_DT * 6.0);
        while self.accum >= FRAME_DT {
            self.accum -= FRAME_DT;
            self.step_frame(samples, layout);
        }
    }

    /// One exact 60 Hz physics tick (`dt = 1/60 s`).
    fn step_frame(&mut self, samples: &[RoadSample], layout: &Layout) {
        let Some(lap) = samples.last().map(|s| s.distance) else {
            return;
        };
        if lap <= 1.0 {
            return;
        }
        self.elapsed += FRAME_DT;

        let mean_total = if self.cars.is_empty() {
            0.0
        } else {
            self.cars.iter().map(|c| c.total_distance).sum::<f32>() / self.cars.len() as f32
        };

        let snap: Vec<(f32, f32, bool)> = self
            .cars
            .iter()
            .map(|c| (c.distance, c.lateral, c.off_track_frames > 0))
            .collect();

        let ai_lines = self.ai_lines;

        for (idx, car) in self.cars.iter_mut().enumerate() {
            car.lap_time += FRAME_DT;
            car.recover_glow = (car.recover_glow - FRAME_DT).max(0.0);
            car.wall_spark = (car.wall_spark - FRAME_DT).max(0.0);
            car.manual_boost_cd = car.manual_boost_cd.saturating_sub(1);
            car.drafting = false;

            let spec = car.profile.spec;
            let mass = spec.weight;
            let grav_k = spec.gravity_k();

            // --- Off-track falling & respawn ---
            if car.off_track_frames > 0 {
                car.off_track_frames -= 1;
                car.air_vel -= GRAVITY_BASE * grav_k * 0.6;
                car.air_height += car.air_vel;
                car.mom_fwd *= 0.975;
                car.speed_upf = car.mom_fwd / mass;
                car.distance = (car.distance + car.speed_upf * 0.45).rem_euclid(lap);
                let frame = sample_at(samples, car.distance);
                car.world_pos = road_point(&frame, car.lateral, 2.2 + car.air_height);
                car.forward = frame.forward;
                car.right = frame.right;
                car.up = frame.up;
                if car.off_track_frames == 0 {
                    if let Some(gap) = layout
                        .gaps
                        .iter()
                        .find(|g| car.distance >= g.from && car.distance <= g.to)
                    {
                        car.distance = (gap.to + 14.0).rem_euclid(lap);
                    }
                    car.lateral = car.profile.base_lane * 0.35;
                    car.lat_vel = 0.0;
                    car.air_height = 5.0;
                    car.air_vel = 0.0;
                    car.boost_frames = 0;
                    car.boost_energy = 0.0;
                    car.speed_upf = 1.6; // ~345 km/h drop-in
                    car.mom_fwd = car.speed_upf * mass;
                    car.energy = car.energy.max(35.0);
                    car.trail.clear();
                    let rframe = sample_at(samples, car.distance);
                    car.world_pos = road_point(&rframe, car.lateral, 2.2 + car.air_height);
                    car.forward = rframe.forward;
                    car.right = rframe.right;
                    car.up = rframe.up;
                }
                continue;
            }

            let frame = sample_at(samples, car.distance);
            let ahead = sample_at(samples, (car.distance + 55.0).rem_euclid(lap));

            // Signed horizontal turn rate (`curvature > 0`: to the right; the
            // inside is `+lateral`, the centrifugal push `-lateral`).
            let df = [
                ahead.forward[0] - frame.forward[0],
                ahead.forward[1] - frame.forward[1],
                ahead.forward[2] - frame.forward[2],
            ];
            let curvature =
                (df[0] * frame.right[0] + df[1] * frame.right[1] + df[2] * frame.right[2])
                    .clamp(-1.2, 1.2);
            let bank_sin = frame.right[1];

            // --- Surface & pad queries ---
            let mut on_ice = false;
            let mut on_dirt = false;
            let mut on_damage = false;
            let mut hit_jump = false;
            for surf in &layout.effects.surfaces {
                if surf.hidden || car.distance < surf.from || car.distance > surf.to {
                    continue;
                }
                let half_lat =
                    (surf.width / (2.0 * frame.half_width.max(1.0))).clamp(0.08, 1.0);
                if (car.lateral - surf.lateral).abs() <= half_lat {
                    match surf.layer {
                        4 => hit_jump = true,
                        5 => on_ice = true,
                        6 => on_dirt = true,
                        7 => on_damage = true,
                        _ => {}
                    }
                }
            }

            let in_gap = layout
                .gaps
                .iter()
                .any(|g| car.distance >= g.from && car.distance <= g.to);

            // Dash plates (`fn_1_26F34:6407-6413`):
            // duration = `0.5 * 60 * boost_duration`, boost energy adds
            // `2.0 * boost_strength * max(0.2, 1.0 - E / (9.0 * boost_strength))`.
            let b_str = spec.runtime_boost_strength();
            let dash_frames = spec.dash_boost_frames();
            for dash in &layout.effects.dash {
                if dash.hidden {
                    continue;
                }
                let forward_dist = wrapped_delta(car.distance, dash.at, lap);
                let half_plate_lat =
                    (dash.width / (2.0 * frame.half_width.max(1.0))).clamp(0.18, 0.55);
                if forward_dist.abs() < (dash.length * 0.65).max(16.0)
                    && (car.lateral - dash.lateral).abs() < half_plate_lat
                    && car.air_height < 4.5
                    && car.boost_frames < dash_frames.saturating_sub(12)
                {
                    let headroom = (1.0 - car.boost_energy / (9.0 * b_str)).max(0.2);
                    car.boost_energy += 2.0 * b_str * headroom;
                    car.boost_frames = car.boost_frames.max(dash_frames);
                    // Instant dash impulse proportional to mass (heavy cars still feel the kick).
                    car.mom_fwd += (0.85 + 0.03 * b_str) * mass;
                }
            }

            // Recover strips: recharge shield energy + blue aura.
            for rec in &layout.effects.recover {
                if on_recover_strip(rec, car.distance, car.lateral, frame.half_width) {
                    car.recover_glow = 0.35;
                    car.energy = (car.energy + 45.0 * FRAME_DT).min(100.0);
                }
            }

            // Manual CPU boost (`fn_1_26F34:6419-6427`) on Lap 2+ on straightaways when energy allows.
            if car.lap_count >= 2
                && car.boost_frames == 0
                && car.manual_boost_cd == 0
                && car.energy > 36.0
                && car.air_height < 1.0
                && curvature.abs() < 0.14
            {
                let headroom = (1.0 - car.boost_energy / (9.0 * b_str)).max(0.2);
                car.boost_energy += b_str * headroom;
                let dur = spec.manual_boost_frames();
                car.boost_frames = dur;
                car.manual_boost_cd = dur + 80;
                car.energy = (car.energy - 18.0).max(5.0);
            }

            // --- Car-to-car slipstream & overtaking separation ---
            let mut overtake_nudge = 0.0f32;
            for (other_idx, &(od, olat, o_off)) in snap.iter().enumerate() {
                if other_idx == idx || o_off {
                    continue;
                }
                let fwd_gap = wrapped_delta(car.distance, od, lap);
                let lat_gap = car.lateral - olat;
                if (12.0..70.0).contains(&fwd_gap) && lat_gap.abs() < 0.22 {
                    car.drafting = true;
                }
                if fwd_gap.abs() < 16.0 && lat_gap.abs() < 0.28 {
                    let sign = if lat_gap >= 0.0 { 1.0 } else { -1.0 };
                    let strength = 1.0 - lat_gap.abs() / 0.28;
                    overtake_nudge += sign * strength * 0.32;
                }
            }

            // --- GFZE01 Longitudinal Momentum Physics (fn_1_26F34 + fn_1_294D0 + fn_1_290E8) ---
            let grounded = car.air_height <= 0.15 && !in_gap;
            // Stage Studio landmines: brief explosive hit + speed drop when a ghost car crosses a mine.
            if grounded {
                for m in layout.retail_scenery.iter().filter(|m| !m.hidden && m.behavior.landmine) {
                    let dx = car.world_pos[0] - m.position[0];
                    let dy = car.world_pos[1] - m.position[1];
                    let dz = car.world_pos[2] - m.position[2];
                    if dx * dx + dy * dy + dz * dz < 14.0 * 14.0 {
                        car.mom_fwd *= 0.68;
                        car.air_vel = car.air_vel.max(2.4);
                        car.wall_spark = 1.0;
                        car.energy = (car.energy - 12.0).max(5.0);
                        break;
                    }
                }
            }
            // Subtle CPU accelerator rubberbanding (`0.88..1.05`, matching findings/08).
            let rubberband =
                (1.0 + (mean_total - car.total_distance).clamp(-260.0, 260.0) * 0.00035)
                    .clamp(0.88, 1.06);
            let wave = (self.elapsed * 0.65 + idx as f32 * 1.9).sin() * 0.025;
            let throttle = (rubberband + wave).clamp(0.82, 1.08);

            // Retail `fn_1_26F34:6430-6440` boost energy decay & equilibrium envelope:
            // `v44 = (36.0 + 40.0 * max_speed) + 2.0 * boost_energy`.
            let boosting = car.boost_frames > 0;
            if boosting {
                car.boost_frames -= 1;
                car.boost_energy = (car.boost_energy - (2.0 + 0.5 * car.boost_energy) / 60.0).max(0.0);
            } else {
                car.boost_energy = (car.boost_energy - (4.0 + 0.5 * car.boost_energy) / 60.0).max(0.0);
            }
            let v44 = (36.0 + 40.0 * spec.max_speed) + 2.0 * car.boost_energy;
            let v_eq = 4.78 * (v44 / 40.0).sqrt();
            let v_now = (car.mom_fwd / mass).max(0.0);

            // 1. Engine thrust (reduced while airborne; retail `accel` governs low-speed punch
            // and `mass > 1000` vs `<= 1000` scales boost authority per `fn_1_26F34:6498`).
            let base_thrust = 8.0 * v_eq * v_eq;
            let accel_punch = (v_eq - v_now).max(0.0) * spec.accel * mass * 0.022;
            let mut thrust = if grounded {
                (base_thrust + accel_punch) * throttle
            } else {
                base_thrust * 0.12
            };
            if boosting {
                let weight_scale = if mass > 1000.0 { 1.12 } else { 0.92 };
                thrust += car.boost_energy * 6.5 * weight_scale;
            }
            if car.drafting {
                thrust += 22.0;
            }
            car.mom_fwd += thrust;

            // 2. Slope gravity along road forward (`fn_1_290E8`: `-0.09 * mass * k * sin(pitch)`).
            car.mom_fwd -= GRAVITY_BASE * mass * (grav_k * 1.3) * frame.forward[1];

            // 3. Quadratic aerodynamic drag (`fn_1_294D0`: `drag = 8.0 * v^2`).
            let v_drag = (car.mom_fwd / mass).max(0.0);
            let mut drag = 8.0 * v_drag * v_drag + spec.drag_base * mass * 0.5;
            if mass < 1100.0 {
                // `fn_1_294D0:7563`: light machines (< 1100 kg) scale vertical/normal drag term.
                let r = mass / 1100.0;
                drag *= 0.92 + 0.08 * r * r;
            }
            if boosting {
                // `fn_1_294D0:7587`: boost cuts aero drag while active (`clamp(0.01 * (frames - 4), 0, 1)`).
                let t = (0.01 * (car.boost_frames as f32 - 4.0)).clamp(0.0, 1.0);
                drag *= 1.0 - 0.50 * t;
            }
            // Cornering scrub when unbanked, weighted by retail `spec.turn_decel`.
            let unbanked = (curvature.abs() - bank_sin.abs() * 0.75).max(0.0);
            drag += unbanked * v_drag * v_drag * (1.8 + 20.0 * spec.turn_decel);
            car.mom_fwd = (car.mom_fwd - drag).max(0.35 * mass);

            // 4. Surface drag/damage (dirt & damage strips).
            if grounded && on_dirt && !boosting {
                car.mom_fwd -= 0.032 * mass * v_drag;
            }
            if grounded && on_damage {
                car.mom_fwd -= 0.018 * mass * v_drag;
                car.energy = (car.energy - 14.0 * spec.body * FRAME_DT).max(5.0);
                car.wall_spark = car.wall_spark.max(0.12);
            }

            // Retail `fn_1_294D0:7541` speed envelope (2..9990 km/h; sim keeps min 120 km/h cruise floor).
            let max_upf = 2400.0 / KMH_PER_UNIT_FRAME;
            car.speed_upf = (car.mom_fwd / mass).clamp(0.55, max_upf);
            car.mom_fwd = car.speed_upf * mass;
            let kmh = car.speed_kmh();
            if kmh > car.top_speed_kmh {
                car.top_speed_kmh = kmh;
            }

            // --- GFZE01 Jump Plate & Weight-Dependent Gravity (fn_1_25480 + fn_1_290E8) ---
            if hit_jump
                && car.air_height <= 0.2
                && car.air_vel <= 0.0
                && car.speed_upf > JUMP_MIN_SPEED_UPF
            {
                // `fn_1_25480:5665-5678`: launches upward at `1.13 * speed` when > 200 km/h!
                car.air_vel = car.speed_upf * JUMP_RATIO;
            } else if in_gap && car.air_height <= 0.1 && car.air_vel <= 0.0 {
                // Coast off the gap lip with the road's vertical slope velocity.
                car.air_vel = (frame.forward[1] * car.speed_upf).max(-0.08);
            }
            if car.air_height > 0.0 || car.air_vel != 0.0 || in_gap {
                // `fn_1_290E8`: rising gravity `1.3x`, falling glide `0.6x`.
                let air_mult = if car.air_vel > 0.0 { 1.3 } else { 0.6 };
                car.air_height += car.air_vel;
                car.air_vel -= GRAVITY_BASE * grav_k * air_mult;
                if in_gap {
                    if car.air_height < -18.0 {
                        car.off_track_frames = RESPAWN_FRAMES;
                        car.fall_offs += 1;
                        continue;
                    }
                } else if car.air_height <= 0.0 {
                    // Landing impact: slight speed scrub on very hard drops.
                    if car.air_vel < -2.2 {
                        car.mom_fwd *= 0.96;
                    }
                    car.air_height = 0.0;
                    car.air_vel = 0.0;
                }
            }

            // --- Lateral AI Steering + Centrifugal Drift ---
            let mut desired_lat = if let Some(ref bytes) = ai_lines {
                let frac = car.distance / lap;
                match car.profile.ai_lane {
                    Some(lane) => sample_ai_lane(bytes, lane, frac),
                    None => {
                        0.5 * (sample_ai_lane(bytes, 1, frac)
                            + sample_ai_lane(bytes, 2, frac))
                    }
                }
            } else {
                (car.profile.base_lane + curvature * 0.40).clamp(-0.78, 0.78)
            };
            // Retail `enemy_ctrl.c:1389-1425`: steer into an upcoming recover strip
            // within 150.0 world units when shield energy is below 95%.
            if car.energy < 95.0 {
                for rec in &layout.effects.recover {
                    if rec.hidden {
                        continue;
                    }
                    let ahead_start = wrapped_delta(car.distance, rec.from, lap);
                    let in_strip = car.distance >= rec.from && car.distance <= rec.to;
                    if in_strip || (0.0..=AI_ZONE_LOOKAHEAD).contains(&ahead_start) {
                        let hw = frame.half_width.max(1.0);
                        let strip_w = rec.width.unwrap_or(hw * 0.4);
                        let w_norm = (strip_w / hw).clamp(0.15, 1.0);
                        let target = if let Some(c) = rec.lateral {
                            c
                        } else {
                            match rec.side {
                                Side::Left => (-1.0 + w_norm * 0.5).clamp(-0.82, 0.82),
                                Side::Right => (1.0 - w_norm * 0.5).clamp(-0.82, 0.82),
                                Side::Both => {
                                    if car.lateral <= 0.0 {
                                        (-1.0 + w_norm * 0.5).clamp(-0.82, 0.82)
                                    } else {
                                        (1.0 - w_norm * 0.5).clamp(-0.82, 0.82)
                                    }
                                }
                            }
                        };
                        desired_lat = target;
                        break;
                    }
                }
            }
            desired_lat = (desired_lat + overtake_nudge).clamp(-0.84, 0.84);

            // Centrifugal force pushes toward the outside,
            // scaled by `(v / v_ref)^2` and countered by road banking.
            let centrifugal = slide(curvature, bank_sin, car.speed_upf);
            let base_grip = car.profile.lateral_grip();
            let grip = if on_ice {
                base_grip * 0.28
            } else if car.air_height > 2.0 {
                base_grip * 0.20
            } else {
                base_grip
            };
            let steer_accel = (desired_lat - car.lateral) * grip * 0.12 + centrifugal;
            car.lat_vel += steer_accel;
            car.lat_vel *= (1.0 - grip * 0.75).clamp(0.70, 0.97);
            car.lateral += car.lat_vel;

            // --- Rail-Aware Momentum Wall Collision vs. Open-Edge Fall-Off ---
            let rails = rails_at(layout, car.distance);
            let has_right_rail = matches!(rails, Rails::Both | Rails::Right);
            let has_left_rail = matches!(rails, Rails::Both | Rails::Left);
            if car.lateral > RAIL_LIMIT && has_right_rail {
                apply_wall_hit(car, 1.0);
            } else if car.lateral < -RAIL_LIMIT && has_left_rail {
                apply_wall_hit(car, -1.0);
            } else if car.lateral.abs() > FALL_EDGE {
                car.off_track_frames = RESPAWN_FRAMES;
                car.fall_offs += 1;
                car.air_vel = -0.35;
                continue;
            }

            // Visual slip yaw angle, toward the road's right.
            let target_slip = (curvature * 0.24 + car.lat_vel * 8.5).clamp(-0.44, 0.44);
            car.slip_angle += (target_slip - car.slip_angle) * 0.16;

            // --- Advance along lap (units/frame) ---
            let step_d = car.speed_upf;
            let next_d = car.distance + step_d;
            if next_d >= lap {
                if car.lap_count >= 1 && car.total_distance > lap * 0.5 {
                    let finished = car.lap_time;
                    car.last_lap = Some(finished);
                    car.best_lap = Some(match car.best_lap {
                        Some(b) => b.min(finished),
                        None => finished,
                    });
                }
                car.lap_time = 0.0;
                car.lap_count += 1;
            }
            car.distance = next_d.rem_euclid(lap);
            car.total_distance += step_d;

            let new_frame = sample_at(samples, car.distance);
            car.world_pos = road_point(&new_frame, car.lateral, 2.2 + car.air_height);
            car.forward = new_frame.forward;
            car.right = new_frame.right;
            car.up = new_frame.up;

            // Record thruster trail position (every 2 frames for smooth ribbon length).
            let tail = add(car.world_pos, scale(car.forward, -6.5));
            if car.trail.len() >= TRAIL_LEN {
                car.trail.pop_front();
            }
            car.trail.push_back((tail, car.boost_frames > 0));
        }
    }

    /// Lead machine (highest total distance).
    pub fn leader(&self) -> Option<&GhostCar> {
        self.cars
            .iter()
            .max_by(|a, b| a.total_distance.total_cmp(&b.total_distance))
    }

    /// Indices of all cars sorted from P1 to P5.
    pub fn standings(&self) -> Vec<usize> {
        let mut order: Vec<usize> = (0..self.cars.len()).collect();
        order.sort_by(|&a, &b| {
            self.cars[b]
                .total_distance
                .total_cmp(&self.cars[a].total_distance)
        });
        order
    }

    /// Chase camera positioned behind and above the followed ghost car.
    pub fn follow_camera(&self, fov_y: f32) -> Option<Camera> {
        let car = match self.follow {
            FollowCam::Free => return None,
            FollowCam::Lead => self.leader()?,
            FollowCam::Car(i) => self.cars.get(i)?,
        };
        let boost_pull = if car.boost_frames > 0 { 10.0 } else { 0.0 };
        let eye = add(
            car.world_pos,
            add(
                scale(car.forward, -(44.0 + boost_pull)),
                scale(car.up, 16.0),
            ),
        );
        let target = add(
            car.world_pos,
            add(scale(car.forward, 55.0), scale(car.up, 4.0)),
        );
        Some(Camera::looking(eye, target, fov_y))
    }

    pub fn total_wall_hits(&self) -> u32 {
        self.cars.iter().map(|c| c.wall_hits).sum()
    }

    pub fn total_fall_offs(&self) -> u32 {
        self.cars.iter().map(|c| c.fall_offs).sum()
    }

    pub fn overall_best_lap(&self) -> Option<f32> {
        self.cars.iter().filter_map(|c| c.best_lap).reduce(f32::min)
    }
}

fn apply_wall_hit(car: &mut GhostCar, side_sign: f32) {
    let impact = (car.lat_vel * side_sign).max(0.0);
    car.lateral = RAIL_LIMIT * side_sign;
    car.lat_vel = -impact * 0.42 * side_sign;
    if impact > 0.006 && car.wall_spark <= 0.01 {
        car.wall_hits += 1;
        car.wall_spark = 0.25;
        // Retail `spec.body` (`CarBody+0x30`) is a damage multiplier: lower = tougher
        // (e.g. Fat Shark 0.35, Wild Goose 0.40 vs Twin Noritta 1.30).
        let body_mult = car.profile.spec.body;
        let scrub = (impact * 6.0 * body_mult).clamp(0.03, 0.24);
        car.mom_fwd *= 1.0 - scrub;
        car.speed_upf = car.mom_fwd / car.profile.spec.weight;
        let dmg = (impact * 240.0 * body_mult).clamp(2.0, 16.0);
        car.energy = (car.energy - dmg).max(5.0);
    }
}

fn wrapped_delta(from: f32, to: f32, lap: f32) -> f32 {
    let mut d = to - from;
    if d < -lap * 0.5 {
        d += lap;
    } else if d > lap * 0.5 {
        d -= lap;
    }
    d
}

fn rails_at(layout: &Layout, d: f32) -> Rails {
    let mut active = Rails::Both;
    for r in &layout.rails {
        if !r.hidden && d >= r.from && d <= r.to {
            active = intersect_rails(active, r.rails);
        }
    }
    active
}

fn intersect_rails(a: Rails, b: Rails) -> Rails {
    let left = matches!(a, Rails::Both | Rails::Left) && matches!(b, Rails::Both | Rails::Left);
    let right =
        matches!(a, Rails::Both | Rails::Right) && matches!(b, Rails::Both | Rails::Right);
    match (left, right) {
        (true, true) => Rails::Both,
        (true, false) => Rails::Left,
        (false, true) => Rails::Right,
        (false, false) => Rails::None,
    }
}

fn on_recover_strip(rec: &RecoverStrip, d: f32, lateral: f32, half_width: f32) -> bool {
    if rec.hidden || d < rec.from || d > rec.to {
        return false;
    }
    let hw = half_width.max(1.0);
    let strip_w = rec.width.unwrap_or(hw * 0.4);
    let w_norm = (strip_w / hw).clamp(0.1, 2.0);
    if let Some(centre) = rec.lateral {
        (lateral - centre).abs() <= w_norm * 0.5
    } else {
        match rec.side {
            Side::Left => lateral <= -1.0 + w_norm,
            Side::Right => lateral >= 1.0 - w_norm,
            Side::Both => lateral <= -1.0 + w_norm || lateral >= 1.0 - w_norm,
        }
    }
}

struct SampledFrame {
    centre: V3,
    forward: V3,
    right: V3,
    up: V3,
    half_width: f32,
}

fn sample_at(samples: &[RoadSample], d: f32) -> SampledFrame {
    let i = samples.partition_point(|s| s.distance < d);
    let (a, b, t) = if i == 0 {
        (&samples[0], &samples[0], 0.0)
    } else if i >= samples.len() {
        let last = samples.last().expect("non-empty");
        (last, last, 0.0)
    } else {
        let (a, b) = (&samples[i - 1], &samples[i]);
        let span = (b.distance - a.distance).max(1e-5);
        (a, b, ((d - a.distance) / span).clamp(0.0, 1.0))
    };
    let lerp = |u: V3, v: V3| -> V3 { std::array::from_fn(|k| u[k] + (v[k] - u[k]) * t) };
    let centre = lerp(a.centre, b.centre);
    let right = norm(lerp(a.right, b.right));
    let n = samples.len();
    let idx = i.min(n.saturating_sub(1));
    let prev = if idx == 0 { n.saturating_sub(2) } else { idx - 1 };
    let next = if idx + 1 >= n { 1.min(n - 1) } else { idx + 1 };
    let forward = norm([
        samples[next].centre[0] - samples[prev].centre[0],
        samples[next].centre[1] - samples[prev].centre[1],
        samples[next].centre[2] - samples[prev].centre[2],
    ]);
    let up = norm(cross(forward, right));
    let half_width = a.half_width + (b.half_width - a.half_width) * t;
    SampledFrame {
        centre,
        forward,
        right,
        up,
        half_width,
    }
}

/// The push across the road (to its right) in a bend and on a bank.
fn slide(curvature: f32, bank_sin: f32, speed: f32) -> f32 {
    let v_ratio = (speed / 4.8).powi(2);
    -(curvature * v_ratio * 0.0085 + bank_sin * 0.0072)
}

fn road_point(frame: &SampledFrame, lateral: f32, above: f32) -> V3 {
    let across = lateral * frame.half_width;
    add(
        add(frame.centre, scale(frame.right, across)),
        scale(frame.up, above),
    )
}

fn format_lap_time(seconds: f32) -> String {
    let mins = (seconds / 60.0).floor() as u32;
    let rem = seconds - mins as f32 * 60.0;
    format!("{mins}:{rem:04.1}")
}

/// Hit-test user-authored AI racing line waypoint handles in viewport-local pixels.
pub fn hit_ai_point(
    camera: &Camera,
    size: [f32; 2],
    samples: &[RoadSample],
    points: &[AiLinePoint],
    mouse: [f32; 2],
) -> Option<usize> {
    let lap = samples.last()?.distance;
    if lap <= 1.0 {
        return None;
    }
    let mut best: Option<(usize, f32)> = None;
    for (i, pt) in points.iter().enumerate() {
        let frame = sample_at(samples, pt.at.rem_euclid(lap));
        let world = road_point(&frame, pt.lateral, 2.2);
        if let Some((px, _)) = camera.project(world, size) {
            let d = (px[0] - mouse[0]).hypot(px[1] - mouse[1]);
            if d <= 14.0 && best.is_none_or(|(_, bd)| d < bd) {
                best = Some((i, d));
            }
        }
    }
    best.map(|(i, _)| i)
}

/// Project and paint all ghost cars, their thruster trails, the 4 `enemy_line`
/// ribbons, and editable AI waypoint handles. Zero GPU uploads.
pub fn paint_sim(
    painter: &egui::Painter,
    rect: egui::Rect,
    camera: &Camera,
    sim: &SimState,
    samples: &[RoadSample],
    ai_points: &[AiLinePoint],
) {
    let size = [rect.width(), rect.height()];
    let to_screen = |p: V3| -> Option<(egui::Pos2, f32)> {
        let (px, depth) = camera.project(p, size)?;
        Some((rect.min + egui::vec2(px[0], px[1]), depth))
    };

    // 1. Optional 4-lane AI racing lines overlay (always shown while Edit AI is on).
    if (sim.show_ai_lines || sim.edit_ai_line)
        && let (Some(bytes), Some(lap)) = (&sim.ai_lines, samples.last().map(|s| s.distance))
        && lap > 1.0
    {
        let steps = 160usize;
        for (lane, &base_col) in LANE_COLORS.iter().enumerate() {
            let emphasized = sim.edit_lane.is_none() || sim.edit_lane == Some(lane as u8);
            let alpha = if emphasized { 175 } else { 55 };
            let col = egui::Color32::from_rgba_unmultiplied(
                base_col.r(),
                base_col.g(),
                base_col.b(),
                alpha,
            );
            let stroke = egui::Stroke::new(if emphasized { 2.0_f32 } else { 1.1_f32 }, col);
            let mut prev_screen: Option<egui::Pos2> = None;
            for s in 0..=steps {
                let frac = (s % steps) as f32 / steps as f32;
                let d = frac * lap;
                let lat = sample_ai_lane(bytes, lane, frac);
                let frame = sample_at(samples, d);
                let pt = road_point(&frame, lat, 1.5);
                if let Some((sp, _)) = to_screen(pt) {
                    if let Some(p0) = prev_screen
                        && (sp - p0).length_sq() < 260.0 * 260.0
                    {
                        painter.line_segment([p0, sp], stroke);
                    }
                    prev_screen = Some(sp);
                } else {
                    prev_screen = None;
                }
            }
        }

        // Draw editable AI waypoint handles on the road.
        for (i, pt) in ai_points.iter().enumerate() {
            let frame = sample_at(samples, pt.at.rem_euclid(lap));
            let world = road_point(&frame, pt.lateral, 2.2);
            if let Some((sp, _)) = to_screen(world) {
                let fill = pt
                    .lane
                    .and_then(|l| LANE_COLORS.get(l as usize).copied())
                    .unwrap_or(egui::Color32::WHITE);
                let selected = sim.selected_ai_point == Some(i);
                let r = if selected { 7.0_f32 } else { 5.2_f32 };
                painter.circle_filled(sp, r, fill);
                painter.circle_stroke(
                    sp,
                    r + 1.5,
                    egui::Stroke::new(
                        if selected { 2.2_f32 } else { 1.2_f32 },
                        if selected {
                            egui::Color32::from_rgb(255, 220, 70)
                        } else {
                            egui::Color32::from_rgb(20, 26, 36)
                        },
                    ),
                );
            }
        }
    }

    // 2. Ghost cars sorted back-to-front.
    let mut order: Vec<(usize, f32)> = sim
        .cars
        .iter()
        .enumerate()
        .filter_map(|(i, c)| to_screen(c.world_pos).map(|(_, d)| (i, d)))
        .collect();
    order.sort_by(|a, b| b.1.total_cmp(&a.1));

    for (idx, _) in order {
        let car = &sim.cars[idx];
        let [r, g, b] = car.profile.color;

        // Thruster trail ribbon.
        let n = car.trail.len();
        if n >= 2 {
            for k in 0..n - 1 {
                let (p0, boost0) = car.trail[k];
                let (p1, _) = car.trail[k + 1];
                if let (Some((s0, _)), Some((s1, _))) = (to_screen(p0), to_screen(p1)) {
                    let frac = (k + 1) as f32 / n as f32;
                    let alpha = (frac * frac * if boost0 { 225.0 } else { 140.0 }) as u8;
                    let col = if boost0 {
                        egui::Color32::from_rgba_unmultiplied(180, 245, 255, alpha)
                    } else if car.recover_glow > 0.0 {
                        egui::Color32::from_rgba_unmultiplied(90, 190, 255, alpha)
                    } else {
                        egui::Color32::from_rgba_unmultiplied(r, g, b, alpha)
                    };
                    let width = (1.5 + frac * if boost0 { 4.2 } else { 2.2 }).clamp(1.0, 5.8);
                    painter.line_segment([s0, s1], egui::Stroke::new(width, col));
                }
            }
        }

        // 3D F-Zero wedge craft tilted with road frame + drift slip angle.
        let (sin_s, cos_s) = car.slip_angle.sin_cos();
        let fwd = norm(add(scale(car.forward, cos_s), scale(car.right, sin_s)));
        let side = norm(add(scale(car.right, cos_s), scale(car.forward, -sin_s)));
        let up = car.up;
        let pt = |f: f32, s: f32, u: f32| -> V3 {
            add(
                add(add(car.world_pos, scale(fwd, f)), scale(side, s)),
                scale(up, u),
            )
        };

        let nose = pt(8.5, 0.0, 0.3);
        let wing_l = pt(-5.5, 5.2, 0.2);
        let wing_r = pt(-5.5, -5.2, 0.2);
        let tail = pt(-6.5, 0.0, 0.8);
        let canopy = pt(1.0, 0.0, 2.8);

        if let (Some((sn, _)), Some((sl, _)), Some((sr, _)), Some((st, _)), Some((sc, _))) = (
            to_screen(nose),
            to_screen(wing_l),
            to_screen(wing_r),
            to_screen(tail),
            to_screen(canopy),
        ) {
            let hull = if car.off_track_frames > 0 {
                egui::Color32::from_rgba_unmultiplied(255, 70, 70, 185)
            } else {
                egui::Color32::from_rgba_unmultiplied(r, g, b, 180)
            };
            let wing = egui::Color32::from_rgba_unmultiplied(
                (r as u16 * 3 / 4) as u8,
                (g as u16 * 3 / 4) as u8,
                (b as u16 * 3 / 4) as u8,
                165,
            );
            let edge = egui::Stroke::new(
                1.4_f32,
                if car.wall_spark > 0.0 {
                    egui::Color32::from_rgb(255, 220, 90)
                } else if car.boost_frames > 0 {
                    egui::Color32::from_rgb(235, 250, 255)
                } else {
                    egui::Color32::from_rgba_unmultiplied(255, 255, 255, 210)
                },
            );
            painter.add(egui::Shape::convex_polygon(vec![sn, sc, sl], hull, edge));
            painter.add(egui::Shape::convex_polygon(vec![sn, sr, sc], wing, edge));
            painter.add(egui::Shape::convex_polygon(
                vec![sc, st, sl],
                wing,
                egui::Stroke::NONE,
            ));
            painter.add(egui::Shape::convex_polygon(
                vec![sc, sr, st],
                hull,
                egui::Stroke::NONE,
            ));
            let glow_r = if car.boost_frames > 0 { 4.5_f32 } else { 2.5_f32 };
            let glow_c = if car.boost_frames > 0 {
                egui::Color32::from_rgba_unmultiplied(200, 250, 255, 230)
            } else if car.wall_spark > 0.0 {
                egui::Color32::from_rgba_unmultiplied(255, 160, 50, 235)
            } else {
                egui::Color32::from_rgba_unmultiplied(255, 190, 90, 200)
            };
            painter.circle_filled(st, glow_r, glow_c);
        }
    }
}

/// Interactive HUD overlay in the top-left of the 3D viewport: playback
/// controls, follow-camera selector, AI lines toggle & editor, live 5-car
/// standings (with energy), and track diagnostics.
pub fn paint_sim_hud(
    ctx: &egui::Context,
    rect: egui::Rect,
    sim: &mut SimState,
    ai_line: &AiLineSettings,
    lap_length: f32,
) -> SimHudAction {
    let mut action = SimHudAction::None;
    let standings = sim.standings();
    let pal = crate::theme::palette(ctx);
    let frame = egui::Frame::NONE
        .fill(pal.shade)
        .stroke(egui::Stroke::new(1.0_f32, pal.lit))
        .corner_radius(pal.corners())
        .inner_margin(egui::Margin::symmetric(8, 6));

    egui::Area::new(egui::Id::new("ghost_sim_hud"))
        .order(egui::Order::Foreground)
        .fixed_pos(rect.min + egui::vec2(10.0, 10.0))
        .show(ctx, |ui| {
            frame.show(ui, |ui| {
                ui.set_min_width(290.0);
                // Controls row.
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new("SIM")
                            .monospace()
                            .strong()
                            .small()
                            .color(pal.lit),
                    );
                    if ui
                        .small_button(if sim.paused { "▶" } else { "⏸" })
                        .on_hover_text(if sim.paused {
                            "Resume simulation"
                        } else {
                            "Pause simulation"
                        })
                        .clicked()
                    {
                        sim.paused = !sim.paused;
                    }
                    if ui.small_button("↺").on_hover_text("Restart grid").clicked() {
                        action = SimHudAction::Restart;
                    }
                    let follow_label = match sim.follow {
                        FollowCam::Free => "Cam: Free",
                        FollowCam::Lead => "Cam: Lead",
                        FollowCam::Car(i) => {
                            sim.cars.get(i).map_or("Cam: Car", |c| c.profile.spec.name)
                        }
                    };
                    if ui
                        .small_button(sim.pack.label())
                        .on_hover_text("Cycle retail 5-machine pack (Classic / Heavy / Light / Speed / AX)")
                        .clicked()
                    {
                        action = SimHudAction::SwitchPack(sim.pack.next());
                    }
                    if ui
                        .selectable_label(sim.follow != FollowCam::Free, follow_label)
                        .on_hover_text("Follow the leader (or click any machine below)")
                        .clicked()
                    {
                        sim.follow = match sim.follow {
                            FollowCam::Free => FollowCam::Lead,
                            FollowCam::Lead | FollowCam::Car(_) => FollowCam::Free,
                        };
                    }
                    if ui
                        .selectable_label(sim.show_ai_lines || sim.edit_ai_line, "AI")
                        .on_hover_text("Show the 4 generated enemy_line racing lanes")
                        .clicked()
                    {
                        sim.show_ai_lines = !sim.show_ai_lines;
                        if !sim.show_ai_lines {
                            sim.edit_ai_line = false;
                        }
                    }
                    if ui
                        .selectable_label(sim.edit_ai_line, "Edit AI")
                        .on_hover_text(
                            "Edit AI racing lines: click road to add waypoints, drag handles to reshape, tune apex/dash pull",
                        )
                        .clicked()
                    {
                        sim.edit_ai_line = !sim.edit_ai_line;
                        if sim.edit_ai_line {
                            sim.show_ai_lines = true;
                        }
                    }
                    if ui.small_button("✖").on_hover_text("Stop simulation (Esc)").clicked() {
                        action = SimHudAction::Stop;
                    }
                });

                ui.add_space(3.0);

                // Live standings rows.
                for (rank, &idx) in standings.iter().enumerate() {
                    let car = &sim.cars[idx];
                    let [r, g, b] = car.profile.color;
                    let kmh = car.speed_kmh().round() as i32;
                    let is_followed = sim.follow == FollowCam::Car(idx)
                        || (sim.follow == FollowCam::Lead && rank == 0);
                    let badge = if car.off_track_frames > 0 {
                        ("OFF", egui::Color32::from_rgb(255, 95, 95))
                    } else if car.boost_frames > 0 {
                        ("BOOST", egui::Color32::from_rgb(130, 240, 255))
                    } else if car.air_height > 2.5 {
                        ("AIR", egui::Color32::from_rgb(255, 220, 110))
                    } else if car.recover_glow > 0.0 {
                        ("PIT", egui::Color32::from_rgb(100, 195, 255))
                    } else if car.drafting {
                        ("DRAFT", egui::Color32::from_rgb(185, 225, 255))
                    } else {
                        ("", egui::Color32::TRANSPARENT)
                    };
                    let best = car
                        .best_lap
                        .map(format_lap_time)
                        .unwrap_or_else(|| format!("L{}", car.lap_count));
                    let energy_col = if car.energy < 25.0 {
                        egui::Color32::from_rgb(255, 100, 90)
                    } else if car.recover_glow > 0.0 {
                        egui::Color32::from_rgb(100, 215, 255)
                    } else {
                        egui::Color32::from_rgb(120, 225, 145)
                    };
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new(format!("P{}", rank + 1))
                                .monospace()
                                .small()
                                .color(pal.muted),
                        );
                        ui.label(
                            egui::RichText::new("■")
                                .small()
                                .color(egui::Color32::from_rgb(r, g, b)),
                        );
                        let name_text = egui::RichText::new(format!("{:<15}", car.profile.spec.name))
                            .monospace()
                            .small()
                            .color(if is_followed {
                                egui::Color32::WHITE
                            } else {
                                pal.text
                            });
                        if ui
                            .selectable_label(is_followed, name_text)
                            .on_hover_text(format!(
                                "Click to follow {} ({:.0} kg · max {:.2} · boost {:.1}×{:.2}s · body {:.2})",
                                car.profile.spec.name,
                                car.profile.spec.weight,
                                car.profile.spec.max_speed,
                                car.profile.spec.boost_strength,
                                car.profile.spec.boost_duration,
                                car.profile.spec.body,
                            ))
                            .clicked()
                        {
                            sim.follow = if sim.follow == FollowCam::Car(idx) {
                                FollowCam::Free
                            } else {
                                FollowCam::Car(idx)
                            };
                        }
                        ui.label(
                            egui::RichText::new(format!("{kmh:>4} km/h"))
                                .monospace()
                                .small()
                                .color(pal.text),
                        );
                        ui.label(
                            egui::RichText::new(format!("{:>3.0}%", car.energy))
                                .monospace()
                                .small()
                                .color(energy_col),
                        );
                        ui.label(
                            egui::RichText::new(format!("{best:>5}"))
                                .monospace()
                                .small()
                                .color(pal.muted),
                        );
                        if !badge.0.is_empty() {
                            ui.label(
                                egui::RichText::new(badge.0)
                                    .monospace()
                                    .strong()
                                    .small()
                                    .color(badge.1),
                            );
                        }
                    });
                }

                // Diagnostics footer.
                let hits = sim.total_wall_hits();
                let falls = sim.total_fall_offs();
                let best_lap = sim.overall_best_lap();
                if hits > 0 || falls > 0 || best_lap.is_some() {
                    ui.add_space(3.0);
                    ui.horizontal(|ui| {
                        if let Some(b) = best_lap {
                            ui.label(
                                egui::RichText::new(format!("Best {}", format_lap_time(b)))
                                    .monospace()
                                    .small()
                                    .color(egui::Color32::from_rgb(130, 235, 175)),
                            );
                        }
                        if hits > 0 {
                            ui.label(
                                egui::RichText::new(format!("Wall hits: {hits}"))
                                    .monospace()
                                    .small()
                                    .color(egui::Color32::from_rgb(255, 200, 90)),
                            );
                        }
                        if falls > 0 {
                            ui.label(
                                egui::RichText::new(format!("Fall-offs: {falls}"))
                                    .monospace()
                                    .small()
                                    .color(pal.bad),
                            );
                        }
                    });
                }

                // Interactive AI Racing Line Editor drawer.
                if sim.edit_ai_line {
                    ui.separator();
                    let mut next = ai_line.clone();
                    let mut changed = false;

                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new("AI LINE")
                                .monospace()
                                .strong()
                                .small()
                                .color(egui::Color32::from_rgb(255, 210, 80)),
                        );
                        if ui.selectable_label(sim.edit_lane.is_none(), "All").clicked() {
                            sim.edit_lane = None;
                        }
                        for (lane, &c) in LANE_COLORS.iter().enumerate() {
                            let lbl = egui::RichText::new(format!("L{}", lane + 1)).color(c);
                            if ui
                                .selectable_label(sim.edit_lane == Some(lane as u8), lbl)
                                .clicked()
                            {
                                sim.edit_lane = Some(lane as u8);
                            }
                        }
                    });

                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new("Apex").small());
                        if ui
                            .add(
                                egui::DragValue::new(&mut next.config.apex_strength)
                                    .range(0.0..=0.35)
                                    .speed(0.005)
                                    .fixed_decimals(2),
                            )
                            .changed()
                        {
                            changed = true;
                        }
                        ui.label(egui::RichText::new("Dash").small());
                        if ui
                            .add(
                                egui::DragValue::new(&mut next.config.dash_pull_window)
                                    .range(0.0..=300.0)
                                    .speed(2.0)
                                    .fixed_decimals(0),
                            )
                            .changed()
                        {
                            changed = true;
                        }
                        ui.label(egui::RichText::new("Margin").small());
                        if ui
                            .add(
                                egui::DragValue::new(&mut next.config.edge_margin)
                                    .range(0.15..=0.48)
                                    .speed(0.005)
                                    .fixed_decimals(2),
                            )
                            .changed()
                        {
                            changed = true;
                        }
                    });

                    // Else the settings above would seem to do nothing.
                    if !next.laid.is_empty() {
                        ui.horizontal(|ui| {
                            ui.label(egui::RichText::new("Follows the imported course's own line").small().color(pal.muted));
                            if ui
                                .small_button("Drop")
                                .on_hover_text("Make a line from Apex, Dash and Margin instead. Undo brings the course's line back")
                                .clicked()
                            {
                                next.laid.clear();
                                changed = true;
                            }
                        });
                    }

                    if let Some(sel) = sim.selected_ai_point
                        && sel < next.points.len()
                    {
                        let mut delete_sel = false;
                        {
                            let pt = &mut next.points[sel];
                            ui.horizontal(|ui| {
                                ui.label(
                                    egui::RichText::new(format!("Pt #{sel}"))
                                        .monospace()
                                        .small()
                                        .color(egui::Color32::from_rgb(255, 220, 90)),
                                );
                                ui.label(egui::RichText::new("Lat").small());
                                if ui
                                    .add(
                                        egui::DragValue::new(&mut pt.lateral)
                                            .range(-1.0..=1.0)
                                            .speed(0.02)
                                            .fixed_decimals(2),
                                    )
                                    .changed()
                                {
                                    changed = true;
                                }
                                ui.label(egui::RichText::new("Rad").small());
                                if ui
                                    .add(
                                        egui::DragValue::new(&mut pt.radius)
                                            .range(20.0..=lap_length.max(200.0) * 0.5)
                                            .speed(4.0)
                                            .fixed_decimals(0),
                                    )
                                    .changed()
                                {
                                    changed = true;
                                }
                                if ui.small_button("Del").on_hover_text("Delete waypoint").clicked() {
                                    delete_sel = true;
                                }
                            });
                        }
                        if delete_sel {
                            next.points.remove(sel);
                            sim.selected_ai_point = None;
                            changed = true;
                        }
                    }

                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new(format!(
                                "{} pts · click road to add, drag handle to move",
                                next.points.len()
                            ))
                            .small()
                            .color(pal.muted),
                        );
                        if !next.points.is_empty()
                            && ui.small_button("Clear").on_hover_text("Remove all waypoints").clicked()
                        {
                            next.points.clear();
                            sim.selected_ai_point = None;
                            changed = true;
                        }
                        if !(next.config.is_default() && next.points.is_empty())
                            && ui
                                .small_button("Reset")
                                .on_hover_text("Reset AI config and waypoints to defaults")
                                .clicked()
                        {
                            next.config = AiLineConfig::default();
                            next.points.clear();
                            sim.selected_ai_point = None;
                            changed = true;
                        }
                    });

                    if changed {
                        action = SimHudAction::SetAiLine(next);
                    }
                }
            });
        });
    action
}

#[cfg(test)]
mod tests {
    use super::*;

    fn oval_layout() -> Layout {
        serde_json::from_str(
            r#"{
                "points": [
                    {"x": 0, "y": 600, "z": 0},
                    {"x": 0, "y": 600, "z": -800},
                    {"x": 800, "y": 600, "z": -800, "bank": 15},
                    {"x": 800, "y": 600, "z": 0, "bank": 15}
                ],
                "effects": { "dash": [{"at": 200, "lateral": 0.0}] }
            }"#,
        )
        .unwrap()
    }

    #[test]
    fn gfze_gravity_k_matches_decomp_formula() {
        use gx_track::machines::gfze_gravity_k;
        // Light machine (< 1200 kg): k = 3.6 - (1.5 + m/4000)
        let k_cat = gfze_gravity_k(1080.0);
        assert!((k_cat - (3.6 - (1.5 + 1080.0 / 4000.0))).abs() < 1e-5);
        // Medium machine (1260 kg): k = 1.5 + 1260/4000 = 1.815
        let k_falcon = gfze_gravity_k(1260.0);
        assert!((k_falcon - 1.815).abs() < 1e-5);
        // Very heavy machine (> 2000 kg): clamped to 2.0
        assert_eq!(gfze_gravity_k(2400.0), 2.0);
    }

    #[test]
    fn ghost_cars_accelerate_under_gfze_momentum_and_hit_realistic_cruise_speed() {
        let layout = oval_layout();
        let track = layout.track().unwrap();
        let samples = track.road_samples();
        let mut sim = SimState::spawn(&samples).expect("spawn sim");
        assert_eq!(sim.cars.len(), 5);
        let before = sim.cars[0].total_distance;
        // Run 4 seconds (240 frames at 60 Hz).
        for _ in 0..240 {
            sim.step(&samples, &layout, FRAME_DT);
        }
        assert!(sim.cars[0].total_distance > before + 600.0);
        // Realistic GFZE01 speed range (800..1700 km/h, not 2400 km/h warp speed).
        let kmh = sim.cars[0].speed_kmh();
        assert!(
            (750.0..=1700.0).contains(&kmh),
            "expected realistic GFZE01 speed, got {kmh:.1} km/h"
        );
    }

    #[test]
    fn heavier_machine_retains_more_speed_after_boost_than_lighter_machine() {
        // Fire Stingray (1960 kg) vs White Cat (1150 kg): same initial speed,
        // quadratic drag `8 * v^2 / mass` slows the lighter machine faster.
        let layout = oval_layout();
        let track = layout.track().unwrap();
        let samples = track.road_samples();
        let mut sim = SimState::spawn(&samples).expect("spawn sim");
        let boost_upf = 1550.0 / KMH_PER_UNIT_FRAME;
        for c in &mut sim.cars {
            c.speed_upf = boost_upf;
            c.mom_fwd = boost_upf * c.profile.spec.weight;
            c.boost_frames = 0;
            c.boost_energy = 0.0;
        }
        for _ in 0..30 {
            sim.step(&samples, &layout, FRAME_DT);
        }
        let stingray = sim.cars[2].speed_kmh(); // 1960 kg
        let white_cat = sim.cars[4].speed_kmh(); // 1150 kg
        assert!(
            stingray > white_cat,
            "heavy Fire Stingray ({stingray:.1}) should retain more post-boost speed than light White Cat ({white_cat:.1})"
        );
    }

    #[test]
    fn jump_plate_respects_retail_200kmh_threshold_and_113_ratio() {
        let mut layout = oval_layout();
        layout.effects.surfaces.push(gx_track::generate::SurfacePatch {
            layer: gx_formats::coli_layout::SURFACE_JUMP,
            from: 300.0,
            to: 360.0,
            lateral: 0.0,
            width: 80.0,
            hidden: false,
        });
        let track = layout.track().unwrap();
        let samples = track.road_samples();
        let mut sim = SimState::spawn(&samples).expect("spawn sim");
        // Below 200 km/h: no launch (`coli_b.c:5665`).
        sim.cars[0].distance = 320.0;
        sim.cars[0].lateral = 0.0;
        sim.cars[0].speed_upf = 150.0 / KMH_PER_UNIT_FRAME;
        sim.cars[0].mom_fwd = sim.cars[0].speed_upf * sim.cars[0].profile.spec.weight;
        sim.step(&samples, &layout, FRAME_DT);
        assert_eq!(sim.cars[0].air_height, 0.0);

        // Above 200 km/h: launches with `1.13 * v_fwd` (`coli_b.c:5672`).
        sim.cars[0].distance = 320.0;
        sim.cars[0].lateral = 0.0;
        sim.cars[0].speed_upf = 1000.0 / KMH_PER_UNIT_FRAME;
        sim.cars[0].mom_fwd = sim.cars[0].speed_upf * sim.cars[0].profile.spec.weight;
        sim.step(&samples, &layout, FRAME_DT);
        assert!(sim.cars[0].air_height > 4.0, "expected launch at 1000 km/h");
    }

    #[test]
    fn pack_switch_loads_heavyweights_with_retail_weights() {
        let layout = oval_layout();
        let track = layout.track().unwrap();
        let samples = track.road_samples();
        let mut sim = SimState::spawn(&samples).expect("spawn sim");
        sim.switch_pack(&samples, MachinePack::Heavyweights);
        assert_eq!(sim.pack, MachinePack::Heavyweights);
        assert_eq!(sim.cars[0].profile.spec.name, "Fat Shark");
        assert_eq!(sim.cars[0].profile.spec.weight, 2490.0);
    }

    #[test]
    fn cars_and_line_points_lie_on_the_side_that_pads_do() {
        let layout = oval_layout();
        let track = layout.track().unwrap();
        let samples = track.road_samples();
        for lateral in [-0.6f32, 0.6] {
            let frame = sample_at(&samples, 300.0);
            let pad = track.surface_sampler().point(300.0, lateral * frame.half_width).0;
            let car = road_point(&frame, lateral, 0.0);
            assert!((0..3).all(|k| (pad[k] - car[k]).abs() < 1.0), "{pad:?} {car:?}");
        }
        // A bend to the right pushes them left, and so does a bank whose right
        // side is up.
        assert!(slide(0.5, 0.0, 9.0) < 0.0 && slide(0.0, 0.3, 1.0) < 0.0);
    }

    #[test]
    fn user_ai_line_waypoint_pulls_generated_lines_and_cars() {
        let mut layout = oval_layout();
        layout.ai_line.points.push(AiLinePoint {
            at: 400.0,
            lateral: 0.80,
            lane: None,
            radius: 200.0,
        });
        let track = layout.track().unwrap();
        let sampler = track.surface_sampler();
        let samples = track.road_samples();
        let lap = samples.last().unwrap().distance;
        let mut sim = SimState::spawn(&samples).expect("spawn sim");
        sim.sync_ai_lines(&sampler, &samples, &layout, 1);
        let bytes = sim.ai_lines.expect("ai lines synced");
        let lat_at_400 = sample_ai_lane(&bytes, 1, 400.0 / lap);
        assert!(
            lat_at_400 > 0.35,
            "waypoint at lateral +0.80 should pull lane 1 right, got {lat_at_400:.3}"
        );
    }

    #[test]
    fn corner_steering_completes_laps_cleanly_on_railed_oval() {
        let layout = oval_layout();
        let track = layout.track().unwrap();
        let sampler = track.surface_sampler();
        let samples = track.road_samples();
        let mut sim = SimState::spawn(&samples).expect("spawn sim");
        sim.sync_ai_lines(&sampler, &samples, &layout, 1);
        for _ in 0..900 {
            sim.step(&samples, &layout, FRAME_DT);
        }
        assert!(
            sim.overall_best_lap().is_some(),
            "pack should complete at least one lap"
        );
        assert_eq!(sim.total_fall_offs(), 0, "railed oval should have zero fall-offs");
    }

    #[test]
    fn tuned_machines_race_as_tuned_and_go_back() {
        let layout = oval_layout();
        let samples = layout.track().unwrap().surface_sampler().road_samples();
        let lead = |tuned: &crate::machines_page::Tuned| {
            let mut sim = SimState::spawn(&samples).unwrap();
            let speed = sim.cars[0].mom_fwd / sim.cars[0].profile.spec.weight;
            sim.tune(tuned);
            assert!((sim.cars[0].mom_fwd / sim.cars[0].profile.spec.weight - speed).abs() < 1e-4);
            for _ in 0..600 {
                sim.step(&samples, &layout, FRAME_DT);
            }
            sim.cars[0].total_distance
        };
        let falcon = gx_track::machines::MACHINES[6];
        let plain = lead(&Default::default());
        let quick = lead(&[(6, MachineSpec { accel: 1.0, max_speed: 0.6, ..falcon })].into());
        assert!(quick > plain + 50.0, "{quick} {plain}");
        assert_eq!(lead(&Default::default()), plain);
    }

    #[test]
    fn rail_less_stretch_allows_fall_off_and_respawn() {
        let mut layout = oval_layout();
        layout.rails.push(gx_track::generate::RailSection {
            from: 200.0,
            to: 1200.0,
            rails: Rails::None,
            hidden: false,
        });
        let track = layout.track().unwrap();
        let samples = track.road_samples();
        let mut sim = SimState::spawn(&samples).expect("spawn sim");
        sim.cars[0].distance = 500.0;
        sim.cars[0].lateral = 1.03;
        sim.cars[0].lat_vel = 0.08;
        sim.step(&samples, &layout, FRAME_DT);
        assert!(sim.cars[0].off_track_frames > 0, "car should fall off open edge");
        assert_eq!(sim.cars[0].fall_offs, 1);
        for _ in 0..70 {
            sim.step(&samples, &layout, FRAME_DT);
        }
        assert_eq!(sim.cars[0].off_track_frames, 0, "car should respawn onto the road");
        assert!(sim.cars[0].lateral.abs() < 0.8);
    }

    #[test]
    fn follow_camera_and_pause_work() {
        let layout = oval_layout();
        let track = layout.track().unwrap();
        let samples = track.road_samples();
        let mut sim = SimState::spawn(&samples).expect("spawn sim");
        assert!(sim.follow_camera(0.8).is_none());
        sim.follow = FollowCam::Lead;
        assert!(sim.follow_camera(0.8).is_some());
        sim.paused = true;
        let d0 = sim.cars[0].total_distance;
        sim.step(&samples, &layout, FRAME_DT * 5.0);
        assert_eq!(sim.elapsed, 0.0);
        assert_eq!(sim.cars[0].total_distance, d0);
    }
}
