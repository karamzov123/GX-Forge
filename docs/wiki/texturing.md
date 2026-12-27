# Texturing

All texturing happens in **Texture mode** (F6, or "Texture mode" in any
right-click menu; only an F key leaves it). In this mode the 3D view draws
the lap road with its real textures, and Inspect becomes the designer.

There are four ways a stretch of road gets its look, from simplest to
richest.

## 1. The plain road

Every road starts plain: one driving surface and two energy barriers, with
the template's textures. **Road texture** and **barrier texture** (Inspect,
with plain road selected) replace them for the whole track, with a tiling.

## 2. Painted areas

A marked area or stretch drawn with its own texture, on top of the road.

- Mark areas (Ctrl+drag on the road; Ctrl+Shift+drag adds) or a stretch,
  then drag a texture from the **Textures** module onto the road.
- Works on the lap road and on a branch's road.

## 3. Retail road looks

A **look** is a stretch of a retail course's own road models — surface,
trim, walls, lines — laid along your road exactly as the retail course has
them. It arrives with [Import road](roads.md#importing-a-road-from-a-retail-course).
A look is a road item: it is cut with its road and turns round with it.
It is removed from the road's right-click menu.

## 4. Designs

A **design** is a named, reusable cross-section: a list of **meshes**
(driving surface, underside, left/right edge trim, side walls, centre and
lane lines, strips…), each with a retail material and its textures. The
same design can cover many stretches; editing it changes them all.

- **New from a course's road**: pick a course and a spot of its lap. The
  road there appears in the preview at once. "Add it to the track's
  designs" keeps it.
- **Use it**: with a stretch marked, "Draw from – to with a design"; or
  cover the whole road.
- **Preview**: a small live 3D view of the design on a piece of straight
  road. Drag turns it, the wheel zooms. "Pull the meshes apart" lifts each
  mesh so the underside, surface, trims and walls are seen separately.
- **Edit a mesh**: click it in the preview or in the list. Fields: Across
  (units from the road's middle), Width, Height, Texture along (units of
  road per repeat), Texture across (repeats).
- **A mesh's own texture**: with a mesh picked, drag a texture from the
  Textures module onto the 3D view. The mesh's Texture row shows it, with
  Clear.
- **Adjust its texture**: recolour a mesh's texture without touching the
  original — see below.
- Sides are the driver's: "left" is the driver's left.

### Barriers in a design

A design captured from a course's road also takes the course's
**guardrails** as barrier meshes ("Left barrier", "Right barrier"; one
mesh per band). They are edited like any other mesh — place, size, tiling,
their own texture, adjustments — with two differences:

- where the design is used, the generated energy barrier is not drawn: the
  design's barrier meshes are;
- a barrier mesh is drawn only where its side of the road has its rail, so
  a no-rails stretch stays open.

A design with no barrier meshes leaves the generated barriers as they are.
Seen in the game. The collision rail is not changed by a design.

In the 3D view each design use is marked at its two ends in the design's
own colour. These marks, and the marks of looks and painted areas, show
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

## Sections: what is drawn where

The **Sections** module lists everything that textures the road, in the
order it lies along it: every **painted area** (lap road and branches),
every **stretch drawn with a design**, every **retail road look**. Above
the list, "Everywhere else" says what the plain road and barriers are drawn
with. In Texture mode the module sits on the right, beside the designer.

**Picking a section**

- Click its row: it is outlined white in the 3D view and the camera goes
  to it. Click the row again to let go.
- Or, in Texture mode, click it on the road. A painted area is on top of a
  design or look; click beside it to get what lies under.

**What can be done with the picked section**

| | Painted area | Design stretch | Road look |
|---|---|---|---|
| Move / resize | Along from–to, Across left–right (−1 … 1) | Along from–to | — |
| Replace | drag another texture onto the 3D view | choose another design | — |
| Tiling | "Repeats every" across × along, in units | (the design's meshes) | — |
| **Colours** (hue, saturation, brightness, contrast, tint, invert) | this area only | this stretch only, every mesh | — |
| Duplicate (Ctrl+D) | a copy right after it | a copy right after it | — |
| Hide / Show | yes | yes | — |
| Delete (Delete key) | yes | yes | yes |

"Edit the design's meshes" on a design stretch opens that design in
Inspect; a change there shows on every stretch drawn with it, while the
stretch's own colours stay its own.

**Recolouring part of the plain road.** Mark the part (Ctrl+drag an area,
or click then Shift+click for a stretch) and press **Make the marked … a
section** in the Sections module. That part becomes a painted area with
the road's present texture at its tiling; its colours can then be changed
without touching the rest of the road.

Colours are kept as "this texture + these adjustments": the texture file
is never changed, Reset puts it back, and the recoloured texture is made
when the track is built. In Texture mode the 3D view shows the lap road's
painted areas and designs with their colours as you move the sliders.

## The Textures module

- Your own `.png` files (track folder and your Places).
- Every retail stage's textures, as a grid. Click one to see it large.
- Outside Texture mode the module offers a button into the mode.

PNG textures are fitted to a power of two (8–256 a side) and compressed
for the game at build time. Retail textures are copied as they are.

## What Inspect shows in Texture mode

Always a preview of **what the road at the selection is drawn with** (the
marked stretch's start, else the cursor, else the start of the lap): the
design used there, a retail look's own road, or the plain road shown as a
design of its surface and barriers.

## Limits today

- Designs go on the lap road only (not branch or loose roads).
- The 3D view textures the lap road only (with its painted areas and
  designs); branch roads, tubes, gaps and barriers are not textured
  there. One texture layer per mesh is shown.
- A retail road look cannot be recoloured or resized; a section cannot be
  dragged in the 3D view yet (use its fields).
- A mesh's material is borrowed from a retail one; only its textures are
  swapped. The editor sets the first layer.
- 16 designs, 32 design uses, 8 looks and 32 painted areas per track.
- 31 of the 37 retail courses can be captured as a design.
- In the 3D view a design's barrier meshes are drawn along its whole
  stretch, and the flat generated barrier is still shown there; the game
  follows the rails.
- Barrier meshes come from a course's guardrail models; there is no
  "barrier only" design yet (hide the road meshes you do not want).
- Object designs are not built yet.
