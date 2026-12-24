//! The pattern screen: moving about the grid and entering notes and values.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use sirc_umf::song::{Cell, NoteCell, CHANNELS, FINE_MAX, FINE_MIN, MAX_NOTE, MAX_ROWS};

use crate::preview::RowMove;

use super::*;

/// Semitone offset above C of the octave for a piano-layout key.
pub(super) fn piano_key(c: char) -> Option<i32> {
    Some(match c {
        'z' => 0,
        's' => 1,
        'x' => 2,
        'd' => 3,
        'c' => 4,
        'v' => 5,
        'g' => 6,
        'b' => 7,
        'h' => 8,
        'n' => 9,
        'j' => 10,
        'm' => 11,
        'q' => 12,
        '2' => 13,
        'w' => 14,
        '3' => 15,
        'e' => 16,
        'r' => 17,
        '5' => 18,
        't' => 19,
        '6' => 20,
        'y' => 21,
        '7' => 22,
        'u' => 23,
        'i' => 24,
        '9' => 25,
        'o' => 26,
        '0' => 27,
        'p' => 28,
        _ => return None,
    })
}

impl App {
    fn move_row(&mut self, delta: i64) {
        let max = self.song.rows.len() as i64 - 1;
        self.cur_row = clamp_add(self.cur_row as i64, delta, 0, max) as usize;
    }

    pub(super) fn pattern_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Up => self.move_row(-1),
            KeyCode::Down => self.move_row(1),
            KeyCode::PageUp => self.move_row(-16),
            KeyCode::PageDown => self.move_row(16),
            KeyCode::Home => self.cur_row = 0,
            KeyCode::End => self.cur_row = self.song.rows.len() - 1,
            KeyCode::Left => {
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
            KeyCode::Right => {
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
            KeyCode::Tab => {
                self.cur_ch = (self.cur_ch + 1) % CHANNELS;
                self.field = Field::Note;
            }
            KeyCode::BackTab => {
                self.cur_ch = (self.cur_ch + CHANNELS - 1) % CHANNELS;
                self.field = Field::Note;
            }
            KeyCode::Delete | KeyCode::Backspace => self.clear_field(),
            KeyCode::Insert => {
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
            KeyCode::Char('d') if key.modifiers.contains(KeyModifiers::CONTROL) => {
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
            KeyCode::Char('a') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                // Append sixteen rows.
                let room = MAX_ROWS - self.song.rows.len();
                self.song.rows.extend(std::iter::repeat_n(
                    [Cell::default(); CHANNELS],
                    16.min(room),
                ));
                self.touch();
            }
            KeyCode::Char('\\') => {
                self.mute[self.cur_ch] = !self.mute[self.cur_ch];
                let m = self.mute[self.cur_ch];
                self.info(format!(
                    "Channel {} {}",
                    self.cur_ch + 1,
                    if m { "muted" } else { "unmuted" }
                ));
            }
            KeyCode::Char('/') => {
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
            KeyCode::Char('l') => {
                self.song.loop_row = if self.song.loop_row == Some(self.cur_row) {
                    None
                } else {
                    Some(self.cur_row)
                };
                self.touch();
            }
            KeyCode::Char('[') => self.octave = self.octave.saturating_sub(1).max(1),
            KeyCode::Char(']') => self.octave = (self.octave + 1).min(9),
            KeyCode::Char(';') => {
                self.cur_inst = self.cur_inst.saturating_sub(1);
            }
            KeyCode::Char('\'') => {
                let max = self.song.instruments.len().saturating_sub(1) as u8;
                self.cur_inst = (self.cur_inst + 1).min(max);
            }
            KeyCode::Char(' ') => {
                if self.playing() {
                    self.stop_playback();
                } else {
                    self.start_playback(0);
                }
            }
            KeyCode::Char(c) => self.enter_char(c),
            _ => {}
        }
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

    fn enter_char(&mut self, ch: char) {
        match self.field {
            Field::Note => self.enter_note(ch),
            Field::Inst => {
                if let Some(d) = ch.to_digit(16) {
                    let old = self.cell_mut().inst.unwrap_or(0);
                    let max = self.song.instruments.len().saturating_sub(1) as u8;
                    let new = ((old & 0x0F) << 4) | d as u8;
                    let new = if new > max { d as u8 } else { new };
                    self.cell_mut().inst = Some(new.min(max));
                    self.touch();
                } else if ch == '.' {
                    self.clear_field();
                }
            }
            Field::Fine => {
                if let Some(d) = ch.to_digit(10) {
                    let old = i32::from(self.cell_mut().fine.unwrap_or(0));
                    let neg = old < 0;
                    let mag = (old.abs() * 10 + d as i32).min(4096);
                    let v = if neg { -mag } else { mag };
                    self.cell_mut().fine = Some((v as i16).clamp(FINE_MIN, FINE_MAX));
                    self.touch();
                } else if ch == '-' || ch == '+' {
                    let old = self.cell_mut().fine.unwrap_or(0);
                    let v = if ch == '-' { -old.abs() } else { old.abs() };
                    self.cell_mut().fine = Some(v.clamp(FINE_MIN, FINE_MAX));
                    self.touch();
                } else if ch == '.' {
                    self.clear_field();
                }
            }
        }
    }

    fn enter_note(&mut self, ch: char) {
        if ch == '1' || ch == '`' {
            self.cell_mut().note = NoteCell::Off;
            self.touch();
            self.move_row(1);
            return;
        }
        if ch == '.' {
            self.clear_field();
            return;
        }
        let Some(semi) = piano_key(ch) else { return };
        let note = i32::from(self.octave) * 12 - 9 + semi;
        if !(0..=i32::from(MAX_NOTE)).contains(&note) {
            return;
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
        // A preview of the note would replace the song that is playing.
        if self.play.is_none() || !self.playing() {
            self.audition(usize::from(inst), note);
        }
        self.move_row(1);
    }
}
