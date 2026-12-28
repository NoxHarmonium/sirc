use super::support::assemble_object;
use toolchain::data::object::try_build_object;
use toolchain::parsers::shared::parse_tokens;
use toolchain::printers::shared::print_tokens;
use toolchain::types::data::{DataToken, DataType};
use toolchain::types::shared::Token;

#[test]
fn str_takes_a_word_for_each_character_and_ends_in_zero() {
    let object = assemble_object(".STR \"Hi; \\\"x\\\"\\n\"\n");
    assert_eq!(
        object.program,
        [0, b'H', 0, b'i', 0, b';', 0, b' ', 0, b'"', 0, b'x', 0, b'"', 0, b'\n', 0, 0, 0, 0]
    );
}

#[test]
fn db_packs_a_string_with_the_bytes_around_it() {
    let object = assemble_object(".DB #1\n.DB \"ABCD\"\n.DB #2\n:next\n.DW #3\n");
    assert_eq!(object.program, [1, b'A', b'B', b'C', b'D', 2, 0, 3]);
    assert_eq!(object.symbols[0].offset, 6);
}

#[test]
fn a_label_names_the_start_of_a_string() {
    let object = assemble_object(".DB #1\n:title\n.DB \"ABC\"\n:after\n.STR \"\"\n");
    assert_eq!(object.program, [1, 0, b'A', b'B', b'C', 0, 0, 0]);
    assert_eq!(object.symbols[0].offset, 2);
    assert_eq!(object.symbols[1].offset, 6);
}

#[test]
fn printed_strings_parse_to_the_same_program() {
    let source = ".STR \"tab\\there's a \\\\ and \\0\"\n.DB \"xy\"\n";
    let (_, tokens) = parse_tokens(source).unwrap();
    let printed = print_tokens(&tokens);
    let object = try_build_object(
        parse_tokens(&printed).unwrap().1,
        "printed".to_string(),
        printed.clone(),
    )
    .unwrap();
    assert_eq!(object.program, assemble_object(source).program, "{printed}");
}

#[test]
fn a_zero_byte_must_be_written_as_an_escape() {
    assert!(parse_tokens(".STR \"a\0b\"\n").is_err());
    assert!(parse_tokens(".STR \"a\\0b\"\n").is_ok());
}

/// Tokens built directly skip the parser's checks, so the object builder has its own.
#[test]
fn bad_string_tokens_are_errors() {
    for (size_bytes, text) in [(1, ""), (4, "a"), (1, "é"), (2, "\u{7}")] {
        let token = |size_bytes, text: &str| {
            Token::Data(DataToken {
                input_length: 0,
                size_bytes,
                value: DataType::Text(text.to_string()),
            })
        };
        let tokens = vec![token(1, "A"), token(size_bytes, text)];
        assert!(
            try_build_object(tokens, "test.sasm".into(), String::new()).is_err(),
            "{size_bytes} {text:?}"
        );
    }
}
