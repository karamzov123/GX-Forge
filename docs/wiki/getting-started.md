# Getting started

## What you need

- Your own **F-Zero GX disc (USA, `GFZE01`)** as a plain `.iso` file (not
  CISO or RVZ). No game data ships with GX Forge.
- To race your track, one of:
  - a game made with [FZGX-Native](https://github.com/karamzov123/FZGX-Native)
    from the USA disc (the quickest: a build starts in seconds), or
  - the Dolphin emulator.

## Get it

Download the package for Linux or Windows from the
[releases](https://github.com/karamzov123/GX-Forge/releases), unpack it
anywhere and start `gx-editor`. It holds two programs:

- `gx-editor`: the editor (this wiki is mostly about it).
- `gx`: the command line ([reference](cli.md)). The editor does not need it
  to build a track.

To build it yourself you need Rust 1.88 or newer:

```bash
cargo build --release      # makes both in target/release/
```

## Tell it where things are

**File → Paths…** is the one place for everything outside a track: the disc,
the FZGX-Native game, Dolphin and its user folder. Each line has a chooser
and says whether what you gave it was found. One left empty is looked for in
the usual places.

## Your first track

1. Start `gx-editor`.
2. **File → Paths…**: choose your disc and the game to race in. They are remembered.
3. **File → New track project…**: name a folder that does not exist yet.
   The editor imports course slot 1 from the ISO as a *template* and starts
   you on a demo layout.
4. The road is drawn in the 3D view. Click a point and drag it; the road
   follows live.
5. Press **▶ Build & Test** (bottom right). A few seconds later the game is
   on the starting grid of your course.

To open a track later: **File → Open track project…**, or
`gx-editor <track folder>`.

## What is in a track folder

| Path | What it is |
|---|---|
| `layout.json` | **Your track.** Everything you author. Saved with Ctrl+S. [Format](layout-json.md) |
| `layout.autosave.json` | Written while you work; offered back after a crash. Removed by a save |
| `editor.json` | Editor state for this track: saved camera views, the Filter tab's order and locks. Not part of the track |
| `template/` | A course from your disc, the base of every build. Never edited. **It is game data: do not share it** (share a [course pack](course-packs.md) instead) |
| `assets/` | Your own `.glb` models and `.png` textures (files dropped from outside are copied here) |
| `builds/` | Test builds: a mod folder for FZGX-Native, or an ISO for Dolphin. Old ones are removed (the newest 3 are kept by default) |
| `traces/` | Position traces of test races (20 samples a second) |

Every build starts from the untouched `template/`, so builds never pile up
on each other: the same `layout.json` always gives the same course.

## The few rules the game imposes

- **The start line is at the world origin** (x = z = 0) and the road leaves
  it toward −z. The game places the starting grid from fixed world points,
  so point 0 cannot move sideways and a track is never shifted.
- **A lap must be a closed loop for the game.** You may leave roads open in
  the editor; the build closes the lap with *gaps* (see [Roads](roads.md#open-roads-and-gaps)).
- A built track **replaces one of the game's course slots**. Slot 9 (Half
  Pipe) is the usual choice; see [Build & Test → Slots](build-and-test.md#slots).

## Units

World units are the game's. A retail road is about 96 wide; a machine is
a few units long; the demo layouts are 4,000–8,000 around. Distances "along
the lap" are measured along the road's centre from the start line.
