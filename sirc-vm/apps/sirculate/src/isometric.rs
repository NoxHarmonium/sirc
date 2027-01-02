//! Cutting sheets of diamonds into isometric tiles for Modes 2 and 3.
//! Spec: SIRCADA chapter Mode 2.

use std::collections::BTreeSet;

use device_sircada::iso::{pack_tile, texel_at, TILE_WORDS};

use crate::image::Picture;
use crate::palette::{pack, words, MAX_COLOURS};
use crate::tiles::{over_budget, MAX_TILES};
use crate::Error;

/// The size of one cell of a sheet.
pub const CELL_WIDTH: usize = 32;
pub const CELL_HEIGHT: usize = 16;
/// The column of a cell that holds the top pixel of its diamond.
pub const TOP_COLUMN: i32 = 15;

/// One picture of a sheet: a set of diamonds, numbered in reading order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diamonds {
    pub name: String,
    /// The tile number of the first diamond. Diamond `n` is `first_tile + n`.
    pub first_tile: usize,
    /// The tilemap entry of each diamond: tile number and palette.
    pub entries: Vec<u16>,
    /// Blank cells dropped from the end of the picture.
    pub trimmed: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConvertedDiamonds {
    pub name: String,
    /// Tile data in the staircase format, 64 words a tile. Tile 0 is empty.
    pub tiles: Vec<u16>,
    /// 16 words a palette. Entry 0 of each is never shown and is 0.
    pub palettes: Vec<u16>,
    pub strips: Vec<Diamonds>,
}

/// The colours of one cell, by texel: `[v][u]`.
type Texels = [[Option<u16>; 16]; 16];

/// Unwraps the diamond in the cell whose top left is (left, top).
fn cut(picture: &Picture, left: usize, top: usize) -> Result<Texels, Error> {
    let mut texels = [[None; 16]; 16];
    for (y, row) in (0i32..).zip(0..CELL_HEIGHT) {
        for (x, column) in (0i32..).zip(0..CELL_WIDTH) {
            let Some(colour) = picture.pixel(left + column, top + row) else {
                continue;
            };
            let (u, v) = texel_at(x - TOP_COLUMN, y);
            let texel = usize::try_from(v)
                .ok()
                .zip(usize::try_from(u).ok())
                .and_then(|(v, u)| texels.get_mut(v)?.get_mut(u));
            let Some(texel) = texel else {
                return Err(Error::input(
                    picture.path(),
                    format!(
                        "pixel ({}, {}) is outside the diamond of its cell, and would be lost",
                        left + column,
                        top + row
                    ),
                ));
            };
            *texel = Some(colour);
        }
    }
    Ok(texels)
}

/// The cells of a picture, left to right then top to bottom, without the blank ones at the end,
/// and how many of those there were.
fn cells(picture: &Picture) -> Result<(Vec<Texels>, usize), Error> {
    let (width, height) = (picture.width(), picture.height());
    if width % CELL_WIDTH != 0 || height % CELL_HEIGHT != 0 {
        return Err(Error::input(
            picture.path(),
            format!("{width} by {height} does not divide into {CELL_WIDTH} by {CELL_HEIGHT} cells"),
        ));
    }
    let mut cells = Vec::new();
    for top in (0..height).step_by(CELL_HEIGHT) {
        for left in (0..width).step_by(CELL_WIDTH) {
            cells.push(cut(picture, left, top)?);
        }
    }
    let total = cells.len();
    while cells
        .last()
        .is_some_and(|c| c.iter().flatten().all(Option::is_none))
    {
        cells.pop();
    }
    if cells.is_empty() {
        return Err(Error::input(picture.path(), "there is nothing in it"));
    }
    let trimmed = total - cells.len();
    Ok((cells, trimmed))
}

fn colours(texels: &Texels) -> BTreeSet<u16> {
    texels.iter().flatten().copied().flatten().collect()
}

/// Converts sheets of diamonds that share one block of tile data. Identical diamonds are not
/// merged, so a program can work out tile numbers.
pub fn convert(name: &str, pictures: &[Picture]) -> Result<ConvertedDiamonds, Error> {
    let mut sheets = Vec::new();
    let mut sets = Vec::new();
    let mut count = 1;
    for picture in pictures {
        let (cells, trimmed) = cells(picture)?;
        for (n, cell) in cells.iter().enumerate() {
            let set = colours(cell);
            if set.len() > MAX_COLOURS {
                return Err(Error::input(
                    picture.path(),
                    format!(
                        "diamond {n} has {} colours, and a tile can have {MAX_COLOURS}",
                        set.len()
                    ),
                ));
            }
            if !set.is_empty() {
                sets.push(set);
            }
        }
        count += cells.len();
        if count > MAX_TILES {
            return Err(Error::input(
                picture.path(),
                format!("{name:?} needs more than {MAX_TILES} tiles"),
            ));
        }
        sheets.push((picture, cells, trimmed));
    }
    let palettes = pack(sets).map_err(|e| over_budget(name, pictures, &e))?;
    let palettes: Vec<Vec<u16>> = palettes
        .into_iter()
        .map(|p| p.into_iter().collect())
        .collect();

    let mut tiles = vec![0; usize::from(TILE_WORDS)];
    let mut strips = Vec::new();
    let mut next = 1;
    for (picture, cells, trimmed) in sheets {
        let mut entries = Vec::new();
        for (number, cell) in (next..).zip(&cells) {
            let set = colours(cell);
            let (select, palette) = (0u16..)
                .zip(&palettes)
                .find(|(_, p)| set.iter().all(|c| p.contains(c)))
                .map_or((0, [].as_slice()), |(i, p)| (i, p.as_slice()));
            let values = cell.map(|row| {
                row.map(|colour| {
                    colour.map_or(0, |c| {
                        (1u8..)
                            .zip(palette)
                            .find(|(_, p)| **p == c)
                            .expect("the palette holds the set")
                            .0
                    })
                })
            });
            tiles.extend(pack_tile(&values));
            entries.push(u16::try_from(number).expect("at most MAX_TILES") | (select << 10));
        }
        let stem = picture.path().file_stem().unwrap_or_default();
        strips.push(Diamonds {
            name: stem.to_string_lossy().into_owned(),
            first_tile: next,
            entries,
            trimmed,
        });
        next += cells.len();
    }

    Ok(ConvertedDiamonds {
        name: name.to_owned(),
        tiles,
        palettes: words(&palettes),
        strips,
    })
}
