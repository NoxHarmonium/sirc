//! Effect players (`SFX0`, `SFX1`): the behaviour of the manual's Effect Players chapter and the
//! acceptance criteria of `docs/audio/SFX-CHANGE-PROPOSAL.md`.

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

fn play_setup(
    s: &mut Sircas,
    e: usize,
    start: u16,
    len: u16,
    step: u32,
    vol_pan: u16,
    target: u16,
) {
    s.reg_write(SFX(e, reg::SFX_SAMPLE_START), start);
    s.reg_write(SFX(e, reg::SFX_SAMPLE_LENGTH), len);
    s.reg_write(SFX(e, reg::SFX_STEP_HI), (step >> 16) as u16);
    s.reg_write(SFX(e, reg::SFX_STEP_LO), step as u16);
    s.reg_write(SFX(e, reg::SFX_VOLUME_PAN), vol_pan);
    s.reg_write(SFX(e, reg::SFX_TARGET), target);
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

/// Run a scene for `total` frames, starting an effect on `target` at frame `at` with a given volume
/// and pan; returns the captured output and every frame's channel snapshots.
fn run_scene(
    effect: Option<(u16, u16, u16)>,
    at: u64,
    total: u64,
    len: u16,
) -> (Vec<(i16, i16)>, Vec<Vec<sirc_umf::core::ChannelSnapshot>>) {
    let mut sc = scene(len as usize);
    let mut snaps = Vec::new();
    for f in 0..total {
        if f == at {
            if let Some((vol_pan, target, _)) = effect {
                play_setup(&mut sc.s, 0, sc.effect_start, len, UNITY, vol_pan, target);
                play(&mut sc.s, 0);
            }
        }
        run_frames(&mut sc.s, 1);
        snaps.push((0..6).map(|c| sc.s.snapshot(c)).collect());
    }
    (sc.s.captured.clone(), snaps)
}

#[test]
fn music_state_is_identical_with_and_without_an_effect_for_every_kind_of_target() {
    // Targets: 0 by hand (dry), 1 sequenced (dry), 2 modulation source, 4 filtered.
    for target in [0u16, 1, 2, 4] {
        let (_, base) = run_scene(None, 0, 900, 300);
        let (_, with) = run_scene(Some((0xFF80, target, 0)), 100, 900, 300);
        assert_eq!(base, with, "target {target}: a voice's state changed");
    }
}

#[test]
fn a_dry_target_returns_bit_exact_after_the_effect_and_is_otherwise_silent_for_it() {
    for target in [0u16, 1] {
        let (base, _) = run_scene(None, 0, 900, 300);
        let (with, _) = run_scene(Some((0xFF80, target, 0)), 100, 900, 300);
        // Before the effect reaches the converter: identical.
        assert_eq!(base[..100], with[..100]);
        // During it the mix differs.
        assert_ne!(base[110..400], with[110..400]);
        // From a few frames after the effect: bit-exact again (no stale byte).
        assert_eq!(base[410..], with[410..], "target {target}");
    }
}

#[test]
fn a_filtered_target_keeps_feeding_the_filter_and_the_effect_sits_beside_it() {
    let (base, _) = run_scene(None, 0, 900, 300);
    // Zero volume: nothing is added, nothing is removed.
    let (quiet, _) = run_scene(Some((0x0080, 4, 0)), 100, 900, 300);
    assert_eq!(base, quiet);
    // At volume: the output is the unchanged music plus the effect, with only rounding apart.
    let (loud, _) = run_scene(Some((0xFF80, 4, 0)), 100, 900, 300);
    let (other, _) = run_scene(Some((0xFF80, 3, 0)), 100, 900, 300);
    assert_ne!(base, loud);
    // Same effect, different target: the filtered voice's contribution is what differs. With a
    // filtered target nothing was removed, so the effect alone is the difference from the baseline.
    let effect_only = |v: &Vec<(i16, i16)>| {
        (110..390)
            .map(|i| i32::from(v[i].0) - i32::from(base[i].0))
            .collect::<Vec<_>>()
    };
    let d = effect_only(&loud);
    // The effect is noise; its left share at pan 128 is half of byte * 255, scaled by master 255/256.
    assert!(d.iter().any(|x| x.abs() > 1000));
    // A dry target loses its own sound and so differs from the filtered-target case.
    assert_ne!(effect_only(&other), d);
}

#[test]
fn effect_level_latency_and_active_status() {
    let mut s = new();
    let mut b = Builder::default();
    let (start, len) = b.sample(&mut s, &[100i8; 64]);
    power_on(&mut s);
    run_frames(&mut s, 10);
    play_setup(&mut s, 0, start, len, UNITY, 0xC800, 0);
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
    play_setup(&mut s, 0, 0xFFFE, 4, UNITY / 4, 0xFF00, 0);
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
    // Zero length and a reserved target do not start.
    play_setup(&mut s, 0, 0x1000, 0, UNITY, 0xFF80, 0);
    play(&mut s, 0);
    assert!(!s.sfx_active(0));
    play_setup(&mut s, 0, 0x1000, 10, UNITY, 0xFF80, 6);
    play(&mut s, 0);
    assert!(!s.sfx_active(0));
    // A good one: writes to the sample, step and target are held while it plays; volume is live.
    play_setup(&mut s, 0, 0x1000, 500, UNITY, 0xFF80, 2);
    play(&mut s, 0);
    run_frames(&mut s, 5);
    s.reg_write(SFX(0, reg::SFX_SAMPLE_START), 0x2000);
    s.reg_write(SFX(0, reg::SFX_SAMPLE_LENGTH), 5);
    s.reg_write(SFX(0, reg::SFX_STEP_HI), 7);
    s.reg_write(SFX(0, reg::SFX_TARGET), 3);
    s.reg_write(SFX(0, reg::SFX_VOLUME_PAN), 0x1020);
    assert_eq!(s.reg_read(SFX(0, reg::SFX_SAMPLE_START)), 0x1000);
    assert_eq!(s.reg_read(SFX(0, reg::SFX_SAMPLE_LENGTH)), 500);
    assert_eq!(s.reg_read(SFX(0, reg::SFX_STEP_HI)), 1);
    assert_eq!(s.reg_read(SFX(0, reg::SFX_TARGET)), 2);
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
fn two_effects_on_one_voice_mask_it_until_the_last_ends_and_both_are_heard() {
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
    play_setup(&mut s, 0, a, alen, UNITY, 0x8000, 0);
    play_setup(&mut s, 1, c, clen, UNITY, 0x8000, 0);
    let at = s.captured.len();
    play(&mut s, 0);
    play(&mut s, 1);
    run_frames(&mut s, 200);
    let out = &s.captured[at..];
    let level = |v: i64| ((v * 128 * 255) >> 8) as i16; // volume 128, pan 0
                                                        // Both heard together, then the longer alone; the voice never appears in between.
    assert!(out.iter().any(|f| f.0 == level(20) + level(30)));
    assert!(out.iter().any(|f| f.0 == level(30)));
    assert!(!out
        .iter()
        .any(|f| f.0 > level(20) + level(30) + 1 && f.0 < music));
    // And it returns afterwards.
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
    play_setup(&mut s, 0, start, len, UNITY, 0x8080, 0);
    play_setup(&mut s, 1, start, len, UNITY / 2, 0x8080, 5);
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
    play_setup(&mut s, 0, start, 1, UNITY, 0xC800, 0);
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
        play_setup(&mut s, 0, start, len, UNITY, 0xC800, 0);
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
