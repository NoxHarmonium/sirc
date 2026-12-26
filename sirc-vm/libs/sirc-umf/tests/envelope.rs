//! The envelope generator against the SIRCAS manual's Envelope Generator chapter.

mod common;

use common::*;
use sirc_umf::core::{reg, EnvPhase};
use sirc_umf::Sircas;

/// A voice with a looping sample and the envelope the test gives it.
fn enveloped(shape: impl Fn(Instrument) -> Instrument) -> Sircas {
    voice(&[64; 8], UNITY, |i| shape(i).looping(0))
}

/// The envelope level and phase of the voice after each output sample, for `count` samples.
fn trace(s: &mut Sircas, c: usize, count: u64) -> Vec<(u64, u16, EnvPhase)> {
    let mut out = Vec::new();
    for _ in 0..count {
        frames(s, 1);
        let snap = s.snapshot(c);
        out.push((s.frame(), snap.env_level, snap.env_phase));
    }
    out
}

/// Run until the voice is in `phase` or `limit` samples pass; the number of samples taken.
fn until(s: &mut Sircas, phase: EnvPhase, limit: u64) -> u64 {
    for n in 0..limit {
        if s.snapshot(VOICE).env_phase == phase {
            return n;
        }
        frames(s, 1);
    }
    panic!("never reached {phase:?}");
}

#[test]
fn an_attack_of_0_reaches_full_level_at_the_note_and_then_decays() {
    let mut s = enveloped(|i| Instrument {
        attack: 0,
        decay: 3,
        sustain: 0x80,
        ..i
    });
    note(&mut s, 0);
    frames(&mut s, 1);
    let snap = s.snapshot(VOICE);
    assert_eq!(snap.env_level, 4095, "full level at once");
    assert_eq!(snap.env_phase, EnvPhase::Decay);
    frames(&mut s, 64);
    assert!(
        s.snapshot(VOICE).env_level < 4095,
        "the next update decays it"
    );
}

#[test]
fn the_attack_rises_by_its_step_stops_at_4095_and_the_phase_becomes_decay() {
    // 100 does not divide 4095, so the last step is cut short
    let mut s = enveloped(|i| Instrument {
        attack: 100,
        decay: 255,
        sustain: 0xFF,
        ..i
    });
    note(&mut s, 0);
    let levels: Vec<u16> = trace(&mut s, VOICE, 64 * 45).iter().map(|t| t.1).collect();
    let mut distinct = levels.clone();
    distinct.dedup();
    let expected: Vec<u16> = (1..=41).map(|n| (n * 100).min(4095)).collect();
    assert_eq!(
        distinct[distinct.iter().position(|l| *l == 100).unwrap()..],
        expected[..]
    );
    assert_eq!(*distinct.last().unwrap(), 4095);
}

#[test]
fn the_first_step_is_taken_at_the_note_so_a_slow_attack_starts_at_its_step_and_not_at_0() {
    let mut s = enveloped(|i| Instrument { attack: 9, ..i });
    note(&mut s, 0);
    frames(&mut s, 1);
    let snap = s.snapshot(VOICE);
    assert_eq!(snap.env_level, 9);
    assert_eq!(snap.env_phase, EnvPhase::Attack);
}

#[test]
fn decay_falls_by_its_step_and_stops_at_the_sustain_level_which_is_a_phase_of_its_own() {
    // Sustain 0x40 is (0x40 << 4) | (0x40 >> 4) = 0x404 = 1028; 50 does not divide the distance
    let mut s = enveloped(|i| Instrument {
        attack: 0,
        decay: 50,
        sustain: 0x40,
        ..i
    });
    note(&mut s, 0);
    let t = trace(&mut s, VOICE, 64 * 70);
    let last = t.last().unwrap();
    assert_eq!((last.1, last.2), (1028, EnvPhase::Sustain));
    let mut levels: Vec<u16> = t.iter().map(|x| x.1).collect();
    levels.dedup();
    assert!(levels.windows(2).all(|w| w[0] - w[1] == 50 || w[1] == 1028));
    assert!(
        levels.iter().all(|l| *l >= 1028),
        "never below the sustain level"
    );
    // And it stays there
    frames(&mut s, 64 * 20);
    assert_eq!(s.snapshot(VOICE).env_level, 1028);
}

#[test]
fn the_sustain_byte_is_converted_by_repeating_its_top_four_bits_below_it() {
    for (byte, level) in [
        (0x00, 0),
        (0xFF, 4095),
        (0xA5, 0xA5A),
        (0x10, 0x101),
        (0x0F, 0x0F0),
    ] {
        let mut s = enveloped(|i| Instrument {
            attack: 0,
            decay: 0,
            sustain: byte,
            ..i
        });
        note(&mut s, 0);
        frames(&mut s, 64 + 2);
        let snap = s.snapshot(VOICE);
        assert_eq!(snap.env_level, level, "sustain {byte:#04x}");
        assert_eq!(snap.env_phase, EnvPhase::Sustain, "sustain {byte:#04x}");
    }
}

#[test]
fn a_decay_of_0_sets_the_sustain_level_at_once() {
    let mut s = enveloped(|i| Instrument {
        attack: 0,
        decay: 0,
        sustain: 0x20,
        ..i
    });
    note(&mut s, 0);
    frames(&mut s, 64 + 2);
    assert_eq!(s.snapshot(VOICE).env_level, 0x202);
}

#[test]
fn a_sustain_of_0_is_silent_but_the_voice_is_active_and_still_glides() {
    let mut s = enveloped(|i| Instrument {
        attack: 0,
        decay: 0,
        sustain: 0,
        ..i
    });
    s.reg_write(reg::ch(VOICE, reg::CH_CONTROL), reg::CONTROL_PORTA_EN);
    s.reg_write(reg::ch(VOICE, reg::CH_PORTA_RATE), 0x10);
    note(&mut s, 0);
    frames(&mut s, 64 * 3);
    let snap = s.snapshot(VOICE);
    assert_eq!((snap.env_level, snap.env_phase), (0, EnvPhase::Sustain));
    assert!(
        s.captured.iter().rev().take(8).all(|f| *f == (0, 0)),
        "silent"
    );
    note(&mut s, 12);
    frames(&mut s, 2);
    let snap = s.snapshot(VOICE);
    assert_eq!(snap.spi_target, 2 * UNITY, "a glide: only the target moved");
    assert_eq!(snap.spi, UNITY);
}

#[test]
fn release_falls_by_its_step_to_0_and_then_the_envelope_is_inactive() {
    let mut s = enveloped(|i| Instrument {
        attack: 0,
        decay: 255,
        sustain: 0xFF,
        release: 200,
        ..i
    });
    note(&mut s, 0);
    frames(&mut s, 64 * 3);
    s.reg_write(reg::ch(VOICE, reg::CH_COMMAND), 0);
    let t = trace(&mut s, VOICE, 64 * 25);
    let mut levels: Vec<u16> = t.iter().map(|x| x.1).collect();
    levels.dedup();
    assert!(
        levels.windows(2).all(|w| w[0] - w[1] == 200 || w[1] == 0),
        "{levels:?}"
    );
    let last = t.last().unwrap();
    assert_eq!((last.1, last.2), (0, EnvPhase::Off));
    // It stays inactive
    frames(&mut s, 64 * 3);
    assert_eq!(s.snapshot(VOICE).env_phase, EnvPhase::Off);
}

#[test]
fn a_release_of_0_sets_the_level_to_0_at_the_next_update() {
    let mut s = enveloped(|i| Instrument {
        attack: 0,
        decay: 255,
        sustain: 0xFF,
        release: 0,
        ..i
    });
    note(&mut s, 0);
    frames(&mut s, 64 * 3);
    s.reg_write(reg::ch(VOICE, reg::CH_COMMAND), 0);
    frames(&mut s, 64 + 2);
    let snap = s.snapshot(VOICE);
    assert_eq!((snap.env_level, snap.env_phase), (0, EnvPhase::Off));
}

#[test]
fn a_stop_in_any_phase_goes_to_release_from_the_level_it_has_and_not_after_inactive() {
    for (attack, decay, wait, name) in [
        (5, 255, 3, "attack"),
        (0, 1, 3, "decay"),
        (0, 255, 30, "sustain"),
    ] {
        let mut s = enveloped(|i| Instrument {
            attack,
            decay,
            sustain: 0x80,
            release: 1,
            ..i
        });
        note(&mut s, 0);
        frames(&mut s, wait);
        let before = s.snapshot(VOICE);
        assert_ne!(before.env_phase, EnvPhase::Off, "{name}");
        s.reg_write(reg::ch(VOICE, reg::CH_COMMAND), 0);
        frames(&mut s, 1);
        let after = s.snapshot(VOICE);
        assert_eq!(after.env_phase, EnvPhase::Release, "{name}");
        assert!(
            after.env_level.abs_diff(before.env_level) <= 5,
            "{name}: from where it was"
        );
    }
}

#[test]
fn the_voices_update_in_their_own_samples_spread_across_every_64_and_each_once_in_64() {
    let mut s = enveloped(|i| Instrument { attack: 1, ..i });
    for c in 1..6 {
        s.reg_write(reg::ch(c, reg::CH_VOLUME_PAN), 0xFF80);
    }
    for c in 0..6 {
        s.reg_write(reg::ch(c, reg::CH_COMMAND), 0x8000);
    }
    let mut seen = vec![Vec::new(); 6];
    let mut previous = [0u16; 6];
    for _ in 0..64 * 6 {
        frames(&mut s, 1);
        for c in 0..6 {
            let level = s.snapshot(c).env_level;
            if level != previous[c] {
                seen[c].push(s.frame());
            }
            previous[c] = level;
        }
    }
    let expected_phase = [0_u64, 54, 43, 32, 22, 11];
    for c in 0..6 {
        // Skip the note's own first step, then every update is 64 samples after the last
        let updates = &seen[c][1..];
        assert!(updates.len() >= 4, "voice {c}: {seen:?}");
        assert!(
            updates.windows(2).all(|w| w[1] - w[0] == 64),
            "voice {c}: {updates:?}"
        );
        assert!(
            updates.iter().all(|f| f % 64 == expected_phase[c]),
            "voice {c} updates at {updates:?}, expected samples = {} mod 64",
            expected_phase[c]
        );
    }
}

#[test]
fn a_full_attack_decay_or_release_takes_no_more_updates_than_the_manual_gives() {
    for step in [255_u8, 100, 64, 17] {
        let n = u64::from(4095_u16.div_ceil(u16::from(step)));
        // Attack: the first step is taken at the note, so n - 1 regular updates remain
        let mut s = enveloped(|i| Instrument { attack: step, ..i });
        note(&mut s, 0);
        let took = until(&mut s, EnvPhase::Decay, 64 * (n + 2));
        assert!(
            took <= 64 * (n - 1),
            "attack {step}: {took} samples, at most {}",
            64 * (n - 1)
        );
        assert!(
            took > 64 * (n - 2),
            "attack {step}: {took} samples is too quick"
        );

        // Release from full level
        let mut s = enveloped(|i| Instrument {
            attack: 0,
            decay: 255,
            sustain: 0xFF,
            release: step,
            ..i
        });
        note(&mut s, 0);
        frames(&mut s, 64 * 3);
        s.reg_write(reg::ch(VOICE, reg::CH_COMMAND), 0);
        let took = until(&mut s, EnvPhase::Off, 64 * (n + 2));
        assert!(
            took <= 64 * n,
            "release {step}: {took} samples, at most {}",
            64 * n
        );
        assert!(
            took > 64 * (n - 1),
            "release {step}: {took} samples is too quick"
        );
    }
}

#[test]
fn a_retrigger_restarts_the_envelope_at_0_and_the_output_steps_to_the_new_first_sample() {
    // Two instruments with different first bytes, so the step in the output can be seen
    let mut s = voice(&[100; 8], UNITY, |i| i.looping(0));
    put_instrument(
        &mut s,
        1,
        Instrument {
            start: SAMPLE + 0x40,
            ..Instrument::new(8).looping(0)
        },
    );
    put_sample(&mut s, SAMPLE + 0x40, &[-100; 8]);
    note(&mut s, 0);
    frames(&mut s, 64 * 3);
    s.reg_write(reg::ch(VOICE, reg::CH_INSTR), 1);
    let before = s.captured.len();
    note(&mut s, 0);
    frames(&mut s, 8);
    let after = &s.captured[before..];
    let old = heard(100);
    let new = heard(-100);
    let at = after
        .iter()
        .position(|f| f.0 != old)
        .expect("the new note is heard");
    assert!(
        after[at..].iter().all(|f| f.0 == new),
        "straight to the new level: {after:?}"
    );
}

#[test]
fn a_note_started_at_any_clock_of_the_period_plays_its_first_byte_and_leaves_no_gap() {
    for offset in 0..FRAME {
        // A note of one byte, which is lost if its first byte is
        let mut s = voice(&[90], UNITY, |i| i);
        run_to(&mut s, 3 * FRAME + offset);
        note(&mut s, 0);
        frames(&mut s, 10);
        assert!(
            s.captured.iter().any(|f| f.0 == heard(90)),
            "a one byte note started at clock {offset} is never heard"
        );
        assert_eq!(s.stats.overruns, 0, "clock {offset}");

        // A retrigger over a loud note: the output goes from the old note to the new in one step
        let mut s = voice(&[100; 8], UNITY, |i| i.looping(0));
        put_instrument(
            &mut s,
            1,
            Instrument {
                start: SAMPLE + 0x40,
                ..Instrument::new(8).looping(0)
            },
        );
        put_sample(&mut s, SAMPLE + 0x40, &[-100; 8]);
        note(&mut s, 0);
        frames(&mut s, 64 * 3);
        s.reg_write(reg::ch(VOICE, reg::CH_INSTR), 1);
        let target = (s.clk() / FRAME + 1) * FRAME + offset;
        run_to(&mut s, target);
        let before = s.captured.len();
        note(&mut s, 0);
        frames(&mut s, 8);
        let after: Vec<i16> = s.captured[before..].iter().map(|f| f.0).collect();
        let at = after.iter().position(|v| *v != heard(100)).unwrap();
        assert!(
            after[at..].iter().all(|v| *v == heard(-100)),
            "clock {offset}: {after:?}"
        );
        assert_eq!(s.stats.overruns, 0, "clock {offset}");
    }
}
