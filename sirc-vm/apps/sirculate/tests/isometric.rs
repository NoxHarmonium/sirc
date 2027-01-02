//! Diamond sheets, checked against the simulator's reading of Mode 2 video memory.

use device_sircada::iso::{map_geometry, sample, texel_at};
use sirculate::image::Picture;
use sirculate::isometric::{convert, Object, TOP_COLUMN};
use sirculate::Assets;
use toolchain::data::object::try_build_object_from_sources;
use toolchain::data::sources::Sources;
use toolchain::parsers::shared::parse_tokens;

const WIDTHS: [i32; 16] = [1, 5, 9, 13, 17, 21, 25, 29, 31, 27, 23, 19, 15, 11, 7, 3];

fn inside(x: usize, y: usize) -> bool {
    let from_top = i32::try_from(x % 32).unwrap() - TOP_COLUMN;
    from_top.abs() <= WIDTHS[y % 16] / 2
}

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
fn a_placed_diamond_is_shown_as_it_was_drawn() {
    let colour = |x: usize, y: usize| u16::try_from((x + 3 * y) % 15 + 1).unwrap();
    // Two diamonds: the second is the one placed.
    let sheet = picture("t.png", 64, 16, |x, y| inside(x, y).then(|| colour(x, y)));
    let block = convert("land", &[sheet], &[]).unwrap();
    let entry = block.strips[0].entries[1];
    assert_eq!(entry & 0x3FF, 2);

    // Memory: a map at 0 with the diamond in cell (0, 0), and the tiles at 0x1000.
    let read = |address: u16| match address {
        0 => entry,
        0x1000.. => block.tiles[usize::from(address - 0x1000)],
        _ => 0,
    };
    let palette = &block.palettes[usize::from((entry >> 10) & 7) * 16..][..16];
    let geometry = map_geometry(false, false);
    let mut shown = 0;
    for y in 0..16i32 {
        for x in -16..16i32 {
            let (u, v) = texel_at(x, y);
            if !((0..16).contains(&u) && (0..16).contains(&v)) {
                continue;
            }
            let (value, _) = sample(&read, geometry, 0, 0x1000, x, y);
            let column = usize::try_from(x + TOP_COLUMN).unwrap() + 32;
            let row = usize::try_from(y).unwrap();
            assert_eq!(
                palette[usize::from(value)],
                colour(column, row),
                "({x}, {y})"
            );
            shown += 1;
        }
    }
    assert_eq!(shown, 256);
}

#[test]
fn a_palette_error_counts_only_what_is_in_the_diamonds() {
    // Nine diamonds of 15 colours of their own, with a guide colour around them.
    let sheet = picture("p.png", 288, 16, |x, y| {
        let colour = if inside(x, y) {
            (x / 32) * 15 + (x + y) % 15 + 1
        } else {
            999
        };
        Some(u16::try_from(colour).unwrap())
    });
    let message = convert("land", &[sheet], &[]).unwrap_err().to_string();
    assert!(message.contains("p.png  135 colours"), "{message}");
}

#[test]
fn a_block_bigger_than_video_memory_warns_and_one_too_big_to_measure_is_refused() {
    let full = |diamonds: usize| {
        let (width, height) = (512, diamonds.div_ceil(16) * 16);
        picture("p.png", width, height, move |x, y| {
            (inside(x, y) && y / 16 * 16 + x / 32 < diamonds).then_some(1)
        })
    };
    let report = |diamonds| {
        let assets = Assets {
            tilesets: vec![],
            sprites: vec![],
            isometric: vec![convert("land", &[full(diamonds)], &[]).unwrap()],
        };
        sirculate::report::report(&assets)
    };
    // With the empty tile, 512 tiles are exactly video memory.
    assert!(!report(511).contains("Warning"));
    let over = report(512);
    assert!(over.contains("32832 / 32768 words"), "{over}");
    assert!(over.contains("Warning"), "{over}");

    let two = [full(512), full(511)];
    let message = convert("land", &two, &[]).unwrap_err().to_string();
    assert!(message.contains("more than 1023 tiles"), "{message}");
    assert!(convert("land", &[full(512), full(510)], &[]).is_ok());
}

#[test]
fn the_template_has_transparent_diamonds_and_opaque_gaps() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/templates/diamonds.png");
    let template = Picture::load(path.as_ref()).unwrap();
    assert_eq!((template.width(), template.height()), (128, 16));
    for y in 0..16 {
        for x in 0..128 {
            assert_eq!(template.pixel(x, y).is_none(), inside(x, y), "({x}, {y})");
        }
    }
}

#[test]
fn a_stamped_object_is_shown_as_it_was_drawn() {
    // A shape that is no diamond, taller than its base, with a hole in it.
    let colour = |x: usize, y: usize| {
        let hole = (30..40).contains(&x) && (20..30).contains(&y);
        (x > 3 && !hole).then(|| u16::try_from((x / 5 + y / 7) % 15 + 1).unwrap())
    };
    let object = Object {
        picture: picture("station.png", 70, 53, colour),
        base: (33, 21),
    };
    let block = convert("land", &[], &[object]).unwrap();
    let stamp = &block.stamps[0];
    assert!(stamp.pieces.iter().any(|p| p.du < 0 || p.dv < 0));

    // Stamp it on a map at 0 with its base at cell (10, 10), tiles at 0x1000.
    let mut map = [0u16; 1024];
    for piece in &stamp.pieces {
        let (u, v) = (10 + piece.du, 10 + piece.dv);
        map[usize::try_from(v * 32 + u).unwrap()] = piece.entry;
    }
    let read = |address: u16| match address {
        0x1000.. => block.tiles[usize::from(address - 0x1000)],
        _ => map[usize::from(address)],
    };
    let geometry = map_geometry(false, false);
    // The plane pixel of the top point of cell (10, 10).
    let (left, top) = (0, 160);
    for y in 0..53usize {
        for x in 0..70usize {
            let plane_x = left + i32::try_from(x).unwrap() - 33;
            let plane_y = top + i32::try_from(y).unwrap() - 21;
            let (value, entry) = sample(&read, geometry, 0, 0x1000, plane_x, plane_y);
            let palette = &block.palettes[usize::from((entry >> 10) & 7) * 16..][..16];
            let shown = (value != 0).then(|| palette[usize::from(value)]);
            assert_eq!(shown, colour(x, y), "({x}, {y})");
        }
    }
}

#[test]
fn objects_share_tiles_that_are_the_same() {
    let object = |name: &str| Object {
        picture: picture(name, 128, 64, |_, _| Some(1)),
        base: (64, 0),
    };
    let block = convert("land", &[], &[object("a.png"), object("b.png")]).unwrap();
    let [a, b] = &block.stamps[..] else {
        panic!("two stamps");
    };
    assert_eq!(a.pieces, b.pieces);
    assert!(a.new_tiles < a.pieces.len());
    assert_eq!(b.new_tiles, 0);
}

#[test]
fn a_base_outside_the_picture_is_refused() {
    for base in [(-1, 0), (96, 0), (48, 400), (i32::MIN, 0)] {
        let object = Object {
            picture: picture("station.png", 96, 56, |_, _| Some(1)),
            base,
        };
        let message = convert("land", &[], &[object]).unwrap_err().to_string();
        assert!(
            message.contains("outside the 96 by 56 picture"),
            "{message}"
        );
    }
}

#[test]
fn a_base_is_exactly_two_numbers() {
    let dir = tempfile::tempdir().unwrap();
    let manifest = dir.path().join("assets.toml");
    for base in ["[1]", "[1, 2, 3]", "[1, 2, \"oops\"]"] {
        let text = format!(
            "[[isometric]]\nname = \"land\"\nobjects = [{{ image = \"a.png\", base = {base} }}]\n"
        );
        std::fs::write(&manifest, text).unwrap();
        let message = sirculate::build(&manifest).unwrap_err().to_string();
        assert!(!message.contains("a.png:"), "{base}: {message}");
    }
}

#[test]
fn an_object_that_wraps_onto_itself_is_reported() {
    // A thin pole, 33 cells long: its two ends meet on a map 32 cells each way.
    let object = Object {
        picture: picture("pole.png", 32, 512, |x, _| (x == 15).then_some(1)),
        base: (15, 497),
    };
    let block = convert("land", &[], &[object]).unwrap();
    assert!(block.stamps[0].overwrites_itself(32, 32));
    let assets = Assets {
        tilesets: vec![],
        sprites: vec![],
        isometric: vec![block],
    };
    let report = sirculate::report::report(&assets);
    assert!(
        report.contains("pole overwrites itself on a 32x32 map"),
        "{report}"
    );
    assert!(!report.contains("64x64"), "{report}");
}

#[test]
fn blocks_that_name_one_palette_get_the_same_colours_in_the_same_places() {
    let dir = tempfile::tempdir().unwrap();
    for (name, grey) in [("light.png", 200), ("dark.png", 40)] {
        let file = std::fs::File::create(dir.path().join(name)).unwrap();
        let mut encoder = png::Encoder::new(file, 32, 16);
        encoder.set_color(png::ColorType::Grayscale);
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(&[grey; 32 * 16]).unwrap();
    }
    let manifest = dir.path().join("assets.toml");
    let write = |second: &str| {
        let text = format!(
            "[[isometric]]\nname = \"a\"\npalette = \"terrain\"\nimages = [\"light.png\"]\n\
             [[isometric]]\nname = \"b\"\npalette = \"{second}\"\nimages = [\"dark.png\"]\n"
        );
        std::fs::write(&manifest, text).unwrap();
    };

    write("terrain");
    let assets = sirculate::convert(&manifest).unwrap();
    let [a, b] = &assets.isometric[..] else {
        panic!("two blocks");
    };
    assert_eq!((a.name.as_str(), b.name.as_str()), ("a", "b"));
    assert_eq!(a.palettes, b.palettes);
    // Both greys are in the one palette, so the two blocks' tiles use different values of it.
    assert_ne!(a.tiles, b.tiles);

    write("terain");
    let message = sirculate::build(&manifest).unwrap_err().to_string();
    assert!(
        message.contains("only isometric a uses palette"),
        "{message}"
    );
}

#[test]
fn numbers_run_on_across_pictures_and_trailing_blanks_go() {
    // Cell 0 drawn, cell 1 blank, cell 2 drawn, cell 3 blank.
    let first = picture("a.png", 64, 32, |x, y| {
        (x < 32 && inside(x, y)).then_some(1)
    });
    let second = picture("b.png", 32, 16, |x, y| inside(x, y).then_some(2));
    let block = convert("land", &[first, second], &[]).unwrap();
    let [a, b] = &block.strips[..] else {
        panic!("two strips");
    };
    assert_eq!((a.first_tile, a.entries.len(), a.trimmed), (1, 3, 1));
    assert_eq!((b.first_tile, b.entries.len(), b.trimmed), (4, 1, 0));
    assert_eq!(block.tiles.len(), 5 * 64);
    assert!(block.tiles[2 * 64..3 * 64].iter().all(|w| *w == 0));
}

#[test]
fn what_is_drawn_between_the_diamonds_is_discarded() {
    // A guide colour around the diamond makes no difference, even one colour too many.
    let diamond = |x: usize, y: usize| u16::try_from((x + y) % 15 + 1).unwrap();
    let bare = picture("p.png", 32, 16, |x, y| inside(x, y).then(|| diamond(x, y)));
    let guided = picture("p.png", 32, 16, |x, y| {
        Some(if inside(x, y) { diamond(x, y) } else { 99 })
    });
    assert_eq!(
        convert("land", &[guided], &[]).unwrap(),
        convert("land", &[bare], &[]).unwrap()
    );
}

#[test]
fn sheets_that_cannot_be_tiles_are_refused() {
    let refuse = |p: Picture| convert("land", &[p], &[]).unwrap_err().to_string();
    let odd = picture("p.png", 16, 16, |_, _| None);
    assert!(refuse(odd).contains("does not divide"));
    let busy = picture("p.png", 32, 16, |x, y| {
        inside(x, y).then(|| u16::try_from(x).unwrap())
    });
    assert!(refuse(busy).contains("colours"));
    let empty = picture("p.png", 32, 16, |_, _| None);
    assert!(refuse(empty).contains("nothing in it"));
}

#[test]
fn a_manifest_builds_and_assembles() {
    let dir = tempfile::tempdir().unwrap();
    let file = std::fs::File::create(dir.path().join("track.png")).unwrap();
    let mut encoder = png::Encoder::new(file, 32, 16);
    encoder.set_color(png::ColorType::Rgba);
    let pixels: Vec<u8> = (0..32 * 16)
        .flat_map(|i| {
            if inside(i % 32, i / 32) {
                [255; 4]
            } else {
                [0; 4]
            }
        })
        .collect();
    encoder
        .write_header()
        .unwrap()
        .write_image_data(&pixels)
        .unwrap();
    let manifest = dir.path().join("assets.toml");
    std::fs::write(
        &manifest,
        "[[isometric]]\nname = \"land\"\nimages = [\"track.png\"]\n\
         objects = [{ image = \"track.png\", base = [15, 0] }]\n",
    )
    .unwrap();

    let output = sirculate::build(&manifest).unwrap();

    assert!(output.assembly.contains(":land_iso_tiles"));
    assert!(output.assembly.contains(":track_entries\n.DW #0x0001"));
    assert!(output.constants.contains(".EQU $TRACK_TILE #1"));
    assert!(output.constants.contains(".EQU $TRACK_COUNT #1"));
    assert!(output.constants.contains(".EQU $TRACK_CELLS #1"));
    assert!(output
        .assembly
        .contains(":track_stamp\n.DW #0x0000\n.DW #0x0000\n.DW #0x0001"));
    let source = dir.path().join("all.sasm");
    std::fs::write(&source, &output.assembly).unwrap();
    let sources = Sources::load(&source).unwrap();
    let (rest, tokens) = parse_tokens(&sources.combined).unwrap();
    assert_eq!(rest, "");
    assert!(try_build_object_from_sources(tokens, &sources).is_ok());
}
