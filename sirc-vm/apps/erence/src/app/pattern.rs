//! The pattern screen: moving about the grid and entering notes and values.

use crossterm::event::KeyEvent;
use sirc_umf::song::{Cell, NoteCell, Position, CHANNELS, FINE_MAX, FINE_MIN, MAX_NOTE, MAX_ROWS};

use crate::preview::RowMove;

use super::keys::{pattern_action, PatternAction};
use super::*;

impl App {
    fn move_row(&mut self, delta: i64) {
        let max = self.pattern().len() as i64 - 1;
        self.cur_row = clamp_add(self.cur_row as i64, delta, 0, max) as usize;
    }

    /// The played row that the pattern on screen starts at, for each place it is being played.
    fn played_at(&self) -> Vec<usize> {
        match self.playing_alone() {
            Some(pattern) if pattern == self.cur_pattern => vec![0],
            Some(_) => Vec::new(),
            None => (0..self.song.order.len())
                .filter(|&e| self.song.order[e] == self.cur_pattern)
                .map(|e| self.song.entry_start(e))
                .collect(),
        }
    }

    /// Tells the preview of rows put into the pattern on screen, once they are in.
    fn rows_inserted(&mut self, rows: std::ops::Range<usize>) {
        // One place at a time, so that each counts the rows put in before it.
        for start in self.played_at() {
            let moves = rows.clone().map(|row| RowMove::Inserted(start + row));
            self.moved.extend(moves);
        }
    }

    /// Tells the preview of a row about to be taken out of the pattern on screen.
    fn row_deleted(&mut self, row: usize) {
        for (gone, start) in self.played_at().into_iter().enumerate() {
            self.moved.push(RowMove::Deleted(start + row - gone));
        }
    }

    pub(super) fn pattern_key(&mut self, key: KeyEvent) -> Option<Effect> {
        pattern_action(key, self.field).and_then(|action| self.apply_pattern(action))
    }

    fn apply_pattern(&mut self, action: PatternAction) -> Option<Effect> {
        use PatternAction as A;
        match action {
            A::MoveRows(delta) => self.move_row(delta),
            A::FirstRow => self.cur_row = 0,
            A::LastRow => self.cur_row = self.pattern().len() - 1,
            A::FieldLeft => {
                self.field = match self.field {
                    Field::Note => {
                        if self.cur_ch > 0 {
                            self.cur_ch -= 1;
                            Field::Fine
                        } else {
                            Field::Note
                        }
                    }
                    Field::Inst => Field::Note,
                    Field::Fine => Field::Inst,
                };
            }
            A::FieldRight => {
                self.field = match self.field {
                    Field::Note => Field::Inst,
                    Field::Inst => Field::Fine,
                    Field::Fine => {
                        if self.cur_ch + 1 < CHANNELS {
                            self.cur_ch += 1;
                            Field::Note
                        } else {
                            Field::Fine
                        }
                    }
                };
            }
            A::NextChannel => {
                self.cur_ch = (self.cur_ch + 1) % CHANNELS;
                self.field = Field::Note;
            }
            A::PreviousChannel => {
                self.cur_ch = (self.cur_ch + CHANNELS - 1) % CHANNELS;
                self.field = Field::Note;
            }
            A::InsertRow => {
                if self.pattern().len() < MAX_ROWS {
                    let at = self.cur_row;
                    self.pattern_mut().insert(at, [Cell::default(); CHANNELS]);
                    self.rows_inserted(at..at + 1);
                    self.adjust_loop(self.cur_pattern, |l| l + usize::from(l >= at));
                    self.touch();
                }
            }
            A::DeleteRow => {
                if self.pattern().len() > 1 {
                    let gone = self.cur_row;
                    self.row_deleted(gone);
                    self.pattern_mut().remove(gone);
                    // The loop goes on starting at the same music.
                    self.adjust_loop(self.cur_pattern, |l| l - usize::from(l > gone));
                    self.cur_row = gone.min(self.pattern().len() - 1);
                    self.touch();
                }
            }
            A::AppendRows => {
                // Append sixteen rows.
                let (at, more) = (
                    self.pattern().len(),
                    16.min(MAX_ROWS - self.pattern().len()),
                );
                self.pattern_mut()
                    .extend(std::iter::repeat_n([Cell::default(); CHANNELS], more));
                self.rows_inserted(at..at + more);
                self.touch();
            }
            A::DuplicateRows => {
                let rows = self.pattern().len();
                if rows * 2 > MAX_ROWS {
                    self.info(format!(
                        "No room to duplicate {rows} rows: a pattern holds {MAX_ROWS}"
                    ));
                } else {
                    self.pattern_mut().extend_from_within(..);
                    self.rows_inserted(rows..rows * 2);
                    self.touch();
                    self.info(format!("Duplicated {rows} rows"));
                }
            }
            A::PreviousPattern => self.show_pattern(self.cur_pattern.saturating_sub(1)),
            A::NextPattern => {
                let last = self.song.patterns.len() - 1;
                self.show_pattern((self.cur_pattern + 1).min(last));
            }
            A::ClonePattern => self.clone_pattern(),
            A::Euclid => self.open_euclid(),
            A::ToggleMute => {
                self.mute[self.cur_ch] = !self.mute[self.cur_ch];
                let m = self.mute[self.cur_ch];
                self.info(format!(
                    "Channel {} {}",
                    self.cur_ch + 1,
                    if m { "muted" } else { "unmuted" }
                ));
            }
            A::ToggleSolo => {
                self.solo = if self.solo == Some(self.cur_ch) {
                    None
                } else {
                    Some(self.cur_ch)
                };
                let s = self.solo;
                self.info(match s {
                    Some(c) => format!("Solo channel {}", c + 1),
                    None => "Solo off".to_string(),
                });
            }
            A::ToggleLoopRow => match self.entry_of_current() {
                Some(entry) => {
                    let here = Position {
                        entry,
                        row: self.cur_row,
                    };
                    self.song.loop_to = (self.song.loop_to != Some(here)).then_some(here);
                    self.touch();
                }
                None => self.fail("This pattern is not in the order, so the song cannot loop here"),
            },
            A::OctaveDown => self.octave = self.octave.saturating_sub(1).max(1),
            A::OctaveUp => self.octave = (self.octave + 1).min(9),
            A::PreviousInstrument => {
                self.cur_inst = self.cur_inst.saturating_sub(1);
            }
            A::NextInstrument => {
                let max = self.song.instruments.len().saturating_sub(1) as u8;
                self.cur_inst = (self.cur_inst + 1).min(max);
            }
            A::TogglePlay => return Some(Effect::TogglePlay),
            A::ClearField => self.clear_field(),
            A::NoteOff => self.note_off(),
            A::Note(semitone) => return self.enter_note(semitone),
            A::InstrumentDigit(digit) => self.enter_instrument(digit),
            A::FineDigit(digit) => self.enter_fine(digit),
            A::FineSign { negative } => self.set_fine_sign(negative),
        }
        None
    }

    fn cell_mut(&mut self) -> &mut Cell {
        &mut self.song.patterns[self.cur_pattern][self.cur_row][self.cur_ch]
    }

    fn clear_field(&mut self) {
        let field = self.field;
        let c = self.cell_mut();
        match field {
            Field::Note => c.note = NoteCell::None,
            Field::Inst => c.inst = None,
            Field::Fine => c.fine = None,
        }
        self.touch();
    }

    fn enter_instrument(&mut self, digit: u8) {
        let old = self.cell_mut().inst.unwrap_or(0);
        let max = self.song.instruments.len().saturating_sub(1) as u8;
        let new = ((old & 0x0F) << 4) | digit;
        let new = if new > max { digit } else { new };
        let new = new.min(max);
        self.cell_mut().inst = Some(new);
        // The next notes use it too, or they would switch back to the one selected before.
        self.cur_inst = new;
        self.touch();
    }

    fn enter_fine(&mut self, digit: u8) {
        let old = i32::from(self.cell_mut().fine.unwrap_or(0));
        let neg = old < 0;
        let mag = (old.abs() * 10 + i32::from(digit)).min(4096);
        let v = if neg { -mag } else { mag };
        self.cell_mut().fine = Some((v as i16).clamp(FINE_MIN, FINE_MAX));
        self.touch();
    }

    fn set_fine_sign(&mut self, negative: bool) {
        let old = self.cell_mut().fine.unwrap_or(0);
        let v = if negative { -old.abs() } else { old.abs() };
        self.cell_mut().fine = Some(v.clamp(FINE_MIN, FINE_MAX));
        self.touch();
    }

    fn note_off(&mut self) {
        self.cell_mut().note = NoteCell::Off;
        self.touch();
        self.move_row(1);
    }

    fn enter_note(&mut self, semi: i32) -> Option<Effect> {
        let note = i32::from(self.octave) * 12 - 9 + semi;
        if !(0..=i32::from(MAX_NOTE)).contains(&note) {
            return None;
        }
        let note = note as u8;
        // Select the current instrument for this note if the column is not already using it.
        let inst_now = self.instrument_at(self.cur_row, self.cur_ch);
        let want = self.cur_inst;
        let c = self.cell_mut();
        c.note = NoteCell::On(note);
        if c.inst.is_none() && inst_now != Some(want) {
            c.inst = Some(want);
        }
        let inst = c.inst.or(inst_now).unwrap_or(want);
        self.touch();
        self.move_row(1);
        Some(Effect::Audition {
            instrument: usize::from(inst),
            note,
            over_song: false,
        })
    }
}
