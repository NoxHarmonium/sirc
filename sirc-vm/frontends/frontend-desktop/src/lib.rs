//! A desktop window as a `Frontend`: `winit` makes the window and `pixels` scales the picture into it.
//!
//! The simulation owns the main loop and the window is serviced from inside it, so this uses winit's
//! `pump_app_events`, which handles whatever events are waiting and returns, rather than `run_app`,
//! which never does. Events are taken in on every `poll_input` and `service`, and by
//! `present_frame` if neither has been called since the last frame, so a window that is not being shown frames (a paused debugger) still sees a close. This must be used
//! from the main thread on macOS and Windows, as winit requires.
//!
//! Frames are held to the console's rate with a `FramePacer`, and are not synchronised to the display
//! (see `Shell::create`), so a display that is slower than the console does not slow it down. The picture is scaled by `pixels` with a
//! nearest-neighbour filter and kept at its aspect ratio, with bars where the window is the wrong
//! shape. Sound is `audio::LiveAudio`, which plays on the host's default output device. The keyboard
//! and any gamepads are the console's controllers (`input`).
//!
//! The browser has its own frontend (E12): the pump is a desktop-only way of running winit.

#![warn(clippy::all, clippy::pedantic, clippy::nursery)]

pub mod audio;
pub mod input;

use std::{
    fmt,
    sync::Arc,
    time::{Duration, Instant},
};

use frontend_base::{
    pacing::FramePacer, pad::PadButtons, Frame, Frontend, FrontendError, InputState, StereoSample,
};
use input::{key_button, Gamepads};
use log::debug;
use pixels::{Pixels, SurfaceTexture};
use winit::{
    application::ApplicationHandler,
    dpi::LogicalSize,
    event::WindowEvent,
    event_loop::{ActiveEventLoop, EventLoop},
    keyboard::{KeyCode, PhysicalKey},
    platform::pump_events::EventLoopExtPumpEvents,
    window::{Window, WindowId},
};

/// How many times the window is given a chance to appear before `open` gives up. (It appears on the
/// first pump on every desktop platform tried, but is not promised to.)
const OPEN_ATTEMPTS: u32 = 500;

/// The window is this many times the frame's size to start with.
const INITIAL_SCALE: u32 = 3;

/// How often the frame rate in the window's title is worked out again.
const RATE_PERIOD: Duration = Duration::from_secs(1);

/// Counts the frames shown, for the frame rate in the window's title.
#[derive(Debug, Default)]
struct FrameRate {
    /// When the count started. `None` before the first frame.
    since: Option<Instant>,
    frames: u32,
}

impl FrameRate {
    /// Notes a frame shown at `now`. Once a `RATE_PERIOD`, returns the frames a second since the
    /// last time.
    fn frame(&mut self, now: Instant) -> Option<f64> {
        let Some(since) = self.since else {
            self.since = Some(now);
            return None;
        };
        self.frames += 1;
        let elapsed = now.duration_since(since);
        if elapsed < RATE_PERIOD {
            return None;
        }
        let rate = f64::from(self.frames) / elapsed.as_secs_f64();
        self.since = Some(now);
        self.frames = 0;
        Some(rate)
    }
}

/// Converts a frame's `0x00RRGGBB` pixels to the bytes `pixels` wants: red, green, blue, opaque.
///
/// # Panics
/// Panics if `rgba` is not four bytes for each pixel in `xrgb`.
pub fn xrgb_to_rgba(xrgb: &[u32], rgba: &mut [u8]) {
    assert_eq!(xrgb.len() * 4, rgba.len(), "four bytes for each pixel");
    let (out, _) = rgba.as_chunks_mut::<4>();
    for (pixel, out) in xrgb.iter().zip(out) {
        let [_, red, green, blue] = pixel.to_be_bytes();
        *out = [red, green, blue, 0xFF];
    }
}

/// What the window's events have left behind. The window and the surface are made when winit first
/// asks the app to resume.
struct Shell {
    title: String,
    width: u32,
    height: u32,
    window: Option<Arc<Window>>,
    pixels: Option<Pixels<'static>>,
    quit_requested: bool,
    /// The switches the keyboard holds down.
    keys: PadButtons,
    error: Option<String>,
}

impl Shell {
    fn create(&mut self, event_loop: &ActiveEventLoop) -> Result<(), String> {
        let attributes = Window::default_attributes()
            .with_title(self.title.clone())
            .with_inner_size(LogicalSize::new(
                self.width * INITIAL_SCALE,
                self.height * INITIAL_SCALE,
            ))
            .with_min_inner_size(LogicalSize::new(self.width, self.height));
        let window = Arc::new(
            event_loop
                .create_window(attributes)
                .map_err(|error| error.to_string())?,
        );
        let size = window.inner_size();
        let surface = SurfaceTexture::new(size.width.max(1), size.height.max(1), window.clone());
        let pixels = pollster::block_on(
            pixels::PixelsBuilder::new(self.width, self.height, surface)
                // Not vsync. `render` runs on the simulation's thread, so a presentation queue that is
                // full would hold the simulation to the display's rate (50 Hz for a 60 Hz console).
                // The `FramePacer` sets the speed instead. `AutoNoVsync` is Mailbox, which replaces a
                // queued frame, where there is one, and Immediate (which can tear) where there is not.
                .present_mode(pixels::wgpu::PresentMode::AutoNoVsync)
                .build_async(),
        )
        .map_err(|error| error.to_string())?;
        self.window = Some(window);
        self.pixels = Some(pixels);
        Ok(())
    }
}

impl ApplicationHandler for Shell {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_none() && self.error.is_none() {
            if let Err(error) = self.create(event_loop) {
                self.error = Some(error);
            }
        }
    }

    fn window_event(&mut self, _: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => self.quit_requested = true,
            WindowEvent::KeyboardInput { event, .. } => {
                let PhysicalKey::Code(code) = event.physical_key else {
                    return;
                };
                let pressed = event.state.is_pressed();
                if code == KeyCode::Escape && pressed {
                    self.quit_requested = true;
                }
                if let Some(button) = key_button(code) {
                    self.keys = input::hold(self.keys, button, pressed);
                }
            }
            // A key released while another window has the keyboard is never reported.
            WindowEvent::Focused(false) => self.keys = PadButtons::default(),
            WindowEvent::Resized(size) if size.width > 0 && size.height > 0 => {
                if let Some(pixels) = self.pixels.as_mut() {
                    if let Err(error) = pixels.resize_surface(size.width, size.height) {
                        debug!("the surface could not be resized: {error}");
                    }
                }
            }
            _ => {}
        }
    }
}

/// A window that shows the console's frames.
pub struct WindowFrontend {
    event_loop: EventLoop<()>,
    shell: Shell,
    pacer: Option<FramePacer>,
    gamepads: Gamepads,
    frame_rate: FrameRate,
    /// Whether the window's events have been handled since the last frame was shown.
    pumped: bool,
}

impl fmt::Debug for WindowFrontend {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WindowFrontend")
            .field("title", &self.shell.title)
            .field("width", &self.shell.width)
            .field("height", &self.shell.height)
            .field("quit_requested", &self.shell.quit_requested)
            .field("pacer", &self.pacer)
            .finish_non_exhaustive()
    }
}

impl WindowFrontend {
    /// Opens a window that shows `width` by `height` frames.
    ///
    /// # Errors
    /// Fails if there is no display, or the window or the graphics surface cannot be made.
    pub fn open(title: &str, width: usize, height: usize) -> Result<Self, FrontendError> {
        let to_u32 = |n: usize| {
            u32::try_from(n).map_err(|_| FrontendError(format!("{n} is too big for a frame side")))
        };
        let mut shell = Shell {
            title: title.to_owned(),
            width: to_u32(width)?,
            height: to_u32(height)?,
            window: None,
            pixels: None,
            quit_requested: false,
            keys: PadButtons::default(),
            error: None,
        };
        let mut event_loop = EventLoop::new().map_err(|error| FrontendError(error.to_string()))?;
        for _ in 0..OPEN_ATTEMPTS {
            let _ = event_loop.pump_app_events(Some(Duration::from_millis(10)), &mut shell);
            if shell.pixels.is_some() || shell.error.is_some() {
                break;
            }
        }
        if let Some(error) = shell.error.take() {
            return Err(FrontendError(error));
        }
        if shell.pixels.is_none() {
            return Err(FrontendError("the window did not appear".to_owned()));
        }
        Ok(Self {
            event_loop,
            shell,
            pacer: None,
            gamepads: Gamepads::open(),
            frame_rate: FrameRate::default(),
            pumped: false,
        })
    }

    fn pump(&mut self) {
        self.pumped = true;
        let _ = self
            .event_loop
            .pump_app_events(Some(Duration::ZERO), &mut self.shell);
    }
}

impl Frontend for WindowFrontend {
    fn present_frame(&mut self, frame: Frame<'_>) -> Result<(), FrontendError> {
        if (frame.width(), frame.height())
            != (self.shell.width as usize, self.shell.height as usize)
        {
            return Err(FrontendError(format!(
                "the window shows {}x{} frames, not {}x{}",
                self.shell.width,
                self.shell.height,
                frame.width(),
                frame.height()
            )));
        }
        if let Some(pacer) = self.pacer.as_mut() {
            pacer.wait();
        }
        // Once a frame is enough, and more costs speed: on macOS, calling twice a frame has taken
        // about 6 ms a call, which held a 60 Hz console to 40. `poll_input` usually has made this
        // frame's call already.
        if !self.pumped {
            self.pump();
        }
        self.pumped = false;
        // The console's frames that reach the window each second of the host's time, so a figure
        // below the console's rate means the simulator is not keeping up.
        if let (Some(rate), Some(window)) = (
            self.frame_rate.frame(Instant::now()),
            self.shell.window.as_ref(),
        ) {
            window.set_title(&format!("{} - {rate:.1} FPS", self.shell.title));
        }
        let pixels = self
            .shell
            .pixels
            .as_mut()
            .ok_or_else(|| FrontendError("the window has gone".to_owned()))?;
        xrgb_to_rgba(frame.pixels(), pixels.frame_mut());
        pixels
            .render()
            .map_err(|error| FrontendError(error.to_string()))
    }

    // There is no audio output here yet (E5.8).
    fn push_audio(&mut self, _samples: &[StereoSample]) {}

    fn poll_input(&mut self) -> InputState {
        self.pump();
        let [first, second] = self.gamepads.poll();
        InputState {
            quit_requested: self.shell.quit_requested,
            // The keyboard is always the first controller, so there is one with no gamepad.
            pads: [
                Some(first.map_or(self.shell.keys, |pad| pad.with(self.shell.keys))),
                second,
            ],
        }
    }

    fn service(&mut self) -> bool {
        self.pump();
        self.shell.quit_requested
    }

    fn is_open(&self) -> bool {
        !self.shell.quit_requested
    }

    fn set_frame_rate(&mut self, frame_rate_hz: f64) {
        self.pacer = Some(FramePacer::new(frame_rate_hz));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_frame_rate_is_reported_once_a_second() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut rate = FrameRate::default();
        assert_eq!(rate.frame(at(0)), None);
        for frame in 1..50 {
            assert_eq!(rate.frame(at(frame * 20)), None);
        }
        assert_eq!(rate.frame(at(1000)), Some(50.0));
        // The count starts again
        assert_eq!(rate.frame(at(1500)), None);
        assert_eq!(rate.frame(at(2000)), Some(2.0));
    }

    #[test]
    fn pixels_become_opaque_rgba_in_order() {
        let mut rgba = [0u8; 8];
        xrgb_to_rgba(&[0x0011_2233, 0x00FF_0080], &mut rgba);
        assert_eq!(rgba, [0x11, 0x22, 0x33, 0xFF, 0xFF, 0x00, 0x80, 0xFF]);
    }

    #[test]
    fn the_top_byte_is_ignored() {
        let mut rgba = [0u8; 4];
        xrgb_to_rgba(&[0xAB01_0203], &mut rgba);
        assert_eq!(rgba, [0x01, 0x02, 0x03, 0xFF]);
    }

    #[test]
    #[should_panic(expected = "four bytes for each pixel")]
    fn a_buffer_of_the_wrong_size_is_refused() {
        xrgb_to_rgba(&[0, 0], &mut [0u8; 4]);
    }
}
