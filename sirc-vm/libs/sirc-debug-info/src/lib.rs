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

/// One source file that went into an object.
#[derive(Serialize, Deserialize, Debug, Clone, Eq, PartialEq, Default)]
pub struct SourceFile {
    pub filename: String,
    pub content: String,
    /// SHA256
    pub checksum: String,
}

/// A byte offset in one of an object's source files.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, Eq, PartialEq, Default, Ord, PartialOrd)]
pub struct SourcePosition {
    /// The index into [`ObjectDebugInfo::sources`].
    pub file: u32,
    pub offset: InputPosition,
}

#[derive(Serialize, Deserialize, Debug, Clone, Eq, PartialEq, Default)]
pub struct ObjectDebugInfo {
    /// The file that was assembled, followed by the files it includes.
    pub sources: Vec<SourceFile>,
    pub program_to_source_mapping: BTreeMap<ProgramPosition, SourcePosition>,
}

impl ObjectDebugInfo {
    /// The name of the file that was assembled.
    #[must_use]
    pub fn filename(&self) -> &str {
        self.sources.first().map_or("", |source| &source.filename)
    }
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
                    let program_to_source_mapping = info
                        .program_to_source_mapping
                        .into_iter()
                        .map(|(position, input)| (position + words, input))
                        .collect();
                    (
                        position + words,
                        ObjectDebugInfo {
                            program_to_source_mapping,
                            ..info
                        },
                    )
                })
                .collect(),
        }
    }
}
