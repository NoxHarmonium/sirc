//! What the CPU gets done in a line, a frame and vertical blanking (system manual, "Timing Between
//! the Chips", tables of instructions that fit in the picture). A real CPU runs a program of
//! ordinary instructions from each kind of memory for exactly that many cycles, and the number it
//! gets through is counted, not computed.

use device_ram::new_ram_device_with_latency;
use peripheral_bus::{
    clock::{Region, CYCLES_PER_LINE},
    device::{BusAccessType, BusAssertions},
    new_bus_peripheral,
    timing::{
        ordinary_instruction_cycles, CARTRIDGE_CYCLES, SYSTEM_ROM_CYCLES, WORKING_MEMORY_CYCLES,
    },
};
use peripheral_cpu::{
    coprocessors::processing_unit::{
        definitions::{ConditionFlags, ImmediateInstructionData, Instruction, InstructionData},
        encoding::encode_instruction,
    },
    new_cpu_peripheral,
};

/// A segment is 64K words and an instruction is two, so this is the longest program there is.
const MAX_INSTRUCTIONS: u32 = 0x8000 - 2;

/// Runs ordinary instructions from `region` for `cycles` polls and returns the number of
/// instructions the CPU had started to fetch by then (the first starts on the first poll), and so
/// the number it had finished is one fewer unless the last one ended exactly on the last poll.
fn instructions_started(region: usize, access_cycles: u32, cycles: u32) -> u32 {
    let base = (region as u32) << 21;
    let mut cpu = new_cpu_peripheral();
    cpu.registers.ph = (base >> 16) as u16;
    cpu.registers.pl = 0;
    let mut bus = new_bus_peripheral(Box::new(cpu));
    bus.map_region(
        "CODE",
        region,
        true,
        Box::new(new_ram_device_with_latency(access_cycles)),
    );
    let instruction = InstructionData::Immediate(ImmediateInstructionData {
        op_code: Instruction::AddImmediate,
        register: 1,
        value: 1,
        condition_flag: ConditionFlags::Always,
        additional_flags: 0,
    });
    let program: Vec<u8> = (0..MAX_INSTRUCTIONS)
        .flat_map(|_| encode_instruction(&instruction))
        .collect();
    bus.load_binary_data_into_segment("CODE", &program);

    let mut started = 0;
    let mut response = BusAssertions::default();
    let mut previous_strobe = false;
    for _ in 0..cycles {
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
    started
}

/// The manual's figure is the cycles divided by the cycles an instruction takes, rounded to the
/// nearest instruction. A CPU that has been running for exactly `cycles` has started one more than
/// it has finished.
fn check(region: usize, access_cycles: u32, cycles: u32, manual: u32, what: &str) {
    let per = ordinary_instruction_cycles(access_cycles);
    let started = instructions_started(region, access_cycles, cycles);
    assert_eq!(
        started,
        cycles.div_ceil(per),
        "{what}: instructions started"
    );
    let finished = cycles / per;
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
    assert_eq!(instructions_started(0, 1, CYCLES_PER_LINE), 114);
    assert_eq!(
        instructions_started(0, WORKING_MEMORY_CYCLES, CYCLES_PER_LINE),
        86
    );
    assert_eq!(
        instructions_started(1, SYSTEM_ROM_CYCLES, CYCLES_PER_LINE),
        69
    );
    assert_eq!(
        instructions_started(2, CARTRIDGE_CYCLES, CYCLES_PER_LINE),
        69
    );
}

#[test]
fn a_frame_holds_the_instructions_the_manual_gives() {
    let ntsc = Region::Ntsc.cycles_per_frame();
    let pal = Region::Pal.cycles_per_frame();
    // With no wait states. A PAL frame holds more than a segment can, so only NTSC is run.
    check(0, 1, ntsc, 29_781, "NTSC, no waits");
    assert!(pal / 6 > MAX_INSTRUCTIONS);
    // From working memory (8 cycles) and from the ROM and the cartridge (10).
    check(
        0,
        WORKING_MEMORY_CYCLES,
        ntsc,
        22_336,
        "NTSC, working memory",
    );
    check(0, WORKING_MEMORY_CYCLES, pal, 26_598, "PAL, working memory");
    check(1, SYSTEM_ROM_CYCLES, ntsc, 17_868, "NTSC, ROM");
    check(2, CARTRIDGE_CYCLES, ntsc, 17_868, "NTSC, cartridge");
    check(2, CARTRIDGE_CYCLES, pal, 21_278, "PAL, cartridge");
}

#[test]
fn vertical_blanking_holds_the_instructions_the_manual_gives() {
    let ntsc = Region::Ntsc.vertical_blanking_cycles();
    let pal = Region::Pal.vertical_blanking_cycles();
    check(0, 1, ntsc, 4_319, "NTSC, no waits");
    check(0, 1, pal, 10_003, "PAL, no waits");
    check(
        0,
        WORKING_MEMORY_CYCLES,
        ntsc,
        3_240,
        "NTSC, working memory",
    );
    check(0, WORKING_MEMORY_CYCLES, pal, 7_502, "PAL, working memory");
    check(2, CARTRIDGE_CYCLES, ntsc, 2_592, "NTSC, cartridge");
    check(2, CARTRIDGE_CYCLES, pal, 6_002, "PAL, cartridge");
}
