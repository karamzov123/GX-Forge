# Customizing

Most of this is in one window: **Preferences** (Ctrl+`,` · Edit →
Preferences… · ⚙ in the toolbar). It has four pages: Build & Test, Keys,
Panels, View.

## Keys

**Preferences → Keys.**

1. Choose whose keys to list: *Every mode* or one mode.
2. Find the command (the search box matches names and ids).
3. Click its key, then press the new one — with Ctrl, Shift or Alt if you
   like. Esc leaves it as it was.
4. ⟲ gives a command its own key back. "Reset all keys" does it for all.

- A key set under *Every mode* works everywhere unless a mode has its own
  for that command.
- A key you set replaces the command's own key in that scope and is shown
  in the toolbar, the menus and the `;` bar.
- If the same key is already yours on another command of that scope, the
  status line says so (the newest wins).
- That goes for the keys that mean the same in every mode too (Ctrl+S,
  Ctrl+Z, Ctrl+D, Ctrl+A, H, N, Home, T, P, ?, Ctrl+arrows): give one of
  those commands a key and its old key stops. A few keys are not commands
  and stay as they are: Delete, Esc, 1…9 with Alt or Shift, the arrow and
  bracket nudges, and the camera's W A S D, Space, Shift and Ctrl.

The same thing by hand, in the [settings file](#the-settings-file):

```json
{ "keys": { "global": { "view.top": "Ctrl+Shift+T" },
            "track":  { "road.add_node": "k", "road.cut": "x" } } }
```

Scopes: `global`, `track`, `surface`, `decorate`, `test`, `open`,
`texture`. Ids are on [Commands and keys](commands.md). A key is written
like `k`, `F9`, `Ctrl+Shift+K`. Mistakes are reported in the status line
when the editor starts.

## Panels

Each of the five side modules (Inspect, Filter, Assets, Textures,
Sections) is on the **left**, on the **right**, or **hidden** — separately
for each mode, so the layout changes when the mode does. Everything starts
on the left, except Sections in Texture mode, which starts on the right
beside the designer.

- **Preferences → Panels**: a grid of module × mode.
- Or right-click a module's tab: "Move to the right side", "Hide".
- "*MODE*'s arrangement in every mode" copies the current mode's layout to
  all; "Everything on the left" is the starting arrangement.
- The arrow at a panel's head folds it to a strip at the window's edge.
- The timeline folds with the arrow at its head.

Settings file form:

```json
{ "layouts": { "SURFACE": { "right": ["Filter"], "hidden": [] } } }
```

## View

**Preferences → View.**

| Option | What it does |
|---|---|
| Camera view boxes | the colour of the numbered boxes at the top right of the 3D view |
| Mode-coloured border round the view | off by default |
| Snap dragged points to | off, 5, 10, 25, 50, 100 world units |
| Checkpoint nodes | draw the game's checkpoint nodes across the road |
| Guides (toolbar → Guides) | grid, height stems, distance markers, coordinates, compass: each on or off, remembered between sessions ([The editor window](editor.md#the-3d-view)) |
| Free camera speed | ×0.1 to ×10 (also the mouse wheel while the camera is free) |

**Camera views** (Alt+1…9 saves, 1…9 recalls, Alt+Shift+number deletes,
right-click a box for its menu) are kept per track.

## Build & Test

**Preferences → Build & Test** (the same as 🎮 in the status bar): how the
test starts, rivals, controls, and how many old builds to keep. See
[Build & Test](build-and-test.md).

## The Filter module

Drag a group by its name to reorder it; lock its place with the lock at
the right; keep it open with the lock left of its arrow. Kept per track.

## The Assets and Textures libraries

Add your own folders under **Places** ("+ Add folder…"). They are
remembered across tracks.

## Where things are kept

| What | Where |
|---|---|
| Keys, panel arrangement, and the small preferences: Source ISO, test start / rivals / controls, builds to keep, folded panels, timeline open, guides, view box colour, mode border, library Places | the settings file: `~/.config/gx-forge/settings.json` (or `GX_SETTINGS`) |
| Window size, last folders, other egui state | the app's own state: `~/.local/share/gxforge/` |
| Camera views, Filter order and locks | the track: `<track>/editor.json` |
| The track itself | `<track>/layout.json` |

### The settings file

One JSON object. Each part of the editor owns one key in it (`"keys"`,
`"layouts"`, `"editor"`) and rewrites only that, so hand edits to the rest
are kept. `"editor"` holds the small preferences by name (`source_iso`,
`guides` — grid, stems, markers, coordinates, compass —, `test_entry`,
`test_rivals`, `test_controls`, `keep_builds`, `folded_panels`,
`timeline_open`, `bookmark_colour`, `mode_border`, `asset_places`).
Editors before November 2026 kept those in the app's own state; the first
time one is read it is moved into the file.
It is read when the editor starts. A missing or unreadable file is the
same as an empty one.

## Environment variables

| Variable | What it sets | Default |
|---|---|---|
| `GX_SETTINGS` | the settings file | `~/.config/gx-forge/settings.json`; on Windows `%APPDATA%\gx-forge\settings.json` |
| `GX_PC_BIN` | the FZGX-Native game | looked for |
| `GX_DOLPHIN` | the Dolphin program | looked for |
| `GX_DOLPHIN_PROFILE` | the Dolphin user folder for the GC adapter choice (and the base of the keyboard profile) | none |
| `GX_DOLPHIN_ARGS` | extra Dolphin arguments | none |
| `GX_KEYBOARD_PROFILE` | where the keyboard profile is made | `keyboard-profile` in the editor's own folder |
| `GX_GCMEM_SERVER`, `GX_DOL`, `GX_RACER_TRACE` | the memory helper, the disc's `main.dol` and the trace script, for position traces | none: no traces |
| `GX_PYTHON` | the Python that runs the helpers | `python3` |
| `GX_SYMBOL_FONT` | a symbols font for icon glyphs | the system Nerd Font symbols font; without one, plain shapes |
| `GX_RETAIL_ISO`, `GX_RETAIL_FILES` | retail data for tests | unset: those tests skip |
| `GX_REQUIRE_RETAIL` | `1` makes a missing retail path a test failure | unset |
| `GX_GATE_TMPDIR` | where the full test gate writes its 1.4 GB temporaries | `target/gate-tmp` |

Nobody needs these to use the editor: **File → Paths…** sets the same things
and wins over a variable. They are for scripts and tests.

## Changing what is not a setting yet

These are fixed in code today. Each is one table, easy to change and
rebuild:

| What | Where |
|---|---|
| Commands, menus, toolbar groups, each mode's own keys, mode colours | `crates/gx-editor/src/commands.rs` |
| Asset category chips and their name matches | `crates/gx-editor/src/categories.rs` |
| The keyboard controller mapping | `crates/gx-editor/src/dolphin.rs` (`KEYBOARD_PAD`), or remap in Dolphin |
| The eight design mark colours | `crates/gx-editor/src/designer.rs` (`design_colour`) |
| The starter layout of a new track | `examples/layouts/demo-effects.json` |

After changing commands or keys, regenerate [Commands and keys](commands.md)
(see the wiki's [front page](README.md#keeping-this-wiki-true)).

Not customizable yet: free docking of modules, the timeline as a movable
module, right-click menu contents, theme colours.
