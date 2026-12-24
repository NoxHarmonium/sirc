# Shared parts of the SIRCLE examples

The examples run on SIRCLE's memory map. An example:

- is linked into the cartridge (region 2, `0x40_0000`) together with `boot.sasm`;
- has `.DQ @boot` as its reset vector and a `:main` label for where its program starts;
- is run with `rom.bin` (built from `rom.sasm`), the cartridge, and `--dev-devices`, which puts the
  simulator's debug device in region 7 (`0xE1_0000`). Those that print connect serial channel A to the
  host with `--serial-a stdio`;
- ends by writing to the debug device at `0xE1_0007`, so `ah` is `0x00E1` in its register dump.

`sircle.mk` has the rules; an example's Makefile sets `NAME` (and `EXTRA_OBJECTS` for more source files) and includes it.

`boot.sasm` is the part of the system ROM's start-up routine the examples need. It clears the boot overlay, copies the
512-word vector table from the cartridge to working memory, and clears the registers it used and SR, and jumps to `main` (leaving `a` = main's address). `rom.sasm` is a minimal system
ROM: the real one is not written yet.

Things to remember when moving an example:

- Working memory is one 64K-word segment, repeated in region 0, so a "scratch segment" is just address 0 upward (and the
  vector table is at the bottom of it).
- The program runs from the cartridge, so a jump through a register pair needs the cartridge's high word (`@label.u`, `0x40`).
- Code from the cartridge takes 10 cycles an instruction, against 8 from working memory.

Examples that need more than one writable segment (a scratch area, a test runner's storage, a stack) get them with
`--segment label:address:size` in region 7, after the debug device (`0xE1_0000`): `0xE2_0000`
upward. Working memory is only one segment, so these cannot be separate segments of it.

The program counter does not carry from one segment into the next, so a file that ends near the end of a 64K-word segment
(`faults` puts a trampoline at `0xFFF0`) is padded to the end of the segment, and the boot code the linker appends starts
a segment of its own. Otherwise the boot code's instructions run on into the start of the program's segment.
