//! What the host can put at the other end of a serial line: the process's standard input and output,
//! a TCP connection, or the line's own transmitter.
//!
//! A channel asks for a character only while it asserts request to send, so the standard input and
//! TCP ends hold what they have until the program is ready. Nothing here blocks the simulation
//! once it is running: output is written by threads of its own, and [`Unwritten`] waits for them.

use std::collections::VecDeque;
use std::io::{self, ErrorKind, Read};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream, ToSocketAddrs};
use std::sync::mpsc::{self, Receiver};
use std::thread;

use log::{info, warn};

use crate::serial::{Character, Endpoint};

mod writer;

pub use writer::Unwritten;
use writer::Writer;

/// A wire from the channel's transmit pin to its own receive pin.
#[derive(Debug, Default)]
pub struct Loopback;

impl Endpoint for Loopback {
    fn next_character(&mut self) -> Option<Character> {
        None
    }

    fn sent(&mut self, byte: u8) -> Option<Character> {
        Some(Character::new(byte))
    }
}

/// The process's standard input and output.
#[derive(Debug)]
pub struct Stdio {
    input: Receiver<Vec<u8>>,
    waiting: VecDeque<u8>,
    output: Writer,
    unwritten: Unwritten,
}

/// Hands over `reader` a line at a time until it ends.
fn read_lines(mut reader: impl io::BufRead, send: &mpsc::Sender<Vec<u8>>) {
    loop {
        let mut line = Vec::new();
        match reader.read_until(b'\n', &mut line) {
            Ok(0) => break,
            Ok(_) => {
                if send.send(line).is_err() {
                    break;
                }
            }
            Err(error) => {
                warn!("Could not read the serial input: {error}");
                break;
            }
        }
    }
}

impl Stdio {
    /// Reads standard input as it arrives, on a background thread.
    #[must_use]
    pub fn new() -> Self {
        let (send, input) = mpsc::channel();
        thread::spawn(move || read_lines(io::stdin().lock(), &send));
        Self::from_channel(input)
    }

    /// Reads all of standard input before returning, so that a run is repeatable. Blocks until the
    /// input ends.
    #[must_use]
    pub fn preloaded() -> Self {
        let (send, input) = mpsc::channel();
        read_lines(io::stdin().lock(), &send);
        Self::from_channel(input)
    }

    fn from_channel(input: Receiver<Vec<u8>>) -> Self {
        let unwritten = Unwritten::default();
        Self {
            input,
            waiting: VecDeque::new(),
            output: Writer::new(io::stdout(), unwritten.clone()),
            unwritten,
        }
    }

    /// What has been sent and is still to be written to standard output.
    #[must_use]
    pub fn unwritten(&self) -> Unwritten {
        self.unwritten.clone()
    }
}

impl Default for Stdio {
    fn default() -> Self {
        Self::new()
    }
}

impl Endpoint for Stdio {
    fn next_character(&mut self) -> Option<Character> {
        if self.waiting.is_empty() {
            if let Ok(line) = self.input.try_recv() {
                self.waiting.extend(line);
            }
        }
        self.waiting.pop_front().map(Character::new)
    }

    fn sent(&mut self, byte: u8) -> Option<Character> {
        self.output.write(byte);
        None
    }
}

/// A TCP connection, made or listened for. The bytes on it are the characters on the line.
#[derive(Debug)]
pub struct Tcp {
    /// Kept to take another connection when one ends. `None` for a connection made to elsewhere.
    listener: Option<TcpListener>,
    connection: Option<Connection>,
    unwritten: Unwritten,
}

#[derive(Debug)]
struct Connection {
    stream: TcpStream,
    output: Writer,
    /// The other end has finished sending. It may still be reading.
    read_ended: bool,
}

impl Connection {
    fn new(stream: TcpStream, unwritten: &Unwritten) -> io::Result<Self> {
        stream.set_nonblocking(true)?;
        // Characters are sent one at a time and should not wait for each other.
        stream.set_nodelay(true)?;
        let output = Writer::new(stream.try_clone()?, unwritten.clone());
        Ok(Self {
            stream,
            output,
            read_ended: false,
        })
    }
}

impl Tcp {
    /// Listens on `port` of the loopback interface, so only this computer can connect. Port 0 takes
    /// any free one. One connection is served at a time; what is sent while there is none is lost,
    /// as with no cable. A client that has only finished sending is served until another connects.
    pub fn listen(port: u16) -> io::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port))?;
        listener.set_nonblocking(true)?;
        info!("Serial channel listening on {}", listener.local_addr()?);
        Ok(Self {
            listener: Some(listener),
            connection: None,
            unwritten: Unwritten::default(),
        })
    }

    /// Connects to `address`, such as another simulator that is listening.
    pub fn connect(address: impl ToSocketAddrs) -> io::Result<Self> {
        let unwritten = Unwritten::default();
        let connection = Connection::new(TcpStream::connect(address)?, &unwritten)?;
        Ok(Self {
            listener: None,
            connection: Some(connection),
            unwritten,
        })
    }

    /// The address being listened on.
    #[must_use]
    pub fn local_address(&self) -> Option<SocketAddr> {
        self.listener.as_ref()?.local_addr().ok()
    }

    /// What has been sent and is still to be written to a connection.
    #[must_use]
    pub fn unwritten(&self) -> Unwritten {
        self.unwritten.clone()
    }

    fn accept(&mut self) {
        if self
            .connection
            .as_ref()
            .is_some_and(|connection| connection.output.failed())
        {
            self.connection = None;
        }
        if self
            .connection
            .as_ref()
            .is_some_and(|connection| !connection.read_ended)
        {
            return;
        }
        let Some(listener) = &self.listener else {
            return;
        };
        match listener.accept() {
            Ok((stream, _)) => match Connection::new(stream, &self.unwritten) {
                Ok(connection) => self.connection = Some(connection),
                Err(error) => warn!("Could not use a serial connection: {error}"),
            },
            Err(error) if error.kind() == ErrorKind::WouldBlock => {}
            Err(error) => warn!("Could not take a serial connection: {error}"),
        }
    }
}

impl Endpoint for Tcp {
    fn next_character(&mut self) -> Option<Character> {
        self.accept();
        let connection = self.connection.as_mut()?;
        if connection.read_ended {
            return None;
        }
        // One byte at a time: what has not been asked for stays with the sender.
        let mut byte = [0];
        match connection.stream.read(&mut byte) {
            Ok(0) => {
                connection.read_ended = true;
                None
            }
            Ok(_) => Some(Character::new(byte[0])),
            Err(error) if error.kind() == ErrorKind::WouldBlock => None,
            Err(_) => {
                self.connection = None;
                None
            }
        }
    }

    fn sent(&mut self, byte: u8) -> Option<Character> {
        self.accept();
        if let Some(connection) = &self.connection {
            connection.output.write(byte);
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write;
    use std::net::Shutdown;
    use std::time::{Duration, Instant};

    use super::*;

    /// Asks until there is a character, as the channel does.
    fn receive(endpoint: &mut Tcp) -> u8 {
        let started = Instant::now();
        loop {
            if let Some(character) = endpoint.next_character() {
                return character.byte;
            }
            assert!(started.elapsed() < Duration::from_secs(5), "nothing came");
            thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn standard_input_arrives_a_character_at_a_time() {
        let (send, input) = mpsc::channel();
        read_lines(&b"hi\nx"[..], &send);
        let mut stdio = Stdio::from_channel(input);
        let read: Vec<u8> = std::iter::from_fn(|| stdio.next_character())
            .map(|character| character.byte)
            .collect();
        assert_eq!(read, b"hi\nx");
    }

    #[test]
    fn a_loopback_returns_what_is_sent() {
        assert_eq!(Loopback.sent(7), Some(Character::new(7)));
        assert_eq!(Loopback.next_character(), None);
    }

    #[test]
    fn a_client_that_has_finished_sending_is_still_sent_to() {
        let mut listening = Tcp::listen(0).unwrap();
        let mut client = TcpStream::connect(listening.local_address().unwrap()).unwrap();
        client.write_all(b"a").unwrap();
        client.shutdown(Shutdown::Write).unwrap();
        assert_eq!(receive(&mut listening), b'a');
        let started = Instant::now();
        while !listening.connection.as_ref().unwrap().read_ended {
            assert_eq!(listening.next_character(), None);
            assert!(started.elapsed() < Duration::from_secs(5), "no end");
            thread::sleep(Duration::from_millis(1));
        }
        listening.sent(b'b');
        let mut reply = [0];
        client.read_exact(&mut reply).unwrap();
        assert_eq!(&reply, b"b");
    }

    #[test]
    fn what_a_slow_reader_has_not_taken_goes_out_with_no_further_calls() {
        let mut listening = Tcp::listen(0).unwrap();
        let mut client = TcpStream::connect(listening.local_address().unwrap()).unwrap();
        let sent: Vec<u8> = (0..=u8::MAX).cycle().take(0x1_0000).collect();
        for &byte in &sent {
            listening.sent(byte);
        }
        let mut read = vec![0; sent.len()];
        client.read_exact(&mut read).unwrap();
        assert!(read == sent);
        assert!(listening.unwritten().wait(Duration::from_secs(5)));
    }

    #[test]
    fn two_ends_of_a_connection_hear_each_other() {
        let mut listening = Tcp::listen(0).unwrap();
        let mut connected = Tcp::connect(listening.local_address().unwrap()).unwrap();
        connected.sent(b'a');
        assert_eq!(receive(&mut listening), b'a');
        listening.sent(b'b');
        assert_eq!(receive(&mut connected), b'b');
    }

    #[test]
    fn a_new_connection_is_taken_after_one_ends() {
        let mut listening = Tcp::listen(0).unwrap();
        let address = listening.local_address().unwrap();
        for byte in [1, 2] {
            let mut client = TcpStream::connect(address).unwrap();
            client.write_all(&[byte]).unwrap();
            assert_eq!(receive(&mut listening), byte);
            drop(client);
        }
    }
}
