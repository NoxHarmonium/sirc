use crate::types::object::{ObjectDefinition, RefType};
use device_cpu::coprocessors::processing_unit::definitions::{
    ImmediateInstructionData, Instruction, InstructionData, INSTRUCTION_SIZE_WORDS,
};
use device_cpu::coprocessors::processing_unit::encoding::{decode_instruction, encode_instruction};
use std::fmt::Write;
use std::io;

/// One past the last word address the CPU's 24 bit address bus can reach.
const ADDRESS_SPACE_WORDS: u64 = 0x0100_0000;

fn link_error(message: String) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn resolve_16_bit_ref_value(
    ref_type: RefType,
    target_offset_words: u32,
    full_offset: i32,
) -> Result<u16, String> {
    match ref_type {
        RefType::Offset => i16::try_from(full_offset)
            .map(|offset| offset as u16)
            .map_err(|_| {
                format!(
                    "is {full_offset} words away, which does not fit in a relative reference ({}..{})",
                    i16::MIN,
                    i16::MAX
                )
            }),
        RefType::LowerWord => Ok(bytemuck::cast::<u32, [u16; 2]>(target_offset_words)[0]),
        RefType::UpperWord => Ok(bytemuck::cast::<u32, [u16; 2]>(target_offset_words)[1]),
        RefType::FullAddress => {
            Err("is used as a full address, which needs the .DQ directive".into())
        }
        RefType::Implied => Err("has a reference the assembler did not resolve".into()),
    }
}

fn resolve_data_symbol_ref_bytes(
    ref_type: RefType,
    target_offset_words: u32,
    full_offset: i32,
) -> Result<[u8; 4], String> {
    if ref_type == RefType::FullAddress {
        return Ok(u32::to_be_bytes(target_offset_words));
    }
    let [high, low] =
        resolve_16_bit_ref_value(ref_type, target_offset_words, full_offset)?.to_be_bytes();
    Ok([0x0, 0x0, high, low])
}

/// Each object's file name and the word address it is placed at.
fn placements(
    objects: &[ObjectDefinition],
    segment_offset: u32,
) -> impl Iterator<Item = (u32, String, &ObjectDefinition)> {
    let mut base = segment_offset;
    objects.iter().enumerate().map(move |(index, object)| {
        let file = object.debug_info.as_ref().map_or_else(
            || format!("object {}", index + 1),
            |info| info.original_filename.clone(),
        );
        let address = base;
        base = base.saturating_add(object_words(object));
        (address, file, object)
    })
}

fn object_words(object: &ObjectDefinition) -> u32 {
    u32::try_from(object.program.len() / 2).unwrap_or(u32::MAX)
}

/// Lists where each object of a link ended up and how big it is, in words.
pub fn object_listing(objects: &[ObjectDefinition], segment_offset: u32) -> String {
    let mut listing = "address   words     file\n".to_string();
    for (address, file, object) in placements(objects, segment_offset) {
        let words = object_words(object);
        // Writing to a String cannot fail.
        let _ = writeln!(listing, "0x{address:06X}  0x{words:06X}  {file}");
    }
    listing
}

/// Lists where each object and each label of a link ended up, as word addresses.
pub fn map_listing(objects: &[ObjectDefinition], segment_offset: u32) -> String {
    let mut symbols = Vec::new();
    for (base, file, object) in placements(objects, segment_offset) {
        symbols.extend(object.symbols.iter().map(|symbol| {
            let address = base + symbol.offset / INSTRUCTION_SIZE_WORDS;
            (address, symbol.name.clone(), file.clone())
        }));
    }
    symbols.sort();

    let width = symbols.iter().map(|(_, name, _)| name.len()).max();
    let width = width.unwrap_or(0).max("name".len());
    let mut lines = vec![
        format!("Objects\n{}", object_listing(objects, segment_offset)),
        format!("Symbols\naddress   {:width$}  file", "name"),
    ];
    lines.extend(
        symbols
            .iter()
            .map(|(address, name, file)| format!("0x{address:06X}  {name:width$}  {file}")),
    );
    lines.join("\n") + "\n"
}

/// Patch an already merged object's symbol references without filesystem or CLI I/O.
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::cast_lossless
)]
pub fn link_object(object_file: &ObjectDefinition, segment_offset: u32) -> io::Result<Vec<u8>> {
    let end_words = u64::from(segment_offset)
        + object_file.program.len() as u64 / u64::from(INSTRUCTION_SIZE_WORDS);
    if end_words > ADDRESS_SPACE_WORDS {
        return Err(link_error(format!(
            "Program ends at word address 0x{end_words:X}, past the end of the 24 bit address space"
        )));
    }

    let mut linked_program = object_file.program.clone();

    for symbol_ref in &object_file.symbol_refs {
        let target_symbol = object_file
            .symbols
            .iter()
            .find(|symbol| symbol.name == symbol_ref.name)
            .ok_or_else(|| {
                link_error(format!(
                    "Cannot find symbol [{}] in symbol definitions. Check you have a label with that name defined in your program.",
                    symbol_ref.name
                ))
            })?;
        let symbol_error = |message| link_error(format!("Symbol [{}] {message}", symbol_ref.name));

        // TODO: Clear up confusion between byte addressing and instruction addressing in linker
        // category=Refactoring
        // Sometimes we use words, sometimes bytes, sometimes even double words (see also debug info etc.)
        let target_offset_words = (target_symbol.offset / INSTRUCTION_SIZE_WORDS) + segment_offset;
        // A label at the very end of the program has no word of its own.
        if u64::from(target_offset_words) >= ADDRESS_SPACE_WORDS {
            return Err(symbol_error(
                "is past the end of the 24 bit address space".into(),
            ));
        }
        let program_offset_bytes = symbol_ref.offset as usize;
        let program_offset_words =
            (program_offset_bytes as u32 / INSTRUCTION_SIZE_WORDS) + segment_offset;

        let full_offset = target_offset_words as i32 - program_offset_words as i32;

        if let Some(data_size) = symbol_ref.data_size {
            let value_to_insert_bytes = resolve_data_symbol_ref_bytes(
                symbol_ref.ref_type,
                target_offset_words,
                full_offset,
            )
            .map_err(symbol_error)?;
            // A .DW takes the low two bytes, which the assembler has checked is all there is.
            let width = usize::from(data_size);
            linked_program[program_offset_bytes..program_offset_bytes + width]
                .copy_from_slice(&value_to_insert_bytes[4 - width..]);
        } else {
            let slot = linked_program
                .get_mut(program_offset_bytes..)
                .and_then(<[u8]>::first_chunk_mut::<4>)
                .ok_or_else(|| symbol_error("is referenced past the end of the program".into()))?;
            let instruction = decode_instruction(*slot);
            let patched_instruction = match instruction {
                InstructionData::Immediate(data) => match data.op_code {
                    Instruction::LoadEffectiveAddressAndLinkFromIndirectImmediatePostIncrement
                    | Instruction::LoadEffectiveAddressFromIndirectImmediatePreDecrement
                    | Instruction::LoadEffectiveAddressFromIndirectImmediate
                    | Instruction::LoadEffectiveAddressAndLinkFromIndirectImmediate
                    | Instruction::MoveRegisterFromImmediate
                    | Instruction::LoadRegisterFromIndirectImmediate
                    | Instruction::LoadRegisterFromIndirectImmediatePostIncrement
                    | Instruction::StoreRegisterToIndirectImmediatePreDecrement
                    | Instruction::StoreRegisterToIndirectImmediate
                    | Instruction::AddImmediate
                    | Instruction::AddImmediateWithCarry
                    | Instruction::SubtractImmediate
                    | Instruction::SubtractImmediateWithCarry
                    | Instruction::AndImmediate
                    | Instruction::OrImmediate
                    | Instruction::XorImmediate
                    | Instruction::CompareNegativeImmediate
                    | Instruction::CompareNegativeImmediateWithCarry
                    | Instruction::CompareImmediate
                    | Instruction::CompareImmediateWithCarry
                    | Instruction::TestAndImmediate
                    | Instruction::TestOrImmediate
                    | Instruction::TestXorImmediate => {
                        InstructionData::Immediate(ImmediateInstructionData {
                            op_code: data.op_code,
                            register: data.register,
                            value: resolve_16_bit_ref_value(
                                symbol_ref.ref_type,
                                target_offset_words,
                                full_offset,
                            )
                            .map_err(symbol_error)?,
                            condition_flag: data.condition_flag,
                            additional_flags: data.additional_flags,
                        })
                    }
                    // Instruction::LoadEffectiveAddressIndirectImmediate(data) => {
                    //     Instruction::LoadEffectiveAddressIndirectImmediate(
                    //         LoadEffectiveAddressFromIndirectImmediateData {
                    //             data: ImmediateInstructionData {
                    //                 register: data.register,
                    //                 value: calculate_16_bit_value(),
                    //                 condition_flag: data.condition_flag,
                    //                 additional_flags: data.additional_flags,
                    //             },
                    //         },
                    //     )
                    // }
                    _ => {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidData,
                            format!("Unsupported relocation for {:?}", data.op_code),
                        ))
                    }
                },
                _ => {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!("Unsupported relocation for {instruction:?}"),
                    ))
                }
            };

            *slot = encode_instruction(&patched_instruction);
        }
    }

    Ok(linked_program)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_full_address_for_data_directive() {
        assert_eq!(
            resolve_data_symbol_ref_bytes(RefType::FullAddress, 0x00_CAFE, 0),
            Ok([0x00, 0x00, 0xCA, 0xFE])
        );
    }

    #[test]
    fn resolves_lower_word_for_data_directive() {
        // IB-5 (docs/reference/review/implementation-bugs.md): this used to panic --
        // "Only FullAddress ref type currently supported for data directives".
        assert_eq!(
            resolve_data_symbol_ref_bytes(RefType::LowerWord, 0x12_CAFE, 0),
            Ok([0x00, 0x00, 0xCA, 0xFE])
        );
    }

    #[test]
    fn resolves_upper_word_for_data_directive() {
        assert_eq!(
            resolve_data_symbol_ref_bytes(RefType::UpperWord, 0x12_CAFE, 0),
            Ok([0x00, 0x00, 0x00, 0x12])
        );
    }

    #[test]
    fn resolves_offset_for_data_directive() {
        assert_eq!(
            resolve_data_symbol_ref_bytes(RefType::Offset, 100, 60),
            Ok([0x00, 0x00, 0x00, 0x3C])
        );
    }

    #[test]
    fn resolves_lower_word_for_instruction() {
        assert_eq!(
            resolve_16_bit_ref_value(RefType::LowerWord, 0x12_CAFE, 0),
            Ok(0xCAFE)
        );
    }

    #[test]
    fn references_that_cannot_be_encoded_are_errors() {
        for (ref_type, offset, expected) in [
            (RefType::Offset, i32::from(i16::MAX) + 1, "does not fit"),
            (RefType::FullAddress, 0, ".DQ directive"),
            (RefType::Implied, 0, "did not resolve"),
        ] {
            let message = resolve_16_bit_ref_value(ref_type, 0, offset).unwrap_err();
            assert!(message.contains(expected), "{message}");
        }
    }
}
