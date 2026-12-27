//! What each key means: a key press becomes a named action, which the screen then applies.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use super::{Field, Tab};

/// Something that can be asked for on any screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum GlobalAction {
    Quit,
    NewSong,
    Save,
    Open,
    ImportMidi,
    ExportAsm,
    ExportWav,
    ShowTab(Tab),
    /// List the keys.
    Help,
    PlayFromStart,
    PlayFromCursor,
    /// Play the pattern on screen round by itself.
    PlayPattern,
    PlayOnChip,
    Stop,
}

/// Something asked for while a line of text is being typed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PromptAction {
    Cancel,
    Accept,
    Erase,
    Type(char),
}

/// Something asked for while choosing the parts of a MIDI file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum MidiAction {
    PreviousPart,
    NextPart,
    FewerRows,
    MoreRows,
    /// Add the selected part to a channel, counted from 0, or take it off again.
    ToggleChannel(usize),
    ClearPart,
    ToggleTempo,
    Import,
    Cancel,
}

/// Something asked for in the Euclidean rhythm dialog.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum EuclidAction {
    PreviousField,
    NextField,
    /// Change the selected field by one step down (-1) or up (1), or by a big step.
    Adjust {
        direction: i64,
        big: bool,
    },
    Apply,
    Cancel,
}

/// Something the user asked for on the arrange screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ArrangeAction {
    PreviousEntry,
    NextEntry,
    /// Have the entry play the pattern before (-1) or after (1) the one it does.
    ChangePattern(i64),
    /// Play the entry's pattern again after it.
    RepeatEntry,
    /// Copy the entry's pattern to a new one, played after it.
    ClonePattern,
    /// Play a new, empty pattern after the entry.
    NewPattern,
    RemoveEntry,
    /// Move the entry one up (-1) or down (1).
    MoveEntry(i64),
    ToggleLoopEntry,
    Edit,
    DeleteUnusedPatterns,
    TogglePlay,
}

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
    /// Append a copy of every row.
    DuplicateRows,
    /// Open the Euclidean rhythm dialog for the channel.
    Euclid,
    PreviousPattern,
    NextPattern,
    /// Copy the pattern to a new one, played after it.
    ClonePattern,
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

/// Something the user asked for on the instruments screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum InstrumentAction {
    PreviousInstrument,
    NextInstrument,
    PreviousField,
    NextField,
    /// Change the selected field by one step down (-1) or up (1), or by a big step.
    Adjust {
        direction: i64,
        big: bool,
    },
    /// Open whatever edits the selected field, if anything does.
    Edit,
    NewInstrument,
    CopyInstrument,
    DeleteInstrument,
    ImportSample,
    /// Play a note, as semitones above C of the current octave.
    Audition(i32),
    OctaveDown,
    OctaveUp,
}

/// Something the user asked for on the song screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SongAction {
    MoveFields(i64),
    /// Change the selected field by one step down (-1) or up (1), or by a big step.
    Adjust {
        direction: i64,
        big: bool,
    },
    /// Open whatever edits the selected field, if anything does.
    Edit,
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

/// The action `key` asks for whatever the screen, if no dialog is open.
pub(super) fn global_action(key: KeyEvent) -> Option<GlobalAction> {
    use GlobalAction as A;
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    Some(match key.code {
        KeyCode::Char('q') if ctrl => A::Quit,
        KeyCode::Char('n') if ctrl => A::NewSong,
        KeyCode::Char('s') if ctrl => A::Save,
        KeyCode::Char('o') if ctrl => A::Open,
        KeyCode::Char('r') if ctrl => A::ImportMidi,
        KeyCode::Char('e') if ctrl => A::ExportAsm,
        KeyCode::Char('w') if ctrl => A::ExportWav,
        KeyCode::Char('?') => A::Help,
        KeyCode::F(1) => A::ShowTab(Tab::Pattern),
        KeyCode::F(2) => A::ShowTab(Tab::Instruments),
        KeyCode::F(3) => A::ShowTab(Tab::Song),
        KeyCode::F(4) => A::ShowTab(Tab::Arrange),
        KeyCode::F(5) => A::PlayFromStart,
        KeyCode::F(6) => A::PlayFromCursor,
        KeyCode::F(8) => A::PlayOnChip,
        KeyCode::F(9) => A::PlayPattern,
        KeyCode::F(7) | KeyCode::Esc => A::Stop,
        _ => return None,
    })
}

/// The action `key` asks for in the text prompt.
pub(super) fn prompt_action(key: KeyEvent) -> Option<PromptAction> {
    use PromptAction as A;
    Some(match key.code {
        KeyCode::Esc => A::Cancel,
        KeyCode::Enter => A::Accept,
        KeyCode::Backspace => A::Erase,
        KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => A::Type(c),
        _ => return None,
    })
}

/// The action `key` asks for in the MIDI picker.
pub(super) fn midi_action(key: KeyEvent) -> Option<MidiAction> {
    use MidiAction as A;
    Some(match key.code {
        KeyCode::Up => A::PreviousPart,
        KeyCode::Down => A::NextPart,
        KeyCode::Left => A::FewerRows,
        KeyCode::Right => A::MoreRows,
        KeyCode::Char(c @ '1'..='6') => A::ToggleChannel(c as usize - '1' as usize),
        KeyCode::Char('0') => A::ClearPart,
        KeyCode::Char('t') => A::ToggleTempo,
        KeyCode::Enter => A::Import,
        KeyCode::Esc => A::Cancel,
        _ => return None,
    })
}

/// The action `key` asks for in the Euclidean rhythm dialog.
pub(super) fn euclid_action(key: KeyEvent) -> Option<EuclidAction> {
    use EuclidAction as A;
    let big = key.modifiers.contains(KeyModifiers::SHIFT);
    Some(match key.code {
        KeyCode::Up => A::PreviousField,
        KeyCode::Down => A::NextField,
        KeyCode::Left => A::Adjust { direction: -1, big },
        KeyCode::Right => A::Adjust { direction: 1, big },
        KeyCode::Enter => A::Apply,
        KeyCode::Esc => A::Cancel,
        _ => return None,
    })
}

/// The action `key` asks for on the arrange screen.
pub(super) fn arrange_action(key: KeyEvent) -> Option<ArrangeAction> {
    use ArrangeAction as A;
    Some(match key.code {
        KeyCode::Up => A::PreviousEntry,
        KeyCode::Down => A::NextEntry,
        KeyCode::Left => A::ChangePattern(-1),
        KeyCode::Right => A::ChangePattern(1),
        KeyCode::Char('a') | KeyCode::Insert => A::RepeatEntry,
        KeyCode::Char('k') => A::ClonePattern,
        KeyCode::Char('n') => A::NewPattern,
        KeyCode::Delete | KeyCode::Backspace => A::RemoveEntry,
        KeyCode::Char('[') => A::MoveEntry(-1),
        KeyCode::Char(']') => A::MoveEntry(1),
        KeyCode::Char('l') => A::ToggleLoopEntry,
        KeyCode::Enter => A::Edit,
        KeyCode::Char('x') => A::DeleteUnusedPatterns,
        KeyCode::Char(' ') => A::TogglePlay,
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
        KeyCode::Char('p') if ctrl => A::DuplicateRows,
        KeyCode::Char('g') if ctrl => A::Euclid,
        KeyCode::Char('k') if ctrl => A::ClonePattern,
        KeyCode::Char('<') => A::PreviousPattern,
        KeyCode::Char('>') => A::NextPattern,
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

/// The action `key` asks for on the instruments screen.
pub(super) fn instrument_action(key: KeyEvent) -> Option<InstrumentAction> {
    use InstrumentAction as A;
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    let big = key.modifiers.contains(KeyModifiers::SHIFT);
    Some(match key.code {
        KeyCode::PageUp => A::PreviousInstrument,
        KeyCode::PageDown => A::NextInstrument,
        KeyCode::Up => A::PreviousField,
        KeyCode::Down => A::NextField,
        KeyCode::Left => A::Adjust { direction: -1, big },
        KeyCode::Right => A::Adjust { direction: 1, big },
        KeyCode::Enter => A::Edit,
        // The commands are on keys that are not part of the piano, so that auditioning a note
        // cannot change the list.
        KeyCode::Char('a') if !ctrl => A::NewInstrument,
        KeyCode::Char('k') if !ctrl => A::CopyInstrument,
        KeyCode::Char('f') if !ctrl => A::ImportSample,
        KeyCode::Delete | KeyCode::Backspace => A::DeleteInstrument,
        KeyCode::Char('[') => A::OctaveDown,
        KeyCode::Char(']') => A::OctaveUp,
        KeyCode::Char(c) => return piano_key(c).map(A::Audition),
        _ => return None,
    })
}

/// The action `key` asks for on the song screen.
pub(super) fn song_action(key: KeyEvent) -> Option<SongAction> {
    use SongAction as A;
    let big = key.modifiers.contains(KeyModifiers::SHIFT);
    Some(match key.code {
        KeyCode::Up => A::MoveFields(-1),
        KeyCode::Down => A::MoveFields(1),
        KeyCode::PageUp => A::MoveFields(-5),
        KeyCode::PageDown => A::MoveFields(5),
        KeyCode::Left => A::Adjust { direction: -1, big },
        KeyCode::Right => A::Adjust { direction: 1, big },
        KeyCode::Enter => A::Edit,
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
    fn no_instrument_command_is_on_a_piano_key() {
        use InstrumentAction as A;
        let key = |c| instrument_action(press(KeyCode::Char(c), KeyModifiers::NONE));
        for (c, action) in [
            ('a', A::NewInstrument),
            ('k', A::CopyInstrument),
            ('f', A::ImportSample),
        ] {
            assert_eq!(key(c), Some(action));
            assert_eq!(piano_key(c), None, "{c}");
        }
        for c in ('a'..='z').chain('0'..='9') {
            if piano_key(c).is_some() {
                assert!(matches!(key(c), Some(A::Audition(_))), "{c}");
            }
        }
    }

    #[test]
    fn shift_makes_a_step_big() {
        let right = |modifiers| song_action(press(KeyCode::Right, modifiers));
        let step = |big| Some(SongAction::Adjust { direction: 1, big });
        assert_eq!(right(KeyModifiers::NONE), step(false));
        assert_eq!(right(KeyModifiers::SHIFT), step(true));
    }

    #[test]
    fn the_file_keys_need_control_and_the_function_keys_do_not() {
        let q = |modifiers| global_action(press(KeyCode::Char('q'), modifiers));
        assert_eq!(q(KeyModifiers::CONTROL), Some(GlobalAction::Quit));
        assert_eq!(q(KeyModifiers::NONE), None);
        assert_eq!(
            global_action(press(KeyCode::F(5), KeyModifiers::SHIFT)),
            Some(GlobalAction::PlayFromStart)
        );
    }

    #[test]
    fn control_is_not_typed_into_a_prompt() {
        let a = |modifiers| prompt_action(press(KeyCode::Char('a'), modifiers));
        assert_eq!(a(KeyModifiers::NONE), Some(PromptAction::Type('a')));
        assert_eq!(a(KeyModifiers::CONTROL), None);
    }

    #[test]
    fn control_changes_what_d_and_a_mean() {
        let ctrl = |c| pattern_action(press(KeyCode::Char(c), KeyModifiers::CONTROL), Field::Note);
        assert_eq!(ctrl('d'), Some(PatternAction::DeleteRow));
        assert_eq!(ctrl('a'), Some(PatternAction::AppendRows));
        assert_eq!(ctrl('p'), Some(PatternAction::DuplicateRows));
    }
}
