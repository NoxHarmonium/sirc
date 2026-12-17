# SIRCAS status, findings and open questions

Working record for the future SIRCAS manual (`docs/audio`). Like `docs/video/STATUS.md`, it holds everything that must
stay out of the manual's chapters: what the reference model implements, which open points the model resolved and how,
and what it measured. The source of truth for the intended design is the draft specification
(`SIRCAS-draft-specification.md`, draft 0.1); this file records where the prototype confirms, refines or disagrees with it.

## The prototype

`sirc-vm/device-audio` is a behavioural reference model, **clocked at `CLKI` resolution** (one bus `poll` = one `CLKI`).
It is not RTL and produces no sound on the host yet; it captures the stereo output frames for inspection.

| Part | File | What it models |
| --- | --- | --- |
| Engine | `src/core.rs` | 8-clock SRAM schedule (audio slot + three CPU slots), 336-clock frames, registers, sequencer, instrument/SPIT loads, PCM fetch, 12-bit envelopes (staggered), portamento, modulation, mixer, DSP cycle accounting, `MEM_OVERRUN`, `IRQ3` |
| Filter | `src/filter.rs` | Chamberlin state-variable filter, fixed point with selectable width, fractional bits and rounding, plus a float reference |
| I²S | `src/i2s.rs` | Frame serialiser/deserialiser for any BCLK divider and slot width |
| Bus | `src/lib.rs` | `AudioDevice`: registers acknowledged at once, RAM held for a CPU slot, `IRQ3` on the bus |
| Test kit | `src/testkit.rs` | Sequencer assembler, waveforms, pitch tables, RAM builder |
| Tests | `tests/acceptance.rs`, `tests/bus.rs` | All twelve acceptance tests of draft section 16, plus the real bus path |
| Studies | `examples/filter_study.rs`, `examples/budget_study.rs`, `examples/resample_study.rs` | The measurements quoted below |
| Demo | `examples/render_demo.rs` | Renders a 28 s six-voice piece and per-voice stems to WAV (`-- <output dir>`) |

Run it:

```bash
cd sirc-vm
cargo test -p sirc_umf -p device_audio
cargo run --release -p sirc_umf --example filter_study
cargo run --release -p sirc_umf --example budget_study
cargo run -p sirc_vm -- --enable-audio ...   # maps SIRCAS at 0x00800000, 0x10000 words
```

## Acceptance tests (draft section 16)

| # | Test | Result |
| --- | --- | --- |
| 1 | RAM slot determinism | **Pass.** 3000 random-phase CPU accesses give identical latencies idle, with six voices playing, and with the sequencer overloaded. CPU RAM latency is 2 to 5 `CLKI`. |
| 2 | PCM deadlines | **Pass.** Six channels at 3.75 bytes/sample over 2-byte loops, 4000 frames: no misses. PCM needs at most 6 of the 42 audio slots per frame. |
| 3 | Burst of six `INST;FINE;NOTE;WAIT` | **Pass.** Worst tick-to-note latency 568 `CLKI` (1.7 frames, 53 µs). No overrun at `SEQ_PERIOD` 666. |
| 4 | Overload | **Pass.** Sticky `MEM_OVERRUN`, dropped ticks counted, CPU slots untouched, no PCM miss. |
| 5 | Sequencer | **Pass.** `WAIT`, signed `GOTO`, 8-instruction cap, `END 0`, counted `END`, `SEQ_PC` rewrite, `IRQ3` level and W1C. |
| 6 | Direct notes | **Pass** under the policy chosen below. |
| 7 | ADSR and portamento | **Pass.** Updates every 64 frames per channel at six distinct phases; exact `ATTACK` step; glide once per 2 ms envelope update without retrigger (the draft says once per tick; see Decisions, number 9). |
| 8 | Modulation | **Pass.** Lowest source wins; mutual feedback is deterministic. |
| 9 | Filter | **Pass** for determinism and saturation. Numerics: see findings. |
| 10 | DSP cycles | **Pass.** Maximum 276 of 336 with every cached gain invalidated every frame. |
| 11 | Output formatting | **Pass.** Clips at +32767 / -32768; I²S round trip is bit-exact for both formats tested. |
| 12 | Reset | **Pass.** |

## Findings

### Memory scheduling is comfortable

* The 1:3 slot ratio gives the audio engine 1.34 M transactions/s and the CPU 4.03 M words/s (8.1 MB/s).
* PCM needs at most one word per channel per frame, so six of 42 slots. The sequencer always has at least 36.
* Smallest sustainable `SEQ_PERIOD` with all six channels running the same program:

| Program | Min `SEQ_PERIOD` | Max tick rate |
| --- | ---: | ---: |
| Worst case: four `NOTE`s per tick, different instrument each time | 7 | 4.6 kHz |
| `INST;FINE;NOTE;WAIT 1`, instrument cache on or off | 2 | 16 kHz |
| Portamento `NOTE;WAIT;NOTE;WAIT` | 2 | 16 kHz |

  A realistic tick (50 to 200 Hz) uses well under 1 % of the audio slots. The instrument cache halves the control reads
  but does not change feasibility, so the tag comparison could be left out of the hardware.
* CPU latency to RAM is 2 to 5 `CLKI` whatever the audio does, and register accesses cost no wait.

### The DSP budget has headroom

Under the model (shift-add multiplier = coefficient bits + 2 clocks, filter block always running):

| Scenario | Model | Draft estimate |
| --- | ---: | ---: |
| Six dry | 216 | 286 |
| Six filtered | 156 | 238 |
| Three dry, two filtered, one modulator | 186 | 263 |
| Five dry, one volume modulator | 206 | 289 |

Add 10 clocks per channel whose cached gain is recomputed in that frame (worst case 60, giving the 276 maximum above).
The model is less pessimistic than the draft, so its absolute numbers are a lower bound. Even adding the draft's overhead
the sums stay below 336, leaving roughly 50 to 120 clocks to spend.

### The filter

* **Topology.** Chamberlin with `f = cutoff/256` reproduces the draft's 5.3 kHz maximum exactly
  (`fc = fs/π · asin(f/2)`). Update order used: `low += f·band; high = in − low − q·band; band += f·high`.
* **Cutoff resolution is the weak point.** `f` is linear in the register, about 20 Hz per step. One register step is an octave
  at the bottom (1 to 2), a fifth from 2 to 3, a semitone at 16, 0.5 semitone at 32. Cutoff sweeps below about 600 Hz will
  step audibly, and an 8-bit modulation target makes it worse.
* **Resonance** behaves as intended. `Q` runs from 1.2 (R = 0) to 16 (R = 254), peaking +24 dB. `R = 255` (zero damping) holds a
  constant-amplitude oscillation for the full 5 s tested at every cutoff and every rounding mode, with no decay or growth.
* **Quantisation.** Four fractional bits are acceptable. SNR on a 440 Hz sine:

| Cutoff reg | Floor, 4 bits | Nearest, 4 bits | Floor, 8 bits |
| ---: | ---: | ---: | ---: |
| 8 | 54 dB | 75 dB | 78 dB |
| 32 | 87 dB | 99 dB | 111 dB |
| 128 | 103 dB | 99 dB | 127 dB |

  The worst case is a low cutoff with bare truncation (54 dB).
* **Truncation bias is small.** After a loud impulse and 5 s of zeros, the output settles within 5 output LSBs (bare shifts), 2 LSBs
  (round to nearest). There is no runaway drift.
* **Dead zone.** At very low levels and a low cutoff, truncation toward zero swallows the signal (a 4-LSB input at register 4 is
  lost entirely). Round-to-nearest keeps it. Bare floor gives a spurious +2.9 dB.
* **Saturation** works as specified. A full-scale square wave into `R = 255` saturates the states thousands of times but never
  wraps and stays bounded.
* **Cutoff 0 freezes the state.** The low-pass output holds its last value forever (a sample-and-hold). That is deterministic,
  but a program that parks the cutoff at 0 can latch a DC offset. See the questions.
* **Width trade-off.** 24 bits with 4 fractional bits leaves 20 integer bits, enough for the sum of six full-scale channels.
  Eight fractional bits in 24 bits leaves only ±32768 of headroom, which the six-channel sum exceeds. Better numerics need a
  wider state (28 bits).

### Pitch law: raw additive units are not musical

* `FINE` as raw 16.16 units added after the octave shift spans ±1313 cents at note 0 but only ±2 cents at note 119. A fixed
  register value means a different detune in every octave.
* Applying `FINE` before the octave shift gives the same ±1313 cents (more than an octave) in every octave, with 0.25 to 0.48 cents
  per step. Fine resolution, but a much larger range than detuning needs.
* Additive pitch modulation (`M << (S+4)`) at `M = 127, S = 0` is 773 cents of vibrato at note 0 and 1 cent at note 119.
  Proportional modulation (`SPI·M·2^S/2^16`, one extra 8-bit multiply per pitch-modulated channel, 10 clocks) gives a constant
  3.4 cents at `S = 0`, from 0.01 cent (`S = −8`) to 384 cents (`S = +7`), whatever the note.
* Portamento is linear in SPI, so it is a linear glide in Hz, not in semitones.
* **Longest glide on the envelope clock.** The slowest rate is 1 unit per 2.0 ms, so glide time is about the distance in SPI units times
  2 ms. For a 64-byte single-cycle table: an octave up from A0 takes at most 7.2 s, from A2 29 s, from A4 116 s (multiply by 4 for a
  256-byte table). The limit that matters is a short distance at low pitch: a semitone from A0 can take at most 0.43 s, from A1 0.86 s.
  If slow low-pitch slides matter, treat `PORTA_RATE` as 12.4 fixed point (16 times longer maximums, up to 4095 units per update; costs
  4 fractional bits per channel). Not done.

### Smaller points

* **Note onset (resolved).** The draft left the envelope at level 0 until the channel's next 64-frame update, so up to 2 ms of a
  sample's attack transient played into silence (measured first audible frame: 59 frames for `ATTACK = 0`). The model now applies the
  first envelope step at note-on: `ATTACK = 0` and `255` are audible after 3 frames (0.09 ms, the PCM pipeline). `ATTACK = 1` still
  takes 59 frames to become audible because level 1 gives a cached gain of 0.
* **Unity gain is unreachable.** Maximum `G = (4095·255) >> 8 = 4079`, so −0.036 dB.
* **Pan endpoints leak.** `pan = 255` leaks 1/256 (−48 dB) into the other side (measured 126 of 32250). Centre is −6.02 dB per side
  (linear law, constant amplitude).
* **Serial format (changed).** The draft used `BCLK = CLKI/7` with 24-bit slots: 16 data bits and 7 padding bits. The converter
  datasheet does not say how it treats bits after the 16th, so the manual now uses 16-bit slots, 32 bit clocks of 10 and 11
  cycles alternately (a mean of `CLKI/10.5`). A 16-bit slot cannot use a constant divider, since 336 / 32 is 10.5. The pattern
  repeats exactly every frame, so the instants of the edges do not jitter. The earlier `CLKI/7` and `CLKI/8` formats stay in the
  model for comparison and round-trip bit-exactly.
* **Loop shorter than `SPI`.** With the single-subtraction loop, any loop span shorter than the per-sample step is undefined. This
  is harmless for single-cycle waveforms below Nyquist, but it bites on short multi-cycle loops.

### Findings from listening to the demo

* **Portamento on the sequencer tick was too coarse (resolved).** The draft steps a glide once per sequencer tick. The first demo used
  125 ms ticks, so the lead held a note for 500 ms and moved in three coarse steps without reaching its target, and the kick sat at
  494 Hz for 250 ms (it sounded like a cowbell). Faster ticks fixed it, but made slow music need long `WAIT`s. The model now steps
  portamento on each channel's own envelope clock (every 64 frames, 2 ms), independent of the sequencer. See Decisions, number 9.
* **Model bug found and fixed: stale PCM byte at retrigger.** The byte already fetched for the previous note was played at the new
  note's gain, giving a one-frame spike on every retrigger (up to full scale if the old note had released). It appeared once the first
  envelope step moved to note-on (the envelope used to start at 0 and hide it). The fetch pipeline is now flushed at retrigger, with a
  regression test.
* **A hard retrigger is still a step.** A new note restarts its waveform at its first value at its new level, so the output jumps from
  wherever the previous note was. With a sustained arpeggio the step is about 40 % of the peak (mean 2356 of 5807). A voice whose
  envelope decays to silence before the next note has no step (mean 261, the same as ordinary mid-note steps). Waveforms that start at
  a zero crossing help. This is inherent to a single voice retriggering; it is an instrument-design matter, not a chip defect.
* **No interpolation: playback error is set by table length.** Nearest-neighbour playback of a 64-entry table has an error of about -24
  dB against an ideal waveform (-30 dB once the constant half-entry delay is discounted) and non-harmonic components near -36 dB. That
  is the subtle ringing heard on a 64-byte arpeggio. The error falls about 6 dB per doubling of the table: 256 entries give about -36 dB
  and non-harmonic components of -40 to -48 dB. It does not depend on the note. Use tables of 256 entries or more for clean tones.
  Linear interpolation would cost about one 8-bit multiply per channel (about 10 clocks, 60 for six) plus a second sample fetch, which
  the DSP and RAM budgets could just absorb, but it is not planned.

## Choices the model made for the open points

Every item here is my pick, made so tests could be deterministic. They are all easy to change.

| Open point | Prototype behaviour |
| --- | --- |
| `WAIT n` | Sets a counter and ends the tick; the next instruction runs on the tick where the counter reaches 0. `WAIT 0` is a no-op. |
| `END N` comparison | Halts when the shared counter is `>=` N, which removes the "already greater" case. Counter saturates at 255. |
| 8-instruction budget | Every fetched instruction counts. On exhaustion the channel stops for the tick and resumes at its PC on the next one. |
| Missed tick | A channel still busy at the next tick drops that tick (its `WAIT` is not decremented), and `MEM_OVERRUN` sets. |
| `SEQ_PC` write while busy | Aborts any in-flight fetch or load; effects already committed stay. |
| Direct commands | One pending `COMMAND` per channel, last write wins. With `SEQ_EN = 1` the direct `COMMAND`, `INSTR` and `FINE` writes are discarded. |
| Instrument load | Words 0 to 6, then two `SPIT` words. Reloaded only when the instrument number changes (`instrument_cache`, switchable). |
| Instrument layout | ADSR bytes MSB first (`ATTACK` high). `LOOP_ENABLE` is bit 15 of word 6. |
| `SPIT` entry | High word first, at `SPIT + 4·(note mod 12)`; `SPI = entry << (note / 12)`. |
| `FINE` | Applied when the `NOTE` is processed, after the octave shift (`FinePolicy`, switchable). |
| Portamento | Glide only if same instrument, `PORTA_EN`, and the channel is sounding. Otherwise a full retrigger. One step per envelope update (2 ms) toward the target, clamped so it never overshoots. |
| Retrigger | Position 0, envelope level 0, attack phase, then the first envelope step is taken immediately. |
| Envelope | Zero attack, decay or release step means instantaneous. Sustain 8 to 12 bits as `(S<<4) | (S>>4)`. |
| Modulation scale | Internal `M` is the top 8 bits of the post-gain sample. `K` = 4 for pitch and cutoff, 0 otherwise. One frame of delay. |
| Reserved `FILTER_CONFIG` `11` | Behaves as low-pass. |
| SRAM power-up | Seeded noise, so no test can depend on zeros. |

## Decisions

Rule of thumb from the project owner: take the cheapest or simplest option now, and revisit it once the prototype has been
heard if it sounds really bad. A little character in the sound is fine.

| # | Topic | Decision |
| --- | --- | --- |
| 1 | Cutoff resolution | Keep the 8-bit linear cutoff. The coarse low end is part of the character; revisit after listening. |
| 2 | `FINE` and pitch modulation | Keep raw additive units. |
| 3 | Filter arithmetic | Bare truncation. |
| 4 | Cutoff register 0 | Keep the freeze: the state holds, `LP` outputs a constant. Costs nothing; documented behaviour. |
| 5 | Note onset | Apply the first envelope step at note-on (implemented). `ATTACK = 0` now reaches full level in about 0.1 ms. |
| 6 | DAC | Philips TDA1543, the economy version, replacing the hi-fi TDA1541A. See the next section. |
| 7 | Missed tick | Drop the tick (as modelled). |
| 8 | Unity gain and hard pan | Leave as is: maximum gain 99.6 % of unity, hard right leaks -48 dB. Document in the manual. |
| 9 | Portamento clock | **Departure from the draft:** step on the channel's envelope clock (every 64 frames, 2 ms) instead of the sequencer tick. `PORTA_RATE` is raw SPI units per 2 ms update. Glides now run with `SEQ_PERIOD = 0` too. Plain integer rate (no fractional bits). |
| 10 | `CLKI` range | **Proposed, approved for the manual:** 9.0 to 12.0 MHz around the 10.738636 MHz nominal (-306 to +192 cents, sample rate 26.8 to 35.7 kHz, a 2-cycle memory access of 222 to 167 ns). The device keeps a single clock domain; the system divides its oscillator into the range, so PAL needs no second audio clock. The limits are targets, not measurements: the maximum is set by the audio memory (two cycles per access), the converter and the silicon, the minimum by sound quality. Pitch tables must be built for the actual clock. The PAL `CLKI` is 10,640,685 Hz (the SIRCADA manual's PAL master clock of 21,281,370 Hz, divided by two), 15.9 cents flat of NTSC, and is inside the range. |
| 11 | Serial format | **Changed from the draft:** 16-bit slots, 32 bit clocks a frame of 10 and 11 `CLKI` cycles alternately, replacing 24-bit slots with `CLKI/7`. The datasheet of the target converter is silent about bits after the 16th. The mean bit clock is `CLKI/10.5`, 1.023 MHz at NTSC. |
| 12 | Effect players | **Design change, proposed (17 December 2026):** two shared raw-PCM effect players (`SFX0`, `SFX1`), each assignable to any of the six voices, replace the `SEQ_EN`-borrowing recipe of draft section 14.4. They mask only the target's dry output; its sequencer, envelope, portamento, modulation and filter feed carry on. Registers at `0x0070` and `0x0080`. Written into the manual (Chapter 9, Effect Players) and modelled in `sirc-umf` (`tests/effects.rs`). See `SFX-CHANGE-PROPOSAL.md`, and the choices below. |

### Effect players: choices made for the manual

The change proposal left these open. The manual takes the choice below; each is a proposal until approved.

| Point | Choice |
| --- | --- |
| Registers | Eight per player: `SFX_SAMPLE_START`, `SFX_SAMPLE_LENGTH`, `SFX_STEP_HI`, `SFX_STEP_LO`, `SFX_VOLUME_PAN`, `SFX_TARGET`, `SFX_COMMAND`, `SFX_STATUS`. All reset to 0. |
| Command | Bit 15 `PLAY`, bit 14 `STOP`; both set stops. `PLAY` while playing restarts from the beginning. |
| Status | Bit 15 `ACTIVE`, 1 from an accepted `PLAY` until the player has finished with the effect; it reads 0 from the start of the period in which the last sample is sent to the converter (the player's state, not the sound's). No done flag and no interrupt. |
| Writes while playing | Sample start, length, step and target are ignored while active (a read returns the value in use); `SFX_VOLUME_PAN` is heard from the period after the write, as is a `STOP`. No shadow bank. |
| Bad arguments | `PLAY` with length 0 or target 6 or 7 is ignored. A step of 0 repeats byte 0 until stopped. Addresses wrap modulo 65,536; the end test uses the full sum, as for voices. |
| Two players, one target | The dry voice is masked while either plays; both effects are mixed. |
| Arithmetic | `scaled = sample * volume` (a plain 8x8 multiply, +32,385 and -32,640 at volume 255), then the voice pan law. |
| Start latency | The first effect sample reaches the converter in the third sample period after the write's (the model's output is two captured frames after the write); the mask starts with the first effect sample. |
| Release | The target's dry output returns one sample period after the last effect sample, the period in which its current byte is fetched again. |
| Sequencer slots | Sample reads are 8 at most, so at least 34 slots a period serve the sequencers while both players play (36 otherwise); the tick table has two columns. |

### Target DAC: Philips TDA1543 (product specification, February 1991)

The console's converter is the economy TDA1543. It replaces the hi-fi TDA1541A (and the 1985 TDA1541 before it), which needed three
supplies. The SIRCAS manual names no converter; this is what the system manual uses.

* Dual 16-bit converter with current outputs, 8-pin DIP (a 16-pin SO version exists). Single supply, 3.0 to 8.0 V, 5 V
  typical, 50 mA typical. Full-scale output current 2.3 mA, sinking; reference output 2.2 V.
* Input is standard I2S: `BCK`, `WS` and `DATA`, two's complement, any word length, most significant bit first. `WS` low is left,
  high is right. SIRCAS's levels, signedness and framing match. It has no `SCK` pin.
* Limits: bit clock cycle 108 ns minimum, high and low 22 ns minimum, rise and fall 32 ns maximum, `WS` 192 kHz maximum, set-up
  of data and `WS` 32 ns, hold 2 ns.
* SIRCAS meets every limit: its bit clock periods are 10 or 11 `CLKI` cycles (931 ns or more), each half is at least one cycle
  (93 ns), and the sample rate is 31.96 kHz. The edges of `SD` and `WS` must still lead the rising edge of `BCLK` by 32 ns and
  trail it by 2 ns, which the SIRCAS manual leaves unspecified. Changing them on the falling edge gives at least 93 ns both ways.
* The 16-bit slot format also suits the TDA1541A, which is the dearer alternative.
* The sample rate (31.96 kHz) is not oversampled, so the board needs a steep analogue anti-image filter after the converter. That is a
  board matter, not a chip matter.

## The manual

The manual is in this directory (`main.tex`, `chapters/`): 14 chapters, a quick reference and an appendix of worked instrument and sequence examples (every figure is checked by
`sirc-vm/sirc-umf/tests/recipes.rs`), built with `make`. It follows the SIRCADA
manual's structure and voice and uses its preamble. It states the behaviour the model implements, including the choices
in the table above, as the intended behaviour; those choices are proposals until approved. Points the design has not fixed are
written "not yet specified" and not filled in: the package and pins, the timing of the audio memory strobes within an access (its set-up, hold and access-time figures are provisional targets, the same as the CPU's, in the package chapter), `SCK`, the serial
edge timing and `BCLK` duty cycle, the reset pulse width, the reset values of
registers not in the reset table.

## Not done

* No live audio in the VM. The model renders to WAV and ERENCE plays through the host sound card from a pre-rendered buffer;
  the VM itself only captures with `--audio-wav`. Real-time output is tied to the simulator's throttling (tracked as a GitHub issue).
* The effect players (decision 12) are modelled and tested (`tests/effects.rs`): state identity of the music with and without an
  effect for dry, sequenced, modulation-source and filtered targets, bit-exact return one frame after the effect, two effects
  on one voice, argument handling, address wrap, and six voices plus two effects (296 of 336 DSP clocks, 42 audio slots,
  no overrun). The model always fetches a masked voice's bytes, which the manual permits, so the skipped-fetch optimisation and
  its release prefetch are not exercised. Not yet checked: `NOTE` bursts with both effects at the shortest ticks, and the cost
  in gates. `SFX-CHANGE-PROPOSAL.md` lists the acceptance criteria.
* No SRAM electrical timing (chip enable, output enable, turnaround). Only the schedule is modelled.
* No converter edge timing, and the `SCK` frequency and phase (against the converter's Figs. 3 and 4) are not settled.
* The assembly path is covered by one program: `examples/erence` exports a song from ERENCE, links it with a loader and runs it
  on the SIRC-1 CPU in the VM; the captured audio matches the model's render. It exercises sequences and the window, not every
  register or the interrupt.
* The manual has had one review pass (below). It has not had a second pass, and no human has read it end to end.

## Review pass

Four fact-checkers (one per chapter group) and one cold reader were run over the manual. Every finding was checked against the model
before it was applied; two cold-read claims were wrong and were not applied (the +127 scaled value is 32,377, and the CPU window
latency of two to five cycles is right). Corrected:

* The loop start and the voice position are relative to the start of the sample, not of the memory; a voice has no length field.
* "A 12-entry pitch table in each instrument" is a table the instrument names, kept elsewhere in memory.
* A glide needs a voice that is *active*: envelope not inactive and sample not ended (the manual said only the envelope).
* `SEQ_PC` writes clear that voice's `SEQ_DONE` flag and restart its state whether or not `SEQ_EN` is set.
* `MEM_OVERRUN` covers a missed tick as well as a late sample read.
* The mix accumulators are limited to 20 bits after the filter output is added.
* The filter formula is the nominal cutoff (the pole frequency only at zero damping); the "silence" advice and the settling claim
  apply below resonance 255; filter volume 0 is the way to silence it.
* Modulation delay, "destination", the vibrato figures (17 and 8.5 cents peak for a sine of amplitude 127), the arithmetic of a
  tick in samples, the envelope time bounds and update offsets, the CPU window access time table, and the tick-limit table were
  made exact or added.
* Terms defined in Conventions: device versus sound processor, tick, envelope update, architecturally undefined, shift notation.

Not applied: the clamps on the modulation delta (cutoff 1024, pitch $2^{30}$), which cannot be observed because the final sums are
limited tighter; and the suggestion to rename `SPIT`, which is expanded once as the sample pitch table instead.
