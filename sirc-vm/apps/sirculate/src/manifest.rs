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
//!
//! [[isometric]]
//! name = "land"
//! images = ["track.png"]               # a grid of 32 by 16 cells, one diamond in each
//! objects = [{ image = "station.png", base = [48, 40] }]   # whole pictures, cut up
//! ```

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use serde::de::Error as _;
use serde::{Deserialize, Deserializer};

use crate::sprites::SpriteSize;
use crate::Error;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    #[serde(rename = "tileset", default)]
    pub tilesets: Vec<Tileset>,
    #[serde(default)]
    pub sprites: Vec<Sprites>,
    #[serde(default)]
    pub isometric: Vec<Isometric>,
}

/// Sheets of diamonds that share one block of isometric tile data.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Isometric {
    pub name: String,
    /// Blocks that give the same name here share their palettes.
    pub palette: Option<String>,
    #[serde(default)]
    pub images: Vec<PathBuf>,
    #[serde(default)]
    pub objects: Vec<Object>,
}

/// A picture of a whole object, to cut into isometric tiles.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Object {
    pub image: PathBuf,
    /// `[x, y]` in the picture of the top point of the base diamond.
    #[serde(deserialize_with = "point")]
    pub base: (i32, i32),
}

/// Exactly two numbers. A tuple would ignore any after the second.
fn point<'de, D: Deserializer<'de>>(deserializer: D) -> Result<(i32, i32), D::Error> {
    let numbers = Vec::<i32>::deserialize(deserializer)?;
    match numbers[..] {
        [x, y] => Ok((x, y)),
        _ => Err(D::Error::custom(format!(
            "base is [x, y], not {} numbers",
            numbers.len()
        ))),
    }
}

/// Pictures of frames that share one block of sprite tile data.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sprites {
    pub name: String,
    pub size: SpriteSize,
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
        if self.tilesets.is_empty() && self.sprites.is_empty() && self.isometric.is_empty() {
            return Err("there is no [[tileset]], [[sprites]] or [[isometric]]".to_owned());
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
        for block in &self.isometric {
            if let Some(palette) = &block.palette {
                let sharing = self
                    .isometric
                    .iter()
                    .filter(|other| other.palette.as_ref() == Some(palette));
                if sharing.count() < 2 {
                    return Err(format!(
                        "only isometric {} uses palette {palette:?}; a palette is named to share it",
                        block.name
                    ));
                }
            }
            if block.images.is_empty() && block.objects.is_empty() {
                return Err(format!("isometric {} has no images", block.name));
            }
            claim(&mut taken, &block.name, &["iso_tiles", "iso_palettes"])?;
            for image in &block.images {
                claim(&mut taken, &stem(image), &["entries", "tile", "count"])?;
            }
            for object in &block.objects {
                claim(&mut taken, &stem(&object.image), &["stamp", "cells"])?;
            }
        }
        Ok(())
    }
}
