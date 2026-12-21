//! Where an orthogonal background's data is in video memory (SIRCADA manual, Data Formats: Tilemap
//! Sizes, 16 by 16 Orthogonal Tiles; Mode 3: Scrolling).
//!
//! These are plain functions of the registers, so the renderer's fetches and the tests use the same
//! rules. All address arithmetic wraps at 16 bits, as the manual says tile numbers past the end of the
//! address space do.

/// The shape of one background: its tile size and the size of its tilemap.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Geometry {
    /// Tile width and height in pixels, 8 or 16.
    pub tile_pixels: u32,
    /// Tilemap width in entries, 32 or 64.
    pub columns: u32,
    /// Tilemap height in entries, 32 or 64.
    pub rows: u32,
}

impl Geometry {
    #[must_use]
    pub const fn new(sixteen_by_sixteen: bool, double_width: bool, double_height: bool) -> Self {
        Self {
            tile_pixels: if sixteen_by_sixteen { 16 } else { 8 },
            columns: if double_width { 64 } else { 32 },
            rows: if double_height { 64 } else { 32 },
        }
    }

    /// Words of tile data in one tile: 16 for 8 by 8, 64 for 16 by 16 (four pixels to a word), or half
    /// as many for 2-bit tiles (eight pixels to a word).
    const fn words_per_tile(self, two_bit: bool) -> u32 {
        self.tile_pixels * self.tile_pixels / if two_bit { 8 } else { 4 }
    }

    /// The plane is the whole background laid out flat. It wraps after this many pixels across.
    const fn plane_width(self) -> u32 {
        self.columns * self.tile_pixels
    }

    const fn plane_height(self) -> u32 {
        self.rows * self.tile_pixels
    }
}

/// The plane position of the start of group `group` of a line, `group` counted from the first group of
/// the line: the plane group is `scroll_x / 4 + group`, and it holds pixels `4 * plane group` to `+ 3`.
#[must_use]
pub const fn plane_x(scroll_x: u16, group: u32) -> u32 {
    (scroll_x as u32 / 4 + group) * 4
}

/// The address of the tilemap entry covering the plane position (`x`, `y`).
///
/// A map is made of screens of 32 by 32 entries, in memory in the order A, B, C, D from the base
/// address, 1024 words each; the entry is at `1024 * screen + 32 * (row mod 32) + (column mod 32)`.
#[must_use]
pub fn tilemap_entry_address(base: u16, geometry: Geometry, x: u32, y: u32) -> u16 {
    let column = (x % geometry.plane_width()) / geometry.tile_pixels;
    let row = (y % geometry.plane_height()) / geometry.tile_pixels;
    let screen = (row / 32) * (geometry.columns / 32) + column / 32;
    let offset = 1024 * screen + 32 * (row % 32) + column % 32;
    base.wrapping_add(u16::try_from(offset).unwrap_or(0))
}

/// The address of the word of tile data holding the four pixels that start at the plane position
/// (`x`, `y`), for tile number `tile`. `x` is a multiple of four.
///
/// A flipped tile is read from the mirrored position: column `c` is read from `w - 1 - c`, and row `r`
/// from `w - 1 - r`. The pixels of a horizontally flipped word are in reverse order, which is for the
/// caller to undo (see [`mirror_word`]).
#[must_use]
pub fn tile_word_address(
    tiles_base: u16,
    geometry: Geometry,
    tile: u16,
    x: u32,
    y: u32,
    flip_horizontal: bool,
    flip_vertical: bool,
) -> u16 {
    let (column, row) = tile_position(geometry, x, y, flip_horizontal, flip_vertical);
    // A 16 by 16 tile is four 8 by 8 quadrants: top left, top right, bottom left, bottom right
    let quadrant = 2 * (row / 8) + column / 8;
    let half = (column % 8) / 4;
    let word = if geometry.tile_pixels == 16 {
        16 * quadrant
    } else {
        0
    } + 2 * (row % 8)
        + half;
    let tile_offset = u32::from(tile) * geometry.words_per_tile(false) + word;
    tiles_base.wrapping_add((tile_offset & 0xFFFF) as u16)
}

/// The column and row within its tile that the plane position (`x`, `y`) is read from, after flips.
const fn tile_position(
    geometry: Geometry,
    x: u32,
    y: u32,
    flip_horizontal: bool,
    flip_vertical: bool,
) -> (u32, u32) {
    let width = geometry.tile_pixels;
    let mut column = (x % geometry.plane_width()) % width;
    let mut row = (y % geometry.plane_height()) % width;
    if flip_horizontal {
        column = width - 1 - column;
    }
    if flip_vertical {
        row = width - 1 - row;
    }
    (column, row)
}

/// As [`tile_word_address`] for a 2-bit tile, whose word holds eight pixels of one row of a quadrant:
/// `tile data base + 8 * tile number + row` for 8 by 8 tiles, and `32 * tile number + 8 * quadrant + (row
/// mod 8)` for 16 by 16. Also gives which half of the word, 0 or 1, holds the four pixels asked for.
#[must_use]
pub fn two_bit_word_address(
    tiles_base: u16,
    geometry: Geometry,
    tile: u16,
    x: u32,
    y: u32,
    flip_horizontal: bool,
    flip_vertical: bool,
) -> (u16, u32) {
    let (column, row) = tile_position(geometry, x, y, flip_horizontal, flip_vertical);
    let quadrant = 2 * (row / 8) + column / 8;
    let word = if geometry.tile_pixels == 16 {
        8 * quadrant
    } else {
        0
    } + row % 8;
    let tile_offset = u32::from(tile) * geometry.words_per_tile(true) + word;
    (
        tiles_base.wrapping_add((tile_offset & 0xFFFF) as u16),
        (column % 8) / 4,
    )
}

/// The four pixels of one half of a 2-bit word (the left half is the high byte), as the four 4-bit
/// pixels of a word of ordinary tile data: a 2-bit pixel keeps its value, 0 to 3.
#[must_use]
pub const fn expand_two_bit_half(word: u16, half: u32) -> u16 {
    let bits = if half == 0 { word >> 8 } else { word & 0x00FF };
    ((bits & 0xC0) << 6) | ((bits & 0x30) << 4) | ((bits & 0x0C) << 2) | (bits & 0x03)
}

/// Reverses the four pixels of a word, for a horizontally flipped tile.
#[must_use]
pub const fn mirror_word(word: u16) -> u16 {
    ((word & 0x000F) << 12)
        | ((word & 0x00F0) << 4)
        | ((word & 0x0F00) >> 4)
        | ((word & 0xF000) >> 12)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SMALL: Geometry = Geometry::new(false, false, false);
    const BIG_TILES: Geometry = Geometry::new(true, false, false);

    #[test]
    fn a_map_is_one_to_four_screens_of_1024_entries_in_the_order_a_b_c_d() {
        let at = |g: Geometry, column: u32, row: u32| {
            tilemap_entry_address(0x8000, g, column * g.tile_pixels, row * g.tile_pixels)
        };
        assert_eq!(at(SMALL, 0, 0), 0x8000);
        assert_eq!(at(SMALL, 31, 31), 0x8000 + 1023);
        // 32 by 32 wraps at its size
        assert_eq!(at(SMALL, 32, 0), 0x8000);
        assert_eq!(at(SMALL, 0, 32), 0x8000);

        let wide = Geometry::new(false, true, false);
        assert_eq!(at(wide, 32, 0), 0x8000 + 1024, "screen B");
        assert_eq!(at(wide, 33, 1), 0x8000 + 1024 + 32 + 1);
        assert_eq!(at(wide, 64, 0), 0x8000, "wraps at 64");
        assert_eq!(at(wide, 0, 32), 0x8000, "one screen high");

        let tall = Geometry::new(false, false, true);
        assert_eq!(at(tall, 0, 32), 0x8000 + 1024, "screen B is under A");
        assert_eq!(at(tall, 0, 63), 0x8000 + 1024 + 31 * 32);

        let both = Geometry::new(false, true, true);
        assert_eq!(at(both, 0, 0), 0x8000);
        assert_eq!(at(both, 32, 0), 0x8000 + 1024, "B");
        assert_eq!(at(both, 0, 32), 0x8000 + 2048, "C");
        assert_eq!(at(both, 63, 63), 0x8000 + 3 * 1024 + 1023, "D");
    }

    #[test]
    fn a_tile_of_sixteen_pixels_covers_sixteen_pixels_of_the_plane() {
        // Pixels 0 to 15 are in column 0, 16 to 31 in column 1
        let entry = |x| tilemap_entry_address(0, BIG_TILES, x, 0);
        assert_eq!((entry(0), entry(12), entry(16)), (0, 0, 1));
        let entry_row = |y| tilemap_entry_address(0, BIG_TILES, 0, y);
        assert_eq!((entry_row(15), entry_row(16)), (0, 32));
        // 32 entries of 16 pixels is 512: the plane wraps there
        assert_eq!(entry(512), 0);
        assert_eq!(entry(511), 31);
    }

    #[test]
    fn an_8_by_8_tile_is_two_words_a_row_top_row_first() {
        let word = |tile, x, y| tile_word_address(0x9000, SMALL, tile, x, y, false, false);
        assert_eq!(word(0, 0, 0), 0x9000);
        assert_eq!(word(0, 4, 0), 0x9001, "right half");
        assert_eq!(word(0, 0, 1), 0x9002);
        assert_eq!(word(0, 4, 7), 0x9000 + 15);
        assert_eq!(word(3, 0, 0), 0x9000 + 48, "16 words a tile");
        // Position in the plane does not matter, only the position in the tile
        assert_eq!(word(0, 8 * 5 + 4, 8 * 9 + 2), 0x9000 + 5);
    }

    #[test]
    fn a_16_by_16_tile_is_four_quadrants_and_64_words() {
        let word = |tile, x, y| tile_word_address(0, BIG_TILES, tile, x, y, false, false);
        assert_eq!(word(0, 0, 0), 0, "top left");
        assert_eq!(word(0, 8, 0), 16, "top right");
        assert_eq!(word(0, 0, 8), 32, "bottom left");
        assert_eq!(
            word(0, 12, 15),
            48 + 2 * 7 + 1,
            "bottom right, last row, right half"
        );
        assert_eq!(word(2, 0, 0), 128, "64 words a tile");
    }

    #[test]
    fn flipping_reads_the_mirrored_word_and_wraps_at_sixteen_bits() {
        let flipped = |h, v| tile_word_address(0, SMALL, 0, 0, 0, h, v);
        assert_eq!(flipped(false, false), 0);
        assert_eq!(
            flipped(true, false),
            1,
            "column 0 is read from column 7: the right half"
        );
        assert_eq!(flipped(false, true), 14, "row 0 is read from row 7");
        assert_eq!(flipped(true, true), 15);
        // Quadrants swap in a 16 by 16 tile
        assert_eq!(
            tile_word_address(0, BIG_TILES, 0, 0, 0, true, true),
            48 + 14 + 1
        );
        // A tile number whose data is past the end of the address space wraps at 16 bits
        assert_eq!(
            tile_word_address(0xFFF0, SMALL, 2, 0, 0, false, false),
            0xFFF0u16.wrapping_add(32)
        );
        assert_eq!(mirror_word(0x1234), 0x4321);
    }

    #[test]
    fn plane_groups_start_at_the_scroll_group() {
        assert_eq!(plane_x(0, 0), 0);
        assert_eq!(plane_x(0, 3), 12);
        // A scroll of 6 starts in plane group 1; the two pixels of fine scroll are the renderer's
        assert_eq!(plane_x(6, 0), 4);
        assert_eq!(plane_x(1023, 1), 1020 + 4);
    }

    #[test]
    fn a_two_bit_8_by_8_tile_is_8_words_one_to_a_row() {
        let at = |tile, x, y, fh, fv| two_bit_word_address(0x8000, SMALL, tile, x, y, fh, fv);
        assert_eq!(at(0, 0, 0, false, false), (0x8000, 0));
        assert_eq!(at(1, 0, 3, false, false), (0x8000 + 8 + 3, 0));
        // The word holds eight pixels: the second group of four is its right half
        assert_eq!(at(1, 4, 3, false, false), (0x8000 + 8 + 3, 1));
        // Flips read the mirrored position
        assert_eq!(at(1, 0, 0, true, false), (0x8000 + 8, 1));
        assert_eq!(at(1, 0, 0, false, true), (0x8000 + 8 + 7, 0));
    }

    #[test]
    fn a_two_bit_16_by_16_tile_is_four_quadrants_of_8_words() {
        let at = |tile, x, y| two_bit_word_address(0x8000, BIG_TILES, tile, x, y, false, false);
        assert_eq!(at(1, 0, 0), (0x8000 + 32, 0), "top left");
        assert_eq!(at(1, 8, 0), (0x8000 + 32 + 8, 0), "top right");
        assert_eq!(at(1, 12, 5), (0x8000 + 32 + 8 + 5, 1));
        assert_eq!(at(1, 0, 8), (0x8000 + 32 + 16, 0), "bottom left");
        assert_eq!(at(1, 8, 15), (0x8000 + 32 + 24 + 7, 0), "bottom right");
    }

    #[test]
    fn a_half_of_a_two_bit_word_is_four_pixels_with_values_0_to_3() {
        // 1 2 3 0 | 3 2 1 0
        let word = 0b01_10_11_00_11_10_01_00;
        assert_eq!(expand_two_bit_half(word, 0), 0x1230);
        assert_eq!(expand_two_bit_half(word, 1), 0x3210);
    }
}
