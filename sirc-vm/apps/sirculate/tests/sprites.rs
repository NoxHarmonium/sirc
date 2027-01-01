//! Sprite sheets, checked against the SIRCADA sprite formats.

use sirculate::image::Picture;
use sirculate::sprites::{convert, SpriteSize};
use SpriteSize::{Eight, Sixteen};

/// A picture from a function of the position.
fn picture(
    name: &str,
    width: usize,
    height: usize,
    pixel: impl Fn(usize, usize) -> Option<u16>,
) -> Picture {
    let pixels = (0..width * height)
        .map(|i| pixel(i % width, i / width))
        .collect();
    Picture::new(name, width, height, pixels).unwrap()
}

#[test]
fn a_large_frame_is_four_quadrants() {
    // One dot in the top left of each quadrant, each a different colour.
    let sheet = convert(
        "a",
        Sixteen,
        &[picture("p.png", 16, 16, |x, y| match (x, y) {
            (0, 0) => Some(1),
            (8, 0) => Some(2),
            (0, 8) => Some(3),
            (8, 8) => Some(4),
            _ => None,
        })],
    )
    .unwrap();
    assert_eq!(sheet.tiles.len(), 64);
    let firsts: Vec<u16> = sheet.tiles.iter().step_by(16).copied().collect();
    assert_eq!(firsts, [0x1000, 0x2000, 0x3000, 0x4000]);
}

#[test]
fn frames_keep_their_order_and_trailing_blanks_go() {
    // Frames 0 and 2 drawn, 1 blank, 3 blank: three frames, then a second picture.
    let walk = picture("walk.png", 16, 16, |x, y| {
        (y < 8 && x < 8 || y >= 8 && x < 8).then_some(5)
    });
    let coin = picture("coin.png", 8, 8, |_, _| Some(6));
    let sheet = convert("a", Eight, &[walk, coin]).unwrap();
    let strips: Vec<_> = sheet
        .strips
        .iter()
        .map(|s| {
            (
                s.name.as_str(),
                s.first_tile,
                s.frames,
                s.trimmed,
                s.palette,
            )
        })
        .collect();
    assert_eq!(strips, [("walk", 0, 3, 1, 0), ("coin", 3, 1, 0, 0)]);
    assert_eq!(sheet.tile_count(), 4);
    assert_eq!(sheet.tiles[16], 0);
    assert_eq!(sheet.palettes[..3], [0, 5, 6]);
}

#[test]
fn sheets_that_cannot_be_sprites_are_refused() {
    let refuse = |size, pictures: &[Picture]| convert("a", size, pictures).unwrap_err().to_string();
    let odd = picture("p.png", 24, 16, |_, _| Some(1));
    assert!(refuse(Sixteen, &[odd]).contains("does not divide"));
    let busy = picture("p.png", 16, 8, |x, _| Some(u16::try_from(x).unwrap()));
    assert!(refuse(Eight, &[busy]).contains("16 colours"));
    let empty = picture("p.png", 8, 8, |_, _| None);
    assert!(refuse(Eight, &[empty]).contains("nothing in it"));
    let long = picture("p.png", 512, 40, |_, _| Some(1));
    assert!(refuse(Eight, &[long]).contains("more than 256 tiles"));
}

#[test]
fn a_manifest_of_sprites_builds_and_names_may_not_collide() {
    let dir = tempfile::tempdir().unwrap();
    let file = std::fs::File::create(dir.path().join("hero.png")).unwrap();
    let mut encoder = png::Encoder::new(file, 16, 16);
    encoder.set_color(png::ColorType::Rgba);
    encoder
        .write_header()
        .unwrap()
        .write_image_data(&[255; 16 * 16 * 4])
        .unwrap();
    let manifest = dir.path().join("assets.toml");
    let sheet = "[[sprites]]\nname = \"actors\"\nsize = 16\nimages = [\"hero.png\"]\n";
    std::fs::write(&manifest, sheet).unwrap();

    let assets = sirculate::convert(&manifest).unwrap();
    let output = sirculate::emit::emit(&assets);
    assert!(output.assembly.contains("\n:actors_sprite_tiles\n"));
    assert!(output.constants.contains(".EQU $HERO_FRAMES #1\n"));
    assert!(sirculate::report::report(&assets).contains("Tiles             1 / 256"));

    for (bad, part) in [
        (sheet.replace("16", "12"), "8 or 16"),
        (format!("{sheet}{sheet}"), "used twice"),
        (
            format!("[[tileset]]\nname = \"actors_sprite\"\nimages = [\"x.png\"]\n{sheet}"),
            "used twice",
        ),
    ] {
        std::fs::write(&manifest, bad).unwrap();
        let message = sirculate::convert(&manifest).unwrap_err().to_string();
        assert!(message.contains(part), "{message}");
    }
}

#[test]
fn the_palette_message_is_about_pictures_and_an_empty_sheet_is_refused() {
    // Nine pictures of nine colours each, none shared.
    let pictures: Vec<Picture> = (0..9u16)
        .map(|n| {
            picture("p.png", 16, 8, |x, y| {
                Some(n * 9 + u16::try_from((x + y * 16) % 9).unwrap())
            })
        })
        .collect();
    let message = convert("a", Eight, &pictures).unwrap_err().to_string();
    assert!(
        message.contains("Each picture needs one palette"),
        "{message}"
    );
    assert!(!message.contains("tileset"), "{message}");
    assert!(convert("a", Eight, &[]).is_err());
    assert!(SpriteSize::try_from(12).is_err());
}
