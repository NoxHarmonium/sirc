//! `sircumspect export` and `sircumspect render`, on the song of `examples/erence`.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU32, Ordering};

use sirc_umf::compile::{compile, export_asm, render, RenderOpts};
use sirc_umf::song::{Instrument, Song, CHANNELS};

const DEMO: &str = include_str!("../../../../examples/erence/demo.erence");

fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_sircumspect"))
        .args(args)
        .output()
        .expect("sircumspect runs")
}

/// A directory of this run's own, removed when it is dropped.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        static MADE: AtomicU32 = AtomicU32::new(0);
        let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
            "song-{name}-{}-{}",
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
fn the_demo_song_exports_and_renders() {
    let dir = Scratch::new("demo");
    let song = dir.join("demo.erence");
    std::fs::write(&song, DEMO).unwrap();
    let asm = dir.join("demo.sasm");
    let out = run(&[
        "export",
        song.to_str().unwrap(),
        "-o",
        asm.to_str().unwrap(),
    ]);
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
    let out = run(&[
        "render",
        song.to_str().unwrap(),
        "-o",
        wav.to_str().unwrap(),
    ]);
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
fn only_generated_files_are_replaced() {
    let dir = Scratch::new("keep");
    let song = dir.join("demo.erence");
    std::fs::write(&song, DEMO).unwrap();
    let song = song.to_str().unwrap();
    // Without `-o` the files go beside the song, and can be made again.
    for command in ["export", "export", "render", "render"] {
        let out = run(&[command, song]);
        assert!(out.status.success(), "{}", text(&out.stderr));
    }

    let mine = dir.join("mine.sasm");
    std::fs::write(&mine, "; mine\n").unwrap();
    // A recording: a WAV file, but not one of ours.
    let recording = dir.join("kick.wav");
    // The same format as a render, as the VM's `--audio-wav` writes.
    sirc_umf::wav::write_wav(&recording, &[(1, 1)], 31_960).unwrap();
    for (command, path) in [("export", &mine), ("render", &recording)] {
        let before = std::fs::read(path).unwrap();
        let args = [command, song, "-o", path.to_str().unwrap()];
        assert!(!run(&args).status.success());
        assert_eq!(std::fs::read(path).unwrap(), before);
        assert!(run(&[&args[..], &["--force"]].concat()).status.success());
        assert_ne!(std::fs::read(path).unwrap(), before);
    }
}

#[test]
fn the_song_and_its_samples_are_never_written_over() {
    let dir = Scratch::new("inputs");
    let mut song = Song::default();
    let sample = dir.join("hit.wav");
    // Even an earlier render may since have become an instrument.
    let mut file = std::fs::File::create(&sample).unwrap();
    sirc_umf::wav::write_render(&mut file, &[(900, 900); 64], 31_960).unwrap();
    drop(file);
    song.instruments
        .push(Instrument::load_sample("hit", "hit.wav", Some(&dir.0), 39, 1).unwrap());
    let path = dir.join("song.erence");
    std::fs::write(&path, song.to_text()).unwrap();
    std::fs::hard_link(&sample, dir.join("link.wav")).unwrap();
    let before = std::fs::read(&sample).unwrap();

    let path = path.to_str().unwrap();
    for (command, out) in [
        ("render", "hit.wav"),
        ("render", "link.wav"),
        ("export", "hit.wav"),
        ("export", "song.erence"),
        // Through directories that do not exist yet.
        ("render", "a/../hit.wav"),
        ("export", "b/../song.erence"),
    ] {
        let out = dir.join(out);
        let out = run(&[command, path, "-o", out.to_str().unwrap(), "--force"]);
        assert!(!out.status.success());
        assert!(
            text(&out.stderr).contains("made from"),
            "{}",
            text(&out.stderr)
        );
    }
    assert_eq!(std::fs::read(&sample).unwrap(), before);

    // Nor is another recording replaced that way, without `--force`.
    let other = dir.join("other.wav");
    sirc_umf::wav::write_wav(&other, &[(1, 1)], 31_960).unwrap();
    let before = std::fs::read(&other).unwrap();
    let out = dir.join("c/../other.wav");
    assert!(!run(&["render", path, "-o", out.to_str().unwrap()])
        .status
        .success());
    assert_eq!(std::fs::read(&other).unwrap(), before);
}

#[test]
fn a_bad_song_says_what_was_wrong_and_fails() {
    let dir = Scratch::new("bad");
    let missing = dir.join("missing.erence");
    let not_a_song = dir.join("not.erence");
    std::fs::write(&not_a_song, "hello\n").unwrap();
    for (path, want) in [
        (missing, "missing.erence"),
        (not_a_song, "not an ERENCE 1 file"),
    ] {
        let out = run(&["export", path.to_str().unwrap()]);
        assert!(!out.status.success());
        assert!(text(&out.stderr).contains(want), "{}", text(&out.stderr));
    }
}
