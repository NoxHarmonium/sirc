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
pub use crate::colour::unpack_rgb;
use crate::colour::{mux_group, ppu_colour_to_rgb, scale_brightness, shade_colour, Shaded};
use crate::sprite_unit::SpriteUnit;
use crate::types::{Backgrounds, PpuPixel, PpuRegisters, PIXEL_BUFFER_SIZE};
use frontend_base::{Frame, Frontend, HeadlessFrontend};
use log::info;
use peripheral_bus::clock::Region;
use peripheral_bus::device::InterruptLine;
use peripheral_bus::memory_mapped_device::MemoryMapped;
use peripheral_bus::{
    device::BusAssertions, device::Cycle, device::Device, memory_mapped_device::MemoryMappedDevice,
};
use std::any::Any;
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

/// Groups the status layer's queue holds: what the worst case needs.
const STATUS_QUEUE_DEPTH: usize = 4;
/// The status layer is 256 pixels across, so 64 groups.
const STATUS_GROUPS: u32 = 64;
/// Reads that fill the queue before the picture: two tilemap entries and four words of tile data.
const STATUS_PREFETCH_CYCLES: u16 = 6;

/// An access to video memory in progress (SIRCADA manual, Memory Map, Access Rules). Whether it takes
/// effect is decided at its first cycle, so the beam moving on in the second does not change it.
#[derive(Debug, Clone, Copy)]
struct VramAccess {
    request: BusAssertions,
    takes_effect: bool,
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
