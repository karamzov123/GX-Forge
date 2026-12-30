//! Closed tracks from control points.
//!
//! A [`Layout`] is a closed loop of control points. The centreline is a
//! periodic uniform Catmull-Rom spline through the points; the start line is
//! at point 0, heading toward point 1. The spline is resampled uniformly by
//! arc length into Hermite keys over curve time `0..LOOP_TIME`:
//!
//! - `tx/ty/tz` hold the position, with tangents from the spline derivative;
//! - `ry` holds the yaw of the heading and `rx` its pitch, both unwrapped,
//!   with tangents from the angle's rate;
//! - the road width `sx` is constant;
//! - when any point banks, a roll child carries `rz = −bank`, as in the
//!   Rung 3f chain (path → roll → road).
//!
//! Evidence: working notes "2026-09-23-m4-rung3h-custom-layout".

use crate::curve::{Channel, Keyframe, SegmentChain, SegmentCurves};
use crate::generate::{GenerateError, GeneratedTrack, LOOP_TIME};
use serde::{Deserialize, Serialize};

/// One control point. `bank` is in degrees, positive = right edge down (the
/// inside of a right-hand turn).
#[derive(Debug, Clone, Copy, PartialEq, Deserialize, Serialize)]
pub struct LayoutPoint {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    #[serde(default)]
    pub bank: f32,
    /// The road's width here (default: the whole road's); between two points
    /// it changes evenly.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<f32>,
    /// How far up (degrees) the road's cross-section looks here, on a `fine`
    /// road: 0 on a hill whose cross-sections stand upright, as they do on
    /// many hills of the in-game courses. Default: along the road.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pitch: Option<f32>,
    /// How far (degrees) to the right of the road's way its cross-section
    /// faces here, on a `fine` road: through a square corner it turns bit by
    /// bit, as the in-game courses' do, though the road itself turns at once.
    /// Machines are steered by it. Default: along the road.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn: Option<f32>,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct Layout {
    /// The in-game course this track was made from (see [`crate::course`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub course: Option<crate::course::CourseStart>,
    /// The lap road: it carries the start line and every item.
    pub points: Vec<LayoutPoint>,
    /// The lap road has two ends: `points` run from its first end to its
    /// last and are not joined (see working notes "2026-10-06-open-tracks-design").
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub open: bool,
    /// Index in `points` of the start line (open lap roads only; 0 when
    /// closed). Item distances on an open lap road are measured from it,
    /// negative before it.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub start: usize,
    /// The roads follow their points closely, as a converted course's do:
    /// they roll the short way from each point to the next, whatever way they
    /// face, and their curves have keys where they need them (see
    /// [`crate::fine`]).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub fine: bool,
    /// Roads that are not the lap road.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub roads: Vec<Road>,
    /// Where the race ends, when that is not the start line after a lap.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub goal: Option<crate::goal::Goal>,
    /// A raced lap ([`Layout::drivable`]) with a road out to the goal: where
    /// its parts are. Never saved.
    #[serde(skip)]
    pub way: Option<crate::goal::Way>,
    /// Put a jump plate across the road just before every gap that
    /// [`Layout::drivable`] makes, so the gap can be crossed (raced: g7).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub jump_at_ends: bool,
    /// Stretches of the lap with no road (see
    /// [`crate::generate::GapSection`]); [`Layout::drivable`] puts one
    /// between the ends of an incomplete track.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub gaps: Vec<crate::generate::GapSection>,
    #[serde(default = "default_width")]
    pub width: f32,
    /// Distance between checkpoint nodes (the node count is rounded).
    #[serde(default = "default_node_spacing")]
    pub node_spacing: f32,
    /// Distance between curve keys.
    #[serde(default = "default_key_spacing")]
    pub key_spacing: f32,
    /// Upper bound on the node count; the spacing widens to respect it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_nodes: Option<usize>,
    /// Centreline interpolation through the points.
    #[serde(default)]
    pub spline: SplineKind,
    /// Dash plates and recover strips (see [`crate::generate::Effects`]).
    #[serde(default)]
    pub effects: crate::generate::Effects,
    /// Tube sections along the lap (see
    /// [`crate::generate::GeneratedTrack::with_sections`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sections: Vec<crate::generate::ShapeSection>,
    /// Road stretches with one or no rails (see
    /// [`crate::generate::GeneratedTrack::with_rails`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rails: Vec<crate::generate::RailSection>,
    /// Road stretches with a raised cross-section (see
    /// [`crate::generate::GeneratedTrack::with_profiles`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub profiles: Vec<crate::generate::ProfileSection>,
    /// Second routes that leave the road and rejoin it (see
    /// [`crate::generate::GeneratedTrack::with_branches`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub branches: Vec<crate::generate::Branch>,
    /// PNG drawn on the generated road (path relative to the layout file).
    /// Fitted to a power of two and stored in the stage TPL; see
    /// working notes "2026-09-28-m5-custom-assets".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub road_texture: Option<TextureRef>,
    /// World units one road-texture repeat covers, `[across, along]`
    /// (default: the road width both ways).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub road_texture_tile: Option<[f32; 2]>,
    /// PNG drawn on the energy barriers' base layer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub barrier_texture: Option<TextureRef>,
    /// World units along the barrier per repeat of its texture (default 64).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub barrier_texture_tile: Option<f32>,
    /// Visual-only models (`.glb`) placed beside the track.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scenery: Vec<Scenery>,
    /// Visual-only models copied from retail stages (see
    /// working notes "2026-09-30-m5-retail-scenery").
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub retail_scenery: Vec<PlacedModel>,
    /// Areas of the lap road drawn with another texture (looks only: the
    /// road under them races as before).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub paint: Vec<Paint>,
    /// Stretches of the lap road drawn as a retail course's own road
    /// (looks only: the road under them races as before).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub looks: Vec<RoadLook>,
    /// The track's designs: named, reusable descriptions of how a road is
    /// drawn (working notes "2026-10-08-texture-mode-design").
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub designs: Vec<Design>,
    /// Where on the lap road each design is used.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub design_uses: Vec<DesignUse>,
    /// Editable AI racing line tuning and manual waypoints (`enemy_line/lineNN.bin`).
    #[serde(default, skip_serializing_if = "crate::ai_line::AiLineSettings::is_default")]
    pub ai_line: crate::ai_line::AiLineSettings,
    /// Venue atmosphere: skybox/background archive, fog, ambient lighting, and custom backdrop.
    #[serde(default, skip_serializing_if = "crate::atmosphere::VenueAtmosphere::is_default")]
    pub atmosphere: crate::atmosphere::VenueAtmosphere,
    /// Stage Studio configuration: volumes, spawners, gates, hazards, lighting, weather, and rules.
    #[serde(default, skip_serializing_if = "crate::stage_studio::StageStudio::is_default")]
    pub studio: crate::stage_studio::StageStudio,
}

/// A road design: the meshes of a road's cross-section, each with its own
/// material, drawn along a stretch of road in place of the generated road.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct Design {
    pub name: String,
    pub parts: Vec<DesignPart>,
}

impl Design {
    /// It draws the road's barriers itself (it has a shown barrier mesh).
    pub fn has_barriers(&self) -> bool {
        self.parts.iter().any(|p| p.barrier && !p.hidden)
    }
}

/// One mesh of a design: a line across the road's cross-section, swept
/// along the road, drawn with a material borrowed from a retail model.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct DesignPart {
    pub name: String,
    pub material: MaterialRef,
    /// The cross-section line, point to point.
    pub points: Vec<SectionPoint>,
    /// How each value of a point's `tail` changes per unit along the road
    /// (the textures' repeat along it).
    pub along: Vec<f32>,
    /// Another texture for a layer of the material, by layer (`None` or
    /// missing: the material's own).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub textures: Vec<Option<TextureRef>>,
    /// How a layer's texture is recoloured before it is drawn, by layer
    /// (`None` or missing: as it is). The source texture is not changed;
    /// the build bakes the adjusted one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub adjust: Vec<Option<Adjust>>,
    /// A mesh of the road's barrier: drawn only where the road edge it
    /// stands on has its rail, and where the design is used the generated
    /// energy barrier is not drawn.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub barrier: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
}

/// A recolouring of a texture, applied in this order: invert, turn the
/// hue, scale the saturation, contrast about mid grey, brightness, then
/// multiply by the tint. Alpha is kept.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize, Serialize)]
pub struct Adjust {
    /// Degrees round the colour wheel (−180…180).
    #[serde(default)]
    pub hue: f32,
    /// 0 grey … 1 as it is … 2 twice as strong.
    #[serde(default = "one")]
    pub saturation: f32,
    /// −1 black … 0 as it is … 1 white.
    #[serde(default)]
    pub brightness: f32,
    /// 0 flat grey … 1 as it is … 2.
    #[serde(default = "one")]
    pub contrast: f32,
    /// Multiplied in (white: none).
    #[serde(default = "white")]
    pub tint: [u8; 3],
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub invert: bool,
}

fn one() -> f32 {
    1.0
}
fn white() -> [u8; 3] {
    [255; 3]
}

impl Default for Adjust {
    fn default() -> Self {
        Adjust { hue: 0.0, saturation: 1.0, brightness: 0.0, contrast: 1.0, tint: [255; 3], invert: false }
    }
}

impl Adjust {
    /// `adjust` when it changes anything.
    pub fn some(adjust: Option<&Adjust>) -> Option<&Adjust> {
        adjust.filter(|a| !a.is_identity())
    }

    /// Nothing is changed.
    pub fn is_identity(&self) -> bool {
        *self == Adjust::default()
    }

    /// Every value is a number within its range.
    pub fn is_sound(&self) -> bool {
        (-180.0..=180.0).contains(&self.hue) && (0.0..=2.0).contains(&self.saturation) && (-1.0..=1.0).contains(&self.brightness) && (0.0..=2.0).contains(&self.contrast)
    }

    /// One pixel's colour, adjusted.
    pub fn colour(&self, rgb: [u8; 3]) -> [u8; 3] {
        let mut c = rgb.map(|v| f32::from(if self.invert { 255 - v } else { v }) / 255.0);
        if self.hue != 0.0 || self.saturation != 1.0 {
            // Hue, saturation, value and back.
            let (max, min) = (c[0].max(c[1]).max(c[2]), c[0].min(c[1]).min(c[2]));
            let spread = max - min;
            let mut hue = if spread < 1e-6 {
                0.0
            } else if max == c[0] {
                ((c[1] - c[2]) / spread).rem_euclid(6.0)
            } else if max == c[1] {
                (c[2] - c[0]) / spread + 2.0
            } else {
                (c[0] - c[1]) / spread + 4.0
            };
            hue = (hue + self.hue / 60.0).rem_euclid(6.0);
            let saturation = (if max > 1e-6 { spread / max } else { 0.0 } * self.saturation).clamp(0.0, 1.0);
            let chroma = max * saturation;
            let x = chroma * (1.0 - (hue.rem_euclid(2.0) - 1.0).abs());
            let base = max - chroma;
            let (r, g, b) = match hue as u32 {
                0 => (chroma, x, 0.0),
                1 => (x, chroma, 0.0),
                2 => (0.0, chroma, x),
                3 => (0.0, x, chroma),
                4 => (x, 0.0, chroma),
                _ => (chroma, 0.0, x),
            };
            c = [r + base, g + base, b + base];
        }
        std::array::from_fn(|k| {
            let v = ((c[k] - 0.5) * self.contrast + 0.5 + self.brightness) * f32::from(self.tint[k]) / 255.0;
            (v.clamp(0.0, 1.0) * 255.0).round() as u8
        })
    }

    /// Adjust straight RGBA8 pixels in place (alpha is kept).
    pub fn apply(&self, rgba: &mut [u8]) {
        if self.is_identity() {
            return;
        }
        for pixel in rgba.as_chunks_mut::<4>().0 {
            let [r, g, b] = self.colour([pixel[0], pixel[1], pixel[2]]);
            (pixel[0], pixel[1], pixel[2]) = (r, g, b);
        }
    }
}

impl DesignPart {
    /// The adjustment of layer `layer`'s texture, when it changes anything.
    pub fn adjustment(&self, layer: usize) -> Option<&Adjust> {
        self.adjust.get(layer)?.as_ref().filter(|a| !a.is_identity())
    }

    /// Set layer `layer`'s adjustment (one that changes nothing clears it).
    pub fn set_adjustment(&mut self, layer: usize, adjust: Adjust) {
        if self.adjust.len() <= layer {
            self.adjust.resize(layer + 1, None);
        }
        self.adjust[layer] = (!adjust.is_identity()).then_some(adjust);
        while self.adjust.last() == Some(&None) {
            self.adjust.pop();
        }
    }

    /// Where the texture coordinates start in a point's `tail` (the
    /// five-value form has a colour first).
    fn uv_at(&self) -> usize {
        usize::from(self.along.len() == 5)
    }

    /// Where the mesh lies across the road: its middle and its width, in
    /// road widths.
    pub fn span(&self) -> (f32, f32) {
        let (low, high) = self.points.iter().fold((f32::MAX, f32::MIN), |(l, h), p| (l.min(p.across), h.max(p.across)));
        ((low + high) / 2.0, high - low)
    }

    /// Move the mesh so its middle is at `centre` and make it `width` wide
    /// (road widths; an upright mesh has no width to change).
    pub fn place(&mut self, centre: f32, width: f32) {
        let (was, wide) = self.span();
        let scale = if wide > 1e-6 && width > 1e-6 { width / wide } else { 1.0 };
        for point in &mut self.points {
            point.across = centre + (point.across - was) * scale;
        }
    }

    /// Lift the whole mesh `by` units (down when negative).
    pub fn raise(&mut self, by: f32) {
        for point in &mut self.points {
            point.above += by;
        }
    }

    /// The units of road one repeat of the textures covers along it
    /// (`None`: they do not run along the road).
    pub fn tile_along(&self) -> Option<f32> {
        let fastest = self.along.iter().skip(self.uv_at()).fold(0.0f32, |m, v| m.max(v.abs()));
        (fastest > 1e-9).then_some(1.0 / fastest)
    }

    /// Make one repeat cover `units` of road along it (every layer keeps
    /// its pace against the others).
    pub fn set_tile_along(&mut self, units: f32) {
        let Some(was) = self.tile_along().filter(|_| units > 1e-6) else { return };
        let at = self.uv_at();
        for value in self.along.iter_mut().skip(at) {
            *value *= was / units;
        }
    }

    /// How many times the first layer's texture repeats from one side of
    /// the mesh to the other (`None`: it does not run across).
    pub fn repeats_across(&self) -> Option<f32> {
        let at = self.uv_at();
        let (first, last) = (self.points.first()?, self.points.last()?);
        let run = (last.tail.get(at)? - first.tail.get(at)?).hypot(last.tail.get(at + 1)? - first.tail.get(at + 1)?);
        (run > 1e-6).then_some(run)
    }

    /// Make the textures repeat `times` across the mesh (every layer by the
    /// same factor, about the mesh's first point).
    pub fn set_repeats_across(&mut self, times: f32) {
        let Some(was) = self.repeats_across().filter(|_| times > 1e-6) else { return };
        let at = self.uv_at();
        let origin = self.points[0].tail.clone();
        for point in &mut self.points {
            for (k, value) in point.tail.iter_mut().enumerate().skip(at) {
                *value = origin[k] + (*value - origin[k]) * times / was;
            }
        }
    }

    /// What this mesh is, from where it lies in the cross-section: "Driving
    /// surface", "Underside", "Left edge trim", "Right side wall", "Centre
    /// line", "Left lane line" … (left and right as the driver sees them;
    /// `across` counts toward the driver's left).
    pub fn describe(&self) -> String {
        let fold = |f: fn(&SectionPoint) -> f32| self.points.iter().fold((f32::MAX, f32::MIN), |(l, h), p| (l.min(f(p)), h.max(f(p))));
        let ((low, high), (bottom, top)) = (fold(|p| p.across), fold(|p| p.above));
        let (width, tall, middle) = (high - low, top - bottom, (low + high) / 2.0);
        let side = if middle > 0.03 {
            "Left "
        } else if middle < -0.03 {
            "Right "
        } else {
            ""
        };
        let named = |what: &str| {
            let name = format!("{side}{what}");
            let mut letters = name.chars();
            letters.next().map_or(String::new(), |first| first.to_uppercase().chain(letters).collect())
        };
        if width >= 0.5 && tall < 0.6 {
            return if top < -0.3 { "Underside".into() } else { "Driving surface".into() };
        }
        if tall >= 0.3 && tall > width * 40.0 * 0.2 {
            // Upright: a wall when it reaches below the road, else a kerb.
            return named(if bottom < -0.4 { "side wall" } else if middle.abs() > 0.3 { "edge trim" } else { "divider" });
        }
        if width < 0.06 {
            return if side.is_empty() { "Centre line".into() } else { named("lane line") };
        }
        if middle.abs() > 0.3 {
            return named(if top < -0.3 { "underside strip" } else { "edge strip" });
        }
        if side.is_empty() { "Middle strip".into() } else { named("strip") }
    }
}

/// The material of submesh `submesh` of model `model` in stage `stage`'s
/// GMA (with its textures).
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct MaterialRef {
    pub stage: u8,
    pub model: String,
    pub submesh: usize,
}

/// A point of a part's cross-section line: `across` the road in road
/// widths (0 the centre, ±0.5 the edges, counted in a right-handed frame of
/// right, up, forward), `above` it in units, the surface normal there in
/// that frame, and the rest of the vertex as the material's form has it
/// (texture coordinates; a colour's bits).
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct SectionPoint {
    pub across: f32,
    pub above: f32,
    pub normal: [f32; 3],
    pub tail: Vec<f32>,
}

/// Design `design` (by name) drawn on the lap road from `from` to `to`.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct DesignUse {
    pub design: String,
    pub from: f32,
    pub to: f32,
    /// A recolouring of every texture of the design on this stretch only
    /// (after each mesh's own adjustment).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub adjust: Option<Adjust>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
}


/// A stretch of the lap road drawn with a retail road's own models
/// (surface, trim, walls, lines) in place of the generated road: the
/// course `stage`'s road from lap distance `source_from` to `source_to` of
/// its own lap (`source_to` may run past its start line), laid from `at`
/// along this lap. See [`crate::look`].
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct RoadLook {
    pub stage: u8,
    pub source_from: f32,
    pub source_to: f32,
    pub at: f32,
    /// How long it is on this lap (default: as long as the retail stretch).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub laid: Option<f32>,
    /// Where places of the retail stretch come to lie, as shares of its
    /// length and of the length laid, both rising (default: evenly).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub marks: Vec<[f32; 2]>,
    /// Laid back to front: the retail stretch's end at `at` (a road joined
    /// or raced the other way round keeps its look).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub reversed: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
}

impl RoadLook {
    /// The lap distances it covers.
    pub fn span(&self) -> (f32, f32) {
        (self.at, self.at + self.length())
    }

    pub fn length(&self) -> f32 {
        self.laid.unwrap_or(self.source_to - self.source_from)
    }

    /// What place of its course's lap lies at distance `d` of this road.
    pub fn source_at(&self, d: f32) -> f32 {
        let laid = ((d - self.at) / self.length().max(1e-3)).clamp(0.0, 1.0);
        self.source_from + along_marks(&self.marks, if self.reversed { 1.0 - laid } else { laid }, 1) * (self.source_to - self.source_from)
    }

    /// Retail units for each unit of this road.
    fn stretch(&self) -> f32 {
        (self.source_to - self.source_from) / self.length().max(1e-3)
    }

    /// This look on its road turned end for end (`length` the road's).
    pub fn turned(&self, length: f32) -> RoadLook {
        RoadLook { at: length - self.span().1, reversed: !self.reversed, ..self.clone() }
    }

    /// Cut at `edge` (a distance on its road, inside its span): the part
    /// before it and the part from it on, each with its share of the
    /// retail stretch.
    pub fn split(&self, edge: f32) -> (RoadLook, RoadLook) {
        let part = (edge - self.at).clamp(0.0, self.length());
        let (mut first, mut second) = (self.clone(), self.clone());
        second.at = edge;
        if self.laid.is_some() {
            first.laid = Some(part);
            second.laid = Some(self.length() - part);
        }
        let mut part = part * self.stretch();
        if !self.marks.is_empty() {
            // The cut as shares of the stretch and of the length laid, from
            // the stretch's start.
            let laid = (edge - self.at) / self.length().max(1e-3);
            let laid = (if self.reversed { 1.0 - laid } else { laid }).clamp(0.0, 1.0);
            let own = along_marks(&self.marks, laid, 1);
            let whole = self.source_to - self.source_from;
            part = if self.reversed { 1.0 - own } else { own } * whole;
            let low = self.marks.iter().filter(|m| m[1] < laid - 1e-4).map(|m| [m[0] / own, m[1] / laid]).collect();
            let high = self.marks.iter().filter(|m| m[1] > laid + 1e-4).map(|m| [(m[0] - own) / (1.0 - own), (m[1] - laid) / (1.0 - laid)]).collect();
            (first.marks, second.marks) = if self.reversed { (high, low) } else { (low, high) };
        }
        if self.reversed {
            // Laid backwards: the part before the cut is the stretch's end.
            first.source_from = self.source_to - part;
            second.source_to = self.source_to - part;
        } else {
            first.source_to = self.source_from + part;
            second.source_from = self.source_from + part;
        }
        (first, second)
    }
}

/// `value`, a share on side `side` of `marks` (see [`RoadLook::marks`]), on
/// their other side.
pub(crate) fn along_marks(marks: &[[f32; 2]], value: f32, side: usize) -> f32 {
    let i = marks.partition_point(|m| m[side] <= value);
    let (a, b) = (i.checked_sub(1).map_or([0.0; 2], |i| marks[i]), marks.get(i).copied().unwrap_or([1.0; 2]));
    let share = ((value - a[side]) / (b[side] - a[side]).max(1e-6)).clamp(0.0, 1.0);
    a[1 - side] + (b[1 - side] - a[1 - side]) * share
}

/// What is left of `from`–`to` when `cut_from`–`cut_to` is taken out: the
/// part before and the part after, each only when it is `least` or longer.
fn outside(from: f32, to: f32, cut_from: f32, cut_to: f32, least: f32) -> Vec<(f32, f32)> {
    if to <= cut_from || cut_to <= from {
        return vec![(from, to)];
    }
    [(from, cut_from), (cut_to, to)].into_iter().filter(|(a, b)| b - a >= least).collect()
}

/// Cut every look that lies across `edge` in two there (each part 20
/// units or more; a shorter end stays with the longer part, which then
/// reaches a little over the cut).
pub fn split_looks(looks: &mut Vec<RoadLook>, edge: f32) {
    let mut out = Vec::with_capacity(looks.len() + 1);
    for look in looks.drain(..) {
        let (from, to) = look.span();
        if edge - from >= 20.0 && to - edge >= 20.0 {
            let (a, b) = look.split(edge);
            out.extend([a, b]);
        } else {
            out.push(look);
        }
    }
    *looks = out;
}


/// An area of the lap road drawn with its own texture, as a retail road
/// model's extra submeshes are (its own material over part of the road):
/// `from`..`to` along the lap, `left`..`right` across it (−1 the left edge
/// … +1 the right edge).
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct Paint {
    pub from: f32,
    pub to: f32,
    pub left: f32,
    pub right: f32,
    pub texture: TextureRef,
    /// World units per texture repeat, `[across, along]` (default: the
    /// area's width both ways).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tile: Option<[f32; 2]>,
    /// A recolouring of the texture on this area only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub adjust: Option<Adjust>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
}

/// How far a painted area is drawn above the road it lies on.
pub const PAINT_LIFT: f32 = 0.3;

fn is_zero(value: &usize) -> bool {
    *value == 0
}

/// A road that is not the lap road: plain road with both barriers, with two
/// ends unless `closed`.
#[derive(Debug, Clone, PartialEq, Default, Deserialize, Serialize)]
pub struct Road {
    pub points: Vec<LayoutPoint>,
    /// Joined into a loop.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub closed: bool,
    /// Road width (default: the layout's `width`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<f32>,
    /// Kept but not built (the editor's Hide).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
    /// Its end is the goal: it leaves the closed lap, and a race ends there
    /// (see [`crate::goal`]).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub goal: bool,
    /// Laid as solid ground where it lies: driven like any road, but fixed
    /// collision that the game does not follow, without rails. It is no
    /// part of the lap and never bridged in.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ground: bool,
    /// Solid ground only: it moves while a race runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub motion: Option<crate::motion::Motion>,
    /// What lies on this road, by distance from its first point: a piece
    /// cut from the lap road keeps its pads, tubes, rails and profiles
    /// here, and [`Layout::drivable`] races them.
    #[serde(default, skip_serializing_if = "RoadItems::is_empty")]
    pub items: RoadItems,
}

/// The items of one road (a free road's own; or the lap road's, gathered).
#[derive(Debug, Clone, PartialEq, Default, Deserialize, Serialize)]
pub struct RoadItems {
    #[serde(default)]
    pub effects: crate::generate::Effects,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sections: Vec<crate::generate::ShapeSection>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rails: Vec<crate::generate::RailSection>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub profiles: Vec<crate::generate::ProfileSection>,
    /// Stretches drawn as a retail road ([`RoadLook`]); unlike the other
    /// items a look turns with its road and is cut with it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub looks: Vec<RoadLook>,
}

impl RoadItems {
    pub fn is_empty(&self) -> bool {
        self.len() == 0 && self.looks.is_empty()
    }

    /// Whether there are items that cannot be turned or cut (any but looks).
    pub fn has_fixed(&self) -> bool {
        !self.spans().is_empty()
    }

    /// The items that cannot be turned or cut: all but the looks.
    pub fn len(&self) -> usize {
        self.effects.dash.len() + self.effects.recover.len() + self.effects.surfaces.len() + self.sections.len() + self.rails.len() + self.profiles.len()
    }

    /// Put every distance through `map`.
    pub fn remap(&mut self, map: impl Fn(f32) -> f32) {
        for d in &mut self.effects.dash {
            d.at = map(d.at);
        }
        for r in &mut self.effects.recover {
            (r.from, r.to) = (map(r.from), map(r.to));
        }
        for p in &mut self.effects.surfaces {
            (p.from, p.to) = (map(p.from), map(p.to));
        }
        for s in &mut self.sections {
            (s.from, s.to) = (map(s.from), map(s.to));
        }
        for r in &mut self.rails {
            (r.from, r.to) = (map(r.from), map(r.to));
        }
        for p in &mut self.profiles {
            (p.from, p.to) = (map(p.from), map(p.to));
        }
        for look in &mut self.looks {
            look.at = map(look.at);
        }
    }

    /// Only the looks, each turned end for end on a road `length` long.
    pub fn turned_looks(&self, length: f32) -> RoadItems {
        RoadItems { looks: self.looks.iter().map(|look| look.turned(length)).collect(), ..RoadItems::default() }
    }

    /// Take out the items for which `leaves(from, to)` holds.
    pub fn take(&mut self, leaves: impl Fn(f32, f32) -> bool) -> RoadItems {
        fn split<T>(list: &mut Vec<T>, goes: impl Fn(&T) -> bool) -> Vec<T> {
            let (out, keep): (Vec<T>, Vec<T>) = std::mem::take(list).into_iter().partition(goes);
            *list = keep;
            out
        }
        RoadItems {
            effects: crate::generate::Effects {
                dash: split(&mut self.effects.dash, |d| leaves(d.at, d.at)),
                recover: split(&mut self.effects.recover, |r| leaves(r.from, r.to)),
                surfaces: split(&mut self.effects.surfaces, |p| leaves(p.from, p.to)),
            },
            sections: split(&mut self.sections, |s| leaves(s.from, s.to)),
            rails: split(&mut self.rails, |r| leaves(r.from, r.to)),
            profiles: split(&mut self.profiles, |p| leaves(p.from, p.to)),
            // (A look is cut at the edge before this; a short end goes
            // with the side its middle is on.)
            looks: split(&mut self.looks, |l| {
                let middle = (l.span().0 + l.span().1) / 2.0;
                leaves(middle, middle)
            }),
        }
    }

    pub fn append(&mut self, mut other: RoadItems) {
        self.effects.dash.append(&mut other.effects.dash);
        self.effects.recover.append(&mut other.effects.recover);
        self.effects.surfaces.append(&mut other.effects.surfaces);
        self.sections.append(&mut other.sections);
        self.rails.append(&mut other.rails);
        self.profiles.append(&mut other.profiles);
        self.looks.append(&mut other.looks);
    }

    /// Every item's span (the looks' are not among them: a look is cut
    /// with its road).
    pub fn spans(&self) -> Vec<(f32, f32)> {
        let e = &self.effects;
        (e.dash.iter().map(|d| (d.at, d.at)))
            .chain(e.recover.iter().map(|r| (r.from, r.to)))
            .chain(e.surfaces.iter().map(|p| (p.from, p.to)))
            .chain(self.sections.iter().map(|s| (s.from, s.to)))
            .chain(self.rails.iter().map(|r| (r.from, r.to)))
            .chain(self.profiles.iter().map(|p| (p.from, p.to)))
            .collect()
    }
}

/// A distance carried from one measure of a run of control points to
/// another: `from` and `to` are the same points' distances in each; the
/// place between two points is kept in proportion.
pub fn carry(d: f64, from: &[f64], to: &[f64]) -> f64 {
    let n = from.len().min(to.len());
    if n == 0 {
        return d;
    }
    if n == 1 {
        return to[0] + (d - from[0]);
    }
    let span = from[..n].partition_point(|&at| at <= d).clamp(1, n - 1) - 1;
    let length = from[span + 1] - from[span];
    let part = if length.abs() < 1e-9 { 0.0 } else { (d - from[span]) / length };
    to[span] + part * (to[span + 1] - to[span])
}

impl Layout {
    /// The lap road's own items, taken out (branches stay).
    pub(crate) fn take_lap_items(&mut self, leaves: impl Fn(f32, f32) -> bool) -> RoadItems {
        let mut all = RoadItems { effects: std::mem::take(&mut self.effects), sections: std::mem::take(&mut self.sections), rails: std::mem::take(&mut self.rails), profiles: std::mem::take(&mut self.profiles), looks: std::mem::take(&mut self.looks) };
        let out = all.take(leaves);
        (self.effects, self.sections, self.rails, self.profiles, self.looks) = (all.effects, all.sections, all.rails, all.profiles, all.looks);
        out
    }

    /// Put `items` among the lap road's own.
    pub(crate) fn add_lap_items(&mut self, mut items: RoadItems) {
        self.effects.dash.append(&mut items.effects.dash);
        self.effects.recover.append(&mut items.effects.recover);
        self.effects.surfaces.append(&mut items.effects.surfaces);
        self.sections.append(&mut items.sections);
        self.rails.append(&mut items.rails);
        self.profiles.append(&mut items.profiles);
        self.looks.append(&mut items.looks);
    }
}


/// One retail model placed in a course: model `model` of stage `stNN`
/// `stage`, its pivot (the centre of its bottom: the middle of its bounding
/// box across, its lowest point up) at `position`, turned `yaw` degrees about
/// +y and scaled by `scale`.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct PlacedModel {
    /// Source course id (the `stNN` stage it comes from).
    pub stage: u8,
    /// Its name in that stage's GMA, or in the archive of its venue.
    pub model: String,
    pub position: [f32; 3],
    /// Turn about +y, degrees.
    #[serde(default)]
    pub yaw: f32,
    /// Tilt vertically about local +x, degrees.
    #[serde(default, skip_serializing_if = "is_zero_f32")]
    pub pitch: f32,
    /// Roll about local +z, degrees.
    #[serde(default, skip_serializing_if = "is_zero_f32")]
    pub roll: f32,
    #[serde(default = "default_scale")]
    pub scale: f32,
    /// Optional non-uniform per-axis scale `[x, y, z]`; overrides uniform `scale` when set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale_xyz: Option<[f32; 3]>,
    /// Decomp object behavior flags (solid, landmine, billboard, UV scroll, laps, triggers).
    #[serde(default, skip_serializing_if = "crate::stage_studio::ObjectBehavior::is_default")]
    pub behavior: crate::stage_studio::ObjectBehavior,
    /// Kept but not built (the editor's Hide).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
}

impl PlacedModel {
    /// Effective `[x, y, z]` scale (non-uniform `scale_xyz` if set, else uniform `[scale; 3]`).
    pub fn effective_scale(&self) -> [f32; 3] {
        self.scale_xyz.unwrap_or([self.scale; 3])
    }
}

/// A road or barrier texture: a PNG (path relative to the layout file) or
/// texture `texture` of retail stage TPL `stNN` `stage`.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(untagged)]
pub enum TextureRef {
    Png(String),
    Retail { stage: u8, texture: u16 },
}

impl TextureRef {
    pub fn png(&self) -> Option<&str> {
        match self {
            TextureRef::Png(path) => Some(path),
            TextureRef::Retail { .. } => None,
        }
    }
}

/// Highest stage id a retail model can come from.
pub const MAX_STAGE: u8 = 50;

/// One scenery model: a `.glb` (path relative to the layout file) scaled by
/// `scale`, turned `yaw` degrees about +y and moved to `position`.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct Scenery {
    pub model: String,
    pub position: [f32; 3],
    #[serde(default)]
    pub yaw: f32,
    /// Tilt vertically about local +x, degrees.
    #[serde(default, skip_serializing_if = "is_zero_f32")]
    pub pitch: f32,
    /// Roll about local +z, degrees.
    #[serde(default, skip_serializing_if = "is_zero_f32")]
    pub roll: f32,
    #[serde(default = "default_scale")]
    pub scale: f32,
    /// Optional non-uniform per-axis scale `[x, y, z]`; overrides uniform `scale` when set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale_xyz: Option<[f32; 3]>,
    /// Bake triangle collision (`CourseMesh`) into the track's static collision when building.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub bake_collision: bool,
    /// Decomp object behavior flags.
    #[serde(default, skip_serializing_if = "crate::stage_studio::ObjectBehavior::is_default")]
    pub behavior: crate::stage_studio::ObjectBehavior,
}

impl Scenery {
    /// Effective `[x, y, z]` scale (non-uniform `scale_xyz` if set, else uniform `[scale; 3]`).
    pub fn effective_scale(&self) -> [f32; 3] {
        self.scale_xyz.unwrap_or([self.scale; 3])
    }
}

fn is_zero_f32(v: &f32) -> bool {
    *v == 0.0
}

fn default_scale() -> f32 {
    1.0
}

/// Default world units one barrier-texture repeat covers along the barrier.
pub const DEFAULT_BARRIER_TILE: f32 = 64.0;

/// Largest bank at a control point, in degrees either way: twenty whole
/// rolls. Only a check against mistyped numbers.
pub const MAX_BANK: f32 = 7200.0;

/// Fastest roll the owner raced comfortably: 360° over 1600 units
/// (rung 3g; 360° over 800 was too tight).
pub const MAX_ROLL_PER_100: f32 = 22.5;

/// How the closed centreline passes through the control points.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum SplineKind {
    /// Periodic cubic spline with chord-length knots: continuous curvature
    /// (C2), so turns build up smoothly through the points.
    #[default]
    Cubic,
    /// Periodic uniform Catmull-Rom (C1; Rung 3h layouts).
    CatmullRom,
}

fn default_width() -> f32 {
    96.0
}
fn default_node_spacing() -> f32 {
    50.0
}
fn default_key_spacing() -> f32 {
    32.0
}

/// Largest |x|, |y| or |z| of a control point. Generated tracks are far
/// smaller; the bound keeps a mistyped or runaway coordinate from making
/// generation take minutes (its cost grows with the square of the lap).
pub const MAX_COORDINATE: f32 = 50_000.0;
/// Longest lap generated (retail laps are about 5,000–15,000 units).
pub const MAX_LAP: f64 = 100_000.0;

/// Road kept behind the start line for the starting grid (30 machines,
/// 12.9 apart from 19 behind the line; see [`Layout::check_grid_start`]).
pub const GRID_APRON: f64 = 450.0;

/// Most keys in one curve channel: the most raced (179, race b20, lap
/// 5,719). No retail channel has more than 117 (course 42). A conservative
/// bound, not a located limit: more keys have never been raced.
pub const MAX_CURVE_KEYS: usize = 180;

/// Length of the jump plate `jump_at_ends` puts before a gap.
pub const JUMP_PLATE: f32 = 70.0;
/// The longest gap raced across so far (with a jump plate, to a road level or lower).
pub const MAX_RACED_GAP: f32 = 270.0;

/// Spline samples per span for the arc-length table.
const TABLE_STEPS: usize = 256;

pub(crate) struct Spline<'a> {
    points: &'a [LayoutPoint],
    /// Cubic only: knot interval of each span and second derivatives at
    /// each point, per coordinate (x, y, z, bank).
    cubic: Option<(Vec<f64>, Vec<[f64; 4]>)>,
    /// Two ends: the last point is not joined to the first.
    open: bool,
}

/// Second derivatives of the natural cubic spline (zero at both ends)
/// through `p` with knot intervals `h` (`p.len() - 1` of them).
fn natural_second_derivatives(p: &[[f64; 4]], h: &[f64]) -> Vec<[f64; 4]> {
    let n = p.len();
    let mut m = vec![[0.0f64; 4]; n];
    if n < 3 {
        return m;
    }
    // Thomas algorithm over the interior points 1..n-1.
    let inner = n - 2;
    let mut upper = vec![0.0f64; inner];
    let mut rhs = vec![[0.0f64; 4]; inner];
    for j in 0..inner {
        let i = j + 1;
        let diagonal = 2.0 * (h[i - 1] + h[i]);
        let d: [f64; 4] = std::array::from_fn(|k| 6.0 * ((p[i + 1][k] - p[i][k]) / h[i] - (p[i][k] - p[i - 1][k]) / h[i - 1]));
        if j == 0 {
            upper[j] = h[i] / diagonal;
            rhs[j] = d.map(|v| v / diagonal);
        } else {
            let pivot = diagonal - h[i - 1] * upper[j - 1];
            upper[j] = h[i] / pivot;
            rhs[j] = std::array::from_fn(|k| (d[k] - h[i - 1] * rhs[j - 1][k]) / pivot);
        }
    }
    for j in (0..inner).rev() {
        let next = m[j + 2];
        m[j + 1] = std::array::from_fn(|k| rhs[j][k] - upper[j] * next[k]);
    }
    m
}

/// Solve the periodic cubic-spline system for second derivatives `m`:
/// `h[i-1] m[i-1] + 2 (h[i-1] + h[i]) m[i] + h[i] m[i+1]
///  = 6 ((p[i+1] - p[i]) / h[i] - (p[i] - p[i-1]) / h[i-1])`, indices cyclic.
///
/// Uses an O(n) Sherman-Morrison + Thomas cyclic tridiagonal solver (the
/// system is strictly diagonally dominant since `2(h[i-1] + h[i]) > h[i-1] + h[i]`).
fn periodic_second_derivatives(p: &[[f64; 4]], h: &[f64]) -> Vec<[f64; 4]> {
    let n = p.len();
    if n == 0 {
        return Vec::new();
    }
    if n == 1 {
        return vec![[0.0; 4]];
    }
    let rhs: Vec<[f64; 4]> = (0..n)
        .map(|i| {
            let prev = (i + n - 1) % n;
            let next = (i + 1) % n;
            std::array::from_fn(|k| {
                6.0 * ((p[next][k] - p[i][k]) / h[i] - (p[i][k] - p[prev][k]) / h[prev])
            })
        })
        .collect();
    if n == 2 {
        let denom = 3.0 * (h[0] + h[1]);
        if denom.abs() < f64::MIN_POSITIVE {
            return vec![[0.0; 4]; 2];
        }
        return vec![
            std::array::from_fn(|k| (2.0 * rhs[0][k] - rhs[1][k]) / denom),
            std::array::from_fn(|k| (2.0 * rhs[1][k] - rhs[0][k]) / denom),
        ];
    }

    // Decompose A = T + u v^T with gamma = -b[0]:
    // u = [gamma, 0, ..., 0, c[n-1]], v = [1, 0, ..., 0, a[0] / gamma].
    let a0 = h[n - 1];
    let cn = h[n - 1];
    let mut diag: Vec<f64> = (0..n)
        .map(|i| 2.0 * (h[(i + n - 1) % n] + h[i]))
        .collect();
    let gamma = -diag[0];
    let v_last = a0 / gamma;
    diag[0] -= gamma; // = 2 * b[0]
    diag[n - 1] -= cn * v_last;

    // Forward Thomas sweep solving T y = rhs (4 channels) and T z = u (1 channel).
    let mut upper = vec![0.0f64; n];
    let mut y = vec![[0.0f64; 4]; n];
    let mut z = vec![0.0f64; n];

    upper[0] = h[0] / diag[0];
    y[0] = rhs[0].map(|val| val / diag[0]);
    z[0] = gamma / diag[0];

    for i in 1..n {
        let lower = h[i - 1];
        let pivot = diag[i] - lower * upper[i - 1];
        if i + 1 < n {
            upper[i] = h[i] / pivot;
        }
        let u_i = if i + 1 == n { cn } else { 0.0 };
        y[i] = std::array::from_fn(|k| (rhs[i][k] - lower * y[i - 1][k]) / pivot);
        z[i] = (u_i - lower * z[i - 1]) / pivot;
    }

    // Back-substitution for y and z.
    for i in (0..n - 1).rev() {
        let u_i = upper[i];
        let next_y = y[i + 1];
        for k in 0..4 {
            y[i][k] -= u_i * next_y[k];
        }
        z[i] -= u_i * z[i + 1];
    }

    // Sherman-Morrison combine: m = y - ((v^T y) / (1 + v^T z)) * z.
    let denom = 1.0 + z[0] + v_last * z[n - 1];
    let factor: [f64; 4] = std::array::from_fn(|k| (y[0][k] + v_last * y[n - 1][k]) / denom);
    (0..n)
        .map(|i| std::array::from_fn(|k| y[i][k] - factor[k] * z[i]))
        .collect()
}

impl<'a> Spline<'a> {
    pub(crate) fn new(points: &'a [LayoutPoint], kind: SplineKind) -> Self {
        Self::with_ends(points, kind, false)
    }

    /// The centreline through `points`: a loop, or with two ends when
    /// `open` (natural cubic; Catmull-Rom with a phantom point mirrored
    /// through each end).
    pub(crate) fn with_ends(points: &'a [LayoutPoint], kind: SplineKind, open: bool) -> Self {
        let cubic = (kind == SplineKind::Cubic).then(|| {
            let p: Vec<[f64; 4]> = points.iter().map(|q| [q.x, q.y, q.z, q.bank].map(f64::from)).collect();
            let n = p.len();
            let h: Vec<f64> = (0..if open { n.saturating_sub(1) } else { n })
                .map(|i| {
                    let (a, b) = (p[i], p[(i + 1) % n]);
                    ((0..3).map(|k| (b[k] - a[k]).powi(2)).sum::<f64>()).sqrt().max(1.0)
                })
                .collect();
            let m = if open { natural_second_derivatives(&p, &h) } else { periodic_second_derivatives(&p, &h) };
            (h, m)
        });
        Self { points, cubic, open }
    }

    /// Spans of the centreline (one per point of a loop, one fewer with ends).
    pub(crate) fn spans(&self) -> usize {
        if self.open { self.points.len().saturating_sub(1) } else { self.points.len() }
    }

    fn point(&self, index: isize) -> [f64; 4] {
        let n = self.points.len() as isize;
        let at = |i: isize| {
            let p = self.points[i as usize];
            [p.x, p.y, p.z, p.bank].map(f64::from)
        };
        if self.open && n >= 2 && index < 0 {
            let (a, b) = (at(0), at(1));
            return std::array::from_fn(|k| 2.0 * a[k] - b[k]);
        }
        if self.open && n >= 2 && index >= n {
            let (a, b) = (at(n - 1), at(n - 2));
            return std::array::from_fn(|k| 2.0 * a[k] - b[k]);
        }
        at(index.rem_euclid(n))
    }

    /// Position (x, y, z, bank) and its derivative at spline parameter `u`
    /// (span `floor(u)`, periodic).
    pub(crate) fn eval(&self, u: f64) -> ([f64; 4], [f64; 4]) {
        let (span, f) = if self.open {
            // Clamped to the ends; the last point is the end of the last span.
            let last = self.spans().max(1) as f64;
            let u = u.clamp(0.0, last);
            let span = u.floor().min(last - 1.0);
            (span, u - span)
        } else {
            let span = u.floor();
            (span, u - span)
        };
        let i = span as isize;
        if let Some((h, m)) = &self.cubic {
            let n = self.points.len() as isize;
            let (a, b) = (i.rem_euclid(n) as usize, (i + 1).rem_euclid(n) as usize);
            let (p0, p1) = (self.point(i), self.point(i + 1));
            let h = h[a];
            let t = f * h;
            let value = std::array::from_fn(|k| {
                let (m0, m1) = (m[a][k], m[b][k]);
                m0 * (h - t).powi(3) / (6.0 * h) + m1 * t.powi(3) / (6.0 * h) + (p0[k] / h - m0 * h / 6.0) * (h - t) + (p1[k] / h - m1 * h / 6.0) * t
            });
            // d/du = h d/dt.
            let slope = std::array::from_fn(|k| {
                let (m0, m1) = (m[a][k], m[b][k]);
                h * (-m0 * (h - t).powi(2) / (2.0 * h) + m1 * t * t / (2.0 * h) - (p0[k] / h - m0 * h / 6.0) + (p1[k] / h - m1 * h / 6.0))
            });
            return (value, slope);
        }
        let [p0, p1, p2, p3] = [i - 1, i, i + 1, i + 2].map(|k| self.point(k));
        let value = std::array::from_fn(|k| {
            let (a, b, c, d) = (p0[k], p1[k], p2[k], p3[k]);
            0.5 * (2.0 * b + (-a + c) * f + (2.0 * a - 5.0 * b + 4.0 * c - d) * f * f + (-a + 3.0 * b - 3.0 * c + d) * f * f * f)
        });
        let slope = std::array::from_fn(|k| {
            let (a, b, c, d) = (p0[k], p1[k], p2[k], p3[k]);
            0.5 * ((-a + c) + 2.0 * (2.0 * a - 5.0 * b + 4.0 * c - d) * f + 3.0 * (-a + 3.0 * b - 3.0 * c + d) * f * f)
        });
        (value, slope)
    }
}

fn wrap_degrees(angle: f64) -> f64 {
    (angle + 180.0).rem_euclid(360.0) - 180.0
}

/// How serious a [`LayoutIssue`] is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    Error,
    Warning,
    Info,
}

/// One validation finding, for display.
#[derive(Debug, Clone, PartialEq)]
pub struct LayoutIssue {
    pub severity: Severity,
    pub message: String,
}

impl Layout {
    /// Take off the lap road, from `from` to `to`, the designs and the
    /// retail road looks it is drawn with; what lies further on stays. (The
    /// two are never drawn on one stretch: a build would draw both.)
    pub fn clear_road_look(&mut self, from: f32, to: f32) {
        let uses = std::mem::take(&mut self.design_uses);
        self.design_uses = uses
            .into_iter()
            .flat_map(|used| {
                let kept = if used.hidden { vec![(used.from, used.to)] } else { outside(used.from, used.to, from, to, 4.0) };
                kept.into_iter().map(move |(from, to)| DesignUse { from, to, ..used.clone() })
            })
            .collect();
        let looks = std::mem::take(&mut self.looks);
        self.looks = looks
            .into_iter()
            .flat_map(|look| {
                let (start, end) = look.span();
                let kept = if look.hidden { vec![(start, end)] } else { outside(start, end, from, to, 20.0) };
                kept.into_iter().map(move |(a, b)| look.split(a).1.split(b).0)
            })
            .collect();
    }

    /// What this track holds that the editor keeps and draws but no build
    /// writes into the game yet, in words for the user.
    pub fn preview_only(&self) -> Vec<&'static str> {
        let studio = &self.studio;
        let shown = || self.retail_scenery.iter().filter(|m| !m.hidden);
        [
            ("spotlights", !studio.spotlights.is_empty()),
            ("sun flares", !studio.sun_flares.is_empty()),
            ("rain and particles", studio.weather.rain_enabled || studio.weather.mote_preset != crate::stage_studio::MotePreset::None),
            ("track and racer lighting", studio.lighting.custom_enabled),
            ("solid objects and landmines", shown().any(|m| m.behavior.solid || m.behavior.landmine)),
            ("animation of .glb models", self.scenery.iter().any(|s| !s.behavior.is_default())),
        ]
        .into_iter()
        .filter_map(|(name, there)| there.then_some(name))
        .collect()
    }
}

impl Layout {
    /// A closed lap through `points` with nothing on it.
    pub fn bare(points: Vec<LayoutPoint>, width: f32) -> Layout {
        Layout {
            course: None,
            points,
            width,
            node_spacing: default_node_spacing(),
            key_spacing: default_key_spacing(),
            max_nodes: None,
            open: false,
            start: 0,
            fine: false,
            roads: Vec::new(),
            goal: None,
            way: None,
            jump_at_ends: false,
            gaps: Vec::new(),
            spline: SplineKind::default(),
            effects: Default::default(),
            sections: Vec::new(),
            rails: Vec::new(),
            profiles: Vec::new(),
            branches: Vec::new(),
            road_texture: None,
            road_texture_tile: None,
            barrier_texture: None,
            barrier_texture_tile: None,
            scenery: Vec::new(),
            retail_scenery: Vec::new(),
            paint: Vec::new(),
            looks: Vec::new(),
            designs: Vec::new(),
            design_uses: Vec::new(),
            ai_line: Default::default(),
            atmosphere: Default::default(),
            studio: Default::default(),
        }
    }

    /// This layout with `max_nodes` lowered to `node_cap`, as
    /// `generate-layout --slot` does for the destination slot.
    pub fn capped(&self, node_cap: Option<usize>) -> Layout {
        let mut layout = self.clone();
        if let Some(cap) = node_cap {
            layout.max_nodes = Some(layout.max_nodes.map_or(cap, |own| own.min(cap)));
        }
        layout
    }

    /// Every problem the editor shows, plus the generated track when one
    /// could be built. Errors block a build; warnings and info do not.
    pub fn validate(&self, node_cap: Option<usize>) -> (Vec<LayoutIssue>, Option<GeneratedTrack>) {
        let mut issues = Vec::new();
        let error = |message: String| LayoutIssue { severity: Severity::Error, message };
        issues.extend(self.asset_problems().into_iter().map(error));
        if let Err(problem) = self.check_grid_start() {
            issues.push(error(format!("{problem}.")));
        }
        if let Err(problem) = self.check() {
            issues.push(error(format!("This track can't be built: {problem}.")));
            return (issues, None);
        }
        if self.is_course_road() {
            return (issues, None);
        }
        // An incomplete track is raced with gaps (see `drivable`); the notes say how.
        let (drive, notes) = match self.drivable() {
            Ok(result) => result,
            Err(problem) => {
                issues.push(error(format!("This track can't be built: {problem}.")));
                return (issues, None);
            }
        };
        issues.extend(notes.into_iter().map(|message| LayoutIssue { severity: Severity::Warning, message }));
        let track = match drive.capped(node_cap).track() {
            Ok(track) => track,
            Err(_) if drive.way.is_some() && node_cap.is_some() && drive.track().is_ok() => {
                issues.push(error(format!("This course slot {}: too few for the lap and the road to the goal. Choose another slot under Build & Test: most have no such limit.", node_cap.map_or(String::new(), |cap| format!("allows {cap} pieces of road")))));
                return (issues, None);
            }
            Err(problem) => {
                issues.push(error(format!("This track can't be built: {problem}.")));
                return (issues, None);
            }
        };
        issues.extend(drive.goal_problems(&track).into_iter().map(error));
        if self.is_one_way() {
            issues.push(LayoutIssue { severity: Severity::Info, message: "One goal: the race is over after 1 lap. In the game choose Practice or VS Battle and set the laps to 1 (the Grand Prix and Time Attack always want 3).".into() });
        }
        // Gaps a machine does not get across (raced g8, rg1: 250–270 units
        // to a road level or lower is crossed; a far end 32 higher is not).
        {
            let caution = |what: String, gap: &crate::generate::GapSection, near: [f32; 3], far: [f32; 3]| {
                let (across, rise) = ((far[0] - near[0]).hypot(far[2] - near[2]), far[1] - near[1]);
                // (Down a cliff it is long, but what counts is how far across.)
                let long = if -rise > across { across } else { gap.to - gap.from };
                let why = if rise > 2.0 {
                    format!("its far end is {rise:.0} higher than where the road stops")
                } else if long > MAX_RACED_GAP {
                    format!("it is {long:.0} long (up to {MAX_RACED_GAP:.0} has been jumped)")
                } else {
                    return None;
                };
                Some(LayoutIssue { severity: Severity::Warning, message: format!("{what} is not likely to be jumped: {why}. Lower the far end, raise the near one, or shorten it.") })
            };
            for gap in drive.gaps.iter().filter(|gap| drive.way.is_none_or(|way| gap.to < way.lap)) {
                if let [near, far] = track.centre_positions(&[gap.from, gap.to])[..] {
                    issues.extend(caution(format!("The gap at {:.0}", gap.from), gap, near, far));
                }
            }
            for (k, branch) in track.branch_sections().iter().enumerate() {
                let Some(samples) = track.route_samples(k).filter(|_| !branch.gaps.is_empty()) else { continue };
                let at = |d: f32| samples.iter().min_by(|a, b| (a.distance - d).abs().total_cmp(&(b.distance - d).abs())).map(|s| s.centre);
                for gap in &branch.gaps {
                    if let (Some(near), Some(far)) = (at(gap.from), at(gap.to)) {
                        issues.extend(caution(format!("The gap on the branch road at {:.0} ({:.0} from its fork)", branch.from, gap.from), gap, near, far));
                    }
                }
            }
        }
        if self.open {
            // The editor draws an open lap road plain: no generated track.
            let cap = node_cap.map_or(String::new(), |cap| format!(" (slot limit {cap})"));
            issues.push(LayoutIssue { severity: Severity::Info, message: format!("Raced lap, gaps included: {:.0} units, {} nodes{cap}.", track.lap_length(), track.times.len() - 1) });
            return (issues, None);
        }
        // What is shown is the lap itself, without the road that leaves it.
        let track = match drive.way {
            Some(_) => {
                let mut lap = self.clone();
                lap.roads.iter_mut().for_each(|road| road.goal = false);
                match lap.drivable().and_then(|(lap, _)| lap.capped(node_cap).track()) {
                    Ok(lap) => lap,
                    Err(problem) => {
                        issues.push(error(format!("This track can't be built: {problem}.")));
                        return (issues, None);
                    }
                }
            }
            None => track,
        };
        if let Err(problem) = track.surface_polygons(&self.active().effects) {
            issues.push(error(format!("A boost pad, recover strip or surface can't be placed: {problem}.")));
        }
        let warning = |message: String| LayoutIssue { severity: Severity::Warning, message };
        let n = self.points.len();
        for i in 0..if self.open { n - 1 } else { n } {
            let (a, b) = (self.points[i], self.points[(i + 1) % n]);
            let gap = ((a.x - b.x).powi(2) + (a.y - b.y).powi(2) + (a.z - b.z).powi(2)).sqrt();
            let turn = (b.bank - a.bank).abs();
            // (On a fine road two banks say nothing of the roll between them.)
            if !self.fine && turn > 1.0 && turn / gap.max(1.0) * 100.0 > MAX_ROLL_PER_100 {
                issues.push(warning(format!(
                    "Points {i}–{}: the road rolls {turn:.0}° over {gap:.0} units, which may be too fast to drive. Up to about {MAX_ROLL_PER_100}° per 100 units is known to work: move the points apart or lower the bank.",
                    (i + 1) % n
                )));
            }
        }
        if self.points.first().is_some_and(|p| p.bank.abs() > 60.0) {
            issues.push(warning("The start line is banked more than 60°. The starting grid has not been tested on a bank that steep.".into()));
        }
        let nodes = track.times.len() - 1;
        let cap = node_cap.map_or(String::new(), |cap| format!(" (slot limit {cap})"));
        issues.push(LayoutIssue {
            severity: Severity::Info,
            message: format!("Lap: {:.0} units, {nodes} nodes{cap}.", track.lap_length()),
        });
        (issues, Some(track))
    }

    /// Problems with the custom-asset fields that can be found without
    /// reading any file (empty paths, bad tiles, scenery placement).
    pub fn asset_problems(&self) -> Vec<String> {
        let mut problems = Vec::new();
        let limit = MAX_COORDINATE;
        for (name, texture) in [("road_texture", &self.road_texture), ("barrier_texture", &self.barrier_texture)] {
            match texture {
                Some(TextureRef::Png(path)) if path.trim().is_empty() => problems.push(format!("{name} is an empty path")),
                Some(TextureRef::Retail { stage, .. }) if !(1..=MAX_STAGE).contains(stage) => {
                    problems.push(format!("{name}: stage {stage} is not 1 to {MAX_STAGE}"))
                }
                _ => {}
            }
        }
        let tile_ok = |v: f32| v.is_finite() && (1.0..=100_000.0).contains(&v);
        let lap = self.paint.iter().enumerate().map(|(i, paint)| (format!("{}", i + 1), paint));
        let routes = self.branches.iter().enumerate().flat_map(|(k, b)| b.paint.iter().enumerate().map(move |(i, paint)| (format!("{} on branch {}'s road", i + 1, k + 1), paint)));
        for (n, paint) in lap.chain(routes) {
            let spans = [paint.from, paint.to, paint.left, paint.right].iter().all(|v| v.is_finite()) && paint.from >= 0.0 && paint.to - paint.from >= 1.0 && paint.left >= -1.0 && paint.right <= 1.0 && paint.right - paint.left >= 0.01;
            if !spans {
                problems.push(format!("painted area {n}: it must run forward along the road and lie between its edges (-1 to 1)"));
            }
            match &paint.texture {
                TextureRef::Png(path) if path.trim().is_empty() => problems.push(format!("painted area {n}: empty texture path")),
                TextureRef::Retail { stage, .. } if !(1..=MAX_STAGE).contains(stage) => problems.push(format!("painted area {n}: stage {stage} is not 1 to {MAX_STAGE}")),
                _ => {}
            }
            if paint.tile.is_some_and(|tile| !tile.iter().all(|&v| tile_ok(v))) {
                problems.push(format!("painted area {n}: its tile must be two lengths between 1 and 100000"));
            }
            if paint.adjust.is_some_and(|adjust| !adjust.is_sound()) {
                problems.push(format!("painted area {n}: its colour adjustment is out of range"));
            }
        }
        if self.design_uses.iter().any(|used| used.adjust.is_some_and(|adjust| !adjust.is_sound())) {
            problems.push("a design's colour adjustment on a stretch is out of range".into());
        }
        for (i, design) in self.designs.iter().enumerate() {
            if design.name.trim().is_empty() || self.designs[..i].iter().any(|d| d.name == design.name) {
                problems.push(format!("design {}: it needs a name of its own", i + 1));
            }
            for part in &design.parts {
                let sound = part.points.len() >= 2 && part.points.len() <= 64 && part.textures.len() <= 8 && part.adjust.len() <= 8 && part.adjust.iter().flatten().all(Adjust::is_sound) && !part.textures.iter().flatten().any(|t| t.png().is_some_and(|p| p.trim().is_empty())) && part.along.iter().all(|v| v.is_finite()) && part.points.iter().all(|p| p.tail.len() == part.along.len() && p.across.is_finite() && p.above.is_finite() && p.normal.iter().all(|v| v.is_finite()));
                if !sound || !(1..=MAX_STAGE).contains(&part.material.stage) {
                    problems.push(format!("design {:?}, part {:?}: its cross-section or material is not sound", design.name, part.name));
                }
            }
        }
        for (i, used) in self.design_uses.iter().enumerate() {
            if !self.designs.iter().any(|d| d.name == used.design) {
                problems.push(format!("design use {}: there is no design {:?}", i + 1, used.design));
            }
            if !(used.from.is_finite() && used.to.is_finite()) || used.to - used.from < 4.0 {
                problems.push(format!("design use {}: it runs forward, 4 units or more", i + 1));
            }
        }
        // (Those of other roads are checked once they are part of the lap.)
        let ground = self.roads.iter().enumerate().filter(|(_, road)| road.ground && !road.hidden);
        for (on, looks) in std::iter::once((String::new(), &self.looks)).chain(ground.map(|(r, road)| (format!(" on road {}", r + 1), &road.items.looks))) {
            for (i, look) in looks.iter().enumerate() {
                let n = format!("{}{on}", i + 1);
                let (from, to) = look.span();
                // (`at` may be before the start line on an open lap road.)
                if ![look.source_from, look.source_to, look.at].iter().all(|v| v.is_finite()) || look.source_from < 0.0 || look.source_to - look.source_from < 20.0 || look.laid.is_some_and(|l| !(l.is_finite() && l >= 20.0)) {
                    problems.push(format!("retail road look {n}: it runs forward, 20 units or more, from inside its course's lap"));
                }
                let mut last = [0.0; 2];
                if !look.marks.iter().all(|mark| (0..2).all(|k| mark[k] > std::mem::replace(&mut last[k], mark[k]) && mark[k] < 1.0)) {
                    problems.push(format!("retail road look {n}: its marks rise, between 0 and 1"));
                }
                if !(1..=MAX_STAGE).contains(&look.stage) {
                    problems.push(format!("retail road look {n}: stage {} is not 1 to {MAX_STAGE}", look.stage));
                }
                if !look.hidden && looks[..i].iter().filter(|o| !o.hidden).any(|o| o.span().0 < to && from < o.span().1) {
                    problems.push(format!("retail road look {n} overlaps an earlier one"));
                }
            }
        }
        if self.road_texture_tile.is_some_and(|tile| !tile.iter().all(|&v| tile_ok(v))) {
            problems.push("road_texture_tile must be two lengths between 1 and 100000".into());
        }
        if self.barrier_texture_tile.is_some_and(|v| !tile_ok(v)) {
            problems.push("barrier_texture_tile must be a length between 1 and 100000".into());
        }
        for (i, item) in self.scenery.iter().enumerate() {
            let n = i + 1;
            if item.model.trim().is_empty() {
                problems.push(format!("scenery {n}: empty model path"));
            } else if !item.position.iter().all(|v| v.is_finite() && v.abs() <= limit) {
                problems.push(format!("scenery {n}: position must be finite and within {limit} units"));
            } else if !item.yaw.is_finite() {
                problems.push(format!("scenery {n}: yaw must be finite"));
            } else if !(item.scale.is_finite() && item.scale > 0.0 && item.scale <= 1000.0) {
                problems.push(format!("scenery {n}: scale must be greater than 0 and at most 1000"));
            }
        }
        for (i, item) in self.retail_scenery.iter().enumerate() {
            let n = i + 1;
            if !(1..=MAX_STAGE).contains(&item.stage) {
                problems.push(format!("retail scenery {n}: stage {} is not 1 to {MAX_STAGE}", item.stage));
            } else if item.model.trim().is_empty() || !item.model.is_ascii() || item.model.contains('\0') {
                problems.push(format!("retail scenery {n}: model must be an ASCII name"));
            } else if !item.position.iter().all(|v| v.is_finite() && v.abs() <= limit) {
                problems.push(format!("retail scenery {n}: position must be finite and within {limit} units"));
            } else if !item.yaw.is_finite() {
                problems.push(format!("retail scenery {n}: yaw must be finite"));
            } else if !(item.scale.is_finite() && item.scale > 0.0 && item.scale <= 1000.0) {
                problems.push(format!("retail scenery {n}: scale must be greater than 0 and at most 1000"));
            }
        }
        problems
    }

    /// Move every control point by `dx`, `dz`.
    pub fn translate(&mut self, dx: f32, dz: f32) {
        for p in self.points.iter_mut().chain(self.roads.iter_mut().flat_map(|road| road.points.iter_mut())) {
            p.x += dx;
            p.z += dz;
        }
    }

    /// Whether the retail starting grid can be placed on this layout.
    ///
    /// `fn_1_85C58` places each racer by finding the track node and
    /// parameter nearest the world-fixed point `(0, 0, z0 + rank * dz)`
    /// (`z0` = 19, `dz` = 12.9 for normal races), then builds the spawn from
    /// that track position. With the start line anywhere else the query
    /// clamps to the start plane: the machine spawns on the line, where the
    /// node choice is ambiguous (see the 2026-09-23 Rung 3m entries in
    /// the working notes). A query point `(0, 0, z)` lands `z cos θ` behind a line
    /// heading θ from −z; the 60° bound (at least half) is a conservative guard,
    /// not a measured limit.
    pub fn check_grid_start(&self) -> Result<(), GenerateError> {
        if self.is_course_road() {
            // The course's own start line: `refit::apply` holds it in place.
            return Ok(());
        }
        let start = self.points.get(self.start).ok_or(GenerateError::Parameter("points"))?;
        if start.x.abs() > 1e-3 || start.z.abs() > 1e-3 {
            return Err(GenerateError::GridStart(format!("is at x {}, z {}", start.x, start.z)));
        }
        if self.points.len() < 2 {
            return Err(GenerateError::Parameter("points"));
        }
        let (_, slope) = Spline::with_ends(&self.points, self.spline, self.open).eval(self.start as f64);
        let horizontal = slope[0].hypot(slope[2]);
        if !(horizontal > 0.0 && -slope[2] >= horizontal * 0.5) {
            return Err(GenerateError::GridStart(format!(
                "heads toward ({:.2}, {:.2}) in x/z",
                slope[0] / horizontal.max(f64::MIN_POSITIVE),
                slope[2] / horizontal.max(f64::MIN_POSITIVE)
            )));
        }
        Ok(())
    }

    /// The bounds every road keeps: a loop has 3 or more points, a road
    /// with ends 2 or more, neighbours at least a unit apart.
    fn check_points(points: &[LayoutPoint], open: bool) -> Result<(), GenerateError> {
        let n = points.len();
        if n < if open { 2 } else { 3 } {
            return Err(GenerateError::Parameter("points"));
        }
        if points.iter().any(|p| !(p.x.is_finite() && p.y.is_finite() && p.z.is_finite() && p.bank.is_finite())) {
            return Err(GenerateError::Parameter("points"));
        }
        if points.iter().any(|p| p.x.abs().max(p.y.abs()).max(p.z.abs()) > MAX_COORDINATE) {
            return Err(GenerateError::Parameter("point coordinates (|x|, |y|, |z| at most 50,000)"));
        }
        if points.iter().any(|p| p.bank.abs() > MAX_BANK) {
            return Err(GenerateError::Parameter("bank (within ±7200°)"));
        }
        if points.iter().any(|p| p.width.is_some_and(|w| !(w.is_finite() && w > 0.0 && w <= 1000.0))) {
            return Err(GenerateError::Parameter("a point's width (above 0, at most 1000)"));
        }
        for i in 0..if open { n - 1 } else { n } {
            let (a, b) = (points[i], points[(i + 1) % n]);
            if ((a.x - b.x).powi(2) + (a.y - b.y).powi(2) + (a.z - b.z).powi(2)).sqrt() < 1.0 {
                return Err(GenerateError::Parameter("points"));
            }
        }
        Ok(())
    }

    /// Whether every road and setting is within bounds (open and free
    /// roads included; see [`Layout::track`] for what can be built).
    pub fn check(&self) -> Result<(), GenerateError> {
        match self.course.as_ref().and_then(|course| course.road.as_ref()) {
            // In-game courses turn on the spot and roll several times over:
            // the bounds of drawn roads are not theirs.
            Some(road) => {
                let sound = |p: &LayoutPoint| p.bank.is_finite() && [p.x, p.y, p.z].iter().all(|v| v.is_finite() && v.abs() <= MAX_COORDINATE);
                if self.open || self.points.len() < 4 || !road.fits(self.points.len()) || !self.points.iter().all(sound) {
                    return Err(GenerateError::Parameter("the course's road points"));
                }
            }
            None => Self::check_points(&self.points, self.open)?,
        }
        if self.start >= self.points.len() || (!self.open && self.start != 0) {
            return Err(GenerateError::Parameter("start"));
        }
        for road in &self.roads {
            Self::check_points(&road.points, !road.closed)?;
            if road.width.is_some_and(|w| !(w.is_finite() && w > 0.0 && w <= 1000.0)) {
                return Err(GenerateError::Parameter("road width"));
            }
        }
        let positive = |v: f32, max: f32| v.is_finite() && v > 0.0 && v <= max;
        if !positive(self.width, 1000.0) {
            return Err(GenerateError::Parameter("width"));
        }
        if !positive(self.node_spacing, 1000.0) || self.node_spacing < 5.0 {
            return Err(GenerateError::Parameter("node_spacing"));
        }
        if !positive(self.key_spacing, 1000.0) || self.key_spacing < 2.0 {
            return Err(GenerateError::Parameter("key_spacing"));
        }
        Ok(())
    }

    /// `road` as it is now, from its first point, sampled about every `step`
    /// units.
    pub fn path_of(&self, road: crate::roads::RoadId, step: f32) -> Option<RoadPath> {
        let (points, closed) = self.road(road)?;
        self.path_through(road, points, closed, step)
    }

    /// The path `road` would have through other `points`.
    pub fn path_through(&self, road: crate::roads::RoadId, points: &[LayoutPoint], closed: bool, step: f32) -> Option<RoadPath> {
        sampled(points, closed, self.spline, self.road_width(road), step, self.fine)
    }

    /// The curve time of each control point (point 0 at 0): time runs in
    /// proportion to arc length along the centreline (see [`Layout::track`]).
    pub fn point_times(&self) -> Result<Vec<f32>, GenerateError> {
        self.check()?;
        if self.open {
            return Err(GenerateError::OpenLap);
        }
        let spline = Spline::new(&self.points, self.spline);
        let (table, length) = arc_table(&spline, self.points.len());
        if !(length.is_finite() && length > 10.0) {
            return Err(GenerateError::Parameter("points"));
        }
        Ok((0..self.points.len()).map(|i| (table[i * TABLE_STEPS].1 / length * f64::from(LOOP_TIME)) as f32).collect())
    }

    /// The branches (their places in the list) whose roads are laid as solid
    /// ground, because two others already run beside the lap's road there:
    /// the game follows three roads at one place
    /// ([`crate::generate::ROADS_BESIDE`]).
    pub fn ground_branches(&self) -> Vec<usize> {
        let shown: Vec<(usize, &crate::generate::Branch)> = self.branches.iter().enumerate().filter(|(_, b)| !b.hidden).collect();
        crate::generate::laid_as_ground(&shown.iter().map(|(_, b)| *b).collect::<Vec<_>>()).into_iter().map(|i| shown[i].0).collect()
    }

    /// This layout without its hidden items: what is built and raced.
    pub fn active(&self) -> Layout {
        let mut active = self.clone();
        active.sections.retain(|s| !s.hidden);
        active.rails.retain(|r| !r.hidden);
        active.profiles.retain(|p| !p.hidden);
        active.branches.retain(|b| !b.hidden);
        for branch in &mut active.branches {
            branch.effects.dash.retain(|d| !d.hidden);
            branch.effects.recover.retain(|r| !r.hidden);
            branch.effects.surfaces.retain(|p| !p.hidden);
            branch.paint.retain(|p| !p.hidden);
            branch.rails.retain(|r| !r.hidden);
            branch.profiles.retain(|p| !p.hidden);
            branch.sections.retain(|s| !s.hidden);
        }
        active.effects.dash.retain(|d| !d.hidden);
        active.effects.recover.retain(|r| !r.hidden);
        active.effects.surfaces.retain(|p| !p.hidden);
        active.retail_scenery.retain(|m| !m.hidden);
        active.paint.retain(|p| !p.hidden);
        active.looks.retain(|l| !l.hidden);
        active.design_uses.retain(|u| !u.hidden);
        active.roads.retain(|road| !road.hidden);
        active
    }

    /// A closed lap the game can race, made from this layout as it is.
    ///
    /// A complete track (closed lap, no other visible roads) comes back
    /// unchanged. Otherwise the open lap road and every visible free road
    /// with ends are chained into one loop, nearest end first, with a gap
    /// ([`crate::generate::GapSection`]) wherever one road ends and the next
    /// begins: the game's lap is closed, the road is not. [`GRID_APRON`]
    /// units before the start line are always road (the grid stands there).
    /// Lap items keep their place; items off the road are left out. The
    /// notes say what was done. A closed lap's extra roads cannot be
    /// reached by the lap and are left out.
    pub fn drivable(&self) -> Result<(Layout, Vec<String>), GenerateError> {
        self.drivable_traced().map(|(lap, notes, _)| (lap, notes))
    }

    /// [`Layout::drivable`], and where each road went in the raced lap.
    pub(crate) fn drivable_traced(&self) -> Result<(Layout, Vec<String>, crate::lens::Trace), GenerateError> {
        let mut trace = crate::lens::Trace::default();
        /// Road ends this close are the same point (a cut that removed no road).
        const TOUCH: f32 = 1.0;
        self.check()?;
        let mut notes = Vec::new();
        let mut out = self.clone();
        out.roads.retain(|road| road.ground && !road.hidden);
        let loops = self.roads.iter().filter(|road| road.is_raced() && road.closed).count();
        let plate = |gap: &crate::generate::GapSection| crate::generate::SurfacePatch {
            layer: gx_formats::coli_layout::SURFACE_JUMP,
            from: gap.from - JUMP_PLATE - 5.0,
            to: gap.from - 5.0,
            lateral: 0.0,
            width: self.width * 0.94,
            hidden: false,
        };
        if let Some(road) = self.goal_road() {
            let (open, place) = self.with_way(road)?;
            let (mut lap, _, trace) = open.drivable_traced()?;
            let raced = trace.roads.first().ok_or(GenerateError::Parameter("roads"))?;
            let way = place(&raced.raced);
            lap.gaps.extend(self.gaps.iter().copied());
            lap.gaps.sort_by(|a, b| a.from.total_cmp(&b.from));
            lap.way = Some(way);
            if self.jump_at_ends {
                lap.effects.surfaces.extend(self.gaps.iter().map(plate));
                lap.jump_at_ends = true;
                lap.route_jump_plates(&mut notes);
            }
            notes.push(format!("The goal is at the end of road {}, which leaves the lap at {:.0}. The lap itself never ends: race it with 1 lap.", road + 1, way.leaves));
            lap.roads = out.roads;
            let others = self.roads.iter().enumerate().filter(|(i, r)| *i != road && r.is_raced()).count();
            if others > 0 {
                notes.push(format!("{others} other road(s) are left out of the race."));
            }
            return Ok((lap, notes, trace));
        }
        if !self.open {
            let loose = self.roads.iter().filter(|road| road.is_raced()).count();
            if loose > 0 {
                notes.push(format!("{loose} road(s) are not joined to the lap and are left out of the race. Join them to the lap, or cut the lap so they are bridged in."));
            }
            // The author's own gaps on a closed lap get the same jump plates.
            if self.jump_at_ends && !self.gaps.is_empty() {
                for gap in &self.gaps {
                    out.effects.surfaces.push(plate(gap));
                }
                notes.push(format!("A jump plate is placed before each of the {} gap(s).", self.gaps.len()));
            }
            out.route_jump_plates(&mut notes);
            return Ok((out, notes, trace));
        }
        if loops > 0 {
            notes.push(format!("{loops} looped road(s) are left out of the race: only roads with two ends are bridged in."));
        }
        // From the start line to the lap road's last end, the free roads
        // (nearest end first), then the lap road's part before the line.
        let mut points: Vec<LayoutPoint> = self.points[self.start..].to_vec();
        let mut bridges = Vec::new(); // index of the point each gap starts at
        let (mut bridged, mut touching) = (0, 0);
        let mut rest: Vec<Vec<LayoutPoint>> = self.roads.iter().filter(|road| road.is_raced() && !road.closed).map(|road| road.points.clone()).collect();
        let mut rest_items: Vec<RoadItems> = self.roads.iter().filter(|road| road.is_raced() && !road.closed).map(|road| road.items.clone()).collect();
        let mut rest_index: Vec<usize> = (0..self.roads.len()).filter(|&r| self.roads[r].is_raced() && !self.roads[r].closed).collect();
        // Every chained road: (its index, first point's index in the chain, its points, back to front, with items).
        let mut chained: Vec<(usize, usize, Vec<LayoutPoint>, bool, bool)> = Vec::new();
        // Each chained road's items with the index its first point has in the chain.
        let mut carried: Vec<(usize, Vec<LayoutPoint>, RoadItems)> = Vec::new();
        let apart = |a: &LayoutPoint, b: &LayoutPoint| ((a.x - b.x).powi(2) + (a.y - b.y).powi(2) + (a.z - b.z).powi(2)).sqrt();
        while !rest.is_empty() {
            let end = points[points.len() - 1];
            let (index, reversed, _) = rest
                .iter()
                .enumerate()
                .flat_map(|(i, road)| [(i, false, apart(&end, &road[0])), (i, true, apart(&end, &road[road.len() - 1]))])
                .filter(|end| self.way.is_none() || !end.1)
                .min_by(|a, b| a.2.total_cmp(&b.2))
                .ok_or(GenerateError::Parameter("roads"))?;
            let mut road = rest.remove(index);
            let items = rest_items.remove(index);
            let road_index = rest_index.remove(index);
            if reversed {
                road.reverse();
                for p in &mut road {
                    p.bank = -p.bank;
                    p.pitch = p.pitch.map(|pitch| -pitch);
                }
                if items.has_fixed() {
                    notes.push(format!("{} item(s) on a road raced back to front are left out (join that road the other way round).", items.len()));
                }
            }
            bridged += 1;
            let own = road.clone();
            // Ends that touch are one point of plain road: no gap there.
            let first = if apart(&end, &road[0]) < TOUCH {
                road.remove(0);
                touching += 1;
                points.len() - 1
            } else {
                bridges.push(points.len() - 1);
                points.len()
            };
            chained.push((road_index, first, own.clone(), reversed, items.has_fixed()));
            if !reversed && !items.is_empty() {
                carried.push((first, own, items));
            } else if reversed && !items.looks.is_empty() {
                // A look turns with its road.
                if let Some((_, length)) = point_distances(&own, false, self.spline) {
                    carried.push((first, own, items.turned_looks(length as f32)));
                }
            }
            points.extend(road);
        }
        // Back to the lap road's part before the line (or to the line itself).
        let head = &self.points[..self.start];
        let end = points[points.len() - 1];
        let before;
        if apart(&end, head.first().unwrap_or(&points[0])) < TOUCH {
            touching += 1;
            if head.is_empty() {
                points.pop();
                before = points.len();
            } else {
                before = points.len() - 1;
                points.extend_from_slice(&head[1..]);
            }
        } else {
            bridges.push(points.len() - 1);
            before = points.len();
            points.extend_from_slice(head);
        }
        if bridged > 0 {
            notes.push(format!("{bridged} other road(s) are part of the race."));
        }
        if touching > 0 {
            notes.push(format!("{touching} pair(s) of road ends touch and are raced as plain road."));
        }
        let (distances, lap) = point_distances(&points, true, self.spline).ok_or(GenerateError::Parameter("points"))?;
        let at = |i: usize| if i < distances.len() { distances[i] } else { lap };
        // Road the grid needs behind the line that the lap road lacks.
        let apron = (GRID_APRON - (lap - at(before))).max(0.0);
        let least = f64::from(crate::generate::MIN_SECTION);
        let mut gaps = Vec::new();
        for (k, &a) in bridges.iter().enumerate() {
            let last = k + 1 == bridges.len();
            // The first units past the line are road too (the lap's first node).
            let from = at(a).max(least);
            let to = if last { at(a + 1) - apron } else { at(a + 1) };
            if to - from >= least {
                gaps.push(crate::generate::GapSection { from: from as f32, to: to as f32 });
            } else {
                notes.push("Two road ends are close enough that plain road joins them (no gap).".to_string());
            }
        }
        if bridges.is_empty() {
            notes.insert(0, "The track is cut into roads whose ends all touch: it is raced as one closed lap.".to_string());
        } else {
            notes.insert(0, format!("The track is not a closed lap: it is raced with {} gap(s) where the road ends. Machines that leave the road there fall.", gaps.len()));
        }
        // Items: before the line means the end of the lap; off the road, left out.
        let (low, high) = self.lap_extent().ok_or(GenerateError::Parameter("points"))?;
        let on = |d: f32| (low - 1e-3..=high + 1e-3).contains(&d);
        let place = |d: f32| if d < 0.0 { (f64::from(d) + lap) as f32 } else { d };
        let count = self.lap_item_spans().len();
        out.effects.dash.retain(|i| on(i.at));
        out.effects.recover.retain(|i| on(i.from) && on(i.to));
        out.effects.surfaces.retain(|i| on(i.from) && on(i.to));
        out.sections.retain(|i| on(i.from) && on(i.to));
        out.rails.retain(|i| on(i.from) && on(i.to));
        out.profiles.retain(|i| on(i.from) && on(i.to));
        out.looks.retain(|i| on(i.span().0) && on(i.span().1 - 1.0));
        out.branches.retain(|i| on(i.from) && on(i.to));
        if let Some(goal) = out.goal.take_if(|goal| goal.distances().iter().any(|&at| !on(at))) {
            notes.push(format!("{} goal(s) lie beyond the road's ends: the race ends at the start line.", goal.distances().len()));
        }
        for d in out.lap_distances_mut() {
            *d = place(*d);
        }
        let dropped = count - out.lap_item_spans().len();
        trace.dropped = dropped;
        (trace.lap, trace.low, trace.high) = (lap, low, high);
        for (road, first, own, reversed, with_items) in chained {
            let Some((own_distances, _)) = point_distances(&own, false, self.spline) else { continue };
            let raced = (first..first + own.len()).map(at).collect();
            trace.roads.push(crate::lens::Chained { road, reversed, with_items, own: own_distances, raced });
        }
        if dropped > 0 {
            notes.push(format!("{dropped} item(s) lie beyond the road's ends and are left out of the race."));
        }
        // The other roads' own items, at their places in the raced lap.
        for (first, own, mut items) in carried {
            let Some((own_distances, _)) = point_distances(&own, false, self.spline) else { continue };
            let chain: Vec<f64> = (first..first + own.len()).map(at).collect();
            items.remap(|d| carry(f64::from(d), &own_distances, &chain) as f32);
            out.add_lap_items(items);
        }
        if self.jump_at_ends {
            // Race g7: a plate over the last 70 units sent the machine 90
            // units up and across a 250-unit gap; a ramp alone did not.
            for gap in &gaps {
                out.effects.surfaces.push(plate(gap));
            }
            notes.push(format!("A jump plate is placed before each of the {} gap(s).", gaps.len()));
        }
        out.points = points;
        out.open = false;
        out.start = 0;
        out.gaps = gaps;
        out.route_jump_plates(&mut notes);
        Ok((out, notes, trace))
    }

    /// With `jump_at_ends`, a jump plate on route B before each of a
    /// branch's own gaps (as before the lap's).
    fn route_jump_plates(&mut self, notes: &mut Vec<String>) {
        if !self.jump_at_ends {
            return;
        }
        let mut plates = 0;
        for branch in self.branches.iter_mut().filter(|b| !b.hidden) {
            let width = branch.width.unwrap_or(self.width) * 0.94;
            for gap in &branch.gaps {
                let from = gap.from - JUMP_PLATE - 5.0;
                if from >= 0.0 {
                    branch.effects.surfaces.push(crate::generate::SurfacePatch { layer: gx_formats::coli_layout::SURFACE_JUMP, from, to: gap.from - 5.0, lateral: 0.0, width, hidden: false });
                    plates += 1;
                }
            }
        }
        if plates > 0 {
            notes.push(format!("A jump plate is placed before each of the {plates} gap(s) on branch roads."));
        }
    }

    /// Build the generated track (hidden sections and rail stretches are
    /// left out; see [`Layout::active`]).
    pub fn track(&self) -> Result<GeneratedTrack, GenerateError> {
        self.track_with(&|_| {})
    }

    /// [`Self::track`], its bare road put through `change` before tubes,
    /// barriers, raised road and branches are made of it.
    pub(crate) fn track_with(&self, change: &dyn Fn(&mut GeneratedTrack)) -> Result<GeneratedTrack, GenerateError> {
        self.check()?;
        if self.open {
            return Err(GenerateError::OpenLap);
        }
        if self.is_course_road() {
            return Err(GenerateError::CourseRoad);
        }
        let loose = self.roads.iter().filter(|road| road.is_raced()).count();
        if loose > 0 {
            return Err(GenerateError::LooseRoads(loose));
        }
        let spline = Spline::new(&self.points, self.spline);
        let (table, length) = arc_table(&spline, self.points.len());
        if !(length.is_finite() && length > 10.0) {
            return Err(GenerateError::Parameter("points"));
        }
        if length > MAX_LAP {
            return Err(GenerateError::Parameter("lap length (at most 100,000 units)"));
        }
        let u_at = |s: f64| {
            let s = s.clamp(0.0, length);
            let i = table.partition_point(|&(_, d)| d < s).clamp(1, table.len() - 1);
            let ((u0, d0), (u1, d1)) = (table[i - 1], table[i]);
            if d1 > d0 { u0 + (u1 - u0) * (s - d0) / (d1 - d0) } else { u0 }
        };
        // Unit tangent, yaw and pitch at arc length s.
        let frame = |s: f64| {
            let (value, slope) = spline.eval(u_at(s.rem_euclid(length)));
            let speed = (slope[0] * slope[0] + slope[1] * slope[1] + slope[2] * slope[2]).sqrt().max(f64::MIN_POSITIVE);
            let tangent = [slope[0] / speed, slope[1] / speed, slope[2] / speed];
            let yaw = (-tangent[0]).atan2(-tangent[2]).to_degrees();
            let pitch = tangent[1].clamp(-1.0, 1.0).asin().to_degrees();
            (value, tangent, yaw, pitch)
        };

        // Long laps widen the key spacing to stay within `MAX_CURVE_KEYS`.
        let keys = ((length / f64::from(self.key_spacing)).round() as usize).clamp(8, MAX_CURVE_KEYS - 1);
        let time_per_length = f64::from(LOOP_TIME) / length;
        let speed = 1.0 / time_per_length; // units per unit time
        let h = 0.5; // units, for angle rates
        let key = |t: f64, value: f64, tangent: f64| Keyframe {
            interpolation: 2,
            time: t as f32,
            value: value as f32,
            tangent_in: tangent as f32,
            tangent_out: tangent as f32,
        };
        let mut channels: [Vec<Keyframe>; 9] = Default::default();
        let mut roll = Vec::new();
        let (mut yaw_unwrapped, mut last_yaw) = (0.0f64, None::<f64>);
        let mut any_bank = false;
        if self.fine {
            let at = |s: f64| spline.eval(u_at(s.rem_euclid(length)));
            let distances: Vec<f64> = (0..self.points.len()).map(|i| table[(i * TABLE_STEPS).min(table.len() - 1)].1).collect();
            let roll_of = crate::fine::Roll::new(at, &self.points, &distances, length, true);
            (channels, roll) = crate::fine::keys(at, &roll_of, &self.points, &self.gaps.iter().map(|g| (f64::from(g.from), f64::from(g.to))).collect::<Vec<_>>(), &distances, length, f64::from(LOOP_TIME));
            any_bank = true;
        }
        for i in (0..=keys).take_while(|_| !self.fine) {
            let s = length * i as f64 / keys as f64;
            let t = if i == keys { f64::from(LOOP_TIME) } else { s * time_per_length };
            let (value, tangent, yaw, pitch) = frame(s);
            yaw_unwrapped = match last_yaw {
                None => yaw,
                Some(previous) => yaw_unwrapped + wrap_degrees(yaw - previous),
            };
            last_yaw = Some(yaw);
            let (_, _, yaw_ahead, pitch_ahead) = frame(s + h);
            let (_, _, yaw_behind, pitch_behind) = frame(s - h);
            let yaw_rate = wrap_degrees(yaw_ahead - yaw_behind) / (2.0 * h) * speed;
            let pitch_rate = (pitch_ahead - pitch_behind) / (2.0 * h) * speed;
            for axis in 0..3 {
                channels[6 + axis].push(key(t, value[axis], tangent[axis] * speed));
            }
            channels[4].push(key(t, yaw_unwrapped, yaw_rate));
            channels[3].push(key(t, pitch, pitch_rate));
            let (bank_ahead, bank_behind) = (spline.eval(u_at((s + h).rem_euclid(length))).0[3], spline.eval(u_at((s - h).rem_euclid(length))).0[3]);
            let bank_rate = (bank_ahead - bank_behind) / (2.0 * h) * speed;
            any_bank |= value[3].abs() > 1e-6;
            roll.push(key(t, -value[3], -bank_rate));
        }
        // Gaps: the road narrows to a sliver and loses its rails.
        let mut gaps = self.gaps.clone();
        gaps.sort_by(|a, b| a.from.total_cmp(&b.from));
        let widths = Widths::along(&self.points, self.width, &(0..self.points.len()).map(|i| table[(i * TABLE_STEPS).min(table.len() - 1)].1).collect::<Vec<_>>(), Some(length));
        let mut width_keys = Vec::new();
        let mut previous = 0.0f32;
        for gap in &gaps {
            let fits = gap.from.is_finite() && gap.to.is_finite() && gap.from > previous && f64::from(gap.to) < length && gap.to - gap.from >= crate::generate::SHORTEST;
            if !fits {
                return Err(GenerateError::Parameter("gaps (sorted, apart, at least 100 long, inside the lap)"));
            }
            let taper = crate::generate::GAP_TAPER;
            width_keys.extend(widths.keys(f64::from(previous), f64::from(gap.from), time_per_length));
            for d in [gap.from + taper, gap.to - taper] {
                width_keys.push(constant_key((f64::from(d) * time_per_length) as f32, crate::generate::GAP_WIDTH));
            }
            previous = gap.to;
        }
        width_keys.extend(widths.keys(f64::from(previous), length, time_per_length));
        if let Some(last) = width_keys.last_mut() {
            last.time = LOOP_TIME;
        }
        let width = Channel { keys: width_keys };
        let mut path = SegmentCurves::default();
        for (index, keys) in channels.into_iter().enumerate() {
            if !keys.is_empty() {
                path.channels[index] = Channel { keys };
            }
        }
        let chain = if any_bank {
            let mut roll_segment = SegmentCurves::default();
            roll_segment.channels[5] = Channel { keys: roll };
            let mut road = SegmentCurves::default();
            road.channels[0] = width;
            SegmentChain { segments: vec![path, roll_segment, road], leaf_flags: 0 }
        } else {
            path.channels[0] = width;
            SegmentChain { segments: vec![path], leaf_flags: 0 }
        };
        // (Where a tube changes size there is a node more: room for them is
        // kept, up to a third of what there may be.)
        let changes: usize = self.sections.iter().filter(|s| !s.hidden && !s.sizes.is_empty()).map(|s| s.pieces().len() + 4).sum();
        let nodes = ((length / f64::from(self.node_spacing)).round() as usize)
            .min(self.max_nodes.map_or(usize::MAX, |most| most - changes.min(most / 3)))
            .clamp(4, 4096);
        let times = (0..=nodes)
            .map(|i| if i == nodes { LOOP_TIME } else { LOOP_TIME * i as f32 / nodes as f32 })
            .collect();
        // Lap order, whatever order the editor keeps them in.
        let mut sections: Vec<_> = self.sections.iter().filter(|s| !s.hidden).cloned().collect();
        sections.sort_by(|a, b| a.from.total_cmp(&b.from));
        let mut rails: Vec<_> = self.rails.iter().filter(|r| !r.hidden).copied().collect();
        rails.extend(gaps.iter().map(|gap| crate::generate::RailSection { from: gap.from, to: gap.to, rails: crate::generate::Rails::None, hidden: false }));
        rails.sort_by(|a, b| a.from.total_cmp(&b.from));
        // A gap that meets a stretch without barriers is one with it.
        rails.dedup_by(|next, last| {
            let one = [&*next, &*last].iter().all(|r| r.rails == crate::generate::Rails::None) && next.from <= last.to;
            if one && !gaps.is_empty() {
                last.to = last.to.max(next.to);
            }
            one && !gaps.is_empty()
        });
        let mut profiles: Vec<_> = self.profiles.iter().filter(|p| !p.hidden).copied().collect();
        profiles.sort_by(|a, b| a.from.total_cmp(&b.from));
        let mut bare = GeneratedTrack { chain, times, shape: crate::generate::Shape::Road, sections: Vec::new(), rails: Vec::new(), profiles: Vec::new(), branches: Vec::new(), branch_apart: Vec::new(), branch_rails: Vec::new(), branch_route: Vec::new(), ground: Vec::new(), ground_roads: Vec::new(), ground_open: Vec::new(), platforms: Vec::new(), wall_frames: Vec::new(), fine: self.fine };
        if self.fine {
            // What lies on such a road begins and ends exactly where it says:
            // the nearest node end is moved there.
            let to_time = f64::from(LOOP_TIME) / length;
            let mut taken = std::collections::HashSet::from([0, nodes]);
            let branches = self.branches.iter().filter(|b| !b.hidden).map(|b| (b.from, b.to));
            let edges = branches.chain(sections.iter().map(|s| (s.from, s.to))).chain(rails.iter().map(|r| (r.from, r.to))).chain(profiles.iter().map(|p| (p.from, p.to)));
            for edge in edges.flat_map(|(from, to)| [from, to]) {
                let t = (f64::from(edge) * to_time) as f32;
                let k = (f64::from(edge) / length * nodes as f64).round().clamp(0.0, nodes as f64) as usize;
                if taken.insert(k) && bare.times[k - 1] < t && t < bare.times[k + 1] {
                    bare.times[k] = t;
                }
            }
        }
        if self.fine {
            // A jump is one step from its edge to its landing, as in the
            // courses: the computer's racers steer from node to node.
            let to_time = f64::from(LOOP_TIME) / length;
            for gap in &gaps {
                let [from, to] = [gap.from, gap.to].map(|d| (f64::from(d) * to_time) as f32);
                let near = (4.0 * to_time) as f32;
                bare.times.retain(|&t| t == 0.0 || t == LOOP_TIME || !(from - near..=to + near).contains(&t));
                bare.times.extend([from, to]);
            }
            bare.times.sort_by(f32::total_cmp);
        }
        change(&mut bare);
        if sections.iter().any(|s| !s.sizes.is_empty()) {
            // A tube changes size at a node: where none is near, one more.
            // (Distances are straight from node to node, which on a long lap
            // is well short of the curve.)
            let records = bare.checkpoints().0;
            let time = |d: f32| {
                let r = &records[records.partition_point(|r| r.distance_end < d).min(records.len() - 1)];
                r.t0 + (r.t1 - r.t0) * ((d - r.distance_start) / (r.distance_end - r.distance_start).max(1e-6)).clamp(0.0, 1.0)
            };
            let near = (10.0 / length * f64::from(LOOP_TIME)) as f32;
            let most = self.max_nodes.unwrap_or(4096);
            for section in sections.iter().filter(|s| !s.sizes.is_empty()) {
                let stages = crate::generate::section_stages(std::slice::from_ref(section));
                for d in stages.iter().map(|stage| stage.from).chain(stages.last().map(|stage| stage.to)) {
                    let t = time(d);
                    let taken = bare.times.iter().any(|own| (own - t).abs() < near) || gaps.iter().any(|g| (g.from..g.to).contains(&d));
                    if !taken && bare.times.len() <= most {
                        let k = bare.times.partition_point(|&own| own < t);
                        bare.times.insert(k, t);
                    }
                }
            }
        }
        let track = bare
            .with_wall_frames(&self.studio.wall_frames)
            .with_sections(&sections)?
            .with_rails(&rails)?
            .with_profiles(&profiles)?
            .with_branches(&{
                let mut branches: Vec<_> = self.branches.iter().filter(|b| !b.hidden).cloned().collect();
                branches.sort_by(|a, b| a.from.total_cmp(&b.from));
                branches
            })?
            .with_ground_roads(self.ground_roads()?)
            .with_platforms(&self.studio.moving_cells)?;
        Ok(track)
    }

    /// The free roads laid as solid ground, in their order.
    fn ground_roads(&self) -> Result<Vec<crate::generate::ground::GroundRoad>, GenerateError> {
        let laid = self.roads.iter().enumerate().filter(|(_, road)| road.ground && !road.hidden);
        laid.map(|(i, road)| {
            let path = self.path_of(crate::roads::RoadId::Free(i), crate::generate::SURFACE_STEP).ok_or(GenerateError::Parameter("roads"))?;
            crate::generate::ground::GroundRoad::new(road, &path)
        })
        .collect()
    }
}

impl Road {
    /// Whether it is a road of the race: shown, and not solid ground.
    pub fn is_raced(&self) -> bool {
        !self.hidden && !self.ground
    }
}

/// The road's width along a road: exact at the points, and between two of
/// them it goes from one to the other without going beyond either.
struct Widths {
    /// (distance, width, change of width per unit), rising.
    knots: Vec<(f64, f64, f64)>,
}

impl Widths {
    /// Of a road through `points` at `distances`, `width` wide where a point
    /// does not say; `lap` is the length of a loop.
    fn along(points: &[LayoutPoint], width: f32, distances: &[f64], lap: Option<f64>) -> Widths {
        let mut at: Vec<(f64, f64)> = Vec::new();
        if points.iter().all(|p| p.width.is_none()) {
            at.push((0.0, f64::from(width)));
        } else {
            at.extend(distances.iter().zip(points).map(|(&d, p)| (d, f64::from(p.width.unwrap_or(width)))));
        }
        if let Some(lap) = lap {
            at.push((lap, at[0].1));
        }
        let n = at.len();
        let rate = |i: usize| {
            let (a, b) = (at[i], at[i + 1]);
            (b.1 - a.1) / (b.0 - a.0).max(1e-6)
        };
        let knots = (0..n)
            .map(|i| {
                let into = if i > 0 { Some(rate(i - 1)) } else { (lap.is_some() && n > 1).then(|| rate(n - 2)) };
                let out = if i + 1 < n { Some(rate(i)) } else { (lap.is_some() && n > 1).then(|| rate(0)) };
                // The harmonic mean keeps each piece monotone.
                let slope = match (into, out) {
                    (Some(a), Some(b)) if a * b > 0.0 => 2.0 * a * b / (a + b),
                    _ => 0.0,
                };
                (at[i].0, at[i].1, slope)
            })
            .collect();
        Widths { knots }
    }

    /// The width at `d`, and its change per unit.
    fn at(&self, d: f64) -> (f64, f64) {
        let i = self.knots.partition_point(|k| k.0 <= d);
        let (Some(a), Some(b)) = (i.checked_sub(1).and_then(|i| self.knots.get(i)), self.knots.get(i)) else {
            let end = if i == 0 { self.knots.first() } else { self.knots.last() };
            return end.map_or((0.0, 0.0), |k| (k.1, k.2));
        };
        let h = (b.0 - a.0).max(1e-6);
        let t = (d - a.0) / h;
        let value = (2.0 * t.powi(3) - 3.0 * t * t + 1.0) * a.1 + (t.powi(3) - 2.0 * t * t + t) * h * a.2 + (3.0 * t * t - 2.0 * t.powi(3)) * b.1 + (t.powi(3) - t * t) * h * b.2;
        let slope = ((6.0 * t * t - 6.0 * t) * a.1 + (6.0 * t - 6.0 * t * t) * b.1) / h + (3.0 * t * t - 4.0 * t + 1.0) * a.2 + (3.0 * t * t - 2.0 * t) * b.2;
        (value, slope)
    }

    /// Curve keys of the width from distance `from` to `to`.
    fn keys(&self, from: f64, to: f64, time_per_length: f64) -> Vec<Keyframe> {
        let inside = self.knots.iter().map(|k| k.0).filter(|d| *d > from + 0.5 && *d < to - 0.5);
        std::iter::once(from)
            .chain(inside)
            .chain(std::iter::once(to))
            .map(|d| {
                let (value, slope) = self.at(d);
                let tangent = (slope / time_per_length) as f32;
                Keyframe { interpolation: 2, time: (d * time_per_length) as f32, value: value as f32, tangent_in: tangent, tangent_out: tangent }
            })
            .collect()
    }
}

/// Arc-length table `(u, length so far)` over u in `[0, spans]`, and the
/// whole length.
fn arc_table(spline: &Spline, spans: usize) -> (Vec<(f64, f64)>, f64) {
    let steps = spans * TABLE_STEPS;
    let mut table = Vec::with_capacity(steps + 1);
    table.push((0.0f64, 0.0f64));
    let mut previous = spline.eval(0.0).0;
    let mut length = 0.0;
    for i in 1..=steps {
        let u = spans as f64 * i as f64 / steps as f64;
        let current = spline.eval(u).0;
        length += (0..3).map(|k| (current[k] - previous[k]).powi(2)).sum::<f64>().sqrt();
        table.push((u, length));
        previous = current;
    }
    (table, length)
}

/// One cross-section along a road, for drawing and picking.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PathSample {
    /// Centre of the road.
    pub position: [f32; 3],
    /// Unit heading.
    pub tangent: [f32; 3],
    /// Unit vector across the road toward its right edge (banked).
    pub right: [f32; 3],
    /// Unit vector out of the road surface (banked).
    pub up: [f32; 3],
    pub bank: f32,
    /// Distance along the road from its first point.
    pub distance: f32,
    pub width: f32,
}

impl PathSample {
    /// A control point here that leaves the road as it is; `own_width`: the
    /// road's points have widths of their own.
    pub fn point(&self, own_width: bool) -> LayoutPoint {
        let [x, y, z] = self.position;
        LayoutPoint { x, y, z, bank: self.bank, width: own_width.then_some(self.width), pitch: None, turn: None }
    }
}

/// A road's centreline sampled by arc length.
#[derive(Debug, Clone, PartialEq)]
pub struct RoadPath {
    /// First to last point (a loop repeats its first sample at `length`).
    pub samples: Vec<PathSample>,
    /// Distance of each control point from the first.
    pub point_distances: Vec<f32>,
    pub length: f32,
    pub width: f32,
    pub closed: bool,
}

impl RoadPath {
    /// Distance from `point` to the centreline (its nearest segment).
    pub fn distance_to(&self, point: [f64; 3]) -> f64 {
        let at = |s: &PathSample| s.position.map(f64::from);
        let mut best = self.samples.first().map_or(f64::MAX, |s| (0..3).map(|k| (at(s)[k] - point[k]).powi(2)).sum::<f64>());
        for pair in self.samples.windows(2) {
            let (a, b) = (at(&pair[0]), at(&pair[1]));
            let ab: [f64; 3] = std::array::from_fn(|k| b[k] - a[k]);
            let len2: f64 = ab.iter().map(|v| v * v).sum();
            let t = if len2 > 0.0 { ((0..3).map(|k| (point[k] - a[k]) * ab[k]).sum::<f64>() / len2).clamp(0.0, 1.0) } else { 0.0 };
            best = best.min((0..3).map(|k| (a[k] + ab[k] * t - point[k]).powi(2)).sum::<f64>());
        }
        best.sqrt()
    }


    /// The span (index of the control point it starts at) holding
    /// `distance`.
    pub fn span_at(&self, distance: f32) -> usize {
        let spans = if self.closed { self.point_distances.len() } else { self.point_distances.len().saturating_sub(1) };
        self.point_distances.partition_point(|&d| d <= distance).saturating_sub(1).min(spans.saturating_sub(1))
    }
}

/// Sample the road through `points` about every `step` units: a loop when
/// `closed`, otherwise from the first point to the last. `None` when the
/// points do not make a road (too few, or not finite).
pub fn road_path(points: &[LayoutPoint], closed: bool, kind: SplineKind, width: f32, step: f32) -> Option<RoadPath> {
    sampled(points, closed, kind, width, step, false)
}

fn sampled(points: &[LayoutPoint], closed: bool, kind: SplineKind, width: f32, step: f32, fine: bool) -> Option<RoadPath> {
    Layout::check_points(points, !closed).ok()?;
    let spline = Spline::with_ends(points, kind, !closed);
    let spans = spline.spans();
    let (table, length) = arc_table(&spline, spans);
    if !(length.is_finite() && length > 0.0 && length <= MAX_LAP) || !(step.is_finite() && step > 0.0) {
        return None;
    }
    let u_at = |s: f64| {
        let i = table.partition_point(|&(_, d)| d < s).clamp(1, table.len() - 1);
        let ((u0, d0), (u1, d1)) = (table[i - 1], table[i]);
        if d1 > d0 { u0 + (u1 - u0) * (s - d0) / (d1 - d0) } else { u0 }
    };
    let point_distances: Vec<f64> = (0..points.len()).map(|i| table[(i * TABLE_STEPS).min(table.len() - 1)].1).collect();
    let widths = Widths::along(points, width, &point_distances, closed.then_some(length));
    let roll = fine.then(|| crate::fine::Roll::new(|s| spline.eval(u_at(s)), points, &point_distances, length, closed));
    let count = ((length / f64::from(step)).ceil() as usize).clamp(1, 100_000);
    let samples = (0..=count)
        .map(|i| {
            let s = length * i as f64 / count as f64;
            let (value, slope) = spline.eval(u_at(s));
            let speed = (slope[0] * slope[0] + slope[1] * slope[1] + slope[2] * slope[2]).sqrt().max(f64::MIN_POSITIVE);
            let f = [slope[0] / speed, slope[1] / speed, slope[2] / speed];
            // Level right = heading x world up; straight up or down keeps +x.
            let flat = f[0].hypot(f[2]);
            let level = if flat > 1e-9 { [-f[2] / flat, 0.0, f[0] / flat] } else { [1.0, 0.0, 0.0] };
            let lift = [level[1] * f[2] - level[2] * f[1], level[2] * f[0] - level[0] * f[2], level[0] * f[1] - level[1] * f[0]];
            let bank = roll.as_ref().map_or(value[3], |roll| roll.bank(s, f));
            let (sin, cos) = bank.to_radians().sin_cos();
            PathSample {
                position: [value[0] as f32, value[1] as f32, value[2] as f32],
                tangent: f.map(|v| v as f32),
                right: std::array::from_fn(|k| (level[k] * cos - lift[k] * sin) as f32),
                up: std::array::from_fn(|k| (lift[k] * cos + level[k] * sin) as f32),
                bank: bank as f32,
                distance: s as f32,
                width: widths.at(s).0 as f32,
            }
        })
        .collect();
    Some(RoadPath { samples, point_distances: point_distances.iter().map(|&d| d as f32).collect(), length: length as f32, width, closed })
}

/// Which way a loop through `points` heads at each of them.
pub(crate) fn headings(points: &[LayoutPoint], kind: SplineKind) -> Vec<[f64; 3]> {
    let spline = Spline::new(points, kind);
    (0..points.len()).map(|i| spline.eval(i as f64).1).map(|v| [v[0], v[1], v[2]]).collect()
}

/// Distance of each control point from the first along the road through
/// `points`, and the road's whole length.
pub fn point_distances(points: &[LayoutPoint], closed: bool, kind: SplineKind) -> Option<(Vec<f64>, f64)> {
    Layout::check_points(points, !closed).ok()?;
    let spline = Spline::with_ends(points, kind, !closed);
    let (table, length) = arc_table(&spline, spline.spans());
    (length.is_finite() && length > 0.0).then(|| ((0..points.len()).map(|i| table[(i * TABLE_STEPS).min(table.len() - 1)].1).collect(), length))
}

fn constant_key(time: f32, value: f32) -> Keyframe {
    Keyframe { interpolation: 2, time, value, tangent_in: 0.0, tangent_out: 0.0 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::curve::TrackFrame;

    fn layout(points: &[(f32, f32, f32, f32)]) -> Layout {
        let points = points.iter().map(|&(x, y, z, bank)| LayoutPoint { x, y, z, bank, width: None, pitch: None, turn: None }).collect();
        Layout { node_spacing: 50.0, key_spacing: 32.0, spline: SplineKind::CatmullRom, ..Layout::bare(points, 96.0) }
    }

    fn square() -> Layout {
        layout(&[(0.0, 0.0, 0.0, 0.0), (0.0, 0.0, -400.0, 0.0), (400.0, 0.0, -400.0, 10.0), (400.0, 0.0, 0.0, 0.0)])
    }

    fn plain(points: &[[f32; 3]]) -> Layout {
        let mut layout: Layout = serde_json::from_str(include_str!("../../../examples/layouts/demo-effects.json")).unwrap();
        layout.effects = Default::default();
        layout.points = points.iter().map(|p| LayoutPoint { x: p[0], y: p[1], z: p[2], ..layout.points[0] }).collect();
        layout
    }

    #[test]
    fn a_look_with_marks_is_cut_without_moving_its_picture() {
        let look = RoadLook { stage: 5, source_from: 1000.0, source_to: 1400.0, at: 300.0, laid: Some(500.0), marks: vec![[0.2, 0.5], [0.6, 0.7]], reversed: false, hidden: false };
        // The retail place shown at a distance along the lap.
        let shown = |look: &RoadLook, s: f32| {
            let share = (s - look.at) / look.length();
            let share = along_marks(&look.marks, if look.reversed { 1.0 - share } else { share }, 1);
            look.source_from + share * (look.source_to - look.source_from)
        };
        for look in [look.clone(), RoadLook { reversed: true, ..look }] {
            let (a, b) = look.split(520.0);
            assert_eq!((a.span(), b.span()), ((300.0, 520.0), (520.0, 800.0)));
            for s in [310.0, 400.0, 519.0, 521.0, 600.0, 640.0, 700.0, 790.0] {
                let part = if s < 520.0 { &a } else { &b };
                assert!((shown(&look, s) - shown(part, s)).abs() < 0.1, "{s}: {} and {}", shown(&look, s), shown(part, s));
            }
            let mut layout = plain(&[[0.0, 0.0, 0.0], [0.0, 0.0, -900.0], [900.0, 0.0, -900.0], [900.0, 0.0, 0.0]]);
            layout.looks = vec![look];
            assert!(!layout.validate(None).0.iter().any(|i| i.message.contains("marks")));
            for marks in [vec![[f32::NAN, 0.5]], vec![[0.5, 0.5], [0.4, 0.6]], vec![[0.5, 1.0]], vec![[0.0, 0.5]]] {
                layout.looks[0].marks = marks;
                assert!(layout.validate(None).0.iter().any(|i| i.message.contains("marks")), "{:?}", layout.looks[0].marks);
            }
        }
    }

    #[test]
    fn a_road_is_as_wide_as_each_of_its_points_says() {
        let mut layout = plain(&[[0.0, 0.0, 0.0], [0.0, 0.0, -900.0], [900.0, 0.0, -900.0], [900.0, 0.0, 0.0]]);
        layout.width = 90.0;
        layout.points[1].width = Some(150.0);
        for fine in [false, true] {
            layout.fine = fine;
            let track = layout.track().unwrap();
            let (sampler, half) = (track.surface_sampler(), |p: LayoutPoint| {
                (0..(track.lap_length() / 5.0) as usize)
                    .filter_map(|k| track.surface_sampler().cross_section(k as f32 * 5.0))
                    .min_by(|a, b| (a.centre[0] - p.x).hypot(a.centre[2] - p.z).total_cmp(&(b.centre[0] - p.x).hypot(b.centre[2] - p.z)))
                    .unwrap()
                    .half_width
            });
            assert!((half(layout.points[1]) - 75.0).abs() < 1.0 && (half(layout.points[3]) - 45.0).abs() < 1.0, "fine {fine}");
            assert!(sampler.length() > 3000.0);
        }
    }

    #[test]
    fn a_fine_road_stays_upright_across_a_jump() {
        // A drop of 300 within 100 units: machines fall the way the road
        // says is down, so it must not say "backwards" there.
        let p = |x: f32, y: f32, z: f32| LayoutPoint { x, y, z, bank: 0.0, width: Some(90.0), pitch: None, turn: None };
        let mut layout = Layout::bare(vec![p(0.0, 300.0, 0.0), p(0.0, 300.0, -400.0), p(0.0, 300.0, -800.0), p(0.0, 300.0, -840.0), p(0.0, 0.0, -910.0), p(0.0, 0.0, -950.0), p(0.0, 0.0, -1300.0), p(800.0, 0.0, -1700.0), p(1600.0, 150.0, -800.0), p(800.0, 300.0, 400.0)], 90.0);
        layout.spline = SplineKind::Cubic;
        layout.fine = true;
        let distances = point_distances(&layout.points, true, SplineKind::Cubic).unwrap().0.into_iter().map(|d| d as f32).collect::<Vec<_>>();
        layout.gaps.push(crate::generate::GapSection { from: distances[2], to: distances[5] });
        let sampler = layout.track().unwrap().surface_sampler();
        let mut upright = 1.0f32;
        for k in 0..=100 {
            let d = distances[2] + (distances[5] - distances[2]) * k as f32 / 100.0;
            upright = upright.min(sampler.cross_section(d).unwrap().up[1]);
        }
        assert!(upright > 0.9, "{upright}");
        // A machine that drops below the hidden road is out of the race: it
        // is down at once.
        let third = sampler.cross_section(distances[2] + (distances[5] - distances[2]) * 0.9).unwrap();
        assert!(third.centre[1] < 5.0, "{:?}", third.centre);
        // It is far down, not far across: nothing to warn of.
        assert!(layout.gaps[0].to - layout.gaps[0].from > MAX_RACED_GAP);
        assert!(!layout.validate(None).0.iter().any(|i| i.message.contains("not likely to be jumped")));
        // What lies after the jump stays where it is.
        let shift = layout.track().unwrap().lap_length() - { let mut plain = layout.clone(); plain.gaps.clear(); plain.track().unwrap().lap_length() };
        assert!(shift.abs() < 6.0, "{shift}");
        // It falls as the landing leans, too: over a leaning one at once.
        let mut leaning = layout.clone();
        leaning.points[5..7].iter_mut().for_each(|p| p.bank = 30.0);
        let samples = leaning.track().unwrap().surface_sampler();
        let up = |part: f32| samples.cross_section(distances[2] + (distances[5] - distances[2]) * part).unwrap().up;
        let same: f32 = up(0.9).iter().zip(up(0.99)).map(|(a, b)| a * b).sum();
        assert!(up(0.99)[1] < 0.9 && same > 0.998, "{:?} {:?}", up(0.9), up(0.99));
        // The computer's racers steer from node to node: it is one step.
        let nodes = layout.track().unwrap().times.windows(2).filter(|t| t[1] - t[0] > 0.0).count();
        let mut whole = layout.clone();
        whole.gaps.clear();
        assert!(nodes < whole.track().unwrap().times.len() - 1, "{nodes}");
        // Points may say how the road stands: this hill's stays upright.
        let mut hill = layout.clone();
        hill.gaps.clear();
        let steep = |l: &Layout| { let s = l.track().unwrap().surface_sampler(); (0..(s.length() / 10.0) as usize).filter_map(|k| s.cross_section(k as f32 * 10.0)).filter(|c| c.centre[0] > 900.0 && c.centre[2] < 300.0).map(|c| c.up[1]).fold(1.0f32, f32::min) };
        assert!(steep(&hill) < 0.995);
        hill.points.iter_mut().for_each(|p| p.pitch = Some(0.0));
        assert!(steep(&hill) > 0.9995, "{}", steep(&hill));
    }

    #[test]
    fn a_cross_section_may_turn_before_the_road_does() {
        // A square corner to the right at (0, -800).
        let mut layout = plain(&[[0.0, 0.0, 0.0], [0.0, 0.0, -600.0], [0.0, 0.0, -700.0], [0.0, 0.0, -795.0], [5.0, 0.0, -800.0], [100.0, 0.0, -800.0], [200.0, 0.0, -800.0], [900.0, 0.0, -800.0], [900.0, 0.0, 600.0], [0.0, 0.0, 600.0]]);
        layout.fine = true;
        let facing = |l: &Layout, x: f32, z: f32| {
            let s = l.track().unwrap().surface_sampler();
            let at = (0..(s.length() / 2.0) as usize).filter_map(|k| s.cross_section(k as f32 * 2.0)).min_by(|a, b| (a.centre[0] - x).hypot(a.centre[2] - z).total_cmp(&(b.centre[0] - x).hypot(b.centre[2] - z))).unwrap();
            // Degrees to the right of -z.
            at.right[2].atan2(at.right[0]).to_degrees()
        };
        let heading: Vec<f64> = headings(&layout.points, layout.spline).iter().map(|h| h[0].atan2(-h[2]).to_degrees()).collect();
        for (i, faces) in [(2, 0.0), (3, 42.0), (4, 48.0), (5, 90.0)] {
            layout.points[i].turn = Some((faces - heading[i]) as f32);
        }
        // Halfway there, it has turned half as far; the road is where it was.
        let half = facing(&layout, 0.0, -747.0);
        assert!((half - 21.0).abs() < 4.0, "{half}");
        assert!((facing(&layout, 52.0, -800.0) - 69.0).abs() < 4.0);
        // Past the points beside those, nothing has changed.
        let mut along = layout.clone();
        along.points.iter_mut().for_each(|p| p.turn = None);
        for (x, z) in [(0.0, -600.0), (400.0, -800.0)] {
            assert!((facing(&layout, x, z) - facing(&along, x, z)).abs() < 0.5);
        }
    }

    #[test]
    fn a_fine_road_stands_upright_without_turning_over() {
        // Up, over the top and down again.
        let mut layout = plain(&[[0.0, 0.0, 0.0], [0.0, 0.0, -600.0], [0.0, 300.0, -900.0], [40.0, 600.0, -600.0], [80.0, 300.0, -300.0], [80.0, 0.0, -600.0], [80.0, 0.0, -1400.0], [900.0, 0.0, -1400.0], [900.0, 0.0, 0.0]]);
        layout.fine = true;
        // Upside down at the top: its right is still +x.
        layout.points[3].bank = 180.0;
        let track = layout.track().unwrap();
        let samples = track.surface_sampler();
        let rights: Vec<[f32; 3]> = (0..(samples.length() / 5.0) as usize).filter_map(|k| samples.cross_section(k as f32 * 5.0)).map(|c| c.right).collect();
        let least = rights.windows(2).map(|w| (0..3).map(|k| w[0][k] * w[1][k]).sum::<f32>()).fold(1.0, f32::min);
        assert!(least > 0.95, "the road never jumps to another side: {least}");
        let warned = layout.validate(None).0.into_iter().filter(|i| i.message.contains("the road rolls")).count();
        assert_eq!(warned, 0, "a bank of 180 at the top is no roll");
    }

    #[test]
    fn old_layouts_do_not_gain_open_track_fields() {
        let text = serde_json::to_string(&square()).unwrap();
        for field in ["open", "start", "roads"] {
            assert!(!text.contains(&format!("\"{field}\"")), "{field} is written only when set");
        }
        let mut open = square();
        open.open = true;
        open.start = 2;
        open.roads.push(Road { points: square().points[..2].to_vec(), ..Road::default() });
        let text = serde_json::to_string(&open).unwrap();
        assert_eq!(serde_json::from_str::<Layout>(&text).unwrap(), open);
        assert!(!text.contains("closed") && !text.contains("hidden"), "a road's flags are written only when set");
    }

    #[test]
    fn an_open_road_runs_from_its_first_point_to_its_last() {
        for kind in [SplineKind::Cubic, SplineKind::CatmullRom] {
            let points = square().points;
            let open = road_path(&points, false, kind, 96.0, 10.0).unwrap();
            let closed = road_path(&points, true, kind, 96.0, 10.0).unwrap();
            let near = |a: [f32; 3], p: LayoutPoint| (a[0] - p.x).hypot(a[2] - p.z) < 0.01;
            assert!(near(open.samples[0].position, points[0]) && near(open.samples.last().unwrap().position, points[3]), "{kind:?}: ends on its end points");
            assert!(near(closed.samples.last().unwrap().position, points[0]), "{kind:?}: a loop returns to its first point");
            assert!(open.length < closed.length - 300.0, "{kind:?}: no closing span ({} vs {})", open.length, closed.length);
            assert!(open.samples.windows(2).all(|w| w[1].distance > w[0].distance), "{kind:?}: distances rise");
            assert_eq!(open.point_distances.len(), 4);
            assert!((open.point_distances[3] - open.length).abs() < 0.01 && open.point_distances[0] == 0.0);
            for (i, &d) in open.point_distances.iter().enumerate() {
                let sample = open.samples.iter().min_by(|a, b| (a.distance - d).abs().total_cmp(&(b.distance - d).abs())).unwrap();
                assert!((sample.position[0] - points[i].x).hypot(sample.position[2] - points[i].z) < 6.0, "{kind:?}: passes point {i}");
            }
            assert_eq!((open.span_at(0.0), open.span_at(open.length), open.span_at(open.point_distances[1] + 1.0)), (0, 2, 1));
            assert_eq!(closed.span_at(closed.length - 1.0), 3, "{kind:?}: a loop's last span starts at its last point");
            let s = open.samples[1];
            assert!(s.tangent[2] < -0.9 && s.right[0] > 0.9 && s.up[1] > 0.9, "{kind:?}: heading -z, right is +x, up is +y");
        }
        let two = &square().points[..2];
        assert!(road_path(two, false, SplineKind::Cubic, 96.0, 10.0).is_some(), "two points make an open road");
        assert!(road_path(two, true, SplineKind::Cubic, 96.0, 10.0).is_none(), "but not a loop");
        let banked = [LayoutPoint { x: 0.0, y: 0.0, z: 0.0, bank: 90.0, width: None, pitch: None, turn: None }, LayoutPoint { x: 0.0, y: 0.0, z: -100.0, bank: 90.0, width: None, pitch: None, turn: None }];
        let s = road_path(&banked, false, SplineKind::Cubic, 96.0, 10.0).unwrap().samples[3];
        assert!(s.right[1] < -0.99, "bank 90 = right edge straight down");
    }

    #[test]
    fn open_laps_and_loose_roads_do_not_build() {
        let mut l = square();
        assert!(l.track().is_ok());
        l.open = true;
        assert_eq!(l.track().unwrap_err(), GenerateError::OpenLap);
        assert_eq!(l.point_times().unwrap_err(), GenerateError::OpenLap);
        assert!(l.check().is_ok() && l.check_grid_start().is_ok(), "an open lap road is still a valid layout");
        let (issues, track) = l.validate(None);
        assert!(track.is_none(), "an open lap road is drawn plain");
        assert!(!issues.iter().any(|i| i.severity == Severity::Error), "but it can be raced: {issues:?}");
        assert!(issues.iter().any(|i| i.severity == Severity::Warning && i.message.contains("not a closed lap")), "{issues:?}");
        l.points.rotate_left(2);
        assert!(l.check_grid_start().is_err(), "the start line is where `start` says");
        l.start = 2;
        assert!(l.check_grid_start().is_ok());
        l = square();
        l.start = 1;
        assert!(l.check().is_err(), "a closed lap road starts at point 0");
        l.start = 0;
        l.roads.push(Road { points: vec![LayoutPoint { x: 900.0, y: 300.0, z: 0.0, bank: 0.0, width: None, pitch: None, turn: None }, LayoutPoint { x: 900.0, y: 400.0, z: -300.0, bank: 0.0, width: None, pitch: None, turn: None }], ..Road::default() });
        assert_eq!(l.track().unwrap_err(), GenerateError::LooseRoads(1));
        let (issues, track) = l.validate(None);
        assert!(track.is_some(), "the lap still previews");
        assert!(!issues.iter().any(|i| i.severity == Severity::Error), "{issues:?}");
        assert!(issues.iter().any(|i| i.severity == Severity::Warning && i.message.contains("left out of the race")), "{issues:?}");
        l.roads[0].hidden = true;
        assert!(l.track().is_ok() && l.active().roads.is_empty(), "a hidden road is left out of the build");
        l.roads[0].closed = true;
        assert!(l.check().is_err(), "a loop needs three points");
        l.roads[0].closed = false;
        l.roads[0].points.truncate(1);
        assert!(l.check().is_err(), "a road needs two points");
        l.roads = vec![Road { points: square().points, ..Road::default() }; 200];
        assert!(l.check().is_ok(), "any number of roads");
    }

    /// A long open lap road with the start line in its middle, and a road
    /// in the sky past its last end.
    fn incomplete() -> Layout {
        let mut l = layout(&[
            (-600.0, 0.0, 700.0, 0.0),
            (0.0, 0.0, 600.0, 0.0),
            (0.0, 0.0, 0.0, 0.0),
            (0.0, 0.0, -800.0, 0.0),
            (500.0, 0.0, -1400.0, 0.0),
            (1400.0, 0.0, -1400.0, 0.0),
        ]);
        l.open = true;
        l.start = 2;
        l.spline = SplineKind::Cubic;
        let p = |x, y, z| LayoutPoint { x, y, z, bank: 0.0, width: None, pitch: None, turn: None };
        // Drawn toward the lap's end: it is bridged in reversed.
        l.roads.push(Road { points: vec![p(3200.0, 300.0, 300.0), p(3000.0, 250.0, -600.0), p(2300.0, 200.0, -1300.0)], ..Road::default() });
        l.effects.dash = vec![serde_json::from_str(r#"{"at": 300}"#).unwrap(), serde_json::from_str(r#"{"at": -200}"#).unwrap(), serde_json::from_str(r#"{"at": 9000}"#).unwrap()];
        l
    }

    #[test]
    fn an_incomplete_track_is_raced_as_a_lap_with_gaps() {
        let l = incomplete();
        assert_eq!(l.track().unwrap_err(), GenerateError::OpenLap);
        let (drive, notes) = l.drivable().unwrap();
        assert!(!drive.open && drive.start == 0 && drive.roads.is_empty());
        assert_eq!(drive.points.len(), 9);
        assert_eq!(drive.points[0], l.points[2], "the lap begins at the start line");
        assert_eq!(drive.points[3], l.points[5], "runs to the lap road's last end");
        assert_eq!((drive.points[4].x, drive.points[6].x), (2300.0, 3200.0), "then the road, nearest end first");
        assert_eq!(drive.points[7..], l.points[..2], "then the lap road's part before the line");
        let (distances, lap) = point_distances(&drive.points, true, drive.spline).unwrap();
        assert_eq!(drive.gaps.len(), 2, "{notes:?}");
        let near = |a: f32, b: f64| (f64::from(a) - b).abs() < 0.01;
        assert!(near(drive.gaps[0].from, distances[3]) && near(drive.gaps[0].to, distances[4]), "between the lap's end and the road");
        assert!(near(drive.gaps[1].from, distances[6]) && near(drive.gaps[1].to, distances[7]), "and from the road back to the lap's first end (1,200 of road before the line)");
        // Pads: after the line as placed, before it at the lap's end, off the road dropped.
        assert_eq!(drive.effects.dash.len(), 2, "{notes:?}");
        assert_eq!(drive.effects.dash[0].at, 300.0);
        assert!(near(drive.effects.dash[1].at, lap - 200.0));
        assert!(notes[0].contains("2 gap(s)") && notes.iter().any(|n| n.contains("1 item(s) lie beyond")), "{notes:?}");
        // It generates: the road is a sliver without rails across each gap, and undrawn.
        let track = drive.track().unwrap();
        let middle = (drive.gaps[0].from + drive.gaps[0].to) / 2.0;
        let t = |d: f32| LOOP_TIME * d / track.lap_length();
        assert_eq!(track.chain.width(t(middle)), crate::generate::GAP_WIDTH);
        assert_eq!(track.chain.width(t(300.0)), 96.0);
        assert_eq!(track.rail_sections().iter().filter(|r| r.rails == crate::generate::Rails::None).count(), 2);
        let drawn = |d: f32| {
            track.road_strips(600).iter().flatten().any(|v| {
                let s = track.surface_sampler().point(d, 0.0).0;
                (v[0] - s[0]).hypot(v[2] - s[2]) < 60.0 && (v[1] - s[1]).abs() < 30.0
            })
        };
        assert!(drawn(300.0) && !drawn(middle), "no road is drawn in a gap");
        // The grid's road: a lap road that starts at the line gets an apron before it.
        let mut short = l.clone();
        short.points.drain(..2);
        short.start = 0;
        short.effects.dash.truncate(1);
        let (drive, _) = short.drivable().unwrap();
        let (_, lap) = point_distances(&drive.points, true, drive.spline).unwrap();
        assert!(near(drive.gaps[1].to, lap - GRID_APRON), "the last gap stops 450 short of the line: {:?} of {lap}", drive.gaps[1]);
        assert!(drive.track().is_ok());
        // Jump plates: one across the road before each gap.
        let mut jumps = l.clone();
        jumps.jump_at_ends = true;
        let (drive, notes) = jumps.drivable().unwrap();
        let plates: Vec<_> = drive.effects.surfaces.iter().filter(|p| p.layer == gx_formats::coli_layout::SURFACE_JUMP).collect();
        assert_eq!(plates.len(), 2, "{notes:?}");
        assert!(plates.iter().zip(&drive.gaps).all(|(p, g)| p.to == g.from - 5.0 && p.to - p.from == JUMP_PLATE));
        assert!(drive.track().unwrap().surface_polygons(&drive.effects).is_ok(), "the plates lie on road");
        // A complete track comes back as it is.
        let whole = square();
        assert_eq!(whole.drivable().unwrap(), (whole, vec![]));
    }

    #[test]
    fn a_gap_that_ends_higher_or_is_too_long_is_cautioned() {
        // Race rg1: the first branch road's gap climbed 32 and was not
        // crossed; the second's dropped 15 and was.
        let mut layout: Layout = serde_json::from_str(include_str!("../../../examples/layouts/demo-branches.json")).unwrap();
        layout.branches[0].gaps.push(crate::generate::GapSection { from: 600.0, to: 850.0 });
        layout.branches[1].gaps.push(crate::generate::GapSection { from: 600.0, to: 750.0 });
        let cautions = |layout: &Layout| -> Vec<String> { layout.validate(None).0.into_iter().filter(|i| i.message.contains("not likely to be jumped")).map(|i| i.message).collect() };
        let found = cautions(&layout);
        assert!(found.len() == 1 && found[0].contains("branch road at 800") && found[0].contains("32 higher"), "{found:?}");
        // On the lap: level and 300 long is too long; 200 is not cautioned.
        let mut lap: Layout = serde_json::from_str(include_str!("../../../examples/layouts/demo-branches.json")).unwrap();
        lap.branches.clear();
        for point in &mut lap.points {
            point.y = 600.0;
        }
        lap.gaps.push(crate::generate::GapSection { from: 1000.0, to: 1300.0 });
        assert!(cautions(&lap).iter().any(|m| m.contains("300 long")), "{:?}", cautions(&lap));
        lap.gaps[0].to = 1200.0;
        assert!(cautions(&lap).is_empty(), "{:?}", cautions(&lap));
    }

    #[test]
    fn the_gaps_example_generates_finite_course_data() {
        let layout: Layout = serde_json::from_str(include_str!("../../../examples/layouts/demo-gaps.json")).unwrap();
        let (drive, _) = layout.drivable().unwrap();
        let track = drive.track().unwrap();
        let (records, length) = track.checkpoints();
        let text = format!("{records:?} {length} {:?}", track.chain);
        for bad in ["NaN", "inf"] {
            let at = text.find(bad);
            assert!(at.is_none(), "{bad} in the course data: …{}…", &text[at.unwrap().saturating_sub(300)..(at.unwrap() + 100).min(text.len())]);
        }
        assert!(track.chain.segments.iter().flat_map(|s| &s.channels).all(|c| c.keys.len() <= MAX_CURVE_KEYS), "a long lap keeps to the raced key count");
        let pads = format!("{:?} {:?}", track.dash_frames(&drive.effects).unwrap(), track.surface_polygons(&drive.effects).unwrap());
        assert!(!pads.contains("NaN") && !pads.contains("inf"), "NaN in the pads: {pads}");
        // The minimap leaves the gaps out: lit where there is road, dark in a gap.
        let gap = drive.gaps[0];
        let over = track.surface_sampler().point((gap.from + gap.to) / 2.0, 0.0).0;
        let camera = gx_formats::minimap::MinimapCamera { fov_degrees: 60.0, eye: [over[0], over[1] + 1500.0, over[2] + 1.0], target: over };
        let map = crate::minimap::render(&track, &camera);
        let grey_at = |d: f32| {
            let p = track.surface_sampler().point(d, 0.0).0;
            let dot = crate::minimap::render_centreline(&[p, [p[0] + 1.0, p[1], p[2]]], None, &camera);
            // The middle of the dot's blob is the point's pixel.
            let size = crate::minimap::SIZE;
            let lit: Vec<usize> = (0..dot.grey.len()).filter(|&i| dot.grey[i] > 0).collect();
            let (x, y) = (lit.iter().map(|i| i % size).sum::<usize>() / lit.len(), lit.iter().map(|i| i / size).sum::<usize>() / lit.len());
            map.grey[y * size + x]
        };
        assert!(grey_at(gap.from - 200.0) > 0 && grey_at(gap.to + 200.0) > 0, "road is on the map");
        assert_eq!(grey_at((gap.from + gap.to) / 2.0), 0, "a gap is not");
        let graph = format!("{:?}", track.to_graph());
        assert!(!graph.contains("NaN") && !graph.contains("inf"), "NaN in the graph");
    }

    #[test]
    fn a_texture_adjustment_recolours_pixels_and_keeps_alpha() {
        let same = Adjust::default();
        assert!(same.is_identity() && same.is_sound());
        let mut pixels = vec![200, 40, 40, 77, 0, 0, 0, 255];
        same.apply(&mut pixels);
        assert_eq!(pixels, [200, 40, 40, 77, 0, 0, 0, 255]);
        let near = |a: [u8; 3], b: [u8; 3]| a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= 1);
        // A third of the way round the wheel: red becomes green.
        assert!(near(Adjust { hue: 120.0, ..same }.colour([200, 40, 40]), [40, 200, 40]));
        assert!(near(Adjust { hue: -120.0, ..same }.colour([200, 40, 40]), [40, 40, 200]));
        // No saturation: grey at the colour's brightest channel.
        assert!(near(Adjust { saturation: 0.0, ..same }.colour([200, 40, 40]), [200, 200, 200]));
        assert!(near(Adjust { brightness: -0.5, ..same }.colour([200, 100, 0]), [72, 0, 0]));
        assert!(near(Adjust { contrast: 0.0, ..same }.colour([200, 100, 0]), [128, 128, 128]));
        assert!(near(Adjust { tint: [255, 128, 0], ..same }.colour([200, 200, 200]), [200, 100, 0]));
        assert!(near(Adjust { invert: true, ..same }.colour([255, 0, 100]), [0, 255, 155]));
        let mut pixels = vec![200, 40, 40, 77];
        Adjust { hue: 120.0, ..same }.apply(&mut pixels);
        assert_eq!(pixels[3], 77, "alpha is kept");
        assert!(!Adjust { hue: 400.0, ..same }.is_sound() && !Adjust { saturation: f32::NAN, ..same }.is_sound());
        // A mesh keeps an adjustment per layer; one that changes nothing is not kept, and old files read.
        let mut part: DesignPart = serde_json::from_str(r#"{"name":"m","material":{"stage":1,"model":"M","submesh":0},"points":[],"along":[]}"#).unwrap();
        assert!(part.adjustment(0).is_none());
        part.set_adjustment(1, Adjust { hue: 30.0, ..same });
        assert_eq!(part.adjust, [None, Some(Adjust { hue: 30.0, ..same })]);
        let text = serde_json::to_string(&part).unwrap();
        assert_eq!(serde_json::from_str::<DesignPart>(&text).unwrap(), part);
        assert!(serde_json::from_str::<Adjust>(r#"{"hue":30}"#).unwrap() == Adjust { hue: 30.0, ..same }, "left-out values are the unchanged ones");
        part.set_adjustment(1, same);
        assert!(part.adjust.is_empty() && !serde_json::to_string(&part).unwrap().contains("adjust"));
    }

    #[test]
    fn a_design_mesh_is_moved_sized_and_retiled() {
        let point = |across: f32, u: f32| SectionPoint { across, above: 1.0, normal: [0.0, 1.0, 0.0], tail: vec![u, 0.0, 2.0 * u, 0.5] };
        let mut part = DesignPart { name: String::new(), material: MaterialRef { stage: 1, model: "M".into(), submesh: 0 }, points: vec![point(0.1, 0.0), point(0.2, 1.0), point(0.3, 2.0)], along: vec![0.0, 0.05, 0.0, -0.1], textures: Vec::new(), adjust: Vec::new(), barrier: false, hidden: false };
        let near = |a: f32, b: f32| (a - b).abs() < 1e-5;
        assert!(near(part.span().0, 0.2) && near(part.span().1, 0.2));
        part.place(-0.1, 0.4);
        assert!(near(part.points[0].across, -0.3) && near(part.points[1].across, -0.1) && near(part.points[2].across, 0.1));
        part.raise(-3.0);
        assert!(part.points.iter().all(|p| near(p.above, -2.0)));
        // The fastest layer sets the length of a repeat; the layers keep their pace against one another.
        assert!(near(part.tile_along().unwrap(), 10.0));
        part.set_tile_along(20.0);
        assert!(near(part.along[1], 0.025) && near(part.along[3], -0.05));
        assert!(near(part.repeats_across().unwrap(), 2.0));
        part.set_repeats_across(4.0);
        assert!(near(part.points[2].tail[0], 4.0) && near(part.points[2].tail[2], 8.0) && near(part.points[2].tail[3], 0.5) && near(part.points[0].tail[0], 0.0));
        // An upright mesh has no width to change; one whose texture does not run has no tiling.
        let mut wall = DesignPart { points: vec![point(0.5, 0.0), point(0.5, 0.0)], along: vec![0.0; 4], ..part.clone() };
        wall.place(0.4, 3.0);
        assert!(wall.points.iter().all(|p| near(p.across, 0.4)));
        assert!(wall.tile_along().is_none() && wall.repeats_across().is_none());
        wall.set_tile_along(5.0);
        assert_eq!(wall.along, vec![0.0; 4]);
    }

    #[test]
    fn texture_refs_take_a_png_path_or_a_retail_texture() {
        let json = r#"{"points": [{"x":0,"y":0,"z":0}], "road_texture": "art/road.png", "barrier_texture": {"stage": 25, "texture": 12}}"#;
        let parsed: Layout = serde_json::from_str(json).unwrap();
        assert_eq!(parsed.road_texture, Some(TextureRef::Png("art/road.png".into())));
        assert_eq!(parsed.barrier_texture, Some(TextureRef::Retail { stage: 25, texture: 12 }));
        let value: serde_json::Value = serde_json::to_value(&parsed).unwrap();
        assert_eq!(value["road_texture"], "art/road.png", "a PNG stays a plain string");
        assert_eq!(value["barrier_texture"], serde_json::json!({"stage": 25, "texture": 12}));
        let mut l = layout(&[(0.0, 0.0, 0.0, 0.0), (0.0, 0.0, -100.0, 0.0), (100.0, 0.0, -100.0, 0.0)]);
        l.road_texture = Some(TextureRef::Retail { stage: 0, texture: 1 });
        assert_eq!(l.asset_problems().len(), 1, "stage 0 is refused");
        l.road_texture = Some(TextureRef::Retail { stage: 50, texture: 1 });
        assert!(l.asset_problems().is_empty());
        l.road_texture = Some(TextureRef::Png(" ".into()));
        assert_eq!(l.asset_problems().len(), 1, "an empty path is a problem (the editor clears it before)");
    }

    #[test]
    fn retail_scenery_round_trips_is_checked_and_hides() {
        let mut layout = layout(&[(0.0, 0.0, 0.0, 0.0), (0.0, 0.0, -100.0, 0.0), (100.0, 0.0, -100.0, 0.0)]);
        assert!(!serde_json::to_string(&layout).unwrap().contains("retail_scenery"), "unset retail scenery is not written");
        let json = r#"{"points": [{"x":0,"y":0,"z":0}],
                        "retail_scenery": [{"stage": 25, "model": "SAN_BIG_GATE", "position": [0, 0, -120]},
                                           {"stage": 15, "model": "FIR_GROCK01", "position": [300, 10, 500], "yaw": 90, "scale": 0.5, "hidden": true}]}"#;
        let parsed: Layout = serde_json::from_str(json).unwrap();
        let gate = &parsed.retail_scenery[0];
        assert_eq!((gate.stage, gate.model.as_str(), gate.yaw, gate.scale, gate.hidden), (25, "SAN_BIG_GATE", 0.0, 1.0, false), "yaw, scale and hidden default");
        assert!(parsed.retail_scenery[1].hidden);
        let text = serde_json::to_string(&parsed).unwrap();
        assert_eq!(text.matches("hidden").count(), 1, "hidden is written only when set");
        assert_eq!(serde_json::from_str::<Layout>(&text).unwrap(), parsed);
        assert_eq!(parsed.active().retail_scenery, vec![gate.clone()], "hidden models are not built");
        layout.retail_scenery = parsed.retail_scenery.clone();
        assert!(layout.asset_problems().is_empty());
        let good = gate.clone();
        for bad in [
            PlacedModel { stage: 0, ..good.clone() },
            PlacedModel { stage: 51, ..good.clone() },
            PlacedModel { model: " ".into(), ..good.clone() },
            PlacedModel { model: "A\0B".into(), ..good.clone() },
            PlacedModel { model: "É".into(), ..good.clone() },
            PlacedModel { position: [f32::NAN, 0.0, 0.0], ..good.clone() },
            PlacedModel { position: [1e9, 0.0, 0.0], ..good.clone() },
            PlacedModel { yaw: f32::INFINITY, ..good.clone() },
            PlacedModel { scale: 0.0, ..good.clone() },
            PlacedModel { scale: 5000.0, ..good.clone() },
        ] {
            let mut l = layout.clone();
            l.retail_scenery = vec![bad.clone()];
            assert_eq!(l.asset_problems().len(), 1, "{bad:?}");
        }
        let mut l = layout.clone();
        l.retail_scenery = vec![good; 500];
        assert!(l.asset_problems().is_empty(), "any number of them");
    }

    #[test]
    fn custom_asset_fields_round_trip_and_are_checked() {
        let mut layout = layout(&[(0.0, 0.0, 0.0, 0.0), (0.0, 0.0, -100.0, 0.0), (100.0, 0.0, -100.0, 0.0)]);
        assert!(layout.asset_problems().is_empty());
        let plain = serde_json::to_string(&layout).unwrap();
        assert!(!plain.contains("texture") && !plain.contains("scenery"), "unset assets are not written");
        let json = r#"{"points": [{"x":0,"y":0,"z":0}], "road_texture": "art/road.png", "road_texture_tile": [48, 96],
                        "barrier_texture": "b.png", "barrier_texture_tile": 32,
                        "scenery": [{"model": "tree.glb", "position": [10, 0, -40]}, {"model": "rock.glb", "position": [1, 2, 3], "yaw": 90, "scale": 2.5}]}"#;
        let parsed: Layout = serde_json::from_str(json).unwrap();
        assert_eq!(parsed.road_texture, Some(TextureRef::Png("art/road.png".into())));
        assert_eq!(parsed.road_texture_tile, Some([48.0, 96.0]));
        assert_eq!((parsed.scenery[0].yaw, parsed.scenery[0].scale), (0.0, 1.0), "yaw and scale default");
        assert_eq!(parsed.scenery[1].scale, 2.5);
        assert_eq!(serde_json::from_str::<Layout>(&serde_json::to_string(&parsed).unwrap()).unwrap(), parsed);
        layout.scenery = parsed.scenery.clone();
        assert!(layout.asset_problems().is_empty());
        let ok_s = Scenery { model: "m.glb".into(), position: [0.0; 3], yaw: 0.0, pitch: 0.0, roll: 0.0, scale: 1.0, scale_xyz: None, bake_collision: false, behavior: Default::default() };
        for bad in [
            Scenery { scale: 0.0, ..ok_s.clone() },
            Scenery { position: [f32::NAN, 0.0, 0.0], ..ok_s.clone() },
            Scenery { position: [1e9, 0.0, 0.0], ..ok_s.clone() },
            Scenery { yaw: f32::INFINITY, ..ok_s.clone() },
            Scenery { scale: 5000.0, ..ok_s.clone() },
            Scenery { model: " ".into(), ..ok_s.clone() },
        ] {
            let mut l = layout.clone();
            l.scenery = vec![bad];
            assert_eq!(l.asset_problems().len(), 1);
        }
        let mut l = layout.clone();
        l.scenery = vec![layout.scenery[0].clone(); 500];
        assert!(l.asset_problems().is_empty(), "any number of them");
        for tile in [[0.0, 8.0], [8.0, -1.0], [f32::NAN, 8.0], [1e9, 8.0]] {
            let mut l = layout.clone();
            l.road_texture_tile = Some(tile);
            assert!(!l.asset_problems().is_empty(), "{tile:?}");
        }
        layout.barrier_texture_tile = Some(0.0);
        assert!(!layout.asset_problems().is_empty());
        layout.barrier_texture_tile = None;
        layout.road_texture = Some(TextureRef::Png(" ".into()));
        assert!(!layout.asset_problems().is_empty());
    }

    #[test]
    fn the_tunnel_example_builds_a_tunnel_section() {
        let layout: Layout = serde_json::from_str(include_str!("../../../examples/layouts/demo-tunnel.json")).unwrap();
        let track = layout.track().unwrap();
        assert!(matches!(track.shape_sections()[0].shape, crate::generate::Shape::Tunnel { .. }));
    }

    #[test]
    fn point_times_follow_arc_length_and_land_on_the_points() {
        let layout: Layout = serde_json::from_str(include_str!("../../../examples/layouts/demo-rails.json")).unwrap();
        let times = layout.point_times().unwrap();
        assert_eq!(times.len(), layout.points.len());
        assert_eq!(times[0], 0.0);
        assert!(times.windows(2).all(|w| w[0] < w[1]) && *times.last().unwrap() < LOOP_TIME);
        let track = layout.track().unwrap();
        for (p, &t) in layout.points.iter().zip(&times) {
            let c = track.chain.translation(t);
            let miss = ((c[0] - p.x).powi(2) + (c[1] - p.y).powi(2) + (c[2] - p.z).powi(2)).sqrt();
            assert!(miss < 1.0, "point {p:?} is {miss} from the curve at its time");
        }
    }

    #[test]
    fn hidden_items_stay_in_the_layout_but_off_the_track() {
        let mut layout: Layout = serde_json::from_str(include_str!("../../../examples/layouts/demo-rails.json")).unwrap();
        let json = serde_json::to_string(&layout).unwrap();
        assert!(!json.contains("hidden"), "visible items serialise as before");
        layout.rails[1].hidden = true;
        // A hidden stretch may break the rules: it is not built.
        layout.rails.push(crate::generate::RailSection { from: 0.0, to: 10.0, rails: crate::generate::Rails::None, hidden: true });
        layout.effects.dash.push(crate::generate::DashPlate { at: 700.0, lateral: 0.0, length: 20.0, width: 20.0, hidden: true });
        let track = layout.track().unwrap();
        { use crate::generate::Rails; assert_eq!(track.rail_sections().iter().map(|r| r.rails).collect::<Vec<_>>(), [Rails::None, Rails::Left]); }
        let active = layout.active();
        assert_eq!(active.rails.len(), 2);
        assert!(active.effects.dash.iter().all(|d| !d.hidden));
        let back: Layout = serde_json::from_str(&serde_json::to_string(&layout).unwrap()).unwrap();
        assert_eq!(back, layout, "hidden round-trips");
    }

    #[test]
    fn the_profiles_example_builds_its_raced_stretches() {
        use crate::generate::ProfileKind;
        let mut layout: Layout = serde_json::from_str(include_str!("../../../examples/layouts/demo-profiles.json")).unwrap();
        let track = layout.track().unwrap();
        let kinds: Vec<_> = track.profile_sections().iter().map(|p| p.kind).collect();
        assert_eq!(kinds, [ProfileKind::BankRight, ProfileKind::Bowl, ProfileKind::Hump, ProfileKind::BankLeft]);
        assert_eq!(track.built_profiles().len(), 4);
        layout.profiles[2].hidden = true;
        assert_eq!(layout.track().unwrap().profile_sections().len(), 3, "hidden stretches are not built");
        assert_eq!(layout.active().profiles.len(), 3);
    }

    #[test]
    fn roads_can_run_upside_down() {
        let mut layout: Layout = serde_json::from_str(include_str!("../../../examples/layouts/demo-rails.json")).unwrap();
        layout.rails.clear();
        let i = layout.points.len() / 2;
        layout.points[i].bank = 180.0;
        let track = layout.track().unwrap();
        // The road's up vector at that point faces down.
        let p = layout.points[i];
        let d = track.road_samples().iter().min_by(|a, b| {
            let dist = |s: &crate::generate::RoadSample| (s.centre[0] - p.x).powi(2) + (s.centre[2] - p.z).powi(2);
            dist(a).total_cmp(&dist(b))
        }).unwrap().distance;
        let frame = track.surface_frame(d, 0.0).unwrap();
        assert!(frame.up[1] < -0.9, "{:?}", frame.up);
        // Too fast a roll is a warning, not an error; past ±7200° is refused.
        let (issues, built) = layout.validate(None);
        assert!(built.is_some() && issues.iter().all(|i| i.severity != Severity::Error), "{issues:?}");
        layout.points[i].bank = 7201.0;
        assert!(layout.track().is_err());
        layout.points[i].bank = 360.0;
        layout.points[i + 1].bank = 0.0;
        let (issues, _) = layout.validate(None);
        assert!(issues.iter().any(|i| i.severity == Severity::Warning && i.message.contains("rolls")), "{issues:?}");
    }

    #[test]
    fn the_branches_example_builds_two_routes_per_junction() {
        // The halves style (races b1–b4); coincident is tested below.
        let mut layout: Layout = serde_json::from_str(include_str!("../../../examples/layouts/demo-branches.json")).unwrap();
        for branch in &mut layout.branches {
            branch.style = crate::generate::BranchStyle::Halves;
        }
        let track = layout.track().unwrap();
        assert_eq!(track.branch_sections().len(), 2);
        let graph = track.to_graph();
        let with_routes: Vec<usize> = graph.routes.iter().enumerate().filter(|(_, r)| !r.is_empty()).map(|(i, _)| i).collect();
        assert_eq!(with_routes.len(), 6, "each junction: entry, apart, exit");
        assert!(graph.routes.iter().flatten().all(|route| route.len() == 2), "route segment then road leaf");
        let flags = |s: &gx_formats::coli_layout::GeneratedSegment| u32::from_be_bytes(s.fields[0..4].try_into().unwrap());
        // While the roads overlap each keeps only its outer rail; apart, the
        // rails `apart_rails` allows (none where the other road lies level).
        let parts: Vec<Vec<u32>> = with_routes.iter().map(|&c| graph.routes[c].iter().map(|r| flags(&r[1])).collect()).collect();
        for (junction, rails) in parts.chunks(3).zip(&track.branch_rails) {
            assert_eq!(junction[1], rails.map(|r| 0x0200_0000 | r.bits()), "{parts:x?}");
            for part in [&junction[0], &junction[2]] {
                assert!(part.iter().all(|f| f & 0xc00 != 0xc00 && f & 0xc00 != 0) && part[0] & 0xc00 != part[1] & 0xc00, "{parts:x?}");
            }
        }
        assert!(graph.routes.iter().flatten().all(|r| flags(&r[0]) == crate::generate::ROUTE_FLAGS));
        // Branch selectors: route k (and its leaf) only applies in record k.
        let selector = |s: &gx_formats::coli_layout::GeneratedSegment| u32::from_be_bytes(s.fields[0x4c..0x50].try_into().unwrap());
        for routes in graph.routes.iter().filter(|r| !r.is_empty()) {
            let selectors: Vec<[u32; 2]> = routes.iter().map(|r| [selector(&r[0]), selector(&r[1])]).collect();
            assert_eq!(selectors, [[1, 1], [2, 2]]);
        }
        // Junction nodes carry two more records; the rest none.
        let junction_nodes = graph.extra_checkpoints.iter().filter(|e| e.len() == 2).count();
        // Record 0 of a junction node is the bare path (retail: width 0–1).
        let width = |record: &[u8; 0x50]| f32::from_be_bytes(record[0x48..0x4c].try_into().unwrap());
        for (node, extra) in graph.extra_checkpoints.iter().enumerate() {
            if !extra.is_empty() {
                assert!(width(&graph.checkpoints[node]) < 2.0 && extra.iter().all(|r| width(r) > 20.0), "node {node}");
            }
        }
        assert!(junction_nodes > 20 && graph.extra_checkpoints.iter().all(|e| e.is_empty() || e.len() == 2), "{junction_nodes}");
        // Route B really goes elsewhere: its road strips reach the branch points.
        let road: Vec<[f32; 8]> = track.road_strips(512).into_iter().flatten().collect();
        for p in layout.branches.iter().flat_map(|b| &b.points) {
            let near = road.iter().map(|v| ((v[0] - p.x).powi(2) + (v[2] - p.z).powi(2)).sqrt()).fold(f32::MAX, f32::min);
            assert!(near < 150.0, "route B passes near ({}, {}): {near}", p.x, p.z);
        }
    }

    #[test]
    fn a_coincident_branch_starts_on_the_whole_road_and_keeps_every_rail() {
        let mut layout: Layout = serde_json::from_str(include_str!("../../../examples/layouts/demo-branches.json")).unwrap();
        for branch in &mut layout.branches {
            branch.style = crate::generate::BranchStyle::Coincident;
        }
        let plain: Layout = serde_json::from_str(include_str!("../../../examples/layouts/demo-branches.json")).unwrap();
        assert_eq!(plain, layout, "coincident is the default");
        assert!(!serde_json::to_string(&layout).unwrap().contains("style"), "the default style is not written");
        let mut halves = layout.clone();
        halves.branches[0].style = crate::generate::BranchStyle::Halves;
        let json = serde_json::to_string(&halves).unwrap();
        assert!(json.contains("\"style\":\"halves\""));
        assert_eq!(serde_json::from_str::<Layout>(&json).unwrap(), halves);
        let track = layout.track().unwrap();
        let graph = track.to_graph();
        let flags = |s: &gx_formats::coli_layout::GeneratedSegment| u32::from_be_bytes(s.fields[0..4].try_into().unwrap());
        let leaves: Vec<u32> = graph.routes.iter().flatten().map(|r| flags(&r[1])).collect();
        assert!(!leaves.is_empty() && leaves.iter().all(|&f| f == 0x0200_0c00), "both rails on both routes in every part: {leaves:x?}");
        // At the meet both routes are the whole road: full width (leaf sx),
        // no offset (leaf tx), in the entry part of each junction.
        let value = |k: &[u8; 20]| f32::from_be_bytes(k[8..12].try_into().unwrap());
        let entries: Vec<&Vec<Vec<gx_formats::coli_layout::GeneratedSegment>>> = graph.routes.iter().filter(|r| !r.is_empty()).step_by(3).collect();
        assert_eq!(entries.len(), 2);
        for routes in entries {
            for route in routes {
                let leaf = &route[1];
                assert!((value(&leaf.channels[0][0]) - layout.width).abs() < 0.01, "sx {}", value(&leaf.channels[0][0]));
                assert!(value(&leaf.channels[6][0]).abs() < 0.01, "tx {}", value(&leaf.channels[6][0]));
            }
        }
    }

    #[test]
    fn a_branch_centre_line_runs_from_the_road_through_its_points_to_the_road() {
        let layout: Layout = serde_json::from_str(include_str!("../../../examples/layouts/demo-branches.json")).unwrap();
        let track = layout.track().unwrap();
        let samples = track.road_samples();
        let at = |d: f32| {
            let i = samples.iter().position(|s| s.distance >= d).unwrap().max(1);
            let (a, b) = (&samples[i - 1], &samples[i]);
            let f: [f32; 3] = std::array::from_fn(|k| b.centre[k] - a.centre[k]);
            let n = f.iter().map(|v| v * v).sum::<f32>().sqrt();
            (b.centre, f.map(|v| v / n))
        };
        let branch = &layout.branches[0];
        let line = branch.centre_line(at(branch.from), at(branch.to), 100, false);
        assert_eq!(line.len(), 101);
        assert_eq!(line[0], at(branch.from).0);
        assert!(close(line[100], at(branch.to).0, 0.5));
        for p in &branch.points {
            let near = line.iter().map(|v| ((v[0] - p.x).powi(2) + (v[1] - p.y).powi(2) + (v[2] - p.z).powi(2)).sqrt()).fold(f32::MAX, f32::min);
            assert!(near < 40.0, "the line passes the point ({}, {}, {}): {near}", p.x, p.y, p.z);
        }
    }

    #[test]
    fn the_rails_example_builds_with_its_stretches() {
        let layout: Layout = serde_json::from_str(include_str!("../../../examples/layouts/demo-rails.json")).unwrap();
        let track = layout.track().unwrap();
        let rails: Vec<_> = track.rail_sections().iter().map(|r| r.rails).collect();
        use crate::generate::Rails;
        assert_eq!(rails, [Rails::None, Rails::Right, Rails::Left]);
    }

    fn close(a: [f32; 3], b: [f32; 3], tolerance: f32) -> bool {
        (0..3).all(|i| (a[i] - b[i]).abs() <= tolerance)
    }

    #[test]
    fn a_rounded_square_is_closed_smooth_and_passes_its_points() {
        let track = layout(&[(0.0, 600.0, 0.0, 0.0), (0.0, 600.0, -800.0, 0.0), (800.0, 650.0, -800.0, 0.0), (800.0, 600.0, 0.0, 0.0)])
            .track()
            .unwrap();
        let chain = &track.chain;
        assert_eq!(chain.segments.len(), 1);
        assert!(close(chain.translation(0.0), [0.0, 600.0, 0.0], 1e-2));
        assert!(close(chain.translation(LOOP_TIME), [0.0, 600.0, 0.0], 1e-2));
        assert!(close(chain.forward(0.0), chain.forward(LOOP_TIME), 1e-3));
        // Heading at the start points toward point 1 on average (−z).
        assert!(chain.forward(0.0)[2] < -0.5);
        let mut worst: f32 = 0.0;
        for i in 1..2000 {
            let t = LOOP_TIME * i as f32 / 2000.0;
            let (a, b) = (chain.translation(t - 1e-3), chain.translation(t + 1e-3));
            let d: [f32; 3] = std::array::from_fn(|k| b[k] - a[k]);
            let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
            let tangent = d.map(|v| v / len);
            let f = chain.forward(t);
            worst = worst.max((0..3).map(|k| (f[k] - tangent[k]).abs()).fold(0.0, f32::max));
        }
        assert!(worst < 5e-3, "forward vs tangent {worst}");
        let (records, length) = track.checkpoints();
        assert!(length > 2800.0 && length < 3500.0, "{length}");
        assert_eq!(records.len(), (length / 50.0).round() as usize);
    }

    #[test]
    fn banked_points_add_a_roll_segment() {
        let track = layout(&[(0.0, 600.0, 0.0, 0.0), (0.0, 600.0, -800.0, 20.0), (800.0, 600.0, -800.0, 20.0), (800.0, 600.0, 0.0, 0.0)])
            .track()
            .unwrap();
        assert_eq!(track.chain.segments.len(), 3);
        // At point 1 (a right turn toward +x) the right edge is 20° down.
        let right = (0..2000)
            .map(|i| LOOP_TIME * i as f32 / 2000.0)
            .map(|t| (track.chain.translation(t), track.chain.right(t)))
            .min_by(|a, b| {
                let d = |p: [f32; 3]| (p[0]).powi(2) + (p[2] + 800.0).powi(2);
                d(a.0).total_cmp(&d(b.0))
            })
            .unwrap()
            .1;
        assert!((right[1] + 20f32.to_radians().sin()).abs() < 0.02, "{right:?}");
    }

    #[test]
    fn max_nodes_caps_the_node_count() {
        let mut capped = layout(&[(0.0, 600.0, 0.0, 0.0), (0.0, 600.0, -800.0, 0.0), (800.0, 600.0, -800.0, 0.0), (800.0, 600.0, 0.0, 0.0)]);
        capped.node_spacing = 10.0;
        capped.max_nodes = Some(107);
        assert_eq!(capped.track().unwrap().times.len() - 1, 107);
    }

    #[test]
    fn rejects_bad_layouts() {
        assert!(layout(&[(0.0, 0.0, 0.0, 0.0), (1.0, 0.0, 0.0, 0.0)]).track().is_err());
        assert!(layout(&[(0.0, 0.0, 0.0, 0.0), (0.0, 0.0, 0.0, 0.0), (5.0, 0.0, 0.0, 0.0)]).track().is_err());
        assert!(layout(&[(0.0, 0.0, 0.0, 7201.0), (100.0, 0.0, 0.0, 0.0), (0.0, 0.0, 100.0, 0.0)]).track().is_err());
        assert!(layout(&[(f32::NAN, 0.0, 0.0, 0.0), (100.0, 0.0, 0.0, 0.0), (0.0, 0.0, 100.0, 0.0)]).track().is_err());
        let parsed: Layout = serde_json::from_str(r#"{"points":[{"x":0,"y":0,"z":0},{"x":100,"y":0,"z":0},{"x":0,"y":0,"z":100,"bank":5}]}"#).unwrap();
        assert_eq!((parsed.width, parsed.points[2].bank), (96.0, 5.0));
    }

    #[test]
    fn layout_round_trips_through_json() {
        let original = demo();
        let text = serde_json::to_string(&original).unwrap();
        let parsed: Layout = serde_json::from_str(&text).unwrap();
        assert_eq!(parsed, original);
        let effects: Layout = serde_json::from_str(include_str!("../../../examples/layouts/demo-effects.json")).unwrap();
        let again: Layout = serde_json::from_str(&serde_json::to_string(&effects).unwrap()).unwrap();
        assert_eq!(again, effects);
    }

    #[test]
    fn validate_reports_each_issue_kind() {
        let (issues, track) = demo().validate(None);
        assert!(track.is_some());
        assert!(issues.iter().all(|i| i.severity != Severity::Error), "{issues:?}");
        assert!(issues.iter().any(|i| i.severity == Severity::Info && i.message.contains("nodes")));

        let mut moved = demo();
        moved.points[0].x = 10.0;
        let (issues, _) = moved.validate(None);
        assert!(issues.iter().any(|i| i.severity == Severity::Error && i.message.contains("start line")));

        let mut broken = demo();
        broken.points.truncate(2);
        let (issues, track) = broken.validate(None);
        assert!(track.is_none());
        assert!(issues.iter().any(|i| i.severity == Severity::Error));

        let mut bad_dash = demo();
        bad_dash.effects.dash.push(crate::generate::DashPlate { at: 1.0e9, lateral: 0.0, length: 20.0, width: 20.0, hidden: false });
        let (issues, _) = bad_dash.validate(None);
        assert!(issues.iter().any(|i| i.severity == Severity::Error && i.message.contains("dash")));

        let (issues, track) = demo().validate(Some(40));
        assert_eq!(track.unwrap().times.len() - 1, 40);
        assert!(issues.iter().any(|i| i.message.contains("limit 40")));
    }

    #[test]
    fn the_longest_allowed_lap_still_generates_quickly() {
        // A square of side 20,000: a lap of roughly 80,000 units, near MAX_LAP.
        let side = 20_000.0;
        let square = layout(&[(0.0, 600.0, 0.0, 0.0), (0.0, 600.0, -side, 0.0), (side, 600.0, -side, 0.0), (side, 600.0, 0.0, 0.0)]);
        let started = std::time::Instant::now();
        let (issues, track) = square.validate(None);
        assert!(track.is_some(), "{issues:?}");
        assert!(started.elapsed() < std::time::Duration::from_secs(2), "{:?}", started.elapsed());
    }

    #[test]
    fn far_away_points_are_rejected_quickly() {
        for far in [2.0e5f32, 1.0e7] {
            let mut layout = demo();
            layout.points[4].x = far;
            let started = std::time::Instant::now();
            let (issues, track) = layout.validate(None);
            assert!(track.is_none(), "{far}");
            assert!(issues.iter().any(|i| i.severity == Severity::Error), "{far}");
            assert!(started.elapsed() < std::time::Duration::from_secs(1), "{far}: {:?}", started.elapsed());
        }
    }

    #[test]
    fn grid_start_needs_the_origin_and_a_minus_z_heading() {
        let square = [(0.0, 600.0, 0.0, 0.0), (0.0, 600.0, -800.0, 0.0), (800.0, 600.0, -800.0, 0.0), (800.0, 600.0, 0.0, 0.0)];
        assert_eq!(layout(&square).check_grid_start(), Ok(()));
        assert_eq!(demo().check_grid_start(), Ok(()));
        for (dx, dz) in [(-433.0, 624.0), (3000.0, 0.0), (0.0, 5.0)] {
            let mut shifted = demo();
            shifted.translate(dx, dz);
            assert!(matches!(shifted.check_grid_start(), Err(GenerateError::GridStart(_))), "{dx},{dz}");
        }
        // Reversed: starts at the origin but heads toward +z.
        let reversed: Vec<_> = [square[0], square[3], square[2], square[1]].into();
        assert!(matches!(layout(&reversed).check_grid_start(), Err(GenerateError::GridStart(_))));
        // Tangent (−400, −200): 63° from −z.
        let sideways = [(0.0, 600.0, 0.0, 0.0), (-800.0, 600.0, 0.0, 0.0), (-800.0, 600.0, 400.0, 0.0), (0.0, 600.0, 400.0, 0.0)];
        assert!(matches!(layout(&sideways).check_grid_start(), Err(GenerateError::GridStart(_))));
    }

    fn demo() -> Layout {
        serde_json::from_str(include_str!("../../../examples/layouts/demo-circuit.json")).unwrap()
    }

    /// Largest relative jump in geometric curvature |x' × x''| / |x'|³
    /// across a control point.
    fn curvature_jump(layout: &Layout) -> f64 {
        let spline = Spline::new(&layout.points, layout.spline);
        let curvature = |u: f64| {
            let e = 1e-4;
            let (a, b, c) = (spline.eval(u - e).0, spline.eval(u).0, spline.eval(u + e).0);
            let d1 = [0, 1, 2].map(|k| (c[k] - a[k]) / (2.0 * e));
            let d2 = [0, 1, 2].map(|k| (a[k] - 2.0 * b[k] + c[k]) / (e * e));
            let cross = [d1[1] * d2[2] - d1[2] * d2[1], d1[2] * d2[0] - d1[0] * d2[2], d1[0] * d2[1] - d1[1] * d2[0]];
            let norm = |v: [f64; 3]| v.iter().map(|x| x * x).sum::<f64>().sqrt();
            norm(cross) / norm(d1).powi(3)
        };
        (0..layout.points.len())
            .map(|i| {
                let (before, after) = (curvature(i as f64 - 1e-3), curvature(i as f64 + 1e-3));
                (after - before).abs() / before.abs().max(after.abs()).max(1e-9)
            })
            .fold(0.0, f64::max)
    }

    #[test]
    fn cubic_spline_passes_through_the_points_with_continuous_curvature() {
        let cubic = demo();
        assert_eq!(cubic.spline, SplineKind::Cubic, "cubic is the default");
        let spline = Spline::new(&cubic.points, cubic.spline);
        for (i, p) in cubic.points.iter().enumerate() {
            let v = spline.eval(i as f64).0;
            assert!(close([v[0] as f32, v[1] as f32, v[2] as f32], [p.x, p.y, p.z], 1e-3), "point {i}");
        }
        let catmull = Layout { spline: SplineKind::CatmullRom, ..demo() };
        let (smooth, kinked) = (curvature_jump(&cubic), curvature_jump(&catmull));
        eprintln!("curvature jump: cubic {smooth:.5}, Catmull-Rom {kinked:.5}");
        assert!(smooth < 0.02 && kinked > 0.1, "cubic jump {smooth} vs Catmull-Rom {kinked}");
        cubic.track().unwrap();
    }

    #[test]
    fn layouts_take_tube_sections() {
        use crate::generate::{PIPE_FLAGS, Shape};
        let plain: Layout = serde_json::from_str(include_str!("../../../examples/layouts/demo-effects.json")).unwrap();
        assert!(!serde_json::to_string(&plain).unwrap().contains("sections"), "no sections key when empty");
        let mut json: serde_json::Value = serde_json::from_str(include_str!("../../../examples/layouts/demo-effects.json")).unwrap();
        json["effects"] = serde_json::json!({});
        json["sections"] = serde_json::json!([{ "from": 1500, "to": 3200, "shape": { "kind": "pipe", "radius": 60 } }]);
        let layout: Layout = serde_json::from_value(json.clone()).unwrap();
        assert_eq!(serde_json::from_str::<Layout>(&serde_json::to_string(&layout).unwrap()).unwrap(), layout);
        let (issues, track) = layout.validate(None);
        assert!(issues.iter().all(|i| i.severity != Severity::Error), "{issues:?}");
        let track = track.unwrap();
        assert!(track.node_shapes().contains(&Shape::Pipe { radius: 60.0 }));
        let graph = track.to_graph();
        let flags = |segment: &gx_formats::coli_layout::GeneratedSegment| u32::from_be_bytes(segment.fields[0..4].try_into().unwrap());
        assert!(graph.extra_chains.iter().any(|chain| chain.last().map(flags) == Some(PIPE_FLAGS)));
        assert_eq!(layout.sections[0].transition, crate::generate::DEFAULT_TRANSITION, "JSON sections ramp by default");

        // A bad section is a validation error; a pad inside the tube is not
        // (pads follow the tube wall).
        let mut bad = layout.clone();
        bad.sections[0].to = bad.sections[0].from + 10.0;
        assert!(bad.validate(None).0.iter().any(|i| i.severity == Severity::Error && i.message.contains("section")));
        let mut dashed = layout.clone();
        dashed.effects.dash.push(crate::generate::DashPlate { at: 2000.0, lateral: 0.0, length: 20.0, width: 20.0, hidden: false });
        assert!(!dashed.validate(None).0.iter().any(|i| i.severity == Severity::Error), "{:?}", dashed.validate(None).0);
    }

    #[test]
    fn a_stretch_is_cleared_of_designs_and_imported_looks() {
        let mut layout: Layout = serde_json::from_str(r#"{"points": [{"x":0,"y":0,"z":0}], "width": 80}"#).unwrap();
        let used = |from, to, hidden| DesignUse { design: "d".into(), from, to, adjust: None, hidden };
        layout.design_uses = vec![used(0.0, 1000.0, false), used(450.0, 700.0, true), used(1200.0, 1300.0, false)];
        let look = |at, source_from, reversed| RoadLook { stage: 1, source_from, source_to: source_from + 300.0, at, reversed, hidden: false, laid: None, marks: Vec::new() };
        layout.looks = vec![look(300.0, 5000.0, false), look(1000.0, 5000.0, true)];
        layout.clear_road_look(400.0, 1100.0);
        assert_eq!(layout.design_uses.iter().map(|u| (u.from, u.to)).collect::<Vec<_>>(), [(0.0, 400.0), (450.0, 700.0), (1200.0, 1300.0)]);
        assert_eq!(layout.looks.iter().map(|l| (l.span(), l.source_from)).collect::<Vec<_>>(), [((300.0, 400.0), 5000.0), ((1100.0, 1300.0), 5000.0)]);
        // The middle of one: both ends stay.
        layout.clear_road_look(100.0, 200.0);
        assert_eq!(layout.design_uses.iter().filter(|u| !u.hidden).map(|u| (u.from, u.to)).collect::<Vec<_>>(), [(0.0, 100.0), (200.0, 400.0), (1200.0, 1300.0)]);
        // All of it: nothing but what is hidden.
        layout.clear_road_look(0.0, 1.0e6);
        assert!(layout.looks.is_empty() && layout.design_uses.len() == 1);
    }
}
