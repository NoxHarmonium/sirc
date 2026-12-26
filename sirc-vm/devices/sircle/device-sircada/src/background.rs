//! The background layers: what the renderer holds for each, and the fetch slots that fill it, for the
//! orthogonal layers, Mode 2's and 3's isometric ones and Mode 2's status layer.

use crate::colour::{entry_shade, pixel_of, resolve_palette_addr};
use crate::fetch::{self, Geometry};
use crate::iso;
use crate::types::{TileLine, TileSize, TilemapEntry, TilemapSize};
use crate::{
    VideoDevice, SCROLL_SAMPLE_CLOCK_BEFORE_PICTURE, STATUS_GROUPS, STATUS_PREFETCH_CYCLES,
    STATUS_QUEUE_DEPTH,
};
use std::collections::VecDeque;

/// What the renderer holds for one background: the tilemap entries and tile data words of two groups
/// of four pixels in a row, because a line that is not scrolled by a multiple of four shows the end of one
/// group and the start of the next in every group it draws (SIRCADA manual, Mode 3: Scrolling).
/// Index 0 is the earlier group.
#[derive(Debug, Default, Clone, Copy)]
pub struct BackgroundWindow {
    pub entries: [TilemapEntry; 2],
    pub words: [TileLine; 2],
}

/// One pixel of an isometric background: its value (0 is transparent), the palette offset it was fetched
/// with (the palette selection of its cell's tilemap entry and the palette configuration at the time of
/// the fetch) and how it is shaded.
#[derive(Debug, Default, Clone, Copy)]
pub struct IsoPixel {
    pub value: u8,
    pub palette_offset: u8,
    /// How the tile is shaded, from the flip bits of its tilemap entry (see [`entry_shade`]).
    pub shade: i8,
}

/// What the renderer holds for one isometric background (SIRCADA manual, Mode 2: Fetch Schedule): the
/// four pixels of two groups in a row, as for the orthogonal ones, and the fetches of the group being
/// read, which are four reads in four slots.
#[derive(Debug, Default, Clone, Copy)]
pub struct IsoLayer {
    /// Index 0 is the earlier group.
    pub groups: [[IsoPixel; 4]; 2],
    /// The cells and tile word of the group being fetched, and what has been read for it so far. A group
    /// is four pixels, or eight for 2-bit tiles.
    pub cells: [iso::Cell; 2],
    pub cell_count: u8,
    pub pixel_cell: [u8; 8],
    pub word: u16,
    pub entries: [u16; 2],
    pub words: [u16; 2],
    pub two_bit: bool,
    /// For 2-bit tiles, the group of eight read at the first of its two groups of four. The second
    /// group of four is queued at the next, which reads nothing.
    pub pending: Option<[IsoPixel; 4]>,
    /// This group needs no reads: its slots are idle.
    pub skip: bool,
    /// The group of eight was read for its second group of four only: the line's first group, when
    /// it is the second half of a group of eight.
    pub take_second: bool,
    /// The palette offset of each cell, worked out when its tile data word was read.
    pub offsets: [u8; 2],
}

/// One pixel of Mode 2's status layer: its value (0 is transparent), the palette offset it was fetched
/// with, and whether its tile has priority.
#[derive(Debug, Default, Clone, Copy)]
pub struct StatusPixel {
    pub value: u8,
    pub palette_offset: u8,
    pub priority: bool,
}

/// Mode 2's status layer, background 3 (SIRCADA manual, Mode 2: The Status Layer). It has no fetch slots
/// of its own: it reads in the slots the isometric layers leave idle, into a queue of groups that the
/// picture takes from the front, one a group.
#[derive(Debug, Default)]
pub struct StatusLayer {
    /// Groups of four pixels fetched ahead of the picture, with the screen group each is for.
    pub queue: VecDeque<(u32, [StatusPixel; 4])>,
    /// The next screen group to fetch.
    pub next_group: u32,
    /// The tile column and tilemap entry last read, and for 2-bit tiles the word read for it.
    pub entry: Option<(u32, u16)>,
    pub word: Option<u16>,
    /// The four pixels being drawn.
    pub pixels: [StatusPixel; 4],
}

#[derive(Debug, Default)]
pub struct FetchRegisters {
    pub backgrounds: [BackgroundWindow; 4],
    /// Mode 2's backgrounds 1 and 2.
    pub iso: [IsoLayer; 2],
    /// Mode 2's status layer.
    pub status: StatusLayer,
    /// Each background's scroll, sampled once at the start of the line, as (x, y).
    pub scroll: [(u16, u16); 4],
    /// Each background's disable bit, sampled with the scroll (114 cycles into the line).
    pub disabled: [bool; 4],
    /// `MODE`, sampled at the first cycle of the line.
    pub mode: u8,
    /// `BRT`, sampled with the scroll (114 cycles into the line).
    pub brightness: u8,
    /// The word of 2-bit tile data last read for each background, with the plane position it covers
    /// (eight pixels) and the tilemap entry it was read for: the second group of four pixels in a word
    /// reuses it instead of reading it again (SIRCADA manual, Mode 1: Fetch Schedule).
    pub two_bit_words: [Option<(u32, u16, u16)>; 4],
}

impl VideoDevice {
    /// The shape of background `index` (0 to 3) from the Tile Size register.
    fn geometry(&self, index: usize) -> Geometry {
        let size = &self.ppu_registers.tile_size;
        let (tiles, wide, high) = match index {
            0 => (
                size.b1_size(),
                size.b1_tilemap_size_x(),
                size.b1_tilemap_size_y(),
            ),
            1 => (
                size.b2_size(),
                size.b2_tilemap_size_x(),
                size.b2_tilemap_size_y(),
            ),
            2 => (
                size.b3_size(),
                size.b3_tilemap_size_x(),
                size.b3_tilemap_size_y(),
            ),
            _ => (
                size.b4_size(),
                size.b4_tilemap_size_x(),
                size.b4_tilemap_size_y(),
            ),
        };
        Geometry::new(
            matches!(tiles, TileSize::SixteenBySixteen),
            matches!(wide, TilemapSize::Double),
            matches!(high, TilemapSize::Double),
        )
    }

    /// The tilemap entry of background `index` for plane group `group` of the line (counted from the
    /// first group drawn).
    fn fetch_entry(&self, index: usize, group: u32) -> TilemapEntry {
        let (scroll_x, scroll_y) = self.vram_fetch_register.scroll[index];
        let x = fetch::plane_x(scroll_x, group);
        let y = u32::from(self.line) + u32::from(scroll_y);
        let address = fetch::tilemap_entry_address(
            self.ppu_registers.tilemap_addr[index],
            self.geometry(index),
            x,
            y,
        );
        self.fetch_vram(address).into()
    }

    /// The four pixels of tile data for `entry`, in the order they are drawn: a horizontally flipped
    /// tile's word is read mirrored and its pixels reversed. A background with 2-bit tiles reads a word
    /// of eight pixels and gives the four of the half that `group` is in, each with its value 0 to 3.
    fn fetch_word(&mut self, index: usize, entry: TilemapEntry, group: u32) -> TileLine {
        let (scroll_x, scroll_y) = self.vram_fetch_register.scroll[index];
        let flip_horizontal = entry.flip_horizontal() == 1;
        let flip_vertical = entry.flip_vertical() == 1;
        let tiles = self.ppu_registers.tile_addr[index];
        let x = fetch::plane_x(scroll_x, group);
        let y = u32::from(self.line) + u32::from(scroll_y);
        let word = if self.ppu_registers.palette_config[index].two_bit_tiles() == 1 {
            let (address, half) = fetch::two_bit_word_address(
                tiles,
                self.geometry(index),
                entry.tile_index(),
                x,
                y,
                flip_horizontal,
                flip_vertical,
            );
            // One word covers eight pixels: the second group of four in it uses the word already read
            let key = (x / 8, u16::from(entry));
            let word = match self.vram_fetch_register.two_bit_words[index] {
                Some((column, tilemap_entry, word)) if (column, tilemap_entry) == key => word,
                _ => {
                    let word = self.fetch_vram(address);
                    self.vram_fetch_register.two_bit_words[index] = Some((key.0, key.1, word));
                    word
                }
            };
            fetch::expand_two_bit_half(word, half)
        } else {
            let address = fetch::tile_word_address(
                tiles,
                self.geometry(index),
                entry.tile_index(),
                x,
                y,
                flip_horizontal,
                flip_vertical,
            );
            self.fetch_vram(address)
        };
        TileLine::from(if flip_horizontal {
            fetch::mirror_word(word)
        } else {
            word
        })
    }

    /// The shape of isometric background `index` (0 or 1): 16 by 16 tiles, and the map size of the Tile
    /// Size register (SIRCADA manual, Mode 2: Restrictions).
    fn iso_geometry(&self, index: usize) -> Geometry {
        let map = self.geometry(index);
        iso::map_geometry(map.columns == 64, map.rows == 64)
    }

    /// One slot of Mode 2's fetch schedule, for plane group `group` of the line (counted from the first
    /// group drawn). Slots 0 to 3 are background 1 and 4 to 7 background 2, each reading the tilemap
    /// entry of cell A, the tile data word of tile A, and the same two for cell B if the group has one.
    /// The group is complete after the last of the four.
    ///
    /// A layer with 2-bit tiles reads a group of eight pixels for every second group of four, and leaves
    /// the slots of the others idle (Mode 2: Two-Bit Tiles).
    pub fn iso_slot(&mut self, slot: usize, group: u32) {
        // Mode 2 has two isometric backgrounds with four slots each. Mode 3 has one, background 3, in
        // the last four slots.
        let (layer, index) = if self.vram_fetch_register.mode == 2 {
            (0, 2)
        } else {
            (slot / 4, slot / 4)
        };
        let step = slot % 4;
        if step == 0 {
            self.start_iso_group(layer, index, group);
        }
        let state = self.vram_fetch_register.iso[layer];
        let cell = usize::from(step >= 2);
        if state.skip || cell >= usize::from(state.cell_count) {
            // A group with one cell leaves the slots of cell B idle: the status layer can use them
            self.status_slot(false);
            return;
        }
        if step.is_multiple_of(2) {
            let address = iso::entry_address(
                self.ppu_registers.tilemap_addr[index],
                self.iso_geometry(index),
                state.cells[cell],
            );
            self.vram_fetch_register.iso[layer].entries[cell] = self.fetch_vram(address);
        } else {
            let entry = TilemapEntry::from(state.entries[cell]);
            let tiles = self.ppu_registers.tile_addr[index];
            let address = if state.two_bit {
                iso::tile_address_2bit(tiles, entry.tile_index())
            } else {
                iso::tile_address(tiles, entry.tile_index())
            }
            .wrapping_add(state.word);
            self.vram_fetch_register.iso[layer].words[cell] = self.fetch_vram(address);
            self.vram_fetch_register.iso[layer].offsets[cell] = resolve_palette_addr(
                entry.palette_select(),
                self.ppu_registers.palette_config[index],
            );
        }
        if step == 3 || (step == 1 && state.cell_count == 1) {
            self.finish_iso_group(layer);
        }
    }

    /// Works out what the group of four pixels at plane group `group` of the line needs, at the first
    /// slot of its fetch. `layer` is where the isometric background is kept and `index` which background
    /// it is.
    fn start_iso_group(&mut self, layer: usize, index: usize, group: u32) {
        let geometry = self.iso_geometry(index);
        let (scroll_x, scroll_y) = self.vram_fetch_register.scroll[index];
        let two_bit = self.ppu_registers.palette_config[index].two_bit_tiles() == 1;
        let x = i32::try_from(fetch::plane_x(scroll_x, group)).unwrap_or(0);
        let y = i32::from(self.line) + i32::from(scroll_y);
        let layer = &mut self.vram_fetch_register.iso[layer];
        layer.two_bit = two_bit;
        layer.skip = false;
        layer.take_second = false;
        if !two_bit {
            let plan = iso::group_at(geometry, x, y);
            layer.cells = plan.cells;
            layer.cell_count = plan.cell_count;
            layer.pixel_cell[..4].copy_from_slice(&plan.pixel_cell);
            layer.word = plan.word;
            return;
        }
        let second_half = x & 4 != 0;
        if second_half && group != 0 {
            // The second half of the group of eight read at the group before: it is queued now
            let pixels = layer.pending.take().unwrap_or_default();
            layer.groups = [layer.groups[1], pixels];
            layer.skip = true;
            return;
        }
        // The line's first group can be the second half of a group of eight, which is then read whole
        let plan = iso::group8_at(geometry, x & !7, y);
        layer.cells = plan.cells;
        layer.cell_count = plan.cell_count;
        layer.pixel_cell = plan.pixel_cell;
        layer.word = plan.word;
        layer.take_second = second_half;
    }

    /// The tilemap entry of orthogonal background `index` for plane group `group`, into its window.
    ///
    /// The second group of four in a word of 2-bit tile data reads nothing: it uses the entry and the
    /// word read for the first, if there is such a word (the format can be changed between the two
    /// groups, and a line's first group has no first group before it). Otherwise it reads both.
    pub fn orthogonal_entry(&mut self, index: usize, group: u32) {
        let x = fetch::plane_x(self.vram_fetch_register.scroll[index].0, group);
        let two_bit = self.ppu_registers.palette_config[index].two_bit_tiles() == 1;
        let held = match self.vram_fetch_register.two_bit_words[index] {
            Some((column, entry, _)) if two_bit && x / 4 % 2 == 1 && column == x / 8 => {
                Some(TilemapEntry::from(entry))
            }
            _ => None,
        };
        let entry = held.unwrap_or_else(|| self.fetch_entry(index, group));
        let window = &mut self.vram_fetch_register.backgrounds[index];
        window.entries = [window.entries[1], entry];
    }

    /// The tile data word for the entry last read for orthogonal background `index`, into its window.
    pub fn orthogonal_word(&mut self, index: usize, group: u32) {
        let entry = self.vram_fetch_register.backgrounds[index].entries[1];
        let word = self.fetch_word(index, entry, group);
        let window = &mut self.vram_fetch_register.backgrounds[index];
        window.words = [window.words[1], word];
    }

    /// One slot of Mode 3's fetch schedule (SIRCADA manual, Mode 3: Fetch Schedule): slots 0 and 1 are
    /// background 1's tilemap entry and tile data word, 2 and 3 are background 2's, and 4 to 7 are the
    /// four of isometric background 3.
    pub fn mode_3_slot(&mut self, slot: usize, group: u32) {
        match slot {
            0 | 2 => self.orthogonal_entry(slot / 2, group),
            1 | 3 => self.orthogonal_word(slot / 2, group),
            _ => self.iso_slot(slot, group),
        }
    }

    /// Reads for the status layer if the queue has room, in a slot the isometric layers left idle. One read
    /// a call, but a group that needs no read (the second half of a word of 2-bit tiles) is queued too.
    ///
    /// Nothing is read in an idle slot when the layer is disabled, by the sample taken with the scroll.
    /// The reads that fill the queue come before that sample, so they are made whether it is or not
    /// (`prefetch`): the layer is then shown or not as the sample says.
    fn status_slot(&mut self, prefetch: bool) {
        if self.vram_fetch_register.mode != 1 || (!prefetch && self.vram_fetch_register.disabled[2])
        {
            return;
        }
        let palette_config = self.ppu_registers.palette_config[2];
        let two_bit = palette_config.two_bit_tiles() == 1;
        // The picture is not scrolled: tile row and the row in the tile are from the line
        let line = u32::from(self.line);
        let mut read = false;
        while self.vram_fetch_register.status.queue.len() < STATUS_QUEUE_DEPTH
            && self.vram_fetch_register.status.next_group < STATUS_GROUPS
        {
            let group = self.vram_fetch_register.status.next_group;
            let column = group / 2;
            let Some((_, entry)) = self
                .vram_fetch_register
                .status
                .entry
                .filter(|(at, _)| *at == column)
            else {
                if read {
                    return;
                }
                read = true;
                let address = self.ppu_registers.tilemap_addr[2]
                    .wrapping_add(u16::try_from(32 * ((line / 8) % 32) + column).unwrap_or(0));
                let entry = self.fetch_vram(address);
                let status = &mut self.vram_fetch_register.status;
                status.entry = Some((column, entry));
                status.word = None;
                continue;
            };
            let tile = TilemapEntry::from(entry);
            let tiles = self.ppu_registers.tile_addr[2];
            let row = (line % 8) as u16;
            let word = if two_bit {
                // One word of eight 2-bit pixels covers both groups of the tile's row
                let cached = self.vram_fetch_register.status.word;
                if let Some(word) = cached {
                    word
                } else {
                    if read {
                        return;
                    }
                    read = true;
                    let word = self.fetch_vram(
                        tiles
                            .wrapping_add(tile.tile_index().wrapping_mul(8))
                            .wrapping_add(row),
                    );
                    self.vram_fetch_register.status.word = Some(word);
                    word
                }
            } else {
                if read {
                    return;
                }
                read = true;
                self.fetch_vram(
                    tiles
                        .wrapping_add(tile.tile_index().wrapping_mul(16))
                        .wrapping_add(2 * row + (group % 2) as u16),
                )
            };
            let word = if two_bit {
                fetch::expand_two_bit_half(word, group % 2)
            } else {
                word
            };
            let offset = resolve_palette_addr(tile.palette_select(), palette_config);
            let line_word = TileLine::from(word);
            let pixels = [0, 1, 2, 3].map(|k| StatusPixel {
                value: pixel_of(line_word, k),
                palette_offset: offset,
                priority: tile.priority() == 1,
            });
            let status = &mut self.vram_fetch_register.status;
            status.queue.push_back((group, pixels));
            status.next_group += 1;
        }
    }

    /// The back porch reads that fill the status layer's queue: six cycles ending just before the scroll
    /// is sampled. The manual says only that this is in the back porch, before the first visible pixel.
    pub fn status_back_porch_slot(&mut self) {
        let end = self.line_preamble_clocks - SCROLL_SAMPLE_CLOCK_BEFORE_PICTURE;
        let start = end - 2 * STATUS_PREFETCH_CYCLES;
        if self.vram_fetch_register.mode != 1 || self.line_clock < start || self.line_clock >= end {
            return;
        }
        if self.line_clock == start {
            self.vram_fetch_register.status = StatusLayer::default();
        }
        self.status_slot(true);
    }

    /// The group of the status layer for screen group `group`, taken from the front of the queue: one the
    /// queue has not got in time is transparent, as is one that was fetched too late.
    pub fn take_status_group(&mut self, group: u32) {
        let status = &mut self.vram_fetch_register.status;
        while status.queue.front().is_some_and(|(at, _)| *at < group) {
            status.queue.pop_front();
        }
        status.pixels = match status.queue.front() {
            Some((at, pixels)) if *at == group => {
                let pixels = *pixels;
                status.queue.pop_front();
                pixels
            }
            _ => [StatusPixel::default(); 4],
        };
    }

    /// The back porch of a Mode 2 or Mode 3 line (SIRCADA manual, Mode 2: Per-Line Sequence): from the
    /// cycle the scroll is sampled, 16 cycles before the first visible pixel, each background reads its
    /// first group and then its second, one slot each cycle. In Mode 2 background 1 takes the first eight
    /// and background 2 the next eight. In Mode 3 the orthogonal backgrounds take four each, and the
    /// isometric one the last eight.
    pub fn iso_back_porch_slot(&mut self) {
        let start = self.line_preamble_clocks - SCROLL_SAMPLE_CLOCK_BEFORE_PICTURE;
        let mode = self.vram_fetch_register.mode;
        if !(1..=2).contains(&mode)
            || self.line_clock < start
            || self.line_clock >= self.line_preamble_clocks
        {
            return;
        }
        let cycle = usize::from((self.line_clock - start) / 2);
        if mode == 1 {
            self.iso_slot(cycle / 8 * 4 + cycle % 4, u32::from(cycle % 8 >= 4));
        } else if cycle < 8 {
            if cycle == 0 {
                self.vram_fetch_register.two_bit_words = [None; 4];
            }
            self.mode_3_slot(cycle / 4 * 2 + cycle % 2, u32::from(cycle % 4 >= 2));
        } else {
            self.iso_slot(4 + cycle % 4, u32::from(cycle % 8 >= 4));
        }
    }

    /// Puts the group just read into the layer's window: pixel `k` is nibble `k` of its cell's word, or
    /// for 2-bit tiles pixel `k` of eight, of which the first four are this group and the rest the next.
    fn finish_iso_group(&mut self, index: usize) {
        let layer = &mut self.vram_fetch_register.iso[index];
        let count = if layer.two_bit { 8 } else { 4 };
        let mut pixels = [IsoPixel::default(); 8];
        for (k, pixel) in (0u32..).zip(pixels.iter_mut()).take(count) {
            let cell = usize::from(layer.pixel_cell[k as usize]);
            let word = layer.words[cell];
            *pixel = IsoPixel {
                value: if layer.two_bit {
                    ((word >> (14 - 2 * k)) & 3) as u8
                } else {
                    ((word >> (12 - 4 * k)) & 0xF) as u8
                },
                palette_offset: layer.offsets[cell],
                shade: entry_shade(TilemapEntry::from(layer.entries[cell])),
            };
        }
        let first: [IsoPixel; 4] = [pixels[0], pixels[1], pixels[2], pixels[3]];
        let second: [IsoPixel; 4] = [pixels[4], pixels[5], pixels[6], pixels[7]];
        if layer.two_bit && layer.take_second {
            layer.groups = [layer.groups[1], second];
        } else {
            layer.groups = [layer.groups[1], first];
            layer.pending = layer.two_bit.then_some(second);
        }
    }

    /// The back porch of a line: the first two groups are fetched, with the scroll sampled earlier in
    /// the line, so that the first group can be drawn at once.
    pub fn start_line_fetch(&mut self) {
        if self.vram_fetch_register.mode != 0 {
            // Modes 2 and 3 read these in the back porch slots, one each cycle (see `iso_back_porch_slot`)
            return;
        }
        self.vram_fetch_register.two_bit_words = [None; 4];
        for index in 0..4 {
            let entries = [self.fetch_entry(index, 0), self.fetch_entry(index, 1)];
            let words = [
                self.fetch_word(index, entries[0], 0),
                self.fetch_word(index, entries[1], 1),
            ];
            self.vram_fetch_register.backgrounds[index] = BackgroundWindow { entries, words };
        }
    }
}
