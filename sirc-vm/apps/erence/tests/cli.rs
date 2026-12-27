//! The command line of `erence`: new, export and render, and the errors a bad call gives.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU32, Ordering};

use sirc_umf::compile::{compile, export_asm, render, RenderOpts};
use sirc_umf::song::{Cell, Song, CHANNELS};

const DEMO: &str = include_str!("../../../../examples/erence/demo.erence");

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
    assert_eq!(word(40) as usize, file.len() - 44);
    file[44..]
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
    assert!(!written.patterns[0].is_empty());
    assert!(
        written.patterns[0]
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
    let heard = stereo_frames(&wav);
    let want = render(&read_song(&song), &RenderOpts::default(), false).unwrap();
    // 3.5 s at 31,960 Hz
    assert!(
        (110_000..114_000).contains(&heard.len()),
        "{} frames",
        heard.len()
    );
    assert!(heard.iter().any(|(l, _)| l.unsigned_abs() > 3000), "silent");
    assert!(heard.iter().any(|(l, r)| l != r), "the demo is not mono");
    assert_eq!(heard, want.frames);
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
