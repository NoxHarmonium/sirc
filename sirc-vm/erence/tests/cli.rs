//! The command line of `erence`: new, export and render, and the errors a bad call gives.

use std::path::PathBuf;
use std::process::{Command, Output};

const DEMO: &str = include_str!("../../../examples/erence/demo.erence");

fn erence(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_erence"))
        .args(args)
        .output()
        .expect("erence runs")
}

fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("cli-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

#[test]
fn a_new_song_is_an_empty_song_that_exports() {
    let dir = scratch("new");
    let song = dir.join("new.erence");
    let out = erence(&["--new", song.to_str().unwrap()]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert!(std::fs::read_to_string(&song)
        .unwrap()
        .starts_with("ERENCE 1"));
    let asm = dir.join("new.sasm");
    let out = erence(&["--export", asm.to_str().unwrap(), song.to_str().unwrap()]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert!(std::fs::read_to_string(&asm)
        .unwrap()
        .contains(":erence_regs"));
}

#[test]
fn the_demo_song_exports_and_renders() {
    let dir = scratch("demo");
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
    // The demo does not loop, so a program can wait for it to end: the five channels with notes
    assert!(asm.contains(":erence_done_mask\n.DQ #0x002F0000"), "{asm}");

    let wav = dir.join("demo.wav");
    let out = erence(&["--render", wav.to_str().unwrap(), song.to_str().unwrap()]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    let wav = std::fs::read(wav).unwrap();
    assert!(wav.starts_with(b"RIFF") && wav[8..12] == *b"WAVE");
    // Stereo 16-bit frames of 4 bytes: 3.5 s at 31,960 Hz
    let frames = (wav.len() - 44) / 4;
    assert!((110_000..114_000).contains(&frames), "{frames} frames");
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

    let dir = scratch("bad");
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
