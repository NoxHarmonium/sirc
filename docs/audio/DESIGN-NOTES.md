# SIRCAS design notes

Rationale, precedents and measurements behind the SIRCAS manual. The manual itself is written as a period hardware reference and
must not carry any of this. `STATUS.md` records the model's implementation status and every decision; this file records why.

## Overall shape

* **Six voices, one filter.** Six eight-bit PCM voices with a single shared resonant filter is a deliberate cut-down of the usual
  console sound chip: the filter is the expensive part (three coefficient multiplications a sample), so it is shared, and a
  voice either feeds it or the dry mix. Any voice can also be a modulation source, so the chip has no dedicated LFO or
  modulator hardware: a voice is spent instead.
* **Dedicated external memory.** 64 KB of static memory, controlled entirely by the chip, keeps the sound chip off the CPU's bus
  for sample data. That removes bus contention from the design: the CPU reaches the memory through a window, in slots reserved
  for it. Two 32K by 8 memories in parallel form the 16-bit word. The memory interface needs 34 pins, which is why the package
  is open (the draft considered 100-pin QFP).
* **Fixed 1:3 slot pattern.** Every eight `CLKI` cycles are four two-cycle slots: one for the sound processor, three for the CPU.
  Neither side can borrow, so CPU access time (two to five cycles) is independent of the audio workload. The cost is that the
  sound processor has 42 transactions per sample period. The model shows this is plenty: sample reads need at most six, leaving
  at least 36 for the sequencers.
* **Sample rate.** 21,477,272 Hz divided by 672 is 31,960.226 Hz: 336 `CLKI` cycles per output sample. A sample period of 336
  cycles divides into exactly 42 patterns, and the 48-bit serial frame at `CLKI`/7 fills it exactly.

## Playback

* **No interpolation.** Nearest-sample lookup needs no multiplier and no second read per voice. The cost is an error that depends
  on waveform length: measured against an ideal waveform, playback error is about -18 dB for 32 entries, -24 dB for 64, -30 dB
  for 128 and -36 dB for 256, with non-harmonic components of about -30 to -48 dB (`resample_study`). The error does not depend
  on the note. Linear interpolation would cost about one 8-bit multiply per voice (about 60 clocks for six) and a second sample
  read. The budget could absorb it; it is not planned, and the lo-fi grit is accepted as character.
* **Pitch table per instrument.** The 12-entry table scales a sample of any recorded rate to the right pitch, and lets one sample
  serve several instruments. Notes are 12 per octave over ten octaves, with the octave a left shift.
* **Raw additive `FINE` and pitch modulation.** Simple and cheap, but the size of a raw unit depends on the octave: a `FINE` of
  4095 is 1313 cents at note 0 and 2 cents at note 119 (64-byte waveform); vibrato with `M = 127`, shift 0 is 773 cents at note 0
  and 1 cent at note 119. The alternatives, `FINE` before the octave shift and proportional pitch modulation
  (`SPI * M * 2^S / 2^16`, about 10 clocks per modulated voice), were measured and rejected for now in favour of the cheap
  form. In practice a vibrato that is set once for a lead voice's range sounds right: a shift of -2 gives about 16 cents at G4
  and 8 at G5.
* **Retrigger.** A hard retrigger restarts the waveform at its first value at the new level. The model flushes the fetch
  pipeline at retrigger so the previous byte is not played at the new gain (a one-frame click found in the demo). A step
  remains by nature; instrument design avoids it (waveform from a zero crossing, decay to silence between notes).

## Envelope and portamento

* **Envelope clock.** One update every 64 samples (2.002 ms) per voice, staggered so no two voices update in the same sample.
  Step 255 gives a 32 ms full-scale attack and step 1 gives 8.2 s.
* **First step at note-on.** The draft left the level at 0 until the voice's next update. Measured first audible frame was 59
  frames (1.85 ms) for an attack of 0, so up to 2 ms of a drum's attack was lost, by a different amount each time. Taking the first
  step at note-on makes an attack of 0 audible after three frames (the output pipeline). Approved departure from the draft.
* **Portamento on the envelope clock.** The draft steps portamento once per sequencer tick. A demo with 125 ms ticks made a
  kick held at 494 Hz for 250 ms (a cowbell) and a lead that never reached its target notes. With a 2 ms step a glide is smooth at
  any tempo, runs with the sequencer stopped, and `PORTA_RATE` is raw units per 2 ms. Longest glide is the distance times 2 ms:
  an octave from A0 is at most 7.2 s, but a semitone from A0 is at most 0.43 s. A 12.4 fixed-point rate would give 16 times
  longer maximums; not done. Approved departure from the draft.

## Filter

* **Topology.** Chamberlin state-variable form, `f = cutoff/256`, which reproduces the draft's 5.3 kHz maximum
  (`fc = (fs/pi) asin(f/2)`). It is cheap: three shift-and-add multiplications a sample.
* **Cutoff is linear and coarse at the bottom.** About 20 Hz a step: the first step is an octave, a step at 636 Hz (register
  32) is half a semitone. Alternatives (a wider internal coefficient through an exponential table, about 24 more clocks) were
  declined as character; decision 1 in `STATUS.md`. Listening to the demo's sweep of registers 1 to 90 found no artefacts or hiss at the start of the sweep:
  it sounded like a high-resonance filter.
* **Arithmetic.** 24-bit state with four fraction bits, truncating shifts, saturating sums. Measured SNR of a 440 Hz sine through
  the low-pass: 54 dB at register 8 and 87 to 103 dB at registers 32 to 255 with bare truncation; round-to-nearest gives 75 dB at
  register 8. Residual after a loud impulse is within 5 LSB. `R = 255` holds a constant-amplitude oscillation for the
  5 seconds tested at every cutoff and rounding mode. Bare truncation was chosen as the cheapest.
* **Cutoff 0** freezes the state. Free, deterministic and recoverable; kept.

## The converter

The target converter is the Philips TDA1543 (product specification, February 1991), the economy version: a dual 16-bit current-output
converter in an 8-pin package, standard I2S input (two's complement, any word length, most significant bit first), a single +5 V
supply and no system clock input, so `SCK` is not needed for it; SIRCAS keeps the pin for converters that do need one. Limits are
far from the design: a bit clock cycle of 108 ns or more and 22 ns high and low (SIRCAS: 931 ns or more), set-up of 32 ns and hold of
2 ns. The earlier choice was the hi-fi TDA1541A, which needs +5 V, -5 V and -15 V supplies and costs more; the 16-bit slot format works
with either. The outputs are currents that need an I/V stage. The serial slot is exactly 16 bits wide: 32 bit clocks a frame, of 10
and 11 cycles alternately, since 336 / 32 is not a whole number of cycles (`STATUS.md`). The sample rate is not oversampled, so the
board needs a steep analogue filter.

## Mixer

* Maximum voice gain is 4079/4096 (-0.036 dB) and a pan of 255 leaks 1/256 (-48 dB) to the other side. Both are inaudible and
  fixing them costs an adder; left as they are (decision 8). The pan law is linear: centre is -6 dB per side.
* Cycle budget under the model's shift-add costs (coefficient bits plus two clocks per multiplication): six dry voices 216 of 336
  clocks, six filtered 156, worst case with every cached gain invalidated in one frame 276. The draft's estimates were 286 and
  238; the model is less pessimistic, so its figures are a lower bound. Either way there is room.

## Sequencer

* **Tick work.** A voice reads one word per instruction and up to nine more per new-instrument note. Worst case (four new-instrument
  notes in a tick) is 44 reads a voice, 264 for six, which 36 spare slots a sample period deliver in 8 sample periods. A usual
  `INST FINE NOTE WAIT` voice is 13 reads. Measured, the smallest tick that never overran with six voices all running the
  program was 7 samples for the worst program and 2 for the usual one.
* **Missed tick.** The channel drops the tick (its `WAIT` is not decremented) and `MEM_OVERRUN` is set. Catching up was
  rejected as risking a spiral (decision 7).
* **Counted END.** Compared with `>=`, which removes the "counter already above `N`" case.

## Effect players

Full proposal and acceptance criteria: `SFX-CHANGE-PROPOSAL.md`. This is why the manual says what it does.

* **Why not borrow a voice.** The draft's recipe was to clear `SEQ_EN`, play the effect with `COMMAND`, and set `SEQ_EN` again.
  That is destructive: the effect replaces the voice's instrument, note and envelope, and the music on that voice has a hole
  where the effect was. A program could save and restore `SEQ_PC`, but not the sample position or envelope. Shadow registers
  that took precedence over the sequencer's were considered and rejected in the draft (section 14.4), and rejected again here: a
  full second copy of each voice's state costs more than the problem is worth.
* **Two players, not six.** An effect player is a cut-down voice: position, step, length, volume, pan, target. It has no
  sequencer, instrument fetch, envelope, portamento, LFO or filter feed. Six of them would be twelve PCM streams and 780 to 900
  more register bits; two are 232 bits of core state (116 each: 16 start, 16 length, 32 position, 32 step, 8 volume, 8 pan,
  3 target, 1 active), around 260 to 300 with command state. Two simultaneous effects are enough for a game of this kind, and
  either may take any voice.
* **Only the dry output is masked.** The mask is a per-voice dry-mix gate and not a change to the voice, so the voice
  needs nothing saved. A filtered target keeps feeding the one shared filter, because subtracting one voice from a shared filter's
  output is not possible without a second filter. The effect is therefore heard beside the filtered music; that is deliberate and
  documented. A modulation source is unaffected, which keeps other voices' vibrato and sweeps correct during an effect.
* **Fetch skipping.** A masked dry voice has no consumer for its sample byte, so an implementation may skip the read; its position,
  envelope and sequencer must still advance. This is not visible to software, except at the end of an effect: a voice whose reads
  were skipped must read a fresh byte before it is heard again, and the manual gives that as one silent output sample. The
  manual bounds sample reads at eight a period (six voices plus two players) and gives the sequencer at least 34 slots.
* **Cost estimates.** Exploratory figures of 16 December 2026: 296 of 336 DSP clocks in the worst two-effect case enumerated (four
  dry and two modulation or filter voices); about 1,300 to 2,400 gate equivalents for the storage of two players at 5 to 8 gates a
  bit. These are order-of-magnitude hypotheses from a behavioural prototype, not synthesis results, and are not stated in the manual.
* **Arithmetic.** `sample * volume` is an 8x8 multiply with no envelope, so the effect path is about 20 DSP clocks against 24 for a
  dry voice. The level at volume 255 matches a voice at full envelope and volume (99.6 % of the byte), which keeps the two
  comparable by ear.
* **Pitch.** The step is 16.16, high word first, like the pitch table entries, so the program computes it in the same way.
* **Writes while playing.** Refusing writes to the sample, step and target while active avoids a second copy of those registers. Only
  volume and pan, which fade and place an effect, are live.
