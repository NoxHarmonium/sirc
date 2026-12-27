//! What plays while editing: the chip model, clocked as the sound is needed.
//!
//! There are two ways to drive it. [`Preview`] is ERENCE's own sequencer: it reads the song row by
//! row and writes each note to the voice, so it starts at once and can follow the song as it is.
//! [`ChipPlayback`] loads the compiled song and lets the chip's sequencers play it, which is what a
//! program hears, to the sample. The first is for working on a song, the second for checking it
//! before it is exported.
//!
//! The preview also takes edits while it plays. Notes, rows, tempo and the loop are read as each
//! row comes round. A change to what the chip holds (levels, pans, the filter, instruments) is made
//! with the output faded out for a moment, so that it does not click.

use sirc_umf::compile::{self, NOTE_LATENCY};
use sirc_umf::core::{reg, Policy, Sircas};
use sirc_umf::song::{NoteCell, Row, Song, CHANNELS, FINE_MAX, FINE_MIN};
use sirc_umf::{CLKI_PER_FRAME, OUTPUT_RATE_HZ};

/// A row put into or taken out of the song, at this index.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowMove {
    Inserted(usize),
    Deleted(usize),
}

impl RowMove {
    /// Where the row to be played next is after this change, so that the music carries on.
    #[must_use]
    pub fn moved(self, next: usize) -> usize {
        match self {
            // A row put in just before the one to play next is played.
            Self::Inserted(at) => next + usize::from(at < next),
            Self::Deleted(at) => next - usize::from(at < next),
        }
    }

    /// Where `row` is after this change, or the row before it if it was the one taken out.
    #[must_use]
    pub fn kept(self, row: usize) -> usize {
        self.moved(row + 1).saturating_sub(1)
    }
}

/// Where a row is after all of `moves`.
#[must_use]
pub fn kept(row: usize, moves: &[RowMove]) -> usize {
    moves.iter().fold(row, |row, m| m.kept(row))
}

/// Something that makes the chip's samples, a stretch at a time.
pub trait SampleSource: Send {
    /// Appends up to `frames` stereo samples to `out`. Fewer than that means there are no more.
    fn generate(&mut self, out: &mut Vec<(i16, i16)>, frames: usize);
    /// Whether the chip has missed a deadline, which a program would hear.
    fn overrun(&self) -> bool {
        false
    }
    /// Takes the song as it now is, if this source can change while it plays. `moves` are the
    /// rows put in and taken out since the last time, in order.
    fn update(&mut self, _song: &Song, _mute: [bool; CHANNELS], _moves: &[RowMove]) {}
    /// The rows started since this was last asked, each with the sample it started at.
    fn take_rows(&mut self) -> Vec<(u64, usize)> {
        Vec::new()
    }
}

/// Which row is heard at which sample.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RowClock {
    /// Samples before the first row: the sequencer's first tick is one tick after the start.
    lead: u64,
    row_frames: u64,
    start: usize,
    rows: usize,
    loop_row: Option<usize>,
}

impl RowClock {
    #[must_use]
    pub fn new(song: &Song, start: usize) -> Self {
        Self {
            lead: u64::from(song.tick),
            row_frames: u64::from(song.speed) * u64::from(song.tick),
            start,
            rows: song.row_count(),
            loop_row: song.loop_row().filter(|&l| l < song.row_count()),
        }
    }

    /// The row `count` rows after playing started, or `None` if the song has ended by then.
    #[must_use]
    pub fn nth(&self, count: u64) -> Option<usize> {
        let straight = self.start as u64 + count;
        if straight < self.rows as u64 {
            return Some(straight as usize);
        }
        let l = self.loop_row?;
        Some(l + ((straight - self.rows as u64) % (self.rows - l) as u64) as usize)
    }

    /// The row being played at sample `frame`.
    #[must_use]
    pub fn row_at(&self, frame: u64) -> Option<usize> {
        self.nth(frame.saturating_sub(self.lead) / self.row_frames)
    }

    /// Samples after which a song that does not loop has played its last row.
    fn rows_end(&self) -> u64 {
        self.lead + (self.rows - self.start) as u64 * self.row_frames + NOTE_LATENCY
    }
}

/// The chip with its output being kept, and the samples counted.
struct Chip {
    core: Sircas,
    made: u64,
    /// Where to stop: `None` for a song that loops.
    end: Option<u64>,
}

impl Chip {
    fn new(end: Option<u64>) -> Self {
        let mut core = Sircas::new(Policy::default());
        core.set_streaming(true);
        Self { core, made: 0, end }
    }

    fn ended(&self) -> bool {
        self.end.is_some_and(|end| self.made >= end)
    }

    /// A chip as it comes, going on from the same count of samples.
    fn restart(&mut self) {
        let (made, end) = (self.made, self.end);
        *self = Self {
            made,
            ..Self::new(end)
        };
    }

    /// The first clock of a sample period, in which the chip does its boundary work.
    fn begin_period(&mut self) {
        self.core.clock();
    }

    /// The rest of the period, and the sample it made: the first period of all makes none.
    fn end_period(&mut self, out: &mut Vec<(i16, i16)>) {
        for _ in 1..CLKI_PER_FRAME {
            self.core.clock();
        }
        for frame in self.core.drain_output() {
            out.push(frame);
            self.made += 1;
        }
    }
}

/// Samples taken to fade the output out, and again to fade it in: 3 ms.
const FADE: u16 = 96;

/// What a song puts on the chip for the preview.
#[derive(PartialEq, Eq)]
struct Loaded {
    words: Vec<u16>,
    /// Where the sequences start. The preview does not play them, so only the words before this
    /// (the instruments, pitch tables and samples) matter to it.
    data: usize,
    /// Everything the compiled song sets up, except what starts the chip's own sequencers.
    regs: Vec<(u16, u16)>,
}

impl Loaded {
    fn new(song: &Song, mute: [bool; CHANNELS]) -> Result<Self, String> {
        let image = compile::compile_with_all_instruments(song, mute)?;
        let data = image
            .seq_pc
            .iter()
            .flatten()
            .map(|&pc| usize::from(pc - image.instr_base))
            .min()
            .unwrap_or(image.words.len());
        let regs = image
            .regs
            .iter()
            .filter(|&&(register, _)| {
                register != reg::SEQ_PERIOD
                    && (0..CHANNELS).all(|c| register != reg::ch(c, reg::CH_SEQ_PC))
            })
            .map(|&(register, value)| {
                let control = (0..CHANNELS).any(|c| register == reg::ch(c, reg::CH_CONTROL));
                let off = if control { reg::CONTROL_SEQ_EN } else { 0 };
                (register, value & !off)
            })
            .collect();
        Ok(Self {
            words: image.words,
            data,
            regs,
        })
    }

    fn same_data(&self, other: &Self) -> bool {
        self.words[..self.data] == other.words[..other.data]
    }

    fn same(&self, other: &Self) -> bool {
        self.same_data(other) && self.regs == other.regs
    }

    fn load_into(&self, core: &mut Sircas) {
        for (i, w) in self.words.iter().enumerate() {
            core.set_ram_word(i, *w);
        }
        for &(register, value) in &self.regs {
            core.reg_write(register, value);
        }
    }
}

/// The instrument and fine pitch in effect at each row, carried down from the cells above as the
/// compiler carries them.
fn voices(song: &Song) -> Vec<[(u8, i16); CHANNELS]> {
    let mut now = [(0u8, 0i16); CHANNELS];
    song.rows()
        .map(|row| {
            for (voice, cell) in now.iter_mut().zip(row) {
                voice.0 = cell.inst.unwrap_or(voice.0);
                voice.1 = cell.fine.map_or(voice.1, |f| f.clamp(FINE_MIN, FINE_MAX));
            }
            now
        })
        .collect()
}

/// ERENCE's sequencer: notes written to the voices as each row comes round.
pub struct Preview {
    chip: Chip,
    /// The song's rows as they are played, and where they loop back to.
    rows: Vec<Row>,
    loop_row: Option<usize>,
    song: Song,
    voices: Vec<[(u8, i16); CHANNELS]>,
    /// What is on the chip, and what is to replace it once the output has faded out.
    loaded: Loaded,
    pending: Option<Loaded>,
    /// How far the output is faded in, out of [`FADE`].
    gain: u16,
    /// The row to play next, before any loop: it may be past the last one.
    upcoming: usize,
    /// Row changes from songs that did not compile, not yet followed.
    unfollowed: Vec<RowMove>,
    /// Sample periods run, and the one the next row starts at.
    period: u64,
    next: u64,
    started: Vec<(u64, usize)>,
}

impl Preview {
    /// Plays `song` from row `start`.
    ///
    /// # Errors
    /// Returns the compile error if the song cannot be compiled.
    pub fn new(song: Song, start: usize, mute: [bool; CHANNELS]) -> Result<Self, String> {
        let loaded = Loaded::new(&song, mute)?;
        let mut chip = Chip::new(None);
        loaded.load_into(&mut chip.core);
        Ok(Self {
            chip,
            next: u64::from(song.tick),
            voices: voices(&song),
            rows: song.rows().copied().collect(),
            loop_row: song.loop_row(),
            song,
            loaded,
            pending: None,
            gain: FADE,
            upcoming: start,
            unfollowed: Vec::new(),
            period: 0,
            // Until the first row starts, it is the one to show.
            started: vec![(0, start)],
        })
    }

    /// The row to start after the last one, in the song as it is now.
    fn next_row(&self) -> Option<usize> {
        if self.upcoming < self.rows.len() {
            return Some(self.upcoming);
        }
        self.loop_row.filter(|&l| l < self.rows.len())
    }

    /// Starts the row that is due, or sets the end if the song has no more.
    fn start_row(&mut self) {
        self.next += u64::from(self.song.speed) * u64::from(self.song.tick);
        let Some(row) = self.next_row() else {
            let tail = compile::RenderOpts::default().tail_seconds * OUTPUT_RATE_HZ;
            // Counted in samples, which a restarted chip makes fewer of than there are periods.
            let end = self.chip.made + 1 + NOTE_LATENCY + tail as u64;
            self.chip.end.get_or_insert(end);
            return;
        };
        // Rows may have been added since the end was set.
        self.chip.end = None;
        self.upcoming = row + 1;
        // Marked where it is in the editor, which may be ahead of the song being played.
        let shown = kept(row, &self.unfollowed);
        self.started.push((self.chip.made, shown));
        let cells = self.rows[row].iter().zip(&self.voices[row]);
        for (c, (cell, &(inst, fine))) in cells.enumerate() {
            let core = &mut self.chip.core;
            match cell.note {
                NoteCell::None => {}
                NoteCell::Off => core.reg_write(reg::ch(c, reg::CH_COMMAND), 0),
                NoteCell::On(note) => {
                    core.reg_write(reg::ch(c, reg::CH_INSTR), u16::from(inst));
                    core.reg_write(reg::ch(c, reg::CH_FINE), fine as u16 & 0x1FFF);
                    core.reg_write(reg::ch(c, reg::CH_COMMAND), 0x8000 | u16::from(note));
                }
            }
        }
    }

    /// Puts the pending change on the chip. New instruments or samples need a chip that is not in
    /// the middle of playing the old ones, so notes being held are dropped.
    fn apply(&mut self) {
        let Some(new) = self.pending.take() else {
            return;
        };
        if new.same_data(&self.loaded) {
            for write in &new.regs {
                if !self.loaded.regs.contains(write) {
                    self.chip.core.reg_write(write.0, write.1);
                }
            }
        } else {
            self.chip.restart();
            new.load_into(&mut self.chip.core);
        }
        self.loaded = new;
    }
}

impl SampleSource for Preview {
    fn generate(&mut self, out: &mut Vec<(i16, i16)>, frames: usize) {
        let wanted = out.len() + frames;
        while out.len() < wanted && !self.chip.ended() {
            let (period, due) = (self.period, self.next);
            let before = out.len();
            // A row is started just after the chip's work at the start of its period.
            self.chip.begin_period();
            if period >= due {
                self.start_row();
            }
            self.chip.end_period(out);
            self.period += 1;
            for frame in &mut out[before..] {
                if self.pending.is_some() {
                    self.gain = self.gain.saturating_sub(1);
                } else {
                    self.gain = (self.gain + 1).min(FADE);
                }
                let level = |v: i16| (i32::from(v) * i32::from(self.gain) / i32::from(FADE)) as i16;
                *frame = (level(frame.0), level(frame.1));
            }
            if self.gain == 0 {
                self.apply();
            }
        }
    }

    fn update(&mut self, song: &Song, mute: [bool; CHANNELS], moves: &[RowMove]) {
        self.unfollowed.extend_from_slice(moves);
        // Markers already taken are the caller's to move.
        for (_, row) in &mut self.started {
            *row = kept(*row, moves);
        }
        // A song that does not compile is left alone: the editor says why.
        let Ok(loaded) = Loaded::new(song, mute) else {
            return;
        };
        for m in self.unfollowed.drain(..) {
            self.upcoming = m.moved(self.upcoming);
        }
        self.pending = (!loaded.same(&self.loaded)).then_some(loaded);
        self.voices = voices(song);
        self.rows = song.rows().copied().collect();
        self.loop_row = song.loop_row();
        self.song = song.clone();
        // There may be more to play now than when the end was set.
        if self.next_row().is_some() {
            self.chip.end = None;
        }
    }

    fn take_rows(&mut self) -> Vec<(u64, usize)> {
        std::mem::take(&mut self.started)
    }
}

/// The compiled song, played by the chip's sequencers.
pub struct ChipPlayback {
    chip: Chip,
    clock: RowClock,
    row: Option<usize>,
    started: Vec<(u64, usize)>,
}

impl ChipPlayback {
    /// Plays `song` from its first row, as a program that loaded its export would hear it. A song
    /// that does not loop ends `tail_seconds` after its last row.
    ///
    /// # Errors
    /// Returns the compile error if the song cannot be compiled.
    pub fn new(song: &Song, mute: [bool; CHANNELS], tail_seconds: f64) -> Result<Self, String> {
        let image = compile::compile(song, mute)?;
        let clock = RowClock::new(song, 0);
        let end = song
            .loop_to
            .is_none()
            .then(|| clock.rows_end() + (tail_seconds * OUTPUT_RATE_HZ) as u64);
        let mut chip = Chip::new(end);
        image.load_into(&mut chip.core);
        Ok(Self {
            chip,
            clock,
            row: None,
            started: Vec::new(),
        })
    }
}

impl SampleSource for ChipPlayback {
    fn generate(&mut self, out: &mut Vec<(i16, i16)>, frames: usize) {
        let wanted = out.len() + frames;
        while out.len() < wanted && !self.chip.ended() {
            let row = self.clock.row_at(self.chip.made);
            if row.is_some() && row != self.row {
                self.row = row;
                self.started.extend(row.map(|r| (self.chip.made, r)));
            }
            self.chip.begin_period();
            self.chip.end_period(out);
        }
    }

    fn overrun(&self) -> bool {
        self.chip.core.reg_read(reg::STATUS) & reg::STATUS_MEM_OVERRUN != 0
    }

    fn take_rows(&mut self) -> Vec<(u64, usize)> {
        std::mem::take(&mut self.started)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sirc_umf::compile::{render, RenderOpts};
    use sirc_umf::song::Position;

    const DEMO: &str = include_str!("../../../../examples/erence/demo.erence");

    fn demo() -> Song {
        Song::from_text(DEMO, None).unwrap().0
    }

    /// Everything a source makes, up to `limit`, taken in uneven stretches.
    fn drain(source: &mut dyn SampleSource, limit: usize) -> Vec<(i16, i16)> {
        let mut out = Vec::new();
        while out.len() < limit {
            let before = out.len();
            source.generate(&mut out, 977.min(limit - before));
            if out.len() == before {
                break;
            }
        }
        out
    }

    #[test]
    fn chip_playback_is_the_render_to_the_sample() {
        let want = render(&demo(), &RenderOpts::default(), false)
            .unwrap()
            .frames;
        let mut source = ChipPlayback::new(&demo(), [false; CHANNELS], 1.5).unwrap();
        assert_eq!(drain(&mut source, usize::MAX), want);
        assert!(!source.overrun());
    }

    /// The preview writes its notes without the sequencer's instruction fetches, so it is not the
    /// render sample for sample, but it has to be the same music.
    #[test]
    fn the_preview_sounds_like_the_render_and_is_as_long() {
        let want = render(&demo(), &RenderOpts::default(), false)
            .unwrap()
            .frames;
        let mut source = Preview::new(demo(), 0, [false; CHANNELS]).unwrap();
        let got = drain(&mut source, usize::MAX);
        assert_eq!(got.len(), want.len());
        for side in [|f: &(i16, i16)| f.0, |f: &(i16, i16)| f.1] {
            let level = |v: &[(i16, i16)]| {
                v.iter()
                    .map(|f| f64::from(side(f)).powi(2))
                    .sum::<f64>()
                    .sqrt()
            };
            let dot: f64 = got
                .iter()
                .zip(&want)
                .map(|(a, b)| f64::from(side(a)) * f64::from(side(b)))
                .sum();
            let correlation = dot / (level(&got) * level(&want));
            assert!(correlation > 0.99, "{correlation}");
            let ratio = level(&got) / level(&want);
            assert!((0.98..1.02).contains(&ratio), "{ratio}");
        }
    }

    #[test]
    fn a_looping_preview_goes_on_and_repeats_its_notes() {
        let mut song = demo();
        song.loop_to = Some(Position { entry: 0, row: 0 });
        let pass = song.pass_frames() as usize;
        let mut source = Preview::new(song, 0, [false; CHANNELS]).unwrap();
        let got = drain(&mut source, pass * 4);
        assert_eq!(got.len(), pass * 4);
        let loud = |v: &[(i16, i16)]| v.iter().any(|f| f.0.unsigned_abs() > 3000);
        assert!(loud(&got[pass * 3..]), "still playing in the fourth pass");
    }

    #[test]
    fn a_preview_from_a_row_starts_with_what_that_row_plays() {
        let mut song = demo();
        // Silence but for one note, part way down, on an instrument chosen above it.
        song.patterns[0] = vec![[sirc_umf::song::Cell::default(); CHANNELS]; 16];
        song.patterns[0][0][0].inst = Some(1);
        song.patterns[0][8][0].note = NoteCell::On(39);
        let mut source = Preview::new(song, 8, [false; CHANNELS]).unwrap();
        assert_eq!(source.voices[8][0].0, 1);
        let got = drain(&mut source, 2000);
        assert!(got.iter().any(|f| f.0.unsigned_abs() > 1000));
    }

    /// Four rows of 1,000 samples, looping, with a note held from the first.
    fn held_note() -> Song {
        let mut song = Song::default();
        song.patterns[0] = vec![[sirc_umf::song::Cell::default(); CHANNELS]; 4];
        song.tick = 500;
        song.speed = 2;
        song.loop_to = Some(Position { entry: 0, row: 0 });
        song.patterns[0][0][0].note = NoteCell::On(39);
        song.patterns[0][0][0].inst = Some(0);
        song
    }

    fn play(source: &mut Preview, frames: usize) -> Vec<(i16, i16)> {
        let mut out = Vec::new();
        source.generate(&mut out, frames);
        out
    }

    fn peak(samples: &[(i16, i16)]) -> u16 {
        samples
            .iter()
            .map(|f| f.0.unsigned_abs())
            .max()
            .unwrap_or(0)
    }

    /// The biggest step from one sample to the next, which is what a click is.
    fn step(samples: &[(i16, i16)]) -> i32 {
        samples
            .windows(2)
            .map(|w| (i32::from(w[1].0) - i32::from(w[0].0)).abs())
            .max()
            .unwrap_or(0)
    }

    #[test]
    fn a_note_added_while_playing_is_heard_when_its_row_comes_round() {
        let mut song = held_note();
        song.patterns[0][0][0].note = NoteCell::None;
        let mut source = Preview::new(song.clone(), 0, [false; CHANNELS]).unwrap();
        assert_eq!(peak(&play(&mut source, 1500)), 0);
        song.patterns[0][3][0].note = NoteCell::On(39);
        source.update(&song, [false; CHANNELS], &[]);
        assert!(source.pending.is_none(), "nothing on the chip changes");
        assert_eq!(peak(&play(&mut source, 1900)), 0, "not before row 3");
        assert!(peak(&play(&mut source, 1000)) > 1000);
    }

    #[test]
    fn muting_while_playing_fades_without_a_click_and_keeps_the_note_held() {
        let song = held_note();
        let mut source = Preview::new(song.clone(), 0, [false; CHANNELS]).unwrap();
        let before = play(&mut source, 2000);
        let mut mute = [false; CHANNELS];
        mute[0] = true;
        source.update(&song, mute, &[]);
        let muted = play(&mut source, 700);
        assert!(peak(&muted[400..]) < peak(&before) / 20);
        source.update(&song, [false; CHANNELS], &[]);
        let back = play(&mut source, 700);
        assert!(peak(&back[400..]) > peak(&before) / 2, "still held");
        let all = [before.clone(), muted, back].concat();
        // No step is much bigger than the waveform's own.
        assert!(step(&all) <= step(&before[1000..]) * 2, "{}", step(&all));
    }

    #[test]
    fn a_changed_instrument_is_loaded_while_the_output_is_faded_out() {
        let mut song = held_note();
        let mut source = Preview::new(song.clone(), 0, [false; CHANNELS]).unwrap();
        let before = play(&mut source, 2000);
        song.instruments[0].adsr[2] = 3;
        source.update(&song, [false; CHANNELS], &[]);
        let fade = play(&mut source, usize::from(FADE));
        assert_eq!(fade.last(), Some(&(0, 0)));
        assert!(source.pending.is_none(), "it is on the chip");
        // The held note was dropped; it sounds again when its row comes round.
        let after = play(&mut source, 4000);
        assert!(peak(&after) > 100);
        assert!(step(&[before.clone(), fade, after].concat()) <= step(&before[1000..]) * 2);
    }

    #[test]
    fn rows_length_tempo_and_loop_are_followed_while_playing() {
        let mut song = held_note();
        song.loop_to = None;
        let mut source = Preview::new(song.clone(), 0, [false; CHANNELS]).unwrap();
        play(&mut source, 3600);
        // On the last row: add two, and halve their length.
        song.patterns[0].extend([[sirc_umf::song::Cell::default(); CHANNELS]; 2]);
        song.tick = 250;
        source.update(&song, [false; CHANNELS], &[]);
        play(&mut source, 1500);
        let rows: Vec<_> = source.take_rows().into_iter().map(|(_, r)| r).collect();
        assert_eq!(rows, [0, 0, 1, 2, 3, 4, 5]);
        // Then make it loop, before it has ended.
        song.loop_to = Some(Position { entry: 0, row: 4 });
        source.update(&song, [false; CHANNELS], &[]);
        play(&mut source, 3000);
        let rows: Vec<_> = source.take_rows().into_iter().map(|(_, r)| r).collect();
        assert!(rows.len() >= 5 && rows.iter().all(|&r| r >= 4), "{rows:?}");
        assert!(!source.chip.ended());
    }

    /// The rows started while `frames` more samples are made.
    fn rows_in(source: &mut Preview, frames: usize) -> Vec<usize> {
        play(source, frames);
        source.take_rows().into_iter().map(|(_, r)| r).collect()
    }

    #[test]
    fn rows_put_in_or_taken_out_behind_the_playhead_neither_repeat_nor_skip() {
        let empty = [sirc_umf::song::Cell::default(); CHANNELS];
        let mut song = held_note();
        song.patterns[0] = vec![empty; 8];
        let mut source = Preview::new(song.clone(), 0, [false; CHANNELS]).unwrap();
        // Rows 0 to 2 have started.
        assert_eq!(rows_in(&mut source, 3000), [0, 0, 1, 2]);
        song.patterns[0].insert(0, empty);
        source.update(&song, [false; CHANNELS], &[RowMove::Inserted(0)]);
        assert_eq!(rows_in(&mut source, 1000), [4], "what was row 3");
        song.patterns[0].drain(0..2);
        let gone = [RowMove::Deleted(0), RowMove::Deleted(0)];
        source.update(&song, [false; CHANNELS], &gone);
        assert_eq!(rows_in(&mut source, 1000), [3], "what was row 4, now 5 - 2");
        // Put in just before the next row, it is played.
        song.patterns[0].insert(4, empty);
        source.update(&song, [false; CHANNELS], &[RowMove::Inserted(4)]);
        assert_eq!(rows_in(&mut source, 1000), [4]);
    }

    #[test]
    fn markers_follow_rows_put_in_while_the_song_does_not_compile() {
        let empty = [sirc_umf::song::Cell::default(); CHANNELS];
        let mut song = held_note();
        song.patterns[0] = vec![empty; 8];
        let mut source = Preview::new(song.clone(), 0, [false; CHANNELS]).unwrap();
        song.patterns[0].insert(0, empty);
        song.loop_to = Some(Position { entry: 0, row: 99 });
        source.update(&song, [false; CHANNELS], &[RowMove::Inserted(0)]);
        // The old song goes on, and its rows are marked where they are now.
        assert_eq!(rows_in(&mut source, 3000), [1, 1, 2, 3]);
        song.loop_to = Some(Position { entry: 0, row: 0 });
        source.update(&song, [false; CHANNELS], &[]);
        assert_eq!(rows_in(&mut source, 1000), [4]);
    }

    #[test]
    fn rows_added_while_the_end_is_ringing_out_are_played() {
        let mut song = held_note();
        song.loop_to = None;
        // Rows of 40,000 samples, longer than the tail.
        song.tick = 20_000;
        let mut source = Preview::new(song.clone(), 3, [false; CHANNELS]).unwrap();
        play(&mut source, 61_000);
        assert!(source.chip.end.is_some(), "the last row is over");
        source.take_rows();
        song.patterns[0].push([sirc_umf::song::Cell::default(); CHANNELS]);
        source.update(&song, [false; CHANNELS], &[]);
        assert_eq!(rows_in(&mut source, 41_000), [4]);
    }

    #[test]
    fn row_markers_stay_with_the_samples_over_restarts_of_the_chip() {
        let mut song = held_note();
        let mut source = Preview::new(song.clone(), 0, [false; CHANNELS]).unwrap();
        let mut out = Vec::new();
        for restart in 0..5 {
            source.generate(&mut out, 500);
            song.instruments[0].adsr[2] = restart;
            source.update(&song, [false; CHANNELS], &[]);
            source.generate(&mut out, 500);
        }
        source.take_rows();
        // One sample at a time, up to the next row: its marker is the sample just made.
        let marker = loop {
            source.generate(&mut out, 1);
            if let Some(&(at, _)) = source.take_rows().first() {
                break at;
            }
        };
        assert_eq!(marker, out.len() as u64 - 1);
    }

    #[test]
    fn the_row_clock_follows_the_loop() {
        let mut song = demo();
        song.patterns[0].truncate(4);
        song.tick = 10;
        song.speed = 2;
        song.loop_to = Some(Position { entry: 0, row: 2 });
        let clock = RowClock::new(&song, 1);
        let rows: Vec<_> = (0..7).map(|n| clock.row_at(10 + n * 20)).collect();
        assert_eq!(
            rows,
            [1, 2, 3, 2, 3, 2, 3].map(Some),
            "from row 1, then round rows 2 and 3"
        );
        song.loop_to = None;
        let clock = RowClock::new(&song, 1);
        assert_eq!(clock.row_at(0), Some(1));
        assert_eq!(clock.row_at(10 + 3 * 20), None);
    }
}
