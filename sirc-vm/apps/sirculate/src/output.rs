//! Writing the two files without damaging anything that is already there.

use std::path::{Path, PathBuf};

use crate::emit::HEADER;
use crate::Output;

pub use asset_output::Error;

/// Writes `<base>.sasm` and `<base>.sinc`. See [`asset_output::write`].
pub fn write(output: &Output, base: &Path, force: bool) -> Result<[PathBuf; 2], Error> {
    asset_output::write(&output.assembly, &output.constants, HEADER, base, force)
}
