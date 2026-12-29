use std::path::{Component, Path, PathBuf};

use line_col::LineColLookup;

use sirc_debug_info::ProgramDebugInfo;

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

/// How well a path from the editor matches the name a file was assembled under, or `None` if they
/// cannot be the same file. If both can be found on disk, that settles it. Otherwise, as the
/// assembler may have been given a relative path, the end of one matching the whole of the other
/// counts, and the longer that is the better.
fn path_match(filename: &str, path: &str) -> Option<usize> {
    let (filename, path) = (Path::new(filename), Path::new(path));
    if filename == path {
        return Some(usize::MAX);
    }
    if let (Ok(filename), Ok(path)) = (filename.canonicalize(), path.canonicalize()) {
        return (filename == path).then_some(usize::MAX);
    }
    // A leading `.` or `..` says nothing about where the file is from here
    let named: PathBuf = filename
        .components()
        .skip_while(|part| matches!(part, Component::CurDir | Component::ParentDir))
        .collect();
    if path.ends_with(&named) {
        Some(named.components().count())
    } else if named.ends_with(path) {
        Some(path.components().count())
    } else {
        None
    }
}

/// The addresses of the code at a line of a source file.
///
/// A file that is included more than once, or
/// by more than one object, has several. Without a column, this is the first instruction that starts
/// on the line. It is empty if no instruction starts there.
#[must_use]
pub fn translate_line_column_to_pcs(
    program_debug_info: &ProgramDebugInfo,
    path: &str,
    line: i64,
    column: Option<i64>,
) -> Vec<u32> {
    let files = || {
        program_debug_info
            .debug_info_map
            .values()
            .flat_map(|debug_info| {
                debug_info
                    .sources
                    .iter()
                    .enumerate()
                    .filter_map(move |(file, source)| {
                        let score = path_match(&source.filename, path)?;
                        Some((score, debug_info, u32::try_from(file).ok()?, source))
                    })
            })
    };
    let Some(best) = files().map(|(score, ..)| score).max() else {
        return vec![];
    };

    let mut pcs = vec![];
    for (_, debug_info, file, source) in files().filter(|(score, ..)| *score == best) {
        let lookup = LineColLookup::new(source.content.as_str());
        let on_line: Vec<(i64, u32)> = debug_info
            .program_to_source_mapping
            .iter()
            .filter(|(_, position)| position.file == file)
            .map(|(pc, position)| (lookup.get(position.offset), *pc))
            .filter(|((at_line, _), _)| i64::try_from(*at_line) == Ok(line))
            .filter_map(|((_, at_column), pc)| Some((i64::try_from(at_column).ok()?, pc)))
            .collect();
        // The instruction the column is in, or the first on the line
        let columns = || on_line.iter().map(|(column, _)| *column);
        let chosen = column
            .and_then(|column| columns().filter(|start| *start <= column).max())
            .or_else(|| columns().min());
        pcs.extend(
            on_line
                .iter()
                .filter(|(column, _)| Some(*column) == chosen)
                .map(|(_, pc)| *pc),
        );
    }
    pcs.sort_unstable();
    pcs.dedup();
    pcs
}
