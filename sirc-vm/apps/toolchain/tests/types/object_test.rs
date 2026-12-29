use std::collections::BTreeMap;

use nom_supreme::{
    error::ErrorTree,
    final_parser::{final_parser, Location},
};
use sirc_debug_info::{ObjectDebugInfo, SourceFile, SourcePosition};
use toolchain::data::object::build_object;
use toolchain::parsers::shared::parse_tokens;
use toolchain::types::object::{
    merge_object_definitions, ObjectDefinition, RefType, SymbolDefinition, SymbolRef,
};
use toolchain::types::shared::Token;

#[test]
fn test_merge_object_definition_single_definition_untouched() {
    let first_def = ObjectDefinition {
        symbols: vec![
            SymbolDefinition {
                name: "first_first".to_string(),
                offset: 3,
                file: 0,
                line: 0,
            },
            SymbolDefinition {
                name: "first_second".to_string(),
                offset: 15,
                file: 0,
                line: 0,
            },
        ],
        symbol_refs: vec![
            SymbolRef {
                name: "second_second".to_string(),
                offset: 7,
                ref_type: RefType::LowerWord,
                data_size: None,
            },
            SymbolRef {
                name: "second_first".to_string(),
                offset: 0,
                ref_type: RefType::LowerWord,
                data_size: Some(4),
            },
        ],
        program: vec![
            0xF, 0xF, 0xE, 0xE, 0xD, 0xD, 0xC, 0xC, 0xB, 0xB, 0xA, 0xA, 0x9, 0x9, 0x8, 0x8,
        ],
        debug_info: None,
    };

    let (merged, merged_debug_info) = merge_object_definitions(std::slice::from_ref(&first_def));

    assert_eq!(first_def, merged);
    assert_eq!(0, merged_debug_info.debug_info_map.len());
}

#[test]
fn test_merge_object_definitions_counts() {
    let first_def = ObjectDefinition {
        symbols: vec![
            SymbolDefinition {
                name: "first_first".to_string(),
                offset: 3,
                file: 0,
                line: 0,
            },
            SymbolDefinition {
                name: "first_second".to_string(),
                offset: 15,
                file: 0,
                line: 0,
            },
        ],
        symbol_refs: vec![
            SymbolRef {
                name: "second_second".to_string(),
                offset: 7,
                ref_type: RefType::LowerWord,
                data_size: None,
            },
            SymbolRef {
                name: "second_first".to_string(),
                offset: 0,
                ref_type: RefType::LowerWord,
                data_size: Some(4),
            },
        ],
        program: vec![
            0xF, 0xF, 0xE, 0xE, 0xD, 0xD, 0xC, 0xC, 0xB, 0xB, 0xA, 0xA, 0x9, 0x9, 0x8, 0x8,
        ],
        debug_info: Some(ObjectDebugInfo {
            sources: vec![SourceFile {
                filename: "UNIT_TEST_FIRST_DEF".to_string(),
                content: "some original input".to_string(),
                checksum: "ABCD".to_string(),
            }],
            program_to_source_mapping: BTreeMap::from([
                (1, SourcePosition { file: 0, offset: 2 }),
                (3, SourcePosition { file: 0, offset: 4 }),
            ]),
        }),
    };
    let second_def = ObjectDefinition {
        symbols: vec![
            SymbolDefinition {
                name: "second_first".to_string(),
                offset: 3,
                file: 0,
                line: 0,
            },
            SymbolDefinition {
                name: "second_second".to_string(),
                offset: 15,
                file: 0,
                line: 0,
            },
        ],
        symbol_refs: vec![
            SymbolRef {
                name: "first_second".to_string(),
                offset: 7,
                ref_type: RefType::LowerWord,
                data_size: None,
            },
            SymbolRef {
                name: "first_first".to_string(),
                offset: 0,
                ref_type: RefType::LowerWord,
                data_size: Some(4),
            },
        ],
        program: vec![
            0x0, 0x0, 0x1, 0x1, 0x2, 0x2, 0x3, 0x3, 0x4, 0x4, 0x5, 0x5, 0x6, 0x6, 0x7, 0x7,
        ],
        debug_info: Some(ObjectDebugInfo {
            sources: vec![SourceFile {
                filename: "UNIT_TEST_SECOND_DEF".to_string(),
                content: "some original input".to_string(),
                checksum: "ABCD".to_string(),
            }],
            program_to_source_mapping: BTreeMap::from([
                (6, SourcePosition { file: 0, offset: 7 }),
                (8, SourcePosition { file: 0, offset: 9 }),
            ]),
        }),
    };
    let (merged, merged_debug_info) = merge_object_definitions(&[first_def, second_def]);

    assert_eq!(4, merged.symbols.len());
    assert_eq!(4, merged.symbol_refs.len());
    assert_eq!(32, merged.program.len());
    assert_eq!(2, merged_debug_info.debug_info_map.keys().len());
}

#[test]
fn test_build_object_does_not_pad_a_trailing_word_for_odd_instruction_counts() {
    // Regression test for an `ensure_program_size` off-by-one: it used to `resize(min_size + 1,
    // ...)` instead of `resize(min_size, ...)`, which left one extra, always-unfilled zero word
    // appended to the assembled program whenever the token count's parity meant nothing else
    // wrote over that pre-allocated slot. Invisible for most programs (nothing executes past a
    // halt), but corrupts anything that inspects the assembled bytes directly.
    let input = "ADDI r1, #0\nADDI r2, #0\nADDI r3, #0\n";
    let tokens = match final_parser::<&str, Vec<Token>, ErrorTree<&str>, ErrorTree<Location>>(
        parse_tokens,
    )(input)
    {
        Ok(tokens) => tokens,
        Err(error) => panic!("Error parsing file:\n{error}"),
    };
    let object = build_object(tokens, "UNIT_TEST".to_string(), input.to_string());

    assert_eq!(
        12,
        object.program.len(),
        "3 instructions * 4 bytes each, no trailing pad word"
    );
}

#[test]
fn test_build_object_resolves_equ_placeholders_on_data_directives() {
    let input = "\
.EQU $BYTE_VAL #0xFF
.EQU $WORD_VAL #0xCAFE
.EQU $QUAD_VAL #0x12345678
.DB $BYTE_VAL
.DW $WORD_VAL
.DQ $QUAD_VAL
";
    let (_, tokens) = parse_tokens(input).unwrap();
    let object = build_object(tokens, "UNIT_TEST".to_string(), input.to_string());

    assert_eq!(
        object.program,
        vec![
            0xFF, 0x00, // .DB $BYTE_VAL: a lone byte takes the high half of its word
            0xCA, 0xFE, // .DW $WORD_VAL
            0x12, 0x34, 0x56, 0x78, // .DQ $QUAD_VAL
        ]
    );
}
