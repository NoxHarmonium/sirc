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
```

The pictures of one tileset share tiles and palettes, so one background layer can show any of them. A tile that
is a mirror of another is stored once.

Names start with a letter and hold letters, digits and `_`. Tileset names must differ from each other, and so
must image names; a tileset may share a name with an image.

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
