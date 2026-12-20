//! The boot overlay (system manual, "The Vector Table and the Boot Overlay"), as a feature of the
//! bus: one region is answered by another region's device until a write clears it, and a reset
//! sets it again. The machine here is the shape of SIRCLE's, with working memory in region 0, the
//! system ROM in region 1 and the cartridge in region 2, but the bus knows only regions.

use std::{any::Any, cell::Cell, rc::Rc};

use peripheral_bus::{
    device::{BusAccessType, BusAssertions, BusOperation, Device},
    memory_mapped_device::new_stub_memory_mapped_device,
    new_bus_peripheral, BusPeripheral,
};

const RAM: usize = 0;
const ROM: usize = 1;
const CARTRIDGE: usize = 2;
const WORD: u32 = 0x10;

/// A word of the ROM that holds nothing the tests read, for the write that clears the overlay.
const ROM_WRITE: u32 = (ROM as u32) << 21 | 0x100;

const RAM_VALUE: u16 = 0x1111;
const ROM_VALUE: u16 = 0x2222;
const CARTRIDGE_VALUE: u16 = 0x3333;

/// A bus master that drives whatever the test last put on its pins.
struct Pins(Rc<Cell<BusAssertions>>);

impl Device for Pins {
    fn poll(&mut self, _: BusAssertions, _: bool) -> BusAssertions {
        self.0.get()
    }
    fn as_any(&mut self) -> &mut dyn Any {
        self
    }
}

struct Machine {
    bus: BusPeripheral,
    pins: Rc<Cell<BusAssertions>>,
}

impl Machine {
    fn new(cartridge: bool, rom: bool) -> Self {
        let pins = Rc::new(Cell::new(BusAssertions::default()));
        let mut bus = new_bus_peripheral(Box::new(Pins(pins.clone())));
        bus.map_region("RAM", RAM, true, Box::new(new_stub_memory_mapped_device()));
        bus.write_address(u32::from(WORD as u16), RAM_VALUE);
        if rom {
            bus.map_region("ROM", ROM, true, Box::new(new_stub_memory_mapped_device()));
            bus.write_address((ROM as u32) << 21 | WORD, ROM_VALUE);
        }
        if cartridge {
            bus.map_region(
                "CARTRIDGE",
                CARTRIDGE,
                false,
                Box::new(new_stub_memory_mapped_device()),
            );
            bus.load_binary_data_into_segment("CARTRIDGE", &[0; 0x20]);
        }
        bus.set_boot_overlay(RAM, &[CARTRIDGE, ROM], ROM);
        let mut machine = Self { bus, pins };
        if cartridge {
            // The cartridge is read-only to the CPU, so fill it through the host loader.
            let mut image = vec![0_u8; (WORD as usize + 1) * 2];
            image[WORD as usize * 2..].copy_from_slice(&CARTRIDGE_VALUE.to_be_bytes());
            machine
                .bus
                .load_binary_data_into_segment("CARTRIDGE", &image);
        }
        machine
    }

    /// One bus cycle with the given pins.
    fn cycle(&mut self, pins: BusAssertions) -> BusAssertions {
        self.pins.set(pins);
        self.bus.poll_all(BusAssertions::default())
    }

    fn read(&mut self, address: u32) -> BusAssertions {
        self.cycle(BusAssertions {
            address,
            op: BusOperation::Read,
            bus_access_strobe: true,
            bus_access_type: BusAccessType::DataRead,
            ..BusAssertions::default()
        })
    }

    fn write(&mut self, address: u32, data: u16) -> BusAssertions {
        self.cycle(BusAssertions {
            address,
            data,
            op: BusOperation::Write,
            bus_access_strobe: true,
            bus_access_type: BusAccessType::DataWrite,
            ..BusAssertions::default()
        })
    }

    /// Reset the devices on the bus, as RSTO does.
    fn reset(&mut self) {
        self.pins.set(BusAssertions::default());
        let _ = self.bus.poll_all(BusAssertions {
            reset_requested: true,
            ..BusAssertions::default()
        });
        // The reset is held for six cycles.
        for _ in 0..6 {
            let _ = self.cycle(BusAssertions::default());
        }
    }
}

const fn region_address(region: usize) -> u32 {
    (region as u32) << 21 | WORD
}

#[test]
fn the_overlay_is_set_at_the_start() {
    let machine = Machine::new(true, true);
    assert!(machine.bus.boot_overlay_active());
}

#[test]
fn while_it_is_set_the_cartridge_answers_in_region_0_and_the_working_memory_does_not() {
    let mut machine = Machine::new(true, true);
    let response = machine.read(WORD);
    assert!(response.bus_acknowledge);
    assert!(!response.bus_error);
    assert_eq!(response.data, CARTRIDGE_VALUE);
    // The same through the host, which sees what the CPU would.
    assert_eq!(machine.bus.read_address(WORD), CARTRIDGE_VALUE);
}

#[test]
fn every_segment_of_region_0_is_answered_by_the_cartridge() {
    let mut machine = Machine::new(true, true);
    for segment in [0_u32, 1, 17, 31] {
        assert_eq!(
            machine.read((segment << 16) | WORD).data,
            CARTRIDGE_VALUE,
            "segment {segment}"
        );
    }
}

#[test]
fn the_cartridge_and_rom_still_answer_in_their_own_regions_while_it_is_set() {
    let mut machine = Machine::new(true, true);
    assert_eq!(
        machine.read(region_address(CARTRIDGE)).data,
        CARTRIDGE_VALUE
    );
    assert_eq!(machine.read(region_address(ROM)).data, ROM_VALUE);
}

#[test]
fn with_no_cartridge_the_rom_answers_in_region_0() {
    let mut machine = Machine::new(false, true);
    assert_eq!(machine.read(WORD).data, ROM_VALUE);
}

#[test]
fn with_neither_a_cycle_to_region_0_is_a_bus_error() {
    let mut machine = Machine::new(false, false);
    let response = machine.read(WORD);
    assert!(response.bus_error);
    assert!(!response.bus_acknowledge);
}

#[test]
fn a_write_to_the_rom_region_clears_it_and_the_working_memory_answers() {
    let mut machine = Machine::new(true, true);
    assert!(machine.write(ROM_WRITE, 0xFFFF).bus_acknowledge);
    assert!(!machine.bus.boot_overlay_active());
    assert_eq!(machine.read(WORD).data, RAM_VALUE);
    assert_eq!(machine.bus.read_address(WORD), RAM_VALUE);
    // The cartridge and the ROM answer only in their own regions now.
    assert_eq!(
        machine.read(region_address(CARTRIDGE)).data,
        CARTRIDGE_VALUE
    );
    assert_eq!(machine.read(region_address(ROM)).data, ROM_VALUE);
}

#[test]
fn the_cycle_that_clears_it_still_sees_the_rom_and_the_next_sees_the_ram() {
    let mut machine = Machine::new(false, true);
    let clearing = machine.write(ROM_WRITE, 0);
    assert!(clearing.bus_acknowledge);
    assert_eq!(machine.read(WORD).data, RAM_VALUE);
}

#[test]
fn nothing_else_clears_it() {
    let mut machine = Machine::new(true, true);
    // A read of the ROM, a write to the cartridge's region and to the overlaid region itself.
    let _ = machine.read(region_address(ROM));
    let _ = machine.write(region_address(CARTRIDGE), 1);
    let _ = machine.write(WORD, 1);
    // A cycle with no strobe, with the address of the ROM on the bus.
    let _ = machine.cycle(BusAssertions {
        address: region_address(ROM),
        op: BusOperation::Write,
        ..BusAssertions::default()
    });
    assert!(machine.bus.boot_overlay_active());
    assert_eq!(machine.read(WORD).data, CARTRIDGE_VALUE);
}

#[test]
fn a_reset_sets_it_again() {
    let mut machine = Machine::new(true, true);
    let _ = machine.write(ROM_WRITE, 0);
    assert_eq!(machine.read(WORD).data, RAM_VALUE);
    machine.reset();
    assert!(machine.bus.boot_overlay_active());
    assert_eq!(machine.read(WORD).data, CARTRIDGE_VALUE);
}

#[test]
fn a_reset_leaves_the_working_memory_as_it_was() {
    let mut machine = Machine::new(true, true);
    let _ = machine.write(ROM_WRITE, 0);
    let _ = machine.write(WORD, 0x5A5A);
    machine.reset();
    let _ = machine.write(ROM_WRITE, 0);
    assert_eq!(machine.read(WORD).data, 0x5A5A);
}

#[test]
#[should_panic(expected = "already a boot overlay")]
fn there_is_one_overlay() {
    let mut machine = Machine::new(true, true);
    machine.bus.set_boot_overlay(RAM, &[ROM], ROM);
}

#[test]
#[should_panic(expected = "cannot be answered by the region it replaces")]
fn a_region_cannot_replace_itself() {
    let mut bus = new_bus_peripheral(Box::new(Pins(Rc::new(Cell::new(BusAssertions::default())))));
    bus.set_boot_overlay(RAM, &[RAM], ROM);
}

#[test]
fn a_segment_mapped_inside_the_replaced_region_is_replaced_too() {
    // A device mapped with `map_segment` instead of `map_region`, in the overlaid region.
    let pins = Rc::new(Cell::new(BusAssertions::default()));
    let mut bus = new_bus_peripheral(Box::new(Pins(pins.clone())));
    bus.map_segment(
        "LEGACY",
        0,
        0xFFFF,
        true,
        Box::new(new_stub_memory_mapped_device()),
    );
    bus.write_address(WORD, 0x4444);
    bus.map_region(
        "CARTRIDGE",
        CARTRIDGE,
        true,
        Box::new(new_stub_memory_mapped_device()),
    );
    bus.write_address((CARTRIDGE as u32) << 21 | WORD, CARTRIDGE_VALUE);
    bus.map_region("ROM", ROM, true, Box::new(new_stub_memory_mapped_device()));
    bus.set_boot_overlay(RAM, &[CARTRIDGE, ROM], ROM);
    let mut machine = Machine { bus, pins };
    // The CPU gets the cartridge's word alone, not the two ORed together (0x4444 and 0x3333 share
    // no bits), and the host agrees.
    assert_eq!(machine.read(WORD).data, CARTRIDGE_VALUE);
    assert_eq!(machine.bus.read_address(WORD), CARTRIDGE_VALUE);
    // Once the overlay is clear, the legacy device answers.
    let _ = machine.write(ROM_WRITE, 0);
    assert_eq!(machine.read(WORD).data, 0x4444);
}

#[test]
#[should_panic(expected = "cannot be to the region it replaces")]
fn the_clearing_write_cannot_be_to_the_replaced_region() {
    let mut bus = new_bus_peripheral(Box::new(Pins(Rc::new(Cell::new(BusAssertions::default())))));
    bus.set_boot_overlay(RAM, &[CARTRIDGE], RAM);
}
