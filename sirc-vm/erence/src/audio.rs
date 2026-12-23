//! Audio output. The model renders ahead of time into a buffer; the player resamples it from the
//! chip's output rate to the sound card's rate and plays it, optionally repeating a range.

use std::sync::{Arc, Mutex};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SizedSample};
use sirc_umf::OUTPUT_RATE_HZ;

/// What the application needs from an audio back end.
pub trait Audio {
    /// Start playing `frames` (stereo, at the chip's rate). With `wrap`, jump from `wrap.1` back
    /// to `wrap.0` forever.
    fn play(&mut self, frames: Vec<(i16, i16)>, wrap: Option<(usize, usize)>);
    fn stop(&mut self);
    /// Current position in chip frames, or `None` when nothing is playing.
    fn position(&self) -> Option<usize>;
}

/// No sound; used when there is no output device, and by tests.
#[derive(Default)]
pub struct NullAudio {
    pub last_len: Option<usize>,
    pub playing: bool,
}

impl Audio for NullAudio {
    fn play(&mut self, frames: Vec<(i16, i16)>, _wrap: Option<(usize, usize)>) {
        self.last_len = Some(frames.len());
        self.playing = true;
    }
    fn stop(&mut self) {
        self.playing = false;
    }
    fn position(&self) -> Option<usize> {
        None
    }
}

#[derive(Default)]
struct Shared {
    frames: Vec<(i16, i16)>,
    wrap: Option<(usize, usize)>,
    /// Position in chip frames (fractional).
    pos: f64,
    playing: bool,
}

pub struct CpalAudio {
    shared: Arc<Mutex<Shared>>,
    _stream: cpal::Stream,
}

impl CpalAudio {
    /// Open the default output device.
    ///
    /// # Errors
    /// Returns a message if there is no usable output device.
    pub fn new() -> Result<Self, String> {
        let host = cpal::default_host();
        let device = host
            .default_output_device()
            .ok_or("no audio output device")?;
        let config = device
            .default_output_config()
            .map_err(|e| format!("audio config: {e}"))?;
        let shared = Arc::new(Mutex::new(Shared::default()));
        let format = config.sample_format();
        let stream_config: cpal::StreamConfig = config.into();
        let channels = usize::from(stream_config.channels);
        let step = OUTPUT_RATE_HZ / f64::from(stream_config.sample_rate);
        let stream = match format {
            cpal::SampleFormat::F32 => {
                build::<f32>(&device, stream_config, &shared, channels, step)
            }
            cpal::SampleFormat::I16 => {
                build::<i16>(&device, stream_config, &shared, channels, step)
            }
            cpal::SampleFormat::U16 => {
                build::<u16>(&device, stream_config, &shared, channels, step)
            }
            cpal::SampleFormat::I32 => {
                build::<i32>(&device, stream_config, &shared, channels, step)
            }
            other => return Err(format!("unsupported sample format {other:?}")),
        }
        .map_err(|e| format!("audio stream: {e}"))?;
        stream.play().map_err(|e| format!("audio start: {e}"))?;
        Ok(Self {
            shared,
            _stream: stream,
        })
    }
}

fn build<T>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    shared: &Arc<Mutex<Shared>>,
    channels: usize,
    step: f64,
) -> Result<cpal::Stream, cpal::Error>
where
    T: SizedSample + FromSample<f32>,
{
    let shared = Arc::clone(shared);
    device.build_output_stream(
        config,
        move |data: &mut [T], _| {
            let Ok(mut st) = shared.lock() else {
                data.fill(T::from_sample(0.0));
                return;
            };
            for frame in data.chunks_mut(channels) {
                let (l, r) = next_sample(&mut st, step);
                for (i, out) in frame.iter_mut().enumerate() {
                    *out = T::from_sample(match i {
                        0 => l,
                        1 => r,
                        _ => 0.0,
                    });
                }
            }
        },
        |e| eprintln!("audio error: {e}"),
        None,
    )
}

/// Next output sample, linearly interpolated between chip frames.
fn next_sample(st: &mut Shared, step: f64) -> (f32, f32) {
    if !st.playing || st.frames.is_empty() {
        return (0.0, 0.0);
    }
    let i = st.pos as usize;
    // The frame after the last one of a repeated range is the first one of it.
    let next = match st.wrap {
        Some((start, end)) if i + 1 >= end => start,
        _ => i + 1,
    };
    if i >= st.frames.len() || next >= st.frames.len() {
        st.playing = false;
        return (0.0, 0.0);
    }
    let frac = (st.pos - i as f64) as f32;
    let (a, b) = (st.frames[i], st.frames[next]);
    let mix = |x: i16, y: i16| (f32::from(x) + (f32::from(y) - f32::from(x)) * frac) / 32768.0;
    let out = (mix(a.0, b.0), mix(a.1, b.1));
    st.pos += step;
    if let Some((start, end)) = st.wrap {
        // One step can be longer than a very short range, and cross it more than once.
        if st.pos >= end as f64 && end > start {
            st.pos = start as f64 + (st.pos - start as f64) % (end - start) as f64;
        }
    }
    out
}

impl Audio for CpalAudio {
    fn play(&mut self, frames: Vec<(i16, i16)>, wrap: Option<(usize, usize)>) {
        if let Ok(mut st) = self.shared.lock() {
            st.frames = frames;
            st.wrap = wrap;
            st.pos = 0.0;
            st.playing = true;
        }
    }

    fn stop(&mut self) {
        if let Ok(mut st) = self.shared.lock() {
            st.playing = false;
        }
    }

    fn position(&self) -> Option<usize> {
        let st = self.shared.lock().ok()?;
        st.playing.then_some(st.pos as usize)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wraps_back_to_the_loop_start() {
        let frames: Vec<(i16, i16)> = (0..100).map(|i| (i as i16 * 100, 0)).collect();
        let mut st = Shared {
            frames,
            wrap: Some((20, 40)),
            pos: 0.0,
            playing: true,
        };
        for _ in 0..45 {
            next_sample(&mut st, 1.0);
        }
        assert!(st.playing);
        assert!((20.0..40.0).contains(&st.pos), "pos {}", st.pos);
    }

    #[test]
    fn a_wrap_at_the_end_of_the_buffer_keeps_playing() {
        let frames: Vec<(i16, i16)> = (0..100).map(|i| (i as i16 * 100, 0)).collect();
        let mut st = Shared {
            frames,
            wrap: Some((20, 100)),
            pos: 99.0,
            playing: true,
        };
        // Half way from the last frame back to the start of the range.
        st.pos = 99.5;
        let (left, _) = next_sample(&mut st, 1.0);
        assert!(
            (left - (9900.0 + 2000.0) / 2.0 / 32768.0).abs() < 1e-6,
            "{left}"
        );
        // A card that is faster than the chip, over many passes.
        for _ in 0..1000 {
            next_sample(&mut st, 0.6658);
        }
        assert!(st.playing);
        assert!((20.0..100.0).contains(&st.pos), "pos {}", st.pos);
    }

    #[test]
    fn a_range_shorter_than_one_step_keeps_playing() {
        let mut st = Shared {
            frames: vec![(100, 100); 10],
            wrap: Some((9, 10)),
            pos: 0.0,
            playing: true,
        };
        // An 8 kHz card takes four chip frames at a time.
        for _ in 0..100 {
            next_sample(&mut st, 3.995);
        }
        assert!(st.playing);
        assert!((9.0..10.0).contains(&st.pos), "pos {}", st.pos);
    }

    #[test]
    fn stops_at_the_end_without_a_wrap() {
        let mut st = Shared {
            frames: vec![(0, 0); 10],
            wrap: None,
            pos: 0.0,
            playing: true,
        };
        for _ in 0..20 {
            next_sample(&mut st, 1.0);
        }
        assert!(!st.playing);
    }
}
