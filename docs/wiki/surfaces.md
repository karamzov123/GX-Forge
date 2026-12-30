# Pads and surfaces

Everything here lies **on** the road and is placed by distance along the
lap (or along a branch's road from its fork) and a position across.

| Item | In the game | Key in SURFACE mode |
|---|---|---|
| **Boost pad** | the dash plate; each gets a board | B |
| **Recover strip** | the pit lane that refills energy | R |
| **Jump plate** | launches the machine | J |
| **Ice** | slippery | I |
| **Dirt** | about 16% slower | U |
| **Damage zone** | drains energy | M |

## Adding

- Press the key with nothing marked: the tool is in hand, and each click on
  the road puts one there. **Esc** puts it away.
- Or click the road to put the cursor there first, then press the key, use the
  toolbar, or right-click → Add here. The item goes where the cursor is,
  across the road too.
- Mark a stretch (Shift+click) and right-click it → "Make this stretch"
  to make a strip or patch exactly that long.
- Mark an **area** (Ctrl+drag on the road) and choose "Fill with": the item covers
  that area edge to edge.
- Right-click the lap strip → Add here.

## Editing

- Drag in 3D or on the lap strip. Drag an end on the strip to change
  its length.
- Fields (Inspect, or the item's row in the Outliner): position, length, width,
  and **lateral** — −1 is the left edge, 0 the centre, +1 the right edge.
  In a tube, lateral runs round the wall.
- A recover strip is either lanes inward from the road edges (`side`: both,
  left, right) or one lane anywhere across (`lateral`).
- Several selected: Inspect shows "All N together" (slide, hide,
  duplicate, delete) above each one's own row.
- Ctrl+D duplicates, Ctrl+C / X / V copy, cut and paste at the cursor,
  Ctrl+E splits at the cursor, H hides.

## How they look in the game

Boost pads get the retail board. Recover lanes are drawn with the pit
lane's art. Jump, ice, dirt and damage patches are drawn with retail art
taken from other stages (read from the Source ISO at build time).

The 3D view draws the same boards and art, as soon as the Source ISO has been
read; without it they are flat coloured shapes. The marker that floats over a
boost pad in a race, and the boards' moving light, are only in the game. Turning textures off (Alt+T) shows the
flat shapes again.

## Limits

- Pads are refused on gaps, and on a tube's axis (use lateral to put them
  on the wall).
- The computer's racers steer for boost pads, and for a jump plate only where a
  gap begins within 150 units after it.
- A jump plate is 70 units long when added by "Jump plates at road ends".
