#!/usr/bin/env python3
"""Turns an ERENCE export into city.sasm, the night scene's song.

usage: music.py EXPORT.sasm > city.sasm

The export expects to own audio memory from its start, where the demo already keeps its other
sounds. This moves it to BASE, and widens its instrument table to eight records so that the rain
can be one of them.
"""

import re
import sys

BASE = 0x4800  # Word of audio memory: just past the sea and rain noise
WINDOW = 0x8000
RECORDS = 8
RAIN_SLOT = 5  # ambient.sasm's $RAIN, and its record there
RAIN = [0x5000, 0x4000, 0x0000, 0x0080, 0x8000, 0xFF18, 0x8000, 0x0000]
INSTR_BASE = 0x0006
SEQ_PC = range(0x0017, 0x0077, 0x0010)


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
    source = open(sys.argv[1]).read()
    size, image = table(source, "erence_image")
    image = image[:size]
    # The first pitch table follows the instrument table
    instruments = image[3] // 16
    if instruments > RAIN_SLOT:
        sys.exit(f"music.py: the song may use {RAIN_SLOT} instruments at most")
    pad = (RECORDS - instruments) * 8
    moved = (BASE + pad) * 2
    records = image[: instruments * 8]
    for i in range(instruments):
        records[i * 8] += moved  # Sample
        records[i * 8 + 3] += moved  # Pitch table
    records += [0] * pad
    records[RAIN_SLOT * 8 : RAIN_SLOT * 8 + 8] = RAIN
    image = records + image[instruments * 8 :]

    count, pairs = table(source, "erence_regs")
    regs = []
    for offset, value in zip(pairs[: count * 2 : 2], pairs[1 : count * 2 : 2]):
        if offset == INSTR_BASE:
            value = WINDOW + BASE
        elif offset in SEQ_PC:
            value += BASE + pad
        regs += [offset, value]

    print("; The night scene's song. Made by music.py from an ERENCE export: don't edit it\n")
    print(packed("city_image", len(image), image))
    print(packed("city_regs", count, regs), end="")


main()
