//! Roads laid as solid ground, on a course of the retail disc (skipped
//! without `GX_RETAIL_ISO`).

use gx_formats::coli_layout::{TrackSegment, read_track_graph, static_polygons};
use gx_project::{TrackVisuals, TrackWorkspace};
use gx_track::CourseSlot;
use gx_track::layout::{Layout, LayoutPoint, Severity};
use std::path::PathBuf;

mod floor;
use floor::take_floor;

fn iso() -> Option<PathBuf> {
    let iso = std::env::var_os("GX_RETAIL_ISO").map(PathBuf::from);
    assert!(iso.is_some() || std::env::var("GX_REQUIRE_RETAIL").ok().as_deref() != Some("1"), "GX_RETAIL_ISO is required when GX_REQUIRE_RETAIL=1");
    iso
}

/// Ground beside an in-game course's road: the course keeps its own road but
/// where the rails open, the ground is in the fixed collision, and the height
/// at which a machine is out lies below it.
#[test]
fn a_course_keeps_its_road_beside_ground() {
    let Some(iso) = iso() else { return };
    let slot = CourseSlot::new(7).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let workspace = TrackWorkspace::create_from_course(&iso, &dir.path().join("track"), 7).unwrap();
    let (converted, _) = gx_project::course::convert(&workspace.load_layout().unwrap(), &workspace.template().unwrap()).unwrap();
    let visuals = TrackVisuals { allow_over_budget: true, ..Default::default() };
    let build = |layout: &Layout| workspace.generate(layout, slot, &iso, &visuals).unwrap().0.coli.bytes().to_vec();
    let before = build(&converted);
    let was = read_track_graph(&before).unwrap();

    // From the right edge of the straight after the start, down and away.
    let edge = converted.track().unwrap().surface_sampler().cross_section(300.0).unwrap();
    let mut with = converted.clone();
    let points = (0..5).map(|k| {
        let k = k as f32;
        let p: [f32; 3] = std::array::from_fn(|i| edge.centre[i] + edge.right[i] * (edge.half_width + 150.0 * k));
        LayoutPoint { x: p[0], y: p[1] - 100.0 * k, z: p[2], bank: 0.0, width: None, pitch: None, turn: None }
    });
    with.add_road(points.collect()).unwrap();
    with.roads[0].ground = true;
    let errors: Vec<_> = with.validate(None).0.into_iter().filter(|i| i.severity == Severity::Error).collect();
    assert!(errors.is_empty(), "{errors:?}");
    let after = build(&with);
    let now = read_track_graph(&after).unwrap();
    // (Near the ground they have the piece to hover over it as well.)
    let bare = |root: &TrackSegment| {
        let mut root = root.clone();
        let hung = take_floor(&mut root);
        (root, hung)
    };
    let own: Vec<bool> = now.nodes.iter().map(|node| bare(&now.roots[node.root])).filter(|(root, _)| was.roots.contains(root)).map(|(_, hung)| hung).collect();
    let (count, hung) = (own.len(), own.iter().filter(|hung| **hung).count());
    assert!(count * 10 >= was.nodes.len() * 8 && count < now.nodes.len(), "{count} of {} nodes are its own, the course has {}", now.nodes.len(), was.nodes.len());
    assert!(hung > 3 && hung < count / 2, "{hung} of its own {count} nodes, those near the ground, have the piece");
    let polygons = |bytes: &[u8]| static_polygons(bytes).unwrap().1.len();
    assert!(polygons(&after) > polygons(&before));
    let lowest = with.roads[0].points[4].y;
    let word = |at: usize| u32::from_be_bytes(after[at..at + 4].try_into().unwrap());
    let floor = f32::from_bits(word(word(0x24) as usize));
    // (The game puts a machine out 900 below it.)
    assert!(floor - 900.0 < lowest - 100.0, "out at {floor}, the ground goes down to {lowest}");
}

/// Ground that touches nothing, beside a course's fork: all of the road stays
/// the course's own, with the piece to hover over under its two roads as well.
#[test]
fn ground_beside_a_courses_fork_is_hovered_over_too() {
    let Some(iso) = iso() else { return };
    let dir = tempfile::tempdir().unwrap();
    let workspace = TrackWorkspace::create_from_course(&iso, &dir.path().join("track"), 16).unwrap();
    let (mut layout, _) = gx_project::course::convert(&workspace.load_layout().unwrap(), &workspace.template().unwrap()).unwrap();
    let fork = layout.branches[0].clone();
    let edge = layout.track().unwrap().surface_sampler().cross_section((fork.from + fork.to) / 2.0).unwrap();
    let points = (0..3).map(|k| LayoutPoint { x: edge.centre[0] + 100.0 * k as f32, y: edge.centre[1] - 400.0, z: edge.centre[2], bank: 0.0, width: None, pitch: None, turn: None });
    layout.add_road(points.collect()).unwrap();
    layout.roads.last_mut().unwrap().ground = true;
    let visuals = TrackVisuals { allow_over_budget: true, ..Default::default() };
    let coli = workspace.generate(&layout, CourseSlot::new(16).unwrap(), &iso, &visuals).unwrap().0.coli;
    let graph = read_track_graph(coli.bytes()).unwrap();
    let forks = graph.nodes.iter().filter(|node| {
        let mut root = graph.roots[node.root].clone();
        let mut at = &root;
        while let [only] = at.children.as_slice() {
            at = only;
        }
        at.children.len() == 3 && take_floor(&mut root)
    });
    assert!(forks.count() > 3);
}

/// A road that moves and a platform: each is a static record of its own with
/// its collision, its curves and a model that is in the stage's file.
#[test]
fn moving_ground_is_built_as_parts_of_their_own() {
    let Some(iso) = iso() else { return };
    let slot = CourseSlot::new(7).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let workspace = TrackWorkspace::create_from_course(&iso, &dir.path().join("track"), 7).unwrap();
    let (mut layout, _) = gx_project::course::convert(&workspace.load_layout().unwrap(), &workspace.template().unwrap()).unwrap();
    let visuals = TrackVisuals { allow_over_budget: true, ..TrackVisuals::course01_default() };
    let build = |layout: &Layout| workspace.generate(layout, slot, &iso, &visuals).unwrap().0;
    let before = build(&layout);
    let edge = layout.track().unwrap().surface_sampler().cross_section(300.0).unwrap();
    let place = |out: f32| -> [f32; 3] { std::array::from_fn(|i| edge.centre[i] + edge.right[i] * (edge.half_width + out)) };
    let points = (0..5).map(|k| {
        let p = place(40.0 + 150.0 * k as f32);
        LayoutPoint { x: p[0], y: p[1], z: p[2], bank: 0.0, width: None, pitch: None, turn: None }
    });
    layout.add_road(points.collect()).unwrap();
    layout.roads[0].ground = true;
    layout.roads[0].motion = Some(gx_track::motion::Motion { travel: [0.0, 60.0, 0.0], ..Default::default() });
    layout.studio.moving_cells.push(gx_track::stage_studio::MovingCellDef {
        name: "Lift".into(),
        position: place(1000.0),
        amplitude: [0.0, 30.0, 0.0],
        period_frames: 240.0,
        rot_deg_per_sec: [0.0, 90.0, 0.0],
        no_repeat: false,
        size: gx_track::stage_studio::platform_size(),
    });
    let errors: Vec<_> = layout.validate(None).0.into_iter().filter(|i| i.severity == Severity::Error).collect();
    assert!(errors.is_empty(), "{errors:?}");
    let after = build(&layout);
    let (was, now) = (before.coli.bytes(), after.coli.bytes());
    let word = |bytes: &[u8], at: usize| u32::from_be_bytes(bytes[at..at + 4].try_into().unwrap()) as usize;
    assert_eq!((word(was, 0x18), word(now, 0x18)), (1, 3));
    after.coli.validate_bounds().unwrap();
    // What lies still is as it was.
    let polygons = |bytes: &[u8]| static_polygons(bytes).unwrap().1.into_iter().map(|p| p.vertices).collect::<Vec<_>>();
    assert_eq!(polygons(now), polygons(was));
    let disc = gx_formats::disc::Disc::open(&iso).unwrap();
    let files = after.course_files(&disc, slot).unwrap();
    let stage = files.iter().find(|(name, _)| name == "stage/st07.gma.lz").unwrap();
    let models: Vec<String> = gx_formats::gma::named_models(&stage.1).unwrap().into_iter().map(|m| m.0).collect();
    for i in 0..2 {
        let record = word(now, 0x1c) + 0x4b0 * (i + 1);
        let (anim, model) = (word(now, record + 0x14), word(now, word(now, word(now, record + 0xe0)) + 8));
        assert!((0..6).all(|k| word(now, anim + 8 * k) >= 2), "part {i} has six curves");
        let name = word(now, model + 4);
        let name = std::str::from_utf8(&now[name..name + now[name..].iter().position(|b| *b == 0).unwrap()]).unwrap();
        assert!(models.iter().any(|m| m == name), "{name} is in the stage");
    }
}
