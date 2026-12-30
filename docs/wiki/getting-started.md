# Getting started

## What you need

- Your own **F-Zero GX disc (USA, `GFZE01`)** as a plain `.iso` file (not
  CISO or RVZ). No game data ships with GX Forge.
- Windows or Linux, 64-bit. On Linux the file windows need
  `xdg-desktop-portal` (most desktops have it) or `zenity`.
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

## Your first lap

1. Start `gx-editor` and choose your disc and the game to race in (the
   first card on the Home page, or **File → Paths…**). They are remembered.
2. **Blank → Create**, and name a folder that does not exist yet.
   You get a start line on open ground.
3. Follow the card **Your first lap** at the top of Inspect. It shows the
   next step with a button for it:
   - **Draw the road**: the view turns to look down. Click the ground,
     point after point; click the ringed end behind the start line to close
     the lap.
   - **Close the lap**, if you stopped before that.
   - **Give it some speed**: two boost pads and a recover strip.
   - **Choose a road look**: make it look like one of the game's courses.
   - **Choose a sky**: a venue's sky, fog and light.
   - **Race it**: **▶ Build & Test**. The game starts on the grid of your
     course.

The card looks at the track itself, so any order works, and **Later**
passes over a step. It goes away once the track has been raced, or with its
×, and is not there on a track made from an in-game course;
**Help → First lap guide** brings it back on any track.

## Other ways to start

**New track** on the Home page, and **File → New track…** at any time (an open
track is saved first), has three cards:

- **Blank**: the start line above.
- **Circle or oval**: a closed lap, ready to shape and race. It asks for the
  shape and the size.
- **An in-game course**: any course of the game, by cup (the story courses
  are under **Story**), complete with its road, scenery and sky. See
  [Changing an in-game course](modes.md#changing-an-in-game-course).

Demo Circuit, Clean Oval and Technical Circuit start from a finished lap.
Three goals and A way out show [other kinds of race](roads.md#start-line-and-goals).
(On the Home page they are under **Circle or oval**.) Your own tracks can stand there too:
**File → Save as a starter track** ([Presets](customizing.md#presets)).

To open a track later: **File → Open track project…**, or
`gx-editor <track folder>`.

To delete a track: **Delete…** on its card on the Home page. It asks first, and
moves the whole folder to the system's trash, or, where there is none, deletes
it for good. **×** only takes the card off the list.

## What is in a track folder

| Path | What it is |
|---|---|
| `layout.json` | **Your track.** Everything you author. Saved with Ctrl+S. [Format](layout-json.md) |
| `layout.autosave.json` | Written while you work; offered back after a crash. Removed by a save |
| `editor.json` | Editor state for this track: saved camera views, the Outliner's order and locks. Not part of the track |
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
