//! Goals elsewhere than the start line (`gx_track::goal`) and roads taken
//! from the game's courses, against the retail disc (skipped without
//! `GX_RETAIL_ISO`).

use gx_formats::coli_layout::{dynamic_objects, read_track_graph};
use gx_project::{ProjectFolder, TrackVisuals, TrackWorkspace};
use gx_track::CourseSlot;
use gx_track::courses::{CUPS, cup_courses};
use gx_track::goal::Goal;
use gx_track::layout::{Layout, LayoutPoint, Severity};
use std::path::{Path, PathBuf};

fn iso() -> Option<PathBuf> {
    let iso = std::env::var_os("GX_RETAIL_ISO").map(PathBuf::from);
    assert!(iso.is_some() || std::env::var("GX_REQUIRE_RETAIL").ok().as_deref() != Some("1"), "GX_RETAIL_ISO is required when GX_REQUIRE_RETAIL=1");
    iso
}

fn slot(stage: u8) -> CourseSlot {
    CourseSlot::new(stage.into()).unwrap()
}

fn start(iso: &Path, layout: &Layout) -> (tempfile::TempDir, TrackWorkspace) {
    let dir = tempfile::tempdir().unwrap();
    let workspace = TrackWorkspace::create(iso, &dir.path().join("track"), layout).unwrap();
    (dir, workspace)
}

fn build(workspace: &TrackWorkspace, layout: &Layout, into: u8, iso: &Path) -> ProjectFolder {
    let own = TrackVisuals { allow_over_budget: true, ..Default::default() };
    let plain = TrackVisuals { surface_art: Some(iso.to_owned()), allow_over_budget: true, ..TrackVisuals::course01_default() };
    workspace.generate(layout, slot(into), iso, if layout.is_course_road() { &own } else { &plain }).unwrap().0
}

fn word(record: &[u8], at: usize) -> f32 {
    f32::from_be_bytes(record[at..at + 4].try_into().unwrap())
}

/// The course is one way, its goal the last node, which is there twice.
fn ends_once(project: &ProjectFolder) -> f32 {
    let bytes = project.coli.bytes();
    assert_eq!(bytes[0x7d], 1, "open");
    let graph = read_track_graph(bytes).unwrap();
    let last = graph.nodes.last().unwrap().checkpoints[0];
    assert!((word(&last, 0x44) - graph.track_length).abs() < 0.5);
    assert!(graph.nodes[..graph.nodes.len() - 1].iter().any(|n| (word(&n.checkpoints[0], 0x44) - graph.track_length).abs() < 0.5), "the road leads to it");
    assert!(dynamic_objects(bytes).unwrap().iter().any(|o| o.models.iter().any(|m| m == "GXF_GOAL")), "a line is drawn");
    graph.track_length
}

#[test]
fn an_in_game_course_gets_another_goal_and_keeps_the_rest() {
    let Some(iso) = iso() else { return };
    let mut layout = gx_project::course::layout_of(&iso, 7).unwrap();
    let (_dir, workspace) = start(&iso, &layout);
    let plain = build(&workspace, &layout, 7, &iso);
    layout.goal = Some(Goal::Line { at: 6000.0 });
    let project = build(&workspace, &layout, 7, &iso);
    assert!((ends_once(&project) - 6000.0).abs() < 1.0);
    let (was, now) = (dynamic_objects(plain.coli.bytes()).unwrap(), dynamic_objects(project.coli.bytes()).unwrap());
    assert_eq!(now.len(), was.len() + 1);
    assert!(was.iter().zip(&now).all(|(a, b)| a.models == b.models && a.flags == b.flags));
    // The racers are led along the road up to the goal.
    let line = |p: &ProjectFolder| p.assets.iter().find(|a| a.name == "enemy_line/line07.bin").map(|a| a.bytes.clone());
    assert!(line(&project).is_some_and(|l| l.len() == 2048) && line(&project) != line(&plain));
    // The same with normal points: the course's own road, and the goal on it.
    let (mut converted, _) = gx_project::course::convert(&layout, &workspace.template().unwrap()).unwrap();
    assert!(matches!(converted.goal, Some(Goal::Line { .. })), "the goal is still there: {:?}", converted.goal);
    converted.goal = Some(Goal::Line { at: 6000.0 });
    let project = build(&workspace, &converted, 7, &iso);
    ends_once(&project);
    // Where it lies says more than its distance, for the course counts its
    // own; and with no more nodes to be had it is at the nearest node's end.
    let there = converted.track().unwrap().centre_positions(&[6000.0])[0];
    let last = read_track_graph(project.coli.bytes()).unwrap().nodes.last().unwrap().checkpoints[0];
    let off = (word(&last, 0x34) - there[0]).hypot(word(&last, 0x3c) - there[2]);
    assert!(off < 40.0, "{off} away");
}

#[test]
fn a_road_that_leaves_an_in_game_course_ends_the_race() {
    let Some(iso) = iso() else { return };
    let layout = gx_project::course::layout_of(&iso, 7).unwrap();
    let (_dir, workspace) = start(&iso, &layout);
    let (mut converted, _) = gx_project::course::convert(&layout, &workspace.template().unwrap()).unwrap();
    // Below the straight after the start.
    let road = (0..6).map(|k| LayoutPoint { x: 0.0, y: converted.points[0].y - 40.0, z: -500.0 - 200.0 * k as f32, bank: 0.0, width: None, pitch: None, turn: None }).collect();
    converted.add_road(road).unwrap();
    converted.roads[0].goal = true;
    let errors: Vec<_> = converted.validate(None).0.into_iter().filter(|i| i.severity == Severity::Error).collect();
    assert!(errors.is_empty(), "{errors:?}");
    // (It fits course 7's own slot; one with less room says so.)
    let room = gx_project::max_generated_nodes(slot(7)).unwrap();
    assert!(!converted.validate(Some(room)).0.iter().any(|i| i.severity == Severity::Error));
    let few = converted.validate(Some(2)).0;
    assert!(few.iter().any(|i| i.message.contains("Choose another slot")), "{few:?}");
    ends_once(&build(&workspace, &converted, 5, &iso));
}

/// The computer's racers steer for the boost pads and recover lanes in a list
/// of their own: this track's, not those of the course its files come from.
#[test]
fn the_racers_of_a_track_from_nothing_know_its_own_pads() {
    let Some(iso) = iso() else { return };
    let mut plain = Layout::bare([[0.0, 0.0], [0.0, -600.0], [600.0, -600.0], [600.0, 0.0]].map(|[x, z]| LayoutPoint { x, y: 0.0, z, bank: 0.0, width: None, pitch: None, turn: None }).to_vec(), 90.0);
    let zones = |layout: &Layout| {
        let (_dir, workspace) = start(&iso, layout);
        let project = build(&workspace, layout, 9, &iso);
        project.coli.validate_bounds().unwrap();
        gx_formats::coli_layout::cpu_zones(project.coli.bytes()).unwrap()
    };
    assert!(zones(&plain).is_empty(), "nothing lies on it");
    plain.effects.dash.push(gx_track::generate::DashPlate { at: 300.0, lateral: 0.0, length: 30.0, width: 20.0, hidden: false });
    let own = zones(&plain);
    assert_eq!(own.len(), 1);
    assert_eq!((own[0][..4].to_vec(), own[0][16]), (285.0f32.to_be_bytes().to_vec(), 3));
}

#[test]
fn the_road_of_every_race_course_goes_into_a_track_of_ones_own() {
    let Some(iso) = iso() else { return };
    let courses: Vec<u8> = CUPS.iter().flat_map(|cup| cup_courses(cup)).map(|c| c.0).collect();
    let next = std::sync::atomic::AtomicUsize::new(0);
    let plain = gx_track::layout::Layout::bare([[0.0, 0.0], [0.0, -600.0], [600.0, -600.0], [600.0, 0.0]].map(|[x, z]| LayoutPoint { x, y: 0.0, z, bank: 0.0, width: None, pitch: None, turn: None }).to_vec(), 90.0);
    let (_dir, workspace) = start(&iso, &plain);
    std::thread::scope(|scope| {
        for _ in 0..6 {
            scope.spawn(|| {
                while let Some(&stage) = courses.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
                    let (mut road, _) = gx_project::course::road_of(&iso, stage).unwrap();
                    let coli = gx_formats::lz::decompress(&gx_formats::disc::Disc::open(&iso).unwrap().read_raw(format!("stage/COLI_COURSE{stage:02}.lz").as_bytes()).unwrap()).unwrap();
                    let own = read_track_graph(&coli).unwrap().nodes.len();
                    road.course = None;
                    road.atmosphere = Default::default();
                    // The limit of the slot it came from is not this track's:
                    // the game follows a road by its nodes.
                    let nodes = road.capped(gx_project::max_generated_nodes(slot(9))).track().unwrap().times.len() - 1;
                    assert!(nodes * 100 >= own * 95, "course {stage}: {nodes} nodes, and the course has {own}");
                    let errors: Vec<_> = road.validate(None).0.into_iter().filter(|i| i.severity == Severity::Error).collect();
                    assert!(errors.is_empty(), "course {stage}: {errors:?}");
                    // Building them all takes long: each kind of road once.
                    if [1, 13, 25, 45].contains(&stage) {
                        let project = build(&workspace, &road, 1, &iso);
                        assert_eq!(project.coli.bytes()[0x7d], 0, "course {stage}");
                        project.coli.validate_bounds().unwrap();
                    }
                }
            });
        }
    });
}

/// Where a course's roads part, each other one of an imported road lies as
/// the course's does and never turns over.
#[test]
fn an_imported_roads_other_roads_lie_as_the_courses_do() {
    let Some(iso) = iso() else { return };
    let courses: Vec<u8> = CUPS.iter().flat_map(|cup| cup_courses(cup)).map(|c| c.0).collect();
    let next = std::sync::atomic::AtomicUsize::new(0);
    let bad = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(|| {
                while let Some(&stage) = courses.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
                    let coli = gx_formats::lz::decompress(&gx_formats::disc::Disc::open(&iso).unwrap().read_raw(format!("stage/COLI_COURSE{stage:02}.lz").as_bytes()).unwrap()).unwrap();
                    let graph = read_track_graph(&coli).unwrap();
                    let second = gx_track::convert::other_roads(&graph, 10.0).unwrap();
                    let (mut road, left) = gx_project::course::road_of(&iso, stage).unwrap();
                    road.course = None;
                    let track = road.track().unwrap();
                    // (On 3, 21 and 27 it never joins the first: solid ground.)
                    let loose = match stage { 3 | 27 => 1, 21 => 6, _ => 0 };
                    if (road.branches.len(), road.roads.len()) != (second.len() - loose, loose) || left.iter().any(|l| l.starts_with("the second road") || l.starts_with("the third road")) {
                        bad.lock().unwrap().push(format!("course {stage}: {} of {} second roads and {} loose ones, left out: {left:?}", road.branches.len(), second.len(), road.roads.len()));
                    }
                    for (index, own) in road.roads.iter().enumerate() {
                        // Its points lie on what the course has beside its first road,
                        // straight from node to node.
                        let at = |r: &[u8], from: usize| -> [f64; 3] { std::array::from_fn(|k| f64::from(f32::from_be_bytes(r[from + 4 * k..from + 4 * k + 4].try_into().unwrap()))) };
                        let beside: Vec<_> = graph.nodes.iter().flat_map(|node| node.checkpoints.iter().skip(1)).map(|r| (at(&r[..], 0x18), at(&r[..], 0x34))).collect();
                        let to_road = |p: [f64; 3]| {
                            let dot = |a: [f64; 3], b: [f64; 3]| (0..3).map(|k| a[k] * b[k]).sum::<f64>();
                            let sub = |a: [f64; 3], b: [f64; 3]| -> [f64; 3] { std::array::from_fn(|k| a[k] - b[k]) };
                            beside.iter().map(|&(a, b)| {
                                let way = sub(b, a);
                                let u = (dot(sub(p, a), way) / dot(way, way).max(1e-9)).clamp(0.0, 1.0);
                                let d = sub(p, std::array::from_fn(|k| a[k] + way[k] * u));
                                dot(d, d).sqrt()
                            }).fold(f64::MAX, f64::min)
                        };
                        let off = own.points.iter().map(|p| to_road([p.x.into(), p.y.into(), p.z.into()])).fold(0.0, f64::max);
                        if !own.ground || off > 16.0 {
                            bad.lock().unwrap().push(format!("course {stage}, loose road {index}: {off:.1} units off, ground {}", own.ground));
                        }
                    }
                    for index in 0..road.branches.len() {
                        let route = track.route_sampler(index).unwrap();
                        let ours: Vec<_> = (0..(route.length() / 4.0) as u32).filter_map(|k| Some((route.cross_section(k as f32 * 4.0)?, route.frame(k as f32 * 4.0, 0.0)?))).collect();
                        let angle = |a: [f64; 3], b: [f64; 3]| {
                            let dot = |a: [f64; 3], b: [f64; 3]| (0..3).map(|k| a[k] * b[k]).sum::<f64>();
                            (dot(a, b) / (dot(a, a) * dot(b, b)).sqrt()).clamp(-1.0, 1.0).acos().to_degrees()
                        };
                        let turn = ours.windows(2).map(|w| angle(w[0].0.up.map(f64::from), w[1].0.up.map(f64::from))).fold(0.0, f64::max);
                        // The course's road that lies nearest all along it.
                        let away = |f: &gx_track::warp::Frame| ours.iter().map(|c| ((0..3).map(|k| (f64::from(c.1.position[k]) - f.origin[k]).powi(2)).sum::<f64>().sqrt(), &c.0)).min_by(|a, b| a.0.total_cmp(&b.0)).unwrap();
                        let (off, tilt) = second
                            .iter()
                            .map(|(_, _, frames)| {
                                let ends = (frames.len() / 5).min(40);
                                frames[ends..frames.len() - ends].iter().fold((0.0f64, 0.0f64), |worst, f| {
                                    let (off, c) = away(f);
                                    let t = c.forward.map(f64::from);
                                    let along: f64 = (0..3).map(|k| f.right[k] * t[k]).sum();
                                    let tilt = angle(c.right.map(f64::from), std::array::from_fn(|k| f.right[k] - along * t[k]));
                                    (worst.0.max(off), worst.1.max(tilt))
                                })
                            })
                            .min_by(|a, b| a.0.total_cmp(&b.0))
                            .unwrap();
                        // (Where the roads part the second stays in the plane of the first.)
                        // (24's rolls fast on a steep drop just after a jump: a little late there.)
                        let most = if stage == 24 { 16.0 } else { 12.0 };
                        if off > 16.0 || tilt > most || turn > 12.0 {
                            bad.lock().unwrap().push(format!("course {stage}, road {index}: {off:.1} units and {tilt:.0} degrees off, turns {turn:.0} degrees in 4 units"));
                        }
                    }
                }
            });
        }
    });
    let mut bad = bad.into_inner().unwrap();
    bad.sort();
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}
