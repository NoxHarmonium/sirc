use assert_hex::assert_eq_hex;
use peripheral_cpu::{
    coprocessors::exception_unit::definitions::ExceptionPriorities,
    coprocessors::processing_unit::definitions::{
        ConditionFlags, ImmediateInstructionData, Instruction, InstructionData,
    },
    new_cpu_peripheral,
    registers::{set_sr_bit, sr_bit_is_set, FullAddressRegisterAccess, StatusRegisterFields},
};

use crate::exceptions::common::{
    expect_exception_handler, expect_main_program_cycle_with_instruction, run_expectations,
    run_idle_dispatch, run_return_from_exception,
};

use super::common::{build_rete_instruction, build_test_instruction};

pub fn build_software_exception_instruction() -> InstructionData {
    InstructionData::Immediate(ImmediateInstructionData {
        op_code: Instruction::CoprocessorCallImmediate,
        register: 0x0,
        value: 0x1170,
        condition_flag: ConditionFlags::Always,
        additional_flags: 0x0,
    })
}

#[test]
fn test_software_exception_vector() {
    let mut cpu_peripheral = new_cpu_peripheral();
    let mut clocks = 0;

    let software_exception: InstructionData = build_software_exception_instruction();

    // Set protected mode to test if the exception flips into privileged mode.
    set_sr_bit(
        StatusRegisterFields::ProtectedMode,
        &mut cpu_peripheral.registers,
    );

    run_expectations(
        &mut cpu_peripheral,
        &expect_main_program_cycle_with_instruction(0x0000_0000, &software_exception),
        &mut clocks,
    );

    run_expectations(
        &mut cpu_peripheral,
        &expect_exception_handler(0x0, 0x70, (0xABCD, 0xAB00)),
        &mut clocks,
    );

    assert!(!sr_bit_is_set(
        StatusRegisterFields::ProtectedMode,
        &cpu_peripheral.registers
    ));

    assert_eq_hex!(0xABCD_AB02, cpu_peripheral.registers.get_full_pc_address());

    run_expectations(
        &mut cpu_peripheral,
        &run_return_from_exception(0x0, (0xABCD, 0xAB00)),
        &mut clocks,
    );

    assert_eq_hex!(0x0000_0002, cpu_peripheral.registers.get_full_pc_address());

    assert!(sr_bit_is_set(
        StatusRegisterFields::ProtectedMode,
        &cpu_peripheral.registers
    ));
}

#[test]
fn test_software_exception_cannot_interrupt_another_software_exception() {
    let mut cpu_peripheral = new_cpu_peripheral();
    let mut clocks = 0;

    let software_exception: InstructionData = build_software_exception_instruction();
    let test_instruction: InstructionData = build_test_instruction();

    run_expectations(
        &mut cpu_peripheral,
        &expect_main_program_cycle_with_instruction(0x0000_0000, &software_exception),
        &mut clocks,
    );

    run_expectations(
        &mut cpu_peripheral,
        &expect_exception_handler(0x0, 0x70, (0xABCD, 0xAB00)),
        &mut clocks,
    );

    assert_eq_hex!(0xABCD_AB02, cpu_peripheral.registers.get_full_pc_address());

    run_expectations(
        &mut cpu_peripheral,
        &expect_main_program_cycle_with_instruction(0x00CD_AB02, &software_exception),
        &mut clocks,
    );

    assert_eq_hex!(0xABCD_AB04, cpu_peripheral.registers.get_full_pc_address());
    run_idle_dispatch(&mut cpu_peripheral, &mut clocks);

    run_expectations(
        &mut cpu_peripheral,
        &expect_main_program_cycle_with_instruction(0x00CD_AB04, &test_instruction),
        &mut clocks,
    );

    assert_eq!(0xABCD_AB06, cpu_peripheral.registers.get_full_pc_address());
    assert_eq!(0x0, cpu_peripheral.registers.coprocessor_select_register);
}

#[test]
fn test_software_exception_is_ignored_during_fault_handler() {
    let mut cpu_peripheral = new_cpu_peripheral();
    let mut clocks = 0;

    let software_exception: InstructionData = build_software_exception_instruction();
    let test_instruction: InstructionData = build_test_instruction();
    cpu_peripheral.eu_registers.current_exception_level = ExceptionPriorities::Fault as u8;

    run_expectations(
        &mut cpu_peripheral,
        &expect_main_program_cycle_with_instruction(0x0000_0000, &software_exception),
        &mut clocks,
    );

    assert_eq_hex!(0x0000_0002, cpu_peripheral.registers.get_full_pc_address());
    run_idle_dispatch(&mut cpu_peripheral, &mut clocks);

    run_expectations(
        &mut cpu_peripheral,
        &expect_main_program_cycle_with_instruction(0x0000_0002, &test_instruction),
        &mut clocks,
    );

    assert_eq_hex!(0x0000_0004, cpu_peripheral.registers.get_full_pc_address());
    assert_eq!(0x0, cpu_peripheral.registers.coprocessor_select_register);
    assert_eq!(
        ExceptionPriorities::Fault as u8,
        cpu_peripheral.eu_registers.current_exception_level
    );
}

#[test]
fn test_software_exception_is_ignored_during_hardware_interrupt_handler() {
    // The manual accepts a software exception only at exception level 0, whichever kind of
    // handler is running: it is discarded, not queued and not turned into a fault.
    let mut cpu_peripheral = new_cpu_peripheral();
    let mut clocks = 0;

    let software_exception: InstructionData = build_software_exception_instruction();
    let test_instruction: InstructionData = build_test_instruction();
    cpu_peripheral.eu_registers.current_exception_level =
        ExceptionPriorities::LevelOneHardware as u8;

    run_expectations(
        &mut cpu_peripheral,
        &expect_main_program_cycle_with_instruction(0x0000_0000, &software_exception),
        &mut clocks,
    );
    run_idle_dispatch(&mut cpu_peripheral, &mut clocks);
    run_expectations(
        &mut cpu_peripheral,
        &expect_main_program_cycle_with_instruction(0x0000_0002, &test_instruction),
        &mut clocks,
    );

    assert_eq_hex!(0x0000_0004, cpu_peripheral.registers.get_full_pc_address());
    assert_eq!(None, cpu_peripheral.eu_registers.pending_fault);
    assert_eq!(
        ExceptionPriorities::LevelOneHardware as u8,
        cpu_peripheral.eu_registers.current_exception_level
    );
}

#[test]
fn test_rete_outside_a_handler_does_nothing() {
    // RETE at exception level 0 is architecturally undefined. The simulator ignores it: no
    // arithmetic overflow, no jump, and the level stays at 0.
    let mut cpu_peripheral = new_cpu_peripheral();
    let mut clocks = 0;

    let rete: InstructionData = build_rete_instruction();
    let test_instruction: InstructionData = build_test_instruction();

    run_expectations(
        &mut cpu_peripheral,
        &expect_main_program_cycle_with_instruction(0x0000_0000, &rete),
        &mut clocks,
    );
    run_idle_dispatch(&mut cpu_peripheral, &mut clocks);
    run_expectations(
        &mut cpu_peripheral,
        &expect_main_program_cycle_with_instruction(0x0000_0002, &test_instruction),
        &mut clocks,
    );

    assert_eq_hex!(0x0000_0004, cpu_peripheral.registers.get_full_pc_address());
    assert_eq!(0, cpu_peripheral.eu_registers.current_exception_level);
    assert!(!sr_bit_is_set(
        StatusRegisterFields::ExceptionActive,
        &cpu_peripheral.registers
    ));
}

// TODO: Unit test software exception priorities
// category=Testing
// It is currently tested by the some example projects but there isn't unit test coverage
// TODO: Test software exception being out of range
// category=Testing
