# The `gx` command line

`gx` works on files, project folders and ISOs without the editor. The
editor uses the same library code for its builds. `gx <command> --help`
lists every flag.

Two kinds of folder appear below:

- a **project folder** — one retail course imported from the ISO
  (`project.json`, `coli.bin`, the stage's models and textures). This is
  what `gx project …` works on, and what a track folder's `template/` is.
- a **track folder** — the editor's (`layout.json` + `template/` + builds);
  see [Getting started](getting-started.md#what-is-in-a-track-folder).

Building a layout by hand:

```bash
gx project import-iso game.iso course --slot 1
gx project generate-layout course mytrack.json --slot 9 --fit-minimap \
    --road-model C01_ROAD01 --barrier-model C01_GUARDRAIL01 \
    --hide-prefix C01_ROAD,C01_GUARDRAIL,C01_POWER_UP \
    --pit-model C01_ROAD02 --pit-template C01_POWER_UP \
    --surface-model C01_ROAD07 --surface-art game.iso --retail-iso game.iso
gx project patch-iso game.iso course out.iso --slot 9
```

`generate-layout` cannot be run twice on one project folder (the road
model is already replaced): import a fresh one, or let the editor do it —
it always builds from the untouched template.

Course packs for apps that run the game from the player's disc
([Course packs](course-packs.md)):

```bash
gx course-pack export TRACK_FOLDER --iso game.iso --slot 9 --name "Neon Spiral" \
    [--author NAME] [--about TEXT] [--any-size] --out neon-spiral.fzcourse
gx course-pack info neon-spiral.fzcourse
gx course-pack apply neon-spiral.fzcourse --iso game.iso --out files/
```

A course larger than any of the game's own is refused: it may not fit in a
GameCube's memory. `--any-size` writes it all the same, to race on a PC.

**Never pipe `gx` into `head`**: the broken pipe kills it before it saves.

## Commands

```
gx lz decompress stage/COLI_COURSE01.lz coli01.bin
gx line decode enemy_line/line__.bin main.rel
gx iso ls game.iso
gx iso extract game.iso stage/st01.gma.lz st01.gma.lz
gx coli info stage/COLI_COURSE01.lz
# Extract every FST file to a deterministic loose-files tree (source is read-only)
gx unpack game.iso extracted-files
# Put a disc together again from that folder, changed as you like: files may be
# longer or shorter, new ones are added, missing ones left out. What did not
# change stays where it was; what no longer fits moves to free space (the disc
# has about 24 MB of it), and the disc's file table is made anew. It writes a
# new file and never touches game.iso
gx repack game.iso extracted-files new.iso
# Extract a proven GFZE01 course from a read-only ISO into a project folder
# COLI is decompressed to coli.bin; original COLI.lz is preserved under assets/
# GMA/TPL and optional line__.bin stay opaque
gx project import-iso game.iso project --slot 1
# Patch preserved opaque assets into a source ISO without changing any file
# extent; an edited coli.bin (same decompressed length) is recompressed and
# zero-padded into its original COLI_COURSE##.lz extent; recompressed
# stage/st##.{gma,tpl}.lz assets of the same decompressed length are padded too.
# No relocation.
gx project patch-iso game.iso project patched.iso
# A new track that is a complete in-game course (by number), to change in the
# editor; built into its own slot untouched, it is the disc's own files
gx course-start --iso game.iso 9 my-track
# Give that track's road normal points, which anything can be added to; it
# stays the course's own wherever nothing is changed. Prints what new road
# goes without
gx course-points my-track
# Put an imported course into another existing slot (files must fit the
# destination extents and not decompress larger), e.g. course 36 as slot 1
gx project import-iso game.iso course36 --slot 36
gx project patch-iso game.iso course36 slot1.iso --slot 1
# Audit a patched copy: list changed FST files; fail on any system/FST change
gx iso diff game.iso patched.iso
# Project folders: import, inspect, atomically rewrite, and verify opaque bytes
gx roundtrip project copied-project
gx project import source-project project
gx project load project
gx project save project
# Print checked, read-only diagnostics for one track node
gx project node-info project 0
# Inspect or edit one proven AI surface-attribute area in place; all four
# range edits are checked finite f32 values and preserve the 20-byte record
# extent and opaque trailing bytes.
gx project surface-area project 0
gx project surface-area project 0 --set-start 7777.25
# Edit the imported retail course's track graph (Milestone 4 step 2; not raced).
# dump-track prints roots, segment paths and channels; edit-track takes a JSON
# list of ops (set_keyframe, add_keyframe, remove_keyframe, set_static,
# translate_root, scale_root, set_width, scale_width), inline or as a file, and
# recompiles checkpoints, distances, bounds and grid. The road scenery follows:
# world-space road/guardrail models, placed road objects (dash boards) and
# static-collision surfaces are mapped onto the edited road (gx_project::follow).
gx project dump-track project
gx project edit-track project --edit '[{"op":"translate_root","root":0,"delta":[40,0,-20]}]'
gx project edit-track project --edit edits.json --allow-stale-records
# Reshape the retail course through control points (M4 step 3): print the
# lens (anchors = lap distance, points x/y/z/bank, widths), edit points and
# widths (keep count, anchors and point 0), apply. Every apply starts from the
# retail course; warnings name folds (turns tighter than half the road).
gx project refit project --out lens.json
gx project apply-refit project lens.json
```

## Runtime validation

`gx test course` spawns Dolphin itself (Yama `ptrace_scope=1` only allows a
parent to read its memory), copies a known-good Dolphin user directory without
GameSettings/caches/savestates, and opens a Dolphin window. The template must
boot GFZE01 into the attract loop (e.g. the owner's
a Dolphin user folder you keep for tests: valid memory card, `[Core] Fastmem = False`).

```bash
export GX_DOLPHIN=/usr/bin/dolphin-emu
export GX_DOLPHIN_TEMPLATE=~/dolphin-test-profile
# Force course 8 from the attract loop; check stage load and racer motion
gx test course --iso game.iso --course 8
# Also check a loaded COLI header and that every edited byte is in memory
gx test course --iso patched.iso --course 1 --expect-coli project/coli.bin --baseline-coli original-coli.bin
# Import, edit, patch, diff, and run the check above in one go
GX_RETAIL_ISO=game.iso scripts/runtime/edited-coli-e2e.sh 1
# Edit the course length; this invocation also requires progress advancement
# (currently fails in the observed forced-course runs; not race acceptance)
# Move every COLI structure by a zero gap after the header (multiple of 32),
# rewriting every loader-relocated pointer; patch-iso accepts the new length
# within the retail stage budget (gx_track::budget)
gx project coli-gap course01 --gap 0x1000
# Append a copy of the track graph and repoint the header (--scrub zeroes the
# original); a COLI that outgrows its extent is moved into unused zero disc
# space by patch-iso (only its FST offset/size change)
gx project append-track course01 --scrub
# Read or set one keyframe of a track node's root-segment curve (the drivable
# road follows these curves); record an owner race at 20 Hz via gcmem-server
gx project curve-keyframe course01 5 ty 3 --set 20.99
# Rewrite checkpoint records on simple root segments from their curves
gx project recompile-checkpoints course01
# Replace the track graph with a generated flat stadium loop (one root segment,
# compiled checkpoints, all-nodes grid); the road is invisible until a mesh exists
gx project generate-loop course01 --straight 800 --radius 250 --height 600 --width 96 --nodes 64
# ...and make it visible: rebuild C01_ROAD01 as the road surface and
# C01_GUARDRAIL01 as edge barriers (each from its own materials), and empty
# every other retail road/guardrail model; a resized GMA is packaged within
# the retail stage budget
gx project generate-loop course01 --straight 1600 --hill 80 --hills 2 --bank 20 --twist 360 \
    --road-model C01_ROAD01 \
    --barrier-model C01_GUARDRAIL01 --hide-prefix C01_ROAD,C01_GUARDRAIL
# Build a course from control points (JSON: {"points":[{"x","y","z","bank"?}...]})
gx project generate-layout course01 examples/layouts/demo-circuit.json \
    --road-model C01_ROAD01 --barrier-model C01_GUARDRAIL01 --hide-prefix C01_ROAD,C01_GUARDRAIL
# Generated tracks may hit main.rel code hardcoded to node indices of the
# destination course (slot 1 allows 107 nodes; see gx_project::generated_node_limit).
# --slot sizes the layout for the slot it will be patched into; patch-iso refuses
# a track with too many nodes. Slot 5 (Multiplex) has no such code:
gx project generate-layout course01 examples/layouts/demo-circuit.json --slot 5 \
    --road-model C01_ROAD01 --barrier-model C01_GUARDRAIL01 --hide-prefix C01_ROAD,C01_GUARDRAIL
gx project patch-iso game.iso course01 multiplex.iso --slot 5
# A stretch of the lap drawn as a retail course's own road (surface, trim,
# walls, lines): "looks": [{"stage": 1, "source_from": 0, "source_to": 450,
# "at": 120}] in the layout JSON, with --retail-iso to copy the models from.
# Dash plates, recover (pit) strips, and static surface patches: add effects to
# the layout JSON (see examples/layouts/demo-effects.json). With --retail-iso
# every plate gets a board (Mute City's, carried as a stage model so it draws
# in any slot); the course's four sign groups are moved onto the first plates. Recover lanes use the dedicated pit route
# (--pit-model C01_ROAD02 --pit-template C01_POWER_UP). Jump, ice, dirt and
# damage patches are drawn with retail art from stages 39, 27 and 44 read from
# --surface-art <retail ISO> (textures imported into the stage TPL) through the
# --surface-model carrier; without --surface-art they are invisible.
gx project generate-layout course01 examples/layouts/demo-effects.json --slot 5 \
    --road-model C01_ROAD01 --barrier-model C01_GUARDRAIL01 \
    --hide-prefix C01_ROAD,C01_GUARDRAIL,C01_POWER_UP \
    --pit-model C01_ROAD02 --pit-template C01_POWER_UP \
    --surface-model C01_ROAD07 --surface-art game.iso
# Pads on a branch's route B: "effects" inside that branch, with distances
# along route B from the fork (0) to the merge, e.g.
# "branches": [{"from": 800, "to": 2100, "points": [...],
#   "effects": {"dash": [{"at": 500}], "recover": [{"from": 650, "to": 850}]}}]
# Custom assets (Milestone 5 v1, test-verified, not raced): "road_texture":
# "road.png" (optionally "road_texture_tile": [across, along] in world units),
# "barrier_texture": "barrier.png" and "scenery": [{"model": "tree.glb",
# "position": [x, y, z], "yaw": 0, "scale": 1}] in the layout JSON, paths
# relative to the layout file; --road-texture/--barrier-texture override the
# layout. PNGs are fitted to a power of two (8-256), CMPR-encoded with mips and
# imported into the stage TPL; .glb scenery (triangles, normals, uv, one
# embedded PNG) is drawn through the --surface-model carrier, visual only.
# Sources are stored under custom/ in the project and never written to the ISO.
# Needs --road-model (and --barrier-model / --surface-model as named above).
gx project generate-layout course01 mytrack.json --road-texture art/road.png \
    --road-model C01_ROAD01 --barrier-model C01_GUARDRAIL01 --surface-model C01_ROAD07 \
    --hide-prefix C01_ROAD,C01_GUARDRAIL,C01_POWER_UP
# Retail models from other stages: "retail_scenery": [{"stage": 25, "model":
# "SAN_BIG_GATE", "position": [x, y, z], "yaw": 0, "scale": 1}] (pivot = the
# model's bottom centre; "hidden": true keeps an entry without building it).
# Open tracks: "open": true gives the lap road ("points") two ends, with
# "start" the index of the start-line point; "roads": [{"points": [...],
# "closed": false, "width": 96, "hidden": false}] are roads that are not part
# of the lap. An incomplete track still builds: the roads are chained into one
# lap with a gap (2-unit, rail-less, undrawn course data; "gaps": [{"from",
# "to"}]) wherever a road ends. The editor cuts, closes, joins
# and draws roads (right-click a road, drag an end, N). A branch has gaps of
# its own, "branches": [{..., "gaps": [{"from", "to"}]}], by distance along
# route B from the fork, where the two roads are apart (not raced yet).
# Retail textures: "road_texture": {"stage": 1, "texture": 10} (or the same for
# "barrier_texture") draws texture #10 of st01.tpl as is (formats I4, I8,
# RGB565, RGB5A3, CMPR; no re-encoding); a string is still a PNG path.
# --retail-iso <retail ISO> (old name --scenery-iso) copies each retail model
# and texture into the project library (once);
# the editor's Track tab copies them from its Source ISO. Visual only. (Do not
# use `gx project scenery add` on a generated project: it rebuilds the stage
# from the retail course.)
# Capsule tunnels (Serial Gaps' flat-floored tube, road type 0x00400000): a
# section {"from": 1500, "to": 2600, "shape": {"kind": "tunnel", "radius": 30,
# "flat": 40}} is entered straight from the road (examples/layouts/demo-tunnel.json).
# Road without rails (elevated road): add "rails": [{"from": 300, "to": 900,
# "rails": "none"}] (or "left"/"right" to keep one) to the layout JSON; the
# barriers are drawn only where rails remain, and machines can fall off the
# open edges (examples/layouts/demo-rails.json).
# The retail starting grid is placed from world-fixed points near the origin,
# so layouts must start at x = z = 0 heading toward -z and are never shifted.
# --fit-minimap requires the slot's own minimap camera to frame the layout and
# otherwise lists the slots whose camera does (Half Pipe, slot 9, frames the
# demo layouts)
gx project generate-layout course01 examples/layouts/demo-effects.json --slot 9 --fit-minimap \
    --road-model C01_ROAD01 --barrier-model C01_GUARDRAIL01 \
    --hide-prefix C01_ROAD,C01_GUARDRAIL,C01_POWER_UP \
    --pit-model C01_ROAD02 --pit-template C01_POWER_UP \
    --surface-model C01_ROAD07 --surface-art game.iso
# Catch the code that writes racer 0's position at race start (GDB stub on
# :2345; read-only)
scripts/runtime/gdb_spawn_watch.py --server http://127.0.0.1:8778 \
    --out retail/runtime/spawn.jsonl --gdb-log retail/runtime/spawn.gdb.log
# List or move COLI dynamic objects (same-length translation edit)
gx project objects course01 --model DASH --move-to 0,-5000,0
scripts/runtime/racer_trace.py --out retail/runtime/trace.jsonl --hz 20
gx project track-length course01 --set 7777.25
gx test course --iso patched.iso --course 1 --expect-coli course01/coli.bin --expect-track-length 7777.25
# Validate a JSONL capture from a physical natural-race session. This is
# separate from the forced-attract smoke path.
gx test natural-lap --telemetry retail/runtime/physical-natural-edited/natural-edited.jsonl \
  --expect-track-length 7777.25 --stage 1
# Validate that the same capture contains a COMPLETED race: the cup-advance
# flag's 0 -> 1 transition, whose producer and consumer were both observed live.
gx test race-completion --telemetry retail/runtime/race-end-probe/capture.jsonl --stage 1
# Optional: capture the complete post-smoke 24 MiB MEM1 image for local
# provenance analysis (never commit the resulting binary).
gx test course --iso patched.iso --course 1 --dump-mem1 retail/runtime/course01.mem1.bin
# All 37 slots: import each course, require its decompressed COLI in MEM1,
# and retain validated 24 MiB dumps plus JSON reports under retail/runtime/
GX_RETAIL_ISO=game.iso GX_DOLPHIN=/usr/bin/dolphin-emu \
GX_DOLPHIN_TEMPLATE=~/dolphin-test-profile \
scripts/runtime/coli-residency-sweep.sh
# All 37 slots: import, edit, recompress stage files, patch, run in Dolphin
scripts/runtime/all-courses-e2e.sh
# Same, also recompressing st01.gma.lz/st01.tpl.lz into padded extents
GX_E2E_RECOMPRESS_STAGE=1 GX_RETAIL_ISO=game.iso scripts/runtime/edited-coli-e2e.sh 1
# Resolve the MD_GAME race-end addresses for THIS boot (main.rel is OSLink'ed
# at a heap-dependent base). Read-only; it observes nothing by itself.
scripts/runtime/race_end_probe.py --server http://127.0.0.1:8786
scripts/runtime/race_end_probe.py --mem1 retail/runtime/course01.mem1.bin
# Break on those addresses in a running Dolphin (launch it as a child of
# gcmem-server.py with -C Dolphin.General.GDBPort=2345). The driver owns the
# whole session: the stub ignores GDB's interrupt packet, so it holds control
# through a per-frame VIWaitForRetrace breakpoint until main.rel links, then
# arms the named sites. Give it a positive control first.
scripts/runtime/gdb_race_end.py --server http://127.0.0.1:8786 \
  --sites race_over_clear race_end_store \
  --out retail/runtime/race-end-hits.jsonl --gdb-log retail/runtime/race-end-gdb.log
# Checkpoint-grid decisions (fn_1_20A5C return: position, cell, list, selected
# node). --box limits stops to one world-space region; without it the attract
# demo makes menus unusable. Edit a cell first with gx project checkpoint-grid.
gx project checkpoint-grid course01 3            # print cell 3's node list
gx project checkpoint-grid course01 3 --set 0,1,2   # same-length, increasing
scripts/runtime/gdb_checkpoint_grid.py --server http://127.0.0.1:8777 \
  --box=-40,60,-230,-40 \
  --out retail/runtime/gate3/control.jsonl --gdb-log retail/runtime/gate3/control-gdb.log
# Every word the COLI loader relocates (offset target), and its check against
# loaded buffers in retained retail MEM1 dumps
gx coli relocations COLI_COURSE01.lz
scripts/runtime/coli_relocation_check.py --files "$GX_RETAIL_FILES" \
  retail/runtime/all-course-dumps/*.mem1.bin
```

## The test gate

```bash
GX_RETAIL_FILES=... GX_RETAIL_ISO=... scripts/retail-gate.sh
```

Every test with retail data required (no skips), then clippy with
warnings as errors. Parallel retail tests each write a 1.4 GB ISO; the
script keeps them on disk (`GX_GATE_TMPDIR`, default `target/gate-tmp`).
It stops at the first failing test binary; use
`cargo test --workspace --no-fail-fast` to see all of them.

## Racing a build unattended

```bash
scripts/runtime/self-race.sh <iso built for slot 9> [seconds, default 12]
```

Boots straight into a Time Attack, holds accelerate through a Dolphin pipe
pad (no steering: good for the first straight) and has Dolphin dump the
frames to an `.avi`, whose path it prints.
