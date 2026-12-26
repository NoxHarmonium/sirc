//! What the CPU gets done in a line, a frame and vertical blanking (system manual, "Timing Between
//! the Chips", tables of instructions that fit in the picture). A real CPU runs a program of
//! ordinary instructions for exactly that many cycles, and the number it gets through is counted,
//! not computed: once by the instruction fetches it starts, and once by the register that each
//! instruction adds one to.
//!
//! The cases with wait states run on the machine `Sircle` builds, so the timing of the memories is
//! the one the machine has. The cases with no waits (the manual's first table) have no region of
//! SIRCLE to run from, so they use plain RAM that never waits.

use device_ram::new_ram_device_with_latency;
use peripheral_bus::{
    clock::{Region, CYCLES_PER_LINE},
    device::{BusAccessType, BusAssertions},
    new_bus_peripheral, BusPeripheral,
};
use peripheral_cpu::{
    coprocessors::processing_unit::{
        definitions::{ConditionFlags, ImmediateInstructionData, Instruction, InstructionData},
        encoding::encode_instruction,
    },
    new_cpu_peripheral,
    registers::{AddressRegisterName, RegisterName},
    CpuPeripheral,
};
use sirc_vm::utils::cpu_from_bus::cpu_from_bus;
use sircle_machine::Sircle;

/// A segment is 64K words and an instruction is two, so this is the longest program there is.
const MAX_INSTRUCTIONS: u32 = 0x8000 - 2;
const ROM_BASE: u32 = 1 << 21;
const CARTRIDGE_BASE: u32 = 2 << 21;

/// The instruction every program is made of. It adds one to r2, so r2 counts the instructions
/// that have finished.
fn add_one_to_r2() -> Vec<u8> {
    encode_instruction(&InstructionData::Immediate(ImmediateInstructionData {
        op_code: Instruction::AddImmediate,
        register: RegisterName::R2.to_register_index(),
        value: 1,
        condition_flag: ConditionFlags::Always,
        additional_flags: 0,
    }))
    .to_vec()
}

fn program(instructions: u32) -> Vec<u8> {
    (0..instructions).flat_map(|_| add_one_to_r2()).collect()
}

fn r2(bus: &mut BusPeripheral) -> u16 {
    cpu_from_bus(bus).registers.r2
}

/// Counts the instruction fetches that start in `cycles` polls, the first being the poll that has
/// just been run (`first`), and returns them with the instructions that finished in that time.
fn count_window(
    bus: &mut BusPeripheral,
    first: &BusAssertions,
    base: u32,
    cycles: u32,
) -> (u32, u32) {
    let before = r2(bus);
    let mut started = 1;
    let mut previous_strobe = first.bus_access_strobe;
    let mut response = *first;
    for _ in 1..cycles {
        response = bus.poll_all(response);
        assert!(!response.bus_error && !response.bus_protection_error);
        let fresh = response.bus_access_strobe && !previous_strobe;
        previous_strobe = response.bus_access_strobe;
        if fresh
            && response.bus_access_type == BusAccessType::InstructionFetch
            && response.address.wrapping_sub(base).is_multiple_of(2)
        {
            started += 1;
        }
    }
    (started, u32::from(r2(bus).wrapping_sub(before)))
}

/// Runs ordinary instructions from plain RAM that never waits, for `cycles` polls.
fn from_ram_that_never_waits(cycles: u32) -> (u32, u32) {
    let mut cpu = new_cpu_peripheral();
    cpu.registers.sr = 0;
    let mut bus = new_bus_peripheral(Box::new(cpu));
    bus.map_region("CODE", 0, true, Box::new(new_ram_device_with_latency(1)));
    bus.load_binary_data_into_segment("CODE", &program(MAX_INSTRUCTIONS));
    // The first poll starts the first instruction.
    let first = bus.poll_all(BusAssertions::default());
    count_window(&mut bus, &first, 0, cycles)
}

/// The ROM's image: a store to the ROM region, which is the write that clears the boot overlay
/// (the ROM ignores it), and then the program. The CPU runs it from the first word.
fn rom_image() -> Vec<u8> {
    let store = encode_instruction(&InstructionData::Immediate(ImmediateInstructionData {
        op_code: Instruction::StoreRegisterToIndirectImmediate,
        register: RegisterName::R1.to_register_index(),
        value: 0,
        condition_flag: ConditionFlags::Always,
        additional_flags: AddressRegisterName::Address.to_register_index(),
    }));
    [store.to_vec(), program(MAX_INSTRUCTIONS - 1)].concat()
}

/// Which memory of the machine the program runs from.
#[derive(Clone, Copy, Debug)]
enum Memory {
    Working,
    Rom,
    Cartridge,
}

/// Builds the SIRCLE machine with the program in `memory` and runs it for `cycles` polls from the
/// first fetch of the program. Returns the fetches started and the instructions finished.
fn on_the_sircle_machine(memory: Memory, cycles: u32) -> (u32, u32) {
    let mut cpu = new_cpu_peripheral();
    cpu.registers.sr = 0;
    cpu.registers.ah = (ROM_BASE >> 16) as u16;
    cpu.registers.al = 0;
    let (base, start) = match memory {
        Memory::Working => (0, ROM_BASE),
        Memory::Rom => (ROM_BASE, ROM_BASE),
        Memory::Cartridge => (CARTRIDGE_BASE, CARTRIDGE_BASE),
    };
    cpu.registers.ph = (start >> 16) as u16;
    cpu.registers.pl = start as u16;
    let mut bus = new_bus_peripheral(Box::new(cpu));
    Sircle {
        rom: Some(rom_image()),
        cartridge: Some(program(MAX_INSTRUCTIONS)),
        ..Sircle::default()
    }
    .map_onto(&mut bus)
    .unwrap();
    bus.load_binary_data_into_segment("WORKING_MEMORY", &program(MAX_INSTRUCTIONS));

    let is_program_fetch = |response: &BusAssertions, previous_strobe: bool| {
        response.bus_access_strobe
            && !previous_strobe
            && response.bus_access_type == BusAccessType::InstructionFetch
            && response.address.wrapping_sub(base) < 0x2_0000
            // The ROM's first instruction is the store, and the program is what follows it.
            && (response.address != ROM_BASE || !matches!(memory, Memory::Rom))
    };
    let mut response = BusAssertions::default();
    let mut previous_strobe = false;
    for _ in 0..200 {
        // Working memory is reached through the overlay, which the ROM's first instruction clears.
        // Once it has, the CPU is sent to the start of working memory.
        if matches!(memory, Memory::Working) && !bus.boot_overlay_active() {
            let cpu = bus
                .bus_master
                .as_any()
                .downcast_mut::<CpuPeripheral>()
                .unwrap();
            cpu.registers.ph = 0;
            cpu.registers.pl = 0;
        }
        response = bus.poll_all(response);
        assert!(!response.bus_error && !response.bus_protection_error);
        if is_program_fetch(&response, previous_strobe) {
            return count_window(&mut bus, &response, base, cycles);
        }
        previous_strobe = response.bus_access_strobe;
    }
    panic!("{memory:?}: the program never started");
}

/// The manual's figure is the cycles divided by the cycles an instruction takes, rounded to the
/// nearest instruction. A CPU that has been running for exactly `cycles` has started one more than
/// it has finished, and r2 says how many it finished.
fn check(counted: (u32, u32), per: u32, cycles: u32, manual: u32, what: &str) {
    let (started, finished) = counted;
    assert_eq!(
        started,
        cycles.div_ceil(per),
        "{what}: instructions started"
    );
    assert_eq!(finished, cycles / per, "{what}: instructions finished (r2)");
    assert!(
        finished.abs_diff(manual) <= 1,
        "{what}: the CPU finished {finished}, the manual says {manual}"
    );
    assert_eq!(
        (cycles + per / 2) / per,
        manual,
        "{what}: the manual's figure is the rounded quotient"
    );
}

#[test]
fn a_line_holds_the_instructions_the_manual_gives() {
    // 682 / 6 = 113.7, 682 / 8 = 85.3 and 682 / 10 = 68.2: the whole instructions are the floor.
    assert_eq!(CYCLES_PER_LINE / 6, 113);
    assert_eq!(CYCLES_PER_LINE / 8, 85);
    assert_eq!(CYCLES_PER_LINE / 10, 68);
    assert_eq!(from_ram_that_never_waits(CYCLES_PER_LINE), (114, 113));
    assert_eq!(
        on_the_sircle_machine(Memory::Working, CYCLES_PER_LINE),
        (86, 85)
    );
    assert_eq!(
        on_the_sircle_machine(Memory::Rom, CYCLES_PER_LINE),
        (69, 68)
    );
    assert_eq!(
        on_the_sircle_machine(Memory::Cartridge, CYCLES_PER_LINE),
        (69, 68)
    );
}

#[test]
fn a_frame_holds_the_instructions_the_manual_gives() {
    let ntsc = Region::Ntsc.cycles_per_frame();
    let pal = Region::Pal.cycles_per_frame();
    // With no wait states. A PAL frame holds more than a segment can, so only NTSC is run.
    check(
        from_ram_that_never_waits(ntsc),
        6,
        ntsc,
        29_781,
        "NTSC, no waits",
    );
    assert!(pal / 6 > MAX_INSTRUCTIONS);
    // From working memory (8 cycles) and from the ROM and the cartridge (10).
    let working = |cycles| on_the_sircle_machine(Memory::Working, cycles);
    check(working(ntsc), 8, ntsc, 22_336, "NTSC, working memory");
    check(working(pal), 8, pal, 26_598, "PAL, working memory");
    let rom = |cycles| on_the_sircle_machine(Memory::Rom, cycles);
    check(rom(ntsc), 10, ntsc, 17_868, "NTSC, ROM");
    let cartridge = |cycles| on_the_sircle_machine(Memory::Cartridge, cycles);
    check(cartridge(ntsc), 10, ntsc, 17_868, "NTSC, cartridge");
    check(cartridge(pal), 10, pal, 21_278, "PAL, cartridge");
}

#[test]
fn vertical_blanking_holds_the_instructions_the_manual_gives() {
    let ntsc = Region::Ntsc.vertical_blanking_cycles();
    let pal = Region::Pal.vertical_blanking_cycles();
    check(
        from_ram_that_never_waits(ntsc),
        6,
        ntsc,
        4_319,
        "NTSC, no waits",
    );
    check(
        from_ram_that_never_waits(pal),
        6,
        pal,
        10_003,
        "PAL, no waits",
    );
    let working = |cycles| on_the_sircle_machine(Memory::Working, cycles);
    check(working(ntsc), 8, ntsc, 3_240, "NTSC, working memory");
    check(working(pal), 8, pal, 7_502, "PAL, working memory");
    let cartridge = |cycles| on_the_sircle_machine(Memory::Cartridge, cycles);
    check(cartridge(ntsc), 10, ntsc, 2_592, "NTSC, cartridge");
    check(cartridge(pal), 10, pal, 6_002, "PAL, cartridge");
}
