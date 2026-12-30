# Course packs (`.fzcourse`)

A course pack is a track as **a recipe over the player's own F-Zero GX (USA)
disc**. It is made for apps that run the game from a prepared copy of the
player's disc and race online, but any tool can read it.

It holds **no game data**. Each file the track changes is written as parts:
a run copied from a file of the player's disc, or bytes of the track's own
(its generated road, collision, minimap, your textures). A player's app
rebuilds the files from their own disc and checks each against its SHA-1.
The pack's **fingerprint** names exactly what the game runs, so every game
of an online race can check it holds the same course.

The files a pack rebuilds are
byte for byte the files an ordinary Build & Test patches into the ISO
(checked by `a_course_pack_rebuilds_the_built_files_from_the_disc_…`), and
those race in Dolphin.

## Making one

- **Editor:** File → **Export…** → *Course pack to share*. Give the course a name (at
  most 31 characters the game's font writes: letters, digits, space and
  `- ' . &`), an author and a line about it. The pack replaces the course
  slot Build & Test uses. The track is built on a worker (a few seconds)
  and the file is written where you choose.
- **Command line:**

  ```bash
  gx course-pack export TRACK_FOLDER --iso game.iso --slot 9 \
      --name "Neon Spiral" --author "Your name" --out neon-spiral.fzcourse
  gx course-pack info neon-spiral.fzcourse
  ```

## Using one

```bash
# Rebuild the files into a folder (stage/... under it)
gx course-pack apply neon-spiral.fzcourse --iso game.iso --out files/
# The same without gx-forge (Python 3.9+, standard library only)
tools/apply-course-pack.py neon-spiral.fzcourse --iso game.iso --out files/
tools/apply-course-pack.py neon-spiral.fzcourse --iso game.iso --check
```

Copy the written files over the same paths of an extracted disc (or the
game copy an app prepared) and the course is in that slot. Both readers
refuse a disc whose files are not the ones the pack was made from, and a
file that does not rebuild to its SHA-1. The Python reader compresses with
the same algorithm as gx-forge, so its files are byte for byte the same.

## The file

UTF-8 JSON, one object, at most 256 MiB:

| Key | Content |
|---|---|
| `format`, `version`, `game` | `"fzcourse"`, `1`, `"GFZE01"`. A reader refuses any other |
| `name`, `author`, `about` | what the course is called (≤ 31 characters the game's font writes), who made it (≤ 40), a line about it. Not in the fingerprint |
| `course` | the game's course number (1…50) whose files the pack replaces |
| `fingerprint` | SHA-1 (hex) of the text `fzcourse 1\ncourse N\n` followed by `PATH SHA1\n` for every file in order |
| `made_with` | `gx-forge VERSION` |
| `base` | the disc files the parts copy from: `{path, sha1}`, sha1 of the file **as it is on the disc** |
| `files` | the files the course replaces (below) |
| `track` | `{lap, width, outline, height}`: lap length and road width in world units, the lap road's centre seen from above every ~50 units as `[x, z]`, and its lowest and highest point — for a course list or a map, without the game |
| `layout` | the gx-forge `layout.json` it was built from (to open it again; textures and models it names are not in the pack) |

A **file**: `path` (on the disc, under `files/`), `size` and `sha1` of the
rebuilt bytes, `lz` (true: the path ends in `.lz` and the rebuilt bytes are
compressed with AV LZ before the game reads them), `lz_sha1` (the
compressed file gx-forge writes; any valid AV LZ stream of the same bytes
races the same), and `parts`, in order:

- `{"copy": K, "at": OFFSET, "len": N}` — `N` bytes from `OFFSET` of base
  file `K`, **decompressed** when its path ends in `.lz`;
- `{"data": BASE64}` — the track's own bytes.

The rebuilt file is the parts one after another; its length must be `size`
and its SHA-1 `sha1`. A path must be a file of the disc's `stage/`, `enemy_line/` or `bg/` folder
(letters, digits, `_ . -` between the slashes); anything else, and a file
over 64 MiB, is refused. A `layout` that names files outside its own folder
is not opened.

Today a pack replaces these files of its slot: `stage/COLI_COURSENN.lz`
(the track, collision, checkpoints), `stage/stNN.gma.lz` and
`stage/stNN.tpl.lz` (models and textures), `stage/selstNN.gma.lz` and
`stage/selstNN.tpl.lz` (the course-select preview and minimap), and `enemy_line/lineNN.bin` (the
computer's racing line).

## For an online app

What an app that runs the game from the player's own disc needs:

1. **Preparing:** after its own disc copy is checked, lay a pack's files
   over that copy (as `gx course-pack apply` does) in a separate copy, so the
   untouched one stays for ordinary races.
2. **Matching:** carry the pack's `fingerprint` in a match's set-up, as a
   stat pack's is, and start a race only between games holding it.
3. **Naming:** the pack's `name` fits the game's course-name table (31
   characters and the game's font), like any other course's.
4. **Replays:** a replay of a pack race names the fingerprint, so it is
   played only with the same files.
