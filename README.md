<div align="center">

# GX Forge

**A complete track editor for F-Zero GX.**

[![Build](https://github.com/karamzov123/GX-Forge/actions/workflows/build.yml/badge.svg?branch=main)](https://github.com/karamzov123/GX-Forge/actions/workflows/build.yml)
[![Release](https://img.shields.io/github/v/release/karamzov123/GX-Forge?include_prereleases&label=release&color=e60033)](https://github.com/karamzov123/GX-Forge/releases)
![Windows and Linux](https://img.shields.io/badge/platform-Windows%20%7C%20Linux-2b6cb0)
[![License: CC0 1.0](https://img.shields.io/badge/license-CC0%201.0-lightgrey)](LICENSE)

[Download](https://github.com/karamzov123/GX-Forge/releases) · [Documentation](docs/wiki/README.md) · [Commands and keys](docs/wiki/commands.md) · [Report an issue](https://github.com/karamzov123/GX-Forge/issues)

<img src="docs/pictures/editor.jpg" width="100%" alt="GX Forge: course settings, the 3D viewport and the lap timeline">

</div>

GX Forge covers the full course-building workflow in one application: road geometry, track surfaces, scenery, texturing, atmosphere and AI racing lines. It generates native game data, including collision, checkpoints and the minimap, and launches the finished course directly in the game.

## Editing modes

Each mode has its own tools, shortcuts and panel layout. The editor switches to the right mode as you select items, and every command remains available throughout.

| Mode | Key | Purpose |
|---|---|---|
| **Track** | `F1` | Road geometry: control points, banking, branches, gaps, tubes and rails |
| **Surface** | `F2` | Boost pads, recovery strips, jump plates, ice, dirt and damage zones |
| **Decorate** | `F3` | Scenery placement, from the game's own models or custom assets |
| **Texture** | `F4` | Road designs, painted areas, materials and color adjustment |
| **Studio** | `F6` | Animation, atmosphere, lighting, trigger zones and course rules |

## Road construction

<img src="docs/pictures/road.jpg" align="right" width="46%" alt="A selected control point with its movement and banking handles">

- Spline-based roads with full control of elevation and banking, including inverted sections
- Pipes, cylinders and tunnels
- Branching routes, each with its own pads, rails and geometry
- Gaps, open edges and shaped cross-sections: bowls, humps, valleys and banked sides
- Parametric turns, hairpins, chicanes, S-bends, hills and helixes, previewed before they are applied
- Road sections imported from the original courses, with their original appearance

<br clear="right">

## Scenery and texturing

<img src="docs/pictures/decorate.jpg" align="right" width="46%" alt="The model library and preview in Decorate mode">

- A searchable library of models and textures from every course on your disc
- Custom `.glb` models and `.png` textures
- Stamp, align, randomize and array tools for placing objects along the road
- Reusable road designs with individually editable surfaces, trim, walls and lane markings
- Non-destructive hue, saturation, brightness, contrast and tint adjustment

<br clear="right">

## Atmosphere and animation

<img src="docs/pictures/studio.jpg" align="right" width="46%" alt="World and Atmosphere in the Studio">

- Eleven venue skies, or a custom panorama and skyline
- Fog, rain, snow, dust and embers, with presets as a starting point
- Separate lighting for the course and the machines
- Keyframed objects and moving platforms
- Spotlights, lens flares, trigger zones and hazards

<br clear="right">

## Navigation and control

GX Forge is designed for fast, precise work on courses thousands of units long.

- **Camera:** orbit, pan and zoom, or fly freely with `W` `A` `S` `D` at adjustable speed. Frame a selection, switch to a top view, or recall up to nine saved viewpoints.
- **Direct manipulation:** move, raise, bank, rotate and duplicate in the viewport. Work planes extend the same controls to vertical surfaces.
- **Timeline:** the entire lap laid out flat, with a lane for each type of item. Select, trim, copy and rearrange as in a video editor.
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
- **Export** produces a mod folder, a disc image, or a `.fzcourse` package that contains no game data and can be shared freely.

<br clear="right">

## Requirements

- Windows or Linux, 64-bit
- An F-Zero GX disc image, USA version (`GFZE01`), in `.iso` format. No game data is included with GX Forge.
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
