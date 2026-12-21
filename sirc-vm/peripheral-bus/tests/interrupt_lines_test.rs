//! The interrupt lines (system manual, "Interrupt Lines"): five open-drain inputs of the CPU. A
//! line is asserted while any device asserts it, and a device that holds one between polls
//! (a lazy device) keeps it up on the cycles the bus does not poll it.

use std::{any::Any, cell::Cell, rc::Rc};

use peripheral_bus::{
    device::{BusAssertions, Cycle, Device, InterruptLine},
    memory_mapped_device::{new_stub_memory_mapped_device, MemoryMapped, MemoryMappedDevice},
    new_bus_peripheral, BusPeripheral,
};

/// A bus master that drives nothing.
struct Idle;

impl Device for Idle {
    fn poll(&mut self, _: BusAssertions, _: bool) -> BusAssertions {
        BusAssertions::default()
    }
    fn as_any(&mut self) -> &mut dyn Any {
        self
    }
}

/// A device that holds the pins its test set, polled on every cycle.
struct Source(Rc<Cell<u8>>);

impl Device for Source {
    fn poll(&mut self, _: BusAssertions, _: bool) -> BusAssertions {
        BusAssertions {
            interrupt_assertion: self.0.get(),
            ..BusAssertions::default()
        }
    }
    fn as_any(&mut self) -> &mut dyn Any {
        self
    }
}

impl MemoryMapped for Source {
    fn read_address(&self, _: u32) -> u16 {
        0
    }
    fn write_address(&mut self, _: u32, _: u16) {}
}

impl MemoryMappedDevice for Source {}

/// The same, but lazy: it is polled once and then says what it holds.
struct LazySource {
    pins: Rc<Cell<u8>>,
    polls: Rc<Cell<u32>>,
}

impl Device for LazySource {
    fn poll(&mut self, _: BusAssertions, _: bool) -> BusAssertions {
        self.polls.set(self.polls.get() + 1);
        BusAssertions {
            interrupt_assertion: self.pins.get(),
            ..BusAssertions::default()
        }
    }
    fn lazy_polling(&self) -> bool {
        true
    }
    fn next_event_cycle(&self, _: Cycle) -> Option<Cycle> {
        None
    }
    fn held_outputs(&self) -> BusAssertions {
        BusAssertions {
            interrupt_assertion: self.pins.get(),
            ..BusAssertions::default()
        }
    }
    fn as_any(&mut self) -> &mut dyn Any {
        self
    }
}

impl MemoryMapped for LazySource {
    fn read_address(&self, _: u32) -> u16 {
        0
    }
    fn write_address(&mut self, _: u32, _: u16) {}
}

impl MemoryMappedDevice for LazySource {}

fn lines(bus: &mut BusPeripheral) -> u8 {
    bus.poll_all(BusAssertions::default()).interrupt_assertion
}

#[test]
fn the_lines_have_the_levels_and_pins_the_manual_gives() {
    let table = [
        (InterruptLine::Irq1, 1, 0b0_0001),
        (InterruptLine::Irq2, 2, 0b0_0010),
        (InterruptLine::Irq3, 3, 0b0_0100),
        (InterruptLine::Irq4, 4, 0b0_1000),
        (InterruptLine::Nmi, 5, 0b1_0000),
    ];
    for (line, level, pin) in table {
        assert_eq!(line.level(), level, "{line:?}");
        assert_eq!(line.pin(), pin, "{line:?}");
        assert_eq!(InterruptLine::from_level(level), Some(line));
        assert_eq!(line.is_level_sensitive(), level != 5, "{line:?}");
    }
    assert_eq!(InterruptLine::from_level(0), None);
    assert_eq!(InterruptLine::from_level(6), None);
    assert_eq!(
        InterruptLine::MASKABLE.map(InterruptLine::level),
        [1, 2, 3, 4]
    );
}

#[test]
fn a_line_is_asserted_while_any_device_asserts_it() {
    let (a, b) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
    let mut bus = new_bus_peripheral(Box::new(Idle));
    bus.map_region("A", 3, true, Box::new(Source(a.clone())));
    bus.map_region("B", 4, true, Box::new(Source(b.clone())));
    assert_eq!(lines(&mut bus), 0);

    // Two devices share IRQ2 (open drain): it is up until both have released it.
    a.set(InterruptLine::Irq2.pin());
    b.set(InterruptLine::Irq2.pin() | InterruptLine::Irq4.pin());
    assert_eq!(lines(&mut bus), 0b0_1010);
    a.set(0);
    assert_eq!(lines(&mut bus), 0b0_1010);
    b.set(InterruptLine::Irq4.pin());
    assert_eq!(lines(&mut bus), 0b0_1000);
    b.set(0);
    assert_eq!(lines(&mut bus), 0);
}

#[test]
fn a_lazy_device_keeps_its_line_up_on_the_cycles_it_is_not_polled() {
    let pins = Rc::new(Cell::new(0));
    let polls = Rc::new(Cell::new(0));
    let mut bus = new_bus_peripheral(Box::new(Idle));
    bus.map_region(
        "LAZY",
        5,
        true,
        Box::new(LazySource {
            pins: pins.clone(),
            polls: polls.clone(),
        }),
    );
    bus.map_region("OTHER", 6, true, Box::new(new_stub_memory_mapped_device()));

    // The first poll finds it quiet. It says it has nothing due, so it is not polled again.
    assert_eq!(lines(&mut bus), 0);
    pins.set(InterruptLine::Irq3.pin());
    // Being written to wakes it for one poll, which finds the line up.
    bus.write_address(5 << 21, 1);
    assert_eq!(lines(&mut bus), InterruptLine::Irq3.pin());
    // After that it is not polled, and the bus holds the line up for it on every cycle.
    let polled = polls.get();
    for _ in 0..20 {
        assert_eq!(lines(&mut bus), InterruptLine::Irq3.pin());
    }
    assert_eq!(
        polls.get(),
        polled,
        "it was polled on a cycle it had nothing due"
    );
}
