#!/usr/bin/env python3
"""Fails the build if a block of data straddles a 64K-word segment of the cartridge.

The ROM's copies and uploads, and reads through an address register, wrap round to the start of the
segment rather than going on into the next, and the linker puts data wherever it falls. Blocks that
only lib_memcpy reads are allowed to: it copies them in two parts.

Where each block is comes from the linker's map, since two blocks can hold the same data.

usage: segments.py demo-scene.map
"""

import glob
import pathlib
import sys

COPIED = ("_image", "gull_data", "ambient_samples")  # Read only by lib_memcpy


def blocks(path):
    """The length in words of the data after each label of a source file."""
    found, label, parent = {}, None, None
    for line in path.read_text().splitlines():
        if line.startswith(":"):
            label = line[1:].split()[0]
            if label.startswith("."):  # Local: the map has it under the label before
                label = f"{parent}{label}"
            else:
                parent = label
        elif line.startswith((".DQ", ".DW")) and label:
            found[label] = found.get(label, 0) + (2 if line.startswith(".DQ") else 1)
    return found


def addresses(path):
    """The word address of each (file, label) in the linker's map."""
    symbols = pathlib.Path(path).read_text().split("\nSymbols\n")[1].splitlines()[1:]
    return {(file, name): int(address, 16) for address, name, file in (s.split() for s in symbols)}


def main():
    where = addresses(sys.argv[1])
    straddling = []
    for name in sorted(glob.glob("*.sasm")):
        for label, words in blocks(pathlib.Path(name)).items():
            if label.endswith(COPIED) or (name, label) not in where:
                continue  # Not in the cartridge
            start = where[name, label]
            if start >> 16 != (start + words - 1) >> 16:
                straddling.append(f"{name}: {label} (word 0x{start:X}, {words} words)")
    if straddling:
        sys.exit(
            "segments.py: data over the end of a 64K-word segment; change the order of EXTRA_OBJECTS in the "
            "Makefile\n  " + "\n  ".join(straddling)
        )


main()
