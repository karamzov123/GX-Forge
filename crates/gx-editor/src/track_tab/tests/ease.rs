//! What was found hard to use, or not working, in the review of 2026-12-28.

use super::super::commands::Mode;
use super::*;

fn ready(layout: Layout) -> (egui::Context, TrackTab) {
    let ctx = egui::Context::default();
    let mut tab = test_tab(layout);
    frame(&ctx, &mut tab, vec![]);
    frame(&ctx, &mut tab, vec![]);
    (ctx, tab)
}

/// A place in the window that is not the 3D view.
fn off_the_view(tab: &TrackTab) -> egui::Event {
    let view = tab.view_rect.unwrap();
    egui::Event::PointerMoved(egui::pos2(view.left() - 60.0, view.center().y))
}

#[test]
fn esc_gives_up_a_drawing_wherever_the_pointer_is() {
    let (ctx, mut tab) = ready(layout());
    tab.run_command("road.draw_branch").unwrap();
    let off = off_the_view(&tab);
    frame(&ctx, &mut tab, vec![off.clone()]);
    frame(&ctx, &mut tab, vec![key(egui::Key::Escape)]);
    assert!(tab.draw.is_none(), "{}", tab.status);
    tab.run_command("road.draw").unwrap();
    frame(&ctx, &mut tab, vec![off]);
    frame(&ctx, &mut tab, vec![key(egui::Key::Escape)]);
    assert!(tab.road_draw.is_none(), "{}", tab.status);
}

#[test]
fn backspace_takes_back_one_point_each_time_over_the_view_or_not() {
    let (ctx, mut tab) = ready(layout());
    tab.run_command("road.draw").unwrap();
    let point = tab.doc.layout.points[0];
    tab.road_draw.as_mut().unwrap().points = vec![point; 3];
    let over = egui::Event::PointerMoved(tab.view_rect.unwrap().center());
    frame(&ctx, &mut tab, vec![over]);
    frame(&ctx, &mut tab, vec![key(egui::Key::Backspace)]);
    assert_eq!(tab.road_draw.as_ref().unwrap().points.len(), 2);
    let off = off_the_view(&tab);
    frame(&ctx, &mut tab, vec![off]);
    frame(&ctx, &mut tab, vec![key(egui::Key::Backspace)]);
    assert_eq!(tab.road_draw.as_ref().unwrap().points.len(), 1);
}

#[test]
fn a_key_changed_in_one_mode_keeps_its_own_key_in_the_others() {
    let (ctx, mut tab) = ready(layout());
    tab.set_user_key(Some(Mode::Track), "view.simulate", "X").unwrap();
    assert_eq!(tab.key_of(Mode::Surface, "view.simulate"), "Shift+P");
    tab.set_mode(Mode::Surface);
    frame_with(&ctx, &mut tab, vec![key(egui::Key::P)], egui::Modifiers::SHIFT);
    assert!(tab.view3d.sim.is_some(), "Shift+P is still its key in Surface mode");
    tab.view3d.sim = None;
    tab.set_mode(Mode::Track);
    frame_with(&ctx, &mut tab, vec![key(egui::Key::P)], egui::Modifiers::SHIFT);
    assert!(tab.view3d.sim.is_none(), "in Track mode X took its place");
}

#[test]
fn choosing_a_key_another_command_has_says_so() {
    let (ctx, mut tab) = ready(layout());
    let mut choose = |scope, id, k| {
        tab.prefs.scope = scope;
        tab.prefs.capture = Some(id);
        frame(&ctx, &mut tab, vec![key(k)]);
        let said = tab.status.clone();
        tab.clear_user_key(scope, id).unwrap();
        said
    };
    // A key of every mode, one of this mode, one of some mode when it is for every mode.
    assert!(choose(Some(Mode::Track), "road.cut", egui::Key::F).contains("Frame"), "{}", choose(Some(Mode::Track), "road.cut", egui::Key::F));
    assert!(choose(Some(Mode::Track), "road.cut", egui::Key::O).contains("Close"));
    assert!(choose(None, "road.cut", egui::Key::L).contains("Level"));
    // A free key, and another mode's key: nothing to say.
    assert!(!choose(Some(Mode::Track), "road.cut", egui::Key::X).contains("also"));
    assert!(!choose(Some(Mode::Track), "road.cut", egui::Key::L).contains("also"));
}

#[test]
fn a_tool_with_no_place_marked_puts_things_where_the_road_is_clicked_until_esc() {
    let (ctx, mut tab) = ready(layout());
    tab.set_mode(Mode::Surface);
    let pads = tab.doc.layout.effects.dash.len();
    assert!(tab.timeline.cursor.is_none());
    tab.run_command("add.boost").unwrap();
    assert_eq!((tab.placing, tab.doc.layout.effects.dash.len()), (Some("add.boost"), pads), "{}", tab.status);
    // Each click puts one more.
    for (n, d) in [1000.0, 1600.0].into_iter().enumerate() {
        pause(&ctx, &mut tab);
        let at = road_px(&tab, d);
        click(&ctx, &mut tab, at, NONE);
        assert_eq!(tab.doc.layout.effects.dash.len(), pads + n + 1, "{}", tab.status);
        assert!((tab.doc.layout.effects.dash.last().unwrap().at - d).abs() < 60.0);
        assert_eq!(tab.placing, Some("add.boost"), "it stays in hand");
    }
    // Another tool takes its place; the same one again puts it away.
    tab.run_command("add.ice").unwrap();
    assert_eq!(tab.placing, Some("add.ice"));
    tab.run_command("add.ice").unwrap();
    assert_eq!(tab.placing, None);
    // Esc puts it away too, and so does another mode.
    tab.timeline.cursor = None;
    tab.run_command("add.recover").unwrap();
    frame(&ctx, &mut tab, vec![key(egui::Key::Escape)]);
    assert_eq!(tab.placing, None);
    tab.run_command("add.recover").unwrap();
    tab.set_mode(Mode::Decorate);
    assert_eq!(tab.placing, None);
}

#[test]
fn a_tool_with_a_place_marked_puts_one_thing_there() {
    let (_, mut tab) = ready(layout());
    let pads = tab.doc.layout.effects.dash.len();
    tab.timeline.cursor = Some(1500.0);
    tab.run_command("add.boost").unwrap();
    assert_eq!((tab.placing, tab.doc.layout.effects.dash.len()), (None, pads + 1));
}

#[test]
fn inspect_shows_the_courses_settings_only_with_nothing_selected() {
    let (ctx, mut tab) = ready(layout());
    assert!(frame_text(&ctx, &mut tab, vec![]).contains("Node spacing"));
    tab.timeline.cursor = Some(900.0);
    frame(&ctx, &mut tab, vec![]);
    let text = frame_text(&ctx, &mut tab, vec![]);
    assert!(text.contains("Road · at 900") && !text.contains("Node spacing"), "{text}");
}

#[test]
fn inspect_says_each_thing_once_and_in_the_selections_words() {
    let (ctx, mut tab) = ready(layout());
    tab.doc.select_point(Some(3));
    frame(&ctx, &mut tab, vec![]);
    let text = frame_text(&ctx, &mut tab, vec![]);
    assert_eq!(text.matches("Add node after").count(), 1, "{text}");
    assert_eq!(text.matches("Delete").count(), 1, "{text}");
    assert!(text.contains("Level points") && !text.contains("Snap objects") && !text.contains("yaw"), "{text}");
    // Texture mode has one Build & Test, in the status bar.
    tab.set_mode(Mode::Texture);
    frame(&ctx, &mut tab, vec![]);
    assert_eq!(frame_text(&ctx, &mut tab, vec![]).matches("Build & Test").count(), 1);
}

#[test]
fn the_whole_tracks_textures_are_set_in_texture_mode() {
    let (ctx, mut tab) = ready(layout());
    tab.set_mode(Mode::Decorate);
    frame(&ctx, &mut tab, vec![]);
    assert!(!frame_text(&ctx, &mut tab, vec![]).contains("Road and barrier"));
    tab.set_mode(Mode::Texture);
    frame(&ctx, &mut tab, vec![]);
    assert!(frame_text_in(&ctx, &mut tab, vec![], 3000.0).contains("Road and barrier pictures"));
}

#[test]
fn the_studios_panel_is_where_the_modes_have_inspect() {
    let (ctx, mut tab) = ready(layout());
    let before = tab.view_rect.unwrap();
    assert!(before.left() > 200.0);
    tab.toggle_studio();
    frame(&ctx, &mut tab, vec![]);
    frame(&ctx, &mut tab, vec![]);
    let view = tab.view_rect.unwrap();
    assert!(view.left() > 200.0 && view.right() > 1380.0, "{view:?}");
}

#[test]
fn the_fall_off_height_is_one_choice() {
    let (ctx, mut tab) = ready(layout());
    tab.set_studio(Some(studio::Section::Zones));
    frame(&ctx, &mut tab, vec![]);
    let text = frame_text_in(&ctx, &mut tab, vec![], 2000.0);
    assert!(text.contains("Out below") && text.contains("the road's lowest point") && text.contains("a set height") && !text.contains("by hand"), "{text}");
}

#[test]
fn what_only_the_editor_shows_is_offered_when_asked_for_or_used() {
    let (ctx, mut tab) = ready(layout());
    tab.set_studio(Some(studio::Section::World));
    frame(&ctx, &mut tab, vec![]);
    let rain = |ctx: &egui::Context, tab: &mut TrackTab| frame_text_in(ctx, tab, vec![], 3000.0).contains("Rain and particles");
    assert!(!rain(&ctx, &mut tab));
    crate::settings::set(&ctx, studio::UNBUILT, true).unwrap();
    assert!(rain(&ctx, &mut tab), "asked for");
    crate::settings::set(&ctx, studio::UNBUILT, false).unwrap();
    tab.doc.layout.studio.weather.rain_enabled = true;
    assert!(rain(&ctx, &mut tab), "a track that has it");
}

#[test]
fn a_mood_that_brings_weather_says_the_game_does_not_have_it() {
    let (ctx, mut tab) = ready(layout());
    tab.set_studio(Some(studio::Section::World));
    frame(&ctx, &mut tab, vec![]);
    let all = crate::presets::all();
    let named = |name: &str| all.moods.iter().find(|m| m.name == name).unwrap_or_else(|| panic!("{name}"));
    assert!(named("Rainstorm").has_weather() && named("Starlight").has_weather());
    assert!(all.moods.iter().any(|m| !m.has_weather()));
    let text = frame_text_in(&ctx, &mut tab, vec![], 3000.0);
    assert!(text.contains("Rainstorm *") && text.contains("only in the editor"), "{text}");
}

#[test]
fn a_label_at_the_views_edge_stays_in_it() {
    let view = egui::Rect::from_min_max(egui::pos2(100.0, 50.0), egui::pos2(500.0, 400.0));
    let at = |x: f32, y: f32| egui::Rect::from_min_size(egui::pos2(x, y), egui::vec2(120.0, 30.0));
    assert_eq!(guides::kept_in(at(200.0, 100.0), view), at(200.0, 100.0));
    assert!(view.contains_rect(guides::kept_in(at(460.0, 390.0), view)));
    assert!(view.contains_rect(guides::kept_in(at(20.0, 20.0), view)));
}

#[test]
fn a_small_window_folds_one_panel_and_a_large_one_brings_it_back() {
    let (ctx, mut tab) = ready(layout());
    tab.dock.of_mut(Mode::Track).put(SideTab::Filter, dock::Place::Right);
    let at = |ctx: &egui::Context, tab: &mut TrackTab, width: f32| {
        for _ in 0..2 {
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 700.0))), ..Default::default() };
            let _ = ctx.run(input, |ctx| tab.ui(ctx));
        }
        tab.view_rect.unwrap().width()
    };
    assert!(at(&ctx, &mut tab, 1024.0) > 600.0);
    assert_eq!(tab.folded, [false; 2], "what was chosen is kept");
    assert!(at(&ctx, &mut tab, 1600.0) < 1600.0 - 500.0, "both panels are back");
}

#[test]
fn the_shortcuts_can_be_searched() {
    let (ctx, mut tab) = ready(layout());
    tab.view3d.help_open = true;
    frame(&ctx, &mut tab, vec![]);
    assert!(frame_text(&ctx, &mut tab, vec![]).contains("fly forward"));
    tab.view3d.help_find = "stamp".into();
    frame(&ctx, &mut tab, vec![]);
    let text = frame_text(&ctx, &mut tab, vec![]);
    assert!(text.contains("Stamp Brush") && !text.contains("fly forward"), "{text}");
}

#[test]
fn the_command_bar_finds_what_is_on_the_track_and_settings() {
    let (ctx, mut tab) = ready(layout());
    let ask = |tab: &mut TrackTab, query: &str| {
        tab.bar = Some(commands::CommandBar { query: query.into(), picked: 0 });
        frame(&ctx, tab, vec![]);
        frame_text(&ctx, tab, vec![])
    };
    let text = ask(&mut tab, "@boost");
    assert!(text.contains("Boost pad"), "{text}");
    frame(&ctx, &mut tab, vec![key(egui::Key::Enter)]);
    assert!(tab.bar.is_none() && matches!(tab.doc.effect(), Some(EffectRef::Dash(_))), "{}", tab.status);
    let text = ask(&mut tab, "#theme");
    assert!(text.contains("Theme"), "{text}");
    frame(&ctx, &mut tab, vec![key(egui::Key::Enter)]);
    assert!(tab.prefs.open && tab.prefs.page == prefs::Page::View);
}

#[test]
fn a_click_on_nothing_or_esc_selects_nothing() {
    let (ctx, mut tab) = ready(layout());
    tab.timeline.cursor = Some(900.0);
    frame(&ctx, &mut tab, vec![]);
    let empty = tab.view_rect.unwrap().left_top() + egui::vec2(12.0, 40.0);
    click(&ctx, &mut tab, empty, NONE);
    assert_eq!(tab.focus(), commands::Focus::Nothing);
    tab.timeline.range = Some((900.0, 1200.0));
    frame(&ctx, &mut tab, vec![key(egui::Key::Escape)]);
    assert_eq!(tab.focus(), commands::Focus::Nothing);
    tab.doc.select_point(Some(3));
    frame(&ctx, &mut tab, vec![key(egui::Key::Escape)]);
    assert_eq!(tab.focus(), commands::Focus::Nothing);
}

#[test]
fn the_goals_window_opens_in_the_studio_too() {
    let (ctx, mut tab) = ready(layout());
    tab.set_studio(Some(studio::Section::Zones));
    tab.goals_open = true;
    frame(&ctx, &mut tab, vec![]);
    let text = frame_text(&ctx, &mut tab, vec![]);
    assert!(text.lines().any(|line| line == "Start line and goals"), "{text}");
}

#[test]
fn a_track_is_exported_in_one_of_three_forms() {
    let (ctx, mut tab) = ready(layout());
    tab.run_command("file.export_pack").unwrap();
    frame(&ctx, &mut tab, vec![]);
    let text = frame_text(&ctx, &mut tab, vec![]);
    assert!(text.contains("Course pack to share") && text.contains("Mod for FZGX-Native") && text.contains("Disc image"), "{text}");
    assert!(!text.to_lowercase().contains("map set"), "{text}");
}

#[test]
fn a_message_of_the_window_is_read_in_the_tracks_status_line() {
    let (_, mut tab) = ready(layout());
    tab.status = "a key in settings.json is not a key".into();
    tab.say("Opened track project a", true);
    assert!(tab.status.starts_with("a key"), "what opening found is not covered");
    tab.say("Close it first", false);
    assert_eq!(tab.status, "Close it first");
}

/// What is chosen in the toolbar's Snap and View menus is there again for
/// the next track.
#[test]
fn the_views_options_are_remembered() {
    let ctx = egui::Context::default();
    let mut tab = test_tab(layout());
    frame(&ctx, &mut tab, vec![]);
    (tab.view3d.point_grid, tab.view3d.show_nodes, tab.view3d.fly_speed, tab.view3d.game_lighting) = (Some(25.0), true, 3.0, true);
    frame(&ctx, &mut tab, vec![]);
    let mut next = test_tab(layout());
    frame(&ctx, &mut next, vec![]);
    let v = &next.view3d;
    assert_eq!((v.point_grid, v.show_nodes, v.fly_speed, v.game_lighting), (Some(25.0), true, 3.0, true));
}

/// Snap and the nodes have one home each: the toolbar.
#[test]
fn the_views_options_have_one_home() {
    let ctx = egui::Context::default();
    let mut tab = test_tab(layout());
    tab.open_prefs(crate::track_tab::prefs::Page::View);
    let mut text = String::new();
    for _ in 0..4 {
        text = frame_text(&ctx, &mut tab, vec![]);
    }
    assert!(text.contains("Theme") && !text.contains("Snap dragged points") && !text.contains("Checkpoint nodes"), "{text}");
    assert!(!text.contains("Game Lit"), "{text}");
}

// ── Moving about on a trackpad, and flying with nothing held ────────────

fn scroll(unit: egui::MouseWheelUnit, delta: [f32; 2], modifiers: egui::Modifiers) -> egui::Event {
    egui::Event::MouseWheel { unit, delta: delta.into(), modifiers }
}

/// The camera after `events` over the view, from where it was.
fn moved_by(ctx: &egui::Context, tab: &mut TrackTab, event: egui::Event, modifiers: egui::Modifiers) -> (crate::camera::Camera, crate::camera::Camera) {
    let over = egui::Event::PointerMoved(tab.view_rect.unwrap().center());
    frame(ctx, tab, vec![over]);
    let before = tab.camera;
    frame_with(ctx, tab, vec![event], modifiers);
    for _ in 0..20 {
        frame(ctx, tab, vec![]);
    }
    (before, tab.camera)
}

#[test]
fn two_fingers_orbit_slide_and_zoom() {
    use egui::{Modifiers, MouseWheelUnit::Point};
    let (ctx, mut tab) = ready(layout());
    let (a, b) = moved_by(&ctx, &mut tab, scroll(Point, [30.0, 20.0], NONE), NONE);
    assert!(a.yaw != b.yaw && a.pitch != b.pitch && a.distance == b.distance && a.target == b.target, "orbits: {a:?} {b:?}");
    let (a, b) = moved_by(&ctx, &mut tab, scroll(Point, [30.0, 20.0], Modifiers::SHIFT), Modifiers::SHIFT);
    assert!(a.yaw == b.yaw && a.distance == b.distance && a.target != b.target, "slides: {a:?} {b:?}");
    let (a, b) = moved_by(&ctx, &mut tab, scroll(Point, [0.0, 40.0], Modifiers::COMMAND), Modifiers::COMMAND);
    assert!(a.yaw == b.yaw && a.pitch == b.pitch && a.distance > b.distance, "zooms: {a:?} {b:?}");
}

#[test]
fn a_pinch_zooms() {
    let (ctx, mut tab) = ready(layout());
    let (a, b) = moved_by(&ctx, &mut tab, egui::Event::Zoom(1.25), NONE);
    assert!((a.distance / b.distance - 1.25).abs() < 1e-3 && a.yaw == b.yaw, "{a:?} {b:?}");
}

#[test]
fn a_mouse_wheel_still_zooms_and_the_guess_can_be_overruled() {
    use egui::MouseWheelUnit::{Line, Point};
    let (ctx, mut tab) = ready(layout());
    let (a, b) = moved_by(&ctx, &mut tab, scroll(Line, [0.0, 1.0], NONE), NONE);
    assert!(a.distance > b.distance && a.yaw == b.yaw && a.pitch == b.pitch, "{a:?} {b:?}");
    view3d::TwoFingers::set(&ctx, view3d::TwoFingers::Wheel);
    let (a, b) = moved_by(&ctx, &mut tab, scroll(Point, [0.0, 40.0], NONE), NONE);
    assert!(a.distance > b.distance && a.pitch == b.pitch, "a wheel that looks like a trackpad: {a:?} {b:?}");
    view3d::TwoFingers::set(&ctx, view3d::TwoFingers::Trackpad);
    let (a, b) = moved_by(&ctx, &mut tab, scroll(Line, [0.0, 1.0], NONE), NONE);
    assert!(a.distance == b.distance && a.pitch != b.pitch, "a trackpad that looks like a wheel: {a:?} {b:?}");
}

#[test]
fn z_flies_with_nothing_held_until_z_or_esc() {
    let (ctx, mut tab) = ready(layout());
    let over = egui::Event::PointerMoved(tab.view_rect.unwrap().center());
    frame(&ctx, &mut tab, vec![over]);
    for stop in [egui::Key::Z, egui::Key::Escape] {
        frame(&ctx, &mut tab, vec![key(egui::Key::Z)]);
        assert!(tab.view3d.flying, "{}", tab.status);
        assert!(frame_text(&ctx, &mut tab, vec![]).contains("FLYING"));
        let (points, snap) = (tab.doc.layout.points.len(), tab.view3d.point_grid);
        for k in [egui::Key::W, egui::Key::D, egui::Key::E, egui::Key::S, egui::Key::A] {
            let eye = tab.camera.eye();
            frame(&ctx, &mut tab, vec![key_down(k, true)]);
            frame(&ctx, &mut tab, vec![]);
            frame(&ctx, &mut tab, vec![key_down(k, false)]);
            assert!(tab.camera.eye() != eye, "{k:?} flies");
        }
        assert_eq!((tab.doc.layout.points.len(), tab.view3d.point_grid), (points, snap), "the flying keys are not the tools'");
        frame(&ctx, &mut tab, vec![key(stop)]);
        assert!(!tab.view3d.flying, "{stop:?} stops");
        let eye = tab.camera.eye();
        frame(&ctx, &mut tab, vec![key_down(egui::Key::W, true)]);
        frame(&ctx, &mut tab, vec![key_down(egui::Key::W, false)]);
        assert_eq!(tab.camera.eye(), eye);
        assert!(!tab.free_camera, "and the wheel zooms again");
    }
}

#[test]
fn esc_stops_flying_before_it_touches_the_selection() {
    let (ctx, mut tab) = ready(layout());
    let over = egui::Event::PointerMoved(tab.view_rect.unwrap().center());
    tab.doc.select_point(Some(2));
    frame(&ctx, &mut tab, vec![over, key(egui::Key::Z)]);
    frame(&ctx, &mut tab, vec![key(egui::Key::Escape)]);
    assert!(!tab.view3d.flying && tab.doc.selection() == Some(2));
    frame(&ctx, &mut tab, vec![key(egui::Key::Escape)]);
    assert_eq!(tab.doc.selection(), None);
}

#[test]
fn how_to_move_is_said_in_the_view_until_it_was_done_once() {
    let (ctx, mut tab) = ready(layout());
    assert!(frame_text(&ctx, &mut tab, vec![]).contains("Two fingers"));
    moved_by(&ctx, &mut tab, scroll(egui::MouseWheelUnit::Point, [30.0, 20.0], NONE), NONE);
    assert!(!frame_text(&ctx, &mut tab, vec![]).contains("Two fingers"));
    let mut next = test_tab(layout());
    frame(&ctx, &mut next, vec![]);
    assert!(!frame_text(&ctx, &mut next, vec![]).contains("Two fingers"), "nor in the next track");
}

/// The notes over the view (what is in hand, how to move) let clicks through.
#[test]
fn a_click_on_a_note_over_the_view_goes_to_the_view() {
    for in_hand in [false, true] {
        let (ctx, mut tab) = ready(layout());
        tab.doc.select_point(Some(2));
        if in_hand {
            tab.run_command("add.boost").unwrap();
        }
        frame(&ctx, &mut tab, vec![]);
        frame(&ctx, &mut tab, vec![]);
        let view = tab.view_rect.unwrap();
        let note = egui::pos2(view.center().x, view.bottom() - 48.0);
        frame(&ctx, &mut tab, vec![egui::Event::PointerMoved(note)]);
        frame(&ctx, &mut tab, vec![]);
        assert!(tab.pointer.is_some(), "the pointer is over the view (in hand: {in_hand})");
        tab.status.clear();
        click(&ctx, &mut tab, note, NONE);
        // (Nothing is there: with a tool in hand it says so, else nothing is selected.)
        assert!(if in_hand { !tab.status.is_empty() } else { tab.doc.selection().is_none() }, "in hand: {in_hand}, {}", tab.status);
    }
}

#[test]
fn an_exported_mod_goes_to_the_mods_folder_and_over_no_other_mod() {
    let Some(iso) = std::env::var_os("GX_RETAIL_ISO").map(PathBuf::from) else { return };
    let (_, mut tab) = ready(layout());
    let dir = tempfile::tempdir().unwrap();
    let mods = dir.path().join("mods");
    tab.workspace = TrackWorkspace::create(&iso, &dir.path().join("track"), &tab.doc.layout).unwrap();
    tab.retail_iso = iso;
    tab.mods_dir = Some(mods.clone());
    tab.pack_export.form = export_ui::Form::NativeFolder;
    let export = |tab: &mut TrackTab| {
        tab.start_export(mods.join("Mine"));
        tab.pack_export.rx.take().unwrap().recv().unwrap()
    };
    let done = export(&mut tab).unwrap();
    assert!(done.path == mods.join("Mine") && done.path.join("mapset.json").is_file() && done.path.join("stage").is_dir());
    std::fs::rename(mods.join("Mine"), mods.join(".Mine")).unwrap();
    export(&mut tab).unwrap();
    assert_eq!(std::fs::read_dir(&mods).unwrap().count(), 1, "one that was off is not there twice");
    std::fs::remove_file(mods.join("Mine").join(".gx-forge")).unwrap();
    assert!(export(&mut tab).is_err(), "another's mod stays");
}
