use super::assembler::support::assemble_object;
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    path::{Path, PathBuf},
    process::{Command, Output},
    thread::{spawn, JoinHandle},
};
use tempfile::tempdir;
use toolchain::parsers::opcodes::ldel::ldel;

fn assemble(directory: &Path, name: &str, source: &str) -> (Output, PathBuf) {
    let input = directory.join(format!("{name}.sasm"));
    let object = directory.join(format!("{name}.o"));
    fs::write(&input, source).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_assembler"))
        .args(["-i"])
        .arg(input)
        .arg("-o")
        .arg(&object)
        .output()
        .unwrap();
    (output, object)
}

fn assert_success(output: &Output) {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn assert_assembly_error(source: &str, expected: &str, location: &str) {
    let directory = tempdir().unwrap();
    let (output, object) = assemble(directory.path(), "invalid", source);
    assert!(!output.status.success());
    let message = String::from_utf8_lossy(&output.stderr);
    assert!(message.contains(expected), "{source}: {message}");
    assert!(
        message.contains(&format!("invalid.sasm:{location}")),
        "{message}"
    );
    assert!(!message.contains("panicked"), "{message}");
    assert!(!object.exists());
}

#[test]
fn assembler_reports_located_errors_without_panicking() {
    assert_assembly_error("; heading\n.ORG 0x0001\nNOOP\n", "even word address", "2:1");
    assert_assembly_error("; heading\nADDIr1, #1\n", "whitespace", "2:");
    assert_assembly_error(
        "; heading\nADDI r1, $MISSING\n",
        "Undefined constant",
        "2:1",
    );
    assert_assembly_error(
        "; heading\n.EQU $BIG #0x10000\nADDI r1, $BIG\n",
        "16-bit immediate",
        "3:1",
    );
    let directory = tempdir().unwrap();
    let (output, object) = assemble(
        directory.path(),
        "valid",
        ".ORG 0x0002\nADDI[N]|!=\tr1, #1\nNOOP; comment\nWAIT\nRETS\n",
    );
    assert_success(&output);
    assert!(object.exists());
}

#[test]
fn assembler_rejects_every_program_counter_auto_update_form() {
    for offset in ["#0, ", "r2, ", "@target, ", "$N, ", ""] {
        for source in [
            format!("LOAD|!= r1, ({offset}p)+"),
            format!("STOR|== -({offset}p), r1"),
            format!("LDEA a, -({offset}p)"),
            format!("LDEL a, ({offset}p)+"),
            format!("LJSR ({offset}p)+"),
        ] {
            assert_assembly_error(
                &format!(".EQU $N #0\n{source}\n:target\nNOOP\n"),
                "Aliased register writes",
                "2:",
            );
        }
    }
    let directory = tempdir().unwrap();
    for source in [
        "LOAD r1, (#0, p)",
        "STOR (#0, p), r1",
        "LDEA a, (#0, p)",
        "LDEL a, (#0, p)",
        "LOAD r1, (#0, s)+",
        "STOR -(#0, s), r1",
    ] {
        let (output, _) = assemble(directory.path(), "legal", source);
        assert_success(&output);
    }
}

#[test]
fn duplicate_label_cli_errors_do_not_write_output() {
    assert_assembly_error(":same\nNOOP\n:same\n", "Duplicate label [same]", "3:1");
    let directory = tempdir().unwrap();
    let (output, first) = assemble(directory.path(), "first", ":same\nNOOP\n");
    assert_success(&output);
    let (output, second) = assemble(
        directory.path(),
        "second",
        "; late\n:a\n\n:b\n:same\nNOOP\n",
    );
    assert_success(&output);
    let binary = directory.path().join("duplicate.bin");
    let output = Command::new(env!("CARGO_BIN_EXE_linker"))
        .arg(first)
        .arg(second)
        .arg("-o")
        .arg(&binary)
        .args(["-s", "100"])
        .output()
        .unwrap();
    let message = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success());
    assert!(message.contains("Duplicate label [same]"));
    assert!(message.contains("first.sasm:1") && message.contains("second.sasm:5"));
    assert!(!message.contains("panicked"));
    assert!(!binary.exists());
}

#[test]
fn bad_constants_report_original_source_locations() {
    assert_assembly_error(".EQU $N #16\nSHFT r1, LSL $N\n", "range of 0-15", "2:");
    assert_assembly_error(".EQU $N #-1\nADDI r1, $N, LSL #1\n", "8 bits", "2:");
    assert_assembly_error(".EQU $N #256\nEXCP $N\n", "EXCP vector", "2:");
    assert_assembly_error(".EQU $N #65536\nADDI r1, $N\n", "16-bit immediate", "2:");
    assert_assembly_error(
        "ADDI r1, $LATER\n.EQU $LATER #1\n",
        "Undefined constant $LATER",
        "1:10",
    );
    assert_assembly_error(".EQU $N #2\n.ORG $N\n", "expected a number", "2:");
}

#[test]
fn ldel_link_source_is_an_intentional_aliased_write_error() {
    for offset in ["#1, ", "@target, ", "$N, ", "r2, ", ""] {
        let instruction = format!("LDEL a, ({offset}l)+\n");
        let error = ldel(&instruction).unwrap_err().to_string();
        assert!(error.contains("Aliased register writes"), "{error}");
        assert_assembly_error(
            &format!(".EQU $N #1\n{instruction}:target\nNOOP\n"),
            "Aliased register writes",
            "2:",
        );
        let legal = format!(".EQU $N #1\nLDEL a, ({offset}s)+\n:target\nNOOP\n");
        let _ = assemble_object(&legal);
    }
    for instruction in ["LDEL l, (#1, s)", "LDEL a, (#1, a)+", "LDEL a, (#1, p)+"] {
        assert_assembly_error(instruction, "Aliased register writes", "1:");
    }
}

#[test]
fn undefined_data_constant_does_not_write_an_object() {
    assert_assembly_error(".DB $MISSING\n", "Undefined constant", "1:5");
}

#[test]
fn linker_cli_writes_the_relocated_binary() {
    let directory = tempdir().unwrap();
    let (output, object) = assemble(
        directory.path(),
        "input",
        "MOVI r1, @target.l\n:target\nNOOP\n",
    );
    assert_success(&output);
    let binary = directory.path().join("program.bin");
    let output = Command::new(env!("CARGO_BIN_EXE_linker"))
        .arg(object)
        .arg("-o")
        .arg(&binary)
        .args(["-s", "100"])
        .output()
        .unwrap();
    assert_success(&output);
    assert_eq!(
        fs::read(binary).unwrap(),
        assemble_object("MOVI r1, #102\nNOOP\n").program
    );
}

#[test]
fn unsupported_relocation_cli_does_not_write_output() {
    let directory = tempdir().unwrap();
    let mut object = assemble_object("MOVI r1, @target.l\n:target\nNOOP\n");
    object.program = assemble_object("ADDR r1, r2\nNOOP\n").program;
    let input = directory.path().join("invalid.o");
    fs::write(&input, object.to_bytes().unwrap()).unwrap();
    let binary = directory.path().join("program.bin");
    let output = Command::new(env!("CARGO_BIN_EXE_linker"))
        .arg(input)
        .arg("-o")
        .arg(&binary)
        .args(["-s", "0"])
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("Unsupported relocation"));
    assert!(!binary.exists());
}

#[test]
fn exception_transfer_indices_are_checked_for_every_spelling_and_constants() {
    for form in [
        "ETFR {n}",
        "ETFR a, {n}",
        "ETFR r7, {n}",
        "ETTR {n}",
        "ETTR {n}, a",
        "ETTR {n}, r7",
    ] {
        for index in [0, 7, 8, 15] {
            for named in [false, true] {
                let operand = if named {
                    "$INDEX".to_owned()
                } else {
                    format!("#{index}")
                };
                let instruction = form.replace("{n}", &operand);
                let source = format!(".EQU $INDEX #{index}\n{instruction}\n");
                if index < 8 {
                    let directory = tempdir().unwrap();
                    let (output, object) = assemble(directory.path(), "valid", &source);
                    assert_success(&output);
                    assert!(object.exists());
                } else {
                    assert_assembly_error(&source, "exception link index", "2:");
                }
            }
        }
    }
}

#[test]
fn transfer_operand_hints_follow_the_direction_of_the_transfer() {
    assert_assembly_error("ETTR a, #0\n", "ETTR #n, a", "1:");
    assert_assembly_error("ETTR r7, #0\n", "ETTR #n, r7", "1:");
    assert_assembly_error("ETFR #0, a\n", "ETFR a, #n", "1:");
    assert_assembly_error("ETFR #0, r7\n", "ETFR r7, #n", "1:");
}

#[test]
fn linker_writes_the_debug_map_at_the_address_the_program_is_linked_to() {
    use sirc_debug_info::read_debug_map;

    let directory = tempdir().unwrap();
    let (output, object) = assemble(
        directory.path(),
        "program",
        ".ORG 0x0000\n.DQ @main\n.ORG 0x0200\n:main\nNOOP\n",
    );
    assert_success(&output);
    let link = |name: &str, segment_offset: &str| {
        let image = directory.path().join(name);
        let output = Command::new(env!("CARGO_BIN_EXE_linker"))
            .arg(&object)
            .arg("-o")
            .arg(&image)
            .arg("-s")
            .arg(segment_offset)
            .output()
            .unwrap();
        assert_success(&output);
        read_debug_map(image).unwrap()
    };
    let at_zero = link("at-zero.bin", "0");
    let in_the_cartridge = link("in-the-cartridge.bin", "4194304");

    // The program counter is a physical address, so the cartridge's map starts at 0x40_0000.
    assert_eq!(
        in_the_cartridge,
        at_zero.clone().offset_by(0x0040_0000),
        "{at_zero:?}"
    );
    let first = in_the_cartridge.debug_info_map.values().next().unwrap();
    assert!(first.program_to_source_mapping.contains_key(&0x0040_0200));
}

#[test]
fn errors_from_data_and_origin_point_at_their_own_line() {
    for (source, expected, location) in [
        ("; data\n.DW #123\n  .DB #256\n", "does not fit", "3:3"),
        ("NOOP\n:a\n.DW @a\n", "does not fit", "3:1"),
        ("NOOP\n.ORG 0x1000000\n", "address space", "2:1"),
        ("NOOP\n\n.ORG 0x0\n.DW #1\n", "Overlaps", "4:1"),
    ] {
        assert_assembly_error(source, expected, location);
    }
}

fn assert_link_error(object: &Path, segment_offset: &str, expected: &str) {
    let binary = object.with_extension("bin");
    let output = Command::new(env!("CARGO_BIN_EXE_linker"))
        .arg(object)
        .arg("-o")
        .arg(&binary)
        .args(["-s", segment_offset])
        .output()
        .unwrap();
    assert!(!output.status.success());
    let message = String::from_utf8_lossy(&output.stderr);
    assert!(message.contains(expected), "{message}");
    assert!(!message.contains("panicked"), "{message}");
    assert!(!binary.exists());
}

#[test]
fn linker_reports_errors_without_panicking() {
    for (source, segment_offset, expected) in [
        (
            ".DW @far.r\n.ORG 0x8000\n:far\nNOOP\n",
            "0",
            "Symbol [far] is 32768 words away",
        ),
        ("BRAN @nowhere\n", "0", "Cannot find symbol [nowhere]"),
        (
            ".DQ @next\n:next\nNOOP\n",
            "16777214",
            "past the end of the 24 bit",
        ),
        (
            ".DQ @end\n:end\n",
            "16777214",
            "Symbol [end] is past the end",
        ),
    ] {
        let directory = tempdir().unwrap();
        let (output, object) = assemble(directory.path(), "unlinkable", source);
        assert_success(&output);
        assert_link_error(&object, segment_offset, expected);
    }
}

#[test]
fn linker_refuses_an_object_from_another_format() {
    let directory = tempdir().unwrap();
    let object = directory.path().join("old.o");
    // What an object file looked like before it had a header
    fs::write(
        &object,
        postcard::to_allocvec(&assemble_object("NOOP\n")).unwrap(),
    )
    .unwrap();
    assert_link_error(&object, "0", "old.o: incompatible object format");
}

#[test]
fn a_file_can_end_in_any_whitespace_or_none() {
    for source in [".DW #1", "NOOP\n:end\n.DW #0\n\n\n  ", "NOOP ; no newline"] {
        let directory = tempdir().unwrap();
        let (output, _) = assemble(directory.path(), "ending", source);
        assert_success(&output);
    }
}

#[test]
fn linker_is_quiet_unless_asked() {
    let directory = tempdir().unwrap();
    let (output, object) = assemble(directory.path(), "quiet", "NOOP\n");
    assert_success(&output);
    let link = |extra: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_linker"))
            .arg(&object)
            .arg("-o")
            .arg(directory.path().join("quiet.bin"))
            .args(["-s", "0"])
            .args(extra)
            .output()
            .unwrap();
        assert_success(&output);
        String::from_utf8(output.stdout).unwrap()
    };
    assert_eq!(link(&[]), "");
    let verbose = link(&["--verbose"]);
    assert!(
        verbose.starts_with("address   words     file\n0x000000  0x000002  "),
        "{verbose}"
    );
}

#[test]
fn alu_immediates_take_label_references() {
    use std::fmt::Write;

    let directory = tempdir().unwrap();
    let link = |name: &str, source: &str| {
        let (output, object) = assemble(directory.path(), name, source);
        assert_success(&output);
        let binary = directory.path().join(format!("{name}.bin"));
        let output = Command::new(env!("CARGO_BIN_EXE_linker"))
            .arg(&object)
            .arg("-o")
            .arg(&binary)
            .args(["-s", "1198848"]) // 0x124B00
            .output()
            .unwrap();
        assert_success(&output);
        std::fs::read(binary).unwrap()
    };
    let mnemonics = [
        "ADDI", "ADCI", "SUBI", "SBCI", "ANDI", "ORRI", "XORI", "CMNI", "CNCI", "CMPI", "CPCI",
        "TSAI", "TSOI", "TSXI",
    ];
    // The label follows all the instructions, so it is this many words into the program.
    let target = 0x4B00 + 2 * 3 * mnemonics.len();
    let mut by_label = String::new();
    let mut by_number = String::new();
    for name in mnemonics {
        write!(
            by_label,
            "{name} r1, @t.l\n{name} r2, @t.u\n{name} r3, @t\n"
        )
        .unwrap();
        write!(
            by_number,
            "{name} r1, #{target}\n{name} r2, #18\n{name} r3, #{target}\n"
        )
        .unwrap();
    }
    assert_eq!(
        link("labels", &(by_label + ":t\nNOOP\n")),
        link("numbers", &(by_number + "NOOP\n"))
    );
}

#[test]
fn linker_writes_a_map_of_every_object_and_label() {
    let directory = tempdir().unwrap();
    let (output, first) = assemble(
        directory.path(),
        "one",
        ":start\nNOOP\nNOOP\n:table\n.DW #1\n",
    );
    assert_success(&output);
    let (output, second) = assemble(directory.path(), "two", ":helper_routine\nNOOP\n");
    assert_success(&output);
    let map = directory.path().join("out.map");
    let output = Command::new(env!("CARGO_BIN_EXE_linker"))
        .arg(&first)
        .arg(&second)
        .arg("-o")
        .arg(directory.path().join("out.bin"))
        .args(["-s", "4194304", "--map-file"])
        .arg(&map)
        .output()
        .unwrap();
    assert_success(&output);
    // The paths are in a temporary directory, so only their last part is compared
    let prefix = format!("{}/", directory.path().display());
    assert_eq!(
        std::fs::read_to_string(map).unwrap().replace(&prefix, ""),
        "Objects
address   words     file
0x400000  0x000006  one.sasm
0x400006  0x000002  two.sasm

Symbols
address   name            file
0x400000  start           one.sasm
0x400004  table           one.sasm
0x400006  helper_routine  two.sasm
"
    );
}

#[test]
fn linker_will_not_write_over_an_input_or_another_output() {
    let directory = tempdir().unwrap();
    let (output, object) = assemble(directory.path(), "clash", "NOOP\n");
    assert_success(&output);
    let object_bytes = std::fs::read(&object).unwrap();
    let binary = directory.path().join("clash.bin");
    let debug_map = directory.path().join("clash.bin.dbg");
    // The same file, spelled another way
    let dotted = directory.path().join(".").join("clash.bin");

    for (output_file, map_file) in [
        (&binary, Some(&binary)),
        (&binary, Some(&dotted)),
        (&binary, Some(&debug_map)),
        (&binary, Some(&object)),
        (&object, None),
    ] {
        let mut linker = Command::new(env!("CARGO_BIN_EXE_linker"));
        linker
            .arg(&object)
            .arg("-o")
            .arg(output_file)
            .args(["-s", "0"]);
        if let Some(map_file) = map_file {
            linker.arg("--map-file").arg(map_file);
        }
        let output = linker.output().unwrap();
        let message = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success());
        assert!(message.contains("would overwrite"), "{message}");
        assert!(!binary.exists() && !debug_map.exists());
        assert_eq!(std::fs::read(&object).unwrap(), object_bytes);
    }
}

#[test]
fn a_shifted_immediate_says_why_it_cannot_take_a_label() {
    assert_assembly_error(
        ":t\nADDI r1, @t.l, LSL #1\n",
        "reduces the immediate to 8 bits",
        "2:",
    );
}

/// Assembles `main.sasm` beside the other files given, returning the run and the object path.
fn assemble_files(directory: &Path, files: &[(&str, &str)]) -> (Output, PathBuf) {
    for (name, content) in files {
        let path = directory.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    }
    let object = directory.join("main.o");
    let output = Command::new(env!("CARGO_BIN_EXE_assembler"))
        .arg("-i")
        .arg(directory.join("main.sasm"))
        .arg("-o")
        .arg(&object)
        .output()
        .unwrap();
    (output, object)
}

#[test]
fn an_included_file_assembles_as_if_it_were_written_there() {
    let included = tempdir().unwrap();
    let (output, object) = assemble_files(
        included.path(),
        &[
            (
                "main.sasm",
                "  .INC \"inc/a.sinc\" ; constants\nMOVI r1, $B\n",
            ),
            // Resolved from the file that includes it, not from the file given to the assembler
            ("inc/a.sinc", ".INC \"b.sinc\"\nNOOP"),
            ("inc/b.sinc", ".EQU $B #7\n"),
        ],
    );
    assert_success(&output);
    let flat = tempdir().unwrap();
    let (output, flat_object) =
        assemble_files(flat.path(), &[("main.sasm", "NOOP\nMOVI r1, #7\n")]);
    assert_success(&output);

    let read = |path| {
        toolchain::types::object::ObjectDefinition::from_bytes(&std::fs::read(path).unwrap())
            .unwrap()
    };
    let object = read(object);
    assert_eq!(object.program, read(flat_object).program);
    let debug_info = object.debug_info.unwrap();
    let files: Vec<_> = debug_info
        .sources
        .iter()
        .map(|source| Path::new(&source.filename).file_name().unwrap())
        .collect();
    assert_eq!(files, ["main.sasm", "a.sinc", "b.sinc"]);
}

#[test]
fn errors_name_the_file_and_line_they_are_really_on() {
    let main = "NOOP\n.INC \"lib.sinc\"\nNOOP\n";
    for (main, library, expected) in [
        // A parse error, an error from the object builder and a duplicate label
        (main, "NOOP\nNOPE r1\n", "lib.sinc:2:1"),
        (main, "NOOP\n\n.DB #256\n", "lib.sinc:3:"),
        (main, ":a\n:a\n", "lib.sinc:2:1"),
        // Lines after an include are still counted in their own file
        (
            ".INC \"lib.sinc\"\nNOOP\nNOPE\n",
            "NOOP\nNOOP\nNOOP\n",
            "main.sasm:3:1",
        ),
        (main, ".INC \"main.sasm\"\n", "includes itself"),
        (main, ".INC \"missing.sinc\"\n", "Cannot include"),
        (
            main,
            ".INC missing.sinc\n",
            "Expected a file name in quotes",
        ),
    ] {
        let directory = tempdir().unwrap();
        let (output, _) = assemble_files(
            directory.path(),
            &[("main.sasm", main), ("lib.sinc", library)],
        );
        let message = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success(), "{library}");
        assert!(message.contains(expected), "{expected}: {message}");
        if expected.starts_with("lib.sinc") {
            assert!(message.contains("included from"), "{message}");
            assert!(message.contains("main.sasm:2\n"), "{message}");
        }
    }
}

#[test]
fn the_linker_names_the_included_file_that_holds_a_label() {
    let directory = tempdir().unwrap();
    let (output, object) = assemble_files(
        directory.path(),
        &[
            ("main.sasm", ".INC \"lib.sinc\"\n"),
            ("lib.sinc", "\n:shared\nNOOP\n"),
        ],
    );
    assert_success(&output);

    let output = Command::new(env!("CARGO_BIN_EXE_linker"))
        .arg(&object)
        .arg(&object)
        .arg("-o")
        .arg(directory.path().join("main.bin"))
        .args(["-s", "0"])
        .output()
        .unwrap();
    let message = String::from_utf8_lossy(&output.stderr);
    assert!(message.contains("lib.sinc:2"), "{message}");
}

#[test]
fn every_include_has_its_own_trail() {
    for (files, expected) in [
        // The second copy is the one at fault
        (
            vec![
                ("main.sasm", ".INC \"a.sinc\"\nNOOP\n.INC \"a.sinc\"\n"),
                ("a.sinc", ":label\nNOOP\n"),
            ],
            "main.sasm:3\n",
        ),
        (
            vec![
                ("main.sasm", "NOOP\n.INC \"a.sinc\"\n"),
                ("a.sinc", ".INC \"missing.sinc\"\n"),
            ],
            "main.sasm:2",
        ),
        (
            vec![
                ("main.sasm", "NOOP\n.INC \"a.sinc\"\n"),
                ("a.sinc", ".INC broken\n"),
            ],
            "main.sasm:2",
        ),
    ] {
        let directory = tempdir().unwrap();
        let (output, _) = assemble_files(directory.path(), &files);
        let message = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success());
        assert!(message.contains("a.sinc:1"), "{message}");
        assert!(message.contains("included from"), "{message}");
        assert!(message.contains(expected), "{expected}: {message}");
    }
}

#[test]
fn a_debug_map_from_another_version_is_an_error_and_not_a_panic() {
    let directory = tempdir().unwrap();
    let image = directory.path().join("old.bin");
    std::fs::write(directory.path().join("old.bin.dbg"), [1, 0, 4, 2]).unwrap();
    let error = sirc_debug_info::read_debug_map(image).unwrap_err();
    assert_eq!(std::io::ErrorKind::InvalidData, error.kind());
    assert!(error.to_string().contains("link the program again"));
}

#[test]
fn local_labels_belong_to_the_global_label_above() {
    let local = ":copy\n:.loop\nBRAN @.loop\nBRAN @.end\n:.end\n.DQ @.loop\n:fill\n:.loop\nMOVI al, @.loop.l\nMOVI ah, @.loop.u\nADDI r1, @.loop\n";
    let global = ":copy\n:copy_loop\nBRAN @copy_loop\nBRAN @copy_end\n:copy_end\n.DQ @copy_loop\n:fill\n:fill_loop\nMOVI al, @fill_loop.l\nMOVI ah, @fill_loop.u\nADDI r1, @fill_loop\n";
    let link = |source| {
        let directory = tempdir().unwrap();
        let (output, object) = assemble(directory.path(), "labels", source);
        assert_success(&output);
        let binary = directory.path().join("labels.bin");
        let map = directory.path().join("labels.map");
        let output = Command::new(env!("CARGO_BIN_EXE_linker"))
            .arg(&object)
            .arg("-o")
            .arg(&binary)
            .args(["-s", "4194304", "--map-file"])
            .arg(&map)
            .output()
            .unwrap();
        assert_success(&output);
        (
            std::fs::read(binary).unwrap(),
            std::fs::read_to_string(map).unwrap(),
        )
    };
    let (binary, map) = link(local);
    assert_eq!(binary, link(global).0);
    assert!(
        map.contains("copy.loop") && map.contains("fill.loop"),
        "{map}"
    );
}

#[test]
fn local_label_mistakes_point_at_their_line() {
    for (source, expected, location) in [
        ("NOOP\n:.loop\n", "needs a global label above it", "2:1"),
        ("BRAN @.loop\n", "needs a global label above it", "1:1"),
        (".DQ @.loop\n", "needs a global label above it", "1:1"),
        (":a\n:.x\n:.x\n", "Duplicate label [a.x]", "3:1"),
        // A local label of another routine cannot be reached
        (":a\n:.x\n:b\nBRAN @.x\n", "[b.x] is not defined", "4:1"),
    ] {
        assert_assembly_error(source, expected, location);
    }
}

#[test]
fn two_files_can_use_the_same_local_label() {
    let directory = tempdir().unwrap();
    let (output, first) = assemble(directory.path(), "first", ":one\n:.loop\nBRAN @.loop\n");
    assert_success(&output);
    let (output, second) = assemble(directory.path(), "second", ":two\n:.loop\nBRAN @.loop\n");
    assert_success(&output);
    let output = Command::new(env!("CARGO_BIN_EXE_linker"))
        .arg(first)
        .arg(second)
        .arg("-o")
        .arg(directory.path().join("two.bin"))
        .args(["-s", "0"])
        .output()
        .unwrap();
    assert_success(&output);
}

#[test]
fn local_labels_in_an_included_file_belong_to_the_label_above_the_include() {
    // Each pair is a program using `.INC` and the same program written out
    for (main, included, written_out) in [
        (
            ":a\n.INC \"loop.sinc\"\n:b\n.INC \"loop.sinc\"\n",
            ":.loop\nBRAN @.loop\n",
            ":a\n:a_loop\nBRAN @a_loop\n:b\n:b_loop\nBRAN @b_loop\n",
        ),
        // A global label in the included file is the scope of what follows the include
        (
            ":a\n.INC \"loop.sinc\"\n:.after\nBRAN @.after\n",
            ":inner\nNOOP\n",
            ":a\n:inner\nNOOP\n:inner_after\nBRAN @inner_after\n",
        ),
    ] {
        let directory = tempdir().unwrap();
        std::fs::write(directory.path().join("loop.sinc"), included).unwrap();
        let link = |name, source| {
            let (output, object) = assemble(directory.path(), name, source);
            assert_success(&output);
            let binary = directory.path().join(format!("{name}.bin"));
            let output = Command::new(env!("CARGO_BIN_EXE_linker"))
                .arg(object)
                .arg("-o")
                .arg(&binary)
                .args(["-s", "0"])
                .output()
                .unwrap();
            assert_success(&output);
            std::fs::read(binary).unwrap()
        };
        assert_eq!(link("included", main), link("written_out", written_out));
    }
}

#[test]
fn a_layout_keeps_modules_in_place_between_links() {
    let directory = tempdir().unwrap();
    let path = directory.path();
    let build = |name: &str, source: &str| {
        let (output, object) = assemble(path, name, source);
        assert_success(&output);
        object
    };
    let link = |objects: &[&PathBuf]| {
        Command::new(env!("CARGO_BIN_EXE_linker"))
            .args(["-s", "0", "--spare", "4", "--layout-file"])
            .arg(path.join("prog.lay"))
            .arg("-o")
            .arg(path.join("prog.bin"))
            .args(objects)
            .output()
            .unwrap()
    };
    let main = build("main", ":start\nLDEA a, (@other, p)\n");
    let other = build("other", ":other\nRETS\n");
    assert_success(&link(&[&main, &other]));
    let first = fs::read(path.join("prog.bin")).unwrap();

    // One more instruction still fits, so nothing moves and the reference is unchanged
    build("main", ":start\nLDEA a, (@other, p)\nNOOP\n");
    let output = link(&[&main, &other]);
    assert_success(&output);
    let second = fs::read(path.join("prog.bin")).unwrap();
    assert_eq!(second.len(), first.len());
    assert_eq!(second[..4], first[..4]);
    assert_eq!(second[8..], first[8..]);

    build("other", ":other\nNOOP\nNOOP\nNOOP\nRETS\n");
    let output = link(&[&main, &other]);
    assert_success(&output);
    let message = String::from_utf8_lossy(&output.stderr);
    assert!(message.contains("outgrew its place"), "{message}");
}

/// Answers as the monitor does, and returns the lines it was sent.
fn fake_monitor(listener: TcpListener) -> JoinHandle<Vec<String>> {
    spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut output = stream.try_clone().unwrap();
        let mut lines = Vec::new();
        for line in BufReader::new(stream).split(b'\r') {
            let line = String::from_utf8(line.unwrap()).unwrap();
            let reply = match line.get(..2) {
                Some("S3") => ".".to_owned(),
                _ => format!("{line}\r\n ok\r\n"),
            };
            output.write_all(reply.as_bytes()).unwrap();
            lines.push(line);
        }
        lines
    })
}

#[test]
fn sirclet_sends_a_program_and_then_only_what_changed() {
    let directory = tempdir().unwrap();
    let program = directory.path().join("prog.bin");
    let mut image = vec![0u8; 0x0300 * 2];
    image[0x0400..0x0404].copy_from_slice(b"SIRC");
    image[0x0408..0x040C].copy_from_slice(&0x0050_0240u32.to_be_bytes());

    let listen = || TcpListener::bind("127.0.0.1:0").unwrap();
    let send_to = |image: &[u8], listener: &TcpListener| {
        fs::write(&program, image).unwrap();
        let port = format!("tcp:{}", listener.local_addr().unwrap().port());
        let monitor = fake_monitor(listener.try_clone().unwrap());
        let output = Command::new(env!("CARGO_BIN_EXE_sirclet"))
            .arg(&program)
            .args(["--port", &port])
            .output()
            .unwrap();
        assert_success(&output);
        monitor.join().unwrap()
    };
    let console = listen();
    let send = |image: &[u8]| send_to(image, &console);
    let records = |lines: &[String]| lines.iter().filter(|l| l.starts_with("S3")).count();

    assert_eq!(records(&send(&image)), 24 + 2);

    image[0x0500] = 1;
    let lines = send(&image);
    // The magic words cleared, the one changed word, and the magic words again
    assert_eq!(records(&lines), 3);
    assert!(lines[3].starts_with("S307005002800100"), "{lines:?}");

    // Another console has none of it, whatever the copy says
    assert_eq!(records(&send_to(&image, &listen())), 24 + 2);
}

/// The CRC-32 of the image in the test below, worked out apart from the loader's code.
const IMAGE_CRC: u32 = 0xE5F7_D051;

/// A console whose CRC of every block is `crc`, printed high half first.
fn crc_monitor(listener: TcpListener, crc: u32, ten: &'static str) -> JoinHandle<Vec<String>> {
    spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut output = stream.try_clone().unwrap();
        let mut lines = Vec::new();
        for line in BufReader::new(stream).split(b'\r') {
            let line = String::from_utf8(line.unwrap()).unwrap();
            let reply = match line.get(..2) {
                Some("S3") => ".".to_owned(),
                _ if line == "10 HEX U." => format!("{line}\r\n{ten}  ok\r\n"),
                _ if line.contains("CRC") => {
                    format!("{line}\r\n{:X} {:X}  ok\r\n", crc >> 16, crc & 0xFFFF)
                }
                _ => format!("{line}\r\n ok\r\n"),
            };
            output.write_all(reply.as_bytes()).unwrap();
            lines.push(line);
        }
        lines
    })
}

#[test]
fn sirclet_verifies_before_it_runs_a_program() {
    let directory = tempdir().unwrap();
    let program = directory.path().join("prog.bin");
    let mut image = vec![0u8; 0x0300 * 2];
    image[0x0400..0x0404].copy_from_slice(b"SIRC");
    image[0x0408..0x040C].copy_from_slice(&0x0050_0240u32.to_be_bytes());
    fs::write(&program, &image).unwrap();

    // `ten` is how the console prints the probe of its number base
    let send = |crc: u32, ten: &'static str| {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = format!("tcp:{}", listener.local_addr().unwrap().port());
        let monitor = crc_monitor(listener, crc, ten);
        let output = Command::new(env!("CARGO_BIN_EXE_sirclet"))
            .arg(&program)
            .args(["--port", &port, "--verify", "--run"])
            .output()
            .unwrap();
        (output, monitor.join().unwrap())
    };

    let (output, lines) = send(IMAGE_CRC, "10");
    assert_success(&output);
    assert_eq!(lines[lines.len() - 2], "500000. 300 CRC U. U.");
    assert_eq!(lines[lines.len() - 1], "HEX 500240. JUMP");

    // A console that was in DECIMAL is left in it
    let (output, lines) = send(IMAGE_CRC, "A");
    assert_success(&output);
    assert_eq!(lines[lines.len() - 2], "DECIMAL");
    assert_eq!(lines[lines.len() - 1], "HEX 500240. DECIMAL JUMP");

    let (output, lines) = send(IMAGE_CRC ^ 1, "10");
    assert!(!output.status.success());
    let message = String::from_utf8_lossy(&output.stderr);
    assert!(message.contains("0x500000 to 0x5002FF"), "{message}");
    assert!(!lines.iter().any(|line| line.contains("JUMP")), "{lines:?}");
}
