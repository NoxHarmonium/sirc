# SIRC Tiledit

Makes SIRCLE graphics data from images: a command line tool for builds and a
Qt editor. Both use the same conversion code.

## Command line

```shell
sirc-tiledit generate tiles level1.png:world level2.png:world hud.png:text:4 -o art.sasm
```

This writes `art.sasm` (tiles, a tilemap for each image and the palettes) and
`art.sinc` (constants, all starting `$ART_`). Run `sirc-tiledit generate tiles --help` for the options.

Each image is given as `image.png[:palette[:size]]`. The palette is `main` and
its size 16 colours unless given. One colour of each palette is transparent, so a
palette of 16 holds 15.

- Images are not rescaled. Width and height must be multiples of 8, up to 256.
- A pixel is opaque or fully transparent (alpha). Anything between is an error.
- Too many colours for a palette is an error unless `--reduce-colours` is given.
- Palette size is a setting of a background layer, so images shown together on
  one layer need palettes of the same size.

| Label in the `.sasm` file | Loaded to |
| --- | --- |
| `<output>_tiles` | The layer's tile data address, plus 16 words for each tile before `--first-tile` |
| `<image>_map` | The layer's tilemap address (32 by 32 entries) |
| `<output>_palettes_<size>` | The palette, at the layer's palette offset |

## Building

I've been using Qt Creator to work on this project
but it should be able to work in other IDEs that
support clangd (although you wouldn't get the
UI editor)

```
$ meson setup build            # -Dgui=disabled builds without Qt

$ cd build
$ meson compile
$ meson test

# You need to compile before these steps, otherwise the qt generated headers won't be there
$ ninja clang-tidy
$ ninja clang-format-check
```

If you have the libsirc libraries at third-party/libsirc/lib
(recommended during development), you'll need to make sure you're
setting the library search path at runtime.

E.g. on MacOS

```shell
DYLD_LIBRARY_PATH=./third-party/libsirc/lib/ ./build/sirc-tiledit-gui
```

or Linux

```shell
LD_LIBRARY_PATH=./third-party/libsirc/lib/ ./build/sirc-tiledit-gui
```

If you're not actively working on both libsirc (sirc-vm) and this project
at the same time, you can probably install libsirc into your system library
directories to avoid having to do this.

## IDE Setup

### CLion

The Meson project type should automatically detect all targets.

The targets will be under "Native Application". I can't seem to get tests to run via the Catch2 target,
you currently just to have to run the generated target.

The "sirc-tiledit-gui" target is the main application.
The targets prefixed with "test_" will run the test suites.
The "benchmark" target will run the benchmarks.
The other targets are shared libraries and will just error out if you try to run them.

You'll have to edit some of them to add the DYLD_LIBRARY_PATH/LD_LIBRARY_PATH environment variables (see above)
The library path is relative to the target so for example:

sirc-tiledit-gui will need:

`DYLD_LIBRARY_PATH=../third-party/libsirc/lib/;LD_LIBRARY_PATH=../third-party/libsirc/lib/`

but test_tilegen will need:

`DYLD_LIBRARY_PATH=../../../../third-party/libsirc/lib/;LD_LIBRARY_PATH=../../../../third-party/libsirc/lib/`

# Roadmap

- [x] Get a boilerplate QT app running
- [x] Get some quantization working to reduce palette size for tile data
- [x] Export tile data as assembly files for import into projects
- [ ] Manage tilemap data
- [ ] Manage sprite data
