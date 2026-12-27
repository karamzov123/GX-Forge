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
- Bank runs to ±720° (upside down is allowed). Rolling faster than 22.5°
  per 100 units gives a caution.
- Several points move together: Shift+click a second point for every point
  between, Ctrl+click to add one; see [Shapes & turns](#shapes--turns).
- **Snap** rounds dragged points to a grid (Preferences → View: off, 5, 10,
  25, 50, 100).
- The curve is a smooth cubic spline by default (`"spline": "cubic"`);
  `"catmull-rom"` is the older, slightly lumpier one.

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
default 96). A free road can have its own.

## Shapes: tubes

A **section** turns a stretch of road into a tube. Mark a stretch and
choose it from the right-click menu, or use Add → Pipe section.

| Shape | You drive | Notes |
|---|---|---|
| **Pipe** | inside a round tube | entered and left through half-pipe ramps (`transition`, default 150 each) |
| **Cylinder** | on the outside of a round tube | same ramps |
| **Tunnel** | inside a flat-floored capsule | entered straight from the road, no ramps. `radius` of the sides, `flat` half-width of the floor |

At most 4 tube sections per lap. Pads can sit on tube walls (their
"lateral" runs round the wall). Gaps and branches inside a pipe or tunnel
are refused; a branch inside a cylinder is allowed.

## Rails

Road has an invisible wall and a drawn energy barrier on each edge. A
**rails stretch** removes one or both (`none`, `left`, `right`): elevated
road you can fall from. The first and last node of the lap always keep both.

## Profiles

A **profile** raises the road's cross-section over a stretch: `bank_right`,
`bank_left`, `bowl`, `hump`, `valley`, up to 60 units high, eased in and
out over `blend` (default 100). At most 8 per lap.

## Branches

A **branch** is a second road (route B) that leaves the lap at a fork and
rejoins it at a merge.

- Draw one: **B** in TRACK mode — click the fork on the road, points on the
  ground, then the merge on the road. Backspace drops the last point, Esc
  cancels.
- Route B's points drag like any others; E adds one.
- Route B carries its own pads, rails, profiles, tubes, gaps and painted
  areas. Their positions are distances **along route B from the fork**. In
  the timeline, pick the branch in the route selector.
- Rails, profiles, tubes and gaps on route B apply only where the two roads
  are apart.
- A pad dragged in 3D onto the other road moves to it.

## Open roads and gaps

The lap does not have to be finished to be driven.

- **Split** (C in TRACK/OPEN, or right-click → Split here): the road gets
  two ends that still touch. Nothing is removed.
- **Draw road** (N): click points on the ground for a new road; a first
  click on a road end continues that road. Enter finishes.
- **Join**: drag one end onto another.
- **Connect** (K in OPEN): generates a short road from the selected end to
  the nearest other end, leaving and arriving along both headings.
- **Close** (O): joins the lap road's two ends.
- **Whole road** (R in OPEN, or click a free road's body): move and turn it
  as one thing; **Insert** makes it part of the lap where it lies.
- `.` and `,` in OPEN mode walk from road end to road end.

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

## Importing a road from a retail course

**Import road from a course…** (File menu, toolbar, top of the Assets
module): pick a course and a from–to stretch of its lap. The stretch
arrives as ordinary control points following the retail centre line (within
about 2 units).

- "Put it into the lap" (default) inserts it at the timeline cursor with
  smooth curves at both ends.
- Otherwise it snaps onto the selected road end, or lands beside the track
  selected whole.
- "Bring the road's own look" (default on) also brings the retail road's
  models — surface, trim, walls, lines — as a [look](texturing.md#retail-road-looks).
- A **Road** model dragged from the Assets library does the same for the
  stretch that model lies along.

Not brought: the source's width changes, rails, tubes, profiles and pads.

## Hide

H hides the selection: it stays in the track and in the file
(`"hidden": true`) but is left out of builds and the preview.
