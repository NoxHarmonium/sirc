#!/usr/bin/env python3
"""Fails the build if a block of data straddles a 64K-word segment of the cartridge.

The ROM's copies and uploads, and reads through an address register, wrap round to the start of the
segment rather than going on into the next, and the linker puts data wherever it falls. Blocks that
only lib_memcpy reads are allowed to: it copies them in two parts.

usage: segments.py demo-scene.bin
"""

import glob
import pathlib
import sys

COPIED = ("_image", "gull_data", "ambient_samples")  # Read only by lib_memcpy


def blocks(path):
    """Each label of a source file that data follows, with that data."""
    found, label = {}, None
    for line in path.read_text().splitlines():
        if line.startswith(":"):
            label = line[1:].split()[0]
        elif line.startswith((".DQ #0x", ".DW #0x")) and label:
            digits = 8 if line.startswith(".DQ") else 4
            found.setdefault(label, bytearray()).extend(bytes.fromhex(line.split("#0x")[1][:digits]))
    return found


def main():
    image = pathlib.Path(sys.argv[1]).read_bytes()
    straddling = []
    for name in sorted(glob.glob("*.sasm")):
        for label, data in blocks(pathlib.Path(name)).items():
            if label.endswith(COPIED) or not any(data):
                continue
            start = image.find(data)
            if start >= 0 and start // 0x20000 != (start + len(data) - 1) // 0x20000:
                straddling.append(f"{name}: {label} (word 0x{start // 2:X}, {len(data) // 2} words)")
    if straddling:
        sys.exit(
            "segments.py: data over the end of a 64K-word segment; change the order of EXTRA_OBJECTS in the "
            "Makefile\n  " + "\n  ".join(straddling)
        )


main()
