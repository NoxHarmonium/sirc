//! The standard pad (SIRCLE system manual, The Controller Ports; service manual, The Controller's
//! Circuit).
//!
//! Its circuit is two 74HC165 shift registers in series. While latch is low they follow the
//! switches; a rising edge of clock shifts the next bit to data, and the serial input of the last
//! register is held high, so the bits after the frame read 1.

use frontend_base::pad::{PadButtons, SharedPad};

use crate::ports::PortDevice;

/// The identity of the standard pad, in bits 15 to 12 of its frame.
pub const STANDARD_PAD_ID: u16 = 0x1;

/// The frame a pad with these switches held sends: a pressed switch reads 0.
#[must_use]
pub const fn frame(buttons: PadButtons) -> u16 {
    (STANDARD_PAD_ID << 12) | (PadButtons::SWITCHES & !buttons.possible().0)
}

/// A standard pad, or an empty port when its switches are `None`.
#[derive(Debug)]
pub struct StandardPad {
    buttons: SharedPad,
    /// What the registers held when latch last rose, less the bits already shifted out.
    register: u16,
    clock_high: bool,
    latch_high: bool,
}

/// A pad whose switches are what `buttons` says.
#[must_use]
pub fn new_standard_pad(buttons: SharedPad) -> StandardPad {
    StandardPad {
        buttons,
        register: u16::MAX,
        clock_high: true,
        latch_high: true,
    }
}

impl StandardPad {
    fn switches(&self) -> u16 {
        self.buttons.get().map_or(u16::MAX, frame)
    }
}

impl PortDevice for StandardPad {
    fn lines(&mut self, clock_high: bool, latch_high: bool) {
        if !self.latch_high && latch_high {
            // The load ends: what the switches say now is held.
            self.register = self.switches();
        } else if latch_high && clock_high && !self.clock_high {
            self.register = (self.register << 1) | 1;
        }
        self.clock_high = clock_high;
        self.latch_high = latch_high;
    }

    fn data_high(&self) -> bool {
        // An unplugged cable is pulled high whatever the pad last held.
        if self.buttons.get().is_none() {
            return true;
        }
        let register = if self.latch_high {
            self.register
        } else {
            self.switches()
        };
        register & 0x8000 != 0
    }
}
