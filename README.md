<div align="center">

# GX Forge

**A complete track editor for F-Zero GX.**

[![Build](https://github.com/karamzov123/GX-Forge/actions/workflows/build.yml/badge.svg?branch=main)](https://github.com/karamzov123/GX-Forge/actions/workflows/build.yml)
[![Release](https://img.shields.io/github/v/release/karamzov123/GX-Forge?include_prereleases&label=release&color=e60033)](https://github.com/karamzov123/GX-Forge/releases)
![Windows and Linux](https://img.shields.io/badge/platform-Windows%20%7C%20Linux-2b6cb0)
[![License: CC0 1.0](https://img.shields.io/badge/license-CC0%201.0-lightgrey)](LICENSE)

[Download](https://github.com/karamzov123/GX-Forge/releases) · [Documentation](docs/wiki/README.md) · [Commands and keys](docs/wiki/commands.md) · [Report an issue](https://github.com/karamzov123/GX-Forge/issues)

<img src="docs/pictures/editor.jpg" width="100%" alt="GX Forge: a selected pipe with its end handles in the 3D view, its settings, and the lap strip">

</div>

GX Forge covers the full course-building workflow in one application: road geometry, track surfaces, scenery, texturing, atmosphere and AI racing lines. It generates native game data, including collision, checkpoints and the minimap, and launches the finished course directly in the game.

## Editing modes

Each mode has its own tools, shortcuts and panel layout. The editor switches to the right mode as you select items, and every command remains available throughout.

| Mode | Key | Purpose |
|---|---|---|
| **Track** | `F1` | Road geometry: control points, banking, branches, gaps, tubes and rails |
| **Surface** | `F2` | Boost pads, recovery strips, jump plates, ice, dirt and damage zones |
| **Decorate** | `F3` | Scenery placement, from the game's own models or custom assets |
| **Texture** | `F4` | Road looks taken from 33 courses, painted areas, materials and color adjustment |
| **Studio** | `F6` | Animation, sky and fog, trigger zones and course rules, beside the 3D view |

## A first lap in minutes

Start from an in-game course and change what you like, or from a line on open ground and follow the guide: draw the road, close the lap, add pads, choose a look and a sky, and race it. Each step is one button, and the guide knows what is done by looking at the track.

## Road construction

<img src="docs/pictures/road.jpg" align="right" width="46%" alt="A selected control point with its movement and banking handles">

- Spline-based roads with full control of elevation and banking, including inverted sections
- Pipes, cylinders, tunnels and half pipes, which can change size along the way
- Shortcuts, run-offs and wide aprons as solid ground, and any number of roads beside the lap
- Branching routes, each with its own pads, rails and geometry
- Gaps, open edges and shaped cross-sections: bowls, humps, valleys and banked sides
- Parametric turns, hairpins, chicanes, S-bends, hills and helixes, previewed before they are applied
- Road sections imported from the original courses, with their original appearance

<br clear="right">

## Scenery and texturing

<img src="docs/pictures/decorate.jpg" align="right" width="46%" alt="The model library and preview in Decorate mode">

- The 3D view draws road, pads and models with the game's own materials, down to the moving textures
- A searchable library of models and textures from every course on your disc
- Custom `.glb` models and `.png` textures
- Stamp, align, randomize and array tools for placing objects along the road
- Make any stretch look like another course's road, with individually editable surfaces, trim, walls and lane markings
- Non-destructive hue, saturation, brightness, contrast and tint adjustment

<br clear="right">

## Atmosphere and animation

<img src="docs/pictures/studio.jpg" align="right" width="46%" alt="Sky and fog in the Studio">

- Eleven venue skies and a custom skyline, shown live on your track
- Fog that changes over time
- Keyframed objects, with ready-made motions as a starting point
- Dark zones, fog zones, triggers, smoke and gates, placed by clicking the road
- Moving platforms, and roads that move: lifts, ferries, drawbridges
- Rain, particles, spotlights and lens flares can be tried in the editor; they are not part of a built track yet

<br clear="right">

## Navigation and control

GX Forge is designed for fast, precise work on courses thousands of units long.

- **Camera:** orbit, pan and zoom, or fly freely with `W` `A` `S` `D` at adjustable speed. Frame a selection, switch to a top view, or recall up to nine saved viewpoints.
- **Direct manipulation:** move, raise, bank, rotate and duplicate in the viewport. Work planes extend the same controls to vertical surfaces.
- **Lap strip:** the entire lap laid out flat under the 3D view. Click to go anywhere on it; move, resize, copy and rearrange what lies on the road.
- **Command palette:** press `;` to find and run any command by name.
- **Precision:** snapping, numeric fields, distance markers and live coordinates.
- **Safe editing:** full undo history, autosave and recovery.
- **Customization:** reassignable shortcuts and a separate panel arrangement for each mode.

## Testing and distribution

<img src="docs/pictures/race.jpg" align="right" width="40%" alt="A GX Forge course running in the game">

- **Validation** identifies problems that would prevent a build and flags risky geometry as you work.
- **Drive-through and simulation** preview the lap and a five-machine race inside the editor.
- **Build & Test** places you on the starting grid in [FZGX-Native](https://github.com/karamzov123/FZGX-Native) or Dolphin, with up to 29 rivals.
- **AI racing lines** are generated for each course and can be edited.
- **Grand Prix mods** put several of your tracks into the game at once.
- **Export** produces a mod folder, a disc image, or a `.fzcourse` package that contains no game data and can be shared freely.

<br clear="right">

## Requirements

- Windows or Linux, 64-bit
- An F-Zero GX disc image, USA version (`GFZE01`), in `.iso` format. No game data is included with GX Forge.
- On Linux, `xdg-desktop-portal` or `zenity` for the file windows (most desktops have one)
- For testing: a game built with [FZGX-Native](https://github.com/karamzov123/FZGX-Native), or [Dolphin](https://dolphin-emu.org)

To begin, download the [latest release](https://github.com/karamzov123/GX-Forge/releases), start `gx-editor`, and select your disc image and game under **File → Paths…**. The [documentation](docs/wiki/getting-started.md) covers creating a first track.

## Status

GX Forge is in prerelease. The Windows version has been tested under Wine but not yet on Windows itself, and courses have not been verified on GameCube hardware. Each custom course replaces one of the original course slots.

A track's `template` and `builds` folders contain data from your disc and must not be distributed. Share the `.fzcourse` package instead.

## Building from source

```bash
cargo build --release
```

Requires Rust 1.88 or later. The executables `gx-editor` and `gx`, the [command-line tool](docs/wiki/cli.md), are written to `target/release`. The internals are described in [How it works](docs/wiki/how-it-works.md).

## Credits

Format research draws on the [F-Zero GX decompilation](https://github.com/karamzov123/fzero-gx-decomp), rayanht/fzgx (CC0; the LZ and `line__` implementations are ported from its tools) and gfz-documentation. GX Forge is an independent implementation and contains no code from other track editors. It was developed with AI coding assistance under human direction and testing.

Released under [CC0 1.0](LICENSE). F-Zero is a trademark of Nintendo. This project is not affiliated with or endorsed by Nintendo.
