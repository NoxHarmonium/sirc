#!/usr/bin/env python3
"""Synthesises a gull's cry and writes it as gull.sasm, for an effect channel: original audio.

The cry is two syllables of a tone with overtones. Each jumps up in pitch and then slides down,
which an effect channel can't do for itself, so the slide is built into the sample.

usage: gull.py > gull.sasm
"""

import math

RATE = 16000  # music.sasm's step for this rate is 0.5006
BYTES = 6400  # 0.4 s: music.sasm's $GULL_BYTES


def syllable(seconds, start, top, end):
    out, phase = [], 0.0
    n = int(seconds * RATE)
    for i in range(n):
        t = i / n
        if t < 0.18:
            hz = start + (top - start) * t / 0.18
        else:
            hz = top + (end - top) * ((t - 0.18) / 0.82) ** 0.8
        hz *= 1 + 0.025 * math.sin(2 * math.pi * 38 * i / RATE)  # The rasp
        phase += 2 * math.pi * hz / RATE
        tone = math.sin(phase) + 0.6 * math.sin(2 * phase) + 0.3 * math.sin(3 * phase)
        envelope = min(1.0, t / 0.08) * min(1.0, (1 - t) / 0.45)
        out.append(tone * envelope)
    return out


def main():
    cry = syllable(0.13, 1900, 2700, 2200) + [0.0] * int(0.03 * RATE)
    cry += syllable(0.24, 2100, 2500, 1350)
    cry += [0.0] * (BYTES - len(cry))
    peak = max(map(abs, cry))
    data = bytes(int(round(v / peak * 127)) & 0xFF for v in cry)

    print("; A gull's cry: signed bytes at 16 kHz. Made by gull.py: don't edit it\n")
    print(":gull_data")
    for i in range(0, BYTES, 4):
        print(".DQ #0x" + data[i : i + 4].hex().upper())


main()
