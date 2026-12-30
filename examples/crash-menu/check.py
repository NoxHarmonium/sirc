"""Causes every fault of the menu with no window, both ways.

Release build: the ROM's error screen is compared with the one expected for that vector, and the
program must be halted in the ROM.

Development build: the monitor is worked over serial channel A, on the simulator's standard input and
output, and the program must get back to the menu by each of the two ways in README.md.

A fault listed in ROM_BUGS is one that the released ROM cannot report. It is checked to still fail, so
that a fixed ROM does not pass unnoticed.

With --quick, only the first fault and the ones in ROM_BUGS are caused: each boot of the console sits
through the start-up jingle, which makes the whole menu slow.

Usage: check.py --rom ROM [--quick | --update] -- SIMULATOR COMMAND...
"""

import argparse
import hashlib
import os
import re
import select
import shutil
import subprocess
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))
OUT = os.path.join(HERE, "out")
EXPECTED = os.path.join(HERE, "screens.sha256-expected")

FRAMES_TO_MENU = 420  # The ROM's logo and jingle take about six seconds
FRAMES_BETWEEN_PRESSES = 8
RELEASE_FRAMES = 620  # Long after the last press, so that the error screen is up
TIMEOUT_SECONDS = 300

# Segment overflow needs SR.A set, which stays set in the fault handler. The ROM's handler reaches its
# variables at 0xF000 and up as negative displacements from 0, each of which wraps and faults again.
ROM_BUGS = {3}
ROM_BUG_FRAMES = 480  # Past the fault. The simulator logs every double fault, so not much longer

RECOVER = "0 F REG! 250 D REG! GO"  # Works for every fault
# Skips the faulting instruction. The vector number is the menu's row, from 1.
SKIP = {
    1: "D REG 2 + D REG! GO",
    2: "D REG 1 - D REG! GO",  # Back from the odd address to the RETS before it
    3: "D REG 2 + D REG! GO",
    4: "D REG 2 + D REG! GO",
    5: "F REG FEFF AND F REG! D REG 2 + D REG! GO",  # Out of protected mode too
}


def input_script(fault):
    """Port 1: down to the fault's row, then A."""
    path = os.path.join(OUT, f"fault{fault}.input")
    frame = FRAMES_TO_MENU
    lines = ["0 000"]
    for button in ["400"] * (fault - 1) + ["080"]:
        lines += [f"{frame} {button}", f"{frame + FRAMES_BETWEEN_PRESSES // 2} 000"]
        frame += FRAMES_BETWEEN_PRESSES
    with open(path, "w") as file:
        file.write("\n".join(lines) + "\n")
    return path


def release_command(simulator, rom, fault, frames):
    return (
        simulator
        + ["--rom", rom, "--cartridge", os.path.join(HERE, "crash-menu.bin")]
        + ["--optional-coprocessors", "dma,math", "--enable-audio", "--headless-video"]
        + ["--input-script", input_script(fault), "--frames", str(frames)]
    )


def check_rom_bug(simulator, rom, fault):
    """The release build, which should end in one double fault after another."""
    run = subprocess.run(
        release_command(simulator, rom, fault, ROM_BUG_FRAMES),
        check=True,
        capture_output=True,
        timeout=TIMEOUT_SECONDS,
    )
    if b"Double fault! [SegmentOverflow]" not in run.stderr:
        sys.exit(
            f"crash-menu: fault {fault} no longer double faults. If the ROM is fixed, take it out of "
            "ROM_BUGS and run check.py again with --update"
        )


def check_release(simulator, rom, fault):
    """Returns the SHA-256 of the last picture."""
    frames = os.path.join(OUT, f"release{fault}")
    registers = os.path.join(OUT, f"release{fault}.register-dump")
    os.makedirs(frames)
    subprocess.run(
        release_command(simulator, rom, fault, RELEASE_FRAMES)
        + ["--frame-dump", frames, "--frame-every", str(RELEASE_FRAMES - 1)]
        + ["--register-dump-file", registers],
        check=True,
        stdout=subprocess.DEVNULL,
        timeout=TIMEOUT_SECONDS,
    )
    with open(registers) as file:
        dump = file.read()
    if not re.search(r"\bph: 0x20,", dump):
        sys.exit(f"crash-menu: fault {fault}: the program did not halt in the ROM (see {registers})")
    last = sorted(os.listdir(frames))[-1]
    with open(os.path.join(frames, last), "rb") as file:
        return hashlib.sha256(file.read()).hexdigest()


class Serial:
    """The simulator's standard input and output, as the far end of serial channel A."""

    def __init__(self, process):
        self.process = process
        self.received = ""

    def expect(self, pattern):
        deadline = time.monotonic() + TIMEOUT_SECONDS
        while True:
            found = re.search(pattern, self.received)
            if found:
                self.received = self.received[found.end() :]
                return found
            left = deadline - time.monotonic()
            ready = left > 0 and select.select([self.process.stdout], [], [], left)[0]
            data = os.read(self.process.stdout.fileno(), 4096) if ready else b""
            if not data:
                sys.exit(f"crash-menu: no {pattern!r} on the serial channel, only {self.received!r}")
            self.received += data.decode("ascii", "replace")

    def send(self, text):
        self.process.stdin.write(text.encode("ascii"))
        self.process.stdin.flush()


def check_debug(simulator, rom, fault, line, answer):
    """Causes a fault, types `line` at the monitor and waits for the program to say `answer`."""
    process = subprocess.Popen(
        simulator
        + ["--rom", rom, "--cartridge", os.path.join(HERE, "crash-menu-debug.bin")]
        + ["--optional-coprocessors", "dma,math", "--enable-audio", "--headless-video"]
        + ["--input-script", input_script(fault), "--serial-a", "stdio"],
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
    )
    try:
        serial = Serial(process)
        serial.expect(r"SIRCLE MONITOR")
        serial.send("\n")  # The first character picks the channel
        serial.expect(rf"FAULT {fault} AT 0040[0-9A-F]{{4}}")
        serial.expect(r"sr=[0-9A-F]{4}")  # The last of the registers
        serial.send(line + "\n")
        serial.expect(rf"{answer} {fault}\r")
    finally:
        process.kill()
        process.wait()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--rom", required=True)
    which = parser.add_mutually_exclusive_group()
    which.add_argument("--quick", action="store_true", help="one fault each way, and the ROM bugs")
    which.add_argument("--update", action="store_true", help="rewrite the expected screens")
    parser.add_argument("simulator", nargs="+")
    args = parser.parse_args()

    shutil.rmtree(OUT, ignore_errors=True)
    os.makedirs(OUT)

    screens = ""
    for fault, skip in SKIP.items():
        if args.quick and fault != 1 and fault not in ROM_BUGS:
            continue
        if fault in ROM_BUGS:
            check_rom_bug(args.simulator, args.rom, fault)
            print(f"crash-menu: fault {fault}: KNOWN ROM BUG, double faults (see README.md)")
            continue
        screens += f"{check_release(args.simulator, args.rom, fault)}  fault {fault}\n"
        check_debug(args.simulator, args.rom, fault, skip, "SKIPPED")
        check_debug(args.simulator, args.rom, fault, RECOVER, "RECOVERED")
        print(f"crash-menu: fault {fault}: error screen, skipped, recovered")

    if args.update:
        with open(EXPECTED, "w") as file:
            file.write(screens)
        return
    with open(EXPECTED) as file:
        expected = file.read().splitlines(keepends=True)
        if args.quick:
            expected = [line for line in expected if line.endswith(" fault 1\n")]
        if "".join(expected) != screens:
            sys.exit(
                f"crash-menu: the error screens differ from {EXPECTED}. Look at the pictures in {OUT}; "
                "if they are right, run check.py again with --update"
            )


if __name__ == "__main__":
    main()
