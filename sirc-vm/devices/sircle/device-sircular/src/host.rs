//! What the host can put at the other end of a serial line: the process's standard input and output,
//! a TCP connection, or the line's own transmitter.
//!
//! A channel asks for a character only while it asserts request to send, so the standard input and
//! TCP ends hold what they have until the program is ready. Nothing here blocks the simulation
//! once it is running: output is written by threads of its own, and [`Unwritten`] waits for them.
//!
//! A WebAssembly host has no threads, sockets or standard input, so there it has only [`Loopback`].

use crate::serial::{Character, Endpoint};

#[cfg(not(target_family = "wasm"))]
mod native;
#[cfg(not(target_family = "wasm"))]
mod writer;

#[cfg(not(target_family = "wasm"))]
pub use native::{Stdio, Tcp};
#[cfg(not(target_family = "wasm"))]
pub use writer::Unwritten;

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
