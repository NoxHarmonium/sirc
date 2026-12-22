#!/usr/bin/env python3
"""Check the audio the VM played.

    compare.py VM.wav REFERENCE.wav [EXPECTED_SHA256_FILE]

The recording must hash to the value kept in EXPECTED_SHA256_FILE (a megabyte of audio is too much to keep
in the repository), and it must be the same music as ERENCE's own render of the song. The two are not
sample-identical: the CPU starts the chip at some clock cycle, so the sequencer tick and envelope phases
land a little differently.
"""
import hashlib
import math
import struct
import sys
import wave

# A sample this small is taken as silence
QUIET = 300


def load(path):
    w = wave.open(path)
    n = w.getnframes()
    d = struct.unpack("<%dh" % (n * 2), w.readframes(n))
    return d[0::2], d[1::2], w.getframerate()


def onset(x, thresh=QUIET):
    return next(i for i, v in enumerate(x) if abs(v) > thresh)


def quiet(x):
    return all(abs(v) <= QUIET for v in x)


def alike(a, b):
    """The correlation and the level ratio of two stretches of one channel; 0 if either is silent."""
    na = math.sqrt(sum(x * x for x in a))
    nb = math.sqrt(sum(y * y for y in b))
    if na == 0 or nb == 0:
        return 0.0, 0.0
    return sum(x * y for x, y in zip(a, b)) / (na * nb), na / nb


def main(a_path, b_path, sha_path=None):
    if sha_path:
        want = open(sha_path).read().split()[0]
        got = hashlib.sha256(open(a_path, "rb").read()).hexdigest()
        print("recording", "matches" if got == want else "DIFFERS from", sha_path)
        if got != want:
            return 1
    (al, ar, ra), (bl, br, rb) = load(a_path), load(b_path)
    assert ra == rb, "sample rates differ"
    oa, ob = onset(al), onset(bl)
    print(f"onset  vm {oa / ra * 1000:.1f} ms, erence {ob / rb * 1000:.1f} ms")

    ok = True
    # Both must have rung out: a note left sounding, or a file cut short, ends loud.
    end = ra // 10
    for name, channels in (("vm", (al, ar)), ("erence", (bl, br))):
        if not all(quiet(x[-end:]) for x in channels):
            print(f"{name} is still sounding in its last 100 ms")
            ok = False

    # The whole of the render is compared, and the recording is silent after it.
    n = len(bl) - ob
    if len(al) - oa < n:
        print("the recording is shorter than the render")
        return 1
    if not all(quiet(x[oa + n:]) for x in (al, ar)):
        print("the recording goes on sounding after the render ends")
        ok = False
    for name, a, b in (("left", al, bl), ("right", ar, br)):
        corr, ratio = alike(a[oa:oa + n], b[ob:ob + n])
        print(f"{name:5} {n / ra:.1f} s: correlation {corr:.4f}, level ratio {ratio:.3f}")
        ok = ok and corr > 0.98 and 0.95 < ratio < 1.05

    print("OK" if ok else "MISMATCH")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main(*sys.argv[1:4]))
