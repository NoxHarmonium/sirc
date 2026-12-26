//! The chip as the rest of the machine sees it: register and memory accesses, when video memory is
//! open, the reads the renderer makes of it, and the `Device` side of the lazy polling.

use crate::beam::RenderStateMachine;
use crate::sprite_unit::SpriteUnit;
use crate::types::{PpuPixel, PpuRegisters};
use crate::{
    VideoDevice, HEIGHT_PIXELS, PALETTE_END, PALETTE_OFFSET, SPRITE_TABLE_END, SPRITE_TABLE_OFFSET,
    VRAM_OFFSET,
};
use peripheral_bus::device::{BusAssertions, Cycle, Device, InterruptLine};
use peripheral_bus::memory_mapped_device::{MemoryMapped, MemoryMappedDevice};
use std::any::Any;

/// An access to video memory in progress (SIRCADA manual, Memory Map, Access Rules). Whether it takes
/// effect is decided at its first cycle, so the beam moving on in the second does not change it.
#[derive(Debug, Clone, Copy)]
pub struct VramAccess {
    request: BusAssertions,
    takes_effect: bool,
}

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

    /// A read made by the renderer. Its address arithmetic wraps at 16 bits, and an address below the
    /// start of video memory gives zero: the renderer does not read the registers, the palette or the
    /// sprite table, and does not alias into video memory (SIRCADA manual, Memory Map).
    #[must_use]
    pub fn fetch_vram(&self, address: u16) -> u16 {
        #[cfg(test)]
        self.vram_reads.set(self.vram_reads.get() + 1);
        u32::from(address)
            .checked_sub(VRAM_OFFSET)
            .map_or(0, |offset| self.vram[offset as usize])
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
