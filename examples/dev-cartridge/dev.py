#!/usr/bin/env python3
"""The host's end of the development cartridge: talks to the monitor on serial channel A over TCP.

    dev.py send GAME.bin [--run] [--port N]   loads a linked cartridge image with the monitor's LOAD
    dev.py check VM [ARGS...]                 patches a new cartridge and fails unless it is kept

The console must be at the monitor's prompt, and its simulator started with `--serial-a tcp:N`.
"""

import argparse
import socket
import subprocess
import sys
import tempfile
import time
from pathlib import Path

CARTRIDGE = 0x400000  # The bus address of the cartridge's first word
CARTRIDGE_BYTES = 0x100000
ENTRY = 0x0204 * 2  # Byte offset of the header's entry address
RECORD_WORDS = 32  # A power of two, so that no record crosses a 64K segment


def record(kind, address, data=b""):
    """An S-record. The address counts words, not bytes."""
    body = bytes([4 + len(data) + 1]) + address.to_bytes(4, "big") + data
    return f"S{kind}{body.hex().upper()}{0xFF - sum(body) % 256:02X}"


class Monitor:
    def __init__(self, port, timeout=60):
        deadline = time.monotonic() + timeout
        while True:
            try:
                self.line = socket.create_connection(("127.0.0.1", port), timeout=5)
                return
            except OSError:
                if time.monotonic() > deadline:
                    raise
                time.sleep(0.1)

    def send(self, line, *endings, timeout=30):
        """Sends a line and reads until the reply holds one of the endings."""
        self.line.sendall(f"{line}\r".encode())
        got, deadline = "", time.monotonic() + timeout
        self.line.settimeout(0.2)
        while not any(ending in got for ending in endings):
            if time.monotonic() > deadline:
                raise OSError(f"no {' or '.join(endings)!r} after {line[:20]!r}, only {got!r}")
            try:
                chunk = self.line.recv(4096)
            except socket.timeout:
                continue
            if not chunk:
                raise OSError("the console closed the line")
            got += chunk.decode("latin-1")
        return got


def send(path, port, run):
    image = Path(path).read_bytes()
    if len(image) % 2 or len(image) > CARTRIDGE_BYTES:
        sys.exit(f"{path} is not a cartridge image of up to {CARTRIDGE_BYTES} bytes")
    monitor = Monitor(port)
    monitor.send("", " ok")  # The first key picks the channel
    monitor.send("LOAD", "\n")
    size = RECORD_WORDS * 2
    for offset in range(0, len(image), size):
        line = record(3, CARTRIDGE + offset // 2, image[offset : offset + size])
        for _ in range(3):
            if "?" not in monitor.send(line, ".", "?"):
                break
        else:
            monitor.send(record(7, 0), " ok")
            sys.exit(
                f"the monitor refused the words at 0x{CARTRIDGE + offset // 2:06X}: is the write "
                "protect switch set, or the system ROM too old to load a cartridge?"
            )
        print(f"\r{min(offset + size, len(image))} of {len(image)} bytes", end="", flush=True)
    entry = int.from_bytes(image[ENTRY : ENTRY + 4], "big")
    monitor.send(record(7, entry), " ok")
    print(f"\nloaded; the program starts at 0x{entry:06X}")
    if run:
        monitor.line.sendall(b"JUMP\r")


def check(command):
    """A word patched from the monitor is in the cartridge's file when the console is off."""
    with tempfile.TemporaryDirectory() as temporary, socket.socket() as probe:
        probe.bind(("127.0.0.1", 0))
        port = probe.getsockname()[1]
        probe.close()
        cartridge = Path(temporary) / "dev.cart"
        console = subprocess.Popen(
            command + ["--dev-cartridge", str(cartridge), "--serial-a", f"tcp:{port}"]
        )
        try:
            monitor = Monitor(port, timeout=600)
            # The stub enters the monitor after the start-up animation, which says so by itself
            monitor.send("", " ok", timeout=600)
            monitor.send("BEEF 400300. !", " ok")
            monitor.line.sendall(b"1 E10007. !\r")  # The simulator's debug device: stop
            if console.wait(timeout=60):
                sys.exit("dev-cartridge: the simulator failed")
        finally:
            if console.poll() is None:
                console.kill()
                console.wait()
        word = cartridge.read_bytes()[0x300 * 2 : 0x300 * 2 + 2]
    if word != b"\xbe\xef":
        sys.exit(f"dev-cartridge: the patched word is {word.hex()}, not beef")
    print("dev-cartridge: the patch was kept")


def main():
    if sys.argv[1:2] == ["check"]:
        return check(sys.argv[2:])
    parser = argparse.ArgumentParser(description="Load a program into the development cartridge.")
    parser.add_argument("command", choices=["send"])
    parser.add_argument("image")
    parser.add_argument("--port", type=int, default=4000)
    parser.add_argument("--run", action="store_true", help="JUMP to the program once loaded")
    arguments = parser.parse_args()
    return send(arguments.image, arguments.port, arguments.run)


if __name__ == "__main__":
    main()
