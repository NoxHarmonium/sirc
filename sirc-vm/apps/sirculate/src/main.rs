//! The `sirculate` command line.

#![warn(clippy::all, clippy::pedantic, clippy::nursery)]
#![deny(warnings)]

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand};

/// SIRC Unified Library for Asset Transformation and Encoding.
#[derive(Parser)]
#[command(version, about)]
struct Args {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Converts the pictures a manifest names into `<name>.sasm` and `<name>.sinc`.
    Build {
        /// The manifest.
        #[arg(default_value = "assets.toml")]
        manifest: PathBuf,
        /// Where to write. Beside the manifest if not given.
        #[arg(short, long)]
        out_dir: Option<PathBuf>,
    },
}

fn run(args: Args) -> Result<(), Box<dyn std::error::Error>> {
    let Command::Build { manifest, out_dir } = args.command;
    let output = sirculate::build(&manifest)?;
    let mut base = out_dir.map_or_else(
        || manifest.clone(),
        |dir| dir.join(manifest.file_name().unwrap_or_default()),
    );
    for (extension, text) in [("sasm", output.assembly), ("sinc", output.constants)] {
        base.set_extension(extension);
        std::fs::write(&base, text).map_err(|e| format!("{}: {e}", base.display()))?;
    }
    Ok(())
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
