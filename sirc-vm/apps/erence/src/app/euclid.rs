//! The Euclidean rhythm dialog: fills a channel's notes with evenly spread hits.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use sirc_umf::rhythm::euclidean;
use sirc_umf::song::{note_name, NoteCell, MAX_NOTE};

use super::keys::{euclid_action, piano_key, EuclidAction};
use super::*;

/// The longest cycle offered.
const MAX_STEPS: usize = 64;

/// The dialog's fields, in the order they are shown.
const FIELDS: usize = 6;

/// What the dialog is set to. It is kept from one use to the next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Euclid {
    pub hits: usize,
    pub steps: usize,
    pub rotate: usize,
    pub note: u8,
    pub inst: u8,
    /// Rows after a hit to stop the note, or 0 to let it ring.
    pub gate: usize,
    pub field: usize,
}

impl Default for Euclid {
    fn default() -> Self {
        Self {
            hits: 3,
            steps: 8,
            rotate: 0,
            note: 39,
            inst: 0,
            gate: 0,
            field: 0,
        }
    }
}

impl Euclid {
    /// (label, value) for each field.
    #[must_use]
    pub fn fields(&self) -> [(&'static str, String); FIELDS] {
        let gate = match self.gate {
            0 => "never".to_string(),
            1 => "after 1 row".to_string(),
            n => format!("after {n} rows"),
        };
        [
            ("Hits", self.hits.to_string()),
            ("Steps (rows)", self.steps.to_string()),
            ("Rotate", self.rotate.to_string()),
            ("Note", note_name(self.note)),
            ("Instrument", format!("{:02X}", self.inst)),
            ("Note off", gate),
        ]
    }

    /// One cycle, as `x` for a hit and `.` for a rest.
    #[must_use]
    pub fn preview(&self) -> String {
        euclidean(self.hits, self.steps, self.rotate)
            .into_iter()
            .map(|hit| if hit { 'x' } else { '.' })
            .collect()
    }

    fn adjust(&mut self, direction: i64, big: bool, last_inst: u8) {
        let step = |v: usize, by: i64, lo: usize, hi: usize| {
            clamp_add(v as i64, direction * by, lo as i64, hi as i64) as usize
        };
        let by = if big { 4 } else { 1 };
        match self.field {
            0 => self.hits = step(self.hits, by, 0, self.steps),
            1 => self.steps = step(self.steps, by, 1, MAX_STEPS),
            2 => self.rotate = step(self.rotate, by, 0, MAX_STEPS),
            3 => {
                let by = if big { 12 } else { 1 };
                self.note = step(usize::from(self.note), by, 0, usize::from(MAX_NOTE)) as u8;
            }
            4 => {
                self.inst = step(usize::from(self.inst), by, 0, usize::from(last_inst)) as u8;
            }
            _ => self.gate = step(self.gate, by, 0, MAX_STEPS),
        }
        // Fewer steps may leave too many hits, or a rotation past the end.
        self.hits = self.hits.min(self.steps);
        self.rotate = self.rotate.min(self.steps - 1);
    }
}

impl App {
    pub(super) fn open_euclid(&mut self) {
        let mut e = self.euclid;
        e.inst = self.cur_inst;
        e.field = 0;
        self.dialog = Some(Dialog::Euclid(e));
    }

    pub(super) fn euclid_key(&mut self, key: KeyEvent) {
        let last_inst = self.song.instruments.len().saturating_sub(1) as u8;
        let octave = self.octave;
        let Some(Dialog::Euclid(e)) = &mut self.dialog else {
            return;
        };
        // The piano sets the note, from whichever field. A key held with Ctrl or Alt is a command
        // that the dialog does not have, not a note.
        let command = key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT);
        if let KeyCode::Char(c) = key.code {
            if command {
                return;
            }
            if let Some(semitone) = piano_key(c) {
                let note = i32::from(octave) * 12 - 9 + semitone;
                if (0..=i32::from(MAX_NOTE)).contains(&note) {
                    e.note = note as u8;
                }
                return;
            }
        }
        match euclid_action(key) {
            Some(EuclidAction::PreviousField) => e.field = e.field.saturating_sub(1),
            Some(EuclidAction::NextField) => e.field = (e.field + 1).min(FIELDS - 1),
            Some(EuclidAction::Adjust { direction, big }) => e.adjust(direction, big, last_inst),
            Some(EuclidAction::Apply) => {
                self.euclid = *e;
                self.dialog = None;
                self.ask_to_apply_euclid();
            }
            Some(EuclidAction::Cancel) => {
                self.euclid = *e;
                self.dialog = None;
                self.info("Cancelled");
            }
            None => {}
        }
    }

    /// Applies the rhythm, after asking if the channel already holds notes or instruments.
    fn ask_to_apply_euclid(&mut self) {
        let ch = self.cur_ch;
        let empty = self
            .pattern()
            .iter()
            .all(|row| row[ch].note == NoteCell::None && row[ch].inst.is_none());
        if empty {
            self.apply_euclid();
            return;
        }
        let question = format!(
            "Replace CH{}'s notes and instruments in all {} rows? There is no undo: press y",
            ch + 1,
            self.pattern().len()
        );
        self.armed = Some(Confirm::Euclid);
        self.fail(question);
    }

    /// Replaces the notes and instruments of the cursor's channel with the rhythm, repeated from
    /// the first row to the last. Fine pitch is left as it is.
    pub(super) fn apply_euclid(&mut self) {
        let e = self.euclid;
        let cycle = euclidean(e.hits, e.steps, e.rotate);
        let ch = self.cur_ch;
        // Rows since the last hit.
        let mut since = None;
        let mut first = true;
        for (r, row) in self.pattern_mut().iter_mut().enumerate() {
            let cell = &mut row[ch];
            cell.inst = None;
            if cycle[r % cycle.len()] {
                cell.note = NoteCell::On(e.note);
                cell.inst = first.then_some(e.inst);
                first = false;
                since = Some(0);
            } else {
                since = since.map(|n| n + 1);
                cell.note = if e.gate > 0 && since == Some(e.gate) {
                    NoteCell::Off
                } else {
                    NoteCell::None
                };
            }
        }
        self.touch();
        self.info(format!(
            "Channel {}: {} hits in {} steps",
            ch + 1,
            e.hits,
            e.steps
        ));
    }
}
