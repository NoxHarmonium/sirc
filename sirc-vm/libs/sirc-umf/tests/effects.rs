//! The effect channels and the voice mute against the SIRCAS manual's Effect Channels and
//! Mixer chapters.

mod common;

use common::*;
use sirc_umf::core::reg;
use sirc_umf::Sircas;

const SAMPLE_AT: u16 = 0x0600;

fn sfx(channel: usize, offset: u16) -> u16 {
    reg::sfx(channel, offset)
}

/// An idle model with sample bytes at `SAMPLE_AT` and the output on.
fn quiet(bytes: &[i8]) -> Sircas {
    let mut s = model();
    put_sample(&mut s, SAMPLE_AT, bytes);
    s
}

/// Set up an effect channel and write `PLAY` at clock `at`.
fn play(s: &mut Sircas, channel: usize, len: usize, step: u32, volume: u8, pan: u8) {
    s.reg_write(sfx(channel, reg::SFX_SAMPLE_START), SAMPLE_AT);
    s.reg_write(sfx(channel, reg::SFX_SAMPLE_LENGTH), len as u16);
    s.reg_write(sfx(channel, reg::SFX_STEP_HI), (step >> 16) as u16);
    s.reg_write(sfx(channel, reg::SFX_STEP_LO), step as u16);
    s.reg_write(
        sfx(channel, reg::SFX_VOLUME_PAN),
        u16::from(volume) << 8 | u16::from(pan),
    );
    s.reg_write(sfx(channel, reg::SFX_COMMAND), reg::SFX_PLAY);
}

/// What an effect byte adds to the two accumulators: the byte times the volume, split by the pan.
fn share(byte: i8, volume: u8, pan: u8) -> (i64, i64) {
    let scaled = i64::from(byte) * i64::from(volume);
    let right = (scaled * i64::from(pan)) >> 8;
    (scaled - right, right)
}

fn out(acc: (i64, i64)) -> (i16, i16) {
    let m = |a: i64| ((a.clamp(-(1 << 19), (1 << 19) - 1) * 255) >> 8).clamp(-32768, 32767) as i16;
    (m(acc.0), m(acc.1))
}

fn heard(s: &Sircas) -> Vec<(i16, i16)> {
    s.captured.clone()
}

#[test]
fn an_effect_registers_reset_to_0_read_back_and_the_reserved_ones_read_0() {
    let mut s = Sircas::new(Default::default());
    for e in 0..2 {
        for off in 0..16 {
            assert_eq!(s.reg_read(sfx(e, off)), 0, "channel {e} offset {off}");
        }
    }
    s.reg_write(sfx(1, reg::SFX_SAMPLE_START), 0x1234);
    s.reg_write(sfx(1, reg::SFX_SAMPLE_LENGTH), 0x0056);
    s.reg_write(sfx(1, reg::SFX_STEP_HI), 2);
    s.reg_write(sfx(1, reg::SFX_STEP_LO), 0x8000);
    s.reg_write(sfx(1, reg::SFX_VOLUME_PAN), 0xAB12);
    for off in 7..16 {
        s.reg_write(sfx(1, off), 0xFFFF);
    }
    s.reg_write(sfx(1, reg::SFX_STATUS), 0xFFFF);
    assert_eq!(s.reg_read(sfx(1, reg::SFX_SAMPLE_START)), 0x1234);
    assert_eq!(s.reg_read(sfx(1, reg::SFX_SAMPLE_LENGTH)), 0x0056);
    assert_eq!(s.reg_read(sfx(1, reg::SFX_STEP_HI)), 2);
    assert_eq!(s.reg_read(sfx(1, reg::SFX_STEP_LO)), 0x8000);
    assert_eq!(s.reg_read(sfx(1, reg::SFX_VOLUME_PAN)), 0xAB12);
    assert_eq!(s.reg_read(sfx(1, reg::SFX_COMMAND)), 0, "write only");
    assert_eq!(s.reg_read(sfx(1, reg::SFX_STATUS)), 0);
    for off in 7..16 {
        assert_eq!(s.reg_read(sfx(1, off)), 0);
    }
    // The other channel is untouched
    assert_eq!(s.reg_read(sfx(0, reg::SFX_SAMPLE_START)), 0);
}

#[test]
fn the_first_byte_is_sent_in_the_third_period_after_the_write_whatever_the_clock() {
    // Offset 0 is the cycle that starts a period, which the write belongs to
    for offset in 0..FRAME {
        let mut s = quiet(&[100, 90, 80, 70]);
        let at = 5 * FRAME + offset;
        run_to(&mut s, at);
        play(&mut s, 0, 4, UNITY, 255, 0);
        frames(&mut s, 12);
        let first = heard(&s).iter().position(|f| *f != (0, 0)).unwrap();
        assert_eq!(
            first as u64,
            at / FRAME + 2,
            "written {offset} clocks into the period"
        );
    }
}

#[test]
fn an_effect_plays_the_bytes_at_the_integer_position_scaled_by_the_volume_and_panned() {
    let bytes = [127_i8, -128, 5, -5, 60, -60, 1, 0];
    for (volume, pan) in [(255_u8, 0_u8), (255, 255), (100, 128), (1, 77), (0, 0)] {
        let mut s = quiet(&bytes);
        run_to(&mut s, 3 * FRAME + 5);
        play(&mut s, 0, bytes.len(), UNITY, volume, pan);
        frames(&mut s, 14);
        let start = 3 + 2;
        for (n, b) in bytes.iter().enumerate() {
            assert_eq!(
                heard(&s)[start + n],
                out(share(*b, volume, pan)),
                "byte {n} volume {volume} pan {pan}"
            );
        }
        assert_eq!(
            heard(&s)[start + bytes.len()],
            (0, 0),
            "silent after the last byte"
        );
    }
    // The manual's own figures at volume 255
    assert_eq!(share(127, 255, 0).0, 32385);
    assert_eq!(share(-128, 255, 0).0, -32640);
}

#[test]
fn a_step_of_2_skips_bytes_a_step_of_a_half_repeats_them_and_a_step_past_the_end_plays_the_first_byte(
) {
    let bytes: Vec<i8> = (1..=8).map(|n| n * 10).collect();
    let run = |len: usize, step: u32| {
        let mut s = quiet(&bytes);
        run_to(&mut s, 3 * FRAME + 5);
        play(&mut s, 0, len, step, 255, 0);
        frames(&mut s, 20);
        heard(&s)[5..5 + 12].iter().map(|f| f.0).collect::<Vec<_>>()
    };
    let at = |b: i8| out(share(b, 255, 0)).0;
    let up = run(8, 2 * UNITY);
    assert_eq!(&up[..4], [at(10), at(30), at(50), at(70)]);
    assert_eq!(up[4], 0);
    let down = run(3, UNITY / 2);
    assert_eq!(&down[..6], [at(10), at(10), at(20), at(20), at(30), at(30)]);
    assert_eq!(down[6], 0);
    // A step that carries past the length at the first addition plays the first byte only
    let big = run(5, 0x0010_0000);
    assert_eq!(&big[..2], [at(10), 0]);
}

#[test]
fn a_sample_runs_on_past_0xffff_from_0_and_never_loops() {
    let mut s = model();
    for (n, b) in [11_i8, 22, 33, 44].iter().enumerate() {
        s.set_ram_byte((0xFFFE + n) & 0xFFFF, *b as u8);
    }
    run_to(&mut s, 3 * FRAME + 5);
    s.reg_write(sfx(0, reg::SFX_SAMPLE_START), 0xFFFE);
    s.reg_write(sfx(0, reg::SFX_SAMPLE_LENGTH), 4);
    s.reg_write(sfx(0, reg::SFX_STEP_HI), 1);
    s.reg_write(sfx(0, reg::SFX_VOLUME_PAN), 0xFF00);
    s.reg_write(sfx(0, reg::SFX_COMMAND), reg::SFX_PLAY);
    frames(&mut s, 30);
    let got: Vec<i16> = heard(&s)[5..9].iter().map(|f| f.0).collect();
    assert_eq!(got, [11, 22, 33, 44].map(|b: i8| out(share(b, 255, 0)).0));
    assert!(heard(&s)[9..].iter().all(|f| *f == (0, 0)), "it plays once");
}

#[test]
fn active_reads_1_from_the_play_until_the_period_in_which_the_last_sample_is_sent() {
    let mut s = quiet(&[10; 5]);
    run_to(&mut s, 4 * FRAME + 100);
    assert_eq!(s.reg_read(sfx(0, reg::SFX_STATUS)), 0);
    play(&mut s, 0, 5, UNITY, 255, 0);
    assert_eq!(
        s.reg_read(sfx(0, reg::SFX_STATUS)),
        reg::SFX_ACTIVE,
        "from the write"
    );
    // The five samples are sent in the periods 4 + 3 to 4 + 7; ACTIVE reads 0 from the start of
    // the last, as a read in the very first cycle of it sees too
    let last_period = 4 + 3 + 4;
    let mut reads = Vec::new();
    while s.clk() < 20 * FRAME {
        reads.push((s.clk(), s.reg_read_now(sfx(0, reg::SFX_STATUS))));
        s.clock();
    }
    let zero_from = reads.iter().find(|r| r.1 == 0).map(|r| r.0);
    assert_eq!(zero_from, Some(last_period * FRAME));
    let around: Vec<u16> = reads
        .iter()
        .filter(|r| (last_period * FRAME - 1..=last_period * FRAME + 1).contains(&r.0))
        .map(|r| r.1)
        .collect();
    assert_eq!(around, [reg::SFX_ACTIVE, 0, 0]);
    // No interrupt for the end of an effect
    assert!(!s.irq3());
}

#[test]
fn a_play_with_no_length_or_no_step_is_ignored_and_the_channel_stays_idle() {
    for (len, step) in [(0_u16, UNITY), (4, 0)] {
        let mut s = quiet(&[10; 4]);
        s.reg_write(sfx(0, reg::SFX_SAMPLE_START), SAMPLE_AT);
        s.reg_write(sfx(0, reg::SFX_SAMPLE_LENGTH), len);
        s.reg_write(sfx(0, reg::SFX_STEP_HI), (step >> 16) as u16);
        s.reg_write(sfx(0, reg::SFX_VOLUME_PAN), 0xFF00);
        s.reg_write(sfx(0, reg::SFX_COMMAND), reg::SFX_PLAY);
        assert_eq!(s.reg_read(sfx(0, reg::SFX_STATUS)), 0);
        frames(&mut s, 10);
        assert!(heard(&s).iter().all(|f| *f == (0, 0)));
    }
}

#[test]
fn sample_and_step_writes_are_ignored_while_active_and_the_volume_and_pan_are_not() {
    let mut s = quiet(&[100; 40]);
    run_to(&mut s, 3 * FRAME + 5);
    play(&mut s, 0, 40, UNITY, 255, 0);
    frames(&mut s, 4);
    s.reg_write(sfx(0, reg::SFX_SAMPLE_START), 0x0900);
    s.reg_write(sfx(0, reg::SFX_SAMPLE_LENGTH), 3);
    s.reg_write(sfx(0, reg::SFX_STEP_HI), 5);
    s.reg_write(sfx(0, reg::SFX_STEP_LO), 5);
    assert_eq!(
        s.reg_read(sfx(0, reg::SFX_SAMPLE_START)),
        SAMPLE_AT,
        "a read gives the value in use"
    );
    assert_eq!(s.reg_read(sfx(0, reg::SFX_SAMPLE_LENGTH)), 40);
    assert_eq!(s.reg_read(sfx(0, reg::SFX_STEP_HI)), 1);
    assert_eq!(s.reg_read(sfx(0, reg::SFX_STEP_LO)), 0);
    // The volume is heard from the next period
    s.reg_write(sfx(0, reg::SFX_VOLUME_PAN), 0x4000);
    frames(&mut s, 5);
    let tail: Vec<i16> = heard(&s).iter().rev().take(3).map(|f| f.0).collect();
    assert!(
        tail.iter().all(|v| *v == out(share(100, 0x40, 0)).0),
        "{tail:?}"
    );
}

#[test]
fn a_play_to_a_channel_that_is_playing_starts_the_effect_again_from_its_beginning() {
    let bytes = [10_i8, 20, 30, 40, 50, 60];
    let mut s = quiet(&bytes);
    run_to(&mut s, 3 * FRAME + 5);
    play(&mut s, 0, 6, UNITY, 255, 0);
    frames(&mut s, 5);
    s.reg_write(sfx(0, reg::SFX_COMMAND), reg::SFX_PLAY);
    frames(&mut s, 12);
    let at = |b: i8| out(share(b, 255, 0)).0;
    let got: Vec<i16> = heard(&s).iter().map(|f| f.0).collect();
    // The second play begins again at byte 0 and plays all of it
    let tail = &got[got.len() - 12..];
    assert!(tail.windows(6).any(|w| w == bytes.map(at)), "{got:?}");
}

#[test]
fn a_stop_ends_the_effect_at_once_play_with_stop_does_not_start_it_and_a_stop_to_an_idle_channel_does_nothing(
) {
    let mut s = quiet(&[100; 40]);
    run_to(&mut s, 3 * FRAME + 5);
    play(&mut s, 0, 40, UNITY, 255, 0);
    frames(&mut s, 8);
    s.reg_write(sfx(0, reg::SFX_COMMAND), reg::SFX_STOP);
    assert_eq!(
        s.reg_read(sfx(0, reg::SFX_STATUS)),
        0,
        "ACTIVE reads 0 from the write"
    );
    frames(&mut s, 6);
    assert!(heard(&s).iter().rev().take(4).all(|f| *f == (0, 0)));

    let mut s = quiet(&[100; 8]);
    s.reg_write(sfx(0, reg::SFX_SAMPLE_LENGTH), 8);
    s.reg_write(sfx(0, reg::SFX_STEP_HI), 1);
    s.reg_write(sfx(0, reg::SFX_SAMPLE_START), SAMPLE_AT);
    s.reg_write(sfx(0, reg::SFX_VOLUME_PAN), 0xFF00);
    s.reg_write(sfx(0, reg::SFX_COMMAND), reg::SFX_PLAY | reg::SFX_STOP);
    assert_eq!(s.reg_read(sfx(0, reg::SFX_STATUS)), 0);
    s.reg_write(sfx(1, reg::SFX_COMMAND), reg::SFX_STOP);
    frames(&mut s, 10);
    assert!(heard(&s).iter().all(|f| *f == (0, 0)));
}

#[test]
fn two_effects_add_with_each_its_own_volume_and_pan_and_with_the_voices_and_clip_together() {
    let mut s = quiet(&[100; 8]);
    put_sample(&mut s, SAMPLE_AT + 0x20, &[-30; 8]);
    run_to(&mut s, 3 * FRAME + 5);
    play(&mut s, 0, 8, UNITY, 200, 40);
    s.reg_write(sfx(1, reg::SFX_SAMPLE_START), SAMPLE_AT + 0x20);
    s.reg_write(sfx(1, reg::SFX_SAMPLE_LENGTH), 8);
    s.reg_write(sfx(1, reg::SFX_STEP_HI), 1);
    s.reg_write(sfx(1, reg::SFX_VOLUME_PAN), 0x9000 | 200);
    s.reg_write(sfx(1, reg::SFX_COMMAND), reg::SFX_PLAY);
    frames(&mut s, 14);
    let (a, b) = (share(100, 200, 40), share(-30, 0x90, 200));
    assert_eq!(heard(&s)[5 + 3], out((a.0 + b.0, a.1 + b.1)));

    // Full scale in both channels of the mix clips and does not wrap
    let mut s = quiet(&[127; 8]);
    put_sample(&mut s, SAMPLE_AT + 0x20, &[127; 8]);
    run_to(&mut s, 3 * FRAME + 5);
    play(&mut s, 0, 8, UNITY, 255, 0);
    s.reg_write(sfx(1, reg::SFX_SAMPLE_START), SAMPLE_AT + 0x20);
    s.reg_write(sfx(1, reg::SFX_SAMPLE_LENGTH), 8);
    s.reg_write(sfx(1, reg::SFX_STEP_HI), 1);
    s.reg_write(sfx(1, reg::SFX_VOLUME_PAN), 0xFF00);
    s.reg_write(sfx(1, reg::SFX_COMMAND), reg::SFX_PLAY);
    frames(&mut s, 14);
    assert_eq!(heard(&s)[5 + 3].0, 32767);
}

/// A voice playing `byte` forever at full volume, pan 0, optionally filtered.
fn with_voice(byte: i8, filtered: bool) -> Sircas {
    let mut s = voice(&[byte; 8], UNITY, |i| i.looping(0));
    put_sample(&mut s, SAMPLE_AT, &[50; 16]);
    if filtered {
        s.reg_write(reg::ch(VOICE, reg::CH_CONTROL), reg::CONTROL_FILTER_EN);
        s.reg_write(reg::FILTER_CUTOFF, 100);
        s.reg_write(reg::FILTER_RESONANCE, 200);
        s.reg_write(reg::FILTER_VOL_PAN, 0xFF00);
    }
    note(&mut s, 0);
    frames(&mut s, 20);
    s
}

#[test]
fn an_effect_changes_no_voice_and_never_enters_the_filter() {
    for filtered in [false, true] {
        let mut alone = with_voice(80, filtered);
        let mut both = with_voice(80, filtered);
        play(&mut both, 0, 16, UNITY, 64, 0);
        frames(&mut alone, 30);
        frames(&mut both, 30);
        let (a, b) = (alone.snapshot(VOICE), both.snapshot(VOICE));
        assert_eq!(a, b, "the voice runs as it would without the effect");
        // The play was written at the clock the model had reached, so find its first sample
        let n = alone.captured.len();
        let first = both
            .captured
            .iter()
            .zip(&alone.captured)
            .position(|(x, y)| x != y);
        let first = first.expect("the effect is heard");
        let share = out(share(50, 64, 0)).0;
        for k in 0..16 {
            let (x, y) = (alone.captured[first + k], both.captured[first + k]);
            let added = i32::from(y.0) - i32::from(x.0);
            assert!(
                (added - i32::from(share)).abs() <= 2 && y.1 == x.1,
                "filtered {filtered}, effect sample {k}: {x:?} then {y:?}, expected {share} added"
            );
        }
        assert_eq!(
            alone.captured[n - 3..],
            both.captured[n - 3..],
            "after the effect"
        );
    }
}

#[test]
fn a_muted_voice_adds_nothing_keeps_running_and_is_heard_again_where_it_has_got_to() {
    let mut s = with_voice(80, false);
    assert_eq!(s.reg_read(reg::VOICE_MUTE), 0, "no voice is muted at reset");
    s.reg_write(reg::VOICE_MUTE, 0xFFFF);
    assert_eq!(s.reg_read(reg::VOICE_MUTE), 0x3F, "bits 15 to 6 read 0");
    s.reg_write(reg::VOICE_MUTE, 1);
    let before = s.snapshot(VOICE).spa;
    frames(&mut s, 10);
    assert!(
        s.captured.iter().rev().take(6).all(|f| *f == (0, 0)),
        "silent"
    );
    assert_ne!(s.snapshot(VOICE).spa, before, "its position moves");

    // Unmuting is not a restart: the same as a twin that was never muted
    let mut twin = with_voice(80, false);
    frames(&mut twin, 10);
    s.reg_write(reg::VOICE_MUTE, 0);
    twin.reg_write(reg::VOICE_MUTE, 0);
    frames(&mut s, 6);
    frames(&mut twin, 6);
    assert_eq!(s.snapshot(VOICE), twin.snapshot(VOICE));
    assert_eq!(
        s.captured[s.captured.len() - 4..],
        twin.captured[twin.captured.len() - 4..]
    );
}

#[test]
fn a_mute_is_heard_from_the_next_period_as_a_write_of_the_volume_is() {
    let mut muted = with_voice(80, false);
    let mut turned_down = with_voice(80, false);
    run_for(&mut muted, 100);
    run_for(&mut turned_down, 100);
    muted.reg_write(reg::VOICE_MUTE, 1);
    turned_down.reg_write(reg::ch(VOICE, reg::CH_VOLUME_PAN), 0);
    frames(&mut muted, 8);
    frames(&mut turned_down, 8);
    assert_eq!(muted.captured, turned_down.captured);
}

#[test]
fn a_muted_filtered_voice_stops_feeding_the_filter_and_a_muted_source_still_steers() {
    // The filter's input falls to zero and its output dies away, and not at once
    let mut s = with_voice(100, true);
    s.reg_write(reg::VOICE_MUTE, 1);
    frames(&mut s, 3);
    assert_ne!(
        s.captured.last().unwrap().0,
        0,
        "the filter output is still there"
    );
    frames(&mut s, 2000);
    assert!(
        s.captured.iter().rev().take(50).all(|f| f.0.abs() <= 6),
        "it died away"
    );

    // A modulation source that is muted goes on steering its destination
    let rig = |mute: bool| {
        let mut s = model();
        put_pitch_table(&mut s, SPIT, UNITY);
        for (v, byte) in [(0_usize, 100_i8), (1, 90)] {
            put_instrument(
                &mut s,
                v as u16,
                Instrument {
                    start: SAMPLE + 0x40 * v as u16,
                    ..Instrument::new(8).looping(0)
                },
            );
            put_sample(&mut s, SAMPLE + 0x40 * v as u16, &[byte; 8]);
            s.reg_write(reg::ch(v, reg::CH_INSTR), v as u16);
        }
        s.reg_write(reg::ch(0, reg::CH_VOLUME_PAN), 0xFF00);
        s.reg_write(
            reg::ch(0, reg::CH_MOD_ROUTE),
            sirc_umf::core::mod_route(2, 1, 0, false),
        );
        s.reg_write(reg::ch(0, reg::CH_CONTROL), reg::CONTROL_MOD_MODE);
        s.reg_write(reg::ch(1, reg::CH_VOLUME_PAN), 0x3000);
        if mute {
            s.reg_write(reg::VOICE_MUTE, 1);
        }
        s.reg_write(reg::ch(0, reg::CH_COMMAND), 0x8000);
        s.reg_write(reg::ch(1, reg::CH_COMMAND), 0x8000);
        frames(&mut s, 20);
        s.captured
    };
    assert_eq!(rig(true), rig(false));
}

#[test]
fn a_write_to_the_step_in_the_first_cycle_of_the_last_sample_period_is_taken() {
    // The channel is idle from the start of the period in which its last sample is sent, so a
    // write in that very cycle changes the register, and one a cycle earlier is held
    for (delta, taken) in [(-1_i64, false), (0, true), (1, true)] {
        let mut s = quiet(&[10; 5]);
        run_to(&mut s, 4 * FRAME + 100);
        play(&mut s, 0, 5, UNITY, 255, 0);
        let last_period = 4 + 3 + 4;
        run_to(&mut s, (last_period * FRAME).wrapping_add_signed(delta));
        s.reg_write(sfx(0, reg::SFX_STEP_HI), 2);
        let held = s.reg_read_now(sfx(0, reg::SFX_STEP_HI));
        assert_eq!(
            held,
            if taken { 2 } else { 1 },
            "write at boundary {delta:+}"
        );
    }
}
