#!/usr/bin/env python3
"""Runs two simulators with their serial channel B joined over TCP on this computer.

    run.py --check VM [ARGS...]     no windows; fails unless both drew the same, right picture, and a
                                    repeated number from a tied draw does not choose the leader
    run.py --windows VM [ARGS...]   a window each; Enter in a window quits that console

VM [ARGS...] is the simulator's command with everything both consoles share.
"""

import hashlib
import re
import socket
import struct
import subprocess
import sys
import tempfile
import time
from pathlib import Path

# Wall-clock seconds. A console that loses the other finishes by itself, but one that never hears from
# it waits for ever. CI's simulator is slow: start-up alone can take more than half a minute there.
TIMEOUT = 600  # For both consoles to draw the picture
REPLY_TIMEOUT = 180  # For a console to send what a stand-in partner waits for

# Word addresses in working memory, as in serial-fractal.sasm
ROLE, ROWS_HAD, ALONE, GOODBYE, BAND_OWNER, PICTURE = 0x0203, 0x020B, 0x020C, 0x020D, 0x0240, 0x4000
BANDS, DOT_ROWS, PICTURE_WORDS = 28, 112, 0x3800


def free_port():
    with socket.socket() as probe:
        probe.bind(("127.0.0.1", 0))
        return probe.getsockname()[1]


def start(command, end, extra, log):
    return subprocess.Popen(command + ["--serial-b", end] + extra, stdout=log, stderr=log)


def listening(port):
    """Whether something has the port. Connecting to find out would use up the connection."""
    with socket.socket() as probe:
        try:
            probe.bind(("127.0.0.1", port))
        except OSError:
            return True
    return False


def wait_listening(console, port):
    """Until the console has its port, or has ended. One that takes a minute is stopped."""
    deadline = time.monotonic() + 60
    while not listening(port) and console.poll() is None:
        if time.monotonic() > deadline:
            console.kill()
            break
        time.sleep(0.1)


def start_both(command, extras, logs):
    """The listener, then the other once it can connect."""
    port = free_port()
    listener = start(command, f"tcp:{port}", extras[0], logs[0])
    wait_listening(listener, port)
    # If the listener never got that far, the other is refused, which the caller reports
    return listener, start(command, f"tcp-connect:127.0.0.1:{port}", extras[1], logs[1])


def wait_for(consoles, timeout):
    """Waits for both to end. One that fails, or running too long, stops the other."""
    deadline = None if timeout is None else time.monotonic() + timeout
    try:
        while any(console.poll() is None for console in consoles):
            if any(console.poll() not in (None, 0) for console in consoles):
                return False
            if deadline is not None and time.monotonic() > deadline:
                print(f"serial-fractal: still running after {timeout} seconds")
                return False
            time.sleep(0.1)
        return all(console.returncode == 0 for console in consoles)
    finally:
        for console in consoles:
            if console.poll() is None:
                console.kill()
                console.wait()


def read_result(directory):
    ram = (directory / "ram").read_bytes()
    words = struct.unpack(f">{len(ram) // 2}H", ram)
    return {
        "role": words[ROLE],
        "rows": words[ROWS_HAD],
        "alone": words[ALONE],
        "goodbye": words[GOODBYE],
        "owners": words[BAND_OWNER : BAND_OWNER + BANDS],
        "picture": ram[PICTURE * 2 : (PICTURE + PICTURE_WORDS) * 2],
        "finished": "r7: 0x1," in (directory / "registers").read_text(),
    }


def problems(results, expected):
    for name, result in zip(("listener", "connector"), results):
        if not result["finished"]:
            yield f"the {name} faulted or did not finish"
        if result["rows"] != DOT_ROWS:
            yield f"the {name} has {result['rows']} of {DOT_ROWS} rows"
        if result["alone"]:
            yield f"the {name} gave up on the other console"
        if not result["goodbye"]:
            yield f"the {name} never heard the other's last word"
    if sorted(result["role"] for result in results) != [1, 2]:
        yield "there is not one leader and one follower"
    if results[0]["owners"] != results[1]["owners"]:
        yield "they disagree about who drew what"
    if set(results[0]["owners"]) != {1, 2}:
        yield "one console drew everything"
    if results[0]["picture"] != results[1]["picture"]:
        yield "their pictures differ"
    digest = hashlib.sha256(results[0]["picture"]).hexdigest()
    if digest != expected:
        yield f"the picture is not the expected one (SHA-256 {digest})"


def read_until(link, pattern, repeat=b""):
    """Reads until the pattern turns up, sending `repeat` meanwhile. Gives up after REPLY_TIMEOUT."""
    deadline = time.monotonic() + REPLY_TIMEOUT
    seen = b""
    link.settimeout(0.2)
    while time.monotonic() < deadline:
        link.sendall(repeat)
        time.sleep(0.1)
        try:
            chunk = link.recv(4096)
            if not chunk:
                break
            seen += chunk
        except socket.timeout:
            pass
        match = re.search(pattern, seen, re.DOTALL)
        if match:
            return match
    raise OSError(f"the console never sent {pattern!r}")


def replay_tie(link):
    """Stands in for the other console: ties the draw, then says the tied number again."""
    tied = b"N\x00" + read_until(link, rb"N\x00(..)", repeat=b"H")[1]
    link.sendall(tied)
    read_until(link, rb"N\x01..")  # A new number, for round 1
    link.sendall(tied)
    # Let what was already on its way arrive. Only a console with no leader yet still says 'H'.
    end = time.monotonic() + 1
    while time.monotonic() < end:
        try:
            link.recv(4096)
        except socket.timeout:
            pass
    read_until(link, rb"H")
    link.sendall(b"N\x01\xff\xff")  # Higher than the console's, so it follows, and asks for work
    read_until(link, rb"A")


def election_problem(command):
    """Two real consoles hardly ever tie, so the draw is tried with one and a stand-in."""
    port = free_port()
    with tempfile.TemporaryFile("w+", errors="replace") as log:
        console = start(command, f"tcp:{port}", [], log)
        try:
            wait_listening(console, port)
            with socket.create_connection(("127.0.0.1", port), timeout=30) as link:
                replay_tie(link)
            return None
        except OSError as error:
            log.seek(0)
            print(log.read()[-2000:])
            return f"after a tied draw, {error}"
        finally:
            console.kill()
            console.wait()


def show(logs):
    """The end of what each console wrote."""
    for name, log in zip(("listener", "connector"), logs):
        log.seek(0)
        print(f"--- {name} ---")
        print(log.read()[-2000:])


def play(command):
    logs = [tempfile.TemporaryFile("w+", errors="replace") for _ in range(2)]
    # Quitting one console leaves the other to finish by itself; one that fails stops both
    if wait_for(start_both(command, [[], []], logs), None):
        return 0
    show(logs)
    print("serial-fractal: a simulator failed")
    return 1


def check(command):
    problem = election_problem(command)
    if problem:
        print(f"serial-fractal: {problem}")
        return 1
    expected = Path("serial-fractal.expected").read_text().split()[0]
    with tempfile.TemporaryDirectory() as temporary:
        directories = [Path(temporary) / name for name in ("listener", "connector")]
        extras = []
        for directory in directories:
            directory.mkdir()
            extras.append(
                ["--register-dump-file", str(directory / "registers")]
                + ["--dump-segment", f"WORKING_MEMORY:{directory / 'ram'}"]
            )
        logs = [open(directory / "log", "w+") for directory in directories]
        ran = wait_for(start_both(command, extras, logs), TIMEOUT)
        if ran:
            results = [read_result(directory) for directory in directories]
            found = list(problems(results, expected))
        else:
            found = ["a simulator failed"]
        if found:
            show(logs)
        for log in logs:
            log.close()
    for problem in found:
        print(f"serial-fractal: {problem}")
    return 1 if found else 0


def main():
    mode, command = sys.argv[1], sys.argv[2:]
    if mode == "--check":
        return check(command)
    if mode == "--windows":
        return play(command)
    print(__doc__)
    return 2


if __name__ == "__main__":
    sys.exit(main())
