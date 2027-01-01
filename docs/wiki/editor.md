# The editor window

From top to bottom: the **menu bar**, the **toolbar**, then the **3D view**
with **side modules** to its left and right and the **lap strip** under it,
and the **status bar** along the bottom of the whole window.

## Menu bar

- **File** — New track… (asks how to begin: [Other ways to
  start](getting-started.md#other-ways-to-start)), Open / Close track project,
  Save track, Import road from a course, [Export…](#export),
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
"More…". At the right: **▶ Play** (drive the lap), **Sim** (a race of
computer cars), **Snap** (the grid dragged points keep to; S switches it),
**View** (work plane, checkpoint nodes, textured road, game lighting,
guides), 🔍 the command bar, ⚙ Preferences and ? the shortcuts, which can be
searched. Snap and View are remembered between sessions.

**A tool in hand.** A tool that adds something (Boost, Ice, Jump…) used with
no place marked stays in hand: each click on the road puts one there, a note
under the view says what is in hand, and **Esc** puts it away. With the
cursor or a stretch marked, it adds there at once.

## The `;` command bar

Press `;` anywhere. Type a few letters of what you want; every word must
match the command's name, description, menu or id. Enter runs the picked
one. Each line shows the command, its key (lit in the mode's colour when it
works now, dimmed in another mode's colour when it belongs to that mode),
and what it does. `⌖` stands for the cursor on the road and `⏺` for a
node. A command that cannot run now says why.

Two signs look for something else than commands:

| Type | To find |
|---|---|
| `@` and a word | what is on the track (pads, strips, models, free roads): Enter selects it and brings it into view |
| `#` and a word | a setting: Enter opens the page or panel it is on |

## The 3D view

The track as it will be raced, updated live while you drag.

The road, your designs and painted areas, boost boards, placed models, in-game
courses and the sky are drawn by the game's own rules: every texture layer,
reflections, bumps and what is seen through. Textures that run in the race run
here too while the window is in front; **View → Moving textures** stops them. **View → Game lighting** gives them the light of the course slot
the track is raced in, and the fog as thick as in the race; without it they
have an even light to work by. Models of another venue in a dark slot
(Lightning, for one) are built to shine by themselves, and look so here too.

**Camera.** Two kinds: *orbit* (turns about a target) and *free* (flies).

| With | Look round (orbit) | Slide | Zoom |
|---|---|---|---|
| a mouse | drag with the right button | drag with the middle button | the wheel |
| a trackpad | two fingers | Shift + two fingers | Ctrl + two fingers, or a pinch where the system reports it (macOS) |

The view says so at its foot until you have moved the camera once. If the
editor takes your trackpad for a wheel, or the other way round, choose which it
is in Preferences → View → *Scrolling comes from*: on Wayland and macOS it can
tell, on Windows and X11 a trackpad has to be chosen.

**Z** flies with nothing held: WASD move, E rises, Q sinks, and Z or Esc stops.
A note under the view says so while it flies, and the letters are not the
tools' until it stops. Ctrl + two fingers sets the speed then.

Or hold the right mouse button to fly: WASD move, E or Space rises, Q or C
sinks, Shift is 2.5 times as fast, Ctrl a third, and the wheel sets the
speed. The keys fly without the button too when *Always-on WASD* is on
(Preferences → View); it is off at first, so the letters stay free for tools.
Home frames the whole track, T looks
straight down, P drives the lap from the cursor. Number keys recall saved
camera views, Alt+number saves one; they show as numbered boxes at the top
right (click to go, right-click for a menu). Ctrl+A, Ctrl+S and Ctrl+D stay
shortcuts and never fly. All keys:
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
**View** menu picks one directly, and the bottom right of the view names a
wall (e.g. "wall grid z −300"). The ring still turns things about the
vertical. The four shifts are commands (View → Work plane), so their keys
can be changed.

**Guides** (toolbar → View, or View → Guides; remembered):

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
| Drag on empty space | box-select items, and the control points in the box (the lap's, else one road's) as a group. Shift+drag adds to the selection |
| Right-click anything | its menu: what was clicked, likely actions, "Add here", "Convert to", Delete last |
| Esc with a window open (Export, Preferences, Shortcuts…) | close that window, the front one first; nothing else changes |
| Click on nothing, or Esc | select nothing. (Esc first puts away a tool in hand or a drawing) |

Hovered things light up; a problem is outlined red.

**Number fields** (here and in every panel): drag to change, click to
type, **double-click to put back the value it had before your last
change**.

## The lap strip

The whole lap on a few thin rows under the 3D view, to find a place and to
move or resize what is there:

- a **ruler** in lap distance, with the start line and GOAL marks;
- the **pads** (boost, recover, surfaces);
- the **road** itself (tubes, rails stretches, profiles);
- the **branches**, if there are any: a bar from fork to merge with its own things
  on it, drawn to the lap's scale.

Things lying over each other are stacked. Red: it breaks a rule (hover it to read
which). Grey: hidden.

- **Click** selects and the camera goes there; on empty strip, the ruler or a
  branch's bar the cursor goes there too. **Double-click** frames the item in 3D.
- **Drag** moves, dragging an **end** resizes. Hold Alt for no snap.
- **Wheel** zooms about the pointer, dragging empty strip scrolls, **Fit** shows the
  whole lap again.
- **Right-click** has the same menu as the road in 3D: Add here, make a stretch,
  hide, delete. Selection, copy/paste, split and nudge keys are on
  [Commands and keys → The lap strip](commands.md#the-lap-strip).
- To hide a whole kind, right-click its group in the Outliner → Hide all.
- The arrow at its left folds the strip away.

**The same in 3D:** a selected tube, rails stretch, profile or branch has a blue
bar across the road at each end, with a knob at both edges. Drag a knob along the
road to move that end.

## Side modules

Four modules, each on the left, on the right, or hidden — per mode
([Customizing → Panels](customizing.md#panels)). Right-click a module's tab
to move or hide it; the small arrow at a panel's head folds the panel to a
strip. In a window under 1200 wide only one side is open at a time: opening
one folds the other, and a larger window has both again.

| Module | What it shows |
|---|---|
| **Inspect** | What is selected: its tools for the current mode and its fields. With nothing selected: the course (slot, width, node spacing, spline). In Texture mode, also the pictures of the whole road and its barriers |
| **Outliner** | Everything in the track by kind (Course, Points, Roads, Tubes, Rails, Branches, Road profiles, Boost pads, Recover strips, Surfaces, Gaps, History). With a stretch marked: only what lies on it |
| **Assets** | The model library, and what is placed in this course. See [Decorating](decorating.md) |
| **Textures** | The texture library. See [Texturing](texturing.md) |

Outliner groups: right-click a group to hide, show or select all in it; drag a group by its name to reorder; the lock at the right
pins its place; the lock left of the arrow (shown while open) keeps it open
when a selection has nothing of its kind. Order and locks are saved with
the track (`editor.json`).

**History** (in the Outliner) lists every change in plain words; click one to go
back to it.

## Status bar

Left: the mode, then problems (red) and the last message, the only place messages are shown. Right: the lap's
size (length · points · nodes), the save state, ⚠ **Track notices**
(cautions in plain sentences; red build-blocking problems stay visible in
the bar), 🎮 test options, **Export…**, and ▶ **Build & Test** / ■ Stop.

## Export

**File → Export…** (Ctrl+Shift+B) writes the finished track in one of three
forms:

| Form | What it is |
|---|---|
| **Course pack to share** (`.fzcourse`) | Small, and holds nothing of the game: the only form to give to others. [Course packs](course-packs.md) |
| **Mod for FZGX-Native** | goes into your mods folder (**File → Paths…**; the game's own unless you choose another) and is in the game from its next start on. **Elsewhere…** asks for a folder |
| **Disc image** (`.iso`) | the whole game (1.46 GB) with your track in its slot, for Dolphin or a GameCube |

For a pack and a disc image the window shows how the track stands against the
game's own courses, all of which a GameCube runs: its size on the disc and in
memory, its road and its objects. Being over is a caution, not a refusal.

## The Home page

What you see with no track open; **⌂ Home** in the menu bar goes back to it (an
open track is closed, nothing is lost).

- **Tracks**: New track…, the tracks you opened last, and starter tracks. The ×
  takes a track off the list; *Delete…* deletes it, after asking.
- **Packs**: the `.fzcourse` [packs](course-packs.md) in a folder of your
  choice (*Folder…*; it is remembered). *Import* makes a track of your own
  from one; *Open a pack…* takes one from anywhere.
- **Grand Prix Mods**: put your tracks in the places of several courses, with
  music if you like, and install them as one mod for FZGX-Native or as one disc
  image. Installed mods are switched on and off below, or on the page Mods of the
  game's own settings: both show the same.
- **Machines**: the machines' values and how they compare.

## Messages

What just happened stands at the left of the status bar. What **failed** is
shown there in red with a ⚠, on the Home page too: point at it for the whole
text.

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
