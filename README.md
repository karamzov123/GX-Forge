<div align="center">

# GX Forge

**A track editor for F-Zero GX: draw a course, dress it, race it.**

[![Build](https://github.com/karamzov123/GX-Forge/actions/workflows/build.yml/badge.svg?branch=main)](https://github.com/karamzov123/GX-Forge/actions/workflows/build.yml)
[![Release](https://img.shields.io/github/v/release/karamzov123/GX-Forge?include_prereleases&label=download&color=e60033)](https://github.com/karamzov123/GX-Forge/releases)
![Windows and Linux](https://img.shields.io/badge/runs%20on-Windows%20%7C%20Linux-2b6cb0)

[Download](https://github.com/karamzov123/GX-Forge/releases) · [Guide](#guide) · [Full manual](docs/wiki/README.md) · [Build it yourself](#build-it-yourself)

<img src="docs/pictures/editor.jpg" width="100%" alt="GX Forge with a track open: settings on the left, the 3D view, and the lap as a timeline below">

</div>

## What it does

- **Roads:** draw in 3D with banks, hills, tunnels, pipes, open edges, gaps and splits, or start from one of the game's own roads
- **Pads and surfaces:** boost, recovery, jump, ice, dirt, damage
- **Scenery and textures:** everything on your disc, or your own `.glb` and `.png` files
- **Sky, fog, rain and lighting**, with ready-made moods
- **Rivals:** racing lines made for your track, and a simulated race inside the editor
- **Checks:** tells you what the game will object to before you build
- **One button** from the editor to the starting grid
- **Sharing:** a `.fzcourse` file with your track and none of the game's data

> [!IMPORTANT]
> You need your own USA disc (`GFZE01`) as a plain `.iso`. No game data is included here.

## Guide

### 1. Set up

[Download](https://github.com/karamzov123/GX-Forge/releases) and unpack GX Forge, then start `gx-editor`. In **File → Paths…**, choose your disc and the game to test in: one made with [FZGX-Native](https://github.com/karamzov123/FZGX-Native), or Dolphin.

### 2. Start a track

Pick a starting shape on the first page, or **File → New track project…**.

<img src="docs/pictures/start.jpg" width="75%" alt="The first page, with three starting shapes">

### 3. Shape the road (F1)

Click a white point, then drag it or its arrows; the road follows. The toolbar draws new roads and branches, splits the road and opens gaps. **Shapes** adds ready-made turns, hills and helixes.

<img src="docs/pictures/road.jpg" width="75%" alt="A selected point with its arrows; the orange road is a branch">

### 4. Add pads and surfaces (F2)

Click the road where you want one, then choose it in the toolbar. The list on the right shows everything on the track.

<img src="docs/pictures/pads.jpg" width="75%" alt="Boost pads and an ice patch on the road, with the list of items beside it">

### 5. Decorate (F3)

Open **Assets**, find a model from any of the game's courses, and drag it into the view. Your own `.glb` files work the same way.

<img src="docs/pictures/decorate.jpg" width="75%" alt="The model library with a preview, beside the track">

### 6. Give it a look (F4)

Drag a texture onto the road or a barrier, or take the whole look of a road from one of the game's courses.

<img src="docs/pictures/texture.jpg" width="75%" alt="Texture mode, with the textures of the game's courses">

### 7. Set the mood (F6)

The Studio holds the sky, fog, rain, lighting, moving objects and course rules.

<img src="docs/pictures/studio.jpg" width="75%" alt="World and Atmosphere in the Studio">

### 8. Try it, then race it

**Sim** runs a quick race in the editor. **▶ Build & Test** builds the track and puts you on its grid in the real game.

<img src="docs/pictures/sim.jpg" width="49%" alt="A simulated race in the editor"> <img src="docs/pictures/race.jpg" width="41%" alt="A track made with GX Forge, in the game">

### 9. Share it

**Build…**, then **Course Pack**, makes a `.fzcourse` file. Never share a track's `template` or `builds` folder: they hold data of the game.

**Handy keys:** `Ctrl+S` save · `Ctrl+Z` undo · `;` find any command · `F5` Build & Test · [all keys](docs/wiki/commands.md)

The [full manual](docs/wiki/README.md) explains every part.

## Good to know

- This is a prerelease: please [report](https://github.com/karamzov123/GX-Forge/issues) what goes wrong.
- The Windows version was tested under Wine, not yet on a Windows PC. Tracks were not tried on a real GameCube.
- Each track takes the place of one of the game's courses. Only the USA version of the game is supported.

## Build it yourself

```bash
cargo build --release      # target/release/gx-editor and target/release/gx
```

Rust 1.88 or newer. There is also a [command line](docs/wiki/cli.md), and a page on [how it works](docs/wiki/how-it-works.md).

## Thanks

What is known about the game's formats comes from the [F-Zero GX decompilation](https://github.com/karamzov123/fzero-gx-decomp), rayanht/fzgx (CC0; the LZ and `line__` code are ports of its tools) and gfz-documentation. No code of other track editors was used. Much of this program was written with AI coding assistants under human direction and testing.

[CC0 1.0](LICENSE). F-Zero is a trademark of Nintendo, which has nothing to do with this project.
