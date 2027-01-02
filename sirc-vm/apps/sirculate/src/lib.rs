//! SIRCULATE turns a game's pictures into data for SIRCADA, the SIRCLE video chip.
//!
//! A manifest ([`manifest::Manifest`]) names the pictures. [`build`] converts them into an assembly
//! file of data and a file of constants. Formats are from the SIRCADA manual, chapter Data Formats.

#![warn(clippy::all, clippy::pedantic, clippy::nursery)]
#![allow(
    // I don't like this rule
    clippy::module_name_repetitions,
    clippy::too_many_lines,
    clippy::missing_errors_doc,
    clippy::missing_const_for_fn,
    clippy::missing_panics_doc
)]
#![deny(warnings)]

pub mod emit;
pub mod image;
pub mod isometric;
pub mod manifest;
pub mod output;
pub mod palette;
pub mod report;
pub mod sprites;
pub mod tiles;

use std::path::{Path, PathBuf};

/// What went wrong, in words meant for the person who drew the picture.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{}: {source}", path.display())]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("{}: {message}", path.display())]
    Input { path: PathBuf, message: String },
    #[error("{0}")]
    Budget(String),
}

impl Error {
    pub(crate) fn input(path: &Path, message: impl Into<String>) -> Self {
        Self::Input {
            path: path.to_owned(),
            message: message.into(),
        }
    }
}

/// The two files a build produces, as text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Output {
    /// Labelled data, to assemble and link into the game.
    pub assembly: String,
    /// `.EQU` constants, to `.INC` from the game's source.
    pub constants: String,
}

/// Everything a manifest names, converted but not yet written out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Assets {
    pub tilesets: Vec<tiles::ConvertedTileset>,
    pub sprites: Vec<sprites::SpriteSheet>,
    pub isometric: Vec<isometric::ConvertedDiamonds>,
}

/// Converts everything the manifest at `path` names. Picture paths are relative to the manifest.
pub fn convert(path: &Path) -> Result<Assets, Error> {
    let manifest = manifest::Manifest::load(path)?;
    let root = path.parent().unwrap_or_else(|| Path::new(""));
    let load = |files: &[PathBuf]| {
        files
            .iter()
            .map(|file| image::Picture::load(&root.join(file)))
            .collect::<Result<Vec<_>, _>>()
    };
    let tilesets = manifest
        .tilesets
        .iter()
        .map(|t| tiles::convert(&t.name, &load(&t.images)?))
        .collect::<Result<_, _>>()?;
    let sprites = manifest
        .sprites
        .iter()
        .map(|s| sprites::convert(&s.name, s.size, &load(&s.images)?))
        .collect::<Result<_, _>>()?;
    let isometric = manifest
        .isometric
        .iter()
        .map(|i| {
            let objects = i
                .objects
                .iter()
                .map(|o| {
                    Ok(isometric::Object {
                        picture: image::Picture::load(&root.join(&o.image))?,
                        base: o.base,
                    })
                })
                .collect::<Result<Vec<_>, Error>>()?;
            isometric::convert(&i.name, &load(&i.images)?, &objects)
        })
        .collect::<Result<_, _>>()?;
    Ok(Assets {
        tilesets,
        sprites,
        isometric,
    })
}

/// [`convert`], then the two files as text.
pub fn build(path: &Path) -> Result<Output, Error> {
    Ok(emit::emit(&convert(path)?))
}
