"""Makes choir.wav, a synthesized choir singing "ooo" an octave above middle C, which loops without a seam.
Everything repeats a whole number of times in the file: every partial, and the vibrato."""
import math, pathlib, random, struct, wave

RATE = 16384                    # One second is RATE samples, so a whole number of hertz always joins up
F0 = 523                        # An octave above middle C: a note in ERENCE (root middle C) sounds an octave up
rng = random.Random(1993)
TABLE = [math.sin(2 * math.pi * i / 65536) for i in range(65536)]


def vowel(f):
    """How strongly an "oo" mouth passes a frequency: its three resonances."""
    return sum(gain / (1 + ((f - centre) / width) ** 2) for centre, width, gain in
               ((480, 130, 1.0), (950, 140, 0.3), (2600, 200, 0.06))) + 0.01


out = [0.0] * RATE
# Seven singers a hertz or so apart, each with their own vibrato
for detune, gain in ((-3, 0.5), (-2, 0.7), (-1, 0.9), (0, 1.0), (1, 0.9), (2, 0.7), (3, 0.5)):
    speed, start, depth = rng.choice((4, 5, 6)), rng.random(), rng.uniform(0.0025, 0.0045)
    wobble = [depth * (F0 + detune) / speed * math.sin(2 * math.pi * (speed * i / RATE + start)) for i in range(RATE)]
    for h in range(1, 7000 // F0):
        f = h * (F0 + detune)
        amp = gain * vowel(f) / h ** 0.8
        phase = rng.random()
        for i in range(RATE):
            out[i] += amp * TABLE[int(((f * i / RATE + phase + h * wobble[i] / (2 * math.pi)) % 1.0) * 65536) & 65535]
# Breath
air = [(f, rng.random(), 0.02 * vowel(f) * rng.random()) for f in range(250, 3000, 7)]
for f, phase, amp in air:
    for i in range(RATE):
        out[i] += amp * TABLE[int(((f * i / RATE + phase) % 1.0) * 65536) & 65535]

# Set the loudness, keeping the loudest peak short of full scale
rms = math.sqrt(sum(v * v for v in out) / RATE)
scale = min(0.265 / rms, 0.92 / max(map(abs, out)))
with wave.open(str(pathlib.Path(__file__).with_name("choir.wav")), "wb") as w:
    w.setnchannels(1)
    w.setsampwidth(2)
    w.setframerate(RATE)
    w.writeframes(b"".join(struct.pack("<h", round(v * scale * 32767)) for v in out))
