use std::fs;
use std::path::{Component, Path, PathBuf};

use anyhow::{Context, Result};
use clap::{Parser, Subcommand, ValueEnum};
use gx_formats::{coli, disc::Disc, line, lz};
use gx_project::ProjectFolder;

#[derive(Parser)]
#[command(name = "gx", version, about = "F-Zero GX (GFZE01) file tools")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Extract every file in a plain GameCube ISO using its FST paths.
    Unpack { iso: PathBuf, output_dir: PathBuf },
    /// Load and save a project while checking all opaque bytes byte-for-byte.
    Roundtrip {
        input_project: PathBuf,
        output_project: PathBuf,
    },
    /// Make a plain ISO again from the folder `unpack` made of it: files may be
    /// changed, bigger, added or gone. The boot program and the game's code
    /// come from the ISO, which is only read.
    Repack {
        iso: PathBuf,
        folder: PathBuf,
        output_iso: PathBuf,
    },
    /// Amusement Vision LZ (.lz) files
    Lz {
        #[command(subcommand)]
        op: LzOp,
    },
    /// enemy_line/line__.bin <-> main.rel
    Line {
        #[command(subcommand)]
        op: LineOp,
    },
    /// GameCube disc images
    Iso {
        #[command(subcommand)]
        op: IsoOp,
    },
    /// COLI_COURSE scene files
    Coli {
        #[command(subcommand)]
        op: ColiOp,
    },
    /// Deterministic project-folder import/load/save operations
    Project {
        #[command(subcommand)]
        op: ProjectOp,
    },
    /// Runtime validation in Dolphin (opens a Dolphin window)
    Test {
        #[command(subcommand)]
        op: TestOp,
    },
    /// Make a track folder from an in-game course, exactly as it is: open it
    /// in the editor, or build it with `course-pack export`.
    CourseStart {
        /// The course's number (1 is Twist Road).
        course: u8,
        /// The new track's folder (it must not exist yet).
        folder: PathBuf,
        #[arg(long)]
        iso: PathBuf,
    },
    /// Give a track made from an in-game course a road of normal points, which
    /// anything can be added to; prints what new road goes without.
    CoursePoints {
        /// The track's folder.
        folder: PathBuf,
    },
    /// Course packs (.fzcourse): a track as a recipe over the player's own
    /// disc, for apps that run the game from it (docs/wiki/course-packs.md)
    CoursePack {
        #[command(subcommand)]
        op: PackOp,
    },
}

#[derive(Subcommand)]
enum PackOp {
    /// Build a track workspace's layout and write it as a course pack
    Export {
        /// The track's folder (holds layout.json and template/)
        workspace: PathBuf,
        /// The F-Zero GX (USA) disc the pack is made against
        #[arg(long)]
        iso: PathBuf,
        /// The game's course number the track takes the place of
        #[arg(long, default_value_t = 9)]
        slot: u16,
        /// The course's name (letters, digits, space, - ' . &; at most 31)
        #[arg(long)]
        name: String,
        #[arg(long, default_value = "")]
        author: String,
        #[arg(long, default_value = "")]
        about: String,
        /// Where to write the pack (NAME.fzcourse)
        #[arg(long)]
        out: PathBuf,
        /// Also write a course bigger than any of the game's own: it races on
        /// a PC, but may not fit in a GameCube's memory
        #[arg(long)]
        any_size: bool,
    },
    /// Rebuild a pack's files from a disc into a folder (files/... paths)
    Apply {
        pack: PathBuf,
        #[arg(long)]
        iso: PathBuf,
        /// The folder to write the files into (stage/... under it)
        #[arg(long)]
        out: PathBuf,
    },
    /// Show what a pack holds
    Info { pack: PathBuf },
}

#[derive(Subcommand)]
enum TestOp {
    /// Boot a plain GFZE01 ISO, force a course from the attract loop, and
    /// check stage load, optional COLI contents, and racer motion. Prints a
    /// JSON report; fails unless every check passes.
    Course {
        #[arg(long)]
        iso: PathBuf,
        #[arg(long)]
        course: u16,
        /// Decompressed coli.bin expected in memory (header is checked)
        #[arg(long)]
        expect_coli: Option<PathBuf>,
        /// Original coli.bin; every byte edited relative to it must be loaded
        #[arg(long, requires = "expect_coli")]
        baseline_coli: Option<PathBuf>,
        /// Edited course length that must be copied into game state (outside
        /// the COLI buffer) after the race starts
        #[arg(long, requires = "expect_coli")]
        expect_track_length: Option<f32>,
        /// Dolphin user directory to copy (GameSettings/caches are skipped)
        #[arg(long, env = "GX_DOLPHIN_TEMPLATE")]
        template: PathBuf,
        #[arg(long, env = "GX_DOLPHIN", default_value = "dolphin-emu")]
        dolphin: PathBuf,
        #[arg(long, default_value_t = 4)]
        racers: usize,
        #[arg(long, default_value_t = 300)]
        boot_timeout_secs: u64,
        /// Write the validated 24 MiB MEM1 image after GFZE01 boot
        #[arg(long)]
        dump_mem1: Option<PathBuf>,
        /// Wait after the stage loads before sampling racers (default 20)
        #[arg(long)]
        race_settle_secs: Option<f64>,
        /// Racer sampling window length (default 12)
        #[arg(long)]
        motion_secs: Option<f64>,
        /// Racer sampling interval (default 500)
        #[arg(long)]
        motion_sample_ms: Option<u64>,
    },
    /// Validate that a JSONL capture contains a completed natural race.
    ///
    /// Checks the cup-advance flag's 0 -> 1 transition, whose producer
    /// (.text+0x3c0f8) and consumer (.text+0x3ccf8) were both observed live.
    RaceCompletion {
        /// JSONL file containing serialized gx-test RacerFrame values.
        #[arg(long)]
        telemetry: PathBuf,
        #[arg(long, default_value_t = 1)]
        stage: i16,
    },
    /// Validate a JSONL natural-race telemetry capture.
    NaturalLap {
        /// JSONL file containing serialized gx-test RacerFrame values.
        #[arg(long)]
        telemetry: PathBuf,
        #[arg(long)]
        expect_track_length: f32,
        #[arg(long, default_value_t = 1)]
        stage: i16,
    },
}

#[derive(Subcommand)]
enum LzOp {
    Decompress { input: PathBuf, output: PathBuf },
    Compress { input: PathBuf, output: PathBuf },
}

#[derive(Clone, Copy, ValueEnum)]
enum RegionArg {
    Int,
    Jpn,
}

#[derive(Clone, Copy, Debug, ValueEnum)]
enum CheckpointPlaneArg {
    Start,
    End,
}

impl From<CheckpointPlaneArg> for gx_formats::coli::CheckpointPlaneKind {
    fn from(plane: CheckpointPlaneArg) -> Self {
        match plane {
            CheckpointPlaneArg::Start => Self::Start,
            CheckpointPlaneArg::End => Self::End,
        }
    }
}

impl From<RegionArg> for line::Region {
    fn from(r: RegionArg) -> Self {
        match r {
            RegionArg::Int => line::Region::Int,
            RegionArg::Jpn => line::Region::Jpn,
        }
    }
}

#[derive(Subcommand)]
enum LineOp {
    /// line__.bin -> main.rel
    Decode {
        input: PathBuf,
        output: PathBuf,
        #[arg(long, value_enum, default_value = "int")]
        region: RegionArg,
    },
    /// main.rel -> line__.bin
    Encode {
        input: PathBuf,
        output: PathBuf,
        #[arg(long, value_enum, default_value = "int")]
        region: RegionArg,
    },
}

#[derive(Subcommand)]
enum IsoOp {
    Ls {
        iso: PathBuf,
    },
    Extract {
        iso: PathBuf,
        path: String,
        output: PathBuf,
    },
    /// List FST files changed in a same-layout patched copy of a source ISO;
    /// fails on any system-area, FST, layout, or padding difference.
    Diff {
        source: PathBuf,
        patched: PathBuf,
    },
}

#[derive(Subcommand)]
enum ColiOp {
    /// Print the header's section table (accepts .lz or decompressed files)
    Info { input: PathBuf },
    /// Print every word the retail loader relocates, one "offset target" hex
    /// pair per line (accepts .lz or decompressed files)
    Relocations { input: PathBuf },
}

#[derive(Subcommand)]
enum ProjectOp {
    /// Import one course from a plain GFZE01 ISO into a project folder.
    ImportIso {
        iso: PathBuf,
        project_dir: PathBuf,
        #[arg(long)]
        slot: u8,
    },
    /// Patch project assets, edited COLI, and recompressed stage GMA/TPL into an
    /// existing plain ISO without changing any file extent.
    PatchIso {
        iso: PathBuf,
        project_dir: PathBuf,
        output_iso: PathBuf,
        /// Destination course slot (default: the project's target slot). A
        /// different slot transplants the course; its COLI/GMA/TPL must fit
        /// the destination extents and not decompress larger.
        #[arg(long)]
        slot: Option<u16>,
    },
    /// Load a project folder and write it to a new destination.
    Import {
        source_dir: PathBuf,
        project_dir: PathBuf,
    },
    /// Print, or with --set atomically replace, the course length f32 stored
    /// at the COLI header's track_length offset.
    TrackLength {
        project_dir: PathBuf,
        #[arg(long, allow_negative_numbers = true)]
        set: Option<f32>,
    },
    /// Print, or with a --set-* option replace, one proven AI surface-area
    /// record without changing its fixed 20-byte extent.
    SurfaceArea {
        project_dir: PathBuf,
        index: usize,
        #[arg(long, allow_negative_numbers = true)]
        set_start: Option<f32>,
        #[arg(long, allow_negative_numbers = true)]
        set_end: Option<f32>,
        #[arg(long, allow_negative_numbers = true)]
        set_lateral_start: Option<f32>,
        #[arg(long, allow_negative_numbers = true)]
        set_lateral_end: Option<f32>,
    },
    /// Edit one proven checkpoint plane position in place and recompute bounds.
    CheckpointPosition {
        project_dir: PathBuf,
        node_index: usize,
        checkpoint_index: usize,
        #[arg(long, value_enum)]
        plane: CheckpointPlaneArg,
        #[arg(long)]
        x: f32,
        #[arg(long)]
        y: f32,
        #[arg(long)]
        z: f32,
    },
    /// Recompile checkpoint records on simple root segments from their curves.
    RecompileCheckpoints { project_dir: PathBuf },
    /// Print, or with --set replace, one keyframe value of a track node's
    /// root-segment curve channel (sx sy sz rx ry rz tx ty tz).
    CurveKeyframe {
        project_dir: PathBuf,
        node: usize,
        channel: String,
        index: usize,
        #[arg(long, allow_negative_numbers = true)]
        set: Option<f32>,
    },
    /// Append a copy of the track graph (nodes, checkpoints, segments, curves)
    /// and repoint the header at it; --scrub zeroes the old copy.
    AppendTrack {
        project_dir: PathBuf,
        #[arg(long)]
        scrub: bool,
    },
    /// Decode the track graph into the exact tree model and write it back
    /// appended (Milestone 4 exact import); the course must race as before
    ReimportTrack { project_dir: PathBuf },
    /// Print the imported track graph as a tree (roots, node runs, segment
    /// paths, flags, channel key counts) so `edit-track` ops can address it
    DumpTrack { project_dir: PathBuf },
    /// Print, as JSON for a layout's `designs`, the road design of retail
    /// course STAGE at lap distance AT: the meshes of its road's
    /// cross-section there with their materials
    CaptureDesign {
        iso: PathBuf,
        stage: u8,
        at: f32,
        #[arg(long, default_value = "captured")]
        name: String,
    },
    /// Apply a JSON list of edit ops (set_keyframe, add_keyframe,
    /// remove_keyframe, set_static, translate_root, scale_root, set_width,
    /// scale_width) to the imported course and recompute checkpoints,
    /// distances, bounds and grid. --edit is a JSON file, or inline JSON.
    EditTrack {
        project_dir: PathBuf,
        #[arg(long)]
        edit: String,
        /// Leave checkpoint records the curve compiler cannot reproduce
        /// unchanged instead of refusing the edit
        #[arg(long)]
        allow_stale_records: bool,
    },
    /// Print the control-point lens of the imported retail course as JSON
    /// (the last applied one, or a fresh fit every --spacing units of lap):
    /// anchors (lap distance), points (x, y, z, bank) and widths. Edit the
    /// points and widths, keep the count and anchors, then `apply-refit`.
    Refit {
        project_dir: PathBuf,
        #[arg(long, default_value_t = 200.0)]
        spacing: f64,
        /// Fit afresh even when a lens was applied before
        #[arg(long)]
        fresh: bool,
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Reshape the retail course through an edited lens (see `refit`):
    /// bend its track graph, recompute checkpoints, and move the retail road
    /// scenery with it. Starts again from the retail course every time.
    ApplyRefit {
        project_dir: PathBuf,
        lens: PathBuf,
        /// Leave checkpoint records the curve compiler cannot reproduce
        /// unchanged instead of refusing the edit
        #[arg(long)]
        allow_stale_records: bool,
    },
    /// Retail scenery from any stage placed in this course (visual only);
    /// every change rebuilds the stage art from retail (lens, then scenery)
    Scenery {
        #[command(subcommand)]
        op: SceneryOp,
    },
    /// Replace the track graph with a generated flat stadium loop (one root
    /// segment, compiled checkpoints, all-nodes grid); the old graph stays unreferenced
    GenerateLoop {
        project_dir: PathBuf,
        #[arg(long, default_value_t = 800.0)]
        straight: f32,
        #[arg(long, default_value_t = 250.0)]
        radius: f32,
        #[arg(long, default_value_t = 600.0)]
        height: f32,
        #[arg(long, default_value_t = 96.0)]
        width: f32,
        #[arg(long, default_value_t = 64)]
        nodes: usize,
        /// Hill height (0 = flat); ty rises and falls `--hills` times per lap
        /// with matching pitch
        #[arg(long, default_value_t = 0.0)]
        hill: f32,
        #[arg(long, default_value_t = 2)]
        hills: u32,
        /// Bank angle in the turns in degrees (inside edge down); adds a roll
        /// segment under the path, as on COURSE01's banked roots
        #[arg(long, default_value_t = 0.0, allow_negative_numbers = true)]
        bank: f32,
        /// Roll the back straight by this many degrees (360 = barrel roll)
        #[arg(long, default_value_t = 0.0, allow_negative_numbers = true)]
        twist: f32,
        #[command(flatten)]
        visuals: VisualArgs,
    },
    /// Replace the track graph with a closed track through the control
    /// points of a JSON layout ({"points":[{"x","y","z","bank"?}...],
    /// "width"?, "node_spacing"?, "key_spacing"?}); see gx_track::layout
    GenerateLayout {
        project_dir: PathBuf,
        layout: PathBuf,
        /// Slot the course will be patched into (default: the project's);
        /// the node spacing widens to fit that slot's node limit, and the
        /// minimap is drawn with that slot's minimap camera
        #[arg(long)]
        slot: Option<u16>,
        /// Require the slot's minimap camera to frame the layout; on failure,
        /// list the slots whose camera does. Layouts are never shifted: the
        /// starting grid needs the start line at the world origin
        #[arg(long)]
        fit_minimap: bool,
        /// Cross-section for the whole lap: road (default), pipe (drive
        /// inside a tube) or cylinder (drive on the outside)
        #[arg(long, default_value = "road")]
        shape: String,
        /// Tube radius (default: retail — pipe 58, cylinder 60)
        #[arg(long)]
        radius: Option<f32>,
        /// Also write the generated axis (road-sample centres by lap
        /// distance) to this JSON file, for trace analysis
        #[arg(long)]
        centreline: Option<PathBuf>,
        /// PNG for the generated road (overrides the layout's road_texture);
        /// fitted to a power of two, CMPR-encoded and imported into the stage
        /// TPL. Needs --road-model
        #[arg(long)]
        road_texture: Option<PathBuf>,
        /// PNG for the energy barriers' base layer (overrides the layout's
        /// barrier_texture). Needs --barrier-model
        #[arg(long)]
        barrier_texture: Option<PathBuf>,
        /// Retail ISO to copy the layout's retail models (retail_scenery) and
        /// retail road/barrier textures from (ones already in the project
        /// library need none)
        #[arg(long = "retail-iso", alias = "scenery-iso")]
        retail_iso: Option<PathBuf>,
        #[command(flatten)]
        visuals: VisualArgs,
    },
    /// List COLI dynamic objects (index, flags, translation, model names);
    /// with --model, only those whose names contain it; with --move-to x,y,z,
    /// move every listed object there (same-length edit)
    Objects {
        project_dir: PathBuf,
        #[arg(long)]
        model: Option<String>,
        #[arg(long, value_delimiter = ',', allow_negative_numbers = true)]
        move_to: Option<Vec<f32>>,
    },
    /// Insert a zero gap (a multiple of 32 bytes) after the COLI header,
    /// rewriting every loader-relocated pointer.
    ColiGap {
        project_dir: PathBuf,
        #[arg(long, value_parser = parse_size)]
        gap: usize,
    },
    /// Print one checkpoint-grid cell's node list, or with --set replace it
    /// with a same-length, strictly increasing list.
    CheckpointGrid {
        project_dir: PathBuf,
        cell: usize,
        #[arg(long, value_delimiter = ',')]
        set: Option<Vec<u16>>,
    },
    /// Print checked, read-only track-node diagnostics; target payloads remain opaque.
    NodeInfo {
        project_dir: PathBuf,
        index: usize,
    },
    /// Verify manifest digests and COLI provenance without modifying the project.
    Verify {
        project_dir: PathBuf,
    },
    /// Print a stable summary of a project folder.
    Load { project_dir: PathBuf },
    /// Load and transactionally rewrite a project folder.
    Save { project_dir: PathBuf },
}

fn parse_size(text: &str) -> std::result::Result<usize, String> {
    let parsed = match text.strip_prefix("0x") {
        Some(hex) => usize::from_str_radix(hex, 16),
        None => text.parse(),
    };
    parsed.map_err(|error| format!("{text}: {error}"))
}

fn read(path: &Path) -> Result<Vec<u8>> {
    fs::read(path).with_context(|| format!("reading {}", path.display()))
}

fn write(path: &Path, data: &[u8]) -> Result<()> {
    fs::write(path, data).with_context(|| format!("writing {}", path.display()))
}

/// Stage-model options shared by `generate-loop` and `generate-layout`.
#[derive(clap::Args, Debug)]
struct VisualArgs {
    /// Also replace this stage GMA model (e.g. C01_ROAD01) with a visible
    /// road surface built from its own submesh --road-submesh
    #[arg(long)]
    road_model: Option<String>,
    #[arg(long, default_value_t = 1)]
    road_submesh: usize,
    /// Mesh cross-sections along the lap (default: one per 16 units)
    #[arg(long)]
    road_sections: Option<usize>,
    /// Replace this model (e.g. C01_GUARDRAIL01) with edge barriers built
    /// from its submesh --barrier-submesh (needs --road-model)
    #[arg(long, requires = "road_model")]
    barrier_model: Option<String>,
    #[arg(long, default_value_t = 0)]
    barrier_submesh: usize,
    /// Replace every other model whose name starts with one of these
    /// prefixes (e.g. C01_ROAD,C01_GUARDRAIL) with an empty model
    #[arg(long, value_delimiter = ',', requires = "road_model")]
    hide_prefix: Vec<String>,
    /// Replace this model (e.g. C01_ROAD02) with recover lanes, drawn with
    /// its submesh --pit-submesh (needs --road-model). Keep it separate from
    /// --surface-model; do not use a shared road model for surface patches.
    #[arg(long, requires = "road_model")]
    pit_model: Option<String>,
    #[arg(long, default_value_t = 2)]
    pit_submesh: usize,
    /// Build recover lanes from this model's submesh instead of --pit-model's
    /// own (e.g. C01_POWER_UP submesh 2)
    #[arg(long, requires = "pit_model")]
    pit_template: Option<String>,
    /// Carrier model for surface-patch art (e.g. C01_ROAD07); it is replaced
    /// by the patches, or emptied when none has art
    #[arg(long, requires = "road_model")]
    surface_model: Option<String>,
    /// Retail ISO to import jump/ice/dirt/damage art from (stages 39, 27,
    /// 44); without it, surface patches are invisible
    #[arg(long, requires = "surface_model")]
    surface_art: Option<PathBuf>,
}

/// Replace the project's track graph with `track`, optionally rebuild its
/// stage models, and save it.
fn apply_generated_track(
    project_dir: &std::path::Path,
    track: &gx_track::generate::GeneratedTrack,
    effects: &gx_track::generate::Effects,
    visuals: VisualArgs,
    custom: gx_project::CustomAssets,
    minimap_slot: Option<gx_track::CourseSlot>,
    retail_iso: Option<&Path>,
) -> anyhow::Result<()> {
    let mut project = load_project(project_dir)?;
    if let Some(iso) = retail_iso {
        project.add_dash_board(iso)?;
        for look in custom.looks.iter().chain(custom.ground_looks.iter().map(|(_, look)| look)) {
            project.add_library_look(iso, look)?;
        }
        for item in custom.retail_scenery.iter().filter(|item| !item.hidden) {
            project.add_library_model(iso, item.stage, &item.model)?;
        }
        for (stage, texture) in custom.retail_textures() {
            project.add_library_texture(iso, stage, texture)?;
        }
    }
    let visuals = gx_project::TrackVisuals {
        road_model: visuals.road_model,
        road_submesh: visuals.road_submesh,
        road_sections: visuals.road_sections,
        barrier_model: visuals.barrier_model,
        barrier_submesh: visuals.barrier_submesh,
        hide_prefix: visuals.hide_prefix,
        pit_model: visuals.pit_model,
        pit_submesh: visuals.pit_submesh,
        pit_template: visuals.pit_template,
        surface_model: visuals.surface_model,
        surface_art: visuals.surface_art.or_else(|| retail_iso.map(Path::to_path_buf)),
        custom,
        allow_over_budget: false,
        own_map_camera: false,
        kept_surfaces: Vec::new(),
        kept_road: Vec::new(),
    };
    let report = project.build_generated_track(track, effects, &visuals, minimap_slot)?;
    let e = report.minimap_extent;
    println!(
        "minimap: slot {} camera, track spans x {:.2}..{:.2} y {:.2}..{:.2} (map shows -1..1{})",
        report.minimap_slot,
        e[0],
        e[2],
        e[1],
        e[3],
        if e.iter().any(|v| v.abs() > 1.0) { "; OFF THE MAP, --fit-minimap lists slots that frame it" } else { "" }
    );
    println!(
        "surfaces: {} dash plate(s), {} recover strip(s) -> {} polygons (retail surfaces removed)",
        report.dash, report.recover, report.surface_polygons
    );
    if let Some(gma) = &report.gma {
        println!(
            "stage gma {:#x} bytes: road {}, barrier {:?}, hid {} models, {} sections",
            gma.size, gma.road, gma.barrier, gma.hidden, gma.sections
        );
    }
    if let Some(bake) = &report.scenery {
        println!("retail scenery: {} objects of {} models ({}); stage GMA {} bytes, TPL {} bytes", bake.objects, bake.models.len(), bake.models.join(", "), bake.gma, bake.tpl);
    }
    if let Some(sky) = &report.sky {
        println!("sky: {} layer(s), {} object(s), {:.2} times its own size", sky.layers, sky.objects, sky.scale);
        if let Some(side) = sky.pictures_at {
            println!("the sky's own pictures are at most {side} pixels a side");
        }
    }
    if let Some(why) = &report.sky_left_out {
        println!("warning: the course's own sky was left out: {why}");
    }
    if let Some(custom) = &report.custom {
        for (index, width, height) in &custom.textures {
            println!("custom texture: stage TPL #{index}, {width}x{height} CMPR with mips");
        }
        println!(
            "custom scenery: {} model(s), {} triangles; stage gma {} bytes, tpl {} bytes (within the retail maxima)",
            custom.scenery_models, custom.scenery_triangles, custom.gma_bytes, custom.tpl_bytes
        );
    }
    project
        .replace_existing(project_dir)
        .with_context(|| format!("saving project {}", project_dir.display()))?;
    println!(
        "coli {:#x} -> {:#x} bytes (generated track: {} nodes, {} segments, lap {:.3})",
        report.coli_before, report.coli_after, report.nodes, report.segments, report.lap
    );
    Ok(())
}

#[derive(Subcommand)]
enum SceneryOp {
    /// List the models of stage `stage` in a retail ISO: name, vertices,
    /// texture configs, bytes, size (width x height x depth)
    Models {
        iso: PathBuf,
        #[arg(long)]
        stage: u8,
    },
    /// Place model `model` of stage `stage` (copied from the ISO into the
    /// project library) with its bottom centre at `--at x,y,z`
    Add {
        project_dir: PathBuf,
        #[arg(long)]
        iso: PathBuf,
        #[arg(long)]
        stage: u8,
        #[arg(long)]
        model: String,
        #[arg(long, value_delimiter = ',', allow_hyphen_values = true)]
        at: Vec<f32>,
        #[arg(long, default_value_t = 0.0, allow_hyphen_values = true)]
        yaw: f32,
        #[arg(long, default_value_t = 1.0)]
        scale: f32,
    },
    /// Print the placed scenery as JSON
    List { project_dir: PathBuf },
    /// Remove placement `index` (from `list`)
    Remove { project_dir: PathBuf, index: usize },
}

fn scenery_op(op: SceneryOp) -> Result<()> {
    let rebuild = |project: &mut ProjectFolder, dir: &Path| -> Result<()> {
        let report = project.rebuild_stage_art()?;
        project.replace_existing(dir).with_context(|| format!("saving project {}", dir.display()))?;
        let bake = report.scenery;
        println!(
            "scenery: {} objects of {} models ({}; {} texture configs); stage GMA {} bytes, TPL {} bytes, COLI {} bytes",
            bake.objects,
            bake.models.len(),
            bake.models.join(", "),
            bake.textures,
            bake.gma,
            bake.tpl,
            bake.coli
        );
        Ok(())
    };
    match op {
        SceneryOp::Models { iso, stage } => {
            let disc = gx_formats::disc::Disc::open(&iso)?;
            let gma = lz::decompress(&disc.read_raw(format!("stage/st{stage:02}.gma.lz").as_bytes())?)?;
            for (name, start, end) in gx_formats::gma::named_models(&gma)? {
                let model = &gma[start..end];
                match gx_formats::gcmf::vertex_positions(model) {
                    Ok(points) if !points.is_empty() => {
                        let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
                        for p in &points {
                            for k in 0..3 {
                                lo[k] = lo[k].min(p[k]);
                                hi[k] = hi[k].max(p[k]);
                            }
                        }
                        let configs = gx_formats::gcmf::config_textures(model).map(|c| c.len()).unwrap_or(0);
                        println!(
                            "{name:24} {:7} vertices {configs:3} textures {:8} bytes  {:.0} x {:.0} x {:.0}",
                            points.len(),
                            model.len(),
                            hi[0] - lo[0],
                            hi[1] - lo[1],
                            hi[2] - lo[2]
                        );
                    }
                    Ok(_) => println!("{name:24} (empty)"),
                    Err(error) => println!("{name:24} (not placeable: {error})"),
                }
            }
        }
        SceneryOp::Add { project_dir, iso, stage, model, at, yaw, scale } => {
            anyhow::ensure!(at.len() == 3, "--at takes x,y,z");
            let mut project = load_project(&project_dir)?;
            project.add_library_model(&iso, stage, &model)?;
            let mut items = project.scenery()?;
            items.push(gx_project::PlacedModel { stage, model, position: [at[0], at[1], at[2]], yaw, pitch: 0.0, roll: 0.0, scale, scale_xyz: None, behavior: Default::default(), hidden: false });
            project.set_scenery(&items)?;
            rebuild(&mut project, &project_dir)?;
        }
        SceneryOp::List { project_dir } => {
            println!("{}", serde_json::to_string_pretty(&load_project(&project_dir)?.scenery()?)?);
        }
        SceneryOp::Remove { project_dir, index } => {
            let mut project = load_project(&project_dir)?;
            let mut items = project.scenery()?;
            anyhow::ensure!(index < items.len(), "there are {} placements", items.len());
            items.remove(index);
            project.set_scenery(&items)?;
            rebuild(&mut project, &project_dir)?;
        }
    }
    Ok(())
}

fn load_project(path: &Path) -> Result<ProjectFolder> {
    ProjectFolder::load(path).with_context(|| format!("loading project {}", path.display()))
}

fn unpack(iso: &Path, output_dir: &Path) -> Result<()> {
    if output_dir.exists() {
        anyhow::bail!("unpack output already exists: {}", output_dir.display());
    }
    let parent = output_dir.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent).with_context(|| format!("creating {}", parent.display()))?;
    let tag = output_dir
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("unpack");
    let temporary = parent.join(format!(".{tag}.tmp-{}", std::process::id()));
    if temporary.exists() {
        fs::remove_dir_all(&temporary)
            .with_context(|| format!("removing {}", temporary.display()))?;
    }
    fs::create_dir(&temporary).with_context(|| format!("creating {}", temporary.display()))?;
    let result = (|| -> Result<()> {
        let disc = Disc::open(iso).with_context(|| format!("opening {}", iso.display()))?;
        let mut paths = std::collections::BTreeSet::new();
        for entry in disc.files() {
            let raw = std::str::from_utf8(&entry.raw_path)
                .with_context(|| format!("FST path is not UTF-8: {}", entry.path))?;
            let relative = Path::new(raw);
            if raw.is_empty()
                || raw.contains("//")
                || raw.ends_with('/')
                || relative.is_absolute()
                || relative
                    .components()
                    .any(|c| !matches!(c, Component::Normal(_)))
            {
                anyhow::bail!("unsafe FST path {raw:?}");
            }
            if !paths.insert(raw.to_owned()) {
                anyhow::bail!("duplicate FST path {raw:?}");
            }
            let destination = temporary.join(relative);
            if let Some(parent) = destination.parent() {
                fs::create_dir_all(parent)
                    .with_context(|| format!("creating {}", parent.display()))?;
            }
            write(&destination, &disc.read_entry(entry)?)?;
        }
        Ok(())
    })();
    if let Err(error) = result {
        let _ = fs::remove_dir_all(&temporary);
        return Err(error);
    }
    fs::rename(&temporary, output_dir)
        .with_context(|| format!("publishing unpacked directory {}", output_dir.display()))?;
    Ok(())
}

fn roundtrip(input: &Path, output: &Path) -> Result<()> {
    let project = load_project(input)?;
    let expected_coli = project.export_coli_bytes();
    let expected_assets = project
        .assets
        .iter()
        .map(|asset| (asset.name.clone(), asset.bytes.clone()))
        .collect::<std::collections::BTreeMap<_, _>>();
    project
        .save(output)
        .with_context(|| format!("saving project {}", output.display()))?;
    let actual = load_project(output)?;
    anyhow::ensure!(
        actual.export_coli_bytes() == expected_coli,
        "roundtrip changed opaque coli bytes"
    );
    let actual_assets = actual
        .assets
        .iter()
        .map(|asset| (asset.name.clone(), asset.bytes.clone()))
        .collect::<std::collections::BTreeMap<_, _>>();
    anyhow::ensure!(
        actual_assets == expected_assets,
        "roundtrip changed opaque asset bytes"
    );
    Ok(())
}

fn print_project_summary(path: &Path, project: &ProjectFolder) {
    println!("project {}", path.display());
    println!("target_slot {}", project.target_slot.get());
    println!("coli_bytes {}", project.export_coli_bytes().len());
    println!("assets {}", project.assets.len());
    for asset in &project.assets {
        println!("asset {} {}", asset.name, asset.bytes.len());
    }
}

/// Parse a JSONL capture of `gx_test::telemetry::RacerFrame` values.
fn read_racer_frames(telemetry: &std::path::Path) -> Result<Vec<gx_test::telemetry::RacerFrame>> {
    let input = fs::read_to_string(telemetry)
        .with_context(|| format!("reading telemetry {}", telemetry.display()))?;
    let mut frames = Vec::new();
    for (line, text) in input.lines().enumerate() {
        if text.trim().is_empty() {
            continue;
        }
        frames.push(
            serde_json::from_str::<gx_test::telemetry::RacerFrame>(text).with_context(|| {
                format!("parsing telemetry {} line {}", telemetry.display(), line + 1)
            })?,
        );
    }
    Ok(frames)
}

fn course_pack(op: PackOp) -> Result<()> {
    use gx_project::pack::{CoursePack, PackInfo};
    match op {
        PackOp::Export { workspace, iso, slot, name, author, about, out, any_size } => {
            let workspace = gx_project::TrackWorkspace::open(&workspace)?;
            let layout = workspace.load_layout()?;
            let slot = gx_track::CourseSlot::new(slot)?;
            let visuals = gx_project::TrackVisuals { surface_art: Some(iso.clone()), ..gx_project::TrackVisuals::course01_default() };
            let pack = workspace.export_pack_with_options(&layout, slot, &iso, &visuals, &PackInfo { name, author, about }, any_size)?;
            write(&out, &serde_json::to_vec_pretty(&pack)?)?;
            println!("{}: course {} \"{}\", {} files, fingerprint {}", out.display(), pack.course, pack.name, pack.files.len(), pack.fingerprint);
        }
        PackOp::Apply { pack, iso, out } => {
            let pack = CoursePack::read(&read(&pack)?)?;
            let disc = gx_formats::disc::Disc::open(&iso)?;
            for (path, _, written) in pack.apply(&disc)? {
                let target = out.join(&path);
                if let Some(parent) = target.parent() {
                    fs::create_dir_all(parent)?;
                }
                write(&target, &written)?;
                println!("{}", target.display());
            }
        }
        PackOp::Info { pack } => {
            let pack = CoursePack::read(&read(&pack)?)?;
            println!("{} by {} — course {} — lap {:.0}, width {:.0}", pack.name, if pack.author.is_empty() { "?" } else { &pack.author }, pack.course, pack.track.lap, pack.track.width);
            println!("fingerprint {}  ({})", pack.fingerprint, pack.made_with);
            for f in &pack.files {
                println!("  {}  {} bytes  sha1 {}  {} parts", f.path, f.size, f.sha1, f.parts.len());
            }
            for b in &pack.base {
                println!("  from {}  sha1 {}", b.path, b.sha1);
            }
        }
    }
    Ok(())
}

fn main() -> Result<()> {
    match Cli::parse().cmd {
        Cmd::CourseStart { course, folder, iso } => {
            gx_project::TrackWorkspace::create_from_course(&iso, &folder, course)?;
            println!("{}: course {course}, as it is on the disc", folder.display());
        }
        Cmd::CoursePoints { folder } => {
            let workspace = gx_project::TrackWorkspace::open(&folder)?;
            let (layout, left) = gx_project::course::convert(&workspace.load_layout()?, &workspace.template()?)?;
            workspace.save_layout(&layout)?;
            println!("{}: {} normal points", folder.display(), layout.points.len());
            for what in left {
                println!("new road goes without: {what}");
            }
        }
        Cmd::CoursePack { op } => course_pack(op)?,
        Cmd::Unpack { iso, output_dir } => unpack(&iso, &output_dir)?,
        Cmd::Roundtrip {
            input_project,
            output_project,
        } => {
            roundtrip(&input_project, &output_project)?;
        }
        Cmd::Repack { iso, folder, output_iso } => {
            let done = gx_formats::disc_rebuild::rebuild(&iso, &folder, &output_iso).with_context(|| format!("making {}", output_iso.display()))?;
            for (what, paths) in [("changed", &done.in_place), ("moved", &done.moved), ("added", &done.added), ("removed", &done.removed)] {
                for path in paths {
                    println!("{what}: {path}");
                }
            }
            println!("{}: {} files as they were, {} KB free", output_iso.display(), done.unchanged, done.free >> 10);
        }
        Cmd::Lz {
            op: LzOp::Decompress { input, output },
        } => {
            let out =
                lz::decompress(&read(&input)?).with_context(|| input.display().to_string())?;
            write(&output, &out)?;
        }
        Cmd::Lz {
            op: LzOp::Compress { input, output },
        } => write(&output, &lz::compress(&read(&input)?))?,
        Cmd::Line {
            op:
                LineOp::Decode {
                    input,
                    output,
                    region,
                },
        } => {
            let rel = line::decode_main_rel(&read(&input)?, region.into())
                .with_context(|| input.display().to_string())?;
            write(&output, &rel)?;
        }
        Cmd::Line {
            op:
                LineOp::Encode {
                    input,
                    output,
                    region,
                },
        } => {
            write(
                &output,
                &line::encode_main_rel(&read(&input)?, region.into()),
            )?;
        }
        Cmd::Iso {
            op: IsoOp::Ls { iso },
        } => {
            for f in Disc::open(&iso)
                .with_context(|| format!("opening {}", iso.display()))?
                .files()
            {
                println!("{:#010x} {:>10} {}", f.offset, f.size, f.path);
            }
        }
        Cmd::Iso {
            op: IsoOp::Extract { iso, path, output },
        } => {
            let data = Disc::open(&iso)
                .with_context(|| format!("opening {}", iso.display()))?
                .read(&path)
                .with_context(|| format!("reading {} from disc", path))?;
            write(&output, &data)?;
        }
        Cmd::Iso {
            op: IsoOp::Diff { source, patched },
        } => {
            let changed =
                gx_formats::disc_writer::diff_images(&source, &patched).with_context(|| {
                    format!("comparing {} to {}", patched.display(), source.display())
                })?;
            for file in &changed {
                println!("{:>10} {}", file.differing_bytes, file.path);
            }
            println!(
                "{} changed file(s); system area, FST, and layout identical",
                changed.len()
            );
        }
        Cmd::Coli {
            op: ColiOp::Relocations { input },
        } => {
            let raw = read(&input)?;
            let data = if input.extension().is_some_and(|e| e == "lz") {
                lz::decompress(&raw).with_context(|| input.display().to_string())?
            } else {
                raw
            };
            let sites = gx_formats::coli_relocation::relocation_sites(&data)
                .with_context(|| input.display().to_string())?;
            let mut out = String::new();
            for site in &sites {
                out.push_str(&format!("{:#x} {:#x}\n", site.offset, site.target));
            }
            print!("{out}");
        }
        Cmd::Coli {
            op: ColiOp::Info { input },
        } => {
            let raw = read(&input)?;
            let data = if input.extension().is_some_and(|e| e == "lz") {
                lz::decompress(&raw).with_context(|| input.display().to_string())?
            } else {
                raw
            };
            let header =
                coli::Header::from_bytes(&data).with_context(|| input.display().to_string())?;
            header
                .validate(data.len())
                .with_context(|| input.display().to_string())?;
            println!("size {:#x}", data.len());
            for (name, ptr) in header.pointers() {
                println!("{name:<28} at {ptr:#08x}");
            }
            for (name, a) in header.array_ptrs() {
                println!("{name:<28} at {:#08x} count {}", a.ptr, a.count);
            }
            let [min_x, min_z, cell_x, cell_z] = header.bounds;
            let [sub_x, sub_z] = header.grid_subdivisions;
            println!(
                "{:<28} min ({min_x}, {min_z}) cell ({cell_x}, {cell_z}) grid {sub_x}x{sub_z}",
                "bounds_xz"
            );
        }
        Cmd::Test {
            op:
                TestOp::Course {
                    iso,
                    course,
                    expect_coli,
                    baseline_coli,
                    expect_track_length,
                    template,
                    dolphin,
                    racers,
                    boot_timeout_secs,
                    dump_mem1,
                    race_settle_secs,
                    motion_secs,
                    motion_sample_ms,
                },
        } => {
            let slot = gx_track::CourseSlot::new(course)?;
            let dolphin = resolve_executable(&dolphin)
                .with_context(|| format!("Dolphin executable {}", dolphin.display()))?;
            let run = gx_test::run::DolphinRun {
                dolphin,
                template,
                iso,
                boot_timeout: std::time::Duration::from_secs(boot_timeout_secs),
                dump_mem1,
            };
            run.validate()?;
            let spec = gx_test::smoke::SmokeSpec {
                course: slot.get(),
                expect_coli: expect_coli.as_deref().map(read).transpose()?,
                baseline_coli: baseline_coli.as_deref().map(read).transpose()?,
                expect_track_length,
                racers,
                min_travel: 1.0,
                timing: {
                    let mut timing = gx_test::smoke::Timing::default();
                    let secs = |value: f64| {
                        std::time::Duration::try_from_secs_f64(value)
                            .map_err(|error| anyhow::anyhow!("invalid duration {value}: {error}"))
                    };
                    if let Some(value) = race_settle_secs {
                        timing.race_settle = secs(value)?;
                    }
                    if let Some(value) = motion_secs {
                        timing.motion_window = secs(value)?;
                    }
                    if let Some(value) = motion_sample_ms {
                        anyhow::ensure!(value > 0, "--motion-sample-ms must be positive");
                        timing.motion_sample = std::time::Duration::from_millis(value);
                    }
                    timing
                },
            };
            let report = run.run(&spec)?;
            println!("{}", serde_json::to_string_pretty(&report)?);
            if !report.passed {
                anyhow::bail!("course smoke test failed");
            }
        }
        Cmd::Test {
            op: TestOp::RaceCompletion { telemetry, stage },
        } => {
            let frames = read_racer_frames(&telemetry)?;
            let evidence = gx_test::telemetry::race_completion_evidence(&frames, stage)?;
            println!("{}", serde_json::to_string_pretty(&evidence)?);
        }
        Cmd::Test {
            op:
                TestOp::NaturalLap {
                    telemetry,
                    expect_track_length,
                    stage,
                },
        } => {
            let input = fs::read_to_string(&telemetry)
                .with_context(|| format!("reading telemetry {}", telemetry.display()))?;
            let mut frames = Vec::new();
            for (line, text) in input.lines().enumerate() {
                if text.trim().is_empty() {
                    continue;
                }
                frames.push(
                    serde_json::from_str::<gx_test::telemetry::RacerFrame>(text).with_context(
                        || {
                            format!(
                                "parsing telemetry {} line {}",
                                telemetry.display(),
                                line + 1
                            )
                        },
                    )?,
                );
            }
            let evidence =
                gx_test::telemetry::natural_lap_evidence(&frames, expect_track_length, stage)?;
            println!("{}", serde_json::to_string_pretty(&evidence)?);
        }
        Cmd::Project { op } => match op {
            ProjectOp::ImportIso {
                iso,
                project_dir,
                slot,
            } => {
                ProjectFolder::import_iso(&iso, &project_dir, slot)
                    .with_context(|| format!("importing slot {slot} from {}", iso.display()))?;
            }
            ProjectOp::PatchIso {
                iso,
                project_dir,
                output_iso,
                slot,
            } => {
                let project = load_project(&project_dir)?;
                let slot = match slot {
                    Some(slot) => gx_track::CourseSlot::new(slot)?,
                    None => project.target_slot,
                };
                project
                    .patch_iso_into_slot(&iso, &output_iso, slot)
                    .with_context(|| format!("patching {}", output_iso.display()))?;
            }
            ProjectOp::Import {
                source_dir,
                project_dir,
            } => {
                let project = load_project(&source_dir)?;
                project
                    .save(&project_dir)
                    .with_context(|| format!("saving project {}", project_dir.display()))?;
            }
            ProjectOp::TrackLength { project_dir, set } => {
                let mut project = load_project(&project_dir)?;
                match set {
                    None => println!("{}", project.coli.track_length_value()?),
                    Some(value) => {
                        project.coli.set_track_length_value(value)?;
                        project
                            .replace_existing(&project_dir)
                            .with_context(|| format!("saving project {}", project_dir.display()))?;
                    }
                }
            }
            ProjectOp::SurfaceArea {
                project_dir,
                index,
                set_start,
                set_end,
                set_lateral_start,
                set_lateral_end,
            } => {
                let mut project = load_project(&project_dir)?;
                let changed = set_start.is_some()
                    || set_end.is_some()
                    || set_lateral_start.is_some()
                    || set_lateral_end.is_some();
                if changed {
                    let mut areas = project.coli.surface_attribute_areas_mut()?;
                    if let Some(value) = set_start {
                        areas.set_start_distance(index, value)?;
                    }
                    if let Some(value) = set_end {
                        areas.set_end_distance(index, value)?;
                    }
                    if let Some(value) = set_lateral_start {
                        areas.set_lateral_start(index, value)?;
                    }
                    if let Some(value) = set_lateral_end {
                        areas.set_lateral_end(index, value)?;
                    }
                }
                if changed {
                    project
                        .replace_existing(&project_dir)
                        .with_context(|| format!("saving project {}", project_dir.display()))?;
                }
                let area = project
                    .coli
                    .surface_attribute_area(index)?
                    .ok_or_else(|| anyhow::anyhow!("surface attribute area {index} out of bounds"))?;
                println!(
                    "index={} start_distance={} end_distance={} lateral_start={} lateral_end={} surface_type={} branch={} sentinel={}",
                    index,
                    area.start_distance(),
                    area.end_distance(),
                    area.lateral_start(),
                    area.lateral_end(),
                    area.surface_type(),
                    area.branch(),
                    area.is_sentinel(),
                );
            }
            ProjectOp::CheckpointPosition {
                project_dir,
                node_index,
                checkpoint_index,
                plane,
                x,
                y,
                z,
            } => {
                let mut project = load_project(&project_dir)?;
                project.set_checkpoint_plane_position(
                    node_index,
                    checkpoint_index,
                    plane.into(),
                    [x, y, z],
                )?;
                project
                    .replace_existing(&project_dir)
                    .with_context(|| format!("saving project {}", project_dir.display()))?;
                println!(
                    "node={} checkpoint={} plane={:?} position=[{x}, {y}, {z}]",
                    node_index, checkpoint_index, plane
                );
            }
            ProjectOp::RecompileCheckpoints { project_dir } => {
                let mut project = load_project(&project_dir)?;
                let rewritten = project.recompile_checkpoints()?;
                project
                    .replace_existing(&project_dir)
                    .with_context(|| format!("saving project {}", project_dir.display()))?;
                println!("recompiled {rewritten} checkpoint records");
            }
            ProjectOp::CurveKeyframe {
                project_dir,
                node,
                channel,
                index,
                set,
            } => {
                let channel_index = gx_formats::coli_layout::CURVE_CHANNELS
                    .iter()
                    .position(|name| *name == channel)
                    .ok_or_else(|| anyhow::anyhow!("unknown curve channel {channel}"))?;
                let mut project = load_project(&project_dir)?;
                if let Some(value) = set {
                    project.set_curve_keyframe_value(node, channel_index, index, value)?;
                    project
                        .replace_existing(&project_dir)
                        .with_context(|| format!("saving project {}", project_dir.display()))?;
                }
                let keyframe = gx_formats::coli_layout::curve_keyframe(
                    project.coli.bytes(),
                    node,
                    channel_index,
                    index,
                )?;
                println!(
                    "node={node} channel={channel} index={index} offset={:#x} interpolation={} time={} value={} tangent_in={} tangent_out={}",
                    keyframe.offset,
                    keyframe.interpolation,
                    keyframe.time,
                    keyframe.value,
                    keyframe.tangent_in,
                    keyframe.tangent_out
                );
            }
            ProjectOp::AppendTrack { project_dir, scrub } => {
                let mut project = load_project(&project_dir)?;
                let before = project.coli.bytes().len();
                project.append_track_graph(scrub)?;
                project
                    .replace_existing(&project_dir)
                    .with_context(|| format!("saving project {}", project_dir.display()))?;
                println!(
                    "coli {before:#x} -> {:#x} bytes (track graph appended, scrub={scrub})",
                    project.coli.bytes().len()
                );
            }
            ProjectOp::ReimportTrack { project_dir } => {
                let mut project = load_project(&project_dir)?;
                let before = project.coli.bytes().len();
                let graph = project.reimport_track_graph()?;
                project
                    .replace_existing(&project_dir)
                    .with_context(|| format!("saving project {}", project_dir.display()))?;
                let records: usize = graph.nodes.iter().map(|n| n.checkpoints.len()).sum();
                println!(
                    "coli {before:#x} -> {:#x} bytes: {} nodes, {records} checkpoint records, {} root trees rewritten",
                    project.coli.bytes().len(),
                    graph.nodes.len(),
                    graph.roots.len()
                );
            }
            ProjectOp::CaptureDesign { iso, stage, at, name } => {
                let (design, notes) = gx_project::designs::capture(&iso, stage, at, &name)?;
                for note in notes {
                    eprintln!("note: {note}");
                }
                println!("{}", serde_json::to_string_pretty(&design)?);
            }
            ProjectOp::DumpTrack { project_dir } => {
                let project = load_project(&project_dir)?;
                print!("{}", project.describe_track_graph()?);
            }
            ProjectOp::Refit { project_dir, spacing, fresh, out } => {
                let project = load_project(&project_dir)?;
                let lens = match project.stored_lens()? {
                    Some(lens) if !fresh => lens,
                    _ => project.fitted_lens(spacing)?,
                };
                let json = serde_json::to_string_pretty(&lens)?;
                match out {
                    Some(path) => std::fs::write(&path, json + "\n").with_context(|| format!("writing {}", path.display()))?,
                    None => println!("{json}"),
                }
            }
            ProjectOp::Scenery { op } => scenery_op(op)?,
            ProjectOp::ApplyRefit { project_dir, lens, allow_stale_records } => {
                let text = std::fs::read_to_string(&lens).with_context(|| format!("reading lens {}", lens.display()))?;
                let lens: gx_track::refit::Lens = serde_json::from_str(&text).context("parsing the lens (from `gx project refit`)")?;
                let mut project = load_project(&project_dir)?;
                let lens_report = project.apply_lens(&lens, gx_track::edit::EditOptions { allow_stale: allow_stale_records })?;
                let gx_project::TrackEditReport { edit: report, scenery } = lens_report.track;
                project
                    .replace_existing(&project_dir)
                    .with_context(|| format!("saving project {}", project_dir.display()))?;
                println!(
                    "refit: roots {:?}; {} records recompiled, {} left stale; track length {} -> {}",
                    report.roots_touched, report.records_recompiled, report.records_stale, report.track_length_before, report.track_length_after
                );
                println!(
                    "scenery followed: {} models ({} vertices), {} objects, {} collision polygons",
                    scenery.models.len(),
                    scenery.vertices,
                    scenery.objects.len(),
                    scenery.polygons
                );
                for (model, reason) in &scenery.skipped {
                    println!("  left in place: {model} ({reason})");
                }
                let [kept, free, moved] = lens_report.roots;
                println!("roots bent: {kept} keeping rz, {free} with all angles, {moved} by position only");
                println!(
                    "minimap: {} textures redrawn; course-select preview: {} vertices moved",
                    lens_report.minimap_textures, lens_report.preview_vertices
                );
                if let Some(why) = &lens_report.minimap_kept {
                    println!("  retail minimap kept: {why}");
                }
                if lens_report.unfollowed_turn > 0.5 {
                    println!("warning: the road could not take {:.1} degrees of the bend (it keeps its retail angle there)", lens_report.unfollowed_turn);
                }
                for (from, to) in &lens_report.folds {
                    println!("warning: the road turns tighter than half its width at lap {from:.0}..{to:.0}: its inside edge folds over (spread the move over more points)");
                }
            }
            ProjectOp::EditTrack { project_dir, edit, allow_stale_records } => {
                let text = if edit.trim_start().starts_with(['[', '{']) {
                    edit
                } else {
                    std::fs::read_to_string(&edit).with_context(|| format!("reading edit file {edit}"))?
                };
                let ops: Vec<gx_track::edit::EditOp> = serde_json::from_str(&text).context("parsing the edit list (a JSON array of ops)")?;
                let mut project = load_project(&project_dir)?;
                let gx_project::TrackEditReport { edit: report, scenery } =
                    project.edit_track_graph(&ops, gx_track::edit::EditOptions { allow_stale: allow_stale_records })?;
                project
                    .replace_existing(&project_dir)
                    .with_context(|| format!("saving project {}", project_dir.display()))?;
                println!(
                    "{} edits: roots {:?}; {} records recompiled, {} shifted, {} left stale; {} distances moved; grid rebuilt: {}; track length {} -> {}",
                    ops.len(),
                    report.roots_touched,
                    report.records_recompiled,
                    report.records_shifted,
                    report.records_stale,
                    report.records_redistanced,
                    report.grid_rebuilt,
                    report.track_length_before,
                    report.track_length_after
                );
                println!(
                    "scenery followed: {} models ({} vertices), {} objects, {} collision polygons{}{}",
                    scenery.models.len(),
                    scenery.vertices,
                    scenery.objects.len(),
                    scenery.polygons,
                    if scenery.static_rebuilt { " (surface grids rebuilt)" } else { "" },
                    if scenery.polygons_kept > 0 { format!("; {} polygons left in place (shape not valid after the edit)", scenery.polygons_kept) } else { String::new() }
                );
                if !scenery.models.is_empty() {
                    println!("  models: {}", scenery.models.join(", "));
                }
                for (model, reason) in &scenery.skipped {
                    println!("  left in place: {model} ({reason})");
                }
            }
            ProjectOp::GenerateLoop {
                project_dir,
                straight,
                radius,
                height,
                width,
                nodes,
                hill,
                hills,
                bank,
                twist,
                visuals,
            } => {
                let params = gx_track::generate::LoopParams { straight, radius, height, width, nodes, hill, hills, bank, twist };
                let track = params.stadium()?;
                apply_generated_track(&project_dir, &track, &Default::default(), visuals, Default::default(), None, None)?;
            }
            ProjectOp::GenerateLayout { project_dir, layout, slot, fit_minimap, shape, radius, centreline, road_texture, barrier_texture, retail_iso, visuals } => {
                let layout_dir = layout.parent().map(Path::to_path_buf).filter(|p| !p.as_os_str().is_empty()).unwrap_or_else(|| PathBuf::from("."));
                let text = std::fs::read_to_string(&layout).with_context(|| format!("reading {}", layout.display()))?;
                let mut layout: gx_track::layout::Layout =
                    serde_json::from_str(&text).with_context(|| format!("parsing {}", layout.display()))?;
                // Hidden items (the editor's Hide) are kept in the file but not built.
                layout = layout.active();
                let mut custom = gx_project::CustomAssets::from_layout(&layout, &layout_dir)?;
                if let Some(path) = &road_texture {
                    custom.set_road_texture_file(path)?;
                }
                if let Some(path) = &barrier_texture {
                    custom.set_barrier_texture_file(path)?;
                }
                let slot = match slot {
                    Some(slot) => gx_track::CourseSlot::new(slot)?,
                    None => load_project(&project_dir)?.target_slot,
                };
                if let Some(limit) = gx_project::max_generated_nodes(slot) {
                    layout.max_nodes = Some(layout.max_nodes.map_or(limit, |own| own.min(limit)));
                }
                layout.check_grid_start()?;
                if layout.goal.is_some() || layout.goal_road().is_some() {
                    anyhow::bail!("this command builds a plain lap, without the layout's goals: use `gx course-pack export` or the editor's Build");
                }
                // An incomplete track (open lap, extra roads) is raced with gaps.
                let (layout, notes) = layout.active().drivable()?;
                for note in notes {
                    eprintln!("note: {note}");
                }
                let shape = gx_track::generate::Shape::parse(&shape, radius)?;
                if shape != gx_track::generate::Shape::Road && !layout.sections.is_empty() {
                    anyhow::bail!("--shape shapes the whole lap; this layout has tube sections — use one or the other");
                }
                let track = layout.track()?.with_shape(shape)?;
                if let Some(path) = centreline.as_ref().filter(|path| path.exists()) {
                    anyhow::bail!("{} already exists; choose a new --centreline path", path.display());
                }
                if fit_minimap {
                    // The layout cannot move (see Layout::check_grid_start), so
                    // name the slots whose own camera already frames it.
                    let centreline = gx_track::minimap::centreline(&track);
                    let framing: Vec<_> = load_project(&project_dir)?
                        .minimap_cameras()?
                        .into_iter()
                        .filter(|(_, camera)| gx_track::minimap::frames(&centreline, camera))
                        .map(|(candidate, _)| candidate)
                        .collect();
                    if !framing.contains(&slot) {
                        anyhow::bail!(
                            "slot {}'s minimap camera does not frame this layout, and the layout cannot be shifted \
                             (the starting grid needs its start line at the origin); slots whose camera frames it: {}",
                            slot.get(),
                            if framing.is_empty() {
                                "none".to_owned()
                            } else {
                                framing.iter().map(|candidate| candidate.get().to_string()).collect::<Vec<_>>().join(", ")
                            }
                        );
                    }
                }
                apply_generated_track(&project_dir, &track, &layout.effects, visuals, custom, Some(slot), retail_iso.as_deref())?;
                if let Some(path) = &centreline {
                    let samples: Vec<serde_json::Value> = track
                        .road_samples()
                        .iter()
                        .map(|s| serde_json::json!({ "distance": s.distance, "centre": s.centre }))
                        .collect();
                    let mut file = std::fs::OpenOptions::new()
                        .write(true)
                        .create_new(true)
                        .open(path)
                        .with_context(|| format!("creating {}", path.display()))?;
                    std::io::Write::write_all(&mut file, serde_json::to_string(&samples)?.as_bytes())
                        .with_context(|| format!("writing {}", path.display()))?;
                }
            }
            ProjectOp::Objects { project_dir, model, move_to } => {
                let mut project = load_project(&project_dir)?;
                let objects = gx_formats::coli_layout::dynamic_objects(project.coli.bytes())?;
                let selected: Vec<_> = objects
                    .into_iter()
                    .filter(|object| model.as_ref().is_none_or(|m| object.models.iter().any(|name| name.contains(m.as_str()))))
                    .collect();
                for object in &selected {
                    println!(
                        "{} flags={:#010x} at=({}, {}, {}) models={}",
                        object.index,
                        object.flags,
                        object.translation[0],
                        object.translation[1],
                        object.translation[2],
                        object.models.join(",")
                    );
                }
                if let Some(target) = move_to {
                    let target: [f32; 3] = target
                        .try_into()
                        .map_err(|_| anyhow::anyhow!("--move-to takes exactly x,y,z"))?;
                    for object in &selected {
                        project.set_dynamic_object_translation(object.index, target)?;
                    }
                    project
                        .replace_existing(&project_dir)
                        .with_context(|| format!("saving project {}", project_dir.display()))?;
                    println!("moved {} objects to {target:?}", selected.len());
                }
            }
            ProjectOp::ColiGap { project_dir, gap } => {
                let mut project = load_project(&project_dir)?;
                let before = project.coli.bytes().len();
                project.insert_coli_gap(gap)?;
                project
                    .replace_existing(&project_dir)
                    .with_context(|| format!("saving project {}", project_dir.display()))?;
                println!(
                    "coli {before:#x} -> {:#x} bytes (gap {gap:#x} at header end)",
                    project.coli.bytes().len()
                );
            }
            ProjectOp::CheckpointGrid {
                project_dir,
                cell,
                set,
            } => {
                let mut project = load_project(&project_dir)?;
                if let Some(indices) = set {
                    project.set_checkpoint_grid_list(cell, &indices)?;
                    project
                        .replace_existing(&project_dir)
                        .with_context(|| format!("saving project {}", project_dir.display()))?;
                }
                let grid = project.coli.checkpoint_grid()?;
                let entry = grid.get(cell).ok_or_else(|| {
                    anyhow::anyhow!("checkpoint grid cell {cell} is null or out of range")
                })?;
                let indices: Vec<String> = entry.indices().map(|index| index.to_string()).collect();
                println!(
                    "cell={cell} offset={:#x} nodes={}",
                    entry.raw_offset(),
                    indices.join(",")
                );
            }
            ProjectOp::NodeInfo { project_dir, index } => {
                let project = load_project(&project_dir)?;
                let nodes = project.coli.track_nodes()?;
                let node = nodes
                    .get(index)
                    .ok_or_else(|| anyhow::anyhow!("track node {index} out of bounds"))?;
                let target_0x04 = project.coli.track_node_0x04_target_record_range(index)?;
                let target_0x08 = project.coli.track_node_0x08_target_range(index)?;
                let is_track = project.coli.track_node_0x08_is_track(index)?;
                let control_mask = project.coli.track_node_0x08_control_mask(index)?;
                let (connection, planes) = if node.checkpoint_count() == 0 {
                    (None, None)
                } else {
                    (
                        project
                            .coli
                            .track_node_0x04_checkpoint_connection_flags(index, 0)?,
                        project.coli.checkpoint_planes(index, 0)?,
                    )
                };
                println!(
                    "node_index={} checkpoint_count={} raw_0x04={:#x} raw_0x08={:#x} target_0x04={:?} target_0x08={:?} is_track={:?} control_mask={:?} checkpoint0_connection={:?}",
                    index,
                    node.checkpoint_count(),
                    node.raw_file_relative_reference_0x04(),
                    node.raw_file_relative_reference_0x08(),
                    target_0x04,
                    target_0x08,
                    is_track,
                    control_mask,
                    connection,
                );
                if let Some((start, end)) = planes {
                    for (label, plane) in [("start", start), ("end", end)] {
                        println!(
                            "  checkpoint0_plane_{label} position={:?} normal={:?} d={}",
                            plane.position, plane.normal, plane.d
                        );
                    }
                }
            }
            ProjectOp::Verify { project_dir } => {
                let report = ProjectFolder::verify(&project_dir)
                    .with_context(|| format!("verifying project {}", project_dir.display()))?;
                let valid = report.coli.matches
                    && report.assets.iter().all(|asset| asset.matches)
                    && report.coli_provenance_matches;
                println!("{}", serde_json::to_string_pretty(&report)?);
                if !valid {
                    anyhow::bail!("project verification failed");
                }
            }
            ProjectOp::Load { project_dir } => {
                let project = load_project(&project_dir)?;
                print_project_summary(&project_dir, &project);
            }
            ProjectOp::Save { project_dir } => {
                let project = load_project(&project_dir)?;
                project
                    .replace_existing(&project_dir)
                    .with_context(|| format!("saving project {}", project_dir.display()))?;
            }
        },
    }
    Ok(())
}

/// A path with a separator is used as given; a bare name is searched in PATH.
fn resolve_executable(name: &Path) -> Result<PathBuf> {
    if name.components().count() > 1 {
        return Ok(name.to_path_buf());
    }
    std::env::var_os("PATH")
        .into_iter()
        .flat_map(|paths| std::env::split_paths(&paths).collect::<Vec<_>>())
        .map(|dir| dir.join(name))
        .find(|candidate| candidate.is_file())
        .ok_or_else(|| anyhow::anyhow!("{} not found in PATH", name.display()))
}
