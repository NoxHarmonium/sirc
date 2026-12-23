//! SIRCULAR's registers in region 5 (SIRCULAR manual, Registers).
//!
//! The registers are bytes at word offsets chosen by A0 to A7, so they repeat through the region,
//! and only D0 to D7 are driven. An access takes two cycles, one wait state, which the device counts
//! itself (Wait States and BACK). The decoder, the wait states of the memories and the boot overlay
//! are SIRCULAR's too, but the bus does them (`peripheral_bus`).
//!
//! Nothing here changes with time, so the device is lazy
//! (`sirc-vm/design/lazy-synchronisation.md`): it is polled only while it is addressed.
//!
//! The serial channels are in `serial`, and the controller ports are in `ports`. Nothing moves on the
//! serial lines yet: a character written stays in the transmit buffer and none arrives.

#![warn(clippy::all, clippy::pedantic, clippy::nursery)]
#![allow(
    // I don't like this rule
    clippy::module_name_repetitions,
    // Might be good practice but too much work for now
    clippy::missing_errors_doc,
    // Not stable yet - try again later
    clippy::missing_const_for_fn,
    // I have a lot of temporary panics for debugging that will probably be cleaned up
    clippy::missing_panics_doc
)]
#![deny(warnings)]

pub mod controller;
pub mod ports;
pub mod serial;

use std::any::Any;

use peripheral_bus::device::{BusAssertions, BusOperation, Cycle, Device};
use peripheral_bus::memory_mapped_device::{MemoryMapped, MemoryMappedDevice};
use ports::{PortDevice, Ports};
use serial::Channel;
pub use serial::TXRDY;

/// The address lines that choose a register: A0 to A7.
pub const ADDRESS_MASK: u32 = 0xFF;

/// Register offsets (SIRCULAR manual, Table 3.1).
pub mod reg {
    pub const ID: u32 = 0;
    pub const STATUS: u32 = 1;
    pub const A_DATA: u32 = 8;
    pub const A_STATUS: u32 = 9;
    pub const A_CTRL: u32 = 10;
    pub const A_IMASK: u32 = 11;
    pub const B_DATA: u32 = 12;
    pub const B_STATUS: u32 = 13;
    pub const B_CTRL: u32 = 14;
    pub const B_IMASK: u32 = 15;
    pub const PORT_OUT: u32 = 16;
    pub const PORT_IN: u32 = 17;
    pub const PORT_MODE: u32 = 18;
}

/// What `ID` reads: the first revision.
pub const ID_VALUE: u8 = 0x01;

/// The system controller, as seen on the bus.
#[derive(Debug, Default)]
pub struct SircularDevice {
    /// Channel A and channel B.
    channels: [Channel; 2],
    ports: Ports,
    /// An access has had its first cycle and is answered on the next.
    waiting: bool,
}

#[must_use]
pub fn new_sircular_device() -> SircularDevice {
    SircularDevice::default()
}

impl SircularDevice {
    /// Plugs `device` into controller port `port` (0 is port 1).
    ///
    /// # Panics
    /// Panics if there is no such port.
    pub fn connect(&mut self, port: usize, device: Box<dyn PortDevice>) {
        self.ports.connect(port, device);
    }

    /// `STATUS`: bit 0 channel A, bit 1 channel B, set while a condition that the channel's mask
    /// enables holds.
    fn pending(&self) -> u8 {
        let mut pending = 0;
        for (number, channel) in self.channels.iter().enumerate() {
            if channel.pending() {
                pending |= 1 << number;
            }
        }
        pending
    }

    /// The byte at a register offset. A reserved offset and a write-only register read as zero. This
    /// changes nothing: what a program's read does besides is in `read_register`.
    fn register(&self, offset: u32) -> u8 {
        match offset & ADDRESS_MASK {
            reg::ID => ID_VALUE,
            reg::STATUS => self.pending(),
            reg::A_DATA => self.channels[0].data(),
            reg::B_DATA => self.channels[1].data(),
            reg::A_STATUS => self.channels[0].status(),
            reg::B_STATUS => self.channels[1].status(),
            reg::A_IMASK => self.channels[0].imask(),
            reg::B_IMASK => self.channels[1].imask(),
            reg::PORT_OUT => self.ports.out(),
            reg::PORT_IN => self.ports.read_in(),
            reg::PORT_MODE => self.ports.mode(),
            _ => 0,
        }
    }

    /// A program's read of a register: reading data takes the character, and reading a channel's
    /// status clears its error bits.
    fn read_register(&mut self, offset: u32) -> u8 {
        match offset & ADDRESS_MASK {
            reg::A_DATA => self.channels[0].read_data(),
            reg::B_DATA => self.channels[1].read_data(),
            reg::A_STATUS => self.channels[0].read_status(),
            reg::B_STATUS => self.channels[1].read_status(),
            _ => self.register(offset),
        }
    }

    /// Writes a register. A write to a read-only or reserved offset changes nothing.
    fn set_register(&mut self, offset: u32, value: u8) {
        match offset & ADDRESS_MASK {
            reg::A_DATA => self.channels[0].write_data(value),
            reg::B_DATA => self.channels[1].write_data(value),
            reg::A_CTRL => self.channels[0].write_control(value),
            reg::B_CTRL => self.channels[1].write_control(value),
            reg::A_IMASK => self.channels[0].write_imask(value),
            reg::B_IMASK => self.channels[1].write_imask(value),
            reg::PORT_OUT => self.ports.set_out(value),
            reg::PORT_MODE => self.ports.set_mode(value),
            _ => {}
        }
    }
}

impl Device for SircularDevice {
    fn poll(&mut self, bus: BusAssertions, selected: bool) -> BusAssertions {
        // RSTO puts every register in its reset state and drops the access under way.
        if bus.reset_devices_on_bus {
            self.reset();
            return BusAssertions::default();
        }
        // Letting go of BAS clears the wait-state counter.
        if !(selected && bus.bus_access_strobe) {
            self.waiting = false;
            return BusAssertions::default();
        }

        let mut out = BusAssertions {
            device_was_activated: true,
            ..BusAssertions::default()
        };
        if self.waiting {
            // The second cycle: BACK, and the register is read or takes the data now.
            self.waiting = false;
            out.bus_acknowledge = true;
            match bus.op {
                BusOperation::Read => out.data = u16::from(self.read_register(bus.address)),
                #[allow(clippy::cast_possible_truncation)] // Only D0 to D7 are wired.
                BusOperation::Write => self.set_register(bus.address, bus.data as u8),
            }
        } else {
            self.waiting = true;
        }
        out
    }

    fn reset(&mut self) {
        self.channels = Default::default();
        self.waiting = false;
        self.ports.reset();
    }

    fn lazy_polling(&self) -> bool {
        true
    }

    /// Only an access that is waiting for its second cycle needs the next clock.
    fn next_event_cycle(&self, now: Cycle) -> Option<Cycle> {
        self.waiting.then_some(now + 1)
    }

    fn as_any(&mut self) -> &mut dyn Any {
        self
    }
}

impl MemoryMapped for SircularDevice {
    /// Debugger backdoor: no timing.
    fn read_address(&self, address: u32) -> u16 {
        u16::from(self.register(address))
    }

    #[allow(clippy::cast_possible_truncation)] // Only D0 to D7 are wired.
    fn write_address(&mut self, address: u32, value: u16) {
        self.set_register(address, value as u8);
    }
}

impl MemoryMappedDevice for SircularDevice {
    fn address_mask(&self) -> u32 {
        ADDRESS_MASK
    }
}
