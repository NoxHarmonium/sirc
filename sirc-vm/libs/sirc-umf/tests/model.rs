//! Behaviour of the model that a bus device depends on, checked against the SIRCAS manual's table
//! "When a Register Write Takes Effect" and the chapters it points to.

use sirc_umf::core::{reg, Policy};
use sirc_umf::{Sircas, CLKI_PER_FRAME};

/// `END 0`: a sequence that ends at once.
const END_0: u16 = 6 << 13;
const FRAME: u64 = CLKI_PER_FRAME as u64;

fn new() -> Sircas {
    Sircas::new(Policy {
        capture: true,
        ..Policy::default()
    })
}

fn run_to(s: &mut Sircas, clk: u64) {
    while s.clk() < clk {
        s.clock();
    }
}

/// Runs to the start of the next sample period, without yet running its first cycle.
fn run_to_boundary(s: &mut Sircas) {
    let next = (s.clk() / FRAME + 1) * FRAME;
    run_to(s, next);
}

/// Runs through the next sample period boundary, so that what it sends is in `last_out`.
fn run_past_boundary(s: &mut Sircas) {
    run_to_boundary(s);
    s.clock();
}

#[test]
fn the_first_tick_is_a_full_period_after_the_write_to_seq_period_even_on_a_sample_boundary() {
    let mut s = new();
    s.set_ram_word(0x100, END_0);
    s.reg_write(reg::ch(0, reg::CH_SEQ_PC), 0x8100);
    s.reg_write(reg::ch(0, reg::CH_CONTROL), reg::CONTROL_SEQ_EN);
    s.reg_write(reg::SEQ_INT_EN, 1);
    run_to_boundary(&mut s);
    assert_eq!(s.clk() % FRAME, 0);

    // Written in the cycle that starts a sample period: that boundary is where the count starts
    let written = s.clk();
    s.reg_write(reg::SEQ_PERIOD, 1);
    run_to(&mut s, written + FRAME);
    assert_eq!(
        s.reg_read(reg::SEQ_DONE),
        0,
        "no tick before a whole period has passed"
    );
    assert!(!s.irq3());

    run_to(&mut s, written + FRAME + 200);
    assert_eq!(
        s.reg_read(reg::SEQ_DONE),
        1,
        "the tick at the end of the period runs the sequence"
    );
    assert!(s.irq3());
}

/// An instrument table with one instrument at window address `base`: a looping two-byte sample.
fn instrument_table(s: &mut Sircas, base: u16) {
    let at = usize::from(base - 0x8000);
    s.set_ram_word(at, 0x0600); // sample start, in bytes
    s.set_ram_word(at + 1, 2); // length
    s.set_ram_word(at + 2, 0); // loop start
    s.set_ram_word(at + 3, 0x0400); // pitch table, in bytes
    s.set_ram_word(at + 4, 0x0000); // attack, decay
    s.set_ram_word(at + 5, 0xFF0A); // sustain, release
    s.set_ram_word(at + 6, 0x8000); // loop enabled
}

#[test]
fn a_write_to_instr_base_is_not_seen_by_an_instrument_load_already_under_way() {
    let mut s = new();
    instrument_table(&mut s, 0x8000);
    // The pitch table: unity for every note
    for note in 0..12 {
        s.set_ram_word(0x200 + note * 2, 0x0001);
        s.set_ram_word(0x200 + note * 2 + 1, 0x0000);
    }
    s.set_ram_byte(0x600, 40);
    s.set_ram_byte(0x601, 40);
    // A second table, at 0x8100, that holds nothing: an instrument of no length does not play
    s.reg_write(reg::INSTR_BASE, 0x8000);
    s.reg_write(reg::ch(0, reg::CH_INSTR), 0);
    s.reg_write(reg::ch(0, reg::CH_COMMAND), 0x8000 | 48);

    // Let the load read its first word, then point the base somewhere else
    while s.stats.ctl_reads < 1 {
        s.clock();
    }
    s.reg_write(reg::INSTR_BASE, 0x8100);
    for _ in 0..4 * FRAME {
        s.clock();
    }
    // Unity in the pitch table of the first table, four octaves up. Fields from the empty second
    // table would give an instrument with no attack time and no sample, and a different pitch.
    let note = s.snapshot(0);
    assert!(note.playing);
    assert_eq!(
        note.spi,
        1 << 20,
        "the note was loaded whole from the table it began with"
    );

    // The next load does use the new base
    s.reg_write(reg::ch(0, reg::CH_INSTR), 1);
    s.reg_write(reg::ch(0, reg::CH_COMMAND), 0x8000 | 48);
    for _ in 0..4 * FRAME {
        s.clock();
    }
    assert_eq!(s.reg_read(reg::INSTR_BASE), 0x8100);
}

#[test]
fn a_stop_takes_the_effect_out_of_the_sample_already_mixed() {
    let mut s = new();
    s.reg_write(reg::CONFIG, 0x8000);
    for byte in 0..64 {
        s.set_ram_byte(0x800 + byte, 100);
    }
    s.reg_write(reg::sfx(0, reg::SFX_SAMPLE_START), 0x800);
    s.reg_write(reg::sfx(0, reg::SFX_SAMPLE_LENGTH), 64);
    s.reg_write(reg::sfx(0, reg::SFX_STEP_HI), 1);
    s.reg_write(reg::sfx(0, reg::SFX_STEP_LO), 0);
    s.reg_write(reg::sfx(0, reg::SFX_VOLUME_PAN), 0xFF80);
    s.reg_write(reg::sfx(0, reg::SFX_COMMAND), reg::SFX_PLAY);
    for _ in 0..8 * FRAME {
        s.clock();
    }
    assert_ne!(s.last_out, (0, 0), "the effect is heard");

    // Stop it part way through a sample period. The sample mixed at the start of that period would
    // have been sent in the next one, but the effect is heard from that period on no longer.
    run_to_boundary(&mut s);
    let part_way = s.clk() + 100;
    run_to(&mut s, part_way);
    s.reg_write(reg::sfx(0, reg::SFX_COMMAND), reg::SFX_STOP);
    assert!(!s.sfx_active(0), "ACTIVE reads 0 from the write");
    run_past_boundary(&mut s);
    assert_eq!(s.last_out, (0, 0), "the period after the write's is silent");
    run_past_boundary(&mut s);
    assert_eq!(s.last_out, (0, 0), "and so are the ones after it");
}

#[test]
fn a_stop_leaves_the_rest_of_the_mix_in_the_sample_it_edits() {
    // Two effects play; stopping one leaves the other, at the level it was mixed at
    let play = |s: &mut Sircas, e: usize, value: u8| {
        for byte in 0..64 {
            s.set_ram_byte(0x800 + 0x100 * e + byte, value);
        }
        s.reg_write(reg::sfx(e, reg::SFX_SAMPLE_START), 0x800 + 0x100 * e as u16);
        s.reg_write(reg::sfx(e, reg::SFX_SAMPLE_LENGTH), 64);
        s.reg_write(reg::sfx(e, reg::SFX_STEP_HI), 1);
        s.reg_write(reg::sfx(e, reg::SFX_STEP_LO), 0);
        s.reg_write(reg::sfx(e, reg::SFX_VOLUME_PAN), 0xFF80);
        s.reg_write(reg::sfx(e, reg::SFX_COMMAND), reg::SFX_PLAY);
    };
    let level_with = |stop: Option<usize>| {
        let mut s = new();
        s.reg_write(reg::CONFIG, 0x8000);
        play(&mut s, 0, 100);
        play(&mut s, 1, 20);
        for _ in 0..8 * FRAME {
            s.clock();
        }
        run_to_boundary(&mut s);
        let part_way = s.clk() + 100;
        run_to(&mut s, part_way);
        if let Some(e) = stop {
            s.reg_write(reg::sfx(e, reg::SFX_COMMAND), reg::SFX_STOP);
        }
        run_past_boundary(&mut s);
        s.last_out
    };
    let both = level_with(None);
    let only_first = level_with(Some(1));
    let only_second = level_with(Some(0));
    assert!(
        only_second.0.abs() < only_first.0.abs(),
        "{only_first:?} {only_second:?}"
    );
    assert_eq!(
        i32::from(only_first.0) + i32::from(only_second.0),
        i32::from(both.0)
    );
    assert_eq!(
        i32::from(only_first.1) + i32::from(only_second.1),
        i32::from(both.1)
    );
}

/// Starts an `END 0` sequence on voice 0 with its interrupt on, and runs to a sample boundary.
fn sequence_waiting_for_a_tick() -> Sircas {
    let mut s = new();
    s.set_ram_word(0x100, END_0);
    s.reg_write(reg::ch(0, reg::CH_SEQ_PC), 0x8100);
    s.reg_write(reg::ch(0, reg::CH_CONTROL), reg::CONTROL_SEQ_EN);
    s.reg_write(reg::SEQ_INT_EN, 1);
    run_to_boundary(&mut s);
    s
}

#[test]
fn a_partial_period_before_the_next_boundary_does_not_count_as_a_period() {
    // Written one clock before a boundary, with a period of one sample: the boundary one clock
    // later closes a period that is nearly all before the write
    let mut s = sequence_waiting_for_a_tick();
    let written = s.clk() + FRAME - 1;
    run_to(&mut s, written);
    s.reg_write(reg::SEQ_PERIOD, 1);
    run_to(&mut s, written + FRAME);
    assert_eq!(
        s.reg_read(reg::SEQ_DONE),
        0,
        "not at the boundary one clock after the write"
    );
    run_to(&mut s, written + FRAME + 200);
    assert_eq!(
        s.reg_read(reg::SEQ_DONE),
        1,
        "at the end of the first whole period"
    );
}

#[test]
fn a_write_part_way_through_a_period_ticks_at_the_end_of_the_first_whole_period_after_it() {
    let mut s = sequence_waiting_for_a_tick();
    let boundary = s.clk();
    run_to(&mut s, boundary + 100);
    s.reg_write(reg::SEQ_PERIOD, 1);
    run_to(&mut s, boundary + 2 * FRAME);
    assert_eq!(
        s.reg_read(reg::SEQ_DONE),
        0,
        "the boundary that ends the write's period is not a tick"
    );
    run_to(&mut s, boundary + 2 * FRAME + 200);
    assert_eq!(s.reg_read(reg::SEQ_DONE), 1);
}

#[test]
fn a_stop_in_the_cycle_that_starts_a_period_leaves_that_periods_sample_and_silences_the_next() {
    let mut s = new();
    s.reg_write(reg::CONFIG, 0x8000);
    for byte in 0..64 {
        s.set_ram_byte(0x800 + byte, 100);
    }
    s.reg_write(reg::sfx(0, reg::SFX_SAMPLE_START), 0x800);
    s.reg_write(reg::sfx(0, reg::SFX_SAMPLE_LENGTH), 64);
    s.reg_write(reg::sfx(0, reg::SFX_STEP_HI), 1);
    s.reg_write(reg::sfx(0, reg::SFX_STEP_LO), 0);
    s.reg_write(reg::sfx(0, reg::SFX_VOLUME_PAN), 0xFF80);
    s.reg_write(reg::sfx(0, reg::SFX_COMMAND), reg::SFX_PLAY);
    for _ in 0..8 * FRAME {
        s.clock();
    }
    run_to_boundary(&mut s);
    assert_eq!(s.clk() % FRAME, 0);

    // The first bus cycle of the period: the boundary has not run yet
    s.reg_write(reg::sfx(0, reg::SFX_COMMAND), reg::SFX_STOP);
    s.clock();
    assert_ne!(
        s.last_out,
        (0, 0),
        "the sample sent in the write's own period is heard"
    );
    run_past_boundary(&mut s);
    assert_eq!(s.last_out, (0, 0), "and the one after it is not");
}

/// A model with an effect playing, so that its output is not all zero.
fn playing() -> Sircas {
    let mut s = new();
    for word in 0..32 {
        s.set_ram_word(0x200 + word, 0x6464);
    }
    s.reg_write(reg::CONFIG, 0x8000);
    s.reg_write(reg::sfx(0, reg::SFX_SAMPLE_START), 0x0400);
    s.reg_write(reg::sfx(0, reg::SFX_SAMPLE_LENGTH), 64);
    s.reg_write(reg::sfx(0, reg::SFX_STEP_HI), 1);
    s.reg_write(reg::sfx(0, reg::SFX_VOLUME_PAN), 0xFF80);
    s.reg_write(reg::sfx(0, reg::SFX_COMMAND), reg::SFX_PLAY);
    s
}

#[test]
fn the_output_is_kept_for_draining_only_while_streaming_and_in_order() {
    let mut idle = playing();
    run_to(&mut idle, 30 * FRAME);
    assert_eq!(
        idle.drain_output().count(),
        0,
        "nothing is kept for a chip nobody listens to"
    );

    let mut s = playing();
    s.set_streaming(true);
    run_to(&mut s, 10 * FRAME);
    let first: Vec<_> = s.drain_output().collect();
    assert_eq!(first.len(), 9, "one for each boundary after the first");
    run_to(&mut s, 30 * FRAME);
    let second: Vec<_> = s.drain_output().collect();
    assert_eq!(second.len(), 20);
    assert_eq!(s.drain_output().count(), 0, "taken once");
    assert!(first.iter().chain(&second).any(|&(left, _)| left != 0));
    // The same frames the capture keeps, in the same order.
    let all: Vec<_> = first.into_iter().chain(second).collect();
    assert_eq!(all, s.captured);
}

#[test]
fn a_reset_keeps_streaming_on_and_what_was_not_yet_taken() {
    let mut s = playing();
    s.set_streaming(true);
    run_to(&mut s, 5 * FRAME);
    s.reset_registers();
    assert_eq!(
        s.drain_output().count(),
        4,
        "what was made before the reset is still there"
    );
    s.reg_write(reg::CONFIG, 0x8000);
    run_to(&mut s, 3 * FRAME);
    assert_eq!(
        s.drain_output().count(),
        2,
        "and the chip is still streaming"
    );
}

#[test]
fn turning_streaming_off_drops_what_was_not_taken() {
    let mut s = playing();
    s.set_streaming(true);
    run_to(&mut s, 5 * FRAME);
    s.set_streaming(false);
    assert_eq!(s.drain_output().count(), 0);
}
