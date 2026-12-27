//! Checking the song while it is edited, on a thread of its own: does it compile, how much of the
//! audio memory does it take, and do the chip's sequencers keep up with it.
//!
//! The compiler answers the first two at once. The last needs the chip to play the song, which
//! takes a moment for a long one, so the report comes in two parts, and an edit made in the
//! meantime abandons the check for one of the song as it now is.

use std::sync::mpsc::{channel, Receiver, Sender, TryRecvError};

use sirc_umf::compile::{self, describe_usage};
use sirc_umf::song::{Song, CHANNELS};

use crate::preview::{ChipPlayback, SampleSource};

/// What is known about a song.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Report {
    /// How the audio memory is used, or why the song does not compile.
    pub memory: Result<String, String>,
    /// Whether the chip's sequencers miss a tick, once it has been played through.
    pub missed_tick: Option<bool>,
}

/// Samples played between looking for a newer song.
const STRETCH: usize = 4096;

fn play_through(song: &Song, abandon: &mut impl FnMut() -> bool) -> Option<bool> {
    let mut chip = ChipPlayback::new(song, [false; CHANNELS], 0.0).ok()?;
    // The first pass and, for a looping song, the way round once, which crosses the loop.
    let mut left =
        u64::from(song.tick) + song.pass_frames() + compile::loop_pass_frames(song).unwrap_or(0);
    let mut out = Vec::with_capacity(STRETCH);
    while left > 0 && !chip.overrun() {
        if abandon() {
            return None;
        }
        out.clear();
        chip.generate(
            &mut out,
            STRETCH.min(usize::try_from(left).unwrap_or(STRETCH)),
        );
        if out.is_empty() {
            break;
        }
        left = left.saturating_sub(out.len() as u64);
    }
    Some(chip.overrun())
}

fn work(songs: &Receiver<(u64, Song)>, reports: &Sender<(u64, Report)>) {
    let mut waiting = None;
    while let Some((mut revision, mut song)) = waiting.take().or_else(|| songs.recv().ok()) {
        while let Ok(newer) = songs.try_recv() {
            (revision, song) = newer;
        }
        let memory = compile::compile(&song, [false; CHANNELS]).map(|i| describe_usage(&i.usage));
        let compiled = memory.is_ok();
        let mut report = Report {
            memory,
            missed_tick: None,
        };
        if reports.send((revision, report.clone())).is_err() {
            return;
        }
        if !compiled {
            continue;
        }
        // A newer song makes this check stale, and the editor going away makes it pointless.
        report.missed_tick = play_through(&song, &mut || match songs.try_recv() {
            Ok(newer) => {
                waiting = Some(newer);
                true
            }
            Err(TryRecvError::Empty) => false,
            Err(TryRecvError::Disconnected) => true,
        });
        if report.missed_tick.is_some() && reports.send((revision, report)).is_err() {
            return;
        }
    }
}

/// The editor's side of the checking thread.
pub struct Checker {
    songs: Sender<(u64, Song)>,
    reports: Receiver<(u64, Report)>,
    /// The song last sent, and its number.
    sent: Option<Song>,
    revision: u64,
    /// The newest report, and the number of the song it is of.
    latest: Option<(u64, Report)>,
}

impl Checker {
    #[must_use]
    pub fn new() -> Self {
        let (songs, song_queue) = channel();
        let (report_queue, reports) = channel();
        // The thread ends when the editor's ends of the channels are dropped.
        std::thread::spawn(move || work(&song_queue, &report_queue));
        Self {
            songs,
            reports,
            sent: None,
            revision: 0,
            latest: None,
        }
    }

    /// Sends the song to be checked if it has changed, and takes in what has come back.
    pub fn update(&mut self, song: &Song) {
        if self.sent.as_ref() != Some(song) {
            self.revision += 1;
            self.sent = Some(song.clone());
            // Sending fails only if the thread has gone, and then there is nothing to report.
            let _ = self.songs.send((self.revision, song.clone()));
        }
        while let Ok(report) = self.reports.try_recv() {
            self.latest = Some(report);
        }
    }

    /// The newest report, which may be of the song as it was a moment ago, and whether it is of
    /// the song as last sent and complete.
    #[must_use]
    pub fn report(&self) -> Option<(&Report, bool)> {
        self.latest.as_ref().map(|(revision, report)| {
            let complete = report.memory.is_err() || report.missed_tick.is_some();
            (report, *revision == self.revision && complete)
        })
    }
}

impl Default for Checker {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sirc_umf::song::{Cell, NoteCell};

    fn checked(checker: &mut Checker, song: &Song) -> Report {
        for _ in 0..2000 {
            checker.update(song);
            if let Some((report, true)) = checker.report() {
                return report.clone();
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("no report");
    }

    fn one_note() -> Song {
        let mut song = Song::default();
        song.patterns[0].truncate(8);
        song.patterns[0][0][0] = Cell {
            note: NoteCell::On(39),
            inst: Some(0),
            fine: None,
        };
        song
    }

    #[test]
    fn a_check_under_way_is_given_up_when_the_editor_goes() {
        let (songs, song_queue) = channel();
        let (report_queue, reports) = channel();
        let thread = std::thread::spawn(move || work(&song_queue, &report_queue));
        // Minutes of music, so that it cannot have been played through before the drop.
        let mut song = one_note();
        song.patterns[0] = vec![song.patterns[0][0]; 1024];
        songs.send((1, song)).unwrap();
        let (_, first) = reports.recv().unwrap();
        assert_eq!(first.missed_tick, None);
        drop(songs);
        thread.join().unwrap();
        assert!(reports.recv().is_err(), "no report of the rest");
    }

    #[test]
    fn a_good_song_reports_its_memory_and_keeps_up() {
        let mut checker = Checker::new();
        assert!(checker.report().is_none());
        let report = checked(&mut checker, &one_note());
        assert!(report.memory.is_ok(), "{report:?}");
        assert_eq!(report.missed_tick, Some(false));
    }

    #[test]
    fn an_edit_is_checked_again_and_an_error_is_reported() {
        // The thread is started only after the edit has been looked at, or it could answer first.
        let (songs, song_queue) = channel();
        let (report_queue, reports) = channel();
        let mut checker = Checker {
            songs,
            reports,
            sent: None,
            revision: 0,
            latest: None,
        };
        let mut song = one_note();
        checker.update(&song);
        let good = Report {
            memory: Ok(String::new()),
            missed_tick: Some(false),
        };
        report_queue.send((1, good)).unwrap();
        checker.update(&song);
        assert!(checker.report().unwrap().1);

        song.patterns[0][0][0].inst = Some(200);
        checker.update(&song);
        assert!(
            !checker.report().unwrap().1,
            "the old report is out of date"
        );

        std::thread::spawn(move || work(&song_queue, &report_queue));
        let report = checked(&mut checker, &song);
        assert!(report.memory.is_err(), "{report:?}");
        assert_eq!(report.missed_tick, None);
    }

    /// Every channel loading another instrument on every tick is more than a one-sample tick has
    /// memory reads for.
    #[test]
    fn a_song_the_sequencers_cannot_keep_up_with_is_reported() {
        let mut song = one_note();
        song.instruments.push(song.instruments[0].clone());
        song.tick = 1;
        song.speed = 1;
        for (r, row) in song.patterns[0].iter_mut().enumerate() {
            row.fill(Cell {
                note: NoteCell::On(39),
                inst: Some((r % 2) as u8),
                fine: None,
            });
        }
        let report = checked(&mut Checker::new(), &song);
        assert_eq!(report.missed_tick, Some(true), "{report:?}");
    }
}
