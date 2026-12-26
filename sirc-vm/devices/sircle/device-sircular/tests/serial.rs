//! The serial lines' timing on the real `BusPeripheral`, where the device is only polled when it
//! asks to be.

use std::any::Any;
use std::cell::RefCell;
use std::rc::Rc;

use device_sircular::serial::{Character, Endpoint, BAUD_SHIFT, RTS, RXEN, RXRDY, TXEN, TXRDY};
use device_sircular::{new_sircular_device, reg};
use peripheral_bus::device::{BusAssertions, BusOperation, Device, InterruptLine};
use peripheral_bus::{new_bus_peripheral, BusPeripheral};

const CLKI_HZ: u32 = 10_738_635;
/// The first register: region 5.
const BASE: u32 = 0x00A0_0000;
/// Ten bits at 9,600 baud, rounded down.
const CHARACTER: u64 = 11_186;
const BAUD_9600: u16 = 5 << BAUD_SHIFT;

struct Master;

impl Device for Master {
    fn poll(&mut self, bus: BusAssertions, _selected: bool) -> BusAssertions {
        bus
    }
    fn as_any(&mut self) -> &mut dyn Any {
        self
    }
}

#[derive(Debug, Clone, Default)]
struct Printer(Rc<RefCell<Vec<u8>>>);

impl Endpoint for Printer {
    fn next_character(&mut self) -> Option<Character> {
        None
    }
    fn sent(&mut self, byte: u8) -> Option<Character> {
        self.0.borrow_mut().push(byte);
        None
    }
}

/// The cycle on which the character written to channel A leaves.
fn cycle_sent(force_eager: bool) -> u64 {
    let printer = Printer::default();
    let mut device = new_sircular_device(CLKI_HZ);
    device.connect_serial(0, Box::new(printer.clone()));
    let mut bus = new_bus_peripheral(Box::new(Master));
    bus.set_force_eager(force_eager);
    bus.map_region("SIRCULAR", 5, true, Box::new(device));
    let _ = bus.poll_all(BusAssertions::default());
    bus.write_address(BASE + reg::A_CTRL, u16::from(TXEN) | BAUD_9600);
    bus.write_address(BASE + reg::A_DATA, 0x41);
    for cycle in 1..2 * CHARACTER {
        let _ = bus.poll_all(BusAssertions::default());
        if !printer.0.borrow().is_empty() {
            assert_eq!(*printer.0.borrow(), [0x41]);
            return cycle;
        }
    }
    panic!("nothing was sent");
}

#[test]
fn a_character_leaves_a_character_time_after_the_write_with_no_further_access() {
    assert_eq!(cycle_sent(false), 1 + CHARACTER);
    assert_eq!(cycle_sent(true), 1 + CHARACTER);
}

/// Sends one character, once.
#[derive(Debug)]
struct Once(Option<u8>);

impl Endpoint for Once {
    fn next_character(&mut self) -> Option<Character> {
        self.0.take().map(Character::new)
    }
    fn sent(&mut self, _byte: u8) -> Option<Character> {
        None
    }
}

/// A cycle with nothing on the bus. Returns whether `IRQ2` is asserted.
fn idle(bus: &mut BusPeripheral) -> bool {
    bus.poll_all(BusAssertions::default()).interrupt_assertion & InterruptLine::Irq2.pin() != 0
}

/// A program's read, which takes two cycles.
fn read(bus: &mut BusPeripheral, offset: u32) -> BusAssertions {
    let access = BusAssertions {
        address: BASE + offset,
        bus_access_strobe: true,
        op: BusOperation::Read,
        ..BusAssertions::default()
    };
    let _ = bus.poll_all(access);
    bus.poll_all(access)
}

#[test]
fn a_received_character_holds_irq2_until_it_is_read() {
    for force_eager in [false, true] {
        let mut device = new_sircular_device(CLKI_HZ);
        device.connect_serial(0, Box::new(Once(Some(0x5A))));
        let mut bus = new_bus_peripheral(Box::new(Master));
        bus.set_force_eager(force_eager);
        bus.map_region("SIRCULAR", 5, true, Box::new(device));
        let _ = idle(&mut bus);
        bus.write_address(BASE + reg::A_CTRL, u16::from(RXEN | RTS) | BAUD_9600);
        bus.write_address(BASE + reg::A_IMASK, u16::from(RXRDY));
        let asserted: Vec<bool> = (1..2 * CHARACTER).map(|_| idle(&mut bus)).collect();
        let first = asserted.iter().position(|held| *held).unwrap() as u64;
        assert_eq!(first, CHARACTER, "eager: {force_eager}");
        assert!(asserted[asserted.iter().position(|held| *held).unwrap()..]
            .iter()
            .all(|held| *held));

        let response = read(&mut bus, reg::A_DATA);
        assert_eq!(response.data, 0x5A);
        assert_eq!(response.interrupt_assertion, 0);
        assert!(!idle(&mut bus));
    }
}

#[test]
fn txint_holds_irq2_while_the_transmit_buffer_has_room() {
    let mut bus = new_bus_peripheral(Box::new(Master));
    bus.map_region("SIRCULAR", 5, true, Box::new(new_sircular_device(CLKI_HZ)));
    assert!(!idle(&mut bus), "no mask is set after reset");
    bus.write_address(BASE + reg::A_IMASK, u16::from(TXRDY));
    assert!(idle(&mut bus));
    assert!(idle(&mut bus));
    // The transmitter is off, so two characters fill the buffer and stay there.
    bus.write_address(BASE + reg::A_DATA, 1);
    bus.write_address(BASE + reg::A_DATA, 2);
    assert!(!idle(&mut bus));
    assert!(!idle(&mut bus));
}
