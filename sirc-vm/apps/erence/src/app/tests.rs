//! Tests of the editor, driven by key presses without a terminal.

use super::effect::Effect;
use super::*;
use crate::audio::NullAudio;
use crate::preview::{RowMove, SampleSource};
use crossterm::event::{KeyEventKind, KeyEventState};
use sirc_umf::compile::{self, RenderOpts};
use sirc_umf::song::{Cell, NoteCell, Position, Source, WaveKind, CHANNELS, MAX_ROWS};
use std::path::Path;

fn key(c: KeyCode) -> KeyEvent {
    KeyEvent {
        code: c,
        modifiers: KeyModifiers::NONE,
        kind: KeyEventKind::Press,
        state: KeyEventState::NONE,
    }
}

fn ctrl(c: char) -> KeyEvent {
    KeyEvent {
        modifiers: KeyModifiers::CONTROL,
        ..key(KeyCode::Char(c))
    }
}

fn app() -> App {
    App::new(Song::default(), None, Box::new(NullAudio::default()))
}

fn type_keys(a: &mut App, s: &str) {
    for c in s.chars() {
        a.handle_key(key(KeyCode::Char(c)));
    }
}

#[test]
fn piano_keys_enter_notes_and_advance() {
    let mut a = app();
    type_keys(&mut a, "z"); // C-4
    assert_eq!(a.song.patterns[0][0][0].note, NoteCell::On(39));
    assert_eq!(a.cur_row, 1);
    type_keys(&mut a, "q"); // C-5
    assert_eq!(a.song.patterns[0][1][0].note, NoteCell::On(51));
    assert!(a.dirty);
}

#[test]
fn octave_keys_shift_notes() {
    let mut a = app();
    type_keys(&mut a, "]z");
    assert_eq!(a.song.patterns[0][0][0].note, NoteCell::On(51));
    type_keys(&mut a, "[[z");
    assert_eq!(a.song.patterns[0][1][0].note, NoteCell::On(27));
}

#[test]
fn note_off_and_clear() {
    let mut a = app();
    type_keys(&mut a, "1");
    assert_eq!(a.song.patterns[0][0][0].note, NoteCell::Off);
    a.handle_key(key(KeyCode::Up));
    a.handle_key(key(KeyCode::Delete));
    assert_eq!(a.song.patterns[0][0][0].note, NoteCell::None);
}

#[test]
fn current_instrument_is_written_when_it_changes() {
    let mut a = app();
    a.cur_inst = 2;
    type_keys(&mut a, "z");
    assert_eq!(a.song.patterns[0][0][0].inst, Some(2));
    // The same instrument again needs no new instrument cell.
    type_keys(&mut a, "x");
    assert_eq!(a.song.patterns[0][1][0].inst, None);
}

#[test]
fn instrument_and_fine_fields_take_typed_values() {
    let mut a = app();
    a.handle_key(key(KeyCode::Right));
    type_keys(&mut a, "2");
    assert_eq!(a.song.patterns[0][0][0].inst, Some(2));
    a.handle_key(key(KeyCode::Right));
    type_keys(&mut a, "125-");
    assert_eq!(a.song.patterns[0][0][0].fine, Some(-125));
    type_keys(&mut a, "9999");
    assert_eq!(a.song.patterns[0][0][0].fine, Some(-4096));
}

#[test]
fn movement_wraps_between_channels() {
    let mut a = app();
    for _ in 0..3 {
        a.handle_key(key(KeyCode::Right));
    }
    assert_eq!((a.cur_ch, a.field), (1, Field::Note));
    a.handle_key(key(KeyCode::Left));
    assert_eq!((a.cur_ch, a.field), (0, Field::Fine));
    a.handle_key(key(KeyCode::Tab));
    assert_eq!(a.cur_ch, 1);
}

#[test]
fn insert_and_delete_rows_keep_the_loop_row() {
    let mut a = app();
    a.song.loop_to = Some(Position { entry: 0, row: 4 });
    a.cur_row = 2;
    a.handle_key(key(KeyCode::Insert));
    assert_eq!(a.song.patterns[0].len(), 33);
    assert_eq!(a.song.loop_row(), Some(5));
    a.handle_key(ctrl('d'));
    assert_eq!(a.song.patterns[0].len(), 32);
    assert_eq!(a.song.loop_row(), Some(4), "deleted above it");
    // Deleting the loop row itself, or one below it, leaves the number.
    for row in [4, 9] {
        a.cur_row = row;
        a.handle_key(ctrl('d'));
        assert_eq!(a.song.loop_row(), Some(4), "deleted row {row}");
    }
    // Unless it was the last row.
    a.song.loop_to = Some(Position {
        entry: 0,
        row: a.song.patterns[0].len() - 1,
    });
    a.cur_row = a.song.patterns[0].len() - 1;
    a.handle_key(ctrl('d'));
    assert_eq!(a.song.loop_row(), Some(a.song.patterns[0].len() - 1));
}

#[test]
fn duplicating_appends_a_copy_of_every_row_while_there_is_room() {
    let mut a = app();
    a.song.loop_to = Some(Position { entry: 0, row: 4 });
    type_keys(&mut a, "z");
    let before = a.song.patterns[0].clone();
    a.handle_key(ctrl('p'));
    assert_eq!(a.song.patterns[0].len(), 64);
    assert_eq!(a.song.patterns[0][..32], before[..]);
    assert_eq!(a.song.patterns[0][32..], before[..]);
    assert_eq!(a.song.loop_row(), Some(4));
    // A copy that would not fit whole is not made at all.
    a.song.patterns[0].resize(MAX_ROWS / 2 + 1, before[0]);
    a.handle_key(ctrl('p'));
    assert_eq!(a.song.patterns[0].len(), MAX_ROWS / 2 + 1);
    assert!(a.status.contains("No room"), "{}", a.status);
}

#[test]
fn loop_row_toggles() {
    let mut a = app();
    a.cur_row = 3;
    type_keys(&mut a, "l");
    assert_eq!(a.song.loop_row(), Some(3));
    type_keys(&mut a, "l");
    assert_eq!(a.song.loop_row(), None);
}

#[test]
fn mute_and_solo() {
    let mut a = app();
    type_keys(&mut a, "\\");
    assert!(a.effective_mute()[0]);
    type_keys(&mut a, "\\/");
    a.cur_ch = 2;
    type_keys(&mut a, "/");
    let m = a.effective_mute();
    assert_eq!(m, [true, true, false, true, true, true]);
}

#[test]
fn quitting_with_unsaved_changes_needs_confirmation() {
    let mut a = app();
    type_keys(&mut a, "z");
    a.handle_key(ctrl('q'));
    // A held key repeats the question and never answers it.
    a.handle_key(ctrl('q'));
    a.handle_key(ctrl('q'));
    assert!(!a.quit);
    a.handle_key(key(KeyCode::Char('y')));
    assert!(a.quit);
}

#[test]
fn tabs_and_instrument_editing() {
    let mut a = app();
    a.handle_key(key(KeyCode::F(2)));
    assert_eq!(a.tab, Tab::Instruments);
    let before = a.song.instruments.len();
    type_keys(&mut a, "a");
    assert_eq!(a.song.instruments.len(), before + 1);
    assert_eq!(a.inst_sel, before);
    // Wave field: cycle to the next waveform.
    a.inst_field = 2;
    a.handle_key(key(KeyCode::Right));
    match &a.song.instruments[a.inst_sel].source {
        Source::Wave { kind, .. } => assert_eq!(*kind, WaveKind::Saw),
        Source::Sample { .. } => panic!("expected a waveform"),
    }
}

#[test]
fn deleting_an_instrument_renumbers_notes() {
    let mut a = app();
    a.song.patterns[0][0][0] = Cell {
        note: NoteCell::On(10),
        inst: Some(2),
        fine: None,
    };
    a.song.patterns[0][1][0] = Cell {
        note: NoteCell::On(10),
        inst: Some(1),
        fine: None,
    };
    a.tab = Tab::Instruments;
    a.inst_sel = 1;
    let before = a.song.instruments.len();
    a.handle_key(key(KeyCode::Delete));
    type_keys(&mut a, "y");
    assert_eq!(a.song.instruments.len(), before - 1);
    assert_eq!(a.song.patterns[0][0][0].inst, Some(1));
    assert_eq!(a.song.patterns[0][1][0].inst, None);
}

#[test]
fn song_tab_adjusts_values_and_modulator() {
    let mut a = app();
    a.tab = Tab::Song;
    let speed = a.song.speed;
    a.song_field = 2;
    a.handle_key(key(KeyCode::Right));
    assert_eq!(a.song.speed, speed + 1);
    // Channel 6's "Modulates" field: nothing -> pitch.
    let idx = a
        .song_fields()
        .iter()
        .position(|(g, l, _)| g == "Channel 6" && l == "Modulates")
        .unwrap();
    a.song_field = idx;
    a.handle_key(key(KeyCode::Right));
    assert_eq!(
        a.song.channels[5].modulator.map(|m| m.dest),
        Some(moddest::PITCH as u8)
    );
    assert!(a.song_fields().iter().any(|(_, l, _)| l == "Depth shift"));
}

#[test]
fn prompts_collect_text_and_cancel() {
    let mut a = app();
    a.tab = Tab::Song;
    a.song_field = 0;
    a.handle_key(key(KeyCode::Enter));
    assert!(a.prompt().is_some());
    a.handle_key(key(KeyCode::Backspace));
    type_keys(&mut a, "X");
    a.handle_key(key(KeyCode::Enter));
    assert!(a.song.title.ends_with('X'));
    a.handle_key(key(KeyCode::Enter));
    a.handle_key(key(KeyCode::Esc));
    assert!(a.prompt().is_none());
}

/// An audio back end that says it is playing, and counts what it is given.
struct Playing(std::rc::Rc<std::cell::Cell<usize>>);

impl Audio for Playing {
    fn play(&mut self, _source: Box<dyn SampleSource>) {
        self.0.set(self.0.get() + 1);
    }
    fn stop(&mut self) {}
    fn position(&self) -> Option<u64> {
        (self.0.get() > 0).then_some(0)
    }
}

#[test]
fn entering_a_note_does_not_interrupt_the_song() {
    let plays = std::rc::Rc::default();
    let mut a = app();
    a.audio = Box::new(Playing(std::rc::Rc::clone(&plays)));
    // With nothing playing, or only an earlier preview, each note is heard.
    type_keys(&mut a, "zx");
    assert_eq!(plays.get(), 2);
    a.handle_key(key(KeyCode::F(5)));
    type_keys(&mut a, "cv");
    assert_eq!(plays.get(), 3);
}

/// Keeps what it is given to play, and says it has heard as far as the test likes.
#[derive(Clone, Default)]
struct Recording(std::rc::Rc<std::cell::RefCell<Heard>>);

#[derive(Default)]
struct Heard {
    source: Option<Box<dyn SampleSource>>,
    position: u64,
    overrun: bool,
    made: Vec<(i16, i16)>,
    rows: Vec<(u64, usize)>,
    updates: Vec<(Song, [bool; CHANNELS])>,
    moves: Vec<RowMove>,
}

impl Audio for Recording {
    fn play(&mut self, source: Box<dyn SampleSource>) {
        let mut heard = self.0.borrow_mut();
        heard.source = Some(source);
        (heard.made, heard.rows) = (Vec::new(), Vec::new());
    }
    fn row(&mut self) -> Option<usize> {
        let mut heard = self.0.borrow_mut();
        // Run the source on to where the test says it has been heard.
        let more = (heard.position as usize + 1).saturating_sub(heard.made.len());
        let mut out = Vec::new();
        let source = heard.source.as_mut()?;
        source.generate(&mut out, more);
        let rows = source.take_rows();
        heard.made.append(&mut out);
        heard.rows.extend(rows);
        let position = heard.position;
        let last = heard.rows.iter().rev().find(|&&(at, _)| at <= position);
        last.map(|&(_, row)| row)
    }
    fn update(&mut self, song: &Song, mute: [bool; CHANNELS], moves: &[RowMove]) {
        let mut heard = self.0.borrow_mut();
        heard.updates.push((song.clone(), mute));
        heard.moves.extend_from_slice(moves);
    }
    fn stop(&mut self) {
        self.0.borrow_mut().source = None;
    }
    fn position(&self) -> Option<u64> {
        let heard = self.0.borrow();
        heard.source.as_ref().map(|_| heard.position)
    }
    fn overrun(&self) -> bool {
        self.0.borrow().overrun
    }
}

impl Recording {
    /// Everything the source makes, including what has been run to find the row.
    fn samples(&self) -> Vec<(i16, i16)> {
        let mut heard = self.0.borrow_mut();
        let mut out = std::mem::take(&mut heard.made);
        heard.source.as_mut().unwrap().generate(&mut out, 500_000);
        out
    }
}

/// One note on the first row and another on row 4, with nothing looping.
fn two_notes() -> (App, Recording) {
    let audio = Recording::default();
    let mut a = app();
    a.audio = Box::new(audio.clone());
    a.song.patterns[0].truncate(8);
    a.song.loop_to = None;
    a.song.patterns[0][0][0] = Cell {
        note: NoteCell::On(39),
        inst: Some(0),
        fine: None,
    };
    a.song.patterns[0][4][0].note = NoteCell::On(51);
    (a, audio)
}

#[test]
fn playing_follows_what_is_heard_from_the_row_it_started_at() {
    let (mut a, audio) = two_notes();
    a.cur_row = 4;
    a.handle_key(key(KeyCode::F(6)));
    let row = u64::from(a.song.speed) * u64::from(a.song.tick);
    assert_eq!(a.play_row(), Some(4));
    audio.0.borrow_mut().position = u64::from(a.song.tick) + row * 2;
    a.refresh();
    assert_eq!(a.play_row(), Some(6));
    a.handle_key(key(KeyCode::F(7)));
    assert_eq!(a.play_row(), None);
}

#[test]
fn edits_and_mutes_reach_the_preview_while_it_plays_but_not_the_chip() {
    let (mut a, audio) = two_notes();
    let sent = |audio: &Recording| audio.0.borrow().updates.len();
    a.handle_key(key(KeyCode::F(5)));
    a.refresh();
    assert_eq!(sent(&audio), 0, "nothing has changed");
    a.song.patterns[0][2][1].note = NoteCell::Off;
    a.refresh();
    a.refresh();
    assert_eq!(sent(&audio), 1, "once for each change");
    type_keys(&mut a, "\\");
    a.refresh();
    assert_eq!(sent(&audio), 2);
    assert!(audio.0.borrow().updates[1].1[0], "channel 1 is muted");
    a.handle_key(key(KeyCode::F(8)));
    a.song.patterns[0][2][1].note = NoteCell::None;
    a.refresh();
    assert_eq!(sent(&audio), 2);
}

#[test]
fn the_preview_is_told_of_rows_put_in_and_taken_out() {
    let (mut a, audio) = two_notes();
    a.handle_key(key(KeyCode::F(5)));
    a.refresh();
    a.handle_key(key(KeyCode::Insert));
    a.handle_key(ctrl('d'));
    a.refresh();
    // The song is as it was, but the playhead has still to follow both.
    let row = a.cur_row;
    let told = [RowMove::Inserted(row), RowMove::Deleted(row)];
    assert_eq!(audio.0.borrow().moves, told);
}

#[test]
fn f8_plays_what_a_program_would_hear_from_the_top() {
    let (mut a, audio) = two_notes();
    a.cur_row = 4;
    a.handle_key(key(KeyCode::F(8)));
    assert_eq!(a.play_row(), Some(0));
    let want = compile::render(&a.song, &RenderOpts::default(), false).unwrap();
    assert_eq!(audio.samples(), want.frames);
}

#[test]
fn a_missed_tick_is_reported_while_the_chip_plays() {
    let (mut a, audio) = two_notes();
    a.handle_key(key(KeyCode::F(8)));
    a.refresh();
    assert!(!a.status_err, "{}", a.status);
    audio.0.borrow_mut().overrun = true;
    a.refresh();
    assert!(a.status_err, "{}", a.status);
    assert!(a.status.contains("missed a tick"), "{}", a.status);
}

#[test]
fn a_midi_file_is_picked_from_and_replaces_the_pattern() {
    let dir = empty_dir("midi");
    let path = dir.join("tune.mid");
    let data = crate::midi::tests::file(
        500_000,
        &[&[(0, 96, 0, 60)], &[(0, 96, 0, 72), (96, 96, 0, 74)]],
    );
    std::fs::write(&path, data).unwrap();
    let mut a = app();
    type_keys(&mut a, "z");
    a.handle_key(ctrl('r'));
    type_keys(&mut a, "y");
    type_keys(&mut a, path.to_str().unwrap());
    a.handle_key(key(KeyCode::Enter));
    let assigned = |a: &App| {
        let pick = a.midi().unwrap();
        pick.assign
            .clone()
            .map(|c| c.into_iter().collect::<Vec<_>>())
    };
    assert_eq!(assigned(&a)[..3], [vec![0], vec![1], vec![]]);
    // Take the first part off channel 1, and put the second on channel 4 only.
    type_keys(&mut a, "1");
    a.handle_key(key(KeyCode::Down));
    type_keys(&mut a, "560");
    assert_eq!(assigned(&a), <[Vec<usize>; CHANNELS]>::default());
    type_keys(&mut a, "24");
    a.handle_key(key(KeyCode::Enter));
    assert!(a.midi().is_none(), "{}", a.status);
    assert!(a.dirty);
    assert_eq!(a.song.loop_row(), None);
    assert_eq!(a.song.patterns[0][0][0].note, NoteCell::None);
    assert_eq!(a.song.patterns[0][0][1].note, NoteCell::On(51));
    assert_eq!(a.song.patterns[0][4][3].note, NoteCell::On(53));
    assert!(a.status.starts_with("Imported 4 notes"), "{}", a.status);
    compile::compile(&a.song, [false; CHANNELS]).unwrap();
}

#[test]
fn a_midi_import_can_be_cancelled_and_needs_a_part() {
    let dir = empty_dir("midi-cancel");
    let path = dir.join("tune.mid");
    std::fs::write(
        &path,
        crate::midi::tests::file(500_000, &[&[(0, 96, 0, 60)]]),
    )
    .unwrap();
    let mut a = app();
    let before = a.song.clone();
    a.handle_key(ctrl('r'));
    type_keys(&mut a, path.to_str().unwrap());
    a.handle_key(key(KeyCode::Enter));
    type_keys(&mut a, "1");
    a.handle_key(key(KeyCode::Enter));
    assert!(a.status_err && a.midi().is_some(), "{}", a.status);
    a.handle_key(key(KeyCode::Esc));
    assert!(a.midi().is_none());
    assert_eq!(a.song, before);
}

#[test]
fn opening_over_unsaved_changes_needs_a_yes() {
    let mut a = app();
    type_keys(&mut a, "z");
    a.handle_key(ctrl('o'));
    a.handle_key(ctrl('o'));
    assert!(a.prompt().is_none(), "the same key does not answer");
    a.handle_key(key(KeyCode::Char('n')));
    a.handle_key(key(KeyCode::Char('y')));
    assert!(a.prompt().is_none(), "the question was taken back");
    a.handle_key(ctrl('o'));
    a.handle_key(key(KeyCode::Char('y')));
    assert!(a.browser().is_some());
}

fn listed(a: &App) -> Vec<String> {
    let explorer = &a.browser().unwrap().explorer;
    explorer.files().iter().map(|f| f.name.clone()).collect()
}

fn select(a: &mut App, name: &str) {
    let at = listed(a).iter().position(|n| n == name).unwrap();
    a.handle_key(key(KeyCode::Home));
    for _ in 0..at {
        a.handle_key(key(KeyCode::Down));
    }
}

#[test]
fn a_midi_file_can_be_found_by_browsing() {
    let dir = empty_dir("browse");
    let inner = dir.join("tunes");
    std::fs::create_dir(&inner).unwrap();
    let data = crate::midi::tests::file(500_000, &[&[(0, 96, 0, 60)]]);
    std::fs::write(inner.join("Tune.MID"), data).unwrap();
    std::fs::write(inner.join("notes.txt"), "no").unwrap();
    std::fs::write(dir.join("song.erence"), "no").unwrap();
    let mut a = app();
    a.path = Some(dir.join("song.erence"));
    a.handle_key(ctrl('r'));
    // Directories and files of the right kind only.
    assert_eq!(listed(&a), ["../", "tunes/"]);
    select(&mut a, "tunes/");
    a.handle_key(key(KeyCode::Enter));
    assert_eq!(listed(&a), ["../", "Tune.MID"]);
    a.handle_key(key(KeyCode::Left));
    assert_eq!(listed(&a), ["../", "tunes/"]);
    select(&mut a, "tunes/");
    a.handle_key(key(KeyCode::Right));
    select(&mut a, "Tune.MID");
    a.handle_key(key(KeyCode::Enter));
    assert!(a.browser().is_none() && a.midi().is_some(), "{}", a.status);
    // The next one starts where that one was.
    a.handle_key(key(KeyCode::Esc));
    a.handle_key(ctrl('r'));
    assert_eq!(a.browser().unwrap().explorer.cwd(), &inner);
    a.handle_key(key(KeyCode::Esc));
    assert!(a.browser().is_none() && a.prompt().is_none());
}

#[cfg(unix)]
#[test]
fn a_chosen_path_that_is_not_utf8_does_not_become_another_file() {
    use std::os::unix::ffi::OsStrExt;
    let dir = empty_dir("browse-bytes");
    // The names the chosen ones would turn into, written out as text.
    std::fs::write(dir.join("a\u{FFFD}.erence"), app().song.to_text()).unwrap();
    std::fs::write(dir.join("a\u{FFFD}.wav"), "").unwrap();
    let chosen = |name: &[u8]| dir.join(std::ffi::OsStr::from_bytes(name));
    let mut a = app();
    a.submit_file(PromptKind::Open, &chosen(b"a\xFF.erence"));
    assert!(a.status_err && a.path.is_none(), "{}", a.status);
    a.submit_file(PromptKind::ImportSample, &chosen(b"a\xFF.wav"));
    assert!(a.status.contains("not UTF-8"), "{}", a.status);
}

#[cfg(unix)]
#[test]
fn a_path_that_is_not_utf8_is_neither_offered_nor_written_as_text() {
    use std::os::unix::ffi::OsStrExt;
    let dir = empty_dir("default-bytes");
    let mut a = app();
    a.path = Some(dir.join(std::ffi::OsStr::from_bytes(b"a\xFF.erence")));
    for c in ['e', 'w'] {
        a.handle_key(ctrl(c));
        assert_eq!(a.prompt().unwrap().buf, "", "Ctrl-{c}");
        a.dialog = None;
    }
    // Saving elsewhere would have to write out where this sample is.
    a.song.instruments[0].source = Source::Sample {
        path: "kick.wav".to_string(),
        root: 39,
        decimate: 1,
        data: vec![0; 4],
        rate: 8000.0,
    };
    let saved = dir.join("copy").join("b.erence");
    std::fs::create_dir(dir.join("copy")).unwrap();
    a.path = Some(
        dir.join(std::ffi::OsStr::from_bytes(b"\xFF"))
            .join("a.erence"),
    );
    a.save_to(&saved);
    assert!(a.status.contains("not UTF-8"), "{}", a.status);
    assert!(!saved.exists());
}

#[test]
fn a_path_can_still_be_typed_from_the_browser() {
    let dir = empty_dir("browse-type");
    let mut a = app();
    a.path = Some(dir.join("song.erence"));
    a.handle_key(ctrl('o'));
    a.handle_key(key(KeyCode::Tab));
    let prompt = a.prompt().unwrap();
    assert_eq!(prompt.buf, format!("{}/", dir.display()));
    assert!(a.browser().is_none());
    a.handle_key(key(KeyCode::Esc));
    a.handle_key(ctrl('o'));
    a.handle_key(key(KeyCode::Char('/')));
    assert_eq!(a.prompt().unwrap().buf, "/");
}

#[cfg(unix)]
#[test]
fn a_directory_that_cannot_be_read_leaves_the_list_as_it_was() {
    use std::os::unix::fs::PermissionsExt;
    let dir = empty_dir("browse-locked");
    let locked = dir.join("locked");
    std::fs::create_dir(&locked).unwrap();
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
    // Permissions do not stop the root user.
    let stopped = std::fs::read_dir(&locked).is_err();
    let mut a = app();
    a.path = Some(dir.join("song.erence"));
    a.handle_key(ctrl('o'));
    select(&mut a, "locked/");
    a.handle_key(key(KeyCode::Enter));
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o700)).unwrap();
    if stopped {
        assert_eq!(listed(&a), ["../", "locked/"]);
        assert!(a.browser().unwrap().error.is_some());
    }
}

/// An empty directory for one test.
fn empty_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("erence-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// `path` written from the working directory.
fn from_here(path: &Path) -> String {
    let up = std::env::current_dir().unwrap().components().count() - 1;
    let down = path.strip_prefix("/").unwrap_or(path);
    format!("{}{}", "../".repeat(up), down.display())
}

fn sample_path(song: &Song) -> &str {
    match &song.instruments.last().unwrap().source {
        Source::Sample { path, .. } => path,
        Source::Wave { .. } => panic!("expected a sample"),
    }
}

#[cfg(unix)]
#[test]
fn imported_samples_are_found_again_wherever_the_song_is_saved() {
    let dir = empty_dir("paths");
    let songs = dir.join("songs");
    std::fs::create_dir_all(&songs).unwrap();
    let wav = songs.join("kick.wav");
    sirc_umf::wav::write_wav(&wav, &[(1000, 1000); 64], 8000).unwrap();
    let reopen = |file: &Path| {
        let text = std::fs::read_to_string(file).unwrap();
        let (song, warnings) = Song::from_text(&text, file.parent()).unwrap();
        assert!(warnings.is_empty(), "{warnings:?}");
        song
    };

    // Typed from the working directory, into a song that already has a directory.
    let mut a = app();
    a.path = Some(songs.join("song.erence"));
    a.import_sample(Path::new(&from_here(&wav)));
    assert!(!a.status_err, "{}", a.status);
    a.save_to(&songs.join("song.erence"));
    assert_eq!(sample_path(&reopen(&songs.join("song.erence"))), "kick.wav");

    // Saved somewhere else afterwards.
    let elsewhere = dir.join("other.erence");
    a.save_to(&elsewhere);
    assert_eq!(sample_path(&reopen(&elsewhere)), "songs/kick.wav");
    a.save_to(&empty_dir("away").join("away.erence"));
    assert!(Path::new(sample_path(&a.song)).is_absolute());

    // Into a song with no file yet.
    let mut a = app();
    a.import_sample(Path::new(&from_here(&wav)));
    a.save_to(&elsewhere);
    assert_eq!(sample_path(&reopen(&elsewhere)), "songs/kick.wav");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn opening_a_song_leaves_no_field_that_it_does_not_have() {
    let dir = empty_dir("fields");
    let file = dir.join("wave.erence");
    let mut a = app();
    a.save_to(&file);
    a.tab = Tab::Instruments;
    a.inst_field = 30;
    a.song_field = 200;
    a.cur_inst = 9;
    a.open_song(&file);
    assert_eq!((a.inst_field, a.song_field, a.cur_inst), (0, 0, 0));
    a.handle_key(key(KeyCode::Enter));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn the_instrument_tab_copes_with_a_song_that_has_none() {
    let mut a = app();
    a.song.instruments.clear();
    a.tab = Tab::Instruments;
    for k in [
        KeyCode::PageDown,
        KeyCode::Down,
        KeyCode::Enter,
        KeyCode::Right,
    ] {
        a.handle_key(key(k));
    }
    type_keys(&mut a, "k");
    a.handle_key(key(KeyCode::Delete));
    assert!(a.song.instruments.is_empty());
}

#[test]
fn playback_renders_and_hands_audio_to_the_backend() {
    let mut a = app();
    type_keys(&mut a, "zzz");
    a.song.speed = 2;
    a.handle_key(key(KeyCode::F(5)));
    assert!(a.status.starts_with("Playing"), "{}", a.status);
}

/// The frames of a WAV file as ERENCE writes it, read here and not by `sirc_umf`, which mixes the
/// channels down: 16-bit stereo at the chip's rate, left first.
fn stereo_frames(path: &Path) -> Vec<(i16, i16)> {
    let file = std::fs::read(path).unwrap();
    assert_eq!((&file[..4], &file[8..16]), (&b"RIFF"[..], &b"WAVEfmt "[..]));
    let half = |at: usize| u16::from_le_bytes([file[at], file[at + 1]]);
    let word = |at: usize| u32::from(half(at)) | u32::from(half(at + 2)) << 16;
    assert_eq!(
        (half(20), half(22), half(34)),
        (1, 2, 16),
        "16-bit stereo PCM"
    );
    assert_eq!(word(24), 31_960, "the rate");
    assert_eq!(&file[36..40], b"data");
    // The chunk marking it as a render follows the sound.
    let end = 44 + word(40) as usize;
    assert_eq!(&file[end..end + 4], b"ernc");
    file[44..end]
        .as_chunks::<4>()
        .0
        .iter()
        .map(|f| {
            (
                i16::from_le_bytes([f[0], f[1]]),
                i16::from_le_bytes([f[2], f[3]]),
            )
        })
        .collect()
}

fn enter(a: &mut App) {
    a.handle_key(key(KeyCode::Enter));
}

#[test]
fn a_tune_played_on_the_keys_is_saved_reopened_exported_and_rendered() {
    let dir = empty_dir("session");
    let tune = dir.join("tune.erence");
    let mut a = App::new(
        Song::default(),
        Some(tune.clone()),
        Box::new(NullAudio::default()),
    );
    // A phrase on the piano keys: C, E, G, an octave up, then a note off
    type_keys(&mut a, "zcb]z1");
    assert_eq!(a.cur_row, 5);
    assert!(a.dirty);

    a.handle_key(ctrl('s'));
    assert!(!a.dirty, "{}", a.status);
    let saved = std::fs::read_to_string(&tune).unwrap();
    assert!(saved.starts_with("ERENCE 1"), "{saved}");

    // A second editor opens the file through the prompt and has the same song
    let mut b = app();
    b.handle_key(ctrl('o'));
    type_keys(&mut b, tune.to_str().unwrap());
    enter(&mut b);
    assert_eq!(b.song.to_text(), a.song.to_text(), "{}", b.status);
    assert_eq!(b.path.as_deref(), Some(tune.as_path()));
    // C, E and G in the fourth octave, the C above, and the note off
    let phrase: Vec<NoteCell> = b.song.patterns[0][..5].iter().map(|r| r[0].note).collect();
    let on = |n| NoteCell::On(n);
    assert_eq!(phrase, [on(39), on(43), on(46), on(51), NoteCell::Off]);

    // Export the assembly and render the audio under the names the prompts offer
    b.handle_key(ctrl('e'));
    enter(&mut b);
    let asm = std::fs::read_to_string(dir.join("tune.sasm")).unwrap();
    let image = compile::compile(&b.song, [false; CHANNELS]).unwrap();
    // The count of the image's words comes first, and the exporter writes all of them.
    let first = format!(
        ":erence_image\n.DQ #0x{:04X}{:04X}\n",
        image.words.len(),
        image.words[0]
    );
    assert!(!image.words.is_empty() && asm.contains(&first), "{asm}");
    assert_eq!(asm, compile::export_asm(&b.song, &image));
    // Off centre, so that the two channels differ.
    b.song.channels[0].pan = 32;
    b.handle_key(ctrl('w'));
    enter(&mut b);
    let heard = stereo_frames(&dir.join("tune.wav"));
    let want = compile::render(&b.song, &RenderOpts::default(), false).unwrap();
    assert!(
        heard.iter().any(|(l, _)| l.unsigned_abs() > 1500),
        "silent: {}",
        b.status
    );
    assert!(heard.iter().any(|(l, r)| l != r), "the channels are alike");
    assert_eq!(heard, want.frames);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_key_asks_for_sound_without_making_any() {
    let audio = Recording::default();
    let mut a = app();
    a.audio = Box::new(audio.clone());
    let note = a.update(key(KeyCode::Char('z')));
    assert_eq!(
        note,
        Some(Effect::Audition {
            instrument: 0,
            note: 39,
            over_song: false
        })
    );
    assert_eq!(a.song.patterns[0][0][0].note, NoteCell::On(39));
    assert_eq!(
        a.update(key(KeyCode::F(6))),
        Some(Effect::Play { from_row: 1 })
    );
    assert!(audio.0.borrow().source.is_none(), "nothing has been played");

    // The recorder does see what is played once the work is done.
    a.perform(note.unwrap());
    assert!(audio.0.borrow().source.is_some());
}

#[test]
fn saving_asks_for_the_write_without_doing_it() {
    let path = empty_dir("effect-only").join("song.erence");
    let mut a = App::new(
        Song::default(),
        Some(path.clone()),
        Box::new(NullAudio::default()),
    );
    type_keys(&mut a, "z");
    assert_eq!(a.update(ctrl('s')), Some(Effect::Save(path.clone())));
    assert!(a.dirty && !path.exists());
}

#[test]
fn deleting_an_instrument_needs_a_yes() {
    let mut a = app();
    a.tab = Tab::Instruments;
    let before = a.song.instruments.len();
    a.handle_key(key(KeyCode::Delete));
    assert_eq!(a.song.instruments.len(), before);
    assert!(a.status_err && a.status.contains("press y"), "{}", a.status);
    // Any other key takes the question back, including the one that asked it.
    a.handle_key(key(KeyCode::Delete));
    type_keys(&mut a, "y");
    assert_eq!(a.song.instruments.len(), before);
    assert!(!a.dirty);
    a.handle_key(key(KeyCode::Backspace));
    type_keys(&mut a, "y");
    assert_eq!(a.song.instruments.len(), before - 1);
}

#[test]
fn the_old_command_letters_only_play_notes() {
    let mut a = app();
    a.tab = Tab::Instruments;
    let before = a.song.instruments.len();
    type_keys(&mut a, "ncxiy");
    assert_eq!(a.song.instruments.len(), before);
    assert!(!a.dirty && a.dialog.is_none());
}

#[test]
fn control_n_starts_a_new_song_and_asks_first_if_there_are_changes() {
    let path = empty_dir("new-song").join("old.erence");
    let mut a = App::new(Song::default(), Some(path), Box::new(NullAudio::default()));
    type_keys(&mut a, "z");
    a.handle_key(ctrl('n'));
    assert!(a.path.is_some() && a.dirty, "asked, not done");
    type_keys(&mut a, "n");
    assert!(a.path.is_some(), "refused");

    a.handle_key(ctrl('n'));
    type_keys(&mut a, "y");
    assert!(a.path.is_none() && !a.dirty);
    assert_eq!(a.song.patterns[0][0][0].note, NoteCell::None);
    assert_eq!((a.cur_row, a.cur_ch), (0, 0));

    // With nothing to lose it does not ask.
    a.cur_row = 3;
    a.handle_key(ctrl('n'));
    assert_eq!(a.cur_row, 0);
}

#[test]
fn typing_an_instrument_selects_it_for_the_notes_that_follow() {
    let mut a = app();
    type_keys(&mut a, "z");
    a.cur_row = 0;
    a.field = Field::Inst;
    type_keys(&mut a, "2");
    assert_eq!(a.cur_inst, 2);
    a.cur_row = 1;
    a.field = Field::Note;
    type_keys(&mut a, "x");
    // The note takes instrument 2, which is already in effect, so its column stays empty.
    assert_eq!(a.song.patterns[0][1][0].inst, None);
    assert_eq!(a.instrument_at(2, 0), Some(2));
}

#[test]
fn a_euclidean_rhythm_fills_the_channel() {
    let mut a = app();
    a.cur_ch = 2;
    a.song.patterns[0][1][2].note = NoteCell::On(10);
    a.song.patterns[0][1][2].fine = Some(7);
    a.song.patterns[0][0][0].note = NoteCell::On(39);
    a.handle_key(ctrl('g'));
    // Note off one row after each hit.
    for _ in 0..5 {
        a.handle_key(key(KeyCode::Down));
    }
    a.handle_key(key(KeyCode::Right));
    a.handle_key(key(KeyCode::Enter));
    assert!(a.dialog.is_none());
    assert_eq!(
        a.song.patterns[0][1][2].note,
        NoteCell::On(10),
        "asked first"
    );
    type_keys(&mut a, "y");
    assert!(a.dirty);
    let got: String = a.song.patterns[0][..10]
        .iter()
        .map(|r| match r[2].note {
            NoteCell::On(_) => 'x',
            NoteCell::Off => '=',
            NoteCell::None => '.',
        })
        .collect();
    assert_eq!(got, "x=.x=.x=x=");
    assert_eq!(a.song.patterns[0][0][2].inst, Some(0));
    assert_eq!(a.song.patterns[0][3][2].inst, None);
    assert_eq!(a.song.patterns[0][1][2].fine, Some(7), "fine pitch is kept");
    assert_eq!(
        a.song.patterns[0][0][0].note,
        NoteCell::On(39),
        "other channels too"
    );
}

#[test]
fn escape_leaves_the_pattern_alone_and_the_piano_sets_the_note() {
    let mut a = app();
    let before = a.song.clone();
    a.handle_key(ctrl('g'));
    a.handle_key(key(KeyCode::Char('x')));
    a.handle_key(key(KeyCode::Esc));
    assert_eq!(a.song, before);
    a.handle_key(ctrl('g'));
    a.handle_key(key(KeyCode::Enter));
    assert_eq!(a.song.patterns[0][0][0].note, NoteCell::On(41));
}

/// A song of an eight row pattern, then a copy of it, with the copy on screen.
fn two_patterns() -> App {
    let mut a = app();
    a.song.patterns[0].truncate(8);
    type_keys(&mut a, "z");
    a.cur_row = 0;
    a.handle_key(ctrl('k'));
    a
}

fn notes(a: &App, pattern: usize) -> NoteCell {
    a.song.patterns[pattern][0][0].note
}

#[test]
fn a_copied_pattern_follows_the_original_and_changes_alone() {
    let mut a = two_patterns();
    assert_eq!(a.song.order, [0, 1]);
    assert_eq!((a.cur_pattern, a.cur_entry), (1, 1));
    type_keys(&mut a, "x");
    assert_ne!(notes(&a, 0), notes(&a, 1));
    type_keys(&mut a, "<");
    assert_eq!((a.cur_pattern, a.cur_entry), (0, 0));
    type_keys(&mut a, ">>");
    assert_eq!(a.cur_pattern, 1);
}

#[test]
fn the_order_is_edited_on_the_arrange_screen() {
    let mut a = two_patterns();
    a.handle_key(key(KeyCode::F(4)));
    // Loop back to the copy, play it twice, and move the repeat to the front.
    type_keys(&mut a, "la");
    assert_eq!(a.song.order, [0, 1, 1]);
    assert_eq!(a.song.loop_to, Some(Position { entry: 1, row: 0 }));
    type_keys(&mut a, "[[");
    assert_eq!(a.song.order, [1, 0, 1]);
    assert_eq!(a.song.loop_to, Some(Position { entry: 2, row: 0 }));
    a.handle_key(key(KeyCode::Right));
    assert_eq!(
        a.song.order,
        [1, 0, 1],
        "there is no pattern after the last"
    );
    a.handle_key(key(KeyCode::Left));
    assert_eq!(a.song.order, [0, 0, 1]);
    a.handle_key(key(KeyCode::Delete));
    assert_eq!(a.song.order, [0, 1]);
    assert_eq!(a.song.loop_to, Some(Position { entry: 1, row: 0 }));
    a.handle_key(key(KeyCode::Down));
    a.handle_key(key(KeyCode::Enter));
    assert_eq!((a.tab, a.cur_pattern), (Tab::Pattern, 1));
}

#[test]
fn a_new_pattern_is_empty_and_the_last_entry_stays() {
    let mut a = two_patterns();
    a.handle_key(key(KeyCode::F(4)));
    type_keys(&mut a, "n");
    assert_eq!(a.song.order, [0, 1, 2]);
    assert_eq!(a.song.patterns[2], vec![[Cell::default(); CHANNELS]; 8]);
    for _ in 0..3 {
        a.handle_key(key(KeyCode::Delete));
    }
    assert_eq!(a.song.order.len(), 1);
    assert!(a.status_err, "{}", a.status);
}

#[test]
fn unused_patterns_are_deleted_on_y_and_the_rest_renumbered() {
    let mut a = two_patterns();
    a.handle_key(key(KeyCode::F(4)));
    a.handle_key(key(KeyCode::Up));
    a.handle_key(key(KeyCode::Delete));
    assert_eq!(a.unused_patterns(), [0]);
    let played: Vec<_> = a.song.rows().copied().collect();
    type_keys(&mut a, "xy");
    assert_eq!((a.song.patterns.len(), &a.song.order[..]), (1, &[0][..]));
    assert_eq!(a.song.rows().copied().collect::<Vec<_>>(), played);
    assert_eq!(a.cur_pattern, 0);
}

#[test]
fn a_row_edit_is_told_to_the_preview_wherever_the_pattern_plays() {
    let mut a = two_patterns();
    a.song.order = vec![1, 0, 1];
    a.cur_entry = 0;
    a.cur_row = 2;
    let update = |a: &mut App, k: KeyEvent| {
        a.moved.clear();
        a.handle_key(k);
        a.moved.clone()
    };
    assert_eq!(
        update(&mut a, key(KeyCode::Insert)),
        [RowMove::Inserted(2), RowMove::Inserted(19)]
    );
    assert_eq!(
        update(&mut a, ctrl('d')),
        [RowMove::Deleted(2), RowMove::Deleted(18)]
    );
}

#[test]
fn a_pattern_plays_by_itself_with_f9() {
    let recording = Recording::default();
    let mut a = two_patterns();
    a.audio = Box::new(recording.clone());
    a.handle_key(key(KeyCode::F(9)));
    a.refresh();
    let (entry, pattern, _) = a.play_position().expect("playing");
    assert_eq!((entry, pattern), (None, 1));
    // Going to another pattern leaves it playing, with no marker there.
    type_keys(&mut a, "<");
    a.refresh();
    assert_eq!(a.play_row(), None);
    assert_eq!(a.play_position().map(|p| p.1), Some(1));
    // Only the pattern playing is sent on, so a row put into another one moves nothing.
    a.handle_key(key(KeyCode::Insert));
    a.refresh();
    let heard = recording.0.borrow();
    assert_eq!(heard.updates.last().unwrap().0.order, [1]);
    assert_eq!(heard.moves, []);
}

#[test]
fn an_entry_added_while_playing_moves_the_rows_after_it() {
    let recording = Recording::default();
    let mut a = two_patterns();
    a.audio = Box::new(recording.clone());
    a.handle_key(key(KeyCode::F(5)));
    a.handle_key(key(KeyCode::F(4)));
    a.handle_key(key(KeyCode::Up));
    type_keys(&mut a, "a");
    a.refresh();
    let heard = recording.0.borrow();
    assert_eq!(heard.updates.last().unwrap().0.order, [0, 0, 1]);
    assert_eq!(heard.moves, vec![RowMove::Inserted(8); 8]);
}

#[test]
fn a_rhythm_over_an_empty_channel_is_not_asked_about_and_ctrl_keys_are_not_notes() {
    let mut a = app();
    a.handle_key(ctrl('g'));
    // Ctrl-S is not the note on the S key.
    a.handle_key(ctrl('s'));
    a.handle_key(key(KeyCode::Enter));
    assert_eq!(a.song.patterns[0][0][0].note, NoteCell::On(39));
}

#[test]
fn l_on_the_arrange_screen_removes_a_loop_part_way_into_the_entry() {
    let mut a = two_patterns();
    a.song.loop_to = Some(Position { entry: 1, row: 3 });
    a.handle_key(key(KeyCode::F(4)));
    type_keys(&mut a, "l");
    assert_eq!(a.song.loop_to, None);
}

#[test]
fn a_midi_import_into_an_arrangement_keeps_the_tempo() {
    let mut a = two_patterns();
    let data = crate::midi::tests::file(300_000, &[&[(0, 96, 0, 60)]]);
    let tempo = (a.song.tick, a.song.speed);
    a.dialog = Some(Dialog::Midi(MidiPick {
        file: crate::midi::MidiFile::parse(&data).unwrap(),
        selected: 0,
        assign: std::array::from_fn(|c| (c == 0).then_some(0).into_iter().collect()),
        max_rows: 64,
        keep_tempo: true,
    }));
    a.handle_key(key(KeyCode::Enter));
    assert_eq!((a.song.tick, a.song.speed), tempo);
    assert_eq!(a.song.patterns[1].len(), 16);
    assert_eq!(a.song.patterns[0].len(), 8, "the other pattern is left");
}

#[test]
fn the_key_after_the_help_screen_only_closes_it() {
    let mut a = app();
    type_keys(&mut a, "?");
    assert!(matches!(a.dialog, Some(Dialog::Help { .. })));
    // As drawing it on a short terminal would.
    a.help_end.set(3);
    a.handle_key(key(KeyCode::Down));
    assert!(matches!(a.dialog, Some(Dialog::Help { scroll: 1 })));
    type_keys(&mut a, "z");
    assert!(a.dialog.is_none());
    assert_eq!(a.song, Song::default());
}

#[test]
fn a_missed_tick_does_not_hide_a_question_waiting_for_y() {
    let recording = Recording::default();
    let mut a = app();
    a.audio = Box::new(recording.clone());
    a.song.patterns[0][0][0].note = NoteCell::On(39);
    a.handle_key(key(KeyCode::F(8)));
    a.handle_key(ctrl('g'));
    a.handle_key(key(KeyCode::Enter));
    recording.0.borrow_mut().overrun = true;
    a.refresh();
    assert!(a.status.contains("press y"), "{}", a.status);
    // Once it is answered, the warning is given.
    type_keys(&mut a, "n");
    a.refresh();
    assert!(a.status.contains("missed a tick"), "{}", a.status);
}

#[test]
fn a_drum_picked_on_the_instruments_tab_matches_the_built_in_one_and_enters_notes() {
    let mut a = app();
    a.handle_key(key(KeyCode::F(2)));
    a.inst_field = 2;
    // Sine is instrument 0: step it on to Kick.
    let steps = WaveKind::ALL
        .iter()
        .position(|k| *k == WaveKind::Kick)
        .unwrap();
    for _ in 0..steps {
        a.handle_key(key(KeyCode::Right));
    }
    assert_eq!(a.song.instruments[0], a.song.instruments[3].clone());
    a.handle_key(key(KeyCode::PageDown));
    a.handle_key(key(KeyCode::F(1)));
    type_keys(&mut a, "z");
    assert_eq!(a.song.patterns[0][0][0].inst, Some(1));
}

#[test]
fn an_added_instrument_takes_its_sounds_name_and_the_duration_follows_the_divider() {
    let mut a = app();
    a.handle_key(key(KeyCode::F(2)));
    type_keys(&mut a, "a");
    a.song.instruments[a.inst_sel].set_wave(WaveKind::Kick);
    assert_eq!(a.song.instruments[a.inst_sel].name, "Kick");
    a.song.instruments[a.inst_sel].div = 2;
    let fields = a.instrument_fields();
    assert!(fields.contains(&("Duration", "400 ms at C-4".to_string())));
}
