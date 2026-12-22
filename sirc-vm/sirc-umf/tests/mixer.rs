//! Voice gain, panning, mixing, the master volume and the output limit, against the SIRCAS
//! manual's Mixer and Output chapter.

mod common;

use common::*;
use sirc_umf::core::reg;
use sirc_umf::Sircas;

/// What one voice holding the constant byte `byte` at the volume and pan, with its envelope at
/// full level, adds to the two accumulators, from the manual's formulas.
fn shares(byte: i8, volume: u8, pan: u8) -> (i64, i64) {
    let gain = (4095_i64 * i64::from(volume)) >> 8;
    let scaled = ((i64::from(byte) << 8) * gain) >> 12;
    let right = (scaled * i64::from(pan)) >> 8;
    (scaled - right, right)
}

fn master(accumulator: i64, volume: u8) -> i16 {
    ((accumulator * i64::from(volume)) >> 8).clamp(-32768, 32767) as i16
}

/// A voice for each entry of `voices`, playing `(byte, volume, pan)` at the peak of its envelope.
fn mix(voices: &[(i8, u8, u8)], master_volume: u8) -> Sircas {
    let mut s = model();
    s.reg_write(reg::MASTER_VOL, u16::from(master_volume));
    for (c, (byte, volume, pan)) in voices.iter().enumerate() {
        let c16 = c as u16;
        put_instrument(
            &mut s,
            c16,
            Instrument {
                start: SAMPLE + 0x40 * c16,
                ..Instrument::new(4).looping(0)
            },
        );
        put_sample(&mut s, SAMPLE + 0x40 * c16, &[*byte; 4]);
        s.reg_write(
            reg::ch(c, reg::CH_VOLUME_PAN),
            u16::from(*volume) << 8 | u16::from(*pan),
        );
        s.reg_write(reg::ch(c, reg::CH_INSTR), c16);
    }
    put_pitch_table(&mut s, SPIT, UNITY);
    for c in 0..voices.len() {
        s.reg_write(reg::ch(c, reg::CH_COMMAND), 0x8000);
    }
    frames(&mut s, 12);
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

#[test]
fn the_largest_gain_is_4079_and_a_full_scale_byte_is_32377_or_minus_32632() {
    // The manual's own figures, before the master volume
    assert_eq!(shares(127, 255, 0), (32377, 0));
    assert_eq!(shares(-128, 255, 0), (-32632, 0));
    // And the device gives them, through the master volume of 255
    assert_eq!(steady(&mix(&[(127, 255, 0)], 255)).0, master(32377, 255));
    assert_eq!(steady(&mix(&[(-128, 255, 0)], 255)).0, master(-32632, 255));
}

#[test]
fn the_gain_is_the_level_times_the_volume_shifted_by_8_and_the_scaling_rounds_down() {
    for (byte, volume) in [
        (100, 1),
        (100, 2),
        (-100, 3),
        (77, 128),
        (-77, 129),
        (1, 255),
        (-1, 255),
    ] {
        let s = mix(&[(byte, volume, 0)], 255);
        let (left, right) = shares(byte, volume, 0);
        assert_eq!(
            steady(&s),
            (master(left, 255), master(right, 255)),
            "{byte} at {volume}"
        );
    }
}

#[test]
fn a_volume_of_0_is_silent_and_a_voice_is_reset_to_volume_0_and_pan_128() {
    let s = mix(&[(100, 0, 0)], 255);
    assert_eq!(steady(&s), (0, 0));
    let fresh = sirc_umf::Sircas::new(Default::default());
    assert_eq!(fresh.reg_read(reg::ch(3, reg::CH_VOLUME_PAN)), 0x0080);
    assert_eq!(fresh.reg_read(reg::MASTER_VOL), 255);
}

#[test]
fn the_right_share_is_the_scaled_sample_times_the_pan_shifted_by_8_and_the_left_is_the_rest() {
    for byte in [100_i8, -100, 1, -1, 127, -128] {
        for pan in [0_u8, 1, 64, 127, 128, 129, 200, 255] {
            let s = mix(&[(byte, 200, pan)], 255);
            let (left, right) = shares(byte, 200, pan);
            assert_eq!(
                steady(&s),
                (master(left, 255), master(right, 255)),
                "{byte} pan {pan}"
            );
            // The two shares add up to the scaled sample
            assert_eq!(left + right, shares(byte, 200, 0).0);
        }
    }
}

#[test]
fn a_pan_of_0_is_all_left_128_is_half_and_255_leaves_a_256th_in_the_left() {
    let all_left = steady(&mix(&[(100, 255, 0)], 255));
    assert_eq!(all_left.1, 0);
    let centre = steady(&mix(&[(100, 255, 128)], 255));
    assert!(
        centre.0.abs_diff(centre.1) <= 1
            && 2 * i32::from(centre.0).abs() - i32::from(all_left.0) <= 2
    );
    let hard = steady(&mix(&[(100, 255, 255)], 255));
    assert!(hard.0 > 0 && i32::from(hard.0) * 255 <= i32::from(hard.1) + 255);
}

#[test]
fn voices_add_in_the_accumulators_and_the_master_volume_scales_the_sum() {
    let voices = [
        (50, 255, 0),
        (-20, 128, 255),
        (33, 90, 64),
        (-70, 255, 128),
        (12, 7, 200),
        (100, 255, 30),
    ];
    for count in 1..=6 {
        for volume in [255_u8, 128, 1, 0] {
            let s = mix(&voices[..count], volume);
            let (mut l, mut r) = (0, 0);
            for (byte, vol, pan) in &voices[..count] {
                let (a, b) = shares(*byte, *vol, *pan);
                l += a;
                r += b;
            }
            assert_eq!(
                steady(&s),
                (master(l, volume), master(r, volume)),
                "{count} voices, master {volume}"
            );
        }
    }
}

#[test]
fn a_loud_mix_is_limited_to_16_bits_and_never_wraps() {
    let loud = [(127, 255, 0); 6];
    assert_eq!(steady(&mix(&loud, 255)).0, 32767);
    let quiet = [(-128, 255, 0); 6];
    assert_eq!(steady(&mix(&quiet, 255)).0, -32768);
    // Two voices at full scale are over the range but not wrapped
    assert_eq!(steady(&mix(&loud[..2], 255)).0, 32767);
    // And just under the limit it is not touched
    let under = steady(&mix(&[(127, 255, 0), (-100, 255, 0)], 255)).0;
    assert_eq!(
        under,
        master(shares(127, 255, 0).0 + shares(-100, 255, 0).0, 255)
    );
}

#[test]
fn with_audio_en_clear_the_output_is_zero_while_the_voices_go_on_playing() {
    let mut s = mix(&[(100, 255, 0)], 255);
    assert_ne!(steady(&s).0, 0);
    s.reg_write(reg::CONFIG, 0);
    frames(&mut s, 8);
    assert_eq!(steady(&s), (0, 0));
    let position = s.snapshot(0).spa;
    frames(&mut s, 5);
    assert_ne!(s.snapshot(0).spa, position, "the voice is still running");
    s.reg_write(reg::CONFIG, 0x8000);
    frames(&mut s, 6);
    assert_ne!(steady(&s).0, 0, "and is heard again at once");
}

#[test]
fn a_voice_with_the_filter_or_modulation_bit_does_not_reach_the_dry_mix() {
    for bit in [reg::CONTROL_FILTER_EN, reg::CONTROL_MOD_MODE] {
        let mut s = model();
        put_instrument(&mut s, 0, Instrument::new(4).looping(0));
        put_pitch_table(&mut s, SPIT, UNITY);
        put_sample(&mut s, SAMPLE, &[100; 4]);
        s.reg_write(reg::ch(0, reg::CH_CONTROL), bit);
        s.reg_write(reg::ch(0, reg::CH_COMMAND), 0x8000);
        frames(&mut s, 12);
        assert_eq!(steady(&s), (0, 0), "control bit {bit:#06x}");
    }
}
