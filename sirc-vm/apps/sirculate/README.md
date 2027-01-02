# SIRCULATE

**SIRC** **U**nified **L**ibrary for **A**sset **T**ransformation and **E**ncoding: turns a game's pictures into data
for SIRCADA. Sound is SIRCUMF's job (`apps/erence`).

```bash
cargo run -p sirculate -- build assets.toml    # writes assets.sasm and assets.sinc beside it
```

It prints what each tileset used of the machine. The options:

| Option | Meaning |
| --- | --- |
| `-o`, `--out-dir DIR` | Write into `DIR`, which is created if need be, instead of beside the manifest |
| `--force` | Replace a `.sasm` or `.sinc` that SIRCULATE did not write |
| `-q`, `--quiet` | Print nothing unless something is wrong |

## The manifest

```toml
[[tileset]]
name = "level"
images = ["sky.png", "ground.png"]

[[sprites]]
name = "actors"
size = 16                                 # 8 or 16 pixels square
images = ["player.png", "slime.png"]

[[isometric]]
name = "land"
images = ["ground.png", "track.png"]      # sheets of diamonds, for Modes 2 and 3
objects = [{ image = "station.png", base = [48, 40] }]
```

The pictures of one tileset share tiles and palettes, so one background layer can show any of them. A tile that
is a mirror of another is stored once.

Names start with a letter and hold letters, digits and `_`. Tileset names must differ from each other, and so
must image names; a tileset may share a name with an image.

## Sprites

Each picture is a strip or grid of frames, read left to right and then top to bottom, and its size must divide by the
sprite size. Blank frames at the end are dropped. Frame `n` of a picture is tile `<IMAGE>_TILE + n`, so frames are
never merged or reordered. A picture uses one palette for all its frames, so it may have 15 colours. A block holds 256
tiles and 8 palettes.

| Output | What it is | Copy to |
| --- | --- | --- |
| `<name>_sprite_tiles` | 16 words a tile of 8 by 8, 64 of 16 by 16 | the address in `STILES` |
| `<name>_sprite_palettes` | 16 words a palette | palette memory, offset `0x6080` |

The constants are `<NAME>_SPRITE_TILES_WORDS`, `<NAME>_SPRITE_PALETTES_WORDS`, and `<IMAGE>_TILE`, `_FRAMES` and
`_PALETTE` for the sprite table entry. If the game sets `SHD`, colour 15 of palette 7 is a shadow.

### Showing a sprite

After copying the tiles and palettes, three more things are needed (SIRCADA manual, chapter Sprites):

1. Put the address of the tiles in `STILES` (offset `0x0018`), and for 16 by 16 sprites set the layer's bit in
   `TILESIZE` (offset `0x0001`: bit 11 for S1, 10 for S2, 9 for S3).
2. Hide every entry of the sprite table that you do not use, by writing `0x0600` to its first word. The table is
   undefined at reset, and a zeroed entry shows tile 0 in the top left corner.
3. Write an entry for each sprite: entry `n` is the words at `0x7000 + 2n` and `0x7001 + 2n`. Enable the sprite
   layer in `CONFIG`.

```
; With ah holding the video device's segment: frame 0 of "player" in entry 0, on layer S1.
; Word 0 is V H PPP LL XXXXXXXXX, so the palette number goes in bits 13-11.
MOVI    al, #0x7000
MOVI    r1, $PLAYER_PALETTE
SHFT    r1, LSL #11
ORRI    r1, #100                    ; no flips, layer S1, X = 100
STOR    (a), r1
MOVI    al, #0x7001
MOVI    r1, #0x5000                 ; Y = 80 in the top byte
ORRI    r1, $PLAYER_TILE            ; frame n is $PLAYER_TILE + n
STOR    (a), r1
```

Every block numbers its tiles and palettes from zero, and the hardware has one `STILES` register and one set of
sprite palettes. Put everything that is on screen at the same time in one `[[sprites]]` block.

## Isometric tiles

Each picture is a grid of cells 32 pixels wide and 16 high, one diamond in each, read left to right and then top to
bottom. The diamond is the footprint of a Mode 2 tile (SIRCADA manual, chapter Mode 2), which is **not** the usual
editor diamond. With columns counted from 0, every row is centred on column 15:

| Row | 0 | 1 | 2 | 3 | 4 | 5 | 6 | 7 | 8 | 9 | 10 | 11 | 12 | 13 | 14 | 15 |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Width | 1 | 5 | 9 | 13 | 17 | 21 | 25 | 29 | 31 | 27 | 23 | 19 | 15 | 11 | 7 | 3 |

Anything drawn outside it is discarded, so the gaps of a template can be filled with a guide colour. The guide must
still be fully opaque or fully transparent, like every pixel. Start from [templates/diamonds.png](templates/diamonds.png):
four diamonds to draw in, with magenta gaps. Transparent pixels show the layer behind, so track can lie on ground. Tile 0 is
empty; diamonds are numbered from 1 in order and never merged. Blank cells at the end of a picture are dropped.
Mirrored pieces must be drawn, since these layers cannot flip tiles. Each diamond may use 15 colours, and a block 8
palettes and 1023 tiles (the empty one included), of 64 words each. Video memory holds 32,768 words, for maps too, so
it fills first: a bigger block builds with a warning, for a game that copies in part of it at a time.

| Output | What it is | Copy to |
| --- | --- | --- |
| `<name>_iso_tiles` | 64 words a tile | the layer's tile data base |
| `<name>_iso_palettes` | 16 words a palette | palette memory, offset `0x6000` |
| `<image>_entries` | one tilemap entry a diamond, with its palette | the map, wherever that diamond goes |

To place diamond `n` of `track`, write word `n` of `track_entries` to a cell of the tilemap. OR in bit 15 to darken
it or bit 14 to lighten it. The constants are `<NAME>_ISO_TILES_WORDS`, `<NAME>_ISO_PALETTES_WORDS`, and `<IMAGE>_TILE`
and `<IMAGE>_COUNT`.

### Sharing a palette

Each block has palettes of its own, and its entries only show correctly with them. To show tiles of two blocks on one
layer, say frames on the cartridge that are copied over a level's tiles, give both the same `palette` name:

```toml
[[isometric]]
name = "land"
palette = "terrain"
images = ["track.png"]

[[isometric]]
name = "water_frames"
palette = "terrain"
images = ["water.png"]
```

Sharing makes the palettes the same, not every tile's choice of one. A tile's palette is selected by its map entry, so
copying only tile data over another tile (an animation) needs both to select the same palette. That is certain while
the group's palette data is one palette, 16 words; otherwise compare bits 10 to 12 of the two entries.

They are packed together, within one budget of 8 palettes, and `land_iso_palettes` and
`water_frames_iso_palettes` then hold the same data, so either can be loaded.

### Objects

An object is a picture of anything bigger than a diamond, such as a station, drawn as it should look on screen. It can
be any shape, up to 512 by 512, with alpha 0 around it. `base` is the pixel `[x, y]`, inside the picture, where the top point
of the diamond it stands on is (for an object on several cells, the top point of its rearmost one). SIRCULATE cuts the
picture along the diamonds from there, drops the empty ones and shares tiles that are the same, including with the
sheets.

`<image>_stamp` holds three words a cell: `du`, `dv` and the tilemap entry; `<IMAGE>_CELLS` is the number of cells. To
put the object at cell `(u, v)`, write each entry to cell `(u + du, v + dv)`: column `u`, row `v`, wrapped to the map.
The offsets can be negative. An object so long that it wraps onto itself on some map size is
reported by the build. A cell holds one tile, so an entry replaces what was there: put objects on background 1
over ground on background 2, and note that two tall objects whose pictures share a cell cannot both be stamped.

Not supported yet: 2-bit tiles.

## Pictures

- PNG, up to 512 by 512. The map is 32 or 64 entries each way, and what the picture does not cover is transparent.
- A transparent pixel (alpha 0) shows what is behind. Partial transparency is refused.
- Colours are rounded to the 5 bits a channel that SIRCADA has.
- Each 8 by 8 tile may use 15 colours, and a tileset 8 palettes of 15 and 1024 tiles. Colours are not reduced for
  you.

## Output

| Label | Data | Copy to |
| --- | --- | --- |
| `<tileset>_tiles` | 16 words a tile; tile 0 is empty | the layer's tile data base |
| `<tileset>_palettes` | 16 words a palette | palette memory, offset `0x6000` |
| `<image>_map` | one word an entry, screen by screen | the layer's tilemap base |

Set the layer's palette configuration register to 16 colours (`SIZE` 2, `OFFSET` 0). The constants file gives
`<NAME>_TILES_WORDS`, `<NAME>_PALETTES_WORDS`, `<IMAGE>_MAP_WORDS`, `_MAP_WIDTH` and `_MAP_HEIGHT`, in upper case.
