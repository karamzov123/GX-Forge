# Modes

A mode is a way of working: its own single-key shortcuts, its own toolbar,
and its own arrangement of side modules. **A mode never changes what you
can click or what a click picks**, and every command still runs in every
mode from the menus and the `;` bar.

| Key | Mode | Colour | For |
|---|---|---|---|
| F1 | **TRACK** | green | The road itself: points, banks, tubes, rails, profiles, branches, gaps, and roads with ends |
| F2 | **SURFACE** | amber | What lies on the road: boost pads, recover strips, jump, ice, dirt, damage |
| F3 | **DECORATE** | violet | Objects and scenery |
| F4 | **TEXTURE** | pink | What the road looks like: course looks, textures, colours |

The current mode is named in its colour at the bottom left of the window.
That is the only place it is shown, unless you turn on the mode-coloured
border round the 3D view (Preferences → View).

**F5** is Build & Test in every mode. **F6** opens the **Studio**.

## The Studio

The Studio is a panel beside the 3D view for what is not road or decoration.
What it changes is shown on your track, in the view.

| Section | In the 3D view |
|---|---|
| **Animate** | Click one of the game's models to pick it. Choose a motion (hover, spin, swing, pulse) or set keyframes on the timeline under the view; it moves where it stands. **Ctrl+click** more of them and **Share this motion** to give them all one: from then on a change to the motion of any of them changes them all, each about its own middle, until **Stop sharing**. A `.glb` model cannot move: it is built into the road's own model |
| **Sky & surroundings** | Moods, the [sky](#the-sky) and its layers, and fog that can change from key to key. The view has the same sky and fog, and with **View → Game lighting** on it is as thick as in the game |
| **Zones & rules** | Click the road: the yellow ring goes there, and what you add goes to the ring. Each zone, trigger, emitter and gate has a marker with a letter |
| **Walls & lights** | Wall heights along a stretch, spotlights and sun flares |

Click a marker to pick it, drag it to move it, **Delete** removes it. No road
or point can be moved by mistake while the Studio is open. Undo, save, Build &
Test and the view's keys work there; the keys that edit a selection wait until
you are back in a mode.

A few things in the Studio are drawn in the editor only: a built track does
not have them yet. They are hidden until **Show what is not in a built track
yet** is ticked at the foot of a section (or the track already uses one), and
each says so. A mood that brings such weather is marked `*`.

**How low a racer is out** (Zones & rules) is one choice: the road's lowest
point, a height you set, or the course's own.

### The sky

Inspect with nothing selected → Course → **Sky & surroundings…** (or the
Studio's section of that name).

- **Pick a sky** from the pictures. It is the course's real sky with its
  ground and skyline, drawn round your track in the 3D view and built into
  the race, whichever slot the track goes in. A track wider than a sky makes
  the sky larger, and the ground goes under the road all the way round; a tower or a rock
  that would stand on the road is taken out of its way.
- **Layers** are what it is made of: sky, clouds, sun, ground, skyline. Hide
  one, raise it, turn it, size it or take it away. **+ Layer** takes one from
  another course: Big Blue's clouds over Sand Ocean's dunes, say. A layer
  that moves by itself (Phantom Road's sky) cannot be turned. **Back to the
  sky as it was** forgets your changes.
- **Your own**, built into the race like the rest and mixed with the game's
  as you like:
  - **Colours**: straight up, at the horizon and straight down.
  - **Picture…**: a `.png` all the way round, with its middle straight ahead
    and at the horizon. A 360° panorama is twice as wide as high; a wider one
    is a band along the horizon whose top and bottom edges run on. It is made
    at most 1024 pixels a side, and smaller when the track would be too large
    for a disc. Its see-through parts are filled in.
  - **Model…**: a `.glb`: a skyline, a moon, an island. A small one goes up
    into the sky ahead, a large one stands round the track as it was drawn;
    move it with x, up and z. **On the ground** fades into the fog and leaves
    room for the road; **In the sky** does neither.

  Colours and a picture take the place of the sky's own dome. Your files are
  copied into the track's `assets` folder.
- **Recolour** beside a layer changes its colours: hue, saturation,
  brightness, contrast, tint, invert. Try a purple Green Plant.
- **See it from the road** looks along the road as a racer does; **Back** returns
  the view to where it was.
- **Save sky…** keeps the sky for other tracks, among the moods at the top, with
  your own files in it. To share it, give someone
  [its file](customizing.md#presets). The game's models are only named in it.

Lightning's storm clouds are drawn by the game's own code, only in the slots
of Lightning's courses; the panel names them. Elsewhere that sky is its
ground, under black. The skies are read from your game disc: without one the
view has a plain gradient. Distant mist made of several textures is shown in
the view by its average.

**Not in a built track yet.** The editor keeps and shows these, but the build
does not write them into the game: spotlights, sun flares, rain and particles,
the track and racer light, and
"solid" and "landmine" on an object. They are marked in the Studio, and the
track's notices name the ones your track uses.

## Changing an in-game course

A track made from an in-game course is that course: left alone and built
into its own slot, it is the disc's own files, byte for byte.

White points lie along its road. Click one to move it, or to set its height,
bank and width in Inspect; **Add node after this point** gives a finer hold.
Only the road near a changed point changes; the rest, with its pads, rails,
tubes and scenery, stays as it was. The start line does not move,
but [the goal can](roads.md#start-line-and-goals): **Goals** in the toolbar.

Everything round the road can be changed too. Click a building, a rock or a
sign to choose it, then move, turn or size it as a model you placed; **Delete**
hides it, **Duplicate** and dropping another model on it work as usual, and
**Put back** makes it the course's again. **Surroundings** in the Outliner
lists all of it by model, with what you changed on top. Grounds and other
very large pieces are chosen there only, so that they do not catch your
clicks. What moves by itself keeps its motion where you put it; a copy stands
still until you animate it in the Studio. The start gate and other pieces the
game shares between courses are not listed.

In another slot than its own the course brings its scenery along, but the
slot decides the light.

**Normal points.** Laying or cutting road, adding pads, branches and tubes,
and changing the road's textures need a road of normal points. The first such
tool you use asks for it; **Use normal points** does it and then goes on with
your tool. **Track → Change to normal points…** does it at any time.

**The original road stays until you change it.** With normal points and
nothing changed, the build is the game's own course to the last byte. Move a
corner, add a pad or lay a loop, and only the stretch round it becomes new
road; it meets the original at both ends without a step. Everywhere else the
road, its models, pads, barriers and the computer's racing line are the
game's. What is on the road stays at its place when a corner before it is
moved. **Original road** in the track's settings says how much of the lap is
left. Undo a change, or put things back as they were, and the original is
there again.

- New road begins and ends where the game's road has a joint, so it reaches a
  little further than what you touched: a few hundred units, on some courses
  more. A long jump, or roads side by side, are replaced whole or not at all.
- New road follows the original's line, bank and width within about two
  units. Where the course drops a step it slopes down; after a long fall it
  begins where machines come down. It has the look of the course's road, but
  normal barriers. A road of the course that never joins the first is solid
  ground there, without barriers.
- Course 24 is three roads side by side all the way round: there the first
  change makes the whole lap new road.
- On course 29 the roads of the two long splits wind round each other. New
  road there runs into itself, and the computer's racers crash. Leave those
  stretches as they are; the window names the first.
- The computer's racers keep the course's own racing line on a changed
  stretch of plain road whose points moved less than 100 units, and get a new one on others.
- Changing the road's or the barriers' texture for the whole track, or
  opening the lap, also makes all of it new road.

With much new road, courses 10, 28, 34 and 35 can become larger than any of
the game's own. They race on a PC, but may not fit in a GameCube's memory.

## The mode you choose stays

Choose a mode with its F key or in the toolbar, and clicking the road keeps you
in it. In SURFACE every click on the road, a point, a tube or a branch leaves the
pads and surfaces at hand, and they go where you clicked. In DECORATE a click on
the road shows its look.

Another mode comes up only for what yours has no tools for, and your own is back
with the next click on the road:

| You select… | Mode for as long as it is selected |
|---|---|
| an object | DECORATE |
| a pad, strip or surface patch | SURFACE |
| a marked stretch of road, from TRACK | SURFACE |
| a point, a whole road, a tube, rail stretch, profile or branch, from DECORATE | TRACK |

Switching by hand keeps the selection and shows that mode's tools for it.

**TEXTURE is the exception:** nothing you select puts you in or out of it.
Only F4, or "Texture mode" in any right-click menu, enters it; only an F
key leaves it.

## What changes with the mode

- **Keys.** Each mode has its own single keys (B is "boost pad" in SURFACE,
  "draw branch" in TRACK, "stamp" in DECORATE). The full table is on
  [Commands and keys](commands.md); the `;` bar shows every command's key
  for the mode you are in, and other modes' keys dimmed in that mode's
  colour.
- **Toolbar.** The mode's tools in captioned groups; what does not fit goes
  under "More…".
- **Side modules.** Each mode remembers which modules are on the left, on
  the right, or hidden. See [Customizing → Panels](customizing.md#panels).
- **Marks in the 3D view.** Painted areas and road looks are
  marked only in TEXTURE mode, and the road is drawn with its textures
  there.

All of it can be changed: see [Customizing](customizing.md).
