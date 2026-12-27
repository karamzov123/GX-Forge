//! Course names and hardcoded `main.rel` slot quirks of retail GFZE01 slots.
//!
//! Provenance (`fzgx` decompilation):
//! - Cup table & course names: `main.rel` section 4 + `0x8230` (`background.c`
//!   `lbl_1_data_2B2B8`).
//! - Per-course checkpoint patch table: `stcoli.c:780-872` (`fn_1_14DE8`,
//!   `lbl_1_data_54B4[36]`).
//! - Per-course CPU AI flags: `enemy_ctrl.c:553-570` (`SetFlags`) and
//!   `enemy_ctrl.c:755-775` (`fn_1_C40A0`).

/// Hardcoded `main.rel` behaviors tied to a specific retail course slot ID.
///
/// When exporting a custom track into a retail slot, these engine-level quirks
/// still run because `main.rel` dispatches on the course slot ID.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CourseQuirks {
    /// `stcoli.c` (`fn_1_14DE8`) mutates checkpoint plane flags (`unk_4C`/`unk_4D`)
    /// on specific node indices at stage load time (slots 3, 16, 21, 27, 28).
    pub patches_checkpoint_flags: bool,
    /// `stcoli.c` (`fn_1_14DE8`) overwrites checkpoint plane normals on nodes
    /// `0x20..=0x2A` at stage load time (slot 7: Aero Dive).
    pub overwrites_checkpoint_normals: bool,
    /// `enemy_ctrl.c` (`SetFlags`: `unk_2 = 1`) disables CPU dash-plate
    /// targeting (slot 33: Cylinder Wave).
    pub ai_disables_dash_targeting: bool,
    /// `enemy_ctrl.c` (`SetFlags`: `unk_3 = 1`) disables CPU recover-strip
    /// seeking (slots 25, 27, 28, 33).
    pub ai_disables_recover_seeking: bool,
    /// `enemy_ctrl.c` (`fn_1_C40A0`) applies Expert/Master CPU speed/shuffle
    /// multipliers (slots 1, 16).
    pub ai_expert_boost: bool,
}

impl CourseQuirks {
    /// True if any hardcoded engine quirk applies to this slot.
    pub const fn any(self) -> bool {
        self.patches_checkpoint_flags
            || self.overwrites_checkpoint_normals
            || self.ai_disables_dash_targeting
            || self.ai_disables_recover_seeking
            || self.ai_expert_boost
    }

    /// Short human-readable summary of caveats for custom tracks built into this slot.
    pub fn summary(self) -> Option<String> {
        let mut parts = Vec::new();
        if self.overwrites_checkpoint_normals {
            parts.push("overwrites checkpoint plane normals on nodes 32..42");
        } else if self.patches_checkpoint_flags {
            parts.push("patches checkpoint flags at load time");
        }
        if self.ai_disables_dash_targeting {
            parts.push("disables CPU dash-plate targeting");
        }
        if self.ai_disables_recover_seeking {
            parts.push("disables CPU recover-strip seeking");
        }
        if self.ai_expert_boost {
            parts.push("applies Expert/Master CPU speed boost");
        }
        if parts.is_empty() {
            None
        } else {
            Some(parts.join("; "))
        }
    }
}

/// Hardcoded `main.rel` quirks for retail course `slot`.
pub const fn course_quirks(slot: u8) -> CourseQuirks {
    CourseQuirks {
        patches_checkpoint_flags: matches!(slot, 3 | 16 | 21 | 27 | 28),
        overwrites_checkpoint_normals: slot == 7,
        ai_disables_dash_targeting: slot == 33,
        ai_disables_recover_seeking: matches!(slot, 25 | 27 | 28 | 33),
        ai_expert_boost: matches!(slot, 1 | 16),
    }
}

/// (cup, course) of each slot that appears in a real cup, in cup order.
const COURSES: &[(u8, &str, &str)] = &[
    (1, "Ruby Cup", "Twist Road"),
    (16, "Ruby Cup", "Split Oval"),
    (26, "Ruby Cup", "Surface Slide"),
    (8, "Ruby Cup", "Loop Cross"),
    (5, "Ruby Cup", "Multiplex"),
    (14, "Sapphire Cup", "Drift Highway"),
    (7, "Sapphire Cup", "Aero Dive"),
    (11, "Sapphire Cup", "Mobius Ring"),
    (13, "Sapphire Cup", "Long Pipe"),
    (3, "Sapphire Cup", "Serial Gaps"),
    (15, "Emerald Cup", "Cylinder Knot"),
    (10, "Emerald Cup", "Intersection"),
    (29, "Emerald Cup", "Double Branches"),
    (9, "Emerald Cup", "Half Pipe"),
    (27, "Emerald Cup", "Ordeal"),
    (24, "Diamond Cup", "Trident"),
    (25, "Diamond Cup", "Lateral Shift"),
    (17, "Diamond Cup", "Undulation"),
    (21, "Diamond Cup", "Dragon Slope"),
    (28, "Diamond Cup", "Slim-line Slits"),
    (31, "AX Cup", "Screw Drive"),
    (32, "AX Cup", "Meteor Stream"),
    (33, "AX Cup", "Cylinder Wave"),
    (34, "AX Cup", "Thunder Road"),
    (35, "AX Cup", "Spiral"),
    (36, "AX Cup", "Sonic Oval"),
];

/// Cup names in cup-table order, from cup index 1 (Ruby) to 5 (AX).
pub const CUPS: [&str; 5] = ["Ruby Cup", "Sapphire Cup", "Emerald Cup", "Diamond Cup", "AX Cup"];

/// `(cup, course)` for `slot`, or `None` for slots outside the five cups.
pub fn course_name(slot: u8) -> Option<(&'static str, &'static str)> {
    COURSES.iter().find(|entry| entry.0 == slot).map(|entry| (entry.1, entry.2))
}

/// All `(slot, course_name)` entries belonging to `cup` (e.g. `"Ruby Cup"`), in cup order.
pub fn cup_courses(cup: &str) -> Vec<(u8, &'static str)> {
    COURSES.iter().filter(|e| e.1 == cup).map(|e| (e.0, e.2)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_slots_have_names() {
        assert_eq!(course_name(9), Some(("Emerald Cup", "Half Pipe")));
        assert_eq!(course_name(5), Some(("Ruby Cup", "Multiplex")));
        assert_eq!(course_name(34), Some(("AX Cup", "Thunder Road")));
        assert_eq!(course_name(49), None);
    }

    #[test]
    fn course_quirks_reflect_stcoli_and_enemy_ctrl() {
        assert!(course_quirks(7).overwrites_checkpoint_normals);
        assert!(course_quirks(7).summary().unwrap().contains("normals"));
        assert!(course_quirks(33).ai_disables_dash_targeting);
        assert!(course_quirks(33).ai_disables_recover_seeking);
        assert!(course_quirks(28).patches_checkpoint_flags);
        assert!(course_quirks(28).ai_disables_recover_seeking);
        assert!(course_quirks(1).ai_expert_boost);
        assert!(!course_quirks(8).any());
        assert!(course_quirks(8).summary().is_none());
    }
}
