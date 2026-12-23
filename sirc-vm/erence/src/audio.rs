//! Audio output. A [`Source`] makes the chip's samples as the sound card asks for them, and a
//! [`PlaybackBuffer`] resamples them from the chip's rate to the card's.

use std::sync::{Arc, Mutex, PoisonError};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SizedSample};
use frontend::{PlaybackBuffer, StereoSample};
use sirc_umf::OUTPUT_RATE_HZ;

use crate::preview::SampleSource;

/// What the application needs from an audio back end.
pub trait Audio {
    /// Start playing what `source` makes, in place of anything already playing.
    fn play(&mut self, source: Box<dyn SampleSource>);
    fn stop(&mut self);
    /// Samples of the source heard so far, or `None` when nothing is playing.
    fn position(&self) -> Option<u64>;
    /// Whether what is playing has made the chip miss a deadline.
    fn overrun(&self) -> bool {
        false
    }
}

/// No sound; used when there is no output device, and by tests.
#[derive(Default)]
pub struct NullAudio {
    pub playing: bool,
}

impl Audio for NullAudio {
    fn play(&mut self, _source: Box<dyn SampleSource>) {
        self.playing = true;
    }
    fn stop(&mut self) {
        self.playing = false;
    }
    fn position(&self) -> Option<u64> {
        None
    }
}

/// Samples made at a time, and the most of the card's buffer filled between two top-ups: small
/// enough that a slow card, which takes more of the chip's samples for each of its own, is not
/// left waiting.
const STRETCH: usize = 256;

/// What the sound card's thread works from.
struct Player {
    device_hz: u32,
    buffer: PlaybackBuffer,
    source: Option<Box<dyn SampleSource>>,
    /// Samples of the source put in the buffer.
    made: u64,
    /// Set once the source has no more: the silence after it has been queued.
    ended: bool,
}

impl Player {
    fn new(device_hz: u32) -> Self {
        Self {
            device_hz,
            buffer: PlaybackBuffer::new(chip_hz(), device_hz),
            source: None,
            made: 0,
            ended: false,
        }
    }

    fn play(&mut self, source: Box<dyn SampleSource>) {
        *self = Self {
            source: Some(source),
            ..Self::new(self.device_hz)
        };
    }

    fn stop(&mut self) {
        *self = Self::new(self.device_hz);
    }

    fn position(&self) -> Option<u64> {
        self.source.as_ref()?;
        let waiting = self.buffer.queued() as u64;
        // Once the source has ended, the queue also holds the silence that follows it.
        let silence = if self.ended {
            self.buffer.wanted() as u64
        } else {
            0
        };
        let heard = (self.made + silence).saturating_sub(waiting);
        (!self.ended || heard < self.made).then_some(heard)
    }

    /// Makes enough to keep the buffer at its starting level, which is also more than one
    /// stretch of the card's takes.
    fn top_up(&mut self) {
        let Some(source) = self.source.as_mut() else {
            return;
        };
        let mut frames = Vec::with_capacity(STRETCH);
        while !self.ended && self.buffer.queued() < self.buffer.wanted() {
            frames.clear();
            source.generate(&mut frames, STRETCH);
            self.made += frames.len() as u64;
            let samples: Vec<_> = frames
                .iter()
                .map(|&(left, right)| StereoSample { left, right })
                .collect();
            self.buffer.push(&samples);
            if frames.len() < STRETCH {
                // Silence after the end, so that the last of it is played.
                self.ended = true;
                let silence = vec![StereoSample { left: 0, right: 0 }; self.buffer.wanted()];
                self.buffer.push(&silence);
            }
        }
    }

    fn fill<T>(&mut self, out: &mut [T], channels: usize, value: impl Fn(f32) -> T + Copy) {
        // A card may ask for more at once than the buffer is kept at.
        for part in out.chunks_mut(STRETCH * channels) {
            self.top_up();
            self.buffer.fill(part, channels, value);
        }
    }
}

fn chip_hz() -> u32 {
    OUTPUT_RATE_HZ as u32
}

pub struct CpalAudio {
    player: Arc<Mutex<Player>>,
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
        let format = config.sample_format();
        let stream_config: cpal::StreamConfig = config.into();
        let channels = usize::from(stream_config.channels);
        let shared = Arc::new(Mutex::new(Player::new(stream_config.sample_rate)));
        let stream = match format {
            cpal::SampleFormat::F32 => build::<f32>(&device, stream_config, &shared, channels),
            cpal::SampleFormat::I16 => build::<i16>(&device, stream_config, &shared, channels),
            cpal::SampleFormat::U16 => build::<u16>(&device, stream_config, &shared, channels),
            cpal::SampleFormat::I32 => build::<i32>(&device, stream_config, &shared, channels),
            other => return Err(format!("unsupported sample format {other:?}")),
        }
        .map_err(|e| format!("audio stream: {e}"))?;
        stream.play().map_err(|e| format!("audio start: {e}"))?;
        Ok(Self {
            player: shared,
            _stream: stream,
        })
    }
}

fn build<T>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    player: &Arc<Mutex<Player>>,
    channels: usize,
) -> Result<cpal::Stream, cpal::Error>
where
    T: SizedSample + FromSample<f32>,
{
    let player = Arc::clone(player);
    device.build_output_stream(
        config,
        move |data: &mut [T], _| {
            player.lock().unwrap_or_else(PoisonError::into_inner).fill(
                data,
                channels,
                T::from_sample,
            );
        },
        |e| eprintln!("audio error: {e}"),
        None,
    )
}

impl CpalAudio {
    fn player(&self) -> std::sync::MutexGuard<'_, Player> {
        self.player.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Audio for CpalAudio {
    fn play(&mut self, source: Box<dyn SampleSource>) {
        self.player().play(source);
    }

    fn stop(&mut self) {
        self.player().stop();
    }

    fn position(&self) -> Option<u64> {
        self.player().position()
    }

    fn overrun(&self) -> bool {
        self.player().source.as_ref().is_some_and(|s| s.overrun())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A source of `left` samples, each one more than the last.
    struct Ramp {
        next: i16,
        left: usize,
    }

    impl SampleSource for Ramp {
        fn generate(&mut self, out: &mut Vec<(i16, i16)>, frames: usize) {
            for _ in 0..frames.min(self.left) {
                out.push((self.next, 0));
                self.next += 1;
                self.left -= 1;
            }
        }
    }

    /// The left channel of the next `frames` of the card, as the chip's sample values.
    fn hear(player: &mut Player, frames: usize) -> Vec<i32> {
        let mut out = vec![0.0_f32; frames * 2];
        player.fill(&mut out, 2, |level| level);
        out.chunks(2).map(|f| (f[0] * 32768.0) as i32).collect()
    }

    #[test]
    fn samples_are_heard_in_order_and_the_position_counts_them() {
        let mut player = Player::new(chip_hz());
        assert_eq!(player.position(), None);
        player.play(Box::new(Ramp {
            next: 0,
            left: 30_000,
        }));
        assert_eq!(player.position(), Some(0));
        // Far more at once than the buffer is kept at.
        let heard = hear(&mut player, 20_000);
        assert_eq!(heard, (0..20_000).collect::<Vec<_>>());
        assert_eq!(player.position(), Some(20_000));
    }

    #[test]
    fn a_source_that_ends_is_heard_to_its_last_sample_and_then_stops() {
        let mut player = Player::new(chip_hz());
        player.play(Box::new(Ramp { next: 1, left: 100 }));
        let heard = hear(&mut player, 300);
        assert_eq!(heard[..100], (1..=100).collect::<Vec<_>>());
        assert!(heard[100..].iter().all(|&v| v == 0));
        assert_eq!(player.position(), None);
    }

    #[test]
    fn a_slow_card_is_not_left_with_gaps() {
        let mut player = Player::new(8_000);
        player.play(Box::new(Ramp {
            next: 0,
            left: 30_000,
        }));
        hear(&mut player, 4000);
        assert_eq!(player.buffer.gaps(), 0);
    }

    #[test]
    fn stopping_and_playing_again_starts_from_the_beginning() {
        let mut player = Player::new(48_000);
        player.play(Box::new(Ramp {
            next: 5,
            left: 10_000,
        }));
        hear(&mut player, 1000);
        player.stop();
        assert_eq!(player.position(), None);
        assert!(hear(&mut player, 100).iter().all(|&v| v == 0));
        player.play(Box::new(Ramp {
            next: 7,
            left: 10_000,
        }));
        assert_eq!(hear(&mut player, 1)[0], 7);
    }
}
