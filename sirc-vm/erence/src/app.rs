//! ERENCE application state and key handling. Nothing here touches the terminal, so the whole
//! editor can be driven from tests.

use std::collections::BTreeSet;
use std::path::PathBuf;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use sirc_umf::core::moddest;
use sirc_umf::song::{Song, CHANNELS};

use crate::audio::Audio;
use crate::browse::Browser;
use crate::check::Checker;
use crate::midi::MidiFile;
use crate::preview::RowMove;

mod files;
mod instruments;
mod keys;
mod pattern;
mod playback;
mod song;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    Pattern,
    Instruments,
    Song,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Note,
    Inst,
    Fine,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PromptKind {
    Save,
    ExportAsm,
    ExportWav,
    ImportSample,
    InstName,
    Title,
    Open,
    ImportMidi,
}

impl PromptKind {
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Save => "Save as",
            Self::ExportAsm => "Export assembly to",
            Self::ExportWav => "Render WAV to",
            Self::ImportSample => "Import WAV file",
            Self::InstName => "Instrument name",
            Self::Title => "Song title",
            Self::Open => "Open",
            Self::ImportMidi => "Import MIDI file",
        }
    }
}

/// What the song marker is following.
struct Playing {
    /// The song and mutes the preview was last given; `None` for the chip's own sequencers, which
    /// play what they were loaded with.
    sent: Option<(Song, [bool; CHANNELS])>,
}

/// Choosing which parts of a MIDI file go into which channels.
pub struct MidiPick {
    pub file: MidiFile,
    pub selected: usize,
    /// The parts each channel takes.
    pub assign: [BTreeSet<usize>; CHANNELS],
    pub max_rows: usize,
}

/// The length limit offered for an import, and the step Left and Right change it by.
const IMPORT_ROWS: usize = 512;
const IMPORT_ROWS_STEP: usize = 64;

pub struct Prompt {
    pub kind: PromptKind,
    pub buf: String,
}

/// The dialog that is open. It takes every key until it is closed, so there is never a second.
pub enum Dialog {
    Prompt(Prompt),
    Browser(Box<Browser>),
    Midi(MidiPick),
}

pub struct App {
    pub song: Song,
    pub path: Option<PathBuf>,
    pub dirty: bool,
    pub tab: Tab,
    pub cur_row: usize,
    pub cur_ch: usize,
    pub field: Field,
    pub octave: u8,
    pub cur_inst: u8,
    pub inst_sel: usize,
    pub inst_field: usize,
    pub song_field: usize,
    pub mute: [bool; CHANNELS],
    pub solo: Option<usize>,
    pub dialog: Option<Dialog>,
    heard_row: Option<usize>,
    /// Rows put in and taken out that the preview has not been told of.
    moved: Vec<RowMove>,
    /// Where a file was last chosen from.
    last_dir: Option<PathBuf>,
    pub status: String,
    pub status_err: bool,
    pub quit: bool,
    /// The Ctrl key that is waiting for `y`, because it would discard unsaved changes.
    armed: Option<char>,
    audio: Box<dyn Audio>,
    play: Option<Playing>,
    pub checker: Checker,
}

fn clamp_add(v: i64, delta: i64, lo: i64, hi: i64) -> i64 {
    (v + delta).clamp(lo, hi)
}

impl App {
    #[must_use]
    pub fn new(song: Song, path: Option<PathBuf>, audio: Box<dyn Audio>) -> Self {
        Self {
            song,
            path,
            dirty: false,
            tab: Tab::Pattern,
            cur_row: 0,
            cur_ch: 0,
            field: Field::Note,
            octave: 4,
            cur_inst: 0,
            inst_sel: 0,
            inst_field: 0,
            song_field: 0,
            mute: [false; CHANNELS],
            solo: None,
            dialog: None,
            heard_row: None,
            moved: Vec::new(),
            last_dir: None,
            status: "F1 pattern  F2 instruments  F3 song  Space play  Ctrl-S save  Ctrl-Q quit"
                .into(),
            status_err: false,
            quit: false,
            armed: None,
            audio,
            play: None,
            checker: Checker::new(),
        }
    }

    fn info(&mut self, m: impl Into<String>) {
        self.status = m.into();
        self.status_err = false;
    }

    fn fail(&mut self, m: impl Into<String>) {
        self.status = m.into();
        self.status_err = true;
    }

    fn touch(&mut self) {
        self.dirty = true;
    }

    // -----------------------------------------------------------------------------------------
    // Playback and files
    // -----------------------------------------------------------------------------------------

    // -----------------------------------------------------------------------------------------
    // Keys
    // -----------------------------------------------------------------------------------------

    #[cfg(test)]
    pub(crate) fn prompt(&self) -> Option<&Prompt> {
        match &self.dialog {
            Some(Dialog::Prompt(prompt)) => Some(prompt),
            _ => None,
        }
    }

    #[cfg(test)]
    pub(crate) fn browser(&self) -> Option<&Browser> {
        match &self.dialog {
            Some(Dialog::Browser(browser)) => Some(browser),
            _ => None,
        }
    }

    #[cfg(test)]
    pub(crate) fn midi(&self) -> Option<&MidiPick> {
        match &self.dialog {
            Some(Dialog::Midi(pick)) => Some(pick),
            _ => None,
        }
    }

    pub fn handle_key(&mut self, key: KeyEvent) {
        match self.dialog {
            Some(Dialog::Prompt(_)) => return self.prompt_key(key),
            Some(Dialog::Browser(_)) => return self.browser_key(key),
            Some(Dialog::Midi(_)) => return self.midi_key(key),
            None => {}
        }
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        // The answer is a different key from the question, so a held key cannot give it. Another
        // Ctrl key takes the question back and does what it always does.
        if let Some(action) = self.armed.take() {
            if !ctrl {
                if !matches!(key.code, KeyCode::Char('y' | 'Y')) {
                    self.info("Cancelled");
                } else if action == 'q' {
                    self.quit = true;
                } else if action == 'r' {
                    self.browse(PromptKind::ImportMidi);
                } else {
                    self.browse(PromptKind::Open);
                }
                return;
            }
        }
        match (key.code, ctrl) {
            (KeyCode::Char('q'), true) => {
                if self.dirty {
                    self.armed = Some('q');
                    self.fail("Unsaved changes: press y to quit without saving");
                } else {
                    self.quit = true;
                }
                return;
            }
            (KeyCode::Char('s'), true) => {
                let default = self
                    .path
                    .as_ref()
                    .map_or_else(|| "song.erence".to_string(), |p| p.display().to_string());
                match self.path.clone() {
                    Some(p) => self.save_to(&p),
                    None => self.open_prompt(PromptKind::Save, default),
                }
                return;
            }
            (KeyCode::Char('o'), true) => {
                if self.dirty {
                    self.armed = Some('o');
                    self.fail("Unsaved changes: press y to discard them and open another song");
                } else {
                    self.browse(PromptKind::Open);
                }
                return;
            }
            (KeyCode::Char('r'), true) => {
                if self.dirty {
                    self.armed = Some('r');
                    self.fail("Unsaved changes: press y to import a MIDI file over the pattern");
                } else {
                    self.browse(PromptKind::ImportMidi);
                }
                return;
            }
            (KeyCode::Char('e'), true) => {
                let n = self.default_name("sasm");
                self.open_prompt(PromptKind::ExportAsm, n);
                return;
            }
            (KeyCode::Char('w'), true) => {
                let n = self.default_name("wav");
                self.open_prompt(PromptKind::ExportWav, n);
                return;
            }
            (KeyCode::F(1), _) => {
                self.tab = Tab::Pattern;
                return;
            }
            (KeyCode::F(2), _) => {
                self.tab = Tab::Instruments;
                return;
            }
            (KeyCode::F(3), _) => {
                self.tab = Tab::Song;
                return;
            }
            (KeyCode::F(5), _) => {
                self.start_playback(0);
                return;
            }
            (KeyCode::F(6), _) => {
                self.start_playback(self.cur_row);
                return;
            }
            (KeyCode::F(8), _) => {
                self.start_chip_playback();
                return;
            }
            (KeyCode::F(7) | KeyCode::Esc, _) => {
                self.stop_playback();
                return;
            }
            _ => {}
        }
        match self.tab {
            Tab::Pattern => self.pattern_key(key),
            Tab::Instruments => self.instrument_key(key),
            Tab::Song => self.song_key(key),
        }
    }

    // -----------------------------------------------------------------------------------------
    // Instruments tab
    // -----------------------------------------------------------------------------------------

    // -----------------------------------------------------------------------------------------
    // Song tab
    // -----------------------------------------------------------------------------------------
}

#[must_use]
pub fn dest_name(dest: u8) -> &'static str {
    match u16::from(dest) {
        moddest::PITCH => "pitch",
        moddest::VOLUME => "volume",
        moddest::PAN => "pan",
        moddest::FILTER_CUTOFF => "filter cutoff",
        moddest::MASTER_VOLUME => "master volume",
        moddest::FILTER_PAN => "filter pan",
        _ => "nothing",
    }
}

#[cfg(test)]
mod tests;
