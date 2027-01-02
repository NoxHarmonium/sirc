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
        /// Replace files even if SIRCULATE did not write them.
        #[arg(long)]
        force: bool,
        /// Print nothing unless something is wrong.
        #[arg(short, long)]
        quiet: bool,
    },
}

fn run(args: Args) -> Result<(), Box<dyn std::error::Error>> {
    let Command::Build {
        manifest,
        out_dir,
        force,
        quiet,
    } = args.command;
    let assets = sirculate::convert(&manifest)?;
    let base = out_dir.map_or_else(
        || manifest.clone(),
        |dir| dir.join(manifest.file_name().unwrap_or_default()),
    );
    let output = sirculate::emit::emit(&assets);
    let written = sirculate::output::write(&output, &base, force)?;
    if !quiet {
        println!("SIRCULATE {}\n", env!("CARGO_PKG_VERSION"));
        print!("{}", sirculate::report::report(&assets));
        for path in written {
            println!("Written {}", path.display());
        }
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
