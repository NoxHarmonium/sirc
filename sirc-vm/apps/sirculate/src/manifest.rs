//! The manifest: a TOML file naming what a game is made of.
//!
//! ```toml
//! [[tileset]]
//! name = "level"                       # labels start with this
//! images = ["sky.png", "ground.png"]   # one tilemap each, sharing tiles and palettes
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
}

/// Background pictures that share tiles and palettes, so one layer can show any of them.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tileset {
    pub name: String,
    pub images: Vec<PathBuf>,
}

/// Names become labels, so they must be unique and plain.
fn is_label(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_alphabetic())
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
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

        if manifest.tilesets.is_empty() {
            return Err(Error::input(path, "there is no [[tileset]]"));
        }
        // Tilesets and maps have labels of different kinds, so each has names of its own.
        let (mut tileset_names, mut map_names) = (HashSet::new(), HashSet::new());
        for tileset in &manifest.tilesets {
            if tileset.images.is_empty() {
                return Err(Error::input(
                    path,
                    format!("tileset {} has no images", tileset.name),
                ));
            }
            let maps = tileset.images.iter().map(|image| {
                let stem = image.file_stem().unwrap_or_default();
                (stem.to_string_lossy().into_owned(), true)
            });
            for (name, is_map) in std::iter::once((tileset.name.clone(), false)).chain(maps) {
                if !is_label(&name) {
                    return Err(Error::input(
                        path,
                        format!(
                            "{name:?} can't be a label: start with a letter, then use letters, \
                             digits and _"
                        ),
                    ));
                }
                let seen = if is_map {
                    &mut map_names
                } else {
                    &mut tileset_names
                };
                // Constants are upper case, so names may not differ only in case.
                if !seen.insert(name.to_ascii_uppercase()) {
                    let kind = if is_map { "image" } else { "tileset" };
                    return Err(Error::input(path, format!("{kind} {name:?} is used twice")));
                }
            }
        }
        Ok(manifest)
    }
}
