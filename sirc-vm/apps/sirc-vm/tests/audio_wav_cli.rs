//! Outputs on the command line: `--audio-wav`, and what must not overwrite an input.

use std::process::Command;

fn sirc_vm() -> Command {
    Command::new(env!("CARGO_BIN_EXE_sirc_vm"))
}

#[test]
fn the_wav_file_cannot_be_the_rom_or_the_cartridge_or_a_preloaded_segment() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("input.bin");
    let contents = vec![0xAB_u8; 64];
    for inputs in [
        vec!["--rom".to_string()],
        vec!["--cartridge".to_string()],
        vec!["--preload-segment".to_string()],
    ] {
        std::fs::write(&file, &contents).unwrap();
        let mut command = sirc_vm();
        command.arg("--enable-audio");
        if inputs[0] == "--preload-segment" {
            command
                .arg(&inputs[0])
                .arg(format!("WORKING_MEMORY:{}", file.display()));
        } else {
            command.arg(&inputs[0]).arg(&file);
        }
        // A second spelling of the same file, so the check is not a string comparison.
        let same = dir.path().join(".").join("input.bin");
        let output = command.arg("--audio-wav").arg(&same).output().unwrap();
        assert!(!output.status.success(), "{inputs:?}: it was accepted");
        assert_eq!(
            std::fs::read(&file).unwrap(),
            contents,
            "{inputs:?}: the input was emptied"
        );
        let message = String::from_utf8_lossy(&output.stderr);
        assert!(
            message.contains("also an input file"),
            "{inputs:?}: {message}"
        );
    }
}

#[cfg(feature = "video")]
#[test]
fn no_output_can_be_the_input_script() {
    let dir = tempfile::tempdir().unwrap();
    let frames = dir.path().join("frames");
    std::fs::create_dir(&frames).unwrap();
    // Enough of a machine to run for a frame, should the output be accepted.
    let cartridge = dir.path().join("cartridge.bin");
    std::fs::write(&cartridge, [0_u8; 1024]).unwrap();
    // Named as the first picture would be; the same in another case, which some filesystems take for
    // the same name; and a second name for a file somewhere else.
    let lower = frames.join("frame-000000.ppm");
    let upper = frames.join("FRAME-000000.PPM");
    let elsewhere = dir.path().join("input.txt");
    for (script, link) in [(&lower, None), (&upper, None), (&elsewhere, Some(&lower))] {
        std::fs::write(script, "0 880\n").unwrap();
        if let Some(link) = link {
            std::fs::hard_link(script, link).unwrap();
        }
        let wav = link.unwrap_or(script);
        for (option, output) in [("--frame-dump", &frames), ("--audio-wav", wav)] {
            let result = sirc_vm()
                .args(["--enable-audio", "--headless-video", "--frames", "1"])
                .arg("--cartridge")
                .arg(&cartridge)
                .arg("--input-script")
                .arg(script)
                .arg(option)
                .arg(output)
                .output()
                .unwrap();
            let case = format!("{option} with {}", script.display());
            assert!(!result.status.success(), "{case}: it was accepted");
            assert_eq!(std::fs::read(script).unwrap(), b"0 880\n", "{case}");
            let message = String::from_utf8_lossy(&result.stderr);
            assert!(message.contains("also an input file"), "{case}: {message}");
        }
        std::fs::remove_file(script).unwrap();
        if let Some(link) = link {
            std::fs::remove_file(link).unwrap();
        }
    }
}

#[test]
fn a_command_line_that_is_refused_does_not_leave_an_empty_wav_behind() {
    let dir = tempfile::tempdir().unwrap();
    let wav = dir.path().join("out.wav");
    let output = sirc_vm()
        .args(["--enable-audio", "--audio-wav"])
        .arg(&wav)
        .args(["--dump-segment", "NO_SUCH_SEGMENT:out.bin"])
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(
        !wav.exists(),
        "the file was made before the options were checked"
    );
}

#[test]
fn a_refused_setup_leaves_an_existing_recording_as_it_was() {
    let dir = tempfile::tempdir().unwrap();
    let wav = dir.path().join("keep.wav");
    std::fs::write(&wav, b"an earlier recording").unwrap();
    // No ROM and no cartridge: the machine cannot be set up.
    let output = sirc_vm()
        .args(["--enable-audio", "--audio-wav"])
        .arg(&wav)
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert_eq!(std::fs::read(&wav).unwrap(), b"an earlier recording");
}
