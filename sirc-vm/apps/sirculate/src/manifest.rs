//! The manifest: a TOML file naming what a game is made of.
//!
//! ```toml
//! [[tileset]]
//! name = "level"                       # labels start with this
//! images = ["sky.png", "ground.png"]   # one tilemap each, sharing tiles and palettes
//!
//! [[sprites]]
//! name = "actors"
//! size = 16                            # 8 or 16 pixels square
//! images = ["player.png"]              # frames side by side
//! ```

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::Error;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    #[serde(rename = "tileset", default)]
    pub tilesets: Vec<Tileset>,
    #[serde(default)]
    pub sprites: Vec<Sprites>,
}

/// Pictures of frames that share one block of sprite tile data.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sprites {
    pub name: String,
    pub size: usize,
    pub images: Vec<PathBuf>,
}

/// Background pictures that share tiles and palettes, so one layer can show any of them.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tileset {
    pub name: String,
    pub images: Vec<PathBuf>,
}

/// Names become labels, so they must be plain.
fn is_label(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_alphabetic())
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Records what a name will be called in the output, refusing what is already taken. Constants
/// are upper case, so names may not differ only in case.
fn claim(taken: &mut HashSet<String>, name: &str, suffixes: &[&str]) -> Result<(), String> {
    if !is_label(name) {
        return Err(format!(
            "{name:?} can't be a label: start with a letter, then use letters, digits and _"
        ));
    }
    for suffix in suffixes {
        if !taken.insert(format!("{name}_{suffix}").to_ascii_uppercase()) {
            return Err(format!(
                "{name:?} is used twice: two things would be {name}_{suffix}"
            ));
        }
    }
    Ok(())
}

fn stem(image: &Path) -> String {
    let stem = image.file_stem().unwrap_or_default();
    stem.to_string_lossy().into_owned()
}

impl Manifest {
    /// Reads and checks a manifest.
    pub fn load(path: &Path) -> Result<Self, Error> {
        let text = std::fs::read_to_string(path).map_err(|source| Error::Io {
            path: path.to_owned(),
            source,
        })?;
        let manifest: Self =
            toml::from_str(&text).map_err(|e| Error::input(path, e.to_string()))?;

        manifest
            .check()
            .map_err(|message| Error::input(path, message))?;
        Ok(manifest)
    }

    fn check(&self) -> Result<(), String> {
        if self.tilesets.is_empty() && self.sprites.is_empty() {
            return Err("there is no [[tileset]] or [[sprites]]".to_owned());
        }
        let mut taken = HashSet::new();
        for tileset in &self.tilesets {
            if tileset.images.is_empty() {
                return Err(format!("tileset {} has no images", tileset.name));
            }
            claim(&mut taken, &tileset.name, &["tiles", "palettes"])?;
            for image in &tileset.images {
                claim(&mut taken, &stem(image), &["map"])?;
            }
        }
        for sheet in &self.sprites {
            if sheet.size != 8 && sheet.size != 16 {
                return Err(format!(
                    "sprites {}: size is {}, and sprites are 8 or 16",
                    sheet.name, sheet.size
                ));
            }
            if sheet.images.is_empty() {
                return Err(format!("sprites {} has no images", sheet.name));
            }
            claim(
                &mut taken,
                &sheet.name,
                &["sprite_tiles", "sprite_palettes"],
            )?;
            for image in &sheet.images {
                claim(&mut taken, &stem(image), &["tile", "frames", "palette"])?;
            }
        }
        Ok(())
    }
}
