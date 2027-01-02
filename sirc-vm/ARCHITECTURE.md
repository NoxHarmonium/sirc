# sirc-vm architecture

How the simulator is built today, and where it is going. "Today" statements were written against the code of
December 2026. "Direction" statements come from the roadmap epics
(E0 to E13 in the GitHub Project) and may change; check them before relying on them.

## Crates

All crates are in one Cargo workspace (`sirc-vm/Cargo.toml`). Edition 2021 everywhere except `libsirc` (2024).

Crates are grouped by role. `devices/generic/` is not specific to the console and `devices/sircle/` is.

| Folder | Crate | Kind | Role |
| --- | --- | --- | --- |
| `apps/sirc-vm` | `sirc-vm` | lib + bin | Builds the machine from command line arguments, runs it, serves the debugger (DAP), benchmarks |
| `apps/sircnet` | `sircnet` | lib + bin | The SIRCNET service emulator: a modem and the dial-in service, over TCP, for a console's `--serial-b` (`PROTOCOL.md` there) |
| `apps/sircumspect` | `sircumspect` | lib + bin | SIRCUMSPECT, the sound converter: WAV files to SIRCAS sample data, and ERENCE songs to assembly or WAV |
| `apps/toolchain` | `toolchain` | lib + bins | `assembler`, `linker` and `sirclet` (sends a program to the monitor). nom parsers, object files in postcard format |
| `apps/erence` | `erence` | bin | The SIRCUM FERENCE sequence editor, a terminal program on `sirc-umf` |
| `apps/sirculate` | `sirculate` | lib + bin | SIRCULATE, the asset converter: PNG pictures to SIRCADA tiles, palettes and tilemaps as assembly |
| `frontends/frontend-desktop` | `frontend-desktop` | lib | `WindowFrontend`: a desktop window (winit) that scales the picture (pixels), paces frames and reads the keyboard and gamepads (gilrs) as the controllers. Used by `sirc_vm` with the `video` feature |
| `frontends/frontend-web` | `frontend-web` | cdylib | The console as a web page: a few exported functions, and the page that calls them |
| `devices/bus` | `peripheral-bus` | lib | The bus: `Device` and `MemoryMappedDevice` traits, `BusAssertions`, the segment list, the reset unit |
| `devices/generic/device-cpu` | `device-cpu` | lib | The SIRC-1: control unit (`CpuPeripheral`), processing unit, exception unit, optional coprocessors (DMA, maths), registers |
| `devices/generic/device-ram` | `device-ram` | lib | RAM devices (standard, with latency, read-only) |
| `devices/generic/device-debug` | `device-debug` | lib | Simulator-only device for tests: exit the simulation, raise bus errors and interrupts |
| `devices/sircle/device-sircada` | `device-sircada` | lib | SIRCADA, the video chip. Hands each frame to a `Frontend`. Lazy |
| `devices/sircle/device-sircas` | `device-sircas` | lib | SIRCAS on the bus: registers and the window to its memory, lazy. Wraps `sirc-umf` |
| `devices/sircle/device-sircular` | `device-sircular` | lib | SIRCULAR's registers in region 5, its serial channels, and the controllers on its ports (the decoder, wait states and boot overlay are in the bus). Lazy |
| `libs/asset-output` | `asset_output` | lib | Writing the asset tools' generated files without overwriting anything they did not write |
| `libs/frontend-base` | `frontend-base` | lib | The host side: a `Frontend` trait (`present_frame`, `push_audio`, `poll_input`), a `HeadlessFrontend`, a `FramePacer` and the `PlaybackBuffer` that feeds a sound card. No dependencies |
| `libs/sircle-machine` | `sircle-machine` | lib | SIRCLE's chips and wiring: which memory and chip is where on the bus |
| `libs/sirc-debug-info` | `sirc-debug-info` | lib | The debug information written beside a linked image, shared by the linker and the debugger |
| `libs/sirc-umf` | `sirc-umf` | lib | The SIRCAS behavioural model, counted in `CLKI` cycles. Also the backend for the SIRCUM FERENCE tools (E10) |
| `clibs/libsirc` | `libsirc` | cdylib/staticlib | C API (via cargo-c) for `sirc-tiledit` to print assembly data |

Dependency direction: `peripheral-bus` knows nothing about the CPU. `device-cpu` depends on the bus.
Devices depend on the bus and on libraries, never on an app. `sircle-machine` puts the console's chips on the bus, and
`sirc-vm` and `frontend-web` both build on it, so the browser build takes in no window, debugger or threads. `toolchain`
depends on `device-cpu` (for instruction encodings) and `sirc-debug-info`.

## The simulation model

### One poll per clock

The whole machine advances by calling `BusPeripheral::poll_all(assertions)` once per clock
(`devices/bus/src/lib.rs`). It:

1. Polls the bus master (the CPU) with the bus state from the previous poll.
2. Polls every mapped device with the master's output.
3. Merges all the returned `BusAssertions` with `|` (`BitOr`), which becomes the bus state for the next poll.
4. Raises `bus_error` if the CPU strobed (BAS) and no device was *activated*. Activation is not the same as
   acknowledgement: a selected slow device (the 2-cycle program RAM) reports activation but withholds BACK until
   it is ready, and that is a wait state, not a fault. BPER also counts as activation. Keep this in mind when
   changing the wait-state or address-decoding code (E2).

`apps/sirc-vm/src/lib.rs` (`run_vm`, `run_vm_debug`) loops on `poll_all` and does not keep time: a frontend that shows
frames to a clock holds each one back until it is due.

### `BusAssertions`

One struct holds every pin and simulator-only signal (`devices/bus/src/device.rs`): `address` (A0 to A23), `data`,
`op` (BRW), `bus_access_strobe` (BAS), `bus_acknowledge` (BACK), `bus_error` (BERR), `bus_protection_error` (BPER),
`bus_access_type` (BAT0 to BAT2), `interrupt_assertion`, reset, halt, trace, sync and PROT pins, plus
simulator-only fields (`device_was_activated`, `exit_simulation`).

- **Pins are named after the manuals' signals** and documented with the pin name.
- **All signals are active high in the simulator** (true means asserted), whatever the electrical polarity.
- **Interrupt lines** are the bits of `interrupt_assertion`, named by `InterruptLine` (`Irq1` to `Irq4` and `Nmi`, levels 1
  to 5, as the system manual's Interrupt Lines table has them). Every source is open drain: the bus ORs the devices'
  assertions, so a line is up while any device holds it. IRQ1 to IRQ4 are level-sensitive, so the device keeps asserting
  until the program clears the cause (a lazy device says what it holds in `held_interrupts`, so the bus keeps the line up
  without polling it). The NMI is a one-cycle pulse. The CPU decides what to take first; a device only says which lines
  it holds. The debug device can hold IRQ1 to IRQ4 (`HELD_INTERRUPT_LINES_REGISTER`) and pulse any level, for programs
  that need a source before the real chip exists (`examples/interrupts`).
- **Adding a field means updating the `BitOr` impl.** The comment in it says so; forgetting makes the signal vanish.
- Nothing stops a device asserting a master-only signal. This is deliberate, so conflicts can be simulated.

### Devices

```
trait Device                      // devices/bus/src/device.rs
    poll(&mut self, BusAssertions, selected: bool) -> BusAssertions
    reset(), take_reset_request(), dump_diagnostic(), as_any()

trait MemoryMapped                // read_address(u32) -> u16, write_address(u32, u16)
trait MemoryMappedDevice: MemoryMapped + Device
    perform_bus_io(...)           // the standard "if selected and BAS, read/write and ACK" step
    read_raw_bytes / write_raw_bytes   // host-side shortcuts for loading and dumping, not hardware
```

A memory-mapped device implements `read_address` and `write_address`, calls `perform_bus_io` from `poll`, and
does its own per-clock work in `poll`. See `device-debug` for the smallest real one and `device-ram` for a memory.
Addresses passed to a device are **word offsets within its segment**, and data is 16 bits wide. The machine is
big endian, and `read_raw_bytes` and `write_raw_bytes` convert between host bytes and words (`conversion.rs`).

Constructors are free functions returning the concrete type: `new_ram_device_standard()`, `new_video_device(..)`.

### Lazy synchronisation

A poll is one CLKI cycle, and most devices have nothing to do on most of them. So the bus polls a device only when the
CPU addresses it with the strobe up, when the device's next event is due, and when the devices are reset (RSTO). Before
it does, it brings the device up to date. On a clock where nothing can act, the bus does not visit the devices at all.
The CPU is polled on every clock. A device says what it needs through `Device`:

| Method | Meaning |
| --- | --- |
| `next_event_cycle(now)` | The next cycle at which to be polled though not addressed, or `None`. The default, `Some(now + 1)`, is every clock, so a new device is right before it is fast |
| `catch_up_to(now)` | Only time has passed since the last poll: do that work |
| `held_interrupts()` | Interrupt lines held until the next event, which the bus ORs in on the clocks it skips. They must be what `poll` returns |
| `mapped_at(now)` | The cycle the device was put on the bus, for one that counts cycles |

- **The promise.** A device that does not ask for every clock promises that, while it is not addressed and not at an
  event, nothing on the bus but RSTO can change its state. A device that watches the bus asks for every clock, and pays
  for it alone.
- **Events.** A device that will raise an interrupt at a known cycle returns that cycle. Waking too early is harmless;
  too late is a bug.
- **Determinism.** A device's state is a function of the cycle count and the accesses made to it. Nothing in the chips
  reads the host's clock. Host input arrives through the frontend once a frame.
- **Host access.** The debugger and the file loaders bring a segment up to date before reading or writing it
  (`catch_up_all` when stopped), and a host write asks the device for its next event again.
- **Equivalence.** The bus can be told to poll everything on every clock (`set_force_eager`). Each device has tests
  that compare the two, and `examples/check-lazy-equivalence.sh` compares whole bus traces of the examples. It is slow,
  so it runs after a merge to `main` and by hand.

Ideas not built: running the CPU ahead over plain memory (issue 801) and generating pictures and sound on other threads
(issue 802). Measurements are in `apps/sirc-vm/benches/performance-notes.md`.

### The bus and address decoding

`map_region(label, region, writable, device)` maps a device the way the hardware decoder does: A23 to A21 select one of eight
regions, the device sees only A0 to A15, so its segment repeats through the region's 32 segments, and a host access finds
it by table lookup. The window is the device's own `address_mask()` (16 bits unless it overrides it), so the host and the guest cannot
disagree about what repeats: a cartridge is wired to every address line, so its mask makes it fill region 2 and not repeat.
A device sees `address & address_mask()`. `map_segment(label, address, size, writable, device)` maps an arbitrary range and is still a linear
scan (`get_segment_for_address`, issue 93); the two cannot overlap. A write to a read-only segment raises BPER. `run_vm` setup is in
`apps/sirc-vm/src/main.rs` (`setup_vm`), with `--segment label:offset:length` for extra RAM, and `--preload-segment` and
`--dump-segment` to put a file into a RAM segment before the first clock and to write one out at the end.

`--cartridge-save ADDRESS:WORDS:FILE` gives the cartridge a battery-backed save RAM: a window of the cartridge's memory
device that takes writes (`new_rom_device_with_save_ram`), with the same wait states as the ROM beside it. It must be at
or above `0x41_0000`, past the words the system ROM's CRC covers, and above the end of the image. The file (two bytes a
word, big endian) is read before the first clock, a missing one being an empty RAM, and written back when the run ends,
which a window close does; a killed process does not write it. The repeats a real cartridge's partial address decode
would give are not modelled: for the system manual's save
cartridge use `500000:8000:game.sav` and address the first copy only.

`set_boot_overlay(replaces, sources, cleared_by_write_to)` sets up a boot overlay, which is generic: until a write to
the region `cleared_by_write_to`, the region `replaces` is answered by the device of the first of `sources` that is
mapped (and that device still answers in its own region), and the device of `replaces` does not answer. Resetting the
devices on the bus (RSTO) sets it again. The bus knows only regions: what is in them, and which is which, is the
machine's configuration. A device that has state of its own drops it when it sees `reset_devices_on_bus`.

The VM builds the console's map from `libs/sircle-machine`, the one place that says what is in which
region: working memory (128 KB RAM, 2 cycles) in region 0, the system ROM (`--rom`, 3 cycles, ignores writes) in
region 1, the cartridge (`--cartridge`, 3 cycles, ignores writes) in region 2, SIRCADA at the start of
region 3, SIRCAS in region 4, SIRCULAR's registers in region 5, a bus error in 6 and 7, and the boot overlay (cartridge, else ROM, answers in region 0 until a write to the
ROM region). `--dev-devices` adds the simulator's debug device, and `--segment` adds extra RAM, in
region 7 only. A machine with neither a ROM nor a cartridge is refused, since nothing would answer the reset vector.
The examples boot from `examples/common/boot.sasm` and `rom.sasm` (see `examples/common/README.md`).

### The CPU

`CpuPeripheral` (`devices/generic/device-cpu/src/lib.rs`) is the control unit. Each instruction takes **six phases**, one per
`poll` (more polls if bus wait states or HALT hold the phase, and an optional coprocessor command can span several slots); `phase` counts 0 to 5 and `advance_phase` moves it. At phase 0 the CU chooses who owns the slot
(`SlotOwner`): a fetched processing-unit instruction, a queued exception-unit command, an automatic fault or
interrupt, or an aborted vector fetch.

- **Processing unit (coprocessor 0)** `coprocessors/processing_unit/`: `definitions.rs` (instruction types and
  enums), `encoding.rs` (encode and decode between words and `InstructionData`), `execution.rs` (runs the stages),
  `stages/` (`fetch_and_decode`, `execution_effective_address`, `alu`, `memory_access`, `write_back`; one executor
  per file).
- **Exception unit (coprocessor 1)** `coprocessors/exception_unit/`: faults, interrupts, vectors, RTE and the
  link registers; same four-file split.
- **Optional coprocessors (IDs 2 to 15)** `coprocessors/optional.rs` defines the plugin trait
  (`start`, `step`, `complete_access`, `is_finished`, `reset`); `dma.rs` and `maths.rs` implement it. They share
  the CU's phase clock and bus handling rather than polling the bus themselves. Selected with
  `--optional-coprocessors` or `CpuConfig`.
- **Registers** `registers.rs`: `Registers`, `RegisterName`, segmented addresses (24-bit physical, `FullAddress`).
- Bus faults, protection faults, alignment and double faults all flow through `raise_fault`, with metadata
  recorded in `FaultMetadataRegister`.
- Hardware behaviour is documented in the code with the chapter of the manual that specifies it. Follow that.

### Video

`devices/sircle/device-sircada` models a tile-based picture unit that renders as the clock advances and hands each finished
frame to a `Frontend` (`HeadlessFrontend` in tests and benchmarks; the `frontend-desktop` crate's `WindowFrontend` is the window for
`--enable-video`). In `src/`, `lib.rs` has the constants, `VideoDevice` and its constructors; `beam.rs` what happens in each
cycle of a line and frame; `bus.rs` the CPU's accesses and the `Device` implementation; `background.rs` and `sprite_unit.rs`
the fetches for each kind of layer; `colour.rs` compositing, shading and pixel packing. `fetch.rs`, `sprite.rs` and `iso.rs`
are the parts of the picture, and `types.rs` defines formats with `modular-bitfield`. Tests (`tests.rs`, `lazy_tests.rs`) use
`insta` snapshots with PNGs. What it does not yet match in the SIRCADA manual is listed in the manual's `STATUS.md`.

### Toolchain

`apps/toolchain/src`: `parsers/` (nom, with `opcodes/` one file per instruction family), `types/` (tokens), `data/`
(object file and linker), `printers/` (token to text, also used by `libsirc`), `utils/` (error formatting with source
spans). Binaries are `assembler` and `linker`. Programs are `.sasm` files, assembled to `.o`, linked to `.bin` with a
segment offset.

### The host side

The chips see only the `Frontend` and `AudioSink` traits in the `frontend-base` crate, which has no dependencies. The desktop
window is `winit` (window and keyboard), `pixels` (scaling), `cpal` (sound) and `gilrs` (gamepads). A game framework was
not used because each owns the main loop, and the simulator has to own its clock. These stay out of the core crates, so
that the core builds for a browser. `pixels` tends to lag behind `wgpu`; if it falls too far, drawing to a `wgpu`
surface directly is a small change behind the same trait. The web page does not use them: it reads the picture and sound
out of the module's memory and draws and plays them itself.

### Debugger

`apps/sirc-vm/src/debug_adapter/` implements the Debug Adapter Protocol server (`dap` crate) over TCP; `debugger.rs`
and `debug_map.rs` map PCs to source lines using the linker's debug info. `vscode-sirc` is the client. The VM thread
and the DAP thread share state through channels and a mutex.

## How the pieces are tested

- **Unit tests** inline in modules (`#[cfg(test)]`).
- **Integration tests** in each crate's `tests/` with a `mod.rs`. CPU tests are in `devices/generic/device-cpu/tests/`:
  `instructions/` (property tests with `quickcheck`) and `exceptions/` (cycle-by-cycle bus expectations built with
  `common.rs`, `run_expectations`). Bus devices in tests are `BusPeripheral` plus stub devices.
- **Snapshot tests** with `insta` (YAML) in `toolchain` and `device-sircada`.
- **Examples** in `examples/*/`: each has a Makefile with `all`, `run`, `debug` and `check`, where `check` diffs a
  register dump (or hex dump) against an `expected` file. CI runs the list in `.github/workflows/sirc-vm.yml`.
- **Benchmark** `sirc-vm/apps/sirc-vm/benches/byte_sieve.rs` (criterion), notes in `performance-notes.md`.

## Where it is going

The roadmap is in the GitHub Project "SIRCLE simulator roadmap". The CPU, bus and video crates, the devices and the
`sirc_vm` library build for `wasm32-unknown-unknown`, and CI checks that they still do (E12). Keep the core free of
threads, windows and files. Frame pacing is the frontend's job (`frontend::pacing::FramePacer`): the run loop does not
keep time.
