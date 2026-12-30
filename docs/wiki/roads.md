# Roads

## Points

A road is a smooth curve through **control points** (nodes). Each point has
a position and a **bank** (roll, in degrees).

| To | Do |
|---|---|
| Move a point | drag it (on the work plane: the ground, or a wall after Ctrl+arrows), Alt+drag (height; on a wall: in and out), or drag an arrow of its gizmo |
| Bank it | drag the yellow ring, or `[` / `]` (1°; with Shift 15°, like the ring's Shift steps; the same keys turn objects) |
| Nudge it | arrow keys 1 unit (Shift 10), PageUp / PageDown for height (on a wall: up, down and across it; PageUp / PageDown in and out) |
| Add a point on the road, keeping its shape | select a point → **Node** (E in TRACK), or Ctrl+double-click the road |
| Add a point after the selected one | double-click the ground |
| Remove it | Delete |

- Point 0 (green) is the start line. It stays at x = z = 0.
- Bank runs to ±7200° (upside down is allowed). Rolling faster than 22.5°
  per 100 units gives a caution.
- Several points move together: Shift+click a second point for every point
  between, Ctrl+click to add one; see [Shapes & turns](#shapes--turns).
- **Snap** rounds dragged points to a grid (toolbar → Snap: off, 5, 10,
  25, 50, 100; S switches it).
- The curve is a smooth cubic spline by default (`"spline": "cubic"`);
  `"catmull-rom"` is the older, slightly lumpier one. A road imported from an
  in-game course, or changed from one, always has the cubic: its points are
  fitted for it, and the other kinks between them.

## Shapes & turns

**Track → Shapes & turns…** (M in TRACK, or the Shapes tool). Select one
control point, or two (Shift+click a range; Ctrl+click adds single
points). With two or more, the window works **between the first and the
last** along the road.

Nothing changes until you apply it: whatever is set is shown first in the
3D view as a **cyan preview** (dashed middle, dotted edges), only where
the road would change. Pointing at an Apply button previews that change
alone. **✔ Apply all** makes everything set at once (one undo step);
**Reset** sets it all back to doing nothing.

**A piece of road.** Click a piece to pick it (click it again: no piece)
and set its sizes:

| Piece | Sizes |
|---|---|
| Straight | length |
| Turn (right / left 90°, sweepers 45°, hairpins 180°) | angle (− left, + right, up to 360°), radius, bank into the turn |
| S-bend | sideways offset (− left, + right), length; leaves with the same heading |
| Chicane | out by the offset and back to the same line over the length |
| Hill / Dip | height (− for a dip), length; back at the same height |
| Ramp up / down | rise (− down), length; flat where it meets the road |
| Helix | turns (− left), radius, climb a turn, bank; warns when a turn passes too close over the last |

- **Between two points** the piece starts at the first along its heading
  and replaces the points between them. *Bend it to end on the second
  point* (the default) eases the piece onto that point, and nothing else
  moves. *Keep its exact shape* keeps its sizes and moves the second point
  and the rest of the road to its end (not when the second point is the
  start line).
- **From one point** its points go in after it; with *The rest of the road
  follows on from its end* the points after it move and turn as one, as
  if the piece were spliced in (the start line stays: the stretch back to
  it takes up the difference).
- Pads, strips and other items keep their places along the road; the ones
  where the piece goes are spread over it.

**The selected points** (set a value, then its Apply, or Apply all): move
by x y z, turn (+ right), scale (on the ground, or *With heights*), level
to a height, bank. Mirror (left to right across the line from the first
to the last), Slope (a steady slope from the first to the last) and
Smooth are buttons. *The marked stretch's points* and *Every lap point*
select points; Delete these points removes them. When the start line's
point is among them it stays where it is: turning and scaling go about
it. After a piece is applied the selection is the piece and its two ends,
so values set with it act on the new stretch.

**Replace your track with a starter lap** (folded at the bottom): pick an
oval, a rounded rectangle, a figure eight (the crossing goes over a
bridge) or a rounded triangle and how far across it is. Changing either,
or pointing at **Replace lap**, previews it. Replace lap puts it in place
of your lap road; Ctrl+Z brings your track back.

**Width** is one number for the lap (Inspect with nothing selected → Course;
default 96). A free road can have its own, and each of its points another
(select the point → **Width**; *as the road* takes it back).

## Shapes: tubes

A **section** turns a stretch of road into a tube. Mark a stretch and
choose it from the right-click menu, or use Add → Pipe section.

| Shape | You drive | Notes |
|---|---|---|
| **Pipe** | inside a round tube | entered and left through half-pipe ramps (`transition`, default 150 each) |
| **Cylinder** | on the outside of a round tube | same ramps |
| **Tunnel** | inside a flat-floored capsule | entered straight from the road, no ramps. `radius` of the sides, `flat` half-width of the floor |
| **Half pipe** | in an open trough | `transition` 0 begins at once; otherwise the road bends up into it. No barriers: you can fly out |
| **Half cylinder** | over the top of a ridge | same |

**Sizes.** A tube can change along its length: in its panel, **+ Size** adds a
place (in % of its length) with its own radius. It eases from each size to the
next, or goes *straight*; two sizes at one place make a step. A half pipe also
has a *depth* there (100 % round, 0 % flat road) and how far it is *closed*
(50 % half a pipe, 100 % a whole one). Tunnels keep one size. A branch can only
fork off a cylinder where that keeps one size.

A lap can have any number of them. Pads can sit on tube walls (their
"lateral" runs round the wall). A gap inside a pipe or tunnel is refused, and
so is a branch that leaves or comes back there; beside a branch, where the
roads are apart, tubes are fine. A branch inside a cylinder is allowed.

## Rails

Road has an invisible wall and a drawn energy barrier on each edge. A
**rails stretch** removes one or both (`none`, `left`, `right`): elevated
road you can fall from. The first and last node of the lap always keep both.

## Profiles

A **profile** raises the road's cross-section over a stretch: `bank_right`,
`bank_left`, `bowl`, `hump`, `valley`, up to 250 units high (type a number for more than the slider's 60), eased in
and out over `blend` (default 100).

## Branches

A **branch** is another road (route B) that leaves the lap at a fork and
rejoins it at a merge. A track can have as many as you like, one after another
or side by side.

**More than three roads at one place.** The game follows a machine on three
roads at one place: the lap's road and two branches. Any further branch there is
laid as **solid ground**: it looks and drives like the others, but it has no
rails and cannot be a tube. The Branches panel and the lap strip say which ones
are. Where such a road touches one with rails, those rails are left out.
You can also choose it: see [Solid ground](#solid-ground).

- Draw one: **B** in TRACK mode — click the fork on the road, points on the
  ground, then the merge on the road. Backspace drops the last point, Esc
  cancels.
- Route B's points drag like any others; E adds one. With the branch selected,
  drag the blue knobs at its ends to move the fork or the merge.
- Route B carries its own pads, rails, profiles, tubes, gaps and painted
  areas. Their positions are distances **along route B from the fork**. On
  the lap strip they lie on the branch's bar; a click on the bar puts the cursor
  on that road.
- Rails, profiles, tubes and gaps on route B apply only where the two roads
  are apart.
- The lap's own road keeps its rails stretches beside a branch, and its tubes
  and profiles where the roads are apart. Where a branch leaves or comes back
  the road must be flat.
- A new branch from the menu takes the side of the road that is free.
- A pad dragged in 3D onto the other road moves to it.

## Solid ground

**Solid ground** is road the game does not follow: a shortcut, a run-off, a wide
apron beside a corner, a floor under a jump. Any branch and any road beside
the lap can be laid so, as many as you like. It looks and drives like the
others and carries pads and strips, but:

- it has **no rails**: a machine can drive off its edges;
- it **does not count as part of the lap**. A machine's place on the lap is where
  the lap's road is; a shortcut has to come back to it;
- it cannot be a tube, and cannot lead to the goal;
- the computer's racers do not look for it.

Turn it on with **Solid ground** in the road's or the branch's panel, from the
right-click menu, or with the command *Solid ground on or off*. In the 3D view
it is green with dashed edges; the roads list and the lap strip say *ground*.

**Rails open by themselves** where ground touches a road at about the same height,
on the side where it lies. The first and the last node of the lap keep theirs
(laps would not count), so ground there cannot be driven onto. Ground that
touches no road opens nothing: reach it by a jump, or add a
[rails stretch](#rails) yourself. Lay it along the road it should meet: curves
bow, and a straight strip beside one leaves a hole.

An unfinished lap is not led over ground: its ends are joined past it.

Beside a **tube** of the lap a machine on ground may lose its hover after a
while: keep long ground beside plain road, raised road or a fork.

### Road that moves

A road (not a branch) laid as solid ground can **move**: a lift, a ferry, a
drawbridge. It carries the machines that are on it. Turn on **It moves** in its
panel:

- **Goes by**: from where you drew it to its far end; y is up.
- **There and back in**: the time for the whole way, in frames (60 are a
  second), with both waits in it. **Waits at each end** is how long it stands.
- **Turns °/s**: round its middle.
- **Once only**: it goes to its far end and stays there.

It starts with the race. Rails open where it touches the lap at either end of
its way. See it move while the Studio (F6) plays.

A moving road is plain: no pads, strips or looks of the game, and no more
rails than other ground. A **moving platform** (Studio, *Animate*) is a box that
does the same, going as far to both sides of its place; machines drive on its
top and pass through its sides. A track has room for 32 of both together.

## Open roads and gaps

The lap does not have to be finished to be driven.

- **Split** (K, or right-click → Split here): the road gets
  two ends that still touch. Nothing is removed.
- **Draw road** (N): click points on the ground for a new road; a first
  click on a road end continues that road. Enter finishes.
  When you draw on from a road's end, a click on its other end closes the
  loop.
- While drawing, Backspace or Ctrl+Z drops the last point. Esc puts the drawing
  away; Ctrl+Z right after brings it back.
- **Join**: drag one end onto another.
- **Connect** (J): generates a short road from the selected end to
  the nearest other end, leaving and arriving along both headings.
- **Close** (O): joins the lap road's two ends.
- **Whole road** (click a free road's body): move and turn it
  as one thing; **Insert** makes it part of the lap where it lies.
- `.` and `,` walk from road end to road end.

**Gaps.** A gap is a stretch with no road; machines must jump it.

- **Gap** (G): over the marked stretch, or 250 units from the cursor, on
  the lap road or on a branch's road.
- A gap's ends are road nodes drawn black in an orange ring: drag to slide
  along the road, Alt+drag to raise or lower, drop one end on the other to
  close the gap. **Gap node** adds a hollow shaping node inside the gap.
- **Jump plates at road ends** puts a jump plate before every gap.
- What was raced: a plate carries a machine across 250–270 units to a road
  about 50 lower. A plate never carries a machine *up* across a gap; the
  editor cautions gaps that end higher or are longer than 270.
- Not allowed on the starting grid (the last 450 units and the first 100 of
  the lap), over another gap, or over a branch, tube or no-rails stretch.

When you build an unfinished track, the roads are chained into one lap in
order, with a gap wherever a road ends. Road ends within 1 unit of each
other count as joined.

## Start line and goals

**Goals** in the toolbar (also **Track → Start line and goals…**) opens a
window for where the race starts and ends.

**Start line.** Click the road or select a point, then **Start line here**. The
game wants every start at the same spot, facing the same way, so the whole
track is moved and turned; nothing changes its place on the track. It needs
fairly level road outside tubes, profiles, branches and gaps. On a track made
from an in-game course the start stays where it is; put the goal elsewhere
instead.

**Goal.** One of these, also on an in-game course:

- **The start line, every lap**: as in the game.
- **Somewhere else on the road**: the race is over there. Click the road and
  **Put it here**, or right-click the road or a point: **Goal here**.
- **Several goals, each the end of a lap**: for a road that never repeats. It
  has to come past the start line again, beside, above or below it and in the
  same direction; you choose which of those places count. **File → New track… →
  Three goals** is a spiral with three.
- **The end of a road that leaves the lap**: the lap itself never ends, and
  whoever gets onto that road wins. Draw a road beside or below the lap; it need
  not touch it. Under a gap, or off a jump, only some will make it. **New
  track… → A way out** is one to try.

A line of black and white squares shows each goal in the race (a ring in pipes
and on cylinders; nothing on raised roads and half pipes).

**One goal is 1 lap.** In the game choose Practice or VS Battle and set the laps
to 1: the Grand Prix and Time Attack always want 3, and would never end. Build &
Test sets 1 lap by itself; FZGX-Native up to 0.2.4 cannot, so choose **Menus** as
its start there and set the laps yourself. Three goals fit every mode. The other racers stay on the lap: none
of them takes a way out.

## Importing a road from a retail course

**Import road from a course…** (File menu, toolbar, top of the Assets
module): pick a course and **Replace my road**. Its whole road takes the place of
yours, as ordinary control points, with its pads, pits, tubes, branches and
jumps. What was on your road, its goal too, goes with it. Your sky, scenery,
objects, designs and settings stay. Undo brings your road back.

- **With the course's own look** (default on) also brings the course's road
  models (surface, trim, walls, lines) as a
  [look](texturing.md#retail-road-looks).
- Where the course has two or three roads side by side, the others come as
  [branches](layout-json.md#branches) that lie and widen as the course's do.
  Where such a road ends in the air, yours slopes down to where it goes
  on. One that never joins the first road comes as a road of its own, laid as
  [solid ground](#solid-ground) with its pads: it drives like the course's,
  but has no barriers.
- Half pipes, and tubes that grow, narrow or step, come as the course has them.
- A story chapter that ends far from where it starts comes as a one-way road
  with its own [goal](#start-line-and-goals); past the goal there is a gap back
  to the start.
- A deep drop comes as a jump: the road ends, and goes on below. Where the two
  roads lean different ways, and for small steps, it slopes down instead.
- Barriers and jump plates are where the course has them: beside an open edge
  you can fall, as on the course.
- The status bar says what could not be brought over exactly.
- For only a stretch of a course, drag one of its **Road** models from the
  Assets library: it arrives as a road of its own, which **Insert** makes part
  of the lap.
- To begin with a course and everything round it, use **New track… → An in-game
  course**.

## Hide

H hides the selection: it stays in the track and in the file
(`"hidden": true`) but is left out of builds and the preview.
