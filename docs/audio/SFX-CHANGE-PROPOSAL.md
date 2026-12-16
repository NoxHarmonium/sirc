# SIRCAS — Shared SFX Override Change Proposal

**Status:** Architectural change handover; intended behaviour agreed in discussion, register encoding and timing details **proposed**, not ratified.  
**Date:** 17 December 2026  
**Audience:** FPGA/RTL feasibility agent and SIRCAS reference-manual agent.  
**Baseline:** `docs/audio/SIRCAS-draft-specification.md`, especially §§2, 4–6, 8–9, 11, 13–15; and the more developed work on GitHub branch [`claude/sircas-audio-manual-454b89`](https://github.com/NoxHarmonium/sirc/tree/claude/sircas-audio-manual-454b89), particularly `sirc-vm/sirc-umf/src/core.rs`, `docs/audio/STATUS.md`, and `docs/audio/DESIGN-NOTES.md`.

> **Purpose:** This is a *delta*, not a replacement for the SIRCAS manual. Incorporate these changes without undoing unrelated decisions made since the early draft (e.g. the current branch's DAC/serial format, envelope timing, and portamento timing). Any ambiguity introduced below is expressly identified rather than silently resolved.

## 1. Executive decision

Add **two shared, minimal, independently controlled, variable-rate raw-PCM SFX players**, called **SFX0** and **SFX1**. Each may be assigned to any of the six normal music channels (0–5). All six normal channels remain completely homogeneous. The SFX players are **not** sequencer channels and have **no ADSR, instrument/SPIT lookup, portamento, modulation source, or filter routing**.

Each SFX player contributes its own independently volume-scaled and panned signal **to the dry stereo mix**, replacing only the *dry audible contribution* of the channel it targets. The targeted music channel **continues operating without interruption**: the sequencer, playback accumulator, envelope, portamento and modulation run in the background; its contribution to the **shared filter also continues unaltered**. When the SFX ends, the music dry output becomes audible again at its *current* position, not from a restarted note.

A channel in modulation-source mode can be targeted by an SFX player. Its modulation signal continues to affect other channels, while the SFX is heard as ordinary dry audio. A channel routed to the filter can likewise be targeted: the *filtered music remains audible* and the dry SFX plays **alongside** it. **This is intentional, not a special-case error.**

This design supersedes the proposed `SEQ_EN=0` / save-PC / restart-sequence approach **for transparent SFX borrowing**. Existing direct CPU control of a normal music channel may remain in the ISA for other purposes; it is **not** the mechanism used by the new SFX players.

### Why two global SFX players, not six duplicate playback engines?

Six extra players would mean potentially twelve independent PCM streams and substantially more state and workload. Two independent SFX resources give a compromise with small added state, allow two simultaneous effects, and preserve the six identical music-channel designs. The **number of SFX resources** is two, even though *either* resource can target *any* channel.

## 2. Signal routing: normative architectural intent

For each normal music channel `c` at output frame `n`:

1. The normal PCM playback path **always progresses** (including note starts/stops, envelope and portamento), even when an SFX targets `c`.
2. Its **pre-override post-envelope/volume sample** is available to the existing modulation source logic. Modulation processing, priority and one-sample feedback delay are unchanged.
3. If `MOD_MODE(c)=1`, its normal PCM contributes to *modulation only*, never the dry or filter output. An SFX targeting it remains audible in the dry mix.
4. Else if `FILTER_EN(c)=1`, its normal PCM continues to the **shared mono filter input**, regardless of SFX targeting. This can leave the filtered music audible underneath the SFX.
5. Else (`MOD_MODE=0`, `FILTER_EN=0`), its normal PCM contributes to the dry mixer **only when no active SFX player targets `c`**. While targeted, suppress this *dry contribution only*.
6. Each active SFX player independently scales its raw signed 8-bit PCM sample by **SFX-local volume and pan** and adds it to the **dry stereo mixer**, upstream of the existing global master volume and output saturation. The SFX signal does not enter the shared filter and does not generate modulation.

Conceptual diagram (not a clock-level schematic):

```text
                                 +--> modulation output (if MOD_MODE)
MUSIC[c] -> PCM -> ADSR/volume ---+--> shared filter input (if FILTER_EN)
                                 +--> dry mixer (only if neither mode
                                       AND no active SFX targets c)

SFX0 -> raw PCM -> SFX volume/pan ---------------------------> dry mixer
SFX1 -> raw PCM -> SFX volume/pan ---------------------------> dry mixer

shared mono filter -> filter volume/pan --------------------> stereo mixer
all mixer contributions -> MASTER_VOL -> clip -> serial DAC
```

**Important conceptual point:** The SFX *target* selects whose **dry music contribution is masked**. It does **not** select a separate physical multiplier, envelope, sequencer or filter lane. There is no requirement to move the SFX samples through the targeted channel's original volume/pan or modulation circuitry.

**Two SFX players may target the same channel.** The simple proposed rule is: suppress its dry music contribution once (`override[c] = OR(active_i && target_i == c)`) and mix *both* SFX players independently. This avoids collision arbitration and is consistent with the two global SFX resources. This duplicate-target policy is **proposed**, subject to approval.

### Observable examples

| Targeted music-channel state | Music path during effect | SFX path | Release |
|---|---|---|---|
| Ordinary dry voice | Dry output masked; all internal state advances | Audible dry | Original dry voice resumes at current position |
| `FILTER_EN=1` | **Still feeds shared filter**, potentially audible | Audible dry *alongside filtered music* | SFX disappears; filter never changed course |
| `MOD_MODE=1` | **Still generates modulation**, inaudible as music | Audible dry | Modulation continues throughout |
| Not currently playing | Sequencer and state remain as usual | Audible dry | Silence unless music has begun |

No new filter mode, filter bypass, or conditional filter-state freezing is intended. **Do not try to subtract one channel's contribution from the single shared filter output**; that would require different architecture.

## 3. PCM fetch optimisation and timing

The existing external SRAM is **64 KiB, 16-bit wide**. The fixed non-borrowable 8-CLKI arbitration schedule remains unchanged: **one 2-clock audio slot, three 2-clock CPU slots**, repeated. At the nominal sample rate there are **42 audio-side RAM transactions per 336-CLKI output frame**. CPU access latency and reserved CPU slots must remain unaffected by SFX activity.

**Agreed fetch optimisation:** An overridden *dry* music voice need not fetch PCM data when its samples have **no consumer**. Its accumulator, ADSR and sequencer still advance. Music PCM **must** continue to be fetched when required by modulation or the shared filter, even when targeted by SFX.

An implementation may conservatively fetch a few otherwise-unused words to satisfy pipelining or simplify scheduling; skipping unused reads is an optimisation, not a software-visible promise. **Never skip advancing the underlying music voice's playback position.**

With `A` active SFX players and `D` **distinct** targeted dry channels whose PCM fetch can be skipped, a conservative active-stream PCM read bound is:

`music_reads <= 6 - D;  sfx_reads <= A;  total <= 6 - D + A`.

For two SFX players, the conservative peak is **8 PCM RAM reads per frame** (both target non-dry channels), leaving **34 of 42 audio slots** for sequencer, descriptors and pitch-table traffic. If the SFX players target two different dry music channels, there may be **6 PCM reads**, the same as the baseline. Two SFX players targeting the same dry channel may use **7** reads. These are ceilings assuming at most one word fetch per active stream per frame; caching can reduce observed reads.

**Prefetch/release requirement:** A dry voice whose PCM fetches were skipped must not resume using a stale PCM byte. Before releasing its dry-output mask, fetch the **current** music sample (and observe the existing audio pipeline latency). A short release-pending state or a prefetched release sample may be required. The first restored music sample must be position-consistent with the music channel's uninterrupted playback. Define exact START/STOP/end-to-mixer timing in the implementation and manual; do not promise zero-latency transitions until tested.

**Audio RAM traffic** is the main concern for the sequencer under pathological loads, not steady-state PCM bandwidth. A separate cycle schedule must verify that PCM reads, concurrent `NOTE` descriptor/SPIT reads, and CPU interactions all respect fixed ownership and deadlines. Preserve `MEM_OVERRUN` diagnostics for genuine missed deadlines.

## 4. Minimal SFX player data path and state

Per SFX engine:

| Field | Width | Behaviour |
|---|---:|---|
| `SAMPLE_START` | 16 | Unsigned byte offset in SIRCAS audio RAM |
| `SAMPLE_LENGTH` | 16 | Unsigned PCM length in bytes |
| `SPA` | 32 | **16.16** fixed-point position relative to sample start |
| `SPI` | 32 | Unsigned **16.16** playback increment per output sample |
| `VOLUME` | 8 | Independent unsigned 8-bit gain; no ADSR |
| `PAN` | 8 | Independent unsigned 8-bit stereo pan |
| `TARGET` | 3 | Normal channel 0–5 whose dry path may be masked |
| `ACTIVE` | 1 | Playback/override active state |
| **Total core state** | **116 bits** | Excludes fetch cache, command and pipeline state |

The two SFX streams share the same 64 KiB RAM and existing time-multiplexed DSP operators where feasible. **Do not instantiate two additional complete music channels**: no sequencer PCs, instrument descriptors, SPIT tables, 12-bit envelopes, LFOs, or extra SVFs are required. A single shared add/shift datapath is preferred over new multipliers, subject to 336-clock scheduling feasibility.

* **Sample format:** signed 8-bit PCM, identical even-byte/MSB-first packing as music samples.
* **Addressing:** actual byte address = `(SAMPLE_START + (SPA >> 16)) mod 65536` while valid.
* **Playback:** one-shot, nearest neighbour; after advancing past `SAMPLE_LENGTH` the player finishes and relinquishes the target's dry output. No loop support in this revision.
* **Retrigger:** resets SFX `SPA` to zero. It does not change any music state.
* **Gain/pan:** separate from targeted music `VOLUME_PAN`, so changing SFX loudness or stereo location cannot inadvertently alter musical volume, modulation depth or filter input.
* **Clipping:** use existing 20-bit mixer accumulation and signed 16-bit final saturation. Multiple SFX can increase summed level and may clip; there is no automatic ducking or limiter.
* **Clicks:** raw PCM can click on abrupt start/end. Effects should include appropriate sample fades, or software can manage SFX volume. No new envelope generator is proposed.

**Detailed arithmetic is proposed rather than frozen:** reuse current dry pan law and an 8-bit volume multiply. The existing Rust budgeting model assumes about **20 DSP clocks** per audible SFX frame (8-bit volume scale plus 8-bit pan scale, 10 clocks each), rather than **24** for a normal dry music voice (cached ADSR gain plus pan). Reuse one pan product and derive the opposite channel by subtraction, as the music path does.

## 5. CPU-visible register-map proposal (needs approval)

Keep the six existing per-channel banks at `0x0010–0x006F` unchanged. Allocate two 16-word blocks from the **previously reserved** area (all addresses are CPU-visible **16-bit word offsets** within the SIRCAS device segment):

* `0x0070–0x007F`: SFX0 bank.
* `0x0080–0x008F`: SFX1 bank.
* `0x0090–0x7FFF`: reserved as before.

For SFX bank `base = 0x0070 + engine*0x10`, propose:

| Offset | Register | Access | Proposed semantics |
|---|---|---|---|
| `+0` | `SFX_SAMPLE_START` | R/W | 16-bit RAM **byte** start offset |
| `+1` | `SFX_SAMPLE_LENGTH` | R/W | 16-bit PCM byte length |
| `+2` | `SFX_SPI_HI` | R/W | Upper 16 bits of unsigned 16.16 increment |
| `+3` | `SFX_SPI_LO` | R/W | Lower 16 bits of increment |
| `+4` | `SFX_VOLUME_PAN` | R/W | Volume bits 15:8; pan bits 7:0 |
| `+5` | `SFX_TARGET` | R/W | Target channel number in bits 2:0 (valid 0–5) |
| `+6` | `SFX_COMMAND` | W | Proposed: bit 15 `PLAY`/retrigger, bit 14 `STOP`/release; others reserved |
| `+7` | `SFX_STATUS` | R | Proposed: `ACTIVE`, optional `START_PENDING` / `RELEASE_PENDING` flags |
| `+8..+F` | — | — | Reserved |

Register writes must never modify the corresponding normal music channel's `CONTROL`, `SEQ_PC`, `INSTR`, `FINE`, `COMMAND`, ADSR or modulation state. Normal `SEQ_EN` remains independent of SFX operations.

**Candidate simple command policy** for the agents to evaluate (not yet approved): configure a player while idle; `PLAY` latches the request and starts at the next eligible frame after a sample fetch; `STOP` ends the effect at a frame boundary; automatic end occurs once the one-shot reaches its length. Configuration writes to `SAMPLE_START`, `SAMPLE_LENGTH` and `TARGET` while active can be ignored to avoid a second shadow register bank; `SPI` and `VOLUME_PAN` can either be live-updated at frame boundaries or also be writable only while idle. Prefer a precise inexpensive rule over unspecified half-word updates. `PLAY` while active could restart the same player. Define priority if `PLAY` and `STOP` are written together, or mark the encoding invalid.

Other **OPEN register/semantics questions**: exact reset value for each SFX register; bad target 6/7, zero length, zero SPI, 32-bit SPI overflow and byte-address wrap; completion polling versus optional sticky-done status; whether stopped SFX is cancelled immediately or finishes an already-issued output frame; exact release delay to refill skipped dry music PCM. These questions should be resolved before publication as final ISA behaviour, but are not reasons to change the agreed architecture.

**No additional IRQ pin** is proposed. Pollable activity/completion is sufficient initially; adding an SFX-done interrupt would expand existing IRQ3 logic and should be separately justified.

## 6. Behaviour of existing CPU-direct playback

The old draft's §14.4 explicitly said "No separate SFX engines or shadow playback registers" and suggested clearing a normal channel's `SEQ_EN`, issuing `INSTR` / `FINE` / `COMMAND`, then restarting the music sequence via `SEQ_PC`. **Replace that recommendation.**

The new preferred method is to prepare and trigger one of the two dedicated **SFX players**, leaving the music sequencer *and* DSP state alone. **Do not clear `SEQ_EN`, save `SEQ_PC`, or restart the sequencer to use the new override.** The existing normal-channel CPU-direct `COMMAND` feature can still be documented as direct voice control; it is **not transparent**, and an application that uses it can interrupt music. Do not remove or redefine it without a separate ISA decision.

### Example of promised behaviour

1. Channel 0 (music) is in `MOD_MODE`, modulating channel 1's pitch.
2. SFX0 is configured with an explosion sample, volume/pan and `TARGET=0`.
3. CPU issues SFX0 `PLAY`.
4. While SFX0 runs, channel 0's original PCM/envelope continues supplying the modulator, and channel 1 receives the same modulation as if no explosion occurred.
5. The explosion is mixed as a separate dry PCM signal; SFX0 does not alter channel 0's music position or any sequencer state.
6. On effect completion, SFX0 goes silent. There is no music restart or phase shift.

For a **filtered** target, steps 4–6 are analogous except the original music's contribution remains in the shared mono filter and can continue to be heard while the explosion plays. This is **deliberate documented behaviour**, not a subtle side effect to conceal.

## 7. Prototype evidence — useful, but not full verification

An exploratory, standalone Python feasibility prototype dated **16 December 2026** is available in `sircas_sfx_override_feasibility.zip` (generated in the prior discussion). It was informed by the Rust branch but **was not merged into or run inside the actual Rust simulator**. The numbers below use the **newer Rust model's** accounting (`N+2` clocks for an N-bit shift-add multiply), which is less conservative than the early draft's hand schedule.

| Case | PCM reads / 336-clock frame | Modelled steady DSP clocks | With six gain-cache refreshes |
|---|---:|---:|---:|
| Six dry music, no SFX | 6 | 216 | 276 |
| Six dry music, **two** SFX | 6 | 208 | 268 |
| Four dry plus two mod/filter music, **two** SFX | 8 | 236 | 296 |
| Six mod/filter music, **two** SFX | 8 | 196 | 256 |
| Six mod/filter music, **six** SFX (rejected option) | 12 | 276 | **336** |

The most demanding two-SFX case in that enumerated test matrix uses **296/336 clocks**, leaving **40 clocks** *under those assumptions*, not a proven timing margin. The current standalone model verified uninterrupted music state, unchanged modulation, and bit-exact post-SFX output for dry and modulation-source targets. It **did not faithfully simulate the shared SVF, clock-level RAM fetch scheduling, the release-prefetch boundary, or physical silicon timing**.

**Interpretation:** Two players are promising but **not RTL proven**. A real implementation must account for control overhead, all signal routing, any additional pipeline stages, and worst-case competing sequencer traffic. Do not interpret the above counts as measured timing closure or layout-area measurements.

## 8. Incremental silicon/complexity estimate — instructions to FPGA agent

The basic state estimate is **116 bits per variable-rate SFX engine**, or **232 bits for two**, excluding SRAM fetch cache, command state and pipelines. A plausible total is around **260–300 additional register bits**, before any unexpected scheduling state. Six SFX engines would instead require roughly 780–900 extra register bits. These figures are design estimates, not synthesis measurements.

The previous feasibility report used **5–8 NAND2-equivalent gates per flip-flop bit** as a rough heuristic. Thus two players' *storage alone* might be ~**1,300–2,400 gate equivalents**, *before* incrementer reuse, comparators, muxes, CPU register decode, sample buffering and output arithmetic. "A few thousand gates" for two engines is only an order-of-magnitude hypothesis. **Do not convert this into a die-area percentage or 1980s production cost without actual synthesis and a selected cell library/process.** External 64 KiB SRAM remains unchanged.

**Please deliver** a differential cost comparison of **baseline / one player / two players / six players**, preferably in three implementation styles:

1. Shared DSP multiplier/adder with time-sliced SFX computations (preferred).
2. Shared multiplier but small dedicated SFX increment/address datapaths if that improves schedule.
3. Dedicated incremental SFX arithmetic (upper-bound area, potentially lower timing risk).

For each, report added flops, combinational cell area (or LUT/FF/BRAM on FPGA), estimated ASIC gate equivalents if a reasonable technology mapping exists, critical DSP cycles out of 336, RAM audio slots out of 42, and the effect on CPU RAM latency (expected **no change**). Identify any cases where 336 clocks cannot be met, and any changes to RAM physical interface or control timing.

**Especially validate:** six active music voices plus two SFX; both SFX target filter- or modulation-routed channels; duplicate targets; two SFX start/end simultaneously; six music `NOTE` bursts; pan/volume update overlap; output saturation; zero-length effects; sample address wrap; one-sample prefetch/release after skipped music fetches; no stale sample. A functional test alone cannot establish cycle-budget compliance.

## 9. Reference-manual agent change checklist

Update the **current** SIRCAS manual on the existing audio branch, **not just** the original draft (the branch has other architectural decisions that supersede the draft). At minimum:

- **Overview / diagrams:** six full music channels **plus two global minimal raw-PCM SFX resources**. Show modulation and shared-filter taps **before** dry masking.
- **Memory map:** reserve SFX0/SFX1 register banks (addresses in §5 are **proposed**, pending sign-off); adjust reserved ranges and quick-reference charts.
- **Registers:** proposed SFX state and control/status semantics, with clear word/byte addressing and 16.16 SPI. Do not imply the SFX uses a normal instrument or `SEQ_PC`.
- **Playback:** one-shot signed 8-bit nearest-neighbour PCM, SFX-local gain/pan, no ADSR or loop, plus defined start/end/prefetch latency.
- **Modulation:** an SFX override **does not interrupt** the targeted music signal's modulation output, including if that music channel is `MOD_MODE`.
- **Filter and mixer:** filtered music always continues feeding the single filter; the SFX always adds to the **dry** mixer. Modulation-mode channels are still available as SFX targets. Two SFX targeting one channel should be specified once the collision rule is approved.
- **Sequencer / programming:** new automatic music-preserving SFX usage; explicitly distinguish old destructive direct CPU voice control. Music continues at normal PC/WAIT/envelope/sample position through override; no save/restart procedure.
- **Timing:** maintain fixed 42/126 audio/CPU SRAM slots, note extra SFX PCM traffic and speculative fetch skip; define release-preload and no-stale-byte behaviour.
- **Reset / status / examples:** add SFX default inactive state, a worked effect example, and a filter+SFX or modulation+SFX example. State that the SFX has no new interrupt until decided otherwise.
- **Non-normative engineering notes:** separate simulation/synthesis estimates from guaranteed architectural behaviour. Do not insert gate estimates as official hardware characteristics.

**Do not rewrite unrelated current decisions**: existing music sequencer opcodes, instrument table layout, modulation resolution and priority, filter recurrence, clock cadence, physical package discussions or the later DAC choice should be left as they stand.

## 10. Acceptance criteria before promoting to a final specification

1. Starting or ending SFX0/SFX1 never changes any of the six music sequencers' PC, WAIT/END state, instrument selection, PCM position, envelope or portamento trajectory compared with a no-SFX baseline.
2. A modulation-source music channel produces **identical modulation data and destination effects** with or without an SFX targeting it.
3. A filtered channel continues **identically feeding the shared SVF**, including resonance/feedback state, whether or not an SFX targets it. SFX itself never enters SVF.
4. A dry music channel is inaudible during a targeted SFX, then returns at its *uninterrupted* position with no stale PCM fetch; overall output may differ from the no-SFX baseline only while SFX is active and during the **explicitly specified** release pipeline interval.
5. Both SFX players work concurrently, including when directed at the same music channel, according to the ratified duplicate-target rule.
6. Every frame meets the **336 CLKIs** DSP deadline and **42 audio-side SRAM slots** under specified worst-case workloads, or limitations are documented as architectural constraints. The **126 CPU-side slots** and deterministic CPU window latency remain intact.
7. All SFX registers have defined reset, write-during-playback, invalid-argument, trigger/retrigger/stop, status and output-boundary timing semantics.
8. No additional full music-channel ADSR, sequencer, SPIT or filter hardware is instantiated for SFX, unless explicitly justified by measured scheduling needs.

---

## Decision register: agreed vs still open

**Agreed architecture:** **two shared minimal SFX players**; six homogeneous independent music voices; arbitrary target channel 0–5; no SFX ADSR or sequencer; raw variable-rate PCM concept; SFX has independent volume/pan; adds to dry mix; only dry *music* contribution is suppressed; sequencer/PCM/ADSR continue; modulation unchanged; filtered music deliberately remains in shared filter; skip unneeded dry music fetches where safe; no per-channel shadow register banks or music restart.

**Proposal needing ratification or engineering verification:** exact SFX register bank/bit assignment; duplicate-target rule; active-time register writes; direct PLAY/STOP/start latency; zero-length/zero-SPI and overrun semantics; completion status; exact gain/pan arithmetic; release-prefetch policy and any audible boundary effects; detailed cycle-accurate RTL/microcode schedule; mapped silicon area and 1980s process feasibility.

**Related artefacts:**

- Old draft: `docs/audio/SIRCAS-draft-specification.md` (§14.4 is explicitly superseded **for SFX borrowing**).
- Current Rust prototype: `sirc-vm/sirc-umf/src/core.rs` and `sirc-vm/device-audio/src/lib.rs` on `claude/sircas-audio-manual-454b89`.
- SIRCAS engineering status: `docs/audio/STATUS.md`; `docs/audio/DESIGN-NOTES.md` on that branch.
- Prior study: `sircas_sfx_override_feasibility.zip` (Python behavioural microprototype + CSV results and WAV examples); **not a Rust code change or hardware synthesis**.
