//! The source files of one object.
//!
//! `.INC` lines are replaced by the text of the file they name, so the parser and the object builder see a single string. This keeps the way back from a
//! place in that string to the file it came from.

use std::fmt::Write;
use std::fs::{canonicalize, read_to_string};
use std::path::{Path, PathBuf};

use crate::utils::source::line_column;

pub const INCLUDE_TOKEN: &str = ".INC";

#[derive(Debug, Clone)]
pub struct SourceText {
    pub name: String,
    pub content: String,
    /// The byte offset at which each line starts.
    line_starts: Vec<usize>,
}

impl SourceText {
    fn new(name: String, content: &str) -> Self {
        // A final newline is added, as the parser needs one.
        let content = content.trim_end().to_owned() + "\n";
        let line_starts = std::iter::once(0)
            .chain(content.match_indices('\n').map(|(offset, _)| offset + 1))
            .collect();
        Self {
            name,
            content,
            line_starts,
        }
    }

    /// The line number, counted from 1, that a byte offset is on.
    pub fn line(&self, offset: usize) -> usize {
        self.line_starts.partition_point(|start| *start <= offset)
    }
}

/// A run of the combined text that was copied from one file.
#[derive(Debug, Clone)]
struct Segment {
    start: usize,
    file: usize,
    file_offset: usize,
    expansion: usize,
}

/// One time a file was brought in: a file included twice is expanded twice.
#[derive(Debug, Clone)]
struct Expansion {
    file: usize,
    /// The expansion and line of the `.INC` that did it. `None` for the first file.
    included_from: Option<(usize, usize)>,
}

#[derive(Debug, Clone, Default)]
pub struct Sources {
    /// Every file, once each. The first is the one given to the assembler.
    pub files: Vec<SourceText>,
    /// The text to assemble, with the included files in place.
    pub combined: String,
    segments: Vec<Segment>,
    expansions: Vec<Expansion>,
}

impl Sources {
    /// A source that is not read from disk, so cannot include anything.
    pub fn single(name: String, content: String) -> Self {
        let line_starts = std::iter::once(0)
            .chain(content.match_indices('\n').map(|(offset, _)| offset + 1))
            .collect();
        Self {
            combined: content.clone(),
            files: vec![SourceText {
                name,
                content,
                line_starts,
            }],
            segments: vec![Segment {
                start: 0,
                file: 0,
                file_offset: 0,
                expansion: 0,
            }],
            expansions: vec![Expansion {
                file: 0,
                included_from: None,
            }],
        }
    }

    /// Reads a file and everything it includes. The error is a complete message.
    pub fn load(path: &Path) -> Result<Self, String> {
        let content =
            read_to_string(path).map_err(|error| format!("{}: {error}", path.display()))?;
        let mut sources = Self::default();
        sources
            .files
            .push(SourceText::new(path.display().to_string(), &content));
        sources.expansions.push(Expansion {
            file: 0,
            included_from: None,
        });
        let mut open = vec![canonicalize(path).unwrap_or_else(|_| path.to_path_buf())];
        let mut known = vec![open[0].clone()];
        sources.splice(0, path, &mut open, &mut known)?;
        Ok(sources)
    }

    /// Appends a file to the combined text, following its includes. `open` is the chain of files
    /// being included, and `known` the file behind each entry of `self.files`.
    fn splice(
        &mut self,
        expansion: usize,
        path: &Path,
        open: &mut Vec<PathBuf>,
        known: &mut Vec<PathBuf>,
    ) -> Result<(), String> {
        let file = self.expansions[expansion].file;
        let content = self.files[file].content.clone();
        let mut file_offset = 0;
        let mut resume = true;
        for (index, line) in content.split_inclusive('\n').enumerate() {
            let line_number = index + 1;
            let Some(argument) = include_argument(line) else {
                if resume {
                    self.segments.push(Segment {
                        start: self.combined.len(),
                        file,
                        file_offset,
                        expansion,
                    });
                    resume = false;
                }
                self.combined.push_str(line);
                file_offset += line.len();
                continue;
            };
            file_offset += line.len();
            resume = true;

            let here = format!(
                "{}:{line_number}\n{}",
                self.files[file].name,
                self.trail(expansion)
            );
            let here = here.trim_end();
            let name = argument.map_err(|()| {
                format!("Expected a file name in quotes: {INCLUDE_TOKEN} \"file\"\n  --> {here}")
            })?;
            let target: PathBuf = path
                .parent()
                .unwrap_or_else(|| Path::new(""))
                .join(name)
                .components()
                .collect();
            let unreadable =
                |error| format!("Cannot include {}: {error}\n  --> {here}", target.display());
            let identity = canonicalize(&target).map_err(unreadable)?;
            if open.contains(&identity) {
                return Err(format!(
                    "{} includes itself\n  --> {here}",
                    target.display()
                ));
            }
            let child = if let Some(child) = known.iter().position(|path| *path == identity) {
                child
            } else {
                let content = read_to_string(&target).map_err(unreadable)?;
                self.files
                    .push(SourceText::new(target.display().to_string(), &content));
                known.push(identity.clone());
                self.files.len() - 1
            };
            open.push(identity);
            self.expansions.push(Expansion {
                file: child,
                included_from: Some((expansion, line_number)),
            });
            self.splice(self.expansions.len() - 1, &target, open, known)?;
            open.pop();
        }
        Ok(())
    }

    fn segment(&self, offset: usize) -> Option<&Segment> {
        let index = self
            .segments
            .partition_point(|segment| segment.start <= offset);
        self.segments.get(index.saturating_sub(1))
    }

    /// The file, and the byte offset in it, of a byte offset in the combined text.
    pub fn locate(&self, offset: usize) -> (usize, usize) {
        self.segment(offset).map_or((0, offset), |segment| {
            (segment.file, segment.file_offset + offset - segment.start)
        })
    }

    /// The name, line and column of a byte offset in the combined text.
    pub fn describe(&self, offset: usize) -> (&str, usize, usize) {
        let (file, offset) = self.locate(offset);
        let source = &self.files[file];
        let (line, column) = line_column(&source.content, offset);
        (&source.name, line, column)
    }

    /// One line for each `.INC` that led to a byte offset in the combined text, for error
    /// messages.
    pub fn include_trail(&self, offset: usize) -> String {
        self.segment(offset)
            .map_or_else(String::new, |segment| self.trail(segment.expansion))
    }

    fn trail(&self, mut expansion: usize) -> String {
        let mut trail = String::new();
        while let Some((parent, line)) = self.expansions[expansion].included_from {
            let name = &self.files[self.expansions[parent].file].name;
            // Writing to a String cannot fail.
            let _ = writeln!(trail, "  included from {name}:{line}");
            expansion = parent;
        }
        trail
    }
}

/// `None` if the line is not an include, and `Err` if it is one that does not name a file.
fn include_argument(line: &str) -> Option<Result<&str, ()>> {
    let rest = line.trim_start().strip_prefix(INCLUDE_TOKEN)?;
    if rest.starts_with(|c: char| c.is_alphanumeric() || c == '_') {
        return None;
    }
    let name = rest
        .trim_start()
        .strip_prefix('"')
        .and_then(|rest| rest.split_once('"'))
        .filter(|(name, after)| {
            let after = after.trim();
            !name.is_empty() && (after.is_empty() || after.starts_with(';'))
        });
    Some(name.map(|(name, _)| name).ok_or(()))
}
