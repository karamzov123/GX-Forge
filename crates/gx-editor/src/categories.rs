//! Search categories for the asset library: each matches names containing
//! one of its keywords (retail model names and file names; case ignored).
//! Keywords come from the words retail stage model names use.

/// One category chip.
pub struct Category {
    pub name: &'static str,
    keywords: &'static [&'static str],
    /// Words removed before matching (`RAINROAD` is not road).
    exclude: &'static [&'static str],
}

impl Category {
    /// Whether `name` belongs to this category.
    pub fn matches(&self, name: &str) -> bool {
        let upper = self.exclude.iter().fold(name.to_ascii_uppercase(), |s, e| s.replace(e, " "));
        self.keywords.iter().any(|k| upper.contains(k))
    }
}

/// The chips, in display order.
pub const CATEGORIES: [Category; 10] = [
    Category { name: "Road", keywords: &["ROAD"], exclude: &["RAINROAD"] },
    Category { name: "Guardrail", keywords: &["GUARDRAIL", "GARDRAIL", "RAIL"], exclude: &[] },
    Category { name: "Cube", keywords: &["BLOCK", "BOX", "CUBE"], exclude: &[] },
    Category { name: "Building", keywords: &["BUILDING", "BIL", "TOWER", "HOUSE", "TERMINAL"], exclude: &[] },
    Category { name: "Structure", keywords: &["TRUSS", "STEEL", "GATE", "PYRA", "BRIDGE", "PILLAR", "ARCH", "TUNNEL", "TUN", "RAINROAD"], exclude: &[] },
    Category { name: "Rock & Nature", keywords: &["ROCK", "SROCK", "BIGROCK", "IWA", "TREE", "PALM", "GRASS"], exclude: &[] },
    Category { name: "Signs", keywords: &["FLAG", "SIGN", "YAJIRUSHI", "BOARD"], exclude: &[] },
    Category { name: "Vehicles", keywords: &["AIRCAR", "CAR", "SHIP"], exclude: &[] },
    Category {
        name: "Track parts",
        keywords: &[
            "DASH", "RECOVER", "POWERUP", "JUMP", "OBSTACLE", "PYLON", "COIN", "ETANK",
            "POD", "MINE", "BOMB", "GIMMICK", "ENEBALL", "ENERING", "ENELING", "ENEFLASH",
        ],
        exclude: &[],
    },
    Category {
        name: "Creatures & Anim",
        keywords: &["BIGFISH", "WORM", "KING_COBRA", "SAND_FISH", "SAND_BIRD", "_SKL", "MV_"],
        exclude: &[],
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    fn names(name: &str) -> Vec<&'static str> {
        CATEGORIES.iter().filter(|c| c.matches(name)).map(|c| c.name).collect()
    }

    #[test]
    fn retail_names_fall_into_their_categories() {
        assert_eq!(names("C01_ROAD01"), ["Road"]);
        assert_eq!(names("c01_road01.glb"), ["Road"], "case does not matter");
        assert_eq!(names("C10_RAINROAD03"), ["Structure"], "a railroad is not road");
        assert_eq!(names("C01_GUARDRAIL01"), ["Guardrail"]);
        assert_eq!(names("C03_GARDRAIL02"), ["Guardrail"]);
        assert_eq!(names("C05_BLOCK03_LOD"), ["Cube"]);
        assert_eq!(names("SAN_BIG_GATE"), ["Structure"]);
        assert_eq!(names("BIG_SINP_TOWER"), ["Building"]);
        assert_eq!(names("FIR_GROCK01"), ["Rock & Nature"]);
        assert_eq!(names("C01_AIRCAR02"), ["Vehicles"]);
        assert_eq!(names("C01_DASH01"), ["Track parts"]);
        assert_eq!(names("C01_PYLON01"), ["Track parts"]);
        assert_eq!(names("SAN_IWA02"), ["Rock & Nature"]);
        assert_eq!(names("KING_COBRA_SKL0"), ["Creatures & Anim"]);
        assert_eq!(names("MV_GATE01"), ["Structure", "Creatures & Anim"]);
        assert!(names("C01_MAP").is_empty());
        assert_eq!(CATEGORIES.first().map(|c| c.name), Some("Road"));
    }
}
