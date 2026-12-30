//! Calls to the running program over TCP, as a console makes them. Every wait has a limit, so a
//! fault here fails the test and cannot hang it.

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use sircnet::packet::{Packet, Parser, Received, ACK, MORE, NAK, SOH, SYN};
use sircnet::service::{
    BYE, GOODBYE, HELLO, ITEMS, LIST, NEWTOPIC, POSTS, PROFILE, READ, RESULT, TEXT, WELCOME,
};

const PATIENCE: Duration = Duration::from_secs(10);
const NO_CARRIER: &[u8] = b"\r\nNO CARRIER\r\n";

/// The program, stopped and its file removed when dropped.
struct Emulator {
    child: Child,
    address: String,
    data: PathBuf,
}

impl Emulator {
    fn start(name: &str, options: &[&str]) -> Self {
        let data = std::env::temp_dir().join(format!("sircnet-{name}-{}.txt", std::process::id()));
        let _ = fs::remove_file(&data);
        let mut child = Command::new(env!("CARGO_BIN_EXE_sircnet"))
            .args(["--listen", "127.0.0.1:0", "--dial-delay-ms", "0", "--data"])
            .arg(&data)
            .args(options)
            .stdout(Stdio::piped())
            .spawn()
            .expect("the program starts");
        let mut line = String::new();
        BufReader::new(child.stdout.take().expect("piped above"))
            .read_line(&mut line)
            .expect("it says where it listens");
        let address = line
            .trim()
            .strip_prefix("Listening on ")
            .unwrap_or_else(|| panic!("unexpected: {line}"))
            .to_string();
        Self {
            child,
            address,
            data,
        }
    }
}

impl Drop for Emulator {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = fs::remove_file(&self.data);
        let mut lock = self.data.clone().into_os_string();
        lock.push(".lock");
        let _ = fs::remove_file(lock);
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
        let stream = TcpStream::connect(&emulator.address).expect("it is listening");
        stream
            .set_read_timeout(Some(PATIENCE))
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
        self.write(b"ATDT555-0142\r");
        self.expect(b"\r\nCONNECT 2400\r\n");
        self.seq = 0;
    }

    /// The next good packet.
    fn packet(&mut self) -> Packet {
        let deadline = Instant::now() + PATIENCE;
        let mut parser = Parser::default();
        loop {
            assert!(Instant::now() < deadline, "no packet came");
            if let Some(Received::Packet(packet)) = parser.push(self.byte()) {
                return packet;
            }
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

    /// Sends a request of one packet, again if it is refused.
    fn send(&mut self, kind: u8, body: &[u8]) {
        let bytes = Packet {
            kind,
            seq: self.seq,
            payload: body.to_vec(),
        }
        .encode();
        for _ in 0..4 {
            self.write(&bytes);
            let answer = self.packet();
            assert_eq!(answer.seq, self.seq);
            if answer.kind == ACK {
                self.seq = self.seq.wrapping_add(1);
                return;
            }
            assert_eq!(answer.kind, NAK);
        }
        panic!("the request never got through");
    }

    /// Takes a whole reply, acknowledging it.
    fn receive(&mut self) -> (u8, Vec<u8>) {
        let mut body = Vec::new();
        let mut last = None;
        loop {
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

    fn read_bulletin(&mut self) {
        let (kind, body) = self.ask(LIST, &[3, 0, 0, 0, 0, 20]);
        assert_eq!((kind, body[0]), (ITEMS, 3));
        let (kind, body) = self.ask(READ, &[2, 0, 1, 0, 0, 64]);
        assert_eq!(kind, TEXT);
        assert!(body.ends_with(b"(Placeholder announcement.)"));
    }

    fn log_off(&mut self) {
        assert_eq!(self.ask(BYE, &[]), (GOODBYE, Vec::new()));
        self.expect(NO_CARRIER);
    }
}

/// A new topic on board 1, long enough to need its own lines in the reply.
fn new_topic() -> Vec<u8> {
    let mut body = vec![0, 0, 0, 1, 0, 1, 5];
    body.extend(b"Hello");
    body.extend([1, 9]);
    body.extend(b"Anyone in");
    body
}

fn post(console: &mut Console) {
    let posted = (RESULT, vec![NEWTOPIC, 0, 0x03, 0xE8]);
    assert_eq!(console.ask(NEWTOPIC, &new_topic()), posted);
    let (kind, body) = console.ask(READ, &[0, 0x03, 0xE8, 0, 0, 8]);
    assert_eq!(kind, POSTS);
    assert!(body.ends_with(b"Anyone in"));
}

#[test]
fn dial_log_in_read_post_and_hang_up() {
    let emulator = Emulator::start("call", &[]);
    let mut console = Console::plug_in(&emulator);
    console.dial();
    console.log_in();
    console.read_bulletin();
    post(&mut console);
    console.log_off();
    // What was posted is in the file.
    assert!(fs::read_to_string(&emulator.data)
        .unwrap()
        .contains("|Anyone in"));
}

#[test]
fn the_console_can_escape_and_hang_up() {
    let emulator = Emulator::start("escape", &[]);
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
    let emulator = Emulator::start("noise", &[]);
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
    let emulator = Emulator::start("corrupt", &["--corrupt-every", "3"]);
    let mut console = Console::plug_in(&emulator);
    console.dial();
    // A damaged reply fails its CRC here, and the NAK brings another.
    let nak_damaged = |console: &mut Console, kind, body: &[u8]| {
        console.send(kind, body);
        let mut parser = Parser::default();
        loop {
            match parser.push(console.byte()) {
                Some(Received::Damaged(seq)) => console.control(NAK, seq),
                Some(Received::Packet(packet)) => {
                    console.control(ACK, packet.seq);
                    return packet.kind;
                }
                None => {}
            }
        }
    };
    let hello = [1, 1, 0, 0, 0, 0, 1];
    for _ in 0..4 {
        assert_eq!(nak_damaged(&mut console, HELLO, &hello), WELCOME);
    }
}

#[test]
fn a_dropped_call_can_be_redialled_without_posting_twice() {
    // The third packet the service sends is the reply to the post.
    let emulator = Emulator::start("drop", &["--drop-after", "3"]);
    let mut console = Console::plug_in(&emulator);
    console.dial();
    console.log_in();
    console.send(NEWTOPIC, &new_topic());
    let reply = console.packet();
    console.expect(NO_CARRIER);
    // An acknowledgement that was already on its way must not spoil the redial.
    console.control(ACK, reply.seq);

    console.dial();
    console.log_in();
    post(&mut console);
    console.log_off();
    let kept = fs::read_to_string(&emulator.data).unwrap();
    assert_eq!(kept.matches("|Anyone in").count(), 1);
}
