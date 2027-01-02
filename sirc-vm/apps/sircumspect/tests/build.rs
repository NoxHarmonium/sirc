//! Builds from real WAV files, through the command line.

use std::path::Path;

use sirc_umf::wav::write_wav;
use toolchain::data::object::try_build_object_from_sources;
use toolchain::data::sources::Sources;
use toolchain::parsers::shared::parse_tokens;

/// A stereo file of `count` samples all at `level`.
fn save(path: &Path, rate: u32, count: usize, level: i16) {
    write_wav(path, &vec![(level, level); count], rate).unwrap();
}

fn manifest(dir: &Path, text: &str) -> std::path::PathBuf {
    let path = dir.join("sounds.toml");
    std::fs::write(&path, text).unwrap();
    path
}

#[test]
fn sounds_are_resampled_packed_and_described() {
    let dir = tempfile::tempdir().unwrap();
    save(&dir.path().join("beep.wav"), 16000, 5, 16384);
    save(&dir.path().join("low.wav"), 16000, 4, -16384);
    let path = manifest(
        dir.path(),
        "[[bank]]\nname = \"fx\"\nrate = 8000\nfade = 0\nsounds = [\"beep.wav\", \"low.wav\"]\n",
    );
    let banks = sircumspect::convert(&path).unwrap();
    // 2.5 samples round to 3, padded to 4; then 2 at full scale downwards.
    assert_eq!(banks[0].words, [0x7F7F, 0x7F00, 0x8181]);
    let low = &banks[0].sounds[1];
    assert_eq!((low.offset, low.length), (4, 2));
    // 8000 / 31960.226 in 16.16.
    assert_eq!(low.step, 16404);
    assert!(sircumspect::report(&banks).contains("6 / 65536 bytes"));
}

#[test]
fn a_sound_is_faded_and_can_keep_its_level() {
    let dir = tempfile::tempdir().unwrap();
    save(&dir.path().join("hum.wav"), 1000, 8, 16384);
    let path = manifest(
        dir.path(),
        "[[bank]]\nname = \"fx\"\nnormalise = false\nsounds = [\"hum.wav\"]\n",
    );
    // A 2 ms fade is two samples at 1 kHz: silent, then half, at each end.
    let banks = sircumspect::convert(&path).unwrap();
    assert_eq!(banks[0].words, [0x0020, 0x4040, 0x4040, 0x2000]);
}

#[test]
fn the_command_line_writes_files_that_assemble() {
    let dir = tempfile::tempdir().unwrap();
    save(&dir.path().join("beep.wav"), 8000, 100, 1000);
    let path = manifest(
        dir.path(),
        "[[bank]]\nname = \"fx\"\nsounds = [\"beep.wav\"]\n",
    );
    let run = || {
        std::process::Command::new(env!("CARGO_BIN_EXE_sircumspect"))
            .arg("build")
            .arg(&path)
            .output()
            .unwrap()
    };
    let output = run();
    assert!(output.status.success());
    assert!(String::from_utf8_lossy(&output.stdout).contains("Audio memory    100"));

    let constants = std::fs::read_to_string(dir.path().join("sounds.sinc")).unwrap();
    assert!(constants.contains(".EQU $BEEP_LENGTH #100\n"));
    let assembly = std::fs::read_to_string(dir.path().join("sounds.sasm")).unwrap();
    let source = dir.path().join("all.sasm");
    std::fs::write(&source, format!(".INC \"sounds.sinc\"\n{assembly}")).unwrap();
    let sources = Sources::load(&source).unwrap();
    let (rest, tokens) = parse_tokens(&sources.combined).unwrap();
    assert_eq!(rest, "");
    try_build_object_from_sources(tokens, &sources)
        .map_err(|e| e.message)
        .unwrap();

    std::fs::write(dir.path().join("sounds.sinc"), "; mine\n").unwrap();
    assert!(!run().status.success());
}

#[test]
fn what_cannot_be_played_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    save(&dir.path().join("long.wav"), 8000, 70_000, 100);
    let refuse = |text: &str| {
        sircumspect::convert(&manifest(dir.path(), text))
            .unwrap_err()
            .to_string()
    };
    let long = refuse("[[bank]]\nname = \"a\"\nsounds = [\"long.wav\"]\n");
    assert!(long.contains("use a lower rate"), "{long}");
    let twice = refuse("[[bank]]\nname = \"a\"\nsounds = [\"x.wav\", \"X.wav\"]\n");
    assert!(twice.contains("used twice"), "{twice}");
    assert!(refuse("").contains("no [[bank]]"));
    assert!(refuse("[[bank]]\nname = \"a\"\nsounds = [\"none.wav\"]\n").contains("none.wav"));
}

#[test]
fn the_length_checked_is_the_length_made_and_errors_say_what_helps() {
    let dir = tempfile::tempdir().unwrap();
    save(&dir.path().join("odd.wav"), 48_000, 240, 100);
    save(&dir.path().join("click.wav"), 48_000, 1, 100);
    let run = |sound: &str, rate: u32| {
        let text = format!("[[bank]]\nname = \"a\"\nrate = {rate}\nsounds = [\"{sound}\"]\n");
        sircumspect::convert(&manifest(dir.path(), &text))
    };
    assert_eq!(run("odd.wav", 44_100).unwrap()[0].sounds[0].length, 221);
    // The chip model's output rate; rounded to 31960.226 Hz this would be 14,949.
    assert_eq!(run("odd.wav", 7_290).unwrap()[0].sounds[0].step, 14_948);
    let short = run("click.wav", 8000).unwrap_err().to_string();
    assert!(short.contains("use a higher rate"), "{short}");
    let missing = run("gone.wav", 8000).unwrap_err().to_string();
    assert_eq!(missing.matches("gone.wav").count(), 1, "{missing}");
}

#[test]
fn a_sound_above_the_new_rate_becomes_near_silence() {
    let dir = tempfile::tempdir().unwrap();
    let frames = [(0, 0), (14000, 14000), (-14000, -14000)].repeat(1600);
    write_wav(&dir.path().join("high.wav"), &frames, 48_000).unwrap();
    let text = "[[bank]]\nname = \"a\"\nrate = 16000\nsounds = [\"high.wav\"]\n";
    let banks = sircumspect::convert(&manifest(dir.path(), text)).unwrap();
    let loudest = banks[0]
        .words
        .iter()
        .flat_map(|w| w.to_be_bytes())
        .map(|b| i8::from_be_bytes([b]).unsigned_abs())
        .max()
        .unwrap();
    println!("loudest {loudest}");
    assert!(loudest < 8, "{loudest}");
}
