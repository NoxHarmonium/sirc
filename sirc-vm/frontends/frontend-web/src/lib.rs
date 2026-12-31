//! The console in a browser. [`Console`] is the machine `sirc_vm` builds with a window and sound,
//! run a frame at a time; [`exports`] is what the page calls.

#![warn(clippy::all, clippy::pedantic, clippy::nursery)]
#![deny(warnings)]

pub mod exports;
pub mod sircnet_line;

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

use device_cpu::{
    coprocessors::{dma::DmaCoprocessor, maths::MathsCoprocessor},
    new_cpu_peripheral_with_config, CpuConfig,
};
use device_debug::new_debug_device;
use device_sircular::serial::{Character, Endpoint};
use frontend_base::pad::{PadButtons, SharedPad};
use frontend_base::{AudioSink, Frame, Frontend, FrontendError, InputState, StereoSample};
use peripheral_bus::{clock::Region, device::BusAssertions, new_bus_peripheral, BusPeripheral};
pub use sircle_machine::SaveRam;
use sircle_machine::{read_save_ram, sample_rate_hz, Audio, Chips, Sircle};
use sircnet_line::SircnetLine;

/// What the console has made since the page last took it.
#[derive(Debug, Default)]
struct Output {
    /// The last picture, four bytes a pixel (red, green, blue, opaque), as a canvas takes it.
    picture: Vec<u8>,
    width: usize,
    height: usize,
    /// Samples, left then right.
    sound: Vec<i16>,
    frame_rate: f64,
}

#[derive(Debug)]
struct Screen(Rc<RefCell<Output>>);

impl Frontend for Screen {
    fn present_frame(&mut self, frame: Frame<'_>) -> Result<(), FrontendError> {
        let mut output = self.0.borrow_mut();
        output.width = frame.width();
        output.height = frame.height();
        output.picture.clear();
        for pixel in frame.pixels() {
            let [_, red, green, blue] = pixel.to_be_bytes();
            output.picture.extend_from_slice(&[red, green, blue, 0xFF]);
        }
        Ok(())
    }

    fn push_audio(&mut self, _samples: &[StereoSample]) {}

    // The page puts the switches straight into the ports before each frame.
    fn poll_input(&mut self) -> InputState {
        InputState::default()
    }

    fn service(&mut self) -> bool {
        false
    }

    fn set_frame_rate(&mut self, frame_rate_hz: f64) {
        self.0.borrow_mut().frame_rate = frame_rate_hz;
    }
}

struct Speaker(Rc<RefCell<Output>>);

impl AudioSink for Speaker {
    fn push_audio(&mut self, samples: &[StereoSample]) {
        let sound = &mut self.0.borrow_mut().sound;
        for sample in samples {
            sound.extend_from_slice(&[sample.left, sample.right]);
        }
    }
}

/// The two directions of serial channel B, where a modem plugs in.
#[derive(Debug, Default)]
struct Line {
    /// Bytes waiting for the console to ask for them.
    to_console: VecDeque<u8>,
    /// Bytes the console sent during the last frame.
    from_console: Vec<u8>,
}

#[derive(Debug)]
struct SerialPort(Rc<RefCell<Line>>);

impl Endpoint for SerialPort {
    fn next_character(&mut self) -> Option<Character> {
        self.0
            .borrow_mut()
            .to_console
            .pop_front()
            .map(Character::new)
    }

    fn sent(&mut self, byte: u8) -> Option<Character> {
        self.0.borrow_mut().from_console.push(byte);
        None
    }
}

pub struct Console {
    bus: BusPeripheral,
    assertions: BusAssertions,
    pads: [SharedPad; 2],
    output: Rc<RefCell<Output>>,
    line: Rc<RefCell<Line>>,
    /// SIRCNET, if it is what channel B is plugged into.
    sircnet: Option<SircnetLine>,
    /// The bus address and size in words of the cartridge's save memory, if it has one.
    save: Option<(u32, u32)>,
    sample_rate_hz: u32,
}

impl Console {
    /// An NTSC console with these images in it, switched on and not yet clocked.
    ///
    /// # Errors
    /// Fails if there is neither image, one does not fit its region, or the save memory has no
    /// cartridge or no room on it.
    pub fn new(
        rom: Option<Vec<u8>>,
        cartridge: Option<Vec<u8>>,
        save_ram: Option<SaveRam>,
    ) -> Result<Self, String> {
        let region = Region::Ntsc;
        let output: Rc<RefCell<Output>> = Rc::default();
        let pads: [SharedPad; 2] = Default::default();
        let line: Rc<RefCell<Line>> = Rc::default();
        let save = save_ram.as_ref().map(|save| {
            let words = u32::try_from(save.contents.len() / 2).unwrap_or(u32::MAX);
            (save.address, words)
        });
        let chips = Chips {
            region,
            pads: pads.clone(),
            serial: [None, Some(Box::new(SerialPort(line.clone())))],
            video: Some(Box::new(Screen(output.clone()))),
            audio: Audio::Into(Box::new(Speaker(output.clone()))),
        };
        let machine = Sircle {
            rom,
            cartridge,
            save_ram,
            // Programs made for the simulator use it, as they do with `--dev-devices`.
            debug: Some(Box::new(new_debug_device())),
            ..Sircle::with_chips(chips)
        };
        // The console's SIRC-1 has both (system manual, "System ROM").
        let mut cpu = new_cpu_peripheral_with_config(CpuConfig {
            optional_coprocessors: vec![
                Box::new(DmaCoprocessor::default()),
                Box::new(MathsCoprocessor::default()),
            ],
        })?;
        cpu.reset();
        let mut bus = new_bus_peripheral(Box::new(cpu));
        machine.map_onto(&mut bus)?;
        Ok(Self {
            bus,
            assertions: BusAssertions::default(),
            pads,
            output,
            line,
            sircnet: None,
            save,
            sample_rate_hz: sample_rate_hz(region),
        })
    }

    /// Runs to the end of the next frame with these controllers plugged in. Returns `false` once
    /// the program has asked the simulation to stop.
    pub fn run_frame(&mut self, pads: [Option<PadButtons>; 2]) -> bool {
        for (port, held) in self.pads.iter().zip(pads) {
            port.set(held.map(PadButtons::possible));
        }
        self.output.borrow_mut().sound.clear();
        self.line.borrow_mut().from_console.clear();
        loop {
            self.assertions = self.bus.poll_all(self.assertions);
            if self.assertions.exit_simulation {
                return false;
            }
            if self.assertions.frame_complete {
                self.run_sircnet();
                return true;
            }
        }
    }

    /// What the save memory holds now, two bytes a word, big endian. Empty if there is none.
    pub fn save_ram(&mut self) -> Vec<u8> {
        self.save.map_or_else(Vec::new, |(address, words)| {
            read_save_ram(&mut self.bus, address, words)
        })
    }

    /// What the console sent out of serial channel B during the last frame.
    #[must_use]
    pub fn serial_sent(&self) -> Vec<u8> {
        self.line.borrow().from_console.clone()
    }

    /// Puts bytes on the line into serial channel B. They wait until the program is ready.
    pub fn serial_receive(&mut self, bytes: &[u8]) {
        self.line.borrow_mut().to_console.extend(bytes);
    }

    /// Plugs SIRCNET into serial channel B.
    pub fn plug_in_sircnet(&mut self, sircnet: SircnetLine) {
        self.sircnet = Some(sircnet);
    }

    pub const fn sircnet(&mut self) -> Option<&mut SircnetLine> {
        self.sircnet.as_mut()
    }

    /// Passes SIRCNET what the console sent in the last frame, and puts its answer on the line.
    fn run_sircnet(&mut self) {
        let frame_rate = self.frame_rate_hz();
        let sent = self.serial_sent();
        if let Some(sircnet) = &mut self.sircnet {
            let answer = sircnet.run(&sent, 1000.0 / frame_rate.max(1.0));
            self.serial_receive(&answer);
        }
    }

    #[must_use]
    pub const fn sample_rate_hz(&self) -> u32 {
        self.sample_rate_hz
    }

    #[must_use]
    pub fn frame_rate_hz(&self) -> f64 {
        self.output.borrow().frame_rate
    }

    /// The width and height of the picture, both 0 before the first one.
    #[must_use]
    pub fn size(&self) -> (usize, usize) {
        let output = self.output.borrow();
        (output.width, output.height)
    }

    /// Where the picture is. It moves only while a frame is running.
    #[must_use]
    pub fn picture(&self) -> (*const u8, usize) {
        let output = self.output.borrow();
        (output.picture.as_ptr(), output.picture.len())
    }

    /// Where the sound of the last frame is: a count of values, left then right.
    #[must_use]
    pub fn sound(&self) -> (*const i16, usize) {
        let output = self.output.borrow();
        (output.sound.as_ptr(), output.sound.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_frame_makes_a_picture_and_its_share_of_sound() {
        let mut console = Console::new(None, Some(vec![0; 0x400]), None).unwrap();
        // The first frame is cut short by the start of the run, so look at the second.
        assert!(console.run_frame([Some(PadButtons::A), None]));
        assert!(console.run_frame([None, None]));
        let (width, height) = console.size();
        assert!(width > 0 && height > 0);
        assert_eq!(console.picture().1, width * height * 4);
        let samples = f64::from(console.sample_rate_hz()) / console.frame_rate_hz();
        let values = f64::from(u32::try_from(console.sound().1).unwrap());
        assert!(
            2.0f64.mul_add(-samples, values).abs() <= 4.0,
            "{values} values for {samples} samples a frame"
        );
    }

    #[test]
    fn the_cpu_has_its_dma_and_maths_units() {
        // Reset to 0x40_0200, move a word with `DMAT a, l, #1`, `MULU`, then ask the debug device
        // to stop. Without either unit the call faults and the program never gets that far.
        const CODE: [u16; 22] = [
            0x1E80, 0x1010, 0x1EC0, 0x0010, 0x1E00, 0x0010, 0x1E40, 0xC010, // MOVI a, l
            0x3C0A, 0x8040, // DMAT a, l, #1
            0x3C0C, 0x0000, // MULU
            0x1E80, 0x3850, 0x1EC0, 0x01D0, 0x1D80, 0x0050, 0x4180, 0x0010, // exit
            0x60C0, 0x0030, // BRAN to itself
        ];
        let mut words = vec![0u16; 0x200];
        words[..2].copy_from_slice(&[0x0040, 0x0200]);
        words.extend_from_slice(&CODE);
        let image = words.iter().flat_map(|word| word.to_be_bytes()).collect();
        let mut console = Console::new(None, Some(image), None).unwrap();
        // The first frame is cut short by the start of the run.
        assert!((0..3).any(|_| !console.run_frame([None, None])));
    }

    #[test]
    fn the_save_memory_holds_what_it_was_given() {
        let contents: Vec<u8> = (0..0x200u32).map(|byte| byte.to_le_bytes()[0]).collect();
        let save = SaveRam {
            address: 0x50_0000,
            contents: contents.clone(),
        };
        let mut console = Console::new(None, Some(vec![0; 0x400]), Some(save)).unwrap();
        console.run_frame([None, None]);
        assert_eq!(console.save_ram(), contents);
        let mut without = Console::new(None, Some(vec![0; 0x400]), None).unwrap();
        assert_eq!(without.save_ram(), [] as [u8; 0]);
    }

    #[test]
    fn the_serial_port_carries_bytes_both_ways() {
        let line: Rc<RefCell<Line>> = Rc::default();
        let mut port = SerialPort(line.clone());
        assert_eq!(port.next_character(), None);
        line.borrow_mut().to_console.extend(b"OK");
        assert_eq!(port.next_character(), Some(Character::new(b'O')));
        assert_eq!(port.next_character(), Some(Character::new(b'K')));
        assert_eq!(port.sent(b'A'), None);
        assert_eq!(line.borrow().from_console, b"A");
    }

    #[test]
    fn a_program_talks_through_serial_channel_b() {
        // Makes port 2 the serial channel, enables it, then sends back each byte it receives.
        const ECHO: [u16; 30] = [
            0x1E80, 0x2810, 0x1EC0, 0x0010, // MOVI ah, al: SIRCULAR
            0x1C00, 0x0050, 0x4000, 0x0490, // PORT_MODE = 1
            0x1C00, 0x01D0, 0x4000, 0x0390, // B_CTRL = receive, transmit, request to send
            0x5000, 0x0350, 0x1000, 0x0050, 0x60FF, 0xFF31, // wait for RXRDY
            0x5040, 0x0310, // read B_DATA
            0x5000, 0x0350, 0x1000, 0x0090, 0x60FF, 0xFF31, // wait for TXRDY
            0x4040, 0x0310, // write B_DATA
            0x60FF, 0xFC30, // and again
        ];
        let mut words = vec![0u16; 0x200];
        words[..2].copy_from_slice(&[0x0040, 0x0200]);
        words.extend_from_slice(&ECHO);
        let image = words.iter().flat_map(|word| word.to_be_bytes()).collect();
        let mut console = Console::new(None, Some(image), None).unwrap();
        console.serial_receive(b"OK");
        let mut sent = Vec::new();
        for _ in 0..30 {
            console.run_frame([None, None]);
            sent.extend(console.serial_sent());
        }
        assert_eq!(sent, b"OK");
    }

    #[test]
    fn a_console_with_nothing_in_it_says_why() {
        let error = Console::new(None, None, None).err().unwrap();
        assert!(error.contains("reset vector"), "{error}");
    }
}
