use insta::assert_snapshot;
use nom_supreme::{
    error::ErrorTree,
    final_parser::{final_parser, Location},
};
use toolchain::parsers::shared::parse_tokens;
use toolchain::types::shared::Token;
use toolchain::utils::error_formatter::format_line_with_error;

fn test_error_formatting(input: &str, expected_panic_msg: &str) -> String {
    let result =
        final_parser::<&str, Vec<Token>, ErrorTree<&str>, ErrorTree<Location>>(parse_tokens)(input);

    match result {
        Ok(_) => panic!("{}", expected_panic_msg),
        Err(error) => format_line_with_error("test.sasm", input, &error),
    }
}

#[test]
fn test_no_input() {
    let input = "\n";
    let combined = test_error_formatting(
        input,
        "Expected parsing to fail for invalid LOAD addressing mode",
    );
    assert_snapshot!(combined, @"
    error: expected a statement
      --> test.sasm:1:1
    1 | 
      | ^
    ");
}

#[test]
fn test_short_input() {
    let input = "LOAD r1\n";
    let combined = test_error_formatting(
        input,
        "Expected parsing to fail for invalid LOAD addressing mode",
    );
    assert_snapshot!(combined, @"
    error: Invalid addressing mode for LOAD
      --> test.sasm:1:6
    1 | LOAD r1
      |      ^
    expected a form like:
      LOAD r1, (#1, a)
      LOAD r1, (r2, a)
      LOAD r1, (#1, a)+
      LOAD r1, (r2, a)+
    ");
}

#[test]
fn test_rets_invalid_addressing_mode_error_context() {
    let input = "MOVI r1, #0\nRETS r3\nMOVI r2, #5\n";
    let combined = test_error_formatting(
        input,
        "Expected parsing to fail for invalid LOAD addressing mode",
    );
    assert_snapshot!(combined, @"
    error: Invalid addressing mode for RETS: it takes no operands
      --> test.sasm:2:6
    1 | MOVI r1, #0
    2 | RETS r3
      |      ^
    3 | MOVI r2, #5
    ");
}

#[test]
fn test_wait_invalid_addressing_mode_error_context() {
    let input = "MOVI r1, #0\nWAIT r3\nMOVI r2, #5\n";
    let combined = test_error_formatting(
        input,
        "Expected parsing to fail for invalid LOAD addressing mode",
    );
    assert_snapshot!(combined, @"
    error: Invalid addressing mode for WAIT: it takes no operands
      --> test.sasm:2:6
    1 | MOVI r1, #0
    2 | WAIT r3
      |      ^
    3 | MOVI r2, #5
    ");
}

#[test]
fn test_load_invalid_addressing_mode_error_context() {
    let input = "MOVI r1, #0\nLOAD r1, r2, r3\nMOVI r2, #5\n";
    let combined = test_error_formatting(
        input,
        "Expected parsing to fail for invalid LOAD addressing mode",
    );
    assert_snapshot!(combined, @"
    error: Invalid addressing mode for LOAD
      --> test.sasm:2:6
    1 | MOVI r1, #0
    2 | LOAD r1, r2, r3
      |      ^
    3 | MOVI r2, #5
    expected a form like:
      LOAD r1, (#1, a)
      LOAD r1, (r2, a)
      LOAD r1, (#1, a)+
      LOAD r1, (r2, a)+
    ");
}

#[test]
fn test_store_invalid_addressing_mode_error_context() {
    let input = "STOR (#0, a), r1\nSTOR r1, r2\nSTOR (#5, a), r2\n";
    let combined = test_error_formatting(
        input,
        "Expected parsing to fail for invalid STOR addressing mode",
    );
    assert_snapshot!(combined, @"
    error: Invalid addressing mode for STOR
      --> test.sasm:2:6
    1 | STOR (#0, a), r1
    2 | STOR r1, r2
      |      ^
    3 | STOR (#5, a), r2
    expected a form like:
      STOR (#1, a), r1
      STOR (r2, a), r1
      STOR (r2, a), r1, LSL #1
      STOR -(#1, a), r1
      STOR -(r2, a), r1
      STOR -(r2, a), r1, LSL #1
    ");
}

#[test]
fn test_arithmetic_immediate_invalid_mode_error_context() {
    let input = "ADDI r1, #5\nADDI r1, r2\nADDI r2, #10\n";
    let combined = test_error_formatting(
        input,
        "Expected parsing to fail for ADDI with register operand",
    );
    assert_snapshot!(combined, @"
    error: Invalid addressing mode for ADDI
      --> test.sasm:2:6
    1 | ADDI r1, #5
    2 | ADDI r1, r2
      |      ^
    3 | ADDI r2, #10
    expected a form like:
      ADDI r1, #1
      ADDI r1, #1, LSL #1
    ");
}

#[test]
fn test_arithmetic_register_invalid_mode_error_context() {
    let input = "ADDR r1, r2\nADDR r1, #5\nADDR r3, r4\n";
    let combined = test_error_formatting(
        input,
        "Expected parsing to fail for ADDR with immediate operand",
    );
    assert_snapshot!(combined, @"
    error: Invalid addressing mode for ADDR
      --> test.sasm:2:6
    1 | ADDR r1, r2
    2 | ADDR r1, #5
      |      ^
    3 | ADDR r3, r4
    expected a form like:
      ADDR r1, r2
      ADDR r1, r2, LSL #1
      ADDR r1, r2, r3
      ADDR r1, r2, r3, LSL #1
    ");
}

#[test]
fn test_branching_invalid_mode_error_context() {
    let input = "BRAN #-5\nBRAN r1\nBRAN #10\n";
    let combined = test_error_formatting(
        input,
        "Expected parsing to fail for BRAN with register operand",
    );
    assert_snapshot!(combined, @"
    error: Invalid addressing mode for BRAN
      --> test.sasm:2:6
    1 | BRAN #-5
    2 | BRAN r1
      |      ^
    3 | BRAN #10
    expected a form like:
      BRAN #2
      BRAN @label
    ");
}

#[test]
fn test_ldea_invalid_mode_error_context() {
    let input = "LDEA a, (#0, a)\nLDEA r1, r2\nLDEA s, (#5, s)\n";
    let combined = test_error_formatting(
        input,
        "Expected parsing to fail for LDEA with invalid addressing mode",
    );
    assert_snapshot!(combined, @"
    error: Invalid addressing mode for LDEA
      --> test.sasm:2:6
    1 | LDEA a, (#0, a)
    2 | LDEA r1, r2
      |      ^
    3 | LDEA s, (#5, s)
    expected a form like:
      LDEA a, (#1, s)
      LDEA a, (r1, s)
      LDEA a, -(#1, s)
      LDEA a, -(r1, s)
    ");
}

#[test]
fn test_ljmp_invalid_mode_error_context() {
    let input = "LJMP a\nLJMP r1\nLJMP #5\n";
    let combined = test_error_formatting(
        input,
        "Expected parsing to fail for LJMP with invalid addressing mode",
    );
    assert_snapshot!(combined, @"
    error: Invalid addressing mode for LJMP
      --> test.sasm:2:6
    1 | LJMP a
    2 | LJMP r1
      |      ^
    3 | LJMP #5
    expected a form like:
      LJMP a
      LJMP a, #1
      LJMP a, @label
      LJMP a, r1
    ");
}

#[test]
fn test_ljsr_invalid_mode_error_context() {
    let input = "LJSR a, #5\nLJSR s, r3\nLJSR r1\nADDI r2, #1";
    let combined = test_error_formatting(
        input,
        "Expected parsing to fail for LJSR with invalid addressing mode",
    );
    assert_snapshot!(combined, @"
    error: Invalid addressing mode for LJSR
      --> test.sasm:3:6
    1 | LJSR a, #5
    2 | LJSR s, r3
    3 | LJSR r1
      |      ^
    4 | ADDI r2, #1
    expected a form like:
      LJSR a
      LJSR a, #1
      LJSR a, @label
      LJSR a, r1
      LJSR (#1, s)+
      LJSR (r1, s)+
    ");
}

/// The message and hint for one bad line, without the source excerpt.
fn summarise(line: &str) -> String {
    let report = test_error_formatting(&format!("{line}\n"), line);
    report
        .lines()
        .filter(|text| !text.contains('|') && !text.contains("-->") && !text.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn test_common_mistakes() {
    let report: String = [
        "noop",
        "NOPE r1",
        "MOV r1, #1",
        ".WORD #1",
        "label:",
        "movi r1, #1",
        "???",
        "BRANCH @x",
        "ADDIr1, #1",
        "ADDI[q] r1, #1",
        "BRAN|=! @x",
        "MOVI r1, 5",
        "MOVI r1 #1",
        "MOVI r1,",
        "MOVI r1, #0xZZ",
        "MOVI r1, #70000",
        "MOVI r1, label",
        "MOVI r8, #1",
        "LOAD r1, [a]",
        "LOAD r1, (#1, a",
        "LOAD r1, (#1, q)",
        "STOR r1, (a)",
        "ADDR r1, r2, r3, LSX #1",
        "ADDR r1, r2, LSL #16",
        "SHFT r1, LSL #-1",
        "ADDR r1, r2, lsl #1",
        "ADDR r1, r2, ZZZ #1",
        "ADDI r1, target",
        "MOVR r1, 2",
        ".ORG 1",
        "ADDR r1, r2 LSL #1",
        "MOVI r1, LSL #1",
        "MOVI r1, 5 x",
        "BRAN|==LOOP",
        "ADDI[A]R1, #1",
        ".DW 5",
        ".ORG #2",
        ".EQU X #1",
    ]
    .iter()
    .map(|line| format!("> {line}\n{}", summarise(line)))
    .collect::<Vec<_>>()
    .join("\n");
    assert_snapshot!(report);
}

#[test]
fn test_errors_at_the_end_of_the_file_are_located() {
    let report: String = [
        "NOOP\nMOVI r1,\n",
        "NOOP\n.DW\n",
        "NOOP\n.ORG\n",
        "NOOP\n.EQU $A\n",
        "NOOP\nLOAD r1, (#1, a\n",
    ]
    .iter()
    .map(|source| test_error_formatting(source, source))
    .collect::<Vec<_>>()
    .join("\n");
    assert_snapshot!(report);
}

/// Every instruction mnemonic that the parser knows.
fn mnemonics() -> Vec<&'static str> {
    // The parser reports every mnemonic it tries, so no second list of them is needed here
    let result =
        final_parser::<&str, Vec<Token>, ErrorTree<&str>, ErrorTree<Location>>(parse_tokens)("?\n");
    let tree = result.expect_err("? is not a statement").to_string();
    let tree: &'static str = Box::leak(tree.into_boxed_str());
    let mnemonics: Vec<&str> = tree
        .split("expected \"")
        .skip(1)
        .filter_map(|rest| rest.split('"').next())
        .filter(|tag| tag.len() > 1 && tag.chars().all(|c| c.is_ascii_uppercase()))
        .collect();
    assert!(mnemonics.len() > 40, "{mnemonics:?}");
    mnemonics
}

#[test]
fn test_every_operand_example_assembles() {
    use toolchain::parsers::opcodes::operand_examples;

    for mnemonic in mnemonics() {
        let examples = operand_examples(mnemonic);
        // No examples means that the instruction takes no operands
        let lines = if examples.is_empty() {
            vec![mnemonic.to_string()]
        } else {
            examples
                .iter()
                .map(|operands| format!("{mnemonic} {operands}"))
                .collect()
        };
        for line in lines {
            let source = format!("{line}\n");
            let result = final_parser::<&str, Vec<Token>, ErrorTree<&str>, ErrorTree<Location>>(
                parse_tokens,
            )(&source);
            assert!(result.is_ok(), "{line}: {}", result.unwrap_err());
        }
    }
}

/// The kind of an operand, ignoring which register or value it happens to use.
fn kind(operand: &str) -> String {
    match operand {
        "r1" | "r2" | "r3" | "r7" => "register".to_string(),
        "a" | "s" | "l" => "address register".to_string(),
        "#1" | "#2" | "#64" | "$c" => "value".to_string(),
        "@label" => "label".to_string(),
        _ if operand.starts_with("LSL ") => "shift".to_string(),
        _ => {
            // Which registers and displacement are used does not matter, only the shape
            let prefix = if operand.starts_with('-') { "-" } else { "" };
            let suffix = if operand.ends_with('+') { "+" } else { "" };
            let inner = operand.trim_start_matches('-').trim_end_matches('+');
            let offset = if inner.starts_with("(r") {
                "register"
            } else {
                "value"
            };
            format!("{prefix}({offset}){suffix}")
        }
    }
}

/// Splits an example at the commas that are not inside parentheses.
fn split(operands: &str) -> Vec<&str> {
    let mut depth = 0;
    operands
        .split(|c| {
            depth += match c {
                '(' => 1,
                ')' => -1,
                _ => 0,
            };
            c == ',' && depth == 0
        })
        .map(str::trim)
        .collect()
}

/// Tries every short combination of operands, so that a form which assembles but is not listed
/// in the examples fails here.
#[test]
fn test_every_supported_operand_form_has_an_example() {
    use std::collections::BTreeSet;
    use toolchain::parsers::opcodes::operand_examples;

    let operands = [
        "r1",
        "r7",
        "a",
        "#1",
        "@label",
        "(#1, a)",
        "(@label, a)",
        "(a)",
        "(r2, a)",
        "(#1, s)+",
        "(r2, s)+",
        "-(#1, s)",
        "-(r2, s)",
        "LSL #1",
    ];
    let mut missing = Vec::new();
    for mnemonic in mnemonics() {
        let listed: BTreeSet<Vec<String>> = operand_examples(mnemonic)
            .iter()
            .map(|example| split(example).into_iter().map(kind).collect())
            .collect();
        let mut lines: Vec<Vec<&str>> = vec![Vec::new()];
        let mut unlisted = BTreeSet::new();
        for length in 1..=4 {
            lines = lines
                .iter()
                .flat_map(|line| {
                    operands
                        .iter()
                        // Only shifts can follow three operands
                        .filter(move |operand| length < 4 || operand.starts_with("LSL"))
                        .map(move |operand| [line.as_slice(), &[operand]].concat())
                })
                .collect();
            for line in &lines {
                let source = format!("{mnemonic} {}\n", line.join(", "));
                if parse_tokens(&source).is_ok() {
                    let kinds: Vec<String> = line.iter().map(|o| kind(o)).collect();
                    if !listed.contains(&kinds) {
                        unlisted.insert(kinds.join(", "));
                    }
                }
            }
        }
        if !unlisted.is_empty() {
            missing.push(format!("{mnemonic}: {unlisted:?}"));
        }
    }
    assert!(missing.is_empty(), "{}", missing.join("\n"));
}
