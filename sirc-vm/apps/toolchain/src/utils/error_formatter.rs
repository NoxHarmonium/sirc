use crate::data::sources::Sources;
use crate::utils::diagnostics::{diagnose, Diagnostic, ParseErrorTree};
use colored::Colorize;
use std::fmt::Write;

/// Formats a parsing error with context lines and a pointer to the error location
///
/// This function creates a Rust-compiler-style error message with:
/// - Colored "error:" prefix with a one-line message, and arrow
/// - File location with line and column
/// - Context lines (2 before and 2 after the error)
/// - Line numbers with consistent width
/// - A caret (^) pointing to the error column
/// - Any list of accepted forms, then a hint
///
/// Colors are automatically disabled when outputting to a non-TTY environment.
pub fn format_line_with_error(
    input_file: &str,
    file_contents_with_new_line: &str,
    error: &ParseErrorTree,
) -> String {
    let diagnostic = diagnose(file_contents_with_new_line, error);
    format_diagnostic(input_file, file_contents_with_new_line, diagnostic)
}

/// As [`format_line_with_error`], for an error in [`Sources::combined`]: it names the file the
/// line came from, and how that file was included.
pub fn format_error_in_sources(sources: &Sources, error: &ParseErrorTree) -> String {
    let mut diagnostic = diagnose(&sources.combined, error);
    // Where that line and column are in the combined text
    let line_start: usize = sources
        .combined
        .split_inclusive('\n')
        .take(diagnostic.line.saturating_sub(1))
        .map(str::len)
        .sum();
    let (file, offset) = sources.locate(line_start);
    let source = &sources.files[file];
    diagnostic.line = source.line(offset);
    format_diagnostic(&source.name, &source.content, diagnostic)
        + &sources.include_trail(line_start)
}

fn format_diagnostic(input_file: &str, contents: &str, diagnostic: Diagnostic) -> String {
    let Diagnostic {
        line: error_line,
        column: error_column,
        message,
        hint,
    } = diagnostic;
    let all_lines: Vec<&str> = contents.lines().collect();

    // Any further lines of the message, such as a list of forms, go after the source
    let (summary, details) = message.split_once('\n').unwrap_or((&message, ""));
    let mut result = format!("{}: {summary}\n", "error".red().bold());

    // The source is only shown when the error is on one of its lines
    if (1..=all_lines.len()).contains(&error_line) {
        // Calculate the range of lines to display (2 before and 2 after)
        let start_line = error_line.saturating_sub(3); // -1 for 0-indexing, -2 for context
        let end_line = (error_line + 2).min(all_lines.len());

        writeln!(
            result,
            "  {} {input_file}:{error_line}:{error_column}",
            "-->".cyan().bold()
        )
        .unwrap();
        // Calculate the width needed for line numbers
        let line_num_width = end_line.to_string().len();

        // Add context lines
        for line_num in start_line..end_line {
            let line_text = all_lines.get(line_num).unwrap_or(&"");
            let display_line_num = line_num + 1;

            // Print the line
            writeln!(
                result,
                "{} {line_text}",
                format!("{display_line_num:line_num_width$} |")
                    .cyan()
                    .bold()
            )
            .unwrap();

            // Add pointer line if this is the error line
            if display_line_num == error_line {
                let spaces = " ".repeat(error_column - 1);
                writeln!(
                    result,
                    "{} {spaces}{}",
                    format!("{:line_num_width$} |", "").cyan().bold(),
                    "^".red().bold()
                )
                .unwrap();
            }
        }
    }

    if !details.is_empty() {
        writeln!(result, "{details}").unwrap();
    }
    if let Some(hint) = hint {
        writeln!(result, "{}: {hint}", "hint".cyan().bold()).unwrap();
    }
    result
}
