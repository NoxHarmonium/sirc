//! What plays while editing: the chip model, clocked as the sound is needed.
//!
//! There are two ways to drive it. [`Preview`] is ERENCE's own sequencer: it reads the song row by
//! row and writes each note to the voice, so it starts at once and can follow the song as it is.
//! [`ChipPlayback`] loads the compiled song and lets the chip's sequencers play it, which is what a
//! program hears, to the sample. The first is for working on a song, the second for checking it
//! before it is exported.

use sirc_umf::compile::{self, NOTE_LATENCY};
use sirc_umf::core::{reg, Policy, Sircas};
use sirc_umf::song::{NoteCell, Song, CHANNELS, FINE_MAX, FINE_MIN};
use sirc_umf::{CLKI_PER_FRAME, OUTPUT_RATE_HZ};

/// Something that makes the chip's samples, a stretch at a time.
pub trait SampleSource: Send {
    /// Appends up to `frames` stereo samples to `out`. Fewer than that means there are no more.
    fn generate(&mut self, out: &mut Vec<(i16, i16)>, frames: usize);
    /// Whether the chip has missed a deadline, which a program would hear.
    fn overrun(&self) -> bool {
        false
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
            rows: song.rows.len(),
            loop_row: song.loop_row.filter(|&l| l < song.rows.len()),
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

    /// Runs sample periods until `frames` more samples are out or the end is reached. `on_period`
    /// is called once at the start of each, after the chip has done its boundary work, with the
    /// number of the period.
    fn run(
        &mut self,
        out: &mut Vec<(i16, i16)>,
        frames: usize,
        mut on_period: impl FnMut(&mut Sircas, u64),
    ) {
        let wanted = out.len() + frames;
        while out.len() < wanted && self.end.is_none_or(|end| self.made < end) {
            let period = self.core.clk() / u64::from(CLKI_PER_FRAME);
            self.core.clock();
            on_period(&mut self.core, period);
            for _ in 1..CLKI_PER_FRAME {
                self.core.clock();
            }
            // The first period of all makes no sample.
            for frame in self.core.drain_output() {
                out.push(frame);
                self.made += 1;
            }
        }
    }
}

/// ERENCE's sequencer: notes written to the voices as each row comes round.
pub struct Preview {
    chip: Chip,
    song: Song,
    clock: RowClock,
    /// The instrument and fine pitch in effect at each row, carried down from the cells above as
    /// the compiler carries them.
    voices: Vec<[(u8, i16); CHANNELS]>,
    /// Rows started, and the period the next one starts at.
    count: u64,
    next: u64,
}

impl Preview {
    /// Plays `song` from row `start`.
    ///
    /// # Errors
    /// Returns the compile error if the song cannot be compiled.
    pub fn new(song: Song, start: usize, mute: [bool; CHANNELS]) -> Result<Self, String> {
        let image = compile::compile(&song, mute)?;
        let clock = RowClock::new(&song, start);
        let tail = compile::RenderOpts::default().tail_seconds * OUTPUT_RATE_HZ;
        let end = clock
            .loop_row
            .is_none()
            .then(|| clock.rows_end() + tail as u64);
        let mut chip = Chip::new(end);
        for (i, w) in image.words.iter().enumerate() {
            chip.core.set_ram_word(i, *w);
        }
        // Everything the compiled song sets up, except what starts the chip's own sequencers.
        for &(register, value) in &image.regs {
            let starts = register == reg::SEQ_PERIOD
                || (0..CHANNELS).any(|c| register == reg::ch(c, reg::CH_SEQ_PC));
            let control = (0..CHANNELS).any(|c| register == reg::ch(c, reg::CH_CONTROL));
            if !starts {
                let value = if control {
                    value & !reg::CONTROL_SEQ_EN
                } else {
                    value
                };
                chip.core.reg_write(register, value);
            }
        }
        let mut now = [(0u8, 0i16); CHANNELS];
        let voices = song
            .rows
            .iter()
            .map(|row| {
                for (voice, cell) in now.iter_mut().zip(row) {
                    voice.0 = cell.inst.unwrap_or(voice.0);
                    voice.1 = cell.fine.map_or(voice.1, |f| f.clamp(FINE_MIN, FINE_MAX));
                }
                now
            })
            .collect();
        Ok(Self {
            chip,
            next: clock.lead,
            clock,
            voices,
            song,
            count: 0,
        })
    }
}

impl SampleSource for Preview {
    fn generate(&mut self, out: &mut Vec<(i16, i16)>, frames: usize) {
        let Self {
            chip,
            song,
            clock,
            voices,
            count,
            next,
        } = self;
        chip.run(out, frames, |core, period| {
            if period != *next {
                return;
            }
            let Some(row) = clock.nth(*count) else {
                return;
            };
            *count += 1;
            *next += clock.row_frames;
            for (c, (cell, &(inst, fine))) in song.rows[row].iter().zip(&voices[row]).enumerate() {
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
        });
    }
}

/// The compiled song, played by the chip's sequencers.
pub struct ChipPlayback {
    chip: Chip,
}

impl ChipPlayback {
    /// Plays `song` from its first row, as a program that loaded its export would hear it. A song
    /// that does not loop ends `tail_seconds` after its last row.
    ///
    /// # Errors
    /// Returns the compile error if the song cannot be compiled.
    pub fn new(song: &Song, mute: [bool; CHANNELS], tail_seconds: f64) -> Result<Self, String> {
        let image = compile::compile(song, mute)?;
        let end = song
            .loop_row
            .is_none()
            .then(|| RowClock::new(song, 0).rows_end() + (tail_seconds * OUTPUT_RATE_HZ) as u64);
        let mut chip = Chip::new(end);
        image.load_into(&mut chip.core);
        Ok(Self { chip })
    }
}

impl SampleSource for ChipPlayback {
    fn generate(&mut self, out: &mut Vec<(i16, i16)>, frames: usize) {
        self.chip.run(out, frames, |_, _| {});
    }

    fn overrun(&self) -> bool {
        self.chip.core.reg_read(reg::STATUS) & reg::STATUS_MEM_OVERRUN != 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sirc_umf::compile::{render, RenderOpts};

    const DEMO: &str = include_str!("../../../examples/erence/demo.erence");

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
        song.loop_row = Some(0);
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
        song.rows = vec![[sirc_umf::song::Cell::default(); CHANNELS]; 16];
        song.rows[0][0].inst = Some(1);
        song.rows[8][0].note = NoteCell::On(39);
        let mut source = Preview::new(song, 8, [false; CHANNELS]).unwrap();
        assert_eq!(source.voices[8][0].0, 1);
        let got = drain(&mut source, 2000);
        assert!(got.iter().any(|f| f.0.unsigned_abs() > 1000));
    }

    #[test]
    fn the_row_clock_follows_the_loop() {
        let mut song = demo();
        song.rows.truncate(4);
        song.tick = 10;
        song.speed = 2;
        song.loop_row = Some(2);
        let clock = RowClock::new(&song, 1);
        let rows: Vec<_> = (0..7).map(|n| clock.row_at(10 + n * 20)).collect();
        assert_eq!(
            rows,
            [1, 2, 3, 2, 3, 2, 3].map(Some),
            "from row 1, then round rows 2 and 3"
        );
        song.loop_row = None;
        let clock = RowClock::new(&song, 1);
        assert_eq!(clock.row_at(0), Some(1));
        assert_eq!(clock.row_at(10 + 3 * 20), None);
    }
}
