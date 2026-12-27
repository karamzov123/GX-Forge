//! Decomp-verified `BackgroundNameRule` model-name hook registry.
//!
//! Extracted from `fzgx/src/rel/main_rel/bg_common.c` and
//! `fzgx/src/rel/main_rel/background.c`. In F-Zero GX, the stage loader
//! attaches special animations, lightmaps, flares, and effects purely by
//! matching model names against prefix/exact/suffix rules.

use crate::atmosphere::Venue;

/// How the engine matches a model name against a [`NameRule`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameMatchKind {
    BeginsWith,
    Exact,
    EndsWith,
}

/// High-level hook category for compact UI badges.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HookCategory {
    Animated,
    Gate,
    Repair,
    PatrolLamp,
    Lightmap,
    SunFlare,
    WaterOrSky,
    HazardOrProp,
}

impl HookCategory {
    pub const fn badge(self) -> &'static str {
        match self {
            HookCategory::Animated => "Anim",
            HookCategory::Gate => "Gate",
            HookCategory::Repair => "Repair",
            HookCategory::PatrolLamp => "Lamp",
            HookCategory::Lightmap => "Lightmap",
            HookCategory::SunFlare => "Flare",
            HookCategory::WaterOrSky => "Env",
            HookCategory::HazardOrProp => "Special",
        }
    }
}

/// One decomp `BackgroundNameRule` entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NameRule {
    pub kind: NameMatchKind,
    pub pattern: &'static str,
    pub category: HookCategory,
    /// `None` = universal (`bg_common.c`), `Some(venue)` = venue-specific (`background.c`).
    pub venue: Option<Venue>,
    pub detail: &'static str,
}

/// Result of inspecting a model name against [`NAME_RULES`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NameRuleMatch {
    pub rule: &'static NameRule,
    /// True when the rule is venue-specific and does not match the active venue.
    pub venue_mismatch: bool,
}

pub const NAME_RULES: &[NameRule] = &[
    // Universal rules from `bg_common.c`
    NameRule { kind: NameMatchKind::EndsWith, pattern: "_NOISE", category: HookCategory::Animated, venue: None, detail: "Animated noise/distortion surface (bg_common)" },
    NameRule { kind: NameMatchKind::BeginsWith, pattern: "GATEWAKU01", category: HookCategory::Gate, venue: None, detail: "Start/checkpoint gate frame (bg_common)" },
    NameRule { kind: NameMatchKind::BeginsWith, pattern: "GATEWAKU02", category: HookCategory::Gate, venue: None, detail: "Secondary gate frame (bg_common)" },
    NameRule { kind: NameMatchKind::BeginsWith, pattern: "GATEPANEL01", category: HookCategory::Gate, venue: None, detail: "Animated gate panel (bg_common)" },
    NameRule { kind: NameMatchKind::BeginsWith, pattern: "GATEPANEL02", category: HookCategory::Gate, venue: None, detail: "Secondary gate panel (bg_common)" },
    NameRule { kind: NameMatchKind::BeginsWith, pattern: "FLAG", category: HookCategory::Animated, venue: None, detail: "Animated waving flag (bg_common)" },
    NameRule { kind: NameMatchKind::BeginsWith, pattern: "REPAIRPOINT", category: HookCategory::Repair, venue: None, detail: "Pit / repair zone emitter (bg_common)" },
    // Patrol lamps (shared across Lightning, Green Plant, Sand Ocean, Outer Space)
    NameRule { kind: NameMatchKind::BeginsWith, pattern: "PATLAMP_A", category: HookCategory::PatrolLamp, venue: None, detail: "Rotating patrol warning lamp A" },
    NameRule { kind: NameMatchKind::BeginsWith, pattern: "PATLAMP_B", category: HookCategory::PatrolLamp, venue: None, detail: "Rotating patrol warning lamp B" },
    NameRule { kind: NameMatchKind::BeginsWith, pattern: "PATLAMP_C", category: HookCategory::PatrolLamp, venue: None, detail: "Rotating patrol warning lamp C" },
    NameRule { kind: NameMatchKind::BeginsWith, pattern: "PATLAMP_D", category: HookCategory::PatrolLamp, venue: None, detail: "Rotating patrol warning lamp D" },
    // Big Blue (`background.c`)
    NameRule { kind: NameMatchKind::Exact, pattern: "OCE_LIGHTMAP_A", category: HookCategory::Lightmap, venue: Some(Venue::BigBlue), detail: "Big Blue ocean caustic lightmap" },
    NameRule { kind: NameMatchKind::Exact, pattern: "OCE_WAVE_PAT_B", category: HookCategory::WaterOrSky, venue: Some(Venue::BigBlue), detail: "Big Blue animated ocean wave pattern" },
    NameRule { kind: NameMatchKind::BeginsWith, pattern: "OCE_NAMI_", category: HookCategory::WaterOrSky, venue: Some(Venue::BigBlue), detail: "Big Blue animated ocean swell" },
    NameRule { kind: NameMatchKind::BeginsWith, pattern: "OCN_POOL", category: HookCategory::WaterOrSky, venue: Some(Venue::BigBlue), detail: "Big Blue water pool surface" },
    NameRule { kind: NameMatchKind::BeginsWith, pattern: "OCE_CASCADE_", category: HookCategory::WaterOrSky, venue: Some(Venue::BigBlue), detail: "Big Blue waterfall cascade UV scroll" },
    NameRule { kind: NameMatchKind::BeginsWith, pattern: "OCE_C27_CASCADE", category: HookCategory::WaterOrSky, venue: Some(Venue::BigBlue), detail: "Big Blue Drift Highway cascade" },
    NameRule { kind: NameMatchKind::BeginsWith, pattern: "BIGBLUE_RENZ_FREA01", category: HookCategory::SunFlare, venue: Some(Venue::BigBlue), detail: "Big Blue sun lens flare hook" },
    NameRule { kind: NameMatchKind::BeginsWith, pattern: "BIGBLUE_SUN01", category: HookCategory::SunFlare, venue: Some(Venue::BigBlue), detail: "Big Blue sun disc occlusion target" },
    NameRule { kind: NameMatchKind::EndsWith, pattern: "_ltmp", category: HookCategory::Lightmap, venue: Some(Venue::BigBlue), detail: "Projected lightmap overlay" },
    NameRule { kind: NameMatchKind::EndsWith, pattern: "_ltmp2", category: HookCategory::Lightmap, venue: Some(Venue::BigBlue), detail: "Secondary projected lightmap overlay" },
    // Lightning (`background.c`)
    NameRule { kind: NameMatchKind::BeginsWith, pattern: "BNS_SKY_KUMO_", category: HookCategory::WaterOrSky, venue: Some(Venue::Lightning), detail: "Lightning scrolling storm cloud layer" },
    NameRule { kind: NameMatchKind::BeginsWith, pattern: "LIG_GROUND_A", category: HookCategory::WaterOrSky, venue: Some(Venue::Lightning), detail: "Lightning ground haze layer" },
    NameRule { kind: NameMatchKind::BeginsWith, pattern: "C08_RAINROAD", category: HookCategory::WaterOrSky, venue: Some(Venue::Lightning), detail: "Lightning wet rain-road sheen" },
    NameRule { kind: NameMatchKind::BeginsWith, pattern: "C09_RAINROAD", category: HookCategory::WaterOrSky, venue: Some(Venue::Lightning), detail: "Lightning wet rain-road sheen" },
    NameRule { kind: NameMatchKind::BeginsWith, pattern: "C23_RAINROAD", category: HookCategory::WaterOrSky, venue: Some(Venue::Lightning), detail: "Lightning wet rain-road sheen" },
    NameRule { kind: NameMatchKind::BeginsWith, pattern: "C34_RAINROAD", category: HookCategory::WaterOrSky, venue: Some(Venue::Lightning), detail: "Lightning wet rain-road sheen" },
    // Green Plant (`background.c`)
    NameRule { kind: NameMatchKind::Exact, pattern: "FOR_EFF_HA01", category: HookCategory::Animated, venue: Some(Venue::GreenPlant), detail: "Green Plant drifting foliage effect" },
    NameRule { kind: NameMatchKind::BeginsWith, pattern: "FOR_RENZ_FREA", category: HookCategory::SunFlare, venue: Some(Venue::GreenPlant), detail: "Green Plant sun lens flare" },
    NameRule { kind: NameMatchKind::BeginsWith, pattern: "FOR_EFF_GRNLIG", category: HookCategory::Animated, venue: Some(Venue::GreenPlant), detail: "Green Plant volumetric light shafts" },
    NameRule { kind: NameMatchKind::BeginsWith, pattern: "FOR_SUN", category: HookCategory::SunFlare, venue: Some(Venue::GreenPlant), detail: "Green Plant sun occlusion target" },
    // Sand Ocean (`background.c`)
    NameRule { kind: NameMatchKind::Exact, pattern: "SAN_WAVE_PAT_M", category: HookCategory::WaterOrSky, venue: Some(Venue::SandOcean), detail: "Sand Ocean drifting sand wave (medium)" },
    NameRule { kind: NameMatchKind::Exact, pattern: "SAN_WAVE_PAT_S", category: HookCategory::WaterOrSky, venue: Some(Venue::SandOcean), detail: "Sand Ocean drifting sand wave (small)" },
    NameRule { kind: NameMatchKind::Exact, pattern: "GOROFRAG_vtx", category: HookCategory::Animated, venue: Some(Venue::SandOcean), detail: "Sand Ocean vertex-animated banner" },
    NameRule { kind: NameMatchKind::Exact, pattern: "GOROFRAG2_vtx", category: HookCategory::Animated, venue: Some(Venue::SandOcean), detail: "Sand Ocean vertex-animated banner 2" },
    NameRule { kind: NameMatchKind::BeginsWith, pattern: "S_SHIP", category: HookCategory::Animated, venue: Some(Venue::SandOcean), detail: "Sand Ocean flying ship animation" },
    // Casino Palace (`background.c`)
    NameRule { kind: NameMatchKind::BeginsWith, pattern: "DICE", category: HookCategory::HazardOrProp, venue: Some(Venue::CasinoPalace), detail: "Casino Palace spinning dice prop" },
    NameRule { kind: NameMatchKind::BeginsWith, pattern: "COIN", category: HookCategory::HazardOrProp, venue: Some(Venue::CasinoPalace), detail: "Casino Palace spinning coin prop" },
    // Outer Space / Meteor Stream (`background.c`)
    NameRule { kind: NameMatchKind::Exact, pattern: "MET_COMET02", category: HookCategory::Animated, venue: Some(Venue::Space), detail: "Outer Space animated comet" },
    NameRule { kind: NameMatchKind::Exact, pattern: "EFF_ROCKFIRE_A_R2S1", category: HookCategory::Animated, venue: Some(Venue::Space), detail: "Outer Space burning meteor trail A" },
    NameRule { kind: NameMatchKind::Exact, pattern: "EFF_ROCKFIRE_B_R2S1", category: HookCategory::Animated, venue: Some(Venue::Space), detail: "Outer Space burning meteor trail B" },
    NameRule { kind: NameMatchKind::BeginsWith, pattern: "MET_BIGSTAR01", category: HookCategory::SunFlare, venue: Some(Venue::Space), detail: "Outer Space star glow hook" },
];

/// Match `model_name` against decomp `BackgroundNameRule` entries.
pub fn inspect_model_name(model_name: &str, active_venue: Venue) -> Option<NameRuleMatch> {
    let stripped = model_name.strip_prefix("MV_").unwrap_or(model_name);
    for rule in NAME_RULES {
        let hit = match rule.kind {
            NameMatchKind::BeginsWith => stripped.starts_with(rule.pattern),
            NameMatchKind::Exact => stripped == rule.pattern,
            NameMatchKind::EndsWith => stripped.ends_with(rule.pattern),
        };
        if hit {
            let venue_mismatch = matches!(rule.venue, Some(v) if active_venue != Venue::SlotDefault && v != active_venue);
            return Some(NameRuleMatch { rule, venue_mismatch });
        }
    }
    None
}
