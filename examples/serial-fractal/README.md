# serial-fractal

Two SIRCLE consoles, joined by a cable on controller port 2, draw one Mandelbrot set between them.

![Both screens when the picture is done](screenshot.png)

The leader's screen is on the left and the follower's on the right. Rows drawn by the leader are blue and rows
drawn by the follower orange.

## Running

In one terminal:

```sh
make play-listen
```

and in another:

```sh
make play-connect
```

Start the listener first; the other console cannot connect to nothing. To use another port give both `PORT=n`, and
where the listener is on the far end of a tunnel, `HOST=name` for the second (the simulator listens to its own
computer only). `make play` opens both windows at once. **Start** (Enter) quits, once the picture is done.

| Command | What it does |
| --- | --- |
| `make play-listen`, `make play-connect` | One console each, in a window |
| `make play` | Both, from one terminal |
| `make check` | Both with no window; fails unless each ends with the whole, expected picture and both drew some of it and heard the other's last word. First, one console and a stand-in try a tied draw |

The programs start through the released system ROM in `roms/`, or `SYSTEM_ROM=path`. The ROM plays its jingle at
start-up, so the simulator needs `--enable-audio`.

## How it works

Both consoles run the same cartridge.

1. Each sends `H` twice a second until it hears the other. Then each draws a number from how long it has been
   waiting, and the higher one leads. If the numbers tie, both draw again. Each number is sent with its round, so a
   repeat of a tied one cannot be mistaken for the new one.
2. The follower asks for a band (a row of tiles, four dot rows). The leader hands out the next one, and takes one
   itself whenever it has nothing to do, so whichever console is quicker draws more.
3. Every dot row is sent as soon as it is drawn, 64 bytes, two dots a byte, and appears on the other screen.
4. The leader says it has everything, the follower answers, and both stop. One that waits a minute for the other's
   last word says that the other stopped.

| Message | From | Meaning |
| --- | --- | --- |
| `H` | either | Is anyone there? |
| `N` round, hi, lo | either | My number in this round of the draw for leader |
| `A` | follower | Give me a band |
| `W` band | leader | Draw this one |
| `D` row, 64 bytes | either | A finished dot row |
| `F`, `K` | leader, follower | Goodbye |

A console that hears nothing for a minute draws the missing rows itself and says that the other stopped. A minute
is 3600 frames, which passes much sooner with no window.

What it uses:

- **Serial channel B** at 38,400 baud. It has its pins only while `PORT_MODE` has port 2 in serial mode. Received
  characters raise IRQ2, and the handler puts them in a ring that the program empties between dots.
- **ROM routines**: `SER_INIT`, `SER_PUTC`, `SER_POLL`, `MATH_FIXMUL` (16.16, so a dot is up to 96 calls),
  `VID_INIT`, `VID_FILL_MAP`, `TXT_*`, `PAD_*`, `MEM_COPY`
  and `MEM_FILL`. `SER_INIT` also switches port 2 to serial mode.
- **Video**: the picture is one layer of 896 different tiles, kept in working memory and copied a band a frame in
  vertical blanking. A band's palette says who drew it.

`make check` compares only what was drawn, as the timing of a TCP link differs from run to run. So it has no `run`
target, and `check-lazy-equivalence.sh`, which compares bus traces, leaves it out. It builds the simulator at
optimisation level 2, as CI does for every example: two consoles take minutes without it.
