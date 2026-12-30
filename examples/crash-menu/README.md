# crash-menu

A menu of ways to crash, started through the SIRCLE system ROM. Up and down pick a fault and **A** (the Z key)
causes it. What happens next depends on the DEBUG flag of the cartridge header (SIRCLE system manual, "Faults and
Debugging"). The Makefile builds the cartridge both ways from the same program. `../faults` tests the processor's
faults without the ROM.

| Row | Fault | Vector | How it is caused |
| --- | --- | --- | --- |
| 1 | Bus fault | 1 | A read from region 6, where there is no device |
| 2 | Alignment fault | 2 | A jump to an odd address |
| 3 | Segment overflow | 3 | An address that runs off the end of its segment, with `SR.A` set. **Broken: see below** |
| 4 | Invalid opcode | 4 | A call to coprocessor 4, which does not exist |
| 5 | Privilege violation | 5 | Writing `ph` in protected mode |

A bus protection fault is not in the list, as no device of the console raises one.

## Trying it by hand

### Debugging off

```sh
make play
```

Pick a fault. The ROM shows its error screen with the vector number and halts. Close the window to leave.

### Debugging on

```sh
make play-debug
```

The terminal you ran it from is serial channel A. Pick a fault in the window. The terminal prints
`SIRCLE MONITOR`: press Enter, and it prints the fault, the address of the faulting instruction and the registers.
Numbers are hexadecimal, and `REG!` takes a value and then a register number: `D` is `pl`, the low word of the
address `GO` resumes at, and `F` is `SR`.

There are two ways back to the menu. The first works for every fault, and restarts the program at `recover`, word
`0x0250` of the cartridge:

```
0 F REG! 250 D REG! GO
```

The second skips the faulting instruction, so the routine that faulted returns to the menu:

| Fault | Type this |
| --- | --- |
| 1, 3, 4 | `D REG 2 + D REG! GO` |
| 2 | `D REG 1 - D REG! GO` (the odd address is one past the `RETS`) |
| 5 | `F REG FEFF AND F REG! D REG 2 + D REG! GO` (leaving protected mode, or the menu cannot call the ROM) |

The menu says which way it got back, and so does the terminal (`SKIPPED 1`, `RECOVERED 1`). The second way only
suits a fault like these, where the program can go on without the instruction. Plain `GO` runs the instruction
again, which faults again.

## Known ROM bug: segment overflow

With the released ROM (0.3.0), row 3 reaches neither the error screen nor the monitor: the CPU double faults for
ever. `SR.A` stays set in a fault handler (CPU architecture reference, "Exception Entry"), and the ROM's handler
reaches its variables, at `0xF000` and up, as negative displacements from 0. Each of those wraps, so each one is
another segment overflow. Clearing bit 14 of `SR` at the start of the fault handler fixes all three ways, tried with
a ROM built from the 0.2.0 sources. The ROM's other handlers and routines reach the same variables, so a program
that calls them with `SR.A` set is likely to fault too.

## The check

`make check-all` runs `check.py`, with no window. It takes about two minutes, and builds the simulator optimised, as CI
does. `make check`, which CI runs, causes only the first fault and row 3, as a boot of the console is slow in CI. For
each fault it:

- runs the release build, and compares the last picture with the expected error screen (`screens.sha256-expected`
  holds a SHA-256 of each);
- runs the debug build twice, typing at the monitor over the simulator's standard input, to get back each way;
- for row 3, only checks that the ROM still double faults, so that a fixed ROM fails the check until this is updated.

If the ROM's screens change, look at the pictures in `out/` and then write the new hashes with
`python3 check.py --rom ../../roms/system-rom.bin --update -- ../../sirc-vm/target/debug/sirc_vm`.
