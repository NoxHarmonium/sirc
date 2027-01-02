//! Compile a [`Song`] to a SIRCAS audio memory image and register setup, load it into the model
//! for preview, and export it as SIRC assembly.

use std::fmt::Write as _;

use crate::core::{mod_route, reg, Policy, Sircas};
use crate::kit::{isa, spit_entries};
use crate::song::{Cell, NoteCell, Song, CHANNELS, FINE_MAX, FINE_MIN, MAX_INSTRUMENTS, MAX_NOTE};
use crate::{CLKI_PER_FRAME, ENVELOPE_PERIOD, OUTPUT_RATE_HZ, RAM_WINDOW, RAM_WORDS};

/// Frames rendered past the last row, so that a note on it is heard even with no tail. A note
/// reaches the output two frames after its tick, and one with a slow attack only starts to rise
/// at its channel's next envelope update.
pub const NOTE_LATENCY: u64 = ENVELOPE_PERIOD as u64 + 2;

/// Longest `WAIT` the sequencer takes.
const MAX_WAIT: u32 = 8191;

/// A compiled song: the audio memory contents and the register writes that start it.
#[derive(Clone, Debug)]
pub struct Image {
    /// Audio memory words from word 0, trimmed to the used length.
    pub words: Vec<u16>,
    /// Window address of the instrument table.
    pub instr_base: u16,
    /// Window address of each channel's sequence, or `None` for a channel with no events.
    pub seq_pc: [Option<u16>; CHANNELS],
    /// Register writes in order, as (offset, value). The last ones start the sequencers.
    pub regs: Vec<(u16, u16)>,
    pub usage: Usage,
}

/// Where the audio memory went, in bytes.
#[derive(Clone, Copy, Debug, Default)]
pub struct Usage {
    pub instruments: usize,
    pub pitch_tables: usize,
    pub samples: usize,
    pub sequences: [usize; CHANNELS],
}

impl Usage {
    #[must_use]
    pub fn total(&self) -> usize {
        self.instruments + self.pitch_tables + self.samples + self.sequences.iter().sum::<usize>()
    }
}

/// Bytes of audio memory.
pub const MEMORY_BYTES: usize = RAM_WORDS * 2;

/// The first line of what [`export_asm`] writes, by which an export can be told from other files.
pub const EXPORT_HEADER: &str = ";; Warning: Exported by ERENCE. Don't edit manually.";

struct Mem {
    words: Vec<u16>,
    next: usize, // byte offset
}

impl Mem {
    fn align(&mut self, to: usize) {
        self.next = self.next.div_ceil(to) * to;
    }

    fn ensure(&mut self, end: usize) -> Result<(), String> {
        if end > MEMORY_BYTES {
            return Err(format!(
                "audio memory full: {end} bytes needed, {MEMORY_BYTES} available"
            ));
        }
        if self.words.len() < end.div_ceil(2) {
            self.words.resize(end.div_ceil(2), 0);
        }
        Ok(())
    }

    fn put_bytes(&mut self, data: &[i8]) -> Result<usize, String> {
        self.align(2);
        let at = self.next;
        self.ensure(at + data.len())?;
        for (i, b) in data.iter().enumerate() {
            let o = at + i;
            let w = &mut self.words[o / 2];
            if o.is_multiple_of(2) {
                *w = (*w & 0x00FF) | (u16::from(*b as u8) << 8);
            } else {
                *w = (*w & 0xFF00) | u16::from(*b as u8);
            }
        }
        self.next += data.len();
        Ok(at)
    }

    fn put_words(&mut self, data: &[u16]) -> Result<usize, String> {
        self.align(2);
        let at = self.next;
        self.ensure(at + data.len() * 2)?;
        self.words[at / 2..at / 2 + data.len()].copy_from_slice(data);
        self.next += data.len() * 2;
        Ok(at)
    }
}

/// What the compiler tracks about a channel while it walks the rows.
#[derive(Clone, Copy)]
struct Tracked {
    /// Value the `INSTR` / `FINE` registers are known to hold, or `None` if unknown.
    inst: Option<u8>,
    fine: Option<i16>,
}

fn flush_wait(prog: &mut Vec<u16>, pending: &mut u32) {
    while *pending > 0 {
        let n = (*pending).min(MAX_WAIT);
        prog.push(isa::wait(n as u16));
        *pending -= n;
    }
}

/// Compile one channel column into sequencer instructions.
fn compile_channel(song: &Song, c: usize) -> Result<Vec<u16>, String> {
    let mut prog: Vec<u16> = Vec::new();
    let mut pending: u32 = 0;
    let mut want_inst: u8 = 0;
    let mut want_fine: i16 = 0;
    let mut state = Tracked {
        inst: None,
        fine: None,
    };
    let mut loop_label: Option<usize> = None;
    let loop_row = song.loop_row();
    // Where an error is, as the editor shows it.
    let at = |r: usize| {
        song.position(r).map_or_else(String::new, |p| {
            let pattern = song.order[p.entry];
            if song.patterns.len() > 1 {
                format!("pattern {pattern:02X}, row {:03X}", p.row)
            } else {
                format!("row {:03X}", p.row)
            }
        })
    };
    for (r, row) in song.rows().enumerate() {
        if loop_row == Some(r) {
            // The pass through the loop must not depend on what ran before it.
            flush_wait(&mut prog, &mut pending);
            loop_label = Some(prog.len());
            state = Tracked {
                inst: None,
                fine: None,
            };
        }
        let cell: Cell = row[c];
        if let Some(i) = cell.inst {
            if usize::from(i) >= song.instruments.len() {
                return Err(format!(
                    "{}, channel {}: instrument {i:02X} does not exist",
                    at(r),
                    c + 1
                ));
            }
            want_inst = i;
        }
        if let Some(f) = cell.fine {
            want_fine = f.clamp(FINE_MIN, FINE_MAX);
        }
        match cell.note {
            NoteCell::None => {}
            NoteCell::Off => {
                flush_wait(&mut prog, &mut pending);
                prog.push(isa::stop());
            }
            NoteCell::On(n) => {
                // A note with no instrument named plays instrument 0, which has to be there.
                if usize::from(want_inst) >= song.instruments.len() {
                    return Err(format!(
                        "{}, channel {}: instrument {want_inst:02X} does not exist",
                        at(r),
                        c + 1
                    ));
                }
                if n > MAX_NOTE {
                    return Err(format!("{}, channel {}: note {n} too high", at(r), c + 1));
                }
                flush_wait(&mut prog, &mut pending);
                if state.inst != Some(want_inst) {
                    prog.push(isa::inst(want_inst));
                    state.inst = Some(want_inst);
                }
                if state.fine != Some(want_fine) {
                    prog.push(isa::fine(want_fine));
                    state.fine = Some(want_fine);
                }
                prog.push(isa::note(n));
            }
        }
        pending += u32::from(song.speed);
    }
    flush_wait(&mut prog, &mut pending);
    match loop_label {
        Some(label) => {
            let disp = label as i64 - (prog.len() as i64 + 1);
            if !(-4096..=4095).contains(&disp) {
                return Err(format!("channel {}: loop jump too long", c + 1));
            }
            prog.push(isa::goto(disp as i16));
        }
        None => prog.push(isa::end(0)),
    }
    Ok(prog)
}

fn has_events(song: &Song, c: usize) -> bool {
    song.rows().any(|r| r[c].note != NoteCell::None)
}

/// Compile a song. `mute` silences channels for preview (their volume is written as 0).
///
/// # Errors
/// Returns a message if the song does not fit the device or refers to missing instruments.
pub fn compile(song: &Song, mute: [bool; CHANNELS]) -> Result<Image, String> {
    build(song, mute, false)
}

/// As [`compile`], but with the data of every instrument while it all fits, so that the preview
/// does not have to reload the chip when a note first uses one.
///
/// # Errors
/// As [`compile`].
pub fn compile_with_all_instruments(song: &Song, mute: [bool; CHANNELS]) -> Result<Image, String> {
    build(song, mute, true).or_else(|_| compile(song, mute))
}

fn build(song: &Song, mute: [bool; CHANNELS], keep_all: bool) -> Result<Image, String> {
    if song.instruments.len() > MAX_INSTRUMENTS {
        return Err("too many instruments".into());
    }
    if song.tick == 0 || song.speed == 0 {
        return Err("tick and speed must be at least 1".into());
    }
    if song.order.iter().any(|&p| p >= song.patterns.len()) {
        return Err("the order names a pattern that does not exist".into());
    }
    if let Some(l) = song.loop_to {
        if song.loop_row() == Some(song.row_count()) {
            return Err(format!(
                "loop row {:03X} of entry {:02X} is past the last row",
                l.row, l.entry
            ));
        }
    }
    let mut usage = Usage::default();
    let mut mem = Mem {
        words: Vec::new(),
        next: 0,
    };

    // Instrument table first, filled in as the data lands.
    let table_bytes = song.instruments.len().max(1) * 16;
    mem.ensure(table_bytes)?;
    mem.next = table_bytes;
    usage.instruments = table_bytes;

    // The sequences are built first: they say which instruments have to be in memory. The others
    // keep their (empty) table entries, so that the numbering does not change.
    let mut programs: [Option<Vec<u16>>; CHANNELS] = Default::default();
    let mut used = [keep_all; MAX_INSTRUMENTS];
    for (c, program) in programs.iter_mut().enumerate() {
        if !has_events(song, c) {
            continue;
        }
        let words = compile_channel(song, c)?;
        for &w in &words {
            if w & 0xE000 == isa::inst(0) {
                used[usize::from(w & 0xFF)] = true;
            }
        }
        *program = Some(words);
    }

    let mut tables: Vec<([u32; 12], usize)> = Vec::new();
    for (i, inst) in song.instruments.iter().enumerate() {
        if !used[i] {
            continue;
        }
        let pcm = inst.pcm();
        if pcm.is_empty() {
            return Err(format!("instrument {i:02X} has no sample data"));
        }
        if pcm.len() > 0xFFFF {
            return Err(format!("instrument {i:02X} is longer than 65535 bytes"));
        }
        let entries = spit_entries(inst.cycle_bytes());
        let spit = if let Some((_, at)) = tables.iter().find(|(e, _)| *e == entries) {
            *at
        } else {
            mem.align(4);
            let at = mem.next;
            let mut w = Vec::with_capacity(24);
            for e in entries {
                w.push((e >> 16) as u16);
                w.push(e as u16);
            }
            mem.put_words(&w)?;
            usage.pitch_tables += 48;
            tables.push((entries, at));
            at
        };
        let start = mem.put_bytes(&pcm)?;
        usage.samples += pcm.len() + (pcm.len() & 1);
        let loop_start = if inst.loop_start as usize >= pcm.len() {
            0
        } else {
            inst.loop_start
        };
        let base = i * 8;
        let rec = [
            start as u16,
            pcm.len() as u16,
            loop_start,
            spit as u16,
            (u16::from(inst.adsr[0]) << 8) | u16::from(inst.adsr[1]),
            (u16::from(inst.adsr[2]) << 8) | u16::from(inst.adsr[3]),
            if inst.loops() { 0x8000 } else { 0 },
            0,
        ];
        mem.words[base..base + 8].copy_from_slice(&rec);
        // A pitch table or sample may not start beyond a 16-bit byte offset.
        if start > 0xFFFF || spit > 0xFFFF {
            return Err("audio memory layout exceeds 64 KB".into());
        }
    }

    // Sequences.
    let mut seq_pc = [None; CHANNELS];
    for (c, program) in programs.into_iter().enumerate() {
        let Some(prog) = program else {
            continue;
        };
        let at = mem.put_words(&prog)?;
        usage.sequences[c] = prog.len() * 2;
        seq_pc[c] = Some(RAM_WINDOW + (at / 2) as u16);
    }

    // Registers.
    let mut regs: Vec<(u16, u16)> = Vec::new();
    regs.push((reg::INSTR_BASE, RAM_WINDOW));
    regs.push((reg::MASTER_VOL, u16::from(song.master_vol)));
    let f = &song.filter;
    regs.push((reg::FILTER_CONFIG, u16::from(f.mode)));
    regs.push((reg::FILTER_CUTOFF, u16::from(f.cutoff)));
    regs.push((reg::FILTER_RESONANCE, u16::from(f.resonance)));
    regs.push((
        reg::FILTER_VOL_PAN,
        (u16::from(f.volume) << 8) | u16::from(f.pan),
    ));
    for (c, cfg) in song.channels.iter().enumerate() {
        let mut control = 0u16;
        if seq_pc[c].is_some() {
            control |= reg::CONTROL_SEQ_EN;
        }
        if cfg.modulator.is_some() {
            control |= reg::CONTROL_MOD_MODE;
        }
        if cfg.filter {
            control |= reg::CONTROL_FILTER_EN;
        }
        if cfg.porta > 0 {
            control |= reg::CONTROL_PORTA_EN;
        }
        regs.push((reg::ch(c, reg::CH_CONTROL), control));
        let volume = if mute[c] { 0 } else { cfg.volume };
        regs.push((
            reg::ch(c, reg::CH_VOLUME_PAN),
            (u16::from(volume) << 8) | u16::from(cfg.pan),
        ));
        if let Some(m) = cfg.modulator {
            regs.push((
                reg::ch(c, reg::CH_MOD_ROUTE),
                mod_route(u16::from(m.dest), u16::from(m.target), m.shift, m.invert),
            ));
        }
        if cfg.porta > 0 {
            regs.push((reg::ch(c, reg::CH_PORTA_RATE), cfg.porta));
        }
    }
    regs.push((reg::CONFIG, 0x8000));
    regs.push((reg::SEQ_PERIOD, song.tick));
    for (c, pc) in seq_pc.iter().enumerate() {
        if let Some(pc) = pc {
            regs.push((reg::ch(c, reg::CH_SEQ_PC), *pc));
        }
    }

    Ok(Image {
        words: mem.words,
        instr_base: RAM_WINDOW,
        seq_pc,
        regs,
        usage,
    })
}

impl Image {
    /// Write the image and register setup into a model.
    pub fn load_into(&self, s: &mut Sircas) {
        for (i, w) in self.words.iter().enumerate() {
            s.set_ram_word(i, *w);
        }
        for (r, v) in &self.regs {
            s.reg_write(*r, *v);
        }
    }
}

/// Options for rendering a song to audio.
#[derive(Clone, Copy, Debug)]
pub struct RenderOpts {
    /// Passes through a looping song.
    pub loops: u32,
    /// Seconds of tail after the last pass, for releases to ring out.
    pub tail_seconds: f64,
    pub mute: [bool; CHANNELS],
}

impl Default for RenderOpts {
    fn default() -> Self {
        Self {
            loops: 2,
            tail_seconds: 1.5,
            mute: [false; CHANNELS],
        }
    }
}

/// Result of a render: stereo frames at [`OUTPUT_RATE_HZ`] and the overrun flag.
pub struct Rendered {
    pub frames: Vec<(i16, i16)>,
    pub overrun: bool,
    /// For a looping song, the frame range `[start, end)` that repeats, if `loop_forever` was
    /// set: play the frames, then jump from `end` back to `start`. `end` is the length of
    /// `frames`.
    pub wrap: Option<(usize, usize)>,
}

/// Frames in the part of a looping song that repeats (rows from the loop row to the end).
#[must_use]
pub fn loop_pass_frames(song: &Song) -> Option<u64> {
    let l = song.loop_row()?;
    Some(song.row_count().saturating_sub(l) as u64 * u64::from(song.speed) * u64::from(song.tick))
}

/// Render a song through the reference model.
///
/// The sequencer's first tick is one tick after the start, so the audio begins with that much
/// silence, and the rows end that much later. A few more frames follow them, for the last note to
/// reach the output.
///
/// A looping song plays its first pass, then `opts.loops - 1` more passes of the looped part.
/// With `loop_forever` the tail is dropped and the result carries the range to repeat; the
/// repeated range is the last pass, so the model is in its steady state at its start. Without
/// it, the sequencers are stopped after the last pass, so the tail starts no new notes.
///
/// # Errors
/// Returns the compile error if the song cannot be compiled.
pub fn render(song: &Song, opts: &RenderOpts, loop_forever: bool) -> Result<Rendered, String> {
    let image = compile(song, opts.mute)?;
    let mut s = Sircas::new(Policy {
        capture: true,
        ..Policy::default()
    });
    image.load_into(&mut s);
    let lead = u64::from(song.tick);
    let mut total = lead + song.pass_frames();
    let mut wrap = None;
    if let Some(lp) = loop_pass_frames(song) {
        let passes = u64::from(if loop_forever {
            opts.loops.max(3)
        } else {
            opts.loops.max(1)
        });
        total += (passes - 1) * lp;
        if loop_forever {
            wrap = Some(((total - lp) as usize, total as usize));
        }
    }
    if song.loop_to.is_some() && !loop_forever {
        // Before the tick that would jump back to the loop row.
        clock_until(&mut s, total - 1);
        for (c, pc) in image.seq_pc.iter().enumerate() {
            if pc.is_some() {
                let control = reg::ch(c, reg::CH_CONTROL);
                let value = s.reg_read(control) & !reg::CONTROL_SEQ_EN;
                s.reg_write(control, value);
            }
        }
    }
    // The repeated range moves with the latency: any stretch one loop long repeats as well.
    if let Some((start, end)) = &mut wrap {
        *start += NOTE_LATENCY as usize;
        *end += NOTE_LATENCY as usize;
    }
    total += NOTE_LATENCY;
    if wrap.is_none() {
        total += (opts.tail_seconds * OUTPUT_RATE_HZ) as u64;
    }
    clock_until(&mut s, total);
    let overrun = s.reg_read(reg::STATUS) & reg::STATUS_MEM_OVERRUN != 0;
    Ok(Rendered {
        frames: std::mem::take(&mut s.captured),
        overrun,
        wrap,
    })
}

/// Clock the model until it has put out this many frames.
fn clock_until(s: &mut Sircas, frames: u64) {
    while (s.captured.len() as u64) < frames {
        for _ in 0..CLKI_PER_FRAME {
            s.clock();
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Assembly export
// ---------------------------------------------------------------------------------------------

/// Export an image as SIRC assembly data that a program links and copies into the device.
///
/// The output has two blobs of 16-bit words, written with `.DQ` so each slot holds two
/// consecutive words, and a third, one-word table:
///
/// * `:erence_image`: a word count `n`, then the `n` words of audio memory to copy to the
///   device window from offset `0x8000`.
/// * `:erence_regs`: a count `n`, then `n` pairs of (register offset, value) to write to the
///   device in order.
/// * `:erence_done_mask`: the `SEQ_DONE` bits that are set when the song has played to its end:
///   one for each channel that has a sequence. It is 0 if the song loops, which never ends.
#[must_use]
pub fn export_asm(song: &Song, image: &Image) -> String {
    let mut s = String::new();
    let _ = writeln!(s, "{EXPORT_HEADER}");
    let _ = writeln!(s, ";; Song: {}", song.title);
    let _ = writeln!(
        s,
        ";; {} ticks of {} samples ({:.2} ms), {} rows of {} ticks, {} audio memory bytes used",
        song.row_count() as u32 * u32::from(song.speed),
        song.tick,
        song.tick_ms(),
        song.row_count(),
        song.speed,
        image.usage.total()
    );
    let _ = writeln!(
        s,
        ";; Both tables are 16-bit words packed two to a .DQ slot, so they are copied as\n;; consecutive words. Audio memory is {OUTPUT_RATE_HZ:.3} Hz output, window at offset 0x8000."
    );
    let _ = writeln!(s, ";\n;; Audio memory image");
    let _ = writeln!(s, ":erence_image");
    dq_table(&mut s, image.words.len() as u16, &image.words);
    let flat: Vec<u16> = image.regs.iter().flat_map(|(r, v)| [*r, *v]).collect();
    let _ = writeln!(s, ";\n;; Register setup: (offset, value) pairs, in order");
    let _ = writeln!(s, ":erence_regs");
    dq_table(&mut s, image.regs.len() as u16, &flat);
    let _ = writeln!(
        s,
        ";\n;; SEQ_DONE bits set once the song has played to its end (0: it loops and never ends)"
    );
    let _ = writeln!(s, ":erence_done_mask");
    let _ = writeln!(s, ".DQ #0x{:04X}0000", done_mask(song, image));
    s
}

/// The `SEQ_DONE` bits of the channels with a sequence, or 0 for a song that loops.
#[must_use]
pub fn done_mask(song: &Song, image: &Image) -> u16 {
    if song.loop_to.is_some() {
        return 0;
    }
    image
        .seq_pc
        .iter()
        .enumerate()
        .filter(|(_, pc)| pc.is_some())
        .fold(0, |mask, (c, _)| mask | 1 << c)
}

fn dq_table(s: &mut String, count: u16, words: &[u16]) {
    let mut all = Vec::with_capacity(words.len() + 1);
    all.push(count);
    all.extend_from_slice(words);
    if all.len() % 2 == 1 {
        all.push(0);
    }
    for pair in all.chunks(2) {
        let _ = writeln!(s, ".DQ #0x{:04X}{:04X}", pair[0], pair[1]);
    }
}

/// Description of a song's memory use, for display.
#[must_use]
pub fn describe_usage(u: &Usage) -> String {
    format!(
        "{} / {} bytes (instr {}, pitch {}, samples {}, seq {})",
        u.total(),
        MEMORY_BYTES,
        u.instruments,
        u.pitch_tables,
        u.samples,
        u.sequences.iter().sum::<usize>()
    )
}

/// Helper for sample-source instruments: bytes used.
#[must_use]
pub fn sample_bytes(song: &Song) -> usize {
    song.instruments.iter().map(|i| i.pcm().len()).sum()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::song::{Cell, Instrument, NoteCell, Position, Source, WaveKind};

    fn note(n: u8) -> Cell {
        Cell {
            note: NoteCell::On(n),
            ..Cell::default()
        }
    }

    fn small_song() -> Song {
        let mut s = Song::default();
        s.patterns[0].truncate(8);
        s.instruments = vec![Instrument::wave("Sine", WaveKind::Sine)];
        s
    }

    #[test]
    fn empty_channels_get_no_sequence() {
        let mut s = small_song();
        s.patterns[0][0][0] = note(39);
        let img = compile(&s, [false; CHANNELS]).unwrap();
        assert!(img.seq_pc[0].is_some());
        assert!(img.seq_pc[1..].iter().all(Option::is_none));
    }

    #[test]
    fn column_compiles_to_instructions_with_merged_waits() {
        let mut s = small_song();
        s.speed = 6;
        s.loop_to = None;
        s.patterns[0][0][0] = note(39);
        s.patterns[0][3][0].note = NoteCell::Off;
        let prog = compile_channel(&s, 0).unwrap();
        assert_eq!(
            prog,
            vec![
                isa::inst(0),
                isa::fine(0),
                isa::note(39),
                isa::wait(18), // rows 0..2
                isa::stop(),
                isa::wait(30), // rows 3..7
                isa::end(0),
            ]
        );
    }

    #[test]
    fn long_waits_are_split() {
        let mut s = small_song();
        s.patterns[0] = vec![[Cell::default(); CHANNELS]; 4];
        s.patterns[0][0][0] = note(10);
        s.speed = 5000;
        s.loop_to = None;
        let prog = compile_channel(&s, 0).unwrap();
        assert_eq!(
            prog[3..],
            [
                isa::wait(8191),
                isa::wait(8191),
                isa::wait(3618),
                isa::end(0)
            ]
        );
    }

    #[test]
    fn looping_jumps_back_and_restates_instrument() {
        let mut s = small_song();
        s.loop_to = Some(Position { entry: 0, row: 2 });
        s.patterns[0][0][0] = note(10);
        s.patterns[0][2][0] = note(20);
        let prog = compile_channel(&s, 0).unwrap();
        // inst fine note | wait | inst fine note wait goto
        let goto = *prog.last().unwrap();
        assert_eq!(goto >> 13, 5);
        // the loop label is the explicit INST before the second note
        let label = prog.iter().rposition(|w| *w == isa::inst(0)).unwrap();
        let disp = (goto & 0x1FFF) as i16;
        let disp = (disp << 3) >> 3;
        assert_eq!(label as i64, prog.len() as i64 + i64::from(disp));
    }

    #[test]
    fn unknown_instrument_is_an_error() {
        let mut s = small_song();
        s.patterns[0][0][0] = Cell {
            note: NoteCell::On(10),
            inst: Some(9),
            fine: None,
        };
        assert!(compile(&s, [false; CHANNELS]).is_err());
    }

    #[test]
    fn a_note_needs_an_instrument_even_when_it_names_none() {
        let mut s = small_song();
        s.instruments.clear();
        s.patterns[0][0][0] = Cell {
            note: NoteCell::On(10),
            inst: None,
            fine: None,
        };
        let error = compile(&s, [false; CHANNELS]).unwrap_err();
        assert!(error.contains("instrument 00"), "{error}");
    }

    #[test]
    fn identical_pitch_tables_are_shared() {
        let mut s = small_song();
        s.instruments.push(Instrument::wave("Saw", WaveKind::Saw));
        s.patterns[0][0][0] = note(10);
        s.patterns[0][1][0] = Cell {
            inst: Some(1),
            ..note(10)
        };
        let img = compile(&s, [false; CHANNELS]).unwrap();
        assert_eq!(img.usage.pitch_tables, 48);
    }

    #[test]
    fn full_memory_is_reported() {
        let mut s = small_song();
        if let Source::Wave { len, .. } = &mut s.instruments[0].source {
            *len = 40000;
        }
        let mut second = s.instruments[0].clone();
        second.name = "b".into();
        s.instruments.push(second);
        s.patterns[0][0][0] = note(10);
        s.patterns[0][1][0] = Cell {
            inst: Some(1),
            ..note(10)
        };
        assert!(compile(&s, [false; CHANNELS]).unwrap_err().contains("full"));
    }

    #[test]
    fn rendered_song_makes_the_expected_pitch() {
        let mut s = small_song();
        s.master_vol = 255;
        s.channels[0].volume = 255;
        s.loop_to = None;
        s.patterns[0][0][0] = note(39 + 12); // C5, 523.25 Hz
        s.speed = 20;
        let r = render(&s, &RenderOpts::default(), false).unwrap();
        assert!(!r.overrun);
        // Count zero crossings between 50 ms and 450 ms (the first tick delays the note).
        let (a, b) = (
            (OUTPUT_RATE_HZ * 0.05) as usize,
            (OUTPUT_RATE_HZ * 0.45) as usize,
        );
        let left: Vec<i16> = r.frames[a..b].iter().map(|f| f.0).collect();
        assert!(left.iter().any(|v| v.abs() > 1000), "silent");
        let crossings = left.windows(2).filter(|w| w[0] <= 0 && w[1] > 0).count();
        let hz = crossings as f64 / 0.4;
        assert!((hz - 523.25).abs() < 8.0, "pitch {hz}");
    }

    /// One row of one tick, with a note on it.
    fn one_row_song() -> Song {
        let mut s = small_song();
        s.master_vol = 255;
        s.channels[0].volume = 255;
        s.patterns[0].truncate(1);
        s.patterns[0][0][0] = note(39);
        s.speed = 1;
        s
    }

    fn no_tail() -> RenderOpts {
        RenderOpts {
            tail_seconds: 0.0,
            ..RenderOpts::default()
        }
    }

    #[test]
    fn the_last_row_is_heard_with_no_tail() {
        let mut s = one_row_song();
        s.loop_to = None;
        let r = render(&s, &no_tail(), false).unwrap();
        assert_eq!(
            r.frames.len(),
            2 * usize::from(s.tick) + NOTE_LATENCY as usize
        );
        assert!(r.frames.iter().any(|f| f.0 != 0), "silent");
    }

    #[test]
    fn a_note_is_heard_at_the_shortest_tick() {
        for loop_row in [None, Some(0)] {
            let mut s = one_row_song();
            s.instruments = vec![Instrument::wave("Sq", WaveKind::Square)];
            s.tick = 1;
            s.loop_to = loop_row.map(|row| Position { entry: 0, row });
            let opts = RenderOpts {
                loops: 1,
                ..no_tail()
            };
            let r = render(&s, &opts, false).unwrap();
            assert!(r.frames.iter().any(|f| f.0 != 0), "silent, {loop_row:?}");
        }
    }

    #[test]
    fn a_loop_row_past_the_end_is_an_error() {
        let mut s = one_row_song();
        s.loop_to = Some(Position { entry: 0, row: 1 });
        let error = compile(&s, [false; CHANNELS]).unwrap_err();
        assert!(error.contains("loop row 001"), "{error}");
    }

    #[test]
    fn the_wrap_range_is_the_end_of_the_frames() {
        let mut s = one_row_song();
        s.loop_to = Some(Position { entry: 0, row: 0 });
        let r = render(&s, &RenderOpts::default(), true).unwrap();
        let (start, end) = r.wrap.unwrap();
        assert_eq!(end, r.frames.len());
        assert_eq!(end - start, usize::from(s.tick));
    }

    #[test]
    fn the_tail_of_a_loop_starts_no_new_notes() {
        let mut s = small_song();
        s.master_vol = 255;
        s.channels[0].volume = 255;
        s.speed = 4;
        s.patterns[0].truncate(2);
        s.patterns[0][0][0] = note(39);
        s.patterns[0][1][0] = Cell {
            note: NoteCell::Off,
            ..Cell::default()
        };
        s.loop_to = Some(Position { entry: 0, row: 0 });
        let opts = RenderOpts {
            loops: 1,
            tail_seconds: 2.0,
            ..RenderOpts::default()
        };
        let r = render(&s, &opts, false).unwrap();
        let rows_end = usize::from(s.tick) * (1 + 2 * 4);
        assert!(r.frames[..rows_end].iter().any(|f| f.0 != 0), "silent");
        // Long after the release has finished.
        let late = rows_end + (OUTPUT_RATE_HZ * 1.5) as usize;
        assert!(r.frames[late..].iter().all(|f| *f == (0, 0)));
    }

    #[test]
    fn export_has_both_tables_and_round_trips_words() {
        let mut s = small_song();
        s.patterns[0][0][0] = note(39);
        let img = compile(&s, [false; CHANNELS]).unwrap();
        let asm = export_asm(&s, &img);
        assert!(asm.contains(":erence_image"));
        assert!(asm.contains(":erence_regs"));
        // Parse the .DQ slots back and compare.
        let mut words = Vec::new();
        let mut tables = Vec::new();
        let mut cur: Option<Vec<u16>> = None;
        for line in asm.lines() {
            if line.starts_with(':') {
                if let Some(c) = cur.take() {
                    tables.push(c);
                }
                cur = Some(Vec::new());
            } else if let Some(v) = line.strip_prefix(".DQ #0x") {
                let v = u32::from_str_radix(v, 16).unwrap();
                cur.as_mut().unwrap().extend([(v >> 16) as u16, v as u16]);
            }
        }
        tables.push(cur.unwrap());
        let image_table = &tables[0];
        assert_eq!(usize::from(image_table[0]), img.words.len());
        words.extend_from_slice(&image_table[1..=img.words.len()]);
        assert_eq!(words, img.words);
        let regs_table = &tables[1];
        assert_eq!(usize::from(regs_table[0]), img.regs.len());
        assert_eq!(regs_table[1], img.regs[0].0);
        assert_eq!(regs_table[2], img.regs[0].1);
    }

    #[test]
    fn the_done_mask_names_the_channels_with_a_sequence_and_is_zero_for_a_loop() {
        let mut s = small_song();
        s.patterns[0][0][0] = note(39);
        s.patterns[0][0][2] = note(41);
        s.loop_to = None;
        let img = compile(&s, [false; CHANNELS]).unwrap();
        assert_eq!(done_mask(&s, &img), 0b101);
        let asm = export_asm(&s, &img);
        assert!(asm.contains(":erence_done_mask\n.DQ #0x00050000"), "{asm}");
        s.loop_to = Some(Position { entry: 0, row: 0 });
        let img = compile(&s, [false; CHANNELS]).unwrap();
        assert_eq!(done_mask(&s, &img), 0);
    }

    #[test]
    fn only_used_instruments_take_sample_memory() {
        let mut song = Song::default();
        let empty = compile(&song, [false; CHANNELS]).unwrap();
        assert_eq!(empty.usage.total(), song.instruments.len() * 16);
        // The kick, by number: the ones before it keep their places.
        song.patterns[0][0][0] = Cell {
            note: NoteCell::On(39),
            inst: Some(3),
            fine: None,
        };
        let one = compile(&song, [false; CHANNELS]).unwrap();
        assert_eq!(one.usage.samples, song.instruments[3].pcm().len());
        assert_eq!(one.words[..24], [0; 24]);
        let all = compile_with_all_instruments(&song, [false; CHANNELS]).unwrap();
        assert!(all.usage.samples > one.usage.samples);
    }

    #[test]
    fn a_drum_plays_once_and_again_when_retriggered() {
        let mut song = Song {
            instruments: vec![Instrument::wave("Hat", WaveKind::Hat)],
            loop_to: None,
            ..Song::default()
        };
        for row in [0, 16] {
            song.patterns[0][row][0] = Cell {
                note: NoteCell::On(39),
                inst: Some(0),
                fine: None,
            };
        }
        let out = render(&song, &RenderOpts::default(), false).unwrap().frames;
        let per_row = usize::from(song.speed) * usize::from(song.tick);
        let loud = |from: usize, to: usize| out[from..to].iter().any(|f| f.0.unsigned_abs() > 100);
        // A 50 ms hit, then silence until the next note, a row being 75 ms.
        assert!(loud(0, per_row));
        assert!(!loud(per_row, 15 * per_row));
        assert!(loud(16 * per_row, 17 * per_row));
    }
}
