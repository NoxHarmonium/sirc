//! A throwaway prototype for E4.1: a 256x224 framebuffer scaled into a window (winit + pixels), a test
//! tone (cpal) and keyboard and gamepad input (winit + gilrs), on the desktop and in a browser.
//!
//! Desktop: `cargo run --release` (add `-- --smoke 3` to run for three seconds, start the tone at once and
//! print what happened). Browser: `trunk serve`. Arrow keys or a gamepad move the square; any key or a
//! click starts the tone (a browser will not play sound before a gesture).

use std::sync::{
    atomic::{AtomicU64, Ordering},
    Arc,
};

use pixels::{Pixels, PixelsBuilder, SurfaceTexture};
// Only here so the browser build turns wgpu's WebGL backend on (see Cargo.toml).
#[cfg(target_arch = "wasm32")]
use wgpu;
use winit::{
    application::ApplicationHandler,
    dpi::LogicalSize,
    event::{ElementState, WindowEvent},
    event_loop::{ActiveEventLoop, EventLoop, EventLoopProxy},
    keyboard::{KeyCode, PhysicalKey},
    window::{Window, WindowId},
};

const WIDTH: u32 = 256;
const HEIGHT: u32 = 224;
const TONE_HZ: f32 = 440.0;

macro_rules! say {
    ($($t:tt)*) => {{
        let line = format!($($t)*);
        #[cfg(target_arch = "wasm32")]
        web_sys::console::log_1(&line.into());
        #[cfg(not(target_arch = "wasm32"))]
        println!("{line}");
    }};
}

enum UserEvent {
    PixelsReady(Pixels<'static>),
}

struct App {
    proxy: EventLoopProxy<UserEvent>,
    window: Option<Arc<Window>>,
    pixels: Option<Pixels<'static>>,
    audio: Option<cpal::Stream>,
    audio_samples: Arc<AtomicU64>,
    gilrs: Option<gilrs::Gilrs>,
    frames: u64,
    key_events: u64,
    gamepad_events: u64,
    square: (i32, i32),
    held: [bool; 4], // left, right, up, down
    smoke_seconds: Option<f64>,
    #[cfg(not(target_arch = "wasm32"))]
    started: std::time::Instant,
}

impl App {
    fn new(proxy: EventLoopProxy<UserEvent>, smoke_seconds: Option<f64>) -> Self {
        let gilrs = match gilrs::Gilrs::new() {
            Ok(gilrs) => Some(gilrs),
            Err(error) => {
                say!("gilrs: no gamepad support here: {error}");
                None
            }
        };
        Self {
            proxy,
            window: None,
            pixels: None,
            audio: None,
            audio_samples: Arc::new(AtomicU64::new(0)),
            gilrs,
            frames: 0,
            key_events: 0,
            gamepad_events: 0,
            square: (120, 100),
            held: [false; 4],
            smoke_seconds,
            #[cfg(not(target_arch = "wasm32"))]
            started: std::time::Instant::now(),
        }
    }

    fn start_tone(&mut self) {
        if self.audio.is_some() {
            return;
        }
        match tone(self.audio_samples.clone()) {
            Ok(stream) => {
                say!("cpal: the tone is playing");
                self.audio = Some(stream);
            }
            Err(error) => say!("cpal: {error}"),
        }
    }

    fn poll_gamepads(&mut self) {
        let Some(gilrs) = self.gilrs.as_mut() else {
            return;
        };
        while let Some(event) = gilrs.next_event() {
            self.gamepad_events += 1;
            say!("gilrs: {:?}", event.event);
            use gilrs::{Axis, Button, EventType};
            let (dx, dy) = match event.event {
                EventType::ButtonPressed(Button::DPadLeft, _) => (-8, 0),
                EventType::ButtonPressed(Button::DPadRight, _) => (8, 0),
                EventType::ButtonPressed(Button::DPadUp, _) => (0, -8),
                EventType::ButtonPressed(Button::DPadDown, _) => (0, 8),
                EventType::AxisChanged(Axis::LeftStickX, value, _) => ((value * 4.0) as i32, 0),
                EventType::AxisChanged(Axis::LeftStickY, value, _) => (0, (-value * 4.0) as i32),
                _ => (0, 0),
            };
            self.square.0 += dx;
            self.square.1 += dy;
        }
    }

    fn draw(&mut self) {
        let Some(pixels) = self.pixels.as_mut() else {
            return;
        };
        let (left, right, up, down) = (self.held[0], self.held[1], self.held[2], self.held[3]);
        self.square.0 += i32::from(right) * 2 - i32::from(left) * 2;
        self.square.1 += i32::from(down) * 2 - i32::from(up) * 2;
        let (sx, sy) = (
            self.square.0.clamp(0, WIDTH as i32 - 16),
            self.square.1.clamp(0, HEIGHT as i32 - 16),
        );
        self.square = (sx, sy);
        let phase = (self.frames % 256) as u8;
        for (index, pixel) in pixels.frame_mut().chunks_exact_mut(4).enumerate() {
            let x = (index as u32 % WIDTH) as i32;
            let y = (index as u32 / WIDTH) as i32;
            let on_edge = x == 0 || y == 0 || x == WIDTH as i32 - 1 || y == HEIGHT as i32 - 1;
            let in_square = x >= sx && x < sx + 16 && y >= sy && y < sy + 16;
            let colour: [u8; 4] = if on_edge || in_square {
                [255, 255, 255, 255]
            } else {
                [x as u8, y as u8, phase, 255]
            };
            pixel.copy_from_slice(&colour);
        }
        if let Err(error) = pixels.render() {
            say!("pixels: could not render: {error}");
        }
        self.frames += 1;
    }
}

impl ApplicationHandler<UserEvent> for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let attributes = Window::default_attributes()
            .with_title("SIRC frontend prototype")
            .with_inner_size(LogicalSize::new(WIDTH * 3, HEIGHT * 3))
            .with_min_inner_size(LogicalSize::new(WIDTH, HEIGHT));
        // winit makes a canvas on the web but does not put it in the page unless it is asked to.
        #[cfg(target_arch = "wasm32")]
        let attributes = {
            use winit::platform::web::WindowAttributesExtWebSys;
            attributes.with_append(true)
        };
        let window = Arc::new(event_loop.create_window(attributes).unwrap());
        let size = window.inner_size();
        let surface = SurfaceTexture::new(size.width.max(1), size.height.max(1), window.clone());
        let builder = PixelsBuilder::new(WIDTH, HEIGHT, surface);
        // A browser canvas cannot be configured as `bgra8unorm-srgb`, which pixels asks for by default:
        // on the web use the plain format a canvas supports.
        #[cfg(target_arch = "wasm32")]
        let builder = builder.surface_texture_format(wgpu::TextureFormat::Bgra8Unorm);
        self.window = Some(window);

        #[cfg(not(target_arch = "wasm32"))]
        {
            let pixels = pollster::block_on(builder.build_async()).unwrap();
            let _ = self.proxy.send_event(UserEvent::PixelsReady(pixels));
        }
        #[cfg(target_arch = "wasm32")]
        {
            let proxy = self.proxy.clone();
            wasm_bindgen_futures::spawn_local(async move {
                match builder.build_async().await {
                    Ok(pixels) => {
                        let _ = proxy.send_event(UserEvent::PixelsReady(pixels));
                    }
                    Err(error) => say!("pixels: could not start: {error}"),
                }
            });
        }
    }

    fn user_event(&mut self, _: &ActiveEventLoop, event: UserEvent) {
        let UserEvent::PixelsReady(pixels) = event;
        say!("pixels: ready");
        self.pixels = Some(pixels);
        if self.smoke_seconds.is_some() {
            self.start_tone();
        }
        if let Some(window) = &self.window {
            window.request_redraw();
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Resized(size) => {
                if let Some(pixels) = self.pixels.as_mut() {
                    if size.width > 0 && size.height > 0 {
                        let _ = pixels.resize_surface(size.width, size.height);
                    }
                }
            }
            WindowEvent::MouseInput { .. } => self.start_tone(),
            WindowEvent::KeyboardInput { event, .. } => {
                self.key_events += 1;
                self.start_tone();
                let down = event.state == ElementState::Pressed;
                if let PhysicalKey::Code(code) = event.physical_key {
                    match code {
                        KeyCode::ArrowLeft => self.held[0] = down,
                        KeyCode::ArrowRight => self.held[1] = down,
                        KeyCode::ArrowUp => self.held[2] = down,
                        KeyCode::ArrowDown => self.held[3] = down,
                        KeyCode::Escape if down => event_loop.exit(),
                        _ => {}
                    }
                }
            }
            WindowEvent::RedrawRequested => {
                self.poll_gamepads();
                self.draw();
                #[cfg(not(target_arch = "wasm32"))]
                if let Some(seconds) = self.smoke_seconds {
                    if self.started.elapsed().as_secs_f64() >= seconds {
                        event_loop.exit();
                        return;
                    }
                }
                if let Some(window) = &self.window {
                    window.request_redraw();
                }
            }
            _ => {}
        }
    }

    fn exiting(&mut self, _: &ActiveEventLoop) {
        #[cfg(not(target_arch = "wasm32"))]
        let seconds = self.started.elapsed().as_secs_f64();
        #[cfg(target_arch = "wasm32")]
        let seconds: f64 = 0.0;
        say!(
            "done: {} frames ({:.1} a second), {} audio samples played, {} key events, {} gamepad events",
            self.frames,
            self.frames as f64 / seconds.max(f64::EPSILON),
            self.audio_samples.load(Ordering::Relaxed),
            self.key_events,
            self.gamepad_events
        );
    }
}

/// Starts a sine tone on the default output device. The returned stream plays until it is dropped.
fn tone(played: Arc<AtomicU64>) -> Result<cpal::Stream, String> {
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    let device = cpal::default_host()
        .default_output_device()
        .ok_or("there is no output device")?;
    let supported = device
        .default_output_config()
        .map_err(|error| error.to_string())?;
    if supported.sample_format() != cpal::SampleFormat::F32 {
        return Err(format!(
            "the device wants {:?} samples; the prototype only does f32",
            supported.sample_format()
        ));
    }
    let rate = supported.sample_rate() as f32;
    let channels = usize::from(supported.channels());
    say!(
        "cpal: {} at {rate} Hz, {channels} channels",
        device
            .description()
            .map_or_else(|_| "?".into(), |d| d.name().to_string())
    );
    let mut phase = 0.0_f32;
    let stream = device
        .build_output_stream(
            supported.config(),
            move |data: &mut [f32], _| {
                for frame in data.chunks_mut(channels) {
                    let sample = (phase * std::f32::consts::TAU).sin() * 0.1;
                    phase = (phase + TONE_HZ / rate).fract();
                    frame.fill(sample);
                }
                played.fetch_add((data.len() / channels) as u64, Ordering::Relaxed);
            },
            |error| say!("cpal: stream error: {error}"),
            None,
        )
        .map_err(|error| error.to_string())?;
    stream.play().map_err(|error| error.to_string())?;
    Ok(stream)
}

fn main() {
    #[cfg(target_arch = "wasm32")]
    console_error_panic_hook::set_once();

    let smoke_seconds = {
        let mut args = std::env::args().skip_while(|arg| arg != "--smoke").skip(1);
        args.next().and_then(|seconds| seconds.parse::<f64>().ok())
    };
    let event_loop = EventLoop::<UserEvent>::with_user_event().build().unwrap();
    #[allow(unused_mut)] // only the desktop `run_app` needs it mutable
    let mut app = App::new(event_loop.create_proxy(), smoke_seconds);
    #[cfg(not(target_arch = "wasm32"))]
    event_loop.run_app(&mut app).unwrap();
    #[cfg(target_arch = "wasm32")]
    {
        use winit::platform::web::EventLoopExtWebSys;
        event_loop.spawn_app(app);
    }
}
