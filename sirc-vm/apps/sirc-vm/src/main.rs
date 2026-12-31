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

use std::{
    cell::RefCell,
    path::PathBuf,
    process::exit,
    rc::Rc,
    thread,
    time::{Duration, Instant},
};

use clap::{CommandFactory, Parser};
use log::{error, info, Level};

use sirc_debug_info::read_debug_map;
use sirc_vm::debug_adapter::server::{create_server_channels, start_server};
use sirc_vm::{next_trace_path, run_vm, run_vm_debug, run_vm_traced, TraceDetail, Vm};

use device_cpu::{
    coprocessors::{dma::DmaCoprocessor, maths::MathsCoprocessor},
    new_cpu_peripheral_with_config, CpuConfig,
};
use device_debug::new_debug_device;
use device_sircular::{
    host::{Loopback, Stdio, Tcp, Unwritten},
    serial::Endpoint,
};
#[cfg(feature = "video")]
use frontend_base::pad::PadBridge;
use frontend_base::{
    pad::{PadButtons, SharedPad},
    wav::LazyWav,
    AudioSink, SharedSink, Tee,
};
use peripheral_bus::clock::Region;
use peripheral_bus::{new_bus_peripheral, BusPeripheral};
use sirc_vm::save_file::SaveFile;
use sirc_vm::utils::join::join_within;
use sircle_machine::{
    read_dev_cartridge, read_save_ram, sample_rate_hz, Audio, Chips, DevCartridge, ExtraRam,
    SaveRam, Sircle, CARTRIDGE_ADDRESS, DEV_CARTRIDGE_WORDS,
};

#[cfg(feature = "video")]
use sirc_vm::capture::{parse_input_script, CaptureFrontend};

#[cfg(feature = "video")]
use device_sircada::{HEIGHT_PIXELS, WIDTH_PIXELS};

fn segment_arg_parser(s: &str) -> Result<SegmentArg, String> {
    let format_error = || {
        format!(
            "Incorrect format for segment args [{s}]. Should be <label>:<offset>:<length> (hexadecimal); \
             to put a file in a segment use --preload-segment, and --dump-segment to get one back."
        )
    };
    let [label, offset, length] = s.split(':').collect::<Vec<_>>()[..] else {
        return Err(format_error());
    };
    Ok(SegmentArg {
        label: label.to_string(),
        offset: u32::from_str_radix(offset, 16).map_err(|error| error.to_string())?,
        length: u32::from_str_radix(length, 16).map_err(|error| error.to_string())?,
        writeable: true,
    })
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

fn pad_parser(s: &str) -> Result<PadButtons, String> {
    u16::from_str_radix(s, 16)
        .ok()
        .filter(|bits| *bits <= PadButtons::SWITCHES)
        .map(PadButtons)
        .ok_or_else(|| format!("'{s}' is not switch bits in hexadecimal, 0 to fff"))
}

/// What is at the other end of a serial channel's line.
#[derive(Clone, Debug, PartialEq, Eq)]
enum SerialArg {
    Stdio,
    Loopback,
    Listen(u16),
    Connect(String),
}

fn serial_parser(s: &str) -> Result<SerialArg, String> {
    let error = || format!("'{s}' is not stdio, loopback, tcp:PORT or tcp-connect:HOST:PORT");
    match s.split_once(':') {
        None if s == "stdio" => Ok(SerialArg::Stdio),
        None if s == "loopback" => Ok(SerialArg::Loopback),
        Some(("tcp", port)) => port.parse().map(SerialArg::Listen).map_err(|_| error()),
        Some(("tcp-connect", address)) if address.contains(':') => {
            Ok(SerialArg::Connect(address.to_string()))
        }
        _ => Err(error()),
    }
}

#[derive(Clone, Debug)]
struct SegmentArg {
    pub label: String,
    pub offset: u32,
    pub length: u32,
    pub writeable: bool,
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
    /// The cartridge image. While the boot overlay is set it answers in region 0, which is where
    /// the reset vector is read from.
    #[clap(short = 'c', long, value_parser, value_name = "FILE")]
    cartridge: Option<PathBuf>,

    /// The system ROM image. It answers in region 0 instead of the cartridge if there is none, and
    /// a write to it clears the boot overlay.
    #[clap(long, value_parser, value_name = "FILE")]
    rom: Option<PathBuf>,

    /// Give the cartridge a battery-backed save RAM of WORDS words at ADDRESS (both hexadecimal),
    /// for example `500000:8000:game.sav`, the
    /// system manual's save cartridge. It is loaded from FILE, which need not exist yet, and
    /// written back when the run ends or the window is closed. A run that is killed does not
    /// write it.
    #[clap(long, value_name = "ADDRESS:WORDS:FILE", requires = "cartridge")]
    cartridge_save: Option<SaveFile>,

    /// Put a development cartridge in the slot: 1 MiB of battery-backed RAM where the ROM would
    /// be, which the monitor can load and patch. FILE holds its contents between runs. If FILE
    /// does not exist it starts as a copy of --cartridge, which is otherwise not used.
    #[clap(long, value_name = "FILE", conflicts_with = "cartridge_save")]
    dev_cartridge: Option<PathBuf>,

    /// Set the development cartridge's write protect switch, so that writes to it are ignored.
    #[clap(long, requires = "dev_cartridge")]
    write_protect: bool,

    /// Map the simulator's own debug device in region 7
    /// .
    #[clap(long)]
    dev_devices: bool,

    /// Extra RAM in region 7, `LABEL:ADDRESS:LENGTH` in hexadecimal.
    #[clap(short, long, value_parser = segment_arg_parser)]
    segment: Vec<SegmentArg>,

    /// Load a file into a RAM segment before the first clock: `LABEL:FILE`. The label is
    /// `WORKING_MEMORY` or one of the `--segment` labels .
    #[clap(long, value_parser = segment_file_parser, value_name = "LABEL:FILE")]
    preload_segment: Vec<SegmentFileArg>,

    /// Write a RAM segment to a file when the simulation ends: `LABEL:FILE`. The labels are the same
    /// as for `--preload-segment` .
    #[clap(long, value_parser = segment_file_parser, value_name = "LABEL:FILE")]
    dump_segment: Vec<SegmentFileArg>,

    #[clap(short, long, value_parser, value_name = "FILE")]
    register_dump_file: Option<PathBuf>,

    #[command(flatten)]
    verbose: clap_verbosity_flag::Verbosity,

    #[cfg(feature = "video")]
    #[clap(short, long)]
    enable_video: bool,

    /// Run the video chip with no window, for repeatable runs and pictures of them
    #[cfg(feature = "video")]
    #[clap(long, conflicts_with_all = ["enable_video", "pad1", "pad2"])]
    headless_video: bool,

    /// Stop after this many frames
    #[cfg(feature = "video")]
    #[clap(long, requires = "headless_video")]
    frames: Option<u64>,

    /// Replay controller input on port 1: lines of `FRAME SWITCHES`, the switches in hexadecimal
    #[cfg(feature = "video")]
    #[clap(long, value_name = "FILE", requires = "headless_video")]
    input_script: Option<PathBuf>,

    /// Save pictures (PPM files) into this directory
    #[cfg(feature = "video")]
    #[clap(long, value_name = "DIR", requires = "headless_video")]
    frame_dump: Option<PathBuf>,

    /// How many frames apart the pictures of `--frame-dump` are
    #[cfg(feature = "video")]
    #[clap(long, default_value_t = 60, requires = "frame_dump")]
    frame_every: u64,

    /// Map SIRCAS, the sound chip, in region 4
    #[clap(long)]
    enable_audio: bool,

    /// Write what SIRCAS plays to a WAV file (16-bit stereo, at the chip's sample rate). It is made
    /// while the simulation runs, so the file is as long as the run.
    #[clap(long, value_name = "FILE", requires = "enable_audio")]
    audio_wav: Option<PathBuf>,

    /// Play what SIRCAS makes on the default sound output. It needs the window, which keeps the
    /// simulation to the console's speed so that the sound is not too fast or too slow.
    #[cfg(feature = "video")]
    #[clap(long, requires_all = ["enable_audio", "enable_video"])]
    play_audio: bool,

    /// Plug a controller into port 1 and hold these switches down, as the hexadecimal switch bits
    /// of its frame (800 is Up, 001 is X). Without it the port is empty.
    #[clap(long, value_parser = pad_parser, value_name = "SWITCHES")]
    #[cfg_attr(feature = "video", clap(conflicts_with = "enable_video"))]
    pad1: Option<PadButtons>,

    /// The same for port 2.
    #[clap(long, value_parser = pad_parser, value_name = "SWITCHES")]
    #[cfg_attr(feature = "video", clap(conflicts_with = "enable_video"))]
    pad2: Option<PadButtons>,

    /// What serial channel A is connected to: `stdio`, `loopback`, `tcp:PORT` (listen on this
    /// computer only) or `tcp-connect:HOST:PORT`. With none, nothing is.
    #[clap(long, value_parser = serial_parser, value_name = "END")]
    serial_a: Option<SerialArg>,

    /// The same for serial channel B, which has its line only while the program has port 2 in
    /// serial mode.
    #[clap(long, value_parser = serial_parser, value_name = "END")]
    serial_b: Option<SerialArg>,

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

/// How long to wait, once the VM has ended, for the debug adapter to finish sending its last event.
const DEBUGGER_SHUTDOWN_WAIT: Duration = Duration::from_secs(2);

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
            "device_sircas",
            "device_debug",
            "device_ram",
            "device_sircular",
            "device_sircada",
            "frontend_desktop",
            "peripheral_bus",
            "device_cpu",
            "sircle_machine",
        ])
        .quiet(args.verbose.is_silent())
        .verbosity(args.verbose.log_level().unwrap_or(Level::Error))
        .timestamp(stderrlog::Timestamp::Millisecond)
        .show_module_names(true)
        .init()
        .unwrap();

    let dump_file = args.register_dump_file.clone();
    let (vm, wav, serial_output) = setup_vm(&args);

    let mut debugger_join_handle = None;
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
        debugger_join_handle = Some(thread::spawn(move || {
            let result = start_server(channels.debugger, &program_debug_info);
            if let Err(error) = result {
                error!("Error occurred in debug server: {error:?}");
            }
        }));

        run_vm_debug(&vm, dump_file, channels.vm);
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

    // Before anything that can end the run early, so that what the program saved is not lost.
    let mut save_failed = false;
    // A protected cartridge cannot have changed.
    if let Some(path) = args.dev_cartridge.as_ref().filter(|_| !args.write_protect) {
        let contents = read_dev_cartridge(&mut vm.bus_peripheral.borrow_mut());
        if let Err(error) = dev_cartridge_file(path).store(&contents) {
            log::error!(
                "Could not write the development cartridge {}: {error}",
                path.display()
            );
            save_failed = true;
        }
    }
    if let Some(save) = &args.cartridge_save {
        let contents = read_save_ram(
            &mut vm.bus_peripheral.borrow_mut(),
            save.address,
            save.words,
        );
        if let Err(error) = save.store(&contents) {
            error!(
                "Could not write the save file {}: {error}",
                save.path.display()
            );
            save_failed = true;
        }
    }

    // The serial ends write on threads of their own, which the end of the process would cut short.
    let deadline = Instant::now() + SERIAL_OUTPUT_WAIT;
    for unwritten in serial_output {
        if !unwritten.wait(deadline.saturating_duration_since(Instant::now())) {
            log::warn!("Some serial output was not read, and is lost");
        }
    }

    // The process ends without running destructors, so the file's header is filled in here, before
    // anything that can end the run early (a segment dump that fails) leaves it empty.
    if let Some(mut wav) = wav {
        wav.finish();
        if wav.0.borrow().failed() {
            error!("Could not write all of the audio to the WAV file");
            exit(1);
        }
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

    // The debug adapter sends its last event when the VM ends and then waits for the client to
    // disconnect. A client that stays connected must not keep the process, or the dumps above, waiting.
    if let Some(handle) = debugger_join_handle {
        info!("Waiting on debugger thread...");
        if !join_within(handle, DEBUGGER_SHUTDOWN_WAIT) {
            info!("The debug client is still connected; exiting without it.");
        }
    }

    if save_failed {
        exit(1);
    }

    info!("Simulation termination requested. Exiting with code zero; example checks determine success from their output.");
    exit(0);
}

type WavCapture = SharedSink<LazyWav>;

/// The WAV file `--audio-wav` asks for, at the rate the chip makes samples (its clock divided by the
/// 336 cycles of a sample period, rounded to a whole number of Hz).
/// The answer also says whether the file was made, so that it can be removed if the VM does not start.
fn open_audio_wav(args: &Args) -> Option<(WavCapture, bool)> {
    let path = args.audio_wav.as_ref()?;
    refuse_to_overwrite_an_input(args, "--audio-wav", path);
    let rate = sample_rate_hz(args.region);
    let (writer, created) = LazyWav::new(path, rate).unwrap_or_else(|error| {
        Args::command()
            .error(
                clap::error::ErrorKind::Io,
                format!("could not create {}: {error}", path.display()),
            )
            .exit()
    });
    Some((SharedSink(Rc::new(RefCell::new(writer))), created))
}

/// What tells one file from another however its path is spelled: a link, or the name in another
/// case on a filesystem that ignores it, leads to the same one. `None` if there is no file there.
#[cfg(unix)]
type Identity = (u64, u64);

#[cfg(unix)]
fn file_identity(path: &std::path::Path) -> Option<Identity> {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata(path)
        .ok()
        .map(|file| (file.dev(), file.ino()))
}

#[cfg(not(unix))]
type Identity = PathBuf;

#[cfg(not(unix))]
fn file_identity(path: &std::path::Path) -> Option<Identity> {
    std::fs::canonicalize(path).ok()
}

/// Stops an output from being a file the VM reads (the ROM, the cartridge, a preloaded segment or
/// the input script): writing it would destroy the input.
fn refuse_to_overwrite_an_input(args: &Args, option: &str, output: &std::path::Path) {
    let Some(identity) = file_identity(output) else {
        return; // It does not exist yet, so it is not one of the inputs.
    };
    let inputs = args
        .rom
        .iter()
        .chain(args.cartridge.iter())
        .chain(args.preload_segment.iter().map(|segment| &segment.file));
    #[cfg(feature = "video")]
    let inputs = inputs.chain(args.input_script.iter());
    for input in inputs {
        if file_identity(input).as_ref() == Some(&identity) {
            Args::command()
                .error(
                    clap::error::ErrorKind::ValueValidation,
                    format!(
                        "{option} {} is also an input file, which it would overwrite",
                        output.display()
                    ),
                )
                .exit();
        }
    }
}

/// Where writing to a path would put the data, for a file that need not exist yet: links followed,
/// then the directory's identity and the name, in one case of letters as a filesystem may take two
/// for the same name. `None` if the directory is not there.
fn destination(path: &std::path::Path) -> Option<(Identity, String)> {
    let mut path = path.to_path_buf();
    // As many links as a system follows before it gives up.
    for _ in 0..40 {
        let Ok(link) = std::fs::read_link(&path) else {
            break;
        };
        path = path
            .parent()
            .map_or_else(|| link.clone(), |dir| dir.join(&link));
    }
    let directory = match path.parent() {
        Some(directory) if !directory.as_os_str().is_empty() => directory,
        _ => std::path::Path::new("."),
    };
    let name = path.file_name()?.to_string_lossy().to_lowercase();
    Some((file_identity(directory)?, name))
}

/// The output, if any, that would write to the file at `path`.
fn output_that_is(args: &Args, path: &std::path::Path) -> Option<PathBuf> {
    let identity = file_identity(path);
    let target = destination(path);
    let same = |output: &std::path::Path| {
        output == path
            || (identity.is_some() && file_identity(output) == identity)
            || (target.is_some() && destination(output) == target)
    };
    let outputs = args
        .audio_wav
        .iter()
        .chain(args.register_dump_file.iter())
        .chain(args.dump_segment.iter().map(|segment| &segment.file))
        .chain(args.trace_dir.iter());
    #[cfg(feature = "video")]
    let outputs = outputs.chain(args.frame_dump.iter());
    if let Some(output) = outputs.into_iter().find(|output| same(output)) {
        return Some(output.clone());
    }

    // The files that are named as the run goes. The save file must not be one of those names, and
    // none that is there already may lead to it.
    let (directory, name) = target.as_ref()?;
    for (output_dir, prefix, extension) in generated_outputs(args) {
        let generated = |name: &str| {
            let name = name.to_lowercase();
            name.starts_with(prefix)
                && std::path::Path::new(&name)
                    .extension()
                    .is_some_and(|found| found == extension)
        };
        if generated(name) && file_identity(output_dir).as_ref() == Some(directory) {
            return Some(output_dir.join(name));
        }
        // A directory that cannot be listed is reported when the run comes to write into it.
        let link = std::fs::read_dir(output_dir)
            .into_iter()
            .flatten()
            .flatten()
            .find(|entry| generated(&entry.file_name().to_string_lossy()) && same(&entry.path()));
        if let Some(entry) = link {
            return Some(entry.path());
        }
    }
    None
}

/// The directories the run puts files of its own naming in, with how those names start and their
/// extension: `NNN.trace` and `frame-NNNNNN.ppm`.
fn generated_outputs(args: &Args) -> Vec<(&PathBuf, &'static str, &'static str)> {
    let traces = args.trace_dir.iter().map(|dir| (dir, "", "trace"));
    #[cfg(feature = "video")]
    let traces = traces.chain(args.frame_dump.iter().map(|dir| (dir, "frame-", "ppm")));
    traces.collect()
}

/// What the save RAM holds at switch on, if there is one. The file is also written at the end, so
/// it must be none of the files the VM reads or otherwise writes.
fn load_save(args: &Args) -> Option<SaveRam> {
    let save = args.cartridge_save.as_ref()?;
    refuse_to_overwrite_an_input(args, "--cartridge-save", &save.path);
    let fail = |message: String| -> ! {
        Args::command()
            .error(clap::error::ErrorKind::ValueValidation, message)
            .exit()
    };
    let check = || {
        if let Some(output) = output_that_is(args, &save.path) {
            fail(format!(
                "{} is the save file and cannot be another output as well",
                output.display()
            ));
        }
    };
    check();
    // A path through a directory that the run has yet to make, such as `new/../game.sav`, cannot
    // be followed until it is there. So the directories are made now and the outputs looked at
    // again. One that cannot be made is reported when the run comes to use it.
    for (directory, ..) in generated_outputs(args) {
        let _ = std::fs::create_dir_all(directory);
    }
    check();
    Some(SaveRam {
        address: save.address,
        contents: save.load().unwrap_or_else(|message| fail(message)),
    })
}

/// The file of a development cartridge, which is read and written as a save file is.
fn dev_cartridge_file(path: &std::path::Path) -> SaveFile {
    SaveFile {
        address: CARTRIDGE_ADDRESS,
        words: DEV_CARTRIDGE_WORDS,
        path: path.into(),
    }
}

/// What the development cartridge holds at switch on. The file is also written at the end, so it
/// must be none of the files the VM reads or otherwise writes.
fn load_dev_cartridge(args: &Args, path: &std::path::Path) -> Vec<u8> {
    refuse_to_overwrite_an_input(args, "--dev-cartridge", path);
    let fail = |message: String| -> ! {
        Args::command()
            .error(clap::error::ErrorKind::ValueValidation, message)
            .exit()
    };
    if let Some(output) = output_that_is(args, path) {
        fail(format!(
            "{} is the development cartridge and cannot be another output as well",
            output.display()
        ));
    }
    if path.exists() {
        return dev_cartridge_file(path)
            .load()
            .unwrap_or_else(|message| fail(message));
    }
    let Some(initial) = &args.cartridge else {
        fail(format!(
            "{} does not exist: give --cartridge for what the new cartridge holds",
            path.display()
        ));
    };
    let mut contents = read_image(initial);
    if contents.len() > DEV_CARTRIDGE_WORDS as usize * 2 {
        fail(format!(
            "{} is larger than a development cartridge",
            initial.display()
        ));
    }
    contents.resize(DEV_CARTRIDGE_WORDS as usize * 2, 0);
    contents
}

/// The frontend `--headless-video` runs with.
#[cfg(feature = "video")]
fn capture_frontend(args: &Args) -> CaptureFrontend {
    let fail = |message: String| -> ! {
        Args::command()
            .error(clap::error::ErrorKind::Io, message)
            .exit()
    };
    let script = args.input_script.as_ref().map_or_else(Vec::new, |path| {
        std::fs::read_to_string(path)
            .map_err(|e| e.to_string())
            .and_then(|text| parse_input_script(&text))
            .unwrap_or_else(|e| fail(format!("{}: {e}", path.display())))
    });
    if let Some(dir) = &args.frame_dump {
        if let Err(e) = std::fs::create_dir_all(dir) {
            fail(format!("{}: {e}", dir.display()));
        }
        // Only a picture that is there already can be one of the inputs, by any spelling.
        for entry in std::fs::read_dir(dir)
            .unwrap_or_else(|e| fail(format!("{}: {e}", dir.display())))
            .flatten()
        {
            let name = entry.file_name();
            // In any case of letters, as a filesystem may take them for the same name.
            let name = name.to_string_lossy().to_ascii_lowercase();
            let is_picture = name.starts_with("frame-")
                && std::path::Path::new(&name)
                    .extension()
                    .is_some_and(|extension| extension == "ppm");
            if is_picture {
                refuse_to_overwrite_an_input(args, "--frame-dump", &entry.path());
            }
        }
    }
    let mut capture = CaptureFrontend::default();
    capture.script = script;
    capture.frames = args.frames;
    capture.dump = args.frame_dump.clone().map(|dir| (dir, args.frame_every));
    capture
}

/// The host of `--headless-video`, with what the script holds in its first frame already in port 1:
/// input is only polled at the end of a frame.
#[cfg(feature = "video")]
fn headless_host(args: &Args, pads: [SharedPad; 2]) -> PadBridge {
    let capture = capture_frontend(args);
    pads[0].set(Some(capture.held()));
    PadBridge::new(Box::new(capture), pads)
}

// TODO: Consider making a generic VM setup function that isn't coupled to command line args
// category=Refactoring
// Maybe make a public version of this that isn't coupled to command line argument parsing
#[must_use]
fn setup_vm(args: &Args) -> (Vm, Option<WavCapture>, Vec<Unwritten>) {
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
    let (wav, serial_output) = map_sircle(args, &mut bus_peripheral);

    (
        Vm {
            bus_peripheral: RefCell::new(bus_peripheral),
        },
        wav,
        serial_output,
    )
}

/// The image whose debug info (`<image>.dbg`) the debugger uses: the cartridge, or the ROM if it
/// boots from that alone.
fn debug_image_path(args: &Args) -> Result<PathBuf, String> {
    args.cartridge
        .clone()
        .or_else(|| args.rom.clone())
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

/// How long the run waits at its end for serial output to be read.
const SERIAL_OUTPUT_WAIT: Duration = Duration::from_secs(2);

/// The far ends for channels A and B, and what each has still to write when the run ends.
type SerialEnds = ([Option<Box<dyn Endpoint>>; 2], Vec<Unwritten>);

/// The far ends the command line asks for.
fn open_serial(args: &Args) -> Result<SerialEnds, String> {
    let ends = [&args.serial_a, &args.serial_b];
    let stdio = ends
        .iter()
        .filter(|end| **end == &Some(SerialArg::Stdio))
        .count();
    if stdio > 1 {
        return Err("only one serial channel can be on stdio".into());
    }
    let mut opened: [Option<Box<dyn Endpoint>>; 2] = Default::default();
    let mut unwritten = Vec::new();
    for (slot, end) in opened.iter_mut().zip(ends) {
        let mut stdio = |stdio: Stdio| -> Box<dyn Endpoint> {
            unwritten.push(stdio.unwritten());
            Box::new(stdio)
        };
        *slot = match end {
            None => None,
            Some(SerialArg::Stdio) if args.preload_stdin => Some(stdio(Stdio::preloaded())),
            Some(SerialArg::Stdio) => Some(stdio(Stdio::new())),
            Some(SerialArg::Loopback) => Some(Box::new(Loopback)),
            Some(SerialArg::Listen(port)) => Some(open_tcp(Tcp::listen(*port), &mut unwritten)?),
            Some(SerialArg::Connect(address)) => {
                Some(open_tcp(Tcp::connect(address.as_str()), &mut unwritten)?)
            }
        };
    }
    Ok((opened, unwritten))
}

fn open_tcp(
    tcp: std::io::Result<Tcp>,
    unwritten: &mut Vec<Unwritten>,
) -> Result<Box<dyn Endpoint>, String> {
    let tcp = tcp.map_err(|error| format!("could not open a serial connection: {error}"))?;
    unwritten.push(tcp.unwritten());
    Ok(Box::new(tcp))
}

/// SIRCLE's address map (see `sircle_machine`), with what the command line asks for in it.
fn map_sircle(
    args: &Args,
    bus_peripheral: &mut BusPeripheral,
) -> (Option<WavCapture>, Vec<Unwritten>) {
    let region = args.region;
    // Each port has a pad whose switches the host sets; an unset one is an empty port.
    let pads: [SharedPad; 2] = Default::default();
    pads[0].set(args.pad1);
    pads[1].set(args.pad2);
    let (serial, serial_output) = open_serial(args).unwrap_or_else(|message| {
        Args::command()
            .error(clap::error::ErrorKind::InvalidValue, message)
            .exit()
    });
    // Without the window there is nothing to add afterwards, and no second user of the pads.
    #[cfg_attr(not(feature = "video"), allow(unused_mut, clippy::redundant_clone))]
    let mut chips = Chips {
        region,
        pads: pads.clone(),
        serial,
        ..Chips::default()
    };

    #[cfg(feature = "video")]
    if args.enable_video {
        let window = frontend_desktop::WindowFrontend::open(
            "SIRC - Video Device",
            WIDTH_PIXELS as usize,
            HEIGHT_PIXELS as usize,
        )
        .expect("the window could not be opened");
        chips.video = Some(Box::new(PadBridge::new(Box::new(window), pads.clone())));
    }
    #[cfg(feature = "video")]
    if args.headless_video {
        chips.video = Some(Box::new(headless_host(args, pads)));
    }

    // Extra RAM is all that a machine needs to say whether the file options fit its RAM.
    let ram = Sircle {
        extra_ram: args
            .segment
            .iter()
            .map(|segment| ExtraRam {
                label: segment.label.clone(),
                address: segment.offset,
                size: segment.length,
                writable: segment.writeable,
            })
            .collect(),
        ..Sircle::default()
    };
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
        if let Err(message) = ram.check_ram_file(label, bytes) {
            Args::command()
                .error(clap::error::ErrorKind::InvalidValue, message)
                .exit();
        }
    }
    let extra_ram = ram.extra_ram;

    let save_ram = load_save(args);

    // The WAV file is made only now that the options have been checked, so that a command line that
    // is refused does not leave an empty file behind.
    let opened = open_audio_wav(args);
    let wav = opened.as_ref().map(|(wav, _)| wav.clone());
    if args.enable_audio {
        let mut sinks: Vec<Box<dyn AudioSink>> = Vec::new();
        if let Some(wav) = &wav {
            sinks.push(Box::new(wav.clone()));
        }
        #[cfg(feature = "video")]
        if args.play_audio {
            match frontend_desktop::audio::LiveAudio::open(sample_rate_hz(region)) {
                Ok(live) => sinks.push(Box::new(live)),
                Err(error) => Args::command()
                    .error(clap::error::ErrorKind::Io, error.to_string())
                    .exit(),
            }
        }
        chips.audio = if sinks.is_empty() {
            Audio::Unheard
        } else {
            Audio::Into(Box::new(Tee(sinks)))
        };
    }

    let mut machine = Sircle {
        rom: args.rom.as_ref().map(read_image),
        cartridge: args.dev_cartridge.as_ref().map_or_else(
            || args.cartridge.as_ref().map(read_image),
            |path| Some(load_dev_cartridge(args, path)),
        ),
        dev_cartridge: args.dev_cartridge.as_ref().map(|_| DevCartridge {
            write_protected: args.write_protect,
        }),
        save_ram,
        extra_ram,
        ..Sircle::with_chips(chips)
    };
    if args.dev_devices {
        machine.debug = Some(Box::new(new_debug_device()));
    }
    if let Err(message) = machine.map_onto(bus_peripheral) {
        // Only a file that was not there before is taken away again: one that was is untouched.
        if let (Some(path), Some((_, true))) = (args.audio_wav.as_ref(), opened.as_ref()) {
            let _ = std::fs::remove_file(path);
        }
        Args::command()
            .error(clap::error::ErrorKind::InvalidValue, message)
            .exit();
    }
    for (file, bytes) in &preloads {
        bus_peripheral.load_binary_data_into_segment(&file.label, bytes);
    }
    (wav, serial_output)
}

#[cfg(test)]
mod hardware_tests {
    use super::*;

    fn parse(selection: &[&str]) -> Args {
        Args::try_parse_from(
            ["sirc-vm", "--cartridge", "unused.bin"]
                .into_iter()
                .chain(selection.iter().copied()),
        )
        .unwrap()
    }

    #[test]
    fn the_machine_takes_a_cartridge_and_a_rom() {
        let args = Args::try_parse_from([
            "sirc-vm",
            "--cartridge",
            "game.bin",
            "--rom",
            "rom.bin",
            "--dev-devices",
        ])
        .unwrap();
        assert_eq!(args.cartridge, Some(PathBuf::from("game.bin")));
        assert_eq!(args.rom, Some(PathBuf::from("rom.bin")));
        assert!(args.dev_devices);
    }

    #[test]
    fn the_old_program_file_option_is_gone_not_an_alias() {
        // An image linked for the old map would boot wrongly in the new one, so it must be an error.
        let error = Args::try_parse_from(["sirc-vm", "--program-file", "game.bin"])
            .unwrap_err()
            .to_string();
        assert!(error.contains("--program-file"), "{error}");
    }

    #[cfg(feature = "video")]
    #[test]
    fn port_1_holds_the_first_frames_switches_before_the_first_clock() {
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("input.txt");
        std::fs::write(&script, "0 880\n1 000\n").unwrap();
        let args = parse(&[
            "--headless-video",
            "--input-script",
            script.to_str().unwrap(),
        ]);
        let pads: [SharedPad; 2] = Default::default();
        let _host = headless_host(&args, pads.clone());
        assert_eq!(pads[0].get(), Some(PadButtons(0x880)));
        assert_eq!(pads[1].get(), None);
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
            path(&["--cartridge", "c.bin", "--rom", "r.bin"]),
            Ok(PathBuf::from("c.bin"))
        );
        assert_eq!(path(&["--rom", "r.bin"]), Ok(PathBuf::from("r.bin")));
        assert!(path(&[]).is_err());
    }

    #[test]
    fn segments_can_be_loaded_from_and_dumped_to_files() {
        let args = Args::try_parse_from([
            "sirc-vm",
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

    #[cfg(feature = "video")]
    #[test]
    fn playing_live_needs_the_sound_chip_and_the_window() {
        assert!(Args::try_parse_from(["sirc-vm", "--play-audio"]).is_err());
        assert!(Args::try_parse_from(["sirc-vm", "--enable-audio", "--play-audio"]).is_err());
        assert!(Args::try_parse_from(["sirc-vm", "--enable-video", "--play-audio"]).is_err());
        assert!(Args::try_parse_from([
            "sirc-vm",
            "--enable-audio",
            "--enable-video",
            "--play-audio"
        ])
        .is_ok());
    }

    #[test]
    fn a_serial_end_is_one_of_four_forms() {
        for (text, end) in [
            ("stdio", SerialArg::Stdio),
            ("loopback", SerialArg::Loopback),
            ("tcp:1234", SerialArg::Listen(1234)),
            (
                "tcp-connect:localhost:1234",
                SerialArg::Connect("localhost:1234".into()),
            ),
        ] {
            assert_eq!(serial_parser(text), Ok(end));
        }
        for bad in ["", "tcp", "tcp:", "tcp:70000", "tcp-connect:host", "pty"] {
            assert!(serial_parser(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn standard_input_has_one_reader() {
        let both = parse(&["--serial-a", "stdio", "--serial-b", "stdio"]);
        assert!(open_serial(&both).is_err());
    }

    #[test]
    fn a_wav_capture_needs_the_sound_chip() {
        assert!(Args::try_parse_from(["sirc-vm", "--audio-wav", "out.wav"]).is_err());
        let args =
            Args::try_parse_from(["sirc-vm", "--enable-audio", "--audio-wav", "out.wav"]).unwrap();
        assert_eq!(args.audio_wav, Some(PathBuf::from("out.wav")));
    }

    #[test]
    fn a_segment_is_a_label_an_address_and_a_length_and_cannot_map_a_file() {
        let args = Args::try_parse_from(["sirc-vm", "--segment", "scratch:00E20000:FFFF"]).unwrap();
        assert_eq!(args.segment[0].label, "scratch");
        assert_eq!(args.segment[0].offset, 0x00E2_0000);
        assert_eq!(args.segment[0].length, 0xFFFF);
        let error = Args::try_parse_from(["sirc-vm", "--segment", "file:00F00000:FFFF:./mem.bin"])
            .unwrap_err()
            .to_string();
        assert!(error.contains("--preload-segment"), "{error}");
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
                "--cartridge",
                "unused.bin",
                "--optional-coprocessors",
                selection,
            ])
            .unwrap_err();
            assert!(error.to_string().contains("unknown optional coprocessor"));
        }
    }
}
