//! Synthesised one-shot drum sounds. SIRCAS has no noise generator or pitch envelope, so each hit
//! is rendered into audio memory as a short sample.

use std::f64::consts::TAU;

use crate::kit::noise;
use crate::song::WaveKind;
use crate::OUTPUT_RATE_HZ;

/// Sample rate of `kind` in Hz. The hats need the full output rate to keep their top end.
#[must_use]
pub fn rate(kind: WaveKind) -> f64 {
    match kind {
        WaveKind::Hat | WaveKind::OpenHat => OUTPUT_RATE_HZ,
        _ => OUTPUT_RATE_HZ / 2.0,
    }
}

/// The samples for a drum `kind`, peaking at `amp`, or nothing if `kind` is not a drum.
#[must_use]
pub fn render(kind: WaveKind, amp: f64) -> Vec<i8> {
    let seconds = match kind {
        WaveKind::Kick => 0.2,
        WaveKind::Snare => 0.16,
        WaveKind::Hat => 0.05,
        WaveKind::OpenHat => 0.2,
        WaveKind::Clap => 0.18,
        _ => return Vec::new(),
    };
    let rate = rate(kind);
    let len = (seconds * rate) as usize;
    // White noise in -1..1, and its differences, which tilt it towards the high frequencies.
    let white: Vec<f64> = noise(len + 2, 0x1234_5678, 127.0)
        .iter()
        .map(|&v| f64::from(v) / 127.0)
        .collect();
    let bright = |i: usize| (white[i + 1] - white[i]) / 2.0;
    let brighter = |i: usize| (white[i + 2] - 2.0 * white[i + 1] + white[i]) / 4.0;
    let decay = |t: f64, tau: f64| (-t / tau).exp();

    let (mut phase, mut low) = (0.0, 0.0);
    let mut out: Vec<f64> = (0..len)
        .map(|i| {
            let t = i as f64 / rate;
            match kind {
                WaveKind::Kick => {
                    // A sine falling from 155 Hz to 45 Hz.
                    let v = f64::sin(phase) * decay(t, 0.07);
                    phase += TAU * (45.0 + 110.0 * decay(t, 0.03)) / rate;
                    v
                }
                WaveKind::Snare => {
                    0.5 * (TAU * 185.0 * t).sin() * decay(t, 0.04) + bright(i) * decay(t, 0.05)
                }
                WaveKind::Hat => brighter(i) * decay(t, 0.012),
                WaveKind::OpenHat => brighter(i) * decay(t, 0.07),
                _ => {
                    // Three quick bursts and then a tail, like several hands.
                    low += 0.5 * (bright(i) - low);
                    let env = if t < 0.03 {
                        decay(t % 0.01, 0.004)
                    } else {
                        decay(t - 0.03, 0.04)
                    };
                    low * env
                }
            }
        })
        .collect();

    // Scale to the requested peak and fade the last eighth so the sample ends at zero.
    let peak = out.iter().fold(0.0_f64, |m, v| m.max(v.abs()));
    let fade = (len / 8).max(1);
    for (i, v) in out.iter_mut().enumerate() {
        let left = ((len - 1 - i) as f64 / fade as f64).min(1.0);
        *v *= left * amp / peak;
    }
    out.iter().map(|v| v.round() as i8).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_drum_peaks_at_its_amplitude_and_ends_silent() {
        for kind in WaveKind::ALL.into_iter().filter(|k| k.is_drum()) {
            let pcm = render(kind, 100.0);
            let peak = pcm.iter().map(|v| v.unsigned_abs()).max();
            assert_eq!(peak, Some(100), "{}", kind.name());
            assert_eq!(pcm.last(), Some(&0), "{}", kind.name());
        }
    }

    #[test]
    fn a_waveform_is_not_rendered_as_a_drum() {
        for kind in WaveKind::ALL.into_iter().filter(|k| !k.is_drum()) {
            assert!(render(kind, 100.0).is_empty(), "{}", kind.name());
        }
    }
}
