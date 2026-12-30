# Texturing

All texturing happens in **Texture mode** (F4, or "Texture mode" in any
right-click menu; only an F key leaves it), where Inspect is about how the
road looks. The 3D view draws the road's textures in every mode once the
track has any of its own; before that, in this mode only. Alt+T (or
**View**) turns them off and on. A road look imported whole from a course is
drawn as the game draws it: the course's own road pieces laid on yours, with
all their texture layers and reflections. In this mode the road also shows, a little
fainter, through buildings that stand before it, and a click there is on the
road.

## Road look: one choice for each stretch

Inspect is the **Road look** panel in this mode. It answers one question:
what does this stretch look like?

1. **The whole lap** or **One part**. One part marks 600 units from where
   you are; change **From** and **to**, or click the road and Shift+click
   further on. **See it** puts the camera over that part, also between tall
   buildings.
2. **Looks like**: choose from the list.
   - **The plain road**: one driving surface and two energy barriers, with
     the textures under "Plain road and barrier textures".
   - **This track's looks**: the ones you have used or changed.
   - **Courses**: the road of that course, with its surface, trim, walls,
     lines, guardrails, glow and moving textures.

The choice takes the place of the look that was there, in one undo step.
The rest of the road keeps its look: a choice for the middle of a stretch
leaves both of its ends.

**Taken at** is how far round the course's lap its road was copied from. A
course's road changes along its lap; try another number.

A course you only tried out is not kept in the track's looks once another
takes its place. One you renamed or changed is. **Same look** in the tool
row (L) gives the next marked stretch the course you chose last.

A look is drawn over the lap road only, and needs a closed lap.

## Painting over a look

- **A texture on a part of the road**: mark areas (Ctrl+drag on the road;
  Ctrl+Shift+drag adds) or a stretch, then drag a texture from the
  **Textures** module into the 3D view. While something is marked, the
  texture always goes there, wherever in the view you let go; **The whole
  lap** lets go of the marks, and then the road or the barriers under the
  pointer take it. It works on a branch's road too.
- **Another colour on a part of the plain road**: mark it and press
  **Recolour the plain road here**. That part becomes a painted area with
  the road's own texture; its colours are then its own.

## Roads imported with their look

[Import road](roads.md#importing-a-road-from-a-retail-course) can bring a
course's own road models along, exactly as that course has them ("Imported
road" in the list). It is cut and turned round with its road, and can be
deleted, not changed. **Make it editable** draws the same stretch with a
look taken from the middle of that road; what changes along the original
is lost.

## Changing a look

A look is a list of **meshes** (driving surface, underside, left/right edge
trim, side walls, centre and lane lines, strips…), each with a retail
material and its textures. The same look can cover many stretches; a change
to it shows on all of them. (In `layout.json` a look is a *design*, and
"looks" are the imported roads.)

- **Preview**: a small live 3D view of the look on a piece of straight
  road. Drag turns it, the wheel zooms. "Pull the meshes apart" lifts each
  mesh so the underside, surface, trims and walls are seen separately.
- **Edit a mesh**: click it in the preview. Fields: Across (units from the
  road's middle), Width, Height, Texture along (units of road per repeat),
  Texture across (repeats).
- **A mesh's own texture**: with a mesh picked, drag a texture from the
  Textures module onto the 3D view. The mesh's Texture row shows it, with
  Clear.
- **Adjust its texture**: recolour a mesh's texture without touching the
  original — see below.
- **This track's looks**: name a look, show or hide its meshes, delete it.
- Sides are the driver's: "left" is the driver's left.

### Barriers in a look

A look taken from a course also takes the course's
**guardrails** as barrier meshes ("Left barrier", "Right barrier"; one
mesh per band). They are edited like any other mesh — place, size, tiling,
their own texture, adjustments — with two differences:

- where the look is used, the generated energy barrier is not drawn: the
  look's barrier meshes are;
- a barrier mesh is drawn only where its side of the road has its rail, so
  a no-rails stretch stays open.

A look with no barrier meshes leaves the generated barriers as they are.
Seen in the game. The collision rail is not changed by a look.

In the 3D view each stretch with a look is marked at its two ends in the
look's own colour. These marks, and those of painted areas, show
only in Texture mode.

### Adjusting a texture

With a mesh picked, **Adjust its texture** (under the mesh's fields)
recolours the texture that mesh is drawn with:

| Control | Range | What it does |
|---|---|---|
| Hue | −180° … 180° | turns every colour round the colour wheel |
| Saturation | 0 … 2 | 0 is grey, 1 is as it is |
| Brightness | −1 … 1 | below 0 darkens, above 0 lightens |
| Contrast | 0 … 2 | 0 is flat grey, 1 is as it is |
| Tint | a colour | multiplied into the texture (white: none) |
| Invert | on / off | every colour turned into its opposite, before the rest |

- The texture itself is never changed: the track keeps "this texture +
  these adjustments", so any value can be changed later and **Reset** puts
  the texture back as it is.
- Both previews follow while a slider moves. A slider held and moved is one
  undo step.
- The adjusted texture is made when the track is built and added to the
  stage's textures (the same texture with the same adjustment is added
  once). Seen in the game.
- It works on the material's own texture and on a texture of the mesh's
  own (a PNG or a retail one).

Limits: the first layer of a mesh only; the baked texture has on/off
transparency, so a texture with soft see-through edges loses the softness.

## On the road: what is drawn where

**On the road** in the panel lists everything the road is drawn with, in
the order it lies along it: painted areas (lap road and branches),
stretches with a look, imported roads.

**Picking one**

- Click its row: it is outlined white in the 3D view and the camera goes
  to it. Click the row again to let go.
- Or click it on the road. A painted area is on top of a look; click
  beside it to get what lies under.

**What can be done with the picked one**

| | Painted area | Look | Imported road |
|---|---|---|---|
| Move / resize | Along from–to, Across left–right (−1 … 1) | Along from–to | — |
| Replace | drag another texture onto the 3D view | choose under "Looks like" | choose under "Looks like" |
| Tiling | "Repeats every" across × along, in units | (the look's meshes) | — |
| **Colours** (hue, saturation, brightness, contrast, tint, invert) | this area only | this stretch only, every mesh | — |
| Duplicate (Ctrl+D) | a copy right after it | a copy right after it | — |
| Hide / Show | yes | yes | — |
| Delete (Delete key) | yes | yes | yes |

Colours are kept as "this texture + these adjustments": the texture file
is never changed, Reset puts it back, and the recoloured texture is made
when the track is built. In Texture mode the 3D view shows the lap road's
painted areas and looks with their colours as you move the sliders.

## The Textures module

- **Stages and files**: every retail stage, and your own `.png` files
  (track folder and your Places). Search looks at stage names, venues,
  texture names and `#` numbers; **Filters** narrows by venue and kind.
- **Textures**: the picked stage's textures, as many in a row as fit.
- **Preview** at the bottom: the picked texture, what it is, and buttons for
  everything that can be done with it (the same as its right-click menu).
  ★ keeps it as a favourite; ✏ gives it a name and tags of your own (see
  [Decorating](decorating.md)); ↗ opens it in a window of its own.
- The headings fold, and the lines between the parts drag. In a wide panel
  the stages and the textures lie side by side; in a narrow one they stack.
- Outside Texture mode the module offers a button into the mode.

PNG textures are fitted to a power of two (8–256 a side) and compressed
for the game at build time. Retail textures are copied as they are.

## Limits today

- Looks go on the lap road only (not branch or loose roads).
- The 3D view textures the lap road only (with its painted areas and
  looks); branch roads, tubes, gaps and barriers are not textured
  there.
- A piece cannot be dragged in the 3D view yet (use its fields).
- A mesh's material is borrowed from a retail one; only its textures are
  swapped. The editor sets the first layer.
- 16 looks on 32 stretches, 8 imported roads and 32 painted areas per track.
- 33 of the 37 retail courses can be chosen as a look; the others are not
  offered.
- In the 3D view a look's barrier meshes are drawn along its whole
  stretch, and the flat generated barrier is still shown there; the game
  follows the rails.
- Barrier meshes come from a course's guardrail models; there is no
  "barrier only" look yet (hide the road meshes you do not want).
