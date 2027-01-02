//! The `sircumspect` command line.

#![warn(clippy::all, clippy::pedantic, clippy::nursery)]
#![deny(warnings)]

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use sircumspect::song;

/// SIRC Unified Music Sample Processing, Editing and Conversion Tool.
#[derive(Parser)]
#[command(version, about)]
struct Args {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Converts the sounds a manifest names into `<name>.sasm` and `<name>.sinc`.
    Build {
        /// The manifest.
        #[arg(default_value = "sounds.toml")]
        manifest: PathBuf,
        /// Where to write. Beside the manifest if not given.
        #[arg(short, long)]
        out_dir: Option<PathBuf>,
        /// Replace files even if SIRCUMSPECT did not write them.
        #[arg(long)]
        force: bool,
        /// Print nothing unless something is wrong.
        #[arg(short, long)]
        quiet: bool,
    },
    /// Writes an ERENCE song as assembly.
    Export {
        song: PathBuf,
        /// Beside the song as `<name>.sasm` if not given.
        #[arg(short, long)]
        output: Option<PathBuf>,
        /// Replace the file even if it is not an export.
        #[arg(long)]
        force: bool,
    },
    /// Plays an ERENCE song into a WAV file.
    Render {
        song: PathBuf,
        /// Beside the song as `<name>.wav` if not given.
        #[arg(short, long)]
        output: Option<PathBuf>,
        /// Replace the file even if it is not a rendered song.
        #[arg(long)]
        force: bool,
    },
}

fn build(
    manifest: &Path,
    out_dir: Option<&Path>,
    force: bool,
    quiet: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let banks = sircumspect::convert(manifest)?;
    let base = out_dir.map_or_else(
        || manifest.to_owned(),
        |dir| dir.join(manifest.file_name().unwrap_or_default()),
    );
    let (assembly, constants) = sircumspect::emit(&banks);
    let written = asset_output::write(&assembly, &constants, sircumspect::HEADER, &base, force)?;
    if !quiet {
        println!("SIRCUMSPECT {}\n", env!("CARGO_PKG_VERSION"));
        print!("{}", sircumspect::report(&banks));
        for path in written {
            println!("Written {}", path.display());
        }
    }
    Ok(())
}

fn run(args: Args) -> Result<(), Box<dyn std::error::Error>> {
    match args.command {
        Command::Build {
            manifest,
            out_dir,
            force,
            quiet,
        } => build(&manifest, out_dir.as_deref(), force, quiet),
        Command::Export {
            song,
            output,
            force,
        } => {
            let out = output.unwrap_or_else(|| song.with_extension("sasm"));
            let usage = song::export(&song, &out, force)?;
            println!("{}: {usage}", out.display());
            Ok(())
        }
        Command::Render {
            song,
            output,
            force,
        } => {
            let out = output.unwrap_or_else(|| song.with_extension("wav"));
            let length = song::render_wav(&song, &out, force)?;
            println!("{}: {length}", out.display());
            Ok(())
        }
    }
}

fn main() -> ExitCode {
    match run(Args::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::FAILURE
        }
    }
}
