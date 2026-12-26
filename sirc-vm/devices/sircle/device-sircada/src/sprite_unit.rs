//! The sprite pipeline: the scan of the table for the next line, and the fetches that paint it.

use crate::fetch;
use crate::sprite::{self, LineBuffer, Sprite, SPRITES, SPRITES_PER_LINE};
use crate::types::TileSize;
use crate::{VideoDevice, HEIGHT_PIXELS};

/// The sprite pipeline (SIRCADA manual, Sprites: Drawing a Line). During the visible part of a line the
/// device scans the table for the sprites on the next; in the horizontal blanking interval after it, it
/// reads one word of tile data each cycle and paints it into the line buffer, which the next line is
/// then drawn from.
#[derive(Debug, Default)]
pub struct SpriteUnit {
    /// Table indices kept by the scan for the next line, in table order.
    pub scanned: Vec<u8>,
    /// Those being fetched, for the line `fetching_line`.
    pub fetching: Vec<u8>,
    pub fetching_line: u16,
    /// The next word to fetch: the position in `fetching`, and the word in its row.
    pub cursor: (usize, u32),
    pub fetch_active: bool,
    pub buffer: LineBuffer,
    /// `S1D` to `S3D` and `SHD` as they were when the registers were sampled, 114 cycles into the line
    /// (see [`SCROLL_SAMPLE_CLOCK`]): the scan and the paint that follow it in the same line use them,
    /// so a write after the sample first shows on the line after next.
    pub disabled: [bool; 3],
    pub shadows: bool,
}

impl VideoDevice {
    fn sprite(&self, index: u8) -> Sprite {
        let at = 2 * usize::from(index);
        Sprite::from_words(self.sprite_table[at], self.sprite_table[at + 1])
    }

    /// The size of the tiles of sprite layer `layer` (0 to 2), 8 or 16.
    fn sprite_size(&self, layer: u8) -> u32 {
        let size = &self.ppu_registers.tile_size;
        let tiles = match layer {
            0 => size.s1_size(),
            1 => size.s2_size(),
            _ => size.s3_size(),
        };
        if matches!(tiles, TileSize::SixteenBySixteen) {
            16
        } else {
            8
        }
    }

    /// One step of the sprite pipeline, in every cycle of every line.
    pub fn sprite_step(&mut self) {
        let visible_end = self.line_preamble_clocks + self.line_visible_clocks;
        // The scan reads one entry a cycle, for the sprites on the next line. The last visible line has
        // none to scan for.
        // With the picture off (`GD`) the device makes no reads, so it neither scans nor fetches
        let blank = self.graphics_disable_at_line_start == 1;
        if !blank
            && self.line_clock >= self.line_preamble_clocks
            && self.line_clock < visible_end
            && self.line + 1 < HEIGHT_PIXELS
        {
            let entry = (self.line_clock - self.line_preamble_clocks) / 2;
            if usize::from(entry) < SPRITES {
                self.scan_sprite(u8::try_from(entry).unwrap_or(0));
            }
        }
        // The horizontal blanking interval begins: what was scanned is fetched for the next line
        if self.line_clock == visible_end {
            let unit = &mut self.sprites;
            std::mem::swap(&mut unit.fetching, &mut unit.scanned);
            unit.scanned.clear();
            unit.fetching_line = self.line + 1;
            unit.cursor = (0, 0);
            unit.fetch_active = !blank;
            unit.buffer.clear();
        }
        // A fetch that was under way when the picture was turned off stops at the line boundary, where `GD`
        // takes effect, so the CPU has video memory to itself from then on
        if blank {
            self.sprites.fetch_active = false;
        }
        if self.sprites.fetch_active {
            self.fetch_sprite_word();
        }
    }

    /// Keeps entry `index` for the next line if it is on it, not hidden, not on a disabled layer, and
    /// there is room: no more than 32 are kept, and a line that has more sets `SOV`.
    fn scan_sprite(&mut self, index: u8) {
        let sprite = self.sprite(index);
        if sprite.is_hidden()
            || self.sprites.disabled[usize::from(sprite.layer.min(2))]
            || sprite
                .row_on_line(self.line + 1, self.sprite_size(sprite.layer))
                .is_none()
        {
            return;
        }
        if self.sprites.scanned.len() < SPRITES_PER_LINE {
            self.sprites.scanned.push(index);
        } else {
            self.ppu_registers.status.set_sprite_overflow(1);
        }
    }

    /// Reads the next word of tile data of the sprites kept for the line, one a cycle, and paints it. A
    /// word with no pixel on the screen is not read, and does not take a cycle.
    fn fetch_sprite_word(&mut self) {
        loop {
            let (position, word) = self.sprites.cursor;
            let Some(&index) = self.sprites.fetching.get(position) else {
                self.sprites.fetch_active = false;
                return;
            };
            let sprite = self.sprite(index);
            let size = self.sprite_size(sprite.layer);
            let words = size / 4;
            if word >= words {
                self.sprites.cursor = (position + 1, 0);
                continue;
            }
            self.sprites.cursor.1 += 1;
            if !sprite::word_is_on_screen(sprite.x, word) {
                continue;
            }
            let row = sprite
                .row_on_line(self.sprites.fetching_line, size)
                .unwrap_or(0);
            let row = if sprite.flip_vertical {
                size - 1 - row
            } else {
                row
            };
            // A flipped sprite reads the mirrored word and reverses its pixels
            let source = if sprite.flip_horizontal {
                words - 1 - word
            } else {
                word
            };
            let data = self.fetch_vram(sprite::word_address(
                self.ppu_registers.s_tile_addr,
                size,
                sprite.tile,
                row,
                source,
            ));
            let pixels = if sprite.flip_horizontal {
                fetch::mirror_word(data)
            } else {
                data
            };
            let shadows = self.sprites.shadows;
            self.sprites
                .buffer
                .paint_word(sprite, index, word, pixels, shadows);
            return;
        }
    }
}
