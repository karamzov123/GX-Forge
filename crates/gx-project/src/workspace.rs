//! A track project: a pristine imported template, the editable
//! `layout.json`, and build outputs. Every build starts from the template in
//! memory, so rebuilds never compound.

use crate::{BuildReport, ProjectError, ProjectFolder, TrackVisuals, max_generated_nodes};
use gx_track::{CourseSlot, layout::Layout};
use std::io::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

pub struct TrackWorkspace {
    root: PathBuf,
}

/// A finished GameCube ISO build.
#[derive(Debug, Clone)]
pub struct BuiltTrack {
    pub iso: PathBuf,
    pub report: BuildReport,
}

/// A finished build for FZGX-Native: a `mods` folder with the track as its
/// only mod, for the game's `FZGX_MODS`.
#[derive(Debug, Clone)]
pub struct BuiltPcTrack {
    pub mods_dir: PathBuf,
    pub files: Vec<String>,
    pub report: BuildReport,
}

/// A standalone PC map set exported to a user-chosen folder (`stage/`,
/// `enemy_line/`, and `mapset.json`).
#[derive(Debug, Clone)]
pub struct PcMapSet {
    pub dir: PathBuf,
    pub files: Vec<String>,
    pub report: BuildReport,
}

fn io(path: &Path, source: std::io::Error) -> ProjectError {
    ProjectError::Io { path: path.to_path_buf(), source }
}

impl TrackWorkspace {
    /// Import slot 1 of `iso`, or the course `starter` is made from, into `root/template`, write `starter` as
    /// `root/layout.json`, and create `builds/` and `traces/`. `root` must not
    /// exist yet.
    pub fn create(iso: &Path, root: &Path, starter: &Layout) -> Result<Self, ProjectError> {
        if root.exists() {
            return Err(ProjectError::Exists(root.to_path_buf()));
        }
        fs::create_dir_all(root).map_err(|e| io(root, e))?;
        ProjectFolder::import_iso(iso, root.join("template"), starter.course.as_ref().map_or(1, |course| course.stage))?;
        let workspace = Self { root: root.to_path_buf() };
        workspace.save_layout(starter)?;
        for dir in ["builds", "traces"] {
            let path = root.join(dir);
            fs::create_dir_all(&path).map_err(|e| io(&path, e))?;
        }
        Ok(workspace)
    }

    /// A track that is course `stage` of `iso`, exactly (`gx_track::course`).
    pub fn create_from_course(iso: &Path, root: &Path, stage: u8) -> Result<Self, ProjectError> {
        Self::create(iso, root, &crate::course::layout_of(iso, stage)?)
    }

    /// Open an existing track project.
    pub fn open(root: &Path) -> Result<Self, ProjectError> {
        for required in ["template/project.json", "layout.json"] {
            if !root.join(required).is_file() {
                return Err(ProjectError::Verification(format!(
                    "{} is not a track project (missing {required})",
                    root.display()
                )));
            }
        }
        Ok(Self { root: root.to_path_buf() })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn layout_path(&self) -> PathBuf {
        self.root.join("layout.json")
    }

    pub fn traces_dir(&self) -> PathBuf {
        self.root.join("traces")
    }

    pub fn template(&self) -> Result<ProjectFolder, ProjectError> {
        ProjectFolder::load(self.root.join("template"))
    }

    pub fn load_layout(&self) -> Result<Layout, ProjectError> {
        Self::read_layout(&self.layout_path())
    }

    fn read_layout(path: &Path) -> Result<Layout, ProjectError> {
        let text = fs::read_to_string(path).map_err(|e| io(path, e))?;
        let mut layout: Layout = serde_json::from_str(&text).map_err(|e| ProjectError::Verification(format!("{}: {e}", path.display())))?;
        // Until 2026-12-29 a road imported from a course brought the node
        // limit of that course's slot, too few to race it in another one.
        if layout.fine && layout.course.is_none() {
            layout.max_nodes = None;
        }
        // The other curve was offered for such roads too, and kinks between
        // points that were fitted for this one.
        if layout.fine {
            layout.spline = gx_track::layout::SplineKind::Cubic;
        }
        Ok(layout)
    }

    /// Write `layout.json` through a sibling staging file and a rename. A
    /// saved layout supersedes the autosave, which is removed.
    pub fn save_layout(&self, layout: &Layout) -> Result<(), ProjectError> {
        self.write_json(layout, &self.layout_path(), ".layout.json.tmp")?;
        self.clear_autosave()
    }

    /// Unsaved edits, written periodically by the editor so a crash loses
    /// little: `layout.autosave.json`, never `layout.json`.
    pub fn autosave_path(&self) -> PathBuf {
        self.root.join("layout.autosave.json")
    }

    pub fn save_autosave(&self, layout: &Layout) -> Result<(), ProjectError> {
        self.write_json(layout, &self.autosave_path(), ".layout.autosave.json.tmp")
    }

    /// The autosaved layout, if there is one that differs from `layout.json`.
    pub fn load_autosave(&self) -> Result<Option<Layout>, ProjectError> {
        let path = self.autosave_path();
        if !path.exists() {
            return Ok(None);
        }
        let autosaved = Self::read_layout(&path)?;
        Ok((self.load_layout().ok().as_ref() != Some(&autosaved)).then_some(autosaved))
    }

    pub fn clear_autosave(&self) -> Result<(), ProjectError> {
        let path = self.autosave_path();
        match fs::remove_file(&path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(io(&path, e)),
            _ => Ok(()),
        }
    }

    fn write_json(&self, layout: &Layout, path: &Path, staging: &str) -> Result<(), ProjectError> {
        let staging = self.root.join(staging);
        let mut text = serde_json::to_string_pretty(layout)?;
        text.push('\n');
        // (On the disk before it takes the old one's place: a power cut
        // leaves one or the other, never an empty file.)
        fs::File::create(&staging).and_then(|mut file| file.write_all(text.as_bytes()).and_then(|()| file.sync_all())).map_err(|e| io(&staging, e))?;
        fs::rename(&staging, path).map_err(|e| io(path, e))?;
        gx_formats::disc_writer::settle(path).map_err(|e| io(path, e))
    }

    /// Remove old test builds: every `builds/<slot>-<stamp>.iso` but the
    /// newest `keep`, each with its `.log` and its `traces/` file. Only
    /// files with a build's own name are touched. Returns how many builds
    /// went and the bytes freed.
    pub fn prune_builds(&self, keep: usize) -> Result<(usize, u64), ProjectError> {
        let builds = self.root.join("builds");
        let entries = match fs::read_dir(&builds) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok((0, 0)),
            Err(e) => return Err(io(&builds, e)),
        };
        // (stamp, name without extension)
        let mut found: Vec<(u64, String)> = entries
            .filter_map(|entry| {
                let name = entry.ok()?.file_name().into_string().ok()?;
                let stem = name.strip_suffix(".iso")?;
                let (slot, stamp) = stem.split_once('-')?;
                (slot.len() == 2 && slot.bytes().all(|b| b.is_ascii_digit())).then_some(())?;
                Some((stamp.parse().ok()?, stem.to_string()))
            })
            .collect();
        found.sort();
        let old = found.len().saturating_sub(keep);
        let (mut removed, mut freed) = (0, 0);
        for (_, stem) in &found[..old] {
            let iso = builds.join(format!("{stem}.iso"));
            let size = fs::metadata(&iso).map(|m| m.len()).unwrap_or(0);
            fs::remove_file(&iso).map_err(|e| io(&iso, e))?;
            removed += 1;
            freed += size;
            for other in [builds.join(format!("{stem}.log")), self.traces_dir().join(format!("{stem}.jsonl"))] {
                if let Ok(meta) = fs::metadata(&other)
                    && fs::remove_file(&other).is_ok()
                {
                    freed += meta.len();
                }
            }
        }
        // Also prune old PC overlay build folders (`pc-<slot>-<stamp>`).
        let mut pc_found: Vec<(u64, String)> = fs::read_dir(&builds)
            .into_iter()
            .flatten()
            .filter_map(|entry| {
                let entry = entry.ok()?;
                if !entry.file_type().ok()?.is_dir() {
                    return None;
                }
                let name = entry.file_name().into_string().ok()?;
                let rest = name.strip_prefix("pc-")?;
                let (slot, stamp) = rest.split_once('-')?;
                (slot.len() == 2 && slot.bytes().all(|b| b.is_ascii_digit())).then_some(())?;
                Some((stamp.parse().ok()?, rest.to_string()))
            })
            .collect();
        pc_found.sort();
        let pc_old = pc_found.len().saturating_sub(keep);
        for (_, stem) in &pc_found[..pc_old] {
            let dir = builds.join(format!("pc-{stem}"));
            if fs::remove_dir_all(&dir).is_ok() {
                removed += 1;
            }
            let log = builds.join(format!("{stem}-pc.log"));
            if let Ok(meta) = fs::metadata(&log)
                && fs::remove_file(&log).is_ok()
            {
                freed += meta.len();
            }
        }
        Ok((removed, freed))
    }

    /// Generate `layout` into a fresh copy of the template and patch it into
    /// `slot` of `iso`, writing `builds/<slot>-<stamp>.iso`.
    pub fn build(
        &self,
        layout: &Layout,
        slot: CourseSlot,
        iso: &Path,
        visuals: &TrackVisuals,
        stamp: &str,
    ) -> Result<BuiltTrack, ProjectError> {
        let output = self.root.join("builds").join(format!("{:02}-{stamp}.iso", slot.get()));
        self.build_iso_to(layout, slot, iso, visuals, &output, visuals.allow_over_budget)
    }

    /// Generate `layout` and patch it into `slot` of `iso`, writing `output`.
    /// When `allow_over_budget` is true, GameCube retail memory/node limits are
    /// treated as advisory rather than blocking.
    pub fn build_iso_to(
        &self,
        layout: &Layout,
        slot: CourseSlot,
        iso: &Path,
        visuals: &TrackVisuals,
        output: &Path,
        allow_over_budget: bool,
    ) -> Result<BuiltTrack, ProjectError> {
        if output.exists() {
            return Err(ProjectError::Exists(output.to_path_buf()));
        }
        let mut visuals = visuals.clone();
        visuals.allow_over_budget = allow_over_budget;
        visuals.own_map_camera = true;
        let (mut project, report) = self.generate(layout, slot, iso, &visuals)?;
        project.set_map_camera(&gx_formats::disc::Disc::open(iso)?, slot, report.minimap_camera)?;
        if let Some(parent) = output.parent() {
            fs::create_dir_all(parent).map_err(|e| io(parent, e))?;
        }
        project.patch_iso_into_slot_with_options(iso, output, slot, allow_over_budget)?;
        Ok(BuiltTrack { iso: output.to_path_buf(), report })
    }

    /// Build `layout` for the native port: the changed files, as they would
    /// be on the disc, in a mod folder of their own under
    /// `builds/pc-<slot>-<stamp>/`. The game converts them when it starts.
    pub fn build_pc(
        &self,
        layout: &Layout,
        slot: CourseSlot,
        retail_iso: &Path,
        visuals: &TrackVisuals,
        stamp: &str,
    ) -> Result<BuiltPcTrack, ProjectError> {
        let mods_dir = self.root.join("builds").join(format!("pc-{:02}-{stamp}", slot.get()));
        if mods_dir.exists() {
            fs::remove_dir_all(&mods_dir).map_err(|e| io(&mods_dir, e))?;
        }
        let built = self.write_slot_to_fzgx_mod_dir(layout, slot, retail_iso, visuals, &mods_dir.join("GX Forge test"))?;
        Ok(BuiltPcTrack { mods_dir, files: built.files, report: built.report })
    }

    /// Export a mod folder for FZGX-Native (`stage/`, `enemy_line/`, and
    /// `mapset.json`) without GameCube budget restrictions.
    pub fn export_pc_map_set(
        &self,
        layout: &Layout,
        slot: CourseSlot,
        retail_iso: &Path,
        visuals: &TrackVisuals,
        info: &crate::pack::PackInfo,
        output_dir: &Path,
    ) -> Result<PcMapSet, ProjectError> {
        let PcMapSet { files: written, report, .. } = self.write_slot_to_fzgx_mod_dir(layout, slot, retail_iso, visuals, output_dir)?;
        let manifest = serde_json::json!({
            "format": "fzgx-pc-mapset",
            "version": 1,
            "target": "pc",
            "name": info.name,
            "author": info.author,
            "about": info.about,
            "course": slot.get(),
            "nodes": report.nodes,
            "lap": report.lap,
            "files": written,
        });
        let manifest_path = output_dir.join("mapset.json");
        let mut text = serde_json::to_string_pretty(&manifest)?;
        text.push('\n');
        fs::write(&manifest_path, text).map_err(|e| io(&manifest_path, e))?;
        Ok(PcMapSet { dir: output_dir.to_path_buf(), files: written, report })
    }

    /// A course pack of `layout` in `slot` (see [`crate::pack`]): the files
    /// a build changes, as a recipe over `iso` (the player's disc).
    pub fn export_pack(
        &self,
        layout: &Layout,
        slot: CourseSlot,
        iso: &Path,
        visuals: &TrackVisuals,
        info: &crate::pack::PackInfo,
    ) -> Result<crate::pack::CoursePack, ProjectError> {
        self.export_pack_with_options(layout, slot, iso, visuals, info, visuals.allow_over_budget)
    }

    /// Like [`Self::export_pack`], optionally permitting stages that exceed
    /// GameCube retail budgets.
    pub fn export_pack_with_options(
        &self,
        layout: &Layout,
        slot: CourseSlot,
        iso: &Path,
        visuals: &TrackVisuals,
        info: &crate::pack::PackInfo,
        allow_over_budget: bool,
    ) -> Result<crate::pack::CoursePack, ProjectError> {
        crate::pack::check_name(&info.name).map_err(ProjectError::Verification)?;
        let mut visuals = visuals.clone();
        visuals.allow_over_budget = allow_over_budget;
        let (project, _) = self.generate(layout, slot, iso, &visuals)?;
        let disc = gx_formats::disc::Disc::open(iso)?;
        let files = project.course_files_with_options(&disc, slot, allow_over_budget)?;
        let own = layout.is_course_road() || layout.course.as_ref().is_some_and(|c| c.converted.is_some());
        let info_track = if own {
            project.course_track_info()?
        } else {
            let active = layout.active().drivable().map_err(|e| ProjectError::Verification(e.to_string()))?.0;
            let track = active.capped(max_generated_nodes(slot)).track().map_err(|e| ProjectError::Verification(e.to_string()))?;
            crate::pack::track_info(&track, layout.width, &active)
        };
        crate::pack::make_pack(&disc, slot, &files, info, info_track, Some(serde_json::to_value(layout)?))
    }

    /// Generate `layout` for `slot` into a fresh copy of the template (what
    /// [`Self::build`] patches into the ISO), reading retail art from `iso`.
    pub fn generate(
        &self,
        layout: &Layout,
        slot: CourseSlot,
        iso: &Path,
        visuals: &TrackVisuals,
    ) -> Result<(crate::ProjectFolder, crate::BuildReport), ProjectError> {
        let (mut project, mut report) = self.generate_road(layout, slot, iso, visuals)?;
        if layout.goal.is_some() || layout.goal_road().is_some() {
            project.apply_goal(layout, slot, iso, &mut report)?;
        }
        Ok((project, report))
    }

    /// The road and all that stands by it; its goal is the start line.
    fn generate_road(
        &self,
        layout: &Layout,
        slot: CourseSlot,
        iso: &Path,
        visuals: &TrackVisuals,
    ) -> Result<(crate::ProjectFolder, crate::BuildReport), ProjectError> {
        if layout.is_course_road() {
            let mut project = self.template()?;
            let report = project.build_course(&layout.active(), slot, iso, visuals, &self.root)?;
            return Ok((project, report));
        }
        layout.check_grid_start().map_err(|e| ProjectError::Verification(e.to_string()))?;
        // Hidden items are kept in the layout but not built; an incomplete
        // track is raced with gaps where its roads end.
        let layout = &layout.active().drivable().map_err(|e| ProjectError::Verification(e.to_string()))?.0;
        let mut project = self.template()?;
        // What is still the road of the in-game course it was made from is
        // built as that road.
        let refuse = |e: &dyn std::fmt::Display| ProjectError::Verification(e.to_string());
        let mut plan = None;
        if let Some(was) = layout.course.as_ref().and_then(|course| course.converted.as_deref()) {
            project.apply_lens(&was.lens(), gx_track::edit::EditOptions { allow_stale: true })?;
            let graph = gx_formats::coli_layout::read_track_graph(project.coli.bytes())?;
            plan = gx_track::keep::plan(layout, &graph).map_err(|e| refuse(&e))?.map(|plan| (plan, graph));
        }
        if let Some(own) = plan.as_ref().filter(|(plan, _)| plan.is_whole()).and_then(|_| gx_track::keep::as_course(layout)) {
            let mut project = self.template()?;
            let report = project.build_course(&own, slot, iso, visuals, &self.root)?;
            return Ok((project, report));
        }
        let whole = layout;
        let most = max_generated_nodes(slot);
        let track = match &plan {
            Some((plan, _)) => plan.track(most.is_some()),
            None => layout.capped(most).track(),
        }
        .map_err(|e| refuse(&e))?;
        let generated = plan.as_ref().map(|(plan, _)| Layout { looks: plan.looks(&track), ..plan.layout.clone() });
        let layout = generated.as_ref().unwrap_or(layout);
        // The layout's own texture and scenery paths (relative to the
        // workspace folder) unless the caller already supplied assets.
        let mut resolved;
        let visuals = if visuals.custom.is_empty() {
            resolved = TrackVisuals { custom: crate::CustomAssets::from_layout(layout, &self.root)?, ..visuals.clone() };
            // If a custom `.glb` distant skyline backdrop is configured, include it centered on the track.
            if let Some(backdrop_rel) = &layout.atmosphere.custom_backdrop {
                let glb = crate::read_own(&self.root, backdrop_rel, gx_formats::glb::MAX_GLB_BYTES as u64, "backdrop")?;
                let (mut cx, mut cy, mut cz) = (0.0f32, 0.0f32, 0.0f32);
                let n = layout.points.len().max(1) as f32;
                for p in &layout.points {
                    cx += p.x;
                    cy += p.y;
                    cz += p.z;
                }
                resolved.custom.scenery.push(crate::custom::SceneryModel {
                    name: Path::new(backdrop_rel.trim()).file_name().map_or_else(|| "backdrop.glb".into(), |n| n.to_string_lossy().into_owned()),
                    glb,
                    position: [cx / n, cy / n, cz / n],
                    yaw_degrees: 0.0,
                    scale: layout.atmosphere.backdrop_scale.max(0.01),
                });
            }
            &resolved
        } else {
            visuals
        };
        // In the surroundings of an in-game course: its floor and walls.
        let on_course = layout.course.is_some();
        let floor = if on_course { project.course_floor()? } else { 0.0 };
        let mut on_its_course;
        let mut own_zones = Vec::new();
        let mut seen = Vec::new();
        let visuals = if on_course {
            seen = project.scenery_seen()?;
            own_zones = gx_formats::coli_layout::cpu_zones(project.coli.bytes())?;
            on_its_course = TrackVisuals { kept_surfaces: project.prepare_converted(whole, plan.as_ref().map(|p| &p.0), &track, slot, iso)?, ..visuals.clone() };
            if let Some((plan, _)) = &plan {
                on_its_course.draw_beside_own_road(plan.undrawn());
            }
            &on_its_course
        } else {
            visuals
        };
        // Road that is there for the game only.
        let with_unseen;
        let unseen = whole.unseen(track.lap_length());
        let visuals = if unseen.is_empty() {
            visuals
        } else {
            let time = |d: f32| d / track.lap_length() * gx_track::generate::LOOP_TIME;
            let mut own = visuals.clone();
            own.kept_road.extend(unseen.iter().map(|&(a, b)| (time(a), time(b))));
            with_unseen = own;
            &with_unseen
        };
        project.add_dash_board(iso)?;
        for look in visuals.custom.looks.iter().chain(visuals.custom.ground_looks.iter().map(|(_, look)| look)) {
            project.add_library_look(iso, look)?;
        }
        for item in visuals.custom.retail_scenery.iter().filter(|item| !item.hidden) {
            project.add_library_model(iso, item.stage, &item.model)?;
        }
        for (stage, texture) in visuals.custom.retail_textures() {
            project.add_library_texture(iso, stage, texture)?;
        }
        let mut report = project.build_generated_track_with_ai_line(
            &track,
            &layout.effects,
            &layout.ai_line,
            visuals,
            Some(slot),
        )?;
        if on_course {
            let road: Vec<[f32; 3]> = track.road_samples().iter().map(|s| s.centre).collect();
            report.sky = project.dress_course(layout, slot, iso, &self.root, !visuals.allow_over_budget, &road, floor)?;
            if let Some((plan, graph)) = &plan {
                let spliced = project.splice_course(plan, graph, &track, &own_zones, iso)?;
                let own: Vec<bool> = spliced.parts.iter().flat_map(|p| std::iter::repeat_n(matches!(p.of, gx_track::keep::Source::Course(..)), p.nodes)).collect();
                project.show_scenery(&seen, |node| own.get(node).copied().unwrap_or(false))?;
                (report.nodes, report.lap) = (spliced.graph.nodes.len(), spliced.graph.track_length);
                if report.sky.is_some() && !visuals.allow_over_budget {
                    project.check_stage_budget()?;
                }
                report.coli_after = project.coli.bytes().len();
                return Ok((project, report));
            }
            project.show_scenery(&seen, |_| false)?;
            if report.sky.is_some() && !visuals.allow_over_budget {
                project.check_stage_budget()?;
            }
            report.coli_after = project.coli.bytes().len();
            return Ok((project, report));
        }
        build_sky(&mut project, &mut report, layout, &track, slot, iso, &self.root, !visuals.allow_over_budget)?;
        apply_fog(&mut project, layout, slot.get())?;
        // Apply Stage Studio COLI extensions (auto min_y, open track, anim range, volumes, spawns, gates).
        apply_stage_studio_to_coli(&mut project.coli, layout)?;
        Ok((project, report))
    }

    /// Write one track's raw GameCube `.lz` + `enemy_line/` + venue `bg/`
    /// files into an existing FZGX-Native mod folder `out_dir` without removing
    /// other slots already placed in `out_dir` (used by Grand Prix Mod Builder).
    pub fn write_slot_to_fzgx_mod_dir(
        &self,
        layout: &Layout,
        slot: CourseSlot,
        retail_iso: &Path,
        visuals: &TrackVisuals,
        out_dir: &Path,
    ) -> Result<PcMapSet, ProjectError> {
        let mut visuals = visuals.clone();
        visuals.allow_over_budget = true;
        let (project, report) = self.generate(layout, slot, retail_iso, &visuals)?;
        let files = project.course_files_for_pc(slot)?;
        fs::create_dir_all(out_dir).map_err(|e| io(out_dir, e))?;
        let mut written = Vec::with_capacity(files.len());
        for (rel, bytes) in &files {
            let dest = out_dir.join(rel);
            if let Some(parent) = dest.parent() {
                fs::create_dir_all(parent).map_err(|e| io(parent, e))?;
            }
            fs::write(&dest, bytes).map_err(|e| io(&dest, e))?;
            written.push(rel.clone());
        }
        Ok(PcMapSet { dir: out_dir.to_path_buf(), files: written, report })
    }
}

/// FZGX-Native's own mods folder (`~/.local/share/fzgx/mods` on Linux, `%APPDATA%/fzgx/mods` on Windows).
pub fn fzgx_pc_mods_dir() -> Option<PathBuf> {
    #[cfg(target_os = "windows")]
    {
        std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join("fzgx").join("mods"))
    }
    #[cfg(not(target_os = "windows"))]
    {
        std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local").join("share")))
            .map(|d| d.join("fzgx").join("mods"))
    }
}

/// Apply COLI fog parameters from the track's VenueAtmosphere.
pub(crate) fn apply_fog(project: &mut ProjectFolder, layout: &Layout, slot: u8) -> Result<(), ProjectError> {
    if !layout.atmosphere.is_default() {
        let atmo = layout.atmosphere.resolve(slot);
        let (start, end) = if atmo.fog_enabled {
            (atmo.fog_start, atmo.fog_end)
        } else {
            (1_000_000.0, 2_000_000.0)
        };
        if project.coli.header().fog_curves != 0 {
            let _ = project.coli.set_fog_parameters(atmo.fog_type, start, end, atmo.fog_color);
        } else if atmo.fog_enabled {
            // Five courses have no fog of their own to change.
            let key = gx_formats::coli_layout::FogCurveKey { frame: 0.0, start, end, color: atmo.fog_color };
            let bytes = gx_formats::coli_layout::set_fog_curves(project.coli.bytes(), atmo.fog_type, &[key])?;
            project.coli = gx_formats::coli::ColiFile::from_bytes(&bytes)?;
        }
    }
    Ok(())
}

/// Apply Stage Studio rules, auto `min_y`, volumes, spawns, and gates to `coli`.
pub(crate) fn apply_stage_studio_to_coli(coli: &mut gx_formats::coli::ColiFile, layout: &Layout) -> Result<(), ProjectError> {
    let studio = &layout.studio;
    let mut bytes = coli.bytes().to_vec();
    let mut changed = false;

    // Auto or manual fall-off floor (`CourseFile.min_y`).
    let desired_min_y = if let Some(override_y) = studio.rules.min_y_override {
        Some(override_y)
    } else if studio.rules.auto_min_y && !layout.points.is_empty() {
        let lowest = layout
            .points
            .iter()
            .chain(layout.roads.iter().filter(|road| road.ground && !road.hidden).flat_map(|road| &road.points))
            .map(|p| p.y)
            .chain(layout.roads.iter().filter(|road| road.ground && !road.hidden).flat_map(|road| {
                let down = road.motion.map_or(0.0, |motion| motion.travel[1].min(0.0));
                road.points.iter().map(move |p| p.y + down)
            }))
            .chain(studio.moving_cells.iter().map(|cell| cell.position[1] - cell.amplitude[1].abs()))
            .fold(f32::INFINITY, f32::min);
        lowest.is_finite().then_some(lowest)
    } else {
        None
    };
    if let Some(min_y) = desired_min_y
        && let Ok(updated) = gx_formats::coli_layout::set_min_y(&bytes, min_y)
    {
        bytes = updated;
        changed = true;
    }

    if studio.rules.point_to_point_open {
        bytes = gx_formats::coli_layout::set_is_open(&bytes, true)?;
        changed = true;
    }

    if studio.rules.anim_start_frame != 0.0 || studio.rules.anim_end_frame != 0.0 {
        bytes = gx_formats::coli_layout::set_course_anim_range(
            &bytes,
            studio.rules.anim_start_frame,
            studio.rules.anim_end_frame,
        )?;
        changed = true;
    }

    let eff = studio.effect_volume_records();
    let trg = studio.trigger_volume_records();
    if !eff.is_empty() || !trg.is_empty() {
        bytes = gx_formats::coli_layout::append_volumes(&bytes, &eff, &trg)?;
        changed = true;
    }

    let spawns = studio.spawn_records();
    if !spawns.is_empty() {
        bytes = gx_formats::coli_layout::append_spawns(&bytes, &spawns)?;
        changed = true;
    }

    let gates = studio.gate_records();
    if !gates.is_empty() {
        bytes = gx_formats::coli_layout::append_gates(&bytes, &gates)?;
        changed = true;
    }

    if studio.fog_curves.enabled && !studio.fog_curves.keyframes.is_empty() {
        let fkeys: Vec<gx_formats::coli_layout::FogCurveKey> = studio
            .fog_curves
            .keyframes
            .iter()
            .map(|k| gx_formats::coli_layout::FogCurveKey {
                frame: k.frame,
                start: k.start,
                end: k.end,
                color: k.color,
            })
            .collect();
        bytes = gx_formats::coli_layout::set_fog_curves(&bytes, studio.fog_curves.fog_type, &fkeys)?;
        changed = true;
    }

    if changed {
        *coli = gx_formats::coli::ColiFile::from_bytes(&bytes)?;
    }
    Ok(())
}

/// Put the track's sky round it (`gx_track::sky`): the one picked, or the
/// slot's own. In a slot of the template's venue its own objects are that
/// sky already, and are hidden when it is to have another.
fn build_sky(
    project: &mut crate::ProjectFolder,
    report: &mut crate::BuildReport,
    layout: &Layout,
    track: &gx_track::generate::GeneratedTrack,
    slot: CourseSlot,
    iso: &Path,
    root: &Path,
    enforce_budget: bool,
) -> Result<(), ProjectError> {
    use gx_track::atmosphere::Venue;
    let atmosphere = &layout.atmosphere;
    if crate::sky::is_the_slots_own(atmosphere, slot.get()) {
        return Ok(());
    }
    if crate::sky::loads_the_templates_venue(slot.get()) {
        project.hide_own_venue(iso)?;
    }
    let before = project.clone();
    let points: Vec<[f32; 3]> = track.road_samples().iter().map(|s| s.centre).collect();
    match project.append_sky_that_fits(iso, root, &atmosphere.layers(slot.get()), &points, crate::road_unlit(slot), enforce_budget) {
        Ok(sky) => report.sky = Some(sky),
        // Nobody asked for this sky: a track that was built without it still is.
        Err(error) if !atmosphere.has_own_layers() && atmosphere.venue == Venue::SlotDefault => {
            *project = before;
            report.sky_left_out = Some(error.to_string());
        }
        Err(error) => return Err(ProjectError::Verification(format!("the sky: {error}. Hide a layer, or build for FZGX-Native, which has no such limit"))),
    }
    report.coli_after = project.coli.bytes().len();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn demo() -> Layout {
        serde_json::from_str(include_str!("../../../examples/layouts/demo-effects.json")).unwrap()
    }

    #[test]
    fn old_builds_are_removed_with_their_logs_and_traces_and_nothing_else() {
        let dir = tempfile::tempdir().unwrap();
        let workspace = TrackWorkspace { root: dir.path().to_path_buf() };
        assert_eq!(workspace.prune_builds(2).unwrap(), (0, 0), "no builds folder yet");
        fs::create_dir_all(dir.path().join("builds")).unwrap();
        fs::create_dir_all(workspace.traces_dir()).unwrap();
        for stamp in [100, 200, 300, 400] {
            fs::write(dir.path().join(format!("builds/09-{stamp}.iso")), [0u8; 10]).unwrap();
            fs::write(dir.path().join(format!("builds/09-{stamp}.log")), [0u8; 3]).unwrap();
            fs::write(workspace.traces_dir().join(format!("09-{stamp}.jsonl")), [0u8; 5]).unwrap();
        }
        // Another slot's newer build counts by its time; other files are not builds.
        fs::write(dir.path().join("builds/01-350.iso"), [0u8; 10]).unwrap();
        for other in ["builds/mine.iso", "builds/9-500.iso", "builds/09-new.iso", "builds/notes.txt"] {
            fs::write(dir.path().join(other), [0u8; 7]).unwrap();
        }
        assert_eq!(workspace.prune_builds(2).unwrap(), (3, 3 * 18));
        let mut left: Vec<String> = fs::read_dir(dir.path().join("builds")).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        left.sort();
        assert_eq!(left, ["01-350.iso", "09-400.iso", "09-400.log", "09-new.iso", "9-500.iso", "mine.iso", "notes.txt"]);
        assert_eq!(fs::read_dir(workspace.traces_dir()).unwrap().count(), 1);
        assert_eq!(workspace.prune_builds(2).unwrap(), (0, 0));
        assert_eq!(workspace.prune_builds(0).unwrap().0, 2);
    }

    #[test]
    fn layout_save_is_atomic_and_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        let workspace = TrackWorkspace { root: dir.path().to_path_buf() };
        workspace.save_layout(&demo()).unwrap();
        assert_eq!(workspace.load_layout().unwrap(), demo());
        let leftovers: Vec<_> = std::fs::read_dir(dir.path()).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(leftovers, vec![std::ffi::OsString::from("layout.json")]);
    }

    #[test]
    fn autosaves_are_offered_until_the_layout_is_saved() {
        let dir = tempfile::tempdir().unwrap();
        let workspace = TrackWorkspace { root: dir.path().to_path_buf() };
        workspace.save_layout(&demo()).unwrap();
        assert_eq!(workspace.load_autosave().unwrap(), None);
        workspace.save_autosave(&demo()).unwrap();
        assert_eq!(workspace.load_autosave().unwrap(), None, "same as layout.json: nothing to recover");
        let mut edited = demo();
        edited.width += 4.0;
        workspace.save_autosave(&edited).unwrap();
        assert_eq!(workspace.load_layout().unwrap(), demo(), "layout.json untouched");
        assert_eq!(workspace.load_autosave().unwrap(), Some(edited.clone()));
        workspace.save_layout(&edited).unwrap();
        assert!(!workspace.autosave_path().exists(), "saving supersedes the autosave");
        workspace.clear_autosave().unwrap();
    }

    #[test]
    fn load_layout_reports_bad_json() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("layout.json"), "{ not json").unwrap();
        let workspace = TrackWorkspace { root: dir.path().to_path_buf() };
        let error = workspace.load_layout().unwrap_err().to_string();
        assert!(error.contains("layout.json"), "{error}");
    }

    #[test]
    fn a_road_imported_with_the_node_limit_of_its_course_loses_it() {
        let dir = tempfile::tempdir().unwrap();
        let workspace = TrackWorkspace { root: dir.path().to_path_buf() };
        let points = [[0.0, 0.0], [0.0, -900.0], [900.0, -900.0], [900.0, 0.0]].map(|[x, z]| gx_track::layout::LayoutPoint { x, y: 0.0, z, bank: 0.0, width: None, pitch: None, turn: None });
        let mut layout = Layout::bare(points.to_vec(), 90.0);
        let mut limit = |fine: bool, course: Option<u8>| {
            (layout.fine, layout.max_nodes) = (fine, Some(19));
            layout.course = course.map(|stage| gx_track::course::CourseStart { stage, road: None, converted: None, objects: Vec::new(), known: Default::default() });
            workspace.save_layout(&layout).unwrap();
            workspace.load_layout().unwrap().max_nodes
        };
        assert_eq!(limit(true, None), None);
        assert_eq!(limit(false, None), Some(19), "one set by hand");
        assert_eq!(limit(true, Some(29)), Some(19), "the course itself");
        let mut kept = layout.clone();
        (kept.fine, kept.max_nodes, kept.course) = (true, Some(19), None);
        kept.points[1].y = 5.0;
        workspace.save_autosave(&kept).unwrap();
        assert_eq!(workspace.load_autosave().unwrap().unwrap().max_nodes, None, "work not saved yet");
    }

    /// The points of a road made from a course are fitted for the cubic
    /// curve; the other one kinks between them.
    #[test]
    fn a_road_made_from_a_course_opens_with_the_curve_it_was_fitted_for() {
        use gx_track::layout::SplineKind;
        let dir = tempfile::tempdir().unwrap();
        let workspace = TrackWorkspace { root: dir.path().to_path_buf() };
        let points = [[0.0, 0.0], [0.0, -900.0], [900.0, -900.0], [900.0, 0.0]].map(|[x, z]| gx_track::layout::LayoutPoint { x, y: 0.0, z, bank: 0.0, width: None, pitch: None, turn: None });
        let mut layout = Layout { spline: SplineKind::CatmullRom, fine: true, ..Layout::bare(points.to_vec(), 90.0) };
        workspace.save_layout(&layout).unwrap();
        assert_eq!(workspace.load_layout().unwrap().spline, SplineKind::Cubic);
        layout.fine = false;
        workspace.save_layout(&layout).unwrap();
        assert_eq!(workspace.load_layout().unwrap().spline, SplineKind::CatmullRom, "a road of its own");
    }

    #[test]
    fn open_requires_template_and_layout() {
        let dir = tempfile::tempdir().unwrap();
        assert!(TrackWorkspace::open(dir.path()).is_err());
    }
}
