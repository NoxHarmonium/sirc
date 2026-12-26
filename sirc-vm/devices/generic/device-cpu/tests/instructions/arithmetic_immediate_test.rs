use assert_hex::assert_eq_hex;
use peripheral_bus::BusPeripheral;
use peripheral_cpu::{
    coprocessors::processing_unit::definitions::{
        ConditionFlags, ImmediateInstructionData, Instruction, InstructionData,
        StatusRegisterUpdateSource,
    },
    registers::{set_sr_bit, sr_bit_is_set, RegisterIndexing, Registers, StatusRegisterFields},
};

use crate::instructions::common;

use super::common::{get_expected_registers, get_register_index_range};

fn test_immediate_arithmetic_instruction(
    instruction: Instruction,
    target_register: u8,
    register_value: u16,
    immediate_value: u16,
    expected_value: u16,
    initial_status_flags: &Vec<StatusRegisterFields>,
    expected_status_flags: &Vec<StatusRegisterFields>,
) {
    test_immediate_arithmetic_instruction_with_update_source(
        instruction,
        target_register,
        register_value,
        immediate_value,
        expected_value,
        initial_status_flags,
        expected_status_flags,
        // [S] on an immediate-format instruction writes a constant zero into the flags, which
        // the MOVI tests below rely on to check flag clearing
        if instruction == Instruction::MoveRegisterFromImmediate {
            StatusRegisterUpdateSource::Shift
        } else {
            StatusRegisterUpdateSource::Alu
        },
    );
}

#[allow(clippy::too_many_arguments)]
fn test_immediate_arithmetic_instruction_with_update_source(
    instruction: Instruction,
    target_register: u8,
    register_value: u16,
    immediate_value: u16,
    expected_value: u16,
    initial_status_flags: &Vec<StatusRegisterFields>,
    expected_status_flags: &Vec<StatusRegisterFields>,
    status_register_update_source: StatusRegisterUpdateSource,
) {
    let instruction_data = InstructionData::Immediate(ImmediateInstructionData {
        op_code: instruction,
        register: target_register,
        value: immediate_value,
        condition_flag: ConditionFlags::Always,
        additional_flags: status_register_update_source as u8,
    });
    let (previous, current) = common::run_instruction(
        &instruction_data,
        |registers: &mut Registers, _: &mut BusPeripheral| {
            registers.set_at_index(target_register, register_value);
            for &status_register_field in initial_status_flags {
                set_sr_bit(status_register_field, registers);
            }
        },
        0xFACE_0000,
    );
    let expected_registers =
        get_expected_registers(&previous.registers, |registers: &mut Registers| {
            registers.set_at_index(target_register, expected_value);
            for &status_register_field in expected_status_flags {
                set_sr_bit(status_register_field, registers);
            }
        });
    assert_eq_hex!(expected_registers, current.registers);
    for &status_register_field in expected_status_flags {
        assert!(sr_bit_is_set(status_register_field, &current.registers));
    }
}

//
// #### ADDI ####
//

#[test]
fn test_add_immediate_basic() {
    for register_index in get_register_index_range() {
        test_immediate_arithmetic_instruction(
            Instruction::AddImmediate,
            register_index,
            0x1100,
            0x1101,
            0x2201,
            // Test flag clearing (these flags do not reflect the initial register value)
            &vec![
                StatusRegisterFields::Carry,
                StatusRegisterFields::Negative,
                StatusRegisterFields::Overflow,
                StatusRegisterFields::Zero,
            ],
            &vec![],
        );
    }
}

#[test]
fn test_add_immediate_unsigned_overflow() {
    for register_index in get_register_index_range() {
        test_immediate_arithmetic_instruction(
            Instruction::AddImmediate,
            register_index,
            0xFFFF,
            0x0001,
            0x0000,
            &vec![],
            &vec![StatusRegisterFields::Carry, StatusRegisterFields::Zero],
        );
    }
}

#[test]
fn test_add_immediate_signed_overflow() {
    for register_index in get_register_index_range() {
        test_immediate_arithmetic_instruction(
            Instruction::AddImmediate,
            register_index,
            0x7FFF,
            0x2000,
            0x9FFF,
            &vec![],
            &vec![
                StatusRegisterFields::Overflow,
                StatusRegisterFields::Negative,
            ],
        );
    }
}
#[test]
fn test_add_immediate_both_overflow() {
    for register_index in get_register_index_range() {
        test_immediate_arithmetic_instruction(
            Instruction::AddImmediate,
            register_index,
            0x9FFF,
            0x9000,
            0x2FFF,
            &vec![],
            &vec![StatusRegisterFields::Carry, StatusRegisterFields::Overflow],
        );
    }
}

//
// #### ADCI ####
//

#[test]
fn test_add_immediate_with_carry_basic() {
    for register_index in get_register_index_range() {
        test_immediate_arithmetic_instruction(
            Instruction::AddImmediateWithCarry,
            register_index,
            0x2212,
            0x1101,
            0x3314,
            // Test flag clearing (these flags do not reflect the initial register value)
            &vec![
                StatusRegisterFields::Carry,
                StatusRegisterFields::Negative,
                StatusRegisterFields::Overflow,
                StatusRegisterFields::Zero,
            ],
            &vec![],
        );
    }
}

#[test]
fn test_add_immediate_with_carry_carry_over() {
    for register_index in get_register_index_range() {
        test_immediate_arithmetic_instruction(
            Instruction::AddImmediateWithCarry,
            register_index,
            0xFFFF,
            0xFFFF,
            0xFFFE,
            &vec![],
            &vec![StatusRegisterFields::Carry, StatusRegisterFields::Negative],
        );
        test_immediate_arithmetic_instruction(
            Instruction::AddImmediateWithCarry,
            register_index,
            0xFFFE,
            0xFFFF,
            0xFFFE,
            &vec![StatusRegisterFields::Carry, StatusRegisterFields::Negative],
            &vec![StatusRegisterFields::Carry, StatusRegisterFields::Negative],
        );
        test_immediate_arithmetic_instruction(
            Instruction::AddImmediateWithCarry,
            register_index,
            0xFFFF,
            0xFFFF,
            0xFFFF,
            &vec![StatusRegisterFields::Carry, StatusRegisterFields::Negative],
            &vec![StatusRegisterFields::Carry, StatusRegisterFields::Negative],
        );
    }
}

#[test]
fn test_add_immediate_with_carry_unsigned_overflow() {
    for register_index in get_register_index_range() {
        test_immediate_arithmetic_instruction(
            Instruction::AddImmediateWithCarry,
            register_index,
            0xFFFF,
            0x0001,
            0x0000,
            &vec![],
            &vec![StatusRegisterFields::Carry, StatusRegisterFields::Zero],
        );
    }
}

#[test]
fn test_add_immediate_with_carry_signed_overflow() {
    for register_index in get_register_index_range() {
        test_immediate_arithmetic_instruction(
            Instruction::AddImmediateWithCarry,
            register_index,
            0x7FFF,
            0x2000,
            0x9FFF,
            &vec![],
            &vec![
                StatusRegisterFields::Overflow,
                StatusRegisterFields::Negative,
            ],
        );
    }
}
#[test]
fn test_add_immediate_with_carry_both_overflow() {
    for register_index in get_register_index_range() {
        test_immediate_arithmetic_instruction(
            Instruction::AddImmediateWithCarry,
            register_index,
            0x9FFF,
            0x9000,
            0x2FFF,
            &vec![],
            &vec![StatusRegisterFields::Carry, StatusRegisterFields::Overflow],
        );
    }
}

//
// #### SUBI ####
//

#[test]
fn test_subtract_immediate_basic() {
    for register_index in get_register_index_range() {
        test_immediate_arithmetic_instruction(
            Instruction::SubtractImmediate,
            register_index,
            0x5245,
            0x2143,
            0x3102,
            // Test flag clearing (these flags do not reflect the initial register value)
            &vec![
                StatusRegisterFields::Carry,
                StatusRegisterFields::Negative,
                StatusRegisterFields::Overflow,
                StatusRegisterFields::Zero,
            ],
            &vec![],
        );
    }
}

#[test]
fn test_subtract_immediate_unsigned_overflow() {
    for register_index in get_register_index_range() {
        test_immediate_arithmetic_instruction(
            Instruction::SubtractImmediate,
            register_index,
            0x5FFF,
            0xFFFF,
            0x6000,
            &vec![],
            &vec![StatusRegisterFields::Carry],
        );
    }
}

#[test]
fn test_subtract_immediate_signed_overflow() {
    for register_index in get_register_index_range() {
        test_immediate_arithmetic_instruction(
            Instruction::SubtractImmediate,
            register_index,
            0xDFFF,
            0x7FFF,
            0x6000,
            &vec![],
            &vec![StatusRegisterFields::Overflow],
        );
    }
}

#[test]
fn test_subtract_immediate_both_overflow() {
    for register_index in get_register_index_range() {
        test_immediate_arithmetic_instruction(
            Instruction::SubtractImmediate,
            register_index,
            0x5FFF,
            0xBFFF,
            0xA000,
            &vec![],
            &vec![
                StatusRegisterFields::Carry,
                StatusRegisterFields::Overflow,
                StatusRegisterFields::Negative,
            ],
        );
    }
}

//
// #### SBCI ####
//

#[test]
fn test_subtract_immediate_with_carry_basic() {
    for register_index in get_register_index_range() {
        test_immediate_arithmetic_instruction(
            Instruction::SubtractImmediateWithCarry,
            register_index,
            0x5245,
            0x2143,
            0x3101,
            // Test flag clearing (these flags do not reflect the initial register value)
            &vec![
                StatusRegisterFields::Carry,
                StatusRegisterFields::Negative,
                StatusRegisterFields::Overflow,
                StatusRegisterFields::Zero,
            ],
            &vec![],
        );
    }
}

#[test]
fn test_subtract_immediate_with_carry_carry_over() {
    for register_index in get_register_index_range() {
        test_immediate_arithmetic_instruction(
            Instruction::SubtractImmediateWithCarry,
            register_index,
            0x0000,
            0xFFFF,
            0x0001,
            &vec![StatusRegisterFields::Zero],
            &vec![StatusRegisterFields::Carry],
        );
        test_immediate_arithmetic_instruction(
            Instruction::SubtractImmediateWithCarry,
            register_index,
            0x0001,
            0xFFFF,
            0x0001,
            &vec![StatusRegisterFields::Carry],
            &vec![StatusRegisterFields::Carry],
        );
        test_immediate_arithmetic_instruction(
            Instruction::SubtractImmediateWithCarry,
            register_index,
            0x0000,
            0xFFFF,
            0x0000,
            &vec![StatusRegisterFields::Carry],
            &vec![StatusRegisterFields::Carry, StatusRegisterFields::Zero],
        );
    }
}

#[test]
fn test_subtract_immediate_with_carry_unsigned_overflow() {
    for register_index in get_register_index_range() {
        test_immediate_arithmetic_instruction(
            Instruction::SubtractImmediateWithCarry,
            register_index,
            0x5FFF,
            0xFFFF,
            0x6000,
            &vec![],
            &vec![StatusRegisterFields::Carry],
        );
    }
}

#[test]
fn test_subtract_immediate_with_carry_signed_overflow() {
    for register_index in get_register_index_range() {
        test_immediate_arithmetic_instruction(
            Instruction::SubtractImmediateWithCarry,
            register_index,
            0xDFFF,
            0x7FFF,
            0x6000,
            &vec![],
            &vec![StatusRegisterFields::Overflow],
        );
    }
}
#[test]
fn test_subtract_immediate_with_carry_both_overflow() {
    for register_index in get_register_index_range() {
        test_immediate_arithmetic_instruction(
            Instruction::SubtractImmediateWithCarry,
            register_index,
            0x5FFF,
            0xBFFF,
            0xA000,
            &vec![],
            &vec![
                StatusRegisterFields::Carry,
                StatusRegisterFields::Overflow,
                StatusRegisterFields::Negative,
            ],
        );
    }
}

//
// #### ANDI ####
//

#[test]
fn test_and_immediate() {
    for register_index in get_register_index_range() {
        test_immediate_arithmetic_instruction(
            Instruction::AndImmediate,
            register_index,
            0xF0F0,
            0x0FFF,
            0x00F0,
            // Test flag clearing (these flags do not reflect the initial register value)
            &vec![
                StatusRegisterFields::Carry,
                StatusRegisterFields::Negative,
                StatusRegisterFields::Overflow,
                StatusRegisterFields::Zero,
            ],
            &vec![],
        );
        test_immediate_arithmetic_instruction(
            Instruction::AndImmediate,
            register_index,
            0xFFFF,
            0x0000,
            0x0000,
            &vec![],
            &vec![StatusRegisterFields::Zero],
        );
    }
}

//
// #### ORRI ####
//

#[test]
fn test_or_immediate() {
    for register_index in get_register_index_range() {
        test_immediate_arithmetic_instruction(
            Instruction::OrImmediate,
            register_index,
            0x0000,
            0xFFFF,
            0xFFFF,
            // Test flag clearing (these flags do not reflect the initial register value)
            &vec![
                StatusRegisterFields::Carry,
                StatusRegisterFields::Negative,
                StatusRegisterFields::Overflow,
                StatusRegisterFields::Zero,
            ],
            &vec![StatusRegisterFields::Negative],
        );
        test_immediate_arithmetic_instruction(
            Instruction::OrImmediate,
            register_index,
            0xC0F0,
            0x0A0E,
            0xCAFE,
            &vec![],
            &vec![StatusRegisterFields::Negative],
        );
    }
}

//
// #### XORI ####
//

#[test]
fn test_xor_immediate() {
    for register_index in get_register_index_range() {
        test_immediate_arithmetic_instruction(
            Instruction::XorImmediate,
            register_index,
            0x0000,
            0xFFFF,
            0xFFFF,
            // Test flag clearing (these flags do not reflect the initial register value)
            &vec![
                StatusRegisterFields::Carry,
                StatusRegisterFields::Negative,
                StatusRegisterFields::Overflow,
                StatusRegisterFields::Zero,
            ],
            &vec![StatusRegisterFields::Negative],
        );
        test_immediate_arithmetic_instruction(
            Instruction::XorImmediate,
            register_index,
            0xF0F0,
            0xF0F0,
            0x0000,
            &vec![],
            &vec![StatusRegisterFields::Zero],
        );
    }
}

//
// #### MOVI ####
//

#[test]
fn test_movi_updates_flags_from_the_moved_value() {
    for register_index in get_register_index_range() {
        // N and Z follow the moved value; C and V are cleared
        test_immediate_arithmetic_instruction_with_update_source(
            Instruction::MoveRegisterFromImmediate,
            register_index,
            0x1234,
            0x8000,
            0x8000,
            &vec![
                StatusRegisterFields::Carry,
                StatusRegisterFields::Overflow,
                StatusRegisterFields::Zero,
            ],
            &vec![StatusRegisterFields::Negative],
            StatusRegisterUpdateSource::Alu,
        );
        test_immediate_arithmetic_instruction_with_update_source(
            Instruction::MoveRegisterFromImmediate,
            register_index,
            0x1234,
            0x0000,
            0x0000,
            &vec![
                StatusRegisterFields::Carry,
                StatusRegisterFields::Negative,
                StatusRegisterFields::Overflow,
            ],
            &vec![StatusRegisterFields::Zero],
            StatusRegisterUpdateSource::Alu,
        );
    }
}

#[test]
fn test_movi_with_no_update_source_preserves_flags() {
    for register_index in get_register_index_range() {
        test_immediate_arithmetic_instruction_with_update_source(
            Instruction::MoveRegisterFromImmediate,
            register_index,
            0x1234,
            0x0000,
            0x0000,
            &vec![StatusRegisterFields::Carry, StatusRegisterFields::Negative],
            &vec![StatusRegisterFields::Carry, StatusRegisterFields::Negative],
            StatusRegisterUpdateSource::None,
        );
    }
}

//
// #### LOAD ####
//

#[test]
fn test_movi() {
    for register_index in get_register_index_range() {
        test_immediate_arithmetic_instruction(
            Instruction::MoveRegisterFromImmediate,
            register_index,
            0xFFFF,
            0x0000,
            0x0000,
            // Test flag clearing (these flags do not reflect the initial register value)
            &vec![
                StatusRegisterFields::Carry,
                StatusRegisterFields::Negative,
                StatusRegisterFields::Overflow,
                StatusRegisterFields::Zero,
            ],
            &vec![],
        );
        test_immediate_arithmetic_instruction(
            Instruction::MoveRegisterFromImmediate,
            register_index,
            0x0000,
            0xFFFF,
            0xFFFF,
            // Test flag clearing (these flags do not reflect the initial register value)
            &vec![
                StatusRegisterFields::Carry,
                StatusRegisterFields::Negative,
                StatusRegisterFields::Overflow,
                StatusRegisterFields::Zero,
            ],
            &vec![],
        );
        test_immediate_arithmetic_instruction(
            Instruction::MoveRegisterFromImmediate,
            register_index,
            0xF0F0,
            0xFF00,
            0xFF00,
            &vec![],
            &vec![],
        );
        test_immediate_arithmetic_instruction(
            Instruction::MoveRegisterFromImmediate,
            register_index,
            0xF0F0,
            0xFFFF,
            0xFFFF,
            &vec![],
            &vec![],
        );
    }
}

//
// #### CMNI 0x08 (ADDI, result not written) ####
//

#[test]
fn test_cmni_immediate_basic() {
    for register_index in get_register_index_range() {
        test_immediate_arithmetic_instruction(
            Instruction::CompareNegativeImmediate,
            register_index,
            0x1100,
            0x1101,
            0x1100,
            // Test flag clearing (these flags do not reflect the initial register value)
            &vec![
                StatusRegisterFields::Carry,
                StatusRegisterFields::Negative,
                StatusRegisterFields::Overflow,
                StatusRegisterFields::Zero,
            ],
            &vec![],
        );
    }
}

#[test]
fn test_cmni_immediate_unsigned_overflow() {
    for register_index in get_register_index_range() {
        test_immediate_arithmetic_instruction(
            Instruction::CompareNegativeImmediate,
            register_index,
            0xFFFF,
            0x0001,
            0xFFFF,
            &vec![],
            &vec![StatusRegisterFields::Carry, StatusRegisterFields::Zero],
        );
    }
}

#[test]
fn test_cmni_immediate_signed_overflow() {
    for register_index in get_register_index_range() {
        test_immediate_arithmetic_instruction(
            Instruction::CompareNegativeImmediate,
            register_index,
            0x7FFF,
            0x2000,
            0x7FFF,
            &vec![],
            &vec![
                StatusRegisterFields::Overflow,
                StatusRegisterFields::Negative,
            ],
        );
    }
}
#[test]
fn test_cmni_immediate_both_overflow() {
    for register_index in get_register_index_range() {
        test_immediate_arithmetic_instruction(
            Instruction::CompareNegativeImmediate,
            register_index,
            0x9FFF,
            0x9000,
            0x9FFF,
            &vec![],
            &vec![StatusRegisterFields::Carry, StatusRegisterFields::Overflow],
        );
    }
}

//
// #### CNCI 0x09 (ADCI, result not written) ####
//

#[test]
fn test_cnci_immediate_with_carry_basic() {
    for register_index in get_register_index_range() {
        test_immediate_arithmetic_instruction(
            Instruction::CompareNegativeImmediateWithCarry,
            register_index,
            0x2212,
            0x1101,
            0x2212,
            // Test flag clearing (these flags do not reflect the initial register value)
            &vec![
                StatusRegisterFields::Carry,
                StatusRegisterFields::Negative,
                StatusRegisterFields::Overflow,
                StatusRegisterFields::Zero,
            ],
            &vec![],
        );
    }
}

#[test]
fn test_cnci_immediate_with_carry_carry_over() {
    for register_index in get_register_index_range() {
        test_immediate_arithmetic_instruction(
            Instruction::CompareNegativeImmediateWithCarry,
            register_index,
            0xFFFF,
            0xFFFF,
            0xFFFF,
            &vec![],
            &vec![StatusRegisterFields::Carry, StatusRegisterFields::Negative],
        );
        test_immediate_arithmetic_instruction(
            Instruction::CompareNegativeImmediateWithCarry,
            register_index,
            0xFFFE,
            0xFFFF,
            0xFFFE,
            &vec![StatusRegisterFields::Carry, StatusRegisterFields::Negative],
            &vec![StatusRegisterFields::Carry, StatusRegisterFields::Negative],
        );
        test_immediate_arithmetic_instruction(
            Instruction::CompareNegativeImmediateWithCarry,
            register_index,
            0xFFFF,
            0xFFFF,
            0xFFFF,
            &vec![StatusRegisterFields::Carry, StatusRegisterFields::Negative],
            &vec![StatusRegisterFields::Carry, StatusRegisterFields::Negative],
        );
    }
}

#[test]
fn test_cnci_immediate_with_carry_unsigned_overflow() {
    for register_index in get_register_index_range() {
        test_immediate_arithmetic_instruction(
            Instruction::CompareNegativeImmediateWithCarry,
            register_index,
            0xFFFF,
            0x0001,
            0xFFFF,
            &vec![],
            &vec![StatusRegisterFields::Carry, StatusRegisterFields::Zero],
        );
    }
}

#[test]
fn test_cnci_immediate_with_carry_signed_overflow() {
    for register_index in get_register_index_range() {
        test_immediate_arithmetic_instruction(
            Instruction::CompareNegativeImmediateWithCarry,
            register_index,
            0x7FFF,
            0x2000,
            0x7FFF,
            &vec![],
            &vec![
                StatusRegisterFields::Overflow,
                StatusRegisterFields::Negative,
            ],
        );
    }
}
#[test]
fn test_cnci_immediate_with_carry_both_overflow() {
    for register_index in get_register_index_range() {
        test_immediate_arithmetic_instruction(
            Instruction::CompareNegativeImmediateWithCarry,
            register_index,
            0x9FFF,
            0x9000,
            0x9FFF,
            &vec![],
            &vec![StatusRegisterFields::Carry, StatusRegisterFields::Overflow],
        );
    }
}

//
// #### CMPI ####
//

#[test]
fn test_cmpi_immediate_basic() {
    for register_index in get_register_index_range() {
        test_immediate_arithmetic_instruction(
            Instruction::CompareImmediate,
            register_index,
            0x5245,
            0x2143,
            0x5245,
            // Test flag clearing (these flags do not reflect the initial register value)
            &vec![
                StatusRegisterFields::Carry,
                StatusRegisterFields::Negative,
                StatusRegisterFields::Overflow,
                StatusRegisterFields::Zero,
            ],
            &vec![],
        );
    }
}

#[test]
fn test_cmpi_immediate_unsigned_overflow() {
    for register_index in get_register_index_range() {
        test_immediate_arithmetic_instruction(
            Instruction::CompareImmediate,
            register_index,
            0x5FFF,
            0xFFFF,
            0x5FFF,
            &vec![],
            &vec![StatusRegisterFields::Carry],
        );
    }
}

#[test]
fn test_cmpi_immediate_signed_overflow() {
    for register_index in get_register_index_range() {
        test_immediate_arithmetic_instruction(
            Instruction::CompareImmediate,
            register_index,
            0xDFFF,
            0x7FFF,
            0xDFFF,
            &vec![],
            &vec![StatusRegisterFields::Overflow],
        );
    }
}

#[test]
fn test_cmpi_immediate_both_overflow() {
    for register_index in get_register_index_range() {
        test_immediate_arithmetic_instruction(
            Instruction::CompareImmediate,
            register_index,
            0x5FFF,
            0xBFFF,
            0x5FFF,
            &vec![],
            &vec![
                StatusRegisterFields::Carry,
                StatusRegisterFields::Overflow,
                StatusRegisterFields::Negative,
            ],
        );
    }
}

//
// #### CPCI 0x0B (SBCI, result not written) ####
//

#[test]
fn test_cpci_immediate_wbth_carry_basic() {
    for register_index in get_register_index_range() {
        test_immediate_arithmetic_instruction(
            Instruction::CompareImmediateWithCarry,
            register_index,
            0x5245,
            0x2143,
            0x5245,
            // Test flag clearing (these flags do not reflect the initial register value)
            &vec![
                StatusRegisterFields::Carry,
                StatusRegisterFields::Negative,
                StatusRegisterFields::Overflow,
                StatusRegisterFields::Zero,
            ],
            &vec![],
        );
    }
}

#[test]
fn test_cpci_immediate_with_carry_carry_over() {
    for register_index in get_register_index_range() {
        test_immediate_arithmetic_instruction(
            Instruction::CompareImmediateWithCarry,
            register_index,
            0x0000,
            0xFFFF,
            0x0000,
            &vec![StatusRegisterFields::Zero],
            &vec![StatusRegisterFields::Carry],
        );
        test_immediate_arithmetic_instruction(
            Instruction::CompareImmediateWithCarry,
            register_index,
            0x0001,
            0xFFFF,
            0x0001,
            &vec![StatusRegisterFields::Carry],
            &vec![StatusRegisterFields::Carry],
        );
        test_immediate_arithmetic_instruction(
            Instruction::CompareImmediateWithCarry,
            register_index,
            0x0000,
            0xFFFF,
            0x0000,
            &vec![StatusRegisterFields::Carry],
            &vec![StatusRegisterFields::Carry, StatusRegisterFields::Zero],
        );
    }
}

#[test]
fn test_cpci_immediate_with_carry_unsigned_overflow() {
    for register_index in get_register_index_range() {
        test_immediate_arithmetic_instruction(
            Instruction::CompareImmediateWithCarry,
            register_index,
            0x5FFF,
            0xFFFF,
            0x5FFF,
            &vec![],
            &vec![StatusRegisterFields::Carry],
        );
    }
}

#[test]
fn test_cpci_immediate_with_carry_signed_overflow() {
    for register_index in get_register_index_range() {
        test_immediate_arithmetic_instruction(
            Instruction::CompareImmediateWithCarry,
            register_index,
            0xDFFF,
            0x7FFF,
            0xDFFF,
            &vec![],
            &vec![StatusRegisterFields::Overflow],
        );
    }
}
#[test]
fn test_cpci_immediate_with_carry_both_overflow() {
    for register_index in get_register_index_range() {
        test_immediate_arithmetic_instruction(
            Instruction::CompareImmediateWithCarry,
            register_index,
            0x5FFF,
            0xBFFF,
            0x5FFF,
            &vec![],
            &vec![
                StatusRegisterFields::Carry,
                StatusRegisterFields::Overflow,
                StatusRegisterFields::Negative,
            ],
        );
    }
}

//
// #### TSAI ####
//

#[test]
fn test_tsai_immediate() {
    for register_index in get_register_index_range() {
        test_immediate_arithmetic_instruction(
            Instruction::TestAndImmediate,
            register_index,
            0xF0F0,
            0x0FFF,
            0xF0F0,
            // Test flag clearing (these flags do not reflect the initial register value)
            &vec![
                StatusRegisterFields::Carry,
                StatusRegisterFields::Negative,
                StatusRegisterFields::Overflow,
                StatusRegisterFields::Zero,
            ],
            &vec![],
        );
        test_immediate_arithmetic_instruction(
            Instruction::TestAndImmediate,
            register_index,
            0xFFFF,
            0x0000,
            0xFFFF,
            &vec![],
            &vec![StatusRegisterFields::Zero],
        );
    }
}

//
// #### TSOI 0x0D (ORRI, result not written) ####
//

#[test]
fn test_tsoi_immediate() {
    for register_index in get_register_index_range() {
        test_immediate_arithmetic_instruction(
            Instruction::TestOrImmediate,
            register_index,
            0x0000,
            0xFFFF,
            0x0000,
            // Test flag clearing (these flags do not reflect the initial register value)
            &vec![
                StatusRegisterFields::Carry,
                StatusRegisterFields::Negative,
                StatusRegisterFields::Overflow,
                StatusRegisterFields::Zero,
            ],
            &vec![StatusRegisterFields::Negative],
        );
        test_immediate_arithmetic_instruction(
            Instruction::TestOrImmediate,
            register_index,
            0xC0F0,
            0x0A0E,
            0xC0F0,
            &vec![],
            &vec![StatusRegisterFields::Negative],
        );
    }
}

//
// #### TSXI ####
//

#[test]
fn test_tsxi_immediate() {
    for register_index in get_register_index_range() {
        test_immediate_arithmetic_instruction(
            Instruction::TestXorImmediate,
            register_index,
            0x0000,
            0xFFFF,
            0x0000,
            // Test flag clearing (these flags do not reflect the initial register value)
            &vec![
                StatusRegisterFields::Carry,
                StatusRegisterFields::Negative,
                StatusRegisterFields::Overflow,
                StatusRegisterFields::Zero,
            ],
            &vec![StatusRegisterFields::Negative],
        );
        test_immediate_arithmetic_instruction(
            Instruction::TestXorImmediate,
            register_index,
            0xF0F0,
            0xF0F0,
            0xF0F0,
            &vec![],
            &vec![StatusRegisterFields::Zero],
        );
    }
}

// #### Shifting ####
// There is no room in immediate instruction encoding to store shift information
// There is a SHFI meta instruction but that requires the short immediate instruction encoding, see sirc-vm/devices/generic/device-cpu/tests/instructions/arithmetic_short_immediate_test.rs for those

// TODO: Improve unit test coverage for arithmetic immediate instructions
// category=Testing
// - Test COPI
// - Test CMPR/TSAR/TSXR etc.
