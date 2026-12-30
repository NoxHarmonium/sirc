//! The SIRCLE machine configuration: what is in each region, the boot overlay, and a real boot
//! from the reset vector in a cartridge or a ROM.

use device_cpu::{
    coprocessors::processing_unit::{
        definitions::{ConditionFlags, ImmediateInstructionData, Instruction, InstructionData},
        encoding::encode_instruction,
    },
    new_cpu_peripheral,
    registers::{AddressRegisterName, RegisterName},
};
use device_debug::new_debug_device;
use device_ram::new_ram_device_with_latency;
use device_sircular::{new_sircular_device, ID_VALUE};
use peripheral_bus::clock::Region;
use peripheral_bus::{
    device::BusAssertions, new_bus_peripheral, timing::WORKING_MEMORY_CYCLES, BusPeripheral,
};
use sircle_machine::{
    read_save_ram, ExtraRam, SaveRam, Sircle, AUDIO_ADDRESS, CARTRIDGE, DEBUG_ADDRESS,
    SAVE_RAM_LOWEST_ADDRESS, SIMULATOR_BASE, SIRCULAR_ADDRESS, VIDEO_ADDRESS,
};

const CARTRIDGE_BASE: u32 = 2 << 21;
const ROM_BASE: u32 = 1 << 21;
/// Where the program is in its own region, a few words after the vectors.
const CODE: u32 = 0x10;

fn image(words: &[(u32, u16)]) -> Vec<u8> {
    let mut bytes = vec![0_u8; 0x400];
    for (word, value) in words {
        bytes[*word as usize * 2..*word as usize * 2 + 2].copy_from_slice(&value.to_be_bytes());
    }
    bytes
}

fn store(register: RegisterName, offset: u16, address: AddressRegisterName) -> Vec<u8> {
    encode_instruction(&InstructionData::Immediate(ImmediateInstructionData {
        op_code: Instruction::StoreRegisterToIndirectImmediate,
        register: register.to_register_index(),
        value: offset,
        condition_flag: ConditionFlags::Always,
        additional_flags: address.to_register_index(),
    }))
    .to_vec()
}

/// A cartridge whose reset vector is the start of its code, which writes to the ROM region (to
/// clear the overlay) and then stores a word to working memory.
fn booting_cartridge() -> Vec<u8> {
    let mut cartridge = image(&[
        (0, (CARTRIDGE_BASE >> 16) as u16),
        (1, CODE as u16),
        (3, 0x00C0), // A word in the vector table that the RAM will not have
    ]);
    // STOR r1,(#0,a) with a in the ROM region, then STOR r2,(#5,s) with s in working memory.
    let code: Vec<u8> = [
        store(RegisterName::R1, 0, AddressRegisterName::Address),
        store(RegisterName::R2, 5, AddressRegisterName::StackPointer),
    ]
    .concat();
    cartridge[CODE as usize * 2..CODE as usize * 2 + code.len()].copy_from_slice(&code);
    cartridge
}

fn machine_bus(sircle: Sircle) -> BusPeripheral {
    let mut cpu = new_cpu_peripheral();
    cpu.registers.sr = 0;
    cpu.registers.ah = (ROM_BASE >> 16) as u16;
    cpu.registers.al = 0x0100;
    cpu.registers.sh = 0;
    cpu.registers.sl = 0x0200;
    cpu.registers.r1 = 0x1111;
    cpu.registers.r2 = 0xBEEF;
    // Jump to the reset vector, as the VM does.
    cpu.reset();
    let mut bus = new_bus_peripheral(Box::new(cpu));
    sircle.map_onto(&mut bus).unwrap();
    bus
}

fn run(bus: &mut BusPeripheral, polls: usize) {
    let mut response = BusAssertions::default();
    for _ in 0..polls {
        response = bus.poll_all(response);
        assert!(!response.bus_error, "bus error");
        assert!(!response.bus_protection_error);
    }
}

#[test]
fn a_cartridge_boots_through_the_overlay_and_clears_it_by_writing_to_the_rom_region() {
    let mut bus = machine_bus(Sircle {
        rom: Some(vec![0; 0x100]),
        cartridge: Some(booting_cartridge()),
        ..Sircle::default()
    });
    assert!(bus.boot_overlay_active());
    // The cartridge's vector table is what answers at address 0.
    assert_eq!(bus.read_address(3), 0x00C0);
    run(&mut bus, 80);
    assert!(!bus.boot_overlay_active());
    // The program wrote to working memory, which is what answers at address 0 now.
    assert_eq!(bus.read_address(0x205), 0xBEEF);
    assert_eq!(bus.read_address(3), 0);
    // The cartridge is untouched and still answers in its own region.
    assert_eq!(bus.read_address(CARTRIDGE_BASE + 3), 0x00C0);
}

#[test]
fn with_no_cartridge_the_rom_is_what_boots() {
    let mut rom = booting_cartridge();
    // The same program, with the vector pointing into the ROM's own region.
    rom[0..2].copy_from_slice(&((ROM_BASE >> 16) as u16).to_be_bytes());
    let mut bus = machine_bus(Sircle {
        rom: Some(rom),
        ..Sircle::default()
    });
    assert_eq!(bus.read_address(3), 0x00C0);
    run(&mut bus, 80);
    assert!(!bus.boot_overlay_active());
    assert_eq!(bus.read_address(0x205), 0xBEEF);
    assert_eq!(bus.read_address(ROM_BASE + 3), 0x00C0);
}

#[test]
fn the_rom_ignores_the_write_that_clears_the_overlay() {
    let mut bus = machine_bus(Sircle {
        rom: Some(vec![0; 0x100]),
        cartridge: Some(booting_cartridge()),
        ..Sircle::default()
    });
    run(&mut bus, 80);
    // The program stored r1 (0x1111) at ROM word 0x100, which the ROM did not keep.
    assert_eq!(bus.read_address(ROM_BASE + 0x100), 0);
}

#[test]
fn nothing_answers_the_reset_vector_without_a_rom_or_a_cartridge() {
    let mut bus = new_bus_peripheral(Box::new(new_cpu_peripheral()));
    let error = Sircle::default().map_onto(&mut bus).unwrap_err();
    assert!(error.contains("--cartridge or --rom"), "{error}");
}

#[test]
fn extra_ram_can_only_go_in_region_7() {
    for address in [0x0001_0000, 0x0060_0000, 0x00C0_0000] {
        let mut bus = new_bus_peripheral(Box::new(new_cpu_peripheral()));
        let error = Sircle {
            rom: Some(vec![0; 2]),
            extra_ram: vec![ExtraRam {
                label: "x".into(),
                address,
                size: 0xFFFF,
                writable: true,
            }],
            ..Sircle::default()
        }
        .map_onto(&mut bus)
        .unwrap_err();
        assert!(error.contains("region 7"), "{error}");
    }
    let mut bus = new_bus_peripheral(Box::new(new_cpu_peripheral()));
    Sircle {
        rom: Some(vec![0; 2]),
        extra_ram: vec![ExtraRam {
            label: "x".into(),
            address: SIMULATOR_BASE + 0x2_0000,
            size: 0xFFFF,
            writable: true,
        }],
        ..Sircle::default()
    }
    .map_onto(&mut bus)
    .unwrap();
    bus.write_address(SIMULATOR_BASE + 0x2_0001, 0x1234);
    assert_eq!(bus.read_address(SIMULATOR_BASE + 0x2_0001), 0x1234);
}

/// The cartridge is 2M words. `last_word` is what its last word holds.
fn full_cartridge(last_word: u16) -> Vec<u8> {
    let mut cartridge = vec![0_u8; 0x40_0000];
    cartridge[0x3F_FFFE..].copy_from_slice(&last_word.to_be_bytes());
    cartridge
}

#[test]
fn an_image_larger_than_the_cartridge_is_refused() {
    let mut bus = new_bus_peripheral(Box::new(new_cpu_peripheral()));
    let error = Sircle {
        cartridge: Some(vec![0; 0x40_0002]),
        ..Sircle::default()
    }
    .map_onto(&mut bus)
    .unwrap_err();
    assert!(error.contains(CARTRIDGE), "{error}");
}

#[test]
fn the_system_rom_is_still_one_segment() {
    let mut bus = new_bus_peripheral(Box::new(new_cpu_peripheral()));
    let error = Sircle {
        rom: Some(vec![0; 0x2_0002]),
        ..Sircle::default()
    }
    .map_onto(&mut bus)
    .unwrap_err();
    assert!(error.contains("SYSTEM_ROM"), "{error}");
}

#[test]
fn a_cartridge_fills_its_region_and_does_not_repeat() {
    let mut bus = new_bus_peripheral(Box::new(new_cpu_peripheral()));
    let mut cartridge = full_cartridge(0xCAFE);
    // The first word of each segment of the region holds the number of the segment.
    for segment in 0..32_usize {
        cartridge[segment * 0x2_0000..segment * 0x2_0000 + 2]
            .copy_from_slice(&(segment as u16 + 1).to_be_bytes());
    }
    Sircle {
        cartridge: Some(cartridge),
        ..Sircle::default()
    }
    .map_onto(&mut bus)
    .unwrap();
    for segment in 0..32_u32 {
        assert_eq!(
            bus.read_address(CARTRIDGE_BASE + (segment << 16)),
            segment as u16 + 1,
            "segment {segment}"
        );
    }
    assert_eq!(bus.read_address(CARTRIDGE_BASE + 0x1F_FFFF), 0xCAFE);
    // Nothing in the next region's first word came from the cartridge.
    assert_eq!(bus.read_address(CARTRIDGE_BASE + 0x1F_FFFE), 0);
}

#[test]
fn a_cartridge_can_boot_into_code_beyond_its_first_segment() {
    // The same program as `booting_cartridge`, placed in segment 0x12 of the region.
    let code_at = 0x12_0000 + CODE as usize;
    let mut cartridge = vec![0_u8; 0x25_0000];
    let small = booting_cartridge();
    cartridge[0..2].copy_from_slice(&(((CARTRIDGE_BASE >> 16) + 0x12) as u16).to_be_bytes());
    cartridge[2..4].copy_from_slice(&(CODE as u16).to_be_bytes());
    cartridge[code_at * 2..code_at * 2 + 8]
        .copy_from_slice(&small[CODE as usize * 2..CODE as usize * 2 + 8]);
    let mut bus = machine_bus(Sircle {
        rom: Some(vec![0; 0x100]),
        cartridge: Some(cartridge),
        ..Sircle::default()
    });
    run(&mut bus, 100);
    assert!(!bus.boot_overlay_active());
    assert_eq!(bus.read_address(0x205), 0xBEEF);
}

#[test]
fn region_6_and_7_are_a_bus_error_except_for_the_simulator_devices() {
    use peripheral_bus::device::{BusOperation, Device};
    use std::{any::Any, cell::Cell, rc::Rc};

    struct Pins(Rc<Cell<BusAssertions>>);
    impl Device for Pins {
        fn poll(&mut self, _: BusAssertions, _: bool) -> BusAssertions {
            self.0.get()
        }
        fn as_any(&mut self) -> &mut dyn Any {
            self
        }
    }

    let pins = Rc::new(Cell::new(BusAssertions::default()));
    let mut bus = new_bus_peripheral(Box::new(Pins(pins.clone())));
    Sircle {
        rom: Some(vec![0; 2]),
        debug: Some(Box::new(new_debug_device())),
        ..Sircle::default()
    }
    .map_onto(&mut bus)
    .unwrap();
    for (address, bus_error) in [
        (DEBUG_ADDRESS, false),
        (DEBUG_ADDRESS + 3, false),
        (0x00C0_0000, true),
        (SIMULATOR_BASE, true),
        (SIMULATOR_BASE + 0x5_0000, true),
        (0x00FF_FFFF, true),
    ] {
        // Address 0x...0003 of the debug device is a plain register.
        pins.set(BusAssertions {
            address,
            op: BusOperation::Read,
            bus_access_strobe: true,
            ..BusAssertions::default()
        });
        let response = bus.poll_all(BusAssertions::default());
        assert_eq!(response.bus_error, bus_error, "{address:#010x}");
    }
}

fn extra(label: &str, address: u32, size: u32) -> ExtraRam {
    ExtraRam {
        label: label.into(),
        address,
        size,
        writable: true,
    }
}

fn map_with(sircle: Sircle) -> Result<(), String> {
    let mut bus = new_bus_peripheral(Box::new(new_cpu_peripheral()));
    sircle.map_onto(&mut bus)
}

#[test]
fn extra_ram_cannot_overlap_the_simulator_devices_or_other_extra_ram() {
    let with = |extra_ram: Vec<ExtraRam>| Sircle {
        rom: Some(vec![0; 2]),
        debug: Some(Box::new(new_debug_device())),
        extra_ram,
        ..Sircle::default()
    };
    // Over the debug device, where a scratch write could also trigger its exit register.
    let error = map_with(with(vec![extra("scratch", DEBUG_ADDRESS, 0xFFFF)])).unwrap_err();
    assert!(
        error.contains("scratch") && error.contains("overlap"),
        "{error}"
    );
    let error = map_with(with(vec![extra("scratch", DEBUG_ADDRESS + 7, 0x10)])).unwrap_err();
    assert!(error.contains("overlap"), "{error}");
    // Over another extra segment, by one word.
    let error = map_with(with(vec![
        extra("a", SIMULATOR_BASE + 0x2_0000, 0x1_0000),
        extra("b", SIMULATOR_BASE + 0x2_FFFF, 0x1_0000),
    ]))
    .unwrap_err();
    assert!(error.contains("overlap"), "{error}");
    // Beside them, end to end, is fine.
    map_with(with(vec![
        extra("a", SIMULATOR_BASE + 0x2_0000, 0x1_0000),
        extra("b", SIMULATOR_BASE + 0x3_0000, 0x1_0000),
    ]))
    .unwrap();
    // The debug device is only there if it was asked for.
    map_with(Sircle {
        rom: Some(vec![0; 2]),
        extra_ram: vec![extra("scratch", DEBUG_ADDRESS, 0xFFFF)],
        ..Sircle::default()
    })
    .unwrap();
}

#[test]
fn extra_ram_may_run_to_the_last_word_of_the_address_space() {
    for size in [0xFFFF, 0x1_0000] {
        map_with(Sircle {
            rom: Some(vec![0; 2]),
            extra_ram: vec![extra("top", 0x00FF_0000, size)],
            ..Sircle::default()
        })
        .unwrap();
    }
    for (address, size) in [(0x00FF_0000, 0x1_0001), (0x00FF_FFFF, 2), (0x00DF_FFFF, 2)] {
        let error = map_with(Sircle {
            rom: Some(vec![0; 2]),
            extra_ram: vec![extra("top", address, size)],
            ..Sircle::default()
        })
        .unwrap_err();
        assert!(
            error.contains("region 7"),
            "{address:#x} {size:#x}: {error}"
        );
    }
}

#[test]
fn a_cartridge_only_machine_is_allowed_and_the_clearing_write_is_a_bus_error() {
    use peripheral_bus::device::{BusOperation, Device};
    use std::{any::Any, cell::Cell, rc::Rc};

    struct Pins(Rc<Cell<BusAssertions>>);
    impl Device for Pins {
        fn poll(&mut self, _: BusAssertions, _: bool) -> BusAssertions {
            self.0.get()
        }
        fn as_any(&mut self) -> &mut dyn Any {
            self
        }
    }

    let pins = Rc::new(Cell::new(BusAssertions::default()));
    let mut bus = new_bus_peripheral(Box::new(Pins(pins.clone())));
    Sircle {
        cartridge: Some(booting_cartridge()),
        ..Sircle::default()
    }
    .map_onto(&mut bus)
    .unwrap();
    // The clearing write goes to region 1, which nothing answers: the overlay is cleared, as the
    // decoder does it, but the cycle is a bus error.
    pins.set(BusAssertions {
        address: ROM_BASE,
        op: BusOperation::Write,
        bus_access_strobe: true,
        ..BusAssertions::default()
    });
    assert!(bus.poll_all(BusAssertions::default()).bus_error);
    assert!(!bus.boot_overlay_active());
}

#[test]
fn extra_ram_cannot_take_the_name_of_a_built_in_device_or_of_another_segment() {
    for label in [
        "CARTRIDGE",
        "SYSTEM_ROM",
        "WORKING_MEMORY",
        "DEBUG",
        "VIDEO",
    ] {
        let error = map_with(Sircle {
            rom: Some(vec![0; 2]),
            extra_ram: vec![extra(label, SIMULATOR_BASE + 0x2_0000, 0x10)],
            ..Sircle::default()
        })
        .unwrap_err();
        assert!(error.contains("built-in"), "{label}: {error}");
    }
    let error = map_with(Sircle {
        rom: Some(vec![0; 2]),
        extra_ram: vec![
            extra("same", SIMULATOR_BASE + 0x2_0000, 0x10),
            extra("same", SIMULATOR_BASE + 0x3_0000, 0x10),
        ],
        ..Sircle::default()
    })
    .unwrap_err();
    assert!(error.contains("two extra segments"), "{error}");
}

#[test]
fn a_file_for_a_ram_segment_must_name_one_and_fit_in_it() {
    let machine = Sircle {
        rom: Some(vec![0; 2]),
        extra_ram: vec![extra("small", SIMULATOR_BASE + 0x2_0000, 16)],
        ..Sircle::default()
    };
    machine.check_ram_file("small", 32).unwrap();
    machine.check_ram_file("small", 0).unwrap();
    machine.check_ram_file("WORKING_MEMORY", 0x2_0000).unwrap();
    // One word too many for the segment, and one byte too many for working memory.
    let error = machine.check_ram_file("small", 34).unwrap_err();
    assert!(
        error.contains("small") && error.contains("16 words"),
        "{error}"
    );
    assert!(machine.check_ram_file("WORKING_MEMORY", 0x2_0001).is_err());
    // The ROM and the cartridge are not RAM.
    let error = machine.check_ram_file("CARTRIDGE", 0).unwrap_err();
    assert!(
        error.contains("small, ") || error.contains("WORKING_MEMORY"),
        "{error}"
    );
}

#[test]
fn the_video_segment_answers_every_word_of_its_offset_and_nothing_beyond() {
    use peripheral_bus::{
        device::{BusOperation, Device},
        memory_mapped_device::{MemoryMapped, MemoryMappedDevice},
    };
    use std::{any::Any, cell::Cell, rc::Rc};

    struct Pins(Rc<Cell<BusAssertions>>);
    impl Device for Pins {
        fn poll(&mut self, _: BusAssertions, _: bool) -> BusAssertions {
            self.0.get()
        }
        fn as_any(&mut self) -> &mut dyn Any {
            self
        }
    }
    // Stands in for the video device: it accepts every offset a 16 bit address can make
    struct Video;
    impl MemoryMapped for Video {
        fn read_address(&self, _: u32) -> u16 {
            0
        }
        fn write_address(&mut self, _: u32, _: u16) {}
    }
    impl Device for Video {
        fn poll(&mut self, _: BusAssertions, selected: bool) -> BusAssertions {
            BusAssertions {
                device_was_activated: selected,
                ..BusAssertions::default()
            }
        }
        fn as_any(&mut self) -> &mut dyn Any {
            self
        }
    }
    impl MemoryMappedDevice for Video {}

    let pins = Rc::new(Cell::new(BusAssertions::default()));
    let mut bus = new_bus_peripheral(Box::new(Pins(pins.clone())));
    Sircle {
        rom: Some(vec![0; 2]),
        video: Some(Box::new(Video)),
        ..Sircle::default()
    }
    .map_onto(&mut bus)
    .unwrap();
    for (offset, answers) in [(0, true), (0x8000, true), (0xFFFF, true), (0x1_0000, false)] {
        pins.set(BusAssertions {
            address: VIDEO_ADDRESS + offset,
            op: BusOperation::Read,
            bus_access_strobe: true,
            ..BusAssertions::default()
        });
        let response = bus.poll_all(BusAssertions::default());
        assert_eq!(response.bus_error, !answers, "offset {offset:#x}");
    }
}

#[test]
fn the_audio_segment_is_at_0x0080_0000_and_answers_every_word_of_its_offset_and_nothing_beyond() {
    use device_sircas::{new_audio_device, Policy};
    use peripheral_bus::device::{BusOperation, Device};
    use std::{any::Any, cell::Cell, rc::Rc};

    struct Pins(Rc<Cell<BusAssertions>>);
    impl Device for Pins {
        fn poll(&mut self, _: BusAssertions, _: bool) -> BusAssertions {
            self.0.get()
        }
        fn as_any(&mut self) -> &mut dyn Any {
            self
        }
    }
    assert_eq!(AUDIO_ADDRESS, 0x0080_0000);

    let pins = Rc::new(Cell::new(BusAssertions::default()));
    let mut bus = new_bus_peripheral(Box::new(Pins(pins.clone())));
    Sircle {
        rom: Some(vec![0; 2]),
        audio: Some(Box::new(new_audio_device(Policy::default()))),
        ..Sircle::default()
    }
    .map_onto(&mut bus)
    .unwrap();
    // A register, the last reserved offset, the start and the end of the window, and the first
    // offset past the segment
    for (offset, answers) in [
        (0, true),
        (0x7FFF, true),
        (0x8000, true),
        (0xFFFF, true),
        (0x1_0000, false),
    ] {
        pins.set(BusAssertions {
            address: AUDIO_ADDRESS + offset,
            op: BusOperation::Read,
            bus_access_strobe: true,
            ..BusAssertions::default()
        });
        let response = bus.poll_all(BusAssertions::default());
        assert_eq!(response.bus_error, !answers, "offset {offset:#x}");
        // Let a window access finish before the next one
        pins.set(BusAssertions::default());
        for _ in 0..8 {
            let _ = bus.poll_all(BusAssertions::default());
        }
    }
}

#[test]
fn sircular_answers_in_region_5() {
    let mut bus = machine_bus(Sircle {
        cartridge: Some(booting_cartridge()),
        sircular: Some(Box::new(new_sircular_device(Region::Ntsc.clki_hz()))),
        ..Sircle::default()
    });
    assert_eq!(bus.read_address(SIRCULAR_ADDRESS), u16::from(ID_VALUE));
}

/// The system manual counts a controller pass as 48 loads and stores, each 8 cycles from working
/// memory plus the register's one wait state, 432 cycles in all (SIRCLE system manual, The
/// Controller Ports).
#[test]
fn an_access_to_sircular_from_working_memory_takes_nine_cycles() {
    let mut cpu = new_cpu_peripheral();
    cpu.registers.sr = 0;
    cpu.registers.ah = (SIRCULAR_ADDRESS >> 16) as u16;
    cpu.registers.al = 0;
    cpu.reset();
    let mut bus = new_bus_peripheral(Box::new(cpu));
    bus.map_region(
        "RAM",
        0,
        true,
        Box::new(new_ram_device_with_latency(WORKING_MEMORY_CYCLES)),
    );
    bus.map_region(
        "SIRCULAR",
        5,
        true,
        Box::new(new_sircular_device(Region::Ntsc.clki_hz())),
    );
    // The reset vector, then two stores to PORT_OUT through `a`.
    let stores: Vec<u8> = [
        store(RegisterName::R1, 16, AddressRegisterName::Address),
        store(RegisterName::R1, 16, AddressRegisterName::Address),
    ]
    .concat();
    bus.write_address(1, 0x0300);
    for (word, pair) in (0x0300..).zip(stores.chunks(2)) {
        bus.write_address(word, u16::from_be_bytes([pair[0], pair[1]]));
    }

    // The cycle each SYNC rises: the reset vector's dispatch, then each instruction.
    let mut starts = Vec::new();
    let mut syncing = false;
    let mut response = BusAssertions::default();
    while starts.len() < 4 {
        response = bus.poll_all(response);
        if response.instruction_sync && !syncing {
            starts.push(bus.cycle().0);
        }
        syncing = response.instruction_sync;
        assert!(bus.cycle().0 < 1000, "the stores never ran");
    }
    assert_eq!(starts[2] - starts[1], 9);
    assert_eq!(starts[3] - starts[2], 9);
}

const SAVE_WORDS: u32 = 0x100;

/// Stores r2 (0xBEEF) to the word at `a`, which `save_machine` points at the save RAM.
fn saving_cartridge() -> Vec<u8> {
    let mut cartridge = image(&[(0, (CARTRIDGE_BASE >> 16) as u16), (1, CODE as u16)]);
    let code = store(RegisterName::R2, 3, AddressRegisterName::Address);
    cartridge[CODE as usize * 2..CODE as usize * 2 + code.len()].copy_from_slice(&code);
    cartridge
}

fn save_machine(contents: Vec<u8>, force_eager: bool) -> BusPeripheral {
    let mut cpu = new_cpu_peripheral();
    cpu.registers.sr = 0;
    cpu.registers.ah = (SAVE_RAM_LOWEST_ADDRESS >> 16) as u16;
    cpu.registers.al = 0;
    cpu.registers.r2 = 0xBEEF;
    cpu.reset();
    let mut bus = new_bus_peripheral(Box::new(cpu));
    bus.set_force_eager(force_eager);
    Sircle {
        cartridge: Some(saving_cartridge()),
        save_ram: Some(SaveRam {
            address: SAVE_RAM_LOWEST_ADDRESS,
            contents,
        }),
        ..Sircle::default()
    }
    .map_onto(&mut bus)
    .unwrap();
    bus
}

#[test]
fn a_program_writes_the_save_ram_and_the_next_machine_reads_it() {
    let mut first = vec![0_u8; SAVE_WORDS as usize * 2];
    first[0..2].copy_from_slice(&0x1234_u16.to_be_bytes());
    let mut bus = save_machine(first, false);
    assert_eq!(bus.read_address(SAVE_RAM_LOWEST_ADDRESS), 0x1234);
    // The vector fetch and the store.
    run(&mut bus, 80);
    let kept = read_save_ram(&mut bus, SAVE_RAM_LOWEST_ADDRESS, SAVE_WORDS);
    assert_eq!(kept.len(), SAVE_WORDS as usize * 2);

    let mut next = save_machine(kept, false);
    assert_eq!(next.read_address(SAVE_RAM_LOWEST_ADDRESS + 3), 0xBEEF);
    assert_eq!(next.read_address(SAVE_RAM_LOWEST_ADDRESS), 0x1234);
    // The ROM beside it is as it was.
    assert_eq!(next.read_address(CARTRIDGE_BASE + 1), CODE as u16);
}

#[test]
fn a_save_ram_write_is_the_same_lazily_and_eagerly() {
    let trace = |force_eager| {
        let mut bus = save_machine(vec![0; SAVE_WORDS as usize * 2], force_eager);
        let mut response = BusAssertions::default();
        let pins: Vec<String> = (0..80)
            .map(|_| {
                response = bus.poll_all(response);
                format!("{response:?}")
            })
            .collect();
        (
            pins,
            read_save_ram(&mut bus, SAVE_RAM_LOWEST_ADDRESS, SAVE_WORDS),
        )
    };
    let (eager, saved) = trace(true);
    assert_eq!((eager, saved.clone()), trace(false));
    assert_eq!(saved[6..8], [0xBE, 0xEF]);
}

#[test]
fn a_save_ram_must_be_in_the_cartridge_above_the_checked_words_and_clear_of_the_image() {
    let with = |cartridge: Option<Vec<u8>>, address, bytes| {
        map_with(Sircle {
            rom: Some(vec![0; 2]),
            cartridge,
            save_ram: Some(SaveRam {
                address,
                contents: vec![0; bytes],
            }),
            ..Sircle::default()
        })
    };
    let small = || Some(vec![0; 0x100]);
    with(small(), SAVE_RAM_LOWEST_ADDRESS, 0x200).unwrap();
    // The last words of the region.
    with(small(), CARTRIDGE_BASE + 0x1F_FF00, 0x200).unwrap();
    for (address, bytes) in [
        (SAVE_RAM_LOWEST_ADDRESS - 1, 0x200),
        (CARTRIDGE_BASE + 0x1F_FF01, 0x200),
        (SAVE_RAM_LOWEST_ADDRESS, 0),
    ] {
        let error = with(small(), address, bytes).unwrap_err();
        assert!(error.contains("not within"), "{address:06X}: {error}");
    }
    let error = with(small(), SAVE_RAM_LOWEST_ADDRESS, 0x201).unwrap_err();
    assert!(error.contains("whole words"), "{error}");
    let error = with(Some(vec![0; 0x2_0002]), SAVE_RAM_LOWEST_ADDRESS, 2).unwrap_err();
    assert!(error.contains("reaches into"), "{error}");
    let error = with(None, SAVE_RAM_LOWEST_ADDRESS, 2).unwrap_err();
    assert!(error.contains("--cartridge"), "{error}");
}
