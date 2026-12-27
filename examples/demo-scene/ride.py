#!/usr/bin/env python3
"""Synthesises the song's ride cymbal as ride.wav: original audio, from nothing but arithmetic.

The song plays it at 8 kHz (32 kHz here, decimated by four) and loops from sample 80, so
everything after that point is built to repeat without a seam: each partial and the noise fit a
whole number of times into the loop.
"""

import array
import math
import random
import wave

RATE = 8000
LENGTH = 808  # Samples at RATE
LOOP_START = 80
LOOP = LENGTH - LOOP_START
DECIMATE = 4


def main():
    rnd = random.Random(1993)
    # Clusters of unrelated high partials, as a struck disc has: (low Hz, high Hz, count, level)
    partials = []
    for low, high, count, level in ((500, 900, 3, 0.35), (1700, 2600, 14, 0.6), (2600, 3800, 24, 1.0)):
        for _ in range(count):
            cycles = round(rnd.uniform(low, high) * LOOP / RATE)
            partials.append((cycles, level * rnd.uniform(0.5, 1.0), rnd.uniform(0, 2 * math.pi)))
    # White noise, high-passed round the loop
    white = [rnd.uniform(-1, 1) for _ in range(LOOP)]
    hiss = [white[i] - white[i - 1] for i in range(LOOP)]

    out = []
    for n in range(LENGTH):
        k = (n - LOOP_START) % LOOP
        ring = sum(a * math.sin(2 * math.pi * c * k / LOOP + p) for c, a, p in partials)
        value = ring + 2.2 * hiss[k]
        if n < LOOP_START:  # The stick: a short, brighter knock that dies into the loop
            value += 8.5 * rnd.uniform(-1, 1) * (1 - n / LOOP_START) ** 2
        out.append(value)

    peak = max(abs(v) for v in out)
    pcm = array.array("h", [int(v / peak * 32000) for v in out for _ in range(DECIMATE)])
    with wave.open("ride.wav", "wb") as w:
        w.setnchannels(1)
        w.setsampwidth(2)
        w.setframerate(RATE * DECIMATE)
        w.writeframes(pcm.tobytes())


main()
