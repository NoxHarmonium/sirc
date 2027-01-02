//! The command line of `erence`: new, and the errors a bad call gives.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU32, Ordering};

use sirc_umf::compile::{compile, export_asm};
use sirc_umf::song::{Cell, Song, CHANNELS};

fn erence(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_erence"))
        .args(args)
        .output()
        .expect("erence runs")
}

/// A directory of this run's own, removed when it is dropped.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        static MADE: AtomicU32 = AtomicU32::new(0);
        let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
            "cli-{name}-{}-{}",
            std::process::id(),
            MADE.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn join(&self, file: &str) -> PathBuf {
        self.0.join(file)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn read_song(path: &Path) -> Song {
    let text = std::fs::read_to_string(path).unwrap();
    Song::from_text(&text, path.parent()).unwrap().0
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

#[test]
fn a_new_song_is_an_empty_song_that_exports() {
    let dir = Scratch::new("new");
    let song = dir.join("new.erence");
    let out = erence(&["--new", song.to_str().unwrap()]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    let written = read_song(&song);
    assert!(!written.patterns[0].is_empty());
    assert!(
        written.patterns[0]
            .iter()
            .all(|row| *row == [Cell::default(); CHANNELS]),
        "a new song has no notes"
    );
    let image = compile(&written, [false; CHANNELS]).unwrap();
    assert!(export_asm(&written, &image).contains(":erence_image"));
}

#[test]
fn the_old_export_and_render_flags_say_where_they_went() {
    for (flag, command) in [
        ("--export", "sircumspect export song.erence -o out.sasm"),
        ("--render", "sircumspect render song.erence -o out.wav"),
    ] {
        let out = erence(&[flag, "out", "song.erence"]);
        assert!(!out.status.success());
        assert!(text(&out.stderr).contains(command), "{}", text(&out.stderr));
    }
}

#[test]
fn help_lists_the_commands() {
    let out = erence(&["--help"]);
    assert!(out.status.success());
    let help = text(&out.stdout);
    for word in ["--new", "sircumspect export", "sircumspect render"] {
        assert!(help.contains(word), "{help}");
    }
}
