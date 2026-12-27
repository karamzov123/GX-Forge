# Decorating

Objects are scenery: they are drawn in the game and have no collision.

## The Assets module

- **Import road from a course…** at the top (a road, not scenery: see
  [Roads](roads.md#importing-a-road-from-a-retail-course)).
- **Places** — the track folder and any folders you add ("+ Add folder…"
  opens the system folder picker, ⌨ types a path; right-click a place to
  remove it). One folder is listed at a time. `.glb` files are models.
- **Retail** — every stage's models, read from the Source ISO.
- **Search** and **category chips**: Road, Guardrail, Cube, Building,
  Structure, Rock & Nature, Signs, Vehicles, Track parts. With a chip or
  search text, Retail lists matches from every stage. Chips match on model
  names (`crates/gx-editor/src/categories.rs`).
- Below the library: the placed objects and their fields.

## Placing

| Do | To |
|---|---|
| Left-drag a model into the 3D view | place it there |
| Right-drag a model | give the selected objects (or the one under the pointer) that model, keeping their placement |
| Drag a **Road** model in | it becomes road, not scenery: onto the lit road end near the pointer, else the selected end, else a new road |

A file from outside the track folder is copied into `<track>/assets/` when
dropped (a different file with the same name gets `-2`, `-3`…). Nothing is
overwritten. A track only ever uses files inside its own folder: a path
typed by hand that leads elsewhere is refused.

## Arranging

| Do | To |
|---|---|
| Click | select (Ctrl adds) |
| Drag | move over the ground |
| Alt+drag | change height |
| Shift+drag | turn |
| Ctrl+drag | drag out a copy |
| Arrow keys | nudge 1 unit, relative to the camera (Shift: 10) |
| PageUp / PageDown | height |
| `[` / `]` | turn |
| `.` / `,` (DECORATE) | bigger / smaller |
| L (DECORATE) | level with the nearest road |
| Delete | remove |
| Right-click | the object's menu |

Inspect shows Position, Turned, Size and "Left out of builds"; with several
selected, moving one shifts them together.

## Your own models

A `.glb` with triangles, normals, texture coordinates and one embedded PNG.
It is converted at build time and drawn through a carrier model of the
stage. Sources stay in the track folder; only the converted result goes
into the test ISO.

## What a retail model is

A retail model keeps its own textures (copied into the track's library
once from the Source ISO). Its pivot is its bottom centre. Up to 32 retail
models and 32 of your own per track.

Known open point: one retail model (Sand Ocean's big gate) draws
semi-transparent when placed in another course.
