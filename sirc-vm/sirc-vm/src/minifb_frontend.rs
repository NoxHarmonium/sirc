//! A window made with `minifb`, as a frontend.
//!
//! This is the window the simulator has always had, moved out of the video chip. The windowed
//! backend with scaling and frame pacing (E4.3) replaces it.

use frontend::{Frame, Frontend, FrontendError, InputState, StereoSample};
use minifb::{Window, WindowOptions};

#[derive(Debug)]
pub struct MiniFbFrontend {
    window: Window,
}

impl MiniFbFrontend {
    /// Opens a window that shows `width` by `height` frames.
    ///
    /// # Errors
    /// Fails if the window cannot be opened.
    pub fn open(title: &str, width: usize, height: usize) -> Result<Self, FrontendError> {
        let window = Window::new(title, width, height, WindowOptions::default())
            .map_err(|error| FrontendError(error.to_string()))?;
        Ok(Self { window })
    }
}

impl Frontend for MiniFbFrontend {
    fn present_frame(&mut self, frame: Frame<'_>) -> Result<(), FrontendError> {
        self.window
            .update_with_buffer(frame.pixels(), frame.width(), frame.height())
            .map_err(|error| FrontendError(error.to_string()))
    }

    // There is no audio output yet (E5.8).
    fn push_audio(&mut self, _samples: &[StereoSample]) {}

    // minifb only learns that the window was closed when it handles events, which `update` does. So
    // a poll handles them, and a host that is paused still sees a close. (Between polls and frames,
    // `is_open` is minifb's last answer.) Its own frame limiter runs on each `update`, so a poll can
    // wait for it.
    fn poll_input(&mut self) -> InputState {
        self.window.update();
        InputState {
            quit_requested: !self.window.is_open(),
        }
    }

    fn is_open(&self) -> bool {
        self.window.is_open()
    }

    // minifb keeps its own time, to a whole number of frames a second.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    fn set_frame_rate(&mut self, frame_rate_hz: f64) {
        self.window.set_target_fps(frame_rate_hz.floor() as usize);
    }
}
