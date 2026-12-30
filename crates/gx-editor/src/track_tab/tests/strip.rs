//! The lap strip, and the handles at the ends of what is selected in 3D.

use super::*;
use crate::timeline::Grip;

/// The lap's road, or branch `k`'s, seen from above around `d` along it.
fn look_at(ctx: &egui::Context, tab: &mut TrackTab, route: Option<usize>, d: f32) {
    let s = sample(tab, route, d);
    let r = 260.0;
    tab.camera = Camera { pitch: 1.2, ..Camera::framing(s.centre.map(|c| c - r), s.centre.map(|c| c + r)) };
    frame(ctx, tab, vec![]);
}

fn sample(tab: &TrackTab, route: Option<usize>, d: f32) -> RoadSample {
    let near = |samples: &[RoadSample]| samples.iter().min_by(|a, b| (a.distance - d).abs().total_cmp(&(b.distance - d).abs())).unwrap().clone();
    match route {
        None => near(&tab.samples().unwrap().1),
        Some(k) => near(&tab.preview.routes.iter().find(|r| r.k == k).unwrap().samples),
    }
}

fn in_view(tab: &TrackTab, p: V3) -> egui::Pos2 {
    let rect = tab.view_rect.unwrap();
    let (px, _) = tab.camera.project(p, [rect.width(), rect.height()]).unwrap();
    rect.min + egui::vec2(px[0], px[1])
}

/// Take `id`'s `grip` handle in 3D and drag it to about `to` along its road:
/// where exactly the pointer let go of it.
fn drag_end(ctx: &egui::Context, tab: &mut TrackTab, id: EffectRef, grip: Grip, to: f32) -> f32 {
    tab.doc.select_effect(Some(id));
    let clip = crate::items::clip(&tab.doc.layout, id).unwrap();
    let from = if grip == Grip::Start { clip.span().0 } else { clip.span().1 };
    look_at(ctx, tab, id.branch(), (from + to) / 2.0);
    let knob = tab.item_ends().into_iter().find(|end| (end.0, end.1) == (id, grip)).expect("a handle").2[1];
    let press = in_view(tab, knob);
    frame(ctx, tab, vec![egui::Event::PointerMoved(press)]);
    assert_eq!(tab.hover, Some(Hover::ItemEnd(id, grip)));
    let place = sample(tab, id.branch(), to);
    let target = in_view(tab, place.centre);
    drag(ctx, tab, press, target, NONE);
    place.distance
}

/// The demo lap with a pipe, a bowl and a rails stretch on it.
fn furnished() -> (egui::Context, TrackTab) {
    let ctx = egui::Context::default();
    let mut l = layout();
    l.effects = Default::default();
    let mut tab = test_tab(l);
    tab.doc.add_clip(timeline_ui::Make::Tube(Shape::Pipe { radius: 60.0 }).clip(1500.0, 2000.0, 40.0)).unwrap();
    tab.doc.add_clip(timeline_ui::Make::Rails(Rails::None).clip(3000.0, 3300.0, 40.0)).unwrap();
    tab.doc.add_clip(timeline_ui::Make::Profile(gx_track::generate::ProfileKind::Bowl).clip(3700.0, 4100.0, 40.0)).unwrap();
    tab.doc.select_effect(None);
    repreview(&mut tab, 3);
    for _ in 0..3 {
        frame(&ctx, &mut tab, vec![]);
    }
    (ctx, tab)
}

#[test]
fn the_ends_of_what_is_selected_are_dragged_on_the_road() {
    let (ctx, mut tab) = furnished();
    assert!(tab.item_ends().is_empty(), "handles only on what is selected");
    let before = tab.doc.layout.clone();
    let at = drag_end(&ctx, &mut tab, EffectRef::Section(0), Grip::End, 2150.0);
    let pipe = tab.doc.layout.sections[0].clone();
    assert!(pipe.from == 1500.0 && (pipe.to - at).abs() < 1.0, "{pipe:?}");
    assert!(tab.status.starts_with("pipe r60: 1500 – "), "{}", tab.status);
    assert!(tab.doc.undo(), "one undo step");
    assert_eq!(tab.doc.layout, before);
    let at = drag_end(&ctx, &mut tab, EffectRef::Rail(0), Grip::Start, 2900.0);
    let rails = tab.doc.layout.rails[0];
    assert!(rails.to == 3300.0 && (rails.from - at).abs() < 1.0, "{rails:?}");
    let at = drag_end(&ctx, &mut tab, EffectRef::Profile(0), Grip::End, 4250.0);
    let bowl = tab.doc.layout.profiles[0];
    assert!(bowl.from == 3700.0 && (bowl.to - at).abs() < 1.0, "{bowl:?}");
    // The 3D view's snap holds here too.
    tab.view3d.point_grid = Some(50.0);
    drag_end(&ctx, &mut tab, EffectRef::Profile(0), Grip::End, 4130.0);
    assert_eq!(tab.doc.layout.profiles[0].to % 50.0, 0.0);
    // Dragged past its other end it stops at the shortest it can be.
    drag_end(&ctx, &mut tab, EffectRef::Rail(0), Grip::End, 2700.0);
    let rails = tab.doc.layout.rails[0];
    assert_eq!(rails.to - rails.from, gx_track::generate::MIN_SECTION);
}

#[test]
fn a_branch_and_what_is_on_its_road_have_end_handles() {
    let (ctx, mut tab) = branch_tab();
    let before = tab.doc.layout.branches[0].clone();
    let at = drag_end(&ctx, &mut tab, EffectRef::Branch(0), Grip::End, before.to + 120.0);
    let branch = tab.doc.layout.branches[0].clone();
    assert!(branch.from == before.from && (branch.to - at).abs() < 1.0, "{} to {}", branch.from, branch.to);
    repreview(&mut tab, 8);
    let length = tab.route_length(0).unwrap();
    let from = (length / 2.0 - 100.0).round();
    tab.doc.add_route_clip(0, timeline_ui::Make::Rails(Rails::None).clip(from, from + 150.0, 40.0)).unwrap();
    let at = drag_end(&ctx, &mut tab, EffectRef::RouteRail(0, 0), Grip::End, from + 220.0);
    let rails = tab.doc.layout.branches[0].rails[0];
    assert!(rails.from == from && (rails.to - at).abs() < 1.0, "{rails:?}");
    assert!(tab.status.contains("from the fork"), "{}", tab.status);
    // No road for it yet (a preview is on its way): no handles, and no panic.
    tab.preview.routes = Default::default();
    assert!(tab.item_ends().is_empty());
}

#[test]
fn a_click_on_the_strip_selects_and_the_camera_goes_along() {
    let (ctx, mut tab) = furnished();
    let far = Camera { distance: 5000.0, yaw: 1.1, ..tab.camera };
    tab.camera = far;
    let at = on(&tab, EffectRef::Rail(0), 3150.0);
    click(&ctx, &mut tab, at, NONE);
    assert_eq!(tab.doc.selected(), [EffectRef::Rail(0)]);
    assert_eq!(tab.camera.target, sample(&tab, None, 3150.0).centre);
    assert!((tab.camera.yaw, tab.camera.pitch) == (far.yaw, far.pitch) && tab.camera.distance < 1000.0, "the same way, nearer: {:?}", tab.camera);
    // A second click right after frames it whole.
    let before = tab.camera;
    click(&ctx, &mut tab, at, NONE);
    assert_ne!(tab.camera, before);
    // Empty strip: nothing selected, the cursor and the camera there.
    pause(&ctx, &mut tab);
    let at = bare(&tab, 0, 750.0);
    click(&ctx, &mut tab, at, NONE);
    assert!(tab.doc.selected().is_empty() && tab.timeline.cursor.is_some_and(|c| (c - 750.0).abs() < 3.0), "{:?}", tab.timeline.cursor);
    // Two quick clicks on different things select the second one.
    let (rail, bowl) = (on(&tab, EffectRef::Rail(0), 3150.0), on(&tab, EffectRef::Profile(0), 3900.0));
    pause(&ctx, &mut tab);
    click(&ctx, &mut tab, rail, NONE);
    click(&ctx, &mut tab, bowl, NONE);
    assert_eq!(tab.doc.selected(), [EffectRef::Profile(0)]);
    pause(&ctx, &mut tab);
    click(&ctx, &mut tab, at, NONE);
    assert_eq!(tab.camera.target, sample(&tab, None, tab.timeline.cursor.unwrap()).centre);
    // Dragging moves the thing, not the camera.
    pause(&ctx, &mut tab);
    let before = tab.camera;
    let (press, to) = (on(&tab, EffectRef::Profile(0), 3900.0), on(&tab, EffectRef::Profile(0), 4000.0));
    drag(&ctx, &mut tab, press, to, NONE);
    assert!((tab.doc.layout.profiles[0].from - 3800.0).abs() < 60.0);
    assert_eq!(tab.camera, before);
}

#[test]
fn things_on_the_same_spot_can_each_be_clicked() {
    let (ctx, mut tab) = furnished();
    for _ in 0..6 {
        tab.doc.add_clip(timeline_ui::default_clip(timeline::LaneKind::Boost, 700.0, 0)).unwrap();
    }
    tab.doc.select_effect(None);
    frame(&ctx, &mut tab, vec![]);
    for k in 0..6 {
        pause(&ctx, &mut tab);
        let at = on(&tab, EffectRef::Dash(k), 700.0);
        click(&ctx, &mut tab, at, NONE);
        assert_eq!(tab.doc.selected(), [EffectRef::Dash(k)]);
    }
}

#[test]
fn a_branchs_bar_has_its_roads_menu_and_marks_a_stretch_of_it() {
    let (ctx, mut tab) = branch_tab();
    let b = tab.doc.layout.branches[0].clone();
    let length = tab.route_length(0).unwrap();
    let on_bar = |tab: &TrackTab, part: f32| on(tab, EffectRef::Branch(0), b.from + (b.to - b.from) * part);
    let right_click = |tab: &mut TrackTab, pos: egui::Pos2| {
        let right = |pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Secondary, pressed, modifiers: NONE };
        frame(&ctx, tab, vec![egui::Event::PointerMoved(pos), right(true)]);
        frame(&ctx, tab, vec![right(false)]);
    };
    let (a, z) = (on_bar(&tab, 0.25), on_bar(&tab, 0.75));
    click(&ctx, &mut tab, a, NONE);
    pause(&ctx, &mut tab);
    click(&ctx, &mut tab, z, egui::Modifiers::SHIFT);
    let (k, from, to) = tab.route_stretch().expect("a stretch of the branch's road");
    assert!(k == 0 && (from - length * 0.25).abs() < 15.0 && (to - length * 0.75).abs() < 15.0, "{from} to {to} of {length}");
    let middle = on_bar(&tab, 0.5);
    right_click(&mut tab, middle);
    assert_eq!(tab.timeline.menu, Some(timeline_ui::MenuTarget::RouteRange(0, from, to)));
    frame(&ctx, &mut tab, vec![key(egui::Key::Escape)]);
    let early = on_bar(&tab, 0.1);
    right_click(&mut tab, early);
    assert!(matches!(tab.timeline.menu, Some(timeline_ui::MenuTarget::Route(0, d)) if (d - length * 0.1).abs() < 15.0), "{:?}", tab.timeline.menu);
    let text = frame_text(&ctx, &mut tab, vec![]);
    assert!(text.contains("Add here") && text.contains("Delete this branch"), "{text}");
    frame(&ctx, &mut tab, vec![key(egui::Key::Escape)]);
    // Hidden, it is still on the strip, to be shown again.
    tab.doc.set_hidden(&[EffectRef::Branch(0)], true);
    repreview(&mut tab, 9);
    frame(&ctx, &mut tab, vec![]);
    right_click(&mut tab, middle);
    assert_eq!((tab.timeline.menu, tab.timeline.route), (Some(timeline_ui::MenuTarget::Item(EffectRef::Branch(0))), None));
}

#[test]
fn the_strip_is_slim_and_folding_it_ends_a_drag() {
    let (ctx, mut tab) = furnished();
    let height = |tab: &TrackTab| tab.view_rect.unwrap().height();
    let open = height(&tab);
    let steps = tab.doc.history().len();
    let press = on(&tab, EffectRef::Rail(0), 3150.0);
    frame(&ctx, &mut tab, vec![egui::Event::PointerMoved(press), button(press, true)]);
    frame(&ctx, &mut tab, vec![egui::Event::PointerMoved(press + egui::vec2(30.0, 0.0))]);
    assert!(tab.doc.in_gesture());
    tab.set_strip_open(&ctx, false);
    frame(&ctx, &mut tab, vec![]);
    assert!(!tab.doc.in_gesture() && tab.doc.history().len() <= steps + 1);
    frame(&ctx, &mut tab, vec![button(press, false)]);
    frame(&ctx, &mut tab, vec![]);
    assert!(height(&tab) - open < 60.0, "open it takes {} more than folded", height(&tab) - open);
}

#[test]
fn a_whole_kind_is_hidden_from_the_outliner() {
    use crate::track_tab::filter::Group;
    let (_, mut tab) = furnished();
    for at in [500.0, 2500.0] {
        tab.doc.add_clip(timeline_ui::default_clip(timeline::LaneKind::Boost, at, 0)).unwrap();
    }
    assert_eq!(tab.items_of(Group::Boosts), [EffectRef::Dash(0), EffectRef::Dash(1)]);
    let ids = tab.items_of(Group::Boosts);
    tab.doc.set_hidden(&ids, true);
    assert!(tab.doc.layout.effects.dash.iter().all(|d| d.hidden) && !tab.doc.layout.sections[0].hidden);
    assert!(tab.doc.undo() && tab.doc.layout.effects.dash.iter().all(|d| !d.hidden), "one undo step");
    // With a stretch marked: only what lies on it.
    tab.timeline.range = Some((2400.0, 2600.0));
    assert_eq!(tab.items_of(Group::Boosts), [EffectRef::Dash(1)]);
    // Branches: the branches, not what is on them.
    let (_, mut tab) = branch_tab();
    tab.add_default(timeline::LaneKind::RouteBoost, 1200.0, Some((0, 1000.0, 600.0))).unwrap();
    assert_eq!(tab.items_of(Group::Branches), [EffectRef::Branch(0)]);
}

#[test]
fn an_open_laps_items_have_end_handles_too() {
    let (ctx, mut tab) = furnished();
    tab.doc.select_point(Some(4));
    tab.run_command("road.cut").unwrap();
    assert!(tab.doc.layout.open);
    let revision = tab.doc.revision();
    repreview(&mut tab, revision);
    for _ in 0..3 {
        frame(&ctx, &mut tab, vec![]);
    }
    // Selected on the strip, dragged in 3D.
    let id = EffectRef::Rail(0);
    let (from, to) = tab.on_raced_lap(|t| (t.doc.layout.rails[0].from, t.doc.layout.rails[0].to)).expect("a raced lap");
    let at = on(&tab, id, (from + to) / 2.0);
    click(&ctx, &mut tab, at, NONE);
    assert_eq!(tab.on_raced_lap(|t| t.doc.selected().to_vec()), Some(vec![id]));
    let place = tab.on_raced_lap(|t| sample(t, None, to + 90.0)).unwrap();
    let r = 260.0;
    tab.camera = Camera { pitch: 1.2, ..Camera::framing(place.centre.map(|c| c - r), place.centre.map(|c| c + r)) };
    frame(&ctx, &mut tab, vec![]);
    let before = tab.doc.layout.clone();
    let knob = tab.item_ends().into_iter().find(|end| end.1 == Grip::End).expect("a handle").2[1];
    let (press, target) = (in_view(&tab, knob), in_view(&tab, place.centre));
    drag(&ctx, &mut tab, press, target, NONE);
    let long = |l: &Layout| l.rails.iter().chain(l.roads.iter().flat_map(|r| &r.items.rails)).map(|r| r.to - r.from).sum::<f32>();
    let grown = long(&tab.doc.layout) - long(&before);
    assert!((grown - (place.distance - to)).abs() < 1.5, "{grown}: {}", tab.status);
    assert!(!tab.doc.in_gesture() && tab.doc.undo());
    assert_eq!(tab.doc.layout, before, "one undo step");
    // A click elsewhere in 3D lets go of it.
    for _ in 0..3 {
        frame(&ctx, &mut tab, vec![]);
    }
    let at = on(&tab, id, (from + to) / 2.0);
    click(&ctx, &mut tab, at, NONE);
    frame(&ctx, &mut tab, vec![]);
    assert!(!tab.item_ends().is_empty());
    pause(&ctx, &mut tab);
    let corner = tab.view_rect.unwrap().left_top() + egui::vec2(30.0, 60.0);
    click(&ctx, &mut tab, corner, NONE);
    assert!(tab.item_ends().is_empty());
}
