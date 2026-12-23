//! The command line of `erence`: new, export and render, and the errors a bad call gives.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU32, Ordering};

use sirc_umf::compile::{compile, export_asm, render, RenderOpts};
use sirc_umf::song::{Cell, Song, CHANNELS};
use sirc_umf::wav::read_wav;

const DEMO: &str = include_str!("../../../examples/erence/demo.erence");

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

/// The words of the exported memory image: a count, then that many, two to a `.DQ`.
fn image_words(asm: &str) -> Vec<u16> {
    let mut words = asm
        .lines()
        .skip_while(|l| *l != ":erence_image")
        .skip(1)
        .map_while(|l| l.strip_prefix(".DQ #0x"))
        .flat_map(|hex| {
            let v = u32::from_str_radix(hex, 16).unwrap();
            [(v >> 16) as u16, v as u16]
        });
    let count = usize::from(words.next().expect("the image has a count"));
    words.take(count).collect()
}

/// The export is the song's: its memory image, which is not empty, and everything with it.
fn assert_exports(asm: &str, song: &Song) {
    let image = compile(song, [false; CHANNELS]).unwrap();
    assert!(!image.words.is_empty());
    assert_eq!(image_words(asm), image.words);
    assert_eq!(asm, export_asm(song, &image));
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
    assert!(!written.rows.is_empty());
    assert!(
        written
            .rows
            .iter()
            .all(|row| *row == [Cell::default(); CHANNELS]),
        "a new song has no notes"
    );
    let asm = dir.join("new.sasm");
    let out = erence(&["--export", asm.to_str().unwrap(), song.to_str().unwrap()]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_exports(&std::fs::read_to_string(&asm).unwrap(), &written);
}

#[test]
fn the_demo_song_exports_and_renders() {
    let dir = Scratch::new("demo");
    let song = dir.join("demo.erence");
    std::fs::write(&song, DEMO).unwrap();
    let asm = dir.join("demo.sasm");
    let out = erence(&["--export", asm.to_str().unwrap(), song.to_str().unwrap()]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert!(
        text(&out.stdout).contains("/ 65536 bytes"),
        "{}",
        text(&out.stdout)
    );
    let asm = std::fs::read_to_string(asm).unwrap();
    assert_exports(&asm, &read_song(&song));
    // The demo does not loop, so a program can wait for it to end: the five channels with notes
    assert!(asm.contains(":erence_done_mask\n.DQ #0x002F0000"), "{asm}");

    let wav = dir.join("demo.wav");
    let out = erence(&["--render", wav.to_str().unwrap(), song.to_str().unwrap()]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    let heard = read_wav(&wav).unwrap();
    let want = render(&read_song(&song), &RenderOpts::default(), false).unwrap();
    // 3.5 s at 31,960 Hz, and the reader mixes the two channels down.
    assert!(
        (110_000..114_000).contains(&heard.samples.len()),
        "{} frames",
        heard.samples.len()
    );
    assert!(heard.samples.iter().any(|v| v.abs() > 0.1), "silent");
    let mixed: Vec<f32> = want
        .frames
        .iter()
        .map(|(l, r)| (f32::from(*l) / 32768.0 + f32::from(*r) / 32768.0) / 2.0)
        .collect();
    assert_eq!(heard.samples, mixed);
}

#[test]
fn a_bad_call_says_what_was_wrong_and_fails() {
    let out = erence(&["--export", "only-one-argument.sasm"]);
    assert!(!out.status.success());
    assert!(
        text(&out.stderr).contains("usage: erence --export"),
        "{}",
        text(&out.stderr)
    );

    let dir = Scratch::new("bad");
    let missing = dir.join("missing.erence");
    let out = erence(&[
        "--render",
        dir.join("x.wav").to_str().unwrap(),
        missing.to_str().unwrap(),
    ]);
    assert!(!out.status.success());
    assert!(
        text(&out.stderr).contains("missing.erence"),
        "{}",
        text(&out.stderr)
    );

    let not_a_song = dir.join("not.erence");
    std::fs::write(&not_a_song, "hello\n").unwrap();
    let out = erence(&[
        "--export",
        dir.join("x.sasm").to_str().unwrap(),
        not_a_song.to_str().unwrap(),
    ]);
    assert!(!out.status.success());
    assert!(
        text(&out.stderr).contains("not an ERENCE 1 file"),
        "{}",
        text(&out.stderr)
    );
}

#[test]
fn help_lists_the_commands() {
    let out = erence(&["--help"]);
    assert!(out.status.success());
    let help = text(&out.stdout);
    for word in ["--export", "--render", "--new"] {
        assert!(help.contains(word), "{help}");
    }
}
