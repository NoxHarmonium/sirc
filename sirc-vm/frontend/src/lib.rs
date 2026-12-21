//! The host side of the console: somewhere to show a picture, play sound and read the controls.
//!
//! The chips know nothing about windows or sound cards. A video chip hands each finished frame to a
//! `Frontend`, the audio chip hands it samples, and the simulator asks it for input. A window, a
//! browser canvas and a test that only wants to look at the frames are all frontends.
//!
//! This crate has no dependencies, so the chips and the tests can use it without pulling a window
//! toolkit in. `HeadlessFrontend` is the one that draws nowhere.

#![warn(clippy::all, clippy::pedantic, clippy::nursery)]

use std::fmt;

/// A finished picture: `width * height` pixels, a row after the row above it, each `0x00RRGGBB`.
#[derive(Clone, Copy, Debug)]
pub struct Frame<'a> {
    pub pixels: &'a [u32],
    pub width: usize,
    pub height: usize,
}

impl<'a> Frame<'a> {
    /// # Panics
    /// Will panic if `pixels` is not `width * height` long.
    #[must_use]
    pub fn new(pixels: &'a [u32], width: usize, height: usize) -> Self {
        assert_eq!(
            pixels.len(),
            width * height,
            "a {width}x{height} frame has {} pixels, not {}",
            width * height,
            pixels.len()
        );
        Self {
            pixels,
            width,
            height,
        }
    }
}

/// One sample of the 16-bit stereo output (the DAC of the system manual).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct StereoSample {
    pub left: i16,
    pub right: i16,
}

/// What the host's controls say right now.
///
/// The controller ports are SIRCULAR's (E10 and the SIRCULAR manual); the buttons are added here
/// with them.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct InputState {
    /// The user asked to stop, for example by closing the window.
    pub quit_requested: bool,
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

    /// Reads the controls.
    fn poll_input(&mut self) -> InputState;

    /// Whether the frontend can still show frames. A closed window cannot.
    fn is_open(&self) -> bool {
        true
    }

    /// How many frames a second the frontend should show, for one that keeps its own time.
    /// (Frame pacing moves into the frontends with the windowed backend, E4.3.)
    fn set_target_fps(&mut self, _fps: usize) {}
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
        pixels.extend_from_slice(frame.pixels);
        *width = frame.width;
        *height = frame.height;
        Ok(())
    }

    fn push_audio(&mut self, samples: &[StereoSample]) {
        self.audio_samples += samples.len() as u64;
    }

    fn poll_input(&mut self) -> InputState {
        self.input
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_headless_frontend_keeps_the_last_frame_and_counts_them() {
        let mut frontend = HeadlessFrontend::new();
        assert_eq!(frontend.frames_presented(), 0);
        assert!(frontend.last_frame().is_none());

        let first = [1_u32, 2, 3, 4, 5, 6];
        frontend.present_frame(Frame::new(&first, 3, 2)).unwrap();
        let second = [9_u32, 8, 7, 6];
        frontend.present_frame(Frame::new(&second, 2, 2)).unwrap();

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
        });
        assert!(frontend.poll_input().quit_requested);
        assert!(frontend.is_open());
    }

    #[test]
    #[should_panic(expected = "a 3x2 frame has 6 pixels, not 5")]
    fn a_frame_must_be_as_big_as_it_says() {
        let _ = Frame::new(&[0; 5], 3, 2);
    }
}
