use super::super::shared::AsmResult;
use super::invalid_operands;
use crate::parsers::instruction::{
    parse_instruction, parse_instruction_operands0, AddressingMode, ImmediateType,
};
use crate::parsers::mnemonic::Mnemonic;
use crate::types::instruction::InstructionToken;
use crate::types::numeric::{NumericField, NumericPlaceholder};
use device_cpu::coprocessors::processing_unit::definitions::{
    ImmediateInstructionData, Instruction, InstructionData, RegisterInstructionData, ShiftOperand,
    ShiftType,
};
use nom::error::{ErrorKind, FromExternalError};
use nom_supreme::error::ErrorTree;

fn reject_status_update<'a>(input: &'a str, tag: &str) -> AsmResult<'a, 'a, InstructionToken> {
    let error_string = format!(
        "The [{tag}] opcode does not support an explicit status register update source. Coprocessor calls preserve the status register."
    );
    Err(nom::Err::Failure(ErrorTree::from_external_error(
        input,
        ErrorKind::Fail,
        error_string.as_str(),
    )))
}

fn reject_hidden_destination<'a>(
    input: &'a str,
    tag: &str,
    public_syntax: &str,
) -> AsmResult<'a, 'a, InstructionToken> {
    let error_string = format!(
        "The [{tag}] opcode does not support a destination register field. Use {public_syntax} instead."
    );
    Err(nom::Err::Failure(ErrorTree::from_external_error(
        input,
        ErrorKind::Fail,
        error_string.as_str(),
    )))
}

fn reject_shift<'a>(input: &'a str, tag: &str) -> AsmResult<'a, 'a, InstructionToken> {
    let error_string = format!("The [{tag}] opcode does not support shift syntax.");
    Err(nom::Err::Failure(ErrorTree::from_external_error(
        input,
        ErrorKind::Fail,
        error_string.as_str(),
    )))
}

pub fn coprocessor(i: &str) -> AsmResult<InstructionToken> {
    let input_length = i.len();
    let mut instructions = parse_instruction(&[Mnemonic::Copi, Mnemonic::Copr]);

    let (i_after_instruction, (mnemonic, condition_flag, status_register_update_source)) =
        instructions(i)?;

    if status_register_update_source.is_some() {
        return reject_status_update(i, mnemonic.as_str());
    }

    let (i, operands) = parse_instruction_operands0(i_after_instruction)?;

    match (mnemonic, operands.as_slice()) {
        (Mnemonic::Copi, [AddressingMode::Immediate(immediate_type)]) => match immediate_type {
            ImmediateType::Value(value) => Ok((
                i,
                InstructionToken {
                    input_length,
                    instruction: InstructionData::Immediate(ImmediateInstructionData {
                        op_code: Instruction::CoprocessorCallImmediate,
                        register: 0x0,
                        value: *value,
                        condition_flag,
                        additional_flags: 0x0,
                    }),
                    ..Default::default()
                },
            )),
            ImmediateType::PlaceHolder(placeholder_name) => Ok((
                i,
                InstructionToken {
                    input_length,
                    instruction: InstructionData::Immediate(ImmediateInstructionData {
                        op_code: Instruction::CoprocessorCallImmediate,
                        register: 0x0,
                        value: 0x0,
                        condition_flag,
                        additional_flags: 0x0,
                    }),
                    numeric_placeholders: vec![NumericPlaceholder::new(
                        placeholder_name.clone(),
                        NumericField::Immediate16,
                    )],
                    ..Default::default()
                },
            )),
            ImmediateType::SymbolRef(_) => {
                let error_string =
                    format!("The [{mnemonic}] opcode does not support symbol refs at this time");
                Err(nom::Err::Failure(ErrorTree::from_external_error(
                    i_after_instruction,
                    ErrorKind::Fail,
                    error_string.as_str(),
                )))
            }
        },
        (Mnemonic::Copi, [AddressingMode::Immediate(_), AddressingMode::ShiftDefinition(_)])
        | (
            Mnemonic::Copr,
            [AddressingMode::DirectRegister(_), AddressingMode::ShiftDefinition(_)],
        ) => reject_shift(i_after_instruction, mnemonic.as_str()),
        (Mnemonic::Copi, [AddressingMode::DirectRegister(_), ..]) => {
            reject_hidden_destination(i_after_instruction, mnemonic.as_str(), "COPI #value")
        }
        (Mnemonic::Copr, [AddressingMode::DirectRegister(src_register)]) => Ok((
            i,
            InstructionToken {
                input_length,
                instruction: InstructionData::Register(RegisterInstructionData {
                    op_code: Instruction::CoprocessorCallRegister,
                    r1: 0x0,
                    r2: 0x0,
                    r3: src_register.to_register_index(),
                    shift_operand: ShiftOperand::Immediate,
                    shift_type: ShiftType::None,
                    shift_count: 0,
                    condition_flag,
                    additional_flags: 0x0,
                }),
                ..Default::default()
            },
        )),
        (
            Mnemonic::Copr,
            [AddressingMode::DirectRegister(_), AddressingMode::DirectRegister(_), ..],
        ) => reject_hidden_destination(i_after_instruction, mnemonic.as_str(), "COPR rS"),
        _ => invalid_operands(i_after_instruction, mnemonic),
    }
}
