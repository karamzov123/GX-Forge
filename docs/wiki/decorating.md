# Decorating

Objects are scenery: they are drawn in the game and have no collision.

## The Assets module

The panel shows one of two things, chosen at the top: the **Library**, or
what is **In this course** (the placed objects and their fields).

- **Import road…** at the top (a road, not scenery: see
  [Roads](roads.md#importing-a-road-from-a-retail-course)).
- **Places** — the track folder and any folders you add (under **+**; right-click a place to
  remove it). One folder is listed at a time. `.glb` files are models.
- **Retail** — every stage's models, read from the Source ISO.
- **Venues** — the models of each venue's own archive (`bg/` on the disc):
  skylines, ground and more, placed like any other. Creatures that a skeleton
  moves are to look at only. For a whole sky use
  [Sky & surroundings](modes.md#the-sky).
- **Search**, and under **Filters** the **category chips**: Road, Guardrail, Cube, Building,
  Structure, Rock & Nature, Signs, Vehicles, Track parts. With a chip or
  search text, Retail lists matches from every stage. Chips match on model
  names; add kinds of your own as [presets](customizing.md#presets). Several words narrow a search: each is looked for in the name, your
  tags, the disc's own name, the kind, the course and the venue.
- **Names and tags** — models show a readable name ("Guardrail 2 (far)");
  the disc's own (`C13_GARDRAIL02_LOD`) is in the tooltip and still found by
  a search. ✏ on the preview, or **Name and tags…** in the right-click menu,
  gives anything a name and tags (commas between them) of your own; they are
  used everywhere in the editor. Your tags are chips under **Filters**.
  Textures have them too. An empty name puts the disc's back.
- **Preview** at the bottom: the picked model, turned by dragging, with
  buttons for everything that can be done with it. ↗ opens it in a window
  of its own. The headings fold; drag the line above the preview to size it.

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
| `[` / `]` | turn 1° (Shift: 15°) |
| Alt+↑ / Alt+↓ | tip away from you / toward you, 1° (Shift: 15°) |
| Alt+← / Alt+→ | lean left / right as you see it, 1° (Shift: 15°) |
| `.` / `,` (DECORATE) | bigger / smaller |
| L (DECORATE) | level with the nearest road |
| Delete | remove |
| Right-click | the object's menu |

Inspect shows Position, Turned, Size and "Left out of builds"; with several
selected, moving one shifts them together. Its **Nudge** buttons turn, tip and
lean like the keys, each object about its own place.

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
