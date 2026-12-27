# Build & Test

**▶ Build & Test** (status bar, bottom right; F5) saves the track, builds it
and starts the game on your course. ■ Stop closes that game again. The
editor only ever stops the processes it started.

It races in one of two games (🎮 → where to test):

| | What is built | What it needs (File → Paths…) |
|---|---|---|
| **FZGX-Native** (default) | a small mod folder in `builds/`; your own mods and save are not touched | the program of a game made with FZGX-Native from the USA disc |
| **Dolphin** | `builds/<slot>-<stamp>.iso`, a copy of your disc with one course replaced | the Dolphin program |

## What a build does

1. Saves `layout.json`.
2. Starts from the untouched `template/` and generates the course: the
   collision and checkpoints the game drives on, the road and barrier
   models, pads and surfaces, the minimap, the course-select preview,
   placed models and textures. ([How it works](how-it-works.md))
3. Writes the mod folder or the ISO.
4. Starts the game on it. With Dolphin and the memory helper set, a position
   trace goes into `traces/`.

It refuses to start Dolphin while one it did not launch is running.

## How the test starts (🎮 → "Build & Test opens the course in")

| Choice | What happens |
|---|---|
| **Practice race, straight in** (default) | On the grid at once with no logos, title or menus. 🎮 → Rivals sets the computer machines (1–29). The game's practice race has no lap counter and never ends by itself |
| **Time Attack, straight in** | The same way; 3 laps, no rivals. Use this to check that laps count |
| **Menus** | The unpatched game from its title screen |

In Dolphin, "straight in" works by a small patch of the game for the
test only; nothing is pressed, so it works with any controller. On that
path the machine is Blue Falcon and the memory card is not read.

## Controls (🎮 → Test controls)

These are for Dolphin; FZGX-Native uses the controls set in the game itself.

| Choice | What it is |
|---|---|
| **Keyboard** (default) | Controller 1 on the keyboard: arrows steer, Z = A, X = B, Q / W = L / R, Enter = Start ([all keys](commands.md#the-game-controller-on-the-keyboard-build--test)). The profile is made once in the editor's own folder; remap it in Dolphin if you like |
| **GC adapter** | The Dolphin user folder in File → Paths… |
| **Custom profile…** | Any Dolphin user folder (it must have `Config/` inside) |

## Slots

A built track replaces one retail course slot (Inspect with nothing
selected → Course → Slot). The picker marks:

- slots whose in-race **minimap** camera frames your track (the minimap is
  drawn from a fixed camera per slot; if it does not frame the track, the
  map is wrong or a dot);
- slots with a **node cap** — the game has code tied to node numbers of
  some courses, so those slots allow fewer nodes (slot 1: 107).

Slot 9 (Half Pipe, Emerald Cup) frames the demo layouts and has no cap.
The slot also decides the venue: sky, lighting and background scenery.

## Notices

⚠ in the status bar opens **Track notices**: cautions in plain sentences
(an open lap, a tight roll, a gap that ends higher than it starts…).
Problems that block a build are red in the status bar itself.

## Ghost CPU simulator

**⚡ Sim** (status bar, or View → Simulate CPU race) runs 5 ghost F-Zero
machines directly in the 3D viewport without building an ISO, using 60 Hz
momentum physics derived from the GFZE01 decompilation (machine weight,
quadratic aerodynamic drag, weight-dependent rising/falling jump gravity,
speed-proportional jump plates, boost drag reduction, shield energy,
rail-aware wall bounces, and open-edge fall-offs). The top-left HUD lets
you pause, restart the grid, click any machine to follow it with the chase
camera, toggle the 4-lane **AI** overlay, and turn on **Edit AI** to tune
apex/dash-pull/margin or click and drag waypoints directly on the road
(saved in `layout.json` and exported into `enemy_line/lineNN.bin`).

## Old builds

Test ISOs are 1.4 GB each (mod folders are small). After every Build & Test the older ones are
removed with their logs and traces; 🎮 → "Keep the newest" sets how many
stay (default 3), and "Clean now" removes the rest at once.

## Traces

Traces need Dolphin and the three lines under "Position traces" in File →
Paths… (a memory helper is not part of GX Forge; without one, races run
without a trace). `traces/*.jsonl` holds 20 samples a second of the racers' positions and
lap progress. They are for diagnosing a course (where a machine fell,
whether laps counted).

## If the game misbehaves

- Racers frozen and a broken camera on *every* course, retail included: it
  is Dolphin's floating-point JIT on your computer. Put
  `-C Dolphin.Debug.JitFloatingPointOff=True` into "Dolphin options" in
  File → Paths….
- A machine stopped by something invisible near the start: check the slot's
  node cap.
- A jump that does not carry: see [gaps](roads.md#open-roads-and-gaps).
