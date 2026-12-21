use std::{any::Any, mem::take};

use log::debug;
use peripheral_bus::memory_mapped_device::MemoryMapped;
use peripheral_bus::{
    device::BusAssertions, device::Cycle, device::Device, device::InterruptLine,
    memory_mapped_device::MemoryMappedDevice,
};

/// Word offset of the simulator-only exit register.
pub const EXIT_SIMULATION_REGISTER: u32 = 0x7;
/// Store this value to request termination; it is not a host exit code.
pub const EXIT_SIMULATION_VALUE: u16 = 1;
/// Word offset of the held interrupt lines. Bit 0 holds IRQ1, bit 1 IRQ2, bit 2 IRQ3 and bit 3
/// IRQ4, asserted on every cycle until the program stores a value with the bit clear. This is a
/// level-sensitive source that stays until its handler clears the cause, as a real one does.
/// (The NMI is a pulse, so it has no bit: store 1 to word 5 for one.)
pub const HELD_INTERRUPT_LINES_REGISTER: u32 = 0x8;

///
/// A device that just exists to do integration tests on the VM
/// Allows programs to assert interrupts etc. when they need to
///
pub struct DebugDevice {
    trigger_bus_error: bool,
    trigger_protection_error: bool,
    trigger_interrupt: u8,
    /// The pins of the level-sensitive lines held asserted.
    held_lines: u8,
    exit_requested: bool,
}

#[must_use]
pub const fn new_debug_device() -> DebugDevice {
    DebugDevice {
        trigger_bus_error: false,
        trigger_protection_error: false,
        trigger_interrupt: 0,
        held_lines: 0,
        exit_requested: false,
    }
}

impl Device for DebugDevice {
    fn poll(&mut self, bus_assertions: BusAssertions, selected: bool) -> BusAssertions {
        // RSTO resets the chips on the bus: whatever was requested is dropped, unanswered.
        if bus_assertions.reset_devices_on_bus {
            *self = new_debug_device();
            return BusAssertions::default();
        }
        let io_assertions = self.perform_bus_io(bus_assertions, selected);
        // Consume the request once, preserving the store acknowledgment and any
        // independently pending debug signals returned below.
        let io_assertions = BusAssertions {
            exit_simulation: take(&mut self.exit_requested),
            // Held lines are asserted on every cycle, whatever else is happening.
            interrupt_assertion: self.held_lines,
            ..io_assertions
        };
        // The request is consumed here, so it is a one-cycle pulse. The CPU also ignores BERR
        // held past the access it reports, so slow devices cannot cause a second fault.
        if self.trigger_bus_error {
            debug!("Bus error triggered!");

            self.trigger_bus_error = false;
            return BusAssertions {
                bus_error: true,
                ..io_assertions
            };
        }
        if self.trigger_protection_error {
            debug!("Bus protection error triggered!");

            self.trigger_protection_error = false;
            return BusAssertions {
                bus_protection_error: true,
                ..io_assertions
            };
        }
        if self.trigger_interrupt > 0 {
            debug!("Interrupt L{} error triggered!", self.trigger_interrupt);

            let interrupt_level = self.trigger_interrupt;
            self.trigger_interrupt = 0;
            return BusAssertions {
                interrupt_assertion: io_assertions.interrupt_assertion
                    | InterruptLine::from_level(interrupt_level).map_or(0, InterruptLine::pin),
                ..io_assertions
            };
        }
        io_assertions
    }
    fn lazy_polling(&self) -> bool {
        true
    }

    /// The lines held asserted stay asserted between polls, so the bus keeps them up without
    /// polling the device on every cycle.
    fn held_outputs(&self) -> BusAssertions {
        BusAssertions {
            interrupt_assertion: self.held_lines,
            ..BusAssertions::default()
        }
    }

    /// A trigger is a request that the next poll turns into a pin. A write is itself a poll, and
    /// that poll consumes the trigger it just set, so nothing is normally pending between polls.
    /// The check is still made, so that a trigger left over for any reason is raised on the next
    /// clock whether or not the device is selected.
    fn next_event_cycle(&self, now: Cycle) -> Option<Cycle> {
        let pending = self.trigger_bus_error
            || self.trigger_protection_error
            || self.trigger_interrupt > 0
            || self.exit_requested;
        pending.then_some(now + 1)
    }

    fn as_any(&mut self) -> &mut dyn Any {
        self
    }
}

impl DebugDevice {
    /// The held lines as the register shows them: bit 0 is IRQ1 to bit 3 for IRQ4.
    fn held_lines_mask(&self) -> u16 {
        InterruptLine::MASKABLE
            .iter()
            .enumerate()
            .filter(|(_, line)| self.held_lines & line.pin() != 0)
            .fold(0, |mask, (bit, _)| mask | (1 << bit))
    }
}

impl MemoryMapped for DebugDevice {
    fn read_address(&self, address: u32) -> u16 {
        debug!("Reading from address 0x{address:X}");
        match address {
            0x0 => u16::from(self.trigger_bus_error),
            0x1..=0x5 => u16::from(address == u32::from(self.trigger_interrupt)),
            0x6 => u16::from(self.trigger_protection_error),
            HELD_INTERRUPT_LINES_REGISTER => self.held_lines_mask(),
            EXIT_SIMULATION_REGISTER => u16::from(self.exit_requested),
            _ => 0x0,
        }
    }

    #[allow(clippy::cast_possible_truncation)]
    fn write_address(&mut self, address: u32, value: u16) {
        debug!("Writing 0x{value:X} to address 0x{address:X}");

        match address {
            0x0 => self.trigger_bus_error = value == 0x1,
            0x1..=0x5 if value == 0x1 => {
                self.trigger_interrupt = address as u8;
            }
            0x6 if value == 0x1 => {
                self.trigger_protection_error = true;
            }
            HELD_INTERRUPT_LINES_REGISTER => {
                self.held_lines = InterruptLine::MASKABLE
                    .iter()
                    .enumerate()
                    .filter(|(bit, _)| value & (1 << bit) != 0)
                    .fold(0, |pins, (_, line)| pins | line.pin());
            }
            EXIT_SIMULATION_REGISTER if value == EXIT_SIMULATION_VALUE => {
                self.exit_requested = true;
            }
            _ => {}
        }
    }
}

impl MemoryMappedDevice for DebugDevice {}
