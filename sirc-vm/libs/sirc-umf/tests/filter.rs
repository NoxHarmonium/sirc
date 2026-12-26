//! The shared filter against the SIRCAS manual's Shared Filter chapter. The reference is the
//! manual's recurrence written out again here, with its truncating shifts and 24-bit limit.

mod common;

use common::*;
use sirc_umf::core::{mod_route, reg};
use sirc_umf::Sircas;

const STATE_MAX: i64 = (1 << 23) - 1;
const STATE_MIN: i64 = -(1 << 23);

fn limit(x: i64) -> i64 {
    x.clamp(STATE_MIN, STATE_MAX)
}

/// The damping numerator `d`, with `q = d / 256`.
fn damping(resonance: u8) -> i64 {
    if resonance == 255 {
        0
    } else {
        16 + (3 * (255 - i64::from(resonance))) / 4
    }
}

#[derive(Default)]
struct Reference {
    low: i64,
    band: i64,
    saturated: u32,
}

impl Reference {
    fn lim(&mut self, x: i64) -> i64 {
        if !(STATE_MIN..=STATE_MAX).contains(&x) {
            self.saturated += 1;
        }
        limit(x)
    }
    /// One output sample for the input sum `input` (not yet multiplied by 16); the selected
    /// output, divided by 16 and limited to 20 bits.
    fn step(&mut self, input: i64, cutoff: u8, resonance: u8, mode: u16) -> i64 {
        let f = i64::from(cutoff);
        let q = damping(resonance);
        self.low = self.lim(self.low + ((f * self.band) >> 8));
        let high = self.lim((input << 4) - self.low - ((q * self.band) >> 8));
        self.band = self.lim(self.band + ((f * high) >> 8));
        let selected = match mode {
            1 => self.band,
            2 => high,
            _ => self.low,
        };
        (selected >> 4).clamp(-(1 << 19), (1 << 19) - 1)
    }
}

/// What the output pair is for a filter output `out` at volume 255 and pan 0, with the master at 255.
fn heard_filter(out: i64) -> i16 {
    let volume = (out * 255) >> 8;
    let acc = volume.clamp(-(1 << 19), (1 << 19) - 1);
    ((acc * 255) >> 8).clamp(-32768, 32767) as i16
}

/// The input sum of a voice that plays `bytes` at full volume and envelope.
fn scaled(byte: i8) -> i64 {
    ((i64::from(byte) << 8) * 4079) >> 12
}

/// `voices` voices, all filtered, playing `bytes` in a loop through the filter. The master is at 255
/// and the filter at volume 255, pan 0.
fn filtered(bytes: &[i8], voices: usize, cutoff: u8, resonance: u8, mode: u16) -> Sircas {
    let mut s = model();
    put_pitch_table(&mut s, SPIT, UNITY);
    put_instrument(&mut s, 0, Instrument::new(bytes.len() as u16).looping(0));
    put_sample(&mut s, SAMPLE, bytes);
    s.reg_write(reg::FILTER_CONFIG, mode);
    s.reg_write(reg::FILTER_CUTOFF, u16::from(cutoff));
    s.reg_write(reg::FILTER_RESONANCE, u16::from(resonance));
    s.reg_write(reg::FILTER_VOL_PAN, 0xFF00);
    for c in 0..voices {
        s.reg_write(reg::ch(c, reg::CH_VOLUME_PAN), 0xFF00);
        s.reg_write(reg::ch(c, reg::CH_CONTROL), reg::CONTROL_FILTER_EN);
        s.reg_write(reg::ch(c, reg::CH_COMMAND), 0x8000);
    }
    s
}

/// The same bytes played dry, to find which output sample the first input sample reaches.
fn first_input_at(bytes: &[i8]) -> usize {
    let mut s = model();
    put_pitch_table(&mut s, SPIT, UNITY);
    put_instrument(&mut s, 0, Instrument::new(bytes.len() as u16).looping(0));
    put_sample(&mut s, SAMPLE, bytes);
    s.reg_write(reg::ch(0, reg::CH_COMMAND), 0x8000);
    frames(&mut s, 12);
    s.captured.iter().position(|f| f.0 != 0).unwrap()
}

/// Run the model and the reference for `count` samples and report the first sample that differs.
fn compare(
    bytes: &[i8],
    voices: usize,
    cutoff: u8,
    resonance: u8,
    mode: u16,
    count: usize,
) -> Reference {
    let start = first_input_at(bytes);
    let mut s = filtered(bytes, voices, cutoff, resonance, mode);
    frames(&mut s, (start + count + 2) as u64);
    let mut reference = Reference::default();
    for n in 0..count {
        let input: i64 = voices as i64 * scaled(bytes[n % bytes.len()]);
        let out = reference.step(input, cutoff, resonance, mode);
        assert_eq!(
            s.captured[start + n].0,
            heard_filter(out),
            "sample {n}: cutoff {cutoff} resonance {resonance} mode {mode}"
        );
    }
    reference
}

#[test]
fn every_output_follows_the_recurrence_with_truncating_shifts_for_a_range_of_settings() {
    let bytes = [100_i8, 40, -70, -128, 10, 127, -5, 60];
    for (cutoff, resonance) in [
        (64, 0),
        (255, 128),
        (10, 250),
        (128, 254),
        (1, 0),
        (200, 40),
        (32, 192),
    ] {
        for mode in 0..3 {
            compare(&bytes, 1, cutoff, resonance, mode, 300);
        }
    }
}

#[test]
fn the_damping_follows_the_manuals_formula_for_every_resonance() {
    let bytes = [127_i8, 0, 0, 0, -128, 0, 0, 0];
    for resonance in [0_u8, 1, 2, 3, 64, 127, 128, 200, 250, 253, 254, 255] {
        compare(&bytes, 1, 40, resonance, 1, 120);
    }
}

#[test]
fn the_states_are_limited_to_24_bits_and_do_not_wrap() {
    // A loud square wave at the pole frequency of cutoff 64, 25 samples to a cycle, into a
    // filter with no damping: the band state grows until it reaches the limit
    let mut bytes = vec![127_i8; 12];
    bytes.extend([-128_i8; 13]);
    let reference = compare(&bytes, 1, 64, 255, 1, 9000);
    assert!(
        reference.saturated > 0,
        "the filter never reached its limit"
    );
}

#[test]
fn a_cutoff_of_0_holds_the_states_and_the_filter_resumes_from_them() {
    let mut s = filtered(&[100, 100, 100, 100], 1, 128, 0, 0);
    frames(&mut s, 60);
    // Take the input away and stop the filter moving
    s.reg_write(reg::ch(0, reg::CH_VOLUME_PAN), 0);
    s.reg_write(reg::FILTER_CUTOFF, 0);
    frames(&mut s, 20);
    let held = s.captured.last().unwrap().0;
    assert_ne!(held, 0, "a low-pass output holds a constant");
    frames(&mut s, 20);
    assert_eq!(s.captured[s.captured.len() - 10..], [(held, 0); 10]);
    // Raised again it carries on from the held state, with no step, and falls away
    s.reg_write(reg::FILTER_CUTOFF, 128);
    frames(&mut s, 1);
    assert!(s.captured.last().unwrap().0.abs_diff(held) < 400, "no step");
    frames(&mut s, 400);
    assert!(s.captured.last().unwrap().0.abs() < held.abs() / 4);
}

/// A filter at resonance 255 set ringing and then left with no voice routed to it, with the output
/// muted for 200 samples or not. The last 60 output samples.
fn ringing(muted: bool) -> Vec<(i16, i16)> {
    let mut s = filtered(&[127, 127, -128, -128], 1, 64, 255, 1);
    frames(&mut s, 80);
    s.reg_write(reg::CONFIG, if muted { 0 } else { 0x8000 });
    s.reg_write(reg::ch(0, reg::CH_VOLUME_PAN), 0);
    // No voice is routed to the filter any more
    s.reg_write(reg::ch(0, reg::CH_CONTROL), 0);
    frames(&mut s, 200);
    if muted {
        assert!(s.captured.iter().rev().take(20).all(|f| *f == (0, 0)));
    }
    // Not in the cycle that starts a period, whose write is taken a period later
    run_for(&mut s, 1);
    s.reg_write(reg::CONFIG, 0x8000);
    frames(&mut s, 60);
    s.captured[s.captured.len() - 60..].to_vec()
}

#[test]
fn the_filter_runs_while_the_output_is_muted_and_with_no_voice_routed_to_it() {
    let audible = ringing(false);
    // At resonance 255 the band-pass output goes on oscillating at the pole frequency, about 25
    // samples to a cycle, and does not freeze or die away
    let values: Vec<i16> = audible.iter().map(|f| f.0).collect();
    let crossings = values
        .windows(2)
        .filter(|w| (w[0] < 0) != (w[1] < 0))
        .count();
    assert!(
        values.iter().any(|v| *v > 1000) && values.iter().any(|v| *v < -1000),
        "{values:?}"
    );
    assert!(
        (3..=8).contains(&crossings),
        "{crossings} zero crossings in 60 samples"
    );
    // And muting the output for 200 samples made no difference to where it had got to
    assert_eq!(ringing(true), audible);
}

#[test]
fn a_resonance_of_255_keeps_a_constant_amplitude_and_below_it_a_loud_sound_dies_to_about_zero() {
    let burst = [127_i8, 127, -128, -128];
    // Undamped: the amplitude is held
    let mut s = filtered(&burst, 1, 64, 255, 1);
    frames(&mut s, 40);
    s.reg_write(reg::ch(0, reg::CH_VOLUME_PAN), 0);
    frames(&mut s, 60);
    let peak = |s: &Sircas, n: usize| {
        s.captured
            .iter()
            .rev()
            .take(n)
            .map(|f| f.0.unsigned_abs())
            .max()
            .unwrap()
    };
    let early = peak(&s, 60);
    frames(&mut s, 3000);
    let late = peak(&s, 60);
    assert!(
        early > 1000 && late.abs_diff(early) <= early / 50,
        "{early} then {late}"
    );

    // Damped: it settles to within about 5 of zero
    for resonance in [0_u8, 128, 250, 254] {
        for cutoff in [8_u8, 64, 200] {
            let mut s = filtered(&burst, 6, cutoff, resonance, 0);
            frames(&mut s, 40);
            s.reg_write(reg::ch(0, reg::CH_VOLUME_PAN), 0);
            for c in 1..6 {
                s.reg_write(reg::ch(c, reg::CH_VOLUME_PAN), 0);
            }
            frames(&mut s, 12_000);
            let tail = peak(&s, 200);
            assert!(tail <= 6, "resonance {resonance} cutoff {cutoff}: {tail}");
        }
    }
}

#[test]
fn the_filter_output_is_scaled_by_its_volume_and_divided_between_the_channels_by_its_pan() {
    let acc = |volume: i64, pan: i64, out: i64| {
        let v = (out * volume) >> 8;
        let r = (v * pan) >> 8;
        (((((v - r) * 255) >> 8) as i16), (((r * 255) >> 8) as i16))
    };
    for (volume, pan) in [(255_u16, 0_u16), (100, 128), (255, 255), (0, 128), (37, 77)] {
        let bytes = [100_i8; 4];
        let start = first_input_at(&bytes);
        let mut s = filtered(&bytes, 1, 255, 0, 2);
        s.reg_write(reg::FILTER_VOL_PAN, volume << 8 | pan);
        frames(&mut s, (start + 40) as u64);
        let mut reference = Reference::default();
        for n in 0..30 {
            let out = reference.step(scaled(100), 255, 0, 2);
            assert_eq!(
                s.captured[start + n],
                acc(i64::from(volume), i64::from(pan), out),
                "volume {volume} pan {pan} sample {n}"
            );
        }
    }
}

#[test]
fn the_filter_registers_read_back_and_reset_to_zero_with_a_zero_filter_state() {
    let mut s = Sircas::new(Default::default());
    for r in [
        reg::FILTER_CONFIG,
        reg::FILTER_CUTOFF,
        reg::FILTER_RESONANCE,
        reg::FILTER_VOL_PAN,
    ] {
        assert_eq!(s.reg_read(r), 0, "register {r:#06x} at reset");
    }
    s.reg_write(reg::FILTER_CONFIG, 0xFFFF);
    assert_eq!(s.reg_read(reg::FILTER_CONFIG), 3, "only bits 1-0 are kept");
    s.reg_write(reg::FILTER_CUTOFF, 0xABCD);
    assert_eq!(s.reg_read(reg::FILTER_CUTOFF), 0xCD);
    s.reg_write(reg::FILTER_RESONANCE, 0x1234);
    assert_eq!(s.reg_read(reg::FILTER_RESONANCE), 0x34);
    s.reg_write(reg::FILTER_VOL_PAN, 0x7B21);
    assert_eq!(s.reg_read(reg::FILTER_VOL_PAN), 0x7B21);

    // Reset clears the state the filter has built up
    let mut s = filtered(&[127, 127, -128, -128], 1, 64, 255, 1);
    frames(&mut s, 60);
    s.reset_registers();
    s.reg_write(reg::CONFIG, 0x8000);
    s.reg_write(reg::FILTER_VOL_PAN, 0xFF00);
    s.reg_write(reg::FILTER_RESONANCE, 255);
    s.reg_write(reg::FILTER_CUTOFF, 64);
    let before = s.captured.len();
    frames(&mut s, 30);
    assert!(
        s.captured[before..].iter().all(|f| *f == (0, 0)),
        "nothing rings after a reset"
    );
}

/// A filter on a signal that is not steady, with a source steering its cutoff or pan that
/// started first, against a twin whose register holds the value in force from the start.
fn steered(route: Option<u16>, byte: i8, cutoff: u8, pan: u8) -> Vec<(i16, i16)> {
    let bytes = [100_i8, -50, 30, -100, 7, 90, -128, 20];
    let mut s = filtered(&bytes, 1, cutoff, 100, 2);
    s.reg_write(reg::ch(0, reg::CH_COMMAND), 0);
    s.reg_write(reg::ch(0, reg::CH_VOLUME_PAN), 0);
    s.reg_write(reg::FILTER_VOL_PAN, 0xFF00 | u16::from(pan));
    if let Some(route) = route {
        s.reg_write(reg::ch(1, reg::CH_VOLUME_PAN), 0xFF00);
        put_instrument(
            &mut s,
            1,
            Instrument {
                start: SAMPLE + 0x40,
                ..Instrument::new(8).looping(0)
            },
        );
        put_sample(&mut s, SAMPLE + 0x40, &[byte; 8]);
        s.reg_write(reg::ch(1, reg::CH_INSTR), 1);
        s.reg_write(reg::ch(1, reg::CH_MOD_ROUTE), route);
        s.reg_write(reg::ch(1, reg::CH_CONTROL), reg::CONTROL_MOD_MODE);
        s.reg_write(reg::ch(1, reg::CH_COMMAND), 0x8000);
    }
    frames(&mut s, 30);
    s.reg_write(reg::ch(0, reg::CH_VOLUME_PAN), 0xFF00);
    s.reg_write(reg::ch(0, reg::CH_COMMAND), 0x8000);
    frames(&mut s, 200);
    s.captured[40..].to_vec()
}

#[test]
fn a_source_steers_the_cutoff_in_steps_of_16_and_the_filter_pan_in_units_of_the_register() {
    let m = |byte: i8| (((i64::from(byte) << 8) * 4079) >> 12) >> 8;
    let shl = |v: i64, s: i32| if s >= 0 { v << s } else { v >> -s };
    for byte in [100_i8, -100, 20, -3] {
        for shift in [-8_i8, -6, -4, -2, 0] {
            for invert in [false, true] {
                let mm = if invert { -m(byte) } else { m(byte) };
                let cutoff = (100 + shl(mm, i32::from(shift) + 4)).clamp(0, 255) as u8;
                assert_eq!(
                    steered(Some(mod_route(4, 0, shift, invert)), byte, 100, 128),
                    steered(None, byte, cutoff, 128),
                    "cutoff: byte {byte} shift {shift} inv {invert}"
                );
                let pan = (128 + shl(mm, i32::from(shift))).clamp(0, 255) as u8;
                assert_eq!(
                    steered(Some(mod_route(6, 0, shift, invert)), byte, 100, 128),
                    steered(None, byte, 100, pan),
                    "pan: byte {byte} shift {shift} inv {invert}"
                );
            }
        }
    }
}
