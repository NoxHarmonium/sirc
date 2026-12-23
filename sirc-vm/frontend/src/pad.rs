//! What a controller's switches are doing (SIRCLE system manual, The Controller Ports).

use std::cell::Cell;
use std::rc::Rc;

/// The switches of the standard pad that are held down.
///
/// A set bit is a pressed switch, at its place in the controller's frame (system manual, The
/// Frame), so the value is what a program gets after inverting the low 12 bits of the frame.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct PadButtons(pub u16);

impl PadButtons {
    pub const UP: Self = Self(1 << 11);
    pub const DOWN: Self = Self(1 << 10);
    pub const LEFT: Self = Self(1 << 9);
    pub const RIGHT: Self = Self(1 << 8);
    pub const A: Self = Self(1 << 7);
    pub const B: Self = Self(1 << 6);
    pub const C: Self = Self(1 << 5);
    pub const D: Self = Self(1 << 4);
    pub const SELECT: Self = Self(1 << 3);
    pub const START: Self = Self(1 << 2);
    pub const Y: Self = Self(1 << 1);
    pub const X: Self = Self(1);

    /// The bits that are switches: the rest of the frame is the identity.
    pub const SWITCHES: u16 = 0x0FFF;

    /// These switches with `other` held as well.
    #[must_use]
    pub const fn with(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    /// Whether every switch in `other` is held.
    #[must_use]
    pub const fn holds(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    /// The switches a real direction pad can report: it cannot press up with down, or left with
    /// right (a keyboard can), so both of an opposed pair are released.
    #[must_use]
    pub const fn possible(self) -> Self {
        let mut bits = self.0 & Self::SWITCHES;
        let up_down = Self::UP.0 | Self::DOWN.0;
        let left_right = Self::LEFT.0 | Self::RIGHT.0;
        if bits & up_down == up_down {
            bits &= !up_down;
        }
        if bits & left_right == left_right {
            bits &= !left_right;
        }
        Self(bits)
    }
}

/// The controller in one port, shared between the host, which changes it, and the console, which
/// reads it. `None` is nothing plugged in.
pub type SharedPad = Rc<Cell<Option<PadButtons>>>;
