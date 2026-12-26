//! Live audio: the console's samples played on the host's default output device with `cpal`.
//!
//! The simulation makes samples at the console's rate (about 32 kHz) in the thread that runs it,
//! and the sound card asks for them at its own rate, from a thread of its own. A
//! `frontend_base::PlaybackBuffer` sits between the two, and `LiveAudio` opens the device and feeds it.
//!
//! The simulation is held to the console's frame rate by the window, so the two clocks agree to
//! within the drift between them, which the buffer absorbs.

use std::sync::{Arc, Mutex, PoisonError};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample, Stream, StreamConfig};
use frontend_base::{AudioSink, FrontendError, PlaybackBuffer, StereoSample};
use log::warn;

/// The host's default output device, playing what the console makes.
pub struct LiveAudio {
    buffer: Arc<Mutex<PlaybackBuffer>>,
    /// Playing stops when this is dropped.
    _stream: Stream,
}

impl std::fmt::Debug for LiveAudio {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LiveAudio").finish_non_exhaustive()
    }
}

impl LiveAudio {
    /// Opens the default output device and starts it playing, for samples made at `source_hz`.
    ///
    /// # Errors
    /// Fails if there is no output device, or it cannot be opened in a format that is handled here.
    pub fn open(source_hz: u32) -> Result<Self, FrontendError> {
        let fail = |what: &str, error: &dyn std::fmt::Display| {
            FrontendError(format!("audio: {what}: {error}"))
        };
        let device = cpal::default_host()
            .default_output_device()
            .ok_or_else(|| FrontendError("audio: there is no output device".to_owned()))?;
        let config = device
            .default_output_config()
            .map_err(|error| fail("the device has no usable output format", &error))?;
        let format = config.sample_format();
        let config: StreamConfig = config.into();
        let channels = usize::from(config.channels);
        let buffer = Arc::new(Mutex::new(PlaybackBuffer::new(
            source_hz,
            config.sample_rate,
        )));

        let stream = match format {
            SampleFormat::F32 => build::<f32>(&device, config, channels, &buffer),
            SampleFormat::I16 => build::<i16>(&device, config, channels, &buffer),
            SampleFormat::U16 => build::<u16>(&device, config, channels, &buffer),
            SampleFormat::I32 => build::<i32>(&device, config, channels, &buffer),
            other => Err(FrontendError(format!(
                "audio: the device wants {other} samples, which are not handled"
            ))),
        }?;
        stream
            .play()
            .map_err(|error| fail("the stream would not start", &error))?;
        Ok(Self {
            buffer,
            _stream: stream,
        })
    }
}

fn build<T: SizedSample + FromSample<f32>>(
    device: &cpal::Device,
    config: StreamConfig,
    channels: usize,
    buffer: &Arc<Mutex<PlaybackBuffer>>,
) -> Result<Stream, FrontendError> {
    let buffer = Arc::clone(buffer);
    device
        .build_output_stream(
            config,
            move |out: &mut [T], _| {
                buffer.lock().unwrap_or_else(PoisonError::into_inner).fill(
                    out,
                    channels,
                    T::from_sample,
                );
            },
            |error| warn!("audio stream: {error}"),
            None,
        )
        .map_err(|error| FrontendError(format!("audio: the stream could not be made: {error}")))
}

impl AudioSink for LiveAudio {
    fn push_audio(&mut self, samples: &[StereoSample]) {
        self.buffer
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(samples);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cpal::Sample;

    #[test]
    fn a_card_that_takes_integers_gets_them_scaled() {
        let mut buffer = PlaybackBuffer::new(8_000, 8_000);
        // More than the buffer waits for before it starts.
        buffer.push(
            &[StereoSample {
                left: 16384,
                right: -16384,
            }; 1_000],
        );
        let mut out = [0_i16; 2];
        buffer.fill(&mut out, 2, i16::from_sample);
        assert_eq!(out, [16384, -16384]);
    }
}
