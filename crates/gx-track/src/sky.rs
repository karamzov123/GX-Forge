//! What is round a track: sky, clouds, sun, ground and skyline, as layers.
//!
//! A retail course's sky is ordinary objects of its course file, drawing
//! models of its stage or of its venue's archive. A layer names such a model
//! by course; everything else about it (how many objects draw it, where, how
//! they move) is read from the disc by `gx_project::sky`. A layer may also be
//! the owner's own ([`Made`]): `gx_project::own_sky` makes its model.

use crate::atmosphere::{Venue, VenueAtmosphere};
use crate::layout::Adjust;
use serde::{Deserialize, Serialize};

/// What a layer is, for the user: the editor's word for it and its order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LayerKind {
    /// All round the track, or the whole surroundings in one model.
    Dome,
    Clouds,
    Sun,
    Ground,
    Skyline,
}

impl LayerKind {
    pub const ALL: [LayerKind; 5] = [LayerKind::Dome, LayerKind::Clouds, LayerKind::Sun, LayerKind::Ground, LayerKind::Skyline];

    pub const fn label(self) -> &'static str {
        match self {
            LayerKind::Dome => "Sky",
            LayerKind::Clouds => "Clouds and stars",
            LayerKind::Sun => "Sun",
            LayerKind::Ground => "Ground",
            LayerKind::Skyline => "Skyline",
        }
    }
}

/// What a layer of the owner's own is made from. Paths are relative to the
/// track's folder.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Made {
    /// A picture (`.png`) all the way round, its middle at the horizon.
    Picture(String),
    /// Colours straight up, at the horizon and straight down.
    Gradient { top: [u8; 3], horizon: [u8; 3], below: [u8; 3] },
    /// A `.glb` model, standing where its own origin is on the middle of the
    /// road's lowest height.
    Model(String),
}

impl Made {
    pub const DUSK: Made = Made::Gradient { top: [18, 28, 84], horizon: [255, 150, 92], below: [44, 30, 56] };

    /// The file it is made from.
    pub fn file(&self) -> Option<&str> {
        match self {
            Made::Picture(file) | Made::Model(file) => Some(file),
            Made::Gradient { .. } => None,
        }
    }

    pub fn file_mut(&mut self) -> Option<&mut String> {
        match self {
            Made::Picture(file) | Made::Model(file) => Some(file),
            Made::Gradient { .. } => None,
        }
    }
}

/// A model of retail course `course`, with every object that draws it there,
/// or one's own (`made`; `course` and `model` are then empty), moved by
/// `offset`, turned `yaw` degrees and made `scale` times as large about the
/// middle of the track.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SkyLayer {
    pub kind: LayerKind,
    #[serde(default, skip_serializing_if = "is_no_course")]
    pub course: u8,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub made: Option<Made>,
    /// Its textures recoloured.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub adjust: Option<Adjust>,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub offset: [f32; 3],
    #[serde(default, skip_serializing_if = "is_level")]
    pub yaw: f32,
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub scale: f32,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
}

fn is_no_course(v: &u8) -> bool {
    *v == 0
}

fn is_zero(v: &[f32; 3]) -> bool {
    *v == [0.0; 3]
}

fn is_level(v: &f32) -> bool {
    *v == 0.0
}

fn one() -> f32 {
    1.0
}

fn is_one(v: &f32) -> bool {
    *v == 1.0
}

impl SkyLayer {
    pub fn new(kind: LayerKind, course: u8, model: &str) -> Self {
        Self { kind, course, model: model.to_owned(), made: None, adjust: None, offset: [0.0; 3], yaw: 0.0, scale: 1.0, hidden: false }
    }

    /// A layer of the owner's own.
    pub fn own(kind: LayerKind, made: Made) -> Self {
        Self { made: Some(made), ..Self::new(kind, 0, "") }
    }

    /// The layer where it stands by itself: two layers with one source draw
    /// one model.
    pub fn source(&self) -> SkyLayer {
        SkyLayer { offset: [0.0; 3], yaw: 0.0, scale: 1.0, hidden: false, adjust: Adjust::some(self.adjust.as_ref()).copied(), ..self.clone() }
    }

    /// What its model is called: the game's name, or the owner's file.
    pub fn name(&self) -> &str {
        match &self.made {
            None => &self.model,
            Some(made) => made.file().unwrap_or("colours"),
        }
    }

    /// The disc's course its model is in.
    pub fn retail_course(&self) -> Option<u8> {
        self.made.is_none().then_some(self.course)
    }

    /// Whether its numbers can be built.
    pub fn is_sound(&self) -> bool {
        self.scale.is_finite() && self.scale > 0.0 && self.yaw.is_finite() && self.offset.iter().all(|v| v.is_finite()) && self.adjust.is_none_or(|a| a.is_sound())
    }
}

impl Venue {
    /// The layers round this venue's representative course, dome first.
    /// (None of them is a guess from its name: `FIR_SKY01` is the glow under
    /// Fire Field, and Sand Ocean's sky is part of its ground model.)
    pub fn sky_layers(self) -> Vec<SkyLayer> {
        use LayerKind::{Clouds, Dome, Ground, Skyline, Sun};
        let named: &[(LayerKind, &str)] = match self {
            Venue::SlotDefault | Venue::MuteCity => &[(Clouds, "MUT_STARS_A"), (Ground, "MUT_GROUND_A")],
            Venue::BigBlue => &[(Dome, "OCE_OCESKY"), (Sun, "BIGBLUE_SUN01"), (Ground, "OCE_OCEAN_C14_ltmp2")],
            Venue::SandOcean => &[(Dome, "SAN_GROUND_C26Z"), (Sun, "SAN_SUN01")],
            Venue::Lightning => &[(Ground, "LIG_GROUND_A"), (Ground, "LIG_GROUND_B")],
            Venue::Aeropolis => &[(Dome, "TOW_SKY"), (Sun, "TOW_SUN"), (Skyline, "FAR_BILD")],
            Venue::FireField => &[
                (Ground, "FIR_SKY01"),
                (Skyline, "FIR_GROCK01"),
                (Skyline, "FIR_GROCK03"),
                (Skyline, "FIR_GROCK04"),
                (Skyline, "FIR_GROCK05"),
                (Skyline, "FIR_GROCK06"),
                (Skyline, "FIR_GROCK07"),
                (Skyline, "FIR_GROCK08"),
            ],
            Venue::PortTown => &[
                (Dome, "POR_SKY_DOME"),
                (Ground, "POR_GROUND01"),
                (Ground, "POR_GROUND02"),
                (Ground, "POR_GROUND03"),
                (Ground, "POR_GROUND04"),
                (Skyline, "GROUNDLIGHTS01"),
                (Skyline, "GROUNDLIGHTS02"),
                (Skyline, "GROUNDLIGHTS03"),
                (Skyline, "GROUNDLIGHTS04"),
                (Skyline, "GROUNDLIGHTS05"),
                (Skyline, "GROUNDLIGHTS06"),
            ],
            Venue::GreenPlant => &[(Dome, "FOR_SKY"), (Sun, "FOR_SUN01"), (Ground, "FOR_GROUND")],
            Venue::CasinoPalace => &[(Dome, "CAS_SKY_DOME"), (Dome, "CAS_SKY_TOP"), (Ground, "FLOOR"), (Ground, "FLOOR_LOW")],
            Venue::PhantomRoad => &[(Dome, "RAI_SKY_SPHERE"), (Ground, "RAI_GROUND_PLANE")],
            Venue::Space => &[(Dome, "MET_SKY0"), (Clouds, "MET_STAR01"), (Ground, "MET_GROUND0"), (Ground, "MET_GROUND1")],
        };
        let course = self.preset().representative_slot;
        named.iter().map(|&(kind, model)| SkyLayer::new(kind, course, model)).collect()
    }

    /// Whether the game draws this venue's sky with code of its own, which
    /// runs only in the slots that load the venue.
    pub const fn sky_is_coded(self) -> bool {
        matches!(self, Venue::Lightning)
    }
}

impl VenueAtmosphere {
    /// The track's sky: its own layers, or those of the venue it has in
    /// `slot`. (A panorama of an older layout is a sky by itself.)
    pub fn layers(&self, slot: u8) -> Vec<SkyLayer> {
        match (&self.sky, &self.custom_skybox) {
            (Some(layers), _) => layers.clone(),
            (None, Some(picture)) => vec![SkyLayer::own(LayerKind::Dome, Made::Picture(picture.clone()))],
            (None, None) => self.venue.resolve_for_slot(slot).sky_layers(),
        }
    }

    /// Whether the sky is other than its venue's as it is.
    pub fn has_own_layers(&self) -> bool {
        self.sky.is_some() || self.custom_skybox.is_some()
    }

    /// Have `layers` for a sky, or the venue's as it is.
    pub fn set_layers(&mut self, layers: Option<Vec<SkyLayer>>) {
        (self.sky, self.custom_skybox) = (layers, None);
    }
}

/// How many times larger a dome of `radius` about `centre` must be for every
/// one of `points` to be well inside it (within 0.8 of it); never smaller.
pub fn fit_scale(radius: f32, centre: [f32; 3], points: &[[f32; 3]]) -> f32 {
    let farthest = points
        .iter()
        .map(|p| (0..3).map(|k| (p[k] - centre[k]).powi(2)).sum::<f32>().sqrt())
        .filter(|d| d.is_finite())
        .fold(0.0, f32::max);
    if radius.is_finite() && radius > 0.0 { (farthest / (0.8 * radius)).max(1.0) } else { 1.0 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::atmosphere::VENUES;

    #[test]
    fn an_old_layout_with_a_venue_gets_that_venues_sky_and_saves_unchanged() {
        let old = r#"{"venue":"port_town","fog_enabled":true}"#;
        let read: VenueAtmosphere = serde_json::from_str(old).unwrap();
        assert_eq!(read.layers(9), Venue::PortTown.sky_layers());
        assert_eq!(serde_json::to_string(&read).unwrap(), old);
        // Without a venue: the slot's.
        assert_eq!(VenueAtmosphere::default().layers(14), Venue::BigBlue.sky_layers());
    }

    #[test]
    fn a_panorama_of_an_older_layout_is_the_sky_until_the_layers_are_changed() {
        let mut sky: VenueAtmosphere = serde_json::from_str(r#"{"custom_skybox":"sky.png"}"#).unwrap();
        assert_eq!(sky.layers(1), [SkyLayer::own(LayerKind::Dome, Made::Picture("sky.png".into()))]);
        assert!(sky.has_own_layers());
        sky.set_layers(None);
        assert_eq!((sky.layers(14), sky.has_own_layers()), (Venue::BigBlue.sky_layers(), false));
    }

    #[test]
    fn every_venue_has_layers_and_only_lightning_is_coded() {
        for venue in VENUES {
            let layers = venue.sky_layers();
            assert!(!layers.is_empty(), "{venue:?}");
            assert!(layers.iter().all(|l| l.course == venue.preset().representative_slot));
            let mut names: Vec<_> = layers.iter().map(|l| &l.model).collect();
            names.sort();
            names.dedup();
            assert_eq!(names.len(), layers.len(), "{venue:?} names a model twice");
            assert_eq!(venue.sky_is_coded(), venue == Venue::Lightning);
        }
    }

    #[test]
    fn a_sky_grows_only_when_the_track_does_not_fit_in_it() {
        assert_eq!(fit_scale(1000.0, [0.0; 3], &[[700.0, 0.0, 0.0]]), 1.0);
        assert_eq!(fit_scale(1000.0, [0.0; 3], &[[0.0, 0.0, -1600.0]]), 2.0);
        assert_eq!(fit_scale(1000.0, [100.0, 0.0, 0.0], &[[-1500.0, 0.0, 0.0]]), 2.0);
        for radius in [0.0, -1.0, f32::NAN, f32::INFINITY] {
            assert_eq!(fit_scale(radius, [0.0; 3], &[[5.0; 3]]), 1.0);
        }
        assert_eq!(fit_scale(1000.0, [0.0; 3], &[[f32::NAN; 3]]), 1.0);
    }

    #[test]
    fn layers_round_trip_and_leave_out_what_is_default() {
        let plain = SkyLayer::new(LayerKind::Dome, 10, "FOR_SKY");
        assert_eq!(serde_json::to_string(&plain).unwrap(), r#"{"kind":"dome","course":10,"model":"FOR_SKY"}"#);
        let moved = SkyLayer { offset: [0.0, -500.0, 0.0], yaw: 90.0, scale: 1.5, hidden: true, ..plain };
        let sky = VenueAtmosphere { sky: Some(vec![moved.clone()]), ..Default::default() };
        let back: VenueAtmosphere = serde_json::from_str(&serde_json::to_string(&sky).unwrap()).unwrap();
        assert_eq!((back.layers(1), back.is_default()), (vec![moved], false));
        // One's own.
        for (made, text) in [
            (Made::Picture("assets/a.png".into()), r#"{"kind":"dome","made":{"picture":"assets/a.png"}}"#),
            (Made::Gradient { top: [1, 2, 3], horizon: [4, 5, 6], below: [7, 8, 9] }, r#"{"kind":"dome","made":{"gradient":{"top":[1,2,3],"horizon":[4,5,6],"below":[7,8,9]}}}"#),
        ] {
            let layer = SkyLayer::own(LayerKind::Dome, made);
            assert_eq!(serde_json::to_string(&layer).unwrap(), text);
            assert_eq!(serde_json::from_str::<SkyLayer>(text).unwrap(), layer);
        }
        // A sky with nothing in it is kept: that is not the venue's own.
        let empty = VenueAtmosphere { sky: Some(vec![]), ..Default::default() };
        let back: VenueAtmosphere = serde_json::from_str(&serde_json::to_string(&empty).unwrap()).unwrap();
        assert!(back.layers(1).is_empty());
    }
}
