#![warn(clippy::all, clippy::pedantic, clippy::nursery)]
#![allow(
    // I don't like this rule
    clippy::module_name_repetitions,
    // Will tackle this at the next clean up
    clippy::too_many_lines,
    // Might be good practice but too much work for now
    clippy::missing_errors_doc,
    // Not stable yet - try again later
    clippy::missing_const_for_fn,
    // I have a lot of temporary panics for debugging that will probably be cleaned up
    clippy::missing_panics_doc
)]

mod types;

use crate::types::{PaletteRegister, PaletteSize, PpuPixel, PpuRegisters, PIXEL_BUFFER_SIZE};
use frontend::{Frame, Frontend, HeadlessFrontend};
use log::info;
use peripheral_bus::clock::Region;
use peripheral_bus::memory_mapped_device::MemoryMapped;
use peripheral_bus::{
    device::BusAssertions, device::Device, memory_mapped_device::MemoryMappedDevice,
};
use std::any::Any;
use types::{Backgrounds, PixelBuffer, TileLine, TilemapEntry};
// Some reference:
// https://www.raphnet.net/divers/retro_challenge_2019_03/qsnesdoc.html#Reg2115
// https://martin.hinner.info/vga/pal.html#:~:text=PAL%20details&text=CCIR%2FPAL%20standard%20video%20signal,Thus%20field%20rate%20is%2050.
// https://www.nesdev.org/wiki/NTSC_video
// https://forums.nesdev.org/viewtopic.php?f=12&t=14467&p=211380 -- sprite calculations in hardware
// https://retrocomputing.stackexchange.com/questions/30570/snes-sprites-are-they-rendered-using-shift-registers-or-with-a-line-buffer sprites again

// The first half of the video device segment is reserved for special registers, palette, etc.
// The second half of the video device segment (starting at 0x8000) is just multipurpose vram that
// can store tile data and tilemap data
// Half a segment = 64kw = 128kb = which is twice the SNES so plenty
const VRAM_SIZE: usize = 0x8000;
const VRAM_OFFSET: u32 = 0x8000;
// 256 RGB words - fast access
const PALETTE_SIZE: usize = 256;
// PAL can have a higher resolution, but to keep things simple,
// the renderer size can be static and PAL can have black bars
pub const WIDTH_PIXELS: u16 = 256;
pub const HEIGHT_PIXELS: u16 = 224;

// The lines in a frame depend on the region (`Region::lines_per_frame`). This is the lines the TV
// can technically display, and the console will output less than this.

pub const VSYNC_INTERRUPT: u8 = 0x1 << 3; // l4 - 1
fn pack_rgb(r: u8, g: u8, b: u8) -> u32 {
    (u32::from(r) << 16) | (u32::from(g) << 8) | u32::from(b)
}

#[must_use]
pub fn unpack_rgb(packed: u32) -> (u8, u8, u8) {
    let r = ((packed >> 16) & 0xFF) as u8;
    let g = ((packed >> 8) & 0xFF) as u8;
    let b = (packed & 0xFF) as u8;
    (r, g, b)
}

fn ppu_colour_to_rgb(ppu_colour: PpuPixel) -> u32 {
    // PPU pixels have 5 bit colour channels, so we need to scale them to 8 bit so they don't
    // look dark
    pack_rgb(
        ppu_colour.r() << 3,
        ppu_colour.g() << 3,
        ppu_colour.b() << 3,
    )
}

#[derive(Debug, Eq, PartialEq)]
enum RenderStateMachine {
    FrontPorch, // TODO: Load sprite data in front porch
    // We have a budget of 4 x 4 = 16 master cycles = 8 ppu cycles to load a group of four pixels
    FetchTilemapEntry(Backgrounds), // 3 ppu cycles (first cycle muxes all the data loaded from last render cycle)
    FetchTile(Backgrounds),         // 3 ppu cycles
    FetchSpriteTilemapEntry,        // 1 ppu cycle
    FetchSpriteTile,                // 1 ppu cycle
    BackPorch,
}

#[derive(Debug, Default)]
struct FetchRegisters {
    bg1_tilemap: TilemapEntry,
    bg2_tilemap: TilemapEntry,
    bg3_tilemap: TilemapEntry,
    bg1_tile: TileLine,
    bg2_tile: TileLine,
    bg3_tile: TileLine,
}

#[derive(Debug)]

pub struct VideoDevice {
    // Video stuff
    buffer: Vec<u32>,

    frontend: Box<dyn Frontend>,
    /// The frontend has asked to stop (the window was closed): the simulation is ended at the next clock.
    quit_requested: bool,

    // Native
    vram: Vec<u16>,
    palette: [PpuPixel; PALETTE_SIZE],
    ppu_registers: PpuRegisters,
    vram_fetch_register: FetchRegisters,
    pixel_mux_buffer_register: PixelBuffer,

    // Other
    pub frame_count: usize,
    pub line_clock: u16,
    pub line: u16,
    pub total_lines: u16,
    pub clocks_per_line: u16,
    pub clocks_per_pixel: u16,
    pub line_preamble_clocks: u16,
    pub line_postamble_clocks: u16,
    pub line_visible_clocks: u16,

    // Public
    pub vsync_frequency: f64,

    // Sim
    state: RenderStateMachine,
}

fn resolve_first_visible_pixel(pixel_values: [u8; 3], palette_offsets: [u8; 3]) -> u8 {
    for i in 0..=2 {
        if pixel_values[i] > 0 {
            return palette_offsets[i] + pixel_values[i];
        }
    }
    0
}

fn resolve_palette_addr(palette_select: u8, palette_register: PaletteRegister) -> u8 {
    let shift: u32 = match palette_register.palette_size() {
        PaletteSize::Four => 2,
        PaletteSize::Eight => 3,
        PaletteSize::Sixteen => 4,
        PaletteSize::ThirtyTwo => 5,
    };
    // Use shift to keep hardware simple - we shouldn't need to handle overflow when shifting
    // Max value is palette_select = 7 and palette_register.palette_size() = ThirtyTwo) which result
    // in 0b0000_0111 shifted left by 5 => 0b1110_0000 = 224 which is still in bounds.
    // We can overflow when adding the offset; in that case, the result will wrap, which is the
    // simplest way to do it in hardware.
    // assert_eq!(palette_select, 0, "palette_select: {} shift: {} palette_offset:{} result: {}", palette_select, shift, palette_register.palette_offset(), palette_select.unbounded_shl(shift).wrapping_add(palette_register.palette_offset()));
    palette_select
        .unbounded_shl(shift)
        .wrapping_add(palette_register.palette_offset())
}

#[allow(clippy::cast_possible_truncation)]
fn resolve_tile_line(
    fetch_registers: &FetchRegisters,
    ppu_registers: &PpuRegisters,
) -> (u8, u8, u8, u8) {
    // TODO: This will be efficient in hardware but not sure how well this code will optimise
    // Would be good to check since it will be in a hot loop
    let palette_offsets = [
        resolve_palette_addr(
            fetch_registers.bg3_tilemap.palette_select(),
            ppu_registers.b3_palette_config,
        ),
        resolve_palette_addr(
            fetch_registers.bg2_tilemap.palette_select(),
            ppu_registers.b2_palette_config,
        ),
        resolve_palette_addr(
            fetch_registers.bg1_tilemap.palette_select(),
            ppu_registers.b1_palette_config,
        ),
    ];
    let p1 = resolve_first_visible_pixel(
        [
            fetch_registers.bg3_tile.p1(),
            fetch_registers.bg2_tile.p1(),
            fetch_registers.bg1_tile.p1(),
        ],
        palette_offsets,
    );
    let p2 = resolve_first_visible_pixel(
        [
            fetch_registers.bg3_tile.p2(),
            fetch_registers.bg2_tile.p2(),
            fetch_registers.bg1_tile.p2(),
        ],
        palette_offsets,
    );
    let p3 = resolve_first_visible_pixel(
        [
            fetch_registers.bg3_tile.p3(),
            fetch_registers.bg2_tile.p3(),
            fetch_registers.bg1_tile.p3(),
        ],
        palette_offsets,
    );
    let p4 = resolve_first_visible_pixel(
        [
            fetch_registers.bg3_tile.p4(),
            fetch_registers.bg2_tile.p4(),
            fetch_registers.bg1_tile.p4(),
        ],
        palette_offsets,
    );
    (p1, p2, p3, p4)
}

/// A video device that draws nowhere. For benchmarks and tests that need the chip on the bus
/// without opening a window.
#[must_use]
pub fn new_headless_video_device(region: Region) -> VideoDevice {
    new_video_device(region, Box::new(HeadlessFrontend::new()))
}

/// A video device that hands each finished frame to `frontend`.
#[must_use]
pub fn new_video_device(region: Region, mut frontend: Box<dyn Frontend>) -> VideoDevice {
    // For reference - the SNES NTSC scanline timing is:
    // 12090 ns of preamble
    // 47616 ns of visible
    // 3720 ns of postamble
    // = 63426ns total which is the NTSC hsync time
    // https://www.nesdev.org/wiki/NTSC_video

    // These are specified in master clocks, but the PPU actually runs at half the master clock (each poll increments clock by two)
    let preamble_clocks = 260;
    let visible_clocks = 1024;
    let postamble_clocks = 80;
    let total_clocks_per_line = 260 + 1024 + 80;

    // Make sure total matches the SNES 1364 clocks per line reference we are using
    assert_eq!(1364, total_clocks_per_line);

    // This is fixed, everything else can change based on PAL/NTSC
    let clocks_per_line = preamble_clocks + visible_clocks + postamble_clocks;
    let total_lines = region.lines_per_frame();
    let vsync_frequency = region.frame_rate_hz();

    let total_pixels = WIDTH_PIXELS * HEIGHT_PIXELS;
    let clocks_per_pixel = visible_clocks / WIDTH_PIXELS;

    info!("
        preamble_clocks: {preamble_clocks} visible_clocks: {visible_clocks} postamble_clocks: {postamble_clocks}
        clocks_per_line: {clocks_per_line} vsync_frequency: {vsync_frequency} total_pixels: {total_pixels}
        clocks_per_pixel: {clocks_per_pixel}
    ");

    let visible_clock_into_width_remainder = (f64::from(visible_clocks) / f64::from(WIDTH_PIXELS))
        .fract()
        .abs();
    assert!(
        visible_clock_into_width_remainder < f64::EPSILON,
        "Only a round number of clocks per pixel is supported at this time"
    );

    frontend.set_frame_rate(vsync_frequency);

    VideoDevice {
        quit_requested: false,
        buffer: vec![0; total_pixels as usize],
        frontend,
        vram: vec![0; VRAM_SIZE],
        palette: [PpuPixel::new(); PALETTE_SIZE],
        vram_fetch_register: FetchRegisters::default(),
        pixel_mux_buffer_register: PixelBuffer::default(),
        ppu_registers: PpuRegisters::default(),
        frame_count: 0,
        line_clock: 0,
        line: 0,
        total_lines,
        clocks_per_line,
        clocks_per_pixel: visible_clocks / WIDTH_PIXELS,
        line_preamble_clocks: preamble_clocks,
        line_postamble_clocks: postamble_clocks,
        line_visible_clocks: visible_clocks,
        vsync_frequency,
        state: RenderStateMachine::FrontPorch,
    }
}

impl Device for VideoDevice {
    fn poll(&mut self, bus_assertions: BusAssertions, selected: bool) -> BusAssertions {
        // https://wiki.superfamicom.org/timing#detailed-renderer-timing-200
        // 1. In front porch, load data for 32 sprites
        // 2. Read BG data on the fly

        // We have ~5 master clocks per pixel? That isn't even one CPU clock?
        // We have to read three background tiles on the fly (the sprites have already been stored in internal registers during front porch)
        // We can read 16 bits at a time
        // It takes one CPU cycle to read from memory?

        //     VMDATAH     VMDATAL
        //     $4119       $4118
        //  15  bit  8   7  bit  0
        //   ---- ----   ---- ----
        //   VHPC CCTT   TTTT TTTT
        //   |||| ||||   |||| ||||
        //   |||| ||++---++++-++++- Tile index
        //   |||+-++--------------- Palette selection
        //   ||+------------------- Priority
        //   ++-------------------- Flip vertical (V) or horizontal (H)

        // Each tilemap entry is a 16-bit word in VRAM.
        // The whole tilemap is 32x32 - 8x8 tiles are default but can be 16x16
        // Each row is 32 tiles, left to right, and the 32 rows are top to bottom.
        // Tile index - 10 bits selecting one of 1024 tiles from VRAM relative to the base address
        // Palette selection - 0-7 selects one of up to 8 palettes from CGRAM, depending on the background mode.
        // Priority - tilemaps are separated into background (0) and foreground (1) layers which can allow sprites to appear between these layers. (Not sure if SIRC will implement this)
        // Flip - each tile can be flipped horizontally or vertically.

        // For 8 pixels (40 clocks)
        // Fetch BG1 tilemap entry
        // Fetch BG2 tilemap entry
        // Fetch BG3 tilemap entry
        // Fetch BG1 tile
        // Fetch BG2 tile
        // Fetch BG3 tile
        // Mux

        let pixel_clock: u16 = self.line_clock.saturating_sub(self.line_preamble_clocks);

        // Two things happening at once:
        // The PPU has four pixels (20 clocks) to read the tile data and mux it and latch it to the output buffer
        // The PPU is outputting each of the four pixels of the output buffer in a loop
        //

        let tilemap_size: u16 = 32; // 32x32 - TODO Support double tile maps
        let tile_size: u16 = 8; // 8x8 - TODO: Support 16x16 tiles (are the tilemaps the same size?, how can BGs with different tile sizes fit together?)
        let pixels_per_read = 4; // 4bpp - 16 bit data bus = 4 pixels with every read
        let read_cycles_per_tile_line = tile_size / pixels_per_read;
        let clocks_per_read_cycle = 16;
        let clocks_per_tile = clocks_per_read_cycle * read_cycles_per_tile_line; // 32 master clocks = 16 ppu clocks = 8 ppu clocks per four pixels * 2 (8 pixels per tile line)
        let tile_size_words = read_cycles_per_tile_line * tile_size;

        match &self.state {
            RenderStateMachine::FrontPorch => {
                // No drawing happens in the pre/postable TODO: (should load sprite data out of memory here) and cache it in registers
                // TODO: Also the tilemap fetching should start before the first pixel
                // TODO: The PPU  should get a head start accessing accessing 2-3 tiles ahead of the pixel output.
                if self.line_clock >= self.line_preamble_clocks {
                    self.state = RenderStateMachine::FetchTilemapEntry(Backgrounds::Bg1);
                }
            }
            RenderStateMachine::FetchTilemapEntry(background) => {
                let tilemap_x = pixel_clock / clocks_per_tile; // 32 ppu cycles per tile
                let tilemap_y = (self.line / tile_size) * tilemap_size; // 32 x 32 tile map
                let base_address = match background {
                    Backgrounds::Bg1 => self.ppu_registers.b1_tilemap_addr,
                    Backgrounds::Bg2 => self.ppu_registers.b2_tilemap_addr,
                    Backgrounds::Bg3 => self.ppu_registers.b3_tilemap_addr,
                };
                let tilemap_entry_address: u16 = base_address + tilemap_x + tilemap_y;
                let tilemap_data: TilemapEntry =
                    self.read_address(u32::from(tilemap_entry_address)).into();
                match background {
                    Backgrounds::Bg1 => {
                        if tilemap_x > 0 {
                            // First clock muxes the result from the last cycle (it is pipelined, needs an entire cycle to fill the buffer)
                            let (p1, p2, p3, p4) =
                                resolve_tile_line(&self.vram_fetch_register, &self.ppu_registers);
                            self.pixel_mux_buffer_register = PixelBuffer {
                                p1: self.palette[p1 as usize],
                                p2: self.palette[p2 as usize],
                                p3: self.palette[p3 as usize],
                                p4: self.palette[p4 as usize],
                            };
                        } else {
                            // Flush buffer so the last chunk of the line doesn't end up on the next line
                            // (We won't need this when is implemented properly and the fetch starts early)
                            self.pixel_mux_buffer_register = PixelBuffer::default();
                        }

                        self.vram_fetch_register.bg1_tilemap = tilemap_data;
                        self.state = RenderStateMachine::FetchTilemapEntry(Backgrounds::Bg2);
                    }
                    Backgrounds::Bg2 => {
                        self.vram_fetch_register.bg2_tilemap = tilemap_data;
                        self.state = RenderStateMachine::FetchTilemapEntry(Backgrounds::Bg3);
                    }
                    Backgrounds::Bg3 => {
                        self.vram_fetch_register.bg3_tilemap = tilemap_data;
                        self.state = RenderStateMachine::FetchTile(Backgrounds::Bg1);
                    }
                }
            }
            RenderStateMachine::FetchTile(background) => {
                let tile_address = match background {
                    // Yes the tilemaps are fetched twice redundantly and we should probably
                    // just fetch it once and do two tile fetches for the full 8 pixels but
                    // I'd have to increase the pixel buffers, so for now I'll leave this redundant fetch
                    Backgrounds::Bg1 => {
                        self.ppu_registers.b1_tile_addr
                            + self.vram_fetch_register.bg1_tilemap.tile_index() * tile_size_words
                    }
                    Backgrounds::Bg2 => {
                        self.ppu_registers.b2_tile_addr
                            + self.vram_fetch_register.bg2_tilemap.tile_index() * tile_size_words
                    }
                    Backgrounds::Bg3 => {
                        self.ppu_registers.b3_tile_addr
                            + self.vram_fetch_register.bg3_tilemap.tile_index() * tile_size_words
                    }
                };

                let tile_x = ((pixel_clock - 8) / (tile_size * 2)) % 2; // minus 8 for the cycles to load the tile maps
                let tile_y = (self.line % tile_size) * read_cycles_per_tile_line;
                let tile_data: TileLine = self
                    .read_address(u32::from(tile_address + tile_x + tile_y))
                    .into();
                match background {
                    Backgrounds::Bg1 => {
                        // TODO: Pixel offset per line (e.g. scrolling) (tiles are 8x8, we read one line at a time)
                        // TODO: We probably should read the full 8 pixels at once, which is two reads for the 32 bits
                        self.vram_fetch_register.bg1_tile = tile_data;
                        self.state = RenderStateMachine::FetchTile(Backgrounds::Bg2);
                    }
                    Backgrounds::Bg2 => {
                        self.vram_fetch_register.bg2_tile = tile_data;
                        self.state = RenderStateMachine::FetchTile(Backgrounds::Bg3);
                    }
                    Backgrounds::Bg3 => {
                        self.vram_fetch_register.bg3_tile = tile_data;
                        self.state = RenderStateMachine::FetchSpriteTilemapEntry;
                    }
                }
            }
            RenderStateMachine::FetchSpriteTilemapEntry => {
                // TODO: Sprites
                self.state = RenderStateMachine::FetchSpriteTile;
            }
            RenderStateMachine::FetchSpriteTile => {
                // TODO: Sprites
                if self.line_clock >= self.line_preamble_clocks + self.line_visible_clocks {
                    // Line is done, finish displaying pixels
                    self.state = RenderStateMachine::BackPorch;
                } else {
                    // Output next pixel
                    self.state = RenderStateMachine::FetchTilemapEntry(Backgrounds::Bg1);
                }
            }
            RenderStateMachine::BackPorch => {
                // No pixels rendering, can do some preparation
                if self.line_clock == 0 {
                    self.state = RenderStateMachine::FrontPorch;
                }
            }
        }

        // Pixels are only output for 224 lines
        // TODO: This should probably be in the middle of the lines, not at the end
        // E.g. (black bars below and above) but should check
        if self.state != RenderStateMachine::BackPorch
            && self.state != RenderStateMachine::FrontPorch
            && self.line < HEIGHT_PIXELS
        {
            let x = pixel_clock / PIXEL_BUFFER_SIZE;
            let y = self.line * WIDTH_PIXELS;

            self.buffer[(x + y) as usize] =
                ppu_colour_to_rgb(self.pixel_mux_buffer_register[(x % PIXEL_BUFFER_SIZE) as u8]);
        }

        let start_of_frame = self.line_clock == 0 && self.line == 0;
        let bus_io = self.perform_bus_io(bus_assertions, selected);
        let assertions = BusAssertions {
            interrupt_assertion: if start_of_frame { VSYNC_INTERRUPT } else { 0x0 },
            frame_complete: start_of_frame,
            // A frontend that has asked to stop (the window was closed) ends the simulation.
            exit_simulation: bus_io.exit_simulation || self.quit_requested,
            ..bus_io
        };

        // PPU runs at half the master clock rate
        self.line_clock += 2;
        if self.line_clock >= self.clocks_per_line {
            self.line_clock = 0;
            self.line += 1;
        }

        if self.line >= self.total_lines {
            self.frame_count += 1;
            self.line = 0;
            if self.frontend.is_open() {
                // We unwrap here as we want this code to exit if it fails. Real applications may want to handle this in a different way
                self.frontend
                    .present_frame(
                        Frame::new(&self.buffer, WIDTH_PIXELS as usize, HEIGHT_PIXELS as usize)
                            .unwrap(),
                    )
                    .unwrap();
            }
            // The one place the frontend is asked what the host wants. It is asked even when it is no
            // longer showing frames, as that is how a closed window is noticed.
            if self.frontend.poll_input().quit_requested {
                self.quit_requested = true;
            }
        }

        assertions
    }
    // The window must be looked after while the simulation is held at a breakpoint, or it cannot be
    // moved or closed.
    fn service_host(&mut self) -> bool {
        if self.frontend.poll_input().quit_requested {
            self.quit_requested = true;
        }
        self.quit_requested
    }
    fn as_any(&mut self) -> &mut dyn Any {
        self
    }
}

impl MemoryMapped for VideoDevice {
    fn read_address(&self, address: u32) -> u16 {
        match address {
            // First FF addresses are control registers
            0x0000..=0x00FF => self.ppu_registers.read_address(address),
            // 256 palette entries (CGRAM, fast access)
            0x6000..=0x6100 => self.palette[(address - 0x6000) as usize].into(),
            // After that range
            VRAM_OFFSET..=0xFFFF => self.vram[(address - VRAM_OFFSET) as usize],
            // Else - open bus
            _ => 0x0, // Not sure how real hardware will work. Could be garbage?
        }
    }

    #[allow(clippy::cast_possible_truncation)]
    fn write_address(&mut self, address: u32, value: u16) {
        match address {
            // First FF addresses are control registers
            0x0000..=0x00FF => {
                self.ppu_registers.write_address(address, value);
            }
            0x6000..=0x6100 => {
                self.palette[(address - 0x6000) as usize] = PpuPixel::from(value);
            }
            // After that range
            VRAM_OFFSET..=0xFFFF => self.vram[(address - VRAM_OFFSET) as usize] = value,
            // Else - open bus
            _ => {}
        }
    }
}

impl MemoryMappedDevice for VideoDevice {}

#[cfg(test)]
mod tile_data;

#[cfg(test)]
mod tests {
    use crate::tile_data::{DIGIT_TILES, PALETTE_1, PALETTE_2, TEST_PATTERNS, TEST_TILEMAP};
    use crate::types::{Backgrounds, PaletteRegister, PaletteSize, TileLine, TilemapEntry};
    use crate::{new_headless_video_device, VSYNC_INTERRUPT};
    use crate::{
        new_video_device, unpack_rgb, RenderStateMachine, VideoDevice, HEIGHT_PIXELS, WIDTH_PIXELS,
    };
    use frontend::{Frame, Frontend};
    use image::ImageFormat;
    use oxipng::{optimize_from_memory, Options, StripChunks};
    use peripheral_bus::clock::{Region, CYCLES_PER_LINE};
    use peripheral_bus::device::{BusAssertions, Device};
    use std::io::Cursor;

    // Assume orig_digit_tiles: [[u16; 64]; 10] where each u16 is a palette index (0..15)
    // THIS IS SUCH A HACK, need to restructure the constant data to match what we need
    fn convert_digit_tiles(orig_digit_tiles: &[[u8; 64]; 10]) -> [[TileLine; 16]; 10] {
        let mut result = [[TileLine::new(); 16]; 10];

        for (digit_idx, tile) in orig_digit_tiles.iter().enumerate() {
            // 2x8 = 16
            #[allow(clippy::needless_range_loop)]
            for i in 0..16 {
                // Each line in output: 4 pixels per TileLine, so two TileLines per row
                let base = i * 4;
                let px0 = tile[base];
                let px1 = tile[base + 1];
                let px2 = tile[base + 2];
                let px3 = tile[base + 3];
                let tl = TileLine::new()
                    .with_p1(px0)
                    .with_p2(px1)
                    .with_p3(px2)
                    .with_p4(px3);
                result[digit_idx][i] = tl;
            }
        }
        result
    }

    fn copy_palettes_to_vram(video_device: &mut VideoDevice) {
        video_device.palette[0x0..0x10].copy_from_slice(PALETTE_1.as_slice());
        video_device.palette[0x10..0x20].copy_from_slice(PALETTE_2.as_slice());
    }

    fn copy_tiles_to_vram(video_device: &mut VideoDevice) {
        let all_tiles = [DIGIT_TILES, TEST_PATTERNS];
        for (tile_set_idx, tile_set) in all_tiles.iter().enumerate() {
            for (digit_idx, tile) in convert_digit_tiles(tile_set).iter().enumerate() {
                let tile_offset = (tile_set_idx * 10) + digit_idx;
                let tile_as_u16: [u16; 16] = tile
                    .iter()
                    .map(|t| u16::from(*t))
                    .collect::<Vec<u16>>()
                    .try_into()
                    .unwrap();
                // vram is mapped to 0x8000, so 0x1000 will actually be 0x9000 when read by CPU
                video_device.vram[0x1000 + tile_offset * 16..0x1000 + ((tile_offset + 1) * 16)]
                    .copy_from_slice(tile_as_u16.as_slice());
                video_device.vram[0x2000 + tile_offset * 16..0x2000 + ((tile_offset + 1) * 16)]
                    .copy_from_slice(tile_as_u16.as_slice());
                video_device.vram[0x3000 + tile_offset * 16..0x3000 + ((tile_offset + 1) * 16)]
                    .copy_from_slice(tile_as_u16.as_slice());
            }
        }
    }

    fn copy_tilemaps_to_vram(video_device: &mut VideoDevice) {
        // vram is mapped to 0x8000, so 0x0100 will actually be 0x8100 when read by CPU
        video_device.vram[0x0100..0x0500].copy_from_slice(TEST_TILEMAP.as_slice());
        video_device.vram[0x0500..0x0900].copy_from_slice(TEST_TILEMAP.as_slice());
        video_device.vram[0x0900..0x0D00].copy_from_slice(TEST_TILEMAP.as_slice());
    }

    #[test]
    fn test_parsing_tilemap() {
        let tilemap_bytes = [0x87, 0xFF];
        let tilemap_from_hex: u16 = u16::from_be_bytes([0x87, 0xFF]);
        let tilemap_from_constructor = TilemapEntry::new()
            .with_flip_vertical(1)
            .with_flip_horizontal(0)
            .with_priority(0)
            .with_palette_select(1)
            .with_tile_index(0x3FF);

        let x: u16 = tilemap_from_constructor.into();
        assert_eq!(tilemap_from_hex, x);
        assert_eq!(tilemap_bytes, x.to_be_bytes());
    }

    #[test]
    fn test_parsing_tile() {
        let tile_hex = [0x12, 0x34];
        let tile: TileLine = u16::from_be_bytes(tile_hex).into();
        assert_eq!(tile.p1(), 1);
        assert_eq!(tile.p2(), 2);
        assert_eq!(tile.p3(), 3);
        assert_eq!(tile.p4(), 4);
    }

    #[test]
    fn the_frame_follows_the_region() {
        let ntsc = new_headless_video_device(Region::Ntsc);
        let pal = new_headless_video_device(Region::Pal);
        assert_eq!((ntsc.total_lines, pal.total_lines), (262, 312));
        assert!((ntsc.vsync_frequency - 60.10).abs() < 0.005);
        assert!((pal.vsync_frequency - 50.01).abs() < 0.005);
    }

    #[test]
    fn a_line_is_682_polls_and_a_frame_is_the_regions_cycles_per_frame() {
        // One poll is one CLKI cycle (system manual, Clocks and Timing Between the Chips).
        for region in [Region::Ntsc, Region::Pal] {
            let frame = region.cycles_per_frame();
            let mut video_device = new_headless_video_device(region);
            let mut line = video_device.line;
            let mut line_changes = vec![];
            let mut frame_starts = vec![];
            // Two frames and a bit: the start of a frame is the vertical sync pulse.
            for poll in 0..frame * 2 + 10 {
                let assertions = video_device.poll(BusAssertions::default(), false);
                if assertions.interrupt_assertion & VSYNC_INTERRUPT != 0 {
                    frame_starts.push(poll);
                }
                if video_device.line != line {
                    line = video_device.line;
                    line_changes.push(poll);
                }
            }
            assert_eq!(frame_starts, vec![0, frame, frame * 2], "{region}: frame");
            // Every line, the wrap to the next frame included, is the same length.
            for pair in line_changes.windows(2) {
                assert_eq!(pair[1] - pair[0], CYCLES_PER_LINE, "{region}: line");
            }
            assert_eq!(
                line_changes.len(),
                usize::from(region.lines_per_frame()) * 2,
                "{region}: lines in two frames"
            );
        }
    }

    /// A frontend that writes down what it is asked, where the test can see it.
    #[derive(Debug, Default)]
    struct Seen {
        frames: Vec<(usize, usize, usize)>,
        frame_rate_hz: Option<f64>,
    }

    #[derive(Debug)]
    struct Recorder {
        seen: std::rc::Rc<std::cell::RefCell<Seen>>,
        open: bool,
        quit: bool,
    }

    impl Frontend for Recorder {
        fn present_frame(&mut self, frame: Frame<'_>) -> Result<(), frontend::FrontendError> {
            self.seen.borrow_mut().frames.push((
                frame.width(),
                frame.height(),
                frame.pixels().len(),
            ));
            Ok(())
        }
        fn push_audio(&mut self, _: &[frontend::StereoSample]) {}
        fn poll_input(&mut self) -> frontend::InputState {
            frontend::InputState {
                quit_requested: self.quit,
            }
        }
        fn is_open(&self) -> bool {
            self.open
        }
        fn set_frame_rate(&mut self, frame_rate_hz: f64) {
            self.seen.borrow_mut().frame_rate_hz = Some(frame_rate_hz);
        }
    }

    fn polls_with_a_frontend(open: bool, frames: u32) -> Seen {
        let seen = std::rc::Rc::new(std::cell::RefCell::new(Seen::default()));
        let mut video_device = new_video_device(
            Region::Ntsc,
            Box::new(Recorder {
                seen: seen.clone(),
                open,
                quit: false,
            }),
        );
        for _ in 0..Region::Ntsc.cycles_per_frame() * frames + 10 {
            video_device.poll(BusAssertions::default(), false);
        }
        drop(video_device);
        std::rc::Rc::try_unwrap(seen).unwrap().into_inner()
    }

    #[test]
    fn each_frame_is_handed_to_the_frontend_once_at_the_screen_size() {
        let seen = polls_with_a_frontend(true, 3);
        let size = usize::from(WIDTH_PIXELS) * usize::from(HEIGHT_PIXELS);
        assert_eq!(
            seen.frames,
            vec![(usize::from(WIDTH_PIXELS), usize::from(HEIGHT_PIXELS), size); 3]
        );
        // The frontend is told the rate the chip runs at (the NTSC field rate, 60 a second).
        assert_eq!(seen.frame_rate_hz, Some(Region::Ntsc.frame_rate_hz()));
    }

    /// The clock, counted from 1, at which the device first asks for the simulation to end, if ever.
    fn first_exit_clock(quit: bool, frames: u32) -> Option<u32> {
        let seen = std::rc::Rc::new(std::cell::RefCell::new(Seen::default()));
        let mut video_device = new_video_device(
            Region::Ntsc,
            Box::new(Recorder {
                seen,
                open: !quit,
                quit,
            }),
        );
        (1..=Region::Ntsc.cycles_per_frame() * frames + 10).find(|_| {
            video_device
                .poll(BusAssertions::default(), false)
                .exit_simulation
        })
    }

    #[test]
    fn a_frontend_that_asks_to_quit_ends_the_simulation_when_the_frame_ends() {
        // Not before the end of the first frame, and then at the very next clock.
        let clock = first_exit_clock(true, 3).expect("the quit was never passed on");
        assert!(
            clock > Region::Ntsc.cycles_per_frame() / 2,
            "ended at clock {clock}, before the frame was over"
        );
        assert!(
            clock <= Region::Ntsc.cycles_per_frame() + 2,
            "ended at clock {clock}, later than the first frame"
        );
    }

    #[test]
    fn the_window_is_looked_after_by_the_host_servicing_call_and_a_quit_is_reported() {
        for quit in [false, true] {
            let seen = std::rc::Rc::new(std::cell::RefCell::new(Seen::default()));
            let mut video_device = new_video_device(
                Region::Ntsc,
                Box::new(Recorder {
                    seen,
                    open: true,
                    quit,
                }),
            );
            assert_eq!(video_device.service_host(), quit);
        }
    }

    #[test]
    fn a_frontend_that_does_not_ask_to_quit_leaves_the_simulation_running() {
        assert_eq!(first_exit_clock(false, 3), None);
    }

    #[test]
    fn a_frontend_that_has_closed_is_shown_nothing() {
        assert_eq!(polls_with_a_frontend(false, 2).frames, vec![]);
    }

    #[test]
    fn test_video_line_timing() {
        let mut video_device = new_headless_video_device(Region::Ntsc);

        copy_palettes_to_vram(&mut video_device);
        copy_tiles_to_vram(&mut video_device);
        copy_tilemaps_to_vram(&mut video_device);

        video_device.ppu_registers.b1_tilemap_addr = 0x8100;
        video_device.ppu_registers.b2_tilemap_addr = 0x8500;
        video_device.ppu_registers.b3_tilemap_addr = 0x8900;
        video_device.ppu_registers.b1_tile_addr = 0x9000;
        video_device.ppu_registers.b2_tile_addr = 0xA000;
        video_device.ppu_registers.b3_tile_addr = 0xB000;
        video_device.ppu_registers.b1_palette_config = PaletteRegister::new()
            .with_palette_size(PaletteSize::Sixteen)
            .with_palette_offset(0);
        video_device.ppu_registers.b2_palette_config = PaletteRegister::new()
            .with_palette_size(PaletteSize::Sixteen)
            .with_palette_offset(0);
        video_device.ppu_registers.b3_palette_config = PaletteRegister::new()
            .with_palette_size(PaletteSize::Sixteen)
            .with_palette_offset(0);

        for line in 0..Region::Ntsc.lines_per_frame() {
            // Clocks are divided by two to turn master clocks into PPU clocks
            for clock in 0..video_device.line_preamble_clocks / 2 {
                let assertions = video_device.poll(BusAssertions::default(), true);
                assert_eq!(
                    assertions.interrupt_assertion,
                    if line == 0 && clock == 0 {
                        0x1 << 3
                    } else {
                        0x0
                    }
                );
                // The VM paces itself to the display on this, not on the interrupt line.
                assert_eq!(assertions.frame_complete, line == 0 && clock == 0);
                assert_eq!(video_device.state, RenderStateMachine::FrontPorch);
            }
            for clock in 0..video_device.line_visible_clocks / 2 {
                let assertions = video_device.poll(BusAssertions::default(), true);
                assert_eq!(0x0, assertions.interrupt_assertion);
                let seq = clock % 8;
                let expected_state = match seq {
                    // Two ppu/frame clocks for every call to poll() because the ppu runs at half the master clock rate
                    // A pixel is output every 4 ppu clocks so 4 pixels every 16 clock cycle
                    // So we have 16 ppu clocks to mux four pixels
                    // A tile covers 8 pixels (in 8x8 mode) so
                    0 => RenderStateMachine::FetchTilemapEntry(Backgrounds::Bg1), // Tilemap x incremented every 32 ppu/frame clocks
                    1 => RenderStateMachine::FetchTilemapEntry(Backgrounds::Bg2),
                    2 => RenderStateMachine::FetchTilemapEntry(Backgrounds::Bg3),
                    3 => RenderStateMachine::FetchTile(Backgrounds::Bg1),
                    4 => RenderStateMachine::FetchTile(Backgrounds::Bg2),
                    5 => RenderStateMachine::FetchTile(Backgrounds::Bg3),
                    6 => RenderStateMachine::FetchSpriteTilemapEntry,
                    7 => RenderStateMachine::FetchSpriteTile,
                    _ => panic!("seq out of range"),
                };
                assert_eq!(expected_state, video_device.state);
            }
            for _ in 0..video_device.line_postamble_clocks / 2 {
                let assertions = video_device.poll(BusAssertions::default(), true);
                assert_eq!(0x0, assertions.interrupt_assertion);
                assert_eq!(RenderStateMachine::BackPorch, video_device.state);
            }
        }

        let mut imgbuf = image::ImageBuffer::new(u32::from(WIDTH_PIXELS), u32::from(HEIGHT_PIXELS));
        for (x, y, pixel) in imgbuf.enumerate_pixels_mut() {
            let packed_pixel = video_device.buffer[(x + y * u32::from(WIDTH_PIXELS)) as usize];
            *pixel = image::Rgb::from(<[u8; 3]>::from(unpack_rgb(packed_pixel)));
        }

        let mut png_buffer = Cursor::new(Vec::new());
        imgbuf
            .write_to(&mut png_buffer, ImageFormat::Png)
            .expect("Failed to write PNG data to buffer");

        let result = optimize_from_memory(
            png_buffer.into_inner().as_slice(),
            &Options {
                // Strip metadata (e.g. create/update date) that causes the snapshot tests to fail
                strip: StripChunks::All,
                force: true,
                ..Options::default()
            },
        )
        .expect("Failed to optimize PNG");
        insta::assert_binary_snapshot!("last_frame.png", result);
    }
}
