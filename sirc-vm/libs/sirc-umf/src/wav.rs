//! Minimal WAV reader for sample import: PCM 8, 16, 24 and 32 bit, float 32 bit, any channel count
//! (mixed down to mono).

/// A decoded WAV file: mono samples in -1.0..=1.0 and the sample rate.
#[derive(Clone, Debug)]
pub struct Wav {
    pub rate: f64,
    pub samples: Vec<f32>,
}

fn u16_le(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?))
}

fn u32_le(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

/// Decode a WAV file image.
///
/// # Errors
/// Returns a message if the data is not a supported WAV file.
pub fn parse_wav(bytes: &[u8]) -> Result<Wav, String> {
    if bytes.get(0..4) != Some(b"RIFF") || bytes.get(8..12) != Some(b"WAVE") {
        return Err("not a RIFF/WAVE file".into());
    }
    let mut pos = 12;
    let mut fmt: Option<(u16, u16, u32, u16)> = None; // tag, channels, rate, bits
    let mut data: Option<&[u8]> = None;
    while pos + 8 <= bytes.len() {
        let id = &bytes[pos..pos + 4];
        let len = u32_le(bytes, pos + 4).ok_or("truncated chunk")? as usize;
        let body = pos + 8;
        let end = (body + len).min(bytes.len());
        match id {
            b"fmt " => {
                let tag = u16_le(bytes, body).ok_or("short fmt chunk")?;
                let channels = u16_le(bytes, body + 2).ok_or("short fmt chunk")?;
                let rate = u32_le(bytes, body + 4).ok_or("short fmt chunk")?;
                let bits = u16_le(bytes, body + 14).ok_or("short fmt chunk")?;
                // WAVE_FORMAT_EXTENSIBLE carries the real tag in the sub-format.
                let tag = if tag == 0xFFFE {
                    u16_le(bytes, body + 24).unwrap_or(tag)
                } else {
                    tag
                };
                fmt = Some((tag, channels, rate, bits));
            }
            b"data" => {
                if body + len > bytes.len() {
                    return Err("truncated data chunk".into());
                }
                data = Some(&bytes[body..end]);
            }
            _ => {}
        }
        pos = body + len + (len & 1);
    }
    let (tag, channels, rate, bits) = fmt.ok_or("no fmt chunk")?;
    let data = data.ok_or("no data chunk")?;
    if channels == 0 {
        return Err("zero channels".into());
    }
    if rate == 0 {
        return Err("sample rate of zero".into());
    }
    let bytes_per = usize::from(bits / 8);
    if bytes_per == 0 {
        return Err("unsupported bit depth".into());
    }
    let decode = |chunk: &[u8]| -> Result<f32, String> {
        Ok(match (tag, bits) {
            (1, 8) => (f32::from(chunk[0]) - 128.0) / 128.0,
            (1, 16) => f32::from(i16::from_le_bytes([chunk[0], chunk[1]])) / 32768.0,
            (1, 24) => {
                let v = i32::from_le_bytes([0, chunk[0], chunk[1], chunk[2]]) >> 8;
                v as f32 / 8_388_608.0
            }
            (1, 32) => {
                i32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]) as f32
                    / 2_147_483_648.0
            }
            (3, 32) => f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]),
            _ => return Err(format!("unsupported WAV format {tag} / {bits} bit")),
        })
    };
    let frame = bytes_per * usize::from(channels);
    let mut samples = Vec::with_capacity(data.len() / frame);
    for f in data.chunks_exact(frame) {
        let mut acc = 0.0;
        for c in f.chunks_exact(bytes_per) {
            acc += decode(c)?;
        }
        samples.push(acc / f32::from(channels));
    }
    Ok(Wav {
        rate: f64::from(rate),
        samples,
    })
}

/// Read and decode a WAV file.
///
/// # Errors
/// Returns a message for I/O errors and unsupported files.
pub fn read_wav(path: &std::path::Path) -> Result<Wav, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    parse_wav(&bytes).map_err(|e| format!("{}: {e}", path.display()))
}

/// The signed 8-bit samples SIRCAS plays, from `samples` converted from `original`. With
/// `normalise` the peak becomes 127, and otherwise the level is kept.
///
/// When the conversion has filtered out nearly all of the sound, normalising what is left would turn
/// a faint residue into loud clicks, so it is then scaled as the original would have been.
#[must_use]
pub fn quantise(samples: &[f32], original: &[f32], normalise: bool) -> Vec<i8> {
    let peak = |s: &[f32]| s.iter().fold(0f32, |m, v| m.max(v.abs()));
    let power = |s: &[f32]| {
        let sum: f64 = s.iter().map(|v| f64::from(*v).powi(2)).sum();
        sum / s.len().max(1) as f64
    };
    // A hundredth of the power: 20 dB down.
    let gone = power(samples) < 0.01 * power(original);
    let reference = peak(if gone { original } else { samples });
    let gain = if normalise && reference > 0.0 {
        127.0 / reference
    } else {
        128.0
    };
    samples
        .iter()
        .map(|v| (v * gain).round().clamp(-128.0, 127.0) as i8)
        .collect()
}

/// A sound at a `decimate`th of its rate, as normalised 8-bit samples, and that rate. It is filtered
/// as by [`resample`], but a final part period makes a sample of its own, so that the length, and any
/// loop point within it, does not depend on the filter.
#[must_use]
pub fn to_pcm8(wav: &Wav, decimate: u32) -> (Vec<i8>, f64) {
    let d = decimate.max(1) as usize;
    let count = wav.samples.len().div_ceil(d);
    let samples: Vec<f32> = (0..count)
        .map(|i| {
            if d == 1 {
                wav.samples[i]
            } else {
                filtered(&wav.samples, (i * d) as f64, d as f64)
            }
        })
        .collect();
    (quantise(&samples, &wav.samples, true), wav.rate / d as f64)
}

/// How many samples [`resample`] makes of `len` samples at `from` a second, at `to` a second.
/// `None` if either rate is not a positive number.
#[must_use]
pub fn resampled_len(len: usize, from: f64, to: f64) -> Option<usize> {
    let valid = |rate: f64| rate.is_finite() && rate > 0.0;
    (valid(from) && valid(to)).then(|| (len as f64 * to / from).round() as usize)
}

/// Source samples either side that the low-pass filter reads, per source sample per output sample.
const FILTER_HALF_WIDTH: f64 = 32.0;

/// The sample at source position `at` of `from` with everything the new rate cannot hold removed: a
/// Blackman-windowed sinc, where `ratio` is source samples per output sample and more than 1.
fn filtered(from: &[f32], at: f64, ratio: f64) -> f32 {
    use std::f64::consts::PI;
    // Cycles per source sample: a little under the new Nyquist rate, to leave room for the roll-off.
    let cutoff = 0.46 / ratio;
    let half = FILTER_HALF_WIDTH * ratio;
    let first = (at - half).ceil().max(0.0) as usize;
    let last = ((at + half).floor() as usize).min(from.len() - 1);
    let (mut sum, mut total) = (0.0, 0.0);
    for (j, value) in (first..).zip(&from[first..=last]) {
        let x = j as f64 - at;
        let angle = 2.0 * PI * cutoff * x;
        let sinc = if angle == 0.0 {
            1.0
        } else {
            angle.sin() / angle
        };
        let phase = PI * x / half;
        let window = 0.42 + 0.5 * phase.cos() + 0.08 * (2.0 * phase).cos();
        sum += f64::from(*value) * sinc * window;
        total += sinc * window;
    }
    // Dividing by the weights keeps the level, also at the ends where some are missing.
    (sum / total) as f32
}

/// The sound at another sample rate: low-pass filtered when slowing down, so that high notes are
/// removed and not turned into false low ones, and interpolated between neighbours when speeding
/// up. `None` if either rate is not a positive number, or the result would not fit in memory.
#[must_use]
pub fn resample(wav: &Wav, rate: f64) -> Option<Vec<f32>> {
    let from = &wav.samples;
    let count = resampled_len(from.len(), wav.rate, rate)?;
    let ratio = wav.rate / rate;
    let mut out = Vec::new();
    out.try_reserve_exact(count).ok()?;
    out.extend((0..count).map(|i| {
        let at = i as f64 * ratio;
        if ratio > 1.0 {
            filtered(from, at, ratio)
        } else {
            let (j, part) = (at as usize, at.fract() as f32);
            let a = from[j.min(from.len() - 1)];
            let b = from[(j + 1).min(from.len() - 1)];
            a + (b - a) * part
        }
    }));
    Some(out)
}

/// Write 16-bit stereo PCM, then `trailer`, which is any further chunks.
fn encode(
    f: &mut impl std::io::Write,
    frames: &[(i16, i16)],
    rate: u32,
    trailer: &[u8],
) -> std::io::Result<()> {
    let data_len = (frames.len() * 4) as u32;
    f.write_all(b"RIFF")?;
    f.write_all(&(36 + data_len + trailer.len() as u32).to_le_bytes())?;
    f.write_all(b"WAVEfmt ")?;
    f.write_all(&16u32.to_le_bytes())?;
    f.write_all(&1u16.to_le_bytes())?; // PCM
    f.write_all(&2u16.to_le_bytes())?; // channels
    f.write_all(&rate.to_le_bytes())?;
    f.write_all(&(rate * 4).to_le_bytes())?;
    f.write_all(&4u16.to_le_bytes())?;
    f.write_all(&16u16.to_le_bytes())?;
    f.write_all(b"data")?;
    f.write_all(&data_len.to_le_bytes())?;
    for (l, r) in frames {
        f.write_all(&l.to_le_bytes())?;
        f.write_all(&r.to_le_bytes())?;
    }
    f.write_all(trailer)?;
    f.flush()
}

/// Write a WAV file of 16-bit stereo PCM.
///
/// # Errors
/// Returns the I/O error.
pub fn write_wav(path: &std::path::Path, frames: &[(i16, i16)], rate: u32) -> std::io::Result<()> {
    let mut f = std::io::BufWriter::new(std::fs::File::create(path)?);
    encode(&mut f, frames, rate, &[])
}

/// The chunk that marks a WAV file as a rendered song: its name, its length and what it holds.
const RENDER_CHUNK: &[u8] = b"ernc\x0e\0\0\0SIRCUMF render";

/// Writes a rendered song: a WAV file that [`is_render`] knows again.
///
/// # Errors
/// Returns the I/O error.
pub fn write_render(
    f: &mut impl std::io::Write,
    frames: &[(i16, i16)],
    rate: u32,
) -> std::io::Result<()> {
    encode(f, frames, rate, RENDER_CHUNK)
}

/// Whether the file at `path` is a song written by [`write_render`]. Other recordings, of the same
/// format or not, are not.
#[must_use]
pub fn is_render(path: &std::path::Path) -> bool {
    use std::io::{Read, Seek, SeekFrom};
    let find = || -> std::io::Result<bool> {
        let mut f = std::fs::File::open(path)?;
        let mut riff = [0; 12];
        f.read_exact(&mut riff)?;
        if &riff[..4] != b"RIFF" || &riff[8..] != b"WAVE" {
            return Ok(false);
        }
        loop {
            let mut head = [0; 8];
            f.read_exact(&mut head)?;
            let len = u32::from_le_bytes([head[4], head[5], head[6], head[7]]);
            if head[..4] == RENDER_CHUNK[..4] {
                let mut chunk = head.to_vec();
                f.take(u64::from(len)).read_to_end(&mut chunk)?;
                return Ok(chunk == RENDER_CHUNK);
            }
            f.seek(SeekFrom::Current(i64::from(len) + i64::from(len & 1)))?;
        }
    };
    // Running out of file is how a WAV without the chunk ends.
    find().unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wav16(rate: u32, channels: u16, samples: &[i16]) -> Vec<u8> {
        let mut v = Vec::new();
        v.extend(b"RIFF");
        v.extend((36 + samples.len() as u32 * 2).to_le_bytes());
        v.extend(b"WAVEfmt ");
        v.extend(16u32.to_le_bytes());
        v.extend(1u16.to_le_bytes());
        v.extend(channels.to_le_bytes());
        v.extend(rate.to_le_bytes());
        v.extend((rate * u32::from(channels) * 2).to_le_bytes());
        v.extend((channels * 2).to_le_bytes());
        v.extend(16u16.to_le_bytes());
        v.extend(b"data");
        v.extend((samples.len() as u32 * 2).to_le_bytes());
        for s in samples {
            v.extend(s.to_le_bytes());
        }
        v
    }

    #[test]
    fn reads_16_bit_mono() {
        let w = parse_wav(&wav16(8000, 1, &[0, 16384, -16384])).unwrap();
        assert_eq!(w.rate, 8000.0);
        assert_eq!(w.samples, vec![0.0, 0.5, -0.5]);
    }

    #[test]
    fn stereo_is_mixed_down() {
        let w = parse_wav(&wav16(8000, 2, &[16384, -16384, 8192, 8192])).unwrap();
        assert_eq!(w.samples, vec![0.0, 0.25]);
    }

    #[test]
    fn pcm8_normalises_and_decimates() {
        let pcm = |samples: Vec<f32>, decimate| {
            let rate = 8000.0;
            to_pcm8(&Wav { rate, samples }, decimate)
        };
        let (d, rate) = pcm(vec![0.25, 0.25, -0.5, -0.5], 1);
        assert_eq!((d, rate), (vec![64, 64, -127, -127], 8000.0));
        let (d, rate) = pcm(vec![-0.5; 8], 2);
        assert_eq!((d, rate), (vec![-127; 4], 4000.0));
        // A part period still makes a sample, so lengths and loop points stay where they were.
        assert_eq!(pcm(vec![0.5; 3073], 3).0.len(), 1025);
        assert_eq!(pcm(vec![0.5; 13], 32).0.len(), 1);
    }

    #[test]
    fn resampling_up_interpolates() {
        let w = Wav {
            rate: 3000.0,
            samples: vec![0.0, 0.3, 0.6],
        };
        let got = resample(&w, 6000.0).unwrap();
        let want = [0.0, 0.15, 0.3, 0.45, 0.6, 0.6];
        assert_eq!(got.len(), want.len());
        assert!(
            got.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-6),
            "{got:?}"
        );
    }

    /// How loud `hz` is in `samples`, where a full-scale sine is 1.
    fn level(samples: &[f32], rate: f64, hz: f64) -> f64 {
        let (mut re, mut im) = (0.0, 0.0);
        for (i, v) in samples.iter().enumerate() {
            let angle = std::f64::consts::TAU * hz * i as f64 / rate;
            re += f64::from(*v) * angle.cos();
            im += f64::from(*v) * angle.sin();
        }
        2.0 * re.hypot(im) / samples.len() as f64
    }

    #[test]
    fn resampling_down_removes_what_would_alias() {
        // 1 kHz is wanted; 12 kHz is above what 16 kHz can hold and would come back at 4 kHz.
        let sine = |hz: f64, i: u32| (std::f64::consts::TAU * hz * f64::from(i) / 48_000.0).sin();
        let w = Wav {
            rate: 48_000.0,
            samples: (0..48_000)
                .map(|i| (0.4 * sine(1000.0, i) + 0.4 * sine(12_000.0, i)) as f32)
                .collect(),
        };
        let out = resample(&w, 16_000.0).unwrap();
        // Away from the ends, where the filter has all its samples.
        let middle = &out[1600..14_400];
        let wanted = level(middle, 16_000.0, 1000.0);
        assert!((wanted - 0.4).abs() < 0.004, "{wanted}");
        let alias = level(middle, 16_000.0, 4000.0);
        assert!(alias < 0.0004, "{alias}");
    }

    #[test]
    fn a_sound_filtered_away_is_not_normalised_into_clicks() {
        // A 16 kHz tone, which a third of 48 kHz cannot hold.
        let w = Wav {
            rate: 48_000.0,
            samples: [0.0, 0.43, -0.43].repeat(1600),
        };
        let (d, _) = to_pcm8(&w, 3);
        // What is left is the tone starting and stopping, no louder than it was against the tone.
        assert!(d.iter().all(|v| v.unsigned_abs() < 64), "{d:?}");
        assert!(d[100..1500].iter().all(|v| *v == 0));
    }

    #[test]
    fn resampling_down_keeps_a_steady_level_to_the_ends() {
        let w = Wav {
            rate: 44_100.0,
            samples: vec![0.5; 100],
        };
        let out = resample(&w, 8000.0).unwrap();
        assert!(out.iter().all(|v| (v - 0.5).abs() < 1e-6), "{out:?}");
    }

    #[test]
    fn rates_that_are_not_positive_numbers_are_refused() {
        let mut file = wav16(8000, 1, &[0]);
        file[24..28].fill(0); // the fmt chunk's rate
        assert!(parse_wav(&file).unwrap_err().contains("rate of zero"));
        let w = Wav {
            rate: 0.0,
            samples: vec![0.0],
        };
        assert_eq!(resample(&w, 8000.0), None);
        let w = Wav { rate: 8000.0, ..w };
        for rate in [0.0, -1.0, f64::NAN, f64::INFINITY, 1e300] {
            assert_eq!(resample(&w, rate), None, "{rate}");
        }
    }

    #[test]
    fn rejects_a_data_chunk_that_is_cut_short() {
        let mut file = wav16(8000, 1, &[0, 16384]);
        file.truncate(file.len() - 2);
        assert!(parse_wav(&file).unwrap_err().contains("truncated"));
    }

    #[test]
    fn rejects_garbage() {
        assert!(parse_wav(b"hello").is_err());
    }
}
