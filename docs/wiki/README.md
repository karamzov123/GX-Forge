# GX Forge wiki

GX Forge is a standalone track editor for F-Zero GX (GameCube, NTSC-U
`GFZE01`). You draw a course, dress it, and race it in the real game a few
seconds later. This wiki explains every part of the program: what it does,
how it works underneath, and how to change it to suit you.

## Using the editor

| Page | What is in it |
|---|---|
| [Getting started](getting-started.md) | Build, the retail ISO, your first track, what is in a track folder |
| [The editor window](editor.md) | Menu bar, toolbar, 3D view and its guides (grid, heights, distances, coordinates), lap strip, side modules, status bar, the `;` command bar, selection |
| [Modes](modes.md) | Track, Surface, Decorate, Test, Open, Texture: what each is for and how the mode is chosen |
| [Roads](roads.md) | Points, banks, width, tubes, rails, profiles, branches, open roads, gaps, importing a retail road |
| [Pads and surfaces](surfaces.md) | Boost pads, recover strips, jump, ice, dirt, damage; areas of road |
| [Decorating](decorating.md) | The Assets library, placing and moving objects, your own models |
| [Texturing](texturing.md) | Texture mode: designs, meshes, textures, painted areas, retail road looks |
| [Build & Test](build-and-test.md) | What a build does, the ways a test starts, controls, slots, notices, traces |
| [Reshaping a retail course](reshape.md) | Bending a real course through control points |
| [Course packs](course-packs.md) | Exporting a track as a `.fzcourse` for apps that run the game from the player's disc, and the file format |

## Making it yours

| Page | What is in it |
|---|---|
| [Customizing](customizing.md) | Keys, panel arrangement per mode, view options, the settings file, environment variables, what is remembered where |
| [Commands and keys](commands.md) | Every command with its id and its key in every mode; 3D view, lap strip and controller keys (generated from the code) |

## Reference

| Page | What is in it |
|---|---|
| [The layout file](layout-json.md) | Every field of `layout.json` |
| [The `gx` command line](cli.md) | Every `gx` subcommand, and the runtime test scripts |
| [How it works](how-it-works.md) | The crates, how a layout becomes a course the game loads, the game facts the editor relies on, limits |

## Keeping this wiki true

- **A change that a user can see or set changes the wiki in the same
  commit.** A new command, key, mode, module, layout field, CLI flag,
  environment variable, setting or limit gets its line on the matching
  page; a removed one loses it.
- `commands.md` is generated from the editor's own tables. After changing
  a command, a key, a mode or a shortcut list, run
  `GX_WRITE_DOCS=1 cargo test -p gx-editor the_wiki_lists_every_command_and_key`
  and commit the result. The ordinary test run fails while the page is out
  of date.
- Pages say what the program does **today**. Things raced in the game are
  stated plainly; things built but not raced are marked *not raced*.
- One fact lives on one page; other pages link to it.
