//! The debug information the linker writes beside an image (`<image>.dbg`), and the debugger reads:
//! which place in which source file each word of the program came from.

#![warn(clippy::all, clippy::pedantic, clippy::nursery)]
#![allow(
    clippy::missing_errors_doc,
    // Not stable yet - try again later
    clippy::missing_const_for_fn,
    clippy::missing_panics_doc
)]
#![deny(warnings)]

mod debug_map;
mod path;

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

pub use debug_map::{read_debug_map, write_debug_map};

pub type ProgramPosition = u32;
pub type InputPosition = usize;
pub type ObjectDebugInfoMap = BTreeMap<ProgramPosition, ObjectDebugInfo>;

#[derive(Serialize, Deserialize, Debug, Clone, Eq, PartialEq, Default)]
pub struct ObjectDebugInfo {
    /// SHA256
    pub checksum: String,
    pub original_filename: String,
    pub original_input: String,
    pub program_to_input_offset_mapping: BTreeMap<ProgramPosition, InputPosition>,
}

#[derive(Serialize, Deserialize, Debug, Clone, Eq, PartialEq, Default)]
pub struct ProgramDebugInfo {
    pub debug_info_map: ObjectDebugInfoMap,
}

impl ProgramDebugInfo {
    /// Moves every program position by `words`, for an image that is linked to run at a word
    /// address other than 0 (the cartridge is at `0x40_0000`). The VM reports the program counter
    /// as a physical word address, so the positions in the debug map have to be physical too.
    #[must_use]
    pub fn offset_by(self, words: ProgramPosition) -> Self {
        Self {
            debug_info_map: self
                .debug_info_map
                .into_iter()
                .map(|(position, info)| {
                    let program_to_input_offset_mapping = info
                        .program_to_input_offset_mapping
                        .into_iter()
                        .map(|(position, input)| (position + words, input))
                        .collect();
                    (
                        position + words,
                        ObjectDebugInfo {
                            program_to_input_offset_mapping,
                            ..info
                        },
                    )
                })
                .collect(),
        }
    }
}
