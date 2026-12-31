# Performance Testing Notes

## Baseline for lazy synchronisation (#527)

Taken on 19 December 2026 at `main` (783af1dc), before any lazy-synchronisation work. Use these numbers for the
before/after comparison.

Machine: Apple M1 Pro, `rustc 1.100.0`, release profile with LTO.

Reproduce:

```
cd sirc-vm
cargo bench -p sirc_vm --bench full_system
```

The benchmark (`benches/full_system.rs`) runs the byte-sieve program to its exit request, about 96,100 master clocks,
and reports the time and clocks per second. The machine is built outside the timed section and dropped after the timer stops and the loop is the bare
`poll_all` loop, so frame pacing and set-up cost are not in the numbers. It needs the `video` feature (the default);
the video chip is the headless one, so no window opens.

| Devices on the bus | Time per run | Master clocks per second |
| --- | --- | --- |
| Program RAM, work RAM, debug device | 2.957 ms | 32.5 M |
| The above plus terminal and video | 4.512 ms | 21.30 M |

What the numbers say:

- The simulator took one poll to be one 21.477 MHz master clock (but see the correction under E3.8), so the full device set runs at about 99% of real time on this machine, with no
  headroom. Anything the new devices (audio, serial, controllers) add to the per-clock cost makes it slower than the real
  console. That is the case for #527.
- The terminal and video device cost a third of the speed (4.512 ms against 2.957 ms) while doing almost nothing: the
  program never uses them. That cost is polling idle devices, which lazy synchronisation should remove.
- Earlier runs of the full set gave 4.548 ms and 4.498 ms, so differences under about 2% are noise.
- `benches/byte_sieve.rs` is the older benchmark. It has only two devices and a file-mapped scratch RAM, so it is not
  directly comparable with the table above. Its set-up and teardown (building the VM, mapping and unlinking the scratch file)
  used to be inside the timed section; both are now outside, and it measures 2.80 ms. Keep using the table.

When comparing after #527, run the same command on the same machine, and record the new figures here with the commit.

## Result of lazy synchronisation (E3.8, #583)

Taken on 20 December 2026. The "before" is the eager simulator at the merge of #669 (the design note, no code), built from a
clean checkout in a separate directory. The "after" is `main` at the merge of #678. Same machine, same benchmark, five
alternating runs of each (before, after, before, after, ...) so that drift between runs hits both sides alike; the table
gives the median.

| Devices on the bus | Before | After | Change | Master clocks per second (after) |
| --- | --- | --- | --- | --- |
| Program RAM, work RAM, debug device | 3.163 ms | 2.629 ms | -16.9% | 36.6 M |
| The above plus terminal and video | 4.519 ms | 4.337 ms | -4.0% | 22.2 M |

The five runs of each side were within 2% of each other. (The baseline table above was taken on a quieter day: its eager
figures are lower, so compare these rows with each other and not with that table.)

Against real time, a 96,103 clock run takes 4.475 ms on the real 21.477 MHz master clock. The RAM-and-debug set now runs at
1.70 times real time (1.41 before). The full device set runs at 1.03 times real time (0.99 before), so it has about 3%
headroom where it had none.

*Correction (E2.1):* the real-time figures in this section took one poll to be one master clock (21.477 MHz). A poll is
one CLKI cycle (10.74 MHz), twice as long, so each real-time ratio above is about twice as favourable as stated: the full
device set runs at about 2 times real time, and the RAM-and-debug set at about 3.4 times.

What happened, and what is left:

- RAM and the debug device are lazy, and a lazy device is polled on a clock only when the address is in its range and the strobe is up (#678), when one of
  its scheduled events is due, or when reset is asserted. A request held through wait states is therefore still served:
  the device is polled when the request starts, and again when its event comes due. That is the whole of the 17% on the
  first row.
- The second row gains only 4% because the terminal and the legacy video device are still polled every clock: together they
  are 1.7 ms, 39% of the run, while doing nothing for this program. The terminal could become lazy, but the legacy video
  device is being replaced by SIRCADA (E4), written lazy-first, and its per-clock renderer is not worth converting.
  Removing that cost is the main saving still available, and it arrives with E4.
- The rest is the bus and the CPU themselves. The CPU and devices driven with no bus run the same program in 1.59 ms, so the
  bus is about 38% of the RAM-and-debug run; see the sections below for what was tried to reduce it.
- Run-ahead (batching CPU phases without polling the bus) was measured at an upper bound of 3 to 4% and dropped. See
  "Where the time goes".

## The browser build

Taken on 31 December 2026: `frontend_web` built as its `Makefile` builds it, `rustc 1.101.0`, run under Node 24.13 (V8)
on an Apple M1 Pro, with the system ROM and the demo cartridge. Each scene is reached by pressing A from frame 500, 45
frames apart, and then run for 500 frames (the first for 450, from frame 100). The figure is the mean time of
`sirc_run_frame`, the median of three runs alternating the two builds. A frame has 16.6 ms. Drawing the picture on the
page is not included.

| Scene | Before | After | Change | Native, before | Native, after |
| --- | --- | --- | --- | --- | --- |
| Towers | 18.9 ms | 16.7 ms | -12% | 10.1 ms | 6.6 ms |
| Swarm | 18.7 ms | 17.1 ms | -9% | 9.9 ms | 9.2 ms |
| Shadows | 15.7 ms | 14.6 ms | -7% | 9.3 ms | 8.6 ms |
| Sunrise | 16.2 ms | 15.0 ms | -8% | 9.0 ms | 8.9 ms |
| Night | 10.6 ms | 10.6 ms | -1% | 6.4 ms | 6.7 ms |
| Ray tracer | 27.1 ms | 24.0 ms | -11% | 13.8 ms | 12.7 ms |
| Ocean | 14.3 ms | 13.5 ms | -6% | 8.1 ms | 7.8 ms |
| Quake | 16.7 ms | 15.4 ms | -8% | 9.6 ms | 8.9 ms |
| Board | 19.5 ms | 17.6 ms | -10% | 9.9 ms | 9.0 ms |

The native figures are one run each of `sirc_vm --release` with no window, so read them more loosely.

**`wasm-opt -O3`** (Binaryen 134) on top of that, measured the same way and at the same time as a second run of both
builds above, which is why their figures differ a little from the first table. The module is 28% smaller too. `-O4` was
no better.

| Scene | Before | Bus change | With `wasm-opt` |
| --- | --- | --- | --- |
| Towers | 19.2 ms | 16.8 ms | 16.1 ms |
| Swarm | 19.0 ms | 17.3 ms | 16.1 ms |
| Shadows | 16.0 ms | 14.7 ms | 13.8 ms |
| Sunrise | 16.5 ms | 14.9 ms | 14.1 ms |
| Night | 10.9 ms | 10.5 ms | 9.9 ms |
| Ray tracer | 27.7 ms | 23.9 ms | 22.1 ms |
| Ocean | 14.5 ms | 13.6 ms | 12.9 ms |
| Quake | 16.9 ms | 15.7 ms | 14.8 ms |
| Board | 19.3 ms | 17.6 ms | 16.7 ms |

The change: the bus merged all 18 pins of what each idle device held, on every clock with an access. Only interrupt lines
can be held, so it now ORs one byte a device.

**Where the time goes** (`node --cpu-prof`, before the change): `BusPeripheral::poll_all` 32 to 40%,
`CpuPeripheral::poll` 13 to 15%, `VideoDevice::render_cycle` 9 to 15% (more with its sprite and fetch functions), then
RAM and the sound chip at 3 to 5% each. No one function is left that is obviously doing too much.

**Tried and not kept.** Differences under about 5% moved between builds whose code barely differed.

- `opt-level` 2 and `s` are 30 to 45% slower than 3. Without `simd128` it is about 25% slower.
- `+tail-call` changed nothing.
- `-C llvm-args=-inline-threshold=1000`, `repr(align(8))` and `repr(align(16))` on `BusAssertions`, resolving the region
  decode once a clock, returning early from `raise_hardware_interrupt` when no line is up, and filling the picture in
  place: no gain that held across scenes.

**Not tried.**

- Profile-guided optimisation. Natively it gave 17 to 30% (below), but the toolchain ships no profiler runtime for
  `wasm32-unknown-unknown`.
- Packing `BusAssertions` into a few words, so that returning and merging it costs less. It touches every device.
- Rendering on another thread (issue 802). The page would need cross-origin isolation headers, and rendering is too small
  a share to bring the ray tracer to 16.6 ms by itself.

## Lazy video (E3.10, #777)

Taken on 24 December 2026, `benches/full_system.rs`, the old and new video device alternating on the same machine, two
runs of each; the table gives their mean.

| Devices on the bus | Video polled every clock | Video lazy | Change |
| --- | --- | --- | --- |
| Program RAM, work RAM, debug device | 3.22 ms | 3.15 ms | none (no video device) |
| The above plus video | 4.40 ms | 3.95 ms | about -10% |

The device draws the same pixels as before, in one stretch when it is next polled, so what is saved is the cost of going
through the bus on every clock. The benchmark's program ends before the first frame does, so the benchmark now brings
every device up to date when the program exits. Without that a lazy device draws nothing at all, and the saving looks
about twice as large. The picture is left off, as it is at reset, so this is the cost of drawing blank lines.

## Removing the lazy opt-in (E3.9, #584)

Taken on 24 December 2026, `benches/full_system.rs`, four alternating runs of each build; the table gives their mean.

| Devices on the bus | With the opt-in | Without | Change |
| --- | --- | --- | --- |
| Program RAM, work RAM, debug device | 3.12 ms | 3.25 ms | about +4% |
| The above plus video | 3.89 ms | 4.12 ms | about +6% |

The bus does the same work per clock as before, since every device on it had already opted in. A second measurement
with a separate timing harness, six alternating runs of the same workload, did not reproduce the slowdown: 3.03 ms to
2.97 ms without video and 3.98 ms to 3.95 ms with it. The cause of the difference in the benchmark is not known. How
the loop compiles is one possibility, not checked; putting the old condition order or loop shape back did not recover it.

## Quiet clocks, the sound chip and compiler options

Taken on 24 December 2026 with a game-like load: `sirc_vm --release` with SIRCADA, SIRCAS and the debug device, no
window, running a program for 600 frames (10 s of console time; the game demo for 900, 15 s). Best of five runs,
alternating builds. "Everything" is 128 sprites, four backgrounds, sound, VRAM rewrites, line interrupts and a CPU that
never sleeps; "idle" is the same program with all of that off and the CPU waiting for the frame.

| Build (each includes the ones above it) | Everything | Idle | Game demo |
| --- | --- | --- | --- |
| Before | 9.45 s | 5.10 s | 12.05 s |
| Sound chip not clocked when it cannot interrupt | 8.04 s | 5.09 s | 10.26 s |
| Devices skipped on quiet clocks | 7.37 s | 2.76 s | 7.30 s |
| `codegen-units = 1` | 6.49 s | 2.22 s | 6.44 s |
| Profile-guided (not adopted) | 5.40 s | 1.63 s | 5.00 s |

- **Quiet clocks.** Idea 4+2 of #677 again, and now a large gain. Then the bus had three devices and the program in the
  benchmark kept it busy; a whole machine has more devices and a program that spends most of its time asleep.
- **Profile-guided optimisation** was trained on the same three loads it was measured on, so read its figure as the best
  case. It needs a training step in the build: `-Cprofile-generate`, run, `llvm-profdata merge`, `-Cprofile-use`.
- `panic = "abort"` was only measured together with `codegen-units = 1` and added nothing visible. `target-cpu=native`
  did nothing.

`benches/full_system.rs`, four alternating runs of the build before and after the first three changes, mean:

| Devices on the bus | Before | After | Change |
| --- | --- | --- | --- |
| Program RAM, work RAM, debug device | 3.24 ms | 3.01 ms | -7% |
| The above plus video | 4.10 ms | 3.70 ms | -10% |

## Where the time goes (E3.4, #579)

Measured on 20 December 2026, on the byte-sieve program (96,103 clocks), with RAM, work RAM and the debug device on the
bus, after devices became lazy (E3.5). Compare numbers within this section only.

**What the CPU does each clock.** Classifying every clock by the merged bus output:

| Clock | Share |
| --- | --- |
| No bus access: the CPU is running an internal phase (runs of 1, 2 or 4 clocks) | 47.1% |
| A request is presented and not yet acknowledged (the first clock of a 2-clock program RAM access) | 25.0% |
| A request is acknowledged: the access completes | 27.9% |

**Where the time goes.** `sample` on the release benchmark binary (`full_system --bench --profile-time 25`), by time at
the top of the stack:

| Function | Share |
| --- | --- |
| `BusPeripheral::poll_all`, the loop itself (merging, the segment loop, bookkeeping inlined into it) | 39% |
| `CpuPeripheral::poll` | 33% |
| the processing unit's `Executor::step` | 17% |
| `RamDevice::poll` | 5% |
| `RamDevice::next_event_cycle`, `held_outputs` and the CPU's `take_reset_request` | 3.5% |

**What the bus costs in total.** Driving the CPU and the same three devices directly, with no bus (no segment loop, no
scheduling, no merging beyond OR-ing the outputs together), runs the same 96,103 clocks in 1.59 ms. Through the bus the same
run takes 2.72 ms. The bus machinery is therefore about 42% of the run, and that is the most any scheme can take out while the
CPU still runs every phase.

**An upper bound for run-ahead.** A throwaway prototype returned the CPU's output straight away on any clock where the CPU
makes no bus access and every device is idle, skipping the segment loop entirely. That is more than run-ahead could skip,
because it still polls the CPU each clock. It ran in 2.72 ms against 2.80 to 2.84 ms for the plain bus in the same session,
a saving of 3 to 4%, and was slower with the terminal and video on the bus (5.29 ms against 4.55 ms) because the check is
paid on every clock and never pays back while a device is polled eagerly. The idle-clock segment loop is therefore cheap; the
bus cost sits elsewhere, most likely on the access clocks and in the per-clock fixed work (the reset unit checks, the two
dynamic calls into the CPU, the 17-field merge). The profile does not break `poll_all` down further. A line-level profile
(samply or Instruments) is the next step if this is worth pursuing.

How to repeat it: `cargo bench -p sirc_vm --bench full_system --no-run`, run the binary it names with
`--bench --profile-time 25 "ram and debug"` and `sample <pid> 12 -file out.txt` from another terminal. The clock census
and the no-bus loop were throwaway programs that drove `poll_all` and the devices directly.

## Cutting the per-clock cost of `poll_all` (#677)

Each idea was tried on its own on top of the one kept before it, with `benches/full_system.rs` run four times and the
median taken, back to back in one session. This machine drifts by 1 to 3% between sessions (the same code read 2.635 ms,
then 2.612 ms, and 4.455 ms, then 4.310 ms), so only a change clearly bigger than that is a gain. Times are for the two
device sets: RAM, work RAM and debug, and everything the `sirc_vm` binary maps.

| # | Idea | RAM and debug | All devices | Kept |
| --- | --- | --- | --- | --- |
| 0 | Baseline (main after E3.7) | 2.805 ms | 4.529 ms | |
| 7 | Poll a lazy device only when it is addressed **with the strobe up** | 2.635 ms (-6%) | 4.455 ms (-1.6%) | **Yes** |
| 3 | Skip the address range decode on clocks with no strobe | 2.631 ms (no change) | 4.361 ms (within drift) | No |
| 4+2 | Cache the combined held outputs and the earliest event, and skip the segment loop when idle with no strobe | 2.676 ms (+1.6%) | 4.581 ms (+2.8%) | No |
| 2 | Skip merging a segment's held outputs when they are empty | 2.668 ms (+1%) | 4.549 ms (+2%) | No |
| 1 | Skip the CPU's `take_reset_request` call (upper bound: call deleted, resets broken) | 2.616 ms (0%) | 4.460 ms (0%) | No |
| 8 | `codegen-units = 1` | 2.640 ms (+1%) | 4.354 ms (+1%) | No |

The step that is kept was the one the profile did not point to. The CPU leaves the address on the bus through phases that
make no access, and a lazy device was polled whenever it was merely addressed, which is about half of all clocks for RAM.
Real chip selects include the strobe, so a lazy device is now selected only when the address is in its range and the strobe
is up.

Everything else was already done by the compiler or the branch predictor, or cost more than it saved. In particular the
per-clock reset call, the held-output merge and the range decode are not where the time goes. Not tried: packing the
`BusAssertions` flags into one integer, and replacing `Box<dyn Device>` with an enum so the hot devices inline. Both are
large changes that touch every device, and the results above suggest the fixed per-clock work is not dominated by the things
they would change. A line-level profile would be the way to decide.

With step 7 kept and the same CPU and devices driven with no bus still at 1.59 ms, the bus is about 38% of a run
(2.61 ms through it).

## Speed Improvement Log

### 29th May 2024

1. Tried inlining common shared instruction decoding functions - no change
2. Enable LTO - 30% improvement (makes sense due to how modular everything is) - thin LTO doesn't work as well for some reason
3. Tried rayon to parallelise the bus device processing (poll_all).- It had way too much overhead in a tight loop. The benchmark reported a +91897% time increase
4. Tried changing phase in CpuPeripheral::poll to a simple integer and pass integers around instead of enum references. It didn't affect performance but made it less readable. The optimiser is good!

Roughly 1.6220 ms -> 1.0487 ms = 35% speedup!

### 30th May 2024

1. Tried to rework the main loop so that the CPU could be polled at the same time as the other devices. I realised this can't work because the CPU is has to output an address for the devices for the devices to output data. In a real system everything would happen at once and then settle and then be latched at the next clock, but in a simulation on a turing machine I don't think this can be done efficiently.

### 31st May 2024

1. Did a refactor to get better reporting on simulation time vs expected time and got 4% performance improvement. I think because the bus polling loop was moved to the CPU module and so the hot path doesn't go over the crate boundary. It might mean that there will be less of a performance hit going to thin LTO now too

## Observations

### Byte Sieve

#### Instruments

```
cargo instruments --bench byte_sieve -t time --release -- --bench
```

- Only has two devices on the bus, the program ROM and the memory mapped scratch file
- 53% of CPU time in the CPU simulation and 47% in the bus devices
  - This would probably be more skewed in other examples with more devices
- Finding it hard to track down where all the CPU time in the bus is going, once I expand the `poll_all` node, about half the time goes missing.
- There is some missing time in the CPU code too. It kind of seems that it just does a lot of work. I think I might need a try a different profiler with a higher resolution.
- After enabling LTO the profile changed a lot. It seems like a lot of functions that were hot paths like the instruction decode functions got inlined
- 5% improvement in passing bus assertions in to the poll_all function instead of using a field on the struct to store it

#### Flame graph

- Doesn't seem to profile across crates, so it basically just tells me the CPU time is going to `poll` and `poll_all`

#### samply

```
samply record --rate 1997 target/release/deps/byte_sieve-976bfd0ddf1734b5 --bench
```

- Responsive UI, actually maps to the code properly so you can see hot spots and has both call tree and flame graph. I think this is probably the winner although you have to run the actual benchmark binary, rather than go via cargo
