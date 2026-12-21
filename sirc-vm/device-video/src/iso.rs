//! Mode 2 geometry: which texel of which tile a plane pixel shows, and where its four bits are in a
//! tile (SIRCADA manual, Mode 2: Geometry, Tilemap, Scrolling and Wrapping, The Staircase Tile Format).
//!
//! These are plain integer functions of the registers and of video memory, with no reference to the
//! clock, so the renderer's fetches and the tests use the same rules. The addresses of tilemap
//! entries are those of an orthogonal map of 16 by 16 tiles ([`crate::fetch`]), so a map of 32 or
//! 64 cells across and down is laid out as it is in Mode 3.
//!
//! Plane pixel `(x, y)` is the screen pixel plus the scroll. It shows the map texel
//!
//! ```text
//! u = y + floor(x / 2)
//! v = y - floor((x + 1) / 2)
//! ```
//!
//! so `u - v = x`, and four pixels from a multiple of four are a staircase of four texels.

// The coordinates are small and the masks keep every cast in range, so the casts are exact
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_possible_wrap
)]

use crate::fetch::{tilemap_entry_address, Geometry};

/// Texels along one side of a tile. Mode 2 has no other tile size.
pub const TILE_TEXELS: i32 = 16;
/// Words in one tile of 4-bit texels: 16 by 16 texels, four to a word.
pub const TILE_WORDS: u16 = 64;

/// The shape of a Mode 2 map: 16 by 16 texel tiles, 32 or 64 cells across and down.
#[must_use]
pub const fn map_geometry(double_width: bool, double_height: bool) -> Geometry {
    Geometry::new(true, double_width, double_height)
}

/// A cell of the tilemap, with its coordinates already wrapped to the map.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Cell {
    pub u: u32,
    pub v: u32,
}

/// The map texel shown at plane pixel `(x, y)`. The coordinates can be negative: the plane repeats.
#[must_use]
pub const fn texel_at(x: i32, y: i32) -> (i32, i32) {
    (y + (x >> 1), y - ((x + 1) >> 1))
}

/// The cell holding map texel `(u, v)`. A map `W` cells across wraps `u` at `16 W`, and one `H` cells
/// high wraps `v` at `16 H`.
#[must_use]
pub fn cell_of(geometry: Geometry, u: i32, v: i32) -> Cell {
    // Columns and rows are 32 or 64, so they fit in an i32
    Cell {
        u: (u >> 4).rem_euclid(geometry.columns as i32) as u32,
        v: (v >> 4).rem_euclid(geometry.rows as i32) as u32,
    }
}

/// The address of the tilemap entry of `cell`.
#[must_use]
pub fn entry_address(base: u16, geometry: Geometry, cell: Cell) -> u16 {
    tilemap_entry_address(base, geometry, cell.u * 16, cell.v * 16)
}

/// The address of the first word of the tile with number `tile`.
#[must_use]
pub const fn tile_address(tile_base: u16, tile: u16) -> u16 {
    tile_base.wrapping_add(tile.wrapping_mul(TILE_WORDS))
}

/// The word of a tile (0 to 63) and the nibble in it (0 to 3, 0 being bits 15 to 12) that hold texel
/// `(tile_u, tile_v)` of the tile, both 0 to 15.
///
/// The texel is in a staircase of four. It is texel `i = (u - v) mod 4` of the staircase that starts at
/// `(a, b)`, and the tile is taken to wrap around, so the staircase that leaves one edge continues at
/// the other.
#[must_use]
pub fn locate(tile_u: i32, tile_v: i32) -> (u16, u8) {
    let i = (tile_u - tile_v) & 3;
    let a = tile_u - (i >> 1);
    let b = tile_v + [0, 1, 1, 2][i as usize];
    let word = 16 * (((a - b) & 15) >> 2) + (a & 15);
    (word as u16, i as u8)
}

/// Pack a tile, `art[v][u]` with values 0 to 15, into the 64 words of the staircase format.
#[must_use]
pub fn pack_tile(art: &[[u8; 16]; 16]) -> [u16; TILE_WORDS as usize] {
    let mut words = [0; TILE_WORDS as usize];
    for (v, row) in art.iter().enumerate() {
        for (u, value) in row.iter().enumerate() {
            let (word, nibble) = locate(u as i32, v as i32);
            words[usize::from(word)] |= u16::from(value & 0xF) << (12 - 4 * u32::from(nibble));
        }
    }
    words
}

/// What a group of four pixels needs from video memory.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Group {
    /// The cell of the first pixel, then the other cell if some pixel is in a different one. A group
    /// never touches more than two cells.
    pub cells: [Cell; 2],
    /// How many of `cells` are used: 1 or 2.
    pub cell_count: u8,
    /// For each pixel, the index in `cells` of the cell it is in.
    pub pixel_cell: [u8; 4],
    /// The word of the tile, the same in both cells, that holds the staircase.
    pub word: u16,
}

/// The cells that the `N` pixels starting at plane column `x0` of plane line `y` fall in: the cells, how
/// many there are, and for each pixel the index of its cell.
fn cells_of_run<const N: usize>(geometry: Geometry, x0: i32, y: i32) -> ([Cell; 2], u8, [u8; N]) {
    let mut cells = [Cell::default(); 2];
    let mut count = 0_u8;
    let mut pixel_cell = [0; N];
    for (k, slot) in (0..).zip(pixel_cell.iter_mut()) {
        let (u, v) = texel_at(x0 + k, y);
        let cell = cell_of(geometry, u, v);
        let used = usize::from(count);
        let index = cells[..used]
            .iter()
            .position(|c| *c == cell)
            .unwrap_or_else(|| {
                assert!(used < 2, "a group touched three cells");
                cells[used] = cell;
                count += 1;
                used
            });
        *slot = index as u8;
    }
    (cells, count, pixel_cell)
}

/// The group of four pixels that starts at plane column `x0` of plane line `y`. `x0` is a multiple of
/// four: groups are aligned to the plane, not to the screen.
///
/// # Panics
///
/// Panics if `x0` is not a multiple of four.
#[must_use]
pub fn group_at(geometry: Geometry, x0: i32, y: i32) -> Group {
    assert_eq!(x0 & 3, 0, "groups start on a multiple of four plane pixels");
    let (cells, cell_count, pixel_cell) = cells_of_run::<4>(geometry, x0, y);
    let (u0, _) = texel_at(x0, y);
    Group {
        cells,
        cell_count,
        pixel_cell,
        word: (16 * ((x0 >> 2) & 3) + (u0 & 15)) as u16,
    }
}

/// Words in one tile of 2-bit texels: 16 by 16 texels, eight to a word.
pub const TILE_WORDS_2BIT: u16 = 32;

/// What a group of eight pixels of 2-bit tiles needs from video memory (Two-Bit Tiles).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Group8 {
    /// As [`Group::cells`]: a group of eight never touches more than two cells.
    pub cells: [Cell; 2],
    pub cell_count: u8,
    pub pixel_cell: [u8; 8],
    /// The word of the tile, 0 to 31, the same in both cells.
    pub word: u16,
}

/// The group of eight pixels that starts at plane column `x0` of plane line `y`, a multiple of eight.
///
/// # Panics
///
/// Panics if `x0` is not a multiple of eight.
#[must_use]
pub fn group8_at(geometry: Geometry, x0: i32, y: i32) -> Group8 {
    assert_eq!(
        x0 & 7,
        0,
        "2-bit groups start on a multiple of eight plane pixels"
    );
    let (cells, cell_count, pixel_cell) = cells_of_run::<8>(geometry, x0, y);
    let (u0, _) = texel_at(x0, y);
    Group8 {
        cells,
        cell_count,
        pixel_cell,
        word: (16 * ((x0 >> 3) & 1) + (u0 & 15)) as u16,
    }
}

/// The word of a 2-bit tile (0 to 31) and the pixel in it that hold texel `(tile_u, tile_v)`.
///
/// The pixel is 0 to 7, 0 being bits 15 and 14. Its plane column is `tile_u - tile_v` modulo 16, which
/// gives the half of the tile's staircases it is in and its place in the group; the group's anchor is
/// the texel its first pixel shows, as for 4-bit tiles.
#[must_use]
pub fn locate_2bit(tile_u: i32, tile_v: i32) -> (u16, u8) {
    let column = (tile_u - tile_v) & 15;
    let k = column & 7;
    let anchor = tile_u - (k >> 1);
    ((16 * (column >> 3) + (anchor & 15)) as u16, k as u8)
}

/// The address of the first word of the 2-bit tile with number `tile`.
#[must_use]
pub const fn tile_address_2bit(tile_base: u16, tile: u16) -> u16 {
    tile_base.wrapping_add(tile.wrapping_mul(TILE_WORDS_2BIT))
}

/// Pack a tile, `art[v][u]` with values 0 to 3, into the 32 words of the 2-bit staircase format.
#[must_use]
pub fn pack_tile_2bit(art: &[[u8; 16]; 16]) -> [u16; TILE_WORDS_2BIT as usize] {
    let mut words = [0; TILE_WORDS_2BIT as usize];
    for (v, row) in art.iter().enumerate() {
        for (u, value) in row.iter().enumerate() {
            let (word, pixel) = locate_2bit(u as i32, v as i32);
            words[usize::from(word)] |= u16::from(value & 3) << (14 - 2 * u32::from(pixel));
        }
    }
    words
}

/// The 4-bit value at plane pixel `(x, y)` and the tilemap entry it came from.
///
/// It is read one pixel at a time from video memory with `read`. This is the definition that a
/// pipelined fetch of groups has to agree with.
#[must_use]
pub fn sample(
    read: &dyn Fn(u16) -> u16,
    geometry: Geometry,
    tilemap_base: u16,
    tile_base: u16,
    x: i32,
    y: i32,
) -> (u8, u16) {
    let (u, v) = texel_at(x, y);
    let entry = read(entry_address(
        tilemap_base,
        geometry,
        cell_of(geometry, u, v),
    ));
    let (word, nibble) = locate(u & 15, v & 15);
    // The tile number is the low 10 bits of the entry
    let data = read(tile_address(tile_base, entry & 0x03FF).wrapping_add(word));
    (((data >> (12 - 4 * u32::from(nibble))) & 0xF) as u8, entry)
}

/// Cutting a picture into assets, which the tests use to put a known picture in video memory. The tool
/// that prepares tiles for a program is sirc-tiledit; this is the manual's algorithm (Authoring Tiles).
#[cfg(test)]
pub(crate) mod slicer {
    use super::*;
    use std::collections::HashMap;

    /// A tilemap and tiles cut from a picture, ready to copy into video memory.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct SlicedLayer {
        /// The entries in the order of the map's memory layout, tile number only. Tile 0 is empty.
        pub tilemap: Vec<u16>,
        /// The tiles in staircase format, 64 words each or 32 for 2-bit tiles. `tiles[0]` is the empty tile.
        pub tiles: Vec<Vec<u16>>,
    }

    /// Why a picture cannot be sliced into assets that show it again.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum SliceError {
        /// Two pixels of the picture, a plane apart, are the same texel but have different values. The
        /// map wraps, so the picture is too big for it.
        Conflict {
            first: (i32, i32),
            second: (i32, i32),
        },
        /// The picture needs more than 1024 different tiles, which the 10-bit tile number cannot count.
        TooManyTiles,
        /// The tilemap and the tiles together are more words than video memory has.
        TooBigForVideoMemory { words: usize },
    }

    /// Words of video memory, 0x8000 to 0xFFFF.
    pub const VIDEO_MEMORY_WORDS: usize = 0x8000;

    /// Slice a picture drawn in screen space into a tilemap and tiles (Authoring Tiles).
    ///
    /// `art(x, y)` is the pixel at screen position `(x, y)`, 0 to 15, and the layer is going to be scrolled
    /// to `scroll`. Texels that no pixel reaches are 0. Identical tiles share a number.
    ///
    /// # Errors
    ///
    /// Returns an error if the picture would not be shown again as it is drawn: when two of its pixels
    /// are the same texel with different values, when it needs more than 1024 tiles, or when the tilemap
    /// and the tiles do not fit in video memory together.
    pub fn slice_layer(
        geometry: Geometry,
        width: i32,
        height: i32,
        scroll: (i32, i32),
        art: &dyn Fn(i32, i32) -> u8,
    ) -> Result<SlicedLayer, SliceError> {
        slice_layer_with(geometry, false, width, height, scroll, art)
    }

    /// As [`slice_layer`], for 2-bit tiles (values 0 to 3) if `two_bit` is set.
    ///
    /// # Errors
    ///
    /// As [`slice_layer`].
    pub fn slice_layer_with(
        geometry: Geometry,
        two_bit: bool,
        width: i32,
        height: i32,
        scroll: (i32, i32),
        art: &dyn Fn(i32, i32) -> u8,
    ) -> Result<SlicedLayer, SliceError> {
        type Texture = [[Option<(u8, (i32, i32))>; 16]; 16];
        let mask = if two_bit { 3 } else { 0xF };
        let mut textures: HashMap<Cell, Texture> = HashMap::new();
        for y in 0..height {
            for x in 0..width {
                let (u, v) = texel_at(x + scroll.0, y + scroll.1);
                let value = art(x, y) & mask;
                let texel = &mut textures.entry(cell_of(geometry, u, v)).or_default()
                    [(v & 15) as usize][(u & 15) as usize];
                match *texel {
                    Some((other, first)) if other != value => {
                        return Err(SliceError::Conflict {
                            first,
                            second: (x, y),
                        });
                    }
                    _ => *texel = Some((value, (x, y))),
                }
            }
        }
        let tile_words = usize::from(if two_bit { TILE_WORDS_2BIT } else { TILE_WORDS });
        let mut tiles = vec![vec![0; tile_words]];
        let mut numbers = HashMap::from([(tiles[0].clone(), 0_u16)]);
        let mut tilemap = vec![0; (geometry.columns * geometry.rows) as usize];
        for v in 0..geometry.rows {
            for u in 0..geometry.columns {
                let cell = Cell { u, v };
                let Some(texture) = textures.get(&cell) else {
                    continue;
                };
                let art = texture.map(|row| row.map(|t| t.map_or(0, |(value, _)| value)));
                let words = if two_bit {
                    pack_tile_2bit(&art).to_vec()
                } else {
                    pack_tile(&art).to_vec()
                };
                let number = *numbers.entry(words.clone()).or_insert_with(|| {
                    tiles.push(words);
                    (tiles.len() - 1) as u16
                });
                if number >= 1024 {
                    return Err(SliceError::TooManyTiles);
                }
                let at = entry_address(0, geometry, cell);
                tilemap[usize::from(at)] = number;
            }
        }
        let words = tilemap.len() + tiles.len() * tile_words;
        if words > VIDEO_MEMORY_WORDS {
            return Err(SliceError::TooBigForVideoMemory { words });
        }
        Ok(SlicedLayer { tilemap, tiles })
    }
}

#[cfg(test)]
mod tests {
    use super::slicer::*;
    use super::*;
    use std::collections::{HashMap, HashSet};

    const NORMAL: Geometry = map_geometry(false, false);

    #[test]
    fn a_pixel_shows_the_texel_given_by_two_adders() {
        assert_eq!(texel_at(0, 0), (0, 0));
        // One step right is half a texel along u and half a texel back along v
        assert_eq!(texel_at(1, 0), (0, -1));
        assert_eq!(texel_at(2, 0), (1, -1));
        // One step down is a texel along each
        assert_eq!(texel_at(0, 1), (1, 1));
        // At the upper right of the screen v is negative, so it shows the bottom rows of the map
        assert_eq!(cell_of(NORMAL, 0, -1).v, 31);
    }

    #[test]
    fn x_is_u_minus_v_and_the_mapping_is_a_bijection() {
        let mut shown = HashMap::new();
        for y in -64..192 {
            for x in -256..256 {
                let (u, v) = texel_at(x, y);
                assert_eq!(u - v, x);
                if (16..32).contains(&u) && (48..64).contains(&v) {
                    *shown.entry((u, v)).or_insert(0) += 1;
                }
            }
        }
        // Every texel of a tile is shown by exactly one pixel
        assert_eq!(shown.len(), 256);
        assert!(shown.values().all(|n| *n == 1));
    }

    #[test]
    fn a_tile_is_a_diamond_with_the_rows_of_the_footprint_table() {
        // The cell (0, 0), shown once in a window that is half a plane wide
        let mut rows: HashMap<i32, Vec<i32>> = HashMap::new();
        for y in 0..64 {
            for x in -64..64 {
                let (u, v) = texel_at(x, y);
                if cell_of(NORMAL, u, v) == (Cell { u: 0, v: 0 }) {
                    rows.entry(y).or_default().push(x);
                }
            }
        }
        // Its top pixel is (0, 0), and each row is centred on that column
        let widths: Vec<i32> = (0..16).map(|y| rows[&y].len() as i32).collect();
        assert_eq!(
            widths,
            [1, 5, 9, 13, 17, 21, 25, 29, 31, 27, 23, 19, 15, 11, 7, 3]
        );
        assert_eq!(widths.iter().sum::<i32>(), 256);
        assert!(!rows.contains_key(&16));
        for y in 0..16 {
            let row = &rows[&y];
            let width = row.len() as i32;
            // Row 15 is three pixels wide and centred on column 0; the others are symmetric about it
            assert_eq!(
                *row.iter().min().unwrap() + *row.iter().max().unwrap(),
                0,
                "row {y}"
            );
            assert_eq!(
                row.iter().max().unwrap() - row.iter().min().unwrap(),
                width - 1
            );
        }
    }

    #[test]
    fn neighbouring_cells_are_16_pixels_across_and_8_down() {
        let top = |cu: i32, cv: i32| {
            // The top pixel of a cell shows texel (0, 0) of it
            let (x, y) = (16 * (cu - cv), 8 * (cu + cv));
            let (u, v) = texel_at(x, y);
            assert_eq!((u, v), (16 * cu, 16 * cv));
            (x, y)
        };
        assert_eq!(top(1, 0), (16, 8));
        assert_eq!(top(0, 1), (-16, 8));
    }

    #[test]
    fn a_texel_is_in_the_word_and_nibble_of_the_manual() {
        // The manual's example: texel (5, 3) is word 4, nibble 2
        assert_eq!(locate(5, 3), (4, 2));
        // The four texels of the staircase (a, b), (a, b - 1), (a + 1, b - 1), (a + 1, b - 2) are the
        // four nibbles of one word, leftmost pixel first, and the tile wraps round on itself
        let staircase = [(0, 0), (0, 15), (1, 15), (1, 14)].map(|(u, v)| locate(u, v));
        assert_eq!(staircase, [(0, 0), (0, 1), (0, 2), (0, 3)]);
    }

    #[test]
    fn the_staircase_format_fills_64_words_of_4_nibbles_exactly_once() {
        let mut used = HashSet::new();
        for v in 0..16 {
            for u in 0..16 {
                let (word, nibble) = locate(u, v);
                assert!(word < 64 && nibble < 4);
                assert!(used.insert((word, nibble)), "({u}, {v}) collides");
            }
        }
        assert_eq!(used.len(), 256);
    }

    #[test]
    fn a_group_is_one_word_of_one_or_two_tiles_and_agrees_with_each_pixel() {
        let mut two_cells = 0;
        let mut groups = 0;
        // 16,384 groups: the lattice repeats well inside this
        for y in 0..128 {
            for g in 0..128 {
                let x0 = 4 * g;
                let group = group_at(NORMAL, x0, y);
                groups += 1;
                two_cells += i32::from(group.cell_count == 2);
                for k in 0..4 {
                    let (u, v) = texel_at(x0 + k, y);
                    let (word, nibble) = locate(u & 15, v & 15);
                    assert_eq!(word, group.word, "x0 = {x0}, y = {y}, pixel {k}");
                    assert_eq!(i32::from(nibble), k);
                    let cell = group.cells[usize::from(group.pixel_cell[k as usize])];
                    assert_eq!(cell, cell_of(NORMAL, u, v));
                }
            }
        }
        // Section Fetch Schedule: 3072 of 16,384 groups have a second cell
        assert_eq!((two_cells, groups), (3072, 16_384));
    }

    #[test]
    fn the_2_bit_format_fills_32_words_of_8_pixels_exactly_once() {
        let mut used = HashSet::new();
        for v in 0..16 {
            for u in 0..16 {
                let (word, pixel) = locate_2bit(u, v);
                assert!(word < 32 && pixel < 8);
                assert!(used.insert((word, pixel)), "({u}, {v}) collides");
            }
        }
        assert_eq!(used.len(), 256);
    }

    #[test]
    fn a_group_of_eight_is_one_word_of_one_or_two_tiles_and_agrees_with_each_pixel() {
        let mut two_cells = 0;
        let mut groups = 0;
        for y in 0..64 {
            for g in 0..64 {
                let x0 = 8 * g;
                let group = group8_at(NORMAL, x0, y);
                groups += 1;
                two_cells += i32::from(group.cell_count == 2);
                for k in 0..8 {
                    let (u, v) = texel_at(x0 + k, y);
                    let (word, pixel) = locate_2bit(u & 15, v & 15);
                    assert_eq!(word, group.word, "x0 = {x0}, y = {y}, pixel {k}");
                    assert_eq!(i32::from(pixel), k);
                    let cell = group.cells[usize::from(group.pixel_cell[k as usize])];
                    assert_eq!(cell, cell_of(NORMAL, u, v));
                }
            }
        }
        // Two-Bit Tiles: 1,792 of 4,096 groups touch two cells
        assert_eq!((two_cells, groups), (1792, 4096));
    }

    #[test]
    fn a_2_bit_tile_is_32_words_at_the_tile_base() {
        assert_eq!(tile_address_2bit(0x9000, 3), 0x9000 + 96);
        assert_eq!(tile_address_2bit(0xFFE0, 2), 0x0020);
    }

    #[test]
    fn a_map_of_64_cells_is_laid_out_in_screens_of_32_by_32_and_wraps_at_1024_texels() {
        let wide = map_geometry(true, false);
        let both = map_geometry(true, true);
        let at = |g, u, v| entry_address(0x8000, g, cell_of(g, u, v));
        assert_eq!(at(wide, 0, 0), 0x8000);
        assert_eq!(at(wide, 32 * 16, 0), 0x8000 + 1024, "screen B");
        assert_eq!(at(wide, 63 * 16 + 3, 16 + 1), 0x8000 + 1024 + 32 + 31);
        assert_eq!(at(wide, 64 * 16, 0), 0x8000, "wraps across at 64 cells");
        assert_eq!(at(wide, 0, 32 * 16), 0x8000, "and at 32 cells down");
        assert_eq!(at(both, 0, 32 * 16), 0x8000 + 2048, "screen C is under A");
        assert_eq!(at(both, 63 * 16, 63 * 16), 0x8000 + 3 * 1024 + 1023, "D");
        assert_eq!(at(both, -1, -1), 0x8000 + 3 * 1024 + 1023, "negative wraps");
    }

    #[test]
    fn a_tile_is_64_words_at_the_tile_base() {
        assert_eq!(tile_address(0x9000, 0), 0x9000);
        assert_eq!(tile_address(0x9000, 3), 0x9000 + 192);
        assert_eq!(
            tile_address(0xFFC0, 2),
            0x0040,
            "wraps at the end of the address space"
        );
    }

    #[test]
    fn a_picture_sliced_into_tiles_is_shown_again_with_no_differing_pixel() {
        let art = |x: i32, y: i32| ((x * 3 + y * 5 + (x ^ y)) & 0xF) as u8;
        for geometry in [NORMAL, map_geometry(true, true)] {
            for scroll in [(0, 0), (1, 0), (3, 7), (130, 9), (1023, 511)] {
                let sliced = slice_layer(geometry, 256, 224, scroll, &art).unwrap();
                let read = |address: u16| -> u16 {
                    if address < 0x1000 {
                        sliced.tilemap[usize::from(address)]
                    } else {
                        let at = address - 0x1000;
                        sliced.tiles[usize::from(at / TILE_WORDS)][usize::from(at % TILE_WORDS)]
                    }
                };
                for y in 0..224 {
                    for x in 0..256 {
                        let (value, _) =
                            sample(&read, geometry, 0, 0x1000, x + scroll.0, y + scroll.1);
                        assert_eq!(
                            value,
                            art(x, y) & 0xF,
                            "scroll {scroll:?}, pixel ({x}, {y})"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn identical_tiles_share_a_number_and_tile_zero_is_empty() {
        // Flat ground of one value: every cell the picture covers is the same full tile
        let sliced = slice_layer(NORMAL, 256, 224, (0, 0), &|_, _| 5).unwrap();
        assert_eq!(sliced.tiles[0], [0; 64]);
        assert!(sliced.tiles.len() < 20, "{} tiles", sliced.tiles.len());
        let unreached = slice_layer(NORMAL, 4, 4, (0, 0), &|_, _| 5).unwrap();
        assert!(unreached.tilemap.iter().filter(|e| **e != 0).count() <= 2);
    }

    #[test]
    fn pixels_a_plane_apart_that_disagree_are_an_error_and_ones_that_agree_are_not() {
        // The default map repeats every 1024 pixels across, so (0, 0) and (1024, 0) are one texel
        let disagree = |x: i32, _| u8::from(x == 1024) + 1;
        assert_eq!(
            slice_layer(NORMAL, 1025, 1, (0, 0), &disagree),
            Err(SliceError::Conflict {
                first: (0, 0),
                second: (1024, 0)
            })
        );
        assert!(slice_layer(NORMAL, 1025, 1, (0, 0), &|_, _| 7).is_ok());
    }

    /// A picture in which every cell of a map `cells` across and down is a different tile.
    fn every_cell_different(cells: i32, x: i32, y: i32) -> u8 {
        let (u, v) = texel_at(x, y);
        let cell = ((u >> 4).rem_euclid(cells) + cells * (v >> 4).rem_euclid(cells)) as u32;
        let hash = (cell + 1)
            .wrapping_mul(2_654_435_761)
            .wrapping_add(((u & 15) * 16 + (v & 15)) as u32 * 40_503);
        // Never 0, so that no tile is empty or equal to another by chance
        (hash >> 13 & 0xF) as u8 | 1
    }

    #[test]
    fn assets_that_do_not_fit_in_video_memory_are_an_error() {
        // About 600 tiles of 64 words and a map of 1024 words are more than the 32,768 words there are
        let result = slice_layer(NORMAL, 1024, 128, (0, 0), &|x, y| {
            every_cell_different(32, x, y)
        });
        assert!(
            matches!(result, Err(SliceError::TooBigForVideoMemory { words }) if words > 32_768),
            "{:?}",
            result.map(|s| s.tiles.len())
        );
        // A small enough set of different tiles is fine
        assert!(
            slice_layer(NORMAL, 256, 112, (0, 0), &|x, y| every_cell_different(
                32, x, y
            ))
            .is_ok()
        );
    }

    #[test]
    fn more_than_1024_tiles_is_an_error() {
        let both = map_geometry(true, true);
        let result = slice_layer(both, 2048, 1024, (0, 0), &|x, y| {
            every_cell_different(64, x, y)
        });
        assert_eq!(result.map(|s| s.tiles.len()), Err(SliceError::TooManyTiles));
    }
}
