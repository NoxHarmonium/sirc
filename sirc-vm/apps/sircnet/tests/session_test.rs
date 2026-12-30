//! Calls to the running program over TCP, as a console makes them. Every wait has a limit, so a
//! fault here fails the test and cannot hang it.

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use sircnet::message::{Reader, Writer};
use sircnet::packet::{Packet, Parser, Received, ACK, MAX_PAYLOAD, MORE, NAK, SOH, SYN};
use sircnet::service::{
    BYE, GOODBYE, HELLO, ITEMS, LIST, NEWTOPIC, POSTS, PROFILE, READ, RESULT, TEXT, WELCOME,
};

const PATIENCE: Duration = Duration::from_secs(10);
const NO_CARRIER: &[u8] = b"\r\nNO CARRIER\r\n";

/// The program, stopped when dropped.
struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct Emulator {
    // Declared first, so that the program has stopped before its directory goes.
    _program: Running,
    address: SocketAddr,
    data: PathBuf,
    _directory: tempfile::TempDir,
}

impl Emulator {
    fn start(options: &[&str]) -> Self {
        let directory = tempfile::tempdir().expect("a directory can be made");
        let data = directory.path().join("data.txt");
        let mut program = Running(
            Command::new(env!("CARGO_BIN_EXE_sircnet"))
                .args(["--listen", "127.0.0.1:0", "--dial-delay-ms", "0", "--data"])
                .arg(&data)
                .args(options)
                .stdout(Stdio::piped())
                .spawn()
                .expect("the program starts"),
        );
        let stdout = program.0.stdout.take().expect("piped above");
        // Reading a pipe has no time limit, so it is left to a thread that can be given up on.
        let (send, banner) = mpsc::channel();
        std::thread::spawn(move || {
            let mut line = String::new();
            let read = BufReader::new(stdout).read_line(&mut line);
            let _ = send.send(read.map(|_| line));
        });
        let line = banner
            .recv_timeout(PATIENCE)
            .expect("it says where it listens in time")
            .expect("its output can be read");
        let address = line
            .trim()
            .strip_prefix("Listening on ")
            .and_then(|address| address.parse().ok())
            .unwrap_or_else(|| panic!("unexpected: {line}"));
        Self {
            _program: program,
            address,
            data,
            _directory: directory,
        }
    }

    fn kept(&self) -> String {
        fs::read_to_string(&self.data).expect("something has been kept")
    }
}

/// The cartridge's end of the line.
struct Console {
    stream: TcpStream,
    seq: u8,
}

impl Console {
    /// Plugs into the modem and turns echo off.
    fn plug_in(emulator: &Emulator) -> Self {
        let stream =
            TcpStream::connect_timeout(&emulator.address, PATIENCE).expect("it is listening");
        stream
            .set_read_timeout(Some(PATIENCE))
            .and_then(|()| stream.set_write_timeout(Some(PATIENCE)))
            .expect("a timeout can be set");
        let mut console = Self { stream, seq: 0 };
        console.write(b"ATE0\r");
        console.expect(b"ATE0\r\r\nOK\r\n");
        console
    }

    fn write(&mut self, bytes: &[u8]) {
        self.stream.write_all(bytes).expect("the line is open");
    }

    fn byte(&mut self) -> u8 {
        let mut byte = [0];
        self.stream
            .read_exact(&mut byte)
            .expect("something comes in time");
        byte[0]
    }

    fn expect(&mut self, wanted: &[u8]) {
        let got: Vec<u8> = wanted.iter().map(|_| self.byte()).collect();
        assert_eq!(
            String::from_utf8_lossy(&got),
            String::from_utf8_lossy(wanted)
        );
    }

    fn dial(&mut self) {
        self.write(b"ATDT555-7472\r");
        self.expect(b"\r\nCONNECT 2400\r\n");
        self.seq = 0;
    }

    /// The next packet, damaged or not.
    fn arrival(&mut self) -> Received {
        let deadline = Instant::now() + PATIENCE;
        let mut parser = Parser::default();
        loop {
            assert!(Instant::now() < deadline, "no packet came");
            if let Some(received) = parser.push(self.byte()) {
                return received;
            }
        }
    }

    /// The next packet, which must be a good one.
    fn packet(&mut self) -> Packet {
        match self.arrival() {
            Received::Packet(packet) => packet,
            Received::Damaged(seq) => panic!("packet {seq} is damaged"),
        }
    }

    fn control(&mut self, kind: u8, seq: u8) {
        let packet = Packet {
            kind,
            seq,
            payload: Vec::new(),
        };
        self.write(&packet.encode());
    }

    /// Sends a request of one packet, again if it is refused. Returns how often it was.
    fn send(&mut self, kind: u8, body: &[u8]) -> u32 {
        let bytes = Packet {
            kind,
            seq: self.seq,
            payload: body.to_vec(),
        }
        .encode();
        for refusals in 0..4 {
            self.write(&bytes);
            let answer = self.packet();
            assert_eq!(answer.seq, self.seq);
            if answer.kind == ACK {
                self.seq = self.seq.wrapping_add(1);
                return refusals;
            }
            assert_eq!(answer.kind, NAK);
        }
        panic!("the request never got through");
    }

    /// Takes a whole reply, acknowledging it.
    fn receive(&mut self) -> (u8, Vec<u8>) {
        let deadline = Instant::now() + PATIENCE;
        let mut body = Vec::new();
        let mut last = None;
        loop {
            assert!(Instant::now() < deadline, "the reply never ended");
            let packet = self.packet();
            self.control(ACK, packet.seq);
            if last == Some(packet.seq) {
                continue;
            }
            last = Some(packet.seq);
            body.extend(&packet.payload);
            if packet.kind & MORE == 0 {
                return (packet.kind, body);
            }
        }
    }

    fn ask(&mut self, kind: u8, body: &[u8]) -> (u8, Vec<u8>) {
        self.send(kind, body);
        self.receive()
    }

    fn log_in(&mut self) {
        let (kind, body) = self.ask(HELLO, &[1, 1, 0, 0x00, 0xBC, 0x61, 0x4E]);
        assert_eq!((kind, &body[1..3]), (WELCOME, &[0x07, 0xCA][..]));
        let mut profile = vec![3];
        profile.extend(b"Sam");
        profile.extend([0; 6]);
        assert_eq!(
            self.ask(PROFILE, &profile),
            (RESULT, vec![PROFILE, 0, 0, 0])
        );
    }

    /// Reads an announcement, found by its title in the list as the cartridge finds one.
    fn read_bulletin(&mut self) {
        let (kind, body) = self.ask(LIST, &[3, 0, 0, 0, 0, 20]);
        assert_eq!(kind, ITEMS);
        let id = listed(&body, "Welcome to SIRCNET").expect("the welcome is listed");
        let [high, low] = id.to_be_bytes();
        let (kind, body) = self.ask(READ, &[2, high, low, 0, 0, 64]);
        assert_eq!(kind, TEXT);
        assert!(body.ends_with(b"(Placeholder announcement.)"));
    }

    fn log_off(&mut self) {
        assert_eq!(self.ask(BYE, &[]), (GOODBYE, Vec::new()));
        self.expect(NO_CARRIER);
    }
}

/// The ID of the item of `ITEMS` with `title`.
fn listed(items: &[u8], title: &str) -> Option<u16> {
    let mut items = Reader::new(items);
    let _list = (items.u8()?, items.u16()?, items.u16()?, items.u16()?);
    for _ in 0..items.u8()? {
        let (id, _extra, name) = (items.u16()?, items.u16()?, items.string()?);
        if name == title {
            return Some(id);
        }
    }
    None
}

/// Long enough that the topic read back takes two packets, though posting it takes one.
const TITLE: &str = "A title of 24 characters";
const LINE: &str = "abcdefghijklmnopqrstuvwxyz0123";

/// A new topic on board 1.
fn new_topic() -> Vec<u8> {
    let mut body = Writer::default();
    body.u32(1);
    body.u16(1);
    body.string(TITLE);
    body.lines(&[LINE, LINE, LINE].map(str::to_string));
    body.0
}

/// The reply to a new topic that was kept, which is the first a caller starts.
fn posted() -> (u8, Vec<u8>) {
    (RESULT, vec![NEWTOPIC, 0, 0x03, 0xE8])
}

fn post(console: &mut Console) {
    assert_eq!(console.ask(NEWTOPIC, &new_topic()), posted());
    let (kind, body) = console.ask(READ, &[0, 0x03, 0xE8, 0, 0, 8]);
    assert_eq!(kind, POSTS);
    assert!(body.len() > MAX_PAYLOAD, "it came in one packet");
    assert!(body.ends_with(LINE.as_bytes()));
}

#[test]
fn dial_log_in_read_post_and_hang_up() {
    let emulator = Emulator::start(&[]);
    let mut console = Console::plug_in(&emulator);
    console.dial();
    console.log_in();
    console.read_bulletin();
    post(&mut console);
    console.log_off();
    // What was posted is in the file.
    assert!(emulator.kept().contains(LINE));
}

#[test]
fn the_console_can_escape_and_hang_up() {
    let emulator = Emulator::start(&[]);
    let mut console = Console::plug_in(&emulator);
    console.dial();
    console.log_in();
    std::thread::sleep(Duration::from_millis(1100));
    console.write(b"+++");
    console.expect(b"\r\nOK\r\n");
    console.write(b"ATH\r");
    console.expect(b"\r\nOK\r\n");
    console.dial();
    console.log_in();
}

#[test]
fn line_noise_is_refused_and_the_call_goes_on() {
    let emulator = Emulator::start(&[]);
    let mut console = Console::plug_in(&emulator);
    console.dial();
    console.write(b"~~ junk ~~");
    let mut damaged = Packet {
        kind: HELLO,
        seq: 0,
        payload: vec![1, 1, 0, 0, 0, 0, 1],
    }
    .encode();
    damaged[7] ^= 0x10;
    console.write(&damaged);
    let answer = console.packet();
    assert_eq!((answer.kind, answer.seq), (NAK, 0));
    // A packet that stops part way is given up after a second.
    console.write(&[SYN, SOH, HELLO, 0, 7, 1]);
    assert_eq!(console.packet().kind, NAK);
    console.log_in();

    // A reply that is refused comes again.
    console.send(LIST, &[0, 0, 0, 0, 0, 4]);
    let first = console.packet();
    console.control(NAK, first.seq);
    let again = console.packet();
    assert_eq!(first, again);
    console.control(ACK, again.seq);
    console.log_off();
}

#[test]
fn damaged_packets_both_ways_are_sent_again() {
    // The third data packet each way is damaged.
    let emulator = Emulator::start(&["--corrupt-every", "3"]);
    let mut console = Console::plug_in(&emulator);
    console.dial();
    let hello = [1, 1, 0, 0, 0, 0, 1];
    for _ in 0..2 {
        assert_eq!(console.send(HELLO, &hello), 0);
        assert_eq!(console.receive().0, WELCOME);
    }

    // The third request is refused once, and the third reply fails its CRC.
    assert_eq!(console.send(HELLO, &hello), 1);
    let Received::Damaged(seq) = console.arrival() else {
        panic!("the reply was not damaged");
    };
    console.control(NAK, seq);
    let again = console.packet();
    assert_eq!((again.kind, again.seq), (WELCOME, seq));
    console.control(ACK, seq);

    assert_eq!(console.send(HELLO, &hello), 0);
    assert_eq!(console.receive().0, WELCOME);
}

#[test]
fn a_dropped_call_can_be_redialled_without_posting_twice() {
    // The third packet the service sends is the reply to the post.
    let emulator = Emulator::start(&["--drop-after", "3"]);
    let mut console = Console::plug_in(&emulator);
    console.dial();
    console.log_in();
    console.send(NEWTOPIC, &new_topic());
    // It was kept, and the reply saying so is the last thing before the line goes.
    let reply = console.packet();
    assert_eq!((reply.kind, reply.payload), posted());
    console.expect(NO_CARRIER);
    let kept = emulator.kept();
    assert_eq!(kept.matches("topic ").count(), 1);
    // An acknowledgement that was already on its way must not spoil the redial.
    console.control(ACK, reply.seq);

    console.dial();
    console.log_in();
    post(&mut console);
    console.log_off();
    // Posting it again changed nothing.
    assert_eq!(emulator.kept(), kept);
}
