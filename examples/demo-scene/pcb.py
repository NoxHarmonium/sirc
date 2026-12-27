"""The board scene's data.

pcb.py art > pcb_art.sasm   the palette, the camera's path and the unrolled loop that draws a tile
pcb.py append CARTRIDGE     puts the three textures on the end of the linked cartridge, each a whole
                            segment of 65536 words, so a texel's address is just (v << 8) | u

pcb-board.png, pcb-left.png and pcb-right.png are the board and two 4x close-ups of it, 256 by 256
with 16 shared colours.
"""

import math
import struct
import sys
import zlib

NAMES = ("board", "left", "right")
FIRST_SEGMENT = 4  # Of the cartridge: the program has the segments below
BOARD_WIDTH = 2000  # Of the picture the textures were cut from; all camera places are in its pixels
CROPS = {1: (440, 860), 2: (1540, 560)}  # The centres of the close-ups
CROP = 500
SCENE_FRAMES = 900
EVERY = 4  # Frames between camera positions


def read_png(name):
    """The palette and pixels of one of our own PNGs: 8-bit indexed, no row filters."""
    data = open(f"pcb-{name}.png", "rb").read()
    at, chunks = 8, {}
    while at < len(data):
        length = struct.unpack(">I", data[at : at + 4])[0]
        chunks[data[at + 4 : at + 8]] = data[at + 8 : at + 8 + length]
        at += 12 + length
    raw = zlib.decompress(chunks[b"IDAT"])
    assert len(raw) == 257 * 256 and not any(raw[::257]), f"{name}: not as expected"
    pixels = b"".join(raw[y * 257 + 1 : y * 257 + 257] for y in range(256))
    return chunks[b"PLTE"], pixels


def append(cartridge):
    image = open(cartridge, "rb").read()
    start = FIRST_SEGMENT * 0x20000
    assert len(image) <= start, "the program has grown into the textures"
    with open(cartridge, "wb") as out:
        out.write(image.ljust(start, b"\0"))
        for name in NAMES:
            # A texel is its colour in all four pixels of a word
            out.write(bytes(c for p in read_png(name)[1] for c in (p * 0x11, p * 0x11)))


def ease(x):
    return x * x * (3 - 2 * x)


# Frame, centre x and y, pixels of the board per dot, turns, height of the wave
KEYS = [
    (0, 1000, 716, 17.5, 0.0, 32),
    (260, 1000, 716, 17.5, 0.0, 32),
    (330, 1000, 716, 17.5, 0.0, 0),
    (390, 1000, 716, 30.0, 0.5, 0),
    (450, 1000, 716, 17.5, 1.0, 0),
    (560, 440, 860, 1.1, 1.0, 0),
    (630, 500, 840, 1.1, 0.95, 0),
    (690, 700, 780, 6.0, 1.0, 0),
    (750, 1540, 560, 1.1, 1.0, 0),
    (795, 1520, 580, 1.3, 1.12, 0),
    (855, 1000, 716, 17.5, 1.0, 0),
    (899, 1000, 716, 17.5, 1.0, 0),
]


def camera(frame):
    for a, b in zip(KEYS, KEYS[1:]):
        if a[0] <= frame <= b[0]:
            break
    t = ease((frame - a[0]) / (b[0] - a[0]))
    zoom = a[3] * (b[3] / a[3]) ** t
    # While zooming, the centre moves with the zoom, so that the target does not slide off
    move = t if abs(a[3] - b[3]) < 0.5 else (zoom - a[3]) / (b[3] - a[3])
    x, y = a[1] + (b[1] - a[1]) * move, a[2] + (b[2] - a[2]) * move
    return x, y, zoom, a[4] + (b[4] - a[4]) * t, a[5] + (b[5] - a[5]) * t


def position(frame):
    """Segment, one dot's step across (u, v), the top left corner (u, v), wave and its phase."""
    x, y, zoom, turns, wave = camera(frame)
    angle = turns * 2 * math.pi
    across = math.cos(angle) * zoom, math.sin(angle) * zoom
    down = -across[1], across[0]
    corners = [
        (x + i * across[0] + j * down[0], y + i * across[1] + j * down[1])
        for i in (-64, 64)
        for j in (-56, 56)
    ]
    texture, span, origin = 0, BOARD_WIDTH, (0, -36 * BOARD_WIDTH / 256)
    for n, (cx, cy) in CROPS.items():
        if all(abs(px - cx) < CROP / 2 and abs(py - cy) < CROP / 2 for px, py in corners):
            texture, span, origin = n, CROP, (cx - CROP / 2, cy - CROP / 2)

    def fixed(v):  # 8.8 texels
        return round(v * 256 / span * 256) & 0xFFFF

    left, top = corners[0]
    return (
        FIRST_SEGMENT + 0x40 + texture,
        fixed(across[0]),
        fixed(across[1]),
        fixed(left - origin[0]),
        fixed(top - origin[1]),
        round(wave),
        frame * 4 & 0xFF,
        0,
    )


def data(label, words):
    print(f":{label}")
    words = words + [0] * (len(words) % 2)
    for i in range(0, len(words), 2):
        print(f".DQ #0x{words[i]:04X}{words[i + 1]:04X}")


def art():
    print("; The board scene's data and tile loop. Made by pcb.py: don't edit it\n")
    palette = read_png("board")[0]
    data(
        "pcb_palette",
        [(palette[i] >> 3) << 10 | (palette[i + 1] >> 3) << 5 | palette[i + 2] >> 3 for i in range(0, 48, 3)],
    )
    data("pcb_camera", [w for f in range(0, SCENE_FRAMES, EVERY) for w in position(f)])
    # 16 words, last first, pushed downwards with s. Each is two dots from two table offsets.
    print(
        """
; Draws one tile. In: r1 = the row of tiles' corner in the texture, r2 = the tile's 32 table
; entries, r5 = the texture's segment, r7 = the word after the tile in the drawing buffer.
; The stack pointer does the storing: an interrupt pushes below it, into what is yet to be drawn.
:pcb_draw_tile
STOR -(s), lh
STOR -(s), ll
MOVI    lh, #0x0000
MOVR    ll, r2
MOVR    ah, r5
MOVR    r6, sl
MOVR    sl, r7"""
    )
    for word in range(16):
        for dot, register, mask in ((0, "r3", "0xFF00"), (1, "r4", "0x00FF")):
            print(f"LOAD    r2, (#{word * 2 + dot}, l)\nADDR    r2, r1\nMOVR    al, r2")
            print(f"LOAD    {register}, (a)\nANDI    {register}, #{mask}")
        print("ORRR    r3, r4\nSTOR    -(s), r3")
    print("MOVR    sl, r6\nLOAD ll, (s)+\nLOAD lh, (s)+\nRETS")


if __name__ == "__main__":
    if sys.argv[1] == "art":
        art()
    else:
        append(sys.argv[2])
