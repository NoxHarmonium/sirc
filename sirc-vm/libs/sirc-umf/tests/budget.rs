//! The audio chip's load: six voices and both effect channels together must fit the memory schedule
//! (42 audio slots in a sample period) and the 336 cycles of the DSP, at the shortest tick the manual
//! allows, and a tick shorter than that must cost a missed tick and nothing else.

mod common;

use common::kit::{isa, power_on, run_frames, Builder};
use sirc_umf::core::{reg, Policy};
use sirc_umf::{Sircas, CLKI_PER_FRAME};

const CH: fn(usize, u16) -> u16 = reg::ch;
const SFX: fn(usize, u16) -> u16 = reg::sfx;
const UNITY: u32 = 65_536;

fn new() -> Sircas {
    Sircas::new(Policy {
        capture: true,
        ..Policy::default()
    })
}

fn play_setup(s: &mut Sircas, e: usize, start: u16, len: u16, step: u32, vol_pan: u16) {
    s.reg_write(SFX(e, reg::SFX_SAMPLE_START), start);
    s.reg_write(SFX(e, reg::SFX_SAMPLE_LENGTH), len);
    s.reg_write(SFX(e, reg::SFX_STEP_HI), (step >> 16) as u16);
    s.reg_write(SFX(e, reg::SFX_STEP_LO), step as u16);
    s.reg_write(SFX(e, reg::SFX_VOLUME_PAN), vol_pan);
}

/// Whether effect channel `e` is still playing.
fn active(s: &mut Sircas, e: usize) -> bool {
    s.reg_read(SFX(e, reg::SFX_STATUS)) & reg::SFX_ACTIVE != 0
}

/// The last `n` output frames.
fn tail(s: &Sircas, n: usize) -> &[(i16, i16)] {
    &s.captured[s.captured.len().saturating_sub(n)..]
}

fn play(s: &mut Sircas, e: usize) {
    s.reg_write(SFX(e, reg::SFX_COMMAND), reg::SFX_PLAY);
}

/// Six voices on a sequence, voices 0 and 5 muted, and the two effects started if `effects` is true.
fn six_voices(effects: bool) -> Sircas {
    let mut s = new();
    let mut b = Builder::default();
    for i in 0..6 {
        b.looping_instrument(&mut s, i, &common::kit::saw(64, 90.0), (20, 5, 200, 10));
    }
    let noise = common::kit::noise(4000, 3, 100.0);
    let (start, len) = b.sample(&mut s, &noise);
    let prog = b.program(
        &mut s,
        &[
            isa::note(12),
            isa::wait(3),
            isa::note(19),
            isa::wait(3),
            isa::goto(-5),
        ],
    );
    power_on(&mut s);
    s.reg_write(reg::SEQ_PERIOD, 20);
    for c in 0..6 {
        s.reg_write(CH(c, reg::CH_VOLUME_PAN), 0x4080);
        s.reg_write(CH(c, reg::CH_INSTR), c as u16);
        s.reg_write(CH(c, reg::CH_CONTROL), reg::CONTROL_SEQ_EN);
        s.reg_write(CH(c, reg::CH_SEQ_PC), prog);
    }
    play_setup(&mut s, 0, start, len, UNITY, 0x8080);
    play_setup(&mut s, 1, start, len, UNITY / 2, 0x8080);
    s.reg_write(reg::VOICE_MUTE, 0b10_0001);
    if effects {
        play(&mut s, 0);
        play(&mut s, 1);
    }
    run_frames(&mut s, 3000);
    s
}

#[test]
fn six_voices_and_two_effects_fit_the_budget() {
    let mut s = six_voices(true);
    // The effects were playing throughout (the sample is longer than the run) and are in the mix.
    assert!(
        active(&mut s, 0) && active(&mut s, 1),
        "the effects stopped"
    );
    let alone = six_voices(false);
    assert_ne!(
        tail(&s, 500),
        tail(&alone, 500),
        "the effects are not heard"
    );
    assert_eq!(s.stats.pcm_misses, 0);
    assert_eq!(s.stats.dsp_overruns, 0);
    assert!(!s.mem_overrun());
    assert!(s.stats.dsp_clocks_max <= CLKI_PER_FRAME);
    assert!(s.stats.max_audio_slots_in_frame <= 42);
    println!(
        "six voices, two effects: dsp max {} of {}, audio slots max {}",
        s.stats.dsp_clocks_max, CLKI_PER_FRAME, s.stats.max_audio_slots_in_frame
    );
}

/// Six voices run `words` in a loop, a tick every `period` samples, with the given number of
/// effect channels playing. Returns `(ticks dropped, MEM_OVERRUN set, sample-read misses)`.
fn run_ticks(words: &[u16], period: u16, effects: usize) -> (u64, bool, u64) {
    run_ticks_for(words, period, effects, 5000)
}

fn run_ticks_for(words: &[u16], period: u16, effects: usize, frames: u64) -> (u64, bool, u64) {
    let (mut s, result) = run_model(words, period, effects, frames);
    for e in 0..effects {
        // The sample is longer than the run, so an effect that is not playing at the end stopped.
        assert!(active(&mut s, e), "effect {e} stopped");
    }
    if effects > 0 {
        let (alone, _) = run_model(words, period, 0, frames);
        assert_ne!(
            tail(&s, 500),
            tail(&alone, 500),
            "the effects are not heard in the mix"
        );
    }
    result
}

fn run_model(
    words: &[u16],
    period: u16,
    effects: usize,
    frames: u64,
) -> (Sircas, (u64, bool, u64)) {
    let mut s = new();
    let mut b = Builder::default();
    for i in 0..2 {
        b.looping_instrument(&mut s, i, &common::kit::saw(64, 90.0), (20, 5, 200, 10));
    }
    let noise = common::kit::noise(6000, 5, 100.0);
    let (start, len) = b.sample(&mut s, &noise);
    let prog = b.program(&mut s, words);
    power_on(&mut s);
    s.reg_write(reg::SEQ_PERIOD, period);
    for c in 0..6 {
        s.reg_write(CH(c, reg::CH_VOLUME_PAN), 0x4080);
        s.reg_write(CH(c, reg::CH_CONTROL), reg::CONTROL_SEQ_EN);
        s.reg_write(CH(c, reg::CH_SEQ_PC), prog);
    }
    for e in 0..effects {
        play_setup(&mut s, e, start, len, UNITY, 0x8080);
        play(&mut s, e);
    }
    // The first ticks load each voice's instrument and may overrun: measure from the steady state.
    run_frames(&mut s, 60);
    s.reg_write(reg::STATUSCLR, 0xFFFF);
    let (dropped0, misses0) = (s.stats.dropped_ticks, s.stats.pcm_misses);
    run_frames(&mut s, frames);
    let result = (
        s.stats.dropped_ticks - dropped0,
        s.mem_overrun(),
        s.stats.pcm_misses - misses0,
    );
    (s, result)
}

/// The worst case of the manual's tick table: eight instructions in a tick, four of them notes on
/// an instrument other than the one loaded.
fn worst_tick_program() -> Vec<u16> {
    let mut w = Vec::new();
    for _ in 0..4 {
        w.extend([isa::inst(0), isa::note(12), isa::inst(1), isa::note(19)]);
    }
    w.push(isa::goto(-17));
    w
}

#[test]
fn the_shortest_ticks_of_the_manual_do_not_overrun_with_both_effects_playing() {
    // Row 1 of the manual's tick table: 8 periods, with no effect and with two.
    let worst = worst_tick_program();
    for effects in [0usize, 2] {
        let (dropped, over, misses) = run_ticks(&worst, 8, effects);
        assert_eq!(
            (dropped, over, misses),
            (0, false, 0),
            "worst tick, 8 periods, {effects} effects"
        );
    }
    // Row 3: INST, FINE, a note on the instrument already loaded, WAIT: 6 reads, so one period with
    // no effect and two with both. The program is straight-line: a GOTO to loop adds a read.
    let straight: Vec<u16> = (0..400)
        .flat_map(|_| [isa::inst(0), isa::fine(3), isa::note(12), isa::wait(1)])
        .collect();
    assert_eq!(
        run_ticks_for(&straight, 1, 0, 250),
        (0, false, 0),
        "row 3, no effect"
    );
    assert_eq!(
        run_ticks_for(&straight, 2, 2, 300),
        (0, false, 0),
        "row 3, two effects"
    );
    // The same sequence closed with a GOTO is 7 reads in the tick that loops: one period is too short
    // even with no effect playing, and two periods are enough.
    let looped = [
        isa::inst(0),
        isa::fine(3),
        isa::note(12),
        isa::wait(1),
        isa::goto(-5),
    ];
    let (dropped, over, _) = run_ticks_for(&looped, 1, 0, 2000);
    assert!(over && dropped > 0, "a loop at 1 period should overrun");
    assert_eq!(
        run_ticks_for(&looped, 2, 2, 2000),
        (0, false, 0),
        "loop, two effects"
    );
}

#[test]
fn a_tick_below_the_table_limit_overruns_without_stopping_a_voice_or_an_effect() {
    // One period is far below the 8 that the worst tick needs: the work cannot be done, and the
    // device says so with MEM_OVERRUN and by dropping ticks. Sample reads are never starved.
    let (dropped, over, misses) = run_ticks(&worst_tick_program(), 1, 2);
    assert!(over && dropped > 0, "no overrun at 1 period: {dropped}");
    assert_eq!(misses, 0, "a sample read was missed");
}

#[test]
fn the_worst_case_dsp_load_fits_in_the_clocks_of_a_period() {
    // Six dry voices whose gains are recomputed every period (a volume write to each, every
    // period), both effect channels sounding and the filter running: the most the datapath is ever
    // asked to do in one period.
    let mut s = new();
    let mut b = Builder::default();
    for i in 0..6 {
        b.looping_instrument(&mut s, i, &common::kit::saw(64, 90.0), (20, 5, 200, 10));
    }
    let noise = common::kit::noise(6000, 5, 100.0);
    let (start, len) = b.sample(&mut s, &noise);
    power_on(&mut s);
    for c in 0..6 {
        s.reg_write(CH(c, reg::CH_INSTR), c as u16);
        s.reg_write(CH(c, reg::CH_COMMAND), 0x8000 | (12 + c as u16));
    }
    for e in 0..2 {
        play_setup(&mut s, e, start, len, UNITY, 0x8080);
        play(&mut s, e);
    }
    for f in 0..3000u16 {
        for c in 0..6 {
            s.reg_write(
                CH(c, reg::CH_VOLUME_PAN),
                0x4000 | 0x40 | ((f + c as u16) & 0x7F),
            );
        }
        run_frames(&mut s, 1);
    }
    assert!(
        active(&mut s, 0) && active(&mut s, 1),
        "the effects stopped"
    );
    println!(
        "worst dsp load: {} of {} clocks",
        s.stats.dsp_clocks_max, CLKI_PER_FRAME
    );
    assert_eq!(s.stats.dsp_overruns, 0);
    assert!(s.stats.dsp_clocks_max <= CLKI_PER_FRAME);
    assert!(
        s.stats.dsp_clocks_max >= 300,
        "the test did not reach the worst case"
    );
}
