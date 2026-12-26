//! The host side of the console: somewhere to show a picture, play sound and read the controls.
//!
//! The chips know nothing about windows or sound cards. A video chip hands each finished frame to a
//! `Frontend`, the audio chip hands it samples, and the simulator asks it for input. A window, a
//! browser canvas and a test that only wants to look at the frames are all frontends.
//!
//! This crate has no dependencies (the WAV writer is a few lines), so the chips and the tests can use it without pulling a window
//! toolkit in. `HeadlessFrontend` is the one that draws nowhere. `pacing` is the clock a frontend uses
//! to show frames at the console's rate.

#![warn(clippy::all, clippy::pedantic, clippy::nursery)]

use std::cell::RefCell;
use std::fmt;
use std::rc::Rc;

pub mod pacing;
pub mod pad;
mod playback;
pub mod wav;

pub use playback::PlaybackBuffer;

/// A finished picture: `width * height` pixels, a row after the row above it, each `0x00RRGGBB`.
///
/// The size and the pixels cannot disagree: the only way to make one is `Frame::new`, which checks.
#[derive(Clone, Copy, Debug)]
pub struct Frame<'a> {
    pixels: &'a [u32],
    width: usize,
    height: usize,
}

impl<'a> Frame<'a> {
    /// # Errors
    /// Fails if `pixels` is not `width * height` long (or `width * height` is too big to be).
    pub fn new(pixels: &'a [u32], width: usize, height: usize) -> Result<Self, FrontendError> {
        if width.checked_mul(height) != Some(pixels.len()) {
            return Err(FrontendError(format!(
                "a {width}x{height} frame cannot have {} pixels",
                pixels.len()
            )));
        }
        Ok(Self {
            pixels,
            width,
            height,
        })
    }

    #[must_use]
    pub const fn pixels(&self) -> &'a [u32] {
        self.pixels
    }

    #[must_use]
    pub const fn width(&self) -> usize {
        self.width
    }

    #[must_use]
    pub const fn height(&self) -> usize {
        self.height
    }
}

/// One sample of the 16-bit stereo output (the DAC of the system manual).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct StereoSample {
    pub left: i16,
    pub right: i16,
}

/// Somewhere to send the console's audio, one sample for each sample period (the sample rate is
/// the console's clock divided by the period of 336 cycles: about 32 kHz).
///
/// `Frontend::push_audio` is the same thing for a host that also shows pictures. A chip that only
/// makes sound is given one of these, so that a WAV file (`wav::WavWriter`) works as well as a
/// speaker.
pub trait AudioSink {
    /// Takes samples, in order.
    fn push_audio(&mut self, samples: &[StereoSample]);

    /// Called when the program is about to end, for a sink that has something to finish (a file's
    /// header). The default does nothing.
    fn finish(&mut self) {}
}

/// Sends the samples to every sink in the list, for a program that plays them and records them.
#[derive(Default)]
pub struct Tee(pub Vec<Box<dyn AudioSink>>);

impl AudioSink for Tee {
    fn push_audio(&mut self, samples: &[StereoSample]) {
        for sink in &mut self.0 {
            sink.push_audio(samples);
        }
    }

    fn finish(&mut self) {
        for sink in &mut self.0 {
            sink.finish();
        }
    }
}

/// A sink the caller keeps a handle to, so that it can call `finish` on it after handing it on.
#[derive(Debug)]
pub struct SharedSink<S>(pub Rc<RefCell<S>>);

impl<S> Clone for SharedSink<S> {
    fn clone(&self) -> Self {
        Self(Rc::clone(&self.0))
    }
}

impl<S: AudioSink> AudioSink for SharedSink<S> {
    fn push_audio(&mut self, samples: &[StereoSample]) {
        self.0.borrow_mut().push_audio(samples);
    }

    fn finish(&mut self) {
        self.0.borrow_mut().finish();
    }
}

/// What the host's controls say right now.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct InputState {
    /// The user asked to stop, for example by closing the window.
    pub quit_requested: bool,
    /// The switches held on the controller of each port, or `None` for a port with no
    /// controller.
    pub pads: [Option<pad::PadButtons>; 2],
}

/// A frontend could not do what it was asked.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FrontendError(pub String);

impl fmt::Display for FrontendError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "frontend error: {}", self.0)
    }
}

impl std::error::Error for FrontendError {}

/// The host. Every call is made from the thread that runs the simulation.
pub trait Frontend: fmt::Debug {
    /// Shows a finished frame.
    ///
    /// # Errors
    /// Fails if the frame cannot be shown, for example because the window has gone.
    fn present_frame(&mut self, frame: Frame<'_>) -> Result<(), FrontendError>;

    /// Queues samples for playback, in order, at the console's sample rate.
    fn push_audio(&mut self, samples: &[StereoSample]);

    /// Reads the controls. This is when the frontend takes in what the host has told it (a key, a
    /// closed window), so the state returned is as fresh as the call, whether or not frames are being
    /// shown.
    fn poll_input(&mut self) -> InputState;

    /// Looks after the host while the console is stopped (at a breakpoint): takes in what the host
    /// has told the frontend and returns whether the user has asked to stop. The console is not
    /// given the controls, which it only sees through `poll_input`, once a frame.
    fn service(&mut self) -> bool;

    /// Whether the frontend can still show frames. A closed window cannot. This is as of the last
    /// `present_frame` or `poll_input`: it does not take in new events.
    fn is_open(&self) -> bool {
        true
    }

    /// The console's frame rate. A frontend that shows frames to a clock holds `present_frame` until
    /// the frame is due (see `pacing::FramePacer`), so the simulation runs at the console's speed. One
    /// that does not (the headless one) ignores it and takes frames as fast as they come.
    fn set_frame_rate(&mut self, _frame_rate_hz: f64) {}
}

/// A frontend that draws and plays nowhere, and keeps what it was given for tests to look at.
#[derive(Debug, Default)]
pub struct HeadlessFrontend {
    frames_presented: u64,
    last_frame: Option<(Vec<u32>, usize, usize)>,
    audio_samples: u64,
    input: InputState,
}

impl HeadlessFrontend {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// How many frames have been presented.
    #[must_use]
    pub const fn frames_presented(&self) -> u64 {
        self.frames_presented
    }

    /// The most recent frame's pixels, its width and its height.
    #[must_use]
    pub fn last_frame(&self) -> Option<(&[u32], usize, usize)> {
        self.last_frame
            .as_ref()
            .map(|(pixels, width, height)| (pixels.as_slice(), *width, *height))
    }

    /// How many audio samples have been pushed.
    #[must_use]
    pub const fn audio_samples(&self) -> u64 {
        self.audio_samples
    }

    /// What `poll_input` returns from now on, so a test can press a button or close the window.
    pub const fn set_input(&mut self, input: InputState) {
        self.input = input;
    }
}

impl Frontend for HeadlessFrontend {
    fn present_frame(&mut self, frame: Frame<'_>) -> Result<(), FrontendError> {
        self.frames_presented += 1;
        // Reuse the last frame's allocation: a test can run for thousands of frames.
        let (pixels, width, height) = self.last_frame.get_or_insert_with(Default::default);
        pixels.clear();
        pixels.extend_from_slice(frame.pixels());
        *width = frame.width();
        *height = frame.height();
        Ok(())
    }

    fn push_audio(&mut self, samples: &[StereoSample]) {
        self.audio_samples += samples.len() as u64;
    }

    fn poll_input(&mut self) -> InputState {
        self.input
    }

    fn service(&mut self) -> bool {
        self.input.quit_requested
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Count(Rc<RefCell<(usize, u32)>>);

    impl AudioSink for Count {
        fn push_audio(&mut self, samples: &[StereoSample]) {
            self.0.borrow_mut().0 += samples.len();
        }
        fn finish(&mut self) {
            self.0.borrow_mut().1 += 1;
        }
    }

    #[test]
    fn a_tee_gives_every_sink_every_sample_and_the_end() {
        let (a, b) = (Count::default(), Count::default());
        let (seen_a, seen_b) = (Rc::clone(&a.0), Rc::clone(&b.0));
        let mut tee = Tee(vec![Box::new(a), Box::new(b)]);
        tee.push_audio(&[StereoSample::default(); 3]);
        tee.push_audio(&[StereoSample::default()]);
        tee.finish();
        assert_eq!(*seen_a.borrow(), (4, 1));
        assert_eq!(*seen_b.borrow(), (4, 1));
    }

    #[test]
    fn a_headless_frontend_keeps_the_last_frame_and_counts_them() {
        let mut frontend = HeadlessFrontend::new();
        assert_eq!(frontend.frames_presented(), 0);
        assert!(frontend.last_frame().is_none());

        let first = [1_u32, 2, 3, 4, 5, 6];
        frontend
            .present_frame(Frame::new(&first, 3, 2).unwrap())
            .unwrap();
        let second = [9_u32, 8, 7, 6];
        frontend
            .present_frame(Frame::new(&second, 2, 2).unwrap())
            .unwrap();

        assert_eq!(frontend.frames_presented(), 2);
        assert_eq!(frontend.last_frame(), Some((&second[..], 2, 2)));
    }

    #[test]
    fn a_headless_frontend_counts_audio_and_plays_back_the_input_it_is_given() {
        let mut frontend = HeadlessFrontend::new();
        frontend.push_audio(&[StereoSample::default(); 3]);
        frontend.push_audio(&[StereoSample { left: 1, right: -1 }]);
        assert_eq!(frontend.audio_samples(), 4);

        assert!(!frontend.poll_input().quit_requested);
        frontend.set_input(InputState {
            quit_requested: true,
            ..InputState::default()
        });
        assert!(frontend.poll_input().quit_requested);
        assert!(frontend.is_open());
    }

    #[test]
    fn a_frame_must_be_as_big_as_it_says() {
        assert!(Frame::new(&[0; 5], 3, 2).is_err());
        assert!(Frame::new(&[0; 7], 3, 2).is_err());
        let frame = Frame::new(&[0; 6], 3, 2).unwrap();
        assert_eq!(
            (frame.width(), frame.height(), frame.pixels().len()),
            (3, 2, 6)
        );
    }

    #[test]
    fn a_frame_whose_size_overflows_is_refused_not_wrapped() {
        // 2^32 * 2^32 wraps to 0 in a u64, which an empty buffer would otherwise match.
        let huge = 1_usize << (usize::BITS / 2);
        assert!(Frame::new(&[], huge, huge).is_err());
        assert!(Frame::new(&[], usize::MAX, 2).is_err());
        // An empty frame is fine.
        assert!(Frame::new(&[], 0, 5).is_ok());
    }
}
