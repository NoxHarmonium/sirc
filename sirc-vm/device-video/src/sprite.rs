//! Sprites: what a table entry means, where a sprite's tile data is, and how its pixels are painted
//! into the line buffer (SIRCADA manual, Sprites).
//!
//! These are plain functions of the table and the registers. When the device scans, fetches and
//! paints is the renderer's business.

// Suppress warnings caused by the bitfield macro's generated code
#![allow(clippy::trivially_copy_pass_by_ref)]

use modular_bitfield::prelude::*;

/// Entries in the sprite table.
pub const SPRITES: usize = 128;
/// Sprites kept for one line: any more on a line are dropped.
pub const SPRITES_PER_LINE: usize = 32;
/// The sprites own the upper half of the palette: eight palettes of 16 entries.
const PALETTE_BASE: u8 = 0x80;
/// The layer field value that hides a sprite.
const HIDDEN: u8 = 3;

/// The first word of a sprite table entry (Sprite Table Entry), as the bits of the manual: `V H PPP LL X`.
/// The fields are declared from the least significant bit up.
#[bitfield(bits = 16)]
#[repr(u16)]
#[derive(Debug, Clone, Copy)]
pub struct SpriteFirstWord {
    /// The left edge as a 9-bit two's complement number.
    pub x: B9,
    pub layer: B2,
    pub palette: B3,
    pub flip_horizontal: B1,
    pub flip_vertical: B1,
}

/// The second word of a sprite table entry: `YYYYYYYY TTTTTTTT`.
#[bitfield(bits = 16)]
#[repr(u16)]
#[derive(Debug, Clone, Copy)]
pub struct SpriteSecondWord {
    pub tile: B8,
    pub y: B8,
}

/// A sprite table entry (Sprite Table Entry, two words).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sprite {
    pub flip_vertical: bool,
    pub flip_horizontal: bool,
    /// Sprite palette, 0 to 7.
    pub palette: u8,
    /// Sprite layer, 0 to 2 for S1 to S3. 3 hides the sprite.
    pub layer: u8,
    /// The left edge: a signed 9-bit number, -256 to 255.
    pub x: i16,
    /// The top line, wrapping at 256.
    pub y: u8,
    pub tile: u8,
}

impl Sprite {
    #[must_use]
    pub fn from_words(first: u16, second: u16) -> Self {
        let first = SpriteFirstWord::from(first);
        let second = SpriteSecondWord::from(second);
        // Sign extend the 9 bits
        let x = i16::try_from(first.x()).unwrap_or(0);
        Self {
            flip_vertical: first.flip_vertical() == 1,
            flip_horizontal: first.flip_horizontal() == 1,
            palette: first.palette(),
            layer: first.layer(),
            x: if x >= 256 { x - 512 } else { x },
            y: second.y(),
            tile: second.tile(),
        }
    }

    #[must_use]
    pub const fn is_hidden(self) -> bool {
        self.layer == HIDDEN
    }

    /// The row of the sprite that is on `line`, if any: a sprite of `size` rows is on the line when
    /// `(line - Y) mod 256` is less than its size, so one at the bottom of the 256 lines can enter from
    /// above.
    #[must_use]
    pub fn row_on_line(self, line: u16, size: u32) -> Option<u32> {
        let row = (i32::from(line) - i32::from(self.y)).rem_euclid(256) as u32;
        (row < size).then_some(row)
    }
}

/// Whether any pixel of word `word` (of the sprite's row, counted from the left) is on the 256 columns
/// of the screen. A word that is not is not read.
#[must_use]
#[allow(clippy::cast_possible_wrap)] // a word number is 0 to 3
pub fn word_is_on_screen(x: i16, word: u32) -> bool {
    let first = i32::from(x) + 4 * word as i32;
    first + 3 >= 0 && first < 256
}

/// The address of the word of tile data holding pixels `4 * word` to `4 * word + 3` of row `row` of the
/// sprite's tile, as it is stored (a flipped sprite reads the mirrored position, which is for the caller):
///
/// `STILES + tile * (size^2 / 4) + 16 * quadrant + 2 * (row mod 8) + (column mod 8) / 4`
#[must_use]
pub fn word_address(stiles: u16, size: u32, tile: u8, row: u32, word: u32) -> u16 {
    let column = 4 * word;
    let quadrant = if size == 16 {
        2 * (row / 8) + column / 8
    } else {
        0
    };
    let offset =
        u32::from(tile) * (size * size / 4) + 16 * quadrant + 2 * (row % 8) + (column % 8) / 4;
    stiles.wrapping_add((offset & 0xFFFF) as u16)
}

/// One column of the line buffer: the sprite pixel in front at this column.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpritePixel {
    /// The palette entry it selects (unused for a shadow).
    pub entry: u8,
    pub layer: u8,
    /// A shadow darkens what is behind its sprite layer and draws nothing itself.
    pub shadow: bool,
    /// The sprite's place in the table: of two sprites on the same layer, the lower wins.
    index: u8,
}

impl SpritePixel {
    /// Lower wins. A shadow never covers a drawn pixel and a drawn pixel always replaces a shadow,
    /// whatever their layers; after that the lower layer, then the lower table index, is in front.
    fn precedence(self) -> (bool, u8, u8) {
        (self.shadow, self.layer, self.index)
    }
}

/// The line buffer: one sprite pixel per column, with its palette entry and layer.
#[derive(Debug, Clone)]
pub struct LineBuffer {
    columns: [Option<SpritePixel>; 256],
}

impl Default for LineBuffer {
    fn default() -> Self {
        Self {
            columns: [None; 256],
        }
    }
}

impl LineBuffer {
    pub fn clear(&mut self) {
        self.columns = [None; 256];
    }

    #[must_use]
    pub fn get(&self, column: usize) -> Option<SpritePixel> {
        self.columns.get(column).copied().flatten()
    }

    /// Paints one word of a sprite's row, `pixels` being its four pixels as they are drawn left to right
    /// (the leftmost in bits 15--12), as the sprite's word number `word`. `shadows` is `SHD`: value 15 of
    /// palette 7 is then a shadow.
    #[allow(clippy::cast_possible_wrap)] // a word number is 0 to 3, a pixel 0 to 3
    pub fn paint_word(&mut self, sprite: Sprite, index: u8, word: u32, pixels: u16, shadows: bool) {
        for j in 0..4u32 {
            let column = i32::from(sprite.x) + 4 * word as i32 + j as i32;
            let value = ((pixels >> (12 - 4 * j)) & 0xF) as u8;
            let Ok(column) = usize::try_from(column) else {
                continue;
            };
            if value == 0 || column >= 256 {
                continue;
            }
            let candidate = SpritePixel {
                entry: PALETTE_BASE + 16 * sprite.palette + value,
                layer: sprite.layer,
                shadow: shadows && sprite.palette == 7 && value == 15,
                index,
            };
            let slot = &mut self.columns[column];
            if slot.is_none_or(|held| candidate.precedence() < held.precedence()) {
                *slot = Some(candidate);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_entry_is_the_fields_of_the_manual() {
        // V H PPP LL XXXXXXXXX / YYYYYYYY TTTTTTTT: 1 1 101 10 011110000 / 0x2A 0x07
        let sprite = Sprite::from_words(0xECF0, 0x2A07);
        assert_eq!(
            sprite,
            Sprite {
                flip_vertical: true,
                flip_horizontal: true,
                palette: 5,
                layer: 2,
                x: 0b0_1111_0000,
                y: 0x2A,
                tile: 7,
            }
        );
        assert!(!sprite.is_hidden());
        assert!(Sprite::from_words(0x0600, 0).is_hidden());
    }

    #[test]
    fn x_is_a_signed_nine_bit_number() {
        let x = |bits: u16| Sprite::from_words(bits, 0).x;
        assert_eq!(x(0), 0);
        assert_eq!(x(255), 255);
        assert_eq!(x(0x100), -256);
        assert_eq!(x(0x1FF), -1);
    }

    #[test]
    fn a_sprite_is_on_a_line_when_line_minus_y_mod_256_is_less_than_its_size() {
        let sprite = Sprite::from_words(0, 250 << 8);
        assert_eq!(sprite.row_on_line(250, 8), Some(0));
        assert_eq!(sprite.row_on_line(255, 8), Some(5));
        // Y wraps, so a sprite can enter from above
        assert_eq!(sprite.row_on_line(0, 8), Some(6));
        assert_eq!(sprite.row_on_line(1, 8), Some(7));
        assert_eq!(sprite.row_on_line(2, 8), None);
        assert_eq!(sprite.row_on_line(249, 8), None);
        assert_eq!(
            sprite.row_on_line(9, 16),
            Some(15),
            "16 rows from line 250 reach line 9"
        );
        assert_eq!(sprite.row_on_line(10, 16), None);
    }

    #[test]
    fn a_tile_is_16_words_of_8_by_8_or_four_quadrants_of_16_words() {
        let at = |size, tile, row, word| word_address(0x9000, size, tile, row, word);
        assert_eq!(at(8, 0, 0, 0), 0x9000);
        assert_eq!(at(8, 1, 3, 1), 0x9000 + 16 + 6 + 1);
        // 16 by 16: 64 words a tile, and a row is two words of the left quadrant, two of the right
        assert_eq!(at(16, 1, 0, 0), 0x9000 + 64);
        assert_eq!(at(16, 1, 0, 1), 0x9000 + 64 + 1);
        assert_eq!(at(16, 1, 0, 2), 0x9000 + 64 + 16, "top right");
        assert_eq!(at(16, 1, 9, 0), 0x9000 + 64 + 32 + 2, "bottom left");
        assert_eq!(at(16, 1, 15, 3), 0x9000 + 64 + 48 + 14 + 1, "bottom right");
        // The tile number is 8 bits and the address wraps at 16 bits
        assert_eq!(at(16, 255, 15, 3), 0x9000u16.wrapping_add(255 * 64 + 63));
    }

    #[test]
    fn only_words_with_a_pixel_on_the_screen_are_read() {
        assert!(word_is_on_screen(0, 0));
        assert!(!word_is_on_screen(-8, 0));
        assert!(word_is_on_screen(-8, 2), "its right half is in the picture");
        assert!(word_is_on_screen(-1, 0), "one pixel");
        assert!(!word_is_on_screen(-4, 0));
        assert!(word_is_on_screen(252, 0));
        assert!(!word_is_on_screen(255, 1));
        assert!(word_is_on_screen(250, 1), "pixels 254 to 257: two are on");
        assert!(!word_is_on_screen(250, 2));
    }

    fn sprite(layer: u8, palette: u8, x: i16) -> Sprite {
        Sprite {
            flip_vertical: false,
            flip_horizontal: false,
            palette,
            layer,
            x,
            y: 0,
            tile: 0,
        }
    }

    #[test]
    fn a_pixel_selects_an_entry_in_the_upper_half_of_the_palette_and_value_0_is_transparent() {
        let mut buffer = LineBuffer::default();
        buffer.paint_word(sprite(0, 3, 10), 0, 0, 0x0F10, false);
        assert_eq!(buffer.get(10), None);
        assert_eq!(buffer.get(11).map(|p| p.entry), Some(0x80 + 48 + 15));
        assert_eq!(buffer.get(12).map(|p| p.entry), Some(0x80 + 48 + 1));
        assert_eq!(buffer.get(13), None);
    }

    #[test]
    fn pixels_off_the_left_and_right_of_the_screen_are_clipped() {
        let mut buffer = LineBuffer::default();
        buffer.paint_word(sprite(0, 0, -2), 0, 0, 0x1234, false);
        assert_eq!(buffer.get(0).map(|p| p.entry), Some(0x80 + 3));
        assert_eq!(buffer.get(1).map(|p| p.entry), Some(0x80 + 4));
        buffer.paint_word(sprite(0, 0, 254), 0, 0, 0x1111, false);
        assert!(buffer.get(255).is_some());
        assert_eq!(buffer.get(256), None);
    }

    #[test]
    fn of_two_sprites_the_lower_layer_wins_then_the_lower_table_index() {
        let mut buffer = LineBuffer::default();
        buffer.paint_word(sprite(1, 0, 0), 0, 0, 0x1111, false);
        buffer.paint_word(sprite(0, 1, 0), 9, 0, 0x2222, false);
        assert_eq!(
            buffer.get(0).map(|p| p.entry),
            Some(0x80 + 16 + 2),
            "layer 0"
        );
        // The same layer: the lower index, whichever is painted first
        let mut buffer = LineBuffer::default();
        buffer.paint_word(sprite(0, 0, 0), 5, 0, 0x1111, false);
        buffer.paint_word(sprite(0, 1, 0), 2, 0, 0x2222, false);
        buffer.paint_word(sprite(0, 2, 0), 7, 0, 0x3333, false);
        assert_eq!(buffer.get(0).map(|p| p.entry), Some(0x80 + 16 + 2));
    }

    #[test]
    fn a_shadow_never_covers_a_drawn_pixel_and_a_drawn_pixel_replaces_a_shadow() {
        let shadow = |buffer: &mut LineBuffer, layer, index| {
            buffer.paint_word(sprite(layer, 7, 0), index, 0, 0xFFFF, true);
        };
        let drawn = |buffer: &mut LineBuffer, layer, index| {
            buffer.paint_word(sprite(layer, 0, 0), index, 0, 0x1111, true);
        };
        // The shadow is on a lower layer than the sprite, and painted after it: still behind it
        let mut buffer = LineBuffer::default();
        drawn(&mut buffer, 2, 0);
        shadow(&mut buffer, 0, 1);
        assert!(!buffer.get(0).unwrap().shadow);
        // And painted before it: replaced
        let mut buffer = LineBuffer::default();
        shadow(&mut buffer, 0, 1);
        drawn(&mut buffer, 2, 0);
        assert!(!buffer.get(0).unwrap().shadow);
        // Of two shadows the lower layer is kept
        let mut buffer = LineBuffer::default();
        shadow(&mut buffer, 2, 0);
        shadow(&mut buffer, 1, 1);
        assert_eq!(buffer.get(0).unwrap().layer, 1);
    }

    #[test]
    fn value_15_of_palette_7_is_a_shadow_only_while_shd_is_set() {
        let mut buffer = LineBuffer::default();
        buffer.paint_word(sprite(0, 7, 0), 0, 0, 0xF000, false);
        assert_eq!(
            buffer.get(0).map(|p| (p.shadow, p.entry)),
            Some((false, 0xFF))
        );
        buffer.clear();
        buffer.paint_word(sprite(0, 7, 0), 0, 0, 0xF000, true);
        assert!(buffer.get(0).unwrap().shadow);
        buffer.clear();
        buffer.paint_word(sprite(0, 6, 0), 0, 0, 0xF000, true);
        assert!(!buffer.get(0).unwrap().shadow, "only palette 7");
    }
}
