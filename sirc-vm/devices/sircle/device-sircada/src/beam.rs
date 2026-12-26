//! The beam: what the chip does in each cycle of a line and a frame, whether or not the bus is looking.

use crate::colour::{mux_group, ppu_colour_to_rgb, scale_brightness, shade_colour};
use crate::types::{Backgrounds, PIXEL_BUFFER_SIZE};
use crate::{VideoDevice, BLACK, HEIGHT_PIXELS, LINE_FIELD, SCROLL_SAMPLE_CLOCK, WIDTH_PIXELS};
use frontend_base::Frame;
use peripheral_bus::device::{Cycle, InterruptLine};

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum RenderStateMachine {
    FrontPorch, // Sprites are scanned and fetched in the blanking intervals, not in the porch states
    // We have a budget of 4 x 4 = 16 master cycles = 8 ppu cycles to load a group of four pixels
    // Mode 1 uses all eight slots of a group: four tilemap entries then four words of tile data. Sprites
    // are fetched in the blanking intervals (SIRCADA manual, Mode 1: Fetch Schedule).
    FetchTilemapEntry(Backgrounds), // 4 ppu cycles (first cycle muxes all the data loaded from last render cycle)
    FetchTile(Backgrounds),         // 4 ppu cycles
    BackPorch,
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

    /// Everything the chip does in a cycle before the bus is looked at. Returns the interrupt lines
    /// it holds.
    pub fn render_cycle(&mut self) -> u8 {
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
    pub fn advance_beam(&mut self) {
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
    #[must_use]
    pub fn next_beam_event(&self, now: Cycle) -> Cycle {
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
