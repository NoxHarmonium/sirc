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
#![deny(warnings)]

//! The SIRCNET service emulator: it plays both the modem and the dead dial-in service, so that the
//! access cartridge works again. `PROTOCOL.md`, beside this crate, says what goes over the line.
//!
//! The modem and link read no clock or socket: bytes and the time in milliseconds are handed in, so a test can run a call without waiting for it.

#[cfg(not(target_family = "wasm"))]
pub mod data_file;
pub mod line;
pub mod link;
pub mod message;
pub mod modem;
pub mod packet;
pub mod records;
#[cfg(not(target_family = "wasm"))]
pub mod server;
pub mod service;
