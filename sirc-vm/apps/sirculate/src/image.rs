//! Reading PNG files into SIRCADA colours.

use std::path::{Path, PathBuf};

use png::{ColorType, Transformations};

use crate::Error;

/// A picture in SIRCADA colours. `None` is a transparent pixel.
#[derive(Debug, Clone)]
pub struct Picture {
    pub path: PathBuf,
    pub width: usize,
    pub height: usize,
    /// Row by row from the top left.
    pub pixels: Vec<Option<u16>>,
}

/// An 8-bit channel as the nearest of the 32 levels SIRCADA has.
fn level(channel: u8) -> u16 {
    (u16::from(channel) * 31 + 127) / 255
}

/// The colour word: a flag bit (left 0), then 5 bits each of red, green and blue.
/// Spec: SIRCADA chapter Data Formats, Colour.
#[must_use]
pub fn colour(red: u8, green: u8, blue: u8) -> u16 {
    (level(red) << 10) | (level(green) << 5) | level(blue)
}

impl Picture {
    /// Loads a PNG. A pixel must be fully transparent or fully opaque, as SIRCADA does not blend.
    pub fn load(path: &Path) -> Result<Self, Error> {
        let bad = |e: png::DecodingError| Error::input(path, e.to_string());
        let file = std::fs::File::open(path).map_err(|source| Error::Io {
            path: path.to_owned(),
            source,
        })?;
        let mut decoder = png::Decoder::new(std::io::BufReader::new(file));
        decoder.set_transformations(
            Transformations::EXPAND | Transformations::STRIP_16 | Transformations::ALPHA,
        );
        let mut reader = decoder.read_info().map_err(bad)?;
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

        let width = info.width as usize;
        let pixels = buffer[..info.buffer_size()]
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
                    255 => Ok(Some(colour(red, green, blue))),
                    _ => Err(Error::input(
                        path,
                        format!("pixel ({}, {}) is partly transparent", i % width, i / width),
                    )),
                }
            })
            .collect::<Result<_, _>>()?;

        Ok(Self {
            path: path.to_owned(),
            width,
            height: info.height as usize,
            pixels,
        })
    }
}
