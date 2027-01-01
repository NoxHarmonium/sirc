//! Turns a parser error tree into one short message.
//!
//! The tree lists every alternative that was tried. Only the branches that got furthest into the
//! source say anything about what the programmer meant.

use crate::parsers::instruction::{
    ADDRESS_REGISTERS, CONDITION_CODES, MISSING_WHITESPACE, REGISTERS, SHIFT_TYPES,
};
use crate::parsers::mnemonic::Mnemonic;
use crate::parsers::shared::parse_tokens;
use nom_supreme::error::{BaseErrorKind, Expectation, GenericErrorTree, StackContext};
use nom_supreme::final_parser::Location;
use std::error::Error;

pub type ParseErrorTree =
    GenericErrorTree<Location, &'static str, &'static str, Box<dyn Error + Send + Sync + 'static>>;

/// The most "did you mean" or "expected one of" entries that a message lists.
const MAX_SUGGESTIONS: usize = 4;
/// Words further than this from a mnemonic are not offered as a suggestion.
const MAX_WORD_DISTANCE: usize = 2;

/// Whether `word` names a register, which is never suggested as a label name.
fn is_register(word: &str) -> bool {
    REGISTERS.iter().any(|(name, _)| *name == word)
        || ADDRESS_REGISTERS.iter().any(|(name, _)| *name == word)
}

#[derive(Debug, PartialEq, Eq)]
pub struct Diagnostic {
    pub line: usize,
    pub column: usize,
    pub message: String,
    pub hint: Option<String>,
}

type Position = (usize, usize);

struct Leaf<'a> {
    position: Position,
    kind: &'a BaseErrorKind<&'static str, Box<dyn Error + Send + Sync + 'static>>,
    /// Innermost first
    contexts: Vec<&'static str>,
}

const fn position(location: Location) -> Position {
    (location.line, location.column)
}

fn collect<'a>(
    tree: &'a ParseErrorTree,
    outer: &[&'static str],
    leaves: &mut Vec<Leaf<'a>>,
    starts: &mut Vec<Position>,
) {
    match tree {
        GenericErrorTree::Base { location, kind } => {
            starts.push(position(*location));
            leaves.push(Leaf {
                position: position(*location),
                kind,
                contexts: outer.to_vec(),
            });
        }
        GenericErrorTree::Stack { base, contexts } => {
            let mut names: Vec<&'static str> = contexts
                .iter()
                .filter_map(|(location, context)| {
                    starts.push(position(*location));
                    match context {
                        StackContext::Context(name) => Some(*name),
                        StackContext::Kind(_) => None,
                    }
                })
                .collect();
            names.extend_from_slice(outer);
            collect(base, &names, leaves, starts);
        }
        GenericErrorTree::Alt(trees) => {
            for tree in trees {
                collect(tree, outer, leaves, starts);
            }
        }
    }
}

/// The closest `candidates` to `word`, nearest first.
fn closest<'a>(word: &str, candidates: &[&'a str], max_distance: usize) -> Vec<&'a str> {
    let word = word.to_ascii_uppercase();
    let mut scored: Vec<(usize, &str)> = candidates
        .iter()
        .map(|candidate| (strsim::damerau_levenshtein(&word, candidate), *candidate))
        .filter(|(distance, _)| *distance <= max_distance)
        .collect();
    // Stable, so equally close candidates stay in the order the parser tries them
    scored.sort_by_key(|(distance, _)| *distance);
    scored.truncate(MAX_SUGGESTIONS);
    scored.into_iter().map(|(_, candidate)| candidate).collect()
}

fn quoted_list(items: &[&str]) -> String {
    let quoted: Vec<String> = items.iter().map(|item| format!("`{item}`")).collect();
    match quoted.split_last() {
        Some((last, [])) => last.clone(),
        Some((last, rest)) => format!("{} or {last}", rest.join(", ")),
        None => String::new(),
    }
}

/// The source text up to the first space, comma or comment.
fn first_word(text: &str) -> &str {
    let end = text
        .find(|c: char| c.is_whitespace() || c == ',' || c == ';')
        .unwrap_or(text.len());
    &text[..end]
}

/// The message for a statement whose first word is not one the parser knows.
fn unknown_word(word: &str, known: &[&str]) -> (String, Option<String>) {
    if let Some(name) = word.strip_suffix(':') {
        return (
            format!("unknown instruction `{word}`"),
            Some(format!("labels are written `:{name}`")),
        );
    }
    let name = word.split(['|', '[']).next().unwrap_or(word);
    let kind = if name.starts_with('.') {
        "directive"
    } else {
        "instruction"
    };
    let message = format!("unknown {kind} `{name}`");
    let upper = name.to_ascii_uppercase();
    if upper != name && known.contains(&upper.as_str()) {
        return (
            message,
            Some(format!(
                "mnemonics and directives are upper case: `{upper}`"
            )),
        );
    }
    let suggestions = closest(name, known, MAX_WORD_DISTANCE);
    let hint =
        (!suggestions.is_empty()).then(|| format!("did you mean {}?", quoted_list(&suggestions)));
    (message, hint)
}

/// Splits operand text at the commas that are not inside parentheses.
fn split_operands(text: &str) -> Vec<&str> {
    let mut depth = 0_i32;
    text.split(|c| {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            _ => {}
        }
        c == ',' && depth == 0
    })
    .map(str::trim)
    .filter(|operand| !operand.is_empty())
    .collect()
}

fn parses(line: &str) -> bool {
    parse_tokens(&format!("{line}\n")).is_ok()
}

/// Looks for common mistakes in the operands of a statement.
///
/// The mistake is guessed from how an operand is spelled, so every suggested correction is parsed
/// first. A hint is only given if following it produces a statement that the assembler accepts.
fn operand_hint(statement: &str) -> Option<String> {
    let code = statement.split(';').next().unwrap_or_default().trim();
    // The hints below know nothing of quoting, and would read a string's contents as operands
    if code.contains('"') {
        return None;
    }
    let (mnemonic, text) = code.split_once(char::is_whitespace)?;
    let operands = split_operands(text);
    let rewritten = |operands: &[&str]| format!("{mnemonic} {}", operands.join(", "));
    let is_fixed_by = |index: usize, replacement: &str| {
        let mut fixed = operands.clone();
        fixed[index] = replacement;
        parses(&rewritten(&fixed))
    };

    if let [first, second] = operands.as_slice() {
        if first.starts_with('r') && second.contains('(') && parses(&rewritten(&[second, first])) {
            return Some(format!(
                "{mnemonic} takes the address first and then the register"
            ));
        }
    }
    for (index, &operand) in operands.iter().enumerate() {
        let word = first_word(operand);
        let argument = operand[word.len()..].trim_start();

        if let Some(number) = word.strip_prefix('r') {
            if number.parse::<u32>().is_ok_and(|n| !(1..=7).contains(&n)) {
                return Some(format!("there is no register `{word}`, use `r1` to `r7`"));
            }
        }
        // A named constant is written bare, unlike a number
        if operand.contains("#$") {
            let fixed = operand.replacen("#$", "$", 1);
            if is_fixed_by(index, &fixed) {
                return Some(format!(
                    "named constants are written without `#`: `{fixed}`"
                ));
            }
        }
        // Corrections keep the whole operand, so that nothing is dropped to make them parse
        if operand.starts_with(|c: char| c.is_ascii_digit())
            && is_fixed_by(index, &format!("#{operand}"))
        {
            return Some(format!(
                "immediate number values must be prefixed with `#`: `#{operand}`"
            ));
        }
        if let Some(number) = operand.strip_prefix('#') {
            if mnemonic == ".ORG" && is_fixed_by(index, number) {
                return Some("`.ORG` takes a number without `#`".to_string());
            }
        }
        if let Some(inner) = operand.strip_prefix('[').and_then(|o| o.strip_suffix(']')) {
            let fixed = format!("({inner})");
            if is_fixed_by(index, &fixed) {
                return Some(format!(
                    "memory operands are written in parentheses: `{fixed}`"
                ));
            }
        }
        // A shift type, possibly misspelled or in lower case
        if !argument.is_empty() && word.len() == 3 {
            let shifts: Vec<&str> = SHIFT_TYPES.iter().map(|(name, _)| *name).collect();
            // Only the nearest matches, so that an exact one in the wrong case stands alone
            let suggestions = (0..=1)
                .map(|distance| {
                    closest(word, &shifts, distance)
                        .into_iter()
                        .filter(|shift| is_fixed_by(index, &format!("{shift} {argument}")))
                        .collect::<Vec<_>>()
                })
                .find(|found| !found.is_empty())
                .unwrap_or_default();
            if !suggestions.is_empty() {
                return Some(format!("did you mean {}?", quoted_list(&suggestions)));
            }
        }
        if argument.is_empty()
            && !is_register(word)
            && word.starts_with(|c: char| c.is_ascii_alphabetic())
            && is_fixed_by(index, &format!("@{word}"))
        {
            return Some(format!("labels are referenced with `@`: `@{word}`"));
        }
        if argument.contains(|c: char| !c.is_whitespace()) && !operand.contains('(') {
            let mut fixed = operands.clone();
            fixed.splice(index..=index, [word, argument]);
            if parses(&rewritten(&fixed)) {
                return Some("operands are separated by commas".to_string());
            }
        }
    }
    None
}

fn expected_message(leaves: &[&Leaf], found: &str) -> String {
    // An unclosed bracket is more precise than the kind of thing that was being parsed
    let missing_bracket = leaves
        .iter()
        .any(|leaf| matches!(leaf.kind, BaseErrorKind::Expected(Expectation::Char(')'))));
    let has_context = |name: &str| leaves.iter().any(|leaf| leaf.contexts.contains(&name));
    let what = if has_context("addressing mode after comma") {
        Some("an operand")
    } else if has_context("origin") {
        Some("a number")
    } else if has_context("number") || has_context("symbol reference") {
        Some("a number, label or constant")
    } else {
        None
    };
    let found = if found.is_empty() {
        "the end of the line".to_string()
    } else {
        format!("`{found}`")
    };
    if let Some(what) = what.filter(|_| !missing_bracket) {
        return format!("expected {what}, found {found}");
    }

    let mut tokens: Vec<String> = Vec::new();
    for leaf in leaves {
        let token = match leaf.kind {
            BaseErrorKind::Expected(Expectation::Tag(tag)) => (*tag).to_string(),
            BaseErrorKind::Expected(Expectation::Char(c)) => c.to_string(),
            _ => continue,
        };
        if !tokens.contains(&token) {
            tokens.push(token);
        }
    }
    if tokens.is_empty() || tokens.len() > MAX_SUGGESTIONS {
        return format!("unexpected {found}");
    }
    let tokens: Vec<&str> = tokens.iter().map(String::as_str).collect();
    format!("expected {}, found {found}", quoted_list(&tokens))
}

/// Picks the most useful thing to say about a failed parse of `source`.
pub fn diagnose(source: &str, tree: &ParseErrorTree) -> Diagnostic {
    let mut leaves = Vec::new();
    let mut starts = Vec::new();
    collect(tree, &[], &mut leaves, &mut starts);

    let start = starts.iter().copied().min().unwrap_or((1, 1));
    let furthest = leaves
        .iter()
        .map(|leaf| leaf.position)
        .max()
        .unwrap_or(start);
    let lines: Vec<&str> = source.lines().collect();
    let text_from = |(line, column): Position| -> &str {
        lines
            .get(line.saturating_sub(1))
            .and_then(|text| text.get(column.saturating_sub(1)..))
            .unwrap_or_default()
    };
    // The parser can consume the last newline, which puts a failure past the final line
    let diagnostic = |(mut line, mut column): Position, message: String, hint: Option<String>| {
        if line > lines.len() {
            line = lines.len().max(1);
            column = lines.last().map_or(0, |text| text.len()) + 1;
        }
        Diagnostic {
            line,
            column,
            message,
            hint,
        }
    };

    let deepest: Vec<&Leaf> = leaves
        .iter()
        .filter(|leaf| leaf.position == furthest)
        .collect();
    let external = deepest.iter().find_map(|leaf| match leaf.kind {
        BaseErrorKind::External(error) => Some(error.to_string()),
        _ => None,
    });
    let statement = text_from(start);
    let word = first_word(statement);
    let rest = text_from(furthest);
    // Every mnemonic, and every directive that the parser tried at the start of the statement
    let directives = leaves
        .iter()
        .filter(|leaf| leaf.position == start)
        .filter_map(|leaf| match leaf.kind {
            BaseErrorKind::Expected(Expectation::Tag(tag)) if tag.starts_with('.') => Some(*tag),
            _ => None,
        });
    let known: Vec<&str> = Mnemonic::ALL
        .iter()
        .map(|mnemonic| mnemonic.as_str())
        .chain(directives)
        .collect();

    if external.as_deref() == Some(MISSING_WHITESPACE) && furthest.0 == start.0 {
        // The parser matched a mnemonic that is only the start of the word
        let matched = &statement[..(furthest.1 - start.1).min(statement.len())];
        if rest.starts_with('[') {
            return diagnostic(
                furthest,
                "unknown status register update source".to_string(),
                Some("use `[A]`, `[S]` or `[N]`".to_string()),
            );
        }
        // After a suffix the mnemonic is complete, so only the space is missing
        if !matched.contains(['|', '[']) && rest.starts_with(|c: char| c.is_ascii_uppercase()) {
            let (message, hint) = unknown_word(word, &known);
            return diagnostic(start, message, hint);
        }
    }
    if let Some(message) = external {
        return diagnostic(furthest, message, operand_hint(statement));
    }

    let before_statement = lines
        .get(start.0.saturating_sub(1))
        .and_then(|text| text.get(..start.1.saturating_sub(1)))
        .unwrap_or_default();
    if furthest == start {
        if word.is_empty() {
            return diagnostic(start, "expected a statement".to_string(), None);
        }
        // Something is left over after a statement that did parse
        if !before_statement.trim().is_empty() {
            return diagnostic(
                start,
                format!("unexpected `{word}` after the end of the statement"),
                operand_hint(before_statement.trim_start()),
            );
        }
        let (message, hint) = unknown_word(word, &known);
        return diagnostic(start, message, hint);
    }

    let word_at_error = first_word(rest);
    let found = word_at_error
        .find(')')
        .filter(|&end| end > 0)
        .map_or(word_at_error, |end| &word_at_error[..end]);
    if deepest
        .iter()
        .any(|leaf| leaf.contexts.contains(&"condition code"))
    {
        let codes: Vec<&str> = CONDITION_CODES.iter().map(|(name, _)| *name).collect();
        let suggestions = closest(found, &codes, usize::MAX);
        return diagnostic(
            furthest,
            format!("unknown condition code `{found}`"),
            Some(format!("did you mean {}?", quoted_list(&suggestions))),
        );
    }
    diagnostic(
        furthest,
        expected_message(&deepest, found),
        operand_hint(statement),
    )
}
