//! Commands: everything the Track tab can do, by name, and the `;` bar
//! that finds and runs them
//! (working notes "2026-10-06-editor-shell-design", phase A1a).
//!
//! The menu bar and the toolbar are lists of these ids ([`MENUS`],
//! [`toolbar_ids`], phase A3); keymaps follow in A1b.

use super::TrackTab;
use crate::objects::ObjectId;
use crate::timeline::LaneKind;
use eframe::egui;
use gx_track::roads::RoadId;

/// Where a command lives in the menus.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Category {
    File,
    Edit,
    Add,
    Track,
    Object,
    View,
    Help,
}

impl Category {
    pub fn name(self) -> &'static str {
        match self {
            Category::File => "File",
            Category::Edit => "Edit",
            Category::Add => "Add",
            Category::Track => "Track",
            Category::Object => "Object",
            Category::View => "View",
            Category::Help => "Help",
        }
    }
}

/// One thing the editor can do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Command {
    pub id: &'static str,
    /// What the menus and the bar call it (a verb phrase).
    pub label: &'static str,
    /// One line on what it does and to what.
    pub about: &'static str,
    pub category: Category,
    /// Its key today, for display ("" when it has none).
    pub key: &'static str,
}

const fn command(id: &'static str, label: &'static str, about: &'static str, category: Category, key: &'static str) -> Command {
    Command { id, label, about, category, key }
}

use Category::*;

/// Every command, in menu order.
pub(super) const COMMANDS: &[Command] = &[
    command("file.save", "Save track", "Write layout.json now", File, "Ctrl+S"),
    command("file.import_road", "Import road from a course", "Replace your whole road by that of one of the game's courses; your sky, scenery and objects stay", File, ""),
    command("file.import_asset", "Import texture or model…", "Copy .png texture(s) into track/textures/ or .glb model(s) into track/models/", File, "Ctrl+I"),
    command("file.save_starter", "Save as a starter track", "Offer this track, with everything on it, on the Home page as one to begin with", File, ""),
    command("file.export_pack", "Export…", "The finished track to share or to play: a course pack, a folder for FZGX-Native, or a disc image", File, "Ctrl+Shift+B"),
    command("edit.undo", "Undo", "Take back the last change", Edit, "Ctrl+Z"),
    command("edit.redo", "Redo", "Put back the change just undone", Edit, "Ctrl+Shift+Z"),
    command("edit.delete", "Delete selection", "Remove the selected point, items or objects", Edit, "Delete"),
    command("edit.duplicate", "Duplicate selection", "Copy the selected items or objects beside themselves", Edit, "Ctrl+D"),
    command("edit.select_all", "Select all items", "Select every pad, strip, tube, rail stretch, profile and branch", Edit, "Ctrl+A"),
    command("edit.preferences", "Preferences…", "Keys, panels, how Build & Test starts, and the view's options", Edit, "Ctrl+,"),
    command("edit.stretch_points", "Select the marked stretch's points", "Every lap point between the ends of the marked stretch, to move, turn, scale, level or bank together", Edit, ""),
    command("edit.lap_points", "Select every lap point", "All of the lap road's points at once (the start line's stays put: the rest turn and scale about it)", Edit, ""),
    command("edit.hide", "Hide or show selection", "A hidden item stays in the track but is left out of builds", Edit, "H"),
    command("edit.unhide_all", "Unhide everything", "Show every hidden pad, strip, surface, section, road and object", Edit, "Alt+H"),
    command("edit.increase", "Widen road / Grow objects", "Widen the road at selected point(s), or scale selected objects up", Edit, "="),
    command("edit.decrease", "Narrow road / Shrink objects", "Narrow the road at selected point(s), or scale selected objects down", Edit, "-"),
    command("add.boost", "Add boost pad", "A boost pad at the cursor", Add, ""),
    command("add.recover", "Add recover strip", "A recover (pit) strip starting at the cursor", Add, ""),
    command("add.jump", "Add jump plate", "A jump surface at the cursor", Add, ""),
    command("add.ice", "Add ice", "A slippery surface at the cursor", Add, ""),
    command("add.dirt", "Add dirt", "A slowing surface at the cursor", Add, ""),
    command("add.damage", "Add damage zone", "A surface that drains energy, at the cursor", Add, ""),
    command("add.pipe", "Add pipe section", "A stretch of road inside a pipe, starting at the cursor", Add, ""),
    command("add.rails", "Add no-rails stretch", "A stretch of road without guardrails, starting at the cursor", Add, ""),
    command("add.profile", "Add road profile", "A bowl-shaped stretch of road, starting at the cursor", Add, ""),
    command("add.branch", "Add branch", "A second route leaving the road at the cursor and rejoining it", Add, ""),
    command("road.draw", "Draw road", "Click points on the ground for a new road, or a road end to continue it", Track, "N"),
    command("road.draw_branch", "Draw branch", "Fork on the road, points on the ground, merge on the road", Track, "B"),
    command("road.cut", "Split road here", "Split at the selected point, else at the cursor (a node is added on the curve there: the road keeps its shape): nothing is removed, the two ends touch", Track, ""),
    command("road.gap", "Open a gap", "No road over the marked stretch, or for 250 units from the cursor, on the lap road or on a branch's road: machines must jump it (Gaps in the Outliner edits the lap's, the branch's rows its own)", Track, ""),
    command("road.gap_node", "Add a shaping node in the gap", "A node inside the gap, where no road is: moving it bends the way across between the gap's two road ends", Track, ""),
    command("road.connect", "Connect end to the nearest end", "A generated road from the selected road end to the nearest other end, leaving and arriving along the roads' headings", Track, ""),
    command("road.close", "Close the lap road", "Join the lap road's two ends with a new stretch", Track, ""),
    command("road.add_node", "Add node after this point", "A new node halfway to the next one, on the road as it is: the road keeps its shape", Track, ""),
    command("road.splice", "Insert road into the lap", "Make the road selected whole part of the lap where it lies: the lap leaves at the spot nearest one of its ends and comes back at the spot nearest the other, with a smooth curve at each end (shown in green and red)", Track, ""),
    command("goal.start_here", "Start line here", "The race starts at the selected point, else at the cursor; the track is turned as a whole, so nothing on it changes place", Track, ""),
    command("goal.here", "Goal here", "The race ends at the selected point or the cursor (on a road beside the lap: at its end) instead of the start line", Track, ""),
    command("goal.window", "Start line and goals…", "Where the race starts and ends: every lap, one goal elsewhere, several goals, or a road that leaves the lap", Track, ""),
    command("road.jump_plates", "Jump plates at road ends", "Turn on or off a jump plate before every gap of an incomplete track", Track, ""),
    command("road.normal_points", "Change to normal points…", "Make an in-game course's own road one that anything can be added to; it stays the course's own wherever you change nothing", Track, ""),
    command("road.next_end", "Go to the next road end", "Select the next road end and look at it", Track, ""),
    command("road.prev_end", "Go to the previous road end", "Select the road end before this one and look at it", Track, ""),
    command("road.whole", "Select the whole road", "Every point of the selected point's road at once: drag, turn or insert it", Track, ""),
    command("road.hide", "Hide or show the road", "A hidden road stays in the track but is left out of builds", Track, ""),
    command("road.ground", "Solid ground on or off", "Lay the selected road or branch as fixed ground: driven like any road, without rails, for shortcuts and run-offs; the game does not follow it", Track, ""),
    command("road.delete", "Delete the road", "Remove the selected road and what lies on it (not the lap road)", Track, ""),
    command("track.shapes", "Shapes & turns…", "Lay a turn, hairpin, S-bend, chicane, hill, ramp or helix from the selected point; move, turn, scale, level or bank many points at once; start from an oval, rectangle, figure eight or triangle", Track, "M"),
    command("track.reset_bank", "Reset bank / yaw", "Reset selected point(s) bank or selected object(s) yaw to 0°", Track, "\\"),
    command("track.smooth", "Smooth points", "Smooth position and bank of selected point(s)", Track, "Alt+S"),
    command("track.level", "Level points / Snap objects", "Level selected points to their average height, or snap selected objects to road height", Track, "Alt+L"),
    command("track.mirror", "Mirror points", "Mirror selected points across the road heading", Track, "Alt+M"),
    command("track.build", "Build & Test", "Save, build and race the track (PC port by default, or Dolphin)", Track, "F5"),
    command("track.stop", "Stop the race", "Close the running game (FZGX-Native or Dolphin)", Track, "Shift+F5"),
    command("track.notices", "Show track notices", "Problems, cautions and the lap's size", Track, ""),
    command("object.duplicate", "Duplicate objects", "A copy of each selected object beside it", Object, "Ctrl+drag"),
    command("object.turn_left", "Turn objects left", "Turn the selected objects 15° left ([ alone: 1°)", Object, "Shift+["),
    command("object.turn_right", "Turn objects right", "Turn the selected objects 15° right (] alone: 1°)", Object, "Shift+]"),
    command("object.tip_away", "Tip objects away", "Tip the selected objects 15° away from you (Alt+Up: 1°)", Object, "Alt+Shift+Up"),
    command("object.tip_toward", "Tip objects toward you", "Tip the selected objects 15° toward you (Alt+Down: 1°)", Object, "Alt+Shift+Down"),
    command("object.lean_left", "Lean objects left", "Lean the selected objects 15° to the left as you see them (Alt+Left: 1°)", Object, "Alt+Shift+Left"),
    command("object.lean_right", "Lean objects right", "Lean the selected objects 15° to the right as you see them (Alt+Right: 1°)", Object, "Alt+Shift+Right"),
    command("object.bigger", "Make objects bigger", "Scale the selected objects up by a quarter", Object, ""),
    command("object.smaller", "Make objects smaller", "Scale the selected objects down by a fifth", Object, ""),
    command("object.level", "Level objects with the road", "Put the selected objects at the height of the nearest road", Object, ""),
    command("decorate.stamp", "Stamp placement brush", "Toggle Stamp Brush in Decorate mode (click in 3D to place copies of the equipped model)", Object, "B"),
    command("decorate.eyedropper", "Object eyedropper", "Pick any placed object in 3D to equip its model, yaw, and scale as your Stamp Brush", Object, "I"),
    command("decorate.align_road", "Align stamp to road", "Snap Stamp Brush height and yaw to the nearest road cross-section", Object, "A"),
    command("decorate.randomize", "Randomize stamp yaw/scale", "Add organic yaw and scale variation on each stamped object", Object, "R"),
    command("decorate.array_road", "Array along road…", "Repeat the selected or equipped object evenly along the marked stretch or lap", Object, "Shift+R"),
    command("texture.paint_brush", "Texture paint brush", "Toggle Texture Paint Brush in Texture mode (click road in 3D to paint stretches)", Track, "B"),
    command("texture.eyedropper", "Texture eyedropper", "Sample the texture of any road spot or painted area in 3D and equip it", Track, "I"),
    command("texture.full_width", "Toggle full-width paint", "Toggle painting across the full road width vs. a custom strip", Track, "A"),
    command("texture.flip_uv", "Flip / mirror texture UV", "Flip texture repeats across the picked mesh of a road look", Track, "R"),
    command("texture.reset_adjust", "Reset texture adjustments", "Reset hue, saturation, brightness, and tint on the selected mesh or section", Track, "Shift+R"),
    command("texture.capture_look", "Same course look here", "Make the marked stretch (or the whole lap) look like the course you chose last", Track, "L"),
    command("view.textured_road", "Textured road preview", "Show or hide the road's textures in Track, Surface, and Decorate modes (shown by themselves once the road has a look or textures)", View, "Alt+T"),
    command("view.frame", "Frame selection", "Frame the selected point, item, or object in the 3D view and on the lap strip", View, "F"),
    command("view.reset", "Frame the whole track", "Reset the camera to show everything", View, "Home"),
    command("view.top", "Top view", "Look straight down (again: back)", View, "T"),
    command("view.drive", "Drive the lap", "Chase camera along the road from the cursor (again: stop)", View, "P"),
    command("view.fly", "Fly with W A S D", "Move the camera with W A S D, E and Q (up, down) with no button held; Shift is faster, Ctrl slower (again, or Esc: stop)", View, "Z"),
    command("view.simulate", "Simulate CPU race", "Run 5 lightweight ghost CPU machines on the track with emulated F-Zero physics (again: stop)", View, "Shift+P"),
    command("view.quick_add", "Quick-Add menu", "Pop up the Quick-Add palette at the cursor to add pads, surfaces, pipes, rails, branches or gaps in any mode", View, "Shift+A"),
    command("view.guides_menu", "View & Guides menu", "Pop up quick toggles for grid, stems, markers, coords, compass, nodes and snap", View, "V"),
    command("view.snap", "Toggle snapping", "Turn 3D point grid snap and lap strip snap on or off", View, "S"),
    command("view.plane_floor", "Reset work plane to Floor", "Lay the work plane flat back on the horizontal floor", View, "Ctrl+Space"),
    command("view.plane_up", "Shift the work plane up", "On the floor: stand a wall up ahead to build on (x and y move, z stays), the camera turned to face it; on a wall: lay it back down as the floor", View, "Ctrl+Up"),
    command("view.plane_down", "Shift the work plane down", "On the floor: the wall behind, the camera turned round to face it; on a wall: back to the floor", View, "Ctrl+Down"),
    command("view.plane_left", "Shift the work plane left", "On the floor: a wall on the left; on a wall: the next wall round to the left. The camera swings round the selection to face it", View, "Ctrl+Left"),
    command("view.plane_right", "Shift the work plane right", "On the floor: a wall on the right; on a wall: the next wall round to the right. The camera swings round the selection to face it", View, "Ctrl+Right"),
    command("view.nodes", "Show checkpoint nodes", "Draw or hide the game's checkpoint nodes across the road", View, ""),
    command("view.grid", "Show the grid", "A light grid under the track with its x and z coordinates, at the selected point's height (else the track's lowest)", View, ""),
    command("view.stems", "Show height stems", "A line from each control point down to the grid, and the selected point's height above it", View, ""),
    command("view.markers", "Show distance markers", "Lap distance along the lap road every so often, and the start line", View, ""),
    command("view.coords", "Show coordinates", "Where the pointer is (lap distance, across, x y z), the selected point's place, how far a drag has moved", View, ""),
    command("view.compass", "Show the compass", "Which way x, y and z point, at the view's bottom left", View, ""),
    command("view.save", "Save this camera view", "Keep the camera here under the first free number", View, "Alt+1…9"),
    command("view.next", "Next saved camera view", "Go to the next saved camera view", View, "1…9"),
    command("view.forget", "Delete this camera view", "Forget the saved view the camera is at (or right-click its box)", View, "Alt+Shift+1…9"),
    command("help.first_lap", "First lap guide", "Show or put away the steps from an empty field to your first race", Help, ""),
    command("help.shortcuts", "Show shortcuts", "The list of keys", Help, "?"),
];

/// One line of a menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Entry {
    Run(&'static str),
    Line,
    /// A submenu.
    More(&'static str, &'static [&'static str]),
}

use Entry::{Line, More, Run};

/// What a track adds to the File menu.
pub(super) const FILE: &[&str] = &["file.save", "file.import_road", "file.import_asset", "file.save_starter", "file.export_pack"];

/// The menus a track adds to the menu bar. Every command has one home here
/// (or in [`FILE`]).
pub(super) const MENUS: &[(&str, &[Entry])] = &[
    (
        "Edit",
        &[
            Run("edit.undo"),
            Run("edit.redo"),
            Line,
            Run("edit.duplicate"),
            Run("edit.delete"),
            Line,
            Run("edit.select_all"),
            More("Points", &["edit.stretch_points", "edit.lap_points"]),
            Run("edit.hide"),
            Run("edit.unhide_all"),
            Run("edit.increase"),
            Run("edit.decrease"),
            Line,
            More("Objects", &["object.duplicate", "object.turn_left", "object.turn_right", "object.tip_away", "object.tip_toward", "object.lean_left", "object.lean_right", "object.bigger", "object.smaller", "object.level", "decorate.stamp", "decorate.eyedropper", "decorate.align_road", "decorate.randomize", "decorate.array_road"]),
            More("Texture", &["texture.paint_brush", "texture.eyedropper", "texture.full_width", "texture.flip_uv", "texture.reset_adjust", "texture.capture_look"]),
            Line,
            Run("edit.preferences"),
        ],
    ),
    (
        "Add",
        &[
            Run("road.draw"),
            Run("road.draw_branch"),
            Line,
            Run("add.pipe"),
            Run("add.rails"),
            Run("add.profile"),
            Run("add.branch"),
            Line,
            Run("add.boost"),
            Run("add.recover"),
            More("Surface", &["add.jump", "add.ice", "add.dirt", "add.damage"]),
        ],
    ),
    ("Track", &[Run("track.shapes"), Run("track.reset_bank"), Run("track.smooth"), Run("track.level"), Run("track.mirror"), Line, Run("road.add_node"), Run("road.cut"), Run("road.gap"), Run("road.gap_node"), Run("road.connect"), Run("road.close"), Run("road.splice"), Run("road.jump_plates"), Run("road.normal_points"), Line, Run("goal.window"), Run("goal.start_here"), Run("goal.here"), More("Open roads", &["road.next_end", "road.prev_end", "road.whole", "road.ground", "road.hide", "road.delete"]), Line, Run("track.notices"), Run("track.build"), Run("track.stop")]),
    ("View", &[Run("view.frame"), Run("view.reset"), Run("view.top"), Run("view.textured_road"), Run("view.fly"), Run("view.drive"), Run("view.simulate"), Line, Run("view.quick_add"), Run("view.guides_menu"), Run("view.snap"), Line, Run("view.save"), Run("view.next"), Run("view.forget"), Line, More("Work plane", &["view.plane_up", "view.plane_down", "view.plane_left", "view.plane_right", "view.plane_floor"]), Line, Run("view.nodes"), More("Guides", &["view.grid", "view.stems", "view.markers", "view.coords", "view.compass"])]),
    ("Help", &[Run("help.first_lap"), Run("help.shortcuts")]),
];

/// The toolbar's tools in `mode`, ordered most-used first (what does not fit
/// moves into "More…"). No Race/Build duplication: Play/Sim live in Zone 4 and
/// Build & Test / Stop live in the bottom bar.
pub(super) fn toolbar_groups(mode: Mode) -> &'static [(&'static str, &'static [&'static str])] {
    match mode {
        Mode::Track => &[
            ("Track", &["road.draw", "road.cut", "road.add_node", "road.gap", "road.draw_branch", "track.shapes", "road.connect", "road.close", "road.splice", "goal.window", "track.smooth", "track.level", "track.reset_bank"]),
        ],
        Mode::Surface => &[
            ("Surface", &["add.boost", "add.recover", "add.jump", "add.ice", "add.dirt", "add.damage", "view.quick_add"]),
        ],
        Mode::Decorate => &[
            ("Decorate", &["decorate.stamp", "decorate.eyedropper", "decorate.align_road", "decorate.randomize", "decorate.array_road", "object.level", "object.duplicate"]),
        ],
        Mode::Texture => &[
            ("Texture", &["texture.paint_brush", "texture.eyedropper", "texture.full_width", "texture.flip_uv", "texture.capture_look", "texture.reset_adjust"]),
        ],
    }
}

/// The commands that mean something in the Studio: the track's and the
/// view's. (The ones that edit a selection wait for a mode to be back.)
fn works_in_studio(id: &str) -> bool {
    id.starts_with("file.") && id != "file.import_road" || id.starts_with("view.") && id != "view.quick_add" || matches!(id, "edit.undo" | "edit.redo" | "edit.preferences" | "track.build" | "track.stop" | "track.notices" | "help.first_lap" | "help.shortcuts")
}

/// The toolbar's name for command `id`: crisp 1-2 word verb with uniform
/// typography (no mixed-baseline emoji clutter); full details in hover tip.
pub(super) fn short_name(id: &str) -> &'static str {
    match id {
        "road.draw" => "Draw",
        "track.shapes" => "Shapes",
        "track.reset_bank" => "0° Bank",
        "track.smooth" => "Smooth",
        "track.level" => "Level",
        "track.mirror" => "Mirror",
        "road.draw_branch" | "add.branch" => "Branch",
        "file.import_road" => "Import",
        "road.splice" => "Splice",
        "road.cut" => "Split",
        "road.gap" => "Gap",
        "road.gap_node" => "Gap node",
        "road.connect" => "Connect",
        "road.add_node" => "Node",
        "road.close" => "Close",
        "road.jump_plates" => "Jump ends",
        "goal.window" => "Goals",
        "goal.start_here" => "Start",
        "goal.here" => "Goal",
        "road.next_end" => "Next",
        "road.prev_end" => "Prev",
        "road.whole" => "Whole",
        "road.hide" => "Hide",
        "road.ground" => "Ground",
        "road.delete" => "Del road",
        "add.pipe" => "Pipe",
        "add.rails" => "No rails",
        "add.profile" => "Profile",
        "add.boost" => "Boost",
        "add.recover" => "Recover",
        "add.jump" => "Jump",
        "add.ice" => "Ice",
        "add.dirt" => "Dirt",
        "add.damage" => "Damage",
        "view.quick_add" => "Quick-Add",
        "decorate.stamp" => "Stamp",
        "decorate.eyedropper" | "texture.eyedropper" => "Pick",
        "decorate.align_road" => "Align",
        "decorate.randomize" => "Rand",
        "decorate.array_road" => "Array",
        "texture.paint_brush" => "Paint",
        "texture.full_width" => "Width",
        "texture.flip_uv" => "Flip UV",
        "texture.capture_look" => "Same look",
        "texture.reset_adjust" => "Reset",
        "edit.duplicate" | "object.duplicate" => "Dup",
        "edit.hide" => "Hide",
        "edit.delete" => "Del",
        "object.turn_left" => "Turn L",
        "object.turn_right" => "Turn R",
        "object.bigger" => "Bigger",
        "object.smaller" => "Smaller",
        "object.level" => "Level",
        "track.build" => "Build",
        "track.stop" => "Stop",
        "track.notices" => "Notices",
        "view.drive" => "Drive",
        "view.simulate" => "Simulate",
        id => find(id).map_or("", |c| c.label),
    }
}

/// A key as the toolbar writes it: a letter in lower case, a named key
/// short with a capital ("Delete" → "Del", "Ctrl+D" → "Ctrl+d").
pub(super) fn short_key(chord: &str) -> String {
    let part = |part: &str| match part {
        "Delete" => "Del".to_string(),
        "Escape" => "Esc".to_string(),
        letter if letter.chars().count() == 1 => letter.to_lowercase(),
        named => named.to_string(),
    };
    chord.split('+').map(part).collect::<Vec<_>>().join("+")
}

/// How many buttons of `widths` fit in `available` with `gap` between them;
/// when not all do, room is kept for a `more` button.
pub(super) fn fit(widths: &[f32], available: f32, gap: f32, more: f32) -> usize {
    let all: f32 = widths.iter().sum::<f32>() + gap * widths.len().saturating_sub(1) as f32;
    if all <= available {
        return widths.len();
    }
    let mut used = more;
    widths
        .iter()
        .take_while(|&&width| {
            used += gap + width;
            used <= available
        })
        .count()
}

/// A working mode: its own keys, what a click prefers, and (later) its
/// toolbar and layout. Every command still runs in every mode through the
/// menus and the command bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(super) enum Mode {
    /// The road itself: points, banks, tubes, rails, branches, gaps, and open road ends.
    #[default]
    Track,
    /// What lies on the road: boosts, recover strips, surfaces, textures.
    Surface,
    /// Objects and scenery.
    Decorate,
    /// How things are drawn: designs for roads (later barriers and
    /// objects). Entered and left by hand only (F4, or "Texture mode" in a
    /// right-click menu): selecting something never changes it.
    Texture,
}

impl Mode {
    /// In F-key order (F1 is the first).
    pub const ALL: [Mode; 4] = [Mode::Track, Mode::Surface, Mode::Decorate, Mode::Texture];

    pub fn name(self) -> &'static str {
        match self {
            Mode::Track => "TRACK",
            Mode::Surface => "SURFACE",
            Mode::Decorate => "DECORATE",
            Mode::Texture => "TEXTURE",
        }
    }

    pub fn about(self) -> &'static str {
        match self {
            Mode::Track => "Shape the road: points, banks, tubes, rails, branches, gaps and open road ends come to hand first",
            Mode::Surface => "Dress the road: boosts, recover strips and surfaces come to hand first; points still drag when you are right on them",
            Mode::Decorate => "Place and arrange objects: they are picked before anything else",
            Mode::Texture => "What the road looks like: course looks, textures and colours, for the whole lap or stretch by stretch. Only F4 (or Texture mode in a right-click menu) enters it, and only an F key leaves it",
        }
    }

    pub fn colour(self) -> egui::Color32 {
        match self {
            Mode::Track => egui::Color32::from_rgb(90, 200, 120),
            Mode::Surface => egui::Color32::from_rgb(255, 190, 60),
            Mode::Decorate => egui::Color32::from_rgb(190, 130, 255),
            Mode::Texture => egui::Color32::from_rgb(235, 120, 200),
        }
    }
}

/// What is selected, as far as choosing a mode goes.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub(super) enum Focus {
    #[default]
    Nothing,
    /// A control point of any road.
    Point,
    /// A tube, rail stretch, profile or branch.
    Shape,
    /// A pad, strip or surface patch.
    Pad,
    Object,
    /// A free road selected whole.
    WholeRoad(usize),
    /// A spot on the road (the cursor's lap distance bits).
    Spot(u32),
    /// A marked stretch of road (where it starts and ends, as bits).
    Stretch(u32, u32),
}

impl Focus {
    /// The mode that suits it.
    pub fn mode(self) -> Option<Mode> {
        match self {
            Focus::Nothing => None,
            // The road itself, a node, a spot: its shape. A stretch: what lies on it.
            Focus::Point | Focus::Shape | Focus::WholeRoad(_) | Focus::Spot(_) => Some(Mode::Track),
            Focus::Pad | Focus::Stretch(..) => Some(Mode::Surface),
            Focus::Object => Some(Mode::Decorate),
        }
    }
}

/// One key of a keymap.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Binding {
    /// How the key is written ("Ctrl+S").
    pub chord: &'static str,
    /// The key, when the keymap itself runs the command on it (keys whose
    /// handlers need more than a command, like 1…9 or Delete, are listed
    /// for display only).
    pub key: Option<egui::Key>,
    /// With Ctrl held.
    pub ctrl: bool,
    /// With Shift held; `None`: either way ("?" is Shift+/ on some
    /// keyboards and a key of its own on others).
    pub shift: Option<bool>,
    /// With Alt held.
    pub alt: bool,
    /// Only while the pointer is over the 3D view.
    pub view: bool,
    pub id: &'static str,
}

const fn shown(chord: &'static str, id: &'static str) -> Binding {
    Binding { chord, key: None, ctrl: false, shift: Some(false), alt: false, view: false, id }
}
const fn bound(chord: &'static str, key: egui::Key, id: &'static str) -> Binding {
    Binding { chord, key: Some(key), ctrl: false, shift: Some(false), alt: false, view: false, id }
}
/// Shift+`key`, anywhere.
const fn shifted(chord: &'static str, key: egui::Key, id: &'static str) -> Binding {
    Binding { chord, key: Some(key), ctrl: false, shift: Some(true), alt: false, view: false, id }
}
/// Alt+`key`, anywhere.
const fn alted(chord: &'static str, key: egui::Key, id: &'static str) -> Binding {
    Binding { chord, key: Some(key), ctrl: false, shift: Some(false), alt: true, view: false, id }
}
/// Ctrl+`key` (with Shift too when `shift`), anywhere.
const fn ctrl(chord: &'static str, key: egui::Key, shift: bool, id: &'static str) -> Binding {
    Binding { chord, key: Some(key), ctrl: true, shift: Some(shift), alt: false, view: false, id }
}
/// `key` (with Ctrl when `ctrl`) while the pointer is over the 3D view.
const fn in_view(chord: &'static str, key: egui::Key, ctrl: bool, id: &'static str) -> Binding {
    Binding { chord, key: Some(key), ctrl, shift: Some(false), alt: false, view: true, id }
}

/// Keys that mean the same in every mode — zero contradictions across modes.
pub(super) const GLOBAL_KEYS: &[Binding] = &[
    ctrl("Ctrl+S", egui::Key::S, false, "file.save"),
    ctrl("Ctrl+Z", egui::Key::Z, false, "edit.undo"),
    ctrl("Ctrl+Shift+Z", egui::Key::Z, true, "edit.redo"),
    ctrl("Ctrl+Y", egui::Key::Y, false, "edit.redo"),
    shown("Delete", "edit.delete"),
    ctrl("Ctrl+D", egui::Key::D, false, "edit.duplicate"),
    ctrl("Ctrl+A", egui::Key::A, false, "edit.select_all"),
    bound("H", egui::Key::H, "edit.hide"),
    alted("Alt+H", egui::Key::H, "edit.unhide_all"),
    bound("=", egui::Key::Equals, "edit.increase"),
    bound("-", egui::Key::Minus, "edit.decrease"),
    ctrl("Ctrl+,", egui::Key::Comma, false, "edit.preferences"),
    // Track sculpting & topology (unified across closed and open roads)
    in_view("N", egui::Key::N, false, "road.draw"),
    in_view("E", egui::Key::E, false, "road.add_node"),
    in_view("K", egui::Key::K, false, "road.cut"),
    in_view("J", egui::Key::J, false, "road.connect"),
    Binding { chord: "Shift+J", key: Some(egui::Key::J), ctrl: false, shift: Some(true), alt: false, view: true, id: "road.splice" },
    in_view("M", egui::Key::M, false, "track.shapes"),
    in_view(".", egui::Key::Period, false, "road.next_end"),
    in_view(",", egui::Key::Comma, false, "road.prev_end"),
    in_view("\\", egui::Key::Backslash, false, "track.reset_bank"),
    alted("Alt+S", egui::Key::S, "track.smooth"),
    alted("Alt+L", egui::Key::L, "track.level"),
    alted("Alt+M", egui::Key::M, "track.mirror"),
    // Playtest, Ghost Sim, Build & Test (available in every mode)
    bound("F5", egui::Key::F5, "track.build"),
    shifted("Shift+F5", egui::Key::F5, "track.stop"),
    Binding { chord: "Ctrl+Shift+B", key: Some(egui::Key::B), ctrl: true, shift: Some(true), alt: false, view: false, id: "file.export_pack" },
    Binding { chord: "Ctrl+I", key: Some(egui::Key::I), ctrl: true, shift: Some(false), alt: false, view: false, id: "file.import_asset" },
    alted("Alt+T", egui::Key::T, "view.textured_road"),
    in_view("Z", egui::Key::Z, false, "view.fly"),
    in_view("P", egui::Key::P, false, "view.drive"),
    shifted("Shift+P", egui::Key::P, "view.simulate"),
    // View, Quick-Add, Guides & Work Plane
    bound("F", egui::Key::F, "view.frame"),
    in_view("Home", egui::Key::Home, false, "view.reset"),
    in_view("T", egui::Key::T, false, "view.top"),
    in_view("V", egui::Key::V, false, "view.guides_menu"),
    bound("S", egui::Key::S, "view.snap"),
    shifted("Shift+A", egui::Key::A, "view.quick_add"),
    shown("Alt+Shift+Up", "object.tip_away"),
    shown("Alt+Shift+Down", "object.tip_toward"),
    shown("Alt+Shift+Left", "object.lean_left"),
    shown("Alt+Shift+Right", "object.lean_right"),
    shown("Alt+1…9", "view.save"),
    shown("1…9", "view.next"),
    shown("Alt+Shift+1…9", "view.forget"),
    in_view("Ctrl+Up", egui::Key::ArrowUp, true, "view.plane_up"),
    in_view("Ctrl+Down", egui::Key::ArrowDown, true, "view.plane_down"),
    in_view("Ctrl+Left", egui::Key::ArrowLeft, true, "view.plane_left"),
    in_view("Ctrl+Right", egui::Key::ArrowRight, true, "view.plane_right"),
    in_view("Ctrl+Space", egui::Key::Space, true, "view.plane_floor"),
    Binding { chord: "?", key: Some(egui::Key::Questionmark), ctrl: false, shift: None, alt: false, view: true, id: "help.shortcuts" },
];

/// The keys of `mode` (they win over [`GLOBAL_KEYS`], with zero contradictions).
pub(super) fn mode_keys(mode: Mode) -> &'static [Binding] {
    use egui::Key;
    const TRACK: &[Binding] = &[
        bound("B", Key::B, "road.draw_branch"),
        bound("G", Key::G, "road.gap"),
        bound("O", Key::O, "road.close"),
    ];
    const SURFACE: &[Binding] = &[
        bound("G", Key::G, "road.gap"),
    ];
    const DECORATE: &[Binding] = &[
        shown("Shift+[", "object.turn_left"),
        shown("Shift+]", "object.turn_right"),
        bound("L", Key::L, "object.level"),
        in_view("B", Key::B, false, "decorate.stamp"),
        in_view("I", Key::I, false, "decorate.eyedropper"),
        in_view("A", Key::A, false, "decorate.align_road"),
        in_view("R", Key::R, false, "decorate.randomize"),
        shifted("Shift+R", Key::R, "decorate.array_road"),
        shown("Ctrl+drag", "object.duplicate"),
    ];
    const TEXTURE: &[Binding] = &[
        in_view("B", Key::B, false, "texture.paint_brush"),
        in_view("I", Key::I, false, "texture.eyedropper"),
        in_view("A", Key::A, false, "texture.full_width"),
        in_view("R", Key::R, false, "texture.flip_uv"),
        shifted("Shift+R", Key::R, "texture.reset_adjust"),
        in_view("L", Key::L, false, "texture.capture_look"),
    ];
    match mode {
        Mode::Track => TRACK,
        Mode::Surface => SURFACE,
        Mode::Decorate => DECORATE,
        Mode::Texture => TEXTURE,
    }
}

/// A key the owner set in the settings file (`"keys"`): in one mode, or in
/// every mode (`mode: None`). It replaces the command's own key there.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct UserKey {
    pub mode: Option<Mode>,
    pub id: &'static str,
    /// As written, tidied ("Ctrl+K").
    pub chord: String,
    pub key: egui::Key,
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

/// "Ctrl+Shift+K" → the key and its modifiers (case does not matter).
pub(super) fn parse_chord(text: &str) -> Option<(egui::Key, bool, bool, bool, String)> {
    let (mut ctrl, mut shift, mut alt, mut key) = (false, false, false, None);
    for part in text.split('+').map(str::trim) {
        match part.to_lowercase().as_str() {
            "ctrl" | "control" | "cmd" => ctrl = true,
            "shift" => shift = true,
            "alt" => alt = true,
            name => {
                let named = if name.chars().count() == 1 { name.to_uppercase() } else { part.to_string() };
                key = Some(egui::Key::from_name(&named).or_else(|| egui::Key::from_name(part))?);
            }
        }
    }
    let key = key?;
    let mut chord = String::new();
    for (on, name) in [(ctrl, "Ctrl+"), (shift, "Shift+"), (alt, "Alt+")] {
        if on {
            chord.push_str(name);
        }
    }
    chord.push_str(key.name());
    Some((key, ctrl, shift, alt, chord))
}

/// The owner's keys from the settings file's `"keys"` object:
/// `{ "global": { "edit.undo": "u" }, "track": { "road.cut": "x" } }`.
/// Returns them with a line for each entry that could not be read.
pub(super) fn user_keys(json: &serde_json::Value) -> (Vec<UserKey>, Vec<String>) {
    let (mut keys, mut problems) = (Vec::new(), Vec::new());
    let Some(scopes) = json.as_object() else { return (keys, problems) };
    for (scope, bindings) in scopes {
        let mode = match scope.to_lowercase().as_str() {
            "global" | "all" => None,
            name => match Mode::ALL.into_iter().find(|mode| mode.name().to_lowercase() == name) {
                Some(mode) => Some(mode),
                None => {
                    problems.push(format!("keys: there is no mode \"{scope}\" (use global, track, surface, decorate, texture)"));
                    continue;
                }
            },
        };
        for (id, chord) in bindings.as_object().into_iter().flatten() {
            let Some(command) = find(id) else {
                problems.push(format!("keys: there is no command \"{id}\" (the ; bar lists them)"));
                continue;
            };
            match chord.as_str().and_then(parse_chord) {
                Some((key, ctrl, shift, alt, chord)) => keys.push(UserKey { mode, id: command.id, chord, key, ctrl, shift, alt }),
                None => problems.push(format!("keys: \"{chord}\" for {id} is not a key (write it like \"k\" or \"Ctrl+Shift+K\")")),
            }
        }
    }
    (keys, problems)
}

/// How command `id` is reached by key in `mode` ("" when it has none there).
pub(super) fn key_for(mode: Mode, id: &str) -> &'static str {
    mode_keys(mode).iter().chain(GLOBAL_KEYS).find(|b| b.id == id).map_or("", |b| b.chord)
}

/// The key of command `id` and the mode it works in: `mode` itself when it
/// is this mode's key or one that works everywhere, else the other mode
/// that has it.
pub(super) fn key_anywhere(mode: Mode, id: &str) -> Option<(&'static str, Mode)> {
    match key_for(mode, id) {
        "" => Mode::ALL.into_iter().find_map(|other| mode_keys(other).iter().find(|b| b.id == id).map(|b| (b.chord, other))),
        key => Some((key, mode)),
    }
}

impl TrackTab {
    /// The key of command `id` in `mode` with the owner's keys applied
    /// ("" when it has none).
    pub(super) fn key_of(&self, mode: Mode, id: &str) -> String {
        let user = |scope: Option<Mode>| self.user_keys.iter().find(|key| key.mode == scope && key.id == id);
        match user(Some(mode)).or_else(|| user(None)) {
            Some(key) => key.chord.clone(),
            None => key_for(mode, id).to_string(),
        }
    }

    /// Whether the owner gave command `id` another key that counts in this
    /// mode (its own key then does nothing here).
    fn has_user_key(&self, id: &str) -> bool {
        self.user_keys.iter().any(|k| k.id == id && (k.mode.is_none() || k.mode == Some(self.mode)))
    }

    /// Another command that `chord` runs in `scope` (`None`: in some mode).
    pub(super) fn key_taken(&self, scope: Option<Mode>, id: &str, chord: &str) -> Option<&'static Command> {
        let modes: &[Mode] = match &scope {
            Some(mode) => std::slice::from_ref(mode),
            None => &Mode::ALL,
        };
        COMMANDS.iter().filter(|c| c.id != id).find(|c| modes.iter().any(|&mode| self.key_of(mode, c.id).eq_ignore_ascii_case(chord)))
    }

    /// As [`key_anywhere`], with the owner's keys.
    pub(super) fn key_of_anywhere(&self, id: &str) -> Option<(String, Mode)> {
        let here = self.key_of(self.mode, id);
        if !here.is_empty() {
            return Some((here, self.mode));
        }
        if let Some(key) = self.user_keys.iter().find(|key| key.id == id && key.mode.is_some()) {
            return key.mode.map(|mode| (key.chord.clone(), mode));
        }
        key_anywhere(self.mode, id).map(|(key, mode)| (key.to_string(), mode))
    }
}

/// Stands for "the cursor on the road" in the command bar.
pub(super) const CURSOR: &str = "⌖";
/// Stands for "a node (control point)" in the command bar.
pub(super) const NODE: &str = "⏺";

/// A description as the command bar writes it: the cursor and nodes as
/// their signs, so lines are short.
pub(super) fn brief(text: &str) -> String {
    let mut text = text.to_string();
    for (long, short) in [
        ("at the cursor", format!("at {CURSOR}")),
        ("around the cursor", format!("around {CURSOR}")),
        ("nearest the cursor", format!("nearest {CURSOR}")),
        ("from the cursor", format!("from {CURSOR}")),
        ("the cursor", CURSOR.to_string()),
        ("control points", format!("{NODE}s")),
        ("control point", NODE.to_string()),
        ("a new node", format!("a new {NODE}")),
        ("the node", format!("the {NODE}")),
        ("a node", format!("a {NODE}")),
        ("the selected point", format!("the selected {NODE}")),
    ] {
        text = text.replace(long, &short);
    }
    text
}

/// The command with `id`.
pub(super) fn find(id: &str) -> Option<&'static Command> {
    COMMANDS.iter().find(|c| c.id == id)
}

/// Commands matching `query`: every word of it is in the label, the
/// description, the category or the id; labels that start with the query
/// come first, otherwise menu order.
pub(super) fn search(query: &str) -> Vec<&'static Command> {
    let query = query.trim().to_lowercase();
    let words: Vec<&str> = query.split_whitespace().collect();
    let mut found: Vec<&'static Command> = COMMANDS
        .iter()
        .filter(|c| {
            let text = format!("{} {} {} {}", c.label, c.about, c.category.name(), c.id).to_lowercase();
            words.iter().all(|w| text.contains(w))
        })
        .collect();
    found.sort_by_key(|c| !c.label.to_lowercase().starts_with(&query));
    found
}

/// The open command bar.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct CommandBar {
    pub query: String,
    /// Which match is picked.
    pub picked: usize,
}

/// What a line of the command bar does.
#[derive(Clone, Copy)]
enum Go {
    Run(&'static str),
    Item(crate::layout_doc::EffectRef),
    Object(ObjectId),
    Point(usize),
    Road(usize),
    Set(fn(&mut TrackTab)),
}

/// A line of the command bar.
struct Found {
    name: String,
    about: String,
    go: Go,
}

/// The settings `#` finds: name, other words for it with where it is, and how
/// to get there.
const SETTINGS: &[(&str, &str, fn(&mut TrackTab))] = &[
    ("Theme", "Colours of the editor · Preferences, View", |t| t.open_prefs(super::prefs::Page::View)),
    ("Snap grid", "Grid for dragged points: S switches it, its size is in the toolbar's Snap", |t| t.status = "The grid's size is in the toolbar: Snap. S switches it".into()),
    ("Trackpad", "What two fingers do in the 3D view · Preferences, View", |t| t.open_prefs(super::prefs::Page::View)),
    ("Camera speed", "Free camera, always-on WASD keys · Preferences, View", |t| t.open_prefs(super::prefs::Page::View)),
    ("Keys", "Shortcuts of every command · Preferences, Keys", |t| t.open_prefs(super::prefs::Page::Keys)),
    ("Panels", "Where Inspect, Outliner, Assets and Textures are · Preferences, Panels", |t| t.open_prefs(super::prefs::Page::Panels)),
    ("Test in", "Native game or Dolphin, race or time attack, rivals, controller, old builds · Preferences, Test", |t| t.open_prefs(super::prefs::Page::Test)),
    ("Course slot", "The retail course this track replaces, minimap · Inspect with nothing selected", |t| t.show_course_settings()),
    ("Road width", "Of the whole track · Inspect with nothing selected", |t| t.show_course_settings()),
    ("Node spacing and curve", "Checkpoint nodes, spline · Inspect with nothing selected", |t| t.show_course_settings()),
    ("Start line and goals", "Where the race starts and ends, laps", |t| t.goals_open = true),
    ("Sky and mood", "Skybox, layers, surroundings · Studio, Sky & surroundings", |t| t.set_studio(Some(super::studio::Section::World))),
    ("Fog", "Colour, near and far, over time · Studio, Sky & surroundings", |t| t.set_studio(Some(super::studio::Section::World))),
    ("Fall-off height", "How low a racer is out, death plane · Studio, Zones & rules", |t| t.set_studio(Some(super::studio::Section::Zones))),
    ("Wall heights", "Guardrails along a stretch · Studio, Walls & lights", |t| t.set_studio(Some(super::studio::Section::Walls))),
    ("Paths", "Game disc, native game, Dolphin", |t| t.wants_paths = true),
];

const NEED_CURSOR: &str = "Click the road first: the cursor says where it goes";
const NEED_CLOSED: &str = "The lap road is open: close it first";
const NEED_OBJECT: &str = "Select an object first";

/// Whether command `id` needs a road of normal points.
fn needs_normal_points(id: &str) -> bool {
    id.starts_with("add.")
        || (id.starts_with("road.") && !matches!(id, "road.add_node" | "road.normal_points"))
        || id.starts_with("texture.")
        || matches!(id, "file.save_starter" | "track.shapes")
}

impl TrackTab {
    /// Why command `id` cannot run now (`Ok` when it can).
    pub(super) fn command_state(&self, id: &str) -> Result<(), String> {
        let open = self.doc.layout.open;
        let need = |ok: bool, why: &str| if ok { Ok(()) } else { Err(why.to_string()) };
        let selected = self.doc.picked().is_some() || !self.doc.selected().is_empty() || !self.objects.is_empty() || self.whole_road.is_some();
        match id {
            "edit.undo" => need(self.doc.can_undo() || self.road_draw.is_some() || self.road_put_away.is_some(), "Nothing to undo"),
            "edit.redo" => need(self.doc.can_redo(), "Nothing to redo"),
            "edit.delete" => need(selected || self.group.is_some() || self.picked_section().is_some(), "Nothing is selected"),
            "edit.stretch_points" => need(!open, "The lap road is open: Shift+click its points or drag a box round them").and(need(self.timeline.range.is_some(), "Mark a stretch first (Shift+click the road)")),
            "edit.duplicate" => need(!self.doc.selected().is_empty() || !self.objects.is_empty() || self.picked_section().is_some(), "Select items or objects first"),
            "edit.hide" => need(!self.doc.selected().is_empty(), "Select items first"),
            id if id.starts_with("add.") => need(!open, NEED_CLOSED),
            "road.draw_branch" => need(!open && self.preview.track.is_some(), NEED_CLOSED),
            "road.normal_points" => need(self.doc.layout.is_course_road(), "The road has normal points already"),
            "road.cut" => need(self.cut_target().is_some(), "Select a control point, or click the road, to say where"),
            "road.add_node" => need(self.doc.picked().is_some() || self.doc.route_point().is_some(), "Select the node it goes after"),
            "road.connect" => need(self.doc.picked().is_some_and(|(road, i)| self.end_of(road, i).is_some()), "Select a road end first (a ringed point)"),
            "road.gap" => need(!open, "The lap road is open: it has a gap wherever a road ends").and(need(self.timeline.cursor.is_some() || self.timeline.range.is_some() || self.route_cursor().is_some(), NEED_CURSOR)),
            "road.gap_node" => self.gap_in_hand().map(|_| ()),
            "goal.start_here" => self.can_start_here(),
            "goal.here" => self.can_goal_here(),
            "road.splice" => match self.whole_road {
                Some(road) => self.splice_of(road).map(|_| ()),
                None => Err("Select a road whole first: click its body".into()),
            },
            "road.next_end" | "road.prev_end" => need(!self.ends().is_empty(), "No road has ends: split the lap road, or draw a road"),
            "road.whole" => need(matches!(self.doc.picked(), Some((RoadId::Free(_), _))), "Select a point of a road beside the lap first"),
            "road.ground" => need(self.road_in_hand().is_some() || self.branch_in_hand().is_some(), "Select a road beside the lap or a branch first"),
            "road.hide" | "road.delete" => need(self.road_in_hand().is_some(), "Select a road beside the lap first (a point of it, or the road whole)"),
            "road.close" => need(open, "The lap road is already closed").and(need(self.doc.layout.points.len() >= 3, "A loop needs three points")),
            "track.build" => match self.preview.issues.iter().find(|i| i.severity == gx_track::layout::Severity::Error) {
                Some(problem) => Err(problem.message.clone()),
                None => need(self.build_rx.is_none(), "A build is already running"),
            },
            "track.stop" => need(self.session.is_some(), "No race is running"),
            id if id.starts_with("object.") => need(!self.objects.is_empty(), NEED_OBJECT),
            "view.drive" | "view.simulate" => need(self.preview.track.is_some(), NEED_CLOSED),
            "view.save" => need(self.view3d.bookmarks.iter().any(Option::is_none), "All nine camera views are taken: Alt+number replaces one"),
            "view.next" => need(self.view3d.bookmarks.iter().any(Option::is_some), "No camera view is saved yet (Alt+1…9 saves one)"),
            "view.forget" => need(self.view3d.current_bookmark.is_some(), "The camera is not at a saved view: press its number first, or right-click its box"),
            id => need(find(id).is_some(), "There is no such command"),
        }
    }

    /// The cursor on a branch's route B, when that is the route the
    /// timeline shows: (branch, its fork, the route's length, the cursor on
    /// the lap's ruler).
    pub(super) fn route_cursor(&self) -> Option<(usize, f32, f32, f32)> {
        let k = self.timeline.route?;
        let at = self.timeline.route_cursor?;
        Some((k, self.doc.layout.branches.get(k)?.from, self.route_length(k)?, at))
    }

    /// The stretch marked on a branch's road, when that is the route the
    /// timeline shows: (branch, from, to) along that road from its fork.
    pub(super) fn route_stretch(&self) -> Option<(usize, f32, f32)> {
        let k = self.timeline.route?;
        let (from, to) = self.timeline.route_range?;
        let fork = self.doc.layout.branches.get(k)?.from;
        Some((k, from - fork, to - fork))
    }

    /// The textured section picked, in Texture mode (Delete and Duplicate
    /// act on it there).
    pub(super) fn picked_section(&self) -> Option<super::sections::Piece> {
        self.designer.piece.filter(|_| self.mode == Mode::Texture)
    }

    /// Take an `add.…` command in hand, or put it away when it is there.
    fn take_in_hand(&mut self, command: &'static Command) {
        let again = self.placing == Some(command.id);
        self.put_tools_away();
        if again {
            self.status = format!("{}: put away", short_name(command.id));
        } else {
            self.placing = Some(command.id);
            (self.timeline.cursor, self.timeline.range) = (None, None);
            self.status = format!("{}: click the road where it goes (Esc stops)", command.label);
        }
    }

    /// No brush, picker or tool in hand.
    pub(super) fn put_tools_away(&mut self) {
        (self.placing, self.stamp, self.paint_brush, self.eyedropper) = (None, None, None, false);
    }

    /// Put the thing in hand on the road at `at`; it stays in hand.
    pub(super) fn place_in_hand(&mut self, at: super::RoadAt) {
        let Some(id) = self.placing.take() else { return };
        self.timeline.range = None;
        match at {
            super::RoadAt::Lap(spot) => {
                self.show_route(None);
                self.timeline.cursor = Some(spot.distance);
                self.cursor_across = Some((None, spot.lateral));
            }
            super::RoadAt::Route(k, spot) => {
                self.click_route_road(k, spot.distance, false);
                self.cursor_across = Some((Some(k), spot.lateral));
            }
        }
        self.run_key_at_mark(id);
        // The mark was only for this one.
        (self.timeline.cursor, self.timeline.route_cursor) = (None, None);
        self.placing = Some(id);
    }

    /// Run command `id` (refused with its reason when unavailable).
    pub(super) fn run_command(&mut self, id: &str) -> Result<(), String> {
        self.command_state(id)?;
        if self.doc.layout.is_course_road() && needs_normal_points(id) {
            return self.offer_normal_points(find(id).map(|command| command.id));
        }
        // No place is marked on the road: the next clicks say where.
        if let Some(command) = find(id).filter(|c| c.id.starts_with("add."))
            && (self.placing.is_some() || (self.timeline.cursor.is_none() && self.route_cursor().is_none()))
        {
            self.take_in_hand(command);
            return Ok(());
        }
        let cursor = self.timeline.cursor.unwrap_or(0.0);
        let objects = self.objects.clone();
        // With the cursor on a branch's route B (the route the timeline
        // shows), pads and stretches go there; a branch itself is the lap's.
        let on_route = self.route_cursor();
        let add = move |tab: &mut Self, kind: LaneKind| {
            let route_kind = match kind {
                LaneKind::Boost => LaneKind::RouteBoost,
                LaneKind::Recover => LaneKind::RouteRecover,
                LaneKind::Surface => LaneKind::RouteSurface,
                LaneKind::Rails => LaneKind::RouteRails,
                LaneKind::Profiles => LaneKind::RouteProfiles,
                LaneKind::Shape => LaneKind::RouteShape,
                other => other,
            };
            // One undo step with the move across the road that follows.
            tab.doc.begin_gesture();
            let result = match on_route {
                Some((k, fork, length, at)) if route_kind != kind => {
                    tab.add_default(route_kind, at, Some((k, fork, length)))
                }
                _ => tab.add_default(kind, cursor, None),
            };
            if result.is_ok() {
                tab.put_across_at_cursor();
            }
            tab.doc.end_gesture();
            result
        };
        let surface = |tab: &mut Self, layer: usize| {
            tab.timeline.surface = layer;
            add(tab, LaneKind::Surface)
        };
        use gx_formats::coli_layout::{SURFACE_DAMAGE, SURFACE_DIRT, SURFACE_JUMP, SURFACE_SLIP};
        let result = match id {
            "file.save" => {
                self.save_layout();
                Ok(())
            }
            "file.import_road" => {
                self.open_import();
                Ok(())
            }
            "file.import_asset" => {
                let shelf = if self.mode == Mode::Texture {
                    crate::library::Shelf::Textures
                } else {
                    crate::library::Shelf::Models
                };
                self.import_asset_dialog(shelf);
                Ok(())
            }
            "file.save_starter" => {
                let name = self.workspace.root().file_name().map_or_else(|| "My track".into(), |n| n.to_string_lossy().into_owned());
                let name = crate::presets::free_track_name(&name);
                let starter = crate::presets::Starter { name, about: String::new(), layout: self.doc.layout.clone() };
                self.keep_preset(crate::presets::Preset::Track(Box::new(starter)));
                Ok(())
            }
            "file.export_pack" => {
                self.open_pack_export();
                Ok(())
            }
            "edit.undo" => {
                if !self.undo_road_drawing() {
                    self.doc.undo();
                }
                Ok(())
            }
            "edit.redo" => {
                self.doc.redo();
                Ok(())
            }
            "edit.delete" if self.picked_section().is_some() => {
                let piece = self.picked_section().expect("checked");
                self.delete_piece(piece)
            }
            "edit.duplicate" if self.picked_section().is_some() => {
                let piece = self.picked_section().expect("checked");
                self.duplicate_piece(piece)
            }
            "edit.delete" if self.group.as_ref().is_some_and(|g| g.points.len() >= 2) => self.delete_group(),
            "edit.stretch_points" => self.select_stretch_points(),
            "edit.lap_points" => {
                self.select_group(RoadId::Lap, (0..self.doc.layout.points.len()).collect());
                Ok(())
            }
            "track.shapes" => {
                self.shapes.open = !self.shapes.open;
                Ok(())
            }
            id @ ("view.grid" | "view.stems" | "view.markers" | "view.coords" | "view.compass") => {
                let on = self.guides.toggle(id).ok_or("no such guide")?;
                self.guides_changed = true;
                self.status = format!("{}: {}", find(id).map_or(id, |c| c.label), if on { "on" } else { "off" });
                Ok(())
            }
            "edit.delete" => {
                if !objects.is_empty() {
                    self.objects.clear();
                    self.doc.remove_objects(&objects)
                } else if let Some(road) = self.whole_road.take() {
                    self.doc.remove_road(road)
                } else if let Some((road, i)) = self.doc.road_point() {
                    self.doc.delete_road_point(road, i)
                } else if let Some(i) = self.doc.selection() {
                    self.doc.delete(i)
                } else {
                    self.doc.remove_selected();
                    Ok(())
                }
            }
            "edit.duplicate" | "object.duplicate" if !objects.is_empty() => {
                let step = self.doc.layout.width.max(40.0);
                self.doc.duplicate_objects(&objects, [step, 0.0, 0.0]).map(|copies| self.objects = copies)
            }
            "edit.duplicate" => {
                self.doc.duplicate_selected();
                Ok(())
            }
            "edit.select_all" => {
                self.doc.select_all();
                Ok(())
            }
            "edit.hide" => {
                self.doc.toggle_hidden_selected();
                Ok(())
            }
            "add.boost" => add(self, LaneKind::Boost),
            "add.recover" => add(self, LaneKind::Recover),
            "add.jump" => surface(self, SURFACE_JUMP),
            "add.ice" => surface(self, SURFACE_SLIP),
            "add.dirt" => surface(self, SURFACE_DIRT),
            "add.damage" => surface(self, SURFACE_DAMAGE),
            "add.pipe" => add(self, LaneKind::Shape),
            "add.rails" => add(self, LaneKind::Rails),
            "add.profile" => add(self, LaneKind::Profiles),
            "add.branch" => add(self, LaneKind::Branches),
            "road.draw" => {
                self.start_road_drawing();
                Ok(())
            }
            "road.draw_branch" => {
                self.start_drawing();
                Ok(())
            }
            "road.add_node" => match (self.doc.picked(), self.doc.route_point()) {
                (Some((road, after)), _) => self.add_node(road, after),
                (None, Some((k, i))) => self.add_route_node(k, i),
                (None, None) => Err("Select a node first".to_string()),
            },
            // With no point selected: at the cursor itself (a node is added there).
            "road.cut" if self.doc.picked().is_none() && !self.doc.layout.open && self.timeline.cursor.is_some() && self.timeline.route.is_none() => self.split_here(RoadId::Lap, cursor, true),
            "road.cut" => match self.cut_target() {
                Some((road, at)) => self.cut_at(road, at),
                None => Err("Select a control point first".to_string()),
            },
            "road.close" => self.doc.close_road(RoadId::Lap),
            "goal.window" => {
                self.goals_open = true;
                Ok(())
            }
            "goal.start_here" => self.start_here(),
            "goal.here" => self.goal_here(),
            "road.connect" => self.connect_end(),
            "road.gap_node" => {
                let k = self.gap_in_hand()?;
                let point = self.doc.add_gap_node(k)?;
                self.status = format!("node {point} added in the gap: no road at it, it bends the way across");
                Ok(())
            }
            "road.next_end" => self.step_end(true),
            "road.prev_end" => self.step_end(false),
            "road.whole" => match self.doc.picked() {
                Some((RoadId::Free(r), _)) => {
                    self.select_whole_road(r);
                    Ok(())
                }
                _ => Err("Select a point of a road beside the lap first".to_string()),
            },
            "road.hide" => match self.road_in_hand() {
                Some(r) => {
                    let hidden = self.doc.layout.roads.get(r).is_some_and(|road| road.hidden);
                    self.status = format!("road {}: {}", r + 1, if hidden { "shown" } else { "hidden (left out of builds)" });
                    self.doc.set_road_hidden(r, !hidden)
                }
                None => Err("Select a road beside the lap first".to_string()),
            },
            "road.ground" => {
                let now = |on: bool| if on { "solid ground (no rails; the game does not follow it)" } else { "a plain road again" };
                match (self.road_in_hand(), self.branch_in_hand()) {
                    (Some(r), _) => {
                        let on = !self.doc.layout.roads.get(r).is_some_and(|road| road.ground);
                        self.doc.set_road_ground(r, on).map(|()| self.status = format!("road {}: {}", r + 1, now(on)))
                    }
                    (None, Some(k)) => {
                        let on = !self.doc.layout.branches[k].ground;
                        self.doc.set_branch_ground(k, on).map(|()| self.status = format!("branch B{}: {}", k + 1, now(on)))
                    }
                    (None, None) => Err("Select a road beside the lap or a branch first".to_string()),
                }
            }
            "road.delete" => match self.road_in_hand() {
                Some(r) => {
                    self.whole_road = None;
                    self.doc.select_point(None);
                    self.doc.remove_road(r)
                }
                None => Err("Select a road beside the lap first".to_string()),
            },
            // With the cursor on a branch's road, the gap is in that road.
            "road.gap" => match on_route {
                Some((k, fork, _, at)) => {
                    let (from, to) = self.timeline.route_range.unwrap_or((at, at + 250.0));
                    self.open_route_gap(k, from - fork, to - fork)
                }
                None => {
                    let (from, to) = self.timeline.range.unwrap_or((cursor, cursor + 250.0));
                    self.open_gap(from, to)
                }
            },
            "road.splice" => match self.whole_road {
                Some(road) => self.splice_road(road),
                None => Err("Select a road whole first".to_string()),
            },
            "road.normal_points" => self.offer_normal_points(None),
            "road.jump_plates" => {
                let on = !self.doc.layout.jump_at_ends;
                self.status = format!("jump plates at road ends: {}", if on { "on" } else { "off" });
                self.doc.set_jump_at_ends(on)
            }
            "edit.unhide_all" => self.unhide_all(),
            "edit.increase" => self.scale_or_widen(true),
            "edit.decrease" => self.scale_or_widen(false),
            "track.reset_bank" => self.reset_bank_or_yaw(),
            "track.smooth" => self.smooth_selected_points(),
            "track.level" => {
                if !objects.is_empty() {
                    self.run_command("object.level")
                } else {
                    self.level_selected_points()
                }
            }
            "track.mirror" => self.mirror_selected_points(),
            "track.build" => {
                self.build_and_test();
                Ok(())
            }
            "track.stop" => {
                self.unpatch();
                if let Some(mut session) = self.session.take() {
                    std::thread::spawn(move || session.stop());
                }
                self.status = "Dolphin stopped".into();
                Ok(())
            }
            "track.notices" => {
                self.notices_open = !self.notices_open;
                Ok(())
            }
            "object.turn_left" | "object.turn_right" | "object.tip_away" | "object.tip_toward" | "object.lean_left" | "object.lean_right" => self.turn_nudge(id, 15.0),
            "object.bigger" => self.doc.edit_objects(&objects, |_, _, scale| *scale = (*scale * 1.25).min(1000.0)),
            "object.smaller" => self.doc.edit_objects(&objects, |_, _, scale| *scale = (*scale * 0.8).max(0.01)),
            "object.level" => {
                let heights: Vec<(ObjectId, Option<f32>)> =
                    objects.iter().map(|&id| (id, crate::objects::object_asset(&self.doc.layout, id).and_then(|o| self.road_height_near(o.1)))).collect();
                heights.into_iter().try_for_each(|(id, y)| match y {
                    Some(y) => self.doc.edit_objects(&[id], |p, _, _| p[1] = y),
                    None => Err("There is no road to level with".to_string()),
                })
            }
            "decorate.stamp" => {
                self.toggle_stamp_brush();
                Ok(())
            }
            "decorate.eyedropper" => {
                let on = !self.eyedropper;
                self.put_tools_away();
                self.eyedropper = on;
                if on {
                    self.status = "Eyedropper: click any placed object in 3D to equip it as a Stamp (Esc cancels)".into();
                }
                Ok(())
            }
            "decorate.align_road" => {
                if let Some(stamp) = &mut self.stamp {
                    stamp.align_road = !stamp.align_road;
                    self.status = format!("Stamp align to road: {}", if stamp.align_road { "ON" } else { "OFF" });
                } else {
                    self.stamp_align_default = !self.stamp_align_default;
                    self.status = format!("Stamp align to road: {}", if self.stamp_align_default { "ON" } else { "OFF" });
                }
                Ok(())
            }
            "decorate.randomize" => {
                if let Some(stamp) = &mut self.stamp {
                    stamp.randomize = !stamp.randomize;
                    self.status = format!("Stamp randomize yaw/scale: {}", if stamp.randomize { "ON" } else { "OFF" });
                } else {
                    self.stamp_rand_default = !self.stamp_rand_default;
                    self.status = format!("Stamp randomize yaw/scale: {}", if self.stamp_rand_default { "ON" } else { "OFF" });
                }
                Ok(())
            }
            "decorate.array_road" => {
                self.open_array_dialog();
                Ok(())
            }
            "texture.paint_brush" => {
                self.toggle_paint_brush();
                Ok(())
            }
            "texture.eyedropper" => {
                let on = !self.eyedropper;
                self.put_tools_away();
                self.eyedropper = on;
                if on {
                    self.status = "Eyedropper: click any road spot or painted area in 3D to sample its texture (Esc cancels)".into();
                }
                Ok(())
            }
            "texture.full_width" => {
                if let Some(brush) = &mut self.paint_brush {
                    brush.full_width = !brush.full_width;
                    self.status = format!("Paint brush width: {}", if brush.full_width { "Full road" } else { "Half strip" });
                } else {
                    self.paint_full_width_default = !self.paint_full_width_default;
                    self.status = format!("Paint brush width: {}", if self.paint_full_width_default { "Full road" } else { "Half strip" });
                }
                Ok(())
            }
            "texture.flip_uv" => self.flip_selected_mesh_uv(),
            "texture.reset_adjust" => self.reset_selected_texture_adjust(),
            "texture.capture_look" => match self.designer.last_course {
                Some((stage, at)) => {
                    self.look_like_course(stage, Some(at));
                    Ok(())
                }
                None => Err("Choose a course under \"Looks like\" first (Texture mode)".into()),
            },
            "view.textured_road" => {
                self.view3d.show_textures = Some(!self.road_is_textured());
                self.status = format!("Textured road preview: {}", if self.view3d.show_textures == Some(true) { "ON" } else { "OFF" });
                Ok(())
            }
            "view.reset" => {
                self.reset_camera();
                Ok(())
            }
            "view.top" => {
                self.toggle_top_view();
                Ok(())
            }
            "view.fly" => {
                self.toggle_fly();
                Ok(())
            }
            "view.drive" => {
                self.toggle_play();
                Ok(())
            }
            "view.simulate" => {
                self.toggle_sim();
                Ok(())
            }
            "view.frame" => {
                self.frame_selection_in_3d();
                Ok(())
            }
            "view.quick_add" => {
                if self.view3d.quick_add_at.is_some() {
                    self.view3d.quick_add_at = None;
                } else {
                    let pos = self.view_rect.map(|r| {
                        self.pointer
                            .map_or(r.center(), |p| r.min + egui::vec2(p[0], p[1]))
                    });
                    self.view3d.quick_add_at = pos;
                    self.view3d.guides_menu_at = None;
                }
                Ok(())
            }
            "view.guides_menu" => {
                if self.view3d.guides_menu_at.is_some() {
                    self.view3d.guides_menu_at = None;
                } else {
                    let pos = self.view_rect.map(|r| {
                        self.pointer
                            .map_or(r.center(), |p| r.min + egui::vec2(p[0], p[1]))
                    });
                    self.view3d.guides_menu_at = pos;
                    self.view3d.quick_add_at = None;
                }
                Ok(())
            }
            "view.snap" => {
                self.timeline.snap = !self.timeline.snap;
                self.view3d.point_grid = if self.timeline.snap {
                    Some(self.view3d.point_grid.unwrap_or(10.0))
                } else {
                    None
                };
                self.status = format!(
                    "snapping: {}",
                    if self.timeline.snap { "on (10 u grid + lap strip)" } else { "off" }
                );
                Ok(())
            }
            "view.plane_floor" => {
                self.face_plane(crate::work_plane::Plane::Floor);
                Ok(())
            }
            "view.plane_up" | "view.plane_down" | "view.plane_left" | "view.plane_right" => {
                use crate::work_plane::Shift;
                let dir = match id {
                    "view.plane_up" => Shift::Up,
                    "view.plane_down" => Shift::Down,
                    "view.plane_left" => Shift::Left,
                    _ => Shift::Right,
                };
                self.shift_plane(dir);
                Ok(())
            }
            "view.nodes" => {
                self.view3d.show_nodes = !self.view3d.show_nodes;
                Ok(())
            }
            "view.save" => {
                let k = self.view3d.bookmarks.iter().position(Option::is_none).ok_or("no free camera view")?;
                self.view3d.bookmarks[k] = Some(self.camera);
                self.view3d.current_bookmark = Some(k);
                self.status = format!("camera view {} saved (press {} to return to it)", k + 1, k + 1);
                Ok(())
            }
            "view.next" => {
                let from = self.view3d.current_bookmark.map_or(0, |k| k + 1);
                let k = (0..9).map(|step| (from + step) % 9).find(|&k| self.view3d.bookmarks[k].is_some()).ok_or("no saved camera view")?;
                if let Some(camera) = self.view3d.bookmarks[k] {
                    self.camera = camera;
                    self.view3d.current_bookmark = Some(k);
                    self.free_camera = true;
                }
                Ok(())
            }
            "view.forget" => {
                if let Some(k) = self.view3d.current_bookmark {
                    self.forget_view(k);
                }
                Ok(())
            }
            "help.first_lap" => {
                self.first_lap.toggle = true;
                self.show_tab(super::SideTab::Inspect);
                Ok(())
            }
            "help.shortcuts" => {
                self.view3d.help_open = !self.view3d.help_open;
                Ok(())
            }
            "edit.preferences" => {
                self.prefs.open = !self.prefs.open;
                Ok(())
            }
            _ => Err("There is no such command".to_string()),
        };
        if result.is_ok() {
            self.last_edit = std::time::Instant::now();
        }
        result
    }

    /// Mode keys, while nothing is being typed: F1…F4 switch the mode; global
    /// keys and the mode's own plain keys run their commands.
    pub(super) fn mode_input(&mut self, ctx: &egui::Context) {
        if ctx.wants_keyboard_input() || self.bar.is_some() {
            return;
        }
        // While holding right-click to fly, WASD/E/Q/Space/C belong to the camera.
        if ctx.input(|i| i.pointer.secondary_down()) {
            return;
        }
        // (So do they while it flies by itself; the other keys stay the tools'.)
        if self.view3d.flying && ctx.input(|i| !i.modifiers.ctrl && !i.modifiers.command && !i.modifiers.alt && i.keys_down.iter().any(|&key| super::view3d::flies_with(key) && i.key_pressed(key))) {
            return;
        }
        let function_keys = [egui::Key::F1, egui::Key::F2, egui::Key::F3, egui::Key::F4];
        if let Some(k) = function_keys.iter().position(|&key| ctx.input(|i| i.key_pressed(key) && !i.modifiers.any())) {
            self.set_studio(None);
            self.set_mode(Mode::ALL[k]);
            return;
        }
        if ctx.input(|i| i.key_pressed(egui::Key::F6) && !i.modifiers.any()) {
            self.toggle_studio();
            return;
        }
        // (A quick press can begin and end within one frame: Shift is up
        // again by now, but the key itself says it was held.)
        let held = ctx.input(|i| {
            let held = i.events.iter().fold(i.modifiers, |held, event| match event {
                egui::Event::Key { pressed: true, repeat: false, modifiers, .. } => held | *modifiers,
                _ => held,
            });
            (held.ctrl || held.command, held.shift, held.alt)
        });
        let studio = self.studio_open;
        let allowed = |id: &str| !studio || works_in_studio(id);
        let drawing = self.draw.is_some() || self.road_draw.is_some();
        // The keys that mean the same everywhere (not while a road or
        // branch is drawn: there the plain keys draw), unless the owner
        // gave that command another key.
        let global = GLOBAL_KEYS
            .iter()
            .find(|b| {
                b.key.is_some_and(|key| ctx.input(|i| i.key_pressed(key)))
                    && (b.ctrl, b.shift.unwrap_or(held.1), b.alt) == held
                    && !(b.view && self.pointer.is_none())
                    && !(drawing && !b.ctrl && b.id != "view.fly")
                    // A key held to fly is not a Ctrl shortcut (its repeats would run it again and again).
                    && !(b.ctrl && b.key.is_some_and(|key| !self.view3d.keys.shortcut_free(key)))
                    && allowed(b.id)
                    && !self.has_user_key(b.id)
            })
            .map(|b| b.id);
        if drawing {
            if let Some(id) = global {
                self.run_key(id);
            }
            return;
        }
        // The owner's keys first (this mode's, then the ones for every mode).
        let user = [Some(self.mode), None].into_iter().find_map(|scope| self.user_keys.iter().find(|k| k.mode == scope && (k.ctrl, k.shift, k.alt) == held && ctx.input(|i| i.key_pressed(k.key))).map(|k| k.id));
        // Then the mode's own plain keys, unless the owner moved that command elsewhere.
        let own = || {
            mode_keys(self.mode)
                .iter()
                .find(|b| b.key.is_some_and(|key| ctx.input(|i| i.key_pressed(key))) && !self.has_user_key(b.id))
                .map(|b| b.id)
                .filter(|_| held == (false, false, false))
        };
        if let Some(id) = user.or_else(own).filter(|id| allowed(id)).or(global) {
            self.run_key(id);
        }
    }

    /// Run command `id` for its key.
    fn run_key(&mut self, id: &'static str) {
        // "Add" keys act where the pointer is on the road.
        if id.starts_with("add.")
            && let Some(at) = self.pointer_lap
        {
            self.timeline.cursor = Some(at);
        }
        self.run_key_at_mark(id);
    }

    /// Run command `id` and say what it did.
    fn run_key_at_mark(&mut self, id: &'static str) {
        let before = self.status.clone();
        match self.run_command(id) {
            // The command's own words win; otherwise say what ran.
            Ok(()) => {
                if let Some(command) = find(id).filter(|_| self.status == before) {
                    self.status = command.label.to_string();
                }
            }
            Err(reason) => self.status = reason,
        }
    }

    /// The lap road's control point nearest lap distance `at`.
    pub(super) fn point_near(&self, at: f32) -> Option<usize> {
        let points = &self.preview.markers.points;
        (0..points.len().min(self.doc.layout.points.len())).min_by(|&a, &b| (points[a] - at).abs().total_cmp(&(points[b] - at).abs()))
    }

    /// Where "Cut road at a point" cuts: the selected control point, else
    /// the lap point nearest the cursor.
    fn cut_target(&self) -> Option<(RoadId, usize)> {
        self.doc.picked().or_else(|| Some((RoadId::Lap, self.point_near(self.timeline.cursor?)?)))
    }

    /// The lap's length as previewed (0 without a lap).
    pub(super) fn lap_length(&self) -> f32 {
        self.samples().and_then(|track| track.1.last().map(|sample| sample.distance)).unwrap_or(0.0)
    }

    /// Open a gap in the lap road from `from` to `to`.
    pub(super) fn open_gap(&mut self, from: f32, to: f32) -> Result<(), String> {
        let lap = self.lap_length();
        self.doc.add_gap(from, to, lap)?;
        let plates = if self.doc.layout.jump_at_ends { "a jump plate goes before it" } else { "no jump plate (Jump plates at road ends turns them on)" };
        self.status = format!("gap {from:.0} – {to:.0}: {plates}");
        Ok(())
    }

    /// Open a gap in branch `k`'s route B, `from`..`to` along it from the fork.
    pub(super) fn open_route_gap(&mut self, k: usize, from: f32, to: f32) -> Result<(), String> {
        self.doc.add_route_gap(k, from, to)?;
        let plates = if self.doc.layout.jump_at_ends { "a jump plate goes before it" } else { "no jump plate (Jump plates at road ends turns them on)" };
        self.status = format!("gap on branch B{}, {from:.0} – {to:.0} from the fork: {plates}", k + 1);
        Ok(())
    }

    /// The user chose `mode`: the road is worked on in it from now on.
    pub(super) fn set_mode(&mut self, mode: Mode) {
        self.chosen = mode;
        self.placing = None;
        self.enter_mode(mode);
    }

    /// Show `mode` for now (a brush needs it); the chosen one comes back with
    /// the next click on the road.
    pub(super) fn enter_mode(&mut self, mode: Mode) {
        let changed = mode != self.mode;
        let entered = mode == Mode::Texture && changed;
        self.mode = mode;
        // When a mode uses both left and right docked panels (e.g. Decorate, Texture),
        // automatically unfold both sides so the required panels are visible immediately.
        if changed {
            let layout = self.dock.of(mode);
            let has_left = !layout.on(super::dock::Place::Left).is_empty();
            let has_right = !layout.on(super::dock::Place::Right).is_empty();
            if has_left && has_right {
                self.folded = [false, false];
            }
        }
        // Texture mode opens on the Inspect module, with the preview of
        // what the road is drawn with.
        if entered {
            self.forget_textures();
            self.design_under_selection();
        }
    }

    /// What is selected now.
    pub(super) fn focus(&self) -> Focus {
        use crate::layout_doc::EffectRef as E;
        if !self.objects.is_empty() {
            return Focus::Object;
        }
        if let Some(road) = self.whole_road {
            return Focus::WholeRoad(road);
        }
        if self.doc.picked().is_some() {
            return Focus::Point;
        }
        // A stretch marked on a branch's road is a stretch, though its
        // branch stays selected.
        if let Some((k, from, to)) = self.route_stretch()
            && matches!(self.doc.effect(), None | Some(E::Branch(_)))
        {
            return Focus::Stretch((k as f32 + from).to_bits(), to.to_bits());
        }
        match self.doc.effect() {
            Some(E::Section(_) | E::Rail(_) | E::Profile(_) | E::Branch(_) | E::RouteRail(..) | E::RouteProfile(..) | E::RouteSection(..)) => Focus::Shape,
            Some(_) => Focus::Pad,
            None => match (self.timeline.cursor, self.timeline.range) {
                (_, Some((from, to))) => Focus::Stretch(from.to_bits(), to.to_bits()),
                (Some(cursor), None) => Focus::Spot(cursor.to_bits()),
                (None, None) => Focus::Nothing,
            },
        }
    }

    /// The mode for `focus`. A click on the road never leaves the mode the
    /// user chose: in Surface mode all of the road is there to put things on, in
    /// Decorate mode its body is. Only what the chosen mode has no tools for
    /// brings up another.
    fn mode_for(&self, focus: Focus) -> Option<Mode> {
        match (self.chosen, focus) {
            (_, Focus::Nothing | Focus::Object | Focus::Pad) => focus.mode(),
            (Mode::Surface, _) => Some(Mode::Surface),
            (Mode::Decorate, Focus::Spot(_) | Focus::Stretch(..)) => Some(Mode::Decorate),
            _ => focus.mode(),
        }
    }

    /// The gap a command means: the one the selected point belongs to (an
    /// end or a node inside), else the one at or nearest the cursor, else
    /// the only one.
    pub(super) fn gap_in_hand(&self) -> Result<usize, String> {
        let gaps = &self.doc.layout.gaps;
        if gaps.is_empty() {
            return Err("The lap road has no gap: Open a gap first".into());
        }
        if let Some((RoadId::Lap, point)) = self.doc.picked() {
            let anchored = crate::layout_doc::gap_anchors(&self.doc.layout).into_iter().find(|a| a.2 == point).map(|a| a.0);
            if let Some(k) = anchored.or_else(|| (0..gaps.len()).find(|&k| self.doc.gap_nodes(k).contains(&point))) {
                return Ok(k);
            }
        }
        match self.timeline.cursor {
            Some(cursor) => {
                let away = |gap: &gx_track::generate::GapSection| if cursor < gap.from { gap.from - cursor } else { (cursor - gap.to).max(0.0) };
                (0..gaps.len()).min_by(|&a, &b| away(&gaps[a]).total_cmp(&away(&gaps[b]))).ok_or_else(|| "no gap".to_string())
            }
            None if gaps.len() == 1 => Ok(0),
            None => Err("Select one of the gap's ends, or click the road near it, to say which gap".into()),
        }
    }

    /// The road beside the lap that is selected: whole, or by one of its points.
    pub(super) fn road_in_hand(&self) -> Option<usize> {
        self.whole_road.or(match self.doc.picked() {
            Some((RoadId::Free(r), _)) => Some(r),
            _ => None,
        })
    }

    /// The branch that is selected.
    fn branch_in_hand(&self) -> Option<usize> {
        match self.doc.effect() {
            Some(crate::layout_doc::EffectRef::Branch(k)) if k < self.doc.layout.branches.len() => Some(k),
            _ => None,
        }
    }

    /// The mode follows the selection where the chosen one does not suit it
    /// (see [`Self::mode_for`]). A mode picked by hand stays at least until the
    /// selection changes.
    pub(super) fn follow_focus(&mut self) {
        self.lap_was_open = self.doc.layout.open;
        let focus = self.focus();
        if focus != self.focus {
            self.focus = focus;
            // (Texture mode is left by hand only.)
            if let Some(mode) = self.mode_for(focus).filter(|_| self.mode != Mode::Texture) {
                self.mode = mode;
            }
            // Pads go where the cursor is: on the point just selected.
            if self.mode == Mode::Surface
                && let Some((RoadId::Lap, i)) = self.doc.picked()
                && let Some(at) = self.doc.lap_distance_of(i)
            {
                (self.timeline.cursor, self.timeline.range, self.cursor_across) = (Some(at), None, None);
            }
            // In Texture mode a spot or a stretch brings up the design drawn there.
            if self.mode == Mode::Texture {
                self.design_under_selection();
            }
            // A stretch brings up the Outliner with what lies on it open
            // (not in Texture mode: the designer stays).
            if matches!(focus, Focus::Stretch(..)) && self.mode != Mode::Texture {
                let inside = self.stretch_items();
                self.filter.open_for(&inside);
                if !self.tab_shown(super::SideTab::Filter) {
                    self.show_tab(super::SideTab::Filter);
                    self.side_was_auto = true;
                }
            } else if self.side_was_auto {
                // Back to the tab it covered, when they share a panel.
                let layout = self.dock.of(self.mode);
                if layout.place(super::SideTab::Filter) == layout.place(super::SideTab::Inspect) {
                    self.show_tab(super::SideTab::Inspect);
                }
                self.side_was_auto = false;
            }
        }
    }

    /// A button for command `id` (labelled `text`, else its name) with its
    /// key in the current mode; when it cannot run it is greyed and says
    /// why when hovered.
    fn command_button(&mut self, ui: &mut egui::Ui, id: &'static str, text: Option<egui::WidgetText>) {
        let Some(command) = find(id) else { return };
        let state = self.command_state(id);
        let key = self.key_of(self.mode, id);
        // An icon or a short name needs the command's full name in its tip.
        let name = if text.is_some() { format!("{} — ", command.label) } else { String::new() };
        let hint = if key.is_empty() { format!("{name}{}", command.about) } else { format!("{name}{}  ({key})", command.about) };
        let button = egui::Button::new(text.unwrap_or_else(|| command.label.into())).small();
        let button = ui.add_enabled(state.is_ok(), button).on_hover_text(hint);
        let button = match &state {
            Err(reason) => button.on_disabled_hover_text(format!("{name}{} — {reason}", command.about)),
            Ok(()) => button,
        };
        if button.clicked() {
            // Space and Enter steer the camera: a button must not keep focus.
            button.surrender_focus();
            if let Err(reason) = self.run_command(id) {
                self.status = reason;
            }
        }
    }

    /// Buttons for commands `ids`.
    pub(super) fn command_buttons(&mut self, ui: &mut egui::Ui, ids: &[&'static str]) {
        ui.horizontal_wrapped(|ui| {
            for &id in ids {
                // (These two do another thing to objects.)
                let text = match id {
                    "track.level" => Some("Level points".into()),
                    "track.reset_bank" => Some("Reset bank".into()),
                    _ => None,
                };
                self.command_button(ui, id, text);
            }
        });
    }

    /// A menu line for command `id`: its key at the right; greyed with the
    /// reason when it cannot run.
    fn command_entry(&mut self, ui: &mut egui::Ui, id: &'static str) {
        let Some(command) = find(id) else { return };
        let state = self.command_state(id);
        let entry = ui.add_enabled(state.is_ok(), egui::Button::new(command.label).shortcut_text(self.key_of(self.mode, id))).on_hover_text(command.about);
        let entry = match &state {
            Err(reason) => entry.on_disabled_hover_text(format!("{} — {reason}", command.about)),
            Ok(()) => entry,
        };
        if entry.clicked() {
            if let Err(reason) = self.run_command(id) {
                self.status = reason;
            }
            ui.close();
        }
    }

    /// The track's entries of the File menu.
    pub fn file_entries(&mut self, ui: &mut egui::Ui) {
        for id in FILE {
            self.command_entry(ui, id);
        }
    }

    /// The track's menus of the menu bar, built from [`MENUS`].
    pub fn menus(&mut self, ui: &mut egui::Ui) {
        for (name, entries) in MENUS {
            ui.menu_button(*name, |ui| {
                // As wide as the longest entry: no squeezed, wrapped labels.
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                for entry in *entries {
                    match *entry {
                        Run(id) => self.command_entry(ui, id),
                        Line => {
                            ui.separator();
                        }
                        More(name, ids) => {
                            ui.menu_button(name, |ui| {
                                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                                for id in ids {
                                    self.command_entry(ui, id);
                                }
                            });
                        }
                    }
                }
                if *name == "View" {
                    ui.separator();
                    ui.menu_button("Panels", |ui| self.panels_menu(ui));
                }
                if *name == "Help" && ui.add(egui::Button::new("All commands…").shortcut_text(";")).on_hover_text("Find and run anything by name").clicked() {
                    self.bar = Some(CommandBar::default());
                    ui.close();
                }
            });
        }
    }

    /// A toolbar button's text: short verb + subtle muted keycap on the exact
    /// same font and baseline so every pill is level and compact.
    fn tool_text(&self, ui: &egui::Ui, id: &str) -> egui::text::LayoutJob {
        let mut job = egui::text::LayoutJob::default();
        let font = egui::TextStyle::Button.resolve(ui.style());
        job.append(short_name(id), 0.0, egui::TextFormat {
            font_id: font.clone(),
            color: ui.visuals().text_color(),
            ..Default::default()
        });
        let key = self.key_of(self.mode, id);
        if !key.is_empty() {
            job.append(&short_key(&key), 4.0, egui::TextFormat {
                font_id: font,
                color: self.mode.colour(),
                ..Default::default()
            });
        }
        job
    }

    /// Whether a toolbar command represents a currently armed/toggled tool.
    fn is_tool_active(&self, id: &str) -> bool {
        match id {
            id if self.placing == Some(id) => true,
            "road.draw" => self.road_draw.is_some(),
            "road.draw_branch" => self.draw.is_some(),
            "decorate.stamp" => self.stamp.is_some(),
            "decorate.eyedropper" | "texture.eyedropper" => self.eyedropper,
            "decorate.align_road" => self.stamp.as_ref().map_or(self.stamp_align_default, |s| s.align_road),
            "decorate.randomize" => self.stamp.as_ref().map_or(self.stamp_rand_default, |s| s.randomize),
            "texture.paint_brush" => self.paint_brush.is_some(),
            "texture.full_width" => self.paint_brush.as_ref().map_or(self.paint_full_width_default, |b| b.full_width),
            _ => false,
        }
    }

    /// Compact, level 5-zone top bar (fixed 26px row, uniform baselines, zero emoji clutter):
    /// 1) Undo / Redo / Save
    /// 2) Compact Segmented Mode Switcher (F1 Track · F2 Surface · F3 Decorate · F4 Texture)
    /// 3) Active Mode's Core Tools (flat pills; active tools highlight)
    /// 4) Play / Sim
    /// 5) Snap · View▾ · ; · ⚙ · ?
    pub(super) fn toolbar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_centered(|ui| {
            ui.set_height(22.0);
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.spacing_mut().button_padding = egui::vec2(6.0, 1.0);
            ui.spacing_mut().button_padding = egui::vec2(7.0, 0.0);
            // Thin bar: no top/bottom borders on buttons — left/right dividers only.
            {
                let v = ui.visuals_mut();
                v.widgets.inactive.bg_stroke = egui::Stroke::NONE;
                v.widgets.hovered.bg_stroke = egui::Stroke::NONE;
                v.widgets.active.bg_stroke = egui::Stroke::NONE;
                v.widgets.inactive.corner_radius = egui::CornerRadius::ZERO;
                v.widgets.hovered.corner_radius = egui::CornerRadius::ZERO;
                v.widgets.active.corner_radius = egui::CornerRadius::ZERO;
            }

            // Zone 1: Undo / Redo / Save (crisp flush vector icons).
            let can_undo = self.command_state("edit.undo").is_ok();
            let undo_tip = if can_undo {
                format!("Undo (Ctrl+Z) · {} step(s)", self.doc.undo_depth())
            } else {
                "Undo (Ctrl+Z)".into()
            };
            if crate::theme::icon_button(ui, crate::theme::Icon::Undo, can_undo, None, &undo_tip).clicked() {
                let r = self.run_command("edit.undo");
                self.edited(r);
            }
            let can_redo = self.command_state("edit.redo").is_ok();
            let redo_tip = if can_redo {
                format!("Redo (Ctrl+Y) · {} step(s)", self.doc.redo_depth())
            } else {
                "Redo (Ctrl+Y)".into()
            };
            if crate::theme::icon_button(ui, crate::theme::Icon::Redo, can_redo, None, &redo_tip).clicked() {
                let r = self.run_command("edit.redo");
                self.edited(r);
            }
            let hist_depth = self.doc.undo_depth();
            if hist_depth > 0 {
                ui.menu_button(egui::RichText::new(format!("🕘{hist_depth}")).small(), |ui| {
                    ui.strong("Jump back in history");
                    let max_show = hist_depth.min(12);
                    for steps in 1..=max_show {
                        if ui.button(format!("Undo {steps} step(s)")).clicked() {
                            for _ in 0..steps {
                                let r = self.run_command("edit.undo");
                                self.edited(r);
                            }
                            ui.close();
                        }
                    }
                })
                .response
                .on_hover_text("Click to jump back multiple undo steps at once");
            }
            let save_accent = self.doc.dirty.then_some(crate::theme::palette(ui.ctx()).amber);
            let save_tip = if self.doc.dirty { "Save layout.json (Ctrl+S) — unsaved changes" } else { "Save layout.json (Ctrl+S)" };
            if crate::theme::icon_button(ui, crate::theme::Icon::Save, true, save_accent, save_tip).clicked() {
                let r = self.run_command("file.save");
                self.edited(r);
            }

            crate::theme::bar_divider(ui);

            // Subtle Venue Atmosphere indicator (flush in the thin bar, left/right separation only).
            {
                let pal = crate::theme::palette(ui.ctx());
                let editorial = crate::theme::current(ui.ctx()) == crate::theme::AppTheme::EditorialBlack;
                let resolved = self.doc.layout.atmosphere.resolve(self.sky_slot());
                let (pill_rect, pill_resp) = ui.allocate_exact_size(egui::vec2(102.0, 22.0), egui::Sense::click());
                let p = ui.painter();
                if pill_resp.hovered() {
                    let bg = if editorial { pal.text } else { pal.widget_hover };
                    p.rect_filled(pill_rect, egui::CornerRadius::ZERO, bg);
                }
                let fg = if pill_resp.hovered() && editorial { egui::Color32::BLACK } else { pal.text };
                let sw = egui::Rect::from_min_size(pill_rect.min + egui::vec2(6.0, 5.0), egui::vec2(10.0, 11.0));
                let z = resolved.sky_zenith;
                let h = resolved.sky_horizon;
                p.rect_filled(egui::Rect::from_min_max(sw.min, egui::pos2(sw.max.x, sw.center().y)), 0.0, egui::Color32::from_rgb(z[0], z[1], z[2]));
                p.rect_filled(egui::Rect::from_min_max(egui::pos2(sw.min.x, sw.center().y), sw.max), 0.0, egui::Color32::from_rgb(h[0], h[1], h[2]));
                p.text(
                    egui::pos2(sw.max.x + 5.0, pill_rect.center().y),
                    egui::Align2::LEFT_CENTER,
                    resolved.venue.label(),
                    egui::TextStyle::Small.resolve(ui.style()),
                    fg,
                );
                if pill_resp.on_hover_text("Toggle 3D sky & fog preview").clicked() {
                    self.view3d.show_skybox = !self.view3d.show_skybox;
                }
            }

            crate::theme::bar_divider(ui);

            // Zone 2: Flush F1–F4 mode switcher (left/right vertical separators, mode-colored when active).
            let editorial = crate::theme::current(ui.ctx()) == crate::theme::AppTheme::EditorialBlack;
            let btn_font = egui::TextStyle::Small.resolve(ui.style());
            for (idx, mode) in Mode::ALL.into_iter().enumerate() {
                if idx > 0 {
                    crate::theme::bar_divider(ui);
                }
                let active = !self.studio_open && self.mode == mode;
                let title = match mode {
                    Mode::Track => "Track",
                    Mode::Surface => "Surface",
                    Mode::Decorate => "Decorate",
                    Mode::Texture => "Texture",
                };
                let mc = mode.colour();
                let btn = if editorial {
                    let text = format!("F{} {title}", idx + 1);
                    if active {
                        egui::Button::new(egui::RichText::new(text).font(btn_font.clone()).color(egui::Color32::WHITE))
                            .min_size(egui::vec2(0.0, 22.0))
                            .corner_radius(egui::CornerRadius::ZERO)
                            .fill(egui::Color32::from_rgba_unmultiplied(mc.r(), mc.g(), mc.b(), 64))
                            .stroke(egui::Stroke::NONE)
                    } else {
                        egui::Button::new(egui::RichText::new(text).font(btn_font.clone()))
                            .min_size(egui::vec2(0.0, 22.0))
                            .corner_radius(egui::CornerRadius::ZERO)
                            .stroke(egui::Stroke::NONE)
                    }
                } else {
                    let mut job = egui::text::LayoutJob::default();
                    job.append(&format!("F{}", idx + 1), 0.0, egui::TextFormat {
                        font_id: btn_font.clone(),
                        color: if active { mc } else { ui.visuals().weak_text_color() },
                        ..Default::default()
                    });
                    job.append(title, 4.0, egui::TextFormat {
                        font_id: btn_font.clone(),
                        color: if active { egui::Color32::WHITE } else { ui.visuals().text_color() },
                        ..Default::default()
                    });
                    if active {
                        egui::Button::new(job)
                            .min_size(egui::vec2(0.0, 22.0))
                            .corner_radius(egui::CornerRadius::ZERO)
                            .fill(egui::Color32::from_rgba_unmultiplied(mc.r(), mc.g(), mc.b(), 52))
                            .stroke(egui::Stroke::NONE)
                    } else {
                        egui::Button::new(job)
                            .min_size(egui::vec2(0.0, 22.0))
                            .corner_radius(egui::CornerRadius::ZERO)
                            .fill(egui::Color32::TRANSPARENT)
                            .stroke(egui::Stroke::NONE)
                    }
                };
                if ui.add(btn).on_hover_text(mode.about()).clicked() {
                    self.set_studio(None);
                    self.set_mode(mode);
                }
            }
            crate::theme::bar_divider(ui);
            {
                let sc = super::studio::COLOUR;
                let mut studio_btn = egui::Button::new(if self.studio_open {
                    egui::RichText::new("F6 Studio").font(btn_font.clone()).color(egui::Color32::WHITE)
                } else {
                    egui::RichText::new("F6 Studio").font(btn_font.clone())
                })
                .min_size(egui::vec2(0.0, 22.0))
                .corner_radius(egui::CornerRadius::ZERO)
                .stroke(egui::Stroke::NONE);
                if self.studio_open {
                    studio_btn = studio_btn.fill(egui::Color32::from_rgba_unmultiplied(sc.r(), sc.g(), sc.b(), 64));
                } else if !editorial {
                    studio_btn = studio_btn.fill(egui::Color32::TRANSPARENT);
                }
                if ui
                    .add(studio_btn)
                    .on_hover_text(super::studio::ABOUT)
                    .clicked()
                {
                    self.toggle_studio();
                }
            }

            // Zone 3: Active Mode's Core Tools.
            let toggles = egui::Id::new("gx_toolbar_toggles");
            let reserved: f32 = ui.ctx().data(|d| d.get_temp(toggles)).unwrap_or(250.0);
            // (No tool of a mode works in the Studio.)
            let groups = if self.studio_open { &[] } else { toolbar_groups(self.mode) };
            let (pad, gap) = (ui.spacing().button_padding.x * 2.0, 1.0);
            let tools: Vec<(usize, &'static str, egui::text::LayoutJob)> = groups
                .iter()
                .enumerate()
                .flat_map(|(g, group)| group.1.iter().map(move |&id| (g, id)))
                .map(|(g, id)| (g, id, self.tool_text(ui, id)))
                .collect();
            let widths: Vec<f32> = tools
                .iter()
                .map(|(_, _, job)| ui.painter().layout_job(job.clone()).size().x + pad + 2.0)
                .collect();
            let more = ui.painter().layout_no_wrap("More…".into(), egui::TextStyle::Button.resolve(ui.style()), egui::Color32::WHITE).size().x + pad;
            let shown = fit(&widths, (ui.available_width() - reserved - gap * 3.0).max(0.0), gap, more);
            if shown > 0 {
                crate::theme::bar_divider(ui);
            }
            for (_, id, job) in tools.iter().take(shown) {
                let active = self.is_tool_active(id);
                if active {
                    let c = self.mode.colour();
                    let btn = egui::Button::new(job.clone())
                        .min_size(egui::vec2(0.0, 22.0))
                        .corner_radius(egui::CornerRadius::ZERO)
                        .fill(egui::Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), 52))
                        .stroke(egui::Stroke::NONE);
                    let enabled = self.command_state(id);
                    let cmd_about = find(id).map_or("", |c| c.about);
                    let tip = match &enabled {
                        Ok(()) => cmd_about.to_string(),
                        Err(why) => why.clone(),
                    };
                    let resp = ui.add_enabled(enabled.is_ok(), btn).on_hover_text(tip.clone()).on_disabled_hover_text(tip);
                    if resp.clicked() {
                        let result = self.run_command(id);
                        self.edited(result);
                    }
                    resp.surrender_focus();
                } else if editorial {
                    let key = self.key_of(self.mode, id);
                    let plain = if key.is_empty() {
                        short_name(id).to_string()
                    } else {
                        format!("{} {}", short_name(id), short_key(&key))
                    };
                    self.command_button(ui, id, Some(plain.into()));
                } else {
                    self.command_button(ui, id, Some(job.clone().into()));
                }
            }
            if shown < tools.len() {
                ui.menu_button("More…", |ui| {
                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                    for (_, id, _) in tools.iter().skip(shown) {
                        self.command_entry(ui, id);
                    }
                })
                .response
                .on_hover_text("More tools for this mode");
            }

            // Zones 4 & 5: Live Preview + Compact Utilities (right-to-left).
            let used = ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                self.view_toggles(ui);
                ui.min_rect().width()
            });
            ui.ctx().data_mut(|d| d.insert_temp(toggles, used.inner));
        });
    }

    /// The inspector: what is selected, and the current mode's tools for
    /// it. Another mode (F1…F4) shows other tools for the same thing; the
    /// mode itself is named in the status bar only.
    pub(super) fn inspector(&mut self, ui: &mut egui::Ui) {
        let focus = self.focus();
        let what = match focus {
            Focus::Nothing => "Nothing selected".to_string(),
            Focus::Point => match self.doc.picked() {
                Some((RoadId::Lap, i)) => format!("Control point {i} · lap road"),
                Some((RoadId::Free(r), i)) => format!("Control point {i} · road {}", r + 1),
                None => "Control point".to_string(),
            },
            Focus::Shape | Focus::Pad => {
                let n = self.doc.selected().len();
                let name = self.doc.effect().and_then(|id| crate::items::clip(&self.doc.layout, id)).map_or("item".to_string(), |clip| {
                    let (from, to) = clip.span();
                    format!("{} · {from:.0} – {to:.0}", clip.kind_name())
                });
                if n > 1 { format!("{name} (+{} more)", n - 1) } else { name }
            }
            Focus::Object => {
                let name = self.objects.first().and_then(|&id| crate::objects::object_asset(&self.doc.layout, id)).map_or(String::new(), |o| o.0.label());
                if self.objects.len() > 1 { format!("{name} (+{} more)", self.objects.len() - 1) } else { name }
            }
            Focus::WholeRoad(r) => format!("Road {} · whole · {} points", r + 1, self.doc.layout.roads.get(r).map_or(0, |road| road.points.len())),
            Focus::Stretch(..) => match (self.route_stretch(), self.timeline.range) {
                (Some((k, from, to)), _) => format!("Branch {k}'s road · {from:.0} – {to:.0} from the fork"),
                (None, Some((from, to))) => format!("Road · {from:.0} – {to:.0}"),
                (None, None) => "Road".to_string(),
            },
            Focus::Spot(_) => format!("Road · at {:.0}", self.timeline.cursor.unwrap_or(0.0)),
        };
        ui.add(egui::Label::new(egui::RichText::new(&what).strong()).truncate()).on_hover_text(what);
        let tools: &[&'static str] = match (focus, self.mode) {
            (_, Mode::Texture) => &[],
            (Focus::Object, Mode::Decorate | Mode::Track | Mode::Surface) => &["object.duplicate", "object.turn_left", "object.turn_right", "object.bigger", "object.smaller", "object.level", "edit.delete"],
            (Focus::Spot(_) | Focus::Stretch(..), Mode::Surface) => &["add.boost", "add.recover", "add.jump", "add.ice", "add.dirt", "add.damage"],
            (Focus::Spot(_) | Focus::Stretch(..), Mode::Track) => &["road.cut", "road.gap", "add.pipe", "add.rails", "add.profile", "add.branch", "road.draw_branch", "goal.start_here", "goal.here"],
            (Focus::Spot(_) | Focus::Stretch(..), Mode::Decorate) => &[],
            (Focus::WholeRoad(_), _) => &["road.splice", "goal.here", "road.ground", "road.hide", "road.delete"],
            (Focus::Point, Mode::Track) => &["road.add_node", "road.cut", "road.connect", "road.close", "track.smooth", "track.level", "track.reset_bank", "edit.delete"],
            (Focus::Point, Mode::Surface) => &["add.boost", "add.recover", "add.jump", "add.ice", "add.dirt", "add.damage", "edit.delete"],
            (Focus::Point, _) => &["edit.delete"],
            // A node of a branch's route B.
            (Focus::Shape, Mode::Track) if self.doc.route_point().is_some() => &["road.add_node", "edit.duplicate", "edit.hide", "edit.delete"],
            // A click on a branch's road.
            (Focus::Shape, Mode::Surface) if self.route_cursor().is_some() => &["add.boost", "add.recover", "add.jump", "add.ice", "add.dirt", "add.damage", "edit.duplicate", "edit.hide", "edit.delete"],
            (Focus::Shape | Focus::Pad, _) => &["edit.duplicate", "edit.hide", "edit.delete"],
            (Focus::Nothing, Mode::Track) => &["road.draw", "road.draw_branch", "file.import_road", "goal.window", "road.next_end", "road.close"],
            (Focus::Nothing, Mode::Surface) => &["edit.select_all"],
            (Focus::Nothing, Mode::Decorate) => &[],
        };
        let course_road = self.doc.layout.is_course_road();
        self.command_buttons(ui, tools);
        match (focus, self.mode) {
            (Focus::Nothing | Focus::Spot(_) | Focus::Stretch(..), _) if course_road => {
                ui.weak("The course as it is in the game. Click a point of the road to move, bank or widen it there. To put more on the road it is changed to normal points first; you are asked.");
            }
            (Focus::Spot(_) | Focus::Stretch(..) | Focus::Nothing, Mode::Decorate) => {
                ui.weak("Drag a model from Assets onto the track, or take one in hand there and click where copies go. What the road is drawn with is in Texture mode (F4).");
            }
            (Focus::Spot(_), Mode::Surface) => {
                ui.weak("Pads go where the cursor is. Shift+click the road marks a stretch.");
            }
            (Focus::Stretch(..), Mode::Surface) => {
                ui.weak("The Outliner lists what lies on this stretch.");
            }
            (Focus::Spot(_), Mode::Track) => {
                ui.weak("Shift+click the road marks a stretch: its pads, rails and shapes open in the Outliner.");
            }
            (Focus::Nothing, Mode::Surface) => {
                ui.weak("Take a tool from the bar above and click the road: one goes there with each click.");
            }
            (Focus::WholeRoad(_), _) => {
                ui.weak("Drag the road to move it; an arrow moves it one way; the ring turns it (Shift: 15° steps).");
                let key = self.key_of(self.mode, "road.splice");
                ui.weak(format!("Green lines show where it would join the lap, red rings the lap points it would replace: Insert road into the lap ({key}) does it. Or drag one of its ends onto another road's end to join them."));
            }
            _ => {}
        }
    }

    pub(super) fn open_prefs(&mut self, page: super::prefs::Page) {
        (self.prefs.open, self.prefs.page) = (true, page);
    }

    /// Inspect with the track's own settings.
    fn show_course_settings(&mut self) {
        self.set_studio(None);
        if self.mode == Mode::Texture {
            self.set_mode(Mode::Track);
        }
        self.select_nothing();
        self.show_tab(super::SideTab::Inspect);
    }

    /// What the command bar lists for `query`: commands; after `@` what is on
    /// the track; after `#` settings.
    fn found(&self, query: &str) -> Vec<Found> {
        let query = query.trim();
        let holds = |text: &str, words: &str| {
            let text = text.to_lowercase();
            words.to_lowercase().split_whitespace().all(|word| text.contains(word))
        };
        if let Some(words) = query.strip_prefix('#') {
            return SETTINGS.iter().filter(|(name, about, _)| holds(&format!("{name} {about}"), words)).map(|&(name, about, go)| Found { name: name.into(), about: about.into(), go: Go::Set(go) }).collect();
        }
        if let Some(words) = query.strip_prefix('@') {
            let layout = &self.doc.layout;
            let items = crate::items::all(layout).into_iter().filter_map(|id| {
                let clip = crate::items::clip(layout, id)?;
                let (from, to) = clip.span();
                let road = id.branch().map_or("lap road".to_string(), |k| format!("branch B{}", k + 1));
                Some(Found { name: clip.kind_name().into(), about: format!("{from:.0} – {to:.0} · {road}"), go: Go::Item(id) })
            });
            let objects = crate::objects::object_ids(layout).into_iter().filter_map(|id| {
                let (asset, at, ..) = crate::objects::object_asset(layout, id)?;
                Some(Found { name: asset.label(), about: format!("model at x {:.0}  y {:.0}  z {:.0}", at[0], at[1], at[2]), go: Go::Object(id) })
            });
            let roads = (0..layout.roads.len()).map(|r| Found { name: format!("Road {}", r + 1), about: format!("{} points, beside the lap{}", layout.roads[r].points.len(), if layout.roads[r].ground { ", solid ground" } else { "" }), go: Go::Road(r) });
            let points = (0..layout.points.len()).map(|i| Found { name: format!("Point {i}"), about: "control point of the lap road".into(), go: Go::Point(i) });
            return items.chain(objects).chain(roads).chain(points).filter(|f| holds(&format!("{} {}", f.name, f.about), words)).collect();
        }
        search(query).into_iter().map(|c| Found { name: c.label.into(), about: c.about.into(), go: Go::Run(c.id) }).collect()
    }

    /// Do what a line of the command bar says.
    fn go(&mut self, go: Go) -> Result<(), String> {
        let mut show = true;
        match go {
            Go::Run(id) => return self.run_command(id),
            Go::Item(id) => {
                self.select_nothing();
                self.doc.select_effect(Some(id));
                self.reveal_in_timeline(id);
            }
            Go::Object(id) => self.select_objects(vec![id]),
            Go::Point(i) => {
                self.select_nothing();
                self.doc.select_point(Some(i));
            }
            Go::Road(r) => {
                self.select_nothing();
                self.select_whole_road(r);
            }
            Go::Set(open) => {
                show = false;
                open(self);
            }
        }
        if show {
            let _ = self.run_command("view.frame");
        }
        self.status.clear();
        Ok(())
    }

    /// The command bar: `;` opens it; type to find a command (`@`: something
    /// on the track, `#`: a setting), ↑/↓ to pick, Enter to run, Esc to close.
    pub(super) fn command_bar(&mut self, ctx: &egui::Context) {
        if self.bar.is_none() {
            if !ctx.wants_keyboard_input() && ctx.input(|i| i.key_pressed(egui::Key::Semicolon)) {
                self.bar = Some(CommandBar::default());
                // The `;` itself is not part of the search.
                ctx.input_mut(|i| i.events.retain(|e| !matches!(e, egui::Event::Text(t) if t == ";")));
            } else {
                return;
            }
        }
        let Some(mut bar) = self.bar.take() else { return };
        // The road spot under the pointer is where "at the cursor" means,
        // when no cursor was placed.
        if self.timeline.cursor.is_none()
            && let Some(at) = self.pointer_lap
        {
            self.timeline.cursor = Some(at);
        }
        let (up, down, enter, escape) = ctx.input_mut(|i| {
            (
                i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp),
                i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown),
                i.consume_key(egui::Modifiers::NONE, egui::Key::Enter),
                i.consume_key(egui::Modifiers::NONE, egui::Key::Escape),
            )
        });
        // Closing gives the keyboard back to the editor.
        let field_id = egui::Id::new("command_bar_field");
        let release = |ctx: &egui::Context| ctx.memory_mut(|m| m.surrender_focus(field_id));
        if escape {
            release(ctx);
            return;
        }
        let matches = self.found(&bar.query);
        if down {
            bar.picked += 1;
        }
        if up {
            bar.picked = bar.picked.saturating_sub(1);
        }
        bar.picked = bar.picked.min(matches.len().saturating_sub(1));
        let mut run: Option<Go> = if enter { matches.get(bar.picked).map(|f| f.go) } else { None };
        let before = bar.query.clone();
        egui::Area::new(egui::Id::new("command_bar")).order(egui::Order::Foreground).anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 90.0)).show(ctx, |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.set_width(560.0);
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
                let field = ui.add(egui::TextEdit::singleline(&mut bar.query).id(field_id).hint_text("Find a command… @ something on the track, # a setting").desired_width(f32::INFINITY));
                field.request_focus();
                ui.separator();
                if matches.is_empty() {
                    ui.weak("Nothing matches.");
                }
                let weak = ui.visuals().weak_text_color();
                // A window of rows around the picked one.
                let first = bar.picked.saturating_sub(9);
                for (row, found) in matches.iter().enumerate().skip(first).take(12) {
                    let command = match found.go {
                        Go::Run(id) => id,
                        _ => "",
                    };
                    let state = if command.is_empty() { Ok(()) } else { self.command_state(command) };
                    ui.horizontal(|ui| {
                        // The name with its key right after it, in a column of their own.
                        ui.allocate_ui_with_layout(egui::vec2(250.0, ui.spacing().interact_size.y), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            let name = egui::RichText::new(&found.name);
                            if ui.selectable_label(row == bar.picked, if state.is_ok() { name } else { name.color(weak) }).clicked() {
                                run = Some(found.go);
                            }
                            // Lit: the key works in this mode. Dull: it is another mode's key.
                            match self.key_of_anywhere(command) {
                                Some((key, mode)) if mode == self.mode => {
                                    ui.label(egui::RichText::new(short_key(&key)).color(mode.colour()));
                                }
                                // Its own mode's colour, dulled.
                                Some((key, mode)) => {
                                    ui.label(egui::RichText::new(short_key(&key)).color(mode.colour().gamma_multiply(0.5))).on_hover_text("This key belongs to another mode: it does not work in this one");
                                }
                                None => {}
                            }
                            ui.add_space(ui.available_width());
                        });
                        // What it does; or why it cannot run now.
                        ui.label(egui::RichText::new(match &state {
                            Ok(()) => brief(&found.about),
                            Err(reason) => format!("✖ {}", brief(reason)),
                        })
                        .color(weak));
                    });
                }
                ui.separator();
                ui.label(egui::RichText::new(format!("{CURSOR} the cursor on the road   {NODE} a node (control point)   ·   ↑ ↓ choose   Enter run   Esc close")).small().color(weak));
            });
        });
        if bar.query != before {
            bar.picked = 0;
        }
        match run.map(|go| (go, self.go(go))) {
            // Done: the bar closes.
            Some((go, Ok(()))) => {
                release(ctx);
                let Go::Run(id) = go else { return };
                if self.status.is_empty() || !matches!(id, "view.save" | "road.jump_plates" | "track.stop" | "file.save" | "road.splice") {
                    self.status = find(id).map_or(String::new(), |c| c.label.to_string());
                }
            }
            // Refused: say why and stay open.
            Some((_, Err(reason))) => {
                self.status = reason;
                self.bar = Some(bar);
            }
            None => self.bar = Some(bar),
        }
    }
}

/// `docs/wiki/commands.md`: every command with its key in every mode, and
/// the key lists of the 3D view, the lap strip and the test controller.
/// Written from the tables the editor itself runs on, so the page cannot
/// drift from them (`the_wiki_lists_every_command_and_key`).
#[cfg(test)]
fn wiki_page() -> String {
    let cell = |text: &str| text.replace('|', "\\|");
    let key = |text: &str| if text.is_empty() { String::new() } else { format!("`{text}`") };
    let mut page = String::from(
        "# Commands and keys\n\n\
<!-- Generated from crates/gx-editor/src/commands.rs. Do not edit by hand:\n     \
GX_WRITE_DOCS=1 cargo test -p gx-editor the_wiki_lists_every_command_and_key -->\n\n\
Everything the Track editor can do is a **command** with an id. Every command can be run from the `;` bar in any mode; \
the menus and the toolbar are lists of the same commands. A key in the *Every mode* column works everywhere; a key under a mode works in that mode only \
and wins over the first. To give a command your own key, see [Customizing](customizing.md#keys).\n\n",
    );
    for category in [Category::File, Category::Edit, Category::Add, Category::Track, Category::Object, Category::View, Category::Help] {
        page.push_str(&format!("## {}\n\n| Command | Id | Every mode |", category.name()));
        for mode in Mode::ALL {
            page.push_str(&format!(" {} |", mode.name()));
        }
        page.push_str("\n|---|---|---|");
        page.push_str(&"---|".repeat(Mode::ALL.len()));
        page.push('\n');
        for command in COMMANDS.iter().filter(|c| c.category == category) {
            let global = GLOBAL_KEYS.iter().find(|b| b.id == command.id).map_or("", |b| b.chord);
            page.push_str(&format!("| **{}**<br>{} | `{}` | {} |", cell(command.label), cell(command.about), command.id, key(global)));
            for mode in Mode::ALL {
                let own = mode_keys(mode).iter().find(|b| b.id == command.id).map_or("", |b| b.chord);
                page.push_str(&format!(" {} |", key(own)));
            }
            page.push('\n');
        }
        page.push('\n');
    }
    page.push_str("## Modes\n\n| Key | Mode | What it is for |\n|---|---|---|\n");
    for (n, mode) in Mode::ALL.into_iter().enumerate() {
        page.push_str(&format!("| `F{}` | {} | {} |\n", n + 1, mode.name(), cell(mode.about())));
    }
    page.push_str("\n## The toolbar in each mode\n\n");
    for mode in Mode::ALL {
        let groups: Vec<String> = toolbar_groups(mode).iter().map(|(caption, ids)| format!("{caption}: {}", ids.iter().map(|id| short_name(id)).collect::<Vec<_>>().join(", "))).collect();
        page.push_str(&format!("- **{}** — {}\n", mode.name(), groups.join(" · ")));
    }
    page.push_str("\n## The 3D view\n\n| Key or gesture | What it does |\n|---|---|\n");
    for (keys, what) in super::view3d::VIEW_SHORTCUTS {
        match what.is_empty() {
            true => page.push_str(&format!("| **{keys}** | |\n")),
            false => page.push_str(&format!("| `{}` | {} |\n", cell(keys), cell(what))),
        }
    }
    page.push_str("\n## The lap strip\n\n");
    for line in super::timeline_ui::SHORTCUTS.lines() {
        for part in line.split(" · ") {
            page.push_str(&format!("- {}\n", part.trim()));
        }
    }
    page.push_str("\n## The game controller on the keyboard (Build & Test)\n\n| Keyboard | GameCube pad |\n|---|---|\n");
    for (keys, pad) in crate::dolphin::KEYBOARD_KEYS {
        page.push_str(&format!("| `{keys}` | {pad} |\n"));
    }
    page
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_wiki_lists_every_command_and_key() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/wiki/commands.md");
        let page = super::wiki_page();
        if std::env::var_os("GX_WRITE_DOCS").is_some() {
            std::fs::write(&path, &page).unwrap();
        }
        let on_disk = std::fs::read_to_string(&path).unwrap_or_default();
        assert!(on_disk == page, "docs/wiki/commands.md is out of date: run GX_WRITE_DOCS=1 cargo test -p gx-editor the_wiki_lists_every_command_and_key");
    }

    /// Every link from one wiki page to another file leads somewhere.
    #[test]
    fn the_wikis_links_lead_somewhere() {
        let wiki = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/wiki");
        let mut pages = 0;
        for entry in std::fs::read_dir(&wiki).unwrap() {
            let path = entry.unwrap().path();
            let text = std::fs::read_to_string(&path).unwrap();
            pages += 1;
            for link in text.split("](").skip(1).filter_map(|rest| rest.split(')').next()) {
                let file = link.split('#').next().unwrap_or_default();
                if file.is_empty() || link.contains("://") {
                    continue;
                }
                assert!(wiki.join(file).exists(), "{}: the link to {link} leads nowhere", path.display());
            }
        }
        assert!(pages >= 14, "{pages} wiki pages");
    }
}
