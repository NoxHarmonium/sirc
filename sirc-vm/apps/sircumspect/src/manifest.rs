//! The manifest: a TOML file naming a game's sounds.
//!
//! ```toml
//! [[bank]]
//! name = "effects"                      # the label is effects_samples
//! rate = 16000                          # optional: each file's own rate if left out
//! sounds = ["jump.wav", "coin.wav"]
//! ```

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::Error;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    #[serde(rename = "bank", default)]
    pub banks: Vec<BankSpec>,
}

/// Sounds that are copied to audio memory together.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BankSpec {
    pub name: String,
    /// Samples a second.
    pub rate: Option<u32>,
    /// Whether each sound is made as loud as 8 bits allow.
    #[serde(default = "yes")]
    pub normalise: bool,
    /// Milliseconds faded in and out, so that a sound does not click. 0 for none.
    #[serde(default = "default_fade")]
    pub fade: u32,
    pub sounds: Vec<PathBuf>,
}

fn yes() -> bool {
    true
}

fn default_fade() -> u32 {
    2
}

/// The name a sound's constants carry.
#[must_use]
pub fn stem(path: &Path) -> String {
    let stem = path.file_stem().unwrap_or_default();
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
        if self.banks.is_empty() {
            return Err("there is no [[bank]]".to_owned());
        }
        // Banks and sounds have constants of different kinds, so each has names of its own.
        let (mut banks, mut sounds) = (HashSet::new(), HashSet::new());
        for bank in &self.banks {
            if bank.sounds.is_empty() {
                return Err(format!("bank {} has no sounds", bank.name));
            }
            if bank.rate == Some(0) {
                return Err(format!("bank {} has a rate of 0", bank.name));
            }
            let claim = |name: String, taken: &mut HashSet<String>| {
                let plain = name.starts_with(|c: char| c.is_ascii_alphabetic())
                    && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
                if !plain {
                    return Err(format!(
                        "{name:?} can't be a label: start with a letter, then use letters, digits \
                         and _"
                    ));
                }
                // Constants are upper case, so names may not differ only in case.
                if !taken.insert(name.to_ascii_uppercase()) {
                    return Err(format!("{name:?} is used twice"));
                }
                Ok(())
            };
            claim(bank.name.clone(), &mut banks)?;
            for sound in &bank.sounds {
                claim(stem(sound), &mut sounds)?;
            }
        }
        Ok(())
    }
}
