use super::super::shared::AsmResult;
use super::invalid_operands;
use super::numeric_field;
use crate::parsers::instruction::{parse_instruction, parse_instruction_operands0, AddressingMode};
use crate::parsers::mnemonic::Mnemonic;
use crate::types::instruction::InstructionToken;
use crate::types::numeric::NumericField;
use device_cpu::coprocessors::processing_unit::definitions::{
    ImmediateInstructionData, Instruction, InstructionData,
};
use device_cpu::registers::{AddressRegisterName, RegisterName};
use nom::error::{ErrorKind, FromExternalError};
use nom_supreme::error::ErrorTree;

///
/// Parses meta instructions that encode into exception co-processor COP instructions
///
/// ```
/// use toolchain::parsers::opcodes::exception::exception;
/// use toolchain::types::instruction::InstructionToken;
/// use device_cpu::coprocessors::processing_unit::definitions::{ConditionFlags, Instruction, InstructionData, RegisterInstructionData};
/// use nom_supreme::error::ErrorTree;
/// use nom_supreme::final_parser::{final_parser, Location};
///
/// let parsed_instruction = match final_parser::<&str, InstructionToken, ErrorTree<&str>, ErrorTree<Location>>(exception)("RSET|==") {
///   Ok(tokens) => tokens,
///   Err(error) => panic!("Error parsing instruction:\n{}", error),
/// };
/// let (op_code, condition_flag) = match parsed_instruction.instruction {
///     InstructionData::Immediate(inner) => (inner.op_code, inner.condition_flag),
///     _ => panic!("Incorrect instruction was parsed")
/// };
///
/// assert_eq!(op_code, Instruction::CoprocessorCallImmediate);
/// assert_eq!(condition_flag, ConditionFlags::Equal);
/// ```
pub fn exception(i: &str) -> AsmResult<InstructionToken> {
    let input_length = i.len();
    let mut instructions = parse_instruction(&[
        Mnemonic::Excp,
        Mnemonic::Wait,
        Mnemonic::Rete,
        Mnemonic::Rset,
        Mnemonic::Etfr,
        Mnemonic::Ettr,
    ]);

    let (i_after_instruction, (mnemonic, condition_flag, status_register_update_source)) =
        instructions(i)?;

    if status_register_update_source.is_some() {
        let error_string =
            format!("The [{mnemonic}] opcode does not support an explicit status register update source. Only ALU instructions can update the status register as a side-effect.");
        return Err(nom::Err::Failure(ErrorTree::from_external_error(
            i,
            ErrorKind::Fail,
            error_string.as_str(),
        )));
    }

    let (i, operands) = parse_instruction_operands0(i_after_instruction)?;

    let (base, numeric) = match (mnemonic, operands.as_slice()) {
        (Mnemonic::Excp, [AddressingMode::Immediate(value)]) => {
            (0x1100, Some((value, NumericField::ExceptionVector)))
        }
        (Mnemonic::Wait, []) => (0x1900, None),
        (Mnemonic::Rete, []) => (0x1a00, None),
        (Mnemonic::Rset, []) => (0x1b00, None),
        (Mnemonic::Etfr, [AddressingMode::Immediate(value)]) => {
            (0x1c30, Some((value, NumericField::ExceptionLinkIndex)))
        }
        (Mnemonic::Ettr, [AddressingMode::Immediate(value)]) => {
            (0x1d30, Some((value, NumericField::ExceptionLinkIndex)))
        }
        (
            Mnemonic::Etfr,
            [AddressingMode::DirectRegister(RegisterName::R7), AddressingMode::Immediate(value)],
        ) => (0x1c20, Some((value, NumericField::ExceptionLinkIndex))),
        (
            Mnemonic::Ettr,
            [AddressingMode::Immediate(value), AddressingMode::DirectRegister(RegisterName::R7)],
        ) => (0x1d20, Some((value, NumericField::ExceptionLinkIndex))),
        (
            Mnemonic::Etfr,
            [AddressingMode::DirectAddressRegister(AddressRegisterName::Address), AddressingMode::Immediate(value)],
        ) => (0x1c10, Some((value, NumericField::ExceptionLinkIndex))),
        (
            Mnemonic::Ettr,
            [AddressingMode::Immediate(value), AddressingMode::DirectAddressRegister(AddressRegisterName::Address)],
        ) => (0x1d10, Some((value, NumericField::ExceptionLinkIndex))),
        _ => {
            // These two have fixed operand positions that examples would not show
            let syntax = match mnemonic {
                Mnemonic::Etfr => "ETFR #n, ETFR a, #n, or ETFR r7, #n (n = 0..7)",
                Mnemonic::Ettr => "ETTR #n, ETTR #n, a, or ETTR #n, r7 (n = 0..7)",
                _ => return invalid_operands(i_after_instruction, mnemonic),
            };
            let error_string = format!("Invalid addressing mode for {mnemonic}, expected {syntax}");
            return Err(nom::Err::Failure(ErrorTree::from_external_error(
                i_after_instruction,
                ErrorKind::Fail,
                error_string.as_str(),
            )));
        }
    };
    let (value, numeric_placeholders) = numeric.map_or_else(
        || Ok((0, Vec::new())),
        |(operand, field)| numeric_field(i_after_instruction, operand, field),
    )?;
    Ok((
        i,
        InstructionToken {
            input_length,
            instruction: InstructionData::Immediate(ImmediateInstructionData {
                op_code: Instruction::CoprocessorCallImmediate,
                register: 0,
                value: base | value,
                additional_flags: 0,
                condition_flag,
            }),
            numeric_placeholders,
            ..Default::default()
        },
    ))
}
