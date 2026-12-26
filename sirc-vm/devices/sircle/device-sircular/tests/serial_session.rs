//! Both serial channels driven as a program drives them, through bus accesses on the real
//! `BusPeripheral`, with lazy and eager polling giving the same pins on every cycle (SIRCULAR
//! manual, Serial Channels and Interrupts).

use std::any::Any;
use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

use device_sircular::host::Loopback;
use device_sircular::serial::{Character, Endpoint};
use device_sircular::serial::{BAUD_SHIFT, FRAMING, OVERRUN, RTS, RXEN, RXRDY, TXEN, TXRDY};
use device_sircular::{new_sircular_device, reg};
use peripheral_bus::device::{BusAssertions, BusOperation, Device, InterruptLine};
use peripheral_bus::{new_bus_peripheral, BusPeripheral};

const CLKI_HZ: u32 = 10_738_635;
/// The first register: region 5.
const BASE: u32 = 0x00A0_0000;
/// Ten bits at 115,200 baud, rounded up.
const CHARACTER: u64 = 933;
const ON: u16 = (RXEN | TXEN | RTS) as u16 | (9 << BAUD_SHIFT);

struct Master;

impl Device for Master {
    fn poll(&mut self, bus: BusAssertions, _selected: bool) -> BusAssertions {
        bus
    }
    fn as_any(&mut self) -> &mut dyn Any {
        self
    }
}

/// Sends one character with a stop bit of zero.
#[derive(Debug)]
struct Broken(bool);

impl Endpoint for Broken {
    fn next_character(&mut self) -> Option<Character> {
        std::mem::take(&mut self.0).then_some(Character {
            byte: 0x7E,
            stop_bit_high: false,
        })
    }
    fn sent(&mut self, _byte: u8) -> Option<Character> {
        None
    }
}

/// A far end of its own: it sends what it is given and records what it is sent.
#[derive(Debug, Clone, Default)]
struct Recorder(Rc<RefCell<(VecDeque<u8>, Vec<u8>)>>);

impl Recorder {
    fn give(&self, byte: u8) {
        self.0.borrow_mut().0.push_back(byte);
    }

    /// How many of the characters given have not been taken.
    fn waiting(&self) -> usize {
        self.0.borrow().0.len()
    }

    fn heard(&self) -> Vec<u8> {
        self.0.borrow().1.clone()
    }

    /// The end as new, for another run of a session.
    fn plug(&self) -> Box<dyn Endpoint> {
        *self.0.borrow_mut() = Default::default();
        Box::new(self.clone())
    }
}

impl Endpoint for Recorder {
    fn next_character(&mut self) -> Option<Character> {
        self.0.borrow_mut().0.pop_front().map(Character::new)
    }
    fn sent(&mut self, byte: u8) -> Option<Character> {
        self.0.borrow_mut().1.push(byte);
        None
    }
}

/// A bus with SIRCULAR on it, keeping what the pins did on every cycle.
struct Session {
    bus: BusPeripheral,
    trace: Vec<(bool, u16, u8)>,
}

impl Session {
    fn new(force_eager: bool, a: Box<dyn Endpoint>, b: Box<dyn Endpoint>) -> Self {
        let mut device = new_sircular_device(CLKI_HZ);
        device.connect_serial(0, a);
        device.connect_serial(1, b);
        let mut bus = new_bus_peripheral(Box::new(Master));
        bus.set_force_eager(force_eager);
        bus.map_region("SIRCULAR", 5, true, Box::new(device));
        Self {
            bus,
            trace: Vec::new(),
        }
    }

    fn cycle(&mut self, assertions: BusAssertions) -> BusAssertions {
        let out = self.bus.poll_all(assertions);
        self.trace
            .push((out.bus_acknowledge, out.data, out.interrupt_assertion));
        out
    }

    fn wait(&mut self, cycles: u64) {
        for _ in 0..cycles {
            let _ = self.cycle(BusAssertions::default());
        }
    }

    fn access(&mut self, offset: u32, write: Option<u16>) -> u16 {
        let assertions = BusAssertions {
            address: BASE + offset,
            bus_access_strobe: true,
            op: write.map_or(BusOperation::Read, |_| BusOperation::Write),
            data: write.unwrap_or(0),
            ..BusAssertions::default()
        };
        let _ = self.cycle(assertions);
        let data = self.cycle(assertions).data;
        self.wait(1);
        data
    }

    fn read(&mut self, offset: u32) -> u16 {
        self.access(offset, None)
    }

    fn write(&mut self, offset: u32, value: u16) {
        let _ = self.access(offset, Some(value));
    }

    fn irq2(&self) -> bool {
        self.trace
            .last()
            .is_some_and(|(_, _, lines)| lines & InterruptLine::Irq2.pin() != 0)
    }
}

/// Runs `script` lazily and eagerly, and checks that the pins did the same.
fn both_ways(ends: impl Fn() -> [Box<dyn Endpoint>; 2], script: impl Fn(&mut Session)) {
    let [lazy, eager] = [false, true].map(|force_eager| {
        let [a, b] = ends();
        let mut session = Session::new(force_eager, a, b);
        script(&mut session);
        session.trace
    });
    assert_eq!(lazy.len(), eager.len());
    let differs = lazy
        .iter()
        .zip(&eager)
        .position(|(lazy, eager)| lazy != eager);
    assert_eq!(differs, None, "the first cycle that differs");
}

fn loopbacks() -> [Box<dyn Endpoint>; 2] {
    [Box::new(Loopback), Box::new(Loopback)]
}

#[test]
fn five_characters_that_are_not_read_overrun_and_the_first_four_are_kept() {
    both_ways(loopbacks, |session| {
        session.write(reg::A_CTRL, ON);
        for byte in 1..=5 {
            session.write(reg::A_DATA, byte);
            session.wait(CHARACTER);
        }
        let status = session.read(reg::A_STATUS);
        assert_eq!(status, u16::from(RXRDY | TXRDY | OVERRUN));
        for byte in 1..=4 {
            assert_eq!(session.read(reg::A_DATA), byte);
        }
        assert_eq!(session.read(reg::A_STATUS), u16::from(TXRDY));
    });
}

#[test]
fn channel_b_has_a_line_only_while_port_2_is_serial() {
    both_ways(loopbacks, |session| {
        session.write(reg::B_CTRL, ON);
        session.write(reg::B_DATA, 0x11);
        session.wait(2 * CHARACTER);
        assert_eq!(session.read(reg::B_STATUS), u16::from(TXRDY), "no line");

        session.write(reg::PORT_MODE, 1);
        session.write(reg::B_DATA, 0x22);
        session.wait(2 * CHARACTER);
        assert_eq!(session.read(reg::B_STATUS), u16::from(RXRDY | TXRDY));
        assert_eq!(session.read(reg::B_DATA), 0x22);
        assert_eq!(
            session.read(reg::A_STATUS),
            u16::from(TXRDY),
            "A heard nothing"
        );
    });
}

#[test]
fn each_channel_talks_to_its_own_end_of_the_line() {
    let [a, b] = [Recorder::default(), Recorder::default()];
    both_ways(
        || [a.plug(), b.plug()],
        |session| {
            session.write(reg::PORT_MODE, 1);
            a.give(0xA0);
            b.give(0xB0);
            session.write(reg::A_CTRL, ON);
            session.write(reg::B_CTRL, ON);
            session.write(reg::A_DATA, 0xA1);
            session.write(reg::B_DATA, 0xB1);
            session.wait(2 * CHARACTER);
            assert_eq!(a.heard(), [0xA1]);
            assert_eq!(b.heard(), [0xB1]);
            assert_eq!(session.read(reg::A_DATA), 0xA0);
            assert_eq!(session.read(reg::B_DATA), 0xB0);
        },
    );
}

#[test]
fn an_interrupt_handler_can_serve_both_channels_from_status() {
    both_ways(loopbacks, |session| {
        session.write(reg::PORT_MODE, 1);
        for (ctrl, imask) in [(reg::A_CTRL, reg::A_IMASK), (reg::B_CTRL, reg::B_IMASK)] {
            session.write(ctrl, ON);
            session.write(imask, u16::from(RXRDY));
        }
        assert!(!session.irq2());
        session.write(reg::B_DATA, 0x42);
        session.wait(CHARACTER);
        assert!(session.irq2());
        assert_eq!(session.read(reg::STATUS), 0x02);
        session.write(reg::A_DATA, 0x41);
        session.wait(CHARACTER);
        assert_eq!(session.read(reg::STATUS), 0x03);
        assert_eq!(session.read(reg::A_DATA), 0x41);
        assert!(session.irq2(), "B is still waiting");
        assert_eq!(session.read(reg::B_DATA), 0x42);
        assert!(!session.irq2());
    });
}

#[test]
fn a_broken_stop_bit_sets_framing_until_the_status_is_read() {
    both_ways(
        || [Box::new(Broken(true)), Box::new(Loopback)],
        |session| {
            session.write(reg::A_CTRL, ON);
            session.wait(2 * CHARACTER);
            assert_eq!(
                session.read(reg::A_STATUS),
                u16::from(RXRDY | TXRDY | FRAMING)
            );
            assert_eq!(session.read(reg::A_STATUS), u16::from(RXRDY | TXRDY));
            assert_eq!(session.read(reg::A_DATA), 0x7E);
        },
    );
}

#[test]
fn a_reset_during_a_character_leaves_the_channel_off_and_empty() {
    let a = Recorder::default();
    both_ways(
        || [a.plug(), Box::new(Loopback)],
        |session| {
            session.write(reg::A_CTRL, ON);
            session.write(reg::A_IMASK, u16::from(RXRDY));
            session.write(reg::A_DATA, 0x55);
            session.write(reg::A_DATA, 0x56);
            session.wait(CHARACTER / 2);
            let _ = session.cycle(BusAssertions {
                reset_requested: true,
                ..BusAssertions::default()
            });
            session.wait(3 * CHARACTER);
            assert!(a.heard().is_empty(), "the transmission was cancelled");
            assert!(!session.irq2());
            assert_eq!(session.read(reg::A_STATUS), u16::from(TXRDY));
            assert_eq!(session.read(reg::A_IMASK), 0);

            // Off: it neither sends nor takes anything.
            a.give(0x31);
            session.write(reg::A_DATA, 0x66);
            session.wait(3 * CHARACTER);
            assert!(a.heard().is_empty(), "the transmitter is off");
            assert_eq!(a.waiting(), 1, "the receiver is off");

            // And it works again.
            session.write(reg::A_CTRL, ON);
            session.wait(2 * CHARACTER);
            assert_eq!(a.heard(), [0x66]);
            assert_eq!(session.read(reg::A_DATA), 0x31);
        },
    );
}
