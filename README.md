<div align="center">

# GX Forge

**Plan, build and race your own tracks for F-Zero GX.**

[![Build](https://github.com/karamzov123/GX-Forge/actions/workflows/build.yml/badge.svg?branch=main)](https://github.com/karamzov123/GX-Forge/actions/workflows/build.yml)
[![Release](https://img.shields.io/github/v/release/karamzov123/GX-Forge?include_prereleases&label=download&color=e60033)](https://github.com/karamzov123/GX-Forge/releases)
![Windows and Linux](https://img.shields.io/badge/runs%20on-Windows%20%7C%20Linux-2b6cb0)

[Download](https://github.com/karamzov123/GX-Forge/releases) · [Quick start](#quick-start) · [Guide](docs/wiki/README.md) · [Share a track](docs/wiki/course-packs.md) · [Build it](#build-it-yourself)

<img src="docs/pictures/editor.png" width="100%" alt="A track open in GX Forge">

<img src="docs/pictures/race-1.jpg" width="32.8%" alt="A 30-machine race on a track made with GX Forge"> <img src="docs/pictures/race-2.jpg" width="32.8%" alt="Inside a tunnel section"> <img src="docs/pictures/race-3.jpg" width="32.8%" alt="A course that splits into two roads">

</div>

Draw a road, press **Build & Test**, and you are on its starting grid in the real game, with 29 rivals that know the way round.

- **Plan:** draw the lap in 3D with points, banks, widths, hills and turns; see its length, its slopes and what the game will object to before you build
- **Roads:** tunnels and pipes, open edges, jumps over gaps, branches that split and join, or a road taken from one of the game's own courses
- **Pads and surfaces:** boost pads, recovery strips, jump plates, ice, dirt, damage
- **Looks:** textures and models from your own disc or your own `.png` and `.glb` files, eleven venues with their sky and fog
- **Rivals:** racing lines made for your track, which you can edit; a simulated race in the editor without starting the game
- **Test:** straight onto the grid in [FZGX-Native](https://github.com/karamzov123/FZGX-Native) or in Dolphin
- **Share:** a `.fzcourse` file that holds your track and none of the game's data, a mod folder, or a Grand Prix of several tracks

> [!IMPORTANT]
> No game data is in this repository or its downloads. You need your own copy of the USA disc (`GFZE01`) as a plain `.iso`.

## Quick start

1. Get the package for your system from the [releases](https://github.com/karamzov123/GX-Forge/releases), unpack it and start `gx-editor`.
2. **File → Paths…**: choose your disc, and the game to test in: a game made with FZGX-Native from the USA disc, or Dolphin.
3. **File → New track project…**: you start on a small demo track.
4. Drag its points, then press **▶ Build & Test**.

The [guide](docs/wiki/README.md) explains every part, from the [first track](docs/wiki/getting-started.md) to [branches](docs/wiki/roads.md) and [your own textures](docs/wiki/texturing.md).

## How far it is

This is a prerelease: please [report](https://github.com/karamzov123/GX-Forge/issues) what goes wrong.

- The demo tracks were raced in FZGX-Native on Linux by the computer's drivers, with laps, tunnels and branches. Every one of the disc's courses is read by the tests.
- Dolphin was used all through development; the Windows version was only started under Wine so far.
- Only the USA version of the game is supported.
- On a real GameCube, tracks must stay within the console's memory. The editor shows how much is left. Not tried on a console.
- Each track takes the place of one of the game's courses.

**Do not share a track's `template` or `builds` folder:** they hold data of the game. Share a `.fzcourse`.

## Build it yourself

```bash
cargo build --release      # target/release/gx-editor and target/release/gx
cargo test --workspace     # without a disc, the tests that need one are skipped
```

Rust 1.88 or newer. On Linux the file choosers use your desktop's portal. The [`gx` command line](docs/wiki/cli.md) reads and writes the game's files, and
[How it works](docs/wiki/how-it-works.md) says how a layout becomes a course.

## Sources and thanks

What is known about the formats comes from the [F-Zero GX decompilation](https://github.com/karamzov123/fzero-gx-decomp), rayanht/fzgx (CC0; the LZ and
`line__` code are ports of its tools), and the pages of gfz-documentation. No code of other track editors was used.

Much of this program was written with AI coding assistants under human direction and testing.

[CC0 1.0](LICENSE). F-Zero is a trademark of Nintendo, which has nothing to do with this project.
