//! Live audio: the console's samples played on the host's default output device with `cpal`.
//!
//! The simulation makes samples at the console's rate (about 32 kHz) in the thread that runs it,
//! and the sound card asks for them at its own rate, from a thread of its own. `PlaybackBuffer`
//! sits between the two: it keeps the samples that have been made, and hands the card the ones it
//! asks for, resampled to its rate by linear interpolation. It knows nothing about `cpal`, so it is
//! tested without a sound card. `LiveAudio` is the part that opens the device.
//!
//! The simulation is held to the console's frame rate by the window, so the two clocks agree to
//! within the drift between them. The buffer absorbs that: samples that would make it longer than a
//! quarter of a second are dropped from the old end, and a card that runs dry is given silence until
//! a short stretch has built up again, so an underrun is one gap and not a stutter.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, PoisonError};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample, Stream, StreamConfig};
use frontend::{AudioSink, FrontendError, StereoSample};
use log::warn;

/// The most that is kept, in milliseconds of the console's samples.
const LONGEST_QUEUE_MS: u32 = 250;
/// How much is wanted before playback starts, or starts again after running dry, in milliseconds.
const PREFILL_MS: u32 = 60;

/// The samples made and not yet played, and how they are turned into the card's samples.
#[derive(Debug)]
pub struct PlaybackBuffer {
    queue: VecDeque<StereoSample>,
    /// Console samples used for each sample sent to the card.
    step: f64,
    /// How far between the first two queued samples the next output sample is, from 0 up to 1.
    position: f64,
    longest: usize,
    prefill: usize,
    primed: bool,
    dropped: u64,
    gaps: u64,
}

impl PlaybackBuffer {
    /// A buffer for samples made at `source_hz`, played by a card that runs at `device_hz`.
    ///
    /// # Panics
    /// Panics if either rate is zero.
    #[must_use]
    pub fn new(source_hz: u32, device_hz: u32) -> Self {
        assert!(source_hz > 0 && device_hz > 0, "the rates are not zero");
        let samples_in = |ms: u32| {
            usize::try_from(u64::from(source_hz) * u64::from(ms) / 1000).unwrap_or(usize::MAX)
        };
        Self {
            queue: VecDeque::new(),
            step: f64::from(source_hz) / f64::from(device_hz),
            position: 0.0,
            longest: samples_in(LONGEST_QUEUE_MS),
            prefill: samples_in(PREFILL_MS),
            primed: false,
            dropped: 0,
            gaps: 0,
        }
    }

    /// Adds samples made by the simulation. If there are more than the buffer keeps, the oldest go.
    pub fn push(&mut self, samples: &[StereoSample]) {
        self.queue.extend(samples);
        if self.queue.len() > self.longest {
            let excess = self.queue.len() - self.longest;
            self.queue.drain(..excess);
            self.dropped += excess as u64;
        }
    }

    /// Samples thrown away because the card was slower than the simulation.
    #[must_use]
    pub const fn dropped(&self) -> u64 {
        self.dropped
    }

    /// Times the card ran dry.
    #[must_use]
    pub const fn gaps(&self) -> u64 {
        self.gaps
    }

    /// How many samples are waiting.
    #[must_use]
    pub fn queued(&self) -> usize {
        self.queue.len()
    }

    /// Fills `out`, `channels` values to a sample: left then right, with nothing in any more
    /// channels, or the two averaged if there is only one.
    ///
    /// # Panics
    /// Panics if `channels` is zero.
    pub fn fill<T: SizedSample + FromSample<f32>>(&mut self, out: &mut [T], channels: usize) {
        assert!(channels > 0, "the card has a channel");
        for frame in out.chunks_mut(channels) {
            let (left, right) = self.next_sample();
            for (index, value) in frame.iter_mut().enumerate() {
                let level = match (channels, index) {
                    (1, _) => f32::midpoint(left, right),
                    (_, 0) => left,
                    (_, 1) => right,
                    _ => 0.0,
                };
                *value = T::from_sample(level);
            }
        }
    }

    /// The next sample for the card, as levels between -1 and 1.
    fn next_sample(&mut self) -> (f32, f32) {
        if !self.primed {
            if self.queue.len() < self.prefill.max(2) {
                return (0.0, 0.0);
            }
            self.primed = true;
        }
        let (Some(&first), Some(&second)) = (self.queue.front(), self.queue.get(1)) else {
            // Dry: wait until a little has built up, so that it is one gap and not a stutter.
            self.primed = false;
            self.gaps += 1;
            return (0.0, 0.0);
        };
        let position = self.position;
        let blend = |a: i16, b: i16| {
            let (a, b) = (f64::from(a), f64::from(b));
            let level = (b - a).mul_add(position, a) / 32768.0;
            // Between -1 and 1, so nothing is lost by the narrower type.
            #[allow(clippy::cast_possible_truncation)]
            let level = level as f32;
            level
        };
        let level = (
            blend(first.left, second.left),
            blend(first.right, second.right),
        );
        self.position += self.step;
        // A step of more than one (the card slower than the console) uses several samples at once.
        let used = self.position.floor();
        self.position -= used;
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        self.queue.drain(..(used as usize).min(self.queue.len()));
        level
    }
}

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
                buffer
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .fill(out, channels);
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

    fn sample(left: i16, right: i16) -> StereoSample {
        StereoSample { left, right }
    }

    /// A buffer that is ready to play: `count` samples queued at the same rate as the card.
    fn primed(source: u32, device: u32, samples: &[StereoSample]) -> PlaybackBuffer {
        let mut buffer = PlaybackBuffer::new(source, device);
        buffer.prefill = 2;
        buffer.push(samples);
        buffer
    }

    fn play(buffer: &mut PlaybackBuffer, frames: usize) -> Vec<f32> {
        let mut out = vec![0.0_f32; frames * 2];
        buffer.fill(&mut out, 2);
        out
    }

    #[test]
    fn at_the_same_rate_the_samples_come_out_unchanged_as_levels() {
        let mut buffer = primed(
            8_000,
            8_000,
            &[sample(16384, -16384), sample(-32768, 8192), sample(0, 0)],
        );
        assert_eq!(play(&mut buffer, 2), [0.5, -0.5, -1.0, 0.25]);
    }

    #[test]
    fn at_twice_the_rate_each_gap_between_samples_is_half_filled() {
        let mut buffer = primed(
            8_000,
            16_000,
            &[sample(0, 0), sample(16384, -16384), sample(0, 0)],
        );
        assert_eq!(
            play(&mut buffer, 4),
            [0.0, 0.0, 0.25, -0.25, 0.5, -0.5, 0.25, -0.25]
        );
    }

    #[test]
    fn at_half_the_rate_every_other_sample_is_used() {
        let samples: Vec<_> = (0..8).map(|i| sample(i * 4096, 0)).collect();
        let mut buffer = primed(16_000, 8_000, &samples);
        let out = play(&mut buffer, 3);
        assert_eq!(out, [0.0, 0.0, 0.25, 0.0, 0.5, 0.0]);
    }

    #[test]
    fn a_rate_that_does_not_divide_uses_samples_in_proportion() {
        let samples = vec![sample(1000, 1000); 40_000];
        let mut buffer = PlaybackBuffer::new(31_960, 48_000);
        buffer.longest = 40_000;
        buffer.prefill = 2;
        buffer.push(&samples);
        let before = buffer.queued();
        let _ = play(&mut buffer, 48_000);
        let used = before - buffer.queued();
        assert!(
            (31_958..=31_961).contains(&used),
            "{used} samples for a second"
        );
    }

    #[test]
    fn a_card_that_runs_dry_gets_silence_and_waits_for_a_little_to_build_up() {
        let mut buffer = PlaybackBuffer::new(1_000, 1_000);
        buffer.push(&[sample(16384, 16384), sample(16384, 16384)]);
        // Not enough to start with: the prefill is 60 ms, which is 60 samples here.
        assert_eq!(play(&mut buffer, 2), [0.0; 4]);
        assert_eq!(buffer.gaps(), 0, "waiting to start is not a gap");
        buffer.push(&[sample(16384, 16384); 70]);
        assert_eq!(play(&mut buffer, 1), [0.5, 0.5]);
        // Play it all: the last sample cannot be blended with a next, so the card runs dry.
        let out = play(&mut buffer, 80);
        assert!(out[..2 * 60].iter().all(|&v| (v - 0.5).abs() < 1e-6));
        assert_eq!(buffer.gaps(), 1);
        buffer.push(&[sample(16384, 16384); 10]);
        assert_eq!(
            play(&mut buffer, 1),
            [0.0, 0.0],
            "still waiting for the prefill"
        );
    }

    #[test]
    fn more_than_a_quarter_second_drops_the_oldest() {
        let mut buffer = PlaybackBuffer::new(1_000, 1_000);
        let samples: Vec<_> = (0..300).map(|i| sample(i, 0)).collect();
        buffer.push(&samples);
        assert_eq!(buffer.queued(), 250);
        assert_eq!(buffer.dropped(), 50);
        assert_eq!(
            buffer.queue.front(),
            Some(&sample(50, 0)),
            "the newest are kept"
        );
    }

    #[test]
    fn a_mono_card_gets_the_two_channels_averaged_and_a_wide_one_gets_silence_beyond_them() {
        let mut mono = primed(
            8_000,
            8_000,
            &[sample(16384, 0), sample(0, 0), sample(0, 0)],
        );
        let mut out = [0.0_f32; 1];
        mono.fill(&mut out, 1);
        assert_eq!(out, [0.25]);

        let mut wide = primed(
            8_000,
            8_000,
            &[sample(16384, -16384), sample(0, 0), sample(0, 0)],
        );
        let mut out = [9.0_f32; 4];
        wide.fill(&mut out, 4);
        assert_eq!(out, [0.5, -0.5, 0.0, 0.0]);
    }

    #[test]
    fn a_card_that_takes_integers_gets_them_scaled() {
        let mut buffer = primed(
            8_000,
            8_000,
            &[sample(16384, -16384), sample(0, 0), sample(0, 0)],
        );
        let mut out = [0_i16; 2];
        buffer.fill(&mut out, 2);
        assert_eq!(out, [16384, -16384]);
    }
}
