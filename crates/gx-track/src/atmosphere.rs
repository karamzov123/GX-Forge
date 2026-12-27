//! Track venue atmosphere: retail skybox/background archive selection,
//! distance fog parameters, ambient lighting, and custom skybox/backdrop
//! overrides.
//!
//! Retail venue-to-archive and course-to-venue mappings come from the CC0
//! `fzgx` decompilation (`src/rel/main_rel/background.c`:
//! `background_index_by_course`, `background_file_names`, and
//! `screen_effect_b.c`: `stage_fog_presets`).

use serde::{Deserialize, Serialize};

/// A retail F-Zero GX venue atmosphere (skybox, backdrop, fog, and lighting).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Venue {
    /// Inherit the target course slot's own retail venue & atmosphere.
    #[default]
    SlotDefault,
    MuteCity,
    BigBlue,
    SandOcean,
    Lightning,
    Aeropolis,
    FireField,
    PortTown,
    GreenPlant,
    CasinoPalace,
    PhantomRoad,
    Space,
}

/// Visual and rendering preset for a [`Venue`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VenuePreset {
    pub venue: Venue,
    pub label: &'static str,
    /// Retail `bg/<stem>.gma.lz` & `bg/<stem>.tpl.lz` archive stem.
    pub bg_archive: &'static str,
    /// Representative retail course slot for this venue.
    pub representative_slot: u8,
    /// Whether retail roads in this venue are drawn unlit (night / indoor).
    pub unlit_roads: bool,
    /// Sky dome zenith RGB (0..=255) for the editor 3D viewport.
    pub sky_zenith: [u8; 3],
    /// Sky dome horizon RGB (0..=255).
    pub sky_horizon: [u8; 3],
    /// Sky dome below-horizon ground/abyss RGB (0..=255).
    pub sky_ground: [u8; 3],
    /// Default distance fog color RGB.
    pub fog_color: [u8; 3],
    /// Default fog start distance (world units).
    pub fog_start: f32,
    /// Default fog end distance (world units).
    pub fog_end: f32,
    /// GX fog curve type (`2` = linear, `4` = exp, `5` = exp2).
    pub fog_type: u8,
    /// Ambient light tint RGB (255,255,255 = neutral).
    pub ambient_tint: [u8; 3],
}

/// All selectable retail venues (excluding `SlotDefault`).
pub const VENUES: [Venue; 11] = [
    Venue::MuteCity,
    Venue::BigBlue,
    Venue::SandOcean,
    Venue::Lightning,
    Venue::Aeropolis,
    Venue::FireField,
    Venue::PortTown,
    Venue::GreenPlant,
    Venue::CasinoPalace,
    Venue::PhantomRoad,
    Venue::Space,
];

impl Venue {
    pub const ALL: [Venue; 12] = [
        Venue::SlotDefault,
        Venue::MuteCity,
        Venue::BigBlue,
        Venue::SandOcean,
        Venue::Lightning,
        Venue::Aeropolis,
        Venue::FireField,
        Venue::PortTown,
        Venue::GreenPlant,
        Venue::CasinoPalace,
        Venue::PhantomRoad,
        Venue::Space,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Venue::SlotDefault => "Slot Default",
            Venue::MuteCity => "Mute City",
            Venue::BigBlue => "Big Blue",
            Venue::SandOcean => "Sand Ocean",
            Venue::Lightning => "Lightning",
            Venue::Aeropolis => "Aeropolis",
            Venue::FireField => "Fire Field",
            Venue::PortTown => "Port Town",
            Venue::GreenPlant => "Green Plant",
            Venue::CasinoPalace => "Casino Palace",
            Venue::PhantomRoad => "Phantom Road",
            Venue::Space => "Outer Space",
        }
    }

    /// Preset data for a concrete venue (or `MuteCity` as fallback for `SlotDefault`).
    pub const fn preset(self) -> VenuePreset {
        match self {
            Venue::SlotDefault | Venue::MuteCity => VenuePreset {
                venue: Venue::MuteCity,
                label: "Mute City",
                bg_archive: "bg_mut",
                representative_slot: 1,
                unlit_roads: false,
                sky_zenith: [28, 72, 148],
                sky_horizon: [132, 186, 232],
                sky_ground: [42, 54, 78],
                fog_color: [122, 168, 214],
                fog_start: 1800.0,
                fog_end: 16000.0,
                fog_type: 4,
                ambient_tint: [248, 250, 255],
            },
            Venue::BigBlue => VenuePreset {
                venue: Venue::BigBlue,
                label: "Big Blue",
                bg_archive: "bg_big",
                representative_slot: 14,
                unlit_roads: false,
                sky_zenith: [16, 86, 178],
                sky_horizon: [110, 206, 240],
                sky_ground: [8, 62, 112],
                fog_color: [0, 110, 150],
                fog_start: 1400.0,
                fog_end: 14000.0,
                fog_type: 5,
                ambient_tint: [232, 246, 255],
            },
            Venue::SandOcean => VenuePreset {
                venue: Venue::SandOcean,
                label: "Sand Ocean",
                bg_archive: "bg_san",
                representative_slot: 26,
                unlit_roads: false,
                sky_zenith: [58, 92, 134],
                sky_horizon: [232, 178, 124],
                sky_ground: [138, 98, 64],
                fog_color: [210, 162, 116],
                fog_start: 1500.0,
                fog_end: 14500.0,
                fog_type: 4,
                ambient_tint: [255, 242, 224],
            },
            Venue::Lightning => VenuePreset {
                venue: Venue::Lightning,
                label: "Lightning",
                bg_archive: "bg_lig",
                representative_slot: 8,
                unlit_roads: true,
                sky_zenith: [12, 14, 38],
                sky_horizon: [44, 52, 96],
                sky_ground: [10, 12, 26],
                fog_color: [10, 10, 40],
                fog_start: 1200.0,
                fog_end: 12000.0,
                fog_type: 5,
                ambient_tint: [204, 214, 255],
            },
            Venue::Aeropolis => VenuePreset {
                venue: Venue::Aeropolis,
                label: "Aeropolis",
                bg_archive: "bg_tow",
                representative_slot: 5,
                unlit_roads: false,
                sky_zenith: [26, 46, 98],
                sky_horizon: [128, 158, 212],
                sky_ground: [32, 40, 62],
                fog_color: [110, 138, 188],
                fog_start: 1800.0,
                fog_end: 16000.0,
                fog_type: 4,
                ambient_tint: [236, 242, 255],
            },
            Venue::FireField => VenuePreset {
                venue: Venue::FireField,
                label: "Fire Field",
                bg_archive: "bg_fir",
                representative_slot: 15,
                unlit_roads: true,
                sky_zenith: [46, 14, 14],
                sky_horizon: [198, 78, 28],
                sky_ground: [58, 18, 12],
                fog_color: [118, 44, 20],
                fog_start: 1000.0,
                fog_end: 11000.0,
                fog_type: 4,
                ambient_tint: [255, 218, 196],
            },
            Venue::PortTown => VenuePreset {
                venue: Venue::PortTown,
                label: "Port Town",
                bg_archive: "bg_por",
                representative_slot: 7,
                unlit_roads: false,
                sky_zenith: [42, 62, 86],
                sky_horizon: [188, 152, 124],
                sky_ground: [34, 42, 52],
                fog_color: [96, 108, 122],
                fog_start: 1600.0,
                fog_end: 14000.0,
                fog_type: 4,
                ambient_tint: [244, 238, 232],
            },
            Venue::GreenPlant => VenuePreset {
                venue: Venue::GreenPlant,
                label: "Green Plant",
                bg_archive: "bg_for",
                representative_slot: 10,
                unlit_roads: false,
                sky_zenith: [24, 96, 118],
                sky_horizon: [144, 212, 184],
                sky_ground: [22, 68, 46],
                fog_color: [108, 168, 144],
                fog_start: 1500.0,
                fog_end: 14500.0,
                fog_type: 4,
                ambient_tint: [236, 255, 240],
            },
            Venue::CasinoPalace => VenuePreset {
                venue: Venue::CasinoPalace,
                label: "Casino Palace",
                bg_archive: "bg_cas",
                representative_slot: 16,
                unlit_roads: true,
                sky_zenith: [24, 10, 44],
                sky_horizon: [118, 42, 132],
                sky_ground: [18, 8, 30],
                fog_color: [66, 24, 84],
                fog_start: 1400.0,
                fog_end: 13000.0,
                fog_type: 4,
                ambient_tint: [248, 224, 255],
            },
            Venue::PhantomRoad => VenuePreset {
                venue: Venue::PhantomRoad,
                label: "Phantom Road",
                bg_archive: "bg_rai",
                representative_slot: 28,
                unlit_roads: true,
                sky_zenith: [14, 8, 38],
                sky_horizon: [78, 44, 156],
                sky_ground: [10, 6, 24],
                fog_color: [42, 24, 88],
                fog_start: 1600.0,
                fog_end: 15000.0,
                fog_type: 4,
                ambient_tint: [228, 220, 255],
            },
            Venue::Space => VenuePreset {
                venue: Venue::Space,
                label: "Outer Space",
                bg_archive: "bg_met",
                representative_slot: 32,
                unlit_roads: true,
                sky_zenith: [4, 6, 16],
                sky_horizon: [16, 24, 52],
                sky_ground: [2, 4, 10],
                fog_color: [10, 14, 30],
                fog_start: 3500.0,
                fog_end: 24000.0,
                fog_type: 4,
                ambient_tint: [220, 232, 255],
            },
        }
    }

    /// Resolve `SlotDefault` to the retail venue that `slot` natively uses.
    pub fn resolve_for_slot(self, slot: u8) -> Venue {
        if self != Venue::SlotDefault {
            return self;
        }
        venue_for_slot(slot)
    }
}

/// Retail `background_index_by_course[0..=45]` from `fzgx` `background.c`.
const BG_INDEX_BY_COURSE: [u8; 46] = [
    0x08, 0x01, 0x01, 0x01, 0x01, 0x0F, 0x02, 0x02, 0x06, 0x06, 0x0A, 0x0A, 0x06, 0x02, 0x04, 0x0B,
    0x0D, 0x0B, 0x0B, 0x0E, 0x0E, 0x0F, 0x10, 0x06, 0x10, 0x08, 0x08, 0x04, 0x13, 0x0D, 0x08, 0x0F,
    0x0E, 0x02, 0x06, 0x0A, 0x11, 0x12, 0x09, 0x0D, 0x05, 0x07, 0x03, 0x01, 0x0C, 0x13,
];

/// Retail `background_file_names[0..=20]` from `fzgx` `background.c`.
const BG_FILE_NAMES: [Option<&str>; 21] = [
    None,
    Some("bg_mut"),
    Some("bg_por"),
    Some("bg_por_s"),
    Some("bg_big"),
    Some("bg_big_s"),
    Some("bg_lig"),
    Some("bg_lig"),
    Some("bg_san"),
    Some("bg_san_s"),
    Some("bg_for"),
    Some("bg_fir"),
    Some("bg_fir_s"),
    Some("bg_cas"),
    Some("bg_met"),
    Some("bg_tow"),
    Some("bg_ele"),
    Some("bg_com"),
    Some("bg_com_s"),
    Some("bg_rai"),
    Some("bg_win_gx"),
];

/// The retail `bg/<stem>` archive name that `main.rel` loads for `slot`.
pub fn bg_archive_for_slot(slot: u8) -> Option<&'static str> {
    let idx = *BG_INDEX_BY_COURSE.get(usize::from(slot))? as usize;
    *BG_FILE_NAMES.get(idx)?
}

/// The retail [`Venue`] that `slot` natively belongs to.
pub fn venue_for_slot(slot: u8) -> Venue {
    let idx = BG_INDEX_BY_COURSE.get(usize::from(slot)).copied().unwrap_or(1);
    match idx {
        1 | 17 | 18 | 20 => Venue::MuteCity,
        2 | 3 => Venue::PortTown,
        4 | 5 => Venue::BigBlue,
        6 | 7 => Venue::Lightning,
        8 | 9 => Venue::SandOcean,
        10 => Venue::GreenPlant,
        11 | 12 => Venue::FireField,
        13 => Venue::CasinoPalace,
        14 | 16 => Venue::Space,
        15 => Venue::Aeropolis,
        19 => Venue::PhantomRoad,
        _ => Venue::MuteCity,
    }
}

fn default_true() -> bool {
    true
}

fn default_one() -> f32 {
    1.0
}

fn is_one(v: &f32) -> bool {
    (*v - 1.0).abs() < 1e-6
}

/// Per-track venue atmosphere, fog, ambient lighting, and custom skybox/backdrop settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VenueAtmosphere {
    /// Selected retail venue skybox/background (or `SlotDefault` to inherit the course slot).
    #[serde(default)]
    pub venue: Venue,
    /// Enable distance fog in the editor viewport and built COLI.
    #[serde(default = "default_true")]
    pub fog_enabled: bool,
    /// Optional fog color RGB override (`None` = use venue preset).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fog_color: Option<[u8; 3]>,
    /// Optional fog start distance override (world units).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fog_start: Option<f32>,
    /// Optional fog end distance override (world units).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fog_end: Option<f32>,
    /// Optional GX fog curve type override (`2` = linear, `4` = exp, `5` = exp2).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fog_type: Option<u8>,
    /// Optional ambient lighting tint RGB override.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ambient_tint: Option<[u8; 3]>,
    /// Optional custom panoramic PNG skybox (path relative to track folder).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_skybox: Option<String>,
    /// Optional custom distant skyline `.glb` backdrop (path relative to track folder).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_backdrop: Option<String>,
    /// Uniform scale applied to `custom_backdrop`.
    #[serde(default = "default_one", skip_serializing_if = "is_one")]
    pub backdrop_scale: f32,
}

impl Default for VenueAtmosphere {
    fn default() -> Self {
        Self {
            venue: Venue::SlotDefault,
            fog_enabled: true,
            fog_color: None,
            fog_start: None,
            fog_end: None,
            fog_type: None,
            ambient_tint: None,
            custom_skybox: None,
            custom_backdrop: None,
            backdrop_scale: 1.0,
        }
    }
}

/// Resolved atmosphere values ready for rendering or exporting.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ResolvedAtmosphere {
    pub venue: Venue,
    pub bg_archive: &'static str,
    pub unlit_roads: bool,
    pub sky_zenith: [u8; 3],
    pub sky_horizon: [u8; 3],
    pub sky_ground: [u8; 3],
    pub fog_enabled: bool,
    pub fog_color: [u8; 3],
    pub fog_start: f32,
    pub fog_end: f32,
    pub fog_type: u8,
    pub ambient_tint: [u8; 3],
}

impl VenueAtmosphere {
    pub fn is_default(&self) -> bool {
        self == &Self::default()
    }

    /// Resolve all effective parameters for `slot`.
    pub fn resolve(&self, slot: u8) -> ResolvedAtmosphere {
        let venue = self.venue.resolve_for_slot(slot);
        let preset = venue.preset();
        let fog_start = self.fog_start.unwrap_or(preset.fog_start).max(0.0);
        let fog_end = self.fog_end.unwrap_or(preset.fog_end).max(fog_start + 10.0);
        ResolvedAtmosphere {
            venue,
            bg_archive: preset.bg_archive,
            unlit_roads: preset.unlit_roads,
            sky_zenith: preset.sky_zenith,
            sky_horizon: preset.sky_horizon,
            sky_ground: preset.sky_ground,
            fog_enabled: self.fog_enabled,
            fog_color: self.fog_color.unwrap_or(preset.fog_color),
            fog_start,
            fog_end,
            fog_type: self.fog_type.unwrap_or(preset.fog_type),
            ambient_tint: self.ambient_tint.unwrap_or(preset.ambient_tint),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retail_slots_map_to_expected_bg_archives_and_venues() {
        assert_eq!(bg_archive_for_slot(1), Some("bg_mut"));
        assert_eq!(bg_archive_for_slot(8), Some("bg_lig"));
        assert_eq!(bg_archive_for_slot(14), Some("bg_big"));
        assert_eq!(bg_archive_for_slot(15), Some("bg_fir"));
        assert_eq!(bg_archive_for_slot(16), Some("bg_cas"));
        assert_eq!(bg_archive_for_slot(26), Some("bg_san"));
        assert_eq!(bg_archive_for_slot(28), Some("bg_rai"));
        assert_eq!(venue_for_slot(14), Venue::BigBlue);
        assert_eq!(venue_for_slot(8), Venue::Lightning);
        assert_eq!(venue_for_slot(16), Venue::CasinoPalace);
    }

    #[test]
    fn atmosphere_resolves_overrides_and_round_trips_json() {
        let atmo = VenueAtmosphere {
            venue: Venue::FireField,
            fog_color: Some([200, 80, 30]),
            fog_start: Some(500.0),
            fog_end: Some(6000.0),
            ..Default::default()
        };
        let resolved = atmo.resolve(1);
        assert_eq!(resolved.venue, Venue::FireField);
        assert_eq!(resolved.bg_archive, "bg_fir");
        assert_eq!(resolved.fog_color, [200, 80, 30]);
        assert_eq!(resolved.fog_start, 500.0);
        assert_eq!(resolved.fog_end, 6000.0);

        let json = serde_json::to_string(&atmo).unwrap();
        let back: VenueAtmosphere = serde_json::from_str(&json).unwrap();
        assert_eq!(back, atmo);
    }
}
