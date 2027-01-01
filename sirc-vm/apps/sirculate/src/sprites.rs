//! Cutting sheets of frames into sprite tiles and palettes. Spec: SIRCADA chapter Sprites.

use std::collections::BTreeSet;

use crate::image::Picture;
use crate::palette::{pack, MAX_COLOURS};
use crate::tiles::over_budget;
use crate::Error;

/// A sprite table entry's tile number is 8 bits.
pub const MAX_SPRITE_TILES: usize = 256;

/// One picture of a sheet: an animation, or a set of poses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Strip {
    pub name: String,
    /// The tile number of the first frame. Frame `n` is `first_tile + n`.
    pub first_tile: usize,
    pub frames: usize,
    /// The sprite palette every frame uses, 0 to 7.
    pub palette: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpriteSheet {
    pub name: String,
    /// The width and height of a sprite: 8 or 16.
    pub size: usize,
    /// Tile data: 16 words a tile of 8 by 8, 64 of 16 by 16 (four quadrants).
    pub tiles: Vec<u16>,
    /// 16 words a palette. Entry 0 of each is never shown and is 0.
    pub palettes: Vec<u16>,
    pub strips: Vec<Strip>,
}

impl SpriteSheet {
    #[must_use]
    pub fn tile_count(&self) -> usize {
        self.tiles.len() / (self.size * self.size / 4)
    }
}

/// The (x, y) of each frame, left to right then top to bottom, without the blank ones at the end.
fn frames(picture: &Picture, size: usize) -> Result<Vec<(usize, usize)>, Error> {
    let (width, height) = (picture.width(), picture.height());
    if width % size != 0 || height % size != 0 {
        return Err(Error::input(
            picture.path(),
            format!("{width} by {height} does not divide into {size} by {size} frames"),
        ));
    }
    let mut frames: Vec<_> = (0..height / size)
        .flat_map(|row| (0..width / size).map(move |column| (column * size, row * size)))
        .collect();
    let blank = |&(left, top): &(usize, usize)| {
        (0..size * size).all(|i| picture.pixel(left + i % size, top + i / size).is_none())
    };
    while frames.last().is_some_and(blank) {
        frames.pop();
    }
    if frames.is_empty() {
        return Err(Error::input(picture.path(), "there is nothing in it"));
    }
    Ok(frames)
}

/// The four-pixel words of one frame, quadrant by quadrant.
fn words(picture: &Picture, (left, top): (usize, usize), size: usize, palette: &[u16]) -> Vec<u16> {
    let value = |x, y| {
        picture.pixel(x, y).map_or(0, |c| {
            (1u16..)
                .zip(palette)
                .find(|(_, p)| **p == c)
                .expect("the palette holds the picture's colours")
                .0
        })
    };
    let quadrants = size / 8;
    let mut out = Vec::with_capacity(size * size / 4);
    for quadrant in 0..quadrants * quadrants {
        let (qx, qy) = (
            left + quadrant % quadrants * 8,
            top + quadrant / quadrants * 8,
        );
        for y in qy..qy + 8 {
            for x in [qx, qx + 4] {
                out.push((0..4).fold(0, |word, i| (word << 4) | value(x + i, y)));
            }
        }
    }
    out
}

/// Converts the pictures of one sheet. `size` is 8 or 16. Each picture gets one palette, so that
/// every frame of an animation is drawn with the same sprite palette number.
pub fn convert(name: &str, size: usize, pictures: &[Picture]) -> Result<SpriteSheet, Error> {
    assert!(size == 8 || size == 16, "sprites are 8 or 16 pixels");
    let mut sets = Vec::new();
    for picture in pictures {
        let set: BTreeSet<u16> = (0..picture.height())
            .flat_map(|y| (0..picture.width()).filter_map(move |x| picture.pixel(x, y)))
            .collect();
        if set.len() > MAX_COLOURS {
            return Err(Error::input(
                picture.path(),
                format!(
                    "it has {} colours, and a sprite picture can have {MAX_COLOURS}",
                    set.len()
                ),
            ));
        }
        sets.push(set);
    }
    let palettes = pack(sets.clone()).map_err(|e| over_budget(name, pictures, &e))?;
    let palettes: Vec<Vec<u16>> = palettes
        .into_iter()
        .map(|p| p.into_iter().collect())
        .collect();

    let mut tiles = Vec::new();
    let mut strips = Vec::new();
    let mut next = 0;
    for (picture, set) in pictures.iter().zip(&sets) {
        let palette = palettes
            .iter()
            .position(|p| set.iter().all(|c| p.contains(c)))
            .expect("pack() placed every set");
        let frames = frames(picture, size)?;
        if next + frames.len() > MAX_SPRITE_TILES {
            return Err(Error::input(
                picture.path(),
                format!("sheet {name:?} needs more than {MAX_SPRITE_TILES} tiles"),
            ));
        }
        for &frame in &frames {
            tiles.extend(words(picture, frame, size, &palettes[palette]));
        }
        let stem = picture.path().file_stem().unwrap_or_default();
        strips.push(Strip {
            name: stem.to_string_lossy().into_owned(),
            first_tile: next,
            frames: frames.len(),
            palette,
        });
        next += frames.len();
    }

    Ok(SpriteSheet {
        name: name.to_owned(),
        size,
        tiles,
        palettes: palettes
            .iter()
            .flat_map(|p| {
                let mut words = [0; MAX_COLOURS + 1];
                words[1..=p.len()].copy_from_slice(p);
                words
            })
            .collect(),
        strips,
    })
}
