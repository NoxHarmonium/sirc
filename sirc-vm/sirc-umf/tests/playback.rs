//! Voices and sample playback against the SIRCAS manual's Data Formats and Sample Playback
//! chapters. Each test names the rule it checks.

use sirc_umf::core::{reg, EnvPhase, Policy};
use sirc_umf::{Sircas, CLKI_PER_FRAME};

const FRAME: u64 = CLKI_PER_FRAME as u64;
const VOICE: usize = 0;
/// Where the tests put the instrument table, the pitch tables and the samples, as byte offsets.
/// Away from byte 0, so that a sample that wraps past 0xFFFF does not run into it.
const TABLE: u16 = 0x8800;
const SPIT: u16 = 0x0100;
const SAMPLE: u16 = 0x0400;
const UNITY: u32 = 1 << 16;

/// An instrument record, as the manual's table gives it.
#[derive(Clone, Copy)]
struct Instrument {
    start: u16,
    len: u16,
    loop_start: u16,
    spit: u16,
    attack: u8,
    decay: u8,
    sustain: u8,
    release: u8,
    loop_enable: bool,
}

impl Instrument {
    /// Instant attack, full sustain, a slow release, over `len` bytes at `SAMPLE`.
    fn new(len: u16) -> Self {
        Self {
            start: SAMPLE,
            len,
            loop_start: 0,
            spit: SPIT,
            attack: 0,
            decay: 1,
            sustain: 255,
            release: 1,
            loop_enable: false,
        }
    }
    fn looping(self, loop_start: u16) -> Self {
        Self {
            loop_start,
            loop_enable: true,
            ..self
        }
    }
}

fn model() -> Sircas {
    let mut s = Sircas::new(Policy {
        capture: true,
        ..Policy::default()
    });
    s.reg_write(reg::CONFIG, 0x8000);
    s.reg_write(reg::MASTER_VOL, 255);
    s.reg_write(reg::INSTR_BASE, TABLE);
    // Full volume, all to the left, so what is heard is the voice's own sample
    s.reg_write(reg::ch(VOICE, reg::CH_VOLUME_PAN), 0xFF00);
    s
}

fn put_instrument(s: &mut Sircas, index: u16, i: Instrument) {
    let at = usize::from(TABLE - 0x8000 + index * 8);
    let words = [
        i.start,
        i.len,
        i.loop_start,
        i.spit,
        u16::from(i.attack) << 8 | u16::from(i.decay),
        u16::from(i.sustain) << 8 | u16::from(i.release),
        if i.loop_enable { 0x8000 } else { 0 },
        0,
    ];
    for (offset, word) in words.into_iter().enumerate() {
        s.set_ram_word(at + offset, word);
    }
}

/// A pitch table whose twelve entries are `entry`, high word first.
fn put_pitch_table(s: &mut Sircas, at: u16, entry: u32) {
    for note in 0..12 {
        let word = usize::from(at / 2) + note * 2;
        s.set_ram_word(word, (entry >> 16) as u16);
        s.set_ram_word(word + 1, entry as u16);
    }
}

/// A pitch table in which each semitone has a value of its own, `base + 0x111 * semitone`, so that
/// a lookup of the wrong entry cannot go unseen.
fn put_distinct_pitch_table(s: &mut Sircas, at: u16, base: u32) {
    for semitone in 0..12_u32 {
        let entry = base + 0x111 * semitone;
        let word = usize::from(at / 2) + semitone as usize * 2;
        s.set_ram_word(word, (entry >> 16) as u16);
        s.set_ram_word(word + 1, entry as u16);
    }
}

fn put_sample(s: &mut Sircas, at: u16, bytes: &[i8]) {
    for (offset, byte) in bytes.iter().enumerate() {
        s.set_ram_byte(usize::from(at).wrapping_add(offset) & 0xFFFF, *byte as u8);
    }
}

/// A voice playing `bytes` at `entry` (16.16), as instrument 0.
fn voice(bytes: &[i8], entry: u32, shape: impl Fn(Instrument) -> Instrument) -> Sircas {
    let mut s = model();
    put_instrument(&mut s, 0, shape(Instrument::new(bytes.len() as u16)));
    put_pitch_table(&mut s, SPIT, entry);
    put_sample(&mut s, SAMPLE, bytes);
    s
}

fn note(s: &mut Sircas, note: u16) {
    s.reg_write(reg::ch(VOICE, reg::CH_COMMAND), 0x8000 | note);
}

fn frames(s: &mut Sircas, count: u64) {
    let target = s.clk() + count * FRAME;
    while s.clk() < target {
        s.clock();
    }
}

/// The output of a voice with an envelope at its peak, as the mixer makes it.
fn heard(byte: i8) -> i16 {
    let gain = (4095_i64 * 255) >> 8;
    let sample = ((i64::from(byte) << 8) * gain) >> 12;
    ((sample * 255) >> 8) as i16
}

/// The output samples after the first one that is not silent, left channel only.
fn played(s: &Sircas, count: usize) -> Vec<i16> {
    let start = s
        .captured
        .iter()
        .position(|frame| frame.0 != 0)
        .expect("the voice is heard");
    s.captured[start..]
        .iter()
        .take(count)
        .map(|frame| frame.0)
        .collect()
}

/// The position after each output sample, from the rules of Sample Playback alone.
fn positions(len: u16, loop_start: Option<u16>, step: u32, count: usize) -> Vec<u32> {
    let mut position = 0_u32;
    let mut active = true;
    let mut out = Vec::new();
    for _ in 0..count {
        if active {
            let sum = u64::from(position) + u64::from(step);
            let mut sum = sum;
            if sum >> 16 >= u64::from(len) {
                match loop_start {
                    Some(start) => sum -= u64::from(len - start) << 16,
                    None => active = false,
                }
            }
            position = sum as u32;
        }
        out.push(position);
    }
    out
}

/// The position of the voice after each output sample once its note has started.
fn observed_positions(s: &mut Sircas, count: usize) -> Vec<u32> {
    let mut out = Vec::new();
    for _ in 0..count {
        frames(s, 1);
        out.push(s.snapshot(VOICE).spa);
    }
    out
}

fn contains(haystack: &[u32], needle: &[u32]) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle)
}

#[test]
fn a_voice_plays_the_byte_at_the_integer_position_with_no_interpolation_and_the_first_byte_is_byte_0(
) {
    let bytes = [10, 20, 30, 40, 50, 60, 70, 80];
    let mut s = voice(&bytes, UNITY, Instrument::looping_none);
    note(&mut s, 0);
    frames(&mut s, 12);
    let expected: Vec<i16> = bytes.iter().map(|byte| heard(*byte)).collect();
    assert_eq!(played(&s, 8), expected);
}

impl Instrument {
    fn looping_none(self) -> Self {
        self
    }
}

#[test]
fn a_step_of_2_skips_every_second_byte_and_a_step_of_half_repeats_every_byte() {
    let bytes: Vec<i8> = (1..=16).map(|n| n * 5).collect();
    let mut up = voice(&bytes, 2 * UNITY, |i| i);
    note(&mut up, 0);
    frames(&mut up, 12);
    let expected: Vec<i16> = bytes.iter().step_by(2).map(|byte| heard(*byte)).collect();
    assert_eq!(played(&up, 8), expected, "an octave up");

    let mut down = voice(&bytes[..4], UNITY / 2, |i| i);
    note(&mut down, 0);
    frames(&mut down, 12);
    let expected: Vec<i16> = bytes[..4]
        .iter()
        .flat_map(|byte| [heard(*byte); 2])
        .collect();
    assert_eq!(played(&down, 8), expected, "an octave down");
}

#[test]
fn a_sample_may_start_at_an_odd_byte_and_runs_on_past_0xffff_from_0() {
    let bytes = [11, 22, 33, 44, 55];
    for start in [SAMPLE + 1, 0xFFFE, 0xFFFF] {
        let mut s = voice(&bytes, UNITY, |i| Instrument { start, ..i });
        put_sample(&mut s, start, &bytes);
        note(&mut s, 0);
        frames(&mut s, 12);
        let expected: Vec<i16> = bytes.iter().map(|byte| heard(*byte)).collect();
        assert_eq!(played(&s, 5), expected, "starting at byte {start:#06x}");
    }
}

#[test]
fn the_position_follows_the_loop_rules_for_any_step_and_keeps_the_overshoot() {
    for (len, loop_start, step) in [
        (8_u16, 2_u16, UNITY),
        (8, 0, 3 * UNITY / 2),
        (16, 5, 0x0003_4567),
        (4, 3, 0x0000_C000),
        (64, 0, 0x0001_9999),
    ] {
        let bytes = vec![7_i8; usize::from(len)];
        let mut s = voice(&bytes, step, |i| i.looping(loop_start));
        note(&mut s, 0);
        let reference = positions(len, Some(loop_start), step, 40);
        let observed = observed_positions(&mut s, 60);
        assert!(
            contains(&observed, &reference),
            "len {len} loop {loop_start} step {step:#x}"
        );
    }
}

#[test]
fn without_a_loop_the_sample_ends_the_output_is_zero_after_it_and_a_new_note_retriggers() {
    let bytes = [40, 50, 60];
    let mut s = voice(&bytes, UNITY, |i| i);
    note(&mut s, 0);
    frames(&mut s, 12);
    let heard_bytes = played(&s, 3);
    assert_eq!(heard_bytes, bytes.map(heard));
    let after = &s.captured[s.captured.iter().position(|frame| frame.0 != 0).unwrap() + 3..];
    assert!(
        after.iter().all(|frame| frame.0 == 0),
        "silent from the sample after the last"
    );
    assert!(!s.snapshot(VOICE).playing, "the voice is no longer active");
    assert_ne!(
        s.snapshot(VOICE).env_phase,
        EnvPhase::Off,
        "though its envelope runs"
    );

    let before = s.captured.len();
    note(&mut s, 0);
    frames(&mut s, 12);
    assert!(
        s.captured[before..].iter().any(|frame| frame.0 != 0),
        "a new note retriggers"
    );
}

#[test]
fn the_step_is_the_pitch_table_entry_shifted_by_the_octave_plus_fine_and_limited_to_32_bits() {
    let mut s = voice(&[1; 8], 0x0000_1234, |i| i.looping(0));
    let spi_of = |s: &mut Sircas, n: u16| {
        note(s, n);
        frames(s, 2);
        s.snapshot(VOICE).spi
    };
    assert_eq!(spi_of(&mut s, 0), 0x1234);
    assert_eq!(
        spi_of(&mut s, 12),
        0x1234 << 1,
        "each octave doubles the step"
    );
    assert_eq!(
        spi_of(&mut s, 12 * 4 + 5),
        0x1234 << 4,
        "the semitone picks the entry, the octave shifts"
    );
    assert_eq!(spi_of(&mut s, 119), 0x1234 << 9);

    // FINE is added after the shift, in raw units, and is signed 13 bits
    s.reg_write(reg::ch(VOICE, reg::CH_FINE), 100);
    assert_eq!(spi_of(&mut s, 24), (0x1234 << 2) + 100);
    s.reg_write(reg::ch(VOICE, reg::CH_FINE), 0x1FFF);
    assert_eq!(
        s.reg_read(reg::ch(VOICE, reg::CH_FINE)),
        0xFFFF,
        "a read sign-extends"
    );
    assert_eq!(spi_of(&mut s, 24), (0x1234 << 2) - 1);
    s.reg_write(reg::ch(VOICE, reg::CH_FINE), 0x1000);
    assert_eq!(
        s.reg_read(reg::ch(VOICE, reg::CH_FINE)),
        0xF000,
        "bit 12 is the sign"
    );

    // A big entry in a high octave is limited, not wrapped
    put_pitch_table(&mut s, SPIT, 0x00FF_FFFF);
    s.reg_write(reg::ch(VOICE, reg::CH_FINE), 0);
    assert_eq!(spi_of(&mut s, 119), u32::MAX);
}

#[test]
fn each_semitone_reads_its_own_pitch_entry_and_the_octave_shifts_it() {
    let mut s = voice(&[1; 8], 0, |i| i.looping(0));
    put_distinct_pitch_table(&mut s, SPIT, 0x1000);
    for n in 0..120_u16 {
        note(&mut s, n);
        frames(&mut s, 2);
        let entry = 0x1000 + 0x111 * u32::from(n % 12);
        assert_eq!(s.snapshot(VOICE).spi, entry << (n / 12), "note {n}");
    }
}

#[test]
fn a_note_above_119_is_ignored() {
    let mut s = voice(&[1; 8], UNITY, |i| i.looping(0));
    note(&mut s, 120);
    frames(&mut s, 4);
    assert!(!s.snapshot(VOICE).playing);
    assert_eq!(s.snapshot(VOICE).env_phase, EnvPhase::Off);
    note(&mut s, 127);
    frames(&mut s, 4);
    assert!(!s.snapshot(VOICE).playing);
    note(&mut s, 119);
    frames(&mut s, 4);
    assert!(s.snapshot(VOICE).playing, "119 is the last valid note");
}

#[test]
fn the_instrument_record_is_read_when_the_instrument_changes_and_not_for_every_note() {
    let mut s = voice(&[1; 8], UNITY, |i| i.looping(0));
    put_instrument(
        &mut s,
        1,
        Instrument {
            attack: 7,
            ..Instrument::new(8).looping(0)
        },
    );
    note(&mut s, 0);
    frames(&mut s, 2);
    assert_eq!(
        s.snapshot(VOICE).env_level,
        4095,
        "instrument 0 has an instant attack"
    );

    // Change the record in memory: the voice has it loaded and does not look again
    put_instrument(
        &mut s,
        0,
        Instrument {
            attack: 9,
            ..Instrument::new(8).looping(0)
        },
    );
    note(&mut s, 0);
    frames(&mut s, 2);
    assert_eq!(
        s.snapshot(VOICE).env_level,
        4095,
        "the same instrument is not read again"
    );

    // Another instrument is read, and coming back to the first reads its new record
    s.reg_write(reg::ch(VOICE, reg::CH_INSTR), 1);
    note(&mut s, 0);
    frames(&mut s, 1);
    assert_eq!(s.snapshot(VOICE).env_phase, EnvPhase::Attack);
    assert_eq!(s.snapshot(VOICE).env_level, 7, "instrument 1, attack 7");
    s.reg_write(reg::ch(VOICE, reg::CH_INSTR), 0);
    note(&mut s, 0);
    frames(&mut s, 1);
    assert_eq!(
        s.snapshot(VOICE).env_level,
        9,
        "the changed record is read when the voice returns to it"
    );
}

#[test]
fn the_pitch_entry_is_read_for_every_note_so_a_changed_table_is_seen_at_once() {
    let mut s = voice(&[1; 8], 0x1000, |i| i.looping(0));
    note(&mut s, 0);
    frames(&mut s, 2);
    assert_eq!(s.snapshot(VOICE).spi, 0x1000);
    put_pitch_table(&mut s, SPIT, 0x2000);
    note(&mut s, 0);
    frames(&mut s, 2);
    assert_eq!(s.snapshot(VOICE).spi, 0x2000);
}

#[test]
fn a_note_retriggers_from_the_start_of_the_sample_with_the_envelope_restarted_and_stepped_at_once()
{
    let mut s = voice(&[1; 64], UNITY, |i| {
        Instrument { attack: 100, ..i }.looping(0)
    });
    note(&mut s, 0);
    frames(&mut s, 30);
    let before = s.snapshot(VOICE);
    assert!(before.spa > 5 << 16);
    note(&mut s, 12);
    frames(&mut s, 1);
    let after = s.snapshot(VOICE);
    assert_eq!(after.env_phase, EnvPhase::Attack);
    assert_eq!(
        after.env_level, 100,
        "the first envelope step is taken at note on"
    );
    assert!(
        after.spa <= (2 << 16) + 1,
        "back to the start of the sample"
    );
    assert_eq!(after.spi, after.spi_target);
}

#[test]
fn with_portamento_a_note_on_the_playing_instrument_only_moves_the_target_and_the_step_glides() {
    let mut s = voice(&[1; 64], 0x1000, |i| i.looping(0));
    s.reg_write(reg::ch(VOICE, reg::CH_CONTROL), reg::CONTROL_PORTA_EN);
    s.reg_write(reg::ch(VOICE, reg::CH_PORTA_RATE), 0x0300);
    note(&mut s, 0);
    frames(&mut s, 70);
    let playing = s.snapshot(VOICE);
    assert_eq!(playing.spi, 0x1000);

    note(&mut s, 12); // target 0x2000
    frames(&mut s, 2);
    let glide = s.snapshot(VOICE);
    assert_eq!(glide.spi_target, 0x2000);
    assert!(glide.spa > playing.spa, "the position was not reset");
    assert_eq!(
        glide.env_phase, playing.env_phase,
        "the envelope did not restart"
    );

    // One move of the rate for every envelope update, 64 output samples apart, never past the target
    let mut last = glide.spi;
    let mut moved_at = Vec::new();
    for sample in 0..64 * 12_u32 {
        frames(&mut s, 1);
        let now = s.snapshot(VOICE).spi;
        assert!((last..=0x2000).contains(&now));
        if now != last {
            assert!(
                now - last == 0x300 || now == 0x2000,
                "moves {last:#x} -> {now:#x}"
            );
            moved_at.push(sample);
        }
        last = now;
    }
    assert_eq!(last, 0x2000, "it arrives and stops there");
    assert_eq!(moved_at.len(), 6, "0x1000 at 0x300 a time is 5.33 moves");
    assert!(
        moved_at.windows(2).all(|pair| pair[1] - pair[0] == 64),
        "one move in every 64 output samples: {moved_at:?}"
    );
}

#[test]
fn a_glide_downward_a_rate_of_zero_and_clearing_porta_en_during_a_glide() {
    let mut s = voice(&[1; 64], 0x4000, |i| i.looping(0));
    s.reg_write(reg::ch(VOICE, reg::CH_CONTROL), reg::CONTROL_PORTA_EN);
    s.reg_write(reg::ch(VOICE, reg::CH_PORTA_RATE), 0x0100);
    note(&mut s, 12); // 0x8000
    frames(&mut s, 70);
    note(&mut s, 0); // target 0x4000, downward
    frames(&mut s, 64 * 3);
    let mid = s.snapshot(VOICE).spi;
    assert!(mid < 0x8000 && mid > 0x4000);

    // The glide finishes even with PORTA_EN cleared
    s.reg_write(reg::ch(VOICE, reg::CH_CONTROL), 0);
    frames(&mut s, 64 * 80);
    assert_eq!(s.snapshot(VOICE).spi, 0x4000);

    // A rate of zero holds the step where it is
    s.reg_write(reg::ch(VOICE, reg::CH_CONTROL), reg::CONTROL_PORTA_EN);
    note(&mut s, 0);
    frames(&mut s, 4);
    note(&mut s, 12);
    s.reg_write(reg::ch(VOICE, reg::CH_PORTA_RATE), 0);
    frames(&mut s, 64 * 20);
    assert_eq!(s.snapshot(VOICE).spi, 0x4000);
}

#[test]
fn a_change_of_instrument_or_a_voice_that_is_not_active_retriggers_even_with_portamento() {
    let mut s = voice(&[1; 4], 0x8000, |i| i);
    put_instrument(&mut s, 1, Instrument::new(64).looping(0));
    s.reg_write(reg::ch(VOICE, reg::CH_CONTROL), reg::CONTROL_PORTA_EN);
    s.reg_write(reg::ch(VOICE, reg::CH_PORTA_RATE), 1);
    note(&mut s, 0);
    frames(&mut s, 40);
    assert!(!s.snapshot(VOICE).playing, "the 4 byte sample has ended");
    note(&mut s, 12);
    frames(&mut s, 2);
    let retriggered = s.snapshot(VOICE);
    assert_eq!(retriggered.spi, 0x10000, "an ended voice is not glided");
    assert!(retriggered.playing);

    s.reg_write(reg::ch(VOICE, reg::CH_INSTR), 1);
    note(&mut s, 0);
    frames(&mut s, 2);
    let changed = s.snapshot(VOICE);
    assert_eq!(
        changed.spi, 0x8000,
        "a change of instrument always retriggers"
    );
    assert_eq!(changed.spi, changed.spi_target);
}

#[test]
fn a_stop_starts_the_release_and_the_voice_keeps_playing_and_a_stop_on_an_inactive_voice_does_nothing(
) {
    let mut s = voice(&[50; 64], UNITY, |i| {
        Instrument { release: 40, ..i }.looping(0)
    });
    s.reg_write(reg::ch(VOICE, reg::CH_COMMAND), 0);
    assert_eq!(s.snapshot(VOICE).env_phase, EnvPhase::Off);
    frames(&mut s, 2);
    assert_eq!(
        s.snapshot(VOICE).env_phase,
        EnvPhase::Off,
        "nothing to release"
    );

    note(&mut s, 0);
    frames(&mut s, 4);
    s.reg_write(reg::ch(VOICE, reg::CH_COMMAND), 0);
    frames(&mut s, 4);
    assert_eq!(s.snapshot(VOICE).env_phase, EnvPhase::Release);
    assert!(
        s.snapshot(VOICE).playing,
        "the sample goes on under the falling envelope"
    );
}

#[test]
fn instr_fine_and_command_are_discarded_while_seq_en_is_set_and_a_later_command_replaces_a_waiting_one(
) {
    let mut s = voice(&[1; 8], UNITY, |i| i.looping(0));
    put_instrument(&mut s, 1, Instrument::new(8).looping(0));
    s.reg_write(reg::ch(VOICE, reg::CH_CONTROL), reg::CONTROL_SEQ_EN);
    s.reg_write(reg::ch(VOICE, reg::CH_INSTR), 1);
    s.reg_write(reg::ch(VOICE, reg::CH_FINE), 5);
    note(&mut s, 0);
    frames(&mut s, 4);
    assert_eq!(s.reg_read(reg::ch(VOICE, reg::CH_INSTR)), 0);
    assert_eq!(s.reg_read(reg::ch(VOICE, reg::CH_FINE)), 0);
    assert!(
        !s.snapshot(VOICE).playing,
        "a command is ignored with SEQ_EN set"
    );
    s.reg_write(reg::ch(VOICE, reg::CH_CONTROL), 0);
    assert_eq!(
        s.reg_read(reg::ch(VOICE, reg::CH_COMMAND)),
        0,
        "COMMAND reads zero"
    );

    // Two commands in the same period: the second replaces the first
    put_pitch_table(&mut s, SPIT, 0x1000);
    note(&mut s, 0);
    note(&mut s, 12);
    frames(&mut s, 3);
    assert_eq!(s.snapshot(VOICE).spi, 0x2000);
}

#[test]
fn a_command_written_while_an_earlier_one_is_being_read_replaces_it_and_the_earlier_note_never_sounds(
) {
    let mut s = voice(&[1; 8], 0, |i| i.looping(0));
    put_distinct_pitch_table(&mut s, SPIT, 0x1000);
    note(&mut s, 0); // would be 0x1000
                     // Let the device read the instrument record, then replace the command
    while s.stats.ctl_reads < 2 {
        s.clock();
    }
    note(&mut s, 5); // 0x1000 + 5 * 0x111
    for _ in 0..4 * FRAME {
        assert_ne!(s.snapshot(VOICE).spi, 0x1000, "the first note took effect");
        s.clock();
    }
    assert_eq!(s.snapshot(VOICE).spi, 0x1000 + 5 * 0x111);

    // A stop replaces a note that is still being read too, so that note never starts
    let mut s = voice(&[1; 8], 0x1000, |i| i.looping(0));
    note(&mut s, 0);
    while s.stats.ctl_reads < 2 {
        s.clock();
    }
    s.reg_write(reg::ch(VOICE, reg::CH_COMMAND), 0);
    frames(&mut s, 4);
    assert!(!s.snapshot(VOICE).playing);
    assert_eq!(s.snapshot(VOICE).env_phase, EnvPhase::Off);
}

#[test]
fn a_command_with_an_invalid_note_is_ignored_and_replaces_nothing() {
    // Written while the valid note is being read
    let mut s = voice(&[1; 8], 0, |i| i.looping(0));
    put_distinct_pitch_table(&mut s, SPIT, 0x1000);
    note(&mut s, 3);
    while s.stats.ctl_reads < 2 {
        s.clock();
    }
    note(&mut s, 120);
    frames(&mut s, 4);
    assert_eq!(
        s.snapshot(VOICE).spi,
        0x1000 + 3 * 0x111,
        "the valid note still plays"
    );

    // Written before the valid note has started to be read
    let mut s = voice(&[1; 8], 0, |i| i.looping(0));
    put_distinct_pitch_table(&mut s, SPIT, 0x1000);
    note(&mut s, 3);
    note(&mut s, 127);
    frames(&mut s, 4);
    assert_eq!(s.snapshot(VOICE).spi, 0x1000 + 3 * 0x111);
}
