#!/usr/bin/env python3
"""Draws the earthquake scene's terrain: original art, from noise.

The isometric art is written as pictures into quake-art/, which SIRCULATE turns into tiles, a palette
and the village's stamp. Everything else (maps, trees, birds) is written as quake_art.sasm.

The scene has two isometric layers. The back one is the whole terrain, flat. The front one holds
only the blocks that are going to rise: at height 0 they lie exactly on the ground and can't be
seen. As quake.sasm scrolls the front layer up, the gap under each block is filled by cliff tiles,
of which there is one set for each height. Cracks open in the back layer the same way, by
rewriting the tiles under them. Trees are sprites: one that stands behind a block goes on sprite
layer 2, between the two backgrounds, so that the block hides it as it rises. Birds, which take
flight faster when the ground moves, fill the rest of the sprite table.

usage: quake.py (from this directory)
"""

import math
import pathlib
import random
import struct
import zlib

CELLS = 32  # The map's size each way
SIZE = 16  # Texels in a tile each way
HEIGHTS = 8  # Steps of 2 pixels: 0 to 14

# Palette entries 1 to 15. Entry 0 is transparent
COLOURS = [
    (0, 0, 0),
    (46, 74, 36),  # 1 grass, dark
    (66, 98, 46),  # 2 grass
    (92, 120, 54),  # 3 grass, light
    (132, 126, 74),  # 4 dry grass
    (84, 62, 42),  # 5 earth, dark
    (118, 90, 60),  # 6 earth
    (178, 160, 116),  # 7 sand
    (32, 60, 88),  # 8 water, deep
    (46, 84, 114),  # 9 water
    (92, 132, 150),  # 10 water, light
    (70, 66, 62),  # 11 rock, dark
    (106, 100, 92),  # 12 rock
    (142, 134, 120),  # 13 rock, light
    (26, 18, 12),  # 14 the dark of a crack
    (150, 108, 72),  # 15 a layer in a cliff
]
CRACK = 14

# name: (colours, weights)
GROUND = {
    "grass": ((2, 1, 3), (12, 3, 2)),
    "forest": ((1, 2, 14), (10, 4, 1)),
    "meadow": ((3, 2, 4), (8, 4, 3)),
    "dry": ((4, 3, 6), (10, 3, 2)),
    "earth": ((6, 5, 4), (10, 3, 2)),
    "sand": ((7, 4, 6), (14, 2, 1)),
    "shallows": ((9, 10, 8), (12, 3, 2)),
    "water": ((8, 9), (12, 3)),
    "rock": ((12, 11, 13), (10, 4, 3)),
    "peak": ((13, 12, 11), (10, 4, 1)),
}
RAISED = ("grass", "meadow", "dry", "rock")  # Kinds that a block's top may be


def texture(name, seed):
    rnd = random.Random(f"{name}{seed}")
    colours, weights = GROUND[name]
    tile = [[rnd.choices(colours, weights)[0] for _ in range(SIZE)] for _ in range(SIZE)]
    if name in ("water", "shallows"):
        tile = [[colours[0]] * SIZE for _ in range(SIZE)]
        for _ in range(7):  # Ripples, level on the screen: along u and v together
            u, v = rnd.randrange(SIZE), rnd.randrange(SIZE)
            for i in range(rnd.randint(2, 4)):
                tile[(v - i) % SIZE][(u + i) % SIZE] = colours[1]
    return tile


def noise(seed, spacing):
    """Value noise that wraps round the map."""
    rnd = random.Random(seed)
    n = CELLS // spacing
    lattice = [[rnd.random() for _ in range(n)] for _ in range(n)]

    def at(u, v):
        x, y = u / spacing, v / spacing
        x0, y0 = int(x), int(y)
        fx, fy = x - x0, y - y0
        fx, fy = fx * fx * (3 - 2 * fx), fy * fy * (3 - 2 * fy)

        def p(i, j):
            return lattice[j % n][i % n]

        top = p(x0, y0) * (1 - fx) + p(x0 + 1, y0) * fx
        bottom = p(x0, y0 + 1) * (1 - fx) + p(x0 + 1, y0 + 1) * fx
        return top * (1 - fy) + bottom * fy

    return at


def terrain():
    broad, fine, damp = noise(11, 8), noise(23, 4), noise(31, 4)
    kinds = {}
    for v in range(CELLS):
        for u in range(CELLS):
            h = 0.72 * broad(u, v) + 0.28 * fine(u, v)
            if h < 0.30:
                kind = "water"
            elif h < 0.36:
                kind = "shallows"
            elif h < 0.41:
                kind = "sand"
            elif h < 0.62:
                kind = "forest" if damp(u, v) > 0.62 else "meadow" if damp(u, v) < 0.36 else "grass"
            elif h < 0.69:
                kind = "dry" if damp(u, v) < 0.6 else "earth"
            elif h < 0.78:
                kind = "rock"
            else:
                kind = "peak"
            kinds[u, v] = kind
    return kinds


def raised_blocks(kinds):
    """Clumps of dry land that will rise."""
    lift = noise(47, 4)
    return {
        c for c, k in kinds.items() if lift(*c) > 0.60 and k not in ("water", "shallows", "sand")
    }


def cracks(kinds, raised):
    """Two fissures, one along u and one along v, over flat land clear of the cliffs."""
    taken = {((u + du) % CELLS, (v + dv) % CELLS) for u, v in raised for du in (0, 1) for dv in (0, 1)}
    found = {}
    rnd = random.Random(5)
    for axis in (0, 1):
        for line in (5, 14, 22, 29):
            for i in range(CELLS):
                c = (i, line) if axis == 0 else (line, i)
                if c not in taken and kinds[c] not in ("water", "shallows") and rnd.random() < 0.93:
                    found[c] = axis
    return found


def crack_tile(axis, step, base):
    """The base tile with a fissure along u (axis 0) or v, wider at each step."""
    rnd = random.Random(f"crack{axis}")
    jag = [8 + rnd.randint(-2, 2) for _ in range(SIZE + 1)]
    jag[0] = jag[SIZE] = 8  # Neighbouring cells join up
    tile = [row[:] for row in base]
    for along in range(SIZE):
        width = step * (0.8 if step < 4 else 0.95)
        for across in range(SIZE):
            d = across - jag[along]
            if step and -width / 2 <= d < width / 2:
                u, v = (along, across) if axis == 0 else (across, along)
                tile[v][u] = 5 if d < -width / 2 + 1 and width > 2 else CRACK
    return tile


def cliff_tile(pattern, height):
    """What shows in an empty front cell below raised neighbours, for one height.

    pattern's bits say which of the cells (u-1, v), (u, v-1) and (u-1, v-1) are raised. A pixel
    (u, v) of this cell is wall if the pixel k above it, which is texel (u-k, v-k), is raised.
    """
    tile = [[0] * SIZE for _ in range(SIZE)]
    bit = {(-1, 0): 1, (0, -1): 2, (-1, -1): 4}

    def raised(du, dv):
        return bool(pattern & bit.get((du, dv), 0))

    for v in range(SIZE):
        for u in range(SIZE):
            for k in range(1, height + 1):
                cell = ((u - k) // SIZE, (v - k) // SIZE)
                if raised(*cell):
                    # Which edge was crossed: +u is the right-hand face, in shadow. At a column
                    # where the step crosses both, it is the one with a raised cell behind it
                    before = ((u - k + 1) // SIZE, (v - k + 1) // SIZE)
                    right = cell[0] != before[0]
                    if right and cell[1] != before[1]:
                        right = raised(cell[0], before[1]) and not raised(before[0], cell[1])
                    depth = height - k  # Pixels above the foot of the wall
                    from_top = k
                    grain = (u * 7 + v * 3) % 11 == 0
                    if from_top <= 2:
                        colour = 1 if right else 3  # Turf hanging over the edge
                    elif depth % 6 == 2:
                        colour = 6 if right else 15
                    elif right:
                        colour = 11 if grain else 5
                    else:
                        colour = 12 if grain else 6
                    tile[v][u] = colour
                    break
    return tile


ART = pathlib.Path("quake-art")
VILLAGE = 4  # Cells each way


def rgb(colour):
    """A palette colour as it is drawn, and None for value 0, which is transparent."""
    return COLOURS[colour] if colour else None


def png(name, pixels):
    """Writes rows of colours, None being transparent, as an RGBA picture."""

    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))

    rows = b"".join(
        b"\0" + b"".join(bytes((*p, 255)) if p else bytes(4) for p in row) for row in pixels
    )
    header = struct.pack(">IIBBBBB", len(pixels[0]), len(pixels), 8, 6, 0, 0, 0)
    (ART / name).write_bytes(
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", header)
        + chunk(b"IDAT", zlib.compress(rows))
        + chunk(b"IEND", b"")
    )


def sheet(name, tiles):
    """Draws tiles as the diamonds of a SIRCULATE sheet, eight to a row."""
    columns = 8
    pixels = [[None] * (32 * columns) for _ in range(16 * -(-len(tiles) // columns))]
    for n, tile in enumerate(tiles):
        left, top = 32 * (n % columns), 16 * (n // columns)
        for y in range(16):
            for x in range(32):
                # The top point of a diamond is in column 15
                u, v = y + (x - 15) // 2, y - (x - 14) // 2
                if 0 <= u < SIZE and 0 <= v < SIZE:
                    pixels[top + y][left + x] = rgb(tile[v][u])
    png(name, pixels)
    used = {c for tile in tiles for row in tile for c in row}
    return used - {0}


def hut(pixels, cx, cy):
    """A hut seen from the front corner, its floor centred on (cx, cy): two walls and a pitched roof."""
    half, wall, roof = 11, 7, 8

    def paint(x, y, colour):
        pixels[y][x] = COLOURS[colour]

    for dx in range(-half, half + 1):
        x = cx + dx
        foot = cy + (half - abs(dx)) // 2  # The two front edges of the floor
        left = dx < 0
        for y in range(foot - wall, foot + 1):
            paint(x, y, 7 if left else 15)  # Plaster in the light, timber in shade
        if -8 <= dx <= -5 or 5 <= dx <= 7:
            for y in range(foot - 5, foot - 2):
                paint(x, y, 8)  # A window each side
        if -3 <= dx <= -1:
            for y in range(foot - 5, foot + 1):
                paint(x, y, 5)  # The door
        eave = foot - wall
        ridge = cy - wall - roof + abs(dx) // 3
        for y in range(ridge, eave + 1):
            paint(x, y, 14 if y in (ridge, eave) else 6 if left else 5)
        paint(x, foot, 14)


def village(kinds, corner):
    """The ground of VILLAGE by VILLAGE cells as it looks on screen, with huts on it.

    The picture is cut up by SIRCULATE, so a hut's roof can cross from cell to cell. The top point
    of the corner cell is at (64, 0).
    """
    pixels = [[None] * 128 for _ in range(16 * VILLAGE)]
    textures = {}
    for du in range(VILLAGE):
        for dv in range(VILLAGE):
            kind = kinds[corner[0] + du, corner[1] + dv]
            textures[du, dv] = texture("earth" if du == 2 or dv == 2 else kind, 0)  # Two lanes
    for y in range(16 * VILLAGE):
        for x in range(128):
            u, v = y + (x - 64) // 2, y - (x - 63) // 2
            if (u // SIZE, v // SIZE) in textures:
                pixels[y][x] = rgb(textures[u // SIZE, v // SIZE][v % SIZE][u % SIZE])
    # Back to front, and none on the back edges, where a roof would leave the picture's cells
    for du, dv in ((1, 1), (3, 1), (1, 3), (3, 3)):
        hut(pixels, 64 + 16 * (du - dv), 8 * (du + dv) + 8)
    for y, row in enumerate(pixels):
        for x, colour in enumerate(row):
            u, v = y + (x - 64) // 2, y - (x - 63) // 2
            assert not colour or (u // SIZE, v // SIZE) in textures, "a hut leaves the village's ground"
    return pixels


def village_corner(kinds, raised, split):
    """The flat, dry, uncracked patch nearest to where the camera looks early in the scene."""
    def flat(u, v):
        covered = any((u - a, v - b) in raised for a, b in ((0, 0), (1, 0), (0, 1), (1, 1)))
        return not covered and (u, v) not in split and kinds[u, v] not in ("water", "shallows")

    best = []
    for cu in range(CELLS - VILLAGE + 1):
        for cv in range(CELLS - VILLAGE + 1):
            if all(flat(cu + a, cv + b) for a in range(VILLAGE) for b in range(VILLAGE)):
                x = (16 * (cu - cv)) % 1024
                y = (8 * (cu + cv) + 8 * VILLAGE) % 512
                best.append((abs(x - 340) + abs(y - 210), cu, cv))
    assert best, "no flat ground for a village"
    return min(best)[1:]


# Sprite colours 1 to 6: leaves dark to light, trunk light and dark, and the shade under a tree
TREE_COLOURS = [(0, 0, 0), (20, 44, 26), (36, 72, 36), (62, 100, 46), (104, 76, 50), (70, 50, 34), (30, 48, 28),
    (232, 232, 224), (150, 156, 168)]  # 7 and 8: a bird's wings and body
BIRDS = 32
PINE, OAK, BUSH = 0, 1, 2
RISE = 2 * (HEIGHTS - 1)  # How far the blocks end up above the ground, in pixels


def tree(kind):
    """A 16 by 16 sprite, standing on its bottom row."""
    pixels = [[0] * 16 for _ in range(16)]
    rnd = random.Random(f"tree{kind}")

    def leaf(x, y, left, width):
        side = (x - left) / max(1, width - 1)
        shade = 3 if side < 0.3 else 2 if side < 0.7 else 1
        if rnd.random() < 0.2:
            shade = max(1, min(3, shade + rnd.choice((-1, 1))))
        pixels[y][x] = shade

    for x in range(3, 14):  # Shade on the ground
        pixels[15][x] = 6
    for x in range(5, 12):
        pixels[14][x] = 6
    if kind == PINE:
        widths = (2, 2, 4, 4, 6, 4, 6, 8, 8, 6, 10, 12, 12)
    elif kind == OAK:
        widths = (0, 4, 8, 10, 12, 12, 14, 12, 12, 10, 6)
    else:
        widths = (0, 0, 0, 0, 0, 0, 0, 0, 4, 8, 10, 10, 10, 8)
    for y, width in enumerate(widths):
        left = 8 - width // 2
        for x in range(left, left + width):
            leaf(x, y, left, width)
    if kind != BUSH:
        for y in range(len(widths), 15):
            pixels[y][7], pixels[y][8] = 4, 5
    return pixels


def bird(up):
    """A bird seen from above and behind, wings up or down."""
    pixels = [[0] * 16 for _ in range(16)]
    wing = (6, 5, 6, 7, 8) if up else (10, 10, 9, 8, 8)
    for i, y in enumerate(wing):
        for x in (2 + i, 13 - i):
            pixels[y][x] = 7
            pixels[y + 1][x] = 8 if i > 2 else 7
    for y in (8, 9):
        pixels[y][7] = pixels[y][8] = 8
    return pixels


def quadrants(pixels):
    """A 16 by 16 sprite tile: four 8 by 8 quarters, two words a row."""
    words = []
    for top, left in ((0, 0), (0, 8), (8, 0), (8, 8)):
        for y in range(top, top + 8):
            for x in (left, left + 4):
                words.append(sum(pixels[y][x + i] << (12 - 4 * i) for i in range(4)))
    return words


def cell_of(x, y):
    """The map cell shown at a plane pixel, not wrapped: cu + cv grows towards the viewer."""
    return (y + x // 2) // SIZE, (y - (x + 1) // 2) // SIZE


def trees(kinds, raised, split, art, home):
    """Where each tree stands on the plane, and how it is layered.

    Returns (left, top, behind, on a block, kind), nearest first. The plane repeats, so a cell's
    tree is listed once for each place the scene's camera can see it.
    """
    rnd = random.Random(3)
    # The chance of each of the two places for a tree in a cell
    chance = {"forest": 0.55, "grass": 0.14, "meadow": 0.08, "dry": 0.08, "earth": 0.05}
    chosen = {}
    for c, kind in sorted(kinds.items()):
        for dx, dy in ((-6, -1), (7, 2)):
            if c not in split and rnd.random() < chance.get(kind, 0) and c not in home:
                tree_kind = BUSH if kind in ("dry", "meadow", "earth") else rnd.choice((PINE, PINE, OAK))
                chosen.setdefault(c, []).append((dx, dy, tree_kind))

    def up(c):
        return (c[0] % CELLS, c[1] % CELLS) in raised

    def block_at(x, y):
        """The raised cell whose top or cliff covers this plane pixel of the front layer."""
        for k in range(RISE + 1):
            c = cell_of(x, y - k)
            if up(c):
                return c
        return None

    found = []

    def place(cu, cv, left, top, kind):
        if up((cu, cv)):
            found.append((left, top, False, True, kind))
            return
        nearer = farther = 0
        for y in range(16):
            for x in range(16):
                if art[kind][y][x] in (0, 6):
                    continue
                block = block_at(left + x, top + y + RISE)
                if block:
                    nearer += sum(block) > cu + cv
                    farther += sum(block) < cu + cv
        if nearer <= 2:
            found.append((left, top, False, False, kind))
        elif farther <= 2:
            found.append((left, top, True, False, kind))
        # A tree between two blocks fits neither layer, so it is left out

    for cu in range(-CELLS, 2 * CELLS):
        for cv in range(-CELLS, 2 * CELLS):
            for dx, dy, kind in chosen.get((cu % CELLS, cv % CELLS), ()):
                left, top = 16 * (cu - cv) - 8 + dx, 8 * (cu + cv) - 7 + dy
                if 45 <= left <= 630 and 0 <= top <= 420:  # Else the camera never gets there
                    place(cu, cv, left, top, kind)

    # Layer 1 is always in front of layer 2: drop a hidden tree that would be behind a farther one
    front = [t for t in found if not t[2]]
    found = [
        t
        for t in found
        if not t[2] or not any(abs(t[0] - f[0]) < 12 and 0 < t[1] - f[1] < 12 for f in front)
    ]
    return sorted(found, key=lambda t: -t[1])


def data(out, label, words):
    words = words + [0] * (len(words) % 2)
    lines = [f".DQ #0x{a:04X}{b:04X}" for a, b in zip(words[::2], words[1::2])]
    print(f":{label}", file=out)
    print("\n".join(lines), file=out)


def main():
    kinds = terrain()
    raised = raised_blocks(kinds)
    split = cracks(kinds, raised)

    corner = village_corner(kinds, raised, split)
    home = {(corner[0] + a, corner[1] + b) for a in range(VILLAGE) for b in range(VILLAGE)}

    # Both layers use one set of tiles. SIRCULATE keeps tile 0 empty and numbers the diamonds from 1
    # in the order of the sheets. The first two are the cracks, rewritten as they open
    plain = texture("grass", 0)
    ground_tiles = [plain, plain]
    numbers = {}
    for kind in GROUND:
        for variant in (0, 1):
            numbers[kind, variant] = 1 + len(ground_tiles)
            ground_tiles.append(texture(kind, variant))
    pick = random.Random(9)
    variants = {c: pick.randrange(2) for c in kinds}
    ground_map = []
    for v in range(CELLS):
        for u in range(CELLS):
            c = (u, v)
            ground_map.append(1 + split[c] if c in split else numbers[kinds[c], variants[c]])

    # The front layer: the tops, then a cliff for each pattern of neighbours, also rewritten
    tops = [(k if k in RAISED else "grass") for k in GROUND]
    tops = list(dict.fromkeys(tops))
    front_tiles = [texture(k, 0) for k in tops] + [cliff_tile(p, RISE) for p in range(1, 8)]
    first_top = 1 + len(ground_tiles)
    first_cliff = first_top + len(tops)
    front_map = []
    for v in range(CELLS):
        for u in range(CELLS):
            if (u, v) in raised:
                kind = kinds[u, v] if kinds[u, v] in RAISED else "grass"
                front_map.append(first_top + tops.index(kind))
                continue
            pattern = 0
            for bit, (du, dv) in ((1, (-1, 0)), (2, (0, -1)), (4, (-1, -1))):
                if ((u + du) % CELLS, (v + dv) % CELLS) in raised:
                    pattern |= bit
            front_map.append(first_cliff + pattern - 1 if pattern else 0)

    ART.mkdir(exist_ok=True)
    cliffs = [cliff_tile(p, 2 * h) for h in range(HEIGHTS) for p in range(1, 8)]
    cracked = [crack_tile(axis, s, plain) for s in range(HEIGHTS) for axis in (0, 1)]
    everything = set(range(1, len(COLOURS)))
    colours = sheet("ground.png", ground_tiles) | sheet("front.png", front_tiles)
    assert colours == everything, "the two blocks' palettes would differ"
    sheet("cliffs.png", cliffs)
    sheet("cracks.png", cracked)
    sheet("swatch.png", ground_tiles + front_tiles)  # Only so that quake_anim has every colour
    png("village.png", village(kinds, corner))

    out = open("quake_art.sasm", "w")
    emit = lambda label, words: data(out, label, words)
    print("; The earthquake scene's maps and sprites. Made by quake.py: don't edit it\n", file=out)
    pathlib.Path("quake_art.sinc").write_text(
        "; Made by quake.py: don't edit it\n"
        f".EQU $QUAKE_CLIFF_SLOT #{first_cliff}     ; The first of the 7 cliff tiles\n"
        f".EQU $QUAKE_VILLAGE_CELL #{corner[1] * CELLS + corner[0]}   ; The village's corner in the map\n"
    )
    emit("quake_ground_map", ground_map)
    emit("quake_front_map", front_map)
    art = [tree(k) for k in (PINE, OAK, BUSH)] + [bird(True), bird(False)]
    placed = trees(kinds, raised, split, art, home)
    colours = TREE_COLOURS + [(0, 0, 0)] * (16 - len(TREE_COLOURS))
    emit("quake_tree_palette", [(r >> 3) << 10 | (g >> 3) << 5 | b >> 3 for r, g, b in colours])
    emit("quake_tree_tiles", [w for t in art for w in quadrants(t)])
    # A count, then x, y, what (1: behind a block, 2: on one) and the tile
    words = [len(placed), 0, 0, 0]
    for left, top, behind, on, kind in placed:
        words += [left & 0xFFFF, top & 0xFFFF, behind | on << 1, kind]
    emit("quake_trees", words)
    # Each bird: where it starts, how far it flies in four frames, its height and its phase
    rnd = random.Random(8)
    words = []
    for i in range(BIRDS):
        flock = i % 4
        words += [
            (flock * 137 + rnd.randrange(90)) % 512,
            rnd.randrange(3, 7),
            28 + flock * 44 + rnd.randrange(36),
            rnd.randrange(256),
        ]
    emit("quake_birds", words)
    # A tree with no sprite left for it vanishes, so the camera's whole path must fit
    most = 0
    for t in range(640):
        step = 0 if t < 200 else min(HEIGHTS - 1, (t - 200) * 11 >> 8)
        x, y = 64 + t // 2, 32 + t // 4
        for jx, jy in ((-3, -3), (-3, 4), (4, -3), (4, 4), (0, 0)):  # The jolts
            most = max(
                most,
                sum(
                    -16 < p[0] - x - jx < 256 and -16 < p[1] - y - jy - 2 * step * p[3] < 224
                    for p in placed
                ),
            )
    assert most <= 128 - BIRDS, f"{most} trees in view, {128 - BIRDS} sprites for them"
    print(f"; At most {most} of the {len(placed)} trees are on screen at once", file=out)


main()
