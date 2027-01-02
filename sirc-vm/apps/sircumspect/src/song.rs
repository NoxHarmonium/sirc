//! Exporting and rendering the songs ERENCE edits.

use std::path::Path;

use sirc_umf::compile::{compile, describe_usage, export_asm, render, RenderOpts, EXPORT_HEADER};
use sirc_umf::song::{Song, Source, CHANNELS};
use sirc_umf::wav::{is_render, write_render};
use sirc_umf::OUTPUT_RATE_HZ;

use crate::Error;

fn load(path: &Path) -> Result<Song, Error> {
    let text = std::fs::read_to_string(path).map_err(|source| Error::Io {
        path: path.to_owned(),
        source,
    })?;
    let (song, warnings) =
        Song::from_text(&text, path.parent()).map_err(|message| Error::input(path, message))?;
    for warning in warnings {
        eprintln!("warning: {warning}");
    }
    Ok(song)
}

/// What tells one file from another however its path is spelled. `None` if there is no file.
#[cfg(unix)]
fn identity(path: &Path) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata(path)
        .ok()
        .map(|file| (file.dev(), file.ino()))
}

#[cfg(not(unix))]
fn identity(path: &Path) -> Option<std::path::PathBuf> {
    std::fs::canonicalize(path).ok()
}

/// Refuses to write over the song or a sample it plays, forced or not.
fn refuse_inputs(path: &Path, song: &Song, out: &Path) -> Result<(), Error> {
    // So that a path such as `new/../song.erence` is seen for what it will be.
    asset_output::create_parent(out).map_err(|e| Error::input(out, e.to_string()))?;
    let Some(target) = identity(out) else {
        return Ok(());
    };
    let root = path.parent().unwrap_or_else(|| Path::new(""));
    let samples = song.instruments.iter().filter_map(|i| match &i.source {
        Source::Sample { path, .. } => Some(root.join(path)),
        Source::Wave { .. } => None,
    });
    for input in std::iter::once(path.to_owned()).chain(samples) {
        if identity(&input).as_ref() == Some(&target) {
            return Err(Error::input(
                out,
                "the song is made from this file, so it was left alone",
            ));
        }
    }
    Ok(())
}

/// Writes the song at `path` as assembly to `out`, and says what it uses of audio memory. A file
/// that is not an export is only replaced with `force`.
pub fn export(path: &Path, out: &Path, force: bool) -> Result<String, Box<dyn std::error::Error>> {
    let song = load(path)?;
    refuse_inputs(path, &song, out)?;
    let image = compile(&song, [false; CHANNELS]).map_err(|m| Error::input(path, m))?;
    let header = format!("{EXPORT_HEADER}\n");
    asset_output::write_file(&export_asm(&song, &image), &header, out, force)?;
    Ok(describe_usage(&image.usage))
}

/// The rate a render is written at: a WAV file holds whole numbers of samples a second.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // about 31,960
const RENDER_RATE: u32 = OUTPUT_RATE_HZ as u32;

/// Plays the song at `path` on the chip model into a WAV file at `out`, and says how long it is. A
/// file that is not a render, such as a recording the song uses, is only replaced with `force`.
pub fn render_wav(
    path: &Path,
    out: &Path,
    force: bool,
) -> Result<String, Box<dyn std::error::Error>> {
    let song = load(path)?;
    refuse_inputs(path, &song, out)?;
    if !force && out.exists() && !is_render(out) {
        return Err(Error::input(
            out,
            "is not a rendered song, so it was left alone (--force replaces it)",
        )
        .into());
    }
    let rendered = render(&song, &RenderOpts::default(), false)
        .map_err(|message| Error::input(path, message))?;
    asset_output::replace(out, |file| {
        let mut file = std::io::BufWriter::new(file);
        write_render(&mut file, &rendered.frames, RENDER_RATE)
    })?;
    let missed = if rendered.overrun {
        " (sequencer missed a tick)"
    } else {
        ""
    };
    #[allow(clippy::cast_precision_loss)] // far fewer than 2^52 frames
    let seconds = rendered.frames.len() as f64 / OUTPUT_RATE_HZ;
    Ok(format!("{seconds:.1} s{missed}"))
}
