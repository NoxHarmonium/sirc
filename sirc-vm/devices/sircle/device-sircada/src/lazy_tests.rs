//! The chip on the real `BusPeripheral`, where it is only polled when it is addressed or has
//! something to show: the pins on every cycle, and the frames and the cycles they are handed over
//! on, are the same as when it is polled on every cycle.

use std::any::Any;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use frontend_base::{Frame, Frontend, FrontendError, InputState, StereoSample};
use peripheral_bus::device::{BusAssertions, BusOperation, Device, InterruptLine};
use peripheral_bus::{new_bus_peripheral, BusPeripheral};

use super::*;
use crate::types::register::{B1SCRX, B1TILES, CONFIG, INTCTL, LINE, STATUS, VLINE};
use crate::types::InterruptControlRegister;

/// Where the chip is mapped: the start of region 3.
const BASE: u32 = 0x0060_0000;

struct Master;

impl Device for Master {
    fn poll(&mut self, bus: BusAssertions, _selected: bool) -> BusAssertions {
        bus
    }
    fn as_any(&mut self) -> &mut dyn Any {
        self
    }
}

/// What the host saw: for each frame, the cycle it was handed over on and its picture.
type Shown = Rc<RefCell<Vec<(u64, Vec<u32>)>>>;

#[derive(Debug, Default)]
struct Screen {
    cycle: Rc<Cell<u64>>,
    shown: Shown,
    /// Set by the test to close the window while the console is stopped.
    close: Rc<Cell<bool>>,
}

impl Frontend for Screen {
    fn present_frame(&mut self, frame: Frame<'_>) -> Result<(), FrontendError> {
        let entry = (self.cycle.get(), frame.pixels().to_vec());
        self.shown.borrow_mut().push(entry);
        Ok(())
    }
    fn push_audio(&mut self, _samples: &[StereoSample]) {}
    fn poll_input(&mut self) -> InputState {
        InputState::default()
    }
    fn service(&mut self) -> bool {
        self.close.get()
    }
}

/// The pins of one cycle that the chip can drive.
type Pins = (bool, u16, u8, bool, bool);

struct Session {
    bus: BusPeripheral,
    cycle: Rc<Cell<u64>>,
    shown: Shown,
    close: Rc<Cell<bool>>,
    trace: Vec<Pins>,
}

impl Session {
    fn new(force_eager: bool) -> Self {
        Self::mapped_after(force_eager, 0)
    }

    /// The bus has run for `start` cycles before the chip is put on it.
    fn mapped_after(force_eager: bool, start: u64) -> Self {
        let screen = Screen::default();
        let (cycle, shown, close) = (
            screen.cycle.clone(),
            screen.shown.clone(),
            screen.close.clone(),
        );
        let device = new_video_device(Region::Ntsc, Box::new(screen));
        let mut bus = new_bus_peripheral(Box::new(Master));
        bus.set_force_eager(force_eager);
        for _ in 0..start {
            let _ = bus.poll_all(BusAssertions::default());
        }
        bus.map_segment("VIDEO", BASE, 0x1_0000, true, Box::new(device));
        Self {
            bus,
            cycle,
            shown,
            close,
            trace: Vec::new(),
        }
    }

    fn cycle(&mut self, assertions: BusAssertions) -> BusAssertions {
        self.cycle.set(self.trace.len() as u64);
        let out = self.bus.poll_all(assertions);
        self.trace.push((
            out.bus_acknowledge,
            out.data,
            out.interrupt_assertion,
            out.frame_complete,
            out.exit_simulation,
        ));
        out
    }

    fn wait(&mut self, cycles: u64) {
        for _ in 0..cycles {
            let _ = self.cycle(BusAssertions::default());
        }
    }

    /// An access, held until it is acknowledged.
    fn access(&mut self, offset: u32, write: Option<u16>) -> u16 {
        let assertions = BusAssertions {
            address: BASE + offset,
            bus_access_strobe: true,
            op: write.map_or(BusOperation::Read, |_| BusOperation::Write),
            data: write.unwrap_or(0),
            ..BusAssertions::default()
        };
        let mut response = self.cycle(assertions);
        while !response.bus_acknowledge {
            response = self.cycle(assertions);
        }
        response.data
    }

    fn write(&mut self, offset: u32, value: u16) {
        let _ = self.access(offset, Some(value));
    }

    fn read(&mut self, offset: u32) -> u16 {
        self.access(offset, None)
    }
}

#[test]
fn a_chip_mapped_on_a_bus_that_has_run_keeps_its_vertical_sync() {
    let [lazy, eager] = [false, true].map(|force_eager| {
        let mut session = Session::mapped_after(force_eager, 100);
        session.write(INTCTL, interrupts(1, 0));
        session.wait(2 * FRAME_CYCLES);
        session.trace
    });
    let nmi = InterruptLine::Nmi.pin();
    assert_eq!(lazy.iter().filter(|pins| pins.2 & nmi != 0).count(), 2);
    let differs = lazy.iter().zip(&eager).position(|(a, b)| a != b);
    assert_eq!(differs, None, "the first cycle that differs");
}

/// Runs `script` lazily and eagerly, checks that the pins and the frames were the same, and returns
/// what the lazy run did.
fn both_ways(script: impl Fn(&mut Session)) -> (Vec<Pins>, Vec<(u64, Vec<u32>)>) {
    let [lazy, eager] = [false, true].map(|force_eager| {
        let mut session = Session::new(force_eager);
        script(&mut session);
        let shown = session.shown.borrow().clone();
        (session.trace, shown)
    });
    assert_eq!(lazy.0.len(), eager.0.len());
    let differs = lazy.0.iter().zip(&eager.0).position(|(a, b)| a != b);
    assert_eq!(differs, None, "the first cycle that differs");
    assert_eq!(lazy.1.len(), eager.1.len(), "frames handed over");
    for (number, (a, b)) in lazy.1.iter().zip(&eager.1).enumerate() {
        assert_eq!(a.0, b.0, "the cycle of frame {number}");
        assert!(a.1 == b.1, "the picture of frame {number}");
    }
    lazy
}

const LINE_CYCLES: u64 = 682;
const FRAME_CYCLES: u64 = 262 * LINE_CYCLES;

fn interrupts(vertical: u8, line: u8) -> u16 {
    InterruptControlRegister::new()
        .with_vertical_sync_enable(vertical)
        .with_line_interrupt_enable(line)
        .into()
}

/// A picture with something in it: background tiles from memory that is partly filled, and a palette.
fn set_up(session: &mut Session) {
    for index in 0..32 {
        session.write(
            PALETTE_OFFSET + index,
            u16::try_from(index * 0x0421).unwrap(),
        );
    }
    session.write(B1TILES, 0x9000);
    for index in 0..64 {
        session.write(0x9000 + index, 0x1234_u16.rotate_left(index));
    }
    // Picture on, at full brightness, in Mode 1.
    session.write(CONFIG, 0x0078);
}

#[test]
fn a_frame_nobody_touches_is_drawn_and_handed_over_on_the_same_cycle() {
    let (trace, shown) = both_ways(|session| {
        set_up(session);
        session.wait(3 * FRAME_CYCLES);
    });
    assert_eq!(shown.len(), 3);
    assert_eq!(trace.iter().filter(|pins| pins.3).count(), 4);
    assert!(shown[2].1.iter().any(|pixel| *pixel != 0));
}

#[test]
fn the_interrupts_come_on_the_same_cycles() {
    let (trace, _) = both_ways(|session| {
        set_up(session);
        session.write(LINE, 100);
        session.write(INTCTL, interrupts(1, 1));
        for _ in 0..3 {
            session.wait(FRAME_CYCLES / 2);
            // Acknowledge the line compare, and ask for another line.
            session.write(LINE, 30);
            session.wait(FRAME_CYCLES / 2);
            let _ = session.read(STATUS);
            session.write(LINE, 250);
        }
        session.write(INTCTL, interrupts(0, 0));
        session.wait(FRAME_CYCLES);
    });
    let nmi = InterruptLine::Nmi.pin();
    let irq4 = InterruptLine::Irq4.pin();
    assert_eq!(trace.iter().filter(|pins| pins.2 & nmi != 0).count(), 3);
    assert!(trace.iter().filter(|pins| pins.2 & irq4 != 0).count() > 1000);
}

#[test]
fn writes_in_the_middle_of_the_picture_show_from_the_same_pixel() {
    both_ways(|session| {
        set_up(session);
        for step in 0..200_u16 {
            session.wait(1_009);
            session.write(PALETTE_OFFSET + u32::from(step % 16), step * 77);
            session.write(B1SCRX, step);
            let _ = session.read(VLINE);
            // Refused while the picture is being drawn, taken in vertical blanking.
            session.write(0x9000 + u32::from(step % 64), step);
            let _ = session.read(0x9000 + u32::from(step % 64));
        }
    });
}

#[test]
fn a_reset_in_the_middle_of_a_frame_starts_the_beam_again_on_the_same_cycle() {
    both_ways(|session| {
        set_up(session);
        session.write(LINE, 10);
        session.write(INTCTL, interrupts(1, 1));
        session.wait(FRAME_CYCLES + 40 * LINE_CYCLES + 17);
        let _ = session.cycle(BusAssertions {
            reset_requested: true,
            ..BusAssertions::default()
        });
        let _ = session.cycle(BusAssertions {
            reset_devices_on_bus: true,
            ..BusAssertions::default()
        });
        session.wait(2 * FRAME_CYCLES);
    });
}

#[test]
fn a_window_closed_while_stopped_ends_the_simulation_on_the_next_cycle() {
    let (trace, _) = both_ways(|session| {
        session.wait(1000);
        session.close.set(true);
        assert!(session.bus.service_host());
        session.wait(5);
    });
    assert_eq!(trace.iter().position(|pins| pins.4), Some(1000));
}
