# Reshaping a retail course

Besides building new tracks, gx-forge can bend a **real** course: its
roads, scenery, minimap and course-select preview follow the edit, and the
course keeps its own node numbering (so the game's course-specific code
stays valid).

## In the editor

**File → Retail course project → Reshape course (control points)…** on an
imported course project.

- The course's main route is fitted with control points about every 200
  units, each with a position, a bank and a width. This set is the
  **lens**.
- Drag points in 3D (the same camera and keys as the Track view); Ctrl+
  double-click the road or the right-click menu adds a point, Delete
  removes one.
- **Build & Test** applies the lens to the retail course and races it. The
  result goes into `<project>-builds/`.
- A **fold** — a turn tighter than half the road's width — is drawn red.
  Do not ship a fold: the road pinches.
- The **asset browser** in this tab places retail models from any stage
  into the course.

Every apply starts from the retail course, never from the last result.

## What follows the bend

- The drivable road (the course's track curves), checkpoints and grid.
- World-space road and guardrail models, objects on the road (boost
  boards), and the surface polygons.
- The in-race minimap image and the course-select preview, on 30 of the 37
  courses (the others keep the retail ones, with a reason).

Some single-point edits are refused by name of the root they would break
(a few retail roots are built in a way a bend cannot carry). A bank edit
may insert a roll segment.

## From the command line

```bash
gx project import-iso game.iso twist-road --slot 1
gx project refit twist-road --out lens.json     # print the lens
# edit points and widths in lens.json (keep the count and point 0)
gx project apply-refit twist-road lens.json
gx project patch-iso game.iso twist-road out.iso
```

Lower-level edits of the course's own curves (`dump-track`, `edit-track`
with ops such as `translate_root`, `scale_width`, `set_keyframe`) are in
the [CLI reference](cli.md).
