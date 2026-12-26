//! The sequencers against the SIRCAS manual's Sequencers chapter.

mod common;

use common::*;
use sirc_umf::core::reg;
use sirc_umf::Sircas;

/// Where the tests put a sequence, as a window address.
const PROGRAM: u16 = 0xA000;

fn note(n: u16) -> u16 {
    n
}
const STOP: u16 = 0x2000;
fn wait(n: u16) -> u16 {
    0x4000 | n
}
fn inst(n: u16) -> u16 {
    0x6000 | n
}
fn fine(v: i16) -> u16 {
    0x8000 | (v as u16 & 0x1FFF)
}
fn goto(d: i16) -> u16 {
    0xA000 | (d as u16 & 0x1FFF)
}
fn end(n: u16) -> u16 {
    0xC000 | n
}
const RESERVED: u16 = 0xE000;

fn put_program(s: &mut Sircas, at: u16, words: &[u16]) {
    for (i, w) in words.iter().enumerate() {
        s.set_ram_word(usize::from(at.wrapping_add(i as u16) & 0x7FFF), *w);
    }
}

/// A model with instruments 0 and 1 over a looping sample, and voice 0 running `words` at
/// `PROGRAM` from the first tick of `period` output samples.
fn sequence(words: &[u16], period: u16) -> Sircas {
    let mut s = voice(&[40; 8], UNITY, |i| i.looping(0));
    put_instrument(&mut s, 1, Instrument::new(8).looping(0));
    put_program(&mut s, PROGRAM, words);
    s.reg_write(reg::ch(VOICE, reg::CH_CONTROL), reg::CONTROL_SEQ_EN);
    s.reg_write(reg::ch(VOICE, reg::CH_SEQ_PC), PROGRAM);
    s.reg_write(reg::SEQ_PERIOD, period);
    s
}

/// The clock of each change of `watch` while the model runs to `until`, as (clock, value).
fn changes<T: PartialEq + Copy>(
    s: &mut Sircas,
    until: u64,
    watch: impl Fn(&Sircas) -> T,
) -> Vec<(u64, T)> {
    let mut out = Vec::new();
    let mut last = watch(s);
    while s.clk() < until {
        s.clock();
        let now = watch(s);
        if now != last {
            out.push((s.clk(), now));
            last = now;
        }
    }
    out
}

fn instr(s: &Sircas) -> u16 {
    s.reg_read(reg::ch(VOICE, reg::CH_INSTR))
}

fn pc(s: &Sircas) -> u16 {
    s.snapshot(VOICE).pc
}

const TICK: u64 = FRAME;

fn changes_for<T: PartialEq + Copy>(
    s: &mut Sircas,
    clocks: u64,
    watch: impl Fn(&Sircas) -> T,
) -> Vec<(u64, T)> {
    let until = s.clk() + clocks;
    changes(s, until, watch)
}

#[test]
fn a_tick_runs_eight_instructions_and_the_rest_wait_for_the_next_tick() {
    let mut words: Vec<u16> = (1..=12).map(inst).collect();
    words.push(end(0));
    let mut s = sequence(&words, 50);
    run_to(&mut s, 50 * TICK - 1);
    assert_eq!(
        (instr(&s), pc(&s)),
        (0, PROGRAM),
        "nothing before the first tick"
    );
    run_to(&mut s, 50 * TICK + 200);
    assert_eq!((instr(&s), pc(&s)), (8, PROGRAM + 8));
    run_to(&mut s, 100 * TICK + 200);
    assert_eq!(instr(&s), 12);
    assert!(s.snapshot(VOICE).halted);
}

#[test]
fn a_reserved_opcode_and_a_note_above_119_each_use_one_of_the_eight_and_do_nothing_else() {
    for junk in [RESERVED, RESERVED | 0x1ABC, note(120), note(127)] {
        let mut words = vec![junk; 7];
        words.extend([inst(9), inst(10), end(0)]);
        let mut s = sequence(&words, 50);
        run_to(&mut s, 50 * TICK + 200);
        assert_eq!((instr(&s), pc(&s)), (9, PROGRAM + 8), "{junk:#06x}");
        assert!(!s.snapshot(VOICE).playing);
        run_to(&mut s, 100 * TICK + 200);
        assert_eq!(instr(&s), 10);
    }
}

#[test]
fn inst_and_fine_write_the_registers_even_though_the_voice_is_under_the_sequencer() {
    let mut s = sequence(&[inst(3), fine(-5), end(0)], 4);
    run_to(&mut s, 6 * TICK);
    assert_eq!(s.reg_read(reg::ch(VOICE, reg::CH_INSTR)), 3);
    assert_eq!(s.reg_read(reg::ch(VOICE, reg::CH_FINE)), 0xFFFB);
    let mut s = sequence(&[fine(0x1000), end(0)], 4);
    run_to(&mut s, 6 * TICK);
    assert_eq!(
        s.reg_read(reg::ch(VOICE, reg::CH_FINE)),
        0xF000,
        "bit 12 is the sign"
    );
}

#[test]
fn a_wait_of_n_carries_on_in_the_nth_later_tick_and_a_wait_of_1_is_one_tick_apart() {
    let period = 6_u64;
    let mut s = sequence(
        &[inst(1), wait(3), inst(2), wait(1), inst(3), end(0)],
        period as u16,
    );
    let seen = changes(&mut s, 40 * period * TICK, instr);
    let at: Vec<u64> = seen.iter().map(|c| c.0).collect();
    let values: Vec<u16> = seen.iter().map(|c| c.1).collect();
    assert_eq!(values, [1, 2, 3]);
    assert_eq!(at[1] - at[0], 3 * period * TICK, "WAIT 3");
    assert_eq!(at[2] - at[1], period * TICK, "WAIT 1");
}

#[test]
fn the_wait_counter_is_set_by_wait_and_counts_down_at_each_tick() {
    let mut s = sequence(&[wait(4), inst(1), end(0)], 10);
    run_to(&mut s, 10 * TICK + 100);
    assert_eq!(s.snapshot(VOICE).wait, 4);
    for left in [3, 2, 1] {
        let next = s.clk().div_ceil(10 * TICK) * 10 * TICK + 100;
        run_to(&mut s, next);
        assert_eq!(s.snapshot(VOICE).wait, left);
        assert_eq!(instr(&s), 0);
    }
    let next = s.clk().div_ceil(10 * TICK) * 10 * TICK + 100;
    run_to(&mut s, next);
    assert_eq!(
        instr(&s),
        1,
        "and carries on in the same tick the counter reaches 0"
    );
}

#[test]
fn goto_adds_its_signed_operand_to_the_address_after_it() {
    let seen = |words: &[u16]| {
        let mut s = sequence(words, 8);
        let seen = changes(&mut s, 12 * 8 * TICK, instr);
        (seen.iter().map(|c| c.1).collect::<Vec<_>>(), s)
    };
    // Forward over an instruction
    let (values, _) = seen(&[inst(1), goto(1), inst(99), inst(2), end(0)]);
    assert_eq!(values, [1, 2]);
    // -1 jumps back to the GOTO itself, and the sequencer sits on it
    let (values, s) = seen(&[inst(1), goto(-1)]);
    assert_eq!(values, [1]);
    assert_eq!(pc(&s), PROGRAM + 1, "it is still on the GOTO");
    // -2 jumps to the instruction before the GOTO
    let (values, _) = seen(&[inst(1), inst(2), goto(-2)]);
    assert_eq!(values, [1, 2]);
}

#[test]
fn goto_reaches_4095_words_forward_and_4096_back() {
    let mut s = sequence(&[goto(4095)], 4);
    put_program(&mut s, PROGRAM + 4096, &[inst(5), end(0)]);
    run_to(&mut s, 8 * TICK);
    assert_eq!(instr(&s), 5);

    let mut s = sequence(&[end(0)], 4);
    put_program(&mut s, PROGRAM + 2, &[inst(6), end(0)]);
    put_program(&mut s, PROGRAM + 4097, &[goto(-4096)]);
    s.reg_write(reg::ch(VOICE, reg::CH_SEQ_PC), PROGRAM + 4097);
    run_for(&mut s, 8 * TICK);
    assert_eq!(instr(&s), 6);
}

#[test]
fn an_address_that_passes_0xffff_continues_at_0x8000() {
    // Straight on
    let mut s = sequence(&[end(0)], 4);
    put_program(&mut s, 0xFFFE, &[inst(1), inst(2)]);
    put_program(&mut s, 0x8000, &[inst(3), end(0)]);
    s.reg_write(reg::ch(VOICE, reg::CH_SEQ_PC), 0xFFFE);
    let seen = changes_for(&mut s, 8 * TICK, instr);
    assert_eq!(seen.iter().map(|c| c.1).collect::<Vec<_>>(), [1, 2, 3]);

    // A GOTO in the last word is relative to the word after it, which is 0x8000
    let mut s = sequence(&[end(0)], 4);
    put_program(&mut s, 0xFFFE, &[inst(1), goto(2)]);
    put_program(&mut s, 0x8000, &[inst(7), inst(8), inst(5), end(0)]);
    s.reg_write(reg::ch(VOICE, reg::CH_SEQ_PC), 0xFFFE);
    let seen = changes_for(&mut s, 8 * TICK, instr);
    assert_eq!(seen.iter().map(|c| c.1).collect::<Vec<_>>(), [1, 5]);
}

#[test]
fn an_instruction_after_a_note_runs_once_the_note_has_been_applied() {
    let mut s = sequence(&[note(0), inst(5), end(0)], 4);
    while instr(&s) != 5 {
        s.clock();
        assert!(s.clk() < 10 * TICK);
    }
    let snap = s.snapshot(VOICE);
    assert!(snap.playing, "the note is already playing");
    assert_ne!(snap.env_phase, sirc_umf::core::EnvPhase::Off);
}

#[test]
fn a_stop_instruction_starts_the_release() {
    let mut s = sequence(&[note(0), wait(2), STOP, end(0)], 20);
    run_to(&mut s, 20 * TICK + 400);
    assert_ne!(
        s.snapshot(VOICE).env_phase,
        sirc_umf::core::EnvPhase::Release
    );
    run_to(&mut s, 60 * TICK + 400);
    assert_eq!(
        s.snapshot(VOICE).env_phase,
        sirc_umf::core::EnvPhase::Release
    );
}

#[test]
fn an_end_of_0_ends_the_sequence_at_once_and_sets_the_flag_exactly_once() {
    let mut s = sequence(&[inst(1), end(0), inst(2)], 4);
    run_to(&mut s, 60 * TICK);
    assert_eq!(instr(&s), 1);
    assert!(s.snapshot(VOICE).halted);
    assert_eq!(s.reg_read(reg::SEQ_DONE), 1);
    // Clear it: the stopped sequencer does not set it again
    s.reg_write(reg::SEQ_DONE, 1);
    run_to(&mut s, 120 * TICK);
    assert_eq!(s.reg_read(reg::SEQ_DONE), 0);
}

#[test]
fn a_counted_end_ends_on_the_nth_pass_with_one_counter_shared_by_every_end_of_the_voice() {
    // The manual's own example, with the notes made WAITs of 10 ticks
    let period = 3_u64;
    let mut s = sequence(
        &[note(48), wait(10), note(50), wait(10), end(5), goto(-6)],
        period as u16,
    );
    let seen = changes(&mut s, 200 * period * TICK, |s| s.snapshot(VOICE).end_count);
    assert_eq!(
        seen.iter().map(|c| c.1).collect::<Vec<_>>(),
        [1, 2, 3, 4, 5]
    );
    assert!(
        seen.windows(2)
            .all(|w| w[1].0 - w[0].0 == 20 * period * TICK),
        "twenty ticks to a pass"
    );
    assert!(s.snapshot(VOICE).halted);
    assert_eq!(s.reg_read(reg::SEQ_DONE), 1);

    // Two ENDs in one loop share the counter: END 3 then END 4 ends on the second pass
    let mut s = sequence(&[end(3), end(4), inst(1), goto(-4)], 4);
    run_to(&mut s, 40 * TICK);
    assert!(s.snapshot(VOICE).halted);
    assert_eq!(s.snapshot(VOICE).end_count, 3);
    assert_eq!(instr(&s), 1, "the first pass went on past both");
}

#[test]
fn the_end_counter_stops_at_255_and_an_end_of_255_ends_on_the_255th() {
    let mut s = sequence(&[end(255), goto(-2)], 1);
    run_to(&mut s, 120 * TICK);
    assert!(s.snapshot(VOICE).halted);
    assert_eq!(s.snapshot(VOICE).end_count, 255);
    // END 200 in the same loop would have ended it first
    let mut s = sequence(&[end(200), goto(-2)], 1);
    run_to(&mut s, 120 * TICK);
    assert_eq!(s.snapshot(VOICE).end_count, 200);
}

#[test]
fn the_completion_interrupt_is_a_level_that_follows_the_enabled_flags() {
    let mut s = sequence(&[end(0)], 4);
    run_to(&mut s, 8 * TICK);
    assert_eq!(s.reg_read(reg::SEQ_DONE), 1);
    assert!(!s.irq3(), "the interrupt is not enabled");
    assert_eq!(s.reg_read(reg::STATUS) & reg::STATUS_SEQ_IRQ, 0);
    // Enabled afterwards: it asserts
    s.reg_write(reg::SEQ_INT_EN, 1);
    assert!(s.irq3());
    assert_ne!(
        s.reg_read(reg::STATUS) & reg::STATUS_SEQ_IRQ,
        0,
        "STATUS follows the signal"
    );
    // A handler that does not clear the flag is entered again: the level stays
    run_for(&mut s, 5 * TICK);
    assert!(s.irq3());
    // Writing a 1 clears the flag and releases it; a 0 does not
    s.reg_write(reg::SEQ_DONE, 0);
    assert!(s.irq3());
    s.reg_write(reg::SEQ_DONE, 1);
    assert!(!s.irq3());
    // Another voice's flag does not clear this one's
    let mut s = sequence(&[end(0)], 4);
    s.reg_write(reg::SEQ_INT_EN, 1);
    run_to(&mut s, 8 * TICK);
    s.reg_write(reg::SEQ_DONE, 0x3E);
    assert!(s.irq3());
    // Disabling the interrupt releases it too
    s.reg_write(reg::SEQ_INT_EN, 0);
    assert!(!s.irq3());
}

#[test]
fn a_write_to_seq_pc_restarts_the_sequence_clears_the_counters_and_flag_and_runs_at_the_next_tick()
{
    let period = 20_u64;
    let mut s = sequence(
        &[inst(1), wait(30), inst(2), end(2), goto(-5)],
        period as u16,
    );
    run_to(&mut s, 2 * period * TICK + 200);
    assert_eq!(s.snapshot(VOICE).wait, 29);
    // Restart part way through a period
    let tick = 3 * period * TICK;
    run_to(&mut s, tick - 2 * TICK);
    s.reg_write(reg::ch(VOICE, reg::CH_SEQ_PC), PROGRAM);
    let snap = s.snapshot(VOICE);
    assert_eq!(
        (snap.wait, snap.end_count, snap.halted, snap.pc),
        (0, 0, false, PROGRAM)
    );
    run_to(&mut s, tick - 1);
    assert_eq!(instr(&s), 1, "nothing ran before the tick");
    s.reg_write(reg::ch(VOICE, reg::CH_INSTR), 0); // ignored under SEQ_EN
    let seen = changes(&mut s, tick + TICK / 2, pc);
    assert_eq!(
        seen.first().map(|c| c.0 / TICK),
        Some(tick / TICK),
        "it runs in that tick"
    );

    // A finished sequence restarts, and its flag is cleared by the write
    let mut s = sequence(&[end(0)], 4);
    run_to(&mut s, 8 * TICK);
    assert_eq!(s.reg_read(reg::SEQ_DONE), 1);
    s.reg_write(reg::ch(VOICE, reg::CH_SEQ_PC), PROGRAM);
    assert_eq!(s.reg_read(reg::SEQ_DONE), 0);
    run_for(&mut s, 5 * TICK);
    assert_eq!(s.reg_read(reg::SEQ_DONE), 1, "it ran again");
}

#[test]
fn a_restart_abandons_the_instructions_still_to_be_fetched_in_that_tick() {
    let a: Vec<u16> = (1..=8).map(inst).collect();
    let mut s = sequence(&a, 10);
    put_program(&mut s, 0xB000, &[inst(100), end(0)]);
    run_to(&mut s, 10 * TICK + 20);
    let reached = instr(&s);
    assert!(
        (2..8).contains(&reached),
        "part way through the tick: {reached}"
    );
    s.reg_write(reg::ch(VOICE, reg::CH_SEQ_PC), 0xB000);
    run_to(&mut s, 10 * TICK + 60);
    assert_eq!(
        instr(&s),
        reached,
        "the rest of the old sequence never runs"
    );
    run_to(&mut s, 20 * TICK + 100);
    assert_eq!(instr(&s), 100);
}

#[test]
fn a_voice_without_seq_en_is_skipped_keeping_its_counters_and_setting_it_carries_on_from_there() {
    let mut s = sequence(&[inst(1), wait(5), inst(2), end(0)], 10);
    run_to(&mut s, 10 * TICK + 100);
    let held = s.snapshot(VOICE);
    assert_eq!(held.wait, 5);
    s.reg_write(reg::ch(VOICE, reg::CH_CONTROL), 0);
    run_to(&mut s, 30 * 10 * TICK);
    assert_eq!(
        s.snapshot(VOICE),
        held,
        "nothing moved while it was skipped"
    );
    // Setting SEQ_EN alone carries on from where it stood
    s.reg_write(reg::ch(VOICE, reg::CH_CONTROL), reg::CONTROL_SEQ_EN);
    run_for(&mut s, 5 * 10 * TICK);
    assert_eq!(instr(&s), 2);

    // A finished sequence is not restarted by setting SEQ_EN again
    s.reg_write(reg::ch(VOICE, reg::CH_CONTROL), 0);
    s.reg_write(reg::ch(VOICE, reg::CH_CONTROL), reg::CONTROL_SEQ_EN);
    run_for(&mut s, 5 * 10 * TICK);
    assert!(s.snapshot(VOICE).halted);

    // SEQ_PC written with SEQ_EN clear sets the counter but nothing runs until it is set
    let mut s = sequence(&[inst(4), end(0)], 4);
    s.reg_write(reg::ch(VOICE, reg::CH_CONTROL), 0);
    s.reg_write(reg::ch(VOICE, reg::CH_SEQ_PC), PROGRAM);
    run_to(&mut s, 20 * TICK);
    assert_eq!(instr(&s), 0);
    s.reg_write(reg::ch(VOICE, reg::CH_CONTROL), reg::CONTROL_SEQ_EN);
    run_for(&mut s, 5 * TICK);
    assert_eq!(instr(&s), 4);
}

#[test]
fn a_voice_that_has_not_finished_when_the_next_tick_comes_skips_it_and_mem_overrun_is_set() {
    // Four notes that each need a full instrument load: more reads than a period has slots for
    let heavy = [
        inst(1),
        note(0),
        inst(0),
        note(0),
        inst(1),
        note(0),
        inst(0),
        note(0),
        goto(-8),
    ];
    let mut s = sequence(&heavy, 1);
    run_to(&mut s, 20 * TICK);
    assert!(s.stats.dropped_ticks > 0);
    assert_ne!(s.reg_read(reg::STATUS) & reg::STATUS_MEM_OVERRUN, 0);
    s.reg_write(reg::STATUSCLR, reg::STATUS_MEM_OVERRUN);
    assert_eq!(s.reg_read(reg::STATUS) & reg::STATUS_MEM_OVERRUN, 0);

    // The same work with two periods to a tick finishes in time
    let mut s = sequence(&heavy, 3);
    run_to(&mut s, 60 * TICK);
    assert_eq!(s.stats.dropped_ticks, 0);
    assert_eq!(s.reg_read(reg::STATUS) & reg::STATUS_MEM_OVERRUN, 0);
}

#[test]
fn a_write_to_seq_pc_clears_the_end_counter_and_nothing_else_does() {
    let mut s = sequence(&[end(200), goto(-2)], 2);
    run_to(&mut s, 12 * TICK);
    let counted = s.snapshot(VOICE).end_count;
    assert!(counted > 5, "{counted}");
    // Neither SEQ_EN nor a GOTO nor the passing of ticks clears it
    s.reg_write(reg::ch(VOICE, reg::CH_CONTROL), 0);
    s.reg_write(reg::ch(VOICE, reg::CH_CONTROL), reg::CONTROL_SEQ_EN);
    assert_eq!(s.snapshot(VOICE).end_count, counted);
    s.reg_write(reg::ch(VOICE, reg::CH_SEQ_PC), PROGRAM);
    assert_eq!(s.snapshot(VOICE).end_count, 0);
}
