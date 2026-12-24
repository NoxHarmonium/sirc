//! What each key means: a key press becomes a named action, which the screen then applies.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use super::Field;

/// Something the user asked for on the pattern screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PatternAction {
    MoveRows(i64),
    FirstRow,
    LastRow,
    FieldLeft,
    FieldRight,
    NextChannel,
    PreviousChannel,
    InsertRow,
    DeleteRow,
    AppendRows,
    ToggleMute,
    ToggleSolo,
    ToggleLoopRow,
    OctaveDown,
    OctaveUp,
    PreviousInstrument,
    NextInstrument,
    TogglePlay,
    ClearField,
    NoteOff,
    /// A note, as semitones above C of the current octave.
    Note(i32),
    /// A hexadecimal digit typed in the instrument column.
    InstrumentDigit(u8),
    /// A decimal digit typed in the fine pitch column.
    FineDigit(u8),
    FineSign {
        negative: bool,
    },
}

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

/// The action `key` asks for on the pattern screen, with the cursor in `field`.
pub(super) fn pattern_action(key: KeyEvent, field: Field) -> Option<PatternAction> {
    use PatternAction as A;
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    Some(match key.code {
        KeyCode::Up => A::MoveRows(-1),
        KeyCode::Down => A::MoveRows(1),
        KeyCode::PageUp => A::MoveRows(-16),
        KeyCode::PageDown => A::MoveRows(16),
        KeyCode::Home => A::FirstRow,
        KeyCode::End => A::LastRow,
        KeyCode::Left => A::FieldLeft,
        KeyCode::Right => A::FieldRight,
        KeyCode::Tab => A::NextChannel,
        KeyCode::BackTab => A::PreviousChannel,
        KeyCode::Delete | KeyCode::Backspace => A::ClearField,
        KeyCode::Insert => A::InsertRow,
        KeyCode::Char('d') if ctrl => A::DeleteRow,
        KeyCode::Char('a') if ctrl => A::AppendRows,
        KeyCode::Char('\\') => A::ToggleMute,
        KeyCode::Char('/') => A::ToggleSolo,
        KeyCode::Char('l') => A::ToggleLoopRow,
        KeyCode::Char('[') => A::OctaveDown,
        KeyCode::Char(']') => A::OctaveUp,
        KeyCode::Char(';') => A::PreviousInstrument,
        KeyCode::Char('\'') => A::NextInstrument,
        KeyCode::Char(' ') => A::TogglePlay,
        KeyCode::Char(c) => return typed(c, field),
        _ => return None,
    })
}

/// What a character means in the column the cursor is in.
fn typed(c: char, field: Field) -> Option<PatternAction> {
    use PatternAction as A;
    if c == '.' {
        return Some(A::ClearField);
    }
    match field {
        Field::Note if c == '1' || c == '`' => Some(A::NoteOff),
        Field::Note => piano_key(c).map(A::Note),
        Field::Inst => c.to_digit(16).map(|d| A::InstrumentDigit(d as u8)),
        Field::Fine if c == '-' || c == '+' => Some(A::FineSign { negative: c == '-' }),
        Field::Fine => c.to_digit(10).map(|d| A::FineDigit(d as u8)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(code: KeyCode, modifiers: KeyModifiers) -> KeyEvent {
        KeyEvent::new(code, modifiers)
    }

    fn typed_in(c: char, field: Field) -> Option<PatternAction> {
        pattern_action(press(KeyCode::Char(c), KeyModifiers::NONE), field)
    }

    #[test]
    fn a_character_means_what_its_column_says() {
        use PatternAction as A;
        assert_eq!(typed_in('d', Field::Note), Some(A::Note(3)));
        assert_eq!(typed_in('d', Field::Inst), Some(A::InstrumentDigit(13)));
        assert_eq!(typed_in('d', Field::Fine), None);
        assert_eq!(typed_in('1', Field::Note), Some(A::NoteOff));
        assert_eq!(typed_in('1', Field::Inst), Some(A::InstrumentDigit(1)));
        assert_eq!(typed_in('1', Field::Fine), Some(A::FineDigit(1)));
        assert_eq!(
            typed_in('-', Field::Fine),
            Some(A::FineSign { negative: true })
        );
        for field in [Field::Note, Field::Inst, Field::Fine] {
            assert_eq!(typed_in('.', field), Some(A::ClearField));
            assert_eq!(typed_in('l', field), Some(A::ToggleLoopRow));
        }
    }

    #[test]
    fn control_changes_what_d_and_a_mean() {
        let ctrl = |c| pattern_action(press(KeyCode::Char(c), KeyModifiers::CONTROL), Field::Note);
        assert_eq!(ctrl('d'), Some(PatternAction::DeleteRow));
        assert_eq!(ctrl('a'), Some(PatternAction::AppendRows));
    }
}
