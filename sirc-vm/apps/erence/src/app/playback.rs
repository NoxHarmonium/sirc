//! Playing the song and auditioning notes, and what is muted.

use sirc_umf::compile::RenderOpts;
use sirc_umf::song::{Cell, NoteCell, Position, Song, CHANNELS};

use crate::preview::{ChipPlayback, Preview};

use super::*;

/// The song as it is to be played: all of it, or one pattern of it round and round.
fn played(song: &Song, alone: Option<usize>) -> Song {
    let mut song = song.clone();
    if let Some(pattern) = alone {
        song.order = vec![pattern];
        song.loop_to = Some(Position::default());
    }
    song
}

impl App {
    #[must_use]
    pub fn effective_mute(&self) -> [bool; CHANNELS] {
        let mut m = self.mute;
        if let Some(s) = self.solo {
            for (c, v) in m.iter_mut().enumerate() {
                *v = c != s;
            }
        }
        m
    }

    /// The pattern being played by itself, if one is.
    #[must_use]
    pub(super) fn playing_alone(&self) -> Option<usize> {
        self.play.as_ref().and_then(|p| p.alone)
    }

    /// The entry and row being played, from the audio position. There is no entry while a
    /// pattern is played by itself.
    #[must_use]
    pub fn play_position(&self) -> Option<(Option<usize>, usize, usize)> {
        let row = self.heard_row?;
        match self.playing_alone() {
            Some(pattern) => Some((None, pattern, row)),
            None => {
                let at = self.song.position(row)?;
                Some((Some(at.entry), self.song.order[at.entry], at.row))
            }
        }
    }

    /// Row of the pattern on screen that is being played, if one of them is.
    #[must_use]
    pub fn play_row(&self) -> Option<usize> {
        self.play_position()
            .filter(|&(_, pattern, _)| pattern == self.cur_pattern)
            .map(|(_, _, row)| row)
    }

    #[must_use]
    pub fn playing(&self) -> bool {
        self.audio.position().is_some()
    }

    /// The instrument named last before `row` in this channel of the pattern. A pattern may follow
    /// any other, so what is carried in from before it is not known.
    pub(super) fn instrument_at(&self, row: usize, ch: usize) -> Option<u8> {
        self.pattern()[..row].iter().rev().find_map(|r| r[ch].inst)
    }

    /// Play with ERENCE's own sequencer, which starts at once from any row: the song from one of
    /// its played rows, or one pattern round and round.
    pub(super) fn start_playback(&mut self, from_row: usize, alone: Option<usize>) {
        let song = played(&self.song, alone);
        let start = from_row.min(song.row_count().saturating_sub(1));
        match Preview::new(song, start, self.effective_mute()) {
            Ok(source) => {
                self.moved.clear();
                self.play = Some(Playing {
                    alone,
                    sent: Some((self.song.clone(), self.effective_mute())),
                });
                self.audio.play(Box::new(source));
                self.heard_row = self.audio.row();
                match alone {
                    Some(p) => self.info(format!("Playing pattern {p:02X} round (preview)")),
                    None => self.info("Playing (preview): edits are heard as you make them"),
                }
            }
            Err(e) => self.fail(e),
        }
    }

    /// Play the compiled song on the chip's sequencers, to hear what a program will.
    pub(super) fn start_chip_playback(&mut self) {
        let tail = RenderOpts::default().tail_seconds;
        match ChipPlayback::new(&self.song, self.effective_mute(), tail) {
            Ok(source) => {
                self.play = Some(Playing {
                    alone: None,
                    sent: None,
                });
                self.audio.play(Box::new(source));
                self.heard_row = self.audio.row();
                self.info("Playing on the chip's sequencers, as a program will hear it");
            }
            Err(e) => self.fail(e),
        }
    }

    /// Called between key presses, to report what has happened since.
    pub fn refresh(&mut self) {
        let mute = self.effective_mute();
        if let Some(Playing {
            alone,
            sent: Some(sent),
        }) = &mut self.play
        {
            if sent.0 != self.song || sent.1 != mute || !self.moved.is_empty() {
                *sent = (self.song.clone(), mute);
                self.audio
                    .update(&played(&self.song, *alone), mute, &self.moved);
            }
        }
        self.moved.clear();
        self.heard_row = self.play.as_ref().and_then(|_| self.audio.row());
        self.checker.update(&self.song);
        // A question waiting for `y` stays on screen, or the `y` would answer one out of sight.
        if self.armed.is_none() && self.playing() && self.audio.overrun() {
            self.fail("The sequencer missed a tick: lengthen the tick");
        }
    }

    pub(super) fn stop_playback(&mut self) {
        self.audio.stop();
        self.play = None;
        self.heard_row = None;
    }

    /// Play one note on the selected instrument, on channel 0's settings, for auditioning.
    pub(super) fn audition(&mut self, inst: usize, note: u8) {
        let mut song = Song {
            instruments: self.song.instruments.clone(),
            patterns: vec![vec![[Cell::default(); CHANNELS]; 24]],
            loop_to: None,
            filter: self.song.filter,
            master_vol: self.song.master_vol,
            tick: self.song.tick,
            speed: 2,
            ..Song::default()
        };
        song.channels[0] = sirc_umf::song::ChannelCfg {
            modulator: None,
            ..self.song.channels[self.cur_ch.min(CHANNELS - 1)]
        };
        song.channels[0].porta = 0;
        song.patterns[0][0][0] = Cell {
            note: NoteCell::On(note),
            inst: Some(inst as u8),
            fine: None,
        };
        song.patterns[0][10][0].note = NoteCell::Off;
        match ChipPlayback::new(&song, [false; CHANNELS], 0.5) {
            Ok(source) => {
                self.play = None;
                self.heard_row = None;
                self.audio.play(Box::new(source));
            }
            Err(e) => self.fail(e),
        }
    }
}
