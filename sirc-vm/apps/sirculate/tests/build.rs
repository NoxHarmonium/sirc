//! Builds from real PNG files, and checks the words against the SIRCADA formats.

use std::path::Path;

use sirculate::image::Picture;
use sirculate::output::write;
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
    let converted = convert(
        "t",
        &[picture(32, 8, |x, y| match (x, y) {
            (0, 0) | (15, 0) => BLACK,
            (16, 7) | (31, 7) => BLACK,
            _ => CLEAR,
        })],
    )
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
    let converted = convert(
        "t",
        &[picture(16, 8, |x, _| {
            let level = u8::try_from(x).unwrap() * 16;
            [level, 0, 255, 255]
        })],
    )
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
    let converted = convert(
        "t",
        &[picture(264, 8, |x, _| if x >= 256 { RED } else { CLEAR })],
    )
    .unwrap();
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
    let message = convert("t", &[busy]).unwrap_err().to_string();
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
    let report = String::from_utf8(run(&manifest).stdout).unwrap();
    assert!(report.contains("Tiles             2 / 1024"), "{report}");

    let failed = run(&dir.path().join("missing.toml"));
    assert!(!failed.status.success());
    assert!(String::from_utf8_lossy(&failed.stderr).contains("missing.toml"));
}

/// One 8 by 8 tile for each count, every colour different from all the others.
fn disjoint_tiles(counts: &[usize]) -> Picture {
    let mut next = 0;
    let tiles: Vec<Vec<u16>> = counts
        .iter()
        .map(|&count| {
            (0..count)
                .map(|_| {
                    next += 1;
                    next
                })
                .collect()
        })
        .collect();
    let width = counts.len() * 8;
    let pixels = (0..width * 8)
        .map(|i| {
            let tile = &tiles[i % width / 8];
            let inside = i / width * 8 + i % 8;
            Some(tile[inside % tile.len()])
        })
        .collect();
    Picture::new("p.png", width, 8, pixels).unwrap()
}

#[test]
fn palettes_the_quick_fit_misses_are_searched_for() {
    let picture = disjoint_tiles(&[15, 15, 15, 15, 15, 15, 9, 7, 4, 4, 3, 3]);
    let converted = convert("t", &[picture]).unwrap();
    assert_eq!(converted.palettes.len(), 8 * 16);
}

#[test]
fn colours_that_cannot_fit_say_so_and_name_the_pictures() {
    // Nine tiles of 9 colours: no two share a palette.
    let message = convert("level", &[disjoint_tiles(&[9; 9])])
        .unwrap_err()
        .to_string();
    for part in ["\"level\"", "p.png  81 colours", "cannot fit"] {
        assert!(message.contains(part), "{message}");
    }
}

#[test]
fn sixteen_bit_alpha_is_not_cut_short() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("deep.png");
    let load = |alpha: u16| {
        let file = std::fs::File::create(&path).unwrap();
        let mut encoder = png::Encoder::new(file, 1, 1);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Sixteen);
        let data: Vec<u8> = [u16::MAX, 0, 0, alpha]
            .iter()
            .flat_map(|s| s.to_be_bytes())
            .collect();
        encoder
            .write_header()
            .unwrap()
            .write_image_data(&data)
            .unwrap();
        Picture::load(&path).map(|p| p.pixel(0, 0))
    };
    assert_eq!(load(0).unwrap(), None);
    assert_eq!(load(u16::MAX).unwrap(), Some(0x7C00));
    for alpha in [0x0001, 0x00FF, 0xFF00, 0xFFFE] {
        assert!(load(alpha).is_err(), "{alpha:#06X}");
    }
}

#[test]
fn pictures_of_the_wrong_shape_are_refused() {
    assert!(Picture::new("p.png", 8, 8, vec![None; 63]).is_err());
    assert!(Picture::new("p.png", 520, 8, vec![None; 520 * 8]).is_err());
}

#[test]
fn only_generated_files_are_replaced_and_both_or_neither() {
    let dir = tempfile::tempdir().unwrap();
    save(&dir.path().join("title.png"), 8, 8, |_, _| RED);
    let manifest = dir.path().join("title.toml");
    // A tileset and its image may share a name.
    std::fs::write(
        &manifest,
        "[[tileset]]\nname = \"title\"\nimages = [\"title.png\"]\n",
    )
    .unwrap();
    let output = sirculate::build(&manifest).unwrap();
    let base = dir.path().join("new/deeper/title.toml");
    let sasm = base.with_extension("sasm");
    let sinc = base.with_extension("sinc");

    write(&output, &base, false).unwrap();
    write(&output, &base, false).unwrap();

    // Someone's own constants file: neither file changes.
    std::fs::write(&sinc, "; mine\n").unwrap();
    std::fs::remove_file(&sasm).unwrap();
    assert!(write(&output, &base, false).is_err());
    assert!(!sasm.exists());
    assert_eq!(std::fs::read_to_string(&sinc).unwrap(), "; mine\n");
    write(&output, &base, true).unwrap();
    assert_eq!(std::fs::read_to_string(&sinc).unwrap(), output.constants);
    assert_eq!(
        std::fs::read_dir(sinc.parent().unwrap()).unwrap().count(),
        2
    );
}

/// Spreading colours about can give two colourways of a tile different pixel values, so they no
/// longer share tile data. The tight arrangement the search finds must still be used then.
#[test]
fn a_spread_palette_that_costs_too_many_tiles_is_not_used() {
    let mut next = 0;
    let sets: Vec<Vec<u16>> = [9, 9, 9, 9, 8, 8, 8, 7, 7, 7, 4, 4, 4, 4, 4, 3, 3, 3, 3]
        .iter()
        .map(|&count| {
            (0..count)
                .map(|_| {
                    next += 1;
                    next
                })
                .collect()
        })
        .collect();
    // One tile of every set, then 600 patterns in each of two 4-colour sets.
    let mut tiles: Vec<[u16; 64]> = sets
        .iter()
        .map(|set| std::array::from_fn(|i| set[i % set.len()]))
        .collect();
    for set in [&sets[10], &sets[12]] {
        tiles.extend((0..600).map(|n: usize| {
            std::array::from_fn(|i| match i {
                0..=3 => set[i],
                4..=8 => set[(n >> (2 * (i - 4))) % 4],
                _ => set[0],
            })
        }));
    }
    let pixels = (0..512 * 512)
        .map(|i| {
            let (x, y) = (i % 512, i / 512);
            tiles
                .get(y / 8 * 64 + x / 8)
                .map(|tile| tile[y % 8 * 8 + x % 8])
        })
        .collect();
    let picture = Picture::new("p.png", 512, 512, pixels).unwrap();

    let converted = convert("t", &[picture]).unwrap();
    assert!(converted.tiles.len() / 16 <= 1 + sets.len() + 600);
}
