// TODO: Find a way to not have to copy/paste all the clippy config around to each crate root
// category=Refactoring
#![warn(clippy::all, clippy::pedantic, clippy::nursery)]
#![allow(
    // I don't like this rule
    clippy::module_name_repetitions,
    // Not sure what this is, will have to revisit
    clippy::must_use_candidate,
    // Will tackle this at the next clean up
    clippy::too_many_lines,
    // Might be good practice but too much work for now
    clippy::missing_errors_doc,
    // Not stable yet - try again later
    clippy::missing_const_for_fn
)]
#![deny(warnings)]

use toolchain::data::linker::{link_object, map_listing};

use clap::Parser;
use sirc_debug_info::write_debug_map;

use std::fs::{read, write};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::exit;

use toolchain::types::object::{try_merge_object_definitions, ObjectDefinition};

#[derive(Parser, Debug)]
#[clap(author, version, about, long_about = None)]
struct Args {
    #[clap(value_parser, value_name = "INPUT FILES")]
    input_files: Vec<PathBuf>,

    #[clap(short, long, value_parser, value_name = "FILE")]
    output_file: PathBuf,

    #[clap(short, long, value_parser, value_name = "SEGMENT_OFFSET")]
    segment_offset: u32,

    /// Write the address of each object and label to this file
    #[clap(short, long, value_parser, value_name = "FILE")]
    map_file: Option<PathBuf>,

    /// Print where each object was placed
    #[clap(short, long)]
    verbose: bool,
}

fn main() {
    if let Err(error) = link(&Args::parse()) {
        eprintln!("error: {error}");
        exit(1);
    }
}

fn read_object(path: &Path) -> io::Result<ObjectDefinition> {
    let at_path =
        |kind, message: String| io::Error::new(kind, format!("{}: {message}", path.display()));
    let contents = read(path).map_err(|error| at_path(error.kind(), error.to_string()))?;
    ObjectDefinition::from_bytes(&contents)
        .map_err(|message| at_path(io::ErrorKind::InvalidData, message))
}

fn print_placement(object_files: &[ObjectDefinition]) {
    let mut stdout = io::stdout().lock();
    let mut prev_offset = 0;
    for object in object_files {
        if let Some(debug_info) = &object.debug_info {
            // Not println!, which panics if stdout is closed early, for example by `head`.
            let _ = writeln!(
                stdout,
                "object: {} prev_offset: {prev_offset}",
                debug_info.original_filename
            );
        }
        prev_offset += object.program.len();
    }
}

fn link(args: &Args) -> io::Result<()> {
    let object_files = args
        .input_files
        .iter()
        .map(|path| read_object(path))
        .collect::<io::Result<Vec<_>>>()?;

    if args.verbose {
        print_placement(&object_files);
    }

    let (object_file, debug_info_map) = try_merge_object_definitions(&object_files)
        .map_err(|message| io::Error::new(io::ErrorKind::InvalidData, message))?;

    let linked_program = link_object(&object_file, args.segment_offset)?;

    write(&args.output_file, linked_program)?;

    // The debugger looks positions up by the physical address the program counter has.
    write_debug_map(
        &debug_info_map.offset_by(args.segment_offset),
        args.output_file.clone(),
    )?;

    if let Some(map_file) = &args.map_file {
        write(map_file, map_listing(&object_files, args.segment_offset))?;
    }

    Ok(())
}
