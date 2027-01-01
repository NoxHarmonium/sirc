#![warn(clippy::all, clippy::pedantic, clippy::nursery)]
#![deny(warnings)]

use std::fs::{read, remove_file, write, OpenOptions};
use std::io::{self, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::process::exit;
use std::thread::sleep;
use std::time::{Duration, Instant};

use clap::Parser;
use toolchain::data::loader::{Monitor, Program};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// The SIRC Load and Edit Tool: loads a program into a console through the system ROM's monitor.
///
/// A copy of what was sent is kept beside the program, with `.sent` added, and the next load over
/// the same line to the same address sends only the words that differ from it.
#[derive(Parser, Debug)]
#[clap(author, version)]
struct Args {
    /// A linked cartridge image
    #[clap(value_parser, value_name = "FILE")]
    program: PathBuf,

    /// The serial line: a device, set beforehand to the monitor's speed, or tcp:PORT
    #[clap(short, long, default_value = "tcp:4000")]
    port: String,

    /// The word address the program was linked to
    #[clap(short, long, default_value_t = 0x50_0000)]
    segment_offset: u32,

    /// Send the whole program, whatever was sent before
    #[clap(short, long)]
    all: bool,

    /// Check that the console holds the whole program, including the words that were not sent
    #[clap(short, long)]
    verify: bool,

    /// Run the program once it is loaded
    #[clap(short, long)]
    run: bool,
}

fn connect(port: &str) -> io::Result<Monitor> {
    let Some(number) = port.strip_prefix("tcp:") else {
        let line = OpenOptions::new().read(true).write(true).open(port)?;
        return Ok(Monitor::new(line.try_clone()?, line));
    };
    let number: u16 = number
        .parse()
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "not a port number"))?;
    let deadline = Instant::now() + CONNECT_TIMEOUT;
    loop {
        match TcpStream::connect(("127.0.0.1", number)) {
            Ok(stream) => return Ok(Monitor::new(stream.try_clone()?, stream)),
            Err(error) if Instant::now() > deadline => return Err(error),
            Err(_) => sleep(Duration::from_millis(100)),
        }
    }
}

fn load(args: &Args) -> io::Result<()> {
    let image = read(&args.program)?;
    let program = Program::new(&image, args.segment_offset)?;
    let mut copy = args.program.clone().into_os_string();
    copy.push(".sent");
    let copy = PathBuf::from(copy);
    // The copy begins with where it went: sent anywhere else, it says nothing
    let destination = format!("{} {}\n", args.port, args.segment_offset).into_bytes();
    let sent = if args.all { None } else { read(&copy).ok() };
    let sent = sent
        .as_deref()
        .and_then(|sent| sent.strip_prefix(destination.as_slice()));
    let changes = program.changes(sent);
    let total: usize = changes.iter().map(std::ops::Range::len).sum();

    let mut monitor = connect(&args.port)
        .map_err(|error| io::Error::new(error.kind(), format!("{}: {error}", args.port)))?;
    // Until the load ends, there is no telling what the console holds
    match remove_file(&copy) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
        _ => {}
    }
    // A program that is to be checked is not started until it has been
    monitor.load(&program, &changes, args.run && !args.verify, |done| {
        print!("\r{done} of {total} bytes");
        // Only the count is lost if this fails
        let _ = io::stdout().flush();
    })?;
    write(&copy, [destination, image.clone()].concat())?;

    if total == 0 {
        println!("nothing has changed since the last load");
    } else {
        println!("\nloaded; the program starts at 0x{:06X}", program.entry());
    }
    if args.verify {
        let differing = monitor.verify(&program)?;
        if !differing.is_empty() {
            let blocks: Vec<String> = differing
                .iter()
                .map(|block| format!("0x{:06X} to 0x{:06X}", block.start, block.end - 1))
                .collect();
            return Err(io::Error::other(format!(
                "the console differs from the program in {}: patched at the monitor, or written \
                 by the program. Use --all to send it again",
                blocks.join(", ")
            )));
        }
        println!("verified");
        if args.run {
            monitor.run(program.entry())?;
        }
    }
    Ok(())
}

fn main() {
    if let Err(error) = load(&Args::parse()) {
        eprintln!("error: {error}");
        exit(1);
    }
}
