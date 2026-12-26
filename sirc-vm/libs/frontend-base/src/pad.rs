//! What a controller's switches are doing (SIRCLE system manual, The Controller Ports).

use std::cell::Cell;
use std::rc::Rc;

use crate::{Frame, Frontend, FrontendError, InputState, StereoSample};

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

/// A frontend that passes the host's controls on to the controller ports.
///
/// Polling it for input (which the video chip does once a frame) also updates the controllers, so
/// the console sees new input at frame boundaries. Servicing it does not.
#[derive(Debug)]
pub struct PadBridge {
    inner: Box<dyn Frontend>,
    pads: [SharedPad; 2],
}

impl PadBridge {
    #[must_use]
    pub fn new(inner: Box<dyn Frontend>, pads: [SharedPad; 2]) -> Self {
        Self { inner, pads }
    }
}

impl Frontend for PadBridge {
    fn present_frame(&mut self, frame: Frame<'_>) -> Result<(), FrontendError> {
        self.inner.present_frame(frame)
    }

    fn push_audio(&mut self, samples: &[StereoSample]) {
        self.inner.push_audio(samples);
    }

    fn poll_input(&mut self) -> InputState {
        let input = self.inner.poll_input();
        for (pad, state) in self.pads.iter().zip(input.pads) {
            pad.set(state);
        }
        input
    }

    fn service(&mut self) -> bool {
        self.inner.service()
    }

    fn is_open(&self) -> bool {
        self.inner.is_open()
    }

    fn set_frame_rate(&mut self, frame_rate_hz: f64) {
        self.inner.set_frame_rate(frame_rate_hz);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::HeadlessFrontend;

    #[test]
    fn what_the_host_holds_reaches_the_ports_when_input_is_polled() {
        let pads: [SharedPad; 2] = Default::default();
        let mut host = HeadlessFrontend::new();
        host.set_input(InputState {
            pads: [Some(PadButtons::A), None],
            ..InputState::default()
        });
        pads[1].set(Some(PadButtons::B));
        let mut bridge = PadBridge::new(Box::new(host), pads.clone());
        assert_eq!(pads[0].get(), None, "not before the host is asked");
        let _ = bridge.poll_input();
        assert_eq!(pads[0].get(), Some(PadButtons::A));
        assert_eq!(pads[1].get(), None, "the host has no second pad");
    }
}
