//! The console in a browser. [`Console`] is the machine `sirc_vm` builds with a window and sound,
//! run a frame at a time; [`exports`] is what the page calls.

#![warn(clippy::all, clippy::pedantic, clippy::nursery)]
#![deny(warnings)]

pub mod exports;

use std::cell::RefCell;
use std::rc::Rc;

use device_audio::{new_audio_device, CLKI_PER_FRAME};
use device_debug::new_debug_device;
use device_sircular::{controller::new_standard_pad, new_sircular_device};
use device_video::new_video_device;
use frontend::pad::{PadButtons, SharedPad};
use frontend::{AudioSink, Frame, Frontend, FrontendError, InputState, StereoSample};
use peripheral_bus::{clock::Region, device::BusAssertions, new_bus_peripheral, BusPeripheral};
use peripheral_cpu::new_cpu_peripheral;
use sirc_vm::machine::Sircle;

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

pub struct Console {
    bus: BusPeripheral,
    assertions: BusAssertions,
    pads: [SharedPad; 2],
    output: Rc<RefCell<Output>>,
    sample_rate_hz: u32,
}

impl Console {
    /// An NTSC console with these images in it, switched on and not yet clocked.
    ///
    /// # Errors
    /// Fails if there is neither image, or one does not fit its region.
    pub fn new(rom: Option<Vec<u8>>, cartridge: Option<Vec<u8>>) -> Result<Self, String> {
        let region = Region::Ntsc;
        let output: Rc<RefCell<Output>> = Rc::default();
        let pads: [SharedPad; 2] = Default::default();
        let mut sircular = new_sircular_device(region.clki_hz());
        for (port, pad) in pads.iter().enumerate() {
            sircular.connect(port, Box::new(new_standard_pad(pad.clone())));
        }
        let audio = new_audio_device(device_audio::Policy::default())
            .with_output(Box::new(Speaker(output.clone())));
        let machine = Sircle {
            rom,
            cartridge,
            video: Some(Box::new(new_video_device(
                region,
                Box::new(Screen(output.clone())),
            ))),
            audio: Some(Box::new(audio)),
            sircular: Some(Box::new(sircular)),
            // Programs made for the simulator use it, as they do with `--dev-devices`.
            debug: Some(Box::new(new_debug_device())),
            ..Sircle::default()
        };
        let mut cpu = new_cpu_peripheral();
        cpu.reset();
        let mut bus = new_bus_peripheral(Box::new(cpu));
        machine.map_onto(&mut bus)?;
        Ok(Self {
            bus,
            assertions: BusAssertions::default(),
            pads,
            output,
            sample_rate_hz: (region.clki_hz() + CLKI_PER_FRAME / 2) / CLKI_PER_FRAME,
        })
    }

    /// Runs to the end of the next frame with these controllers plugged in. Returns `false` once
    /// the program has asked the simulation to stop.
    pub fn run_frame(&mut self, pads: [Option<PadButtons>; 2]) -> bool {
        for (port, held) in self.pads.iter().zip(pads) {
            port.set(held.map(PadButtons::possible));
        }
        self.output.borrow_mut().sound.clear();
        loop {
            self.assertions = self.bus.poll_all(self.assertions);
            if self.assertions.exit_simulation {
                return false;
            }
            if self.assertions.frame_complete {
                return true;
            }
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
        let mut console = Console::new(None, Some(vec![0; 0x400])).unwrap();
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
    fn a_console_with_nothing_in_it_says_why() {
        let error = Console::new(None, None).err().unwrap();
        assert!(error.contains("reset vector"), "{error}");
    }
}
