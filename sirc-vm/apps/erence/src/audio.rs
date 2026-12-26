//! Audio output. A thread of its own has a [`SampleSource`] make the chip's samples a little ahead
//! of the sound card, and a [`PlaybackBuffer`] resamples them from the chip's rate to the card's.
//! The card's callback only takes what is there: it has too little time to run the chip in.

use std::collections::VecDeque;
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SizedSample};
use frontend_base::{PlaybackBuffer, StereoSample};
use sirc_umf::song::{Song, CHANNELS};
use sirc_umf::OUTPUT_RATE_HZ;

use crate::preview::SampleSource;
use crate::preview::{kept, RowMove};

/// What the application needs from an audio back end.
pub trait Audio {
    /// Start playing what `source` makes, in place of anything already playing.
    fn play(&mut self, source: Box<dyn SampleSource>);
    fn stop(&mut self);
    /// Samples of the source heard so far, or `None` when nothing is playing.
    fn position(&self) -> Option<u64>;
    /// The row being heard.
    fn row(&mut self) -> Option<usize> {
        None
    }
    /// Passes an edit on to what is playing.
    fn update(&mut self, _song: &Song, _mute: [bool; CHANNELS], _moves: &[RowMove]) {}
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

/// Samples made at a time.
const STRETCH: usize = 256;
/// How many times the buffer's starting level is kept queued: enough for a card that takes a lot
/// at once, and for the feeding thread to be late.
const AHEAD: usize = 2;
/// How long the feeding thread sleeps when the buffer is full.
const NAP: Duration = Duration::from_millis(5);

/// What the sound card's callback, the feeding thread and the editor all see.
struct Shared {
    device_hz: u32,
    buffer: PlaybackBuffer,
    /// Counts the plays and stops, so that samples of an earlier source are not queued.
    number: u64,
    playing: bool,
    /// Samples of the source put in the buffer.
    made: u64,
    /// Set once the source has no more: the silence after it has been queued.
    ended: bool,
    overrun: bool,
    /// Rows queued and not yet heard, after the one being heard.
    rows: VecDeque<(u64, usize)>,
}

impl Shared {
    fn new(device_hz: u32) -> Self {
        Self {
            device_hz,
            buffer: PlaybackBuffer::new(chip_hz(), device_hz),
            number: 0,
            playing: false,
            made: 0,
            ended: false,
            overrun: false,
            rows: VecDeque::new(),
        }
    }

    /// Empties the buffer for another source, and returns the number to feed it under.
    fn start(&mut self) -> u64 {
        self.stop();
        self.playing = true;
        self.number
    }

    fn stop(&mut self) {
        *self = Self {
            number: self.number + 1,
            ..Self::new(self.device_hz)
        };
    }

    fn position(&self) -> Option<u64> {
        if !self.playing {
            return None;
        }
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

    /// Keeps the rows waiting to be heard on the same music.
    fn move_rows(&mut self, moves: &[RowMove]) {
        for (_, row) in &mut self.rows {
            *row = kept(*row, moves);
        }
    }

    fn row(&mut self) -> Option<usize> {
        let heard = self.position()?;
        while self.rows.get(1).is_some_and(|&(at, _)| at <= heard) {
            self.rows.pop_front();
        }
        self.rows.front().map(|&(_, row)| row)
    }
}

fn lock(shared: &Mutex<Shared>) -> MutexGuard<'_, Shared> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A source to feed from, and the number it was started under.
type Start = (u64, Box<dyn SampleSource>);

/// What the editor asks of the feeding thread.
enum Command {
    Play(Start),
    /// An edit for the source started under this number.
    Update(u64, Box<Song>, [bool; CHANNELS], Vec<RowMove>),
}

/// The feeding thread's side.
#[derive(Default)]
struct Feeder {
    source: Option<Start>,
}

impl Feeder {
    /// Makes one stretch and queues it, if more is wanted. The lock is not held while the chip
    /// runs. Returns whether anything was queued.
    fn step(&mut self, shared: &Mutex<Shared>) -> bool {
        let Some((number, source)) = self.source.as_mut() else {
            return false;
        };
        {
            let state = lock(shared);
            if state.number != *number {
                drop(state);
                self.source = None;
                return false;
            }
            if state.buffer.queued() >= AHEAD * state.buffer.wanted() {
                return false;
            }
        }
        let mut frames = Vec::with_capacity(STRETCH);
        source.generate(&mut frames, STRETCH);
        let samples: Vec<_> = frames
            .iter()
            .map(|&(left, right)| StereoSample { left, right })
            .collect();
        let ended = samples.len() < STRETCH;
        let mut state = lock(shared);
        if state.number == *number {
            state.made += samples.len() as u64;
            state.overrun = source.overrun();
            state.rows.extend(source.take_rows());
            state.buffer.push(&samples);
            if ended {
                // Silence after the end, so that the last of it is played.
                state.ended = true;
                let silence = vec![StereoSample { left: 0, right: 0 }; state.buffer.wanted()];
                state.buffer.push(&silence);
            }
        }
        drop(state);
        if ended {
            self.source = None;
        }
        true
    }

    /// Called between stretches, so every row the source has started is in the queue.
    fn obey(&mut self, command: Command, shared: &Mutex<Shared>) {
        match command {
            Command::Play(start) => self.source = Some(start),
            Command::Update(number, song, mute, moves) => {
                // The source may have ended with rows still to be heard.
                let mut state = lock(shared);
                if state.number == number {
                    state.move_rows(&moves);
                }
                drop(state);
                if let Some((_, source)) = self.source.as_mut().filter(|s| s.0 == number) {
                    source.update(&song, mute, &moves);
                }
            }
        }
    }

    /// Feeds whatever was last started, until the editor's end of `commands` is dropped.
    fn run(mut self, commands: &Receiver<Command>, shared: &Mutex<Shared>) {
        loop {
            let next = if self.step(shared) {
                commands.try_recv().ok()
            } else if self.source.is_some() {
                match commands.recv_timeout(NAP) {
                    Ok(command) => Some(command),
                    Err(RecvTimeoutError::Timeout) => None,
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            } else {
                let Ok(command) = commands.recv() else { return };
                Some(command)
            };
            if let Some(command) = next {
                self.obey(command, shared);
            }
        }
    }
}

fn chip_hz() -> u32 {
    OUTPUT_RATE_HZ as u32
}

pub struct CpalAudio {
    shared: Arc<Mutex<Shared>>,
    commands: Sender<Command>,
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
        let shared = Arc::new(Mutex::new(Shared::new(stream_config.sample_rate)));
        let stream = match format {
            cpal::SampleFormat::F32 => build::<f32>(&device, stream_config, &shared, channels),
            cpal::SampleFormat::I16 => build::<i16>(&device, stream_config, &shared, channels),
            cpal::SampleFormat::U16 => build::<u16>(&device, stream_config, &shared, channels),
            cpal::SampleFormat::I32 => build::<i32>(&device, stream_config, &shared, channels),
            other => return Err(format!("unsupported sample format {other:?}")),
        }
        .map_err(|e| format!("audio stream: {e}"))?;
        stream.play().map_err(|e| format!("audio start: {e}"))?;
        let (commands, queue) = channel();
        let fed = Arc::clone(&shared);
        std::thread::spawn(move || Feeder::default().run(&queue, &fed));
        Ok(Self {
            shared,
            commands,
            _stream: stream,
        })
    }
}

fn build<T>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    shared: &Arc<Mutex<Shared>>,
    channels: usize,
) -> Result<cpal::Stream, cpal::Error>
where
    T: SizedSample + FromSample<f32>,
{
    let shared = Arc::clone(shared);
    device.build_output_stream(
        config,
        move |data: &mut [T], _| {
            lock(&shared).buffer.fill(data, channels, T::from_sample);
        },
        |e| eprintln!("audio error: {e}"),
        None,
    )
}

impl Audio for CpalAudio {
    fn play(&mut self, source: Box<dyn SampleSource>) {
        let number = lock(&self.shared).start();
        // Sending fails only if the thread has gone, and then there is silence.
        let _ = self.commands.send(Command::Play((number, source)));
    }

    fn stop(&mut self) {
        lock(&self.shared).stop();
    }

    fn position(&self) -> Option<u64> {
        lock(&self.shared).position()
    }

    fn row(&mut self) -> Option<usize> {
        lock(&self.shared).row()
    }

    fn update(&mut self, song: &Song, mute: [bool; CHANNELS], moves: &[RowMove]) {
        let number = lock(&self.shared).number;
        let update = Command::Update(number, Box::new(song.clone()), mute, moves.to_vec());
        let _ = self.commands.send(update);
    }

    fn overrun(&self) -> bool {
        lock(&self.shared).overrun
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

    /// The card and the feeding thread, taking turns.
    struct Rig {
        shared: Mutex<Shared>,
        feeder: Feeder,
    }

    impl Rig {
        fn new(device_hz: u32) -> Self {
            Self {
                shared: Mutex::new(Shared::new(device_hz)),
                feeder: Feeder::default(),
            }
        }

        fn play(&mut self, next: i16, left: usize) {
            let number = lock(&self.shared).start();
            self.feeder.source = Some((number, Box::new(Ramp { next, left })));
        }

        fn feed(&mut self) {
            while self.feeder.step(&self.shared) {}
        }

        /// What the callback takes: only what has been queued.
        fn take(&self, frames: usize) -> Vec<i32> {
            let mut out = vec![0.0_f32; frames * 2];
            lock(&self.shared).buffer.fill(&mut out, 2, |level| level);
            out.chunks(2).map(|f| (f[0] * 32768.0) as i32).collect()
        }

        /// The left channel of the next `frames` of the card, as the chip's sample values, with
        /// the feeding thread keeping up.
        fn hear(&mut self, frames: usize) -> Vec<i32> {
            let mut heard = Vec::new();
            while heard.len() < frames {
                self.feed();
                heard.extend(self.take(STRETCH.min(frames - heard.len())));
            }
            heard
        }

        fn position(&self) -> Option<u64> {
            lock(&self.shared).position()
        }
    }

    #[test]
    fn samples_are_heard_in_order_and_the_position_counts_them() {
        let mut rig = Rig::new(chip_hz());
        assert_eq!(rig.position(), None);
        rig.play(0, 30_000);
        assert_eq!(rig.position(), Some(0));
        assert_eq!(rig.hear(20_000), (0..20_000).collect::<Vec<_>>());
        assert_eq!(rig.position(), Some(20_000));
    }

    #[test]
    fn the_card_gets_silence_until_samples_are_ready_and_then_takes_a_big_bite() {
        let mut rig = Rig::new(chip_hz());
        rig.play(1, 30_000);
        assert!(rig.take(64).iter().all(|&v| v == 0));
        rig.feed();
        // A tenth of a second in one go, without the feeding thread getting a turn.
        assert_eq!(rig.take(3196), (1..=3196).collect::<Vec<_>>());
    }

    #[test]
    fn a_source_that_ends_is_heard_to_its_last_sample_and_then_stops() {
        let mut rig = Rig::new(chip_hz());
        rig.play(1, 100);
        let heard = rig.hear(300);
        assert_eq!(heard[..100], (1..=100).collect::<Vec<_>>());
        assert!(heard[100..].iter().all(|&v| v == 0));
        assert_eq!(rig.position(), None);
    }

    #[test]
    fn a_slow_card_is_not_left_with_gaps() {
        let mut rig = Rig::new(8_000);
        rig.play(0, 30_000);
        rig.hear(4000);
        assert_eq!(lock(&rig.shared).buffer.gaps(), 0);
    }

    #[test]
    fn stopping_drops_the_source_and_playing_again_starts_from_its_beginning() {
        let mut rig = Rig::new(48_000);
        rig.play(5, 10_000);
        rig.hear(1000);
        lock(&rig.shared).stop();
        assert_eq!(rig.position(), None);
        rig.feed();
        assert!(rig.feeder.source.is_none());
        assert!(rig.take(100).iter().all(|&v| v == 0));
        rig.play(7, 10_000);
        assert_eq!(rig.hear(1)[0], 7);
    }

    #[test]
    fn the_row_shown_is_the_one_being_heard() {
        let mut shared = Shared::new(chip_hz());
        shared.start();
        shared.rows.extend([(0, 3), (100, 4), (200, 5)]);
        shared.made = 300;
        shared
            .buffer
            .push(&[StereoSample { left: 0, right: 0 }; 150]);
        // 150 samples have been heard, though row 5 has been made.
        assert_eq!(shared.row(), Some(4));
        assert_eq!(shared.rows.len(), 2);
    }

    /// A source that starts one row, at the top of its first stretch.
    struct OneRow(Option<usize>);

    impl SampleSource for OneRow {
        fn generate(&mut self, out: &mut Vec<(i16, i16)>, frames: usize) {
            out.resize(out.len() + frames, (0, 0));
        }
        fn take_rows(&mut self) -> Vec<(u64, usize)> {
            self.0.take().map(|row| (0, row)).into_iter().collect()
        }
    }

    #[test]
    fn rows_already_queued_move_with_an_edit_even_after_the_source_ends() {
        let mut rig = Rig::new(chip_hz());
        let number = lock(&rig.shared).start();
        rig.feeder.source = Some((number, Box::new(OneRow(Some(0)))));
        rig.feeder.step(&rig.shared);
        rig.feeder.source = None;
        let moves = vec![RowMove::Inserted(0)];
        let song = Box::new(Song::default());
        let update = Command::Update(number, song, [false; CHANNELS], moves);
        rig.feeder.obey(update, &rig.shared);
        assert_eq!(lock(&rig.shared).row(), Some(1));
    }

    #[test]
    fn the_feeding_thread_fills_ahead_and_ends_with_the_editor() {
        let shared = Arc::new(Mutex::new(Shared::new(chip_hz())));
        let (commands, queue) = channel::<Command>();
        let fed = Arc::clone(&shared);
        let thread = std::thread::spawn(move || Feeder::default().run(&queue, &fed));
        let number = lock(&shared).start();
        let ramp = Box::new(Ramp {
            next: 0,
            left: 30_000,
        });
        commands.send(Command::Play((number, ramp))).unwrap();
        let full = |s: &Shared| s.buffer.queued() >= AHEAD * s.buffer.wanted();
        for _ in 0..2000 {
            if full(&lock(&shared)) {
                break;
            }
            std::thread::sleep(NAP);
        }
        assert!(full(&lock(&shared)));
        drop(commands);
        thread.join().unwrap();
    }
}
