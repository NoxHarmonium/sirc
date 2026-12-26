//! The controller port registers (SIRCULAR manual, Controller Port Registers).

const CLKI_HZ: u32 = 10_738_635;

use std::cell::RefCell;
use std::rc::Rc;

use device_sircular::ports::PortDevice;
use device_sircular::{new_sircular_device, reg, SircularDevice};
use peripheral_bus::device::{BusAssertions, BusOperation, Device};
use peripheral_bus::memory_mapped_device::MemoryMapped;

/// The levels a port was told, one entry for each change: (clock, latch).
type Levels = Rc<RefCell<Vec<(bool, bool)>>>;

/// Writes down the lines and drives data low while the latch is low.
#[derive(Debug, Default)]
struct Probe {
    levels: Levels,
}

impl PortDevice for Probe {
    fn lines(&mut self, clock_high: bool, latch_high: bool) {
        let mut levels = self.levels.borrow_mut();
        if levels.last() != Some(&(clock_high, latch_high)) {
            levels.push((clock_high, latch_high));
        }
    }

    fn data_high(&self) -> bool {
        self.levels.borrow().last().is_some_and(|(_, latch)| *latch)
    }
}

fn device_with_probes() -> (SircularDevice, [Levels; 2]) {
    let mut device = new_sircular_device(CLKI_HZ);
    let probes = [Probe::default(), Probe::default()];
    let levels = [probes[0].levels.clone(), probes[1].levels.clone()];
    for (port, probe) in probes.into_iter().enumerate() {
        device.connect(port, Box::new(probe));
    }
    (device, levels)
}

fn last(levels: &Levels) -> (bool, bool) {
    *levels.borrow().last().unwrap()
}

#[test]
fn every_line_is_high_when_idle() {
    let (_device, levels) = device_with_probes();
    assert_eq!(last(&levels[0]), (true, true));
    assert_eq!(last(&levels[1]), (true, true));
}

#[test]
fn a_set_bit_pulls_its_line_low() {
    let (mut device, levels) = device_with_probes();
    for (bit, port1, port2) in [
        (0x01, (false, true), (true, true)),
        (0x02, (true, false), (true, true)),
        (0x04, (true, true), (false, true)),
        (0x08, (true, true), (true, false)),
    ] {
        device.write_address(reg::PORT_OUT, bit);
        assert_eq!(
            (last(&levels[0]), last(&levels[1])),
            (port1, port2),
            "bit {bit}"
        );
        assert_eq!(device.read_address(reg::PORT_OUT), bit);
    }
    device.write_address(reg::PORT_OUT, 0xFF);
    assert_eq!(device.read_address(reg::PORT_OUT), 0x0F);
}

#[test]
fn port_in_reads_both_data_lines_and_ctsa() {
    let mut device = new_sircular_device(CLKI_HZ);
    assert_eq!(device.read_address(reg::PORT_IN), 0b111);
    device.connect(1, Box::new(Probe::default()));
    assert_eq!(device.read_address(reg::PORT_IN), 0b111);
    device.write_address(reg::PORT_OUT, 0x08);
    assert_eq!(device.read_address(reg::PORT_IN), 0b101);
    // PORT_IN cannot be written.
    device.write_address(reg::PORT_IN, 0);
    assert_eq!(device.read_address(reg::PORT_IN), 0b101);
}

#[test]
fn in_serial_mode_port_out_leaves_port_2_alone() {
    let (mut device, levels) = device_with_probes();
    device.write_address(reg::PORT_OUT, 0x0F);
    device.write_address(reg::PORT_MODE, 0xFF);
    assert_eq!(device.read_address(reg::PORT_MODE), 0x01);
    assert_eq!(last(&levels[1]), (true, true));
    assert_eq!(last(&levels[0]), (false, false));
    device.write_address(reg::PORT_MODE, 0);
    assert_eq!(last(&levels[1]), (false, false));
}

#[test]
fn reset_releases_the_lines_and_leaves_the_controllers_in() {
    let (mut device, levels) = device_with_probes();
    device.write_address(reg::PORT_OUT, 0x0F);
    device.write_address(reg::PORT_MODE, 1);
    device.reset();
    assert_eq!(device.read_address(reg::PORT_OUT), 0);
    assert_eq!(device.read_address(reg::PORT_MODE), 0);
    for port in &levels {
        assert_eq!(last(port), (true, true));
    }
    device.write_address(reg::PORT_OUT, 0x01);
    assert_eq!(last(&levels[0]), (false, true));
}

/// Two writes, one straight after the other, are the shortest pulse a program can make. The manual
/// gives it as at least 186 ns, which is two cycles of the 10.74 MHz clock.
#[test]
fn the_shortest_pulse_lasts_two_cycles() {
    let (mut device, levels) = device_with_probes();
    let mut changes = Vec::new();
    let mut seen = levels[0].borrow().len();
    // Two accesses of two cycles each, with the lines looked at after every cycle.
    for (cycle, value) in [(0, 0x01), (1, 0x01), (2, 0x00), (3, 0x00)] {
        let _ = device.poll(
            BusAssertions {
                address: reg::PORT_OUT,
                data: value,
                op: BusOperation::Write,
                bus_access_strobe: true,
                ..BusAssertions::default()
            },
            true,
        );
        if levels[0].borrow().len() != seen {
            seen = levels[0].borrow().len();
            changes.push(cycle);
        }
    }
    assert_eq!(changes, [1, 3], "the line is low for 2 cycles");
}
