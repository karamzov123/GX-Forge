# The editor window

From top to bottom: the **menu bar**, the **toolbar**, then the **3D view**
with **side modules** to its left and right and the **timeline** under it,
and the **status bar** along the bottom of the whole window.

## Menu bar

- **File** — New / Open / Close track project, Save track, Import road
  from a course, Export course pack ([Course packs](course-packs.md)),
  Source ISO, Retail course project (Open, Import ISO, Reshape course —
  [retail course editing](reshape.md) —, Save, Export patched ISO),
  Paths… (every path typed by hand), Quit.
- **Edit, Add, Track, View, Help** — lists of commands. Every command has
  exactly one home in the menus. An entry that cannot run now is greyed and
  says why; the key shown is the one for the current mode.

The full list is on [Commands and keys](commands.md).

## Toolbar

Under the menu bar: undo, redo, save, then the current mode's tools in
captioned groups, each with its key. What does not fit moves into
"More…". At the right are the view's switches: drive-through play and its
speed, camera kind, checkpoint nodes, snap, ⚙ Preferences, ? shortcuts.

## The `;` command bar

Press `;` anywhere. Type a few letters of what you want; every word must
match the command's name, description, menu or id. Enter runs the picked
one. Each line shows the command, its key (lit in the mode's colour when it
works now, dimmed in another mode's colour when it belongs to that mode),
and what it does. `⌖` stands for the cursor on the road and `⏺` for a
node. A command that cannot run now says why.

## The 3D view

The track as it will be raced, updated live while you drag.

**Camera.** Two kinds: *orbit* (turns about a target) and *free* (flies).
A, D, Space or Shift switch to the free camera: WASD fly, Space rises and
Shift sinks straight up and down (at half the flying speed; the wheel
changes both), and holding Ctrl slows any of it to a third. Shift does not
sink the camera while it is used with a click, a drag or another key.
Home frames the whole track, T looks
straight down, P drives the lap from the cursor. Number keys recall saved
camera views, Alt+number saves one; they show as numbered boxes at the top
right (click to go, right-click for a menu). Ctrl+A, Ctrl+S and Ctrl+D stay
shortcuts and never fly; to creep left, back or right, hold the key first,
then Ctrl. All keys:
[Commands and keys → The 3D view](commands.md#the-3d-view).

**Work plane.** Drags, new points (double-click, drawing a road or branch)
and the grid keep to a *work plane*: the floor (x and z move, y stays) until
you shift it. **Ctrl+arrows** shift it, and the camera swings round the
selected point (else what it looks at) to face the new plane:

| On | Ctrl+Up | Ctrl+Down | Ctrl+Left / Ctrl+Right |
|---|---|---|---|
| the floor | a wall ahead | the wall behind | a wall on that side |
| a wall | back to the floor | back to the floor | the next wall round that way |

A wall facing z moves x and y; a wall facing x moves z and y. It lies
through the selected point, else where the camera looked when it was
shifted. On a wall, Alt+drag moves a point in and out of it, the arrow keys
move up, down and across it and PageUp / PageDown in and out. The toolbar's
**Plane** list picks one directly, and the bottom right of the view names a
wall (e.g. "wall grid z −300"). The ring still turns things about the
vertical. The four shifts are commands (View → Work plane), so their keys
can be changed.

**Guides** (toolbar → Guides, or View → Guides; remembered):

| Guide | What it shows |
|---|---|
| Grid | a light grid on the work plane: the x axis red, the y axis green, the z axis blue, values on the major lines through the middle of the view. On the floor it lies at the selected point's height (a group's middle), else at the track's lowest point; its place and square size are at the bottom right. The road covers it |
| Height stems | a line from every control point to the grid (straight down on the floor, straight across to a wall); the selected points' in yellow with how far they are from it |
| Distance markers | a tick across the lap road with its lap distance every so often (closer as you zoom in), and START |
| Coordinates | by the pointer: on the road its lap distance, across (−1 left edge … +1 right edge) and x y z, with a ruler across the road; off it, the spot on the grid. By the selected point: its number, x y z, bank and lap distance. While dragging: how far it has moved (Δ x y z) from where it started |
| Compass | X, Y, Z from where you look, at the bottom left (the start line heads toward −Z) |

**Selecting.**

| Do this | To |
|---|---|
| Click a point | select it; drag moves it on the work plane (the ground unless shifted), Alt+drag off it (its height); its arrows move it one way, its ring banks it |
| Shift+click a point | select it, the selected point and every point between them (the shorter way round the lap) |
| Ctrl+click a point | add it to the points selected together, or take it out. Dragging any of them, or the arrows and flat ring at their middle, moves or turns them all (Alt+drag: up and down; Shift on the ring: 15° steps); Delete removes them. See [Roads → Shapes & turns](roads.md#shapes--turns) |
| Click the road | place the **cursor** (orange) there. The cursor is where new things go |
| Shift+click the road | mark a **stretch** from the cursor to there |
| Ctrl+drag on the road | mark an **area** (along × across). Ctrl+Shift+drag adds another |
| Click a pad, strip or patch | select it; drag slides it; drag onto another road to move it there |
| Click an object | select it (Ctrl adds). Drag moves, Alt+drag height, Shift+drag turns, Ctrl+drag copies |
| Click a free road's body | select the road whole: drag, arrows, ring to move and turn it |
| Ctrl+click | add an item to the selection |
| Ctrl+drag on empty space | box-select items, and the control points in the box (the lap's, else one road's) as a group |
| Right-click anything | its menu: what was clicked, likely actions, "Add here", "Convert to", Delete last |
| Esc | select nothing |

Hovered things light up; a problem is outlined red.

**Number fields** (here and in every panel): drag to change, click to
type, **double-click to put back the value it had before your last
change**.

## The timeline

The lap laid out flat, like an audio editor: a ruler in lap distance and
one **lane** per kind of item (Shape, Rails, Profiles, Boost, Recover,
Surfaces). Under the ruler the **points strip** shows control points (◆)
and the game's checkpoint nodes (ticks); branch nodes are small orange
diamonds.

- Double-click a lane to add, drag to move, drag an edge to resize,
  right-click for the item's menu. Selection, copy/paste, split, nudge,
  hide and zoom keys are on
  [Commands and keys → The timeline](commands.md#the-timeline).
- The eye at the left of a lane turns the whole lane off.
- **Route selector** (header: `Route A B1 B2…`): flips between the lap and
  each branch's second road. A route B view keeps the lap's ruler, lights
  the band from the fork to the merge, and shows that route's own lanes.
  Selecting something on a branch's road in 3D flips the timeline to it.
- The timeline folds away with the arrow at its head.

## Side modules

Five modules, each on the left, on the right, or hidden — per mode
([Customizing → Panels](customizing.md#panels)). Right-click a module's tab
to move or hide it; the small arrow at a panel's head folds the panel to a
strip.

| Module | What it shows |
|---|---|
| **Inspect** | What is selected: its tools for the current mode and its fields. With nothing selected: the course (slot, width, node spacing, spline) |
| **Filter** | Everything in the track by kind (Course, Points, Roads, Tubes, Rails, Branches, Road profiles, Boost pads, Recover strips, Surfaces, Gaps, History). With a stretch marked: only what lies on it |
| **Assets** | The model library, and what is placed in this course. See [Decorating](decorating.md) |
| **Textures** | The texture library. See [Texturing](texturing.md) |
| **Sections** | What the road is drawn with, section by section: painted areas, design stretches, road looks. Pick one to move, recolour, replace, duplicate or delete it. See [Texturing](texturing.md#sections-what-is-drawn-where) |

Filter groups: drag a group by its name to reorder; the lock at the right
pins its place; the lock left of the arrow (shown while open) keeps it open
when a selection has nothing of its kind. Order and locks are saved with
the track (`editor.json`).

**History** (in Filter) lists every change in plain words; click one to go
back to it.

## Status bar

Left: the mode, then problems (red) and the last message. Right: the lap's
size (length · points · nodes), the save state, ⚠ **Track notices**
(cautions in plain sentences; red build-blocking problems stay visible in
the bar), 🎮 test options, and ▶ **Build & Test** / ■ Stop.

## Undo, save, recovery

Every change is one undo step (a whole drag is one). Ctrl+S writes
`layout.json`. While you work the editor writes `layout.autosave.json`; if
it is newer than the saved track when you open the folder, a banner offers
it back.

## The retail course tabs

Without a track open the window shows the older **project** view (File →
Retail course project → Open project / Import ISO…): a read-only checkpoint map of one retail
course with a few proven fields. It is kept for inspection; track authoring
happens in a track project.
