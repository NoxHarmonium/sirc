//! Cutting sheets of diamonds, and pictures of whole objects, into isometric tiles for Modes 2 and 3.
//! Spec: SIRCADA chapter Mode 2.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use device_sircada::iso::{pack_tile, texel_at, TILE_WORDS};

use crate::image::Picture;
use crate::palette::{colour_index, pack, select_palette, words, MAX_COLOURS};
use crate::tiles::over_budget;
use crate::Error;

/// The most tiles in a block, the empty one included. A tile number could count one more, but the
/// size of the tile data in words would then not fit in 16 bits.
pub const MAX_ISOMETRIC_TILES: usize = 1023;
/// The words of video memory, which tiles and maps share.
pub const VIDEO_MEMORY_WORDS: usize = 0x8000;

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

/// A picture of a whole object, of any shape.
#[derive(Debug, Clone)]
pub struct Object {
    pub picture: Picture,
    /// The pixel (x, y) of the picture where the top point of the object's base diamond is.
    pub base: (i32, i32),
}

/// One cell of an object's layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Piece {
    /// The cell, counted along the map from the one whose diamond has its top point at the base.
    pub du: i16,
    pub dv: i16,
    /// The tilemap entry: tile number and palette.
    pub entry: u16,
}

/// The tilemap entries that draw one object.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stamp {
    pub name: String,
    /// The cells with something in them, by `dv` and then `du`.
    pub pieces: Vec<Piece>,
    /// Tiles this object added to the block; the rest it shares.
    pub new_tiles: usize,
}

/// The sizes a map can be, in cells across and down.
pub const MAP_SIZES: [(i16, i16); 4] = [(32, 32), (64, 32), (32, 64), (64, 64)];

impl Stamp {
    /// Whether, on a map this size, two cells of the object wrap onto one and differ.
    #[must_use]
    pub fn overwrites_itself(&self, width: i16, height: i16) -> bool {
        let mut cells = HashMap::new();
        self.pieces.iter().any(|piece| {
            let cell = (piece.du.rem_euclid(width), piece.dv.rem_euclid(height));
            cells
                .insert(cell, piece.entry)
                .is_some_and(|other| other != piece.entry)
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConvertedDiamonds {
    pub name: String,
    /// Tile data in the staircase format, 64 words a tile. Tile 0 is empty.
    pub tiles: Vec<u16>,
    /// 16 words a palette. Entry 0 of each is never shown and is 0.
    pub palettes: Vec<u16>,
    pub strips: Vec<Diamonds>,
    pub stamps: Vec<Stamp>,
}

/// The colours of one cell, by texel: `[v][u]`.
type Texels = [[Option<u16>; 16]; 16];

/// Unwraps the diamond in the cell whose top left is (left, top). What is drawn around the diamond
/// is discarded, so a sheet can be a template with its gaps filled in.
fn cut(picture: &Picture, left: usize, top: usize) -> Texels {
    let mut texels = [[None; 16]; 16];
    for (y, row) in (0i32..).zip(0..CELL_HEIGHT) {
        for (x, column) in (0i32..).zip(0..CELL_WIDTH) {
            let (u, v) = texel_at(x - TOP_COLUMN, y);
            let texel = usize::try_from(v)
                .ok()
                .zip(usize::try_from(u).ok())
                .and_then(|(v, u)| texels.get_mut(v)?.get_mut(u));
            if let Some(texel) = texel {
                *texel = picture.pixel(left + column, top + row);
            }
        }
    }
    texels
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
            cells.push(cut(picture, left, top));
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

/// The cells an object covers, keyed by `(dv, du)`.
fn cells_of_object(object: &Object) -> Result<BTreeMap<(i16, i16), Texels>, Error> {
    let picture = &object.picture;
    let (left, top) = object.base;
    let (width, height) = (picture.width(), picture.height());
    let inside = |at: i32, size: usize| usize::try_from(at).is_ok_and(|at| at < size);
    if !(inside(left, width) && inside(top, height)) {
        return Err(Error::input(
            picture.path(),
            format!("base [{left}, {top}] is outside the {width} by {height} picture"),
        ));
    }
    let mut cells = BTreeMap::new();
    for (y, row) in (0i32..).zip(0..picture.height()) {
        for (x, column) in (0i32..).zip(0..picture.width()) {
            let Some(colour) = picture.pixel(column, row) else {
                continue;
            };
            // The base and the pixel are both inside the picture, so the offsets are small.
            let (u, v) = texel_at(x - left, y - top);
            let cell = |texel: i32| i16::try_from(texel >> 4).expect("a picture is 512 pixels");
            let offset = (cell(v), cell(u));
            let texels: &mut Texels = cells.entry(offset).or_insert([[None; 16]; 16]);
            let (u, v) = (u.rem_euclid(16), v.rem_euclid(16));
            texels[v.unsigned_abs() as usize][u.unsigned_abs() as usize] = Some(colour);
        }
    }
    if cells.is_empty() {
        return Err(Error::input(picture.path(), "there is nothing in it"));
    }
    Ok(cells)
}

fn colours(texels: &Texels) -> BTreeSet<u16> {
    texels.iter().flatten().copied().flatten().collect()
}

/// The colour sets to pack, and what each picture asked for if they do not fit.
#[derive(Default)]
struct Demand<'a> {
    sets: Vec<BTreeSet<u16>>,
    counts: Vec<(&'a Picture, usize)>,
}

impl<'a> Demand<'a> {
    fn add<'t>(
        &mut self,
        picture: &'a Picture,
        cells: impl IntoIterator<Item = (String, &'t Texels)>,
    ) -> Result<(), Error> {
        let mut all = BTreeSet::<u16>::new();
        for (which, cell) in cells {
            let set = colours(cell);
            if set.len() > MAX_COLOURS {
                return Err(Error::input(
                    picture.path(),
                    format!(
                        "{which} has {} colours, and a tile can have {MAX_COLOURS}",
                        set.len()
                    ),
                ));
            }
            all.extend(&set);
            if !set.is_empty() {
                self.sets.push(set);
            }
        }
        self.counts.push((picture, all.len()));
        Ok(())
    }
}

type PackedTile = [u16; TILE_WORDS as usize];

/// A tile in the staircase format, and the palette its entry selects.
fn encode(cell: &Texels, palettes: &[Vec<u16>]) -> (PackedTile, u16) {
    let (select, palette) = select_palette(palettes, &colours(cell));
    let values = cell.map(|row| row.map(|colour| colour_index(palette, colour)));
    (pack_tile(&values), select << 10)
}

fn name_of(picture: &Picture) -> String {
    let stem = picture.path().file_stem().unwrap_or_default();
    stem.to_string_lossy().into_owned()
}

fn full(name: &str, picture: &Picture) -> Error {
    Error::input(
        picture.path(),
        format!("{name:?} needs more than {MAX_ISOMETRIC_TILES} tiles, the empty one included"),
    )
}

/// What goes into one block of tile data.
#[derive(Debug, Clone, Copy)]
pub struct Block<'a> {
    pub name: &'a str,
    pub pictures: &'a [Picture],
    pub objects: &'a [Object],
}

/// The cells of a block's pictures, waiting for palettes.
struct Cut<'a> {
    sheets: Vec<(&'a Picture, Vec<Texels>, usize)>,
    layouts: Vec<Layout<'a>>,
}

type Layout<'a> = (&'a Picture, BTreeMap<(i16, i16), Texels>);

/// Cuts a block into cells, adding the colours they need to `demand`.
fn cut_block<'a>(block: &Block<'a>, demand: &mut Demand<'a>) -> Result<Cut<'a>, Error> {
    let mut sheets = Vec::new();
    let mut count = 1;
    for picture in block.pictures {
        let (cells, trimmed) = cells(picture)?;
        let named = cells.iter().enumerate();
        demand.add(picture, named.map(|(n, c)| (format!("diamond {n}"), c)))?;
        count += cells.len();
        if count > MAX_ISOMETRIC_TILES {
            return Err(full(block.name, picture));
        }
        sheets.push((picture, cells, trimmed));
    }
    let mut layouts = Vec::new();
    for object in block.objects {
        let cells = cells_of_object(object)?;
        let named = cells
            .iter()
            .map(|((dv, du), c)| (format!("the cell at du {du}, dv {dv}"), c));
        demand.add(&object.picture, named)?;
        layouts.push((&object.picture, cells));
    }
    Ok(Cut { sheets, layouts })
}

/// Converts sheets of diamonds and pictures of objects into one block of tile data.
///
/// Identical diamonds are not merged, so a program can work out tile numbers. An object's tiles
/// are shared with any that are already the same.
pub fn convert(
    name: &str,
    pictures: &[Picture],
    objects: &[Object],
) -> Result<ConvertedDiamonds, Error> {
    let block = Block {
        name,
        pictures,
        objects,
    };
    let mut converted = convert_sharing(name, &[block])?;
    Ok(converted.remove(0))
}

/// As [`convert`] for several blocks at once, which all get the same palettes, so that tiles of
/// any of them can be shown by one layer. `palette` names the palettes in messages.
pub fn convert_sharing(palette: &str, blocks: &[Block]) -> Result<Vec<ConvertedDiamonds>, Error> {
    let mut demand = Demand::default();
    let cuts = blocks
        .iter()
        .map(|block| cut_block(block, &mut demand))
        .collect::<Result<Vec<_>, _>>()?;
    let palettes =
        pack(demand.sets).map_err(|e| over_budget(palette, demand.counts.iter().copied(), &e))?;
    let palettes: Vec<Vec<u16>> = palettes
        .into_iter()
        .map(|p| p.into_iter().collect())
        .collect();
    blocks
        .iter()
        .zip(cuts)
        .map(|(block, cut)| encode_block(block.name, cut, &palettes))
        .collect()
}

/// Packs a block's cells into tiles and numbers them.
fn encode_block(name: &str, cut: Cut, palettes: &[Vec<u16>]) -> Result<ConvertedDiamonds, Error> {
    let Cut { sheets, layouts } = cut;
    let mut tiles = vec![0; usize::from(TILE_WORDS)];
    let mut known: HashMap<PackedTile, u16> = HashMap::from([([0; TILE_WORDS as usize], 0)]);
    let mut next = 1u16;
    let mut strips = Vec::new();
    for (picture, cells, trimmed) in sheets {
        let first_tile = usize::from(next);
        let mut entries = Vec::new();
        for cell in &cells {
            let (words, select) = encode(cell, palettes);
            tiles.extend_from_slice(&words);
            known.entry(words).or_insert(next);
            entries.push(next | select);
            next += 1;
        }
        strips.push(Diamonds {
            name: name_of(picture),
            first_tile,
            entries,
            trimmed,
        });
    }
    let mut stamps = Vec::new();
    for (picture, cells) in layouts {
        let before = next;
        let mut pieces = Vec::new();
        for ((dv, du), cell) in cells {
            let (words, select) = encode(&cell, palettes);
            let number = if let Some(number) = known.get(&words) {
                *number
            } else {
                if usize::from(next) == MAX_ISOMETRIC_TILES {
                    return Err(full(name, picture));
                }
                tiles.extend_from_slice(&words);
                known.insert(words, next);
                next += 1;
                next - 1
            };
            pieces.push(Piece {
                du,
                dv,
                entry: number | select,
            });
        }
        stamps.push(Stamp {
            name: name_of(picture),
            pieces,
            new_tiles: usize::from(next - before),
        });
    }

    Ok(ConvertedDiamonds {
        name: name.to_owned(),
        tiles,
        palettes: words(palettes),
        strips,
        stamps,
    })
}
