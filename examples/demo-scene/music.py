#!/usr/bin/env python3
"""Turns an ERENCE export into a scene's song: iso.sasm for the three isometric scenes,
city.sasm for the night, swell.sasm for the sunrise,
water.sasm for the ocean and quake_song.sasm for the earthquake.

usage: music.py iso|city|swell|water|quake EXPORT.sasm > city.sasm

The export expects to own audio memory from its start, where the demo already keeps its other
sounds. This moves it, and widens its instrument table to sixteen records or more: the sea and the rain,
and the song's own instruments in slots that no other scene uses. A voice reads a record only when
its instrument number changes, so two tables must not give one number two sounds.
"""

import re
import sys

# Word of audio memory, first instrument slot, instruments at most, words at most, records in the table
# The iso song is where the sea and the rain's noise goes later (music.sasm copies each in turn)
SONGS = {"iso": (0x0800, 16, 5, 0x4000, 21), "city": (0x4800, 8, 8, 0x1000, 16), "swell": (0x5800, 6, 2, 0x0800, 16),
         # The ocean's goes where the sea and the rain's noise is, and the quake's after the gull's cry
         "water": (0x0800, 21, 6, 0x4000, 32), "quake": (0x6C80, 27, 5, 0x1380, 32)}
WINDOW = 0x8000
SURF_SLOT = 4  # ambient.sasm's $SURF and $RAIN, and their records there
SURF = [0x1000, 0x4000, 0x0000, 0x0080, 0x8000, 0xFF18, 0x8000, 0x0000]
RAIN_SLOT = 5
RAIN = [0x5000, 0x4000, 0x0000, 0x0080, 0x8000, 0xFF18, 0x8000, 0x0000]
INSTR_BASE = 0x0006
SEQ_PC = range(0x0017, 0x0077, 0x0010)
INST, GOTO, END = 3, 5, 6  # Sequence opcodes, the top three bits


def table(source, label):
    """A counted table of words, packed two to a .DQ."""
    body = source.split(f":{label}\n")[1].split("\n:")[0]
    words = []
    for value in re.findall(r"\.DQ #0x([0-9A-Fa-f]{8})", body):
        words += [int(value[:4], 16), int(value[4:], 16)]
    return words[0], words[1:]


def packed(label, count, words):
    words = [count] + words
    words += [0] * (len(words) % 2)
    lines = [f".DQ #0x{a:04X}{b:04X}" for a, b in zip(words[::2], words[1::2])]
    return "\n".join([f":{label}"] + lines) + "\n"


def main():
    name = sys.argv[1]
    base, slot, most, limit, records_in_table = SONGS[name]
    source = open(sys.argv[2]).read()
    size, image = table(source, "erence_image")
    image = image[:size]
    # The first pitch table follows the instrument table
    instruments = image[3] // 16
    if instruments > most:
        sys.exit(f"music.py: the {name} song may use {most} instruments at most")
    pad = (records_in_table - instruments) * 8
    moved = (base + pad) * 2
    own = image[: instruments * 8]
    for i in range(instruments):
        own[i * 8] += moved  # Sample
        own[i * 8 + 3] += moved  # Pitch table
    records = [0] * (records_in_table * 8)
    records[SURF_SLOT * 8 : SURF_SLOT * 8 + 8] = SURF
    records[RAIN_SLOT * 8 : RAIN_SLOT * 8 + 8] = RAIN
    records[slot * 8 : (slot + instruments) * 8] = own

    count, pairs = table(source, "erence_regs")
    regs = []
    for offset, value in zip(pairs[: count * 2 : 2], pairs[1 : count * 2 : 2]):
        if offset == INSTR_BASE:
            value = WINDOW + base
        elif offset in SEQ_PC:
            # The sequence's INST instructions take the new slot numbers
            word = value - WINDOW
            while image[word] >> 13 not in (GOTO, END):
                if image[word] >> 13 == INST:
                    image[word] += slot
                word += 1
            value += base + pad
        regs += [offset, value]

    image = records + image[instruments * 8 :]
    if len(image) > limit:
        sys.exit(f"music.py: the {name} song is {len(image)} words, over its {limit}")

    print(f"; The {name} song. Made by music.py from an ERENCE export: don't edit it\n")
    print(packed(f"{name}_image", len(image), image))
    print(packed(f"{name}_regs", count, regs), end="")


main()
