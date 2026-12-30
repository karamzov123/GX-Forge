//! Tracks that begin as an in-game course (`gx_track::course`), against the
//! retail disc (skipped without `GX_RETAIL_ISO`).

use gx_formats::coli_layout::{dynamic_objects, read_track_graph};
use gx_formats::{disc::Disc, gma, lz};
use gx_project::{ProjectFolder, TrackVisuals, TrackWorkspace};
use gx_track::CourseSlot;
use gx_track::course::ObjectChange;
use gx_track::courses::{CUPS, cup_courses};
use gx_track::layout::Layout;
use std::path::PathBuf;

mod floor;

fn iso() -> Option<PathBuf> {
    let iso = std::env::var_os("GX_RETAIL_ISO").map(PathBuf::from);
    assert!(iso.is_some() || std::env::var("GX_REQUIRE_RETAIL").ok().as_deref() != Some("1"), "GX_RETAIL_ISO is required when GX_REQUIRE_RETAIL=1");
    iso
}

fn slot(stage: u8) -> CourseSlot {
    CourseSlot::new(stage.into()).unwrap()
}

/// Course `stage` as a track in a folder of its own.
fn start(iso: &std::path::Path, stage: u8) -> (tempfile::TempDir, TrackWorkspace, Layout) {
    let dir = tempfile::tempdir().unwrap();
    let workspace = TrackWorkspace::create_from_course(iso, &dir.path().join("track"), stage).unwrap();
    let layout = workspace.load_layout().unwrap();
    (dir, workspace, layout)
}

fn build(workspace: &TrackWorkspace, layout: &Layout, into: u8, iso: &std::path::Path) -> Result<ProjectFolder, gx_project::ProjectError> {
    let visuals = TrackVisuals { allow_over_budget: true, ..Default::default() };
    workspace.generate(layout, slot(into), iso, &visuals).map(|built| built.0)
}

#[test]
fn every_race_course_untouched_builds_the_discs_own_files() {
    let Some(iso) = iso() else { return };
    let courses: Vec<u8> = CUPS.iter().flat_map(|cup| cup_courses(cup)).map(|c| c.0).collect();
    assert_eq!(courses.len(), 26);
    std::thread::scope(|scope| {
        for lane in courses.chunks(9) {
            let iso = &iso;
            scope.spawn(move || {
                for &stage in lane {
                    let (_dir, workspace, layout) = start(iso, stage);
                    let project = build(&workspace, &layout, stage, iso).unwrap();
                    let changed: Vec<String> = project.course_files(&Disc::open(iso).unwrap(), slot(stage)).unwrap().into_iter().map(|f| f.0).collect();
                    assert!(changed.is_empty(), "course {stage}: {changed:?}");
                }
            });
        }
    });
}

#[test]
fn one_moved_point_changes_only_the_stretch_it_reaches() {
    let Some(iso) = iso() else { return };
    for stage in [1, 5, 9] {
        let (_dir, workspace, mut layout) = start(&iso, stage);
        let anchors = layout.course_lens().unwrap().anchors;
        let i = layout.points.len() / 2;
        layout.points[i].y += 20.0;
        let project = build(&workspace, &layout, stage, &iso).unwrap();
        let (before, after) = (read_track_graph(&project.retail_coli().unwrap()).unwrap(), read_track_graph(project.coli.bytes()).unwrap());
        assert_eq!(before.nodes.len(), after.nodes.len());
        let origin = |g: &gx_formats::coli_layout::TrackGraph, s: f32| gx_track::refit::LapMap::new(g).unwrap().frame(f64::from(s)).unwrap().origin;
        assert!((origin(&after, anchors[i])[1] - origin(&before, anchors[i])[1] - 20.0).abs() < 3.0, "course {stage}: the point is raised");
        for far in [anchors[2], anchors[i - 4]] {
            let (a, b) = (origin(&before, far), origin(&after, far));
            assert!((0..3).all(|k| (a[k] - b[k]).abs() < 0.01), "course {stage}: {far} stays");
        }
    }
}

#[test]
fn an_object_is_moved_and_hidden_and_put_back() {
    let Some(iso) = iso() else { return };
    let (_dir, workspace, mut layout) = start(&iso, 5);
    let objects = dynamic_objects(&workspace.template().unwrap().retail_coli().unwrap()).unwrap();
    let change = |index: usize| ObjectChange { index: index as u16, name: objects[index].models[0].clone(), hidden: false, position: None, rotation: None, scale: None };
    let changes = &mut layout.course.as_mut().unwrap().objects;
    changes.push(ObjectChange { hidden: true, ..change(3) });
    changes.push(ObjectChange { position: Some([1.0, 2.0, 3.0]), ..change(4) });
    let built = dynamic_objects(build(&workspace, &layout, 5, &iso).unwrap().coli.bytes()).unwrap();
    assert_ne!(built[3].flags & gx_formats::coli::flags::OBJECT_HIDDEN, 0);
    assert_eq!(built[4].translation, [1.0, 2.0, 3.0]);
    assert!((0..objects.len()).filter(|k| ![3, 4].contains(k)).all(|k| built[k].translation == objects[k].translation && built[k].flags == objects[k].flags));
    layout.course.as_mut().unwrap().objects.clear();
    assert!(build(&workspace, &layout, 5, &iso).unwrap().course_files(&Disc::open(&iso).unwrap(), slot(5)).unwrap().is_empty(), "put back, it is the disc's again");
}

#[test]
fn what_moves_by_itself_is_moved_with_its_motion() {
    let Some(iso) = iso() else { return };
    let (_dir, workspace, layout) = start(&iso, 5);
    let before = workspace.template().unwrap().retail_coli().unwrap();
    let as_new = |bytes: &[u8], k: usize| gx_formats::coli_layout::object_as_new(bytes, k).unwrap();
    let place = |object: &gx_formats::coli_layout::NewObject, axis: usize| -> Vec<f32> {
        object.raw_anim.as_ref().unwrap().channels[6 + axis].1.iter().map(|key| f32::from_be_bytes([key[8], key[9], key[10], key[11]])).collect()
    };
    let objects = dynamic_objects(&before).unwrap();
    let moving = objects.iter().find(|o| !o.models.is_empty() && as_new(&before, o.index).raw_anim.is_some_and(|a| a.channels[6].1.len() > 1)).unwrap();
    let mut changed = layout.clone();
    let at = moving.translation;
    changed.course.as_mut().unwrap().objects = vec![ObjectChange { index: moving.index as u16, name: moving.models[0].clone(), hidden: false, position: Some([at[0] + 100.0, at[1], at[2] - 50.0]), rotation: None, scale: None }];
    let after = build(&workspace, &changed, 5, &iso).unwrap().coli.bytes().to_vec();
    let (old, new) = (as_new(&before, moving.index), as_new(&after, moving.index));
    for (axis, by) in [(0, 100.0), (1, 0.0), (2, -50.0)] {
        for (a, b) in place(&old, axis).iter().zip(place(&new, axis)) {
            assert!((a + by - b).abs() < 0.01, "axis {axis}: {a} became {b}");
        }
    }
    assert!(objects.iter().filter(|o| o.index != moving.index).all(|o| as_new(&before, o.index) == as_new(&after, o.index)), "no other object is touched");
}

#[test]
fn a_copy_of_any_of_a_courses_models_is_built() {
    let Some(iso) = iso() else { return };
    for stage in [5, 9, 15] {
        let (_dir, workspace, layout) = start(&iso, stage);
        let project = workspace.template().unwrap();
        let (files, before) = project.course_art(&layout, &iso).unwrap();
        let mut names: Vec<String> = dynamic_objects(&before).unwrap().into_iter().filter(|o| o.flags & 1 == 1).filter_map(|o| o.models.first().cloned()).filter(|name| files.textured(name).is_ok()).collect();
        names.sort();
        names.dedup();
        let refused: Vec<String> = names.iter().step_by(3).filter_map(|name| project.clone().add_library_model(&iso, stage, name).err().map(|e| format!("{name}: {e}"))).collect();
        assert!(names.len() > 40 && refused.is_empty(), "course {stage}, {} models: {refused:?}", names.len());
        let mut copied = layout.clone();
        copied.retail_scenery.push(gx_track::layout::PlacedModel { stage, model: names[names.len() / 2].clone(), position: [50.0, 20.0, -300.0], yaw: 0.0, pitch: 0.0, roll: 0.0, scale: 1.0, scale_xyz: None, behavior: Default::default(), hidden: false });
        let built = build(&workspace, &copied, stage, &iso).unwrap();
        let objects = dynamic_objects(built.coli.bytes()).unwrap();
        assert_eq!(objects.len(), dynamic_objects(&before).unwrap().len() + 1, "course {stage}");
// It stands with the middle of its foot where it was put.
        let corners: Vec<[f32; 3]> = files.textured(&names[names.len() / 2]).unwrap().iter().flat_map(|m| &m.triangles).flatten().map(|p| p.0).collect();
        let range = |k: usize| corners.iter().fold((f32::MAX, f32::MIN), |r, p| (r.0.min(p[k]), r.1.max(p[k])));
        let foot = [(range(0).0 + range(0).1) / 2.0, range(1).0, (range(2).0 + range(2).1) / 2.0];
        let at = objects.last().unwrap().translation;
        assert!((0..3).all(|k| (at[k] + foot[k] - [50.0, 20.0, -300.0][k]).abs() < 0.5), "course {stage}: {at:?} with its foot at {foot:?}");
    }
}

#[test]
fn in_another_venues_slot_a_course_brings_its_venue() {
    let Some(iso) = iso() else { return };
    let (_dir, workspace, layout) = start(&iso, 5);
    let project = build(&workspace, &layout, 9, &iso).unwrap();
    let files = project.course_files_for_pc(slot(9)).unwrap();
    let file = |name: &str| lz::decompress(&files.iter().find(|f| f.0 == name).unwrap_or_else(|| panic!("{name}")).1).unwrap();
    let there: Vec<String> = gma::named_models(&file("stage/st09.gma.lz")).unwrap().into_iter().map(|m| m.0).collect();
    let venue = gx_project::scenery::StageFiles::read_bg_archive(&iso, gx_track::atmosphere::bg_archive_for_slot(5).unwrap()).unwrap();
    let from_venue: Vec<String> = gma::named_models(&venue.gma).unwrap().into_iter().map(|m| m.0).collect();
    for object in dynamic_objects(project.coli.bytes()).unwrap() {
        for model in object.models.iter().filter(|m| from_venue.contains(m)) {
            assert!(there.contains(model), "{model} comes along");
        }
    }
    assert!(files.iter().any(|f| f.0 == "enemy_line/line09.bin"), "so does its racers' line");
}

#[test]
fn a_folder_made_from_another_course_is_refused() {
    let Some(iso) = iso() else { return };
    let (_dir, workspace, mut layout) = start(&iso, 9);
    layout.course.as_mut().unwrap().stage = 5;
    let error = build(&workspace, &layout, 5, &iso).err().unwrap().to_string();
    assert!(error.contains("made from course 9"), "{error}");
}

#[test]
fn what_needs_normal_points_is_refused_by_name() {
    let Some(iso) = iso() else { return };
    let (_dir, workspace, mut layout) = start(&iso, 9);
    layout.effects.dash.push(serde_json::from_value(serde_json::json!({ "at": 500.0 })).unwrap());
    let error = build(&workspace, &layout, 9, &iso).err().unwrap().to_string();
    assert!(error.contains("boost pads"), "{error}");
}

/// How far road `now` is from where `was` drove, beside it, at worst; where
/// the course's road leaps, the new one goes its own way.
fn strays(was: &gx_formats::coli_layout::TrackGraph, now: &gx_track::generate::GeneratedTrack, goal: Option<f32>) -> f64 {
    let sampler = now.surface_sampler();
    let length = f64::from(goal.unwrap_or(sampler.length()));
    let new: Vec<_> = (0..(sampler.length() / 4.0) as u32).filter_map(|k| Some((f64::from(k) * 4.0, sampler.cross_section(k as f32 * 4.0)?))).collect();
    let old = gx_track::convert::driven_frames(was, 25.0).unwrap();
    let leaps = gx_track::convert::leaps(was).unwrap();
    let lap = old.last().unwrap().0;
    let off = |s: f64, p: [f64; 3]| {
        let guess = s / lap * length;
        let around = new.iter().filter(|c| (c.0 - guess).abs() < 2500.0).map(|(_, c)| {
            let d: [f64; 3] = std::array::from_fn(|k| p[k] - f64::from(c.centre[k]));
            let along: f64 = (0..3).map(|k| d[k] * f64::from(c.forward[k])).sum();
            ((0..3).map(|k| d[k] * d[k]).sum::<f64>(), (0..3).map(|k| (d[k] - along * f64::from(c.forward[k])).powi(2)).sum::<f64>().sqrt())
        });
        around.min_by(|a, b| a.0.total_cmp(&b.0)).unwrap().1
    };
    old.iter().filter(|(s, _)| !leaps.iter().any(|(from, to)| (from - 25.0..to + 25.0).contains(s))).map(|(s, frame)| off(*s, frame.origin)).fold(0.0, f64::max)
}

#[test]
fn a_converted_course_lies_within_two_units_and_builds_in_its_surroundings() {
    let Some(iso) = iso() else { return };
    let only: Option<u8> = std::env::var("GX_COURSE").ok().and_then(|v| v.parse().ok());
    let courses: Vec<u8> = CUPS.iter().flat_map(|cup| cup_courses(cup)).map(|c| c.0).filter(|c| only.is_none_or(|o| o == *c)).collect();
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(|| {
                while let Some(&stage) = courses.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
                    let (_dir, workspace, layout) = start(&iso, stage);
                    let template = workspace.template().unwrap();
                    let graph = read_track_graph(&template.retail_coli().unwrap()).unwrap();
                    let (converted, left) = gx_project::course::convert(&layout, &template).unwrap();
                    assert!(converted.course.is_some() && !converted.is_course_road(), "course {stage}");
                    let errors: Vec<_> = converted.validate(None).0.into_iter().filter(|i| i.severity == gx_track::layout::Severity::Error).collect();
                    assert!(errors.is_empty(), "course {stage}: {errors:?}");
                    // A step of the course is not a wall in the road.
                    let at: Vec<[f32; 3]> = converted.points.iter().map(|p| [p.x, p.y, p.z]).collect();
                    let way = |i: usize| -> [f32; 3] { std::array::from_fn(|k| at[(i + 1) % at.len()][k] - at[i % at.len()][k]) };
                    let dot = |a: [f32; 3], b: [f32; 3]| (0..3).map(|k| a[k] * b[k]).sum::<f32>();
                    let bend = |a: [f32; 3], b: [f32; 3]| (dot(a, b) / (dot(a, a) * dot(b, b)).sqrt()).clamp(-1.0, 1.0).acos().to_degrees();
                    let path = converted.path_of(gx_track::roads::RoadId::Lap, 8.0).unwrap();
                    let flown = |i: usize| converted.gaps.iter().any(|g| (g.from - 1.0..g.to + 1.0).contains(&path.point_distances[i % at.len()]));
                    for i in 0..at.len() {
                        // (No one drives on what crosses a gap.)
                        if flown(i + 1) && flown(i + 2) {
                            continue;
                        }
                        let (before, after) = (bend(way(i), way(i + 1)), bend(way(i + 1), way(i + 2)));
                        assert!(before.min(after) < 75.0, "course {stage}: a wall after point {}: {before:.0} and {after:.0} degrees", i + 1);
                    }
                    let off = strays(&graph, &converted.track().unwrap(), None);
                    assert!(off < 2.0 || (off < 4.0 && left.iter().any(|what| ["the exact line of the road", "corners are slightly round", "grows and narrows"].iter().any(|said| what.contains(said)))), "course {stage}: {off} units off, {left:?}");

                    let visuals = TrackVisuals { surface_art: Some(iso.clone()), allow_over_budget: true, ..TrackVisuals::course01_default() };
                    // As if every bit of it had been changed.
                    let mut converted = converted;
                    converted.course.as_mut().unwrap().converted = None;
                    let project = workspace.generate(&converted, slot(stage), &iso, &visuals).unwrap().0;
                    let coli = project.coli.bytes();
                    let word = |at: usize| u32::from_be_bytes(coli[at..at + 4].try_into().unwrap());
                    // The computer's racers look for no road that is not there.
                    let zones = &coli[word(0x14) as usize..][..word(0x10) as usize * 20];
                    assert!(zones.chunks(20).all(|zone| zone[17] == 0), "course {stage}");
                    assert_eq!(zones[zones.len() - 16..zones.len() - 12], (-1.0f32).to_be_bytes(), "course {stage}: the list ends");
                    // The road draws all the scenery areas the course's did.
                    let areas = |g: &gx_formats::coli_layout::TrackGraph| g.roots.iter().fold(0, |all, r| all | u32::from_be_bytes(r.fields[0x38..0x3c].try_into().unwrap()));
                    let (was, now) = (areas(&graph), areas(&read_track_graph(coli).unwrap()));
                    assert_eq!(was & !now, 0, "course {stage}: {was:08x} and {now:08x}");
                    // The course's own road is hidden, and its pictures laid on
                    // the new one are drawn on every screen.
                    let objects = dynamic_objects(coli).unwrap();
                    let hidden = |flags: u32| flags & gx_formats::coli::flags::OBJECT_HIDDEN != 0;
                    assert!(stage == 1 || objects.iter().filter(|o| o.models.iter().any(|m| gx_project::course::is_road_model(m, stage) && !m.starts_with("C01_"))).all(|o| hidden(o.flags)), "course {stage}");
                    let looks: Vec<_> = objects.iter().filter(|o| o.models.iter().any(|m| m.starts_with("GXF_LOOK"))).collect();
                    assert!(!looks.is_empty() && looks.iter().all(|o| !hidden(o.flags) && o.flags & 0xf == 0xf), "course {stage}");
                }
            });
        }
    });
}

/// Colours and a recoloured layer round a course's own road and round the
/// same road of normal points: the course's own sky is hidden.
#[test]
fn a_course_takes_a_sky_of_ones_own() {
    use gx_track::sky::{LayerKind, Made, SkyLayer};
    let Some(iso) = iso() else { return };
    let (_dir, workspace, mut layout) = start(&iso, 14);
    let adjust = Some(gx_track::layout::Adjust { hue: 90.0, ..Default::default() });
    layout.atmosphere.set_layers(Some(vec![SkyLayer::own(LayerKind::Dome, Made::DUSK), SkyLayer { adjust, ..SkyLayer::new(LayerKind::Sun, 10, "FOR_SUN01") }]));
    let points = gx_project::course::convert(&layout, &workspace.template().unwrap()).unwrap().0;
    for layout in [layout, points] {
        let project = build(&workspace, &layout, 14, &iso).unwrap();
        let objects = gx_formats::coli_layout::dynamic_objects(&project.export_coli_bytes()).unwrap();
        let hidden = |name: &str| objects.iter().filter(|o| o.models[0] == name).all(|o| o.flags & gx_formats::coli::flags::OBJECT_HIDDEN != 0);
        assert_eq!(objects.iter().filter(|o| o.models[0].starts_with("GXF_SKY")).count(), 2);
        assert!(hidden("OCE_OCESKY"));
    }
}

/// How far apart two places are.
fn between(a: [f32; 3], b: [f32; 3]) -> f32 {
    (0..3).map(|k| (a[k] - b[k]).powi(2)).sum::<f32>().sqrt()
}

/// Normal points alone change nothing, and one moved corner changes only
/// that corner: all other road is the course's own pieces, met without a
/// step.
#[test]
fn normal_points_leave_the_course_its_own_road_but_where_it_was_changed() {
    let Some(iso) = iso() else { return };
    let only: Option<u8> = std::env::var("GX_COURSE").ok().and_then(|v| v.parse().ok());
    let courses: Vec<u8> = CUPS.iter().flat_map(|cup| cup_courses(cup)).map(|c| c.0).filter(|c| only.is_none_or(|o| o == *c)).collect();
    let next = std::sync::atomic::AtomicUsize::new(0);
    let problems = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..10 {
            scope.spawn(|| {
                while let Some(&stage) = courses.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
                    let bad = |what: String| problems.lock().unwrap().push(format!("course {stage}: {what}"));
                    let (_dir, workspace, layout) = start(&iso, stage);
                    let template = workspace.template().unwrap();
                    let graph = read_track_graph(&template.retail_coli().unwrap()).unwrap();
                    let was = build(&workspace, &layout, stage, &iso).unwrap();
                    let (converted, _) = gx_project::course::convert(&layout, &template).unwrap();
                    let same = build(&workspace, &converted, stage, &iso).unwrap();
                    if same.coli.bytes() != was.coli.bytes() || same.assets != was.assets {
                        bad("not the same as before its points".into());
                    }

                    // A point about a third round, away from forks and leaps.
                    let n = converted.points.len();
                    let moved = (n / 3..n - 6).chain(6..n / 3).find_map(|i| {
                        let mut layout = converted.clone();
                        (layout.points[i].x, layout.points[i].y) = (layout.points[i].x + 12.0, layout.points[i].y + 6.0);
                        gx_track::keep::follow(&converted, &mut layout);
                        let plan = gx_track::keep::plan(&layout, &graph).unwrap()?;
                        let kept: f64 = plan.kept.iter().map(|k| k.at.1 - k.at.0).sum();
                        (kept > 0.8 * plan.length).then_some((layout, plan))
                    });
                    let Some((layout, plan)) = moved else {
                        // (Course 24 is three roads side by side all round.)
                        if stage != 24 {
                            bad("no point can be moved alone".into());
                        }
                        continue;
                    };
                    let project = match build(&workspace, &layout, stage, &iso) {
                        Ok(project) => project,
                        Err(error) => {
                            bad(format!("not built: {error}; kept {:?} of {}, tubes {:?}", plan.kept.iter().map(|k| k.at).collect::<Vec<_>>(), plan.length, plan.layout.sections.iter().map(|s| (s.from, s.to)).collect::<Vec<_>>()));
                            continue;
                        }
                    };
                    // (Course 21's loose road is ground here: its nodes near
                    // that have the piece to hover over, too.)
                    let mut now = read_track_graph(project.coli.bytes()).unwrap();
                    let hung = now.roots.iter_mut().filter_map(|root| floor::take_floor(root).then_some(())).count();
                    if hung > 0 && ![3, 21, 27, 29].contains(&stage) {
                        bad(format!("{hung} pieces to hover over without ground"));
                    }
                    let own = now.nodes.iter().filter(|node| graph.roots.contains(&now.roots[node.root])).count();
                    let kept: usize = plan.kept.iter().map(|k| k.nodes).sum();
                    if own != kept || own == now.nodes.len() {
                        bad(format!("{own} of {} nodes are its own, {kept} planned", now.nodes.len()));
                    }
                    // (One more in a stretch where much begins and ends.)
                    if !(graph.nodes.len()..=graph.nodes.len() + plan.kept.len()).contains(&now.nodes.len()) {
                        bad(format!("{} nodes, where the course has {}", now.nodes.len(), graph.nodes.len()));
                    }
                    // Distances run on, and road meets road.
                    let value = |r: &[u8; 0x50], at: usize| f32::from_be_bytes(r[at..at + 4].try_into().unwrap());
                    let place = |r: &[u8; 0x50], at: usize| -> [f32; 3] { std::array::from_fn(|k| value(r, at + 4 * k)) };
                    let count = now.nodes.len();
                    let floors = gx_track::keep::floors(&now).unwrap();
                    for i in 0..count {
                        let (a, b) = (&now.nodes[i].checkpoints[0], &now.nodes[(i + 1) % count].checkpoints[0]);
                        if i + 1 < count && (value(a, 0x44) - value(b, 0x40)).abs() > 0.02 {
                            bad(format!("the lap jumps after node {i}: {} and {}", value(a, 0x44), value(b, 0x40)));
                        }
                        let mine = |i: usize| graph.roots.contains(&now.roots[now.nodes[i % count].root]);
                        if mine(i) != mine(i + 1) {
                            let (Some(end), Some(start)) = (floors[i], floors[(i + 1) % count]) else {
                                bad(format!("no road at the join {i}"));
                                continue;
                            };
                            let step = between(end[1].map(|v| v as f32), start[0].map(|v| v as f32));
                            let turn: f32 = place(a, 0x28).iter().zip(place(b, 0x0c)).map(|(x, y)| x * y).sum();
                            if step > 0.3 || turn > -0.999 {
                                bad(format!("a seam at node {i} of {count}: {step} units, normals {turn}"));
                            }
                        }
                    }
                }
            });
        }
    });
    let mut problems = problems.into_inner().unwrap();
    problems.sort();
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

/// The game's machines hug the road and fall the way its cross-section says
/// is down. The courses keep theirs upright on many hills: a road that tips
/// with the hill there throws machines off at the top.
#[test]
fn a_converted_course_stands_as_the_courses_own_road_does() {
    let Some(iso) = iso() else { return };
    // Upright hills and steps (3, 39), deep jumps (21, 26, 27), a tube left
    // at its top (35), both kinds of hill (13).
    let courses = [3u8, 13, 21, 26, 27, 35, 39];
    std::thread::scope(|scope| {
        for stage in courses {
            let iso = &iso;
            scope.spawn(move || {
                let coli = gx_formats::lz::decompress(&gx_formats::disc::Disc::open(iso).unwrap().read_raw(format!("stage/COLI_COURSE{stage:02}.lz").as_bytes()).unwrap()).unwrap();
                let graph = read_track_graph(&coli).unwrap();
                let (road, _) = gx_project::course::road_of(iso, stage).unwrap();
                let sampler = road.track().unwrap().surface_sampler();
                let new: Vec<_> = (0..(sampler.length() / 4.0) as u32).filter_map(|k| Some((k as f32 * 4.0, sampler.cross_section(k as f32 * 4.0)?))).collect();
                let old = gx_track::convert::driven_frames(&graph, 25.0).unwrap();
                let (lap, leaps) = (old.last().unwrap().0, gx_track::convert::leaps(&graph).unwrap());
                let (mut askew, mut all) = (0, 0);
                for (s, f) in old.iter().filter(|(s, _)| !leaps.iter().any(|(from, to)| (from - 40.0..to + 40.0).contains(s))) {
                    let guess = (s / lap) as f32 * sampler.length();
                    let away = |c: [f32; 3]| (0..3).map(|k| (f.origin[k] - f64::from(c[k])).powi(2)).sum::<f64>();
                    let (_, near) = new.iter().filter(|c| (c.0 - guess).abs() < 2500.0).min_by(|a, b| away(a.1.centre).total_cmp(&away(b.1.centre))).unwrap();
                    let up: f64 = (0..3).map(|k| f.up[k] * f64::from(near.up[k])).sum();
                    all += 1;
                    askew += usize::from(up < 8.0f64.to_radians().cos());
                }
                assert!(askew * 100 < all * 6, "course {stage}: {askew} of {all} places stand askew");
                // What lies after a jump is where the layout says.
                let (path, built) = (road.path_of(gx_track::roads::RoadId::Lap, 8.0).unwrap().length, sampler.length());
                assert!((path - built).abs() < 15.0, "course {stage}: {path} long, built {built}");
                // Nor does the way down turn away from down in a jump, or the
                // hidden road come between a machine and its landing.
                for gap in &road.gaps {
                    let [edge, landing] = [gap.from, gap.to].map(|d| sampler.cross_section(d).unwrap());
                    let third = sampler.cross_section(gap.from + (gap.to - gap.from) * 0.9).unwrap();
                    assert!(third.up[1] > edge.up[1].min(landing.up[1]) - 0.1, "course {stage}: a jump at {}", gap.from);
                }
            });
        }
    });
}

/// Story chapters that do not come round to their start are imported one
/// way: from the start to a goal where the chapter's road ends.
#[test]
fn a_chapter_that_ends_elsewhere_is_imported_one_way() {
    let Some(iso) = iso() else { return };
    for (stage, one_way) in [(38u8, true), (40, true), (41, true), (42, true), (45, false)] {
        let coli = gx_formats::lz::decompress(&gx_formats::disc::Disc::open(&iso).unwrap().read_raw(format!("stage/COLI_COURSE{stage:02}.lz").as_bytes()).unwrap()).unwrap();
        let graph = read_track_graph(&coli).unwrap();
        let (mut road, _) = gx_project::course::road_of(&iso, stage).unwrap();
        road.course = None;
        assert_eq!(road.is_one_way(), one_way, "course {stage}");
        let errors: Vec<_> = road.validate(None).0.into_iter().filter(|i| i.severity == gx_track::layout::Severity::Error).collect();
        assert!(errors.is_empty(), "course {stage}: {errors:?}");
        let track = road.track().unwrap();
        assert!(road.goal_problems(&track).is_empty(), "course {stage}: {:?}", road.goal_problems(&track));
        let off = strays(&graph, &track, road.goal.as_ref().map(|g| g.distances()[0]));
        assert!(off < 4.0, "course {stage}: {off} units off");
        if let Some(gx_track::goal::Goal::Line { at }) = road.goal {
            let goal = track.surface_sampler().cross_section(at).unwrap().centre;
            let end = gx_track::convert::driven_frames(&graph, 4.0).unwrap().last().unwrap().1.origin.map(|v| v as f32);
            assert!(between(goal, end) < 15.0, "course {stage}: the goal {goal:?} is not at {end:?}");
        }
    }
}

/// Courses turn their cross-sections long before and after a square corner:
/// the computer's racers are steered by them, and an imported road's do too.
#[test]
fn the_cross_sections_of_an_imported_road_face_as_the_courses_do() {
    let Some(iso) = iso() else { return };
    // (8 lies on its back for long stretches.)
    for stage in [3u8, 8, 34, 39] {
        let coli = gx_formats::lz::decompress(&gx_formats::disc::Disc::open(&iso).unwrap().read_raw(format!("stage/COLI_COURSE{stage:02}.lz").as_bytes()).unwrap()).unwrap();
        let graph = read_track_graph(&coli).unwrap();
        let (road, _) = gx_project::course::road_of(&iso, stage).unwrap();
        let sampler = road.track().unwrap().surface_sampler();
        let new: Vec<_> = (0..(sampler.length() / 2.0) as u32).filter_map(|k| Some((f64::from(k) * 2.0, sampler.cross_section(k as f32 * 2.0)?))).collect();
        let old = gx_track::convert::driven_frames(&graph, 10.0).unwrap();
        let leaps = gx_track::convert::leaps(&graph).unwrap();
        let lap = old.last().unwrap().0;
        let mut off: Vec<(f64, f64)> = old
            .iter()
            .filter(|(s, _)| *s > 30.0 && *s < lap - 30.0 && !leaps.iter().any(|(from, to)| (from - 60.0..to + 60.0).contains(s)))
            .map(|(s, frame)| {
                let guess = s / lap * f64::from(sampler.length());
                let away = |c: &[f32; 3]| (0..3).map(|k| (frame.origin[k] - f64::from(c[k])).powi(2)).sum::<f64>();
                let near = new.iter().filter(|c| (c.0 - guess).abs() < 1500.0).min_by(|a, b| away(&a.1.centre).total_cmp(&away(&b.1.centre))).unwrap();
                ((0..3).map(|k| frame.right[k] * f64::from(near.1.right[k])).sum::<f64>().clamp(-1.0, 1.0).acos().to_degrees(), *s)
            })
            .collect();
        off.sort_by(|a, b| b.0.total_cmp(&a.0));
        assert!(off[0].0 < 8.0, "course {stage}: {:?}", &off[..6]);
    }
}

/// The computer's racers follow the course's own line on an imported road.
#[test]
fn an_imported_road_brings_the_line_of_the_computers_racers() {
    let Some(iso) = iso() else { return };
    let disc = |name: &str| gx_formats::disc::Disc::open(&iso).unwrap().read_raw(name.as_bytes()).unwrap();
    for stage in [3u8, 39] {
        let line = disc(&format!("enemy_line/line{stage:02}.bin"));
        let graph = read_track_graph(&gx_formats::lz::decompress(&disc(&format!("stage/COLI_COURSE{stage:02}.lz"))).unwrap()).unwrap();
        let (road, _) = gx_project::course::road_of(&iso, stage).unwrap();
        assert!(road.ai_line.laid.len() < 400, "{}", road.ai_line.laid.len());
        let track = road.track().unwrap();
        let made = gx_track::ai_line::generate_ai_lines_with_settings(&track, &road.effects, &road.ai_line);
        let sampler = track.surface_sampler();
        let old = gx_track::convert::driven_frames(&graph, 4.0).unwrap();
        let lap = old.last().unwrap().0;
        // At every place of the new road: what the course's line says there.
        let (mut same, mut all) = (0, 0);
        for i in (0..512).step_by(3) {
            let guess = i as f64 / 512.0;
            let centre = sampler.cross_section(guess as f32 * sampler.length()).unwrap().centre;
            let away = |f: &gx_track::warp::Frame| (0..3).map(|k| (f.origin[k] - f64::from(centre[k])).powi(2)).sum::<f64>();
            let near = old.iter().filter(|f| (f.0 / lap - guess).abs() < 0.1).min_by(|a, b| away(&a.1).total_cmp(&away(&b.1))).unwrap();
            let k = ((near.0 / lap * 512.0).round() as usize) % 512;
            all += 4;
            same += (0..4).filter(|l| (i32::from(made[l * 512 + i] as i8) - i32::from(line[l * 512 + k] as i8)).abs() <= 14).count();
        }
        assert!(same * 100 > all * 85, "course {stage}: {same} of {all}");
    }
    // Some story chapters have none.
    assert!(gx_project::course::road_of(&iso, 45).unwrap().0.ai_line.is_default());
}

/// Machines ride anywhere on a tube: the flat road it runs out into must be
/// there for them on both sides, up to the edge they jump from.
#[test]
fn the_road_a_tube_runs_out_into_is_as_wide_as_the_tube() {
    let Some(iso) = iso() else { return };
    // Course 33 is a tube 61 across up to its last jump.
    let (road, _) = gx_project::course::road_of(&iso, 33).unwrap();
    let tube = &road.sections[0];
    let edge = road.gaps.last().unwrap().from;
    assert!(tube.to < edge);
    let sampler = road.track().unwrap().surface_sampler();
    let least = (0..=20).map(|k| tube.to + (edge - 2.0 - tube.to) * k as f32 / 20.0).map(|d| sampler.cross_section(d).unwrap().half_width).fold(f32::MAX, f32::min);
    assert!(least > 25.0, "{least}");
}

/// Half pipes, tubes that grow, narrow or step, and roads that never join
/// the first come along with an imported course.
#[test]
fn half_pipes_sized_tubes_and_loose_roads_are_imported() {
    use gx_track::generate::Shape;
    let Some(iso) = iso() else { return };
    let road = |stage: u8| gx_project::course::road_of(&iso, stage).unwrap();
    std::thread::scope(|s| {
        s.spawn(|| {
            // Undulation-like half pipes: flat to round, and closed for a while.
            let (road, left) = road(9);
            assert!(road.sections.iter().all(|s| matches!(s.shape, Shape::HalfPipe { outside: false, .. })) && road.sections.len() == 2);
            let sizes = &road.sections[0].sizes;
            assert!(sizes.iter().any(|z| z.depth == Some(0.0)) && sizes.iter().any(|z| z.closed == Some(1.0)), "{sizes:?}");
            assert!(!left.iter().any(|l| l.contains("half pipe")), "{left:?}");
        });
        s.spawn(|| {
            let (road, _) = road(17);
            let half = &road.sections[0];
            assert!(matches!(half.shape, Shape::HalfPipe { outside: true, .. }));
            assert!((half.sizes[0].radius - 120.0).abs() < 1.0 && (half.sizes.last().unwrap().radius - 30.0).abs() < 1.0, "240 to 60 wide");
        });
        s.spawn(|| {
            // Three wide rooms, each closing to the pipe and opening at once.
            let (road, left) = road(13);
            let sizes = &road.sections[0].sizes;
            assert_eq!(sizes.windows(2).filter(|w| w[0].at == w[1].at && w[1].radius > 140.0 && w[0].radius < 30.0).count(), 3, "{sizes:?}");
            assert_eq!(sizes.iter().filter(|z| (z.radius - 59.0).abs() < 1.0).count(), 5);
            assert!(!left.iter().any(|l| l.contains("tube at")), "{left:?}");
        });
        s.spawn(|| {
            let (road, left) = road(21);
            assert_eq!(road.roads.len(), 6, "two more roads at three places");
            assert!(road.roads.iter().all(|r| r.ground && r.items.effects.dash.len() == 1), "each with its boost");
            assert!(!left.iter().any(|l| l.contains("does not part") || l.contains("pads")), "{left:?}");
        });
        s.spawn(|| {
            // Unchanged, all of it is the course's own; without one of those
            // roads what lies beside it is made anew.
            let graph = read_track_graph(&gx_formats::lz::decompress(&gx_formats::disc::Disc::open(&iso).unwrap().read_raw(b"stage/COLI_COURSE21.lz").unwrap()).unwrap()).unwrap();
            let layout = gx_track::layout::Layout::from_course(21, &graph).unwrap();
            let (mut made, _) = gx_track::convert::convert(&layout, &graph, &[], None).unwrap();
            let plan = gx_track::keep::plan(&made, &graph).unwrap().unwrap();
            assert!(plan.is_whole() && plan.layout.roads.is_empty(), "none is there twice");
            assert!(gx_track::keep::as_course(&made).unwrap().roads.is_empty());
            made.roads.remove(0);
            let plan = gx_track::keep::plan(&made, &graph).unwrap().unwrap();
            let (from, to) = plan.replaced().into_iter().find(|r| r.0 < 4700.0 && r.1 > 4700.0).unwrap();
            assert!(from <= 4555.0 && (4955.0..5356.0).contains(&to), "{from} {to}");
            assert_eq!(plan.layout.roads.len(), 1, "the third road there; the others are the course's own");
        });
    });
}
