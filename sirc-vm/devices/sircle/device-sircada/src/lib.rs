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

mod background;
mod beam;
mod bus;
mod colour;
mod fetch;
pub mod iso;
#[cfg(test)]
mod iso_demo;
#[cfg(test)]
mod lazy_tests;
mod sprite;
mod sprite_unit;
mod types;

use crate::background::FetchRegisters;
use crate::beam::RenderStateMachine;
use crate::bus::VramAccess;
pub use crate::colour::unpack_rgb;
use crate::colour::Shaded;
use crate::sprite_unit::SpriteUnit;
use crate::types::{PpuPixel, PpuRegisters, PIXEL_BUFFER_SIZE};
use frontend_base::{Frontend, HeadlessFrontend};
use log::info;
use peripheral_bus::clock::Region;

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

/// Groups the status layer's queue holds: what the worst case needs.
const STATUS_QUEUE_DEPTH: usize = 4;
/// The status layer is 256 pixels across, so 64 groups.
const STATUS_GROUPS: u32 = 64;
/// Reads that fill the queue before the picture: two tilemap entries and four words of tile data.
const STATUS_PREFETCH_CYCLES: u16 = 6;

/// Master clocks from the sampling of the scroll to the first visible pixel.
const SCROLL_SAMPLE_CLOCK_BEFORE_PICTURE: u16 = 32;

/// The master clock of a line at which the registers that shape the line's picture are sampled.
const SCROLL_SAMPLE_CLOCK: u16 = 228;

/// The bits of `LINE` that name a line (the others are reserved and read back as written).
const LINE_FIELD: u16 = 0x01FF;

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

#[cfg(test)]
mod tile_data;

#[cfg(test)]
mod tests;
