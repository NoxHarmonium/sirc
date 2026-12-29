use std::collections::BTreeMap;
use std::collections::HashMap;

use device_cpu::coprocessors::processing_unit::definitions::INSTRUCTION_SIZE_WORDS;
use serde::{Deserialize, Serialize};

use sirc_debug_info::{ObjectDebugInfo, ObjectDebugInfoMap, ProgramDebugInfo};

#[derive(Serialize, Deserialize, Debug, Clone, Copy, Eq, PartialEq)]
pub enum RefType {
    /// A 16-bit signed offset from the current PC
    Offset,
    /// The lower 16 bits of a full 24-bit address of the target
    LowerWord,
    /// The upper 8 bits of a full 24-bit address of the target (8 bits are ignored)
    UpperWord,
    /// Full 24 bit program address. Only supported with the DQ directive, can not fit in instructions
    FullAddress,
    /// Automatically determine the ref type based on the instruction
    Implied,
}

#[derive(Serialize, Deserialize, Debug, Clone, Eq, PartialEq)]
pub struct SymbolDefinition {
    pub name: String,
    pub offset: u32,
    /// Which of the object's sources holds the label, as an index into the debug info
    pub file: u32,
    /// The line of the label in that source, counted from 1, or 0 if it did not come from source
    pub line: u32,
}

#[derive(Serialize, Deserialize, Debug, Clone, Eq, PartialEq)]
pub struct SymbolRef {
    pub name: String,
    pub offset: u32,
    pub ref_type: RefType,
    /// The width in bytes of the data directive holding the reference, or `None` for an instruction
    pub data_size: Option<u8>,
}

#[derive(Serialize, Deserialize, Debug, Clone, Eq, PartialEq, Default)]
pub struct ObjectDefinition {
    // The offset in these definitions is the location of the symbol
    pub symbols: Vec<SymbolDefinition>,
    // The offset in these definitions is the location of the ref in the program
    pub symbol_refs: Vec<SymbolRef>,
    pub program: Vec<u8>,
    pub debug_info: Option<ObjectDebugInfo>,
}

/// The start of every object file.
const OBJECT_MAGIC: &[u8] = b"SIRCOBJ";
/// Increase this when the layout of an object, or of the program in it, changes.
const OBJECT_VERSION: u8 = 3;

impl ObjectDefinition {
    /// The name of one of the object's sources, for messages. `index` is the object's place in
    /// the link, used when it did not come from source.
    pub fn source_name(&self, index: usize, file: u32) -> String {
        self.debug_info
            .as_ref()
            .and_then(|info| info.sources.get(file as usize))
            .map_or_else(
                || format!("object {}", index + 1),
                |source| source.filename.clone(),
            )
    }

    /// The contents of an object file.
    pub fn to_bytes(&self) -> Result<Vec<u8>, postcard::Error> {
        let mut bytes = [OBJECT_MAGIC, &[OBJECT_VERSION]].concat();
        bytes.extend(postcard::to_allocvec(self)?);
        Ok(bytes)
    }

    /// Reads an object file, refusing one written by an incompatible assembler.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, String> {
        let body = bytes
            .strip_prefix(OBJECT_MAGIC)
            .and_then(|rest| rest.strip_prefix(&[OBJECT_VERSION]))
            .ok_or(
                "incompatible object format; reassemble the file with the current assembler \
                 (for a Makefile project, run `make clean` and then `make`)",
            )?;
        postcard::from_bytes(body).map_err(|error| format!("damaged object file: {error}"))
    }
}

pub fn merge_object_definitions(
    object_definitions: &[ObjectDefinition],
) -> (ObjectDefinition, ProgramDebugInfo) {
    try_merge_object_definitions(object_definitions)
        .expect("Invalid objects; use try_merge_object_definitions for diagnostics")
}

pub fn try_merge_object_definitions(
    object_definitions: &[ObjectDefinition],
) -> Result<(ObjectDefinition, ProgramDebugInfo), String> {
    let mut definitions = HashMap::new();
    for (index, object) in object_definitions.iter().enumerate() {
        for symbol in &object.symbols {
            let filename = object.source_name(index, symbol.file);
            let location = if symbol.line == 0 {
                format!("{filename} (byte offset {})", symbol.offset)
            } else {
                format!("{filename}:{}", symbol.line)
            };
            if let Some(previous) = definitions.insert(&symbol.name, location.clone()) {
                return Err(format!(
                    "Duplicate label [{}] in {location}; first defined in {previous}",
                    symbol.name
                ));
            }
        }
    }
    let mut output: ObjectDefinition = ObjectDefinition::default();

    let mut debug_info_map: ObjectDebugInfoMap = BTreeMap::new();

    for object_definition in object_definitions {
        let prev_offset: u32 = output
            .program
            .len()
            .try_into()
            .expect("Program length cannot not be larger than 32 bits");

        let offset_symbols: Vec<SymbolDefinition> = object_definition
            .symbols
            .iter()
            .map(|s| SymbolDefinition {
                name: s.name.clone(),
                offset: prev_offset + s.offset,
                file: s.file,
                line: s.line,
            })
            .collect();

        let offset_symbol_refs: Vec<SymbolRef> = object_definition
            .symbol_refs
            .iter()
            .map(|s| SymbolRef {
                name: s.name.clone(),
                offset: prev_offset + s.offset,
                ..*s
            })
            .collect();

        output.symbols.extend(offset_symbols);
        output.symbol_refs.extend(offset_symbol_refs);
        output.program.extend(object_definition.program.clone());
        if let Some(debug_info) = &object_definition.debug_info {
            let prev_offset_words = prev_offset / INSTRUCTION_SIZE_WORDS;
            let offset_mapping = debug_info
                .program_to_source_mapping
                .iter()
                .map(|(k, v)| (k + prev_offset_words, *v))
                .collect();
            let offset_debug_info = ObjectDebugInfo {
                sources: debug_info.sources.clone(),
                program_to_source_mapping: offset_mapping,
            };
            debug_info_map.insert(prev_offset_words, offset_debug_info);
        }
    }
    Ok((output, ProgramDebugInfo { debug_info_map }))
}
