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
| `points` | list of `{x, y, z, bank}` | — | The lap road's control points. Point `start` is the start line and must be at x = z = 0, heading toward −z. `bank` in degrees (±720) |
| `width` | number | 96 | Road width |
| `spline` | `"cubic"` \| `"catmull-rom"` | `cubic` | How the curve runs through the points |
| `node_spacing` | number | 50 | Distance between the game's checkpoint nodes |
| `key_spacing` | number | 32 | Distance between curve keyframes written to the course |
| `max_nodes` | number | none | Cap on checkpoint nodes (the build widens the spacing to fit a slot's cap) |
| `open` | bool | false | The lap road has two ends |
| `start` | index | 0 | Which point is the start line (open laps) |
| `roads` | list of Road | [] | Roads that are not the lap road |
| `gaps` | list of `{from, to}` | [] | Stretches with no road |
| `jump_at_ends` | bool | false | A jump plate before every gap |

Limits: 512 points, 32 roads, coordinates within ±50,000.

**Road** (in `roads`): `points`, `closed` (false), `width` (the layout's),
`hidden`, and `items` — what lies on it by distance from its first point:
`{effects, sections, rails, profiles, looks}`, the same forms as below.

## Shape items

**`sections`** — tubes. Up to 4.

```json
{ "from": 1500, "to": 2600, "shape": { "kind": "pipe", "radius": 58 }, "transition": 150 }
```

`shape.kind`: `pipe` (driven inside), `cylinder` (outside), `tunnel`
(`radius`, and `flat`: the floor's half-width). `transition` is the length
of each entry and exit ramp (default 150; tunnels have none).

**`rails`** — `{ "from", "to", "rails": "none" | "left" | "right" | "both" }`.
Up to 16.

**`profiles`** — `{ "from", "to", "kind", "height", "blend" }`. `kind`:
`bank_right` (default), `bank_left`, `bowl`, `hump`, `valley`. `height` up
to 60; `blend` (default 100) eases each end. Up to 8.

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
control points between them. Everything inside the branch is by **distance
along route B from the fork**. `style`: `coincident` (default: both routes
start as the whole road and part) or `halves` (each starts as half the
road).

## Scenery

**`scenery`** — your own models, up to 32:
`{ "model": "tree.glb", "position": [x, y, z], "yaw": 0, "scale": 1 }`
(path relative to the layout file).

**`retail_scenery`** — models from any stage, up to 32:
`{ "stage": 25, "model": "SAN_BIG_GATE", "position": [x, y, z], "yaw": 0, "scale": 1 }`
(`position` is the model's bottom centre).

## How it is drawn

A **texture reference** is either a PNG path (a string) or a retail
texture: `{ "stage": 1, "texture": 10 }` (texture #10 of `st01.tpl`).

| Field | Meaning |
|---|---|
| `road_texture`, `barrier_texture` | texture reference for the plain road / barriers |
| `road_texture_tile` | `[across, along]` world units per repeat |
| `barrier_texture_tile` | world units per repeat |
| `paint` | painted areas: `{from, to, left, right, texture, tile, adjust}`; `left`/`right` across the road (−1…+1); `tile` is `[across, along]` units per repeat; `adjust` recolours the texture on this area only (same form as a design mesh's, below). Up to 32 |
| `looks` | retail road looks: `{stage, source_from, source_to, at, reversed}` — the stretch `source_from..source_to` of course `stage`'s lap, laid starting at `at`. Up to 8 |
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
