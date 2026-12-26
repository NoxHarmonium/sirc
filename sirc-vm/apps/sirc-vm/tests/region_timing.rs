//! A real CPU on a real bus, running from each region, takes the cycles the system manual gives
//! (system manual, "Timing Between the Chips" and "How Long Each Device Takes").
//!
//! The cycle count of an instruction is the number of polls from the first request of its own
//! fetch to the first request of the next one.

use device_ram::new_ram_device_with_latency;
use peripheral_bus::{
    device::{BusAccessType, BusAssertions},
    new_bus_peripheral,
    timing::{
        ordinary_instruction_cycles, CARTRIDGE_CYCLES, SIRCULAR_CYCLES, SYSTEM_ROM_CYCLES,
        WORKING_MEMORY_CYCLES,
    },
    BusPeripheral,
};
use peripheral_cpu::{
    coprocessors::processing_unit::{
        definitions::{ConditionFlags, ImmediateInstructionData, Instruction, InstructionData},
        encoding::encode_instruction,
    },
    new_cpu_peripheral,
    registers::{AddressRegisterName, RegisterName},
};

const INSTRUCTIONS: usize = 6;
/// Region 5 is where SIRCULAR's registers are.
const SIRCULAR_BASE: u32 = 5 << 21;

fn add_immediate() -> InstructionData {
    InstructionData::Immediate(ImmediateInstructionData {
        op_code: Instruction::AddImmediate,
        register: RegisterName::R1.to_register_index(),
        value: 1,
        condition_flag: ConditionFlags::Always,
        additional_flags: 0,
    })
}

fn load_from_a() -> InstructionData {
    InstructionData::Immediate(ImmediateInstructionData {
        op_code: Instruction::LoadRegisterFromIndirectImmediate,
        register: RegisterName::R2.to_register_index(),
        value: 0,
        condition_flag: ConditionFlags::Always,
        additional_flags: AddressRegisterName::Address.to_register_index(),
    })
}

/// Runs `program` from the start of `region` (with working memory in region 0, data in region 5)
/// and returns the cycles each instruction took, from one instruction fetch to the next.
fn instruction_cycles(
    region: usize,
    access_cycles: u32,
    program: &[InstructionData],
) -> Vec<usize> {
    let base = (region as u32) << 21;
    let mut cpu = new_cpu_peripheral();
    cpu.registers.ph = (base >> 16) as u16;
    cpu.registers.pl = 0;
    cpu.registers.ah = (SIRCULAR_BASE >> 16) as u16;
    cpu.registers.al = 0;
    let mut bus: BusPeripheral = new_bus_peripheral(Box::new(cpu));
    bus.map_region(
        "CODE",
        region,
        true,
        Box::new(new_ram_device_with_latency(access_cycles)),
    );
    if region != 5 {
        bus.map_region(
            "SIRCULAR",
            5,
            true,
            Box::new(new_ram_device_with_latency(SIRCULAR_CYCLES)),
        );
    }
    let bytes: Vec<u8> = program.iter().flat_map(encode_instruction).collect();
    bus.load_binary_data_into_segment("CODE", &bytes);

    let mut fetch_starts = vec![None; program.len() + 1];
    let mut response = BusAssertions::default();
    let mut previous_strobe = false;
    for poll in 0..(program.len() + 1) * 40 {
        response = bus.poll_all(response);
        assert!(!response.bus_error && !response.bus_protection_error);
        let fresh = response.bus_access_strobe && !previous_strobe;
        previous_strobe = response.bus_access_strobe;
        // Each instruction is two words, so the first word of instruction k is at word 2k.
        if fresh && response.bus_access_type == BusAccessType::InstructionFetch {
            let offset = response.address - base;
            if offset.is_multiple_of(2) && ((offset / 2) as usize) < fetch_starts.len() {
                fetch_starts[(offset / 2) as usize].get_or_insert(poll);
            }
        }
    }
    fetch_starts
        .windows(2)
        .map(|pair| pair[1].unwrap() - pair[0].unwrap())
        .collect()
}

#[test]
fn an_ordinary_instruction_is_six_cycles_when_the_memory_never_waits() {
    // One phase per CLKI cycle, six phases.
    assert_eq!(
        instruction_cycles(0, 1, &vec![add_immediate(); INSTRUCTIONS]),
        vec![6; INSTRUCTIONS]
    );
}

#[test]
fn an_ordinary_instruction_takes_8_cycles_from_working_memory() {
    let program = vec![add_immediate(); INSTRUCTIONS];
    assert_eq!(
        instruction_cycles(0, WORKING_MEMORY_CYCLES, &program),
        vec![ordinary_instruction_cycles(WORKING_MEMORY_CYCLES) as usize; INSTRUCTIONS]
    );
}

#[test]
fn an_ordinary_instruction_takes_10_cycles_from_the_rom_and_from_the_cartridge() {
    let program = vec![add_immediate(); INSTRUCTIONS];
    for (region, access) in [(1, SYSTEM_ROM_CYCLES), (2, CARTRIDGE_CYCLES)] {
        assert_eq!(
            instruction_cycles(region, access, &program),
            vec![10; INSTRUCTIONS],
            "region {region}"
        );
    }
}

#[test]
fn a_load_from_a_sircular_register_takes_9_cycles_from_working_memory() {
    // System manual, "Controller Ports": a load takes 8 cycles from RAM plus the register's one
    // wait state, 9 in all.
    let program = vec![load_from_a(); INSTRUCTIONS];
    assert_eq!(
        instruction_cycles(0, WORKING_MEMORY_CYCLES, &program),
        vec![9; INSTRUCTIONS]
    );
}

#[test]
fn a_store_to_a_sircular_register_takes_9_cycles_from_working_memory() {
    let store = InstructionData::Immediate(ImmediateInstructionData {
        op_code: Instruction::StoreRegisterToIndirectImmediate,
        register: RegisterName::R2.to_register_index(),
        value: 0,
        condition_flag: ConditionFlags::Always,
        additional_flags: AddressRegisterName::Address.to_register_index(),
    });
    assert_eq!(
        instruction_cycles(0, WORKING_MEMORY_CYCLES, &vec![store; INSTRUCTIONS]),
        vec![9; INSTRUCTIONS]
    );
}

#[test]
fn a_register_access_from_the_cartridge_adds_the_same_wait_state() {
    assert_eq!(
        instruction_cycles(2, CARTRIDGE_CYCLES, &vec![load_from_a(); INSTRUCTIONS]),
        vec![11; INSTRUCTIONS]
    );
}
