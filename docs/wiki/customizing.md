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
- If another command already has the key there (yours or the editor's own),
  the status line says which (the newest wins).
- A key set for one mode leaves the command's key in the other modes as it was.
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

Each of the four side modules (Inspect, Outliner, Assets, Textures) is on the **left**, on the **right**, or **hidden** — separately
for each mode, so the layout changes when the mode does. Everything starts
on the left, except Assets in Decorate mode and Textures in Texture mode,
which start on the right. The Studio's panel is on the side where Inspect is.

- **Preferences → Panels**: a grid of module × mode.
- Or right-click a module's tab: "Move to the right side", "Hide".
- "*MODE*'s arrangement in every mode" copies the current mode's layout to
  all; "Everything on the left" is the starting arrangement.
- The arrow at a panel's head folds it to a strip at the window's edge.
- The lap strip folds with the arrow at its left.

Settings file form:

```json
{ "layouts": { "SURFACE": { "right": ["Outliner"], "hidden": [] } } }
```

## View

**Preferences → View.**

| Option | What it does |
|---|---|
| Camera view boxes | the colour of the numbered boxes at the top right of the 3D view |
| Mode-coloured border round the view | off by default |
| Theme | *Editorial Black* or *Slate Studio*: the colours, corners and letters of the whole window |
| Free camera speed | ×0.1 to ×20 (also the mouse wheel while flying) |
| Scrolling comes from | *tell by itself*, *a trackpad* or *a mouse wheel*: what [two fingers do in the 3D view](editor.md#the-3d-view) |
| Camera fly | Always-on WASD / E / Q; off, they fly while the right mouse button is held |

What the view draws is chosen in the toolbar, not here: **Snap** (off, 5, 10,
25, 50, 100 world units) and **View** (work plane, checkpoint nodes, textured
road, game lighting, [guides](editor.md#the-3d-view)). Both are remembered.

**Camera views** (Alt+1…9 saves, 1…9 recalls, Alt+Shift+number deletes,
right-click a box for its menu) are kept per track.

## Build & Test

**Preferences → Build & Test** (the same as 🎮 in the status bar): how the
test starts, rivals, controls, and how many old builds to keep. See
[Build & Test](build-and-test.md).

## The Outliner

Drag a group by its name to reorder it; lock its place with the lock at
the right; keep it open with the lock left of its arrow. Kept per track.

## The Assets and Textures libraries

Add your own folders under **Places** (**+** in the search line). They are
remembered across tracks, and so are favourites, recent picks, and how the
libraries are laid out (what is folded, list or cards, the sizes).

## Presets

The Studio's **moods** and **motions**, the library's **kinds of model** and
the **starter tracks** on the Home page come from files. Yours are the
`.json` files in the `presets` folder beside the settings file (**Presets
folder** on the Home page opens it).

- **Save mood…** beside the moods and **Save motion…** beside the motions keep the current one under a
  name. The same name again replaces it.
- **File → Save as a starter track** offers the open track on the Home page.
  A track that uses PNG textures or GLB models of your own cannot be one: a
  preset is a single file without them. (A mood can: it holds the pictures and
  models of its sky, up to 24 MB.)
- Give someone a preset by giving them its file; theirs go in your folder.
  They are read when the editor starts and with ⟳ on the Home page. To be
  rid of one, delete its file.
- A `layout.json` put in the folder is a starter track named like the file.

One file can hold any of the four:

```json
{
  "moods":      [ { "name": "Red dusk", "atmosphere": { "venue": "fire_field", "fog_color": [120, 20, 20] },
                    "weather": { "mote_preset": "embers" } } ],
  "motions":    [ { "name": "Bob", "duration_frames": 120,
                    "keyframes": [ { "frame": 0 }, { "frame": 60, "offset": [0, 40, 0] }, { "frame": 120 } ] } ],
  "categories": [ { "name": "Gates", "keywords": ["GATE"], "exclude": ["LOWGATE"] } ],
  "tracks":     [ { "name": "Hill", "about": "one long climb", "layout": { } } ]
}
```

The fields are those of [`layout.json`](layout-json.md) (`atmosphere`,
`studio.weather`, `studio.fog_curves`, an object's `animation`, the whole
layout). A mood changes only the fields it names. A preset with the name of
a built-in one takes its place. What cannot be read is named on the Home
page and in the status line, and the rest still loads. A mood that
names files must hold them in `files` (a plain name, and the bytes in base64);
any other preset that names files is refused. The built-in ones, as examples:
`crates/gx-editor/presets/`.

## Where things are kept

| What | Where |
|---|---|
| Keys, panel arrangement, and the small preferences: Source ISO, test start / rivals / controls, builds to keep, folded panels, lap strip open, guides, view box colour, mode border, library Places | the settings file: `~/.config/gx-forge/settings.json` (or `GX_SETTINGS`) |
| Your names and tags for models and textures | `names.json` beside the settings file |
| Presets of your own | `presets/` beside the settings file |
| Window size, last folders, other egui state | the app's own state: `~/.local/share/gxforge/` |
| Camera views, the Outliner's order and locks | the track: `<track>/editor.json` |
| The track itself | `<track>/layout.json` |

### The settings file

One JSON object. Each part of the editor owns one key in it (`"keys"`,
`"layouts"`, `"editor"`) and rewrites only that, so hand edits to the rest
are kept. `"editor"` holds the small preferences by name (`source_iso`,
`guides` — grid, stems, markers, coordinates, compass —, `test_entry`,
`test_rivals`, `test_controls`, `keep_builds`, `folded_panels`,
`lap_strip`, `bookmark_colour`, `mode_border`, `asset_places`,
`library`).
Editors before November 2026 kept those in the app's own state; the first
time one is read it is moved into the file.
It is read when the editor starts. A missing or unreadable file is the
same as an empty one; before the editor writes over a file it could not
read (a slip in a hand edit), it keeps it as `settings.json.unreadable`.

### Names and tags

`names.json` can be copied to another computer or given to someone. One
entry for each named thing:

```json
{ "retail:25:SAN_BIG_GATE": { "name": "Desert arch", "tags": ["gates", "my city"] } }
```

The key is `retail:<stage>:<model>` or `retail:<stage>:<texture number>` for
the disc's, `glb:<path>` and `png:<path>` for files (a model in the track's
folder by its path in it, so the same path in another track has the same
name). It is read when the editor starts. Of tagged files only those in the
track's folder and your Places are listed.

## Environment variables

| Variable | What it sets | Default |
|---|---|---|
| `GX_SETTINGS` | the settings file | `~/.config/gx-forge/settings.json`; on Windows `%APPDATA%\gx-forge\settings.json` |
| `GX_PC_BIN` | the FZGX-Native game | looked for |
| `GX_MODS` | the folder for finished mods | the game's own |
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
| The eight road look mark colours | `crates/gx-editor/src/designer.rs` (`design_colour`) |
| The starter layout of a new track | `examples/layouts/demo-effects.json` |

After changing commands or keys, regenerate [Commands and keys](commands.md)
(see the wiki's [front page](README.md#keeping-this-wiki-true)).

Not customizable yet: free docking of modules, the lap strip as a movable
module, right-click menu contents, theme colours.
