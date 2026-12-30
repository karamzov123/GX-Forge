//! Several objects with one motion (the Studio, Animate).

use super::*;

/// Three boxes, the first with a motion; the Studio's Animate section open.
fn three_boxes(ctx: &egui::Context) -> (TrackTab, [V3; 3]) {
    let places = [[900.0, 60.0, 900.0], [1000.0, 60.0, 900.0], [1100.0, 60.0, 900.0]];
    let mut tab = studio_tab(places[0]);
    let asset = Asset::Retail { stage: 5, model: "TOW_BUILDING03_A_LOD".into() };
    for at in &places[1..] {
        tab.doc.add_object(&asset, *at).unwrap();
    }
    tab.set_studio(Some(studio::Section::Animate));
    tab.studio.playing = false;
    frame(ctx, &mut tab, vec![]);
    (tab.camera.target, tab.camera.distance) = (places[1], 600.0);
    frame(ctx, &mut tab, vec![]);
    (tab, places)
}

fn motion(tab: &TrackTab, k: usize) -> &gx_track::stage_studio::ObjectAnimation {
    &tab.doc.layout.retail_scenery[k].behavior.animation
}

#[test]
fn ctrl_click_in_the_studio_picks_several_objects() {
    let ctx = egui::Context::default();
    let (mut tab, places) = three_boxes(&ctx);
    let at = places.map(|p| on_screen(&tab, p));
    click(&ctx, &mut tab, at[0], NONE);
    click(&ctx, &mut tab, at[1], egui::Modifiers::COMMAND);
    click(&ctx, &mut tab, at[2], egui::Modifiers::COMMAND);
    assert_eq!(tab.objects, [0, 1, 2].map(ObjectId::Retail));
    click(&ctx, &mut tab, at[1], egui::Modifiers::COMMAND);
    assert_eq!(tab.objects, [0, 2].map(ObjectId::Retail), "again: taken out");
    // Ctrl+click beside them all keeps them; a plain click picks one.
    click(&ctx, &mut tab, at[1] + egui::vec2(0.0, -200.0), egui::Modifiers::COMMAND);
    assert_eq!(tab.objects.len(), 2);
    click(&ctx, &mut tab, at[1], NONE);
    assert_eq!(tab.objects, [ObjectId::Retail(1)]);
}

#[test]
fn objects_that_share_a_motion_keep_sharing_it() {
    let ctx = egui::Context::default();
    let (mut tab, _) = three_boxes(&ctx);
    let (steps, own) = (tab.doc.history().len(), motion(&tab, 0).clone());
    tab.objects = [0, 1].map(ObjectId::Retail).to_vec();
    tab.share_motion(0);
    assert_eq!(tab.doc.history().len(), steps + 1, "one step back");
    assert_eq!(motion(&tab, 1), &own);
    assert!(motion(&tab, 2).keyframes.is_empty());
    // Later, with only one of them picked, a change still goes to both.
    tab.objects = vec![ObjectId::Retail(1)];
    let mut next = tab.doc.layout.retail_scenery[1].behavior.clone();
    next.animation.duration_frames = 240.0;
    next.billboard = true;
    tab.set_behavior(1, next);
    assert_eq!((motion(&tab, 0).duration_frames, motion(&tab, 1).duration_frames), (240.0, 240.0));
    assert!(!tab.doc.layout.retail_scenery[0].behavior.billboard, "only the motion is shared");
    // It is kept in the file.
    let text = serde_json::to_string(&tab.doc.layout).unwrap();
    let read: Layout = serde_json::from_str(&text).unwrap();
    assert_eq!(read, tab.doc.layout);
    assert_eq!(tab.sharing(0), [0, 1]);
    // On its own again it keeps the motion, and changes alone.
    tab.stop_sharing(&[1]);
    assert_eq!((tab.sharing(1), motion(&tab, 1).duration_frames), (vec![1], 240.0));
    let mut next = tab.doc.layout.retail_scenery[1].behavior.clone();
    next.animation = Default::default();
    tab.set_behavior(1, next);
    assert_eq!(motion(&tab, 0).duration_frames, 240.0);
    assert!(motion(&tab, 1).keyframes.is_empty());
}

#[test]
fn a_motion_chosen_for_several_objects_is_given_to_each_and_shared() {
    let ctx = egui::Context::default();
    let (mut tab, _) = three_boxes(&ctx);
    tab.objects = vec![ObjectId::Retail(1), ObjectId::Retail(2)];
    let text = frame_text(&ctx, &mut tab, vec![]);
    assert!(text.contains("2 objects"), "{text}");
    let mut next = tab.doc.layout.retail_scenery[1].behavior.clone();
    next.animation = crate::presets::all().motions[0].animation();
    next.lap_mask = 0b100;
    tab.set_behavior(1, next.clone());
    assert_eq!((motion(&tab, 1), motion(&tab, 2)), (&next.animation, &next.animation));
    assert_eq!(tab.doc.layout.retail_scenery[2].behavior.lap_mask, 0b100, "what is set for several is set for each");
    assert_eq!((tab.sharing(1), tab.sharing(0)), (vec![1, 2], vec![0]));
    // A second pair shares apart from the first.
    tab.doc.add_object(&Asset::Retail { stage: 5, model: "TOW_BUILDING03_A_LOD".into() }, [0.0, 60.0, 900.0]).unwrap();
    tab.objects = vec![ObjectId::Retail(0), ObjectId::Retail(3)];
    tab.share_motion(0);
    assert_eq!((tab.sharing(0), tab.sharing(2)), (vec![0, 3], vec![1, 2]));
    tab.objects = vec![ObjectId::Retail(3)];
    let text = frame_text(&ctx, &mut tab, vec![]);
    assert!(text.contains("share") && text.contains("Stop sharing") && text.contains("Select all 2"), "{text}");
}

#[test]
fn a_model_that_cannot_move_does_not_stop_the_others() {
    let ctx = egui::Context::default();
    let (mut tab, _) = three_boxes(&ctx);
    let glb = tab.doc.add_object(&Asset::Glb("box.glb".into()), [0.0, 0.0, 0.0]).unwrap();
    tab.objects = vec![glb, ObjectId::Retail(0), ObjectId::Retail(1)];
    assert_eq!(tab.studio_target(), Some(studio::Target::Object(ObjectId::Retail(0))));
    let text = frame_text(&ctx, &mut tab, vec![]);
    assert!(text.contains("2 objects") && text.contains("1 more cannot move"), "{text}");
}
