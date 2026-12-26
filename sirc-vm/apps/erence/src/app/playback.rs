//! Playing the song and auditioning notes, and what is muted.

use sirc_umf::compile::RenderOpts;
use sirc_umf::song::{Cell, NoteCell, Song, CHANNELS};

use crate::preview::{ChipPlayback, Preview};

use super::*;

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

    /// Row being played, from the audio position.
    #[must_use]
    pub fn play_row(&self) -> Option<usize> {
        self.heard_row
    }

    #[must_use]
    pub fn playing(&self) -> bool {
        self.audio.position().is_some()
    }

    /// The instrument and fine value in effect at `row` for a channel, from earlier cells.
    pub(super) fn state_at(&self, row: usize, ch: usize) -> (u8, i16) {
        let (mut inst, mut fine) = (0u8, 0i16);
        for r in &self.song.rows[..row] {
            if let Some(i) = r[ch].inst {
                inst = i;
            }
            if let Some(f) = r[ch].fine {
                fine = f;
            }
        }
        (inst, fine)
    }

    /// Play with ERENCE's own sequencer, which starts at once from any row.
    pub(super) fn start_playback(&mut self, from_row: usize) {
        let start = from_row.min(self.song.rows.len().saturating_sub(1));
        match Preview::new(self.song.clone(), start, self.effective_mute()) {
            Ok(source) => {
                self.moved.clear();
                self.play = Some(Playing {
                    sent: Some((self.song.clone(), self.effective_mute())),
                });
                self.audio.play(Box::new(source));
                self.heard_row = self.audio.row();
                self.info("Playing (preview): edits are heard as you make them");
            }
            Err(e) => self.fail(e),
        }
    }

    /// Play the compiled song on the chip's sequencers, to hear what a program will.
    pub(super) fn start_chip_playback(&mut self) {
        let tail = RenderOpts::default().tail_seconds;
        match ChipPlayback::new(&self.song, self.effective_mute(), tail) {
            Ok(source) => {
                self.play = Some(Playing { sent: None });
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
        if let Some(Playing { sent: Some(sent) }) = &mut self.play {
            if sent.0 != self.song || sent.1 != mute || !self.moved.is_empty() {
                *sent = (self.song.clone(), mute);
                self.audio.update(&self.song, mute, &self.moved);
            }
        }
        self.moved.clear();
        self.heard_row = self.play.as_ref().and_then(|_| self.audio.row());
        self.checker.update(&self.song);
        if self.playing() && self.audio.overrun() {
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
            rows: vec![[Cell::default(); CHANNELS]; 24],
            loop_row: None,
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
        song.rows[0][0] = Cell {
            note: NoteCell::On(note),
            inst: Some(inst as u8),
            fine: None,
        };
        song.rows[10][0].note = NoteCell::Off;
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
