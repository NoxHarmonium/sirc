//! SIRCNET on the other end of serial channel B: the modem and the service of the `sircnet` program,
//! run in the page. Their time is the console's, so a slow computer does not make the line drop.

use std::cell::Cell;
use std::io;
use std::rc::Rc;

use sircnet::line::Line;
use sircnet::link::Faults;
use sircnet::modem::Settings;
use sircnet::service::{Sircnet, Stamp};

/// The title of the program on the Downloads shelf.
const DOWNLOAD_TITLE: &str = "LINE NOISE";

pub struct SircnetLine {
    line: Line,
    service: Sircnet,
    clock: Rc<Cell<Stamp>>,
    milliseconds: f64,
}

impl SircnetLine {
    /// `added` is what [`SircnetLine::added`] gave last time, and `download` the program to offer.
    ///
    /// # Errors
    /// Fails if `added` cannot be read back, or `download` is too large.
    pub fn new(added: String, download: Option<Vec<u8>>) -> io::Result<Self> {
        let clock = Rc::new(Cell::new(Stamp {
            month: 1,
            day: 1,
            hour: 0,
            minute: 0,
        }));
        let shown = clock.clone();
        let mut service =
            Sircnet::with_added("what you posted", added, Box::new(move || shown.get()))?;
        if let Some(file) = download {
            service
                .offer(DOWNLOAD_TITLE, file)
                .map_err(io::Error::other)?;
        }
        Ok(Self {
            line: Line::new(Settings::default(), Faults::default()),
            service,
            clock,
            milliseconds: 0.0,
        })
    }

    /// Sets the date and time the console is told.
    pub fn set_clock(&mut self, stamp: Stamp) {
        // SIRCNET's year, 1994, had no 29 February.
        let day = if stamp.month == 2 {
            stamp.day.min(28)
        } else {
            stamp.day
        };
        self.clock.set(Stamp { day, ..stamp });
    }

    /// Takes what the console sent in a frame of `frame_milliseconds`, and returns what to send it.
    pub fn run(&mut self, sent: &[u8], frame_milliseconds: f64) -> Vec<u8> {
        self.milliseconds += frame_milliseconds;
        // Whole milliseconds, and never negative.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let now = self.milliseconds as u64;
        self.line.run(sent, now, &mut self.service)
    }

    /// Everything that has been posted, for the page to keep.
    #[must_use]
    pub fn added(&self) -> &str {
        self.service.added()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run_for(line: &mut SircnetLine, sent: &[u8], frames: u32) -> Vec<u8> {
        let mut heard = line.run(sent, 16.0);
        for _ in 1..frames {
            heard.extend(line.run(&[], 16.0));
        }
        heard
    }

    #[test]
    fn a_call_is_answered_after_console_time_has_passed() {
        let mut line = SircnetLine::new(String::new(), Some(vec![0; 16])).unwrap();
        let heard = run_for(&mut line, b"ATE0\rATDT5557472\r", 100);
        assert!(!String::from_utf8_lossy(&heard).contains("CONNECT"));
        let heard = run_for(&mut line, &[], 200);
        assert!(String::from_utf8_lossy(&heard).contains("CONNECT 2400"));
        assert_eq!(line.added(), "");
    }

    #[test]
    fn what_was_posted_comes_back() {
        let added = "member 5 152637 Sam\n".to_string();
        let line = SircnetLine::new(added.clone(), None).unwrap();
        assert_eq!(line.added(), added);
        assert!(SircnetLine::new("nonsense".to_string(), None).is_err());
    }
}
