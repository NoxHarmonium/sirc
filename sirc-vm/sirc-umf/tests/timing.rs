//! Sample timing, the memory schedule, when a register write takes effect and the serial output,
//! against the Timing and Signal Timing chapters of the SIRCAS manual.

mod common;

use common::*;
use sirc_umf::core::{reg, CpuReq, Policy};
use sirc_umf::i2s::{deserialise, serialise, I2sFormat};
use sirc_umf::{Sircas, CLKI_HZ, CLKI_PER_FRAME, ENVELOPE_PERIOD, OUTPUT_RATE_HZ};

#[test]
fn the_clock_gives_336_cycles_to_a_sample_and_the_rates_the_manual_lists() {
    assert_eq!(CLKI_PER_FRAME, 336);
    assert_eq!(CLKI_HZ, 21_477_272.0 / 2.0);
    assert!((OUTPUT_RATE_HZ - 31_960.226).abs() < 0.001);
    assert!((CLKI_HZ / 336.0 - OUTPUT_RATE_HZ).abs() < 0.001);
    assert_eq!(ENVELOPE_PERIOD * CLKI_PER_FRAME, 21_504);
    // 499.4 envelope updates a second, 2.002 ms apart
    assert!((OUTPUT_RATE_HZ / f64::from(ENVELOPE_PERIOD) - 499.4).abs() < 0.05);
    // 42 sound-processor slots and 126 CPU slots in a sample period
    assert_eq!(sirc_umf::AUDIO_SLOTS_PER_FRAME, 42);
}

/// The clocks a CPU window access takes to be acknowledged, made in each cycle of the pattern.
#[test]
fn a_window_access_is_acknowledged_in_the_clocks_the_manual_tabulates_for_each_cycle_of_the_pattern(
) {
    let expected = [4_u64, 3, 2, 3, 2, 3, 2, 5];
    for base in [0_u64, 8 * 7, 336 * 3, 336 * 3 + 328] {
        for (phase, want) in expected.iter().enumerate() {
            let mut s = model();
            run_to(&mut s, base + 8 + phase as u64);
            assert_eq!(s.clk() % 8, phase as u64);
            let made = s.clk();
            assert!(s.cpu_request(CpuReq {
                write: false,
                word: 5,
                data: 0
            }));
            let mut taken = None;
            while taken.is_none() {
                s.clock();
                taken = s.cpu_take_result().map(|_| s.clk() - made);
            }
            assert_eq!(taken, Some(*want), "made in cycle {phase} at clock {made}");
        }
    }
}

#[test]
fn the_sound_processor_slot_is_never_given_to_the_cpu_and_the_cpu_ones_never_wait_for_a_voice() {
    // A busy chip: a voice playing, a sequence running, both effects. The window still answers in
    // the tabulated clocks.
    let expected = [4_u64, 3, 2, 3, 2, 3, 2, 5];
    let mut s = voice(&[40; 8], UNITY, |i| i.looping(0));
    // A sequence that plays a note every tick, so the sequencer reads are going on
    s.set_ram_word(0x2000, 0x0000);
    s.set_ram_word(0x2001, 0xA000 | (-2_i16 as u16 & 0x1FFF));
    s.reg_write(reg::ch(VOICE, reg::CH_CONTROL), reg::CONTROL_SEQ_EN);
    s.reg_write(reg::ch(VOICE, reg::CH_SEQ_PC), 0xA000);
    s.reg_write(reg::SEQ_PERIOD, 1);
    for e in 0..2 {
        s.reg_write(reg::sfx(e, reg::SFX_SAMPLE_LENGTH), 8);
        s.reg_write(reg::sfx(e, reg::SFX_STEP_HI), 1);
        s.reg_write(reg::sfx(e, reg::SFX_COMMAND), reg::SFX_PLAY);
    }
    run_to(&mut s, 5 * FRAME);
    let mut phases = std::collections::BTreeSet::new();
    let mut reads = 0;
    while s.clk() % 8 != 0 {
        s.clock();
    }
    for n in 0..(2 * FRAME) {
        phases.insert(s.clk() % 8);
        reads = s.stats.ctl_reads;
        let made = s.clk();
        assert!(s.cpu_request(CpuReq {
            write: false,
            word: (n % 100) as u16,
            data: 0
        }));
        let mut took = 0;
        while s.cpu_take_result().is_none() {
            s.clock();
            took += 1;
        }
        assert_eq!(took, expected[(made % 8) as usize], "at clock {made}");
        // The next request is made in the next cycle of the pattern, in turn
        while s.clk() % 8 != (n + 1) % 8 {
            s.clock();
        }
    }
    assert_eq!(
        phases.len(),
        8,
        "requests were made in every cycle of the pattern"
    );
    assert!(
        reads > 0 && s.stats.ctl_reads > 100,
        "the sequencer was reading"
    );
}

/// The index of the first captured sample that differs from a twin that did not get the write.
/// A write made in period `p` is used by the mix that follows it and is first in sample `p + 1`,
/// which the converter receives in the third period after the write's: the byte it scales was
/// read before the write, so a volume does not wait for the read stage that a note does.
fn first_difference(write: impl Fn(&mut Sircas), at: u64) -> usize {
    let make = || {
        let mut s = voice(&[100; 8], UNITY, |i| i.looping(0));
        note(&mut s, 0);
        s.reg_write(reg::ch(VOICE, reg::CH_VOLUME_PAN), 0xA000);
        s
    };
    let (mut a, mut b) = (make(), make());
    run_to(&mut a, at);
    run_to(&mut b, at);
    write(&mut a);
    run_to(&mut a, 20 * FRAME);
    run_to(&mut b, 20 * FRAME);
    a.captured
        .iter()
        .zip(&b.captured)
        .position(|(x, y)| x != y)
        .expect("the write is heard")
}

#[test]
fn a_write_of_a_volume_is_mixed_in_the_next_period_and_sent_the_one_after_whatever_the_clock() {
    let period = 8_u64;
    for offset in 0..FRAME {
        let at = period * FRAME + offset;
        let write = |s: &mut Sircas| s.reg_write(reg::ch(VOICE, reg::CH_VOLUME_PAN), 0x5000);
        assert_eq!(
            first_difference(write, at) as u64,
            period + 1,
            "voice volume written {offset} clocks into the period"
        );
    }
}

#[test]
fn a_write_of_the_master_volume_is_taken_by_the_next_period_whatever_the_clock() {
    let period = 8_u64;
    for offset in [0, 1, 7, 8, 100, 200, 327, 328, 329, 335] {
        let at = period * FRAME + offset;
        let master = |s: &mut Sircas| s.reg_write(reg::MASTER_VOL, 100);
        assert_eq!(
            first_difference(master, at) as u64,
            period + 1,
            "master volume at {offset}"
        );
    }
}

#[test]
fn audio_en_gates_the_output_only_from_the_next_period_and_the_computation_goes_on() {
    // Disabled at reset: digital zero, with a voice playing
    let mut s = voice(&[100; 8], UNITY, |i| i.looping(0));
    s.reg_write(reg::CONFIG, 0);
    note(&mut s, 0);
    frames(&mut s, 12);
    assert!(
        s.captured.iter().all(|f| *f == (0, 0)),
        "zero until enabled"
    );
    let spa = s.snapshot(VOICE);
    assert!(
        spa.playing && spa.env_level > 0,
        "the voice runs without the output"
    );

    // Enabling is heard from the third period after the write's, at any clock
    for offset in [0_u64, 5, 100, 335] {
        let mut s = voice(&[100; 8], UNITY, |i| i.looping(0));
        s.reg_write(reg::CONFIG, 0);
        note(&mut s, 0);
        run_to(&mut s, 10 * FRAME + offset);
        s.reg_write(reg::CONFIG, 0x8000);
        run_to(&mut s, 20 * FRAME);
        let first = s.captured.iter().position(|f| *f != (0, 0)).unwrap();
        // The sample sent at the start of the next period is the first the gate lets through
        assert_eq!(first as u64, 10, "enabled {offset} clocks into the period");
    }
    // And disabling: the output stops at the same point and the voice goes on
    let mut s = voice(&[100; 8], UNITY, |i| i.looping(0));
    note(&mut s, 0);
    run_to(&mut s, 10 * FRAME + 50);
    s.reg_write(reg::CONFIG, 0);
    run_to(&mut s, 20 * FRAME);
    let last = s.captured.iter().rposition(|f| *f != (0, 0)).unwrap();
    assert_eq!(last as u64, 9);
}

#[test]
fn the_output_is_zero_from_reset_until_the_program_sets_audio_en() {
    let mut s = Sircas::new(Policy {
        capture: true,
        ..Policy::default()
    });
    frames(&mut s, 5);
    assert_eq!(s.reg_read(reg::CONFIG), 0);
    assert!(s.captured.iter().all(|f| *f == (0, 0)));
    assert!(!s.irq3(), "reset raises no interrupt");
}

fn bits(word: i16) -> [bool; 16] {
    std::array::from_fn(|i| (word as u16 >> (15 - i)) & 1 == 1)
}

#[test]
fn the_serial_frame_has_32_bit_clocks_of_10_and_11_cycles_that_fill_the_period() {
    let f = I2sFormat::SIXTEEN;
    assert_eq!(f.bclks_per_frame(), 32);
    assert_eq!(f.period_cycles(0), 10, "the first of the frame is 10");
    assert_eq!(f.period_cycles(1), 11);
    assert_eq!((0..32).map(|b| f.period_cycles(b)).sum::<u32>(), 336);
    assert_eq!((0..16).map(|b| f.period_cycles(2 * b)).sum::<u32>(), 160);
    assert!(f.fills_frame());
    // BCLK is high for 5 cycles and low for the rest: 5 or 6
    let lows: Vec<u32> = (0..32).map(|b| f.period_cycles(b) - 5).collect();
    assert!(lows.iter().all(|l| *l == 5 || *l == 6));
    // Mean 1.023 MHz
    let mean = CLKI_HZ * 32.0 / 336.0;
    assert!((mean - 1_022_727.0).abs() < 1.0, "{mean}");
}

#[test]
fn the_serial_frame_carries_the_words_msb_first_with_ws_one_clock_ahead_as_the_manual_tabulates() {
    let frames_in = [
        (0x1234_i16, -0x2345),
        (-0x0F0F, 0x7001),
        (i16::MIN, i16::MAX),
    ];
    let out = serialise(I2sFormat::SIXTEEN, &frames_in);
    assert_eq!(out.len(), 32 * 3);
    for (n, (l, r)) in frames_in.iter().enumerate() {
        let prev_r = if n == 0 { 0 } else { frames_in[n - 1].1 };
        let frame = &out[32 * n..32 * n + 32];
        // Period 0: WS low, SD is bit 0 of the right word of the previous frame
        assert_eq!(
            frame[0],
            (false, prev_r as u16 & 1 == 1),
            "frame {n} period 0"
        );
        // 1 to 15: WS low, bits 15 to 1 of the left word
        for (k, bit) in bits(*l)[..15].iter().enumerate() {
            assert_eq!(frame[k + 1], (false, *bit), "frame {n} period {}", k + 1);
        }
        // 16: WS high, bit 0 of the left word
        assert_eq!(frame[16], (true, bits(*l)[15]), "frame {n} period 16");
        // 17 to 31: WS high, bits 15 to 1 of the right word
        for (k, bit) in bits(*r)[..15].iter().enumerate() {
            assert_eq!(frame[k + 17], (true, *bit), "frame {n} period {}", k + 17);
        }
    }
}

#[test]
fn the_serial_frames_read_back_as_the_samples_sent_including_the_last_bit_of_each_word() {
    let mut frames_in = vec![(1_i16, -1), (0x5555, -0x5556), (i16::MIN, i16::MAX), (3, 4)];
    // The last bit of the final right word falls in the next frame, so one more is sent
    frames_in.push((0, 0));
    let out = serialise(I2sFormat::SIXTEEN, &frames_in);
    assert_eq!(deserialise(I2sFormat::SIXTEEN, &out)[..4], frames_in[..4]);
}

#[test]
fn the_samples_the_model_sends_serialise_to_the_words_the_converter_receives() {
    let mut s = voice(&[100, -50, 25, -125, 7, 0, 60, -60], UNITY, |i| {
        i.looping(0)
    });
    note(&mut s, 0);
    frames(&mut s, 30);
    let mut sent = s.captured.clone();
    sent.push((0, 0));
    let back = deserialise(I2sFormat::SIXTEEN, &serialise(I2sFormat::SIXTEEN, &sent));
    assert_eq!(back[..s.captured.len()], s.captured[..]);
    assert!(
        s.captured.iter().any(|f| f.0 != 0),
        "the stream is not empty"
    );
}

#[test]
fn a_mute_and_a_change_of_the_filter_bit_are_taken_by_the_next_period_whatever_the_clock() {
    for (name, write) in [
        (
            "mute",
            Box::new(|s: &mut Sircas| s.reg_write(reg::VOICE_MUTE, 1)) as Box<dyn Fn(&mut Sircas)>,
        ),
        (
            "FLT bit",
            Box::new(|s: &mut Sircas| {
                s.reg_write(reg::ch(VOICE, reg::CH_CONTROL), reg::CONTROL_FILTER_EN);
            }),
        ),
    ] {
        let period = 8_u64;
        let results: Vec<usize> = [0, 1, 2, 167, 335]
            .iter()
            .map(|offset| first_difference(&write, period * FRAME + offset))
            .collect();
        assert!(
            results.iter().all(|r| *r as u64 == period + 1),
            "{name}: {results:?}"
        );
    }
}

#[test]
fn an_effects_volume_is_taken_by_the_next_period_whatever_the_clock() {
    let make = || {
        let mut s = quiet(&[100; 400]);
        s.reg_write(reg::sfx(0, reg::SFX_SAMPLE_START), SAMPLE_AT);
        s.reg_write(reg::sfx(0, reg::SFX_SAMPLE_LENGTH), 400);
        s.reg_write(reg::sfx(0, reg::SFX_STEP_HI), 1);
        s.reg_write(reg::sfx(0, reg::SFX_VOLUME_PAN), 0xA000);
        s.reg_write(reg::sfx(0, reg::SFX_COMMAND), reg::SFX_PLAY);
        s
    };
    let period = 20_u64;
    for offset in [0_u64, 1, 168, 335] {
        let (mut a, mut b) = (make(), make());
        run_to(&mut a, period * FRAME + offset);
        run_to(&mut b, period * FRAME + offset);
        a.reg_write(reg::sfx(0, reg::SFX_VOLUME_PAN), 0x5000);
        run_to(&mut a, 40 * FRAME);
        run_to(&mut b, 40 * FRAME);
        let first = a.captured.iter().zip(&b.captured).position(|(x, y)| x != y);
        // Used by the mix that follows the write and heard in the second period after it, as a
        // voice's volume is (sirc-manuals#34)
        assert_eq!(first, Some(period as usize + 1), "written at {offset}");
    }
}

const SAMPLE_AT: u16 = 0x0600;

fn quiet(bytes: &[i8]) -> Sircas {
    let mut s = model();
    put_sample(&mut s, SAMPLE_AT, bytes);
    s
}

/// A sequencer whose first tick is at clock `at` (a boundary), started by a write of `CONTROL` at
/// that clock, with the filter bit written in the same cycle.
fn tick_with_control(at: u64, before: u16, write: u16) -> bool {
    let mut s = voice(&[40; 8], UNITY, |i| i.looping(0));
    s.set_ram_word(0x2000, 0xC000); // END 0
    s.reg_write(reg::ch(VOICE, reg::CH_SEQ_PC), 0xA000);
    s.reg_write(reg::ch(VOICE, reg::CH_CONTROL), before);
    s.reg_write(reg::SEQ_PERIOD, 4);
    run_to(&mut s, at);
    s.reg_write(reg::ch(VOICE, reg::CH_CONTROL), write);
    run_to(&mut s, at + 3);
    s.reg_read(reg::SEQ_DONE) & 1 != 0
}

#[test]
fn changing_the_filter_bit_in_the_write_that_sets_or_clears_seq_en_does_not_move_the_tick() {
    // The tick is 4 periods after the SEQ_PERIOD write, at the boundary the write is made in
    let at = 4 * FRAME;
    for filter in [0, reg::CONTROL_FILTER_EN] {
        let before = if filter == 0 {
            reg::CONTROL_FILTER_EN
        } else {
            0
        };
        // Enabling in that write: the tick finds it enabled and runs
        assert!(
            tick_with_control(at, before, reg::CONTROL_SEQ_EN | filter),
            "enabled with the filter bit {filter:#x}"
        );
        // Disabling in that write: the tick finds it disabled and does not run
        assert!(
            !tick_with_control(at, before | reg::CONTROL_SEQ_EN, filter),
            "disabled with the filter bit {filter:#x}"
        );
    }
}
