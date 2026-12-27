use super::support::assemble_object;
use toolchain::data::linker::link_object;
use toolchain::data::object::try_build_object;
use toolchain::parsers::shared::parse_tokens;

fn error_for(source: &str) -> String {
    let (_, tokens) = parse_tokens(source).unwrap();
    try_build_object(tokens, "test.sasm".into(), source.into())
        .unwrap_err()
        .message
}

fn symbol(source: &str, name: &str) -> u32 {
    let object = assemble_object(source);
    object
        .symbols
        .iter()
        .find(|symbol| symbol.name == name)
        .unwrap()
        .offset
}

#[test]
fn data_is_packed_and_instructions_stay_aligned() {
    let source = ".DW #0x1122\n.DW #0x3344\n.DQ #0x55667788\n.DW #0x99AA\n:code\nNOOP\n";
    assert_eq!(
        assemble_object(source).program,
        [0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 0x99, 0xAA, 0, 0, 0, 0, 0, 0]
    );
    // The label goes to the instruction, not to the padding before it.
    assert_eq!(symbol(source, "code"), 12);
}

#[test]
fn bytes_pair_up_until_a_label_needs_its_own_word() {
    let source = ".DB #1\n; comment\n.DB #2\n.DB #3\n:next\n.DB #-1\n";
    assert_eq!(assemble_object(source).program, [1, 2, 3, 0, 0xFF, 0, 0, 0]);
    assert_eq!(symbol(source, "next"), 4);
}

#[test]
fn nothing_is_added_after_the_last_word() {
    assert_eq!(assemble_object("NOOP\n; end\n").program.len(), 4);
    assert_eq!(assemble_object("; nothing\n").program, Vec::<u8>::new());
}

#[test]
fn values_that_do_not_fit_are_rejected() {
    for source in [
        ".DB #0x100\n",
        ".DB #-129\n",
        ".DW #0x10000\n",
        ".DW #-32769\n",
    ] {
        assert!(error_for(source).contains("does not fit"), "{source}");
    }
    assert!(error_for(".EQU $BIG #0x100\n.DB $BIG\n").contains("does not fit"));
    assemble_object(".DB #-128\n.DB #255\n.DW #-32768\n.DW #65535\n.DQ #0xFFFFFFFF\n");
}

#[test]
fn origin_cannot_overwrite_or_leave_the_address_space() {
    for source in [
        "NOOP\n.ORG 0x0\nNOOP\n",
        ".ORG 0x2\n.DW #1\n.ORG 0x0\n.DQ #1\n.DQ #2\n",
    ] {
        assert!(error_for(source).contains("Overlaps"), "{source}");
    }
    for source in [".ORG 0x1000000\n", ".ORG 0xFFFFFFF0\n"] {
        assert!(error_for(source).contains("address space"), "{source}");
    }
    // Going backwards is fine when there is a gap to fill.
    assert_eq!(
        assemble_object(".ORG 0x4\nNOOP\n.ORG 0x0\nNOOP\n")
            .program
            .len(),
        12
    );
}

#[test]
fn label_references_fill_their_directive() {
    let object = assemble_object(".DW @end.l\n.DW @end.r\n.DQ @end\n:end\n");
    assert_eq!(
        link_object(&object, 0x0012_0000).unwrap(),
        [0x00, 0x04, 0x00, 0x03, 0x00, 0x12, 0x00, 0x04]
    );
    for source in [":a\n.DW @a\n", ":a\n.DB @a.l\n"] {
        assert!(error_for(source).contains("does not fit"), "{source}");
    }
}
