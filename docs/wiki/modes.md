# Modes

A mode is a way of working: its own single-key shortcuts, its own toolbar,
and its own arrangement of side modules. **A mode never changes what you
can click or what a click picks**, and every command still runs in every
mode from the menus and the `;` bar.

| Key | Mode | Colour | For |
|---|---|---|---|
| F1 | **TRACK** | green | The road itself: points, banks, tubes, rails, profiles, branches, gaps, and roads with ends |
| F2 | **SURFACE** | amber | What lies on the road: boost pads, recover strips, jump, ice, dirt, damage |
| F3 | **DECORATE** | violet | Objects and scenery |
| F4 | **TEXTURE** | pink | How things are drawn: designs, meshes, textures |

The current mode is named in its colour at the bottom left of the window.
That is the only place it is shown, unless you turn on the mode-coloured
border round the 3D view (Preferences → View).

**F6** opens the **Studio** instead of the 3D view: moving objects, sky and
atmosphere, zones and rules, lights. **F5** is Build & Test in every mode.

## The mode follows the selection

| You select… | Mode |
|---|---|
| a point, a whole road, a spot on the road, a tube, rail stretch, profile or branch | TRACK |
| a pad, strip or surface patch; a marked stretch of road | SURFACE |
| an object | DECORATE |

Switching by hand with an F key keeps the selection and shows that mode's
tools for it.

**TEXTURE is the exception:** nothing you select puts you in or out of it.
Only F4, or "Texture mode" in any right-click menu, enters it; only an F
key leaves it.

## What changes with the mode

- **Keys.** Each mode has its own single keys (B is "boost pad" in SURFACE,
  "draw branch" in TRACK, "stamp" in DECORATE). The full table is on
  [Commands and keys](commands.md); the `;` bar shows every command's key
  for the mode you are in, and other modes' keys dimmed in that mode's
  colour.
- **Toolbar.** The mode's tools in captioned groups; what does not fit goes
  under "More…".
- **Side modules.** Each mode remembers which modules are on the left, on
  the right, or hidden. See [Customizing → Panels](customizing.md#panels).
- **Marks in the 3D view.** Painted areas, retail looks and designs are
  marked only in TEXTURE mode, and the road is drawn with its textures
  there.

All of it can be changed: see [Customizing](customizing.md).
