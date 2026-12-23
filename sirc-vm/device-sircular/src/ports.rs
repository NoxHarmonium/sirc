//! The controller port lines (SIRCULAR manual, Controller Ports).
//!
//! SIRCULAR has no circuit that reads a controller: software drives the clock and latch lines and
//! reads the data lines. What is plugged into a port sees the levels of the lines, as a real
//! controller would, so it needs nothing from the video device or the host's window.

use std::fmt::Debug;

/// Something plugged into a controller port. Every level is the level of the pin: true is high.
pub trait PortDevice: Debug {
    /// The console's two output lines, told whenever they may have changed. A device must cope
    /// with being told the levels it already has.
    fn lines(&mut self, clock_high: bool, latch_high: bool);

    /// The level the device puts on the data line.
    fn data_high(&self) -> bool;
}

/// The number of controller ports.
pub const PORTS: usize = 2;

/// `PORT_OUT`: a set bit pulls its line low. Port 1's clock and latch are bits 0 and 1, port 2's
/// are bits 2 and 3.
pub const OUT_BITS: u8 = 0x0F;
/// `PORT_MODE` bit 0: port 2's pins are serial channel B.
pub const MODE_SERIAL: u8 = 0x01;
/// `PORT_IN` bit 2: the level of `CTSA`. Nothing is connected to it, so the pull-up holds it high.
pub const IN_CTSA: u8 = 0x04;

/// The port registers and what is plugged in.
#[derive(Debug, Default)]
pub struct Ports {
    out: u8,
    mode: u8,
    devices: [Option<Box<dyn PortDevice>>; PORTS],
}

impl Ports {
    /// Plugs `device` into port `port` (0 is port 1), in place of what was there.
    ///
    /// # Panics
    /// Panics if there is no such port.
    pub fn connect(&mut self, port: usize, device: Box<dyn PortDevice>) {
        self.devices[port] = Some(device);
        self.drive();
    }

    #[must_use]
    pub const fn out(&self) -> u8 {
        self.out
    }

    #[must_use]
    pub const fn mode(&self) -> u8 {
        self.mode
    }

    pub fn set_out(&mut self, value: u8) {
        self.out = value & OUT_BITS;
        self.drive();
    }

    pub fn set_mode(&mut self, value: u8) {
        self.mode = value & MODE_SERIAL;
        self.drive();
    }

    /// Reset releases every line and makes port 2 a controller port. What is plugged in stays.
    pub fn reset(&mut self) {
        self.out = 0;
        self.mode = 0;
        self.drive();
    }

    /// `PORT_IN`: the data lines of both ports and `CTSA`, as they are now. A port with nothing in
    /// it is held high by the console's pull-up.
    #[must_use]
    pub fn read_in(&self) -> u8 {
        let mut value = IN_CTSA;
        for (port, device) in self.devices.iter().enumerate() {
            if device.as_ref().is_none_or(|device| device.data_high()) {
                value |= 1 << port;
            }
        }
        value
    }

    /// Tells what is plugged in the levels of its lines. In serial mode port 2's two outputs are
    /// channel B's transmit data and request to send, both high while the channel is idle, and
    /// `PORT_OUT` has no effect on them.
    fn drive(&mut self) {
        let serial = self.mode & MODE_SERIAL != 0;
        for (port, device) in self.devices.iter_mut().enumerate() {
            let Some(device) = device else {
                continue;
            };
            let bits = if serial && port == 1 {
                0
            } else {
                self.out >> (port * 2)
            };
            device.lines(bits & 1 == 0, bits & 2 == 0);
        }
    }
}
