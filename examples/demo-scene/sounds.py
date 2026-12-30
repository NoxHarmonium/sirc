#!/usr/bin/env python3
"""Synthesises the four samples of the ocean's and the earthquake's songs: original audio, from arithmetic.

drip.wav (a water drop), pluck.wav (a harp), pad.wav (a brassy pad, which loops) and flute.wav (a pan flute)."""

import math
import pathlib
import random
import struct
import wave

rng = random.Random(1993)


def save(name, rate, samples, peak):
    scale = peak / max(map(abs, samples))
    with wave.open(str(pathlib.Path(__file__).with_name(name)), "wb") as out:
        out.setnchannels(1)
        out.setsampwidth(2)
        out.setframerate(rate)
        out.writeframes(b"".join(struct.pack("<h", round(value * scale)) for value in samples))


def tone(cycles, harmonics):
    """The harmonics' sum at `cycles` turns of the fundamental."""
    return sum(level * math.sin(2 * math.pi * number * cycles) for number, level in enumerate(harmonics, 1))


def flute(rate=29771, length=3744, pitch=531.6):
    """A nearly pure tone with a breathy start, which swells a little."""
    out, air, phase = [], 0.0, 0.0
    for i in range(length):
        at = i / length
        vibrato = 1 + 0.004 * math.sin(2 * math.pi * 6 * i / rate)
        phase += pitch * vibrato / rate
        air += 0.35 * (rng.uniform(-1, 1) - air)
        breath = air * (0.04 + 0.25 * math.exp(-i / (0.012 * rate)))
        swell = min(1.0, i / (0.008 * rate)) * (0.6 + 0.4 * min(1.0, at / 0.6))
        out.append(swell * (tone(phase, (1.0, 0.015, 0.06)) + breath))
    save("flute.wav", rate, out, 27000)


def pluck(rate=29291, length=2176, pitch=514):
    """A plucked string: the upper harmonics die first."""
    out = []
    for i in range(length):
        time = i / rate
        levels = [level * math.exp(-time * 9 * number) for number, level in enumerate((1.0, 0.55, 0.7, 0.2, 0.2), 1)]
        click = rng.uniform(-1, 1) * math.exp(-time / 0.002) * 0.4
        out.append(min(1.0, i / 30) * (tone(pitch * time, levels) + click))
    save("pluck.wav", rate, out, 30000)


def pad(rate=35404, length=10096, cycles=297):
    """Three voices a cycle apart over the loop, so it beats and still joins up."""
    voices = [(cycles - 1, 0.35, rng.random()), (cycles, 1.0, 0.0), (cycles + 1, 0.35, rng.random())]
    out = [
        sum(gain * tone(turns * i / length + start, (1.0, 0.14, 0.12, 0.06)) for turns, gain, start in voices)
        for i in range(length)
    ]
    save("pad.wav", rate, out, 26000)


def drip(rate=32000, length=1200):
    """A click, then a whistle that rises as the bubble closes."""
    out, phase = [], 0.0
    for i in range(length):
        time = i / rate
        phase += (2000 + 90000 * min(time, 0.02)) / rate
        click = rng.uniform(-1, 1) * math.exp(-time / 0.0008)
        out.append(click + 0.3 * math.sin(2 * math.pi * phase) * math.exp(-time / 0.012) * min(1.0, i / 40))
    save("drip.wav", rate, out, 20000)


flute()
pluck()
pad()
drip()
