//! Milestone 4 step 3: reshape the imported retail course through control
//! points ([`gx_track::refit`]). The lens is fitted to the retail course
//! (the preserved `COLI_COURSE##.lz`), the edited lens is kept in the
//! project (`custom/refit.json`), and every apply starts again from the
//! retail course and the retail stage models (`custom/retail/`), so
//! repeated applies do not accumulate. Scenery follows ([`crate::follow`]).

use crate::{CUSTOM_PREFIX, OpaqueAsset, ProjectError, ProjectFolder, TrackEditReport, follow};
use gx_formats::lz;
use gx_track::refit::{self, Lens};

/// What [`ProjectFolder::apply_lens`] did.
#[derive(Debug, Clone, PartialEq)]
pub struct LensReport {
    pub track: TrackEditReport,
    /// Lap stretches where the reshaped road turns tighter than half its
    /// width (its inside folds over; see [`gx_track::refit::Bent::folds`]).
    pub folds: Vec<(f32, f32)>,
    /// Largest turn (degrees) the bend could not give the road.
    pub unfollowed_turn: f64,
    /// Roots bent keeping rz / with all angles / by position only.
    pub roots: [usize; 3],
    /// Placed scenery baked into the stage ([`crate::scenery`]).
    pub scenery: crate::scenery::SceneryBake,
    /// Map textures redrawn around the reshaped road (`C??_MAP`'s, in
    /// st##.tpl).
    pub minimap_textures: usize,
    /// Why the retail map was kept, when it could not be redrawn.
    pub minimap_kept: Option<String>,
    /// Course-select preview (`SEL##_COURSE`) vertices moved.
    pub preview_vertices: usize,
}

/// Where the edited lens is kept.
pub const LENS_ASSET: &str = "custom/refit.json";

/// Least share of the retail road that must land on the retail map through
/// the minimap camera before the map is redrawn (retail Twist Road: 100 %;
/// courses whose map was drawn with another camera: far lower).
const MAP_COVERAGE: f64 = 0.9;

fn retail_copy(name: &str) -> String {
    format!("{CUSTOM_PREFIX}retail/{name}")
}

type Centreline = Vec<[f32; 3]>;

/// Paired centrelines of the retail and reshaped main routes: each node
/// sampled every ~8 retail units at the same fractions of its curve time in
/// both, so unedited stretches pair up exactly.
fn paired_centrelines(
    retail: &gx_formats::coli_layout::TrackGraph,
    after: &gx_formats::coli_layout::TrackGraph,
) -> Result<(Centreline, Centreline), ProjectError> {
    let map = |g| refit::LapMap::new(g).map_err(|e| ProjectError::Verification(e.to_string()));
    let (old, new) = (map(retail)?, map(after)?);
    if old.node_count() != new.node_count() {
        return Err(ProjectError::Verification("the reshaped track graph has different nodes".into()));
    }
    let (mut before, mut now) = (Vec::new(), Vec::new());
    for i in 0..old.node_count() {
        let steps = (old.node_length(i).unwrap_or(0.0) / 8.0).ceil().clamp(1.0, 1000.0) as usize;
        for k in 0..steps {
            let f = k as f32 / steps as f32;
            if let (Some(a), Some(b)) = (old.node_frame(i, f), new.node_frame(i, f)) {
                before.push(a.origin.map(|v| v as f32));
                now.push(b.origin.map(|v| v as f32));
            }
        }
    }
    // Close the lap.
    if let (Some(&a), Some(&b)) = (before.first(), now.first()) {
        before.push(a);
        now.push(b);
    }
    Ok((before, now))
}

impl ProjectFolder {
    fn stage_gma_name(&self) -> String {
        format!("stage/st{:02}.gma.lz", self.target_slot.get())
    }

    /// The art a reshape redraws: stage models, stage textures (minimap)
    /// and the course-select preview.
    fn reshaped_art(&self) -> [String; 3] {
        let slot = self.target_slot.get();
        [self.stage_gma_name(), format!("stage/st{slot:02}.tpl.lz"), format!("stage/selst{slot:02}.gma.lz")]
    }

    /// Keep a copy of asset `name` as it is now, unless one is kept already.
    pub(crate) fn keep_retail(&mut self, name: &str) {
        let copy = retail_copy(name);
        if self.assets.iter().any(|a| a.name == copy) {
            return;
        }
        if let Some(asset) = self.assets.iter().find(|a| a.name == name) {
            let bytes = asset.bytes.clone();
            self.assets.push(OpaqueAsset { name: copy, bytes });
            self.assets.sort_by(|a, b| a.name.cmp(&b.name));
        }
    }

    /// Asset `name` as imported (the kept copy, else the current one),
    /// decompressed.
    fn retail_asset(&self, name: &str) -> Result<Option<Vec<u8>>, ProjectError> {
        let copy = retail_copy(name);
        let asset = self.assets.iter().find(|a| a.name == copy).or_else(|| self.assets.iter().find(|a| a.name == name));
        asset.map(|a| lz::decompress(&a.bytes).map_err(ProjectError::from)).transpose()
    }

    /// Put asset `name` back to its kept retail copy, if one was kept.
    fn restore_retail(&mut self, name: &str) {
        if let Some(copy) = self.assets.iter().find(|a| a.name == retail_copy(name)).map(|a| a.bytes.clone())
            && let Some(asset) = self.assets.iter_mut().find(|a| a.name == name)
        {
            asset.bytes = copy;
        }
    }

    pub(crate) fn set_asset(&mut self, name: &str, bytes: &[u8]) {
        if let Some(asset) = self.assets.iter_mut().find(|a| a.name == name) {
            asset.bytes = lz::compress(bytes);
        }
    }

    /// Redraw the retail minimap textures around the reshaped road
    /// ([`gx_track::minimap::follow`]): the number of textures changed, or
    /// why the retail map stays.
    fn follow_minimap(
        &mut self,
        retail: &gx_formats::coli_layout::TrackGraph,
        after: &gx_formats::coli_layout::TrackGraph,
    ) -> Result<Result<usize, String>, ProjectError> {
        use gx_formats::minimap;
        use gx_track::minimap::SIZE;
        let [gma_name, tpl_name, _] = self.reshaped_art();
        let (Some(gma), Some(mut tpl)) = (self.retail_asset(&gma_name)?, self.retail_asset(&tpl_name)?) else {
            return Ok(Err("the project has no stage art".into()));
        };
        let Some((_, start, end)) = gx_formats::gma::named_models(&gma)?
            .into_iter()
            .find(|(name, _, _)| name.len() == 7 && name.starts_with('C') && &name[3..] == "_MAP")
        else {
            return Ok(Err("the stage has no C??_MAP model".into()));
        };
        let model = &gma[start..end];
        let configs = model.get(0x18..0x1a).map_or(0, |b| usize::from(u16::from_be_bytes([b[0], b[1]])));
        let mut slots = Vec::new();
        for config in 0..configs {
            let at = 0x40 + 0x20 * config + 4;
            let Some(index) = model.get(at..at + 2).map(|b| usize::from(u16::from_be_bytes([b[0], b[1]]))) else { break };
            let slot = minimap::texture_slot(&tpl, index)?;
            if (slot.width, slot.height) == (SIZE, SIZE) && matches!(slot.format, 0 | 14) {
                slots.push((index, slot));
            }
        }
        if !slots.iter().any(|(_, slot)| slot.format == 0) {
            return Ok(Err("the map has no 128x128 I4 texture".into()));
        }
        let (mut grey, mut rgba) = (vec![0u8; SIZE * SIZE], vec![0u8; SIZE * SIZE * 4]);
        for (_, slot) in &slots {
            let data = tpl.get(slot.offset..).unwrap_or_default();
            match slot.format {
                0 => grey = minimap::decode_i4(SIZE, SIZE, data)?,
                _ => rgba = gx_formats::tpl::decode_cmpr(SIZE as u16, SIZE as u16, data.get(..SIZE * SIZE / 2).unwrap_or_default())?,
            }
        }
        let camera = self.minimap_camera(self.target_slot)?;
        let (before, now) = paired_centrelines(retail, after)?;
        let coverage = gx_track::minimap::coverage(&before, &camera, &grey);
        if coverage < MAP_COVERAGE {
            return Ok(Err(format!("the retail road covers only {:.0} % of the map through the course's minimap camera", 100.0 * coverage)));
        }
        let Some(images) = gx_track::minimap::follow(&before, &now, &camera, &grey, &rgba) else {
            return Ok(Ok(0));
        };
        for (index, slot) in &slots {
            let data = match slot.format {
                0 => minimap::i4_chain(SIZE, SIZE, &images.grey, slot.levels)?,
                _ => minimap::cmpr_chain(SIZE, SIZE, &images.rgba, slot.levels)?,
            };
            tpl = minimap::replace_texture(&tpl, *index, &data)?;
        }
        self.keep_retail(&tpl_name);
        self.set_asset(&tpl_name, &tpl);
        Ok(Ok(slots.len()))
    }

    /// Move the course-select preview (`SEL##_COURSE`, a world-space copy of
    /// the road) with the reshaped road; the number of vertices moved.
    fn follow_preview(&mut self, retail: &gx_formats::coli_layout::TrackGraph, after: &gx_formats::coli_layout::TrackGraph) -> Result<usize, ProjectError> {
        let [_, _, name] = self.reshaped_art();
        let Some(mut gma) = self.retail_asset(&name)? else { return Ok(0) };
        let model_name = format!("SEL{:02}_COURSE", self.target_slot.get());
        let Some((_, start, end)) = gx_formats::gma::named_models(&gma)?.into_iter().find(|(n, _, _)| *n == model_name) else {
            return Ok(0);
        };
        let warp = gx_track::warp::TrackWarp::new(retail, after, follow::RADIUS).map_err(|e| ProjectError::Verification(e.to_string()))?;
        let (moved, bytes) = follow::follow_model(&warp, &gma[start..end])?;
        let Some(bytes) = bytes else { return Ok(0) };
        gma[start..start + bytes.len()].copy_from_slice(&bytes);
        self.keep_retail(&name);
        self.set_asset(&name, &gma);
        Ok(moved)
    }

    /// The retail course as imported (the preserved `COLI_COURSE##.lz`).
    pub fn retail_coli(&self) -> Result<Vec<u8>, ProjectError> {
        let name = format!("stage/COLI_COURSE{:02}.lz", self.target_slot.get());
        let asset = self.assets.iter().find(|a| a.name == name).ok_or(ProjectError::MissingProjectColiAsset(name))?;
        Ok(lz::decompress(&asset.bytes)?)
    }

    /// Keep a copy of the stage GMA as it is now, unless one is kept already
    /// (called before scenery first moves, so the copy is the retail art).
    pub(crate) fn keep_retail_stage(&mut self) {
        let name = self.stage_gma_name();
        self.keep_retail(&name);
    }

    /// The retail stage GMA (the kept copy, else the current one).
    fn retail_stage_gma(&self) -> Result<Option<Vec<u8>>, ProjectError> {
        self.retail_asset(&self.stage_gma_name())
    }

    fn store_lens(&mut self, lens: &Lens) -> Result<(), ProjectError> {
        let json = serde_json::to_vec_pretty(lens)?;
        match self.assets.iter_mut().find(|a| a.name == LENS_ASSET) {
            Some(asset) => asset.bytes = json,
            None => {
                self.assets.push(OpaqueAsset { name: LENS_ASSET.into(), bytes: json });
                self.assets.sort_by(|a, b| a.name.cmp(&b.name));
            }
        }
        Ok(())
    }

    /// The lens fitted to the retail course, `spacing` units apart.
    pub fn fitted_lens(&self, spacing: f64) -> Result<Lens, ProjectError> {
        let graph = gx_formats::coli_layout::read_track_graph(&self.retail_coli()?)?;
        refit::fit(&graph, spacing).map_err(|e| ProjectError::Verification(e.to_string()))
    }

    /// The retail fit `lens` was edited from (at its own anchors, so points
    /// may have been added or removed).
    pub fn lens_baseline(&self, lens: &Lens) -> Result<Lens, ProjectError> {
        let graph = gx_formats::coli_layout::read_track_graph(&self.retail_coli()?)?;
        refit::baseline(&graph, lens).map_err(|e| ProjectError::Verification(e.to_string()))
    }

    /// Rebuild the stage from retail: the stored lens (or none) and the
    /// placed scenery ([`crate::scenery`]).
    pub fn rebuild_stage_art(&mut self) -> Result<LensReport, ProjectError> {
        let lens = match self.stored_lens()? {
            Some(lens) => lens,
            None => self.fitted_lens(refit::DEFAULT_SPACING)?,
        };
        self.apply_lens(&lens, gx_track::edit::EditOptions::default())
    }

    /// The lens last applied, if any.
    pub fn stored_lens(&self) -> Result<Option<Lens>, ProjectError> {
        match self.assets.iter().find(|a| a.name == LENS_ASSET) {
            Some(asset) => Ok(Some(serde_json::from_slice(&asset.bytes)?)),
            None => Ok(None),
        }
    }

    /// Reshape the retail course through `edited` (a lens from
    /// [`ProjectFolder::fitted_lens`], points moved): bend its track graph,
    /// recompute checkpoints, and move the retail scenery onto the new road.
    /// Replaces any earlier edit of the track graph and of the road scenery.
    pub fn apply_lens(&mut self, edited: &Lens, options: gx_track::edit::EditOptions) -> Result<LensReport, ProjectError> {
        let coli = self.retail_coli()?;
        let retail = gx_formats::coli_layout::read_track_graph(&coli)?;
        let baseline = refit::baseline(&retail, edited).map_err(|e| ProjectError::Verification(e.to_string()))?;
        let bent = refit::apply(&retail, &baseline, edited).map_err(|e| ProjectError::Verification(e.to_string()))?;
        let (folds, unfollowed_turn, roots) = (bent.folds.clone(), bent.unfollowed_turn, bent.roots);
        if bent.graph == retail {
            // Nothing bends: back to the course as imported, byte for byte.
            self.coli = gx_formats::coli::ColiFile::from_bytes(&coli)?;
            for name in self.reshaped_art() {
                self.restore_retail(&name);
            }
            self.store_lens(edited)?;
            let edit = gx_track::edit::EditReport { track_length_before: retail.track_length, track_length_after: retail.track_length, ..Default::default() };
            let track = TrackEditReport { edit, scenery: Default::default() };
            let scenery = self.bake_scenery()?;
            return Ok(LensReport { track, folds, unfollowed_turn, roots, scenery, minimap_textures: 0, minimap_kept: None, preview_vertices: 0 });
        }
        let mut graph = bent.graph;
        let verification = |e: gx_track::edit::EditError| ProjectError::Verification(e.to_string());
        let mut edit = gx_track::edit::recompute_edited(&retail, &mut graph, options).map_err(verification)?;
        let bytes = gx_track::edit::write_edited(&coli, &retail, &mut graph, &mut edit).map_err(verification)?;
        let after = gx_formats::coli_layout::read_track_graph(&bytes)?;
        self.keep_retail_stage();
        let gma = self.retail_stage_gma()?;
        let followed = follow::follow_track_edit(&retail, &after, &bytes, gma.as_deref())?;
        let checked = gx_formats::coli::ColiFile::from_bytes(&followed.coli)?;
        checked.validate_bounds()?;
        self.coli = checked;
        let name = self.stage_gma_name();
        if let (Some(asset), Some(retail_gma)) = (self.assets.iter_mut().find(|a| a.name == name), gma) {
            asset.bytes = lz::compress(followed.gma.as_deref().unwrap_or(&retail_gma));
        }
        // Every apply starts from retail art: an earlier redraw is undone
        // even where this one leaves the map or preview unchanged.
        for name in &self.reshaped_art()[1..] {
            self.restore_retail(name);
        }
        let (minimap_textures, minimap_kept) = match self.follow_minimap(&retail, &after)? {
            Ok(count) => (count, None),
            Err(why) => (0, Some(why)),
        };
        let preview_vertices = self.follow_preview(&retail, &after)?;
        let scenery = self.bake_scenery()?;
        self.store_lens(edited)?;
        let track = TrackEditReport { edit, scenery: followed.report };
        Ok(LensReport { track, folds, unfollowed_turn, roots, scenery, minimap_textures, minimap_kept, preview_vertices })
    }
}
