# ADR: the frontend toolkit (E4.1)

Status: proposed. It needs the owner's agreement before the frontend work (E4.3, E5.8, E10.6, E12) builds on it.

## The question

The simulator needs a window with a scaled picture, sound output, keyboard and gamepad input and frame pacing, on the
desktop and in a browser (E12). The chips talk to it through the `Frontend` trait (E4.2, issue 586), so the toolkit sits
behind that trait and can be changed later. The roadmap recommended winit, pixels, cpal and gilrs, from a compile-only
spike. This records what a running prototype showed.

## What was built

[frontend-prototype/](frontend-prototype/) is one program, built for the desktop and for `wasm32-unknown-unknown` (with
`trunk`). It shows a 256x224 framebuffer (a gradient, a border and a square) scaled into a resizable window, plays a
440 Hz tone, and moves the square from the arrow keys and from a gamepad.

| | Version | Used for |
| --- | --- | --- |
| `winit` | 0.30.13 | Window, events, keyboard. The 0.31 line is still a beta |
| `pixels` | 0.17.2 | Scaling the framebuffer to the window, on `wgpu` |
| `cpal` | 0.18.2 | Audio output |
| `gilrs` | 0.11.2 | Gamepads |

## What was measured and seen

- **Desktop (macOS, release build):** the window opened, the framebuffer was scaled into it, and frames were presented at
  57.8 a second over 8 seconds on a 60 Hz display (the presentation is paced by the display's vsync). The tone played on the
  built-in speakers: 341,504 samples consumed in 8 seconds is 42.7 kHz, close to the device's 44.1 kHz given that the
  stream starts after the first frame. cpal reported one buffer underrun when the stream started.
- **Browser (the desktop app's built-in browser, with WebGPU available):** the same code, built with `trunk`, showed the picture, started the tone on
  the first click (Web Audio, 48 kHz where the desktop was 44.1 kHz), and moved the square while an arrow key was held.
- **Size:** the desktop release binary is 6.8 MB; the browser build is 3.07 MB of wasm (1.14 MB gzipped) plus a 148 KB
  JavaScript shim. The dependency tree is 127 crates on the desktop and 110 for the browser.
- **Not tested:** a gamepad. `gilrs` started without error on both targets, but no gamepad was attached, so no button
  events were seen. The prototype's mapping of the D-pad and the left stick is untested. Integer scaling (as against a
  fractional scale) was not examined, nor were Windows and Linux, nor browsers other than the one used.
- **Not compared:** the alternatives below were not built; they are reasoned about, not measured.

## What went wrong on the way (and is now known)

These cost time, and the frontend work should start from them:

1. **`pixels` 0.17 uses `wgpu` 29, but the current `wgpu` is 31.** A browser build that adds its own `wgpu` (to turn on the
   `webgl` feature) must name the same version as `pixels`, or two copies are linked and `wasm-bindgen` fails with "name
   exported multiple times". `pixels` lags `wgpu`; that is the main maintenance risk of this choice.
2. **A canvas cannot be configured as `bgra8unorm-srgb`, which `pixels` asks for by default.** On a browser with WebGPU the
   program panics at start. `PixelsBuilder::surface_texture_format(Bgra8Unorm)` fixes it.
3. **`winit` creates a canvas on the web but does not add it to the page** unless the window attributes say
   `with_append(true)`.
4. **Surface creation is asynchronous on the web**, so the framebuffer is built in a task and handed to the event loop as a
   user event. It is a few lines, but it shapes how the frontend starts up.
5. **A browser will not play sound before a gesture.** The stream was started on the first click or key press. The
   frontend must treat "audio not started yet" as a normal state, and the device's sample rate is not fixed (44.1 kHz and
   48 kHz both turned up), so the console's own sample rate needs resampling to the device's.
6. **Pacing:** the display's refresh (60 Hz) is not the console's frame rate (set by the region, and not the same number as the display's).
   Letting vsync pace the frames drifts against the audio. E4.3 has to decide what the clock is (the audio device's
   consumption is the usual answer) and how a frame is repeated or dropped.

## The alternatives, briefly

- **`minifb` (what the simulator has now):** a window and a buffer only. No audio, no gamepad, no browser build, and a poll
  of its window must run `update` to see events (the issue found in review of E4.2).
- **SDL2:** all of it in one library, but it is a C dependency, its browser support is through Emscripten and not
  `wasm-bindgen`, and the repository's CI and the wasm goal (E12) would have to carry it.
- **A framework (`macroquad`, `ggez`, `bevy`):** each does all four jobs, but each owns the main loop and the frame, which
  fights a simulator that has to own its own clock.

## Decision proposed

Use `winit` 0.30, `pixels` 0.17, `cpal` 0.18 and `gilrs` 0.11, behind the `Frontend` trait, as the roadmap recommended.

- Keep the toolkits out of the core crates: they are in the frontend backends only (E4.3 and E5.8), and the `frontend`
  crate stays dependency-free, so the browser build of the core (E12.2) does not depend on them.
- Pin `wgpu` to the version `pixels` uses wherever the browser build names it, and set the surface format as in point 2.
- If `pixels` falls too far behind `wgpu` or `winit`, drawing to a `wgpu` surface directly is a small replacement behind the
  same trait, because the frontend only needs to copy a framebuffer to the window.
- `winit` 0.31 and the other toolkits can be revisited when 0.31 is stable; nothing in the chips depends on the choice.

## Consequences for the other issues

- **E4.3 (windowed backend, pacing):** starts from the prototype, and decides the clock (point 6).
- **E5.8 (live audio and `--audio-wav`):** the audio stream, a ring buffer with a prefill (for the startup underrun) and
  resampling to the device's rate.
- **E10.6 (align the toolkit choices, issue 633):** this table is the list. The result: ERENCE (`erence`) plays its
  preview through `cpal` 0.18, the same version and the same open-then-`build_output_stream` calls as `frontend_window`
  (it was on 0.15), and its sample formats are the same four (`f32`, `i16`, `u16`, `i32`). It does not use `winit`,
  `pixels` or `gilrs`, because it is a terminal program (`ratatui` and `crossterm`, which only `erence`
  depends on), so it has no window to pace. For now it keeps its own player and does not share `frontend_window`'s
  `PlaybackBuffer`, because ERENCE plays a finished render from memory and jumps back at a loop point, while the simulator
  streams samples as they are made. Issue 747 would have the preview stream too, and that is a reason to share the buffer
  while ERENCE stays a terminal program: the buffer needs no window, though it would have to move out of the
  `frontend_window` crate, which depends on `winit` and `pixels`.
- **E12:** the browser build was shown to work for the frontend; the core crate's build for wasm is separate.
- **A dependency note for the PR that adds them:** four direct dependencies, a fifth (`wgpu`) named in the browser build to
  pin it, and `pollster` and the `wasm-bindgen` crates in the prototype only. The prototype adds nothing to the workspace.
