#![warn(clippy::all, clippy::pedantic, clippy::nursery)]
#![deny(warnings)]

use std::net::{Ipv4Addr, SocketAddr, TcpListener};
use std::process::ExitCode;

use clap::Parser;
use log::error;
use sircnet::line::Service;
use sircnet::link::{Faults, Message};
use sircnet::modem::Settings;

/// The SIRCNET service emulator: a modem, and the dead service behind it, on a TCP port.
///
/// Start it, then run the console with `--serial-b tcp-connect:127.0.0.1:1994`.
#[derive(Debug, Parser)]
struct Args {
    /// Where to listen. By default only this computer can connect.
    #[arg(long, default_value_t = SocketAddr::from((Ipv4Addr::LOCALHOST, 1994)))]
    listen: SocketAddr,
    /// The number that answers
    #[arg(long, default_value = "555-0142")]
    number: String,
    /// Time spent dialling before the answer
    #[arg(long, default_value_t = 4000)]
    dial_delay_ms: u64,
    /// Answer every call with BUSY
    #[arg(long)]
    busy: bool,
    /// Answer every call with NO DIALTONE
    #[arg(long, conflicts_with = "busy")]
    no_dialtone: bool,
    /// Damage every Nth data packet in each direction
    #[arg(long)]
    corrupt_every: Option<u32>,
    /// Drop the call once, after sending this many data packets
    #[arg(long)]
    drop_after: Option<u32>,
    /// Say more (repeat for yet more)
    #[arg(short, long, action = clap::ArgAction::Count)]
    verbose: u8,
}

/// Stands in until the service itself is written: it answers `BYE` and refuses the rest.
struct Unstaffed;

impl Service for Unstaffed {
    fn new_call(&mut self) {}

    fn answer(&mut self, request: &Message) -> (Message, bool) {
        let bye = request.kind == 0x08;
        let (kind, body) = if bye {
            (0x47, Vec::new())
        } else {
            (0x42, vec![request.kind, 7, 0, 0])
        };
        (Message { kind, body }, bye)
    }
}

fn main() -> ExitCode {
    let args = Args::parse();
    stderrlog::new()
        .module("sircnet")
        .verbosity(usize::from(args.verbose) + 2)
        .init()
        .expect("the logger is set up once");
    let settings = Settings {
        number: args.number,
        dial_delay_ms: args.dial_delay_ms,
        refusal: if args.busy {
            Some("BUSY")
        } else if args.no_dialtone {
            Some("NO DIALTONE")
        } else {
            None
        },
    };
    let faults = Faults {
        corrupt_every: args.corrupt_every,
        drop_after: args.drop_after,
    };
    let served = TcpListener::bind(args.listen).and_then(|listener| {
        // Port 0 takes any free port, so whoever started this is told which.
        println!("Listening on {}", listener.local_addr()?);
        sircnet::server::serve(&listener, &settings, faults, &mut Unstaffed)
    });
    match served {
        Ok(()) => ExitCode::SUCCESS,
        Err(failure) => {
            error!("Cannot serve on {}: {failure}", args.listen);
            ExitCode::FAILURE
        }
    }
}
