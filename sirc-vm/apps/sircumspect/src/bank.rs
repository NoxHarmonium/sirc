//! Turning WAV files into the signed 8-bit samples of one block of audio memory.

use std::path::Path;

use sirc_umf::wav::{read_wav, resample, Wav};

use crate::manifest::{stem, BankSpec};
use crate::Error;

/// The size of SIRCAS's audio memory.
pub const AUDIO_BYTES: usize = 65_536;
/// Output samples a second of an NTSC console: a step of 1.0 plays a sample at this rate.
pub const OUTPUT_RATE: f64 = 31_960.226;

#[derive(Debug, Clone, PartialEq)]
pub struct Sound {
    pub name: String,
    /// Where it starts, in bytes from the start of the bank. Always even.
    pub offset: u32,
    /// In bytes.
    pub length: u32,
    /// The samples a second it was converted to.
    pub rate: f64,
    /// The 16.16 step that plays it at that rate.
    pub step: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Bank {
    pub name: String,
    /// Two samples a word, the first in the high byte.
    pub words: Vec<u16>,
    pub sounds: Vec<Sound>,
}

/// Signed bytes from decoded audio, faded at both ends and, if asked, at full scale.
fn bytes(mut samples: Vec<f32>, normalise: bool, fade: usize) -> Vec<i8> {
    let count = samples.len();
    let fade = fade.min(count / 2);
    for i in 0..fade {
        #[allow(clippy::cast_precision_loss)] // a fade is a few hundred samples
        let level = i as f32 / fade as f32;
        samples[i] *= level;
        samples[count - 1 - i] *= level;
    }
    let peak = samples.iter().fold(0f32, |m, v| m.max(v.abs()));
    let gain = if normalise && peak > 0.0 {
        127.0 / peak
    } else {
        128.0
    };
    samples
        .iter()
        .map(|v| {
            #[allow(clippy::cast_possible_truncation)] // clamped first
            let byte = (v * gain).round().clamp(-128.0, 127.0) as i8;
            byte
        })
        .collect()
}

/// Converts the sounds of one bank. Paths are relative to `root`.
pub fn convert(spec: &BankSpec, root: &Path) -> Result<Bank, Error> {
    let mut data: Vec<u8> = Vec::new();
    let mut sounds = Vec::new();
    for file in &spec.sounds {
        let path = root.join(file);
        let wav: Wav = read_wav(&path).map_err(|message| Error::input(&path, message))?;
        let rate = spec.rate.map_or(wav.rate, f64::from);
        if rate <= 0.0 || wav.samples.is_empty() {
            return Err(Error::input(&path, "there is no sound in it"));
        }
        // Counted before converting, so that an absurd rate is refused rather than allocated.
        #[allow(clippy::cast_precision_loss)] // a file's samples are far fewer than 2^52
        let count = (wav.samples.len() as f64 * rate / wav.rate).round();
        if !(1.0..=f64::from(u16::MAX)).contains(&count) {
            return Err(Error::input(
                &path,
                format!(
                    "{count:.0} samples at {rate:.0} Hz, and a sample is 1 to {}: use a lower rate \
                     or a shorter sound",
                    u16::MAX
                ),
            ));
        }
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let fade = (rate * f64::from(spec.fade) / 1000.0) as usize;
        let samples = bytes(resample(&wav, rate), spec.normalise, fade);
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let step = (rate / OUTPUT_RATE * 65_536.0).round() as u32;
        sounds.push(Sound {
            name: stem(file),
            offset: u32::try_from(data.len()).expect("checked below"),
            length: u32::try_from(samples.len()).expect("a sample's length is 16 bits"),
            rate,
            step,
        });
        data.extend(samples.iter().map(|s| s.to_ne_bytes()[0]));
        // The next sound starts on a word.
        data.resize(data.len().next_multiple_of(2), 0);
        if data.len() > AUDIO_BYTES {
            return Err(Error::input(
                &path,
                format!(
                    "bank {} is over the {AUDIO_BYTES} bytes of audio memory with this sound",
                    spec.name
                ),
            ));
        }
    }
    let (pairs, _) = data.as_chunks::<2>();
    Ok(Bank {
        name: spec.name.clone(),
        words: pairs.iter().map(|p| u16::from_be_bytes(*p)).collect(),
        sounds,
    })
}
