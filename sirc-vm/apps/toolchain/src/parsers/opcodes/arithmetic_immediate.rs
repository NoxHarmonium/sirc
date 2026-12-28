use super::invalid_operands;
use crate::parsers::data::override_ref_token_type_if_implied;
use crate::parsers::instruction::{
    parse_instruction, parse_instruction_operands0, AddressingMode, ImmediateType,
};
use crate::parsers::mnemonic::Mnemonic;
use crate::parsers::shared::split_shift_definition_data;
use crate::types::instruction::InstructionToken;
use crate::types::numeric::{NumericField, NumericPlaceholder};
use crate::types::object::RefType;
use device_cpu::coprocessors::processing_unit::definitions::{
    ImmediateInstructionData, Instruction, InstructionData, ShiftOperand, ShiftType,
    ShortImmediateInstructionData, StatusRegisterUpdateSource,
};
use device_cpu::registers::RegisterName;
use nom::error::{ErrorKind, FromExternalError};
use nom_supreme::error::ErrorTree;

fn tag_to_instruction_long(mnemonic: Mnemonic) -> Instruction {
    match mnemonic {
        Mnemonic::Addi => Instruction::AddImmediate,
        Mnemonic::Adci => Instruction::AddImmediateWithCarry,
        Mnemonic::Subi => Instruction::SubtractImmediate,
        Mnemonic::Sbci => Instruction::SubtractImmediateWithCarry,
        Mnemonic::Andi => Instruction::AndImmediate,
        Mnemonic::Orri => Instruction::OrImmediate,
        Mnemonic::Xori => Instruction::XorImmediate,
        Mnemonic::Cmni => Instruction::CompareNegativeImmediate,
        Mnemonic::Cnci => Instruction::CompareNegativeImmediateWithCarry,
        Mnemonic::Cmpi => Instruction::CompareImmediate,
        Mnemonic::Cpci => Instruction::CompareImmediateWithCarry,
        Mnemonic::Tsai => Instruction::TestAndImmediate,
        Mnemonic::Tsoi => Instruction::TestOrImmediate,
        Mnemonic::Tsxi => Instruction::TestXorImmediate,
        _ => panic!("No instruction mapping for [{mnemonic}]"),
    }
}

fn tag_to_instruction_short(mnemonic: Mnemonic) -> Instruction {
    match mnemonic {
        Mnemonic::Addi => Instruction::AddShortImmediate,
        Mnemonic::Adci => Instruction::AddShortImmediateWithCarry,
        Mnemonic::Subi => Instruction::SubtractShortImmediate,
        Mnemonic::Sbci => Instruction::SubtractShortImmediateWithCarry,
        Mnemonic::Andi => Instruction::AndShortImmediate,
        // SHFT is a "meta instruction" i.e. it does not have its own opcode - It is just OrShortImmediate but status register is updated from shift not ALU
        // We use OrShortImmediate because it is a no-op with a hardcoded zero value (other instructions could probably also work)
        Mnemonic::Orri | Mnemonic::Shft => Instruction::OrShortImmediate,
        Mnemonic::Xori => Instruction::XorShortImmediate,
        Mnemonic::Cmni => Instruction::CompareNegativeShortImmediate,
        Mnemonic::Cnci => Instruction::CompareNegativeShortImmediateWithCarry,
        Mnemonic::Cmpi => Instruction::CompareShortImmediate,
        Mnemonic::Cpci => Instruction::CompareShortImmediateWithCarry,
        Mnemonic::Tsai => Instruction::TestAndShortImmediate,
        Mnemonic::Tsoi => Instruction::TestOrShortImmediate,
        Mnemonic::Tsxi => Instruction::TestXorShortImmediate,
        _ => panic!("No instruction mapping for [{mnemonic}]"),
    }
}

use super::super::shared::AsmResult;

///
/// Parses immediate arithmetic/logic opcodes
///
/// ```
/// use toolchain::parsers::opcodes::arithmetic_immediate::arithmetic_immediate;
/// use toolchain::types::instruction::InstructionToken;
/// use device_cpu::coprocessors::processing_unit::definitions::{ConditionFlags, Instruction, InstructionData, ImmediateInstructionData, ShiftType};
///
///
/// let (_, parsed_instruction) = arithmetic_immediate("ADDI|!= r2, #123, LSL #2\n").unwrap();
/// let (op_code, register, value, shift_type, shift_count, condition_flag, additional_flags) = match parsed_instruction.instruction {
///     InstructionData::ShortImmediate(inner) => (inner.op_code, inner.register, inner.value, inner.shift_type, inner.shift_count, inner.condition_flag, inner.additional_flags),
///     _ => panic!("Incorrect instruction was parsed")
/// };
///
/// assert_eq!(op_code, Instruction::AddShortImmediate);
/// assert_eq!(register, 1); // r2
/// assert_eq!(value, 123);
/// assert_eq!(shift_type, ShiftType::LogicalLeftShift);
/// assert_eq!(shift_count, 0x2);
/// assert_eq!(additional_flags, 0x1);
/// assert_eq!(condition_flag, ConditionFlags::NotEqual);
///
/// ```
pub fn arithmetic_immediate(i: &str) -> AsmResult<InstructionToken> {
    let input_length = i.len();
    let mut instructions = parse_instruction(&[
        Mnemonic::Addi,
        Mnemonic::Adci,
        Mnemonic::Subi,
        Mnemonic::Sbci,
        Mnemonic::Andi,
        Mnemonic::Orri,
        Mnemonic::Xori,
        Mnemonic::Cmni,
        Mnemonic::Cnci,
        Mnemonic::Cmpi,
        Mnemonic::Cpci,
        Mnemonic::Tsai,
        Mnemonic::Tsoi,
        Mnemonic::Tsxi,
        Mnemonic::Shft,
    ]);

    let (i_after_instruction, (mnemonic, condition_flag, status_register_update_source)) =
        instructions(i)?;

    let (i, operands) = parse_instruction_operands0(i_after_instruction)?;

    let default_status_register_update_source =
        status_register_update_source.unwrap_or(StatusRegisterUpdateSource::Alu);

    let construct_immediate_instruction = |value: u16, dest_register: RegisterName| {
        InstructionData::Immediate(ImmediateInstructionData {
            op_code: tag_to_instruction_long(mnemonic),
            register: dest_register.to_register_index(),
            value,
            condition_flag,
            additional_flags: default_status_register_update_source.to_flags(),
        })
    };

    let construct_short_immediate_instruction =
        |value: u8,
         dest_register: RegisterName,
         shift_operand: ShiftOperand,
         shift_type: ShiftType,
         shift_count: u8,
         status_register_update_source: StatusRegisterUpdateSource| {
            InstructionData::ShortImmediate(ShortImmediateInstructionData {
                op_code: tag_to_instruction_short(mnemonic),
                register: dest_register.to_register_index(),
                value,
                condition_flag,
                additional_flags: status_register_update_source.to_flags(),
                shift_operand,
                shift_type,
                shift_count,
            })
        };

    let incorrect_shft_usage_error = || -> AsmResult<InstructionToken> {
        let error_string = format!("The [{mnemonic}] meta instruction only supports a single register operand with a shift definition (e.g. SHFT r1, LSL #1).");
        Err(nom::Err::Failure(ErrorTree::from_external_error(
            i_after_instruction,
            ErrorKind::Fail,
            error_string.as_str(),
        )))
    };

    match operands.as_slice() {
        [AddressingMode::DirectRegister(dest_register), AddressingMode::ShiftDefinition(shift_definition_data)] => {
            if mnemonic == Mnemonic::Shft {
                let (shift_operand, shift_type, shift_count) =
                    split_shift_definition_data(shift_definition_data);
                Ok((
                    i,
                    InstructionToken {
                        numeric_placeholders: shift_definition_data.numeric_placeholders(),
                        input_length,
                        instruction: construct_short_immediate_instruction(
                            0x0,
                            *dest_register,
                            shift_operand,
                            shift_type,
                            shift_count,
                            status_register_update_source
                                .unwrap_or(StatusRegisterUpdateSource::Shift),
                        ),
                        symbol_ref: None,
                    },
                ))
            } else {
                let error_string = format!("The [{mnemonic}] meta instruction does not support a single register operand with a shift definition. Only the SHFT instruction supports that.");
                Err(nom::Err::Failure(ErrorTree::from_external_error(
                    i_after_instruction,
                    ErrorKind::Fail,
                    error_string.as_str(),
                )))
            }
        }
        [AddressingMode::DirectRegister(dest_register), AddressingMode::Immediate(immediate_type)] => {
            if mnemonic == Mnemonic::Shft {
                incorrect_shft_usage_error()
            } else {
                match immediate_type {
                    ImmediateType::Value(value) => Ok((
                        i,
                        InstructionToken {
                            input_length,
                            instruction: construct_immediate_instruction(
                                value.to_owned(),
                                *dest_register,
                            ),
                            ..Default::default()
                        },
                    )),
                    ImmediateType::PlaceHolder(placeholder_name) => Ok((
                        i,
                        InstructionToken {
                            input_length,
                            instruction: construct_immediate_instruction(0x0, *dest_register),
                            numeric_placeholders: vec![NumericPlaceholder::new(
                                placeholder_name.clone(),
                                NumericField::Immediate16,
                            )],
                            ..Default::default()
                        },
                    )),
                    ImmediateType::SymbolRef(ref_token) => Ok((
                        i,
                        InstructionToken {
                            input_length,
                            instruction: construct_immediate_instruction(0x0, *dest_register),
                            symbol_ref: Some(override_ref_token_type_if_implied(
                                ref_token,
                                RefType::LowerWord,
                            )),
                            ..Default::default()
                        },
                    )),
                }
            }
        }
        [AddressingMode::DirectRegister(dest_register), AddressingMode::Immediate(immediate_type), AddressingMode::ShiftDefinition(shift_definition_data)] =>
        {
            let (shift_operand, shift_type, shift_count) =
                split_shift_definition_data(shift_definition_data);
            if mnemonic == Mnemonic::Shft {
                incorrect_shft_usage_error()
            } else {
                match immediate_type {
                    ImmediateType::Value(value) => {
                        let short_value: Result<u8, _> = (*value).try_into();
                        short_value.map_or_else(|_| {
                          let error_string = format!("Immediate values must fit into 8 bits when using a shift definition ({value} > 0xFF)");
                        Err(nom::Err::Failure(ErrorTree::from_external_error(
                            i_after_instruction,
                            ErrorKind::Fail,
                            error_string.as_str(),
                        )))
                    },|short_value| {
                        Ok((
                            i,
                            InstructionToken {
                        numeric_placeholders: shift_definition_data.numeric_placeholders(),
                                input_length,
                                instruction: construct_short_immediate_instruction(
                                    short_value,
                                    *dest_register,
                                    shift_operand,
                                    shift_type,
                                    shift_count,
                                     default_status_register_update_source,
                                ),
                                symbol_ref: None,
                            },
                        ))
                    })
                    }
                    ImmediateType::PlaceHolder(placeholder_name) => Ok((
                        i,
                        InstructionToken {
                            input_length,
                            instruction: construct_short_immediate_instruction(
                                0x0,
                                *dest_register,
                                shift_operand,
                                shift_type,
                                shift_count,
                                default_status_register_update_source,
                            ),
                            numeric_placeholders: {
                                let mut placeholders = vec![NumericPlaceholder::new(
                                    placeholder_name.clone(),
                                    NumericField::Immediate8,
                                )];
                                placeholders.extend(shift_definition_data.numeric_placeholders());
                                placeholders
                            },
                            ..Default::default()
                        },
                    )),
                    ImmediateType::SymbolRef(_) => {
                        let error_string = format!(
                            "A label reference needs a 16-bit immediate, and adding a shift to [{mnemonic}] reduces the immediate to 8 bits"
                        );
                        Err(nom::Err::Failure(ErrorTree::from_external_error(
                            i_after_instruction,
                            ErrorKind::Fail,
                            error_string.as_str(),
                        )))
                    }
                }
            }
        }
        _ => invalid_operands(i_after_instruction, mnemonic),
    }
}
