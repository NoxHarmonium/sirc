//! Helpers shared by the model's integration tests: a model with one voice set up, the
//! instrument, pitch table and sample the manual describes, and ways to run it.
#![allow(dead_code)]

pub mod kit;

use sirc_umf::core::{reg, Policy};
use sirc_umf::{Sircas, CLKI_PER_FRAME};

pub const FRAME: u64 = CLKI_PER_FRAME as u64;
pub const VOICE: usize = 0;
/// Where the tests put the instrument table, the pitch tables and the samples, as byte offsets.
/// Away from byte 0, so that a sample that wraps past 0xFFFF does not run into it.
pub const TABLE: u16 = 0x8800;
pub const SPIT: u16 = 0x0100;
pub const SAMPLE: u16 = 0x0400;
pub const UNITY: u32 = 1 << 16;

/// An instrument record, as the manual's table gives it.
#[derive(Clone, Copy)]
pub struct Instrument {
    pub start: u16,
    pub len: u16,
    pub loop_start: u16,
    pub spit: u16,
    pub attack: u8,
    pub decay: u8,
    pub sustain: u8,
    pub release: u8,
    pub loop_enable: bool,
}

impl Instrument {
    /// Instant attack, full sustain, a slow release, over `len` bytes at `SAMPLE`.
    pub fn new(len: u16) -> Self {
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
    pub fn looping(self, loop_start: u16) -> Self {
        Self {
            loop_start,
            loop_enable: true,
            ..self
        }
    }
}

pub fn model() -> Sircas {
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

pub fn put_instrument(s: &mut Sircas, index: u16, i: Instrument) {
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
pub fn put_pitch_table(s: &mut Sircas, at: u16, entry: u32) {
    for note in 0..12 {
        let word = usize::from(at / 2) + note * 2;
        s.set_ram_word(word, (entry >> 16) as u16);
        s.set_ram_word(word + 1, entry as u16);
    }
}

/// A pitch table in which each semitone has a value of its own, `base + 0x111 * semitone`, so that
/// a lookup of the wrong entry cannot go unseen.
pub fn put_distinct_pitch_table(s: &mut Sircas, at: u16, base: u32) {
    for semitone in 0..12_u32 {
        let entry = base + 0x111 * semitone;
        let word = usize::from(at / 2) + semitone as usize * 2;
        s.set_ram_word(word, (entry >> 16) as u16);
        s.set_ram_word(word + 1, entry as u16);
    }
}

pub fn put_sample(s: &mut Sircas, at: u16, bytes: &[i8]) {
    for (offset, byte) in bytes.iter().enumerate() {
        s.set_ram_byte(usize::from(at).wrapping_add(offset) & 0xFFFF, *byte as u8);
    }
}

/// A voice playing `bytes` at `entry` (16.16), as instrument 0.
pub fn voice(bytes: &[i8], entry: u32, shape: impl Fn(Instrument) -> Instrument) -> Sircas {
    let mut s = model();
    put_instrument(&mut s, 0, shape(Instrument::new(bytes.len() as u16)));
    put_pitch_table(&mut s, SPIT, entry);
    put_sample(&mut s, SAMPLE, bytes);
    s
}

pub fn note(s: &mut Sircas, note: u16) {
    s.reg_write(reg::ch(VOICE, reg::CH_COMMAND), 0x8000 | note);
}

pub fn frames(s: &mut Sircas, count: u64) {
    let target = s.clk() + count * FRAME;
    while s.clk() < target {
        s.clock();
    }
}

/// The output of a voice with an envelope at its peak, as the mixer makes it.
pub fn heard(byte: i8) -> i16 {
    let gain = (4095_i64 * 255) >> 8;
    let sample = ((i64::from(byte) << 8) * gain) >> 12;
    ((sample * 255) >> 8) as i16
}

/// Run until the model's clock is `target`.
pub fn run_to(s: &mut Sircas, target: u64) {
    while s.clk() < target {
        s.clock();
    }
}

/// Run for `clocks` more clocks.
pub fn run_for(s: &mut Sircas, clocks: u64) {
    let target = s.clk() + clocks;
    run_to(s, target);
}
