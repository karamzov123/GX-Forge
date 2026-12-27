//! Where the side modules sit: each of Inspect, Filter and Assets is in the
//! left panel, the right panel, or hidden — and each mode remembers its own
//! arrangement, so changing mode changes the layout (shell phase B, first
//! slice). Kept in the user's settings file under `"layouts"`.

use super::SideTab;
use super::commands::Mode;

/// Where a module is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Place {
    Left,
    Right,
    Hidden,
}

impl SideTab {
    pub(super) const ALL: [SideTab; 5] = [SideTab::Inspect, SideTab::Filter, SideTab::Assets, SideTab::Textures, SideTab::Sections];

    pub(super) fn name(self) -> &'static str {
        match self {
            SideTab::Inspect => "Inspect",
            SideTab::Filter => "Outliner",
            SideTab::Assets => "Assets",
            SideTab::Textures => "Textures",
            SideTab::Sections => "Sections",
        }
    }

    pub(super) fn about(self) -> &'static str {
        match self {
            SideTab::Inspect => "What is selected: its tools and fields; the track's settings when nothing is",
            SideTab::Filter => "Unified Track Outliner: search, filter, jump to, or bulk-edit pads, surfaces, tubes, rails, branches, gaps, and stretch items",
            SideTab::Assets => "The library of models, and what is placed in this course",
            SideTab::Textures => "The library of textures: your own PNG files and every retail stage's. They are put on things in Texture mode (F4)",
            SideTab::Sections => "What the road is drawn with, section by section: painted areas, stretches drawn with a design, retail road looks. Pick one to move, recolour, replace, duplicate or delete it",
        }
    }
}

/// One mode's arrangement.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub(super) struct PanelLayout {
    pub right: Vec<SideTab>,
    pub hidden: Vec<SideTab>,
}

impl PanelLayout {
    pub fn place(&self, tab: SideTab) -> Place {
        if self.hidden.contains(&tab) {
            Place::Hidden
        } else if self.right.contains(&tab) {
            Place::Right
        } else {
            Place::Left
        }
    }

    pub fn put(&mut self, tab: SideTab, place: Place) {
        self.right.retain(|t| *t != tab);
        self.hidden.retain(|t| *t != tab);
        match place {
            Place::Right => self.right.push(tab),
            Place::Hidden => self.hidden.push(tab),
            Place::Left => {}
        }
    }

    /// The modules of one side, in their fixed order.
    pub fn on(&self, place: Place) -> Vec<SideTab> {
        SideTab::ALL.into_iter().filter(|tab| self.place(*tab) == place).collect()
    }
}

/// Every mode's arrangement (in `Mode::ALL` order).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Dock {
    pub layouts: [PanelLayout; 4],
}

impl Default for Dock {
    /// Two-sided defaults for asset-heavy modes so the library never covers the
    /// inspector or design preview:
    /// - Decorate (F3): Inspect on left, Assets (Objects) on right.
    /// - Texture (F4): Inspect (Design studio) on left, Textures + Sections on right.
    fn default() -> Self {
        let mut dock = Dock::all_left();
        dock.of_mut(Mode::Decorate).put(SideTab::Assets, Place::Right);
        dock.of_mut(Mode::Texture).put(SideTab::Textures, Place::Right);
        dock.of_mut(Mode::Texture).put(SideTab::Sections, Place::Right);
        dock
    }
}

impl Dock {
    pub fn all_left() -> Dock {
        Dock { layouts: Default::default() }
    }

    fn index(mode: Mode) -> usize {
        Mode::ALL.iter().position(|m| *m == mode).unwrap_or(0)
    }

    pub fn of(&self, mode: Mode) -> &PanelLayout {
        &self.layouts[Self::index(mode)]
    }

    pub fn of_mut(&mut self, mode: Mode) -> &mut PanelLayout {
        &mut self.layouts[Self::index(mode)]
    }

    pub fn to_json(&self) -> serde_json::Value {
        let names = |tabs: &[SideTab]| tabs.iter().map(|tab| tab.name()).collect::<Vec<_>>();
        let mut out = serde_json::Map::new();
        for (mode, layout) in Mode::ALL.iter().zip(&self.layouts) {
            out.insert(mode.name().to_string(), serde_json::json!({ "right": names(&layout.right), "hidden": names(&layout.hidden) }));
        }
        serde_json::Value::Object(out)
    }

    /// Read back [`Self::to_json`]; what is missing or unknown is the default
    /// (everything on the left).
    pub fn from_json(json: &serde_json::Value) -> Dock {
        let mut dock = Dock::default();
        for (mode, layout) in Mode::ALL.iter().zip(&mut dock.layouts) {
            // (A mode the file speaks of is as the file says.)
            if json[mode.name()].is_object() {
                *layout = PanelLayout::default();
            }
            for (key, place) in [("right", Place::Right), ("hidden", Place::Hidden)] {
                for name in json[mode.name()][key].as_array().into_iter().flatten().filter_map(|name| name.as_str()) {
                    if let Some(tab) = SideTab::ALL.into_iter().find(|tab| tab.name() == name || (*tab == SideTab::Filter && name == "Filter")) {
                        layout.put(tab, place);
                    }
                }
            }
        }
        dock
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_mode_keeps_its_own_arrangement_through_the_settings_file() {
        let mut dock = Dock::default();
        assert_eq!(dock.of(Mode::Surface).on(Place::Left), SideTab::ALL);
        dock.of_mut(Mode::Surface).put(SideTab::Filter, Place::Right);
        dock.of_mut(Mode::Decorate).put(SideTab::Assets, Place::Hidden);
        dock.of_mut(Mode::Decorate).put(SideTab::Filter, Place::Hidden);
        assert_eq!(dock.of(Mode::Surface).on(Place::Left), [SideTab::Inspect, SideTab::Assets, SideTab::Textures, SideTab::Sections]);
        assert_eq!(dock.of(Mode::Texture).on(Place::Right), [SideTab::Textures, SideTab::Sections], "Texture mode starts with Textures and Sections beside the designer");
        assert_eq!(dock.of(Mode::Surface).on(Place::Right), [SideTab::Filter]);
        assert_eq!(dock.of(Mode::Track).on(Place::Right), []);
        assert_eq!(Dock::from_json(&dock.to_json()), dock);
        // Moving back to the left; bad data is ignored.
        dock.of_mut(Mode::Surface).put(SideTab::Filter, Place::Left);
        assert_eq!(dock.of(Mode::Surface).place(SideTab::Filter), Place::Left);
        let odd = Dock::from_json(&serde_json::json!({ "TRACK": { "right": ["Assets", "Nonsense", 3] }, "DECORATE": 5 }));
        assert_eq!((odd.of(Mode::Track).on(Place::Right), odd.of(Mode::Decorate).on(Place::Left).len()), (vec![SideTab::Assets], 4));
    }
}
