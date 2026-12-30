//! The TCP end of the line, which a simulator connects to with `--serial-b tcp-connect:HOST:PORT`.

use std::io::{self, ErrorKind, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::time::{Duration, Instant};

use log::{info, warn};

use crate::line::{Line, Service};
use crate::link::Faults;
use crate::modem::Settings;

/// How often timeouts are looked at while nothing arrives.
const TICK: Duration = Duration::from_millis(10);

/// Serves one connection after another, as one telephone line does, until accepting fails.
pub fn serve(
    listener: &TcpListener,
    settings: &Settings,
    faults: Faults,
    service: &mut dyn Service,
) -> io::Result<()> {
    loop {
        let (stream, peer) = listener.accept()?;
        info!("{peer} plugged into the modem");
        let line = Line::new(settings.clone(), faults);
        if let Err(error) = run(stream, line, service) {
            warn!("The connection from {peer} failed: {error}");
        }
        info!("{peer} unplugged");
    }
}

fn run(mut stream: TcpStream, mut line: Line, service: &mut dyn Service) -> io::Result<()> {
    stream.set_read_timeout(Some(TICK))?;
    stream.set_nodelay(true)?;
    let started = Instant::now();
    let mut buffer = [0; 256];
    loop {
        let count = match stream.read(&mut buffer) {
            Ok(0) => return Ok(()),
            Ok(count) => count,
            Err(error)
                if matches!(
                    error.kind(),
                    ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted
                ) =>
            {
                0
            }
            Err(error) => return Err(error),
        };
        let now = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        let output = line.run(&buffer[..count], now, service);
        stream.write_all(&output)?;
    }
}
