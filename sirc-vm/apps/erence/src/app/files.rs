//! Files and the dialogs that pick them: prompts, the browser, saving, exporting and importing.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use crossterm::event::KeyEvent;
use sirc_umf::compile::{self, RenderOpts};
use sirc_umf::song::{Instrument, Song, Source, CHANNELS, MAX_INSTRUMENTS, MAX_ROWS};
use sirc_umf::OUTPUT_RATE_HZ;

use crate::browse::{Browser, Chosen};
use crate::midi::MidiFile;

use super::keys::{midi_action, prompt_action, MidiAction, PromptAction};
use super::*;

/// `path` in full, with no `..` or links left in it if it exists, so that two can be compared.
fn resolve(path: &Path) -> PathBuf {
    std::fs::canonicalize(path)
        .or_else(|_| std::path::absolute(path))
        .unwrap_or_else(|_| path.to_path_buf())
}

impl App {
    pub(super) fn base_dir(&self) -> Option<PathBuf> {
        self.path
            .as_ref()
            .and_then(|p| p.parent().map(Path::to_path_buf))
    }

    pub(super) fn default_name(&self, ext: &str) -> String {
        match &self.path {
            // A path that is not UTF-8 is not offered: as text it would name another file.
            Some(p) => p
                .with_extension(ext)
                .to_str()
                .unwrap_or_default()
                .to_string(),
            None => format!("song.{ext}"),
        }
    }

    pub(super) fn open_prompt(&mut self, kind: PromptKind, initial: String) {
        self.dialog = Some(Dialog::Prompt(Prompt { kind, buf: initial }));
    }

    /// Looks for an existing file: from where the last one was, or the song's directory, or the
    /// working directory. If that cannot be listed, the path is typed instead.
    pub(super) fn browse(&mut self, kind: PromptKind) {
        let start = self
            .last_dir
            .clone()
            .or_else(|| self.base_dir())
            .filter(|d| !d.as_os_str().is_empty())
            .unwrap_or_else(|| PathBuf::from("."));
        match std::path::absolute(&start).and_then(|d| Browser::new(kind, &d)) {
            Ok(browser) => self.dialog = Some(Dialog::Browser(Box::new(browser))),
            Err(e) => {
                self.fail(format!("{}: {e}", start.display()));
                self.open_prompt(kind, String::new());
            }
        }
    }

    pub(super) fn browser_key(&mut self, key: KeyEvent) -> Option<Effect> {
        let Some(Dialog::Browser(browser)) = &mut self.dialog else {
            return None;
        };
        let kind = browser.kind;
        match browser.key(key.code) {
            Chosen::Nothing => {}
            Chosen::Cancelled => {
                self.dialog = None;
                self.info("Cancelled");
            }
            Chosen::Type(start) => {
                self.dialog = None;
                self.open_prompt(kind, start);
            }
            Chosen::File(path) => {
                self.dialog = None;
                self.last_dir = path.parent().map(Path::to_path_buf);
                return Some(Effect::Load { kind, path });
            }
        }
        None
    }

    /// The song with its sample paths written for a file saved at `path`: relative to its
    /// directory for samples under it, and absolute for the rest. Fails if one of those paths is
    /// not UTF-8, which the song file cannot hold.
    fn rebased(&self, path: &Path) -> Result<Song, String> {
        let old = self.base_dir().unwrap_or_default();
        // The directory is the same whether or not the file is there yet.
        let dir_of = |p: &Path| {
            let full = std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf());
            full.parent().map(resolve)
        };
        let new = dir_of(path);
        let moved = self.path.as_deref().and_then(dir_of) != new;
        let mut song = self.song.clone();
        for inst in &mut song.instruments {
            if let Source::Sample { path: p, .. } = &mut inst.source {
                // A relative path stays as it is written while the song stays where it is.
                if Path::new(p.as_str()).is_relative() && !moved {
                    continue;
                }
                let full = resolve(&old.join(p.as_str()));
                let kept = new.as_ref().and_then(|d| full.strip_prefix(d).ok());
                let kept = kept.unwrap_or(&full);
                *p = kept
                    .to_str()
                    .ok_or_else(|| format!("{}: rename it, its path is not UTF-8", kept.display()))?
                    .to_string();
            }
        }
        Ok(song)
    }

    pub(super) fn save_to(&mut self, path: &Path) {
        let song = match self.rebased(path) {
            Ok(song) => song,
            Err(e) => return self.fail(e),
        };
        match std::fs::write(path, song.to_text()) {
            Ok(()) => {
                self.song = song;
                self.path = Some(path.to_path_buf());
                self.dirty = false;
                self.info(format!("Saved {}", path.display()));
            }
            Err(e) => self.fail(format!("{}: {e}", path.display())),
        }
    }

    pub(super) fn export_asm(&mut self, path: &Path) {
        match compile::compile(&self.song, [false; CHANNELS]) {
            Ok(img) => {
                let text = compile::export_asm(&self.song, &img);
                match std::fs::write(path, text) {
                    Ok(()) => self.info(format!(
                        "Exported {} ({})",
                        path.display(),
                        compile::describe_usage(&img.usage)
                    )),
                    Err(e) => self.fail(format!("{}: {e}", path.display())),
                }
            }
            Err(e) => self.fail(e),
        }
    }

    pub(super) fn export_wav(&mut self, path: &Path) {
        let opts = RenderOpts::default();
        match compile::render(&self.song, &opts, false) {
            Ok(r) => match std::fs::File::create(path).and_then(|file| {
                let mut file = std::io::BufWriter::new(file);
                sirc_umf::wav::write_render(&mut file, &r.frames, OUTPUT_RATE_HZ as u32)
            }) {
                Ok(()) => self.info(format!(
                    "Rendered {:.1} s to {}",
                    r.frames.len() as f64 / OUTPUT_RATE_HZ,
                    path.display()
                )),
                Err(e) => self.fail(format!("{}: {e}", path.display())),
            },
            Err(e) => self.fail(e),
        }
    }

    pub(super) fn open_song(&mut self, path: &Path) {
        match std::fs::read_to_string(path) {
            Ok(text) => match Song::from_text(&text, path.parent()) {
                Ok((song, warnings)) => {
                    // The new song has patterns of its own.
                    if self.playing_alone().is_some() {
                        self.stop_playback();
                    }
                    self.song = song;
                    self.path = Some(path.to_path_buf());
                    self.dirty = false;
                    self.show_start();
                    self.cur_inst = 0;
                    self.inst_sel = 0;
                    // The new song may have fewer fields than the one that was open.
                    self.inst_field = 0;
                    self.song_field = 0;
                    if warnings.is_empty() {
                        self.info(format!("Opened {}", path.display()));
                    } else {
                        self.fail(warnings.join("; "));
                    }
                }
                Err(e) => self.fail(format!("{}: {e}", path.display())),
            },
            Err(e) => self.fail(format!("{}: {e}", path.display())),
        }
    }

    fn finish_prompt(&mut self) -> Option<Effect> {
        let Some(Dialog::Prompt(p)) = self.dialog.take() else {
            return None;
        };
        let text = p.buf.trim().to_string();
        if text.is_empty() {
            return None;
        }
        self.submit(p.kind, &text)
    }

    /// Does what a path or a name was asked for.
    fn submit(&mut self, kind: PromptKind, text: &str) -> Option<Effect> {
        match kind {
            PromptKind::Save => return Some(Effect::Save(text.into())),
            PromptKind::ExportAsm => return Some(Effect::ExportAsm(text.into())),
            PromptKind::ExportWav => return Some(Effect::ExportWav(text.into())),
            PromptKind::Open | PromptKind::ImportSample | PromptKind::ImportMidi => {
                return Some(Effect::Load {
                    kind,
                    path: text.into(),
                });
            }
            PromptKind::Title => {
                self.song.title = text.to_string();
                self.touch();
            }
            PromptKind::InstName => {
                if let Some(i) = self.song.instruments.get_mut(self.inst_sel) {
                    i.name = text.to_string();
                    self.touch();
                }
            }
        }
        None
    }

    /// Reads an existing file. A chosen path is passed on as it is: it need not be UTF-8, and
    /// writing it out as text could name another file.
    pub(super) fn submit_file(&mut self, kind: PromptKind, path: &Path) {
        match kind {
            PromptKind::Open => self.open_song(path),
            PromptKind::ImportSample => self.import_sample(path),
            PromptKind::ImportMidi => self.open_midi(path),
            _ => {}
        }
    }

    fn open_midi(&mut self, path: &Path) {
        let file = std::fs::read(path)
            .map_err(|e| e.to_string())
            .and_then(|data| MidiFile::parse(&data));
        match file {
            Ok(file) => {
                let parts = file.parts.len();
                // A tempo belongs to the whole song, so an arrangement keeps its own.
                let keep_tempo = self.song.patterns.len() > 1 || self.song.order.len() > 1;
                self.dialog = Some(Dialog::Midi(MidiPick {
                    file,
                    selected: 0,
                    assign: std::array::from_fn(|c| (c < parts).then_some(c).into_iter().collect()),
                    max_rows: IMPORT_ROWS,
                    keep_tempo,
                }));
            }
            Err(e) => self.fail(format!("{}: {e}", path.display())),
        }
    }

    pub(super) fn midi_key(&mut self, key: KeyEvent) -> Option<Effect> {
        midi_action(key).and_then(|action| self.apply_midi(action))
    }

    fn apply_midi(&mut self, action: MidiAction) -> Option<Effect> {
        use MidiAction as A;
        let Some(Dialog::Midi(pick)) = &mut self.dialog else {
            return None;
        };
        match action {
            A::PreviousPart => pick.selected = pick.selected.saturating_sub(1),
            A::NextPart => pick.selected = (pick.selected + 1).min(pick.file.parts.len() - 1),
            A::FewerRows => {
                pick.max_rows = pick
                    .max_rows
                    .saturating_sub(IMPORT_ROWS_STEP)
                    .max(IMPORT_ROWS_STEP);
            }
            A::MoreRows => pick.max_rows = (pick.max_rows + IMPORT_ROWS_STEP).min(MAX_ROWS),
            A::ToggleChannel(c) => {
                let channel = &mut pick.assign[c];
                if !channel.remove(&pick.selected) {
                    channel.insert(pick.selected);
                }
            }
            A::ToggleTempo => pick.keep_tempo = !pick.keep_tempo,
            A::ClearPart => {
                for channel in &mut pick.assign {
                    channel.remove(&pick.selected);
                }
            }
            A::Import => return self.import_midi(),
            A::Cancel => {
                self.dialog = None;
                self.info("Cancelled");
            }
        }
        None
    }

    /// Replaces the pattern on screen with the chosen parts.
    fn import_midi(&mut self) -> Option<Effect> {
        let Some(Dialog::Midi(pick)) = &self.dialog else {
            return None;
        };
        if pick.assign.iter().all(BTreeSet::is_empty) {
            self.fail("Give a part to a channel first, with 1 to 6");
            return None;
        }
        let keep_tempo = pick.keep_tempo;
        let mut imported =
            pick.file
                .import(&pick.assign, pick.max_rows, self.cur_inst, self.song.speed);
        if keep_tempo {
            // Nothing is said of a tempo that was not taken.
            imported.tick = self.song.tick;
            imported.speed = self.song.speed;
            imported.speed_changed = false;
            imported.tempo_approximated = false;
        }
        let summary = imported.summary();
        self.dialog = None;
        *self.pattern_mut() = imported.rows;
        self.song.tick = imported.tick;
        self.song.speed = imported.speed;
        // A file that is the whole song plays once. In an arrangement the loop is left alone.
        if self.song.order == [self.cur_pattern] {
            self.song.loop_to = None;
        } else {
            self.adjust_loop(self.cur_pattern, |row| row);
        }
        self.cur_row = 0;
        self.touch();
        self.info(summary);
        Some(Effect::Stop)
    }

    pub(super) fn import_sample(&mut self, typed: &Path) {
        let name = typed
            .file_stem()
            .map_or_else(|| "Sample".to_string(), |s| s.to_string_lossy().to_string());
        // A new instrument, or replace the sample of the selected one.
        let existing = self
            .song
            .instruments
            .get(self.inst_sel)
            .is_some_and(|i| matches!(i.source, Source::Sample { .. }));
        // A relative path is looked for from the working directory, then beside the song.
        let full = match self.base_dir() {
            Some(base) if typed.is_relative() && !typed.exists() => base.join(typed),
            _ => typed.to_path_buf(),
        };
        let full = resolve(&full);
        // The song file is text, so it can only name a sample by a path that is UTF-8.
        let Some(full) = full.to_str() else {
            self.fail(format!(
                "{}: rename it, its path is not UTF-8",
                full.display()
            ));
            return;
        };
        let attempt = Instrument::load_sample(&name, full, None, 39, 4);
        match attempt {
            Ok(inst) => {
                if existing {
                    if let Some(slot) = self.song.instruments.get_mut(self.inst_sel) {
                        let name = slot.name.clone();
                        *slot = Instrument { name, ..inst };
                    }
                } else if self.song.instruments.len() < MAX_INSTRUMENTS {
                    self.song.instruments.push(inst);
                    self.inst_sel = self.song.instruments.len() - 1;
                    self.cur_inst = self.inst_sel as u8;
                } else {
                    self.fail("too many instruments");
                    return;
                }
                self.touch();
                let (len, rate) = match &self.song.instruments[self.inst_sel].source {
                    Source::Sample { data, rate, .. } => (data.len(), *rate),
                    Source::Wave { .. } => (0, 0.0),
                };
                self.info(format!(
                    "Imported {len} bytes at {rate:.0} Hz; set the root note and decimation"
                ));
            }
            Err(e) => self.fail(e),
        }
    }

    pub(super) fn prompt_key(&mut self, key: KeyEvent) -> Option<Effect> {
        prompt_action(key).and_then(|action| self.apply_prompt(action))
    }

    fn apply_prompt(&mut self, action: PromptAction) -> Option<Effect> {
        use PromptAction as A;
        let Some(Dialog::Prompt(p)) = &mut self.dialog else {
            return None;
        };
        match action {
            A::Cancel => self.dialog = None,
            A::Accept => return self.finish_prompt(),
            A::Erase => {
                p.buf.pop();
            }
            A::Type(c) => p.buf.push(c),
        }
        None
    }
}
