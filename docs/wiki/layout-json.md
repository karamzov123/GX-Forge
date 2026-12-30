# The layout file (`layout.json`)

A track is one JSON object. The editor writes it; you can also write it by
hand and build it with [`gx project generate-layout`](cli.md). Examples are
in `examples/layouts/`. Fields left out take their default; the editor
leaves empty lists out when it saves.

Distances `from`, `to` and `at` are **along the lap from the start line**
unless said otherwise. `lateral` is across the road: −1 the left edge, 0
the centre, +1 the right edge. Any item with `"hidden": true` is kept in
the file but left out of builds.

## The road

| Field | Type | Default | Meaning |
|---|---|---|---|
| `points` | list of `{x, y, z, bank, width, pitch, turn}` | — | The lap road's control points. Point `start` is the start line and must be at x = z = 0, heading toward −z. `bank` in degrees (±7200). `width`, if given, is the road's there; between two points it changes evenly. `pitch`, if given, on a `fine` road: how far up (degrees) the road's cross-section looks there, whatever the slope; `0` stands upright on a hill, as many of the courses' do. `turn`, if given, on a `fine` road: how far (degrees) to the right of its way the road faces there, as in the square corners of some courses; machines are steered by it. Machines fall the way the cross-section says is down |
| `width` | number | 96 | Road width |
| `spline` | `"cubic"` \| `"catmull-rom"` | `cubic` | How the curve runs through the points. With `fine` it is always `cubic` |
| `fine` | bool | false | The road follows its points closely, as a changed in-game course needs: `bank` is how it lies at that point only, and between two points it turns the short way round. Set by the change to normal points |
| `node_spacing` | number | 50 | Distance between the game's checkpoint nodes |
| `key_spacing` | number | 32 | Distance between curve keyframes written to the course |
| `max_nodes` | number | none | Cap on checkpoint nodes (the build widens the spacing to fit a slot's cap) |
| `open` | bool | false | The lap road has two ends |
| `start` | index | 0 | Which point is the start line (open laps) |
| `roads` | list of Road | [] | Roads that are not the lap road |
| `gaps` | list of `{from, to}` | [] | Stretches with no road |
| `jump_at_ends` | bool | false | A jump plate before every gap |
| `ai_line` | object | made for you | The computer's racing line: `config` and `points` are what the Sim's Edit AI sets; `laid` is an imported course's own line, followed wherever the road is still where it was |
| `goal` | object | none | Where the race ends, if not at the start line: `{"line": {"at": 6000}}` (there, one way) or `{"passes": {"at": [6300, 12900]}}` (each counts a lap, where the road comes past the start line). [Goals](roads.md#start-line-and-goals) |

Coordinates lie within ±50,000. There is no limit to the number of points or
roads, nor of anything else listed on this page.

**A track made from an in-game course** has `course`:

| Field | Type | Default | Meaning |
|---|---|---|---|
| `stage` | number | — | The course's number. The game's own data stays on the disc: only this and your changes are written |
| `road` | `{anchors, widths}` | none (normal points in the course's surroundings) | Set while the road is the course's own. One entry for each of `points`: its lap distance on the course's road, and the road's width there. `points` then bend that road; `width`, `spline` and `node_spacing` are not used |
| `converted` | object | none | Written by the change to normal points: the road as it was made then. Wherever `points` and the items on them are still the same, the build uses the course's own road. Leave it as it is; without it all of the road is new. (`beside`: where on the course's lap its free roads lie.) |
| `objects` | list | [] | Changed objects of the course: `index` and `name` (both must match), and any of `hidden`, `position`, `rotation` (degrees), `scale` |

**Road** (in `roads`): `points`, `closed` (false), `width` (the layout's),
`hidden`, `goal` (true: the race ends at this road's end), `ground` (true:
[solid ground](roads.md#solid-ground), not raced), `motion` (solid ground only:
`{travel: [x, y, z], period_frames, wait_frames (0), rot_deg_per_sec ([0, 0, 0]),
no_repeat (false)}`, see [road that moves](roads.md#road-that-moves)), and `items` — what lies on it by distance from its first point:
`{effects, sections, rails, profiles, looks}`, the same forms as below.

## Shape items

**`sections`** — tubes. Up to 4.

```json
{ "from": 1500, "to": 2600, "shape": { "kind": "pipe", "radius": 58 }, "transition": 150 }
```

`kind` is `pipe`, `cylinder`, `tunnel` or `half_pipe` (with `"outside": true` a
half cylinder). Optional `sizes`, in order:
`[{ "at": 0, "radius": 40 }, { "at": 0.5, "radius": 90 }, …]`, `at` from 0 (the
section's start) to 1; two at one place make a step; `"straight": true` does not
ease to the next. In a half pipe also `depth` (1 round, 0 flat) and `closed`
(0.5 half, 1 a whole pipe).

`shape.kind`: `pipe` (driven inside), `cylinder` (outside), `tunnel`
(`radius`, and `flat`: the floor's half-width). `transition` is the length
of each entry and exit ramp (default 150; tunnels have none).

**`rails`** — `{ "from", "to", "rails": "none" | "left" | "right" | "both" }`.

**`profiles`** — `{ "from", "to", "kind", "height", "blend" }`. `kind`:
`bank_right` (default), `bank_left`, `bowl`, `hump`, `valley`. `height` up
to 250; `blend` (default 100) eases each end.

## Pads and surfaces: `effects`

```json
"effects": {
  "dash":     [ { "at": 500, "lateral": 0, "length": 20, "width": 20 } ],
  "recover":  [ { "from": 650, "to": 850, "side": "both" } ],
  "surfaces": [ { "layer": 4, "from": 900, "to": 970, "lateral": 0, "width": 40 } ]
}
```

- `dash`: `at`, `lateral` (0), `length` and `width` (20 each).
- `recover`: `from`, `to`, and either `side` (`both`, `left`, `right`:
  lanes inward from the edges) or `lateral` (one lane centred there);
  `width` (default 40% of the half width).
- `surfaces`: `layer` is the game's surface number — **4 jump, 5 ice,
  6 dirt, 7 damage** — with `from`, `to`, `lateral`, `width`.

## Branches

```json
"branches": [ {
  "from": 800, "to": 2100,
  "points": [ { "x": 200, "y": 620, "z": -900, "bank": 0 } ],
  "width": 60,
  "effects": { "dash": [ { "at": 500 } ] },
  "rails": [], "profiles": [], "sections": [], "gaps": [], "paint": []
} ]
```

`from` / `to` are the fork and merge on the lap; `points` are route B's
control points between them, each with a `width` of its own if
it has one. Everything inside the branch is by **distance
along route B from the fork**. `style`: `coincident` (default: both routes
start as the whole road and part) or `halves` (each starts as half the
road; only where no other branch lies beside it). Branches may overlap: the
first two beside the lap's road are followed by the game, more there are
solid ground. `"ground": true` lays a branch as [solid
ground](roads.md#solid-ground) by choice.

## Scenery

**`scenery`** — your own models:
`{ "model": "tree.glb", "position": [x, y, z], "yaw": 0, "scale": 1 }`
(path relative to the layout file).

**`retail_scenery`** — models from any stage:
`{ "stage": 25, "model": "SAN_BIG_GATE", "position": [x, y, z], "yaw": 0, "scale": 1 }`
(`position` is the model's bottom centre).

## The sky: `atmosphere`

```json
"atmosphere": {
  "venue": "sand_ocean",
  "sky": [
    { "kind": "dome",   "course": 14, "model": "OCE_OCESKY" },
    { "kind": "ground", "course": 26, "model": "SAN_GROUND_C26Z", "offset": [0, -40, 0], "yaw": 30, "scale": 1.5 }
  ],
  "fog_enabled": true, "fog_color": [120, 60, 20], "fog_start": 400, "fog_end": 9000, "fog_type": 2
}
```

`venue` is a sky as it is; `sky` is there only once its layers were changed.
A layer is a model of a retail `course` with every object that draws it.
`kind` is `dome`, `clouds`, `sun`, `ground` or `skyline`; `offset`, `yaw`
(degrees), `scale` and `hidden` may be left out, and so may `adjust`, a colour
adjustment as painted areas have it. A layer of your own has `made` in place
of `course` and `model`:

```json
{ "kind": "dome",    "made": { "gradient": { "top": [18, 28, 84], "horizon": [255, 150, 92], "below": [44, 30, 56] } } },
{ "kind": "dome",    "made": { "picture": "assets/sky.png" } },
{ "kind": "sun",     "made": { "model": "assets/moon.glb" }, "scale": 2000, "offset": [0, 5000, -14000] }
```

A model stands with its origin at the middle of the road, at the road's lowest
height, before `offset`; as `skyline` it is on the ground, as `sun` in the sky.
(Older layouts name a picture as `custom_skybox`: that is a sky of the picture
alone.) Fog fields that are left out
are the venue's.

## How it is drawn

A **texture reference** is either a PNG path (a string) or a retail
texture: `{ "stage": 1, "texture": 10 }` (texture #10 of `st01.tpl`).

| Field | Meaning |
|---|---|
| `road_texture`, `barrier_texture` | texture reference for the plain road / barriers |
| `road_texture_tile` | `[across, along]` world units per repeat |
| `barrier_texture_tile` | world units per repeat |
| `paint` | painted areas: `{from, to, left, right, texture, tile, adjust}`; `left`/`right` across the road (−1…+1); `tile` is `[across, along]` units per repeat; `adjust` recolours the texture on this area only (same form as a design mesh's, below). Up to 32 |
| `looks` | retail road looks: `{stage, source_from, source_to, at, reversed}` — the stretch `source_from..source_to` of course `stage`'s lap, laid starting at `at`. `laid` is its length on this lap (default: as long as the stretch); `marks`, a rising list of `[share of the stretch, share of the length laid]`, says where places in between lie. Up to 8 |
| `designs` | named designs (below). Up to 16 |
| `design_uses` | `{design, from, to, adjust}`: design `design` (by name) drawn on the lap road there; `adjust` recolours every texture of the design on this stretch only, after each mesh's own. Up to 32 |

**Design**: `{ "name", "parts": [...] }`. Each **part** (a mesh):

| Field | Meaning |
|---|---|
| `name` | what it is called in the editor |
| `material` | `{stage, model, submesh}`: the retail material it borrows |
| `points` | the cross-section line, point to point: `across` (road widths: 0 centre, ±0.5 edges), `above` (units), `normal`, `tail` (the rest of the vertex: texture coordinates) |
| `along` | how each `tail` value changes per unit along the road (the texture's repeat along it) |
| `textures` | per material layer, a texture reference or `null` (the material's own) |
| `adjust` | per material layer, a recolouring of its texture or `null`: `{hue, saturation, brightness, contrast, tint, invert}` — hue in degrees (−180…180), saturation and contrast 0…2 (1 = as it is), brightness −1…1, tint `[r, g, b]` multiplied in, invert true/false; values left out are the unchanged ones. Applied in the order invert, hue, saturation, contrast, brightness, tint |
| `barrier` | true: a mesh of the road's barrier — drawn only where its side of the road has its rail; where the design is used the generated energy barrier is not drawn |
| `hidden` | not drawn |

Designs are meant to be made in the editor (captured from a retail road,
then edited), not written by hand.

## Checks

The editor and `generate-layout` validate a layout and report errors
(block a build), cautions and notes in plain sentences. The same checks
are `Layout::validate` in `crates/gx-track/src/layout.rs`.
