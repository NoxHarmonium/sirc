# demo-scene

Nine scenes that exercise the SIRCLE's video chip (SIRCADA), sound chip (SIRCAS) and processor (SIRC-1), and load
the simulator for benchmarking. It is also a starting point for a program of your own: `lib.sasm` holds general
routines, most of which call the system ROM.

## Running

| Command | What it does |
| --- | --- |
| `make play` | Runs in a window with sound |
| `make check` | A short run with no window as an NTSC console, then briefly as a PAL one; fails if either faults |
| `make song SONG=path.erence` | Puts an edited ERENCE song into the night scene |
| `make iso` | Puts an edit of `iso.erence` into the towers, swarm and shadows scenes |
| `make swell` | Puts an edit of `swell.erence` into the sunrise scene |
| `make bench` | Times the simulator on the ray tracer, in frames a second (a console draws 60.1) |

The scenes change by themselves. **A** (the Z key) goes to the next one, **Start** (Enter) quits, and holding **B** (X) in
the ray tracer shortens the sound chip's tick until it overruns. The screen is black for about two seconds at
start-up while tiles and maps are made.

The program needs both optional coprocessors, DMA and maths (`--optional-coprocessors dma,math`), as the SIRCLE's
processor has.

## The system ROM

The demo starts through the SIRCLE system ROM, as a game would. A released image is in `roms/`, which is used unless
another is given. It needs release 0.2.0 or later:

```sh
make play SYSTEM_ROM=path/to/rom.bin    # default: ../../roms/system-rom.bin
```

- The ROM checks the cartridge header (at `0x0200`, with a CRC that `header.py` fills in), shows its logo and plays
  its jingle, then jumps to `main`. That takes about six seconds.
- `lib.sasm` calls the ROM to copy, fill, initialise the video and sound chips, read the pads and make random numbers.
  The terrain and swarm therefore differ a little from the version without the ROM. `music.sasm` loads a song's
  registers with it, and `sound.sasm` uses it to silence the chip.
- `lib_sine` and its table stay in the cartridge. The ROM's `MATH_SIN` takes 16-bit angles and returns 16-bit values,
  and the ocean scene indexes the 8-bit table directly.
- Frame counting and the line and sound interrupts stay in the cartridge, which puts its three vectors into working
  memory.
- Faults show the ROM's fault screen instead of stopping the simulator.
- The top of working memory, from `0xF000`, is the ROM's, so the stack starts below it.

## What each scene tests

All scenes share the bouncing title (tiles rewritten by DMA every frame), the brightness fades between scenes, and
DMA copies in vertical blanking.

| Scene | Video mode | What it exercises | Sound |
| --- | --- | --- | --- |
| Towers | 2 (isometric) | Two isometric layers and the status layer; a line interrupt on every line that changes a palette offset (the ripple) and draws one tower at a time on the second layer | A song from ERENCE on the chip's sequencers, with a synthesized choir sample, which plays on through the next two scenes |
| Swarm | 2 | 128 sprites, in a ball that swells and shrinks, in front of and behind a layer; **2-bit isometric tiles** (clouds) and a **2-bit status layer** (title) | The towers' song |
| Shadows | 2 | **Sprite shadows**: 64 spheres and their shadows, which fall on both isometric layers | The towers' song |
| Sunrise | 3 (two orthogonal over one isometric) | Isometric **darken and lighten** bits; a line interrupt that scrolls single lines (the water); sprite shadows that darken only the ground; palette fades through 16 stages of dawn; a picture moved by copying tiles | A swell from ERENCE: five saws that slide from a clash into a chord (**portamento**). Gull cries on the **effect channels**, over filtered noise for the sea, its volume following the tide |
| Night | 1 (four orthogonal) | All four backgrounds; **2-bit orthogonal tiles**; animation by changing a tile data address; **vertically flipped tiles** (reflections); maps two screens wide; backdrop colour changes (lightning) | A song from ERENCE on the chip's sequencers, over steady filtered noise for the rain |
| Ray tracer | 1, then 2 lower down | **Changing mode part way down the screen**; the **maths coprocessor**; a processor that never idles; the 32-sprites-a-line limit and its overflow flag (its sprites move every other frame); the **current line register** | The chip's worst case: six sequencers at eight instructions a tick, a modulator, the filter, both effect channels, and the overrun flag. Voice 4 takes turns at three short sequences, each started by the **sequence-end interrupt** (`IRQ3`) after the last |
| Ocean | 1 | **16 by 16 background tiles**; a map **two screens tall**; **8 by 8 sprites**; sprites **flipped both ways**; a line interrupt every eight lines for a depth gradient | A song from ERENCE, which fades out as the scene ends, after 20 seconds. Its samples are made by `sounds.py` |
| Quake | 2 | A second isometric layer **offset to raise ground**, its offset changing while the screen scrolls; cliff and crack tiles rewritten by DMA; tree sprites **behind the raised layer and in front of it**; **up to 128 sprites**, among them birds that scatter after the quake; video memory borrowed from other scenes and reloaded; **terrain made by SIRCULATE**, and a village it cut from one picture, stamped on the map | A song from ERENCE, played once through (32 seconds) as the quake builds and settles, over a rumble: the rain's noise, two octaves down |
| Board | 1 | A picture of the console's board **waving like a flag, rotating and zooming**, drawn by the processor at 128 by 112 dots and about six pictures a second; every line shown twice by a line interrupt; three 65,536-word textures on the end of the cartridge (which needs `python3` to build); video memory borrowed and put back | none |

In the ray tracer the two squares in the top right are warnings: the right one lights when a line has had too many
sprites, the left one when the sound chip has missed a tick. The two numbers in the top left are screen lines read from
the chip: the top one is where the mode changes (143), and the bottom one is where that frame's work in vertical
blanking ended. The blank runs from line 240 to line 261, so a bottom number below 240 means it ran over.

## Not covered yet

- Music in the board. The sea and the rain use one voice (voice 5), which a song must leave free.
- Software exceptions, protected mode, and the processor's faults (the program only stops on one).
- The filter's high-pass and band-pass outputs, and modulating pitch or volume.
- How fast the scenes run and how they look on a PAL console.
- The serial ports and a second controller.

## Files

| File | Contents |
| --- | --- |
| `demo.sasm` | Start-up, scene switching, titles, and the towers, swarm and shadows scenes |
| `sunrise.sasm`, `night.sasm`, `ray.sasm`, `ocean.sasm` | The other scenes, one each |
| `iso.erence`, `choir.py` | The first three scenes' song, and the script that makes its choir. `iso.sasm` is made from them |
| `sound.sasm` | The ray tracer's sound chip load |
| `quake.sasm`, `quake.py`, `quake-art/` | The earthquake, what draws its art, and the manifest by which SIRCULATE turns the terrain and village into tiles (the build does both)  |
| `water.erence`, `quake.erence`, `sounds.py` | The ocean's and the earthquake's songs and the script that makes their samples; `make water` and `make quake-song` export them to `water.sasm` and `quake_song.sasm` |
| `segments.py` | Fails the build if data that must not straddles a 64K-word segment |
| `ambient.sasm` | The sea and rain noise |
| `music.sasm`, `music.py` | The player for the two songs and the gulls, and what makes a song's data from an ERENCE export |
| `pcb.sasm`, `pcb.py`, `pcb_art.sasm`, `pcb-*.png` | The board's scene: the program, the script that makes its camera path, tile loop and textures, what the script made, and the pictures |
| `city.sasm` | The night's song |
| `swell.erence`, `swell.sasm` | The sunrise's swell, and its data |
| `gull.py`, `gull.sasm` | Synthesises the gull's cry, and the cry |
| `ride.py` | Synthesises the song's ride cymbal |
| `hardware.sinc`, `shared.sinc` | The registers, and the constants the files share |
| `../common/rom.sinc` | Where the system ROM's routines are in its jump table |
| `lib.sasm` | General routines, most of them calls into the system ROM: copying, set-up, controllers, sine, random numbers |
| `header.py` | Fills in the cartridge header's check length and CRC |
| `font.sasm` | The title letters, rendered from a font that is not in the repository (see below) |
| `start.input`, `pal.input`, `bench.input` | Controller scripts for `make check` and `make bench` |

The registers and memory map are in `hardware.sinc`, and the constants that more than one file needs are in
`shared.sinc`. A file declares its own constants itself.

## Font

The title letters are from THE JACATRA by Ryal Docallisme (docallisme@gmail.com), which is donationware: free for
personal use. Commercial use needs the author's permission, so `font.sasm` is not covered by the repository's licence.
