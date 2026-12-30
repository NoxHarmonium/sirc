//! `--cartridge-save`: what a program writes to the save RAM is there on the next run.

use std::{path::Path, process::Command};

use device_cpu::{
    coprocessors::processing_unit::{
        definitions::{ConditionFlags, ImmediateInstructionData, Instruction, InstructionData},
        encoding::encode_instruction,
    },
    registers::{AddressRegisterName, RegisterName},
};

/// Where the program is in the cartridge, a few words after the reset vector.
const CODE: usize = 0x10;

fn instruction(op_code: Instruction, register: RegisterName, value: u16) -> [u8; 4] {
    encode_instruction(&InstructionData::Immediate(ImmediateInstructionData {
        op_code,
        register: register.to_register_index(),
        value,
        condition_flag: ConditionFlags::Always,
        additional_flags: AddressRegisterName::Address.to_register_index(),
    }))
}

/// A cartridge that adds one to the first word at 0x41_0000 and, with `exit`, then ends the run
/// through the debug device.
fn counting_cartridge(exit: bool) -> Vec<u8> {
    let mut program = vec![
        instruction(Instruction::AddImmediate, RegisterName::Ah, 0x41),
        instruction(
            Instruction::LoadRegisterFromIndirectImmediate,
            RegisterName::R1,
            0,
        ),
        instruction(Instruction::AddImmediate, RegisterName::R1, 1),
        instruction(
            Instruction::StoreRegisterToIndirectImmediate,
            RegisterName::R1,
            0,
        ),
    ];
    if exit {
        // On to the debug device's segment, 0xE1, whose register 7 ends the simulation.
        program.push(instruction(
            Instruction::AddImmediate,
            RegisterName::Ah,
            0xE1 - 0x41,
        ));
        // It ends the run only for the value 1, which r1 is not after the first run.
        program.push(instruction(Instruction::AddImmediate, RegisterName::R2, 1));
        program.push(instruction(
            Instruction::StoreRegisterToIndirectImmediate,
            RegisterName::R2,
            7,
        ));
    }
    let mut cartridge = vec![0_u8; 0x400];
    // The reset vector: segment 0x0040, offset CODE.
    cartridge[1] = 0x40;
    cartridge[3] = CODE as u8;
    let code = program.concat();
    cartridge[CODE * 2..CODE * 2 + code.len()].copy_from_slice(&code);
    cartridge
}

fn sirc_vm(cartridge: &Path, save: &str) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_sirc_vm"));
    command
        .arg("--cartridge")
        .arg(cartridge)
        .args(["--cartridge-save", save]);
    command
}

fn first_word(save: &Path) -> u16 {
    let bytes = std::fs::read(save).unwrap();
    assert_eq!(bytes.len(), 0x200);
    u16::from_be_bytes([bytes[0], bytes[1]])
}

#[test]
fn what_one_run_saves_the_next_run_reads() {
    let dir = tempfile::tempdir().unwrap();
    let cartridge = dir.path().join("cartridge.bin");
    std::fs::write(&cartridge, counting_cartridge(true)).unwrap();
    let save = dir.path().join("game.sav");
    for run in 1..=2 {
        let output = sirc_vm(&cartridge, &format!("410000:100:{}", save.display()))
            .arg("--dev-devices")
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        assert_eq!(first_word(&save), run);
    }
}

/// `--frames` ends a run the way closing the window does.
#[cfg(feature = "video")]
#[test]
fn a_quit_from_the_host_writes_the_save() {
    let dir = tempfile::tempdir().unwrap();
    let cartridge = dir.path().join("cartridge.bin");
    std::fs::write(&cartridge, counting_cartridge(false)).unwrap();
    let save = dir.path().join("game.sav");
    let output = sirc_vm(&cartridge, &format!("410000:100:{}", save.display()))
        .args(["--headless-video", "--frames", "1"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    assert_eq!(first_word(&save), 1);
}

#[test]
fn a_save_that_would_damage_a_file_is_refused_before_the_run() {
    let dir = tempfile::tempdir().unwrap();
    let cartridge = dir.path().join("cartridge.bin");
    let image = counting_cartridge(true);
    std::fs::write(&cartridge, &image).unwrap();
    let save = dir.path().join("game.sav");
    std::fs::write(&save, [1, 2, 3]).unwrap();
    // The wrong size, and then the cartridge itself (its size fits a save RAM of 0x200 words).
    for (place, message) in [
        (format!("410000:100:{}", save.display()), "is 3 bytes"),
        (
            format!("410000:200:{}", cartridge.display()),
            "also an input file",
        ),
    ] {
        let output = sirc_vm(&cartridge, &place)
            .arg("--dev-devices")
            .output()
            .unwrap();
        assert!(!output.status.success(), "{place}: it was accepted");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains(message), "{stderr}");
    }
    assert_eq!(std::fs::read(&save).unwrap(), [1, 2, 3]);
    assert_eq!(std::fs::read(&cartridge).unwrap(), image);

    // Another output must not be the save file.
    let new = dir.path().join("new.sav");
    let output = sirc_vm(&cartridge, &format!("410000:100:{}", new.display()))
        .args(["--dev-devices", "--register-dump-file"])
        .arg(&new)
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(!new.exists());
}

/// Outputs that would land on a save file that is not there yet, however they are spelled.
#[test]
fn a_new_save_file_is_no_other_output() {
    let dir = tempfile::tempdir().unwrap();
    let cartridge = dir.path().join("cartridge.bin");
    std::fs::write(&cartridge, counting_cartridge(true)).unwrap();
    let mut cases = vec![
        (
            "game.sav",
            vec!["--dump-segment", "WORKING_MEMORY:./game.sav"],
        ),
        ("game.sav", vec!["--register-dump-file", "GAME.SAV"]),
        ("traces/001.trace", vec!["--trace-dir", "./traces"]),
    ];
    #[cfg(feature = "video")]
    cases.push((
        "frames/frame-000000.ppm",
        vec![
            "--headless-video",
            "--frames",
            "1",
            "--frame-dump",
            "frames",
        ],
    ));
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink("game.sav", dir.path().join("link")).unwrap();
        cases.push(("game.sav", vec!["--register-dump-file", "link"]));
    }
    for directory in ["traces", "frames"] {
        std::fs::create_dir(dir.path().join(directory)).unwrap();
    }
    for (save, output) in cases {
        let result = sirc_vm(&cartridge, &format!("410000:100:{save}"))
            .current_dir(dir.path())
            .arg("--dev-devices")
            .args(&output)
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&result.stderr);
        assert!(stderr.contains("another output"), "{output:?}: {stderr}");
        assert!(!dir.path().join(save).exists(), "{output:?}");
    }
}

/// The outputs can only be followed once the directories the run makes are there, and a file
/// already under a name the run would use may be a link to the save.
#[test]
fn an_output_cannot_reach_the_save_through_a_new_directory_or_a_link() {
    // The save, whether it is there already, a link to it, and the output options.
    let dump = [
        "--trace-dir",
        "new",
        "--dump-segment",
        "WORKING_MEMORY:new/../game.sav",
    ];
    let mut cases = vec![(false, None, dump.to_vec()), (true, None, dump.to_vec())];
    #[cfg(unix)]
    {
        let trace = vec!["--trace-dir", "out"];
        cases.push((false, Some("out/001.trace"), trace));
        #[cfg(feature = "video")]
        {
            let frames = vec!["--headless-video", "--frames", "1", "--frame-dump", "out"];
            cases.push((true, Some("out/frame-000000.ppm"), frames.clone()));
            cases.push((false, Some("out/frame-000000.ppm"), frames));
        }
    }
    for (exists, link, output) in cases {
        let dir = tempfile::tempdir().unwrap();
        let cartridge = dir.path().join("cartridge.bin");
        std::fs::write(&cartridge, counting_cartridge(true)).unwrap();
        let save = dir.path().join("game.sav");
        if exists {
            std::fs::write(&save, [7; 0x200]).unwrap();
        }
        #[cfg(unix)]
        if let Some(link) = link {
            std::fs::create_dir(dir.path().join("out")).unwrap();
            std::os::unix::fs::symlink("../game.sav", dir.path().join(link)).unwrap();
        }
        let result = sirc_vm(&cartridge, "410000:100:game.sav")
            .current_dir(dir.path())
            .arg("--dev-devices")
            .args(&output)
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&result.stderr);
        assert!(stderr.contains("another output"), "{output:?}: {stderr}");
        if exists {
            assert_eq!(std::fs::read(&save).unwrap(), [7; 0x200], "{link:?}");
        } else {
            assert!(!save.exists(), "{output:?}");
        }
    }
}
