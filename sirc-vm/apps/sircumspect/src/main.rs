//! The `sircumspect` command line.

#![warn(clippy::all, clippy::pedantic, clippy::nursery)]
#![deny(warnings)]

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand};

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
}

fn run(args: Args) -> Result<(), Box<dyn std::error::Error>> {
    let Command::Build {
        manifest,
        out_dir,
        force,
        quiet,
    } = args.command;
    let banks = sircumspect::convert(&manifest)?;
    let base = out_dir.map_or_else(
        || manifest.clone(),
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

fn main() -> ExitCode {
    match run(Args::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::FAILURE
        }
    }
}
