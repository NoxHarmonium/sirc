# dev-cartridge

The 1993 way of working: a cartridge with battery-backed RAM where the ROM would be. Send a program to it over
serial, run it, stop it, patch it in place and carry on.

## Running

```sh
make console
```

The first time, the cartridge (`dev.cart`, or `CART=path`) is made from `stub.sasm`, which only enters the system
ROM's monitor. In a second terminal:

```sh
make send GAME=path/to/game.bin
```

Or talk to the monitor by hand with `nc localhost 4000`, a line at a time.

| To | Do |
| --- | --- |
| Stop the running program | Control-C on channel A. The program needs the `DEBUG` flag in its header |
| Get the monitor at power on | Hold Select, or start with a new cartridge |
| Patch a word | `4E71 400300. !` |
| Patch an instruction | `400300. ASM`, type it, then an empty line |
| Carry on | `GO` |
| Keep the console from writing to the cartridge | add `--write-protect` |

A program loaded here keeps `CHECK_LENGTH` at 0 and `DEBUG` set in its header, or the start-up check refuses it once
it has been patched.

`make send` needs a system ROM whose `LOAD` writes to the cartridge (later than 0.5.0); with an older one the first
record is refused. Patching with `!` and `ASM` works with any ROM. Breakpoints (`BREAK`) are for working memory only.

The cartridge's file is written when the simulator ends by itself (closing the window does), and lost if it is
killed.
