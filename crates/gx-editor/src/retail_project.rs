//! A retail course opened by itself (File → Import, or a project folder): its
//! parts as they are on the disc, a few of them editable in place, and the
//! patched disc it is written to.

use super::*;

pub(super) fn project_overview_text(project: &ProjectFolder) -> Result<String, String> {
    let report = project
        .coli
        .validation_report()
        .map_err(|error| format!("Validation failed: {error}"))?;
    let asset_bytes = project
        .assets
        .iter()
        .try_fold(0usize, |total, asset| total.checked_add(asset.bytes.len()))
        .ok_or_else(|| "Validation failed: opaque asset byte count overflowed".to_owned())?;
    Ok(format!(
        "target_slot={}\ncoli_bytes={}\nopaque_asset_count={}\nopaque_asset_bytes={}\nchecked_known_range_count={}",
        project.target_slot.get(),
        report.file_len,
        project.assets.len(),
        asset_bytes,
        report.known_ranges.len(),
    ))
}

pub(super) fn asset_display_rows(project: &ProjectFolder) -> Vec<AssetDisplayRow> {
    let mut assets = project.assets.iter().collect::<Vec<_>>();
    assets.sort_by(|left, right| {
        left.name
            .cmp(&right.name)
            .then_with(|| left.bytes.cmp(&right.bytes))
    });
    assets
        .into_iter()
        .map(|asset| AssetDisplayRow {
            path: asset.name.clone(),
            byte_size: asset.bytes.len(),
            label: "Opaque (preserved)",
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct AssetDisplayRow {
    path: String,
    byte_size: usize,
    label: &'static str,
}

impl fmt::Display for AssetDisplayRow {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "{} — {} bytes — {}",
            self.path, self.byte_size, self.label
        )
    }
}

pub(super) fn parse_f32(name: &str, value: &str) -> Result<f32, String> {
    value
        .parse::<f32>()
        .map_err(|_| format!("{name} must be a finite f32"))
        .and_then(|value| {
            value
                .is_finite()
                .then_some(value)
                .ok_or_else(|| format!("{name} must be a finite f32"))
        })
}

pub(super) fn distance_preview_fraction(
    start: f32,
    end: f32,
    track_length: f32,
) -> Result<(f32, f32), String> {
    if !track_length.is_finite() || track_length <= 0.0 {
        return Err("preview requires a positive finite track length".into());
    }
    if !start.is_finite() || !end.is_finite() || start < 0.0 || end < start {
        return Err("preview requires finite ordered non-negative distances".into());
    }
    Ok((
        (start / track_length).clamp(0.0, 1.0),
        (end / track_length).clamp(0.0, 1.0),
    ))
}

pub(super) fn course_distance_preview_ranges(project: &ProjectFolder) -> Result<Vec<(f32, f32)>, String> {
    let track_length = project
        .coli
        .track_length_value()
        .map_err(|error| format!("Preview unavailable: {error}"))?;
    project
        .coli
        .surface_attribute_areas()
        .map_err(|error| format!("Preview unavailable: {error}"))?
        .iter()
        .enumerate()
        .map(|(index, area)| {
            distance_preview_fraction(area.start_distance(), area.end_distance(), track_length)
                .map_err(|error| format!("Preview area {index}: {error}"))
        })
        .collect()
}

/// Normalized top-down XZ points for the proven checkpoint planes.
///
/// Returns consecutive pairs: each pair is one checkpoint record's own
/// start and end plane position. Records are deliberately not joined into a
/// polyline — node-to-node ordering is not proven, so no connectivity is
/// drawn that the file does not state. X and Z share one scale so the shape
/// keeps its real aspect ratio, and Z is flipped to screen-up.
pub(super) fn track_map_segments(project: &ProjectFolder) -> Result<Vec<(f32, f32)>, String> {
    let positions = project
        .coli
        .checkpoint_plane_positions()
        .map_err(|error| format!("Map unavailable: {error}"))?;
    if positions.is_empty() {
        return Err("Map unavailable: this course has no checkpoint records".into());
    }
    if !positions
        .iter()
        .all(|p| p[0].is_finite() && p[2].is_finite())
    {
        return Err("Map unavailable: non-finite checkpoint position".into());
    }
    let (mut min_x, mut max_x) = (positions[0][0], positions[0][0]);
    let (mut min_z, mut max_z) = (positions[0][2], positions[0][2]);
    for p in &positions {
        min_x = min_x.min(p[0]);
        max_x = max_x.max(p[0]);
        min_z = min_z.min(p[2]);
        max_z = max_z.max(p[2]);
    }
    let span = (max_x - min_x).max(max_z - min_z);
    let span = if span > 0.0 { span } else { 1.0 };
    Ok(positions
        .iter()
        .map(|p| ((p[0] - min_x) / span, 1.0 - (p[2] - min_z) / span))
        .collect())
}

pub(super) fn nearest_checkpoint(
    points: &[(f32, f32)],
    cursor: (f32, f32),
    threshold: f32,
) -> Option<usize> {
    points
        .as_chunks::<2>()
        .0
        .iter()
        .enumerate()
        .filter_map(|(index, pair)| {
            let distance = pair
                .iter()
                .map(|point| (point.0 - cursor.0).hypot(point.1 - cursor.1))
                .fold(f32::INFINITY, f32::min);
            (distance <= threshold).then_some((index, distance))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(index, _)| index)
}

#[derive(Debug, Clone, Copy)]
pub(super) struct ProvenCheckpoint3d {
    start: [f32; 3],
    end: [f32; 3],
    start_normal: [f32; 3],
    end_normal: [f32; 3],
}

pub(super) fn proven_checkpoint_3d(project: &ProjectFolder) -> Result<Vec<ProvenCheckpoint3d>, String> {
    let nodes = project
        .coli
        .track_nodes()
        .map_err(|error| error.to_string())?;
    let mut segments = Vec::new();
    for (node_index, node) in nodes.iter().enumerate() {
        for checkpoint_index in 0..node.checkpoint_count() as usize {
            let Some((start, end)) = project
                .coli
                .checkpoint_planes(node_index, checkpoint_index)
                .map_err(|error| error.to_string())?
            else {
                continue;
            };
            segments.push(ProvenCheckpoint3d {
                start: start.position,
                end: end.position,
                start_normal: start.normal,
                end_normal: end.normal,
            });
        }
    }
    Ok(segments)
}

pub(super) fn orbit_point(point: [f32; 3], yaw: f32, pitch: f32) -> (f32, f32) {
    let (sin_yaw, cos_yaw) = yaw.sin_cos();
    let rotated_x = point[0] * cos_yaw - point[2] * sin_yaw;
    let rotated_z = point[0] * sin_yaw + point[2] * cos_yaw;
    let (sin_pitch, cos_pitch) = pitch.sin_cos();
    (
        rotated_x,
        point[1] * cos_pitch - rotated_z * sin_pitch,
    )
}


pub(super) fn zoom_at_point(
    pan: egui::Vec2,
    zoom: f32,
    anchor: (f32, f32),
    factor: f32,
) -> (egui::Vec2, f32) {
    let next_zoom = (zoom * factor).clamp(0.25, 8.0);
    let scale = next_zoom / zoom;
    let next_pan = egui::vec2(
        anchor.0 - (anchor.0 - pan.x) * scale,
        anchor.1 - (anchor.1 - pan.y) * scale,
    );
    (next_pan, next_zoom)
}

pub(super) fn frame_pair(zoom: f32, pair: [(f32, f32); 2]) -> egui::Vec2 {
    let center = ((pair[0].0 + pair[1].0) * 0.5, (pair[0].1 + pair[1].1) * 0.5);
    egui::vec2(0.5 - center.0 * zoom, 0.5 - center.1 * zoom)
}

pub(super) fn surface_area_count(project: &ProjectFolder) -> Result<usize, String> {
    project
        .coli
        .surface_attribute_areas()
        .map(|areas| areas.len())
        .map_err(|error| format!("Surface area count unavailable: {error}"))
}

pub(super) fn surface_area_selector_message(project: &ProjectFolder, area_index: usize) -> String {
    match surface_area_count(project) {
        Ok(0) => "Surface area index: 0 / 0 (no surface areas available)".into(),
        Ok(count) => format!(
            "Surface area index: {} / {}",
            area_index.min(count - 1),
            count
        ),
        Err(error) => error,
    }
}

pub(super) fn parse_import_slot(value: &str) -> Result<u8, String> {
    value
        .trim()
        .parse::<u8>()
        .map_err(|_| "target slot must be an integer from 0 to 255".into())
}

pub(super) fn parse_patch_destination_slot(
    value: &str,
    loaded_slot: CourseSlot,
) -> Result<CourseSlot, String> {
    let value = value.trim();
    if value.is_empty() {
        return Ok(loaded_slot);
    }
    let numeric = value
        .parse::<u16>()
        .map_err(|_| format!("destination slot {value} is not a numeric slot"))?;
    CourseSlot::new(numeric)
        .map_err(|error| format!("destination slot {value} is invalid: {error}"))
}

pub(super) fn patch_destination_label(value: &str, loaded_slot: CourseSlot) -> String {
    let value = value.trim();
    if value.is_empty() {
        loaded_slot.get().to_string()
    } else {
        value.to_owned()
    }
}

pub(super) fn patch_status_failure(source_slot: u8, destination_slot: u8, error: &str) -> String {
    format!(
        "ISO patch rejected: source project slot {source_slot}, destination slot {destination_slot}: {error}"
    )
}

pub(super) fn import_guard(
    iso_path: &str,
    destination_path: &str,
    slot: Result<u8, String>,
) -> Result<(), String> {
    if iso_path.trim().is_empty() {
        return Err("ISO import blocked: set an ISO path first".into());
    }
    if destination_path.trim().is_empty() {
        return Err("ISO import blocked: set a destination project folder first".into());
    }
    slot.map_err(|error| format!("ISO import blocked: {error}"))?;
    let destination = std::path::Path::new(destination_path.trim());
    if destination.exists() {
        return Err(format!(
            "ISO import blocked: destination already exists: {}",
            destination.display()
        ));
    }
    Ok(())
}

pub(super) fn ensure_new_output(path: &std::path::Path) -> Result<(), String> {
    if path.exists() {
        Err(format!("output already exists: {}", path.display()))
    } else {
        Ok(())
    }
}

pub(super) fn verify_runtime_args(
    course_slot: &str,
    iso_path: &str,
    project_path: &str,
    dump_mem1_path: &str,
) -> Vec<String> {
    let mut args = vec![
        "test".into(),
        "course".into(),
        "--iso".into(),
        iso_path.into(),
        "--course".into(),
        course_slot.into(),
        "--expect-coli".into(),
        PathBuf::from(project_path)
            .join("coli.bin")
            .display()
            .to_string(),
    ];
    if !dump_mem1_path.is_empty() {
        args.push("--dump-mem1".into());
        args.push(dump_mem1_path.into());
    }
    args
}

pub(super) fn verify_runtime_guard_state(
    has_project: bool,
    has_iso_path: bool,
    has_project_path: bool,
    edits_ready: bool,
) -> &'static str {
    if !has_project {
        "Verify runtime blocked: load a project first"
    } else if !has_iso_path {
        "Verify runtime blocked: set an ISO path first"
    } else if !has_project_path {
        "Verify runtime blocked: set a project folder first"
    } else if !edits_ready {
        "Verify runtime blocked: validate current edits first"
    } else {
        "Verify runtime ready"
    }
}

pub(super) fn verify_runtime_process_status(passed: bool, output_tail: &str) -> String {
    format!(
        "Verify runtime {}: {}",
        if passed { "passed" } else { "failed" },
        output_tail
    )
}

pub(super) fn gx_cli_path() -> Result<PathBuf, String> {
    if let Some(path) = std::env::var_os("GX_CLI").filter(|path| !path.is_empty()) {
        return Ok(PathBuf::from(path));
    }
    let executable = std::env::current_exe().map_err(|error| format!("find gx CLI: {error}"))?;
    let parent = executable
        .parent()
        .ok_or_else(|| "find gx CLI: executable has no parent".to_owned())?;
    Ok(parent.join(format!("gx{}", std::env::consts::EXE_SUFFIX)))
}

pub(super) fn output_tail(stdout: &[u8], stderr: &[u8]) -> String {
    let mut output = String::from_utf8_lossy(stdout).into_owned();
    let error = String::from_utf8_lossy(stderr);
    if !error.is_empty() {
        if !output.is_empty() && !output.ends_with('\n') {
            output.push('\n');
        }
        output.push_str(&error);
    }
    const TAIL_BYTES: usize = 2_000;
    if output.len() > TAIL_BYTES {
        output.split_off(output.len() - TAIL_BYTES)
    } else if output.is_empty() {
        "no output".into()
    } else {
        output
    }
}

pub(super) struct CheckpointPositionInput<'a> {
    node_index: usize,
    checkpoint_index: usize,
    plane_start: bool,
    x_text: &'a str,
    y_text: &'a str,
    z_text: &'a str,
}

// Keep the established seven editor-control inputs together with the grouped
// checkpoint input; splitting this compatibility helper would obscure the
// one-snapshot validation flow.
#[allow(clippy::too_many_arguments)]
pub(super) fn prepare_patch_project(
    project: &ProjectFolder,
    area_index: usize,
    track_length_text: &str,
    start_text: &str,
    end_text: &str,
    lateral_start_text: &str,
    lateral_end_text: &str,
    checkpoint: CheckpointPositionInput<'_>,
) -> Result<ProjectFolder, String> {
    let track_length = parse_f32("track length", track_length_text)?;
    let values = (
        parse_f32("start", start_text)?,
        parse_f32("end", end_text)?,
        parse_f32("lateral start", lateral_start_text)?,
        parse_f32("lateral end", lateral_end_text)?,
    );
    let mut edited = project.clone();
    edited
        .coli
        .set_track_length_value(track_length)
        .map_err(|e| e.to_string())?;
    let mut areas = edited
        .coli
        .surface_attribute_areas_mut()
        .map_err(|e| e.to_string())?;
    areas
        .set_start_distance(area_index, values.0)
        .and_then(|_| areas.set_end_distance(area_index, values.1))
        .and_then(|_| areas.set_lateral_start(area_index, values.2))
        .and_then(|_| areas.set_lateral_end(area_index, values.3))
        .map_err(|e| e.to_string())?;
    let checkpoint_inputs = [checkpoint.x_text, checkpoint.y_text, checkpoint.z_text];
    if checkpoint_inputs.iter().any(|value| !value.trim().is_empty()) {
        if checkpoint_inputs.iter().any(|value| value.trim().is_empty()) {
            return Err("checkpoint position requires x, y, and z".into());
        }
        let position = [
            parse_f32("checkpoint x", checkpoint.x_text)?,
            parse_f32("checkpoint y", checkpoint.y_text)?,
            parse_f32("checkpoint z", checkpoint.z_text)?,
        ];
        edited
            .set_checkpoint_plane_position(
                checkpoint.node_index,
                checkpoint.checkpoint_index,
                if checkpoint.plane_start {
                    gx_formats::coli::CheckpointPlaneKind::Start
                } else {
                    gx_formats::coli::CheckpointPlaneKind::End
                },
                position,
            )
            .map_err(|e| e.to_string())?;
    }
    edited
        .coli
        .validation_report()
        .map_err(|e| e.to_string())?;
    Ok(edited)
}

pub(super) fn patch_button_state(edit_valid: bool) -> &'static str {
    if edit_valid {
        "Patch ISO ready"
    } else {
        "Patch ISO requires valid edits"
    }
}

pub(super) fn editor_state_label(
    has_project: bool,
    edited_matches_loaded: bool,
    edited_valid: bool,
    last_validation_succeeded: bool,
) -> &'static str {
    if !has_project {
        "No project loaded"
    } else if !edited_valid {
        "Invalid edits — validation required"
    } else if !edited_matches_loaded {
        "Dirty — validation required"
    } else if last_validation_succeeded {
        "Validated — no unsaved edits"
    } else {
        "Loaded — not validated"
    }
}

pub(super) fn checkpoint_info_text(project: &ProjectFolder, node_index: usize) -> Result<String, String> {
    let nodes = project
        .coli
        .track_nodes()
        .map_err(|error| error.to_string())?;
    let node = nodes
        .get(node_index)
        .ok_or_else(|| format!("track node {node_index} out of bounds"))?;
    let count = usize::try_from(node.checkpoint_count())
        .map_err(|_| format!("checkpoint count does not fit usize for node {node_index}"))?;
    let mut lines = vec![format!("checkpoint_count={count}")];
    for checkpoint_index in 0..count {
        let flags = project
            .coli
            .track_node_0x04_checkpoint_connection_flags(node_index, checkpoint_index)
            .map_err(|error| error.to_string())?
            .ok_or_else(|| format!("checkpoint {checkpoint_index} has a null target"))?;
        let distance = project
            .coli
            .track_node_0x04_checkpoint_distance_range(node_index, checkpoint_index)
            .map_err(|error| error.to_string())?
            .ok_or_else(|| {
                format!("checkpoint {checkpoint_index} has a truncated distance range")
            })?;
        lines.push(format!(
            "checkpoint[{checkpoint_index}] start_distance={} end_distance={} connect_to_track_in={} connect_to_track_out={}",
            distance.start_distance,
            distance.end_distance,
            flags.connect_to_track_in,
            flags.connect_to_track_out
        ));
    }
    Ok(lines.join("\n"))
}

pub(super) fn node_info_text(project: &ProjectFolder, index: usize) -> Result<String, String> {
    let nodes = project
        .coli
        .track_nodes()
        .map_err(|error| error.to_string())?;
    let node = nodes
        .get(index)
        .ok_or_else(|| format!("track node {index} out of bounds"))?;
    let target_0x04 = project
        .coli
        .track_node_0x04_target_record_range(index)
        .map_err(|error| error.to_string())?;
    let target_0x08 = project
        .coli
        .track_node_0x08_target_range(index)
        .map_err(|error| error.to_string())?;
    let is_track = project
        .coli
        .track_node_0x08_is_track(index)
        .map_err(|error| error.to_string())?;
    let control_mask = project
        .coli
        .track_node_0x08_control_mask(index)
        .map_err(|error| error.to_string())?;
    let connection = if node.checkpoint_count() == 0 {
        None
    } else {
        project
            .coli
            .track_node_0x04_checkpoint_connection_flags(index, 0)
            .map_err(|error| error.to_string())?
    };
    Ok(format!(
        "node_index={}\ncheckpoint_count={}\nraw_0x04={:#x}\nraw_0x08={:#x}\ntarget_0x04={:?}\ntarget_0x08={:?}\nis_track={:?}\ncontrol_mask={:?}\ncheckpoint0_connection={:?}",
        index,
        node.checkpoint_count(),
        node.raw_file_relative_reference_0x04(),
        node.raw_file_relative_reference_0x08(),
        target_0x04,
        target_0x08,
        is_track,
        control_mask,
        connection,
    ))
}

impl Editor {
    pub(super) fn new_document(&mut self) {
        self.project = None;
        self.undo_stack.clear();
        self.redo_stack.clear();
        self.node_info.clear();
        self.checkpoint_info.clear();
        self.project_overview.clear();
        self.layout_files.clear();
        self.layout_status.clear();
        self.status = "New workspace; open or import a project to begin".into();
        self.record_history("New workspace");
    }

    pub(super) fn load(&mut self) {
        let path = PathBuf::from(self.project_path.trim());
        match ProjectFolder::load(&path) {
            Ok(project) => {
                self.project = Some(project);
                self.undo_stack.clear();
                self.redo_stack.clear();
                if let Some(count) = self
                    .project
                    .as_ref()
                    .and_then(|project| surface_area_count(project).ok())
                {
                    self.area_index = self.area_index.min(count.saturating_sub(1));
                }
                self.last_validation_succeeded = false;
                self.node_info.clear();
                self.checkpoint_info.clear();
                self.refresh_overview();
                self.status = format!("Loaded {}", path.display());
                self.record_history(format!("Opened project: {}", path.display()));
                self.refresh_area();
                self.refresh_checkpoint_position();
            }
            Err(error) => self.status = format!("Load failed: {error}"),
        }
    }

    /// Reload the project from its on-disk folder, discarding all unsaved edits.
    pub(super) fn reload(&mut self) {
        if self.project_path.trim().is_empty() {
            self.status = "Set a project folder first".into();
            return;
        }
        self.load();
        if self.project.is_some() {
            self.status = "Reloaded from disk; unsaved edits discarded".into();
        }
    }

    /// Reset the editor controls to the currently loaded project's values.
    pub(super) fn reset_edits(&mut self) {
        if self.project.is_none() {
            self.status = "Load a project first".into();
            return;
        }
        self.refresh_area();
        self.last_validation_succeeded = false;
        self.status = "Reset fields to loaded project values; nothing was saved".into();
    }

    pub(super) fn refresh_area(&mut self) {
        let Some(project) = &self.project else { return };
        if let Ok(length) = project.coli.track_length_value() {
            self.track_length = length.to_string();
        }
        let count = match surface_area_count(project) {
            Ok(count) => count,
            Err(error) => {
                self.status = error;
                return;
            }
        };
        if count == 0 {
            self.start.clear();
            self.end.clear();
            self.lateral_start.clear();
            self.lateral_end.clear();
            self.status = "No surface areas available; authoring fields are disabled".into();
            return;
        }
        self.area_index = self.area_index.min(count - 1);
        match project.coli.surface_attribute_area(self.area_index) {
            Ok(Some(area)) => {
                self.start = area.start_distance().to_string();
                self.end = area.end_distance().to_string();
                self.lateral_start = area.lateral_start().to_string();
                self.lateral_end = area.lateral_end().to_string();
            }
            Ok(None) => self.status = format!("No surface area at index {}", self.area_index),
            Err(error) => self.status = format!("Read failed: {error}"),
        }
    }

    pub(super) fn refresh_overview(&mut self) {
        let Some(project) = &self.project else {
            self.project_overview.clear();
            return;
        };
        self.project_overview = match project_overview_text(project) {
            Ok(overview) => overview,
            Err(error) => error,
        };
    }

    pub(super) fn verify_runtime(&mut self) {
        let Some(loaded) = &self.project else {
            self.status = verify_runtime_guard_state(false, true, true, true).into();
            return;
        };
        let iso_path = self.iso_path.trim();
        if iso_path.is_empty() {
            self.status = verify_runtime_guard_state(true, false, true, true).into();
            return;
        }
        let project_path = self.project_path.trim();
        if project_path.is_empty() {
            self.status = verify_runtime_guard_state(true, true, false, true).into();
            return;
        }
        let edited = match self.edited_project() {
            Ok(project) => project,
            Err(error) => {
                self.status =
                    format!("Verify runtime blocked: current project validation failed: {error}");
                return;
            }
        };
        if edited.coli.bytes() != loaded.coli.bytes() {
            self.status = "Verify runtime blocked: current edits differ from loaded project".into();
            return;
        }
        if let Err(error) = edited.coli.validation_report() {
            self.status =
                format!("Verify runtime blocked: current project validation failed: {error}");
            return;
        }
        let args = verify_runtime_args(
            &loaded.target_slot.get().to_string(),
            iso_path,
            project_path,
            self.mem1_dump_path.trim(),
        );
        let cli = match gx_cli_path() {
            Ok(path) => path,
            Err(error) => {
                self.status = format!("Verify runtime failed: {error}");
                return;
            }
        };
        match Command::new(cli).args(args).output() {
            Ok(output) => {
                let tail = output_tail(&output.stdout, &output.stderr);
                self.status = verify_runtime_process_status(output.status.success(), &tail);
            }
            Err(error) => {
                self.status = format!("Verify runtime failed: process could not start: {error}")
            }
        }
    }

    pub(super) fn patch_iso(&mut self) {
        let Some(loaded) = &self.project else {
            self.status = "ISO patch blocked: load a project first".into();
            return;
        };
        let source_slot = loaded.target_slot;
        let source = PathBuf::from(self.iso_path.trim());
        let output = PathBuf::from(self.output_iso.trim());
        if self.iso_path.trim().is_empty() || self.output_iso.trim().is_empty() {
            self.status = format!(
                "ISO patch blocked: source project slot {}, destination slot {}: set both source and output ISO paths",
                source_slot.get(),
                patch_destination_label(&self.patch_target_slot, source_slot)
            );
            return;
        }
        if let Err(error) = ensure_new_output(&output) {
            self.status = format!(
                "ISO patch blocked: source project slot {}, destination slot {}: {error}",
                source_slot.get(),
                patch_destination_label(&self.patch_target_slot, source_slot)
            );
            return;
        }
        let edited = match self.edited_project() {
            Ok(project) => project,
            Err(error) => {
                self.status = format!(
                    "ISO patch blocked: source project slot {}, destination slot {}: {error}",
                    source_slot.get(),
                    patch_destination_label(&self.patch_target_slot, source_slot)
                );
                return;
            }
        };
        let destination_slot =
            match parse_patch_destination_slot(&self.patch_target_slot, source_slot) {
                Ok(slot) => slot,
                Err(error) => {
                    self.status = format!(
                        "ISO patch blocked: source project slot {}, destination slot {}: {error}",
                        source_slot.get(),
                        self.patch_target_slot.trim()
                    );
                    return;
                }
            };
        match edited.patch_iso_into_slot(&source, &output, destination_slot) {
            Ok(()) => {
                self.status = format!(
                    "Patched ISO written atomically: {} (source project slot {}, destination slot {})",
                    output.display(),
                    source_slot.get(),
                    destination_slot.get()
                )
            }
            Err(error) => {
                self.status = patch_status_failure(
                    source_slot.get(),
                    destination_slot.get(),
                    &error.to_string(),
                )
            }
        }
    }

    pub(super) fn import_iso(&mut self) {
        let iso_path = self.iso_path.trim();
        let destination_path = self.project_path.trim();
        let slot = parse_import_slot(&self.target_slot);
        if let Err(error) = import_guard(iso_path, destination_path, slot.clone()) {
            self.status = error;
            return;
        }
        let slot = slot.expect("import slot validated by import_guard");
        let destination = PathBuf::from(destination_path);
        match ProjectFolder::import_iso(iso_path, &destination, slot)
            .and_then(|()| ProjectFolder::load(&destination))
        {
            Ok(project) => {
                self.project = Some(project);
                self.node_info.clear();
                self.checkpoint_info.clear();
                self.last_validation_succeeded = false;
                self.refresh_area();
                self.refresh_checkpoint_position();
                self.status = format!("Imported ISO slot {} into {}", slot, destination.display());
            }
            Err(error) => {
                self.status = format!("ISO import failed; current project preserved: {error}");
            }
        }
    }

    pub(super) fn inspect_iso(&mut self) {
        let path = PathBuf::from(self.iso_path.trim());
        match Disc::open(&path).and_then(|disc| {
            let layout = DiscLayout::from_disc(&disc)?;
            let files = layout
                .files
                .iter()
                .filter_map(|(index, range)| {
                    disc.files()
                        .get(*index)
                        .map(|entry| format!("{} {:#x}..{:#x}", entry.path, range.start, range.end))
                })
                .collect::<Vec<_>>();
            Ok((layout, files))
        }) {
            Ok((layout, files)) => {
                let systems = layout
                    .system
                    .iter()
                    .map(|region| {
                        format!(
                            "{:?} {:#x}..{:#x}",
                            region.kind, region.range.start, region.range.end
                        )
                    })
                    .collect::<Vec<_>>()
                    .join(", ");
                self.layout_status = format!(
                    "{} bytes; {} FST file ranges; system: {}",
                    layout.image_len,
                    layout.files.len(),
                    systems
                );
                self.layout_files = files;
            }
            Err(error) => self.layout_status = format!("ISO inspection failed: {error}"),
        }
    }

    pub(super) fn state_label(&self) -> &'static str {
        let Some(project) = &self.project else {
            return editor_state_label(false, true, true, false);
        };
        match self.edited_project() {
            Ok(edited) => editor_state_label(
                true,
                edited.coli.bytes() == project.coli.bytes(),
                true,
                self.last_validation_succeeded,
            ),
            Err(_) => editor_state_label(true, false, false, self.last_validation_succeeded),
        }
    }

    pub(super) fn refresh_checkpoint_position(&mut self) {
        let Some(project) = &self.project else { return };
        let plane = if self.checkpoint_plane_start {
            gx_formats::coli::CheckpointPlaneKind::Start
        } else {
            gx_formats::coli::CheckpointPlaneKind::End
        };
        match project
            .coli
            .checkpoint_planes(self.node_index, self.checkpoint_index)
        {
            Ok(Some((start, end))) => {
                let selected = if plane == gx_formats::coli::CheckpointPlaneKind::Start {
                    start
                } else {
                    end
                };
                self.checkpoint_x = selected.position[0].to_string();
                self.checkpoint_y = selected.position[1].to_string();
                self.checkpoint_z = selected.position[2].to_string();
            }
            Ok(None) => {
                self.checkpoint_x.clear();
                self.checkpoint_y.clear();
                self.checkpoint_z.clear();
            }
            Err(error) => self.status = format!("Checkpoint position read failed: {error}"),
        }
    }

    pub(super) fn inspect_node(&mut self) {
        let Some(project) = &self.project else {
            self.node_info = "Load a project first".into();
            return;
        };
        match node_info_text(project, self.node_index) {
            Ok(info) => match checkpoint_info_text(project, self.node_index) {
                Ok(checkpoints) => {
                    self.node_info = info;
                    self.checkpoint_info = checkpoints;
                }
                Err(error) => {
                    self.checkpoint_info = format!("Checkpoint inspection failed: {error}")
                }
            },
            Err(error) => self.node_info = format!("Node inspection failed: {error}"),
        }
    }

    pub(super) fn edited_project(&self) -> Result<ProjectFolder, String> {
        let Some(project) = &self.project else {
            return Err("Load a project first".into());
        };
        prepare_patch_project(
            project,
            self.area_index,
            &self.track_length,
            &self.start,
            &self.end,
            &self.lateral_start,
            &self.lateral_end,
            CheckpointPositionInput {
                node_index: self.node_index,
                checkpoint_index: self.checkpoint_index,
                plane_start: self.checkpoint_plane_start,
                x_text: &self.checkpoint_x,
                y_text: &self.checkpoint_y,
                z_text: &self.checkpoint_z,
            },
        )
    }

    pub(super) fn validate(&mut self) {
        let edited = match self.edited_project() {
            Ok(project) => project,
            Err(error) => {
                self.status = format!("Validation rejected: {error}");
                return;
            }
        };
        match edited.coli.validation_report() {
            Ok(report) => {
                self.status = format!(
                    "Validation passed: {} bytes, {} known ranges; opaque fields preserved",
                    report.file_len,
                    report.known_ranges.len()
                );
                self.last_validation_succeeded = true;
            }
            Err(error) => {
                self.last_validation_succeeded = false;
                self.status = format!("Validation failed: {error}");
            }
        }
    }

    pub(super) fn undo(&mut self) {
        let Some(previous) = self.undo_stack.pop() else {
            self.status = "Nothing to undo".into();
            return;
        };
        if let Some(current) = self.project.replace(previous) {
            self.redo_stack.push(current);
        }
        self.refresh_area();
        self.refresh_checkpoint_position();
        self.refresh_overview();
        self.last_validation_succeeded = false;
        self.status = "Undid last saved snapshot in memory; save to persist".into();
        self.record_history("Undo snapshot");
    }

    pub(super) fn redo(&mut self) {
        let Some(next) = self.redo_stack.pop() else {
            self.status = "Nothing to redo".into();
            return;
        };
        if let Some(current) = self.project.replace(next) {
            self.undo_stack.push(current);
        }
        self.refresh_area();
        self.refresh_checkpoint_position();
        self.refresh_overview();
        self.last_validation_succeeded = false;
        self.status = "Redid saved snapshot in memory; save to persist".into();
        self.record_history("Redo snapshot");
    }

    /// Apply retail track edits (`gx_track::edit`) to the open project:
    /// checked and recompiled in a copy, validated, saved atomically like
    /// [`Editor::save`], and undoable as a snapshot.
    pub(super) fn apply_track_ops(&mut self, request: retail_tree::Request) {
        let Some(project) = &self.project else {
            self.status = "Track edit blocked: load a project first".into();
            return;
        };
        let mut edited = project.clone();
        let (report, scenery) = match edited.edit_track_graph(&request.ops, gx_track::edit::EditOptions { allow_stale: request.allow_stale }) {
            Ok(report) => (report.edit, report.scenery),
            Err(error) => {
                self.status = format!("Track edit rejected: {error}");
                return;
            }
        };
        if let Err(error) = edited.coli.validation_report() {
            self.status = format!("Track edit blocked: validation failed: {error}");
            return;
        }
        if let Err(error) = edited.replace_existing(PathBuf::from(self.project_path.trim())) {
            self.status = format!("Track edit not saved: {error}");
            return;
        }
        if let Some(previous) = self.project.replace(edited) {
            self.undo_stack.push(previous);
            self.redo_stack.clear();
        }
        self.refresh_checkpoint_position();
        self.refresh_overview();
        self.last_validation_succeeded = true;
        self.status = format!(
            "Track edit saved: {} records recompiled, {} shifted, {} left stale; length {} -> {}; scenery followed: {} models, {} objects, {} collision polygons",
            report.records_recompiled,
            report.records_shifted,
            report.records_stale,
            report.track_length_before,
            report.track_length_after,
            scenery.models.len(),
            scenery.objects.len(),
            scenery.polygons
        );
        self.record_history("Retail track edit");
    }

    pub(super) fn save(&mut self) {
        let edited = match self.edited_project() {
            Ok(project) => project,
            Err(error) => {
                self.status = format!("Edit rejected: {error}");
                return;
            }
        };
        if let Err(error) = edited.coli.validation_report() {
            self.status = format!("Save blocked: validation failed: {error}");
            return;
        }
        match edited.replace_existing(PathBuf::from(self.project_path.trim())) {
            Ok(()) => {
                if let Some(previous) = self.project.replace(edited) {
                    self.undo_stack.push(previous);
                    self.redo_stack.clear();
                }
                self.last_validation_succeeded = true;
                self.status = "Validated and saved atomically; opaque assets preserved".into();
                self.record_history("Saved validated snapshot");
            }
            Err(error) => self.status = format!("Save failed: {error}"),
        }
    }

    /// The window under the menu, with a retail project open.
    pub(super) fn project_view(&mut self, context: &egui::Context) {
        let mut track_request: Option<retail_tree::Request> = None;
        if let Some(project) = self.project.clone() {
            egui::SidePanel::left("outliner")
                .resizable(true)
                .default_width(210.0)
                .show(context, |ui| {
                    ui.heading("Outliner");
                    ui.separator();
                    ui.collapsing("Course", |ui| {
                        ui.label(format!("Slot {}", project.target_slot.get()));
                        ui.label("COLI_COURSE — loaded");
                    });
                    ui.collapsing("Track nodes", |ui| {
                        let count = project.coli.header().track_nodes.count as usize;
                        for index in 0..count {
                            let selected = self.node_index == index;
                            let label = project
                                .coli
                                .track_node(index)
                                .map(|node| {
                                    format!(
                                        "Node {index}  ·  {} checkpoints",
                                        node.map_or(0, |node| node.checkpoint_count())
                                    )
                                })
                                .unwrap_or_else(|_| format!("Node {index}"));
                            if ui.selectable_label(selected, label).clicked() {
                                self.node_index = index;
                                self.selected_checkpoint = None;
                                self.refresh_checkpoint_position();
                            }
                        }
                    });
                    ui.collapsing("Retail track tree (edit)", |ui| {
                        if let Some(asked) = self.retail_tree.ui(ui, project.coli.bytes()) {
                            track_request = Some(asked);
                        }
                    });
                    ui.collapsing("Opaque assets 🔒", |ui| {
                        ui.colored_label(egui::Color32::GRAY, "Stage models — locked");
                        ui.colored_label(egui::Color32::GRAY, "Textures/materials — locked");
                        ui.colored_label(egui::Color32::GRAY, "Unknown payloads — preserved");
                    });
                });
            if let Some(request) = track_request.take() {
                self.apply_track_ops(request);
            }
            egui::SidePanel::right("inspector")
                .resizable(true)
                .default_width(260.0)
                .show(context, |ui| {
                    ui.heading("Inspector");
                    ui.separator();
                    ui.label(format!("Node {}", self.node_index));
                    ui.label(format!("Checkpoint {}", self.checkpoint_index));
                    if let Ok(Some((start, end))) = project
                        .coli
                        .checkpoint_planes(self.node_index, self.checkpoint_index)
                    {
                        let plane = if self.checkpoint_plane_start { start } else { end };
                        ui.label(if self.checkpoint_plane_start { "Start plane" } else { "End plane" });
                        ui.monospace(format!("position  [{:.3}, {:.3}, {:.3}]", plane.position[0], plane.position[1], plane.position[2]));
                        ui.monospace(format!("normal    [{:.3}, {:.3}, {:.3}]", plane.normal[0], plane.normal[1], plane.normal[2]));
                        ui.monospace(format!("d         {:.3}", plane.d));
                        let active = project
                            .coli
                            .track_node_0x04_checkpoint_active(self.node_index, self.checkpoint_index)
                            .ok()
                            .flatten()
                            .unwrap_or(false);
                        ui.label(format!("active/valid  {}", if active { "yes" } else { "no" }));
                        ui.separator();
                        ui.label("Position is editable");
                    } else {
                        ui.label("Select a checkpoint in the viewport");
                    }
                    ui.separator();
                    ui.collapsing("Locked / opaque", |ui| {
                        ui.colored_label(egui::Color32::GRAY, "Road surface — unavailable");
                        ui.colored_label(egui::Color32::GRAY, "Collision geometry — unavailable");
                        ui.colored_label(egui::Color32::GRAY, "Checkpoint width — unavailable");
                    });
                });
        }
        egui::CentralPanel::default().show(context, |ui| {
            ui.heading("GX Forge — safe track editor");
            ui.colored_label(
                egui::Color32::LIGHT_BLUE,
                format!("State: {}", self.state_label()),
            );
            ui.label("Only evidence-backed COLI fields are editable.");
            ui.horizontal(|ui| {
                ui.label("Project folder:");
                ui.text_edit_singleline(&mut self.project_path);
                if ui.button("Load").clicked() {
                    self.load();
                }
                if ui.button("Reload").clicked() {
                    self.reload();
                }
            });
            ui.horizontal(|ui| {
                ui.label("ISO (read-only):");
                ui.text_edit_singleline(&mut self.iso_path);
                if ui.button("Inspect layout").clicked() {
                    self.inspect_iso();
                }
                ui.label("Target slot:");
                ui.text_edit_singleline(&mut self.target_slot);
                if ui.button("Import from ISO").clicked() {
                    self.import_iso();
                }
            });
            ui.horizontal(|ui| {
                ui.label("MEM1 dump (optional):");
                ui.text_edit_singleline(&mut self.mem1_dump_path);
                if ui.button("Verify runtime").clicked() {
                    self.verify_runtime();
                }
            });
            ui.horizontal(|ui| {
                ui.label("ISO output:");
                ui.text_edit_singleline(&mut self.output_iso);
                ui.label("Patch target slot (optional):");
                ui.text_edit_singleline(&mut self.patch_target_slot);
                let edit_valid = self
                    .project
                    .as_ref()
                    .is_some_and(|_| self.edited_project().is_ok());
                if ui
                    .add_enabled(edit_valid, egui::Button::new("Patch ISO"))
                    .clicked()
                {
                    self.patch_iso();
                }
                if !edit_valid {
                    ui.colored_label(egui::Color32::YELLOW, patch_button_state(false));
                }
            });
            if !self.layout_status.is_empty() {
                ui.label(&self.layout_status);
                egui::ScrollArea::vertical()
                    .max_height(180.0)
                    .show(ui, |ui| {
                        for file in &self.layout_files {
                            ui.monospace(file);
                        }
                    });
            }
            ui.separator();
            if self.project.is_some() {
                let refresh_overview = ui.button("Refresh overview").clicked();
                if refresh_overview {
                    self.refresh_overview();
                }
            }
            if let Some(project) = self.project.clone() {
                let area_count = surface_area_count(&project);
                let selector_message = surface_area_selector_message(&project, self.area_index);
                let has_surface_areas = area_count.as_ref().is_ok_and(|count| *count > 0);
                let area_max = area_count.as_ref().map_or(0, |count| count.saturating_sub(1));
                ui.group(|ui| {
                    ui.heading("Project overview (read-only)");
                    egui::ScrollArea::vertical()
                        .max_height(140.0)
                        .show(ui, |ui| ui.monospace(&self.project_overview));
                });
                ui.group(|ui| {
                    ui.heading("Project assets (read-only)");
                    ui.label(
                        "Assets are preserved opaque and included in atomic save/patch workflows.",
                    );
                    egui::ScrollArea::vertical()
                        .max_height(160.0)
                        .show(ui, |ui| {
                            for row in asset_display_rows(&project) {
                                ui.monospace(row.to_string());
                            }
                        });
                });
                ui.group(|ui| {
                    ui.heading("Track map (read-only)");
                    ui.label(
                        "Top-down XZ view of the proven checkpoint planes. Each segment is one \
                         checkpoint record; records are not joined, and width, height and \
                         collision remain opaque.",
                    );
                    match track_map_segments(&project) {
                        Ok(points) => {
                            let size = ui.available_width().clamp(240.0, 420.0);
                            let (response, painter) = ui.allocate_painter(
                                egui::vec2(size, size),
                                egui::Sense::click_and_drag(),
                            );
                            let rect = response.rect;
                            let mut map_zoom = self.map_zoom;
                            let mut map_pan = self.map_pan;
                            if response.drag_started() {
                                self.map_drag_start = map_pan;
                            }
                            if response.dragged() {
                                map_pan = self.map_drag_start + response.drag_delta() / rect.size();
                            }
                            if response.double_clicked() {
                                map_zoom = 1.0;
                                map_pan = egui::Vec2::ZERO;
                            }
                            if response.hovered() {
                                if let Some(position) = response.hover_pos() {
                                    let anchor = (
                                        (position.x - rect.left()) / rect.width(),
                                        (position.y - rect.top()) / rect.height(),
                                    );
                                    let scroll = ui.input(|input| input.smooth_scroll_delta.y);
                                    if scroll != 0.0 {
                                        let factor = (scroll / 240.0).exp();
                                        (map_pan, map_zoom) =
                                            zoom_at_point(map_pan, map_zoom, anchor, factor);
                                    }
                                }
                                if ui.input(|input| input.key_pressed(egui::Key::R)) {
                                    map_zoom = 1.0;
                                    map_pan = egui::Vec2::ZERO;
                                } else if ui.input(|input| input.key_pressed(egui::Key::F))
                                    && let Some(index) = self.selected_checkpoint
                                    && let Some(pair) = points.as_chunks::<2>().0.get(index)
                                {
                                    map_pan = frame_pair(map_zoom, *pair);
                                }
                            }
                            if ui.button("Fit checkpoint map").clicked() {
                                map_zoom = 1.0;
                                map_pan = egui::Vec2::ZERO;
                            }
                            if ui.button("Frame selected").clicked()
                                && let Some(index) = self.selected_checkpoint
                                && let Some(pair) = points.as_chunks::<2>().0.get(index)
                            {
                                map_pan = frame_pair(map_zoom, *pair);
                            }
                            let to_screen = |(x, z): (f32, f32)| {
                                egui::pos2(
                                    egui::lerp(rect.left()..=rect.right(), x * map_zoom + map_pan.x),
                                    egui::lerp(rect.top()..=rect.bottom(), z * map_zoom + map_pan.y),
                                )
                            };
                            let to_map = |point: egui::Pos2| {
                                (
                                    ((point.x - rect.left()) / rect.width() - map_pan.x)
                                        / map_zoom,
                                    ((point.y - rect.top()) / rect.height() - map_pan.y)
                                        / map_zoom,
                                )
                            };
                            self.hovered_checkpoint = response
                                .hover_pos()
                                .and_then(|point| nearest_checkpoint(&points, to_map(point), 0.035 / self.map_zoom));
                            if response.clicked() {
                                self.selected_checkpoint = self.hovered_checkpoint;
                                if let Some(index) = self.selected_checkpoint {
                                    self.checkpoint_index = index;
                                }
                            }
                            for (index, pair) in points.as_chunks::<2>().0.iter().enumerate() {
                                let selected = self.selected_checkpoint == Some(index);
                                let hovered = self.hovered_checkpoint == Some(index);
                                let color = if selected {
                                    egui::Color32::GOLD
                                } else if hovered {
                                    egui::Color32::LIGHT_GREEN
                                } else {
                                    egui::Color32::from_rgb(90, 170, 230)
                                };
                                let stroke = egui::Stroke::new(if selected { 3.0_f32 } else { 1.5_f32 }, color);
                                painter.line_segment([to_screen(pair[0]), to_screen(pair[1])], stroke);
                                painter.text(
                                    to_screen(pair[0]) + egui::vec2(4.0, -4.0),
                                    egui::Align2::LEFT_BOTTOM,
                                    index.to_string(),
                                    egui::FontId::proportional(if selected { 14.0 } else { 11.0 }),
                                    color,
                                );
                            }
                            ui.small(format!("{} checkpoint records · drag to pan · double-click to fit · click to select", points.len() / 2));
                        }
                        Err(error) => {
                            ui.colored_label(egui::Color32::YELLOW, error);
                        }
                    }
                });
                ui.group(|ui| {
                    ui.heading("Course distance preview (read-only)");
                    ui.label(
                        "Scalar preview of proven AI surface-area distances; this is not geometry.",
                    );
                    match course_distance_preview_ranges(&project) {
                        Ok(ranges) => {
                            let width = ui.available_width().max(240.0);
                            let (response, painter) =
                                ui.allocate_painter(egui::vec2(width, 64.0), egui::Sense::hover());
                            let rect = response.rect;
                            let y = rect.center().y;
                            painter.line_segment(
                                [egui::pos2(rect.left(), y), egui::pos2(rect.right(), y)],
                                egui::Stroke::new(2.0_f32, egui::Color32::GRAY),
                            );
                            for (index, (start, end)) in ranges.iter().enumerate() {
                                let x0 = egui::lerp(rect.left()..=rect.right(), *start);
                                let x1 = egui::lerp(rect.left()..=rect.right(), *end);
                                painter.line_segment(
                                    [egui::pos2(x0, y), egui::pos2(x1.max(x0 + 1.0), y)],
                                    egui::Stroke::new(8.0_f32, egui::Color32::from_rgb(90, 170, 230)),
                                );
                                painter.text(
                                    egui::pos2(x0, rect.top()),
                                    egui::Align2::LEFT_TOP,
                                    format!("{index}"),
                                    egui::FontId::default(),
                                    egui::Color32::WHITE,
                                );
                            }
                            ui.small(format!("{} proven intervals", ranges.len()));
                        }
                        Err(error) => {
                            ui.colored_label(egui::Color32::YELLOW, error);
                        }
                    }
                });
                ui.group(|ui| {
                    ui.heading("Proven checkpoint planes — 3D preview");
                    ui.small("Presentation only: no inferred road or collision mesh is rendered.");
                    ui.horizontal_wrapped(|ui| {
                        ui.check(&mut self.show_3d_planes, "Planes");
                        ui.check(&mut self.show_3d_normals, "Normals");
                        ui.check(&mut self.show_3d_labels, "Labels");
                    });
                    ui.horizontal(|ui| {
                        if ui.button("Reset 3D view").clicked() {
                            self.preview_yaw = 0.7;
                            self.preview_pitch = 0.35;
                            self.preview_zoom = 1.0;
                        }
                        ui.small("Drag to orbit · wheel to zoom");
                    });
                    let (response, painter) = ui.allocate_painter(
                        egui::vec2(ui.available_width(), 240.0),
                        egui::Sense::click_and_drag(),
                    );
                    if response.dragged() {
                        let delta = response.drag_delta();
                        self.preview_yaw += delta.x * 0.01;
                        self.preview_pitch = (self.preview_pitch + delta.y * 0.01).clamp(-1.3, 1.3);
                    }
                    if response.hovered() {
                        let scroll = ui.input(|input| input.smooth_scroll_delta.y);
                        if scroll != 0.0 {
                            self.preview_zoom = (self.preview_zoom * (scroll * 0.002).exp()).clamp(0.25, 8.0);
                        }
                    }
                    let yaw = self.preview_yaw;
                    let pitch = self.preview_pitch;
                    let preview_zoom = self.preview_zoom;
                    let project_view = |point| orbit_point(point, yaw, pitch);
                    match proven_checkpoint_3d(&project) {
                        Ok(segments) if !segments.is_empty() => {
                            let projected: Vec<_> = segments
                                .iter()
                                .flat_map(|segment| {
                                    [
                                        project_view(segment.start),
                                        project_view(segment.end),
                                        project_view([
                                            segment.start[0] + segment.start_normal[0] * 0.75,
                                            segment.start[1] + segment.start_normal[1] * 0.75,
                                            segment.start[2] + segment.start_normal[2] * 0.75,
                                        ]),
                                        project_view([
                                            segment.end[0] + segment.end_normal[0] * 0.75,
                                            segment.end[1] + segment.end_normal[1] * 0.75,
                                            segment.end[2] + segment.end_normal[2] * 0.75,
                                        ]),
                                    ]
                                })
                                .collect();
                            let min_x = projected.iter().map(|point| point.0).fold(f32::INFINITY, f32::min);
                            let max_x = projected.iter().map(|point| point.0).fold(f32::NEG_INFINITY, f32::max);
                            let min_y = projected.iter().map(|point| point.1).fold(f32::INFINITY, f32::min);
                            let max_y = projected.iter().map(|point| point.1).fold(f32::NEG_INFINITY, f32::max);
                            let span_x = (max_x - min_x).max(1.0);
                            let span_y = (max_y - min_y).max(1.0);
                            let scale = (response.rect.width() / span_x)
                                .min(response.rect.height() / span_y)
                                * 0.8
                                * preview_zoom;
                            let center = ((min_x + max_x) * 0.5, (min_y + max_y) * 0.5);
                            let to_screen = |point: (f32, f32)| {
                                egui::pos2(
                                    response.rect.center().x + (point.0 - center.0) * scale,
                                    response.rect.center().y - (point.1 - center.1) * scale,
                                )
                            };
                            for (index, segment) in segments.iter().enumerate() {
                                let start = to_screen(project_view(segment.start));
                                let end = to_screen(project_view(segment.end));
                                let start_tip = to_screen(project_view([
                                    segment.start[0] + segment.start_normal[0] * 0.75,
                                    segment.start[1] + segment.start_normal[1] * 0.75,
                                    segment.start[2] + segment.start_normal[2] * 0.75,
                                ]));
                                let end_tip = to_screen(project_view([
                                    segment.end[0] + segment.end_normal[0] * 0.75,
                                    segment.end[1] + segment.end_normal[1] * 0.75,
                                    segment.end[2] + segment.end_normal[2] * 0.75,
                                ]));
                                let selected = self.selected_checkpoint == Some(index);
                                let stroke = egui::Stroke::new(
                                    if selected { 3.0_f32 } else { 1.5_f32 },
                                    if selected { egui::Color32::GOLD } else { egui::Color32::LIGHT_BLUE },
                                );
                                if self.show_3d_planes {
                                    painter.line_segment([start, end], stroke);
                                }
                                if self.show_3d_normals {
                                    painter.line_segment([start, start_tip], egui::Stroke::new(1.0_f32, egui::Color32::GREEN));
                                    painter.line_segment([end, end_tip], egui::Stroke::new(1.0_f32, egui::Color32::RED));
                                }
                                if self.show_3d_labels {
                                    painter.text(
                                        start,
                                        egui::Align2::LEFT_TOP,
                                        index.to_string(),
                                        crate::theme::small(painter.ctx()),
                                        egui::Color32::WHITE,
                                    );
                                }
                            }
                        }
                        Ok(_) => {
                            ui.label("No proven checkpoint planes available.");
                        }
                        Err(error) => {
                            ui.colored_label(egui::Color32::YELLOW, error);
                        }
                    };
                });
                ui.separator();
                ui.horizontal(|ui| {
                    ui.label("Track node index:");
                    crate::fields::resettable(ui, &mut self.node_index, |v| egui::DragValue::new(v));
                    if ui.button("Inspect node").clicked() {
                        self.inspect_node();
                    }
                });
                if !self.node_info.is_empty() {
                    ui.label("Read-only node diagnostics:");
                    egui::ScrollArea::vertical()
                        .max_height(180.0)
                        .show(ui, |ui| ui.monospace(&self.node_info));
                    ui.label("Read-only checkpoint overview:");
                    egui::ScrollArea::vertical()
                        .max_height(120.0)
                        .show(ui, |ui| ui.monospace(&self.checkpoint_info));
                }
                ui.group(|ui| {
                    ui.heading("Checkpoint plane position (proven, in-place)");
                    ui.label("Only position is editable; normal, width, transforms, and units remain opaque.");
                    ui.horizontal(|ui| {
                        ui.label("Node:");
                        crate::fields::resettable(ui, &mut self.node_index, |v| egui::DragValue::new(v));
                        ui.label("Checkpoint:");
                        crate::fields::resettable(ui, &mut self.checkpoint_index, |v| egui::DragValue::new(v));
                        if ui.check(&mut self.checkpoint_plane_start, "Start plane").changed() {
                            self.refresh_checkpoint_position();
                        }
                        if ui.button("Read position").clicked() {
                            self.refresh_checkpoint_position();
                        }
                    });
                    for (label, value) in [
                        ("X", &mut self.checkpoint_x),
                        ("Y", &mut self.checkpoint_y),
                        ("Z", &mut self.checkpoint_z),
                    ] {
                        ui.horizontal(|ui| {
                            ui.label(label);
                            ui.text_edit_singleline(value);
                        });
                    }
                    ui.small("Saving recomputes COLI XZ bounds and preserves the original file length.");
                });
                ui.horizontal(|ui| {
                    ui.label("Track length:");
                    ui.text_edit_singleline(&mut self.track_length);
                });
                ui.horizontal(|ui| {
                    ui.label(selector_message);
                    if ui
                        .add_enabled(
                            has_surface_areas,
                            egui::DragValue::new(&mut self.area_index).range(0..=area_max),
                        )
                        .changed()
                    {
                        self.refresh_area();
                    }
                });
                for (label, value) in [
                    ("Start distance", &mut self.start),
                    ("End distance", &mut self.end),
                    ("Lateral start", &mut self.lateral_start),
                    ("Lateral end", &mut self.lateral_end),
                ] {
                    ui.horizontal(|ui| {
                        ui.label(label);
                        ui.text_edit_singleline(value);
                    });
                }
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(!self.undo_stack.is_empty(), egui::Button::new("Undo"))
                        .clicked()
                    {
                        self.undo();
                    }
                    if ui
                        .add_enabled(!self.redo_stack.is_empty(), egui::Button::new("Redo"))
                        .clicked()
                    {
                        self.redo();
                    }
                    ui.small(format!("{} undo · {} redo", self.undo_stack.len(), self.redo_stack.len()));
                });
                if ui.button("Save proven fields").clicked() {
                    self.save();
                }
                if ui.button("Validate").clicked() {
                    self.validate();
                }
                if ui.button("Reset edits").clicked() {
                    self.reset_edits();
                }
                ui.separator();
                ui.check(&mut self.show_opaque_overlay, "Show opaque-data notices");
                if self.show_opaque_overlay {
                    ui.colored_label(
                        egui::Color32::YELLOW,
                        "Opaque: track nodes, collider pointees, GMA/TPL, ISO topology",
                    );
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::{nearest_checkpoint, parse_f32, Editor};
    use gx_formats::coli::{ColiFile, HEADER_SIZE};
    use gx_project::ProjectFolder;
    use gx_track::{CourseSlot, OpaqueAsset};

    fn synthetic_project(surface_area_count: u32) -> ProjectFolder {
        let offset = HEADER_SIZE;
        let mut bytes = vec![0; offset + surface_area_count as usize * 20];
        bytes[0x10..0x14].copy_from_slice(&surface_area_count.to_be_bytes());
        let pointer = if surface_area_count == 0 { 0 } else { offset as u32 };
        bytes[0x14..0x18].copy_from_slice(&pointer.to_be_bytes());
        ProjectFolder::new(
            CourseSlot::new(7).unwrap(),
            ColiFile::parse(&bytes).unwrap(),
        )
    }

    #[test]
    fn surface_area_count_reads_checked_records_from_project() {
        assert_eq!(super::surface_area_count(&synthetic_project(3)), Ok(3));
    }

    #[test]
    fn surface_area_selector_handles_zero_count_without_lookup() {
        let project = synthetic_project(0);

        assert_eq!(super::surface_area_count(&project), Ok(0));
        assert_eq!(
            super::surface_area_selector_message(&project, 0),
            "Surface area index: 0 / 0 (no surface areas available)"
        );
    }

    #[test]
    fn surface_area_selector_message_includes_one_based_display_index_and_count() {
        let project = synthetic_project(3);

        assert_eq!(
            super::surface_area_selector_message(&project, 1),
            "Surface area index: 1 / 3"
        );
    }

    #[test]
    fn project_overview_formats_only_proven_summary_fields() {
        let mut bytes = vec![0; HEADER_SIZE + 12 + 256];
        bytes[0x08..0x0c].copy_from_slice(&1u32.to_be_bytes());
        bytes[0x0c..0x10].copy_from_slice(&(HEADER_SIZE as u32).to_be_bytes());
        bytes[0x90..0x94].copy_from_slice(&((HEADER_SIZE + 12) as u32).to_be_bytes());
        bytes[0xBC..0xC0].copy_from_slice(&((HEADER_SIZE + 12) as u32).to_be_bytes());
        let coli = ColiFile::parse(&bytes).unwrap();
        let mut project = ProjectFolder::new(gx_track::CourseSlot::new(7).unwrap(), coli);
        project.assets = vec![
            OpaqueAsset {
                name: "z.bin".into(),
                bytes: vec![1, 2, 3],
            },
            OpaqueAsset {
                name: "a.dat".into(),
                bytes: vec![4, 5],
            },
        ];

        let overview = super::project_overview_text(&project).unwrap();

        assert_eq!(
            overview,
            "target_slot=7\ncoli_bytes=500\nopaque_asset_count=2\nopaque_asset_bytes=5\nchecked_known_range_count=3"
        );
    }

    #[test]
    fn project_overview_reports_validation_errors_clearly() {
        let mut bytes = vec![0; HEADER_SIZE + 12 + 256];
        bytes[0x08..0x0c].copy_from_slice(&1u32.to_be_bytes());
        bytes[0x0c..0x10].copy_from_slice(&(HEADER_SIZE as u32).to_be_bytes());
        bytes[0x90..0x94].copy_from_slice(&((HEADER_SIZE + 12) as u32).to_be_bytes());
        bytes[0xBC..0xC0].copy_from_slice(&((HEADER_SIZE + 12) as u32).to_be_bytes());
        bytes[0x84..0x88].copy_from_slice(&1u32.to_be_bytes());
        let coli = ColiFile::parse(&bytes).unwrap();
        let project = ProjectFolder::new(gx_track::CourseSlot::new(7).unwrap(), coli);

        let error = super::project_overview_text(&project).unwrap_err();

        assert!(error.starts_with("Validation failed: "));
    }

    #[test]
    fn patch_button_state_explains_invalid_edits() {
        assert_eq!(super::patch_button_state(true), "Patch ISO ready");
        assert_eq!(
            super::patch_button_state(false),
            "Patch ISO requires valid edits"
        );
    }

    #[test]
    fn patch_destination_slot_blank_uses_loaded_project_slot() {
        let loaded = CourseSlot::new(36).unwrap();

        assert_eq!(super::parse_patch_destination_slot("", loaded), Ok(loaded));
        assert_eq!(
            super::parse_patch_destination_slot("  ", loaded),
            Ok(loaded)
        );
    }

    #[test]
    fn patch_destination_slot_rejects_unsupported_slot_with_clear_message() {
        let error =
            super::parse_patch_destination_slot("2", CourseSlot::new(1).unwrap()).unwrap_err();

        assert_eq!(
            error,
            "destination slot 2 is invalid: course slot 2 is not a proven GFZE01 retail slot"
        );
    }

    #[test]
    fn patch_status_includes_source_and_destination_slots_on_failure() {
        assert_eq!(
            super::patch_status_failure(36, 1, "source ISO missing"),
            "ISO patch rejected: source project slot 36, destination slot 1: source ISO missing"
        );
    }

    #[test]
    fn import_slot_parser_accepts_u8_boundaries_and_rejects_bad_values() {
        assert_eq!(super::parse_import_slot("1"), Ok(1));
        assert_eq!(super::parse_import_slot("255"), Ok(255));
        assert_eq!(
            super::parse_import_slot(""),
            Err("target slot must be an integer from 0 to 255".into())
        );
        assert_eq!(
            super::parse_import_slot("256"),
            Err("target slot must be an integer from 0 to 255".into())
        );
        assert_eq!(
            super::parse_import_slot("course"),
            Err("target slot must be an integer from 0 to 255".into())
        );
    }

    #[test]
    fn import_guard_messages_explain_missing_inputs_and_existing_destination() {
        assert_eq!(
            super::import_guard("", "/tmp/project", Ok(1)),
            Err("ISO import blocked: set an ISO path first".into())
        );
        assert_eq!(
            super::import_guard("/tmp/game.iso", "", Ok(1)),
            Err("ISO import blocked: set a destination project folder first".into())
        );
        assert_eq!(
            super::import_guard("/tmp/game.iso", "/tmp/project", Err("bad slot".into())),
            Err("ISO import blocked: bad slot".into())
        );
        let existing =
            std::env::temp_dir().join(format!("gx-editor-import-existing-{}", std::process::id()));
        std::fs::create_dir_all(&existing).unwrap();
        assert_eq!(
            super::import_guard("/tmp/game.iso", existing.to_str().unwrap(), Ok(1)),
            Err(format!(
                "ISO import blocked: destination already exists: {}",
                existing.display()
            ))
        );
        std::fs::remove_dir_all(existing).unwrap();
    }

    #[test]
    fn history_keeps_the_most_recent_twenty_four_actions() {
        let mut editor = Editor::new();
        for index in 0..40 {
            editor.record_history(format!("action {index}"));
        }
        assert_eq!(editor.history.len(), 24);
        assert_eq!(editor.history.first().map(String::as_str), Some("action 16"));
        assert_eq!(editor.history.last().map(String::as_str), Some("action 39"));
    }

    #[test]
    fn undo_and_redo_restore_exact_project_snapshots() {
        let original = synthetic_project(0);
        let changed = synthetic_project(1);
        let mut editor = Editor::new();
        editor.project = Some(changed);
        editor.undo_stack.push(original.clone());
        editor.undo();
        assert_eq!(editor.project.as_ref().unwrap().coli.bytes(), original.coli.bytes());
        assert!(editor.undo_stack.is_empty());
        assert_eq!(editor.redo_stack.len(), 1);
        editor.redo();
        assert_eq!(editor.project.as_ref().unwrap().coli.bytes(), synthetic_project(1).coli.bytes());
        assert!(editor.redo_stack.is_empty());
    }

    /// A saved project of retail course 1 (skipped without `GX_RETAIL_FILES`).
    fn retail_project(dir: &std::path::Path) -> Option<ProjectFolder> {
        let Some(files) = std::env::var_os("GX_RETAIL_FILES") else {
            assert_ne!(std::env::var("GX_REQUIRE_RETAIL").ok().as_deref(), Some("1"), "GX_RETAIL_FILES is required");
            return None;
        };
        let path = std::path::PathBuf::from(files).join("stage/COLI_COURSE01.lz");
        let bytes = gx_formats::lz::decompress(&std::fs::read(path).unwrap()).unwrap();
        let project = ProjectFolder::new(CourseSlot::new(1).unwrap(), ColiFile::parse(&bytes).unwrap());
        project.save(dir).unwrap();
        Some(project)
    }

    #[test]
    fn retail_track_edits_apply_save_and_undo_as_snapshots() {
        use gx_track::edit::EditOp;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("project");
        let Some(project) = retail_project(&path) else { return };
        let before = project.coli.bytes().to_vec();
        let mut editor = Editor::new();
        editor.project_path = path.to_string_lossy().into_owned();
        editor.project = Some(project);
        let ops = |json: &str| serde_json::from_str::<Vec<EditOp>>(json).unwrap();

        // A rejected edit changes nothing and says why.
        editor.apply_track_ops(crate::retail_tree::Request { ops: ops(r#"[{"op":"scale_root","root":0,"factor":0}]"#), allow_stale: false });
        assert!(editor.status.starts_with("Track edit rejected"), "{}", editor.status);
        assert_eq!(editor.project.as_ref().unwrap().coli.bytes(), &before[..]);
        assert!(editor.undo_stack.is_empty());

        // An accepted edit is saved to disk and undoable.
        editor.apply_track_ops(crate::retail_tree::Request { ops: ops(r#"[{"op":"translate_root","root":0,"delta":[30,0,-10]}]"#), allow_stale: false });
        assert!(editor.status.starts_with("Track edit saved"), "{}", editor.status);
        assert_eq!(editor.undo_stack.len(), 1);
        let edited = editor.project.as_ref().unwrap().coli.bytes().to_vec();
        assert_ne!(edited, before);
        assert_eq!(ProjectFolder::load(&path).unwrap().coli.bytes(), &edited[..], "saved atomically");
        editor.retail_tree.sync(&edited);
        assert!(editor.retail_tree.graph().is_some());
        editor.undo();
        assert_eq!(editor.project.as_ref().unwrap().coli.bytes(), &before[..]);
    }

    #[test]
    fn the_retail_tree_lists_every_retail_segment_of_course_one() {
        let dir = tempfile::tempdir().unwrap();
        let Some(project) = retail_project(&dir.path().join("project")) else { return };
        let graph = gx_formats::coli_layout::read_track_graph(project.coli.bytes()).unwrap();
        let rows = crate::retail_tree::rows(&graph);
        fn count(segment: &gx_formats::coli_layout::TrackSegment) -> usize {
            1 + segment.children.iter().map(count).sum::<usize>()
        }
        assert_eq!(rows.len(), graph.roots.iter().map(count).sum::<usize>());
        assert!(rows.iter().all(|row| crate::retail_tree::segment(&graph, row.root, &row.path).is_some()));
        // Draw a frame of the tree over the real course.
        let context = eframe::egui::Context::default();
        let mut tree = crate::retail_tree::RetailTree::default();
        let _ = context.run(eframe::egui::RawInput::default(), |context| {
            eframe::egui::CentralPanel::default().show(context, |ui| {
                assert!(tree.ui(ui, project.coli.bytes()).is_none());
            });
        });
    }

    #[test]
    fn editor_state_label_distinguishes_validation_states() {
        assert_eq!(
            super::editor_state_label(false, true, true, false),
            "No project loaded"
        );
        assert_eq!(
            super::editor_state_label(true, false, false, false),
            "Invalid edits — validation required"
        );
        assert_eq!(
            super::editor_state_label(true, false, true, true),
            "Dirty — validation required"
        );
        assert_eq!(
            super::editor_state_label(true, true, true, false),
            "Loaded — not validated"
        );
        assert_eq!(
            super::editor_state_label(true, true, true, true),
            "Validated — no unsaved edits"
        );
    }

    /// One node with one checkpoint record whose two plane positions are set.
    fn project_with_checkpoint(start: [f32; 3], end: [f32; 3]) -> ProjectFolder {
        let node_ptr = HEADER_SIZE;
        let record_ptr = node_ptr + 12;
        let mut bytes = vec![0; record_ptr + 0x50];
        bytes[0x08..0x0c].copy_from_slice(&1u32.to_be_bytes());
        bytes[0x0c..0x10].copy_from_slice(&(HEADER_SIZE as u32).to_be_bytes());
        bytes[0x90..0x94].copy_from_slice(&(record_ptr as u32).to_be_bytes());
        bytes[node_ptr..node_ptr + 4].copy_from_slice(&1u32.to_be_bytes());
        bytes[node_ptr + 4..node_ptr + 8].copy_from_slice(&(record_ptr as u32).to_be_bytes());
        bytes[node_ptr + 8..node_ptr + 12].copy_from_slice(&(record_ptr as u32).to_be_bytes());
        for (base, position) in [(0x18usize, start), (0x34, end)] {
            for (i, value) in position.iter().enumerate() {
                let at = record_ptr + base + i * 4;
                bytes[at..at + 4].copy_from_slice(&value.to_be_bytes());
            }
        }
        let coli = ColiFile::parse(&bytes).unwrap();
        ProjectFolder::new(CourseSlot::new(1).unwrap(), coli)
    }

    #[test]
    fn track_map_segments_normalize_xz_with_a_shared_scale() {
        let project = project_with_checkpoint([0.0, 5.0, 0.0], [10.0, -5.0, 20.0]);
        let points = super::track_map_segments(&project).unwrap();
        // Z spans 20 and X spans 10, so the shared scale is 20 and X only
        // reaches 0.5: the aspect ratio is preserved, not stretched.
        assert_eq!(points, vec![(0.0, 1.0), (0.5, 0.0)]);
    }

    #[test]
    fn track_map_segments_reject_courses_without_checkpoints() {
        let mut bytes = vec![0; HEADER_SIZE + 12];
        bytes[0x08..0x0c].copy_from_slice(&1u32.to_be_bytes());
        bytes[0x0c..0x10].copy_from_slice(&(HEADER_SIZE as u32).to_be_bytes());
        bytes[0x90..0x94].copy_from_slice(&((HEADER_SIZE + 12) as u32).to_be_bytes());
        let coli = ColiFile::parse(&bytes).unwrap();
        let project = ProjectFolder::new(CourseSlot::new(1).unwrap(), coli);
        assert!(super::track_map_segments(&project).is_err());
    }

    #[test]
    fn track_map_segments_reject_non_finite_positions() {
        let project = project_with_checkpoint([0.0, 0.0, 0.0], [f32::NAN, 0.0, 1.0]);
        assert!(super::track_map_segments(&project).is_err());
    }

    #[test]
    fn checkpoint_info_text_reports_opaque_record_count() {
        let mut bytes = vec![0; HEADER_SIZE + 12];
        bytes[0x08..0x0c].copy_from_slice(&1u32.to_be_bytes());
        bytes[0x0c..0x10].copy_from_slice(&(HEADER_SIZE as u32).to_be_bytes());
        bytes[0x90..0x94].copy_from_slice(&((HEADER_SIZE + 12) as u32).to_be_bytes());
        let coli = ColiFile::parse(&bytes).unwrap();
        let project = ProjectFolder::new(CourseSlot::new(1).unwrap(), coli);
        let text = super::checkpoint_info_text(&project, 0).unwrap();
        assert_eq!(text, "checkpoint_count=0");
    }

    #[test]
    fn node_info_text_labels_opaque_ranges_without_editing() {
        let mut bytes = vec![0; HEADER_SIZE + 12];
        bytes[0x08..0x0c].copy_from_slice(&1u32.to_be_bytes());
        bytes[0x0c..0x10].copy_from_slice(&(HEADER_SIZE as u32).to_be_bytes());
        bytes[0x90..0x94].copy_from_slice(&((HEADER_SIZE + 12) as u32).to_be_bytes());
        let coli = ColiFile::parse(&bytes).unwrap();
        let project = ProjectFolder::new(CourseSlot::new(1).unwrap(), coli);
        let text = super::node_info_text(&project, 0).unwrap();
        assert!(text.contains("node_index=0"));
        assert!(text.contains("checkpoint_count=0"));
        assert!(text.contains("target_0x04=None"));
        assert!(text.contains("target_0x08=None"));
    }

    #[test]
    fn zoom_at_point_keeps_the_cursor_anchor_stable() {
        let (pan, zoom) = super::zoom_at_point(super::egui::Vec2::ZERO, 1.0, (0.5, 0.25), 2.0);
        assert_eq!(zoom, 2.0);
        assert_eq!(pan, super::egui::vec2(-0.5, -0.25));
        let (pan, zoom) = super::zoom_at_point(pan, zoom, (0.5, 0.25), 100.0);
        assert_eq!(zoom, 8.0);
        assert!(pan.x.is_finite() && pan.y.is_finite());
    }

    #[test]
    fn frame_pair_centers_the_selected_checkpoint() {
        let actual = super::frame_pair(2.0, [(0.2, 0.4), (0.4, 0.6)]);
        let expected = super::egui::vec2(-0.1, -0.5);
        assert!((actual.x - expected.x).abs() < 1e-6);
        assert!((actual.y - expected.y).abs() < 1e-6);
    }

    #[test]
    fn isometric_projection_keeps_origin_and_lifts_height() {
        assert_eq!(super::orbit_point([0.0, 0.0, 0.0], 0.7, 0.35), (0.0, 0.0));
        assert!(super::orbit_point([0.0, 1.0, 0.0], 0.7, 0.35).1 > super::orbit_point([0.0, 0.0, 0.0], 0.7, 0.35).1);
    }

    #[test]
    fn nearest_checkpoint_selects_the_closest_plane_pair() {
        let points = vec![(0.1, 0.1), (0.2, 0.1), (0.8, 0.8), (0.9, 0.8)];
        assert_eq!(nearest_checkpoint(&points, (0.19, 0.11), 0.05), Some(0));
        assert_eq!(nearest_checkpoint(&points, (0.5, 0.5), 0.05), None);
    }

    #[test]
    fn parse_f32_accepts_finite_values() {
        assert_eq!(parse_f32("length", "12.5"), Ok(12.5));
    }

    #[test]
    fn parse_f32_rejects_non_finite_values() {
        assert!(parse_f32("length", "NaN").is_err());
        assert!(parse_f32("length", "inf").is_err());
    }

    #[test]
    fn patch_snapshot_rejects_unsaved_non_finite_value() {
        let coli = ColiFile::parse(&vec![0; HEADER_SIZE]).unwrap();
        let project = ProjectFolder::new(CourseSlot::new(1).unwrap(), coli);
        let result = super::prepare_patch_project(
            &project,
            0,
            "NaN",
            "0",
            "0",
            "0",
            "0",
            super::CheckpointPositionInput {
                node_index: 0,
                checkpoint_index: 0,
                plane_start: true,
                x_text: "",
                y_text: "",
                z_text: "",
            },
        );
        assert!(result.is_err());
    }

    #[test]
    fn output_path_guard_rejects_existing_destination() {
        let output =
            std::env::temp_dir().join(format!("gx-editor-existing-output-{}", std::process::id()));
        std::fs::write(&output, b"existing").unwrap();
        assert!(super::ensure_new_output(&output).is_err());
        std::fs::remove_file(output).unwrap();
    }

    #[test]
    fn verify_runtime_args_include_expected_course_inputs_and_optional_dump() {
        let args =
            super::verify_runtime_args("7", "/tmp/source.iso", "/tmp/project", "/tmp/mem1.bin");
        assert_eq!(
            args,
            vec![
                "test",
                "course",
                "--iso",
                "/tmp/source.iso",
                "--course",
                "7",
                "--expect-coli",
                &std::path::Path::new("/tmp/project").join("coli.bin").display().to_string(),
                "--dump-mem1",
                "/tmp/mem1.bin",
            ]
        );
        assert_eq!(
            super::verify_runtime_args("7", "/tmp/source.iso", "/tmp/project", ""),
            vec![
                "test",
                "course",
                "--iso",
                "/tmp/source.iso",
                "--course",
                "7",
                "--expect-coli",
                &std::path::Path::new("/tmp/project").join("coli.bin").display().to_string(),
            ]
        );
    }

    #[test]
    fn verify_runtime_guard_state_explains_blocked_and_process_outcomes() {
        assert_eq!(
            super::verify_runtime_guard_state(false, true, true, true),
            "Verify runtime blocked: load a project first"
        );
        assert_eq!(
            super::verify_runtime_guard_state(true, false, true, true),
            "Verify runtime blocked: set an ISO path first"
        );
        assert_eq!(
            super::verify_runtime_guard_state(true, true, false, true),
            "Verify runtime blocked: set a project folder first"
        );
        assert_eq!(
            super::verify_runtime_guard_state(true, true, true, false),
            "Verify runtime blocked: validate current edits first"
        );
        assert_eq!(
            super::verify_runtime_process_status(true, "tail"),
            "Verify runtime passed: tail"
        );
        assert_eq!(
            super::verify_runtime_process_status(false, "tail"),
            "Verify runtime failed: tail"
        );
    }

    #[test]
    fn asset_display_rows_sort_by_path_and_format_as_explicitly_opaque() {
        let coli = ColiFile::parse(&vec![0; HEADER_SIZE]).unwrap();
        let mut project = ProjectFolder::new(CourseSlot::new(1).unwrap(), coli);
        project.assets = vec![
            OpaqueAsset {
                name: "assets/zeta.bin".into(),
                bytes: vec![1, 2, 3],
            },
            OpaqueAsset {
                name: "assets/alpha.tpl".into(),
                bytes: vec![4, 5],
            },
        ];

        let rows = super::asset_display_rows(&project);

        assert_eq!(rows.len(), 2);
        assert_eq!(
            rows[0].to_string(),
            "assets/alpha.tpl — 2 bytes — Opaque (preserved)"
        );
        assert_eq!(
            rows[1].to_string(),
            "assets/zeta.bin — 3 bytes — Opaque (preserved)"
        );
        assert_eq!(rows[0].label, "Opaque (preserved)");
    }

    #[test]
    fn distance_preview_fraction_normalizes_and_clamps_proven_distances() {
        assert_eq!(
            super::distance_preview_fraction(25.0, 75.0, 100.0).unwrap(),
            (0.25, 0.75)
        );
        assert_eq!(
            super::distance_preview_fraction(90.0, 120.0, 100.0).unwrap(),
            (0.9, 1.0)
        );
    }

    #[test]
    fn distance_preview_fraction_rejects_invalid_ranges() {
        assert!(super::distance_preview_fraction(-1.0, 2.0, 100.0).is_err());
        assert!(super::distance_preview_fraction(4.0, 2.0, 100.0).is_err());
        assert!(super::distance_preview_fraction(1.0, 2.0, 0.0).is_err());
    }
}
