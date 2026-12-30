# Running programs: the `assembler`, `linker` and `sirc_vm` command lines

The manuals describe a period toolchain (an assembler and a linker) and leave out how a host runs the result. This file
is the reference for the modern tools in this repository, which do not have to match the manuals' toolchain chapter
exactly. For how the simulator is built, see [ARCHITECTURE.md](ARCHITECTURE.md).

Use `--no-default-features` on all three unless you need the video window.

## Assembling and linking

```sh
assembler --input-file prog.sasm --output-file prog.o
linker --segment-offset <N> --output-file prog.bin prog.o [more.o ...]
```

`--segment-offset` is a decimal word address added to every label. Link to the address the program runs from:

| Runs from | `--segment-offset` | Address |
| --- | --- | --- |
| Cartridge | `4194304` | `0x40_0000` (up to 4 MiB) |
| System ROM | `2097152` | `0x20_0000` |
| Working memory | `0` | `0x00_0000` |

The linker writes `prog.bin` and a debug map `prog.bin.dbg` with the same offset applied, so the debug adapter reports
source lines for the addresses the CPU runs at.

## Running

```sh
sirc_vm [--rom FILE] [--cartridge FILE] [--dev-devices] [--segment LABEL:ADDRESS:LENGTH]...
        [--preload-segment LABEL:FILE]... [--dump-segment LABEL:FILE]... [--register-dump-file FILE]
```

`sirc_vm` builds the SIRCLE machine from its options and starts the CPU through the reset vector. It needs a
`--rom` or a `--cartridge`, because something has to answer the reset vector, and refuses to start without one.

| Option | Meaning |
| --- | --- |
| `-c`, `--cartridge FILE` | Cartridge image in region 2. While the boot overlay is set it also answers in region 0 (unless there is a ROM). |
| `--rom FILE` | System ROM image in region 1. It answers in region 0 while the overlay is set, and a CPU write to it clears the overlay. |
| `--dev-devices` | Maps the debug device (`0xE1_0000`) in region 7. |
| `-s`, `--segment LABEL:ADDRESS:LENGTH` | Extra RAM in region 7, in hexadecimal words. Repeatable. Labels must be unique and not a name already used. |
| `--preload-segment LABEL:FILE` | Loads a file into `WORKING_MEMORY` or a `--segment` before the first clock. It must fit. |
| `--dump-segment LABEL:FILE` | Writes the same kind of segment to a file when the simulation ends. |
| `-r`, `--register-dump-file FILE` | Writes the final registers when the simulation ends. This is how the examples check their results. |
| `-e`, `--enable-video` | Maps the video device in region 3 (needs the `video` feature). The keyboard and any gamepads are the controllers (see [Controllers](#controllers)). On Linux, building it needs the udev headers (`libudev-dev`). |
| `--headless-video` | Maps the video device with no window, so that a run can be repeated exactly (needs the `video` feature). Not with `--enable-video`, `--pad1` or `--pad2`. A controller is in port 1 from the start. The four options below need it. |
| `--frames N` | Stops after `N` frames. |
| `--input-script FILE` | Replays controller 1: a line `FRAME SWITCHES` for each change, the switches in hexadecimal as for `--pad1`, frames going up. `#` starts a comment. |
| `--frame-dump DIR` | Saves pictures into `DIR` as PPM files. Refused if one of them there is a file the VM reads. |
| `--frame-every N` | How many frames apart the pictures are. Default 60. |
| `--enable-audio` | Maps SIRCAS, the sound chip, in region 4 at `0x0080_0000`: registers at offsets `0x0000` to `0x7FFF`, a window onto its memory at `0x8000` to `0xFFFF`. |
| `--audio-wav FILE` | Writes what SIRCAS plays to a WAV file: 16-bit stereo at the chip's sample rate (31,960 Hz for NTSC). Needs `--enable-audio`. An existing file is left alone until the first sample is written, and the file cannot be one the VM reads (`--rom`, `--cartridge`, `--preload-segment`, `--input-script`). |
| `--play-audio` | Plays what SIRCAS makes on the default sound output, through `cpal` (needs the `video` feature). Needs `--enable-audio` and `--enable-video`: the window holds the simulation to the console's speed. On Linux, building it needs the ALSA headers (`libasound2-dev`). |
| `--serial-a END`, `--serial-b END` | What a serial channel is connected to (see [Serial channels](#serial-channels)). With neither, nothing is. |
| `-d`, `--debug` | Starts the debug adapter. |
| `--region ntsc\|pal` | The television standard: oscillator and lines in a frame. Default `ntsc`. |
| `--optional-coprocessors LIST` | `dma`, `math`, `dma,math` or `none` (see [README.md](README.md)). |
| `-v`, `-q` | More or less logging. |

A system ROM image is limited to one 64K-word segment (128 KB). A cartridge fills its region, so its image can be up to 2M words (4 MiB) and does not repeat. A write to either is ignored without `BPER`.
Working memory is always mapped. A cycle to a region with nothing in it signals `BERR`.

`--force-eager`, `--trace-dir`, `--trace-full` and `--preload-stdin` are for comparing runs; see
[ARCHITECTURE.md](ARCHITECTURE.md) and `examples/check-lazy-equivalence.sh`.

## In a browser

`frontends/frontend-web` is the console as a web page: picture, sound, the keyboard and gamepads. It needs
the `wasm32-unknown-unknown` target (`rustup target add wasm32-unknown-unknown`) and Python, which builds
the demo scene and serves the page.

```bash
make -C frontends/frontend-web serve
```

Then open <http://localhost:8000>. The page comes with the released system ROM from `roms/`, and offers the
demo scene, the diagnostics, no cartridge or a file of your own. `ROM=path` replaces the system ROM and
`CARTRIDGE=path` adds one more cartridge to the list, both relative to `frontends/frontend-web`. The keys
and gamepad buttons are those of the window (see [Controllers](#controllers)). A gamepad the browser
does not know the layout of may have its buttons in other places. It serves this computer only.

## Serial channels

SIRCULAR's channels A and B can each be connected to one of these. Channel B has its line only while the
program has port 2 in serial mode.

| `END` | The other end of the line |
| --- | --- |
| `stdio` | Standard input and output. Only one channel can have it. |
| `loopback` | The channel's own receiver. |
| `tcp:PORT` | Listens on that port of this computer. Connect with `nc localhost PORT`; `telnet` works for text. |
| `tcp-connect:HOST:PORT` | Connects there, for example to another `sirc_vm` that is listening, as two consoles joined by a cable. |

Characters cross at the program's baud rate. Input from `stdio` and TCP is held until the program has the
receiver enabled and request to send set, so piped text is not lost before the program is ready. A program that
reads too slowly still overruns.

Output never holds up the simulation. Up to 64 KiB waits for a reader that has stopped, and what comes after is
lost. At the end of a run, `sirc_vm` gives the reader two seconds to take what is left. A TCP client that closes
only its sending side still receives, until another client connects.

## The development devices

`--dev-devices` adds a device that the SIRCLE hardware does not have. Examples use it to report results. To
print and read text, programs use the [serial channels](#serial-channels).

- **Debug device**, at `0xE1_0000`:
  - Word `0x7`, the exit register: storing `1` stops the simulation. Other values and reads do nothing. The register dump is
    written first, and the host exit status is zero, so a test must inspect the dump, not the status.
  - Word `0x8`, the held interrupt lines: bits 0 to 3 hold IRQ1 to IRQ4 asserted. A reset clears them.

A program stores to the exit register with ordinary instructions (`ah` = `0x00E1`, `al` = `0x0007`, then `STOR (a), r7`
with `r7` = 1), which clobbers those registers and `r7`. See [examples/common/README.md](../examples/common/README.md)
for the shared start-up code and Makefile rules the examples use.

## Controllers

With `--enable-video` the window's keyboard is controller 1, together with the first gamepad. A second
gamepad is controller 2, and with none that port is empty. Input reaches the console once a frame.

| Pad | Keyboard | Gamepad |
| --- | --- | --- |
| Up, Down, Left, Right | Arrow keys | Direction pad or left stick |
| A, B, C, D | Z, X, C, V | South, east, west, north buttons |
| Y, X (the grips) | A, S | Left and right shoulder buttons |
| Select, Start | Right Shift, Enter | Select, Start |

Escape closes the window.

Without a window, `--pad1 <SWITCHES>` and `--pad2 <SWITCHES>` plug a pad into a port and hold those switches
down for the whole run. The value is the hexadecimal switch bits of the frame (`800` Up to `001` X). See
[controller-read](../examples/controller-read/README.md).
