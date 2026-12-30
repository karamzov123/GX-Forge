//! Roads laid as solid ground.

use super::*;

/// The test lap with a road of its own beside it, selected whole.
fn with_road() -> (egui::Context, TrackTab, usize) {
    let ctx = egui::Context::default();
    let mut tab = test_tab(layout());
    frame(&ctx, &mut tab, vec![]);
    let p = |x, z| LayoutPoint { x, y: 600.0, z, bank: 0.0, width: None, pitch: None, turn: None };
    let road = tab.doc.add_road(vec![p(3000.0, 0.0), p(3300.0, 0.0), p(3600.0, 100.0), p(3900.0, 100.0)]).unwrap();
    tab.select_whole_road(road);
    show(&mut tab);
    frame(&ctx, &mut tab, vec![]);
    (ctx, tab, road)
}

fn show(tab: &mut TrackTab) {
    let revision = tab.doc.revision();
    repreview(tab, revision);
}

fn drawn(tab: &TrackTab, color: [u8; 4]) -> usize {
    let near = |t: &&crate::scene::Tri| t.color == color && t.v[0][0] > 2900.0;
    tab.preview.scene.as_ref().unwrap().tris.iter().filter(near).count()
}

#[test]
fn a_road_is_laid_as_ground_and_back_in_one_step_each() {
    let (ctx, mut tab, r) = with_road();
    assert!(drawn(&tab, crate::scene::ROAD) > 0 && drawn(&tab, crate::scene::GROUND) == 0);
    tab.run_command("road.ground").unwrap();
    assert!(tab.doc.layout.roads[r].ground && tab.status.contains("solid ground"), "{}", tab.status);
    show(&mut tab);
    // Told apart: its own colour, no barriers, dashed edges.
    let once = drawn(&tab, crate::scene::GROUND);
    assert!(once > 0 && drawn(&tab, crate::scene::ROAD) == 0 && drawn(&tab, crate::scene::BARRIER) == 0);
    assert!(tab.preview.scene.as_ref().unwrap().lines.iter().any(|l| l.a[0] > 2900.0));
    assert!(!tab.has_errors(), "{:?}", tab.preview.issues);
    let text = frame_text(&ctx, &mut tab, vec![]);
    assert!(text.contains("Solid ground"), "{text}");
    // It is still picked by its surface, and is no end to bridge to.
    assert_eq!(tab.preview.plain.len(), 1);
    assert!(tab.end_gaps().is_empty());
    assert!(tab.doc.undo() && !tab.doc.layout.roads[r].ground);
}

#[test]
fn ground_that_leads_to_the_goal_or_is_a_tube_is_refused_in_words() {
    let (_, mut tab, r) = with_road();
    tab.doc.set_goal(None, Some(r)).unwrap();
    assert!(tab.doc.set_road_ground(r, true).unwrap_err().contains("goal"));
    tab.doc.set_goal(None, None).unwrap();
    tab.doc.set_road_ground(r, true).unwrap();
    assert!(tab.doc.set_goal(None, Some(r)).unwrap_err().contains("solid ground"));
    tab.doc.set_road_ground(r, false).unwrap();
    tab.doc.layout.roads[r].items.sections.push(gx_track::generate::ShapeSection { from: 100.0, to: 300.0, transition: 50.0, shape: gx_track::generate::Shape::Pipe { radius: 40.0 }, hidden: false, sizes: Vec::new() });
    assert!(tab.doc.set_road_ground(r, true).unwrap_err().contains("tube"));
    assert!(!tab.doc.layout.roads[r].ground);
}

#[test]
fn a_branch_is_laid_as_ground_and_the_timeline_says_so() {
    let (ctx, mut tab, ..) = branch_tab();
    tab.doc.select_effect(Some(EffectRef::Branch(0)));
    // A tube on it is in the way, else it is one command.
    tab.doc.layout.branches[0].sections.clear();
    tab.run_command("road.ground").unwrap();
    assert!(tab.doc.layout.branches[0].ground);
    show(&mut tab);
    assert!(!tab.has_errors(), "{:?}", tab.preview.issues);
    assert!(tab.preview.scene.as_ref().unwrap().tris.iter().any(|t| t.color == crate::scene::GROUND));
    let t = crate::timeline::build_with(&tab.doc.layout, tab.lap_length(), &[]);
    let item = t.paths.iter().flat_map(|p| &p.lanes).flat_map(|l| &l.items).find(|i| i.id == EffectRef::Branch(0)).unwrap().clone();
    assert!(item.label.contains("ground") && item.tooltip.contains("no rails") && item.error.is_none(), "{} {:?}", item.tooltip, item.error);
    frame(&ctx, &mut tab, vec![]);
}

#[test]
fn a_branch_with_a_tube_is_not_laid_as_ground() {
    let (_, mut tab, ..) = branch_tab();
    let tube = gx_track::generate::ShapeSection { from: 100.0, to: 300.0, transition: 50.0, shape: gx_track::generate::Shape::Pipe { radius: 40.0 }, hidden: false, sizes: Vec::new() };
    tab.doc.layout.branches[0].sections = vec![tube];
    assert!(tab.doc.set_branch_ground(0, true).unwrap_err().contains("tube"));
    assert!(!tab.doc.layout.branches[0].ground);
}

#[test]
fn a_road_of_ground_moves_in_the_view_and_a_platform_too() {
    let (ctx, mut tab, r) = with_road();
    let motion = gx_track::motion::Motion { travel: [0.0, 50.0, 0.0], period_frames: 600.0, wait_frames: 0.0, ..Default::default() };
    assert!(tab.doc.set_road_motion(r, Some(motion)).unwrap_err().contains("solid ground"));
    tab.doc.set_road_ground(r, true).unwrap();
    show(&mut tab);
    assert!(!frame_text(&ctx, &mut tab, vec![]).contains("There and back in"));
    tab.doc.set_road_motion(r, Some(motion)).unwrap();
    show(&mut tab);
    assert!(!tab.has_errors(), "{:?}", tab.preview.issues);
    assert!(frame_text(&ctx, &mut tab, vec![]).contains("There and back in"));
    assert!(drawn(&tab, crate::scene::GROUND) == 0 && tab.preview.moving.len() == 1);
    let top = |tab: &mut TrackTab| tab.object_tris().iter().flat_map(|t| t.v).filter(|p| p[0] > 2900.0).map(|p| p[1]).fold(f32::MIN, f32::max);
    let still = top(&mut tab);
    assert!((still - 600.0).abs() < 1.0, "{still}");
    // Its far end after half of its time, while the Studio plays.
    tab.set_studio(Some(studio::Section::Animate));
    tab.studio.playing = false;
    tab.studio.clock = 300.0;
    assert!((top(&mut tab) - still - 50.0).abs() < 0.1);
    // A platform is drawn at once, and is no warning any more.
    let mut studio = tab.doc.layout.studio.clone();
    studio.moving_cells.push(gx_track::stage_studio::MovingCellDef { name: "P".into(), position: [3000.0, 900.0, 0.0], amplitude: [0.0; 3], period_frames: 180.0, rot_deg_per_sec: [0.0; 3], no_repeat: false, size: [80.0, 20.0, 60.0] });
    tab.doc.set_studio(studio).unwrap();
    assert_eq!(top(&mut tab), 910.0);
    assert!(tab.doc.layout.preview_only().is_empty());
    // It lies still again when it is no ground any more, and undo has both.
    tab.doc.set_road_ground(r, false).unwrap();
    assert!(tab.doc.layout.roads[r].motion.is_none());
    assert!(tab.doc.undo() && tab.doc.layout.roads[r].motion == Some(motion));
}
