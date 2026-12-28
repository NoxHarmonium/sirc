use crate::types::data::{is_string_character, DataToken, DataType, DB_VALUE, DQ_VALUE, DW_VALUE};
use crate::types::numeric::{Constants, NumericOperand};
use crate::types::object::{ObjectDefinition, RefType, SymbolDefinition, SymbolRef};
use crate::types::shared::{NumberType, Token};
use crate::utils::source::line_column;

use device_cpu::coprocessors::processing_unit::definitions::{
    INSTRUCTION_SIZE_BYTES, INSTRUCTION_SIZE_WORDS,
};
use device_cpu::coprocessors::processing_unit::encoding::encode_instruction;
use sirc_debug_info::ObjectDebugInfo;

use sha2::{Digest, Sha256};

use std::collections::HashMap;

/// The first byte address past the 24 bit word address space.
const ADDRESS_SPACE_BYTES: u64 = 0x0100_0000 * 2;

/// The bytes a data directive puts in the program. A label reference leaves zeros for the linker.
fn encode_data(data: &DataToken, placeholders: &Constants) -> Result<Vec<u8>, String> {
    let width = usize::from(data.size_bytes);
    let number = match &data.value {
        // The parser checks all of this, but tokens can also be built directly
        DataType::Text(text) if !text.chars().all(is_string_character) => {
            return Err("A string can only hold printable ASCII characters and escapes".into())
        }
        DataType::Text(text) if data.size_bytes == DB_VALUE && !text.is_empty() => {
            return Ok(text.bytes().collect())
        }
        DataType::Text(text) if data.size_bytes == DW_VALUE => {
            return Ok(text.bytes().chain([0]).flat_map(|byte| [0, byte]).collect())
        }
        DataType::Text(_) => {
            return Err("A string needs .STR, or .DB and at least one character".into())
        }
        DataType::Value(number) => number.clone(),
        DataType::PlaceHolder(reference) => {
            NumericOperand::Constant(reference.clone()).resolve(placeholders)?
        }
        DataType::SymbolRef(symbol_ref) => {
            // A full address is 24 bits and an offset or half address is 16.
            let minimum = if symbol_ref.ref_type == RefType::FullAddress {
                DQ_VALUE
            } else {
                DW_VALUE
            };
            if data.size_bytes < minimum {
                return Err(format!(
                    "Label [{}] does not fit; use .DQ for a full address, or .DW with .l, .u or .r",
                    symbol_ref.name
                ));
            }
            return Ok(vec![0; width]);
        }
    };

    // Either sign may be used, so long as the bits fit: .DB takes -128..255.
    if data.size_bytes < DQ_VALUE {
        let value = if matches!(number.number_type, NumberType::SignedDecimal) {
            i64::from(number.value.cast_signed())
        } else {
            i64::from(number.value)
        };
        let bits = 8 * u32::from(data.size_bytes);
        let (minimum, maximum) = (-(1_i64 << (bits - 1)), (1_i64 << bits) - 1);
        if !(minimum..=maximum).contains(&value) {
            return Err(format!(
                "Value {value} does not fit in {width} byte(s); expected {minimum}..{maximum}"
            ));
        }
    }
    Ok(number.value.to_be_bytes()[4 - width..].to_vec())
}

/// The image being assembled, which remembers which bytes have been written.
#[derive(Default)]
struct Program {
    bytes: Vec<u8>,
    used: Vec<bool>,
}

impl Program {
    fn write(&mut self, address: u32, bytes: &[u8]) -> Result<(), String> {
        let start = address as usize;
        let end = start + bytes.len();
        if end as u64 > ADDRESS_SPACE_BYTES {
            return Err("Address is past the end of the 24 bit address space".into());
        }
        if end > self.bytes.len() {
            self.bytes.resize(end, 0);
            self.used.resize(end, false);
        }
        if self.used[start..end].contains(&true) {
            return Err(format!(
                "Overlaps code or data already placed at word address 0x{:X}; check .ORG",
                address / 2
            ));
        }
        self.bytes[start..end].copy_from_slice(bytes);
        self.used[start..end].fill(true);
        Ok(())
    }
}

#[derive(Debug, Clone)]
pub struct AssemblyError {
    pub input_offset: usize,
    pub message: String,
}

fn bind_labels(symbols: &mut Vec<SymbolDefinition>, pending: &mut Vec<(String, u32)>, offset: u32) {
    symbols.extend(
        pending
            .drain(..)
            .map(|(name, line)| SymbolDefinition { name, offset, line }),
    );
}

pub fn build_object(
    tokens: Vec<Token>,
    original_filename: String,
    original_input: String,
) -> ObjectDefinition {
    try_build_object(tokens, original_filename, original_input)
        .expect("Invalid source passed to build_object; use try_build_object for diagnostics")
}

pub fn try_build_object(
    tokens: Vec<Token>,
    original_filename: String,
    original_input: String,
) -> Result<ObjectDefinition, AssemblyError> {
    let original_input_length = original_input.len();
    let mut symbols: Vec<SymbolDefinition> = vec![];
    let mut label_positions = HashMap::new();
    let mut symbol_refs: Vec<SymbolRef> = vec![];
    let mut placeholders = Constants::new();
    // The next free byte. Addresses the CPU sees are words, so this is twice the word address.
    let mut offset: u32 = 0x0;
    // Labels take the address of whatever comes next, which is only known once it has been aligned.
    let mut pending_labels: Vec<(String, u32)> = vec![];
    // How far into the source lines have been counted, and the line number there.
    let mut counted_lines = (0, 1_u32);
    // Set while the last word holds one .DB byte, so the next .DB can take the other half.
    let mut half_word = false;
    let mut program = Program::default();
    let mut debug_info = ObjectDebugInfo {
        original_filename,
        original_input,
        ..Default::default()
    };

    for token in tokens {
        let file_position = token
            .input_length()
            .map_or(0, |length| original_input_length - length);
        let at_token = |message| AssemblyError {
            input_offset: file_position,
            message,
        };

        match token {
            Token::Instruction(data) => {
                // Instructions start on an even word, so an odd run of data is padded.
                offset = offset.next_multiple_of(INSTRUCTION_SIZE_BYTES);
                half_word = false;
                bind_labels(&mut symbols, &mut pending_labels, offset);

                if let Some(symbol_ref) = &data.symbol_ref {
                    symbol_refs.push(SymbolRef {
                        name: symbol_ref.name.clone(),
                        offset,
                        ref_type: symbol_ref.ref_type,
                        data_size: None,
                    });
                }

                let instruction =
                    data.resolve_numeric_operands(&placeholders, original_input_length)?;

                program
                    .write(offset, &encode_instruction(&instruction))
                    .map_err(at_token)?;
                debug_info
                    .program_to_input_offset_mapping
                    .insert(offset / INSTRUCTION_SIZE_WORDS, file_position);

                offset += INSTRUCTION_SIZE_BYTES;
            }
            Token::Label(data) => {
                let input_offset = file_position;
                if let Some(previous) = label_positions.insert(data.name.clone(), input_offset) {
                    let (line, _) = line_column(&debug_info.original_input, previous);
                    return Err(AssemblyError {
                        input_offset,
                        message: format!(
                            "Duplicate label [{}]; first defined in {}:{line}",
                            data.name, debug_info.original_filename
                        ),
                    });
                }
                // Counted on from the last label, as counting from the start each time is quadratic.
                let (counted_to, line) = &mut counted_lines;
                let new_lines = debug_info.original_input[*counted_to..input_offset]
                    .matches('\n')
                    .count();
                *counted_to = input_offset;
                *line += u32::try_from(new_lines).unwrap_or(0);
                pending_labels.push((data.name, *line));
                // A label needs a word address of its own.
                half_word = false;
            }
            Token::Comment(_) => {
                // Do nothing.
            }
            Token::Origin(data) => {
                if data.offset & 1 != 0 {
                    return Err(AssemblyError {
                        input_offset: file_position,
                        message: ".ORG requires an even word address".into(),
                    });
                }
                bind_labels(&mut symbols, &mut pending_labels, offset);
                half_word = false;
                // Word based addressing to match CPU
                offset = data
                    .offset
                    .checked_mul(2)
                    .filter(|bytes| u64::from(*bytes) < ADDRESS_SPACE_BYTES)
                    .ok_or_else(|| {
                        at_token(".ORG is past the end of the 24 bit address space".into())
                    })?;
            }
            Token::Data(data) => {
                // Point at the constant if there is one, as that is what is likely to be wrong.
                let input_offset = match &data.value {
                    DataType::PlaceHolder(reference) => {
                        original_input_length - reference.input_length
                    }
                    _ => file_position,
                };
                let data_error = |message| AssemblyError {
                    input_offset,
                    message,
                };
                let encoded = encode_data(&data, &placeholders).map_err(data_error)?;
                let mut bytes = encoded.as_slice();

                if data.size_bytes == DB_VALUE && half_word {
                    // The next byte goes in the low half of the word just started.
                    program.write(offset - 1, &bytes[..1]).map_err(data_error)?;
                    half_word = false;
                    bytes = &bytes[1..];
                    if bytes.is_empty() {
                        continue;
                    }
                }

                offset = offset.next_multiple_of(2);
                bind_labels(&mut symbols, &mut pending_labels, offset);
                if let DataType::SymbolRef(symbol_ref) = &data.value {
                    symbol_refs.push(SymbolRef {
                        name: symbol_ref.name.clone(),
                        offset,
                        ref_type: symbol_ref.ref_type,
                        data_size: Some(data.size_bytes),
                    });
                }
                program.write(offset, bytes).map_err(data_error)?;
                half_word = data.size_bytes == DB_VALUE && bytes.len() % 2 == 1;
                let length = u32::try_from(bytes.len())
                    .map_err(|_| data_error("This data is too long".into()))?;
                offset += length.next_multiple_of(2);
            }
            Token::Equ(data) => {
                let input_offset = match &data.value {
                    NumericOperand::Constant(reference) => {
                        original_input_length - reference.input_length
                    }
                    NumericOperand::Literal(_) => 0,
                };
                let number =
                    data.value
                        .resolve(&placeholders)
                        .map_err(|message| AssemblyError {
                            input_offset,
                            message,
                        })?;
                placeholders.insert(data.placeholder_name, number);
            }
        }
    }

    bind_labels(
        &mut symbols,
        &mut pending_labels,
        offset.next_multiple_of(2),
    );

    // Pad to an even word, so that an object linked after this one starts aligned.
    let mut bytes = program.bytes;
    bytes.resize(
        bytes
            .len()
            .next_multiple_of(INSTRUCTION_SIZE_BYTES as usize),
        0,
    );

    // Calculate hash as a stable way to refer to sources
    let mut hasher = Sha256::new();
    hasher.update(&bytes);
    debug_info.checksum = hex::encode(hasher.finalize());

    Ok(ObjectDefinition {
        symbols,
        symbol_refs,
        program: bytes,
        debug_info: Some(debug_info),
    })
}
