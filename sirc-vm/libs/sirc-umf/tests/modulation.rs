//! Modulation against the SIRCAS manual's Modulation chapter. A modulated model is compared
//! with a twin that has no modulation and the register set to the value the manual says is in
//! force, so each test checks the manual's arithmetic and not the model's own.

mod common;

use common::*;
use sirc_umf::core::{mod_route, reg};
use sirc_umf::Sircas;

const SOURCE: usize = 0;
const DEST: usize = 1;
const DEST_BYTE: i8 = 100;

/// What a modulation source whose voice plays the constant `byte` at full volume and envelope
/// gives the device: the high eight bits of its scaled sample.
fn m_of(byte: i8) -> i64 {
    (((i64::from(byte) << 8) * 4079) >> 12) >> 8
}

fn shl(value: i64, shift: i32) -> i64 {
    if shift >= 0 {
        value << shift
    } else {
        value >> -shift
    }
}

/// The change the manual gives: M, negated by INV, times 2^(SHIFT + K).
fn delta(byte: i8, shift: i8, invert: bool, k: i32) -> i64 {
    let m = m_of(byte);
    shl(if invert { -m } else { m }, i32::from(shift) + k)
}

/// A constant sample as an instrument of its own, so each voice has its own bytes.
fn constant(s: &mut Sircas, voice: usize, byte: i8) {
    let v = voice as u16;
    put_instrument(
        s,
        v,
        Instrument {
            start: SAMPLE + 0x40 * v,
            ..Instrument::new(8).looping(0)
        },
    );
    put_sample(s, SAMPLE + 0x40 * v, &[byte; 8]);
    s.reg_write(reg::ch(voice, reg::CH_INSTR), v);
}

/// Voice 0 a modulation source and voice 1 a sounding voice with the given volume and pan, both
/// started. `route` is the source's `MOD_ROUTE`.
fn rig(source_byte: i8, route: u16, volume: u8, pan: u8, master: u8) -> Sircas {
    let mut s = model();
    put_pitch_table(&mut s, SPIT, UNITY);
    s.reg_write(reg::MASTER_VOL, u16::from(master));
    constant(&mut s, SOURCE, source_byte);
    constant(&mut s, DEST, DEST_BYTE);
    s.reg_write(reg::ch(SOURCE, reg::CH_VOLUME_PAN), 0xFF00);
    s.reg_write(reg::ch(SOURCE, reg::CH_MOD_ROUTE), route);
    s.reg_write(reg::ch(SOURCE, reg::CH_CONTROL), reg::CONTROL_MOD_MODE);
    s.reg_write(
        reg::ch(DEST, reg::CH_VOLUME_PAN),
        u16::from(volume) << 8 | u16::from(pan),
    );
    for c in [SOURCE, DEST] {
        s.reg_write(reg::ch(c, reg::CH_COMMAND), 0x8000);
    }
    frames(&mut s, 16);
    s
}

/// The same without modulation: the source is not a source and the registers hold the values
/// in force.
fn twin(volume: i64, pan: i64, master: i64) -> Sircas {
    let mut s = rig(
        0,
        0,
        volume.clamp(0, 255) as u8,
        pan.clamp(0, 255) as u8,
        master.clamp(0, 255) as u8,
    );
    s.reg_write(reg::ch(SOURCE, reg::CH_CONTROL), 0);
    s
}

fn steady(s: &Sircas) -> (i16, i16) {
    let last = *s.captured.last().unwrap();
    assert_eq!(
        s.captured[s.captured.len() - 4..],
        [last; 4],
        "the output is steady"
    );
    last
}

const BYTES: [i8; 7] = [100, -100, 40, -128, 127, 3, -3];

#[test]
fn a_source_steers_the_volume_by_m_times_2_to_the_shift_and_the_sum_is_limited_to_0_to_255() {
    for byte in BYTES {
        for shift in -8..=7_i8 {
            for invert in [false, true] {
                for volume in [0_u8, 100, 255] {
                    let route = mod_route(2, DEST as u16, shift, invert);
                    let in_force = i64::from(volume) + delta(byte, shift, invert, 0);
                    let got = steady(&rig(byte, route, volume, 0, 255));
                    let want = steady(&twin(in_force, 0, 255));
                    assert_eq!(
                        got, want,
                        "byte {byte} shift {shift} inv {invert} volume {volume}"
                    );
                }
            }
        }
    }
}

#[test]
fn a_source_steers_the_pan_and_the_master_volume_the_same_way() {
    for byte in BYTES {
        for shift in [-8_i8, -3, 0, 1, 7] {
            for invert in [false, true] {
                let pan_route = mod_route(3, DEST as u16, shift, invert);
                let pan = 128 + delta(byte, shift, invert, 0);
                assert_eq!(
                    steady(&rig(byte, pan_route, 200, 128, 255)),
                    steady(&twin(200, pan, 255)),
                    "pan: byte {byte} shift {shift} inv {invert}"
                );
                let master_route = mod_route(5, 0, shift, invert);
                let master = 100 + delta(byte, shift, invert, 0);
                assert_eq!(
                    steady(&rig(byte, master_route, 200, 0, 100)),
                    steady(&twin(200, 0, master)),
                    "master: byte {byte} shift {shift} inv {invert}"
                );
            }
        }
    }
}

#[test]
fn the_register_keeps_the_programmed_value_and_clearing_mod_mode_or_dest_returns_to_it() {
    let route = mod_route(2, DEST as u16, 0, false);
    let mut s = rig(100, route, 50, 0, 255);
    assert_ne!(
        steady(&s),
        steady(&twin(50, 0, 255)),
        "the source is doing something"
    );
    assert_eq!(
        s.reg_read(reg::ch(DEST, reg::CH_VOLUME_PAN)),
        50 << 8,
        "the register is as written"
    );

    // The source is a sounding voice once it is not a source, so it is turned down
    s.reg_write(reg::ch(SOURCE, reg::CH_VOLUME_PAN), 0);
    s.reg_write(reg::ch(SOURCE, reg::CH_CONTROL), 0);
    frames(&mut s, 8);
    assert_eq!(steady(&s), steady(&twin(50, 0, 255)), "MOD_MODE cleared");

    let mut s = rig(100, route, 50, 0, 255);
    s.reg_write(
        reg::ch(SOURCE, reg::CH_MOD_ROUTE),
        mod_route(0, DEST as u16, 0, false),
    );
    frames(&mut s, 8);
    assert_eq!(steady(&s), steady(&twin(50, 0, 255)), "DEST set to 0");
}

#[test]
fn the_lowest_numbered_source_wins_a_destination_and_other_destinations_do_not_conflict() {
    let two_sources = || {
        let mut s = rig(30, mod_route(2, DEST as u16, 0, false), 50, 0, 255);
        constant(&mut s, 2, 90);
        s.reg_write(reg::ch(2, reg::CH_VOLUME_PAN), 0xFF00);
        s.reg_write(
            reg::ch(2, reg::CH_MOD_ROUTE),
            mod_route(2, DEST as u16, 1, true),
        );
        s.reg_write(reg::ch(2, reg::CH_CONTROL), reg::CONTROL_MOD_MODE);
        s.reg_write(reg::ch(2, reg::CH_COMMAND), 0x8000);
        frames(&mut s, 12);
        s
    };
    assert_eq!(
        steady(&two_sources()),
        steady(&twin(50 + delta(30, 0, false, 0), 0, 255)),
        "voice 0 wins"
    );

    // Voice 0 with no destination does not take part, so voice 2 wins
    let mut s = two_sources();
    s.reg_write(reg::ch(0, reg::CH_MOD_ROUTE), 0);
    frames(&mut s, 8);
    assert_eq!(
        steady(&s),
        steady(&twin(50 + delta(90, 1, true, 0), 0, 255)),
        "voice 2 wins"
    );

    // Different destinations: voice 0 on the volume and voice 2 on the pan
    let mut s = two_sources();
    s.reg_write(
        reg::ch(2, reg::CH_MOD_ROUTE),
        mod_route(3, DEST as u16, 0, false),
    );
    frames(&mut s, 8);
    assert_eq!(
        steady(&s),
        steady(&twin(
            50 + delta(30, 0, false, 0),
            delta(90, 0, false, 0),
            255
        )),
        "both apply"
    );
}

#[test]
fn a_modulation_value_takes_effect_one_sample_after_the_sample_that_computed_it() {
    let first_heard = |s: &Sircas| s.captured.iter().position(|f| *f != (0, 0)).unwrap();
    // The note as a sound
    let mut dry = model();
    put_pitch_table(&mut dry, SPIT, UNITY);
    constant(&mut dry, SOURCE, 100);
    dry.reg_write(reg::ch(SOURCE, reg::CH_VOLUME_PAN), 0xFF00);
    frames(&mut dry, 8);
    dry.reg_write(reg::ch(SOURCE, reg::CH_COMMAND), 0x8000);
    frames(&mut dry, 12);

    // The same note as a source, steering the volume of a voice that is already playing at 0
    let mut modulated = model();
    put_pitch_table(&mut modulated, SPIT, UNITY);
    constant(&mut modulated, SOURCE, 100);
    constant(&mut modulated, DEST, DEST_BYTE);
    modulated.reg_write(reg::ch(SOURCE, reg::CH_VOLUME_PAN), 0xFF00);
    modulated.reg_write(
        reg::ch(SOURCE, reg::CH_MOD_ROUTE),
        mod_route(2, DEST as u16, 0, false),
    );
    modulated.reg_write(reg::ch(SOURCE, reg::CH_CONTROL), reg::CONTROL_MOD_MODE);
    modulated.reg_write(reg::ch(DEST, reg::CH_VOLUME_PAN), 0x0000);
    modulated.reg_write(reg::ch(DEST, reg::CH_COMMAND), 0x8000);
    frames(&mut modulated, 8);
    modulated.reg_write(reg::ch(SOURCE, reg::CH_COMMAND), 0x8000);
    frames(&mut modulated, 12);
    assert_eq!(first_heard(&modulated), first_heard(&dry) + 1);
}

#[test]
fn modulating_the_volume_of_a_voice_that_is_not_sounding_makes_no_sound() {
    let mut s = model();
    put_pitch_table(&mut s, SPIT, UNITY);
    constant(&mut s, SOURCE, 100);
    s.reg_write(reg::ch(SOURCE, reg::CH_VOLUME_PAN), 0xFF00);
    s.reg_write(
        reg::ch(SOURCE, reg::CH_MOD_ROUTE),
        mod_route(2, DEST as u16, 4, false),
    );
    s.reg_write(reg::ch(SOURCE, reg::CH_CONTROL), reg::CONTROL_MOD_MODE);
    s.reg_write(reg::ch(SOURCE, reg::CH_COMMAND), 0x8000);
    frames(&mut s, 20);
    assert_eq!(steady(&s), (0, 0), "the destination's envelope is inactive");
}

/// The position of voice 1 after each of `count` samples, as steps between them.
fn steps(s: &mut Sircas, count: usize) -> Vec<u32> {
    let mut last = s.snapshot(DEST).spa;
    let mut out = Vec::new();
    for _ in 0..count {
        frames(s, 1);
        let now = s.snapshot(DEST).spa;
        out.push(now.wrapping_sub(last));
        last = now;
    }
    out
}

#[test]
fn pitch_modulation_adds_m_times_2_to_the_shift_plus_4_to_the_step_in_raw_units() {
    for byte in [100_i8, -100, 40, -3] {
        for shift in [-8_i8, -4, 0, 2, 7] {
            for invert in [false, true] {
                let route = mod_route(1, DEST as u16, shift, invert);
                // A long loop, so a step never wraps the position
                let mut s = rig(byte, route, 255, 0, 255);
                let expected = (i64::from(UNITY) + delta(byte, shift, invert, 4))
                    .clamp(0, i64::from(u32::MAX)) as u32;
                let got = steps(&mut s, 12);
                // The loop is 8 bytes: positions wrap by 8 << 16
                let wrapped: Vec<u32> = got.iter().map(|d| d.rem_euclid(8 << 16)).collect();
                let want = expected.rem_euclid(8 << 16);
                assert!(
                    wrapped[4..].iter().all(|d| *d == want),
                    "byte {byte} shift {shift} inv {invert}: {wrapped:?} want {want}"
                );
            }
        }
    }
}

#[test]
fn a_pitch_that_modulation_would_take_below_0_is_limited_to_0_and_the_position_holds() {
    // A step of 0x100 less 128 << 11 is far below 0
    let mut s = rig(-128, mod_route(1, DEST as u16, 0, false), 255, 0, 255);
    put_pitch_table(&mut s, SPIT, 0x100);
    s.reg_write(reg::ch(DEST, reg::CH_COMMAND), 0x8000);
    frames(&mut s, 8);
    let held = steps(&mut s, 8);
    assert!(held.iter().all(|d| *d == 0), "{held:?}");
}

#[test]
fn a_voice_may_modulate_itself_and_the_register_it_steers_is_not_changed() {
    // A source steering its own pitch: its position moves by the modulated step
    for (shift, invert) in [(0_i8, false), (-2, true), (2, false)] {
        let mut s = model();
        put_pitch_table(&mut s, SPIT, UNITY);
        constant(&mut s, SOURCE, 100);
        s.reg_write(reg::ch(SOURCE, reg::CH_VOLUME_PAN), 0xFF40);
        s.reg_write(
            reg::ch(SOURCE, reg::CH_MOD_ROUTE),
            mod_route(1, SOURCE as u16, shift, invert),
        );
        s.reg_write(reg::ch(SOURCE, reg::CH_CONTROL), reg::CONTROL_MOD_MODE);
        s.reg_write(reg::ch(SOURCE, reg::CH_COMMAND), 0x8000);
        frames(&mut s, 12);
        let step = (i64::from(UNITY) + delta(100, shift, invert, 4)).clamp(0, i64::from(u32::MAX));
        let mut last = s.snapshot(SOURCE).spa;
        for _ in 0..6 {
            frames(&mut s, 1);
            let now = s.snapshot(SOURCE).spa;
            assert_eq!(
                i64::from(now.wrapping_sub(last)).rem_euclid(8 << 16),
                step.rem_euclid(8 << 16),
                "shift {shift} inv {invert}"
            );
            last = now;
        }
        assert_eq!(s.reg_read(reg::ch(SOURCE, reg::CH_VOLUME_PAN)), 0xFF40);
    }
}
