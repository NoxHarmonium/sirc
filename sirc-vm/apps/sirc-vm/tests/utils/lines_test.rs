use std::collections::BTreeMap;
use std::path::Path;

use sirc_debug_info::{ObjectDebugInfo, ProgramDebugInfo, SourceFile, SourcePosition};
use sirc_vm::utils::lines::{translate_line_column_to_pcs, translate_pc_to_line_column};

fn translate_line_column_to_pc(
    info: &ProgramDebugInfo,
    path: &str,
    (line, column): (i64, i64),
) -> Option<u32> {
    translate_line_column_to_pcs(info, path, line, Some(column))
        .first()
        .copied()
}

static TEST_SOURCE_FILE_CONTENTS: &str = r"; Reserved space for 128x32 bit exception vectors
.ORG 0x0000
.DQ @init

.ORG 0x0200

:init
MOVI    r1, #5
MOVI    r2, #3
MOVI    r3, #64

:loop
ADDR    r2, r1
; Remember that COMP has the same argument order as SUBR
CMPR    r3, r2
BRAN|>= @loop

NOOP

; Halt CPU
STOR    (a), r1";

/// Two copies of an indented instruction from `inc/lib.sinc`, and a `lib.sinc` elsewhere
fn get_included_debug_info() -> ProgramDebugInfo {
    let source = |filename: &str, content: &str| SourceFile {
        filename: filename.to_string(),
        content: content.to_string(),
        checksum: String::new(),
    };
    let at = |file, offset| SourcePosition { file, offset };
    ProgramDebugInfo {
        debug_info_map: BTreeMap::from([(
            0,
            ObjectDebugInfo {
                sources: vec![
                    source("main.sasm", "NOOP\nNOOP\n"),
                    source("inc/lib.sinc", "; lib\n    NOOP\n    NOOP NOOP\n"),
                    source("lib.sinc", "NOOP\n"),
                ],
                program_to_source_mapping: BTreeMap::from([
                    (0, at(0, 0)),
                    (2, at(1, 10)),
                    (4, at(1, 19)),
                    (6, at(1, 24)),
                    (8, at(1, 10)),
                    (10, at(0, 5)),
                    (12, at(2, 0)),
                ]),
            },
        )]),
    }
}

#[test]
pub fn a_line_in_an_included_file_translates_both_ways() {
    let debug_info = get_included_debug_info();
    let pcs = |path, line, column| translate_line_column_to_pcs(&debug_info, path, line, column);

    assert_eq!(
        Some((2, 5, "inc/lib.sinc".to_string())),
        translate_pc_to_line_column(&debug_info, 2)
    );
    // Every copy, with or without a column, though the line is indented
    assert_eq!(vec![2, 8], pcs("/project/inc/lib.sinc", 2, None));
    assert_eq!(vec![2, 8], pcs("/project/inc/lib.sinc", 2, Some(1)));
    // The column picks between two instructions on one line
    assert_eq!(vec![4], pcs("inc/lib.sinc", 3, None));
    assert_eq!(vec![6], pcs("inc/lib.sinc", 3, Some(11)));
    assert_eq!(vec![10], pcs("/project/main.sasm", 2, None));
    // The longest match decides between two files of one name
    assert_eq!(vec![12], pcs("/project/lib.sinc", 1, None));
    assert_eq!(pcs("/project/inc/lib.sinc", 1, None), [] as [u32; 0]);
    assert_eq!(pcs("/project/other.sinc", 2, None), [] as [u32; 0]);
}

#[test]
pub fn another_file_on_disk_of_the_same_name_does_not_match() {
    // The tests run from the crate's directory, so this name is a real file here
    let mut debug_info = get_debug_info();
    for object in debug_info.debug_info_map.values_mut() {
        object.sources[0].filename = "Cargo.toml".to_string();
    }
    let crate_directory = Path::new(env!("CARGO_MANIFEST_DIR"));
    let pcs =
        |path: &Path| translate_line_column_to_pcs(&debug_info, path.to_str().unwrap(), 8, None);

    assert_eq!(pcs(&crate_directory.join("Cargo.toml")), [0x0200]);
    // It ends with the name too, but both can be found and they are not the same file
    assert_eq!(
        pcs(&crate_directory.join("../toolchain/Cargo.toml")),
        [] as [u32; 0]
    );
    // Only the name can be compared for a file that is not on this machine
    assert_eq!(pcs(Path::new("/elsewhere/Cargo.toml")), [0x0200]);
}

fn get_debug_info() -> ProgramDebugInfo {
    ProgramDebugInfo {
        debug_info_map: BTreeMap::from([(
            0,
            ObjectDebugInfo {
                sources: vec![SourceFile {
                    filename: "UNIT_TEST.sasm".to_string(),
                    content: TEST_SOURCE_FILE_CONTENTS.to_string(),
                    checksum: String::new(),
                }],
                program_to_source_mapping: BTreeMap::from(
                    [
                        (0x0200, 92),
                        (0x0202, 107),
                        (0x0204, 122),
                        (0x0206, 145),
                        (0x0208, 217),
                        (0x020A, 232),
                        (0x020C, 247),
                        (0x020E, 264),
                    ]
                    .map(|(pc, offset)| (pc, SourcePosition { file: 0, offset })),
                ),
            },
        )]),
    }
}

#[test]
pub fn test_translate_pc_to_line_column() {
    let program_debug_info = get_debug_info();

    assert_eq!(None, translate_pc_to_line_column(&program_debug_info, 0));
    assert_eq!(
        Some((8, 1, "UNIT_TEST.sasm".to_string())),
        translate_pc_to_line_column(&program_debug_info, 0x0200)
    );
    // Odd instructions are impossible
    assert_eq!(
        None,
        translate_pc_to_line_column(&program_debug_info, 0x0201)
    );
    assert_eq!(
        Some((9, 1, "UNIT_TEST.sasm".to_string())),
        translate_pc_to_line_column(&program_debug_info, 0x0202)
    );
    assert_eq!(
        Some((15, 1, "UNIT_TEST.sasm".to_string())),
        translate_pc_to_line_column(&program_debug_info, 0x0208)
    );
    assert_eq!(
        None,
        translate_pc_to_line_column(&program_debug_info, 0x2000)
    );
}

#[test]
pub fn test_translate_line_column_to_pc() {
    let program_debug_info = get_debug_info();

    assert_eq!(None, translate_pc_to_line_column(&program_debug_info, 0));
    assert_eq!(
        Some(0x0200),
        translate_line_column_to_pc(&program_debug_info, "UNIT_TEST.sasm", (8, 1))
    );
    assert_eq!(
        Some(0x0202),
        translate_line_column_to_pc(&program_debug_info, "UNIT_TEST.sasm", (9, 1))
    );
    assert_eq!(
        Some(0x0208),
        translate_line_column_to_pc(&program_debug_info, "UNIT_TEST.sasm", (15, 1))
    );
    assert_eq!(
        Some(0x020E),
        translate_line_column_to_pc(&program_debug_info, "UNIT_TEST.sasm", (21, 1))
    );
    // A column past the end of a line is still on that line
    assert_eq!(
        Some(0x020E),
        translate_line_column_to_pc(&program_debug_info, "UNIT_TEST.sasm", (21, 21))
    );
    // Nothing starts on a blank line, a comment or past the end
    assert_eq!(
        None,
        translate_line_column_to_pc(&program_debug_info, "UNIT_TEST.sasm", (20, 1))
    );
    assert_eq!(
        None,
        translate_line_column_to_pc(&program_debug_info, "UNIT_TEST.sasm", (22, 1))
    );
}

#[test]
pub fn a_debug_map_moved_to_the_cartridge_finds_lines_by_physical_address() {
    // The VM reports the program counter as a physical word address, and a program linked into
    // the cartridge runs at 0x40_0000 and up, so the debug map is moved by the same amount.
    const CARTRIDGE: u32 = 0x0040_0000;
    let moved = get_debug_info().offset_by(CARTRIDGE);

    // The old addresses are not in the program any more.
    assert_eq!(None, translate_pc_to_line_column(&moved, 0x0200));
    assert_eq!(
        translate_pc_to_line_column(&get_debug_info(), 0x0200),
        translate_pc_to_line_column(&moved, CARTRIDGE + 0x0200)
    );
    assert!(translate_pc_to_line_column(&moved, CARTRIDGE + 0x0200).is_some());
    assert_eq!(
        Some(CARTRIDGE + 0x0208),
        translate_line_column_to_pc(&moved, "UNIT_TEST.sasm", (15, 1))
    );
    // Moving by nothing changes nothing.
    assert_eq!(get_debug_info(), get_debug_info().offset_by(0));
}
