//! Stage Studio data model: decomp-backed course volumes, spawners, gates,
//! object behaviors, moving cells, wall frames, spotlights, flares, fog curves,
//! weather, and course/machine lighting.
//!
//! All fields default to empty/neutral so existing `layout.json` files load
//! unchanged and serialize cleanly with `skip_serializing_if`.

use gx_formats::coli::flags;
use gx_formats::coli_layout::{GateRecord, SpawnRecord, VolumeRecord};
use serde::{Deserialize, Serialize};

fn is_zero_f32(v: &f32) -> bool {
    *v == 0.0
}

fn is_true(v: &bool) -> bool {
    *v
}

fn default_true() -> bool {
    true
}

fn default_one() -> f32 {
    1.0
}

fn default_lap_mask() -> u8 {
    0x7 // all 3 laps
}

fn is_all_laps(v: &u8) -> bool {
    *v == 0x7 || *v == 0
}

fn deg_to_s16(deg: f32) -> i16 {
    (deg.rem_euclid(360.0) / 360.0 * 65536.0).round() as u16 as i16
}

/// Engine behavior flags on a placed retail or custom object (`CourseObject.flags` + `uv_scroll`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ObjectBehavior {
    /// Place in the solid/collidable object slice (`first_solid_object`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub solid: bool,
    /// Explosive landmine (`OBJECT_MINE_HIT` / `OBJECT_MINE_SPENT` lifecycle).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub landmine: bool,
    /// Camera-facing billboard (`OBJECT_BILLBOARD`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub billboard: bool,
    /// Gentle wobble animation (`OBJECT_WOBBLES`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub wobbles: bool,
    /// Additive glow blend (`OBJECT_ADD_COLOR`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub additive_glow: bool,
    /// Disable depth buffer writes (`OBJECT_NO_Z_WRITE`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub no_z_write: bool,
    /// Bitmask of laps where the object appears: bit 0 = Lap 1, bit 1 = Lap 2, bit 2 = Lap 3 (`0x7` = all).
    #[serde(default = "default_lap_mask", skip_serializing_if = "is_all_laps")]
    pub lap_mask: u8,
    /// Per-frame texture UV scroll `[u, v]` (`OBJECT_UV_SCROLL` + `+0x34` block).
    #[serde(default, skip_serializing_if = "is_zero_uv")]
    pub uv_scroll: [f32; 2],
    /// Optional trigger volume channel `0..16` (`OBJECT_TRIGGERED`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trigger_channel: Option<u8>,
    /// Keyframed motion animation (`CourseObjectAnim` pos/rot/scale/opacity).
    #[serde(default, skip_serializing_if = "ObjectAnimation::is_default")]
    pub animation: ObjectAnimation,
    /// Objects with the same number share one motion: the editor changes
    /// them together. Each has the whole motion of its own all the same, so a
    /// build needs nothing of this.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub motion_group: Option<u32>,
}

/// One keyframe in an object's animation timeline (60 Hz frames).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AnimKeyframe {
    pub frame: f32,
    /// Local position offset `[x, y, z]` relative to the object's placed position.
    #[serde(default)]
    pub offset: [f32; 3],
    /// Local rotation delta `[pitch, yaw, roll]` in degrees.
    #[serde(default)]
    pub rot_deg: [f32; 3],
    /// Scale multiplier `[x, y, z]` (`[1, 1, 1]` = unchanged).
    #[serde(default = "default_vec3_one")]
    pub scale: [f32; 3],
    /// Opacity `0.0..=1.0` (`0.0` = hidden).
    #[serde(default = "default_one")]
    pub opacity: f32,
}

impl Default for AnimKeyframe {
    fn default() -> Self {
        Self {
            frame: 0.0,
            offset: [0.0; 3],
            rot_deg: [0.0; 3],
            scale: [1.0; 3],
            opacity: 1.0,
        }
    }
}

/// Keyframed animation track for a placed object (`CourseObjectAnim`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ObjectAnimation {
    #[serde(default)]
    pub enabled: bool,
    /// Total loop length in 60 Hz frames (e.g. `120.0` = 2 seconds).
    #[serde(default = "default_anim_duration")]
    pub duration_frames: f32,
    /// When false, stops at the final keyframe (`ANIM_NO_REPEAT`).
    #[serde(default = "default_true")]
    pub looping: bool,
    #[serde(default)]
    pub keyframes: Vec<AnimKeyframe>,
}

/// The longest animation: a minute of 60 Hz frames.
pub const MAX_ANIM_FRAMES: f32 = 3600.0;

fn default_anim_duration() -> f32 {
    120.0
}

impl Default for ObjectAnimation {
    fn default() -> Self {
        Self {
            enabled: false,
            duration_frames: default_anim_duration(),
            looping: true,
            keyframes: Vec::new(),
        }
    }
}

impl ObjectAnimation {
    pub fn is_default(&self) -> bool {
        !self.enabled && self.keyframes.is_empty()
    }

    /// The loop length used: at least a frame, at most [`MAX_ANIM_FRAMES`].
    pub fn duration(&self) -> f32 {
        self.duration_frames.clamp(1.0, MAX_ANIM_FRAMES)
    }

    /// Evaluate the interpolated pose at `frame`.
    pub fn sample(&self, frame: f32) -> AnimKeyframe {
        if !self.enabled || self.keyframes.is_empty() {
            return AnimKeyframe::default();
        }
        let mut sorted = self.keyframes.clone();
        sorted.sort_by(|a, b| a.frame.total_cmp(&b.frame));
        let dur = self.duration();
        let t = if self.looping {
            frame.rem_euclid(dur)
        } else {
            frame.clamp(0.0, dur)
        };
        if t <= sorted[0].frame || sorted.len() == 1 {
            return sorted[0].clone();
        }
        let last = sorted.last().unwrap();
        if t >= last.frame {
            return last.clone();
        }
        for pair in sorted.windows(2) {
            let (a, b) = (&pair[0], &pair[1]);
            if t >= a.frame && t <= b.frame {
                let span = (b.frame - a.frame).max(1e-4);
                let u = ((t - a.frame) / span).clamp(0.0, 1.0);
                // Smoothstep easing for pleasant motion
                let s = u * u * (3.0 - 2.0 * u);
                let lerp3 = |p: [f32; 3], q: [f32; 3]| [
                    p[0] + (q[0] - p[0]) * s,
                    p[1] + (q[1] - p[1]) * s,
                    p[2] + (q[2] - p[2]) * s,
                ];
                return AnimKeyframe {
                    frame: t,
                    offset: lerp3(a.offset, b.offset),
                    rot_deg: lerp3(a.rot_deg, b.rot_deg),
                    scale: lerp3(a.scale, b.scale),
                    opacity: a.opacity + (b.opacity - a.opacity) * s,
                };
            }
        }
        sorted[0].clone()
    }
}

fn is_zero_uv(uv: &[f32; 2]) -> bool {
    uv[0] == 0.0 && uv[1] == 0.0
}

impl Default for ObjectBehavior {
    fn default() -> Self {
        Self {
            solid: false,
            landmine: false,
            billboard: false,
            wobbles: false,
            additive_glow: false,
            no_z_write: false,
            lap_mask: 0x7,
            uv_scroll: [0.0, 0.0],
            trigger_channel: None,
            animation: ObjectAnimation::default(),
            motion_group: None,
        }
    }
}

impl ObjectBehavior {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    pub fn has_uv_scroll(&self) -> bool {
        self.uv_scroll[0].abs() > 1e-6 || self.uv_scroll[1].abs() > 1e-6
    }

    /// Combine these behaviors onto a base `CourseObject.flags` word.
    pub fn apply_to_flags(&self, base_flags: u32) -> u32 {
        // (Whether it is in view is the game's own bit, set every frame.)
        let mut f = base_flags;
        if self.billboard {
            f |= flags::OBJECT_BILLBOARD;
        }
        if self.wobbles {
            f |= flags::OBJECT_WOBBLES;
        }
        if self.additive_glow {
            f |= flags::OBJECT_ADD_COLOR;
        }
        if self.no_z_write {
            f |= flags::OBJECT_NO_Z_WRITE;
        }
        if self.has_uv_scroll() {
            f |= flags::OBJECT_UV_SCROLL;
        }
        if self.lap_mask != 0 && self.lap_mask != 0x7 {
            f = (f & !flags::OBJECT_LAPS_MASK) | ((u32::from(self.lap_mask & 0x7)) << flags::OBJECT_LAPS_SHIFT);
        }
        if self.trigger_channel.is_some() {
            f |= flags::OBJECT_TRIGGERED;
        }
        f
    }
}

/// Whether a [`CourseVolumeDef`] goes into `effect_volumes` (`0x94`) or `trigger_volumes` (`0x9C`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VolumeKind {
    #[default]
    Effect,
    Trigger,
}

/// One placeable 3D volume (`CourseVolume`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CourseVolumeDef {
    pub name: String,
    #[serde(default)]
    pub kind: VolumeKind,
    pub position: [f32; 3],
    #[serde(default)]
    pub angles_deg: [f32; 3],
    pub size: [f32; 3],
    /// `VOLUME_DARK`: darkens machines inside tunnels.
    #[serde(default)]
    pub dark: bool,
    /// `VOLUME_AREA_FOG`: transitions to secondary area fog.
    #[serde(default)]
    pub area_fog: bool,
    /// `VOLUME_NO_MOTES`: suppresses rain/dust/snow inside the box.
    #[serde(default)]
    pub no_motes: bool,
    /// `VOLUME_ANIMATIONS` (high 16 bits): animation trigger channels 0..15.
    #[serde(default)]
    pub trigger_channels: u16,
}

impl CourseVolumeDef {
    pub fn to_record(&self) -> VolumeRecord {
        let mut f = 0u32;
        if self.no_motes {
            f |= flags::VOLUME_NO_MOTES;
        }
        if self.dark {
            f |= flags::VOLUME_DARK;
        }
        if self.area_fog {
            f |= flags::VOLUME_AREA_FOG;
        }
        f |= u32::from(self.trigger_channels) << 16;
        VolumeRecord {
            pos: self.position,
            angles: [
                deg_to_s16(self.angles_deg[0]),
                deg_to_s16(self.angles_deg[1]),
                deg_to_s16(self.angles_deg[2]),
            ],
            size: self.size,
            flags: f,
        }
    }
}

/// Kind of `CourseSpawn` (`0xA4/0xA8`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SpawnKind {
    #[default]
    Smoke,
    ETank,
    PhysicsFlag,
}

impl SpawnKind {
    pub const fn label(self) -> &'static str {
        match self {
            SpawnKind::Smoke => "Smoke Emitter",
            SpawnKind::ETank => "Story E-Tank",
            SpawnKind::PhysicsFlag => "Physics Flag",
        }
    }

    pub const fn to_flag(self) -> u32 {
        match self {
            SpawnKind::Smoke => flags::SPAWN_SMOKE,
            SpawnKind::ETank => flags::SPAWN_ETANK,
            SpawnKind::PhysicsFlag => flags::SPAWN_FLAG0,
        }
    }
}

/// One placed `CourseSpawn` record.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CourseSpawnDef {
    pub name: String,
    #[serde(default)]
    pub kind: SpawnKind,
    pub position: [f32; 3],
    #[serde(default)]
    pub angles_deg: [f32; 3],
    #[serde(default = "default_vec3_one")]
    pub scale: [f32; 3],
}

fn default_vec3_one() -> [f32; 3] {
    [1.0, 1.0, 1.0]
}

impl CourseSpawnDef {
    pub fn to_record(&self) -> SpawnRecord {
        SpawnRecord {
            pos: self.position,
            angles: [
                deg_to_s16(self.angles_deg[0]),
                deg_to_s16(self.angles_deg[1]),
                deg_to_s16(self.angles_deg[2]),
            ],
            scale: self.scale,
            flags: self.kind.to_flag(),
        }
    }
}

/// One placed `CourseGate` (`0xAC/0xB0`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CourseGateDef {
    pub name: String,
    pub position: [f32; 3],
    #[serde(default)]
    pub angles_deg: [f32; 3],
    pub width: f32,
    pub height: f32,
    #[serde(default)]
    pub round: u32,
}

impl CourseGateDef {
    pub fn to_record(&self) -> GateRecord {
        GateRecord {
            pos: self.position,
            angles: [
                deg_to_s16(self.angles_deg[0]),
                deg_to_s16(self.angles_deg[1]),
                deg_to_s16(self.angles_deg[2]),
            ],
            width: self.width,
            height: self.height,
            round: self.round,
        }
    }
}

/// Moving collision cell preset (`CourseCell` index > 0 with `BackgroundCurve *anim`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MovingCellDef {
    pub name: String,
    pub position: [f32; 3],
    /// Oscillation vector `[x, y, z]` in world units.
    pub amplitude: [f32; 3],
    /// Loop period in 60 Hz frames.
    pub period_frames: f32,
    /// Continuous rotation `[rx, ry, rz]` deg/sec.
    #[serde(default)]
    pub rot_deg_per_sec: [f32; 3],
    #[serde(default)]
    pub no_repeat: bool,
    /// Across x, y and z while it is not turned.
    #[serde(default = "platform_size")]
    pub size: [f32; 3],
}

/// Of a platform that says nothing.
pub fn platform_size() -> [f32; 3] {
    [80.0, 16.0, 52.0]
}

/// Custom per-side wall height / no-collision road section (`ROAD_LEFT/RIGHT_WALL_FRAME`, `ROAD_NO_COLLISION`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WallFrameDef {
    pub name: String,
    /// Start fraction along lap `[0.0..1.0]`.
    pub start_frac: f32,
    /// End fraction along lap `[0.0..1.0]`.
    pub end_frac: f32,
    pub left_height: Option<f32>,
    pub right_height: Option<f32>,
    #[serde(default)]
    pub no_collision: bool,
}

/// Dynamic spotlight (`SpotLight` from `spot_light.h`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SpotlightColorMode {
    #[default]
    White,
    Red,
    Blue,
    ColorCycle,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SpotlightDef {
    pub name: String,
    #[serde(default)]
    pub color_mode: SpotlightColorMode,
    pub position: [f32; 3],
    #[serde(default)]
    pub attach_to_object: Option<String>,
    #[serde(default = "default_spot_radius")]
    pub radius: f32,
    #[serde(default = "default_one")]
    pub intensity: f32,
}

fn default_spot_radius() -> f32 {
    120.0
}

/// Occlusion-tested sun flare (`CourseFlare` from `spot_light.h`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SunFlareDef {
    pub name: String,
    pub position: [f32; 3],
    pub color: [u8; 3],
    #[serde(default = "default_one")]
    pub intensity: f32,
}

/// One keyframe in the 6-channel animated fog curve (`CourseFile.fog_curves`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FogKeyframe {
    pub frame: f32,
    pub start: f32,
    pub end: f32,
    pub color: [u8; 3],
}

/// Animated 6-channel fog curve track.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FogCurveTrack {
    #[serde(default)]
    pub enabled: bool,
    /// GX fog type: 2 = Linear, 4 = Exp, 5 = Exp2.
    #[serde(default = "default_fog_type")]
    pub fog_type: u8,
    #[serde(default)]
    pub keyframes: Vec<FogKeyframe>,
}

fn default_fog_type() -> u8 {
    4
}

impl Default for FogCurveTrack {
    fn default() -> Self {
        Self { enabled: false, fog_type: default_fog_type(), keyframes: Vec::new() }
    }
}

impl FogCurveTrack {
    /// The fog at `frame`, straight from key to key and round again after
    /// the last one; `None` when the fog does not change over time.
    pub fn sample(&self, frame: f32) -> Option<FogKeyframe> {
        if !self.enabled {
            return None;
        }
        let mut keys: Vec<&FogKeyframe> = self.keyframes.iter().collect();
        keys.sort_by(|a, b| a.frame.total_cmp(&b.frame));
        let (first, last) = (*keys.first()?, *keys.last()?);
        let length = last.frame - first.frame;
        let at = if length > 0.0 { first.frame + (frame - first.frame).rem_euclid(length) } else { first.frame };
        let Some([a, b]) = keys.windows(2).map(|w| [w[0], w[1]]).find(|[a, b]| (a.frame..=b.frame).contains(&at)) else {
            return Some(first.clone());
        };
        let t = ((at - a.frame) / (b.frame - a.frame).max(1e-4)).clamp(0.0, 1.0);
        let mix = |a: f32, b: f32| a + (b - a) * t;
        Some(FogKeyframe {
            frame: at,
            start: mix(a.start, b.start),
            end: mix(a.end, b.end),
            color: std::array::from_fn(|k| mix(f32::from(a.color[k]), f32::from(b.color[k])).round() as u8),
        })
    }

    pub fn is_default(&self) -> bool {
        !self.enabled && self.keyframes.is_empty()
    }
}

/// Atmospheric rain & mote presets (`rain.h` & `motes.h`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MotePreset {
    #[default]
    None,
    Dust,
    Snow,
    Sparks,
    Embers,
    Starlight,
}

impl MotePreset {
    pub const ALL: [MotePreset; 6] = [
        MotePreset::None,
        MotePreset::Dust,
        MotePreset::Snow,
        MotePreset::Sparks,
        MotePreset::Embers,
        MotePreset::Starlight,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            MotePreset::None => "None",
            MotePreset::Dust => "Desert Dust",
            MotePreset::Snow => "Snowfall",
            MotePreset::Sparks => "Electric Sparks",
            MotePreset::Embers => "Volcanic Embers",
            MotePreset::Starlight => "Space Starlight",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WeatherConfig {
    #[serde(default)]
    pub rain_enabled: bool,
    #[serde(default = "default_rain_density")]
    pub rain_density: u16,
    #[serde(default = "default_rain_speed")]
    pub rain_speed: f32,
    #[serde(default = "default_rain_start")]
    pub rain_start_color: [u8; 4],
    #[serde(default = "default_rain_end")]
    pub rain_end_color: [u8; 4],
    #[serde(default)]
    pub mote_preset: MotePreset,
    #[serde(default = "default_mote_color")]
    pub mote_color: [u8; 3],
}

fn default_rain_density() -> u16 {
    256
}
fn default_rain_speed() -> f32 {
    1.0
}
fn default_rain_start() -> [u8; 4] {
    [180, 210, 255, 190]
}
fn default_rain_end() -> [u8; 4] {
    [120, 160, 220, 40]
}
fn default_mote_color() -> [u8; 3] {
    [255, 245, 220]
}

impl Default for WeatherConfig {
    fn default() -> Self {
        Self {
            rain_enabled: false,
            rain_density: default_rain_density(),
            rain_speed: default_rain_speed(),
            rain_start_color: default_rain_start(),
            rain_end_color: default_rain_end(),
            mote_preset: MotePreset::None,
            mote_color: default_mote_color(),
        }
    }
}

impl WeatherConfig {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// Separate Course vs. Machine directional & ambient lights (`light.h`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CourseLightingConfig {
    #[serde(default)]
    pub custom_enabled: bool,
    #[serde(default = "default_light_dir")]
    pub course_light_dir: [f32; 3],
    #[serde(default = "default_white")]
    pub course_light_color: [u8; 3],
    #[serde(default = "default_ambient")]
    pub course_ambient: [u8; 3],
    #[serde(default = "default_light_dir")]
    pub car_light_dir: [f32; 3],
    #[serde(default = "default_white")]
    pub car_light_color: [u8; 3],
    #[serde(default = "default_car_ambient")]
    pub car_ambient: [u8; 3],
}

fn default_light_dir() -> [f32; 3] {
    [-0.4, -0.8, -0.4]
}
fn default_white() -> [u8; 3] {
    [255, 252, 245]
}
fn default_ambient() -> [u8; 3] {
    [96, 104, 120]
}
fn default_car_ambient() -> [u8; 3] {
    [118, 124, 138]
}

impl Default for CourseLightingConfig {
    fn default() -> Self {
        Self {
            custom_enabled: false,
            course_light_dir: default_light_dir(),
            course_light_color: default_white(),
            course_ambient: default_ambient(),
            car_light_dir: default_light_dir(),
            car_light_color: default_white(),
            car_ambient: default_car_ambient(),
        }
    }
}

impl CourseLightingConfig {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// Global course rules (`CourseFile.is_open`, `min_y`, `start`/`end` anim range).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CourseRulesConfig {
    /// `CourseFile.is_open`: point-to-point course that does not loop back to start.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub point_to_point_open: bool,
    /// Automatically derive `CourseFile.min_y` from the lowest track node.
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub auto_min_y: bool,
    /// Manual `CourseFile.min_y` override (machines die at `min_y - 900`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_y_override: Option<f32>,
    /// Default course animation start frame (`CourseFile.start`).
    #[serde(default, skip_serializing_if = "is_zero_f32")]
    pub anim_start_frame: f32,
    /// Default course animation end frame (`CourseFile.end`).
    #[serde(default, skip_serializing_if = "is_zero_f32")]
    pub anim_end_frame: f32,
}

impl Default for CourseRulesConfig {
    fn default() -> Self {
        Self {
            point_to_point_open: false,
            auto_min_y: true,
            min_y_override: None,
            anim_start_frame: 0.0,
            anim_end_frame: 0.0,
        }
    }
}

impl CourseRulesConfig {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// Top-level Stage Studio configuration stored on [`crate::layout::Layout`].
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct StageStudio {
    #[serde(default, skip_serializing_if = "CourseRulesConfig::is_default")]
    pub rules: CourseRulesConfig,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub volumes: Vec<CourseVolumeDef>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub spawns: Vec<CourseSpawnDef>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub gates: Vec<CourseGateDef>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub moving_cells: Vec<MovingCellDef>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub wall_frames: Vec<WallFrameDef>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub spotlights: Vec<SpotlightDef>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sun_flares: Vec<SunFlareDef>,
    #[serde(default, skip_serializing_if = "FogCurveTrack::is_default")]
    pub fog_curves: FogCurveTrack,
    #[serde(default, skip_serializing_if = "WeatherConfig::is_default")]
    pub weather: WeatherConfig,
    #[serde(default, skip_serializing_if = "CourseLightingConfig::is_default")]
    pub lighting: CourseLightingConfig,
}

impl StageStudio {
    pub fn is_default(&self) -> bool {
        self.rules.is_default()
            && self.volumes.is_empty()
            && self.spawns.is_empty()
            && self.gates.is_empty()
            && self.moving_cells.is_empty()
            && self.wall_frames.is_empty()
            && self.spotlights.is_empty()
            && self.sun_flares.is_empty()
            && self.fog_curves.is_default()
            && self.weather.is_default()
            && self.lighting.is_default()
    }

    pub fn effect_volume_records(&self) -> Vec<VolumeRecord> {
        self.volumes
            .iter()
            .filter(|v| v.kind == VolumeKind::Effect)
            .map(CourseVolumeDef::to_record)
            .collect()
    }

    pub fn trigger_volume_records(&self) -> Vec<VolumeRecord> {
        self.volumes
            .iter()
            .filter(|v| v.kind == VolumeKind::Trigger)
            .map(CourseVolumeDef::to_record)
            .collect()
    }

    pub fn spawn_records(&self) -> Vec<SpawnRecord> {
        self.spawns.iter().map(CourseSpawnDef::to_record).collect()
    }

    pub fn gate_records(&self) -> Vec<GateRecord> {
        self.gates.iter().map(CourseGateDef::to_record).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fog_goes_from_key_to_key_and_round_again() {
        let key = |frame, end| FogKeyframe { frame, start: 0.0, end, color: [0, 0, 200] };
        let mut fog = FogCurveTrack { keyframes: vec![key(120.0, 400.0), key(0.0, 200.0)], ..Default::default() };
        assert_eq!(fog.fog_type, 4, "a new curve is drawn");
        assert_eq!(fog.sample(30.0), None, "off");
        fog.enabled = true;
        assert_eq!(fog.sample(60.0).unwrap().end, 300.0);
        assert_eq!(fog.sample(120.0 + 60.0).unwrap().end, 300.0);
        for wild in [f32::NAN, f32::INFINITY, -1e30] {
            assert!(fog.sample(wild).is_some());
        }
        fog.keyframes.truncate(1);
        assert_eq!(fog.sample(60.0).unwrap().end, 400.0);
        fog.keyframes.clear();
        assert_eq!(fog.sample(0.0), None);
    }
}
