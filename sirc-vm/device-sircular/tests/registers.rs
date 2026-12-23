//! SIRCULAR's registers on the real `BusPeripheral` (SIRCULAR manual, Registers and Wait States).

const CLKI_HZ: u32 = 10_738_635;

use std::any::Any;

use device_sircular::{new_sircular_device, reg, ID_VALUE, TXRDY};
use peripheral_bus::device::{BusAssertions, BusOperation, Device};
use peripheral_bus::{new_bus_peripheral, BusPeripheral};

/// The first register: region 5.
const BASE: u32 = 0x00A0_0000;

/// A bus master that puts on the bus whatever the test hands to `poll_all`.
struct Master;

impl Device for Master {
    fn poll(&mut self, bus: BusAssertions, _selected: bool) -> BusAssertions {
        bus
    }
    fn as_any(&mut self) -> &mut dyn Any {
        self
    }
}

fn bus() -> BusPeripheral {
    let mut bus = new_bus_peripheral(Box::new(Master));
    bus.map_region("SIRCULAR", 5, true, Box::new(new_sircular_device(CLKI_HZ)));
    bus
}

/// One cycle of a CPU access.
fn cycle(bus: &mut BusPeripheral, address: u32, write: Option<u16>) -> BusAssertions {
    bus.poll_all(BusAssertions {
        address,
        bus_access_strobe: true,
        op: write.map_or(BusOperation::Read, |_| BusOperation::Write),
        data: write.unwrap_or(0),
        ..BusAssertions::default()
    })
}

/// A whole access, which must take two cycles. Returns what the device drove.
fn access(bus: &mut BusPeripheral, address: u32, write: Option<u16>) -> u16 {
    let first = cycle(bus, address, write);
    assert!(!first.bus_acknowledge, "BACK in the first cycle");
    assert!(!first.bus_error);
    let second = cycle(bus, address, write);
    assert!(second.bus_acknowledge, "no BACK in the second cycle");
    let data = second.data;
    let _ = bus.poll_all(BusAssertions::default());
    data
}

fn read(bus: &mut BusPeripheral, offset: u32) -> u16 {
    access(bus, BASE + offset, None)
}

fn write(bus: &mut BusPeripheral, offset: u32, value: u16) {
    let _ = access(bus, BASE + offset, Some(value));
}

#[test]
fn the_registers_have_their_reset_values() {
    let mut bus = bus();
    for offset in 0..19 {
        let expected = match offset {
            reg::ID => u16::from(ID_VALUE),
            reg::A_STATUS | reg::B_STATUS => u16::from(TXRDY),
            // Both data lines and CTSA are pulled up.
            reg::PORT_IN => 0x07,
            _ => 0,
        };
        assert_eq!(read(&mut bus, offset), expected, "offset {offset}");
    }
}

#[test]
fn the_masks_keep_their_two_bits() {
    let mut bus = bus();
    write(&mut bus, reg::A_IMASK, 0xFFFF);
    write(&mut bus, reg::B_IMASK, 0x0001);
    assert_eq!(read(&mut bus, reg::A_IMASK), 0x03);
    assert_eq!(read(&mut bus, reg::B_IMASK), 0x01);
}

#[test]
fn status_shows_a_channel_whose_enabled_condition_holds() {
    let mut bus = bus();
    // Nothing has arrived, so RXINT alone has nothing to show.
    write(&mut bus, reg::A_IMASK, 0x01);
    assert_eq!(read(&mut bus, reg::STATUS), 0);
    // The transmitter is ready from reset, so enabling TXINT shows at once.
    write(&mut bus, reg::B_IMASK, 0x02);
    assert_eq!(read(&mut bus, reg::STATUS), 0x02);
    write(&mut bus, reg::A_IMASK, 0x02);
    assert_eq!(read(&mut bus, reg::STATUS), 0x03);
}

#[test]
fn read_only_and_reserved_offsets_ignore_writes() {
    let mut bus = bus();
    for offset in [reg::ID, reg::STATUS, reg::A_STATUS, 2, 7, 19, 255] {
        let before = read(&mut bus, offset);
        write(&mut bus, offset, 0x00FF);
        assert_eq!(read(&mut bus, offset), before, "offset {offset}");
    }
}

#[test]
fn the_registers_repeat_through_the_region() {
    let mut bus = bus();
    write(&mut bus, reg::A_IMASK, 0x03);
    for address in [BASE + 0x100, BASE + 0x1_0000, BASE + 0x001F_FF00] {
        assert_eq!(access(&mut bus, address + reg::A_IMASK, None), 0x03);
    }
}

#[test]
fn a_reset_on_the_bus_puts_the_registers_back_and_drops_the_access() {
    let mut bus = bus();
    write(&mut bus, reg::A_IMASK, 0x03);
    let _ = cycle(&mut bus, BASE + reg::A_IMASK, Some(0x01));
    let _ = bus.poll_all(BusAssertions {
        reset_requested: true,
        ..BusAssertions::default()
    });
    // The reset unit holds RSTO for some cycles.
    for _ in 0..10 {
        let _ = bus.poll_all(BusAssertions::default());
    }
    assert_eq!(read(&mut bus, reg::A_IMASK), 0);
}

#[test]
fn an_abandoned_access_does_not_shorten_the_next() {
    let mut bus = bus();
    let _ = cycle(&mut bus, BASE, None);
    let _ = bus.poll_all(BusAssertions::default());
    assert_eq!(read(&mut bus, reg::ID), u16::from(ID_VALUE));
}

#[test]
fn a_host_access_reaches_the_same_registers() {
    let mut bus = bus();
    bus.write_address(BASE + reg::B_IMASK, 0xFF02);
    assert_eq!(bus.read_address(BASE + reg::B_IMASK), 0x02);
    assert_eq!(read(&mut bus, reg::B_IMASK), 0x02);
}
