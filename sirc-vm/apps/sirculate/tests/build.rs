//! Builds from real PNG files, and checks the words against the SIRCADA formats.

use std::path::Path;

use sirculate::image::Picture;
use sirculate::tiles::convert;
use toolchain::data::object::try_build_object_from_sources;
use toolchain::data::sources::Sources;
use toolchain::parsers::shared::parse_tokens;

const CLEAR: [u8; 4] = [0, 0, 0, 0];
const BLACK: [u8; 4] = [0, 0, 0, 255];
const RED: [u8; 4] = [255, 0, 0, 255];

fn save(path: &Path, width: u32, height: u32, pixel: impl Fn(u32, u32) -> [u8; 4]) {
    let file = std::fs::File::create(path).unwrap();
    let mut encoder = png::Encoder::new(file, width, height);
    encoder.set_color(png::ColorType::Rgba);
    let data: Vec<u8> = (0..height)
        .flat_map(|y| (0..width).map(move |x| (x, y)))
        .flat_map(|(x, y)| pixel(x, y))
        .collect();
    encoder
        .write_header()
        .unwrap()
        .write_image_data(&data)
        .unwrap();
}

fn picture(width: u32, height: u32, pixel: impl Fn(u32, u32) -> [u8; 4]) -> Picture {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("p.png");
    save(&path, width, height, pixel);
    Picture::load(&path).unwrap()
}

#[test]
fn flipped_tiles_are_stored_once_and_black_stays_opaque() {
    // A dot in one corner of the first tile, mirrored into the next three.
    let converted = convert(&[picture(32, 8, |x, y| match (x, y) {
        (0, 0) | (15, 0) => BLACK,
        (16, 7) | (31, 7) => BLACK,
        _ => CLEAR,
    })])
    .unwrap();
    assert_eq!(converted.tiles.len(), 2 * 16);
    assert_eq!(converted.tiles[16], 0x1000);
    assert_eq!(
        converted.maps[0].entries[..5],
        [1, 0x4001, 0x8001, 0xC001, 0]
    );
    // Opaque black is a colour of its own, in entry 1.
    assert_eq!(converted.palettes[..3], [0, 0, 0]);
}

#[test]
fn tiles_that_do_not_fit_one_palette_get_another() {
    // Two tiles of 8 colours each, none shared.
    let converted = convert(&[picture(16, 8, |x, _| {
        let level = u8::try_from(x).unwrap() * 16;
        [level, 0, 255, 255]
    })])
    .unwrap();
    assert_eq!(converted.palettes.len(), 2 * 16);
    let selects: Vec<u16> = converted.maps[0].entries[..2]
        .iter()
        .map(|e| (e >> 10) & 7)
        .collect();
    assert_ne!(selects[0], selects[1]);
}

#[test]
fn a_wide_map_is_two_screens() {
    let converted = convert(&[picture(264, 8, |x, _| if x >= 256 { RED } else { CLEAR })]).unwrap();
    let map = &converted.maps[0];
    assert_eq!((map.width, map.height), (64, 32));
    assert_eq!(map.entries[1024], 1);
    assert_eq!(map.entries.iter().filter(|e| **e != 0).count(), 1);
    assert_eq!(converted.palettes[1], 0x7C00);
}

#[test]
fn pictures_that_cannot_be_shown_are_refused() {
    let busy = picture(8, 8, |x, y| {
        [
            u8::try_from(x * 32).unwrap(),
            u8::try_from(y * 32).unwrap(),
            0,
            255,
        ]
    });
    let message = convert(&[busy]).unwrap_err().to_string();
    assert!(message.contains("64 colours"), "{message}");

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("soft.png");
    save(&path, 8, 8, |_, _| [0, 0, 0, 128]);
    let message = Picture::load(&path).unwrap_err().to_string();
    assert!(message.contains("partly transparent"), "{message}");
}

#[test]
fn the_output_assembles() {
    let dir = tempfile::tempdir().unwrap();
    save(&dir.path().join("sky.png"), 16, 16, |_, _| RED);
    save(&dir.path().join("ground.png"), 16, 16, |_, _| BLACK);
    let manifest = dir.path().join("assets.toml");
    std::fs::write(
        &manifest,
        "[[tileset]]\nname = \"level\"\nimages = [\"sky.png\", \"ground.png\"]\n",
    )
    .unwrap();

    let output = sirculate::build(&manifest).unwrap();
    assert!(output.constants.contains(".EQU $SKY_MAP_WORDS #1024\n"));

    let source = dir.path().join("all.sasm");
    std::fs::write(dir.path().join("assets.sinc"), &output.constants).unwrap();
    std::fs::write(
        &source,
        format!(".INC \"assets.sinc\"\n{}", output.assembly),
    )
    .unwrap();
    let sources = Sources::load(&source).unwrap();
    let (rest, tokens) = parse_tokens(&sources.combined).unwrap();
    assert_eq!(rest, "");
    try_build_object_from_sources(tokens, &sources)
        .map_err(|e| e.message)
        .unwrap();
}

#[test]
fn the_command_line_writes_both_files_and_reports_errors() {
    let dir = tempfile::tempdir().unwrap();
    save(&dir.path().join("sky.png"), 8, 8, |_, _| RED);
    let manifest = dir.path().join("game.toml");
    std::fs::write(
        &manifest,
        "[[tileset]]\nname = \"level\"\nimages = [\"sky.png\"]\n",
    )
    .unwrap();
    let out = tempfile::tempdir().unwrap();
    let run = |manifest: &Path| {
        std::process::Command::new(env!("CARGO_BIN_EXE_sirculate"))
            .arg("build")
            .arg(manifest)
            .arg("--out-dir")
            .arg(out.path())
            .output()
            .unwrap()
    };

    assert!(run(&manifest).status.success());
    assert!(out.path().join("game.sasm").is_file());
    assert!(out.path().join("game.sinc").is_file());

    let failed = run(&dir.path().join("missing.toml"));
    assert!(!failed.status.success());
    assert!(String::from_utf8_lossy(&failed.stderr).contains("missing.toml"));
}
