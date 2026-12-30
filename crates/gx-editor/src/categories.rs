//! Search categories for the asset library: each matches names containing
//! one of its keywords (retail model names and file names; case ignored).
//! They are presets (`presets.rs`): the editor's own and the user's.

/// One category chip.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Category {
    pub name: String,
    keywords: Vec<String>,
    /// Words removed before matching (`RAINROAD` is not road).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    exclude: Vec<String>,
}

impl Category {
    /// Its words in capitals, as [`Self::matches`] wants them.
    pub fn tidy(mut self) -> Result<Self, String> {
        for words in [&mut self.keywords, &mut self.exclude] {
            *words = words.iter().map(|w| w.trim().to_ascii_uppercase()).filter(|w| !w.is_empty()).collect();
        }
        if self.keywords.is_empty() { Err(format!("{}: it has no keywords", self.name)) } else { Ok(self) }
    }

    /// Whether `name` belongs to this category.
    pub fn matches(&self, name: &str) -> bool {
        let upper = self.exclude.iter().fold(name.to_ascii_uppercase(), |s, e| s.replace(e.as_str(), " "));
        self.keywords.iter().any(|k| upper.contains(k.as_str()))
    }
}

/// Whether the disc's model `name` is a piece of road, which is laid as road
/// and not placed as scenery (whatever the user's categories say).
pub fn is_road(name: &str) -> bool {
    name.to_ascii_uppercase().replace("RAINROAD", " ").contains("ROAD")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(name: &str) -> Vec<String> {
        crate::presets::all().categories.iter().filter(|c| c.matches(name)).map(|c| c.name.clone()).collect()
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
        assert!(is_road("C01_ROAD01") && !is_road("C10_RAINROAD03") && !is_road("C01_GUARDRAIL01"));
    }
}
