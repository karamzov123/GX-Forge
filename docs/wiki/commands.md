# Commands and keys

<!-- Generated from crates/gx-editor/src/commands.rs. Do not edit by hand:
     GX_WRITE_DOCS=1 cargo test -p gx-editor the_wiki_lists_every_command_and_key -->

Everything the Track editor can do is a **command** with an id. Every command can be run from the `;` bar in any mode; the menus and the toolbar are lists of the same commands. A key in the *Every mode* column works everywhere; a key under a mode works in that mode only and wins over the first. To give a command your own key, see [Customizing](customizing.md#keys).

## File

| Command | Id | Every mode | TRACK | SURFACE | DECORATE | TEXTURE |
|---|---|---|---|---|---|---|
| **Save track**<br>Write layout.json now | `file.save` | `Ctrl+S` |  |  |  |  |
| **Import road from a course**<br>Replace your whole road by that of one of the game's courses; your sky, scenery and objects stay | `file.import_road` |  |  |  |  |  |
| **Import texture or model…**<br>Copy .png texture(s) into track/textures/ or .glb model(s) into track/models/ | `file.import_asset` | `Ctrl+I` |  |  |  |  |
| **Save as a starter track**<br>Offer this track, with everything on it, on the Home page as one to begin with | `file.save_starter` |  |  |  |  |  |
| **Export…**<br>The finished track to share or to play: a course pack, a folder for FZGX-Native, or a disc image | `file.export_pack` | `Ctrl+Shift+B` |  |  |  |  |

## Edit

| Command | Id | Every mode | TRACK | SURFACE | DECORATE | TEXTURE |
|---|---|---|---|---|---|---|
| **Undo**<br>Take back the last change | `edit.undo` | `Ctrl+Z` |  |  |  |  |
| **Redo**<br>Put back the change just undone | `edit.redo` | `Ctrl+Shift+Z` |  |  |  |  |
| **Delete selection**<br>Remove the selected point, items or objects | `edit.delete` | `Delete` |  |  |  |  |
| **Duplicate selection**<br>Copy the selected items or objects beside themselves | `edit.duplicate` | `Ctrl+D` |  |  |  |  |
| **Select all items**<br>Select every pad, strip, tube, rail stretch, profile and branch | `edit.select_all` | `Ctrl+A` |  |  |  |  |
| **Preferences…**<br>Keys, panels, how Build & Test starts, and the view's options | `edit.preferences` | `Ctrl+,` |  |  |  |  |
| **Select the marked stretch's points**<br>Every lap point between the ends of the marked stretch, to move, turn, scale, level or bank together | `edit.stretch_points` |  |  |  |  |  |
| **Select every lap point**<br>All of the lap road's points at once (the start line's stays put: the rest turn and scale about it) | `edit.lap_points` |  |  |  |  |  |
| **Hide or show selection**<br>A hidden item stays in the track but is left out of builds | `edit.hide` | `H` |  |  |  |  |
| **Unhide everything**<br>Show every hidden pad, strip, surface, section, road and object | `edit.unhide_all` | `Alt+H` |  |  |  |  |
| **Widen road / Grow objects**<br>Widen the road at selected point(s), or scale selected objects up | `edit.increase` | `=` |  |  |  |  |
| **Narrow road / Shrink objects**<br>Narrow the road at selected point(s), or scale selected objects down | `edit.decrease` | `-` |  |  |  |  |

## Add

| Command | Id | Every mode | TRACK | SURFACE | DECORATE | TEXTURE |
|---|---|---|---|---|---|---|
| **Add boost pad**<br>A boost pad at the cursor | `add.boost` |  |  |  |  |  |
| **Add recover strip**<br>A recover (pit) strip starting at the cursor | `add.recover` |  |  |  |  |  |
| **Add jump plate**<br>A jump surface at the cursor | `add.jump` |  |  |  |  |  |
| **Add ice**<br>A slippery surface at the cursor | `add.ice` |  |  |  |  |  |
| **Add dirt**<br>A slowing surface at the cursor | `add.dirt` |  |  |  |  |  |
| **Add damage zone**<br>A surface that drains energy, at the cursor | `add.damage` |  |  |  |  |  |
| **Add pipe section**<br>A stretch of road inside a pipe, starting at the cursor | `add.pipe` |  |  |  |  |  |
| **Add no-rails stretch**<br>A stretch of road without guardrails, starting at the cursor | `add.rails` |  |  |  |  |  |
| **Add road profile**<br>A bowl-shaped stretch of road, starting at the cursor | `add.profile` |  |  |  |  |  |
| **Add branch**<br>A second route leaving the road at the cursor and rejoining it | `add.branch` |  |  |  |  |  |

## Track

| Command | Id | Every mode | TRACK | SURFACE | DECORATE | TEXTURE |
|---|---|---|---|---|---|---|
| **Draw road**<br>Click points on the ground for a new road, or a road end to continue it | `road.draw` | `N` |  |  |  |  |
| **Draw branch**<br>Fork on the road, points on the ground, merge on the road | `road.draw_branch` |  | `B` |  |  |  |
| **Split road here**<br>Split at the selected point, else at the cursor (a node is added on the curve there: the road keeps its shape): nothing is removed, the two ends touch | `road.cut` | `K` |  |  |  |  |
| **Open a gap**<br>No road over the marked stretch, or for 250 units from the cursor, on the lap road or on a branch's road: machines must jump it (Gaps in the Outliner edits the lap's, the branch's rows its own) | `road.gap` |  | `G` | `G` |  |  |
| **Add a shaping node in the gap**<br>A node inside the gap, where no road is: moving it bends the way across between the gap's two road ends | `road.gap_node` |  |  |  |  |  |
| **Connect end to the nearest end**<br>A generated road from the selected road end to the nearest other end, leaving and arriving along the roads' headings | `road.connect` | `J` |  |  |  |  |
| **Close the lap road**<br>Join the lap road's two ends with a new stretch | `road.close` |  | `O` |  |  |  |
| **Add node after this point**<br>A new node halfway to the next one, on the road as it is: the road keeps its shape | `road.add_node` | `E` |  |  |  |  |
| **Insert road into the lap**<br>Make the road selected whole part of the lap where it lies: the lap leaves at the spot nearest one of its ends and comes back at the spot nearest the other, with a smooth curve at each end (shown in green and red) | `road.splice` | `Shift+J` |  |  |  |  |
| **Start line here**<br>The race starts at the selected point, else at the cursor; the track is turned as a whole, so nothing on it changes place | `goal.start_here` |  |  |  |  |  |
| **Goal here**<br>The race ends at the selected point or the cursor (on a road beside the lap: at its end) instead of the start line | `goal.here` |  |  |  |  |  |
| **Start line and goals…**<br>Where the race starts and ends: every lap, one goal elsewhere, several goals, or a road that leaves the lap | `goal.window` |  |  |  |  |  |
| **Jump plates at road ends**<br>Turn on or off a jump plate before every gap of an incomplete track | `road.jump_plates` |  |  |  |  |  |
| **Change to normal points…**<br>Make an in-game course's own road one that anything can be added to; it stays the course's own wherever you change nothing | `road.normal_points` |  |  |  |  |  |
| **Go to the next road end**<br>Select the next road end and look at it | `road.next_end` | `.` |  |  |  |  |
| **Go to the previous road end**<br>Select the road end before this one and look at it | `road.prev_end` | `,` |  |  |  |  |
| **Select the whole road**<br>Every point of the selected point's road at once: drag, turn or insert it | `road.whole` |  |  |  |  |  |
| **Hide or show the road**<br>A hidden road stays in the track but is left out of builds | `road.hide` |  |  |  |  |  |
| **Solid ground on or off**<br>Lay the selected road or branch as fixed ground: driven like any road, without rails, for shortcuts and run-offs; the game does not follow it | `road.ground` |  |  |  |  |  |
| **Delete the road**<br>Remove the selected road and what lies on it (not the lap road) | `road.delete` |  |  |  |  |  |
| **Shapes & turns…**<br>Lay a turn, hairpin, S-bend, chicane, hill, ramp or helix from the selected point; move, turn, scale, level or bank many points at once; start from an oval, rectangle, figure eight or triangle | `track.shapes` | `M` |  |  |  |  |
| **Reset bank / yaw**<br>Reset selected point(s) bank or selected object(s) yaw to 0° | `track.reset_bank` | `\` |  |  |  |  |
| **Smooth points**<br>Smooth position and bank of selected point(s) | `track.smooth` | `Alt+S` |  |  |  |  |
| **Level points / Snap objects**<br>Level selected points to their average height, or snap selected objects to road height | `track.level` | `Alt+L` |  |  |  |  |
| **Mirror points**<br>Mirror selected points across the road heading | `track.mirror` | `Alt+M` |  |  |  |  |
| **Build & Test**<br>Save, build and race the track (PC port by default, or Dolphin) | `track.build` | `F5` |  |  |  |  |
| **Stop the race**<br>Close the running game (FZGX-Native or Dolphin) | `track.stop` | `Shift+F5` |  |  |  |  |
| **Show track notices**<br>Problems, cautions and the lap's size | `track.notices` |  |  |  |  |  |
| **Texture paint brush**<br>Toggle Texture Paint Brush in Texture mode (click road in 3D to paint stretches) | `texture.paint_brush` |  |  |  |  | `B` |
| **Texture eyedropper**<br>Sample the texture of any road spot or painted area in 3D and equip it | `texture.eyedropper` |  |  |  |  | `I` |
| **Toggle full-width paint**<br>Toggle painting across the full road width vs. a custom strip | `texture.full_width` |  |  |  |  | `A` |
| **Flip / mirror texture UV**<br>Flip texture repeats across the picked mesh of a road look | `texture.flip_uv` |  |  |  |  | `R` |
| **Reset texture adjustments**<br>Reset hue, saturation, brightness, and tint on the selected mesh or section | `texture.reset_adjust` |  |  |  |  | `Shift+R` |
| **Same course look here**<br>Make the marked stretch (or the whole lap) look like the course you chose last | `texture.capture_look` |  |  |  |  | `L` |

## Object

| Command | Id | Every mode | TRACK | SURFACE | DECORATE | TEXTURE |
|---|---|---|---|---|---|---|
| **Duplicate objects**<br>A copy of each selected object beside it | `object.duplicate` |  |  |  | `Ctrl+drag` |  |
| **Turn objects left**<br>Turn the selected objects 15° left ([ alone: 1°) | `object.turn_left` |  |  |  | `Shift+[` |  |
| **Turn objects right**<br>Turn the selected objects 15° right (] alone: 1°) | `object.turn_right` |  |  |  | `Shift+]` |  |
| **Tip objects away**<br>Tip the selected objects 15° away from you (Alt+Up: 1°) | `object.tip_away` | `Alt+Shift+Up` |  |  |  |  |
| **Tip objects toward you**<br>Tip the selected objects 15° toward you (Alt+Down: 1°) | `object.tip_toward` | `Alt+Shift+Down` |  |  |  |  |
| **Lean objects left**<br>Lean the selected objects 15° to the left as you see them (Alt+Left: 1°) | `object.lean_left` | `Alt+Shift+Left` |  |  |  |  |
| **Lean objects right**<br>Lean the selected objects 15° to the right as you see them (Alt+Right: 1°) | `object.lean_right` | `Alt+Shift+Right` |  |  |  |  |
| **Make objects bigger**<br>Scale the selected objects up by a quarter | `object.bigger` |  |  |  |  |  |
| **Make objects smaller**<br>Scale the selected objects down by a fifth | `object.smaller` |  |  |  |  |  |
| **Level objects with the road**<br>Put the selected objects at the height of the nearest road | `object.level` |  |  |  | `L` |  |
| **Stamp placement brush**<br>Toggle Stamp Brush in Decorate mode (click in 3D to place copies of the equipped model) | `decorate.stamp` |  |  |  | `B` |  |
| **Object eyedropper**<br>Pick any placed object in 3D to equip its model, yaw, and scale as your Stamp Brush | `decorate.eyedropper` |  |  |  | `I` |  |
| **Align stamp to road**<br>Snap Stamp Brush height and yaw to the nearest road cross-section | `decorate.align_road` |  |  |  | `A` |  |
| **Randomize stamp yaw/scale**<br>Add organic yaw and scale variation on each stamped object | `decorate.randomize` |  |  |  | `R` |  |
| **Array along road…**<br>Repeat the selected or equipped object evenly along the marked stretch or lap | `decorate.array_road` |  |  |  | `Shift+R` |  |

## View

| Command | Id | Every mode | TRACK | SURFACE | DECORATE | TEXTURE |
|---|---|---|---|---|---|---|
| **Textured road preview**<br>Show or hide the road's textures in Track, Surface, and Decorate modes (shown by themselves once the road has a look or textures) | `view.textured_road` | `Alt+T` |  |  |  |  |
| **Frame selection**<br>Frame the selected point, item, or object in the 3D view and on the lap strip | `view.frame` | `F` |  |  |  |  |
| **Frame the whole track**<br>Reset the camera to show everything | `view.reset` | `Home` |  |  |  |  |
| **Top view**<br>Look straight down (again: back) | `view.top` | `T` |  |  |  |  |
| **Drive the lap**<br>Chase camera along the road from the cursor (again: stop) | `view.drive` | `P` |  |  |  |  |
| **Fly with W A S D**<br>Move the camera with W A S D, E and Q (up, down) with no button held; Shift is faster, Ctrl slower (again, or Esc: stop) | `view.fly` | `Z` |  |  |  |  |
| **Simulate CPU race**<br>Run 5 lightweight ghost CPU machines on the track with emulated F-Zero physics (again: stop) | `view.simulate` | `Shift+P` |  |  |  |  |
| **Quick-Add menu**<br>Pop up the Quick-Add palette at the cursor to add pads, surfaces, pipes, rails, branches or gaps in any mode | `view.quick_add` | `Shift+A` |  |  |  |  |
| **View & Guides menu**<br>Pop up quick toggles for grid, stems, markers, coords, compass, nodes and snap | `view.guides_menu` | `V` |  |  |  |  |
| **Toggle snapping**<br>Turn 3D point grid snap and lap strip snap on or off | `view.snap` | `S` |  |  |  |  |
| **Reset work plane to Floor**<br>Lay the work plane flat back on the horizontal floor | `view.plane_floor` | `Ctrl+Space` |  |  |  |  |
| **Shift the work plane up**<br>On the floor: stand a wall up ahead to build on (x and y move, z stays), the camera turned to face it; on a wall: lay it back down as the floor | `view.plane_up` | `Ctrl+Up` |  |  |  |  |
| **Shift the work plane down**<br>On the floor: the wall behind, the camera turned round to face it; on a wall: back to the floor | `view.plane_down` | `Ctrl+Down` |  |  |  |  |
| **Shift the work plane left**<br>On the floor: a wall on the left; on a wall: the next wall round to the left. The camera swings round the selection to face it | `view.plane_left` | `Ctrl+Left` |  |  |  |  |
| **Shift the work plane right**<br>On the floor: a wall on the right; on a wall: the next wall round to the right. The camera swings round the selection to face it | `view.plane_right` | `Ctrl+Right` |  |  |  |  |
| **Show checkpoint nodes**<br>Draw or hide the game's checkpoint nodes across the road | `view.nodes` |  |  |  |  |  |
| **Show the grid**<br>A light grid under the track with its x and z coordinates, at the selected point's height (else the track's lowest) | `view.grid` |  |  |  |  |  |
| **Show height stems**<br>A line from each control point down to the grid, and the selected point's height above it | `view.stems` |  |  |  |  |  |
| **Show distance markers**<br>Lap distance along the lap road every so often, and the start line | `view.markers` |  |  |  |  |  |
| **Show coordinates**<br>Where the pointer is (lap distance, across, x y z), the selected point's place, how far a drag has moved | `view.coords` |  |  |  |  |  |
| **Show the compass**<br>Which way x, y and z point, at the view's bottom left | `view.compass` |  |  |  |  |  |
| **Save this camera view**<br>Keep the camera here under the first free number | `view.save` | `Alt+1…9` |  |  |  |  |
| **Next saved camera view**<br>Go to the next saved camera view | `view.next` | `1…9` |  |  |  |  |
| **Delete this camera view**<br>Forget the saved view the camera is at (or right-click its box) | `view.forget` | `Alt+Shift+1…9` |  |  |  |  |

## Help

| Command | Id | Every mode | TRACK | SURFACE | DECORATE | TEXTURE |
|---|---|---|---|---|---|---|
| **First lap guide**<br>Show or put away the steps from an empty field to your first race | `help.first_lap` |  |  |  |  |  |
| **Show shortcuts**<br>The list of keys | `help.shortcuts` | `?` |  |  |  |  |

## Modes

| Key | Mode | What it is for |
|---|---|---|
| `F1` | TRACK | Shape the road: points, banks, tubes, rails, branches, gaps and open road ends come to hand first |
| `F2` | SURFACE | Dress the road: boosts, recover strips and surfaces come to hand first; points still drag when you are right on them |
| `F3` | DECORATE | Place and arrange objects: they are picked before anything else |
| `F4` | TEXTURE | What the road looks like: course looks, textures and colours, for the whole lap or stretch by stretch. Only F4 (or Texture mode in a right-click menu) enters it, and only an F key leaves it |

## The toolbar in each mode

- **TRACK** — Track: Draw, Split, Node, Gap, Branch, Shapes, Connect, Close, Splice, Goals, Smooth, Level, 0° Bank
- **SURFACE** — Surface: Boost, Recover, Jump, Ice, Dirt, Damage, Quick-Add
- **DECORATE** — Decorate: Stamp, Pick, Align, Rand, Array, Level, Dup
- **TEXTURE** — Texture: Paint, Pick, Width, Flip UV, Same look, Reset

## The 3D view

| Key or gesture | What it does |
|---|---|
| **Camera** | |
| `Z` | fly with W/A/S/D, E/Q (up, down) and no button held; Z or Esc stops |
| `Hold RMB + W/A/S/D` | fly forward / strafe (optional Always-on WASD in Preferences → View) |
| `Hold RMB + E / Q (or Space / C)` | fly straight up / down |
| `Hold RMB + Shift / Ctrl` | 2.5× fast fly / 1/3× precision fly |
| `RMB drag / MMB drag` | orbit (look around when flying) / pan (Shift+MMB orbits) |
| `Two fingers on a trackpad` | orbit (look around when flying) · with Shift: slide · with Ctrl, or a pinch: zoom |
| `Wheel (or RMB + Wheel)` | zoom in orbit · adjust fly speed when flying |
| `F / Home / T` | frame selection · frame whole track · top view (toggle) |
| `1…9 / Alt+1…9 / Alt+Shift+1…9` | recall / save / delete camera view |
| **Playtest & Build (every mode)** | |
| `P / Shift+P` | drive the lap (chase cam) · simulate 5-car ghost CPU race |
| `In Sim: Space / R / Tab / C / A` | pause · restart · cycle retail machine pack · follow cam · AI lines |
| `F5 / Shift+F5 / Ctrl+Shift+B` | Build & Test (PC port / Dolphin) · stop game · Export |
| **Editing & Sculpting in 3D** | |
| `Left-drag empty space` | box-select items and points (Shift adds) |
| `Click a point, drag it` | move on work plane (Alt: lift off work plane) |
| `Ctrl+arrows / Ctrl+Space` | shift work plane (floor ↔ walls) · reset work plane to floor |
| `Shift+A / V` | Quick-Add palette (pads, surfaces, pipes, rails, gap, branch) · View & Guides popup |
| `N / E / K / J / Shift+J` | draw road · add node · split road · connect ends · splice road into lap |
| `M / B / G / O` | Shapes & turns · draw branch · open gap · close lap |
| `[ ] / \ / - =` | bank or turn 1° (Shift: 15°) · reset bank/yaw to 0° · narrow/widen road or shrink/grow objects |
| `Alt+S / Alt+L / Alt+M` | smooth points · level points (or snap objects to road) · mirror points |
| `S / H / Alt+H / Delete` | toggle snap · hide selection · unhide all · delete |
| `Alt+drag / Shift+drag / Ctrl+drag an object` | height · turn · drag a copy (Ctrl+D: a copy beside it) |
| **Decorate (F3) & Texture (F4) Tools** | |
| `B / I / Esc` | Stamp Brush (F3) or Paint Brush (F4) · Eyedropper · exit brush |
| `A / R / Shift+R` | F3: Align to Road · Randomize · Array Along Road \| F4: Full Width · Flip/Rot UV · Reset Adj |
| `Alt+T / Ctrl+I` | toggle textured road in F1–F3 · import .png or .glb into track |
| `Ctrl+Z / Ctrl+Shift+Z / Ctrl+S` | undo / redo / save |
| `F1 / F2 / F3 / F4` | Track / Surface / Decorate / Texture mode |
| `; / ?` | command palette · this list |

## The lap strip

- Click: select it, or put the cursor there; the camera goes along
- Double-click: frame it in 3D
- Drag: move (all selected)
- Drag an end: resize
- Alt while dragging: no snap
- Right-click: menu (Add here, …)
- Wheel: zoom
- Drag empty strip, or Shift+wheel: scroll
- Ctrl+click: add to / take from selection
- Shift+click: select everything between
- Ctrl+drag: box select (Shift+drag: add a box)
- Shift+click the ruler, a branch, or the road in 3D: mark a stretch from the cursor; right-click it to make it a surface, tube, recover strip or rail change
- Delete: remove
- H: hide/show
- Ctrl+D: duplicate
- Ctrl+C / Ctrl+X / Ctrl+V: copy / cut / paste at the cursor
- Ctrl+E: split at the cursor
- ←/→: nudge (Shift: a tick)
- Ctrl+A: select all
- Esc: select none
- Z: zoom to selection (or the whole lap)
- + / −: zoom
- F: frame the selection in 3D
- Ctrl+4: snap on/off
- Ctrl+Z / Ctrl+Shift+Z: undo / redo

## The game controller on the keyboard (Build & Test)

| Keyboard | GameCube pad |
|---|---|
| `Arrow keys` | stick (steer, menus) |
| `Z` | A (accelerate, confirm) |
| `X` | B (boost, back) |
| `C / S / D` | X / Y / Z |
| `Q / W` | L / R (lean, drift) |
| `Enter` | Start |
| `I J K L` | D-pad |
