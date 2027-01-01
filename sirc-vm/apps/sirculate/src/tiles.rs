//! Cutting pictures into 8 by 8 tiles, palettes and tilemaps.

use std::collections::{BTreeSet, HashMap};

use crate::image::Picture;
use crate::Error;

const TILE: usize = 8;
const SCREEN: usize = 32;
/// A map is at most two screens each way (the `TILESIZE` register).
const MAX_ENTRIES: usize = 2 * SCREEN;
/// A tile number is 10 bits.
const MAX_TILES: usize = 1024;
/// A tilemap entry selects one of 8 palettes.
const MAX_PALETTES: usize = 8;
/// Pixel value 0 is transparent, so a palette of 16 holds 15 colours.
const MAX_COLOURS: usize = 15;

const FLIP_H: u16 = 1 << 14;
const FLIP_V: u16 = 1 << 15;

/// Pixel values 0 to 15, row by row.
type Tile = [u8; TILE * TILE];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Map {
    pub name: String,
    /// Size in entries: 32 or 64 each way.
    pub width: usize,
    pub height: usize,
    /// In video memory order: whole screens of 32 by 32, left to right then top to bottom.
    pub entries: Vec<u16>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Converted {
    /// Tile data, 16 words a tile, leftmost pixel in the top nibble. Tile 0 is empty.
    pub tiles: Vec<u16>,
    /// 16 words a palette. Entry 0 of each is never shown and is 0.
    pub palettes: Vec<u16>,
    pub maps: Vec<Map>,
}

/// The colours of the tile at (column, row) of a picture. Outside the picture is transparent.
fn cut(picture: &Picture, column: usize, row: usize) -> [Option<u16>; TILE * TILE] {
    std::array::from_fn(|i| {
        let (x, y) = (column * TILE + i % TILE, row * TILE + i / TILE);
        (x < picture.width && y < picture.height)
            .then(|| picture.pixels[y * picture.width + x])
            .flatten()
    })
}

/// Groups the colour sets of all tiles into as few palettes as a greedy fit finds, biggest first,
/// each set going where it adds the fewest colours.
fn pack(mut sets: Vec<BTreeSet<u16>>) -> Vec<BTreeSet<u16>> {
    sets.sort_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
    let mut palettes: Vec<BTreeSet<u16>> = Vec::new();
    for set in sets {
        let best = palettes
            .iter_mut()
            .filter(|p| p.union(&set).count() <= MAX_COLOURS)
            .min_by_key(|p| set.difference(p).count());
        match best {
            Some(palette) => palette.extend(set),
            None => palettes.push(set),
        }
    }
    palettes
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

/// Converts pictures that share tiles and palettes, giving one map for each.
pub fn convert(pictures: &[Picture]) -> Result<Converted, Error> {
    let mut sets = BTreeSet::new();
    for picture in pictures {
        let (columns, rows) = (picture.width.div_ceil(TILE), picture.height.div_ceil(TILE));
        if columns > MAX_ENTRIES || rows > MAX_ENTRIES {
            return Err(Error::input(&picture.path, "bigger than 512 by 512"));
        }
        for row in 0..rows {
            for column in 0..columns {
                let set: BTreeSet<u16> = cut(picture, column, row).into_iter().flatten().collect();
                if set.len() > MAX_COLOURS {
                    return Err(Error::input(
                        &picture.path,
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

    let palettes = pack(sets.into_iter().collect());
    if palettes.len() > MAX_PALETTES {
        let path = &pictures[0].path;
        return Err(Error::input(
            path,
            format!(
                "its tileset needs {} palettes of {MAX_COLOURS} colours, and there are {MAX_PALETTES}",
                palettes.len()
            ),
        ));
    }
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
        let width = screens(picture.width) * SCREEN;
        let height = screens(picture.height) * SCREEN;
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
                    return Err(Error::input(
                        &picture.path,
                        format!("its tileset needs more than {MAX_TILES} tiles"),
                    ));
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
        let name = picture.path.file_stem().unwrap_or_default();
        maps.push(Map {
            name: name.to_string_lossy().into_owned(),
            width,
            height,
            entries,
        });
    }

    Ok(Converted {
        tiles: tiles
            .iter()
            .flat_map(|tile| tile.as_chunks::<4>().0)
            .map(|p| p.iter().fold(0, |word, v| (word << 4) | u16::from(*v)))
            .collect(),
        palettes: palettes
            .iter()
            .flat_map(|p| {
                let mut words = [0; MAX_COLOURS + 1];
                words[1..=p.len()].copy_from_slice(p);
                words
            })
            .collect(),
        maps,
    })
}
