//! Keeping time: a frontend that shows frames holds each one back until it is due.
//!
//! The console's frame rate comes from its region (a little over 60 Hz for NTSC, a little over 50 Hz
//! for PAL) and is not the display's refresh rate, so a window cannot just wait for vsync without
//! drifting against the sound. A `FramePacer` is the clock for a frontend that has no better one.
//! `plan` is the whole decision, taking the time as an argument so it can be tested without waiting;
//! `wait` makes it with the real clock and sleeps.

use std::time::{Duration, Instant};

/// How far behind the pacer may fall before it gives up catching up. A host that stalls for a second
/// (a dragged window, a laptop lid) should resume at the right speed, not run flat out to make up
/// the lost frames.
const MAX_LAG_FRAMES: u32 = 4;

/// The last stretch of a wait is spent spinning, because a sleep can overshoot by a millisecond or
/// more.
const SPIN_FOR: Duration = Duration::from_millis(1);

/// Holds frames to a fixed rate.
#[derive(Debug, Clone)]
pub struct FramePacer {
    period: Duration,
    next_due: Option<Instant>,
    late_frames: u64,
}

impl FramePacer {
    /// A pacer for `frame_rate_hz` frames a second.
    ///
    /// # Panics
    /// Panics if the rate is not a positive, finite number.
    #[must_use]
    pub fn new(frame_rate_hz: f64) -> Self {
        assert!(
            frame_rate_hz.is_finite() && frame_rate_hz > 0.0,
            "a frame rate must be positive, not {frame_rate_hz}"
        );
        Self {
            period: Duration::from_secs(1).div_f64(frame_rate_hz),
            next_due: None,
            late_frames: 0,
        }
    }

    /// The time one frame takes.
    #[must_use]
    pub const fn period(&self) -> Duration {
        self.period
    }

    /// How many frames were shown after they were due.
    #[must_use]
    pub const fn late_frames(&self) -> u64 {
        self.late_frames
    }

    /// Changes the rate. The next frame is timed from now.
    ///
    /// # Panics
    /// Panics if the rate is not a positive, finite number.
    pub fn set_frame_rate(&mut self, frame_rate_hz: f64) {
        *self = Self {
            late_frames: self.late_frames,
            ..Self::new(frame_rate_hz)
        };
    }

    /// How long to wait, at `now`, before showing the frame that has just been finished.
    ///
    /// The first frame is shown at once and starts the clock. After that every frame is due one
    /// period after the one before, whatever the time they were actually shown, so a late frame is
    /// followed by an early one and the average rate holds. A pacer more than `MAX_LAG_FRAMES`
    /// behind restarts its clock from `now`.
    pub fn plan(&mut self, now: Instant) -> Duration {
        let Some(due) = self.next_due else {
            self.next_due = Some(now + self.period);
            return Duration::ZERO;
        };
        if now >= due {
            self.late_frames += 1;
            let lag = now - due;
            self.next_due = Some(if lag > self.period * MAX_LAG_FRAMES {
                now + self.period
            } else {
                due + self.period
            });
            Duration::ZERO
        } else {
            self.next_due = Some(due + self.period);
            due - now
        }
    }

    /// Blocks until the frame that has just been finished is due.
    pub fn wait(&mut self) {
        let wait = self.plan(Instant::now());
        if wait.is_zero() {
            return;
        }
        let deadline = Instant::now() + wait;
        if let Some(sleep) = wait.checked_sub(SPIN_FOR) {
            std::thread::sleep(sleep);
        }
        while Instant::now() < deadline {
            std::hint::spin_loop();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn the_first_frame_is_shown_at_once_and_starts_the_clock() {
        let mut pacer = FramePacer::new(100.0);
        let t0 = Instant::now();
        assert_eq!(pacer.plan(t0), Duration::ZERO);
        // The second is due one period (10 ms) after the first.
        assert_eq!(pacer.plan(t0 + ms(2)), ms(8));
    }

    #[test]
    fn an_early_frame_waits_for_the_period_and_the_average_rate_holds() {
        let mut pacer = FramePacer::new(100.0);
        let t0 = Instant::now();
        pacer.plan(t0);
        // Frames finished early, as the waits are served, land on 10, 20, ... ms.
        let mut now = t0;
        for frame in 1..=10 {
            now += ms(1);
            let wait = pacer.plan(now);
            now += wait;
            assert_eq!(now, t0 + ms(10 * frame), "frame {frame}");
        }
        assert_eq!(pacer.late_frames(), 0);
    }

    #[test]
    fn a_late_frame_is_made_up_by_the_next() {
        let mut pacer = FramePacer::new(100.0);
        let t0 = Instant::now();
        pacer.plan(t0);
        // Due at 10 ms, finished at 13: shown at once and counted late.
        assert_eq!(pacer.plan(t0 + ms(13)), Duration::ZERO);
        assert_eq!(pacer.late_frames(), 1);
        // The next is still due at 20 ms, so finishing at 14 ms waits only 6.
        assert_eq!(pacer.plan(t0 + ms(14)), ms(6));
    }

    #[test]
    fn a_long_stall_restarts_the_clock_and_does_not_run_flat_out() {
        let mut pacer = FramePacer::new(100.0);
        let t0 = Instant::now();
        pacer.plan(t0);
        // A one second stall: shown at once, then the pace is one frame per period again.
        let stalled = t0 + Duration::from_secs(1);
        assert_eq!(pacer.plan(stalled), Duration::ZERO);
        assert_eq!(pacer.plan(stalled), ms(10));
        assert_eq!(pacer.plan(stalled + ms(10)), ms(10));
    }

    #[test]
    fn the_rate_can_be_changed_and_the_late_count_survives() {
        let mut pacer = FramePacer::new(100.0);
        let t0 = Instant::now();
        pacer.plan(t0);
        pacer.plan(t0 + ms(50));
        assert_eq!(pacer.late_frames(), 1);
        pacer.set_frame_rate(50.0);
        assert_eq!(pacer.period(), ms(20));
        assert_eq!(pacer.plan(t0 + ms(60)), Duration::ZERO);
        assert_eq!(pacer.late_frames(), 1);
        assert_eq!(pacer.plan(t0 + ms(61)), ms(19));
    }

    #[test]
    #[should_panic(expected = "a frame rate must be positive")]
    fn a_rate_of_zero_is_refused() {
        let _ = FramePacer::new(0.0);
    }

    #[test]
    fn wait_really_waits() {
        let mut pacer = FramePacer::new(100.0);
        pacer.wait();
        let start = Instant::now();
        pacer.wait();
        assert!(start.elapsed() >= ms(9), "waited {:?}", start.elapsed());
    }
}
