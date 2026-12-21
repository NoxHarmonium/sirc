#![warn(clippy::all, clippy::pedantic, clippy::nursery)]
#![allow(
    // I don't like this rule
    clippy::module_name_repetitions,
    // Will tackle this at the next clean up
    clippy::too_many_lines,
    // Might be good practice but too much work for now
    clippy::missing_errors_doc,
    // Not stable yet - try again later
    clippy::missing_const_for_fn,
    // I have a lot of temporary panics for debugging that will probably be cleaned up
    clippy::missing_panics_doc
)]
// #![deny(warnings)]

use std::{cell::RefCell, path::PathBuf, process::exit, thread};

use clap::{CommandFactory, Parser};
use log::{error, info, Level};

use sirc_vm::debug_adapter::debug_map::read_debug_map;
use sirc_vm::debug_adapter::server::{create_server_channels, start_server};
use sirc_vm::{next_trace_path, run_vm, run_vm_debug, run_vm_traced, TraceDetail, Vm};

use device_debug::new_debug_device;
use device_ram::{
    new_ram_device_file_mapped, new_ram_device_standard, new_ram_device_with_latency,
};
use device_terminal::{new_terminal_device, new_terminal_device_with_preloaded_stdin};
use peripheral_bus::clock::Region;
use peripheral_bus::timing::WORKING_MEMORY_CYCLES;
use peripheral_bus::{new_bus_peripheral, BusPeripheral};
use peripheral_cpu::{
    coprocessors::{dma::DmaCoprocessor, maths::MathsCoprocessor},
    new_cpu_peripheral_with_config, CpuConfig,
};
use sirc_vm::machine::{ExtraRam, Sircle};

#[cfg(feature = "video")]
use device_video::new_video_device;

static PROGRAM_SEGMENT: &str = "PROGRAM";
static TERMINAL_SEGMENT: &str = "TERMINAL";
static DEBUG_SEGMENT: &str = "DEBUG";
static VIDEO_SEGMENT: &str = "VIDEO";

fn segment_arg_parser(s: &str) -> Result<SegmentArg, String> {
    let segment_args: Vec<_> = s.split(':').collect();
    if segment_args.len() < 3 || segment_args.len() > 4 {
        return Err(format!(
            "Incorrect format for segment args [${s}] . Should in the format <label>:<offset>:<length>:<optional_mapped_file>:<writable>.",
        ));
    }
    match segment_args.as_slice() {
        [label, offset_str, length_str] => {
            // TODO: Clean up `segment_arg_parser`
            // category=Refactor
            // - Surely there is a cleaner idomatic way to do these guards
            // - Also see the match arm below
            let offset = match u32::from_str_radix(offset_str, 16) {
                Ok(x) => x,
                Err(error) => return Err(error.to_string()),
            };
            let length = match u32::from_str_radix(length_str, 16) {
                Ok(x) => x,
                Err(error) => return Err(error.to_string()),
            };

            Ok(SegmentArg {
                label: (*label).to_string(),
                offset,
                length,
                mapped_file: None,
                writeable: true,
            })
        }
        [label, offset_str, length_str, file] => {
            let offset = match u32::from_str_radix(offset_str, 16) {
                Ok(x) => x,
                Err(error) => return Err(error.to_string()),
            };
            let length = match u32::from_str_radix(length_str, 16) {
                Ok(x) => x,
                Err(error) => return Err(error.to_string()),
            };

            Ok(SegmentArg {
                label: (*label).to_string(),
                offset,
                length,
                mapped_file: Some(PathBuf::from(file)),
                writeable: true,
            })
        }
        _ => Err("Error".to_string()),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct SegmentFileArg {
    label: String,
    file: PathBuf,
}

fn segment_file_parser(s: &str) -> Result<SegmentFileArg, String> {
    match s.split_once(':') {
        Some((label, file)) if !label.is_empty() && !file.is_empty() => Ok(SegmentFileArg {
            label: label.to_string(),
            file: PathBuf::from(file),
        }),
        _ => Err(format!(
            "'{s}' is not in the format <label>:<file>, for example SCRATCH:./data.bin"
        )),
    }
}

#[derive(Clone, Debug)]
struct SegmentArg {
    pub label: String,
    pub offset: u32,
    pub length: u32,
    pub mapped_file: Option<PathBuf>,
    pub writeable: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
enum Machine {
    Legacy,
    Sircle,
}

impl std::fmt::Display for Machine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Legacy => "legacy",
            Self::Sircle => "sircle",
        })
    }
}

// These are built-in hardware implementations, selected once at VM startup.
#[derive(Clone, Debug, PartialEq, Eq)]
enum OptionalHardware {
    Dma,
    Math,
    None,
}

impl std::str::FromStr for OptionalHardware {
    type Err = String;
    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "dma" => Ok(Self::Dma),
            "none" => Ok(Self::None),
            "math" => Ok(Self::Math),
            _ => Err(format!(
                "unknown optional coprocessor '{value}'; expected dma, math or none"
            )),
        }
    }
}

// Command line flags are naturally a handful of independent booleans.
#[allow(clippy::struct_excessive_bools)]
#[derive(Parser, Debug, Clone)]
#[clap(author, version, about, long_about = None)]
pub struct Args {
    /// The program, loaded at address 0 of the original memory map. Not used with `--machine sircle`,
    /// which takes `--cartridge`.
    #[clap(short, long, value_parser, value_name = "FILE")]
    program_file: Option<PathBuf>,

    /// The memory map: `legacy` (the original, which the examples still use) or `sircle`, the
    /// console of the system manual (working memory in region 0, the system ROM in 1, the cartridge
    /// in 2, a bus error in 6 and 7, and a boot overlay).
    #[arg(long, default_value_t = Machine::Legacy, value_enum)]
    machine: Machine,

    /// The cartridge image (`--machine sircle`). While the boot overlay is set it answers in region
    /// 0, which is where the reset vector is read from.
    #[clap(long, value_parser, value_name = "FILE")]
    cartridge: Option<PathBuf>,

    /// The system ROM image (`--machine sircle`). It answers in region 0 instead of the cartridge
    /// if there is none, and a write to it clears the boot overlay.
    #[clap(long, value_parser, value_name = "FILE")]
    rom: Option<PathBuf>,

    /// Map the simulator's own devices, the terminal and the debug device, in region 7
    /// (`--machine sircle`; the original map always has them).
    #[clap(long)]
    dev_devices: bool,

    #[clap(short, long, value_parser = segment_arg_parser)]
    segment: Vec<SegmentArg>,

    /// Load a file into a RAM segment before the first clock: `LABEL:FILE`. The label is
    /// `WORKING_MEMORY` or one of the `--segment` labels (`--machine sircle`).
    #[clap(long, value_parser = segment_file_parser, value_name = "LABEL:FILE")]
    preload_segment: Vec<SegmentFileArg>,

    /// Write a RAM segment to a file when the simulation ends: `LABEL:FILE`. The labels are the same
    /// as for `--preload-segment` (`--machine sircle`).
    #[clap(long, value_parser = segment_file_parser, value_name = "LABEL:FILE")]
    dump_segment: Vec<SegmentFileArg>,

    #[clap(short, long, value_parser, value_name = "FILE")]
    register_dump_file: Option<PathBuf>,

    #[command(flatten)]
    verbose: clap_verbosity_flag::Verbosity,

    #[cfg(feature = "video")]
    #[clap(short, long)]
    enable_video: bool,

    #[clap(short, long)]
    debug: bool,

    /// The television standard, which fixes the oscillator and the lines in a frame (ntsc or pal).
    #[arg(long, default_value_t = Region::Ntsc)]
    region: Region,

    /// Poll every device on every clock, ignoring what devices say about when they next need to
    /// run. This is the reference behaviour that lazy polling has to reproduce.
    #[clap(long, env = "SIRC_FORCE_EAGER")]
    force_eager: bool,

    /// Write one line per clock with the whole bus state, for comparing two runs.
    #[clap(long, value_name = "DIR", env = "SIRC_TRACE_DIR")]
    trace_dir: Option<PathBuf>,

    /// Write every pin in the trace instead of a hash of them. Large; for finding what differs.
    #[clap(long, env = "SIRC_TRACE_FULL", requires = "trace_dir")]
    trace_full: bool,

    /// Read all of stdin before the first clock, so that input arrives on the same clock every run.
    /// Blocks until stdin ends.
    #[clap(long, env = "SIRC_PRELOAD_STDIN")]
    preload_stdin: bool,

    /// Comma-separated optional hardware to install (dma, math or none); defaults to none.
    #[arg(long, value_delimiter = ',')]
    optional_coprocessors: Vec<OptionalHardware>,
}

impl Args {
    fn cpu_config(&self) -> Result<CpuConfig, String> {
        if self.optional_coprocessors.contains(&OptionalHardware::None)
            && self.optional_coprocessors.len() != 1
        {
            return Err("none must be used alone in --optional-coprocessors".into());
        }
        let mut config = CpuConfig::default();
        for hardware in &self.optional_coprocessors {
            match hardware {
                OptionalHardware::Dma => config
                    .optional_coprocessors
                    .push(Box::new(DmaCoprocessor::default())),
                OptionalHardware::Math => config
                    .optional_coprocessors
                    .push(Box::new(MathsCoprocessor::default())),
                OptionalHardware::None => {}
            }
        }
        Ok(config)
    }
}

fn main() {
    const {
        assert!(
            !cfg!(target_endian = "big"),
            "This simulator is only compatible with little endian CPUs. \
        Which is ironic because the device it is simulating is big endian.\
        It might work, but it hasn't been tested and there is a lot of bit swizzling."
        );
    };

    let args = Args::parse();

    stderrlog::new()
        .module(module_path!())
        .modules(vec![
            "device_debug",
            "device_ram",
            "device_terminal",
            "device_video",
            "peripheral_bus",
            "peripheral_cpu",
        ])
        .quiet(args.verbose.is_silent())
        .verbosity(args.verbose.log_level().unwrap_or(Level::Error))
        .timestamp(stderrlog::Timestamp::Millisecond)
        .show_module_names(true)
        .init()
        .unwrap();

    let dump_file = args.register_dump_file.clone();
    let vm = setup_vm(&args);

    if args.debug {
        let channels = create_server_channels();

        let program_debug_info = debug_image_path(&args)
            .and_then(|path| {
                read_debug_map(path.clone()).map_err(|error| {
                    format!("could not read debug info for {}: {error}", path.display())
                })
            })
            .unwrap_or_else(|message| {
                Args::command()
                    .error(clap::error::ErrorKind::Io, message)
                    .exit()
            });
        let debugger_join_handle = thread::spawn(move || {
            let result = start_server(channels.debugger, &program_debug_info);
            if let Err(error) = result {
                error!("Error occurred in debug server: {error:?}");
            }
        });

        run_vm_debug(&vm, dump_file, channels.vm);
        info!("Waiting on debugger thread...");
        debugger_join_handle.join().unwrap();
    } else if let Some(trace_dir) = &args.trace_dir {
        let detail = if args.trace_full {
            TraceDetail::Full
        } else {
            TraceDetail::Hash
        };
        run_vm_traced(&vm, dump_file, &next_trace_path(trace_dir), detail);
    } else {
        run_vm(&vm, dump_file);
    }

    for file in &args.dump_segment {
        let contents = vm.bus_peripheral.borrow_mut().dump_segment(&file.label);
        if let Err(error) = std::fs::write(&file.file, contents) {
            error!(
                "Could not write segment {} to {}: {error}",
                file.label,
                file.file.display()
            );
            exit(1);
        }
    }

    info!("Simulation termination requested. Exiting with code zero; example checks determine success from their output.");
    exit(0);
}

// TODO: Consider making a generic VM setup function that isn't coupled to command line args
// category=Refactoring
// Maybe make a public version of this that isn't coupled to command line argument parsing
#[must_use]
fn setup_vm(args: &Args) -> Vm {
    let mut cpu_peripheral = args
        .cpu_config()
        .and_then(new_cpu_peripheral_with_config)
        .unwrap_or_else(|message| {
            Args::command()
                .error(clap::error::ErrorKind::InvalidValue, message)
                .exit()
        });
    // Jump to reset vector
    cpu_peripheral.reset();

    let mut bus_peripheral = new_bus_peripheral(Box::new(cpu_peripheral));
    bus_peripheral.set_force_eager(args.force_eager);
    let vsync_frequency = match args.machine {
        Machine::Legacy => map_legacy(args, &mut bus_peripheral),
        Machine::Sircle => map_sircle(args, &mut bus_peripheral),
    };

    Vm {
        bus_peripheral: RefCell::new(bus_peripheral),
        vsync_frequency,
    }
}

fn map_legacy(args: &Args, bus_peripheral: &mut BusPeripheral) -> f64 {
    let program_ram_device = new_ram_device_with_latency(WORKING_MEMORY_CYCLES);
    let terminal_device = if args.preload_stdin {
        new_terminal_device_with_preloaded_stdin(args.region.clki_hz())
    } else {
        new_terminal_device(args.region.clki_hz())
    };
    let debug_device = new_debug_device();

    bus_peripheral.map_segment(
        PROGRAM_SEGMENT,
        0x0,
        0xFFFF,
        false,
        Box::new(program_ram_device),
    );
    bus_peripheral.map_segment(
        TERMINAL_SEGMENT,
        0x000A_0000,
        0xF,
        true,
        Box::new(terminal_device),
    );
    bus_peripheral.map_segment(
        DEBUG_SEGMENT,
        0x000B_0000,
        0xF,
        true,
        Box::new(debug_device),
    );

    #[cfg(feature = "video")]
    let vsync_frequency = if args.enable_video {
        let video_device = new_video_device(args.region);
        let vsync_frequency = video_device.vsync_frequency;
        bus_peripheral.map_segment(
            VIDEO_SEGMENT,
            0x000C_0000,
            0xFFFF,
            true,
            Box::new(video_device),
        );
        vsync_frequency
    } else {
        // If there isn't a video device, there is no need to limit the VM to a specific FPS
        // but to keep things simple for now, lets default to 60 FPS
        60f64
    };

    #[cfg(not(feature = "video"))]
    let vsync_frequency = 60f64;

    let program_file = args.program_file.as_ref().unwrap_or_else(|| {
        Args::command()
            .error(
                clap::error::ErrorKind::MissingRequiredArgument,
                "--program-file is required with --machine legacy",
            )
            .exit()
    });
    bus_peripheral.load_binary_data_into_segment_from_file(PROGRAM_SEGMENT, program_file);

    for segment in args.segment.clone() {
        if let Some(mapped_file) = segment.mapped_file {
            let mm_ram_device = new_ram_device_file_mapped(mapped_file);
            bus_peripheral.map_segment(
                segment.label.as_str(),
                segment.offset,
                segment.length,
                segment.writeable,
                Box::new(mm_ram_device),
            );
        } else {
            let standard_ram_device = new_ram_device_standard();
            bus_peripheral.map_segment(
                segment.label.as_str(),
                segment.offset,
                segment.length,
                segment.writeable,
                Box::new(standard_ram_device),
            );
        }
    }

    vsync_frequency
}

/// The image whose debug info (`<image>.dbg`) the debugger uses: the program of the original map,
/// or the cartridge of SIRCLE, or the ROM if it boots from that alone.
fn debug_image_path(args: &Args) -> Result<PathBuf, String> {
    match args.machine {
        Machine::Legacy => args.program_file.clone(),
        Machine::Sircle => args.cartridge.clone().or_else(|| args.rom.clone()),
    }
    .ok_or_else(|| "--debug needs a program to read debug info from".to_string())
}

fn read_image(path: &PathBuf) -> Vec<u8> {
    std::fs::read(path).unwrap_or_else(|error| {
        Args::command()
            .error(
                clap::error::ErrorKind::Io,
                format!("could not read {}: {error}", path.display()),
            )
            .exit()
    })
}

/// SIRCLE's address map (see `sirc_vm::machine`), with what the command line asks for in it.
fn map_sircle(args: &Args, bus_peripheral: &mut BusPeripheral) -> f64 {
    let region = args.region;
    let mut machine = Sircle {
        rom: args.rom.as_ref().map(read_image),
        cartridge: args.cartridge.as_ref().map(read_image),
        ..Sircle::default()
    };
    if args.dev_devices {
        machine.terminal = Some(if args.preload_stdin {
            Box::new(new_terminal_device_with_preloaded_stdin(region.clki_hz()))
        } else {
            Box::new(new_terminal_device(region.clki_hz()))
        });
        machine.debug = Some(Box::new(new_debug_device()));
    }
    for segment in &args.segment {
        if segment.mapped_file.is_some() {
            Args::command()
                .error(
                    clap::error::ErrorKind::ArgumentConflict,
                    "--segment with a mapped file is only for --machine legacy",
                )
                .exit();
        }
        machine.extra_ram.push(ExtraRam {
            label: segment.label.clone(),
            address: segment.offset,
            size: segment.length,
            writable: segment.writeable,
        });
    }
    #[cfg(feature = "video")]
    let vsync_frequency = if args.enable_video {
        let video_device = new_video_device(region);
        let vsync_frequency = video_device.vsync_frequency;
        machine.video = Some(Box::new(video_device));
        vsync_frequency
    } else {
        60f64
    };
    #[cfg(not(feature = "video"))]
    let vsync_frequency = 60f64;

    // Check the file options against the RAM there will be, before anything is mapped.
    let preloads: Vec<(&SegmentFileArg, Vec<u8>)> = args
        .preload_segment
        .iter()
        .map(|file| (file, read_image(&file.file)))
        .collect();
    let checks = preloads
        .iter()
        .map(|(file, bytes)| (file.label.as_str(), bytes.len()))
        .chain(
            args.dump_segment
                .iter()
                .map(|file| (file.label.as_str(), 0)),
        );
    for (label, bytes) in checks {
        if let Err(message) = machine.check_ram_file(label, bytes) {
            Args::command()
                .error(clap::error::ErrorKind::InvalidValue, message)
                .exit();
        }
    }
    if let Err(message) = machine.map_onto(bus_peripheral) {
        Args::command()
            .error(clap::error::ErrorKind::InvalidValue, message)
            .exit();
    }
    for (file, bytes) in &preloads {
        bus_peripheral.load_binary_data_into_segment(&file.label, bytes);
    }
    vsync_frequency
}

#[cfg(test)]
mod hardware_tests {
    use super::*;

    fn parse(selection: &[&str]) -> Args {
        Args::try_parse_from(
            ["sirc-vm", "--program-file", "unused.bin"]
                .into_iter()
                .chain(selection.iter().copied()),
        )
        .unwrap()
    }

    #[test]
    fn the_sircle_machine_takes_a_cartridge_and_a_rom_instead_of_a_program_file() {
        let args = Args::try_parse_from([
            "sirc-vm",
            "--machine",
            "sircle",
            "--cartridge",
            "game.bin",
            "--rom",
            "rom.bin",
            "--dev-devices",
        ])
        .unwrap();
        assert_eq!(args.machine, Machine::Sircle);
        assert_eq!(args.cartridge, Some(PathBuf::from("game.bin")));
        assert_eq!(args.rom, Some(PathBuf::from("rom.bin")));
        assert!(args.dev_devices);
        assert!(args.program_file.is_none());
    }

    #[test]
    fn the_debugger_reads_the_info_of_the_image_the_machine_boots() {
        let path = |arguments: &[&str]| {
            debug_image_path(
                &Args::try_parse_from(std::iter::once("sirc-vm").chain(arguments.iter().copied()))
                    .unwrap(),
            )
        };
        assert_eq!(
            path(&["--program-file", "p.bin"]),
            Ok(PathBuf::from("p.bin"))
        );
        let sircle = ["--machine", "sircle"];
        assert_eq!(
            path(&[&sircle[..], &["--cartridge", "c.bin", "--rom", "r.bin"]].concat()),
            Ok(PathBuf::from("c.bin"))
        );
        assert_eq!(
            path(&[&sircle[..], &["--rom", "r.bin"]].concat()),
            Ok(PathBuf::from("r.bin"))
        );
        assert!(path(&sircle).is_err());
        assert!(path(&[]).is_err());
    }

    #[test]
    fn segments_can_be_loaded_from_and_dumped_to_files() {
        let args = Args::try_parse_from([
            "sirc-vm",
            "--machine",
            "sircle",
            "--rom",
            "r.bin",
            "--preload-segment",
            "SCRATCH:in.bin",
            "--dump-segment",
            "SCRATCH:out/report.bin",
        ])
        .unwrap();
        assert_eq!(
            args.preload_segment,
            [SegmentFileArg {
                label: "SCRATCH".into(),
                file: PathBuf::from("in.bin")
            }]
        );
        assert_eq!(args.dump_segment[0].file, PathBuf::from("out/report.bin"));
        for bad in ["SCRATCH", ":file", "SCRATCH:"] {
            assert!(
                Args::try_parse_from(["sirc-vm", "--dump-segment", bad]).is_err(),
                "{bad}"
            );
        }
    }

    #[test]
    fn the_original_map_is_the_default() {
        assert_eq!(parse(&[]).machine, Machine::Legacy);
        assert!(Args::try_parse_from(["sirc-vm", "--machine", "snes"]).is_err());
    }

    #[test]
    fn hardware_is_opt_in_and_none_is_explicitly_supported() {
        for selection in [&[][..], &["--optional-coprocessors", "none"][..]] {
            assert!(parse(selection)
                .cpu_config()
                .unwrap()
                .optional_coprocessors
                .is_empty());
        }
        let config = parse(&["--optional-coprocessors", "dma"])
            .cpu_config()
            .unwrap();
        assert_eq!(config.optional_coprocessors.len(), 1);
        assert_eq!(
            config.optional_coprocessors[0].id(),
            DmaCoprocessor::COPROCESSOR_ID
        );
        assert!(new_cpu_peripheral_with_config(config).is_ok());
    }

    #[test]
    fn math_and_dma_can_be_selected_independently_or_together() {
        for (selection, ids) in [
            ("math", vec![MathsCoprocessor::COPROCESSOR_ID]),
            (
                "dma,math",
                vec![
                    DmaCoprocessor::COPROCESSOR_ID,
                    MathsCoprocessor::COPROCESSOR_ID,
                ],
            ),
            (
                "math,dma",
                vec![
                    MathsCoprocessor::COPROCESSOR_ID,
                    DmaCoprocessor::COPROCESSOR_ID,
                ],
            ),
        ] {
            let config = parse(&["--optional-coprocessors", selection])
                .cpu_config()
                .unwrap();
            assert_eq!(
                config
                    .optional_coprocessors
                    .iter()
                    .map(|unit| unit.id())
                    .collect::<Vec<_>>(),
                ids
            );
            assert!(new_cpu_peripheral_with_config(config).is_ok());
        }
        for selection in ["math,math", "dma,math,math"] {
            assert!(new_cpu_peripheral_with_config(
                parse(&["--optional-coprocessors", selection])
                    .cpu_config()
                    .unwrap()
            )
            .is_err());
        }
        assert!(parse(&["--optional-coprocessors", "none,math"])
            .cpu_config()
            .is_err());
    }

    #[test]
    fn invalid_hardware_combinations_fail_instead_of_silently_changing_the_machine() {
        assert!(parse(&["--optional-coprocessors", "none,dma"])
            .cpu_config()
            .is_err());
        let config = parse(&["--optional-coprocessors", "dma,dma"])
            .cpu_config()
            .unwrap();
        assert!(new_cpu_peripheral_with_config(config).is_err());
        for selection in ["unknown", "dma,unknown"] {
            let error = Args::try_parse_from([
                "sirc-vm",
                "--program-file",
                "unused.bin",
                "--optional-coprocessors",
                selection,
            ])
            .unwrap_err();
            assert!(error.to_string().contains("unknown optional coprocessor"));
        }
    }
}
