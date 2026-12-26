//! A frontend for running the console's video with no window: it replays controller input from a
//! script, saves pictures and stops after a number of frames, so that a run can be repeated and
//! looked at.

use std::fs;
use std::io;
use std::path::PathBuf;

use frontend_base::pad::PadButtons;
use frontend_base::{Frame, Frontend, FrontendError, InputState, StereoSample};

/// What port 1 holds from each frame on, in frame order.
pub type InputScript = Vec<(u64, PadButtons)>;

/// Reads a script: a line `FRAME SWITCHES` for each change, the switches in hexadecimal as for
/// `--pad1`. `#` starts a comment.
///
/// # Errors
/// Fails, naming the line, if a line is not two numbers or the frames are out of order.
pub fn parse_input_script(text: &str) -> Result<InputScript, String> {
    let mut script = InputScript::new();
    for (number, line) in text.lines().enumerate() {
        let line = line.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let error = || {
            format!(
                "line {}: expected `FRAME SWITCHES`, got `{line}`",
                number + 1
            )
        };
        let (frame, switches) = line.split_once(char::is_whitespace).ok_or_else(error)?;
        let frame: u64 = frame.parse().map_err(|_| error())?;
        let switches = u16::from_str_radix(switches.trim(), 16).map_err(|_| error())?;
        if script.last().is_some_and(|(last, _)| *last >= frame) {
            return Err(format!("line {}: frames must go up", number + 1));
        }
        script.push((frame, PadButtons(switches).possible()));
    }
    Ok(script)
}

#[derive(Debug, Default)]
pub struct CaptureFrontend {
    pub script: InputScript,
    /// Where to save pictures, and how many frames apart.
    pub dump: Option<(PathBuf, u64)>,
    /// Stop after this many frames.
    pub frames: Option<u64>,
    frame: u64,
}

impl CaptureFrontend {
    /// The switches port 1 holds in the frame now running.
    #[must_use]
    pub fn held(&self) -> PadButtons {
        self.script
            .iter()
            .take_while(|(from, _)| *from <= self.frame)
            .last()
            .map_or_else(PadButtons::default, |(_, switches)| *switches)
    }

    fn save(path: &PathBuf, frame: Frame<'_>) -> io::Result<()> {
        let mut ppm = format!("P6\n{} {}\n255\n", frame.width(), frame.height()).into_bytes();
        for pixel in frame.pixels() {
            ppm.extend_from_slice(&pixel.to_be_bytes()[1..]);
        }
        fs::write(path, ppm)
    }
}

impl Frontend for CaptureFrontend {
    fn present_frame(&mut self, frame: Frame<'_>) -> Result<(), FrontendError> {
        if let Some((dir, every)) = &self.dump {
            if self.frame.is_multiple_of((*every).max(1)) {
                let path = dir.join(format!("frame-{:06}.ppm", self.frame));
                Self::save(&path, frame)
                    .map_err(|e| FrontendError(format!("{}: {e}", path.display())))?;
            }
        }
        Ok(())
    }

    fn push_audio(&mut self, _samples: &[StereoSample]) {}

    fn poll_input(&mut self) -> InputState {
        // Asked once at the end of each frame: what is returned is what the next frame sees.
        self.frame += 1;
        InputState {
            quit_requested: self.frames.is_some_and(|frames| self.frame >= frames),
            pads: [Some(self.held()), None],
        }
    }

    fn service(&mut self) -> bool {
        false
    }

    fn is_open(&self) -> bool {
        true
    }

    fn set_frame_rate(&mut self, _frame_rate_hz: f64) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_script_says_what_is_held_from_each_frame() {
        let script = parse_input_script("# go\n2 800\n\n4 081 # up no more\n").unwrap();
        assert_eq!(script, [(2, PadButtons(0x800)), (4, PadButtons(0x081))]);
        let mut capture = CaptureFrontend {
            script,
            frames: Some(5),
            ..CaptureFrontend::default()
        };
        let held: Vec<_> = (0..5)
            .map(|_| {
                let input = capture.poll_input();
                (input.pads[0].unwrap().0, input.quit_requested)
            })
            .collect();
        assert_eq!(
            held,
            [
                (0, false),
                (0x800, false),
                (0x800, false),
                (0x081, false),
                (0x081, true)
            ]
        );
    }

    #[test]
    fn a_bad_script_names_the_line() {
        assert!(parse_input_script("1 800\n1 000")
            .unwrap_err()
            .contains("line 2"));
        assert!(parse_input_script("up").unwrap_err().contains("line 1"));
    }
}
