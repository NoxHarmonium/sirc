# sirc-vm architecture

How the simulator is built today, and where it is going. "Today" statements were checked against the code at the
time of writing (December 2026, `main` at the merge of PR 534). "Direction" statements come from the roadmap epics
(E0 to E13 in the GitHub Project) and may change; check them before relying on them.

## Crates

All crates are in one Cargo workspace (`sirc-vm/Cargo.toml`). Edition 2021 everywhere except `libsirc` (2024).

| Crate | Kind | Role |
| --- | --- | --- |
| `peripheral-bus` | lib | The bus: `Device` and `MemoryMappedDevice` traits, `BusAssertions`, the segment list, the reset unit |
| `peripheral-cpu` | lib | The SIRC-1: control unit (`CpuPeripheral`), processing unit, exception unit, optional coprocessors (DMA, maths), registers |
| `device-ram` | lib | RAM devices (standard, with latency, read-only) |
| `device-sircular` | lib | SIRCULAR's registers in region 5 and the controllers on its ports (the decoder, wait states and boot overlay are in the bus). Lazy |
| `device-audio` | lib | SIRCAS on the bus: registers and the window to its memory, lazy. Wraps `sirc-umf` |
| `sirc-umf` | lib | The SIRCAS behavioural model, counted in `CLKI` cycles. Also the backend for the SIRCUM FERENCE tools (E10) |
| `frontend` | lib | The host side: a `Frontend` trait (`present_frame`, `push_audio`, `poll_input`), a `HeadlessFrontend`, a `FramePacer` and the `PlaybackBuffer` that feeds a sound card. No dependencies |
| `frontend-window` | lib | `WindowFrontend`: a desktop window (winit) that scales the picture (pixels), paces frames and reads the keyboard and gamepads (gilrs) as the controllers. Used by `sirc_vm` with the `video` feature |
| `device-video` | lib | The current video device (SIRCADA precursor). Hands each frame to a `Frontend` |
| `device-terminal` | lib | Stdin and stdout terminal device (simulator-only; examples use it as `$SERIAL_DEVICE_SEGMENT`) |
| `device-debug` | lib | Simulator-only device for tests: exit the simulation, raise bus errors and interrupts |
| `toolchain` | lib + bins | `assembler` and `linker`. nom parsers, object files in postcard format |
| `sirc-vm` | lib + bin | Builds the machine from command line arguments, runs it, serves the debugger (DAP), benchmarks |
| `libsirc` | cdylib/staticlib | C API (via cargo-c) for `sirc-tiledit` to print assembly data |

Dependency direction: `peripheral-bus` knows nothing about the CPU. `peripheral-cpu` depends on the bus.
Devices depend on the bus only. `sirc-vm` depends on everything. `toolchain` depends on `peripheral-cpu`
(for instruction encodings) and `sirc-vm`.

Direction: new crates for the audio device (`device-audio`), `sirc-umf` and `erence` (from the
`claude/sircas-sfx-players` branch), and a window-free core crate that builds for wasm32.

## The simulation model

### One poll per clock

The whole machine advances by calling `BusPeripheral::poll_all(assertions)` once per clock
(`peripheral-bus/src/lib.rs`). It:

1. Polls the bus master (the CPU) with the bus state from the previous poll.
2. Polls every mapped device with the master's output.
3. Merges all the returned `BusAssertions` with `|` (`BitOr`), which becomes the bus state for the next poll.
4. Raises `bus_error` if the CPU strobed (BAS) and no device was *activated*. Activation is not the same as
   acknowledgement: a selected slow device (the 2-cycle program RAM) reports activation but withholds BACK until
   it is ready, and that is a wait state, not a fault. BPER also counts as activation. Keep this in mind when
   changing the wait-state or address-decoding code (E2).

`sirc-vm/src/lib.rs` (`run_vm`, `run_vm_debug`) loops on `poll_all`, paced to the video device's vsync rate by
`utils/frame_reporter.rs`.

### `BusAssertions`

One struct holds every pin and simulator-only signal (`peripheral-bus/src/device.rs`): `address` (A0 to A23), `data`,
`op` (BRW), `bus_access_strobe` (BAS), `bus_acknowledge` (BACK), `bus_error` (BERR), `bus_protection_error` (BPER),
`bus_access_type` (BAT0 to BAT2), `interrupt_assertion`, reset, halt, trace, sync and PROT pins, plus
simulator-only fields (`device_was_activated`, `exit_simulation`).

- **Pins are named after the manuals' signals** and documented with the pin name.
- **All signals are active high in the simulator** (true means asserted), whatever the electrical polarity.
- **Interrupt lines** are the bits of `interrupt_assertion`, named by `InterruptLine` (`Irq1` to `Irq4` and `Nmi`, levels 1
  to 5, as the system manual's Interrupt Lines table has them). Every source is open drain: the bus ORs the devices'
  assertions, so a line is up while any device holds it. IRQ1 to IRQ4 are level-sensitive, so the device keeps asserting
  until the program clears the cause (a lazy device says what it holds in `held_outputs`, so the bus keeps the line up
  without polling it). The NMI is a one-cycle pulse. The CPU decides what to take first; a device only says which lines
  it holds. The debug device can hold IRQ1 to IRQ4 (`HELD_INTERRUPT_LINES_REGISTER`) and pulse any level, for programs
  that need a source before the real chip exists (`examples/interrupts`).
- **Adding a field means updating the `BitOr` impl.** The comment in it says so; forgetting makes the signal vanish.
- Nothing stops a device asserting a master-only signal. This is deliberate, so conflicts can be simulated.

### Devices

```
trait Device                      // peripheral-bus/src/device.rs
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

### The bus and address decoding

`map_region(label, region, writable, device)` maps a device the way the hardware decoder does: A23 to A21 select one of eight
regions, the device sees only A0 to A15, so its segment repeats through the region's 32 segments, and a host access finds
it by table lookup. The window is the device's own `address_mask()` (16 bits unless it overrides it), so the host and the guest cannot
disagree about what repeats: a cartridge is wired to every address line, so its mask makes it fill region 2 and not repeat.
A device sees `address & address_mask()`. `map_segment(label, address, size, writable, device)` maps an arbitrary range and is still a linear
scan (`get_segment_for_address`, issue 93); the two cannot overlap. The VM still maps its devices with `map_segment` until
the map moves (E2.7, E2.10). A write to a read-only segment raises BPER. `run_vm` setup is in
`sirc-vm/src/main.rs` (`setup_vm`), with `--segment label:offset:length` for extra RAM, and `--preload-segment` and
`--dump-segment` to put a file into a RAM segment before the first clock and to write one out at the end.

`set_boot_overlay(replaces, sources, cleared_by_write_to)` sets up a boot overlay, which is generic: until a write to
the region `cleared_by_write_to`, the region `replaces` is answered by the device of the first of `sources` that is
mapped (and that device still answers in its own region), and the device of `replaces` does not answer. Resetting the
devices on the bus (RSTO) sets it again. The bus knows only regions: what is in them, and which is which, is the
machine's configuration. A device that has state of its own drops it when it sees `reset_devices_on_bus`.

The VM builds the console's map from `sirc-vm/src/machine.rs`, the one place that says what is in which
region: working memory (128 KB RAM, 2 cycles) in region 0, the system ROM (`--rom`, 3 cycles, ignores writes) in
region 1, the cartridge (`--cartridge`, 3 cycles, ignores writes) in region 2, the old video device at the start of
region 3, SIRCULAR's registers in region 5, a bus error in 6 and 7, and the boot overlay (cartridge, else ROM, answers in region 0 until a write to the
ROM region). `--dev-devices` adds the simulator's terminal and debug devices, and `--segment` adds extra RAM, in
region 7 only. A machine with neither a ROM nor a cartridge is refused, since nothing would answer the reset vector.
The examples boot from `examples/common/boot.sasm` and `rom.sasm` (see `examples/common/README.md`).

Today's map does **not** match the system manual (RAM at 0, terminal at `0x0A`, debug at `0x0B`, video at `0x0C`).
Direction (E2): an 8-region decoder on A23 to A21 with 32 repeating segments per region, BERR for regions 6 and 7,
wait states per region, boot overlay, and the debug and terminal devices moved to a `--dev-devices` region.

### The CPU

`CpuPeripheral` (`peripheral-cpu/src/lib.rs`) is the control unit. Each instruction takes **six phases**, one per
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

### Video (current)

`device-video/src/lib.rs` models a tile-based picture unit that renders as the clock advances and hands each finished
frame to a `Frontend` (`HeadlessFrontend` in tests and benchmarks; the `frontend-window` crate's `WindowFrontend` is the window for
`--enable-video`). `tile_data.rs` and `types.rs` define
formats with `modular-bitfield`. Tests use `insta` snapshots with PNGs. It follows the older design and does not
match the SIRCADA manual (see the manual's `STATUS.md`). Reference code for sprites and isometric mode exists on
the branch `claude/video-chip-reference-impl`.

### Toolchain

`toolchain/src`: `parsers/` (nom, with `opcodes/` one file per instruction family), `types/` (tokens), `data/`
(object file and linker), `printers/` (token to text, also used by `libsirc`), `utils/` (error formatting with source
spans). Binaries are `assembler` and `linker`. Programs are `.sasm` files, assembled to `.o`, linked to `.bin` with a
segment offset.

### Debugger

`sirc-vm/src/debug_adapter/` implements the Debug Adapter Protocol server (`dap` crate) over TCP; `debugger.rs`
and `debug_map.rs` map PCs to source lines using the linker's debug info. `vscode-sirc` is the client. The VM thread
and the DAP thread share state through channels and a mutex.

## How the pieces are tested

- **Unit tests** inline in modules (`#[cfg(test)]`).
- **Integration tests** in each crate's `tests/` with a `mod.rs`. CPU tests are in `peripheral-cpu/tests/`:
  `instructions/` (property tests with `quickcheck`) and `exceptions/` (cycle-by-cycle bus expectations built with
  `common.rs`, `run_expectations`). Bus devices in tests are `BusPeripheral` plus stub devices.
- **Snapshot tests** with `insta` (YAML) in `toolchain` and `device-video`.
- **Examples** in `examples/*/`: each has a Makefile with `all`, `run`, `debug` and `check`, where `check` diffs a
  register dump (or hex dump) against an `expected` file. CI runs the list in `.github/workflows/sirc-vm.yml`.
- **Benchmark** `sirc-vm/sirc-vm/benches/byte_sieve.rs` (criterion), notes in `performance-notes.md`.

## Where it is going

The roadmap is in the GitHub Project "SIRCLE simulator roadmap". Design-relevant intentions:

1. **Lazy synchronisation (E3, issue 527).** Devices will not be polled every clock. A device is advanced to the
   current cycle (`catch_up`) when the CPU accesses it, or at its next scheduled event, and reports when that
   event is. The per-clock `poll` model above remains until the epic lands. New devices should keep their state
   as a function of the cycle count, so converting them is easy. The design is in [design/lazy-synchronisation.md](design/lazy-synchronisation.md).
2. **Clock model (E2).** The master clock, CLKI (= master / 2) and the NTSC and PAL rates are in `peripheral-bus/src/clock.rs`
   (`Region`, selected with `--region`), and devices take their timing from it. The CPU already steps one phase per CLKI cycle (an ordinary instruction is six cycles, more with
   wait states), so there is no divider to add. Still to come: the real address map and devices (E2.3 onward).
3. **A frontend abstraction (E4).** Window, scaling, input, audio and frame pacing behind a `Frontend` trait
   (winit, pixels, cpal and gilrs), with a headless implementation for tests. The trait and the headless frontend exist (E4.2); frame pacing is a `FramePacer` the frontends use, and the desktop window (winit and pixels) is
   `frontend-window` (E4.3). The window also plays sound (cpal) and reads the keyboard and gamepads (gilrs) as the controllers.
4. **New devices:** SIRCADA (E4), SIRCAS (E5), SIRCULAR with serial and controller ports (E7, E8).
5. **WebAssembly (E12).** Keep the core free of threads, windows and files. The CPU, bus and video crates already
   compile for `wasm32-unknown-unknown`. `spin_sleep` is gone: a frontend that shows frames to a clock holds each one back with `frontend::pacing::FramePacer`, and the run loop does not keep time.
