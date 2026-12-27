//! The pattern screen: moving about the grid and entering notes and values.

use crossterm::event::KeyEvent;
use sirc_umf::song::{Cell, NoteCell, CHANNELS, FINE_MAX, FINE_MIN, MAX_NOTE, MAX_ROWS};

use crate::preview::RowMove;

use super::keys::{pattern_action, PatternAction};
use super::*;

impl App {
    fn move_row(&mut self, delta: i64) {
        let max = self.song.rows.len() as i64 - 1;
        self.cur_row = clamp_add(self.cur_row as i64, delta, 0, max) as usize;
    }

    pub(super) fn pattern_key(&mut self, key: KeyEvent) -> Option<Effect> {
        pattern_action(key, self.field).and_then(|action| self.apply_pattern(action))
    }

    fn apply_pattern(&mut self, action: PatternAction) -> Option<Effect> {
        use PatternAction as A;
        match action {
            A::MoveRows(delta) => self.move_row(delta),
            A::FirstRow => self.cur_row = 0,
            A::LastRow => self.cur_row = self.song.rows.len() - 1,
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
                if self.song.rows.len() < MAX_ROWS {
                    self.song
                        .rows
                        .insert(self.cur_row, [Cell::default(); CHANNELS]);
                    self.moved.push(RowMove::Inserted(self.cur_row));
                    if let Some(l) = &mut self.song.loop_row {
                        if *l >= self.cur_row {
                            *l += 1;
                        }
                    }
                    self.touch();
                }
            }
            A::DeleteRow => {
                if self.song.rows.len() > 1 {
                    self.song.rows.remove(self.cur_row);
                    self.moved.push(RowMove::Deleted(self.cur_row));
                    // The loop goes on starting at the same music.
                    let (gone, last) = (self.cur_row, self.song.rows.len() - 1);
                    self.song.loop_row = self
                        .song
                        .loop_row
                        .map(|l| (l - usize::from(l > gone)).min(last));
                    self.cur_row = gone.min(last);
                    self.touch();
                }
            }
            A::AppendRows => {
                // Append sixteen rows.
                let room = MAX_ROWS - self.song.rows.len();
                self.song.rows.extend(std::iter::repeat_n(
                    [Cell::default(); CHANNELS],
                    16.min(room),
                ));
                self.touch();
            }
            A::DuplicateRows => {
                let rows = self.song.rows.len();
                if rows * 2 > MAX_ROWS {
                    self.info(format!(
                        "No room to duplicate {rows} rows: a song holds {MAX_ROWS}"
                    ));
                } else {
                    self.song.rows.extend_from_within(..);
                    self.touch();
                    self.info(format!("Duplicated {rows} rows"));
                }
            }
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
            A::ToggleLoopRow => {
                self.song.loop_row = if self.song.loop_row == Some(self.cur_row) {
                    None
                } else {
                    Some(self.cur_row)
                };
                self.touch();
            }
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
        &mut self.song.rows[self.cur_row][self.cur_ch]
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
        let (inst_now, _) = self.state_at(self.cur_row, self.cur_ch);
        let want = self.cur_inst;
        let c = self.cell_mut();
        c.note = NoteCell::On(note);
        if c.inst.is_none() && inst_now != want {
            c.inst = Some(want);
        }
        let inst = c.inst.unwrap_or(inst_now);
        self.touch();
        self.move_row(1);
        Some(Effect::Audition {
            instrument: usize::from(inst),
            note,
            over_song: false,
        })
    }
}
