//! Cutting sheets of frames into sprite tiles and palettes. Spec: SIRCADA chapter Sprites.

use std::fmt::Write;

use serde::Deserialize;

use crate::image::Picture;
use crate::palette::{pack, words, Unpacked, MAX_COLOURS, MAX_PALETTES};
use crate::Error;

/// A sprite table entry's tile number is 8 bits.
pub const MAX_SPRITE_TILES: usize = 256;

/// The sizes a sprite layer's tiles can be: the `S1S` to `S3S` bits of `TILESIZE`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(try_from = "usize")]
pub enum SpriteSize {
    Eight,
    Sixteen,
}

impl SpriteSize {
    /// The width and height of a sprite.
    #[must_use]
    pub fn pixels(self) -> usize {
        match self {
            Self::Eight => 8,
            Self::Sixteen => 16,
        }
    }

    /// Words of tile data for one tile number.
    #[must_use]
    pub fn words_per_tile(self) -> usize {
        self.pixels() * self.pixels() / 4
    }
}

impl TryFrom<usize> for SpriteSize {
    type Error = String;

    fn try_from(pixels: usize) -> Result<Self, String> {
        match pixels {
            8 => Ok(Self::Eight),
            16 => Ok(Self::Sixteen),
            _ => Err(format!("sprites are 8 or 16 pixels, not {pixels}")),
        }
    }
}

/// One picture of a sheet: an animation, or a set of poses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Strip {
    pub name: String,
    /// The tile number of the first frame. Frame `n` is `first_tile + n`.
    pub first_tile: usize,
    pub frames: usize,
    /// Blank cells dropped from the end of the picture.
    pub trimmed: usize,
    /// The sprite palette every frame uses, 0 to 7.
    pub palette: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpriteSheet {
    pub name: String,
    pub size: SpriteSize,
    /// Tile data: 16 words a tile of 8 by 8, 64 of 16 by 16 (four quadrants).
    pub tiles: Vec<u16>,
    /// 16 words a palette. Entry 0 of each is never shown and is 0.
    pub palettes: Vec<u16>,
    pub strips: Vec<Strip>,
}

impl SpriteSheet {
    #[must_use]
    pub fn tile_count(&self) -> usize {
        self.tiles.len() / self.size.words_per_tile()
    }
}

/// The (x, y) of each frame, left to right then top to bottom, without the blank ones at the end,
/// and how many of those there were.
fn frames(picture: &Picture, size: usize) -> Result<(Vec<(usize, usize)>, usize), Error> {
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
    let cells = frames.len();
    while frames.last().is_some_and(blank) {
        frames.pop();
    }
    if frames.is_empty() {
        return Err(Error::input(picture.path(), "there is nothing in it"));
    }
    let trimmed = cells - frames.len();
    Ok((frames, trimmed))
}

/// The four-pixel words of one frame, quadrant by quadrant.
fn frame_words(
    picture: &Picture,
    (left, top): (usize, usize),
    size: usize,
    palette: &[u16],
) -> Vec<u16> {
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

/// Says what each picture needs, as every one has to fit one palette whole.
fn over_budget(name: &str, pictures: &[Picture], why: &Unpacked) -> Error {
    let heading = match why {
        Unpacked::Impossible => "these pictures cannot share sprite palettes",
        Unpacked::GaveUp => "no sprite palettes were found for these pictures",
    };
    let mut message = format!("sprites {name:?}: {heading}\n\n");
    for picture in pictures {
        let _ = writeln!(
            message,
            "  {}  {} colours",
            picture.path().display(),
            picture.colours().len()
        );
    }
    let reason = match why {
        Unpacked::Impossible => "They cannot fit",
        Unpacked::GaveUp => "No way was found to fit them (there may still be one)",
    };
    let _ = write!(
        message,
        "\n{reason} into {MAX_PALETTES} palettes.\n\
         Each picture needs one palette of up to {MAX_COLOURS} colours. Share more colours between\n\
         pictures, or split a picture into smaller strips."
    );
    Error::Budget(message)
}

/// Converts the pictures of one sheet. Each picture gets one palette, so that every frame of an
/// animation is drawn with the same sprite palette number.
pub fn convert(name: &str, size: SpriteSize, pictures: &[Picture]) -> Result<SpriteSheet, Error> {
    if pictures.is_empty() {
        return Err(Error::Budget(format!("sprites {name:?} has no pictures")));
    }
    let mut sets = Vec::new();
    for picture in pictures {
        let set = picture.colours();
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
        let (frames, trimmed) = frames(picture, size.pixels())?;
        if next + frames.len() > MAX_SPRITE_TILES {
            return Err(Error::input(
                picture.path(),
                format!("sheet {name:?} needs more than {MAX_SPRITE_TILES} tiles"),
            ));
        }
        for &frame in &frames {
            tiles.extend(frame_words(
                picture,
                frame,
                size.pixels(),
                &palettes[palette],
            ));
        }
        let stem = picture.path().file_stem().unwrap_or_default();
        strips.push(Strip {
            name: stem.to_string_lossy().into_owned(),
            first_tile: next,
            frames: frames.len(),
            trimmed,
            palette,
        });
        next += frames.len();
    }

    Ok(SpriteSheet {
        name: name.to_owned(),
        size,
        tiles,
        palettes: words(&palettes),
        strips,
    })
}
