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

mod fetch;
pub mod iso;
#[cfg(test)]
mod iso_demo;
#[cfg(test)]
mod lazy_tests;
mod sprite;
mod types;

use crate::fetch::Geometry;
use crate::sprite::{LineBuffer, Sprite, SpritePixel, SPRITES, SPRITES_PER_LINE};
use crate::types::{
    Backgrounds, PaletteRegister, PaletteSize, PpuPixel, PpuRegisters, TileLine, TileSize,
    TilemapEntry, TilemapSize, PIXEL_BUFFER_SIZE,
};
use frontend_base::{Frame, Frontend, HeadlessFrontend};
use log::info;
use peripheral_bus::clock::Region;
use peripheral_bus::device::InterruptLine;
use peripheral_bus::memory_mapped_device::MemoryMapped;
use peripheral_bus::{
    device::BusAssertions, device::Cycle, device::Device, memory_mapped_device::MemoryMappedDevice,
};
use std::any::Any;
use std::collections::VecDeque;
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
// 256 RGB words - fast access, at 0x6000..=0x60FF. The rest up to 0x6FFF is open bus.
const PALETTE_SIZE: usize = 256;
const PALETTE_OFFSET: u32 = 0x6000;
const PALETTE_END: u32 = 0x60FF;
// 128 sprites of two words, at 0x7000..=0x70FF. The rest up to 0x7FFF is open bus.
const SPRITE_TABLE_SIZE: usize = 256;
const SPRITE_TABLE_OFFSET: u32 = 0x7000;
const SPRITE_TABLE_END: u32 = 0x70FF;
// The picture is the same size on NTSC and PAL (SIRCADA manual, Timing): PAL has more lines in vertical
// blanking, not more in the picture. How the picture is stretched on a display is for the frontend.
pub const WIDTH_PIXELS: u16 = 256;
pub const HEIGHT_PIXELS: u16 = 224;

// The lines in a frame depend on the region (`Region::lines_per_frame`). This is the lines the TV
// can technically display, and the console will output less than this.

/// The colour of a pixel that is blanked.
const BLACK: u32 = 0;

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

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
enum RenderStateMachine {
    FrontPorch, // Sprites are scanned and fetched in the blanking intervals, not in the porch states
    // We have a budget of 4 x 4 = 16 master cycles = 8 ppu cycles to load a group of four pixels
    // Mode 1 uses all eight slots of a group: four tilemap entries then four words of tile data. Sprites
    // are fetched in the blanking intervals (SIRCADA manual, Mode 1: Fetch Schedule).
    FetchTilemapEntry(Backgrounds), // 4 ppu cycles (first cycle muxes all the data loaded from last render cycle)
    FetchTile(Backgrounds),         // 4 ppu cycles
    BackPorch,
}

/// What the renderer holds for one background: the tilemap entries and tile data words of two groups
/// of four pixels in a row, because a line that is not scrolled by a multiple of four shows the end of one
/// group and the start of the next in every group it draws (SIRCADA manual, Mode 3: Scrolling).
/// Index 0 is the earlier group.
#[derive(Debug, Default, Clone, Copy)]
struct BackgroundWindow {
    entries: [TilemapEntry; 2],
    words: [TileLine; 2],
}

/// One pixel of an isometric background: its value (0 is transparent), the palette offset it was fetched
/// with (the palette selection of its cell's tilemap entry and the palette configuration at the time of
/// the fetch) and how it is shaded.
#[derive(Debug, Default, Clone, Copy)]
struct IsoPixel {
    value: u8,
    palette_offset: u8,
    /// How the tile is shaded, from the flip bits of its tilemap entry (see [`entry_shade`]).
    shade: i8,
}

/// What the renderer holds for one isometric background (SIRCADA manual, Mode 2: Fetch Schedule): the
/// four pixels of two groups in a row, as for the orthogonal ones, and the fetches of the group being
/// read, which are four reads in four slots.
#[derive(Debug, Default, Clone, Copy)]
struct IsoLayer {
    /// Index 0 is the earlier group.
    groups: [[IsoPixel; 4]; 2],
    /// The cells and tile word of the group being fetched, and what has been read for it so far. A group
    /// is four pixels, or eight for 2-bit tiles.
    cells: [iso::Cell; 2],
    cell_count: u8,
    pixel_cell: [u8; 8],
    word: u16,
    entries: [u16; 2],
    words: [u16; 2],
    two_bit: bool,
    /// For 2-bit tiles, the group of eight read at the first of its two groups of four. The second
    /// group of four is queued at the next, which reads nothing.
    pending: Option<[IsoPixel; 4]>,
    /// This group needs no reads: its slots are idle.
    skip: bool,
    /// The group of eight was read for its second group of four only: the line's first group, when
    /// it is the second half of a group of eight.
    take_second: bool,
    /// The palette offset of each cell, worked out when its tile data word was read.
    offsets: [u8; 2],
}

/// One pixel of Mode 2's status layer: its value (0 is transparent), the palette offset it was fetched
/// with, and whether its tile has priority.
#[derive(Debug, Default, Clone, Copy)]
struct StatusPixel {
    value: u8,
    palette_offset: u8,
    priority: bool,
}

/// Mode 2's status layer, background 3 (SIRCADA manual, Mode 2: The Status Layer). It has no fetch slots
/// of its own: it reads in the slots the isometric layers leave idle, into a queue of groups that the
/// picture takes from the front, one a group.
#[derive(Debug, Default)]
struct StatusLayer {
    /// Groups of four pixels fetched ahead of the picture, with the screen group each is for.
    queue: VecDeque<(u32, [StatusPixel; 4])>,
    /// The next screen group to fetch.
    next_group: u32,
    /// The tile column and tilemap entry last read, and for 2-bit tiles the word read for it.
    entry: Option<(u32, u16)>,
    word: Option<u16>,
    /// The four pixels being drawn.
    pixels: [StatusPixel; 4],
}

/// Groups the status layer's queue holds: what the worst case needs.
const STATUS_QUEUE_DEPTH: usize = 4;
/// The status layer is 256 pixels across, so 64 groups.
const STATUS_GROUPS: u32 = 64;
/// Reads that fill the queue before the picture: two tilemap entries and four words of tile data.
const STATUS_PREFETCH_CYCLES: u16 = 6;

#[derive(Debug, Default)]
struct FetchRegisters {
    backgrounds: [BackgroundWindow; 4],
    /// Mode 2's backgrounds 1 and 2.
    iso: [IsoLayer; 2],
    /// Mode 2's status layer.
    status: StatusLayer,
    /// Each background's scroll, sampled once at the start of the line, as (x, y).
    scroll: [(u16, u16); 4],
    /// Each background's disable bit, sampled with the scroll (114 cycles into the line).
    disabled: [bool; 4],
    /// `MODE`, sampled at the first cycle of the line.
    mode: u8,
    /// `BRT`, sampled with the scroll (114 cycles into the line).
    brightness: u8,
    /// The word of 2-bit tile data last read for each background, with the plane position it covers
    /// (eight pixels) and the tilemap entry it was read for: the second group of four pixels in a word
    /// reuses it instead of reading it again (SIRCADA manual, Mode 1: Fetch Schedule).
    two_bit_words: [Option<(u32, u16, u16)>; 4],
}

/// An access to video memory in progress (SIRCADA manual, Memory Map, Access Rules). Whether it takes
/// effect is decided at its first cycle, so the beam moving on in the second does not change it.
#[derive(Debug, Clone, Copy)]
struct VramAccess {
    request: BusAssertions,
    takes_effect: bool,
}

/// The sprite pipeline (SIRCADA manual, Sprites: Drawing a Line). During the visible part of a line the
/// device scans the table for the sprites on the next; in the horizontal blanking interval after it, it
/// reads one word of tile data each cycle and paints it into the line buffer, which the next line is
/// then drawn from.
#[derive(Debug, Default)]
struct SpriteUnit {
    /// Table indices kept by the scan for the next line, in table order.
    scanned: Vec<u8>,
    /// Those being fetched, for the line `fetching_line`.
    fetching: Vec<u8>,
    fetching_line: u16,
    /// The next word to fetch: the position in `fetching`, and the word in its row.
    cursor: (usize, u32),
    fetch_active: bool,
    buffer: LineBuffer,
    /// `S1D` to `S3D` and `SHD` as they were when the registers were sampled, 114 cycles into the line
    /// (see [`SCROLL_SAMPLE_CLOCK`]): the scan and the paint that follow it in the same line use them,
    /// so a write after the sample first shows on the line after next.
    disabled: [bool; 3],
    shadows: bool,
}

#[derive(Debug)]
pub struct VideoDevice {
    /// Fixed when the device is made: it sets the timing and the output mode in `STATUS`.
    region: Region,
    // Video stuff
    buffer: Vec<u32>,

    frontend: Box<dyn Frontend>,
    /// The frontend has asked to stop (the window was closed): the simulation is ended at the next clock.
    quit_requested: bool,
    /// An access to video memory that has been taken and is waiting for its second cycle.
    vram_access: Option<VramAccess>,
    /// How many reads the renderer has made, for tests of when it reads.
    #[cfg(test)]
    vram_reads: std::cell::Cell<u32>,
    /// `GD` as it was at the first cycle of the line: a change to `CONFIG` takes effect at the start of
    /// the next line (SIRCADA manual, Base Configuration Register).
    graphics_disable_at_line_start: u8,

    // Native
    vram: Vec<u16>,
    palette: [PpuPixel; PALETTE_SIZE],
    sprite_table: [u16; SPRITE_TABLE_SIZE],
    sprites: SpriteUnit,
    ppu_registers: PpuRegisters,
    vram_fetch_register: FetchRegisters,
    /// The four pixels being drawn, as a palette entry and whether a shadow darkens it. The colour is
    /// looked up as each pixel is output, so a palette write is seen by the next pixel drawn.
    pixel_mux_buffer_register: [Shaded; PIXEL_BUFFER_SIZE as usize],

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
    /// The cycle the beam is at: every one before it has been run.
    synced_to: u64,
}

/// The palette entry of a background pixel of value `value`, if it is not transparent. The sum wraps to
/// the start of the palette (SIRCADA manual, Palette Select).
fn palette_entry(offset: u8, value: u8) -> Option<u8> {
    (value > 0).then(|| offset.wrapping_add(value))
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

/// The nibble of a word of tile data that is pixel `index` (0 is the leftmost) of its four.
fn pixel_of(word: TileLine, index: u32) -> u8 {
    match index {
        0 => word.pixel_1(),
        1 => word.pixel_2(),
        2 => word.pixel_3(),
        _ => word.pixel_4(),
    }
}

/// Combines the layers into four finished pixels for the group of four screen pixels that start at
/// column `x`, as a palette entry and how it is shaded. Each background shows pixels
/// `fine` to `fine + 3` of its two-group window, `fine` being its scroll modulo four.
///
/// The layers are taken front to back as S1, B1, S2, B2, S3, B3, B4, except that a pixel of a tile with
/// its priority bit set is in front of all those that have not, sprite layer 1 included (SIRCADA manual,
/// Mode 1: Priority and Compositing). A pixel of value 0 is transparent, and a disabled background is
/// all transparent. Background 4 is drawn in Mode 1 only. A shadow in a sprite layer darkens whatever is
/// behind that layer.
fn mux_group(
    fetch_registers: &FetchRegisters,
    ppu_registers: &PpuRegisters,
    sprites: &LineBuffer,
    x: u32,
) -> [Shaded; 4] {
    // Background 4 is drawn in Mode 1 only. Mode 2 draws the two isometric backgrounds, and background 3
    // as its status layer, which does not scroll.
    let isometric = fetch_registers.mode == 1;
    // Mode 3 has orthogonal backgrounds 1 and 2 over an isometric background 3
    let mode_3 = fetch_registers.mode == 2;
    let drawn = [
        !fetch_registers.disabled[0],
        !fetch_registers.disabled[1],
        !fetch_registers.disabled[2],
        !fetch_registers.disabled[3] && fetch_registers.mode == 0,
    ];
    let mut pixels = [(0, 0); 4];
    for (i, pixel) in (0u32..).zip(pixels.iter_mut()) {
        // Row 0 holds the pixels of tiles with priority, row 1 the others
        let mut entries: [[Option<Shaded>; 4]; 2] = [[None; 4]; 2];
        for (background, drawn) in drawn.iter().enumerate() {
            let window = &fetch_registers.backgrounds[background];
            let fine = u32::from(fetch_registers.scroll[background].0 % 4) + i;
            let half = (fine / 4) as usize;
            let entry = window.entries[half];
            if *drawn && isometric && background == 2 {
                let pixel = fetch_registers.status.pixels[i as usize];
                entries[usize::from(!pixel.priority)][2] =
                    palette_entry(pixel.palette_offset, pixel.value).map(|entry| (entry, 0));
            } else if *drawn && isometric {
                // The priority bit is ignored by the isometric backgrounds: every pixel is in row 1
                let pixel = fetch_registers.iso[background].groups[half][(fine % 4) as usize];
                entries[1][background] = palette_entry(pixel.palette_offset, pixel.value)
                    .map(|entry| (entry, pixel.shade));
            } else if *drawn && mode_3 && background == 2 {
                let pixel = fetch_registers.iso[0].groups[half][(fine % 4) as usize];
                entries[1][background] = palette_entry(pixel.palette_offset, pixel.value)
                    .map(|entry| (entry, pixel.shade));
            } else if *drawn {
                let offset = resolve_palette_addr(
                    entry.palette_select(),
                    ppu_registers.palette_config[background],
                );
                entries[usize::from(entry.priority() == 0)][background] =
                    palette_entry(offset, pixel_of(window.words[half], fine % 4))
                        .map(|entry| (entry, 0));
            }
        }
        *pixel = composite(&entries, sprites.get((x + i) as usize));
    }
    pixels
}

/// The first opaque layer at one pixel, front to back (see [`mux_group`]). A shadow in a sprite layer
/// darkens what is behind that layer: a tile that is darkened already is not darkened further, and a
/// lightened one is made normal.
fn composite(entries: &[[Option<Shaded>; 4]; 2], sprite: Option<SpritePixel>) -> Shaded {
    if let Some(shaded) = entries[0].iter().flatten().next() {
        return *shaded;
    }
    let mut shadow = 0;
    for (layer, background) in entries[1].iter().take(3).enumerate() {
        if let Some(sprite) = sprite.filter(|sprite| usize::from(sprite.layer) == layer) {
            if sprite.shadow {
                shadow = -1;
            } else {
                return (sprite.entry, 0);
            }
        }
        if let Some((entry, shade)) = background {
            return (*entry, (shade + shadow).clamp(-1, 1));
        }
    }
    let (entry, shade) = entries[1][3].unwrap_or((0, 0));
    (entry, (shade + shadow).clamp(-1, 1))
}

/// A palette entry and how it is shaded: -1 darkened, 0 as it is, 1 lightened.
type Shaded = (u8, i8);

/// What the flip bits of a tilemap entry mean to an isometric background, which cannot flip tiles: V
/// darkens the tile and H lightens it, and both together are normal (SIRCADA manual, Mode 2: Shading).
fn entry_shade(entry: TilemapEntry) -> i8 {
    match (entry.flip_vertical(), entry.flip_horizontal()) {
        (1, 0) => -1,
        (0, 1) => 1,
        _ => 0,
    }
}

/// A colour as shaded: darkening halves each channel, and lightening moves each halfway to 31 (the
/// distance is halved, rounding down).
fn shade_colour(colour: PpuPixel, shade: i8) -> PpuPixel {
    let lighten = |channel: u8| channel + ((31 - channel) >> 1);
    match shade {
        -1 => colour
            .with_r(colour.r() >> 1)
            .with_g(colour.g() >> 1)
            .with_b(colour.b() >> 1),
        1 => colour
            .with_r(lighten(colour.r()))
            .with_g(lighten(colour.g()))
            .with_b(lighten(colour.b())),
        _ => colour,
    }
}

/// Scales each channel by `(brightness + 1) / 16`, rounding down, so 15 leaves the colour as it is. It
/// is the last step, after the palette and the shading (SIRCADA manual, Base Configuration Register:
/// Brightness; the order and the rounding are proposed there, in sirc-manuals).
fn scale_brightness(colour: PpuPixel, brightness: u8) -> PpuPixel {
    let scale = |channel: u8| {
        u8::try_from(u16::from(channel) * (u16::from(brightness) + 1) / 16).unwrap_or(u8::MAX)
    };
    colour
        .with_r(scale(colour.r()))
        .with_g(scale(colour.g()))
        .with_b(scale(colour.b()))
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
        region,
        quit_requested: false,
        vram_access: None,
        #[cfg(test)]
        vram_reads: std::cell::Cell::new(0),
        graphics_disable_at_line_start: 1,
        buffer: vec![0; total_pixels as usize],
        frontend,
        vram: vec![0; VRAM_SIZE],
        palette: [PpuPixel::new(); PALETTE_SIZE],
        sprite_table: [0; SPRITE_TABLE_SIZE],
        sprites: SpriteUnit::default(),
        vram_fetch_register: FetchRegisters::default(),
        pixel_mux_buffer_register: [(0, 0); PIXEL_BUFFER_SIZE as usize],
        ppu_registers: PpuRegisters::new(region),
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
        synced_to: 0,
    }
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
    fn iso_slot(&mut self, slot: usize, group: u32) {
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
    fn orthogonal_entry(&mut self, index: usize, group: u32) {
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
    fn orthogonal_word(&mut self, index: usize, group: u32) {
        let entry = self.vram_fetch_register.backgrounds[index].entries[1];
        let word = self.fetch_word(index, entry, group);
        let window = &mut self.vram_fetch_register.backgrounds[index];
        window.words = [window.words[1], word];
    }

    /// One slot of Mode 3's fetch schedule (SIRCADA manual, Mode 3: Fetch Schedule): slots 0 and 1 are
    /// background 1's tilemap entry and tile data word, 2 and 3 are background 2's, and 4 to 7 are the
    /// four of isometric background 3.
    fn mode_3_slot(&mut self, slot: usize, group: u32) {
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
    fn status_back_porch_slot(&mut self) {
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
    fn take_status_group(&mut self, group: u32) {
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
    fn iso_back_porch_slot(&mut self) {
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

    /// The registers are sampled 228 master clocks (114 cycles) after the start of a line, so a
    /// scroll written after that takes effect on the next line (SIRCADA manual, Timing).
    fn sample_scroll(&mut self) {
        for index in 0..4 {
            self.vram_fetch_register.scroll[index] = (
                self.ppu_registers.scroll_x[index].scroll_amount(),
                self.ppu_registers.scroll_y[index].scroll_amount(),
            );
        }
        let config = &self.ppu_registers.base_config;
        self.vram_fetch_register.disabled = [
            config.b1_disable() == 1,
            config.b2_disable() == 1,
            config.b3_disable() == 1,
            config.b4_disable() == 1,
        ];
        self.sprites.disabled = [
            config.s1_disable() == 1,
            config.s2_disable() == 1,
            config.s3_disable() == 1,
        ];
        self.sprites.shadows = config.sprite_shadow_enable() == 1;
        self.vram_fetch_register.brightness = config.screen_brightness();
    }

    /// The back porch of a line: the first two groups are fetched, with the scroll sampled earlier in
    /// the line, so that the first group can be drawn at once.
    fn start_line_fetch(&mut self) {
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
    fn sprite_step(&mut self) {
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

    /// A read made by the renderer. Its address arithmetic wraps at 16 bits, and an address below the
    /// start of video memory gives zero: the renderer does not read the registers, the palette or the
    /// sprite table, and does not alias into video memory (SIRCADA manual, Memory Map).
    fn fetch_vram(&self, address: u16) -> u16 {
        #[cfg(test)]
        self.vram_reads.set(self.vram_reads.get() + 1);
        u32::from(address)
            .checked_sub(VRAM_OFFSET)
            .map_or(0, |offset| self.vram[offset as usize])
    }
}

/// Master clocks from the sampling of the scroll to the first visible pixel.
const SCROLL_SAMPLE_CLOCK_BEFORE_PICTURE: u16 = 32;

/// The master clock of a line at which the registers that shape the line's picture are sampled.
const SCROLL_SAMPLE_CLOCK: u16 = 228;

/// The bits of `LINE` that name a line (the others are reserved and read back as written).
const LINE_FIELD: u16 = 0x01FF;

impl VideoDevice {
    /// Video memory and the sprite table are the CPU's only in vertical blanking, or while the picture
    /// is turned off (`GD`), when the device makes no reads (SIRCADA manual, Access During Rendering).
    fn video_memory_is_open(&self) -> bool {
        self.line >= HEIGHT_PIXELS || self.graphics_disable_at_line_start == 1
    }

    /// The device's side of a bus access. Registers, the palette and the sprite table answer in the
    /// cycle they are asked; video memory takes two, with `BACK` in the second, whether or not the
    /// access takes effect. When the memory is not open a write is ignored and a read gives zero.
    fn access(&mut self, bus_assertions: BusAssertions, selected: bool) -> BusAssertions {
        let busy = BusAssertions {
            device_was_activated: true,
            ..BusAssertions::default()
        };
        if let Some(access) = self.vram_access {
            if bus_assertions.bus_acknowledge {
                // Another device answered: this one's request is abandoned
                self.vram_access = None;
                return BusAssertions::default();
            }
            self.vram_access = None;
            return self.finish(access.request, access.takes_effect);
        }
        if !(selected && bus_assertions.bus_access_strobe) {
            return BusAssertions::default();
        }
        let offset = bus_assertions.address & self.address_mask();
        match offset {
            VRAM_OFFSET..=0xFFFF => {
                self.vram_access = Some(VramAccess {
                    request: bus_assertions,
                    takes_effect: self.video_memory_is_open(),
                });
                busy
            }
            SPRITE_TABLE_OFFSET..=SPRITE_TABLE_END => {
                let takes_effect = self.video_memory_is_open();
                self.finish(bus_assertions, takes_effect)
            }
            _ => self.perform_bus_io(bus_assertions, selected),
        }
    }

    /// Completes an access with `BACK`. One that does not take effect reads zero and writes nothing.
    fn finish(&mut self, request: BusAssertions, takes_effect: bool) -> BusAssertions {
        if takes_effect {
            return self.perform_bus_io(request, true);
        }
        BusAssertions {
            data: 0,
            bus_acknowledge: true,
            device_was_activated: true,
            ..BusAssertions::default()
        }
    }

    /// What the beam does at the first cycle of a line, and the interrupt lines the device holds this
    /// cycle (SIRCADA manual, Timing, Interrupts).
    ///
    /// `VLINE` and `VBL` change at the first cycle of a line, vertical blanking starting at line 224. The
    /// vertical sync is a one-cycle pulse on the NMI at that cycle when `VIE` is set. The line-compare
    /// interrupt becomes pending at the first cycle of the line in `LINE` when `LIE` is set, and then
    /// holds IRQ4 until a write to `LINE` or a clear of `LIE` lets it go.
    fn beam_events(&mut self) -> u8 {
        let mut lines = 0;
        let registers = &mut self.ppu_registers;
        if self.line_clock == 0 {
            self.graphics_disable_at_line_start = registers.base_config.graphics_disable();
            self.vram_fetch_register.mode = registers.base_config.mode();
            registers.vertical_line = self.line;
            if self.line == 0 {
                registers.status.set_sprite_overflow(0);
            }
            let blanking = self.line >= HEIGHT_PIXELS;
            registers.status.set_vertical_blanking(u8::from(blanking));
            if self.line == HEIGHT_PIXELS && registers.interrupt_control.vertical_sync_enable() == 1
            {
                lines |= InterruptLine::Nmi.pin();
            }
            if registers.interrupt_control.line_interrupt_enable() == 1
                && registers.line_compare & LINE_FIELD == self.line
            {
                registers.status.set_line_interrupt_pending(1);
            }
        }
        if registers.status.line_interrupt_pending() == 1 {
            lines |= InterruptLine::Irq4.pin();
        }
        lines
    }
}

impl VideoDevice {
    /// Everything the chip does in a cycle before the bus is looked at. Returns the interrupt lines
    /// it holds.
    fn render_cycle(&mut self) -> u8 {
        let interrupt_assertion = self.beam_events();
        self.sprite_step();
        if self.line_clock == SCROLL_SAMPLE_CLOCK {
            self.sample_scroll();
        }
        // With the picture off (`GD`) the device makes no reads, so it fetches nothing for the line
        let blank = self.graphics_disable_at_line_start == 1;
        if !blank {
            self.status_back_porch_slot();
            self.iso_back_porch_slot();
        }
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

        // The group of four screen pixels a fetch slot is part of: 16 master clocks each. The first slot is
        // the cycle after the back porch ends, so a group's eight slots are the 2 to 16 clocks into it, and
        // the last of them must not be counted as the first of the next.
        let group = u32::from(pixel_clock.saturating_sub(2) / 16);

        match self.state {
            RenderStateMachine::FrontPorch => {
                // No drawing happens in the preamble. Sprites are fetched in the horizontal blanking interval
                // The tilemap fetch for the first groups starts in the back porch (`start_line_fetch`), two groups ahead of the picture
                if self.line_clock >= self.line_preamble_clocks {
                    self.state = RenderStateMachine::FetchTilemapEntry(Backgrounds::Bg1);
                }
            }
            RenderStateMachine::FetchTilemapEntry(background) => {
                let index = background.index();
                if !blank && background == Backgrounds::Bg1 {
                    if group == 0 {
                        // The back porch: fetch the first two groups
                        self.start_line_fetch();
                    }
                    if self.vram_fetch_register.mode == 1 {
                        self.take_status_group(group);
                    }
                    // First slot of a group: the data fetched in the groups before it is combined into
                    // the four pixels of this one (it is pipelined: they are shown from the buffer)
                    let pixels = mux_group(
                        &self.vram_fetch_register,
                        &self.ppu_registers,
                        &self.sprites.buffer,
                        group * 4,
                    );
                    self.pixel_mux_buffer_register = pixels;
                }
                // Two groups ahead of the one being drawn: the window keeps this and the group before
                match self.vram_fetch_register.mode {
                    _ if blank => {}
                    1 => self.iso_slot(index, group + 2),
                    2 => self.mode_3_slot(index, group + 2),
                    _ => self.orthogonal_entry(index, group + 2),
                }
                self.state = match background {
                    Backgrounds::Bg1 => RenderStateMachine::FetchTilemapEntry(Backgrounds::Bg2),
                    Backgrounds::Bg2 => RenderStateMachine::FetchTilemapEntry(Backgrounds::Bg3),
                    Backgrounds::Bg3 => RenderStateMachine::FetchTilemapEntry(Backgrounds::Bg4),
                    Backgrounds::Bg4 => RenderStateMachine::FetchTile(Backgrounds::Bg1),
                };
            }
            RenderStateMachine::FetchTile(background) => {
                let index = background.index();
                match self.vram_fetch_register.mode {
                    _ if blank => {}
                    1 => self.iso_slot(4 + index, group + 2),
                    2 => self.mode_3_slot(4 + index, group + 2),
                    _ => self.orthogonal_word(index, group + 2),
                }
                self.state = match background {
                    Backgrounds::Bg1 => RenderStateMachine::FetchTile(Backgrounds::Bg2),
                    Backgrounds::Bg2 => RenderStateMachine::FetchTile(Backgrounds::Bg3),
                    Backgrounds::Bg3 => RenderStateMachine::FetchTile(Backgrounds::Bg4),
                    Backgrounds::Bg4 => {
                        if self.line_clock >= self.line_preamble_clocks + self.line_visible_clocks {
                            // Line is done, finish displaying pixels
                            RenderStateMachine::BackPorch
                        } else {
                            // Output next pixel
                            RenderStateMachine::FetchTilemapEntry(Backgrounds::Bg1)
                        }
                    }
                };
            }
            RenderStateMachine::BackPorch => {
                // No pixels rendering, can do some preparation
                if self.line_clock == 0 {
                    self.state = RenderStateMachine::FrontPorch;
                }
            }
        }

        // Pixels are output for the first 224 lines of the frame; the rest is vertical blanking (SIRCADA
        // manual, Timing)
        if self.state != RenderStateMachine::BackPorch
            && self.state != RenderStateMachine::FrontPorch
            && self.line < HEIGHT_PIXELS
        {
            let x = pixel_clock / PIXEL_BUFFER_SIZE;
            let y = self.line * WIDTH_PIXELS;

            // Line 0 is always black, whatever the registers hold (SIRCADA manual, Timing, The First
            // Line), and so is a line drawn with the picture off (`GD`). Brightness scales the colour last.
            self.buffer[(x + y) as usize] = if self.line == 0 || blank {
                BLACK
            } else {
                let (entry, shade) =
                    self.pixel_mux_buffer_register[(x % PIXEL_BUFFER_SIZE) as usize];
                let shaded = shade_colour(self.palette[usize::from(entry)], shade);
                ppu_colour_to_rgb(scale_brightness(
                    shaded,
                    self.vram_fetch_register.brightness,
                ))
            };
        }

        interrupt_assertion
    }

    /// Moves the beam on, and at the end of a frame hands it to the frontend.
    fn advance_beam(&mut self) {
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
    }

    /// The first cycle from `now + 1` on which the beam does something that shows outside the chip.
    fn next_beam_event(&self, now: Cycle) -> Cycle {
        let line = u64::from(self.clocks_per_line / 2);
        let frame = line * u64::from(self.total_lines);
        // Where in the frame the beam is on cycle `now + 1`, and how long until it is at `at`.
        let next = u64::from(self.line) * line + u64::from(self.line_clock / 2);
        let until = |at: u64| (at + frame - next) % frame;

        // The first cycle of a frame says that one is complete, and in the cycle before it the frame
        // is handed to the frontend and the controls are read.
        let mut wait = until(0).min(until(frame - 1));
        let interrupts = &self.ppu_registers.interrupt_control;
        if interrupts.vertical_sync_enable() == 1 {
            wait = wait.min(until(u64::from(HEIGHT_PIXELS) * line));
        }
        let compare = self.ppu_registers.line_compare & LINE_FIELD;
        if interrupts.line_interrupt_enable() == 1 && compare < self.total_lines {
            wait = wait.min(until(u64::from(compare) * line));
        }
        Cycle(now.0 + 1 + wait)
    }
}

impl Device for VideoDevice {
    fn poll(&mut self, bus_assertions: BusAssertions, selected: bool) -> BusAssertions {
        self.synced_to += 1;
        // RSTO resets the chips on the bus. It reaches a mapped device through this flag, not through
        // `Device::reset`, which the bus does not call. A reset device does nothing else this cycle.
        if bus_assertions.reset_devices_on_bus {
            self.reset();
            return BusAssertions::default();
        }
        let interrupt_assertion = self.render_cycle();
        let start_of_frame = self.line_clock == 0 && self.line == 0;
        let bus_io = self.access(bus_assertions, selected);
        let assertions = BusAssertions {
            interrupt_assertion,
            frame_complete: start_of_frame,
            // A frontend that has asked to stop (the window was closed) ends the simulation.
            exit_simulation: bus_io.exit_simulation || self.quit_requested,
            ..bus_io
        };
        self.advance_beam();
        assertions
    }

    fn mapped_at(&mut self, now: Cycle) {
        self.synced_to = now.0;
    }

    // Nothing on the bus reaches the chip in these cycles, but the picture is still drawn in them.
    fn catch_up_to(&mut self, now: Cycle) {
        while self.synced_to < now.0 {
            let _ = self.render_cycle();
            self.advance_beam();
            self.synced_to += 1;
        }
    }

    /// An access waiting for its second cycle needs the next clock, and so does a request to quit,
    /// which is held until the simulation ends.
    fn next_event_cycle(&self, now: Cycle) -> Option<Cycle> {
        if self.vram_access.is_some() || self.quit_requested {
            return Some(now + 1);
        }
        Some(self.next_beam_event(now))
    }

    /// The line compare is a level. The vertical sync is a pulse, on a cycle that is an event.
    fn held_outputs(&self) -> BusAssertions {
        let mut held = BusAssertions::default();
        if self.ppu_registers.status.line_interrupt_pending() == 1 {
            held.interrupt_assertion = InterruptLine::Irq4.pin();
        }
        held
    }

    // A reset puts the registers back as they are at power on: blank, with every writable register
    // zero except CONFIG. The palette, video memory and sprite table are not touched, as the manual
    // leaves their contents undefined at reset. The beam starts again at the top of a frame.
    fn reset(&mut self) {
        self.vram_access = None;
        self.sprites = SpriteUnit::default();
        self.ppu_registers = PpuRegisters::new(self.region);
        self.graphics_disable_at_line_start = self.ppu_registers.base_config.graphics_disable();
        self.line_clock = 0;
        self.line = 0;
        self.state = RenderStateMachine::FrontPorch;
    }
    // The window must be looked after while the simulation is held at a breakpoint, or it cannot be
    // moved or closed.
    fn service_host(&mut self) -> bool {
        if self.frontend.service() {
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
            PALETTE_OFFSET..=PALETTE_END => {
                self.palette[(address - PALETTE_OFFSET) as usize].into()
            }
            // 128 sprites of two words
            SPRITE_TABLE_OFFSET..=SPRITE_TABLE_END => {
                self.sprite_table[(address - SPRITE_TABLE_OFFSET) as usize]
            }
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
            PALETTE_OFFSET..=PALETTE_END => {
                self.palette[(address - PALETTE_OFFSET) as usize] = PpuPixel::from(value);
            }
            SPRITE_TABLE_OFFSET..=SPRITE_TABLE_END => {
                self.sprite_table[(address - SPRITE_TABLE_OFFSET) as usize] = value;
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
mod tests;
