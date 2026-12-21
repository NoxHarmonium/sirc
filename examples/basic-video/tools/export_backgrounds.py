#!/usr/bin/env python3
"""Exports the basic-video backgrounds from the parallax pictures in sirc-tiledit/data/images/source/mountain.

    python3 tools/export_backgrounds.py > background-data.sasm

Only the Python standard library is used. The output is what the example copies to video memory:

- one tileset for all four layers (tile 0 is empty) and one palette, with 16 entries to a layer;
- for each layer, its tilemap one column at a time (32 entries a column). The example keeps a 64 column
  tilemap that scrolls round like a ring and writes the next column of the picture into it each time the
  layer moves on by eight pixels, so a picture can be any width, not only 256 or 512 pixels.

The mountains and trees are placed so that their bottom edge is at the bottom of the screen (line 224). The
sky is at the top of the screen and its bottom row, the ground, is repeated down to the bottom.
"""
import struct
import sys
import zlib
from pathlib import Path

SOURCE = Path(__file__).resolve().parents[3] / "sirc-tiledit/data/images/source/mountain"
# (name, file, palette offset, repeats every this many pixels, where the picture goes)
# "bottom": its bottom edge is at the bottom of the screen, with nothing above it
# "top": its top edge is at the top of the screen, and its bottom row is repeated down to the bottom
LAYERS = [
    ("b1_trees", "parallax-mountain-foreground-trees.png", 0x10, 544, "bottom"),
    ("b2_mountains", "parallax-mountain-mountains.png", 0x20, 272, "bottom"),
    ("b3_far_mountains", "parallax-mountain-montain-far.png", 0x30, 272, "bottom"),
    ("b4_sky", "parallax-mountain-bg.png", 0x40, 272, "top"),
]
ROWS = 32
SCREEN_ROWS = 28


def read_png(path):
    data = path.read_bytes()
    assert data[:8] == b"\x89PNG\r\n\x1a\n"
    pos, idat = 8, b""
    while pos < len(data):
        length, kind = struct.unpack(">I4s", data[pos : pos + 8])
        chunk = data[pos + 8 : pos + 8 + length]
        pos += 12 + length
        if kind == b"IHDR":
            width, height, depth, colour_type, _, _, interlace = struct.unpack(">IIBBBBB", chunk)
            assert depth == 8 and interlace == 0 and colour_type in (2, 6)
        elif kind == b"IDAT":
            idat += chunk
    bpp = 4 if colour_type == 6 else 3
    raw = zlib.decompress(idat)
    stride = width * bpp
    previous = bytearray(stride)
    rows, at = [], 0
    for _ in range(height):
        kind = raw[at]
        line = bytearray(raw[at + 1 : at + 1 + stride])
        at += 1 + stride
        for x in range(stride):
            a = line[x - bpp] if x >= bpp else 0
            b = previous[x]
            c = previous[x - bpp] if x >= bpp else 0
            if kind == 1:
                line[x] = (line[x] + a) & 255
            elif kind == 2:
                line[x] = (line[x] + b) & 255
            elif kind == 3:
                line[x] = (line[x] + ((a + b) >> 1)) & 255
            elif kind == 4:
                pa, pb, pc = abs(b - c), abs(a - c), abs(a + b - 2 * c)
                line[x] = (line[x] + (a if pa <= pb and pa <= pc else b if pb <= pc else c)) & 255
        rows.append(line)
        previous = line
    pixels = []
    for line in rows:
        pixels.append(
            [
                (line[i], line[i + 1], line[i + 2], line[i + 3] if bpp == 4 else 255)
                for i in range(0, stride, bpp)
            ]
        )
    return width, height, pixels


def colour_word(rgb):
    r, g, b = (value >> 3 for value in rgb[:3])
    return (r << 10) | (g << 5) | b


def main():
    tiles = [(0,) * 64]
    tile_index = {tiles[0]: 0}
    palette = [0] * 0x50
    out = []
    columns_out = []
    for name, file, offset, period, fill in LAYERS:
        width, height, pixels = read_png(SOURCE / file)
        assert width % period == 0
        width = period  # the pictures that repeat are two copies of one
        colours = sorted({p[:3] for row in pixels for p in row[:width] if p[3] > 0})
        assert len(colours) <= 15, (name, len(colours))
        value_of = {rgb: i + 1 for i, rgb in enumerate(colours)}
        for rgb, value in value_of.items():
            palette[offset + value] = colour_word(rgb)

        def value(x, y):
            p = pixels[y][x]
            return value_of[p[:3]] if p[3] > 0 else 0

        top = SCREEN_ROWS * 8 - height if fill == "bottom" else 0
        grid = []
        for y in range(ROWS * 8):
            row = y - top
            if 0 <= row < height:
                grid.append([value(x, row) for x in range(width)])
            elif row >= height and fill == "top":
                grid.append([value(x, height - 1) for x in range(width)])
            else:
                grid.append([0] * width)
        columns = []
        for column in range(width // 8):
            entries = []
            for tile_row in range(ROWS):
                tile = tuple(grid[tile_row * 8 + y][column * 8 + x] for y in range(8) for x in range(8))
                if tile not in tile_index:
                    tile_index[tile] = len(tiles)
                    tiles.append(tile)
                entries.append(tile_index[tile])
            columns.append(entries)
        columns_out.append((name, period // 8, columns))
    assert len(tiles) <= 1024, len(tiles)

    out.append(";; Warning: Exported by tools/export_backgrounds.py. Don't edit manually.")
    out.append(";; The parallax pictures are by Luis Zuno (@ansimuz), see sirc-tiledit/data/images/source/public-license.txt")
    out.append("")
    out.append(f";; Tileset: {len(tiles)} tiles of 16 words ({len(tiles) * 16} words). Tile 0 is empty.")
    out.append(":background_tiles")
    for tile in tiles:
        for y in range(8):
            for half in range(2):
                word = 0
                for x in range(4):
                    word = (word << 4) | tile[y * 8 + half * 4 + x]
                out.append(f".DW #0x{word:04X}")
    out.append("")
    out.append(";; Palette: 80 words. Entry 0 is the backdrop; each layer has 16 entries from 0x10 (BG1) to 0x40 (BG4)")
    out.append(":background_palette")
    for word in palette:
        out.append(f".DW #0x{word:04X}")
    for name, count, columns in columns_out:
        out.append("")
        out.append(f";; {name}: {count} columns of {ROWS} tilemap entries, top to bottom")
        out.append(f":columns_{name}")
        for entries in columns:
            for entry in entries:
                out.append(f".DW #0x{entry:04X}")
    sys.stdout.write("\n".join(out) + "\n")
    sys.stderr.write(f"tiles {len(tiles)} words {len(tiles) * 16}\n")


main()
