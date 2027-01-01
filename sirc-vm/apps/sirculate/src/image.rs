//! Reading PNG files into SIRCADA colours.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use png::{BitDepth, ColorType, Transformations};

use crate::Error;

/// The largest picture that fits a map of two screens each way.
pub const MAX_PIXELS: usize = 512;

/// A picture in SIRCADA colours. `None` is a transparent pixel.
#[derive(Debug, Clone)]
pub struct Picture {
    path: PathBuf,
    width: usize,
    height: usize,
    pixels: Vec<Option<u16>>,
}

/// A 16-bit channel as the nearest of the 32 levels SIRCADA has.
fn level(channel: u16) -> u16 {
    let nearest = (u32::from(channel) * 31 + 32767) / 65535;
    u16::try_from(nearest).expect("at most 31")
}

/// The colour word for 16-bit channels: a flag bit (left 0), then 5 bits each of red, green and blue.
/// Spec: SIRCADA chapter Data Formats, Colour.
#[must_use]
pub fn colour(red: u16, green: u16, blue: u16) -> u16 {
    (level(red) << 10) | (level(green) << 5) | level(blue)
}

impl Picture {
    /// `pixels` is `width * height` colour words, row by row from the top left. `path` names the
    /// picture in messages and gives its map its name.
    pub fn new(
        path: impl Into<PathBuf>,
        width: usize,
        height: usize,
        pixels: Vec<Option<u16>>,
    ) -> Result<Self, Error> {
        let path = path.into();
        check_size(&path, width, height)?;
        if pixels.len() != width * height {
            return Err(Error::input(
                &path,
                format!(
                    "{width} by {height} needs {} pixels, not {}",
                    width * height,
                    pixels.len()
                ),
            ));
        }
        if pixels.iter().flatten().any(|c| *c > 0x7FFF) {
            return Err(Error::input(&path, "a colour has its flag bit set"));
        }
        Ok(Self {
            path,
            width,
            height,
            pixels,
        })
    }

    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    #[must_use]
    pub fn width(&self) -> usize {
        self.width
    }

    #[must_use]
    pub fn height(&self) -> usize {
        self.height
    }

    /// Every colour the picture uses.
    #[must_use]
    pub fn colours(&self) -> BTreeSet<u16> {
        self.pixels.iter().flatten().copied().collect()
    }

    /// The pixel at (x, y). Outside the picture is transparent.
    #[must_use]
    pub fn pixel(&self, x: usize, y: usize) -> Option<u16> {
        (x < self.width && y < self.height)
            .then(|| self.pixels[y * self.width + x])
            .flatten()
    }

    /// Loads a PNG. A pixel must be fully transparent or fully opaque, as SIRCADA does not blend.
    pub fn load(path: &Path) -> Result<Self, Error> {
        let bad = |e: png::DecodingError| Error::input(path, e.to_string());
        let file = std::fs::File::open(path).map_err(|source| Error::Io {
            path: path.to_owned(),
            source,
        })?;
        let mut decoder = png::Decoder::new(std::io::BufReader::new(file));
        // 16-bit samples are kept whole, so that nearly transparent is not taken for transparent.
        decoder.set_transformations(Transformations::EXPAND | Transformations::ALPHA);
        let mut reader = decoder.read_info().map_err(bad)?;
        let (width, height) = reader.info().size();
        let (width, height) = (width as usize, height as usize);
        check_size(path, width, height)?;

        let size = reader
            .output_buffer_size()
            .ok_or_else(|| Error::input(path, "too big to load"))?;
        let mut buffer = vec![0; size];
        let info = reader.next_frame(&mut buffer).map_err(bad)?;
        let channels = match info.color_type {
            ColorType::GrayscaleAlpha => 2,
            ColorType::Rgba => 4,
            other => return Err(Error::input(path, format!("unexpected format {other:?}"))),
        };
        let deep = info.bit_depth == BitDepth::Sixteen;
        let samples: Vec<u16> = if deep {
            let (pairs, _) = buffer[..info.buffer_size()].as_chunks::<2>();
            pairs.iter().map(|p| u16::from_be_bytes(*p)).collect()
        } else {
            let bytes = &buffer[..info.buffer_size()];
            bytes.iter().map(|b| u16::from(*b) * 257).collect()
        };

        let pixels = samples
            .chunks_exact(channels)
            .enumerate()
            .map(|(i, p)| {
                let (red, green, blue, alpha) = if channels == 2 {
                    (p[0], p[0], p[0], p[1])
                } else {
                    (p[0], p[1], p[2], p[3])
                };
                match alpha {
                    0 => Ok(None),
                    u16::MAX => Ok(Some(colour(red, green, blue))),
                    _ => Err(Error::input(
                        path,
                        format!("pixel ({}, {}) is partly transparent", i % width, i / width),
                    )),
                }
            })
            .collect::<Result<_, _>>()?;

        Self::new(path, width, height, pixels)
    }
}

fn check_size(path: &Path, width: usize, height: usize) -> Result<(), Error> {
    if width > MAX_PIXELS || height > MAX_PIXELS {
        return Err(Error::input(
            path,
            format!("{width} by {height} is bigger than {MAX_PIXELS} by {MAX_PIXELS}"),
        ));
    }
    Ok(())
}
