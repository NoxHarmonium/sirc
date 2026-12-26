//! The host's keyboard and gamepads as the console's controllers (the table is in `TOOLING.md`).

use frontend_base::pad::PadButtons;
use gilrs::{Axis, Button, GamepadId, Gilrs};
use log::warn;
use winit::keyboard::KeyCode;

/// How far a stick has to be pushed to count as a direction.
const STICK_THRESHOLD: f32 = 0.5;

const GAMEPAD_BUTTONS: [(Button, PadButtons); 12] = [
    (Button::DPadUp, PadButtons::UP),
    (Button::DPadDown, PadButtons::DOWN),
    (Button::DPadLeft, PadButtons::LEFT),
    (Button::DPadRight, PadButtons::RIGHT),
    (Button::South, PadButtons::A),
    (Button::East, PadButtons::B),
    (Button::West, PadButtons::C),
    (Button::North, PadButtons::D),
    (Button::Select, PadButtons::SELECT),
    (Button::Start, PadButtons::START),
    (Button::LeftTrigger, PadButtons::Y),
    (Button::RightTrigger, PadButtons::X),
];

/// The switch a key is, if it is one.
#[must_use]
pub const fn key_button(key: KeyCode) -> Option<PadButtons> {
    Some(match key {
        KeyCode::ArrowUp => PadButtons::UP,
        KeyCode::ArrowDown => PadButtons::DOWN,
        KeyCode::ArrowLeft => PadButtons::LEFT,
        KeyCode::ArrowRight => PadButtons::RIGHT,
        KeyCode::KeyZ => PadButtons::A,
        KeyCode::KeyX => PadButtons::B,
        KeyCode::KeyC => PadButtons::C,
        KeyCode::KeyV => PadButtons::D,
        KeyCode::KeyA => PadButtons::Y,
        KeyCode::KeyS => PadButtons::X,
        KeyCode::ShiftRight => PadButtons::SELECT,
        KeyCode::Enter => PadButtons::START,
        _ => return None,
    })
}

/// `held` with the switches of `button` pressed or released.
#[must_use]
pub const fn hold(held: PadButtons, button: PadButtons, pressed: bool) -> PadButtons {
    if pressed {
        held.with(button)
    } else {
        PadButtons(held.0 & !button.0)
    }
}

/// The directions a stick at (`x`, `y`) is pushed in. Positive is right and up.
fn stick(x: f32, y: f32) -> PadButtons {
    let mut held = PadButtons::default();
    for (pushed, button) in [
        (x <= -STICK_THRESHOLD, PadButtons::LEFT),
        (x >= STICK_THRESHOLD, PadButtons::RIGHT),
        (y <= -STICK_THRESHOLD, PadButtons::DOWN),
        (y >= STICK_THRESHOLD, PadButtons::UP),
    ] {
        if pushed {
            held = held.with(button);
        }
    }
    held
}

/// Keeps each gamepad in the port it was given for as long as it stays connected, and gives a
/// new one the first free port.
fn assign<Id: Copy + PartialEq>(ports: &mut [Option<Id>; 2], connected: &[Id]) {
    for port in ports.iter_mut() {
        if port.is_some_and(|id| !connected.contains(&id)) {
            *port = None;
        }
    }
    for id in connected {
        if !ports.contains(&Some(*id)) {
            if let Some(free) = ports.iter_mut().find(|port| port.is_none()) {
                *free = Some(*id);
            }
        }
    }
}

/// The host's gamepads.
pub struct Gamepads {
    /// `None` if the host's gamepad system could not be started.
    gilrs: Option<Gilrs>,
    ports: [Option<GamepadId>; 2],
}

impl Gamepads {
    /// Starts looking for gamepads. A host with no gamepad support just has none.
    #[must_use]
    pub fn open() -> Self {
        let gilrs = Gilrs::new()
            .inspect_err(|error| warn!("gamepads are not available: {error}"))
            .ok();
        Self {
            gilrs,
            ports: [None; 2],
        }
    }

    /// The switches held on the gamepad of each port, or `None` for a port with none.
    pub fn poll(&mut self) -> [Option<PadButtons>; 2] {
        let Some(gilrs) = self.gilrs.as_mut() else {
            return [None; 2];
        };
        // Taking the events is what brings the gamepads' state up to date.
        while gilrs.next_event().is_some() {}
        let connected: Vec<GamepadId> = gilrs.gamepads().map(|(id, _)| id).collect();
        assign(&mut self.ports, &connected);
        self.ports.map(|port| {
            port.map(|id| {
                let gamepad = gilrs.gamepad(id);
                let sticks = stick(
                    gamepad.value(Axis::LeftStickX),
                    gamepad.value(Axis::LeftStickY),
                );
                GAMEPAD_BUTTONS
                    .iter()
                    .filter(|(button, _)| gamepad.is_pressed(*button))
                    .fold(sticks, |held, (_, switch)| held.with(*switch))
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_press_and_release_their_switches() {
        let up = key_button(KeyCode::ArrowUp).unwrap();
        let start = key_button(KeyCode::Enter).unwrap();
        let held = hold(hold(PadButtons::default(), up, true), start, true);
        assert_eq!(held, PadButtons::UP.with(PadButtons::START));
        assert_eq!(hold(held, up, false), PadButtons::START);
        assert_eq!(key_button(KeyCode::Escape), None);
    }

    #[test]
    fn a_stick_is_a_direction_only_when_pushed_far_enough() {
        assert_eq!(stick(0.4, -0.4), PadButtons::default());
        assert_eq!(stick(-1.0, 1.0), PadButtons::LEFT.with(PadButtons::UP));
        assert_eq!(stick(0.5, -0.5), PadButtons::RIGHT.with(PadButtons::DOWN));
    }

    #[test]
    fn a_gamepad_keeps_its_port_while_it_is_connected() {
        let mut ports = [None; 2];
        assign(&mut ports, &[7, 8, 9]);
        assert_eq!(ports, [Some(7), Some(8)]);
        // The first is unplugged: the second stays where it is, and the third takes the port.
        assign(&mut ports, &[8, 9]);
        assert_eq!(ports, [Some(9), Some(8)]);
        assign(&mut ports, &[8]);
        assert_eq!(ports, [None, Some(8)]);
        assign(&mut ports, &[8, 7]);
        assert_eq!(ports, [Some(7), Some(8)]);
    }
}
