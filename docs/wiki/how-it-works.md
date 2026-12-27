# How it works

## The crates

| Crate | What it is | Depends on |
|---|---|---|
| `gx-formats` | Byte-level readers and writers for the game's files. Knows nothing about tracks | — |
| `gx-track` | The track model: the layout, the curve maths, and the generator that turns a layout into the game's course data | gx-formats |
| `gx-project` | Folders on disk and the build: project folder, track folder, importing from and patching into an ISO, stage visuals | gx-track, gx-formats |
| `gx-test` | Checks against a running Dolphin (memory reads, telemetry) | gx-formats |
| `gx-cli` | The `gx` program | all |
| `gx-editor` | The editor (egui + OpenGL) | gx-project, gx-track, gx-formats |

### gx-formats

| Module | File(s) it understands |
|---|---|
| `lz` | the game's LZ compression (`.lz`) |
| `disc`, `disc_layout`, `disc_writer` | the GameCube ISO: file table, extents, patching a file in place or relocating it into unused space |
| `coli`, `coli_layout`, `coli_relocation`, `collision`, `track_segment` | `COLI_COURSE##` — the course: track segments and their curves, checkpoints, the checkpoint grid, static collision and surface layers, placed objects; and every pointer the loader relocates |
| `gma`, `gcmf` | stage model archives and the models in them (vertices, display lists, materials) |
| `tpl`, `gx_tpl`, `stage_tpl`, `texture` | texture archives; decoding and encoding texture formats (I4, I8, RGB565, RGB5A3, CMPR) |
| `glb` | reading `.glb` models |
| `minimap` | the per-course minimap camera |
| `line` | the cipher on `line__.bin` (the game's `main.rel`) |
| `bin`, `error` | bounded readers/writers; errors that name where in a structure they happened |

Rule for every parser: it never panics on file data, and every allocation
sized from file data is capped by the input that remains.

### gx-track

| Module | What it does |
|---|---|
| `layout` | `Layout` — the track as authored (`layout.json`), its validation, the road path through the points |
| `roads` | open roads: cut, split, join, close, connect, insert into the lap; `Layout::drivable` chains roads into one raced lap with gaps |
| `generate` (+ `generate/branch`) | `GeneratedTrack`: the game's segment chains, curve keyframes, tubes, rails, profiles, branches, pads, surface polygons, road and barrier strips |
| `curve`, `checkpoints` | evaluating the game's segment curves and compiling checkpoints from them, matching retail |
| `refit`, `lens`, `warp`, `edit` | retail courses: fitting control points to a real course, bending it, carrying scenery along |
| `look` | retail road models held in road space |
| `minimap` | rendering and warping minimap images |
| `ai_line` | AI racing lines (`enemy_line/lineNN.bin`, `s8[4][512]`) and `surface_attribute_areas` (`LineEntry`) derived from `fzgx` `fn_1_C3A0C` |
| `budget`, `courses` | stage size limits taken from retail maxima; course and cup names per slot |

### gx-project

| Module | What it does |
|---|---|
| `lib` | `ProjectFolder`: one imported course on disk; import from ISO, patch into ISO, node caps per slot |
| `workspace` | `TrackWorkspace`: the track folder (template, layout, builds, traces, pruning) |
| `build` | the generated-track build shared by the CLI and the editor |
| `custom` | your PNGs and `.glb` models |
| `scenery`, `looks`, `designs` | retail models, retail road looks, designs |
| `follow`, `lens` | scenery following a reshaped retail course |

### gx-editor

| Module | What it is |
|---|---|
| `main` | the window, File menu, the older project view |
| `track_tab` | the Track editor: state, input, panels |
| `track_tab/viewport` | the Track editor's 3D view, step by step: hints, wheel and keys, drag start, dragging, release, clicks, drawing |
| `work_plane` | the work plane (floor or a wall) that drags, new points and the grid keep to |
| `track_tab/commands` | every command, menus, toolbar, modes, keymaps, the `;` bar |
| `track_tab/prefs`, `dock`, `settings` | Preferences, where modules sit, the settings file |
| `track_tab/timeline_ui`, `timeline`, `items` | the timeline and the items on it |
| `track_tab/roads_ui`, `branch_edit`, `area` | open roads, branches, areas of road |
| `track_tab/filter`, `designer` | the Filter module; Texture mode |
| `layout_doc` | the document: the layout with undo history, every edit as one named step |
| `view3d`, `camera`, `gizmo`, `pick`, `scene`, `gl_view`, `tex_view` | the 3D view: camera and keyboard camera (`view3d::KeyCamera`, shared with the Reshape tab), handles, picking, flat-colour and textured drawing |
| `assets_tab`, `asset_browser`, `retail_tree`, `places`, `categories`, `objects` | the libraries and placed objects |
| `dolphin`, `direct` | starting and stopping Dolphin; the straight-into-the-race game patch |
| `refit_tab` | the Reshape tab |

## From a layout to a course the game loads

A build always starts from the untouched template (a real imported
course) and replaces parts of it. In order:

1. **Drivable lap.** `Layout::drivable` chains the lap road and loose
   roads into one closed loop, putting a gap wherever a road ends.
2. **Road path.** A spline through the control points gives position,
   heading and bank at every distance.
3. **Segment chains.** The game does not store a road as a mesh. It stores
   a tree of *segments*, each with animation-style curves (translation,
   rotation, scale keyed over the node number). The generator writes one
   chain per contiguous run of nodes: a path segment (the centre line), a
   roll child (the bank), and a leaf whose flags say what the road is —
   plain road, pipe, cylinder, half-pipe ramp, tunnel, profiled road — and
   which rails it has. A branch is a fork flag with two routes under it.
4. **Checkpoints and grid.** From those curves the build compiles the
   checkpoint records the game uses for position, lap progress and the
   grid of which nodes are near each point. This matches what retail
   courses contain when compiled from their own curves.
5. **Surfaces.** Pads and patches become polygons on the course's static
   collision layers (the layer number is the effect: 1 recover, 3 boost,
   4 jump, 5 ice, 6 dirt, 7 damage).
6. **Visuals.** The game's collision and its drawing are separate. Road and
   barrier meshes are generated along the same curve and written over
   template models, with the template's materials; other retail road
   models are emptied. Pads, surface art, painted areas, looks, designs
   and your models go in as further models or submeshes, their textures
   imported into the stage's texture archive.
7. **Maps.** The course-select preview is a copy of the course in world
   space; the in-race minimap is an image rendered from the slot's fixed
   camera.
8. **Packaging.** The course, model and texture files are recompressed and
   patched into a copy of the ISO at the destination slot. A file that
   outgrows its place is moved into unused space on the disc (only its
   table entry changes). Sizes are checked against the retail maxima.

The editor's live preview runs steps 1–3 and the strip generation in a
background thread on every edit, so what you see is what will be built.

## Game facts the editor relies on

Each was proven by a race or by reading the game's code.

- The drivable road is the course's segment curves. Models are visual only.
- The starting grid is placed from fixed world points near the origin, so
  the start line must be at x = z = 0 heading −z.
- Every retail lap ends on a plain road node with both rails; generated
  laps do the same (laps do not count otherwise).
- Rail bits: `0x400` left, `0x800` right. Tube leaf flags: pipe
  `0x01000000`, cylinder `0x01000001`, tunnel `0x00400000`, profiled road
  `0x00200c00`, fork `0x04000000`. A tube leaf's scale is its diameter.
- Every route that tracks a machine applies its own surface, so two
  overlapping closed tubes trap a machine at their overlap: branches
  inside pipes and tunnels are refused; inside a cylinder they work.
- Some slots have game code tied to node numbers (node caps: slots 1, 3,
  7, 8, 10, 16, 28, 29, 35). The other slots have no cap.
- Night venues draw most road unlit; the build matches the venue so a road
  is not black.
- A model named in a course object may be looked up in the venue's own
  archive, which differs per venue. Boost boards are therefore carried in
  the stage itself.
- Once off the road a machine drops fast; a climb alone does not clear a
  gap, and a jump plate does not carry upward.
- Built ISOs load `main.rel` a little higher than retail, so the game
  patch reads section addresses from the game's module list.

## Limits

| What | Limit |
|---|---|
| Control points per road | 512 |
| Roads | 32 |
| Tube sections per lap | 4 |
| Rail stretches | 16 |
| Profiles | 8, up to 60 high |
| Bank | ±720° |
| Models placed | 32 retail + 32 your own |
| Boost boards | 240 |
| Designs / uses | 16 / 32 |
| Looks | 8 |
| Painted areas | 32 |
| PNG texture | fitted to 8–256 a side |
| Checkpoint nodes | the slot's cap, where it has one |
| Stage size | the largest any retail stage uses |

## Not built

New course slots (a track replaces one); collision for placed models;
rebuilding an ISO from loose files (`gx repack` refuses); real-hardware runs.

## Clean room

gx-forge is written from the game's bytes, public documentation and a
CC0 decompilation. No code from other F-Zero GX tools is copied or ported.
No retail data is ever committed; tests read it from paths you provide.
