//! The work a key asks for outside the editor's own state: sound, and reading and writing files.
//! Handling a key changes that state and returns at most one [`Effect`], which `perform` then
//! carries out.
//!
//! The file browser is the exception: moving about in it reads directories as it goes.

use std::path::PathBuf;

use super::*;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Effect {
    /// Play one note on an instrument. Unless `over_song`, only if nothing else is playing, as the
    /// note would replace it.
    Audition {
        instrument: usize,
        note: u8,
        over_song: bool,
    },
    /// Play the song from one of its played rows with ERENCE's own sequencer.
    Play {
        from_row: usize,
    },
    /// Play the pattern on screen round by itself, from one of its rows.
    PlayPattern {
        from_row: usize,
    },
    /// Play from the top on the chip's sequencers.
    PlayOnChip,
    /// Stop if something is playing, and otherwise play from the top.
    TogglePlay,
    Stop,
    /// Open the file browser.
    Browse(PromptKind),
    /// Read an existing file, for what `kind` says.
    Load {
        kind: PromptKind,
        path: PathBuf,
    },
    Save(PathBuf),
    ExportAsm(PathBuf),
    ExportWav(PathBuf),
    /// Read the selected instrument's sample again.
    ReloadSample,
}

impl App {
    pub(super) fn perform(&mut self, effect: Effect) {
        match effect {
            Effect::Audition {
                instrument,
                note,
                over_song,
            } => {
                if over_song || self.play.is_none() || !self.playing() {
                    self.audition(instrument, note);
                }
            }
            Effect::Play { from_row } => self.start_playback(from_row, None),
            Effect::PlayPattern { from_row } => {
                self.start_playback(from_row, Some(self.cur_pattern));
            }
            Effect::PlayOnChip => self.start_chip_playback(),
            Effect::TogglePlay => {
                if self.playing() {
                    self.stop_playback();
                } else {
                    self.start_playback(0, None);
                }
            }
            Effect::Stop => self.stop_playback(),
            Effect::Browse(kind) => self.browse(kind),
            Effect::Load { kind, path } => self.submit_file(kind, &path),
            Effect::Save(path) => self.save_to(&path),
            Effect::ExportAsm(path) => self.export_asm(&path),
            Effect::ExportWav(path) => self.export_wav(&path),
            Effect::ReloadSample => self.reload_sample(),
        }
    }

    fn reload_sample(&mut self) {
        let base = self.base_dir();
        if let Some(inst) = self.song.instruments.get_mut(self.inst_sel) {
            if let Err(e) = inst.reload_sample(base.as_deref()) {
                self.fail(e);
            }
        }
    }
}
