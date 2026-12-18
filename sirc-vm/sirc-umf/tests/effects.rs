//! Effect channels (`SFX0`, `SFX1`) and `VOICE_MUTE`: the behaviour of the manual's Effect Channels
//! chapter and of the voice mute of its Mixer chapter.

use sirc_umf::core::{mod_route, moddest, reg, Policy};
use sirc_umf::testkit::{isa, power_on, run_frames, Builder, InstrumentSpec};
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

/// A looping constant-value instrument with a unity pitch table, instant attack, full sustain.
fn dc_instrument(b: &mut Builder, s: &mut Sircas, index: usize, value: i8) {
    let (start, len) = b.sample(s, &[value, value]);
    let spit = b.spit(s, &[UNITY; 12]);
    b.instrument(
        s,
        index,
        InstrumentSpec {
            start,
            len,
            loop_start: 0,
            loop_en: true,
            spit,
            attack: 0,
            decay: 0,
            sustain: 255,
            release: 10,
        },
    );
}

fn play_setup(s: &mut Sircas, e: usize, start: u16, len: u16, step: u32, vol_pan: u16) {
    s.reg_write(SFX(e, reg::SFX_SAMPLE_START), start);
    s.reg_write(SFX(e, reg::SFX_SAMPLE_LENGTH), len);
    s.reg_write(SFX(e, reg::SFX_STEP_HI), (step >> 16) as u16);
    s.reg_write(SFX(e, reg::SFX_STEP_LO), step as u16);
    s.reg_write(SFX(e, reg::SFX_VOLUME_PAN), vol_pan);
}

fn play(s: &mut Sircas, e: usize) {
    s.reg_write(SFX(e, reg::SFX_COMMAND), reg::SFX_PLAY);
}

/// The music used by the comparison tests: voice 0 plays a saw by hand, voice 1 runs a sequence,
/// voice 2 is a modulation source steering voice 3's pitch, voice 4 is filtered.
struct Scene {
    s: Sircas,
    effect_start: u16,
}

fn scene(effect_len: usize) -> Scene {
    let mut s = new();
    let mut b = Builder::default();
    b.looping_instrument(
        &mut s,
        0,
        &sirc_umf::testkit::saw(64, 100.0),
        (20, 5, 200, 10),
    );
    b.looping_instrument(
        &mut s,
        1,
        &sirc_umf::testkit::sine(32, 100.0),
        (20, 5, 200, 10),
    );
    let noise = sirc_umf::testkit::noise(effect_len, 7, 100.0);
    let (effect_start, _) = b.sample(&mut s, &noise);
    let prog = b.program(
        &mut s,
        &[
            isa::inst(1),
            isa::note(12),
            isa::wait(5),
            isa::note(19),
            isa::wait(5),
            isa::goto(-5),
        ],
    );
    power_on(&mut s);
    for c in 0..5 {
        s.reg_write(CH(c, reg::CH_VOLUME_PAN), 0x9000 | (c as u16 * 30 + 40));
    }
    // 0: by hand. 1: sequence. 2: modulation source to voice 3's pitch. 3: pitch modulated. 4: filtered.
    s.reg_write(CH(0, reg::CH_INSTR), 0);
    s.reg_write(CH(0, reg::CH_COMMAND), 0x8000 | 24);
    s.reg_write(CH(1, reg::CH_CONTROL), reg::CONTROL_SEQ_EN);
    s.reg_write(CH(1, reg::CH_SEQ_PC), prog);
    s.reg_write(reg::SEQ_PERIOD, 40);
    s.reg_write(CH(2, reg::CH_CONTROL), reg::CONTROL_MOD_MODE);
    s.reg_write(
        CH(2, reg::CH_MOD_ROUTE),
        mod_route(moddest::PITCH, 3, 0, false),
    );
    s.reg_write(CH(2, reg::CH_VOLUME_PAN), 0xFF80);
    s.reg_write(CH(2, reg::CH_INSTR), 1);
    s.reg_write(CH(2, reg::CH_COMMAND), 0x8000 | 5);
    s.reg_write(CH(3, reg::CH_INSTR), 0);
    s.reg_write(CH(3, reg::CH_COMMAND), 0x8000 | 30);
    s.reg_write(CH(4, reg::CH_CONTROL), reg::CONTROL_FILTER_EN);
    s.reg_write(CH(4, reg::CH_INSTR), 1);
    s.reg_write(CH(4, reg::CH_COMMAND), 0x8000 | 22);
    s.reg_write(reg::FILTER_CUTOFF, 60);
    s.reg_write(reg::FILTER_RESONANCE, 120);
    s.reg_write(reg::FILTER_VOL_PAN, 0xC080);
    Scene { s, effect_start }
}

/// Run a scene for `total` frames. An effect of a given volume and pan starts at frame `at`, and
/// `mutes` lists `(frame, VOICE_MUTE value)` writes. Returns the captured output and every frame's
/// voice snapshots.
fn run_scene(
    effect: Option<u16>,
    at: u64,
    mutes: &[(u64, u16)],
    total: u64,
    len: u16,
) -> (Vec<(i16, i16)>, Vec<Vec<sirc_umf::core::ChannelSnapshot>>) {
    let mut sc = scene(len as usize);
    let mut snaps = Vec::new();
    for f in 0..total {
        if f == at {
            if let Some(vol_pan) = effect {
                play_setup(&mut sc.s, 0, sc.effect_start, len, 0x4000, vol_pan);
                play(&mut sc.s, 0);
            }
        }
        for &(mf, v) in mutes {
            if mf == f {
                sc.s.reg_write(reg::VOICE_MUTE, v);
            }
        }
        run_frames(&mut sc.s, 1);
        snaps.push((0..6).map(|c| sc.s.snapshot(c)).collect());
    }
    (sc.s.captured.clone(), snaps)
}

#[test]
fn an_effect_changes_no_voice_and_only_adds_to_the_mix() {
    let (base, base_state) = run_scene(None, 0, &[], 900, 300);
    let (with, with_state) = run_scene(Some(0xFF80), 100, &[], 900, 300);
    assert_eq!(base_state, with_state, "a voice's state changed");
    // Nothing before the effect reaches the converter; the effect is the only difference.
    assert_eq!(base[..100], with[..100]);
    assert_ne!(
        base[110..1100.min(base.len())],
        with[110..1100.min(with.len())]
    );
    // After the last effect sample (a quarter step: 300 bytes last 1,200 periods) the mix is
    // the baseline again; the run is shorter, so compare a short effect.
    let (base, _) = run_scene(None, 0, &[], 900, 100);
    let (with, _) = run_scene(Some(0xFF80), 100, &[], 900, 100);
    assert_eq!(base[..100], with[..100]);
    assert_ne!(base[110..500], with[110..500]);
    assert_eq!(base[510..], with[510..], "bit-exact after the effect");
    // Zero volume adds nothing.
    let (quiet, _) = run_scene(Some(0x0080), 100, &[], 900, 100);
    assert_eq!(base, quiet);
}

#[test]
fn a_muted_dry_voice_is_silent_runs_on_and_returns_bit_exact() {
    for voice in [0u16, 1] {
        let (base, base_state) = run_scene(None, 0, &[], 900, 300);
        let m = 1 << voice;
        let (with, with_state) = run_scene(None, 0, &[(100, m), (400, 0)], 900, 300);
        assert_eq!(base_state, with_state, "voice {voice}: a state changed");
        assert_eq!(base[..100], with[..100]);
        assert_ne!(base[110..390], with[110..390], "voice {voice}");
        // Heard again exactly where the music has got to, with no gap or stale byte.
        assert_eq!(base[410..], with[410..], "voice {voice}");
    }
}

#[test]
fn mute_leaves_a_modulation_source_alone_and_takes_a_filtered_voice_out_of_the_filter() {
    let (base, base_state) = run_scene(None, 0, &[], 900, 300);
    // Voice 2 is a modulation source: it makes no sound, so muting it changes nothing at all.
    let (m2, m2_state) = run_scene(None, 0, &[(100, 1 << 2)], 900, 300);
    assert_eq!(base, m2);
    assert_eq!(base_state, m2_state);
    // Voice 4 feeds the filter: muted, the filter loses its input, and the voice itself runs on.
    let (m4, m4_state) = run_scene(None, 0, &[(100, 1 << 4)], 900, 300);
    assert_ne!(base[110..], m4[110..]);
    assert_eq!(base_state, m4_state);
}

#[test]
fn a_mute_write_is_heard_from_the_next_sample_period() {
    // A constant voice: muted at frame 50, the output drops to zero from a fixed period on.
    let mut s = new();
    let mut b = Builder::default();
    dc_instrument(&mut b, &mut s, 0, 100);
    power_on(&mut s);
    s.reg_write(CH(0, reg::CH_VOLUME_PAN), 0xFF80);
    s.reg_write(CH(0, reg::CH_INSTR), 0);
    s.reg_write(CH(0, reg::CH_COMMAND), 0x8000 | 12);
    run_frames(&mut s, 50);
    let at = s.captured.len();
    s.reg_write(reg::VOICE_MUTE, 1);
    run_frames(&mut s, 10);
    let first_silent = s.captured[at..].iter().position(|&f| f == (0, 0)).unwrap();
    println!("mute heard {first_silent} periods after the write's period");
    assert!(s.captured[at..at + first_silent]
        .iter()
        .all(|&f| f != (0, 0)));
    assert!(s.captured[at + first_silent..].iter().all(|&f| f == (0, 0)));
    // Unmute: back from a fixed period on, with no gap beyond it.
    let at = s.captured.len();
    s.reg_write(reg::VOICE_MUTE, 0);
    run_frames(&mut s, 10);
    let first_heard = s.captured[at..].iter().position(|&f| f != (0, 0)).unwrap();
    println!("unmute heard {first_heard} periods after the write's period");
    assert_eq!(first_heard, first_silent);
    assert!(s.captured[at + first_heard..].iter().all(|&f| f != (0, 0)));
}

#[test]
fn effect_level_latency_and_active_status() {
    let mut s = new();
    let mut b = Builder::default();
    let (start, len) = b.sample(&mut s, &[100i8; 64]);
    power_on(&mut s);
    run_frames(&mut s, 10);
    play_setup(&mut s, 0, start, len, UNITY, 0xC800);
    assert!(!s.sfx_active(0));
    let at = s.captured.len();
    play(&mut s, 0);
    assert_eq!(s.reg_read(SFX(0, reg::SFX_STATUS)), reg::SFX_ACTIVE);
    run_frames(&mut s, 120);
    // Volume 200, pan 0: all left. scaled = 100 * 200 = 20000; master 255.
    let want = ((20_000i64 * 255) >> 8) as i16;
    let first = s.captured[at..].iter().position(|&f| f != (0, 0)).unwrap();
    println!("first audible frame {first} frames after the write");
    // The write is made in period k; the byte is read in k+1, mixed in k+2 and sent to the converter
    // in k+3, the third period after the write: two periods after the write's index.
    assert_eq!(first, 2, "latency {first}");
    let n = s.captured[at..].iter().filter(|&&f| f == (want, 0)).count();
    assert_eq!(n, 64, "64 bytes at a step of 1.0 are 64 output samples");
    assert_eq!(s.reg_read(SFX(0, reg::SFX_STATUS)), 0);
    assert!(!s.sfx_active(0));
}

#[test]
fn a_step_of_a_quarter_plays_each_byte_four_times_and_wraps_the_memory() {
    let mut s = new();
    power_on(&mut s);
    // Four bytes across the end of the memory: 0xFFFE, 0xFFFF, 0x0000, 0x0001.
    for (i, v) in [10u8, 20, 30, 40].iter().enumerate() {
        s.set_ram_byte((0xFFFE + i) & 0xFFFF, *v);
    }
    play_setup(&mut s, 0, 0xFFFE, 4, UNITY / 4, 0xFF00);
    play(&mut s, 0);
    run_frames(&mut s, 40);
    let outs: Vec<i16> = s.captured.iter().map(|f| f.0).filter(|&x| x != 0).collect();
    let level = |v: i64| ((v * 255 * 255) >> 8) as i16;
    let want: Vec<i16> = [10, 20, 30, 40]
        .iter()
        .flat_map(|&b| std::iter::repeat_n(level(b), 4))
        .collect();
    assert_eq!(outs, want);
}

#[test]
fn registers_reset_hold_while_active_and_bad_arguments_are_ignored() {
    let mut s = new();
    power_on(&mut s);
    for e in 0..2 {
        for off in 0..16 {
            assert_eq!(s.reg_read(SFX(e, off)), 0, "reset value of {off}");
        }
    }
    // The mute register resets to zero and holds six bits.
    assert_eq!(s.reg_read(reg::VOICE_MUTE), 0);
    s.reg_write(reg::VOICE_MUTE, 0xFFFF);
    assert_eq!(s.reg_read(reg::VOICE_MUTE), 0x3F);
    s.reg_write(reg::VOICE_MUTE, 0);
    // Zero length does not start.
    play_setup(&mut s, 0, 0x1000, 0, UNITY, 0xFF80);
    play(&mut s, 0);
    assert!(!s.sfx_active(0));
    // A step of zero would repeat one byte for ever: it does not start either.
    play_setup(&mut s, 0, 0x1000, 10, 0, 0xFF80);
    play(&mut s, 0);
    assert!(!s.sfx_active(0));
    // A good one: writes to the sample and step are held while it plays; volume is live.
    play_setup(&mut s, 0, 0x1000, 500, UNITY, 0xFF80);
    play(&mut s, 0);
    run_frames(&mut s, 5);
    s.reg_write(SFX(0, reg::SFX_SAMPLE_START), 0x2000);
    s.reg_write(SFX(0, reg::SFX_SAMPLE_LENGTH), 5);
    s.reg_write(SFX(0, reg::SFX_STEP_HI), 7);
    s.reg_write(SFX(0, reg::SFX_VOLUME_PAN), 0x1020);
    assert_eq!(s.reg_read(SFX(0, reg::SFX_SAMPLE_START)), 0x1000);
    assert_eq!(s.reg_read(SFX(0, reg::SFX_SAMPLE_LENGTH)), 500);
    assert_eq!(s.reg_read(SFX(0, reg::SFX_STEP_HI)), 1);
    assert_eq!(s.reg_read(SFX(0, reg::SFX_VOLUME_PAN)), 0x1020);
    // STOP ends it at once; both bits set also stops and does not start.
    s.reg_write(SFX(0, reg::SFX_COMMAND), reg::SFX_STOP);
    assert!(!s.sfx_active(0));
    s.reg_write(SFX(0, reg::SFX_COMMAND), reg::SFX_STOP | reg::SFX_PLAY);
    assert!(!s.sfx_active(0));
    // Idle again: the registers take writes.
    s.reg_write(SFX(0, reg::SFX_SAMPLE_START), 0x2000);
    assert_eq!(s.reg_read(SFX(0, reg::SFX_SAMPLE_START)), 0x2000);
}

#[test]
fn two_effects_are_mixed_together_and_leave_the_voices_alone() {
    let mut s = new();
    let mut b = Builder::default();
    dc_instrument(&mut b, &mut s, 0, 100);
    let (a, alen) = b.sample(&mut s, &[20i8; 50]);
    let (c, clen) = b.sample(&mut s, &[30i8; 120]);
    power_on(&mut s);
    s.reg_write(CH(0, reg::CH_VOLUME_PAN), 0xFF00);
    s.reg_write(CH(0, reg::CH_INSTR), 0);
    s.reg_write(CH(0, reg::CH_COMMAND), 0x8000 | 12);
    run_frames(&mut s, 60);
    let music = s.captured.last().unwrap().0;
    assert!(music > 0);
    play_setup(&mut s, 0, a, alen, UNITY, 0x8000);
    play_setup(&mut s, 1, c, clen, UNITY, 0x8000);
    let at = s.captured.len();
    play(&mut s, 0);
    play(&mut s, 1);
    run_frames(&mut s, 200);
    let out = &s.captured[at..];
    let level = |v: i64| ((v * 128 * 255) >> 8) as i16; // volume 128, pan 0
                                                        // The music is heard throughout, with one effect, then both, then the longer one, then neither.
    assert!(out.iter().any(|f| f.0 == music + level(20) + level(30)));
    assert!(out.iter().any(|f| f.0 == music + level(30)));
    assert_eq!(out.last().unwrap().0, music);
}

#[test]
fn six_voices_and_two_effects_fit_the_budget() {
    let mut s = new();
    let mut b = Builder::default();
    for i in 0..6 {
        b.looping_instrument(
            &mut s,
            i,
            &sirc_umf::testkit::saw(64, 90.0),
            (20, 5, 200, 10),
        );
    }
    let noise = sirc_umf::testkit::noise(4000, 3, 100.0);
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
    play(&mut s, 0);
    play(&mut s, 1);
    run_frames(&mut s, 3000);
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

#[test]
fn active_clears_as_the_last_sample_goes_out_and_stop_and_volume_are_heard_a_period_later() {
    // One-byte effect: written in period k (index `at`), sent to the converter in period k + 2.
    // ACTIVE reads 0 from the start of that period.
    let mut s = new();
    let mut b = Builder::default();
    let (start, _) = b.sample(&mut s, &[100i8; 64]);
    power_on(&mut s);
    run_frames(&mut s, 10);
    play_setup(&mut s, 0, start, 1, UNITY, 0xC800);
    let at = s.captured.len();
    play(&mut s, 0);
    let mut active = Vec::new();
    for _ in 0..4 {
        active.push(s.sfx_active(0));
        run_frames(&mut s, 1);
    }
    assert_eq!(active, [true, true, false, false]);
    assert_ne!(s.captured[at + 2], (0, 0));
    assert_eq!(s.captured[at + 1], (0, 0));

    // STOP and a volume write: the sample of the period of the write is already mixed.
    for stop in [true, false] {
        let mut s = new();
        let mut b = Builder::default();
        let (start, len) = b.sample(&mut s, &[100i8; 64]);
        power_on(&mut s);
        run_frames(&mut s, 10);
        play_setup(&mut s, 0, start, len, UNITY, 0xC800);
        play(&mut s, 0);
        run_frames(&mut s, 10);
        let at = s.captured.len();
        if stop {
            s.reg_write(SFX(0, reg::SFX_COMMAND), reg::SFX_STOP);
        } else {
            s.reg_write(SFX(0, reg::SFX_VOLUME_PAN), 0x6400);
        }
        run_frames(&mut s, 4);
        let old = s.captured[at - 1];
        assert_eq!(
            s.captured[at], old,
            "the sample of the write's period is the old one"
        );
        assert_ne!(s.captured[at + 1], old, "stop: {stop}");
        if stop {
            assert_eq!(s.captured[at + 1], (0, 0));
        }
    }
}

/// Six voices run `words` in a loop, a tick every `period` samples, with the given number of
/// effect channels playing. Returns `(ticks dropped, MEM_OVERRUN set, sample-read misses)`.
fn run_ticks(words: &[u16], period: u16, effects: usize) -> (u64, bool, u64) {
    run_ticks_for(words, period, effects, 5000)
}

fn run_ticks_for(words: &[u16], period: u16, effects: usize, frames: u64) -> (u64, bool, u64) {
    let mut s = new();
    let mut b = Builder::default();
    for i in 0..2 {
        b.looping_instrument(
            &mut s,
            i,
            &sirc_umf::testkit::saw(64, 90.0),
            (20, 5, 200, 10),
        );
    }
    let noise = sirc_umf::testkit::noise(6000, 5, 100.0);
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
    (
        s.stats.dropped_ticks - dropped0,
        s.mem_overrun(),
        s.stats.pcm_misses - misses0,
    )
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
        b.looping_instrument(
            &mut s,
            i,
            &sirc_umf::testkit::saw(64, 90.0),
            (20, 5, 200, 10),
        );
    }
    let noise = sirc_umf::testkit::noise(6000, 5, 100.0);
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
