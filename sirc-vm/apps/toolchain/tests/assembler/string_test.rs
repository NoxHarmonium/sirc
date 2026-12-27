use super::support::assemble_object;
use toolchain::data::object::try_build_object;
use toolchain::parsers::shared::parse_tokens;
use toolchain::printers::shared::print_tokens;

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
