//! Cutting pictures into 8 by 8 tiles, palettes and tilemaps.

use std::collections::{BTreeSet, HashMap};
use std::fmt::Write;

use crate::image::Picture;
use crate::palette::{pack, pack_tight, words, Unpacked, MAX_COLOURS, MAX_PALETTES};
use crate::Error;

const TILE: usize = 8;
const SCREEN: usize = 32;
/// A tile number is 10 bits.
pub const MAX_TILES: usize = 1024;

const FLIP_H: u16 = 1 << 14;
const FLIP_V: u16 = 1 << 15;

/// Pixel values 0 to 15, row by row.
type Tile = [u8; TILE * TILE];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Map {
    pub name: String,
    /// The picture's size in pixels.
    pub pixel_width: usize,
    pub pixel_height: usize,
    /// Size in entries: 32 or 64 each way.
    pub width: usize,
    pub height: usize,
    /// In video memory order: whole screens of 32 by 32, left to right then top to bottom.
    pub entries: Vec<u16>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConvertedTileset {
    pub name: String,
    /// Tile data, 16 words a tile, leftmost pixel in the top nibble. Tile 0 is empty.
    pub tiles: Vec<u16>,
    /// 16 words a palette. Entry 0 of each is never shown and is 0.
    pub palettes: Vec<u16>,
    pub maps: Vec<Map>,
}

/// The colours of the tile at (column, row) of a picture.
fn cut(picture: &Picture, column: usize, row: usize) -> [Option<u16>; TILE * TILE] {
    std::array::from_fn(|i| picture.pixel(column * TILE + i % TILE, row * TILE + i / TILE))
}

/// Says which pictures ask for the colours that did not fit.
fn over_budget(name: &str, pictures: &[Picture], why: &Unpacked) -> Error {
    let mut message = format!("tileset {name:?} exceeds the palette budget\n\n");
    for picture in pictures {
        let _ = writeln!(
            message,
            "  {}  {} colours",
            picture.path().display(),
            picture.colours().len()
        );
    }
    let reason = match why {
        Unpacked::Impossible => "The tiles cannot fit",
        Unpacked::GaveUp => "No way was found to fit the tiles (there may still be one)",
    };
    let _ = write!(
        message,
        "\n{reason} into {MAX_PALETTES} palettes of {MAX_COLOURS} colours.\n\
         Use fewer colours across the tileset, or split it into separate tilesets."
    );
    Error::Budget(message)
}

/// The set of colours of every tile, refusing a tile with too many.
fn colour_sets(pictures: &[Picture]) -> Result<Vec<BTreeSet<u16>>, Error> {
    let mut sets = BTreeSet::new();
    for picture in pictures {
        for row in 0..picture.height().div_ceil(TILE) {
            for column in 0..picture.width().div_ceil(TILE) {
                let set: BTreeSet<u16> = cut(picture, column, row).into_iter().flatten().collect();
                if set.len() > MAX_COLOURS {
                    return Err(Error::input(
                        picture.path(),
                        format!(
                            "the tile at ({}, {}) has {} colours, and a tile can have {MAX_COLOURS}",
                            column * TILE,
                            row * TILE,
                            set.len()
                        ),
                    ));
                }
                if !set.is_empty() {
                    sets.insert(set);
                }
            }
        }
    }
    Ok(sets.into_iter().collect())
}

fn flip(tile: &Tile, horizontal: bool, vertical: bool) -> Tile {
    std::array::from_fn(|i| {
        let (mut x, mut y) = (i % TILE, i / TILE);
        if horizontal {
            x = TILE - 1 - x;
        }
        if vertical {
            y = TILE - 1 - y;
        }
        tile[y * TILE + x]
    })
}

/// Palettes as lists, the tile data they give, and the maps.
type Sliced = (Vec<Vec<u16>>, Vec<Tile>, Vec<Map>);

/// Cuts the pictures into tiles drawn with `palettes`. The error is the picture that needed one
/// tile too many.
fn slice(pictures: &[Picture], palettes: Vec<BTreeSet<u16>>) -> Result<Sliced, &Picture> {
    let palettes: Vec<Vec<u16>> = palettes
        .into_iter()
        .map(|p| p.into_iter().collect())
        .collect();

    let mut tiles: Vec<Tile> = vec![[0; TILE * TILE]];
    // Every way a stored tile can be shown, and the entry bits that show it that way.
    let mut known: HashMap<Tile, u16> = HashMap::from([(tiles[0], 0)]);
    let mut maps = Vec::new();
    for picture in pictures {
        let screens = |pixels: usize| pixels.div_ceil(TILE * SCREEN).max(1);
        let width = screens(picture.width()) * SCREEN;
        let height = screens(picture.height()) * SCREEN;
        let mut entries = vec![0; width * height];
        for (i, entry) in entries.iter_mut().enumerate() {
            let (screen, inside) = (i / (SCREEN * SCREEN), i % (SCREEN * SCREEN));
            let column = (screen % (width / SCREEN)) * SCREEN + inside % SCREEN;
            let row = (screen / (width / SCREEN)) * SCREEN + inside / SCREEN;

            let colours = cut(picture, column, row);
            let set: BTreeSet<u16> = colours.iter().copied().flatten().collect();
            if set.is_empty() {
                continue;
            }
            let (select, palette) = (0u16..)
                .zip(&palettes)
                .find(|(_, p)| set.iter().all(|c| p.contains(c)))
                .expect("pack() placed every set");
            let tile: Tile = colours.map(|colour| {
                colour.map_or(0, |c| {
                    (1u8..)
                        .zip(palette)
                        .find(|(_, p)| **p == c)
                        .expect("the palette holds the set")
                        .0
                })
            });

            let shown = if let Some(shown) = known.get(&tile) {
                *shown
            } else {
                let number = u16::try_from(tiles.len()).unwrap_or(u16::MAX);
                if tiles.len() == MAX_TILES {
                    return Err(picture);
                }
                tiles.push(tile);
                for (h, v) in [(true, true), (false, true), (true, false), (false, false)] {
                    let bits = if h { FLIP_H } else { 0 } | if v { FLIP_V } else { 0 };
                    known.insert(flip(&tile, h, v), number | bits);
                }
                number
            };
            *entry = shown | (select << 10);
        }
        let stem = picture.path().file_stem().unwrap_or_default();
        maps.push(Map {
            name: stem.to_string_lossy().into_owned(),
            pixel_width: picture.width(),
            pixel_height: picture.height(),
            width,
            height,
            entries,
        });
    }
    Ok((palettes, tiles, maps))
}

/// Converts pictures that share tiles and palettes, giving one map for each.
pub fn convert(name: &str, pictures: &[Picture]) -> Result<ConvertedTileset, Error> {
    let sets = colour_sets(pictures)?;
    let over = |e| over_budget(name, pictures, &e);
    let palettes = pack(sets.clone()).map_err(over)?;
    // Which palettes a colour is in decides which tiles can share data. If too many are needed,
    // the tightly packed arrangement may still fit.
    let (palettes, tiles, maps) = slice(pictures, palettes)
        .or_else(|picture| {
            pack_tight(sets)
                .ok()
                .and_then(|tight| slice(pictures, tight).ok())
                .ok_or(picture)
        })
        .map_err(|picture| {
            Error::input(
                picture.path(),
                format!("its tileset needs more than {MAX_TILES} tiles"),
            )
        })?;

    Ok(ConvertedTileset {
        name: name.to_owned(),
        tiles: tiles
            .iter()
            .flat_map(|tile| tile.as_chunks::<4>().0)
            .map(|p| p.iter().fold(0, |word, v| (word << 4) | u16::from(*v)))
            .collect(),
        palettes: words(&palettes),
        maps,
    })
}
