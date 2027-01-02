//! Exporting and rendering the songs ERENCE edits.

use std::io::Read;
use std::path::Path;

use sirc_umf::compile::{compile, describe_usage, export_asm, render, RenderOpts};
use sirc_umf::song::{Song, CHANNELS};
use sirc_umf::wav::write_wav;
use sirc_umf::OUTPUT_RATE_HZ;

use crate::Error;

/// The first line of an export, from SIRCUMSPECT or the ERENCE editor.
const EXPORT_HEADER: &str = ";; Warning: Exported by ERENCE. Don't edit manually.\n";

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

/// Writes the song at `path` as assembly to `out`, and says what it uses of audio memory. A file
/// that is not an export is only replaced with `force`.
pub fn export(path: &Path, out: &Path, force: bool) -> Result<String, Box<dyn std::error::Error>> {
    let song = load(path)?;
    let image = compile(&song, [false; CHANNELS]).map_err(|m| Error::input(path, m))?;
    asset_output::write_file(&export_asm(&song, &image), EXPORT_HEADER, out, force)?;
    Ok(describe_usage(&image.usage))
}

/// The rate a render is written at: a WAV file holds whole numbers of samples a second.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // about 31,960
const RENDER_RATE: u32 = OUTPUT_RATE_HZ as u32;

/// Whether the file looks like a render: 16-bit stereo PCM at the chip's rate.
fn is_render(path: &Path) -> bool {
    let mut header = [0; 36];
    let read = std::fs::File::open(path).and_then(|mut f| f.read_exact(&mut header));
    read.is_ok()
        && header[20..24] == [1, 0, 2, 0]
        && header[24..28] == RENDER_RATE.to_le_bytes()
        && header[34..36] == [16, 0]
}

/// Plays the song at `path` on the chip model into a WAV file at `out`, and says how long it is. A
/// file that is not a render, such as a recording the song uses, is only replaced with `force`.
pub fn render_wav(path: &Path, out: &Path, force: bool) -> Result<String, Error> {
    if !force && out.exists() && !is_render(out) {
        return Err(Error::input(
            out,
            "is not a rendered song, so it was left alone (--force replaces it)",
        ));
    }
    let song = load(path)?;
    let rendered = render(&song, &RenderOpts::default(), false)
        .map_err(|message| Error::input(path, message))?;
    write_wav(out, &rendered.frames, RENDER_RATE).map_err(|source| Error::Io {
        path: out.to_owned(),
        source,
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
