//! How a track stands against the game's own courses, all of which a GameCube
//! runs: its files' size on the disc and in memory, its road and its objects.
//! Indicators are advisory: a track that
//! exceeds retail GameCube limits is flagged clearly, but building is still
//! permitted.

use crate::BuildReport;
use gx_track::{
    budget::RETAIL_LIMITS,
    layout::Layout,
};

/// How a single metric compares to retail GameCube limits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CapabilityLevel {
    /// Comfortable on real GameCube hardware (<= 80% of retail limit).
    Ok,
    /// Tight: near the heaviest retail F-Zero GX courses (80%..=100%).
    Tight,
    /// Exceeds retail GameCube limits (> 100%); may lag or crash on console,
    /// but building is still allowed.
    OverLimit,
}

/// The most checkpoint nodes a course of the game has (course 34).
const RETAIL_NODES: usize = 620;
/// The most objects a course of the game has (course 5).
const RETAIL_OBJECTS: usize = 1_877;
/// The most bytes a course's three files take on the disc (course 44).
const RETAIL_COMPRESSED_MAX: usize = 3_730_954;

/// The road and the objects on it, against the slot's nodes and the busiest
/// courses of the game.
fn load(nodes: usize, slot_cap: Option<usize>, objects: usize, more: &str) -> CapabilityGauge {
    let most = slot_cap.unwrap_or(RETAIL_NODES);
    let ratio = (nodes as f32 / most.max(1) as f32).max(objects as f32 / RETAIL_OBJECTS as f32);
    CapabilityGauge {
        ratio,
        level: CapabilityLevel::from_ratio(ratio),
        summary: format!("{nodes} / {most} nodes · {objects} objects"),
        detail: format!("{} The game's own courses have up to {RETAIL_NODES} nodes and {RETAIL_OBJECTS} objects.{more}", slot_cap.map_or("This slot takes a road of any length.".into(), |cap| format!("This slot takes a road of {cap} nodes."))),
    }
}

impl CapabilityLevel {
    pub fn from_ratio(ratio: f32) -> Self {
        if ratio > 1.0 {
            Self::OverLimit
        } else if ratio >= 0.80 {
            Self::Tight
        } else {
            Self::Ok
        }
    }
}

/// One hardware resource gauge (Space, RAM, or CPU).
#[derive(Debug, Clone, PartialEq)]
pub struct CapabilityGauge {
    /// Current usage as a fraction of the GameCube retail limit (1.0 = 100%).
    pub ratio: f32,
    pub level: CapabilityLevel,
    /// Short headline shown next to the progress bar (e.g. "2.4 / 5.4 MB").
    pub summary: String,
    /// Detailed breakdown shown as subtext or tooltip.
    pub detail: String,
}

/// GameCube hardware capability snapshot for a track.
#[derive(Debug, Clone, PartialEq)]
pub struct GcCapabilities {
    /// Disc / slot space (compressed stage files vs retail max & ISO relocation space).
    pub space: CapabilityGauge,
    /// RAM: MEM1 / ARAM stage heap (decompressed COLI + GMA + TPL vs retail max 5.37 MB / 8.1 MB ARAM cache).
    pub ram: CapabilityGauge,
    /// What the game has to work through: the road's nodes and the objects.
    pub cpu: CapabilityGauge,
    /// True when numbers come from an actual build rather than a fast layout estimate.
    pub measured: bool,
}

impl GcCapabilities {
    /// True when any GameCube hardware indicator exceeds retail limits.
    pub fn any_over_limit(&self) -> bool {
        self.space.level == CapabilityLevel::OverLimit
            || self.ram.level == CapabilityLevel::OverLimit
            || self.cpu.level == CapabilityLevel::OverLimit
    }

    /// Estimate GameCube Space, RAM, and CPU usage directly from `layout` and
    /// `slot` (instant, suitable for live UI before a build runs).
    pub fn estimate(layout: &Layout, slot: u8, node_count: usize, scenery_count: usize) -> Self {
        let slot_cap = gx_track::CourseSlot::new(u16::from(slot))
            .ok()
            .and_then(crate::max_generated_nodes);
        let nodes = node_count.max(layout.points.len());

        // Count distinct retail scenery models, custom GLBs, textures, looks, designs, and effects.
        let mut distinct_models = std::collections::HashSet::new();
        for item in layout.retail_scenery.iter().filter(|m| !m.hidden) {
            distinct_models.insert((item.stage, item.model.as_str()));
        }
        let active_scenery = scenery_count.max(layout.retail_scenery.iter().filter(|m| !m.hidden).count() + layout.scenery.len());
        let effect_count = layout.effects.dash.len()
            + layout.effects.recover.len()
            + layout.effects.surfaces.len();
        let custom_tex_count = usize::from(layout.road_texture.is_some())
            + usize::from(layout.barrier_texture.is_some())
            + layout.paint.len()
            + layout.designs.len();

        // Fast calibrated RAM estimate (decompressed COLI + GMA + TPL):
        // - Base Course01 template: ~170 KB COLI, ~250 KB GMA, ~520 KB TPL
        // - Each track node adds ~2.4 KB COLI + ~1.8 KB road GMA
        // - Each distinct retail scenery model adds ~60 KB GMA + ~140 KB TPL on average
        // - Each custom texture / paint / design adds ~64 KB TPL
        // - Each custom GLB adds ~90 KB GMA
        let est_coli = 170_000 + nodes * 2_400 + effect_count * 1_600 + active_scenery * 256;
        let looks = layout.looks.len() + layout.roads.iter().filter(|road| road.ground && !road.hidden).map(|road| road.items.looks.len()).sum::<usize>();
        let est_gma = 250_000 + nodes * 1_800 + distinct_models.len() * 60_000 + layout.scenery.len() * 90_000 + looks * 45_000;
        let est_tpl = 520_000 + distinct_models.len() * 140_000 + custom_tex_count * 64_000;
        let est_ram_total = est_coli + est_gma + est_tpl;
        let ram_limit = RETAIL_LIMITS.stage_decompressed_total;
        let ram_ratio = est_ram_total as f32 / ram_limit as f32;

        // Disc / Slot Space estimate:
        // AV LZ typically compresses stage files to ~55% of decompressed size.
        // Retail max compressed stage bundle is ~3.2 MB; unused zero space on the
        // 1.46 GB ISO allows relocation well beyond a single slot's native extent.
        let est_compressed = (est_ram_total as f64 * 0.55) as usize;
        let space_ratio = est_compressed as f32 / RETAIL_COMPRESSED_MAX as f32;

        Self {
            space: CapabilityGauge {
                ratio: space_ratio,
                level: CapabilityLevel::from_ratio(space_ratio),
                summary: format!("~{:.2} / {:.2} MB", est_compressed as f64 / (1024.0 * 1024.0), RETAIL_COMPRESSED_MAX as f64 / (1024.0 * 1024.0)),
                detail: "The course's files, packed. The most any of the game's courses takes is the full bar.".into(),
            },
            ram: CapabilityGauge {
                ratio: ram_ratio,
                level: CapabilityLevel::from_ratio(ram_ratio),
                summary: format!(
                    "~{:.2} / {:.2} MB ({:.0}%)",
                    est_ram_total as f64 / (1024.0 * 1024.0),
                    ram_limit as f64 / (1024.0 * 1024.0),
                    ram_ratio * 100.0,
                ),
                detail: format!(
                    "Course {:.2} MB, models {:.2} MB, textures {:.2} MB, unpacked. The most any of the game's courses takes is the full bar.",
                    est_coli as f64 / (1024.0 * 1024.0),
                    est_gma as f64 / (1024.0 * 1024.0),
                    est_tpl as f64 / (1024.0 * 1024.0),
                ),
            },
            cpu: load(nodes, slot_cap, active_scenery, ""),
            measured: false,
        }
    }

    /// Exact GameCube capability metrics from a finished [`BuildReport`].
    pub fn from_report(report: &BuildReport, slot: u8, compressed_total: Option<usize>) -> Self {
        let slot_cap = gx_track::CourseSlot::new(u16::from(slot))
            .ok()
            .and_then(crate::max_generated_nodes);
        let coli = report.coli_after;
        let gma = report
            .scenery
            .as_ref()
            .map(|s| s.gma)
            .or_else(|| report.custom.as_ref().map(|c| c.gma_bytes))
            .or_else(|| report.gma.as_ref().map(|g| g.size))
            .unwrap_or(250_000);
        let tpl = report
            .scenery
            .as_ref()
            .map(|s| s.tpl)
            .or_else(|| report.custom.as_ref().map(|c| c.tpl_bytes))
            .unwrap_or(520_000);
        let ram_total = coli + gma + tpl;
        let ram_limit = RETAIL_LIMITS.stage_decompressed_total;
        let ram_ratio = ram_total as f32 / ram_limit as f32;

        let compressed = compressed_total.unwrap_or((ram_total as f64 * 0.55) as usize);
        let space_ratio = compressed as f32 / RETAIL_COMPRESSED_MAX as f32;
        let scenery_objects = report.scenery.as_ref().map_or(0, |s| s.objects)
            + report.custom.as_ref().map_or(0, |c| c.scenery_models);

        Self {
            space: CapabilityGauge {
                ratio: space_ratio,
                level: CapabilityLevel::from_ratio(space_ratio),
                summary: format!("{:.2} / {:.2} MB", compressed as f64 / (1024.0 * 1024.0), RETAIL_COMPRESSED_MAX as f64 / (1024.0 * 1024.0)),
                detail: "The course's files, packed. The most any of the game's courses takes is the full bar.".into(),
            },
            ram: CapabilityGauge {
                ratio: ram_ratio,
                level: CapabilityLevel::from_ratio(ram_ratio),
                summary: format!(
                    "{:.2} / {:.2} MB ({:.0}%)",
                    ram_total as f64 / (1024.0 * 1024.0),
                    ram_limit as f64 / (1024.0 * 1024.0),
                    ram_ratio * 100.0,
                ),
                detail: format!(
                    "Course {:.2} MB, models {:.2} MB, textures {:.2} MB, unpacked. The most any of the game's courses takes is the full bar.",
                    coli as f64 / (1024.0 * 1024.0),
                    gma as f64 / (1024.0 * 1024.0),
                    tpl as f64 / (1024.0 * 1024.0),
                ),
            },
            cpu: load(
                report.nodes,
                slot_cap,
                scenery_objects,
                &format!(" On the road: {} surface polygons, {} boost pads, {} recover strips.", report.surface_polygons, report.dash, report.recover),
            ),
            measured: true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn estimate_flags_over_limit_without_panicking() {
        let mut layout: Layout =
            serde_json::from_str(include_str!("../../../examples/layouts/demo-effects.json")).unwrap();
        let normal = GcCapabilities::estimate(&layout, 1, 80, 5);
        assert!(!normal.any_over_limit(), "normal demo track should fit: {normal:#?}");
        // As many nodes and objects as many of the game's own courses have.
        // (Slot 1 takes 107 nodes, slot 5 any number.)
        assert_eq!(GcCapabilities::estimate(&layout, 1, 193, 900).cpu.level, CapabilityLevel::OverLimit);
        assert_ne!(GcCapabilities::estimate(&layout, 5, 500, 900).cpu.level, CapabilityLevel::OverLimit);

        // Push well past GameCube limits with 180 distinct scenery models and 260 nodes.
        for i in 0..180u16 {
            layout.retail_scenery.push(gx_track::layout::PlacedModel {
                stage: 1,
                model: format!("MODEL_{i}"),
                position: [0.0, 0.0, 0.0],
                yaw: 0.0,
                pitch: 0.0,
                roll: 0.0,
                scale: 1.0,
                scale_xyz: None,
                behavior: Default::default(),
                hidden: false,
            });
        }
        let heavy = GcCapabilities::estimate(&layout, 1, 260, 180);
        assert!(heavy.any_over_limit(), "heavy track should exceed GC limits: {heavy:#?}");
        assert_eq!(heavy.ram.level, CapabilityLevel::OverLimit);
        assert_eq!(heavy.cpu.level, CapabilityLevel::OverLimit);
    }
}
