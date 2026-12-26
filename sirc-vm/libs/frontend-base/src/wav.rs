//! A sink that writes the console's audio to a WAV file, for capturing what a program plays
//! without a sound card. The file is 16-bit stereo PCM at the sample rate it was opened with.

use std::fs::{File, OpenOptions};
use std::io::{self, BufWriter, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use crate::{AudioSink, StereoSample};

const HEADER_BYTES: u32 = 44;
const BYTES_PER_FRAME: u32 = 4;
/// The same, as the 16-bit field of the header that holds it.
const BLOCK_ALIGN: u16 = 4;

/// Writes samples as a WAV file.
///
/// Call `finish` when the last sample has been pushed: it fills in the sizes in the header, which are
/// not known until then. (A process that ends without running destructors, as the VM does, would
/// otherwise leave a header that says the file is empty.)
#[derive(Debug)]
pub struct WavWriter<W: Write + Seek> {
    out: W,
    sample_rate: u32,
    frames: u32,
    failed: bool,
}

impl WavWriter<BufWriter<File>> {
    /// Creates the file, replacing any that is there.
    ///
    /// # Errors
    /// Fails if the file cannot be created or written to.
    pub fn create(path: &Path, sample_rate: u32) -> io::Result<Self> {
        Self::new(BufWriter::new(File::create(path)?), sample_rate)
    }
}

impl<W: Write + Seek> WavWriter<W> {
    /// Starts a WAV stream in `out`.
    ///
    /// # Errors
    /// Fails if the header cannot be written.
    pub fn new(mut out: W, sample_rate: u32) -> io::Result<Self> {
        write_header(&mut out, sample_rate, 0)?;
        Ok(Self {
            out,
            sample_rate,
            frames: 0,
            failed: false,
        })
    }

    /// How many stereo samples have been written.
    #[must_use]
    pub const fn frames(&self) -> u32 {
        self.frames
    }

    /// Whether a write has failed. Samples after the first failure are dropped.
    #[must_use]
    pub const fn failed(&self) -> bool {
        self.failed
    }

    /// Writes the sizes into the header and flushes. It can be called again after more samples.
    ///
    /// # Errors
    /// Fails if the stream cannot be written or repositioned.
    pub fn finish_file(&mut self) -> io::Result<()> {
        let end = self.out.stream_position()?;
        self.out.seek(SeekFrom::Start(0))?;
        write_header(&mut self.out, self.sample_rate, self.frames)?;
        self.out.seek(SeekFrom::Start(end))?;
        self.out.flush()
    }
}

impl<W: Write + Seek> AudioSink for WavWriter<W> {
    fn push_audio(&mut self, samples: &[StereoSample]) {
        if self.failed {
            return;
        }
        let mut bytes = Vec::with_capacity(samples.len() * BYTES_PER_FRAME as usize);
        for sample in samples {
            bytes.extend_from_slice(&sample.left.to_le_bytes());
            bytes.extend_from_slice(&sample.right.to_le_bytes());
        }
        if self.out.write_all(&bytes).is_err() {
            self.failed = true;
            return;
        }
        self.frames = self
            .frames
            .saturating_add(u32::try_from(samples.len()).unwrap_or(u32::MAX));
    }

    fn finish(&mut self) {
        if self.finish_file().is_err() {
            self.failed = true;
        }
    }
}

/// A WAV file that is not touched until there is something to put in it.
///
/// Opening a file for writing empties it, so a program that names a file and then fails to start
/// would lose what was there. This leaves an existing file alone until the first sample (or
/// `finish`) arrives, and only then replaces it.
#[derive(Debug)]
pub struct LazyWav {
    path: PathBuf,
    sample_rate: u32,
    writer: Option<WavWriter<BufWriter<File>>>,
    failed: bool,
}

impl LazyWav {
    /// Checks that `path` can be written to, without changing a file that is already there. A file
    /// that is not there is made empty; the answer says whether it was made, so that a caller that
    /// gives up can remove it.
    ///
    /// # Errors
    /// Fails if the file cannot be opened for writing.
    pub fn new(path: &Path, sample_rate: u32) -> io::Result<(Self, bool)> {
        let existed = path.exists();
        OpenOptions::new().append(true).create(true).open(path)?;
        let wav = Self {
            path: path.to_path_buf(),
            sample_rate,
            writer: None,
            failed: false,
        };
        Ok((wav, !existed))
    }

    /// Whether a write has failed.
    #[must_use]
    pub fn failed(&self) -> bool {
        self.failed || self.writer.as_ref().is_some_and(WavWriter::failed)
    }

    fn writer(&mut self) -> Option<&mut WavWriter<BufWriter<File>>> {
        if self.writer.is_none() && !self.failed {
            match WavWriter::create(&self.path, self.sample_rate) {
                Ok(writer) => self.writer = Some(writer),
                Err(_) => self.failed = true,
            }
        }
        self.writer.as_mut()
    }
}

impl AudioSink for LazyWav {
    fn push_audio(&mut self, samples: &[StereoSample]) {
        if let Some(writer) = self.writer() {
            writer.push_audio(samples);
        }
    }

    fn finish(&mut self) {
        if let Some(writer) = self.writer() {
            writer.finish();
        }
    }
}

fn write_header(out: &mut impl Write, sample_rate: u32, frames: u32) -> io::Result<()> {
    let data_bytes = frames.saturating_mul(BYTES_PER_FRAME);
    out.write_all(b"RIFF")?;
    out.write_all(&data_bytes.saturating_add(HEADER_BYTES - 8).to_le_bytes())?;
    out.write_all(b"WAVEfmt ")?;
    out.write_all(&16_u32.to_le_bytes())?; // the size of the format chunk
    out.write_all(&1_u16.to_le_bytes())?; // PCM
    out.write_all(&2_u16.to_le_bytes())?; // channels
    out.write_all(&sample_rate.to_le_bytes())?;
    out.write_all(&(sample_rate * BYTES_PER_FRAME).to_le_bytes())?; // bytes a second
    out.write_all(&BLOCK_ALIGN.to_le_bytes())?; // bytes in a frame
    out.write_all(&16_u16.to_le_bytes())?; // bits a sample
    out.write_all(b"data")?;
    out.write_all(&data_bytes.to_le_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn word(bytes: &[u8], at: usize) -> u32 {
        u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
    }

    #[test]
    fn a_finished_file_has_a_header_that_says_what_follows_it() {
        let mut wav = WavWriter::new(Cursor::new(Vec::new()), 31_960).unwrap();
        wav.push_audio(&[
            StereoSample { left: 1, right: -2 },
            StereoSample {
                left: i16::MIN,
                right: i16::MAX,
            },
        ]);
        wav.push_audio(&[StereoSample { left: 7, right: 8 }]);
        wav.finish();
        let bytes = wav.out.into_inner();

        assert_eq!(&bytes[0..4], b"RIFF");
        assert_eq!(
            word(&bytes, 4),
            36 + 12,
            "the size of what follows the first two fields"
        );
        assert_eq!(&bytes[8..16], b"WAVEfmt ");
        assert_eq!(word(&bytes, 16), 16);
        assert_eq!(u16::from_le_bytes([bytes[20], bytes[21]]), 1, "PCM");
        assert_eq!(u16::from_le_bytes([bytes[22], bytes[23]]), 2, "stereo");
        assert_eq!(word(&bytes, 24), 31_960);
        assert_eq!(word(&bytes, 28), 31_960 * 4);
        assert_eq!(u16::from_le_bytes([bytes[32], bytes[33]]), 4);
        assert_eq!(u16::from_le_bytes([bytes[34], bytes[35]]), 16);
        assert_eq!(&bytes[36..40], b"data");
        assert_eq!(word(&bytes, 40), 12);
        assert_eq!(bytes.len(), 44 + 12);
        // Left then right, little-endian, in the order pushed.
        assert_eq!(&bytes[44..48], &[1, 0, 0xFE, 0xFF]);
        assert_eq!(&bytes[48..52], &[0x00, 0x80, 0xFF, 0x7F]);
        assert_eq!(&bytes[52..56], &[7, 0, 8, 0]);
    }

    #[test]
    fn finishing_twice_with_more_samples_between_keeps_the_header_right() {
        let mut wav = WavWriter::new(Cursor::new(Vec::new()), 8_000).unwrap();
        wav.push_audio(&[StereoSample::default()]);
        wav.finish();
        wav.push_audio(&[StereoSample::default(); 2]);
        wav.finish();
        let bytes = wav.out.into_inner();
        assert_eq!(word(&bytes, 40), 12);
        assert_eq!(bytes.len(), 44 + 12);
    }

    #[test]
    fn an_empty_file_is_a_valid_header_with_no_data() {
        let mut wav = WavWriter::new(Cursor::new(Vec::new()), 8_000).unwrap();
        wav.finish();
        let bytes = wav.out.into_inner();
        assert_eq!(bytes.len(), 44);
        assert_eq!(word(&bytes, 4), 36);
        assert_eq!(word(&bytes, 40), 0);
    }

    /// A stream that fails once it has taken `room` bytes.
    struct Full {
        inner: Cursor<Vec<u8>>,
        room: usize,
    }
    impl Write for Full {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            if self.inner.get_ref().len() + buf.len() > self.room {
                return Err(io::Error::other("full"));
            }
            self.inner.write(buf)
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    impl Seek for Full {
        fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
            self.inner.seek(to)
        }
    }

    #[test]
    fn a_failed_write_is_reported_and_later_samples_are_dropped() {
        let full = Full {
            inner: Cursor::new(Vec::new()),
            room: 44 + 4,
        };
        let mut wav = WavWriter::new(full, 8_000).unwrap();
        wav.push_audio(&[StereoSample::default()]);
        assert!(!wav.failed());
        wav.push_audio(&[StereoSample::default()]);
        assert!(wav.failed());
        wav.push_audio(&[StereoSample::default()]);
        assert_eq!(wav.frames(), 1);
    }

    #[test]
    fn a_lazy_file_leaves_an_existing_one_alone_until_it_has_something_to_write() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("kept.wav");
        std::fs::write(&path, b"a recording").unwrap();
        let (mut wav, created) = LazyWav::new(&path, 8_000).unwrap();
        assert!(!created);
        assert_eq!(std::fs::read(&path).unwrap(), b"a recording");
        drop(wav.writer.take());
        wav.push_audio(&[StereoSample::default()]);
        wav.finish();
        assert_eq!(std::fs::read(&path).unwrap().len(), 44 + 4);
        assert!(!wav.failed());
    }

    #[test]
    fn a_lazy_file_that_was_not_there_is_made_and_reported_as_made() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("new.wav");
        let (mut wav, created) = LazyWav::new(&path, 8_000).unwrap();
        assert!(created);
        assert_eq!(std::fs::read(&path).unwrap().len(), 0);
        wav.finish();
        assert_eq!(
            std::fs::read(&path).unwrap().len(),
            44,
            "an empty recording is a header"
        );
    }

    #[test]
    fn a_lazy_file_in_a_missing_directory_is_refused_at_once() {
        let dir = tempfile::tempdir().unwrap();
        assert!(LazyWav::new(&dir.path().join("no/such/dir.wav"), 8_000).is_err());
    }
}
