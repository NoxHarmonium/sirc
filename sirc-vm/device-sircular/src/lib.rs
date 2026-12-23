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
//! The serial channels hold no characters yet: a channel's transmit buffer is always empty, so its
//! status reads as after reset, and writes to data and control are accepted and dropped. The
//! controller ports are in `ports`.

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

use std::any::Any;

use peripheral_bus::device::{BusAssertions, BusOperation, Cycle, Device};
use peripheral_bus::memory_mapped_device::{MemoryMapped, MemoryMappedDevice};
use ports::{PortDevice, Ports};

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
/// The transmit buffer has room (`A_STATUS` and `B_STATUS` bit 1).
pub const TXRDY: u8 = 0x02;
/// The bits a channel's interrupt mask has: `RXINT` and `TXINT`. They line up with the status bits
/// `RXRDY` and `TXRDY` that they enable.
const IMASK_BITS: u8 = 0x03;

/// The system controller, as seen on the bus.
#[derive(Debug, Default)]
pub struct SircularDevice {
    /// The interrupt masks of channel A and channel B.
    imask: [u8; 2],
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

    /// A channel's status register. No characters arrive or are sent, so it keeps its reset value.
    const fn channel_status() -> u8 {
        TXRDY
    }

    /// `STATUS`: bit 0 channel A, bit 1 channel B, set while a condition that the channel's mask
    /// enables holds.
    fn pending(&self) -> u8 {
        let mut pending = 0;
        for (channel, mask) in self.imask.iter().enumerate() {
            if Self::channel_status() & mask != 0 {
                pending |= 1 << channel;
            }
        }
        pending
    }

    /// The byte at a register offset. A reserved offset and a write-only register read as zero.
    fn register(&self, offset: u32) -> u8 {
        match offset & ADDRESS_MASK {
            reg::ID => ID_VALUE,
            reg::STATUS => self.pending(),
            reg::A_STATUS | reg::B_STATUS => Self::channel_status(),
            reg::A_IMASK => self.imask[0],
            reg::B_IMASK => self.imask[1],
            reg::PORT_OUT => self.ports.out(),
            reg::PORT_IN => self.ports.read_in(),
            reg::PORT_MODE => self.ports.mode(),
            _ => 0,
        }
    }

    /// Writes a register. A write to a read-only or reserved offset changes nothing.
    fn set_register(&mut self, offset: u32, value: u8) {
        match offset & ADDRESS_MASK {
            reg::A_IMASK => self.imask[0] = value & IMASK_BITS,
            reg::B_IMASK => self.imask[1] = value & IMASK_BITS,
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
                BusOperation::Read => out.data = u16::from(self.register(bus.address)),
                #[allow(clippy::cast_possible_truncation)] // Only D0 to D7 are wired.
                BusOperation::Write => self.set_register(bus.address, bus.data as u8),
            }
        } else {
            self.waiting = true;
        }
        out
    }

    fn reset(&mut self) {
        self.imask = [0; 2];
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
