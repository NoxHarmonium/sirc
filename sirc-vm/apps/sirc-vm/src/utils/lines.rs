use std::collections::BTreeMap;

use line_col::LineColLookup;

use sirc_debug_info::{ProgramDebugInfo, SourcePosition};

#[must_use]
pub fn translate_pc_to_line_column(
    program_debug_info: &ProgramDebugInfo,
    pc: u32,
) -> Option<(i64, i64, String)> {
    // Find the matching object
    let debug_info = program_debug_info
        .debug_info_map
        .range(..=pc)
        .next_back()
        .map(|(_, f)| f)?;

    // Then the file and line
    // TODO: Improve the performance of the PC <-> Line/Column lookups in the debugger
    // category=Debugging
    // - Should probably cache the lookup more
    // - See also the function that translates the other direction
    let position = debug_info.program_to_source_mapping.get(&pc)?;
    let source = debug_info.sources.get(position.file as usize)?;
    let (line, col) = LineColLookup::new(source.content.as_str()).get(position.offset);
    Some((
        line.try_into().unwrap(),
        col.try_into().unwrap(),
        source.filename.clone(),
    ))
}

#[must_use]
pub fn translate_line_column_to_pc(
    program_debug_info: &ProgramDebugInfo,
    filename: &str,
    (line, column): (i64, i64),
) -> Option<u32> {
    // A file can be in several objects if it is included, so take the first with code at the line
    program_debug_info
        .debug_info_map
        .values()
        .find_map(|debug_info| {
            let file = debug_info
                .sources
                .iter()
                .position(|source| source.filename == filename)?;
            let content = &debug_info.sources[file].content;
            let mut lines_to_find = line - 1;
            let mut offset: usize = 0;
            for char in content.bytes() {
                if lines_to_find == 0 {
                    break;
                }
                offset += 1;
                // TODO: Is this right?
                if char == b'\n' {
                    lines_to_find -= 1;
                }
            }

            let column_value: usize = column.try_into().unwrap();
            offset += column_value - 1;

            if offset >= content.len() {
                return None;
            }

            let file = u32::try_from(file).ok()?;
            let source_to_program: BTreeMap<SourcePosition, u32> = debug_info
                .program_to_source_mapping
                .iter()
                .map(|(pc, position)| (*position, *pc))
                .collect();
            source_to_program
                .range(SourcePosition { file, offset: 0 }..=SourcePosition { file, offset })
                .next_back()
                .map(|(_, pc)| *pc)
        })
}
