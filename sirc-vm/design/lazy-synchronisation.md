# Lazy synchronisation: design note

Status: proposal for E3.1 (#576), for the owner's approval before any E3 code is written.
Related: epic #538, original idea #527, benchmark baseline in `sirc-vm/benches/performance-notes.md`.

## Why

`BusPeripheral::poll_all` calls `poll` on the CPU and on every mapped device once per clock. A poll is one CLKI cycle (10.74 MHz
in an NTSC system, see below), so the simulator has about 93 ns of host time per call to stay at real time. On the reference machine
(Apple M1 Pro) the byte-sieve program with program RAM, work RAM, the debug device, the terminal and the headless video
device runs at about 99% of real time. SIRCADA, SIRCAS and SIRCULAR are still to come, and each of them would add a
per-clock `poll` of its own. At that point the simulator is slower than the console.

Most of those polls do nothing. A device that nobody is addressing, with no timer running and no interrupt due, returns
an empty `BusAssertions`. Lazy synchronisation removes the call: a device is brought up to date only when it is
accessed or when it has something to say.

## What the prototype showed

A throwaway prototype (branch `claude/e3-1-prototype`, commit `7b2e791e`, not for merging) adds `Device::idle()` and a
bus flag that skips unselected idle devices. RAM is idle with no request in flight, the debug device with no trigger
pending, the terminal with the baud rate at zero and both directions disabled. The video device is polled as it is
today, except in the "ceiling" row where an environment variable marks it idle. That row is not a valid conversion
(skipping changes the video timing, which a real conversion has to reproduce in closed form); it only shows what a
converted device could save.

Same program, same machine, one `cargo bench -p sirc_vm --bench full_system` session (the second row of the last pair
came from a second invocation, so it carries a little more noise than the others):

| Devices | Polling | Time per run | Change |
| --- | --- | --- | --- |
| RAM, work RAM, debug | every clock | 3.41 ms | |
| RAM, work RAM, debug | skip idle | 3.04 ms | -11% |
| plus terminal and video | every clock | 4.93 ms | |
| plus terminal and video | skip idle (video still polled) | 4.35 ms | -12% |
| plus terminal and video | skip idle, video marked idle (ceiling) | 3.76 ms | -24% |

Every run took 96,103 clocks in every mode. With skipping turned on by default, all 437 tests and all 15 example
checks (`examples/check-all.sh`) pass. The machine was busier than when
the baseline in `performance-notes.md` was taken, so compare rows within this table, not with that file.

What this says:

1. Skipping idle devices is worth 10 to 25% on this program, and the gain grows with every device added, because each new
   device costs the eager design a call per clock and costs the lazy design nothing while it is idle.
2. It is not the whole story. With the video device free, a run still takes 3.76 ms, about 39 ns per clock. That is the CPU
   poll, the `BusAssertions` merge and the selected device. Making the devices lazy does not speed up the CPU.
3. The biggest remaining item is probably cycles in which the CPU is only waiting. Program RAM has a latency of 2, and the
   CPU re-presents the same pending request while it waits, so a large share of clocks change nothing. Nothing in the
   prototype measures that share. The run-ahead section below is gated on measuring it first.

## Design

### Time

The bus owns a cycle counter, `Cycle(u64)`, counting CLKI cycles: one `poll_all` is one CLKI cycle, and the CPU does one
execution phase in each, so the counter is the number of `poll_all` calls. Every timestamp in this design is an absolute
cycle, never a delta.

An earlier version of this note counted master clocks, expecting the other chips to run on their own dividers. The system
manual (Clocks chapter) settles it the other way: all four chips take the same CLKI, and every interval is a whole number
of its cycles (a pixel is 2, a line is 682, an audio sample is 336, and a converter bit clock is 10 or 11). So CLKI is the
common unit, and counting master clocks would only make every timestamp an even number. The master clock is the
oscillator, CLKI is its half, and `peripheral_bus::clock::Region` converts between them and real time. The picosecond
alternative is exact but adds nothing.

### Device interface

Four methods are added to `Device`, with defaults that reproduce today's behaviour exactly:

```rust
/// Whether this device takes part in lazy polling at all. Asked once, when the device is mapped.
/// The default, `false`, means "poll me every clock" and the bus does no scheduling for it.
fn lazy_polling(&self) -> bool { false }

/// Brings the device up to date with `now`, assuming nothing happened to it since it was last
/// synchronised except the passing of time. Only called for cycles the device was not polled on.
fn catch_up_to(&mut self, now: Cycle) {}

/// The next cycle at which this device must be polled even if it is not selected, or `None` if it
/// will stay quiet until it is accessed. The default, `Some(now + 1)`, means "poll me every clock",
/// so a device that implements neither method behaves exactly as before.
fn next_event_cycle(&self, now: Cycle) -> Option<Cycle> { Some(now + 1) }
```

The default for `lazy_polling` is what makes the migration safe. Nothing is lazy until a device opts in, and a device
that has not been converted keeps its per-clock behaviour with no change to the device or its tests. The opt-in is a
separate flag, and not just the default `next_event_cycle` of `Some(now + 1)`, because of what E3.3 measured: asking every
device for its schedule after every poll cost 36% to 64% on the eager path (two extra virtual calls per device per clock),
and skipping that bookkeeping for devices that did not opt in brought the cost to between nothing and about 4%.

`poll` stays as it is. It handles one cycle with the real bus state. `catch_up_to` covers the cycles in between, which by
construction were idle for this device.

A lazy device makes one promise: **in a cycle where it is not selected (addressed with the access strobe up) and not at an event, nothing on the bus can change
its state, except RSTO, which the bus delivers to every device (see below).** The other broadcast pins (HALT, TRCE, SYNC,
PROT, the address and data lines, other devices' acknowledge and error pins) are not seen by a lazy device unless it
returns `Some(now + 1)` from `next_event_cycle` to ask for every cycle. A device that really does watch the bus, for example a
logic analyser or a bus monitor, asks for every cycle. Nothing planned for SIRCLE needs to.

### Outputs that persist

A device's output in one `poll` is a one-cycle value, merged with `|` into the bus state for the next cycle. Two kinds of
output exist today:

- **Pulses**, such as the debug device's interrupt trigger, which is returned once and cleared. These are produced by
  `poll` at the event cycle. Nothing changes.
- **Levels**, such as the terminal's interrupt, which it returns on every poll for as long as the condition holds. A
  device that is not polled does not return it.

For levels, the device exposes `held_outputs(&self) -> BusAssertions`: the pins it holds high until its next event. The
bus caches the value from each device's last `poll` or `catch_up_to` and ORs the cached values into every cycle it skips the
device. The cache is refreshed whenever the device runs, so a level changes only at an event or an access, which are
exactly the points the device is run. The default is an empty `BusAssertions`. The pins it returns must be the same ones `poll` returns while the device holds them, so a held level looks the same on a polled cycle and on a skipped one; the tests check this on every clock.

### The bus loop

Each segment carries `lazy: bool` (from `lazy_polling`, read at map time), `caught_up_to: Cycle` and
`next_event_cycle: Option<Cycle>`. A segment that is not lazy is polled every cycle with none of the steps below. For cycle `t`:

1. Poll the CPU, as now. The reset-unit logic is unchanged.
2. Decode the address once. A segment is selected only if the address is in its range and the access strobe is up: the CPU
   leaves the address on the bus through phases that make no access, and a chip select that ignored the strobe would poll
   the device on all of them. For the selected segment, call `catch_up_to(t)` if `caught_up_to < t`, then `poll(master, true)`, then
   set `caught_up_to = t + 1` and refresh `next_event_cycle` and the cached held outputs. This is where an access happens.
3. For every other segment: if `next_event_cycle <= t`, do the same with `selected = false`. Otherwise skip it and OR in its
   cached held outputs.
4. If RSTO is in the master's output, treat every device as having an event this cycle, so every device is synchronised
   and polled with the reset pin visible.
5. Merge, and raise BERR for an unmapped strobe, as now.

Cost per cycle for an idle device: one comparison and one cached OR, which replaces a virtual call and a full
`BusAssertions` return. The `next_event_cycle` scan is linear, because SIRCLE has fewer than ten devices. A heap would not pay
for itself; revisit if that stops being true.

### Bus errors and `device_was_activated`

Unchanged. The selected device is polled the cycle it is selected, so it still reports `device_was_activated`, and an
unmapped strobe still raises BERR. A skipped device never claimed an address it was not selected for.

### Multi-cycle accesses

A selected device is polled on every cycle of an access, because the CPU keeps the request on the bus until it is
acknowledged. RAM with a wait state therefore behaves exactly as it does now. Only the unselected devices are skipped.

### Interrupts

An interrupt raised by a device is an event. A device that will raise one at a known cycle (a timer, vsync, a serial
transmit finishing) returns that cycle from `next_event_cycle` and asserts the line from `poll` at that cycle. A device that
raises one in response to an access does so from the `poll` of that access. The CPU samples the interrupt pins on every
poll, as it does today, so Level 5 edge detection is unchanged.

### Accurate mode, and devices that watch the bus

A device that needs to see traffic not addressed to it (a bus monitor, a logic analyser, or in a future general purpose
machine a device that snoops) returns `next_event_cycle = now + 1` and is polled every clock with the full bus state. The cost
lands on that device alone. Separately, the bus has a switch that polls every device every clock; the equivalence test
needs it, so a global "accurate mode" costs nothing extra to provide.

A snooping device also blocks the CPU shortcuts below. They only run up to the earliest `next_event_cycle`, so a device that
asks for every cycle caps them at one cycle, and they are off whenever per-cycle tracing is on. This is deliberate:
tracing and snooping are the cases that need every cycle on the bus, so they take the slow path.

Out of scope here: other bus masters. DMA in SIRCLE is part of the CPU. A machine with separate bus-mastering devices (a
PC-style system) needs bus request and grant modelled first. Nothing in this design prevents that, but it is not designed
here.

### Run-ahead and the fast memory path (step 3, gated on profiling)

The prototype shows the floor is the CPU poll, not the devices. This section is how that floor could come down. It is one
mechanism with three parts, and it is only started after profiling shows where the CPU's 39 ns per clock goes.

**Fast memory path.** A plain memory device may offer burst accessors over contiguous words:

```rust
/// Reads `out.len()` words starting at `address`. Returns the total wait clocks for the burst,
/// or `None` if the device cannot serve it this way (the range leaves the device, or an
/// address has side effects).
fn fast_read(&self, address: u32, out: &mut [u16]) -> Option<u32>;
/// The same for writes.
fn fast_write(&mut self, address: u32, words: &[u16]) -> Option<u32>;
```

A burst is a slice, not a list of addresses, because everything the CPU does is contiguous: an instruction is two words,
a DMA burst is a run of words, a multi-word load is a run. A gather list would need an allocation and buys nothing. The
caller splits a request at a segment boundary. The device reports the total wait clocks, so a RAM with a fixed latency
per access returns `latency * words`, and a device with burst timing (a fast first word, then faster ones) can report
that instead. The CPU, when nothing snoops and tracing is off, uses these for an access to such a device instead of
presenting the request on the bus. It charges the wait clocks itself, so timing is unchanged; only the per-clock bus trace
for that access is not produced. A whole instruction can be fetched in one call and accounted as the two fetch accesses it
is. Devices with side effects, protection or events (MMIO, the debug device, anything that is not plain RAM) do not offer
it and are always reached through the bus.

**Run-ahead.** Every device's next event is known in advance (`next_event_cycle`). The CPU may therefore run several clocks in
one call, up to the earliest deadline, without polling the bus: while the CPU is stalled on a wait state, through phases
that do not touch memory, and through accesses that use the fast path. This is not speculation and needs no rewind,
because nothing unknown can interrupt it: device events are the deadlines, and host events (the debugger, input) are
applied at batch boundaries. The CPU stops early when an instruction leaves plain memory, because that access may change a
deadline, and it can stop on a phase boundary when a deadline lands in the middle of an instruction. The CPU already
advances one phase per poll, so a batch is a loop over phases with the per-poll overhead (building and merging
`BusAssertions`, the virtual call, sampling pins that cannot have changed) removed.

**What to measure first.** Profile the CPU poll on the byte-sieve program and count the clocks in which the CPU only waits
or runs a phase that does not touch the bus. If those are a small share, run-ahead is not worth its risk and E3.4 is
dropped. If they are most of the clocks, it is the biggest single improvement available, plausibly several times on loops
that stay in RAM; that figure is a guess until measured.

**Measured (E3.4).** On the byte-sieve program 47% of clocks are internal CPU phases with no bus access, and a further
25% are the first clock of a 2-clock RAM access. But the CPU's own work (`CpuPeripheral::poll` and the processing unit) is
half the run and run-ahead does not remove it. An upper bound for run-ahead, a prototype that skipped the whole segment loop
on every clock with no bus access, saved only 3 to 4%. The bus machinery in total is about 42% of the run (1.59 ms without
it, 2.72 ms with), so the headroom is real but it is not in the idle clocks. See `sirc-vm/benches/performance-notes.md`. On
this evidence run-ahead as designed above is not worth its complexity and risk; the open question is the fixed per-clock cost
of `poll_all` and the access clocks, which the fast memory path would address only in part.

**Safety.** Every run-ahead behaviour is checked by the whole-system trace test: with tracing on the CPU uses the slow
path, with tracing off it uses run-ahead, and the two runs must agree on the cycle count, the register state and every
memory write, at every event boundary. A fault, an interrupt or a protection error that the fast path cannot reproduce
exactly must make it fall back to the slow path for that access.

### Threading (later, and only for rendering and audio)

Putting a device on its own thread loses: each sync would take a lock, and small catch-ups would cost more than they
save. A split works better. The PPU's timing and register model stays on the CPU thread and lazy, because the CPU needs its
interrupt times and register reads. The pixel renderer is separate: it consumes a timestamped log of register and VRAM
writes and can run on another thread, even a frame behind. The CPU never reads pixels back, so the result is still
deterministic. Audio sample generation splits the same way. This is a design input for SIRCADA (E4) and SIRCAS (E5), not
part of E3, and it must stay optional because WebAssembly (E12) has no threads by default.

### Determinism

Every device's state is a function of the cycle count and the accesses made to it. Nothing may read the host clock. The
terminal's stdin thread and the video window are the two exceptions today. Host input is delivered through the frontend
(E4) at frame boundaries and tagged with the cycle it was applied at, so a run can be recorded and replayed. Until then the
terminal keeps its current behaviour: its idle test depends only on its own registers, and arriving stdin data is picked
up the next time it is polled.

### The debugger

The host paths `read_address`, `write_address`, `dump_segment` and `load_binary_data_into_segment` first run `catch_up_to`
on the one segment they touch, so a read shows the state the hardware would have at this cycle and not at its last event,
and a write lands on that state. A register can only be read through its own device, so catching up the others would be
wasted work for a per-word memory view. A pause or single-step, where the debugger is about to look at several devices, calls
`BusPeripheral::catch_up_all()` once per stop (in `yield_to_debugger`). Breakpoints and stepping are CPU-driven, so they are unaffected. Host writes also refresh `next_event_cycle`,
because a register write can start a timer.

## How equivalence is checked

Two checks, because they fail in different ways.

1. **Whole-system trace (E3.6).** A bus option forces every device to be polled each cycle (the eager path), and a trace
   records, per cycle, the CPU's output and the merged bus state. Every example is run both ways and the traces are
   compared cycle for cycle. This catches a device that skips a cycle it should not have.
   It is slow, so it runs after a change reaches `main` and by hand, not on pull requests, and leaves out `erence`.
2. **Per-device property test.** For a device with a `catch_up_to`, drive a random access trace into one copy by polling idle
   cycles one at a time, and into another with `catch_up_to` for the gaps. The state and every later response must match. This
   catches a closed-form `catch_up_to` that disagrees with the per-clock logic it replaced.

The prototype above passed the whole test suite and every example check without either, which is good evidence for RAM and
the debug device. It is not enough for devices with real timers, which is why both checks are in the plan.

## Migration plan

The default `next_event_cycle` keeps every step small and behaviour-neutral until a device opts in.

| Issue | Step | Behaviour change |
| --- | --- | --- |
| E3.2 #577 | `Cycle`, the counter, `catch_up_to`, `next_event_cycle`, `held_outputs` with eager defaults | None |
| E3.3 #578 | Per-segment `caught_up_to` and `next_event_cycle`, the bus loop above, the eager-path switch | None while every device keeps the default |
| E3.4 #579 | Profile the CPU poll. If it justifies it: fast memory path and run-ahead | None, checked by E3.6 |
| E3.5 #580 | RAM, debug, reset unit and DMA converted | None, checked by the tests below |
| E3.6 #581 | Trace equivalence test and the per-device property test | Tests only |
| E3.7 #582 | `catch_up_all` in the debugger paths | Debug views only |
| E3.8 #583 | Re-run `benches/full_system.rs`, record the result, close #527 | None |
| E3.9 #584 | Remove the eager path once SIRCADA, SIRCAS and SIRCULAR are written lazy-first | Removes code |

Two notes on ordering. E3.6 lands before E3.5 (the owner has agreed), so each conversion is checked as it is made. The
issue order is not a dependency order. And DMA is part of the CPU, not a bus device: it uses the CPU's bus slots and is unaffected apart from
needing `catch_up_to` on the devices it touches, which the selected-device path already does.

The video device was converted in E3.10 (#777), after SIRCADA had been built into it (E4). It draws cycle by cycle when
it catches up, with no closed form. Its beam events are the last and first cycles of a frame, the vertical sync and the
line compare. It also asks for the next clock while a video memory access or a request to quit is waiting.

## Decisions for the owner

Decided:

- **Equivalence test first.** E3.6 lands before E3.5.
- **Devices that watch the bus.** None are planned. The general purpose direction stays open through the accurate mode
  above, which is per device and costs nothing for devices that do not use it.
- **Run-ahead stays in E3 as E3.4.** It is still gated on profiling the CPU poll, and is dropped if the profile says it
  will not pay.
- **Time unit: CLKI cycles** (changed from master clocks once the manual gave every chip's timing in CLKI cycles).

Nothing is open.
