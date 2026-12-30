//! The generated-track build shared by `gx project generate-*` and the
//! editor: track graph, minimap, surfaces, then stage visuals.

use crate::{LoopVisuals, PitVisual, ProjectError, ProjectFolder};
use gx_formats::{gma, lz};
use gx_track::{
    CourseSlot,
    generate::{Effects, GeneratedTrack},
};

/// Stage models used for a generated track's visuals (the CLI's visual flags).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TrackVisuals {
    pub road_model: Option<String>,
    pub road_submesh: usize,
    pub road_sections: Option<usize>,
    pub barrier_model: Option<String>,
    pub barrier_submesh: usize,
    pub hide_prefix: Vec<String>,
    pub pit_model: Option<String>,
    pub pit_submesh: usize,
    pub pit_template: Option<String>,
    /// Carrier model for surface-patch art (replaced; emptied when no
    /// patch has art).
    pub surface_model: Option<String>,
    /// Retail ISO to read [`SURFACE_ART`] from; without it, patches are
    /// invisible.
    pub surface_art: Option<std::path::PathBuf>,
    /// Custom road/barrier PNGs and `.glb` scenery (need `road_model`).
    pub custom: crate::CustomAssets,
    /// When true, allow builds that exceed retail GameCube stage memory limits
    /// (used by PC port builds and GameCube map sets built past advisory indicators).
    pub allow_over_budget: bool,
    /// A track the slot's minimap camera does not show whole gets one that
    /// does. Only for a disc image: the camera is in the game's own code
    /// ([`ProjectFolder::set_map_camera`]).
    pub own_map_camera: bool,
    /// Surfaces that stay beside the track's own: an in-game course's walls.
    pub kept_surfaces: Vec<gx_formats::coli_layout::SurfacePolygon>,
    /// Curve times of the road between which nothing is drawn: an in-game
    /// course's own road is there.
    pub kept_road: Vec<(f32, f32)>,
}

/// Retail artwork for one surface layer: a submesh of a model on another
/// stage, whose textures are imported into this stage's TPL, and how its
/// texture coordinates run (see
/// `gx_track::generate::GeneratedTrack::surface_layer_strips`), measured
/// from the source vertices.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SurfaceArt {
    pub layer: usize,
    pub stage: u8,
    pub model: &'static str,
    pub submesh: usize,
    pub uv: &'static [[f32; 4]],
}

/// Layers 4-7 (working notes "2026-09-24-m5-surface-visuals").
pub const SURFACE_ART: [SurfaceArt; 4] = [
    // Yellow jump plate; u runs along (2 per 40 units), v across 0..1.
    SurfaceArt {
        layer: gx_formats::coli_layout::SURFACE_JUMP,
        stage: 39,
        model: "C39_JUMP01",
        submesh: 1,
        uv: &[[0.0, 0.0, 0.05, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 0.05, 0.0], [0.0, 1.0, 0.0, 0.0]],
    },
    // Ice tiles (9.5 units) under two glow layers spanning the patch.
    SurfaceArt {
        layer: gx_formats::coli_layout::SURFACE_SLIP,
        stage: 27,
        model: "C27_SLIP_DIRT",
        submesh: 6,
        uv: &[
            [1.0 / 9.5, 0.0, 0.0, 0.0],
            [0.0, 0.0, -1.0 / 9.5, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 0.0, -1.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 0.0, -0.5],
        ],
    },
    // Brown-tinted noise, two mirrored layers (9.2 across, 19.6 along).
    SurfaceArt {
        layer: gx_formats::coli_layout::SURFACE_DIRT,
        stage: 27,
        model: "C27_SLIP_DIRT",
        submesh: 5,
        uv: &[[1.0 / 9.2, 0.0, 0.0, 0.0], [0.0, 0.0, -1.0 / 19.6, 0.0], [-1.0 / 9.2, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0 / 19.6, 0.0]],
    },
    // Fire Field rock (21.3 x 13.3 units) under a lava glow (32 x 50).
    SurfaceArt {
        layer: gx_formats::coli_layout::SURFACE_DAMAGE,
        stage: 44,
        model: "C44_ROAD01",
        submesh: 0,
        uv: &[[1.0 / 21.3, 0.0, 0.0, 0.0], [0.0, 0.0, -1.0 / 13.3, 0.0], [1.0 / 32.0, 0.0, 0.0, 0.0], [0.0, 0.0, -1.0 / 50.0, 0.0]],
    },
];

impl TrackVisuals {
    /// The COURSE01 template used by every owner-accepted rung.
    pub fn course01_default() -> Self {
        Self {
            road_model: Some("C01_ROAD01".into()),
            road_submesh: 1,
            road_sections: None,
            barrier_model: Some("C01_GUARDRAIL01".into()),
            barrier_submesh: 0,
            hide_prefix: vec!["C01_ROAD".into(), "C01_GUARDRAIL".into(), "C01_POWER_UP".into()],
            pit_model: Some("C01_ROAD02".into()),
            pit_submesh: 2,
            pit_template: Some("C01_POWER_UP".into()),
            surface_model: Some("C01_ROAD07".into()),
            surface_art: None,
            custom: Default::default(),
            allow_over_budget: false,
            own_map_camera: false,
            kept_surfaces: Vec::new(),
            kept_road: Vec::new(),
        }
    }
}

impl TrackVisuals {
    /// Draw through models of other names, beside the course's own road,
    /// which is there between the curve times `kept`.
    pub(crate) fn draw_beside_own_road(&mut self, kept: Vec<(f32, f32)>) {
        for name in [&mut self.road_model, &mut self.barrier_model, &mut self.pit_model, &mut self.pit_template, &mut self.surface_model].into_iter().flatten() {
            *name = crate::course::carrier(name);
        }
        self.hide_prefix = vec![crate::course::carrier("C01_POWER_UP")];
        self.kept_road = kept;
    }
}

/// What the stage-visual step wrote.
#[derive(Debug, Clone, PartialEq)]
pub struct GmaReport {
    pub size: usize,
    pub road: String,
    pub barrier: Option<String>,
    pub hidden: usize,
    pub sections: usize,
}

/// What [`ProjectFolder::build_generated_track`] did.
#[derive(Debug, Clone, PartialEq)]
pub struct BuildReport {
    pub minimap_slot: u8,
    pub minimap_extent: [f32; 4],
    /// The camera the minimap was drawn through; `None`: the course's own
    /// picture is kept.
    pub minimap_camera: Option<gx_formats::minimap::MinimapCamera>,
    pub dash: usize,
    pub recover: usize,
    pub surface_polygons: usize,
    /// Roads and platforms that move.
    pub moving: usize,
    pub gma: Option<GmaReport>,
    pub coli_before: usize,
    pub coli_after: usize,
    pub nodes: usize,
    pub segments: usize,
    pub lap: f32,
    /// Present when the build used custom textures or scenery.
    pub custom: Option<crate::CustomReport>,
    /// Present when the build placed retail models from other stages.
    pub scenery: Option<crate::scenery::SceneryBake>,
    /// Present when the build put a sky round the track.
    pub sky: Option<crate::sky::SkyReport>,
    /// Why the slot's own sky was left out, when it was (one the user picked
    /// is never left out: the build is refused instead).
    pub sky_left_out: Option<String>,
}

impl ProjectFolder {
    /// One carrier submesh per [`SURFACE_ART`] layer that has patches: the
    /// retail material read from `visuals.surface_art`, its textures
    /// imported into this project's stage TPL
    /// (`gx_formats::stage_tpl::import_textures`, idempotent).
    fn import_surface_art(
        &mut self,
        track: &GeneratedTrack,
        effects: &Effects,
        visuals: &TrackVisuals,
        unlit: bool,
    ) -> Result<Vec<gx_formats::gcmf::MaterialPart>, ProjectError> {
        let Some(iso) = &visuals.surface_art else {
            return Ok(Vec::new());
        };
        let wanted: Vec<(&SurfaceArt, Vec<Vec<Vec<f32>>>)> = SURFACE_ART
            .iter()
            .map(|art| (art, track.surface_layer_strips(effects, art.layer, art.uv, 0.5)))
            .filter(|(_, strips)| !strips.is_empty())
            .collect();
        if wanted.is_empty() {
            return Ok(Vec::new());
        }
        let tpl_name = format!("stage/st{:02}.tpl.lz", self.target_slot.get());
        let tpl_asset = self
            .assets
            .iter()
            .position(|asset| asset.name == tpl_name)
            .ok_or_else(|| ProjectError::MissingProjectColiAsset(tpl_name.clone()))?;
        let mut tpl = lz::decompress(&self.assets[tpl_asset].bytes)?;
        let disc = gx_formats::disc::Disc::open(iso)?;
        let mut parts = Vec::new();
        for (art, strips) in wanted {
            let read = |ext: &str| -> Result<Vec<u8>, ProjectError> {
                Ok(lz::decompress(&disc.read_raw(format!("stage/st{:02}.{ext}.lz", art.stage).as_bytes())?)?)
            };
            let source_gma = read("gma")?;
            let (_, start, end) = gma::named_models(&source_gma)?
                .into_iter()
                .find(|entry| entry.0 == art.model)
                .ok_or_else(|| ProjectError::Verification(format!("st{:02}.gma has no model {}", art.stage, art.model)))?;
            let material = gx_formats::gcmf::SourceMaterial::from_model(&source_gma[start..end], art.submesh)?;
            let sources: Vec<usize> = material.textures().into_iter().map(usize::from).collect();
            let (imported, indices) = gx_formats::stage_tpl::import_textures(&tpl, &read("tpl")?, &sources)?;
            tpl = imported;
            let indices = indices
                .into_iter()
                .map(|i| u16::try_from(i).map_err(|_| ProjectError::Verification("stage TPL index overflow".into())))
                .collect::<Result<Vec<_>, _>>()?;
            parts.push(gx_formats::gcmf::MaterialPart { material: material.with_textures(&indices)?, strips, unlit });
        }
        self.assets[tpl_asset].bytes = lz::compress(&tpl);
        Ok(parts)
    }

    /// Write `track` into this project: the track graph, the minimap as seen
    /// by `minimap_slot`'s camera (default: the project's slot), the dash and
    /// recover surfaces, and, with a road model, the stage visuals (the road
    /// drawn unlit where `minimap_slot`'s venue draws its roads unlit, see
    /// [`crate::road_unlit`]).
    pub fn build_generated_track(
        &mut self,
        track: &GeneratedTrack,
        effects: &Effects,
        visuals: &TrackVisuals,
        minimap_slot: Option<CourseSlot>,
    ) -> Result<BuildReport, ProjectError> {
        self.build_generated_track_with_ai_line(
            track,
            effects,
            &gx_track::ai_line::AiLineSettings::default(),
            visuals,
            minimap_slot,
        )
    }

    /// Like [`Self::build_generated_track`], using custom [`gx_track::ai_line::AiLineSettings`]
    /// to author `enemy_line/lineNN.bin`.
    pub fn build_generated_track_with_ai_line(
        &mut self,
        track: &GeneratedTrack,
        effects: &Effects,
        ai_line: &gx_track::ai_line::AiLineSettings,
        visuals: &TrackVisuals,
        minimap_slot: Option<CourseSlot>,
    ) -> Result<BuildReport, ProjectError> {
        let coli_before = self.coli.bytes().len();
        self.generate_track(track)?;
        // Generate decomp-informed 2,048-byte AI racing line (`enemy_line/lineNN.bin`,
        // `s8[4][512]`, proven in `fzgx` `fn_1_C3A0C`) so CPUs race custom tracks
        // instead of following the donor slot's retail line.
        let ai_name = format!("enemy_line/line{:02}.bin", self.target_slot.get());
        let ai_bytes = gx_track::ai_line::generate_ai_lines_with_settings(
            track,
            effects,
            ai_line,
        )
        .to_vec();
        if let Some(asset) = self.assets.iter_mut().find(|a| a.name == ai_name) {
            asset.bytes = ai_bytes;
        } else {
            self.assets.push(crate::OpaqueAsset { name: ai_name, bytes: ai_bytes });
        }
        // The pads and recover lanes they steer for: this track's, not those
        // of the course the files come from.
        let zones = gx_track::ai_line::generate_surface_attribute_areas_with_sampler(Some(&track.surface_sampler()), effects, track.lap_length());
        self.coli = gx_formats::coli::ColiFile::from_bytes(&gx_formats::coli_layout::set_cpu_zones(self.coli.bytes(), &zones)?)?;
        let minimap_slot = minimap_slot.unwrap_or(self.target_slot);
        let mut map_camera = self.minimap_camera(minimap_slot)?;
        if visuals.own_map_camera && gx_formats::minimap::has_own_camera(minimap_slot.get().into()) {
            map_camera = gx_track::minimap::camera_for(&gx_track::minimap::centreline(track), &map_camera);
        }
        let minimap_extent = self.draw_minimap(track, &map_camera)?;
        let surface_polygons = self.generate_surfaces_beside(track, effects, &visuals.kept_surfaces, !visuals.kept_road.is_empty())?;
        let (_, lap) = track.checkpoints();
        let mut gma_report = None;
        let mut custom_report = None;
        let mut moving = 0;
        if visuals.custom.replaces_art() && visuals.road_model.is_none() {
            return Err(ProjectError::Verification(
                "custom textures and scenery replace the generated stage models; the build needs a road model".into(),
            ));
        }
        if visuals.custom.barrier_texture.is_some() && visuals.barrier_model.is_none() {
            return Err(ProjectError::Verification("a barrier texture needs a barrier model to draw it on".into()));
        }
        if let Some(model) = &visuals.road_model {
            let gma_name = format!("stage/st{:02}.gma.lz", self.target_slot.get());
            let gma_asset = self
                .assets
                .iter()
                .find(|asset| asset.name == gma_name)
                .ok_or_else(|| ProjectError::MissingProjectColiAsset(gma_name.clone()))?;
            let names = gma::named_models(&lz::decompress(&gma_asset.bytes)?)?;
            let hide: Vec<String> = names
                .into_iter()
                .map(|entry| entry.0)
                .filter(|name| {
                    visuals.hide_prefix.iter().any(|prefix| name.starts_with(prefix.as_str()))
                        && name != model
                        && Some(name) != visuals.barrier_model.as_ref()
                        && Some(name) != visuals.pit_model.as_ref()
                        && Some(name) != visuals.surface_model.as_ref()
                })
                .collect();
            let sections = visuals.road_sections.unwrap_or(((lap / 16.0).round() as usize).max(16));
            let (custom, mut custom_summary) = self.import_custom(track, &visuals.custom)?;
            let kept: Vec<(f32, f32)> = visuals.kept_road.iter().map(|&(a, b)| (track.distance_in(sections, a), track.distance_in(sections, b))).collect();
            let spec = LoopVisuals {
                road: (model.clone(), visuals.road_submesh),
                barrier: visuals.barrier_model.clone().map(|name| (name, visuals.barrier_submesh)),
                hide,
                sections,
                pit: visuals.pit_model.clone().map(|pit| PitVisual {
                    template: visuals.pit_template.clone().unwrap_or_else(|| pit.clone()),
                    model: pit,
                    submesh: visuals.pit_submesh,
                    strips: track.pit_strips(effects, crate::lanes::LANE_LIFT, if visuals.custom.looks.is_empty() && visuals.custom.ground_looks.is_empty() { 1 } else { crate::lanes::COLUMNS }),
                }),
                surface: match &visuals.surface_model {
                    Some(model) => {
                        let unlit = crate::road_unlit(minimap_slot);
                        let mut parts = self.import_surface_art(track, effects, visuals, unlit)?;
                        parts.extend(self.import_designs(track, &visuals.custom.designs, &visuals.custom.design_uses, &visuals.custom.design_textures, visuals.surface_art.as_deref(), unlit)?);
                        Some(crate::SurfaceVisual { model: model.clone(), parts })
                    }
                    None => None,
                },
                road_unlit: crate::road_unlit(minimap_slot),
                undrawn: visuals.custom.looks.iter().map(gx_track::layout::RoadLook::span).chain(visuals.custom.design_uses.iter().map(|used| (used.from, used.to))).chain(kept.iter().copied()).collect(),
                tube_undrawn: kept.clone(),
                barrier_undrawn: visuals.custom.design_uses.iter().filter(|used| visuals.custom.designs.iter().any(|d| d.name == used.design && d.has_barriers())).map(|used| (used.from, used.to)).chain(kept).collect(),
                custom,
            };
            let size = self.generate_visuals(track, &spec)?;
            moving = self.add_moving_parts(track)?;
            // Retail road looks over the stretches left undrawn.
            self.append_looks_with_budget(track, &visuals.custom.looks, &visuals.custom.ground_looks, crate::road_unlit(minimap_slot), !visuals.allow_over_budget)?;
            if let Some(pit) = &visuals.pit_model {
                self.lay_lanes(pit, model)?;
            }
            if visuals.custom.replaces_art() {
                let (gma_bytes, tpl_bytes) = self.stage_budget_sizes(!visuals.allow_over_budget)?;
                custom_summary.gma_bytes = gma_bytes;
                custom_summary.tpl_bytes = tpl_bytes;
                custom_report = Some(custom_summary);
            }
            gma_report = Some(GmaReport {
                size,
                road: model.clone(),
                barrier: spec.barrier.as_ref().map(|b| b.0.clone()),
                hidden: spec.hide.len(),
                sections,
            });
        }
        // A board on every boost pad, when the project carries the board.
        self.append_dash_boards_with_budget(track, effects, !visuals.allow_over_budget)?;
        // Retail models from other stages go on last, onto whatever the
        // build left in the stage files. The placements are kept in the
        // project (an earlier list is replaced, also by an empty one).
        let retail: Vec<_> = visuals.custom.retail_scenery.iter().filter(|item| !item.hidden).cloned().collect();
        let scenery = if retail.is_empty() {
            if !self.scenery()?.is_empty() {
                self.set_scenery(&[])?;
            }
            None
        } else {
            self.set_scenery(&retail)?;
            Some(self.append_scenery_with_budget(minimap_slot, !visuals.allow_over_budget)?)
        };
        // Strip dead pixel payloads from template TPL slots that no active GMA
        // model references anymore (preserves all descriptor indices).
        let _ = self.prune_unreferenced_stage_textures();
        Ok(BuildReport {
            minimap_slot: minimap_slot.get(),
            minimap_extent,
            minimap_camera: Some(map_camera),
            dash: effects.dash.len() + track.branch_sections().iter().map(|b| b.effects.dash.len()).sum::<usize>(),
            recover: effects.recover.len() + track.branch_sections().iter().map(|b| b.effects.recover.len()).sum::<usize>(),
            surface_polygons,
            moving,
            gma: gma_report,
            coli_before,
            coli_after: self.coli.bytes().len(),
            nodes: track.times.len() - 1,
            segments: track.chain.segments.len(),
            lap,
            custom: custom_report,
            scenery,
            sky: None,
            sky_left_out: None,
        })
    }

    /// Walk every model in this stage's GMA, collect all referenced TPL texture
    /// indices (`gcmf::config_textures`), and prune unreferenced pixel payloads
    /// from the stage TPL while preserving every descriptor index.
    pub fn prune_unreferenced_stage_textures(&mut self) -> Result<usize, ProjectError> {
        let gma_name = format!("stage/st{:02}.gma.lz", self.target_slot.get());
        let tpl_name = format!("stage/st{:02}.tpl.lz", self.target_slot.get());
        let Some(gma_asset) = self.assets.iter().find(|a| a.name == gma_name) else {
            return Ok(0);
        };
        let Some(tpl_asset) = self.assets.iter().find(|a| a.name == tpl_name) else {
            return Ok(0);
        };
        let stage_gma = lz::decompress(&gma_asset.bytes)?;
        let stage_tpl = lz::decompress(&tpl_asset.bytes)?;
        let mut keep = std::collections::HashSet::new();
        for (_, start, end) in gma::named_models(&stage_gma)? {
            // A model whose textures cannot be read might use any of them.
            let Ok(indices) = gx_formats::gcmf::config_textures(&stage_gma[start..end]) else { return Ok(0) };
            keep.extend(indices);
        }
        if keep.is_empty() {
            return Ok(0);
        }
        let (compacted, pruned) = gx_formats::stage_tpl::prune_unreferenced(&stage_tpl, &keep)?;
        if pruned > 0 {
            // (`set_asset` compresses.)
            self.set_asset(&tpl_name, &compacted);
        }
        Ok(pruned)
    }
}
