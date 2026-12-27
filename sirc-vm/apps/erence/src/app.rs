//! ERENCE application state and key handling. Nothing here touches the terminal, so the whole
//! editor can be driven from tests.

use std::cell::Cell;
use std::collections::BTreeSet;
use std::path::PathBuf;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use sirc_umf::core::moddest;
use sirc_umf::song::{Pattern, Position, Song, CHANNELS};

use crate::audio::Audio;
use crate::browse::Browser;
use crate::check::Checker;
use crate::midi::MidiFile;
use crate::preview::RowMove;
use effect::Effect;
use keys::{global_action, GlobalAction};

mod arrange;
mod effect;
mod euclid;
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
    Arrange,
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
    /// The pattern being played round by itself, or `None` for the whole song.
    alone: Option<usize>,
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
    /// Leave the song's tempo as it is, not the file's.
    pub keep_tempo: bool,
}

/// The length limit offered for an import, and the step Left and Right change it by.
const IMPORT_ROWS: usize = 512;
const IMPORT_ROWS_STEP: usize = 64;

pub use euclid::Euclid;

pub struct Prompt {
    pub kind: PromptKind,
    pub buf: String,
}

/// The dialog that is open. It takes every key until it is closed, so there is never a second.
pub enum Dialog {
    Prompt(Prompt),
    Browser(Box<Browser>),
    Midi(MidiPick),
    Euclid(Euclid),
    /// The list of keys, until a key that does not scroll it.
    Help {
        scroll: usize,
    },
}

/// Something that loses work, waiting for `y`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Confirm {
    Quit,
    NewSong,
    Open,
    ImportMidi,
    DeleteInstrument,
    DeleteUnusedPatterns,
    Euclid,
}

pub struct App {
    pub song: Song,
    pub path: Option<PathBuf>,
    pub dirty: bool,
    pub tab: Tab,
    /// The pattern on the pattern screen.
    pub cur_pattern: usize,
    /// The entry of the order selected on the arrange screen.
    pub cur_entry: usize,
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
    /// The rhythm last asked for.
    euclid: Euclid,
    heard_row: Option<usize>,
    /// Rows put in and taken out that the preview has not been told of.
    moved: Vec<RowMove>,
    /// Where a file was last chosen from.
    last_dir: Option<PathBuf>,
    pub status: String,
    pub status_err: bool,
    pub quit: bool,
    /// What has been asked for and is waiting for `y`.
    armed: Option<Confirm>,
    /// How far the help screen scrolls at the size it was last drawn: only the drawing knows how
    /// its lines wrap.
    pub help_end: Cell<usize>,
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
        let cur_pattern = song.order.first().copied().unwrap_or(0);
        Self {
            song,
            cur_pattern,
            cur_entry: 0,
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
            euclid: Euclid::default(),
            heard_row: None,
            moved: Vec::new(),
            last_dir: None,
            status: "F1 pattern  F2 instruments  F3 song  F4 arrange  Space play  Ctrl-S save  Ctrl-Q quit"
                .into(),
            status_err: false,
            quit: false,
            armed: None,
            help_end: Cell::new(0),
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
        if let Some(effect) = self.update(key) {
            self.perform(effect);
        }
    }

    /// Changes the editor's state for a key, and returns the outside work it asks for.
    fn update(&mut self, key: KeyEvent) -> Option<Effect> {
        match self.dialog {
            Some(Dialog::Prompt(_)) => return self.prompt_key(key),
            Some(Dialog::Browser(_)) => return self.browser_key(key),
            Some(Dialog::Midi(_)) => return self.midi_key(key),
            Some(Dialog::Help { ref mut scroll }) => {
                match key.code {
                    KeyCode::Up => *scroll = scroll.saturating_sub(1),
                    KeyCode::Down => *scroll = (*scroll + 1).min(self.help_end.get()),
                    _ => self.dialog = None,
                }
                return None;
            }
            Some(Dialog::Euclid(_)) => {
                self.euclid_key(key);
                return None;
            }
            None => {}
        }
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        // The answer is a different key from the question, so a held key cannot give it. Another
        // Ctrl key takes the question back and does what it always does.
        if let Some(confirm) = self.armed.take() {
            if !ctrl {
                if matches!(key.code, KeyCode::Char('y' | 'Y')) {
                    return self.confirmed(confirm);
                }
                self.info("Cancelled");
                return None;
            }
        }
        if let Some(action) = global_action(key) {
            return self.apply_global(action);
        }
        match self.tab {
            Tab::Pattern => self.pattern_key(key),
            Tab::Instruments => self.instrument_key(key),
            Tab::Song => {
                self.song_key(key);
                None
            }
            Tab::Arrange => self.arrange_key(key),
        }
    }

    fn confirmed(&mut self, confirm: Confirm) -> Option<Effect> {
        match confirm {
            Confirm::Quit => self.quit = true,
            Confirm::NewSong => return Some(self.new_song()),
            Confirm::Open => return Some(Effect::Browse(PromptKind::Open)),
            Confirm::ImportMidi => return Some(Effect::Browse(PromptKind::ImportMidi)),
            Confirm::DeleteInstrument => self.delete_instrument(),
            Confirm::DeleteUnusedPatterns => return self.delete_unused_patterns(),
            Confirm::Euclid => self.apply_euclid(),
        }
        None
    }

    /// Starts again with an empty song that has no file yet.
    fn new_song(&mut self) -> Effect {
        self.song = Song::default();
        self.path = None;
        self.dirty = false;
        self.field = Field::Note;
        self.show_start();
        self.cur_ch = 0;
        self.cur_inst = 0;
        self.inst_sel = 0;
        self.inst_field = 0;
        self.song_field = 0;
        self.mute = [false; CHANNELS];
        self.solo = None;
        self.moved.clear();
        self.info("New song");
        Effect::Stop
    }

    fn apply_global(&mut self, action: GlobalAction) -> Option<Effect> {
        use GlobalAction as A;
        match action {
            A::Quit => {
                if self.dirty {
                    self.armed = Some(Confirm::Quit);
                    self.fail("Unsaved changes: press y to quit without saving");
                } else {
                    self.quit = true;
                }
            }
            A::NewSong => {
                if self.dirty {
                    self.armed = Some(Confirm::NewSong);
                    self.fail("Unsaved changes: press y to discard them and start a new song");
                } else {
                    return Some(self.new_song());
                }
            }
            A::Save => {
                let default = self
                    .path
                    .as_ref()
                    .map_or_else(|| "song.erence".to_string(), |p| p.display().to_string());
                match self.path.clone() {
                    Some(p) => return Some(Effect::Save(p)),
                    None => self.open_prompt(PromptKind::Save, default),
                }
            }
            A::Open => {
                if self.dirty {
                    self.armed = Some(Confirm::Open);
                    self.fail("Unsaved changes: press y to discard them and open another song");
                } else {
                    return Some(Effect::Browse(PromptKind::Open));
                }
            }
            A::ImportMidi => {
                if self.dirty {
                    self.armed = Some(Confirm::ImportMidi);
                    self.fail("Unsaved changes: press y to import a MIDI file over the pattern");
                } else {
                    return Some(Effect::Browse(PromptKind::ImportMidi));
                }
            }
            A::ExportAsm => {
                let n = self.default_name("sasm");
                self.open_prompt(PromptKind::ExportAsm, n);
            }
            A::ExportWav => {
                let n = self.default_name("wav");
                self.open_prompt(PromptKind::ExportWav, n);
            }
            A::ShowTab(tab) => {
                if tab == Tab::Instruments {
                    let last = self.song.instruments.len().saturating_sub(1);
                    self.inst_sel = usize::from(self.cur_inst).min(last);
                    let fields = self.instrument_fields().len();
                    self.inst_field = self.inst_field.min(fields.saturating_sub(1));
                }
                self.tab = tab;
            }
            A::Help => self.dialog = Some(Dialog::Help { scroll: 0 }),
            A::PlayFromStart => return Some(Effect::Play { from_row: 0 }),
            A::PlayFromCursor => {
                // A pattern that the order does not name can only be played by itself.
                return Some(match self.entry_of_current() {
                    Some(entry) => Effect::Play {
                        from_row: self.song.entry_start(entry) + self.cur_row,
                    },
                    None => Effect::PlayPattern {
                        from_row: self.cur_row,
                    },
                });
            }
            A::PlayPattern => return Some(Effect::PlayPattern { from_row: 0 }),
            A::PlayOnChip => return Some(Effect::PlayOnChip),
            A::Stop => return Some(Effect::Stop),
        }
        None
    }

    // -----------------------------------------------------------------------------------------
    // Patterns and the order
    // -----------------------------------------------------------------------------------------

    /// The pattern on the pattern screen.
    #[must_use]
    pub fn pattern(&self) -> &Pattern {
        &self.song.patterns[self.cur_pattern]
    }

    fn pattern_mut(&mut self) -> &mut Pattern {
        &mut self.song.patterns[self.cur_pattern]
    }

    /// The entry that plays the pattern on screen: the selected one if it does, or else the first.
    #[must_use]
    pub fn entry_of_current(&self) -> Option<usize> {
        let order = &self.song.order;
        if order.get(self.cur_entry) == Some(&self.cur_pattern) {
            Some(self.cur_entry)
        } else {
            order.iter().position(|&p| p == self.cur_pattern)
        }
    }

    /// How many entries play the pattern on screen.
    #[must_use]
    pub fn uses_of_current(&self) -> usize {
        let order = &self.song.order;
        order.iter().filter(|&&p| p == self.cur_pattern).count()
    }

    /// Puts another pattern on screen, and selects an entry that plays it, if one does.
    fn show_pattern(&mut self, pattern: usize) {
        self.cur_pattern = pattern;
        if let Some(entry) = self.entry_of_current() {
            self.cur_entry = entry;
        }
        self.cur_row = self.cur_row.min(self.pattern().len() - 1);
    }

    /// Goes to the top of the song's first pattern.
    fn show_start(&mut self) {
        self.cur_entry = 0;
        self.cur_pattern = self.song.order[0];
        self.cur_row = 0;
    }

    /// Changes where the song loops to, if that is in a pattern given by `pattern`.
    fn adjust_loop(&mut self, pattern: usize, change: impl FnOnce(usize) -> usize) {
        if let Some(Position { entry, row }) = &mut self.song.loop_to {
            if self.song.order[*entry] == pattern {
                *row = change(*row).min(self.song.patterns[pattern].len() - 1);
            }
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
