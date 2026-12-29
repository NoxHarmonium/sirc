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

use std::process::exit;

use clap::Parser;

use nom_supreme::error::ErrorTree;
use nom_supreme::final_parser::{final_parser, Location};

use toolchain::data::object::try_build_object_from_sources;
use toolchain::data::sources::Sources;
use toolchain::utils::error_formatter::format_error_in_sources;

use std::fs::write;
use std::io;
use std::path::PathBuf;
use toolchain::parsers::shared::parse_tokens;
use toolchain::types::shared::Token;

#[derive(Parser, Debug)]
#[clap(author, version, about, long_about = None)]
struct Args {
    #[clap(short, long, value_parser, value_name = "FILE")]
    input_file: PathBuf,

    #[clap(short, long, value_parser, value_name = "FILE")]
    output_file: PathBuf,
}

fn main() -> io::Result<()> {
    let args = Args::parse();

    let sources = Sources::load(&args.input_file).unwrap_or_else(|message| {
        eprintln!("error: {message}");
        exit(1);
    });
    let tokens = match final_parser::<&str, Vec<Token>, ErrorTree<&str>, ErrorTree<Location>>(
        parse_tokens,
    )(sources.combined.as_str())
    {
        Ok(tokens) => tokens,
        Err(error) => {
            eprint!("{}", format_error_in_sources(&sources, &error));
            exit(1);
        }
    };
    let object_definition =
        try_build_object_from_sources(tokens, &sources).unwrap_or_else(|error| {
            let (file, _) = sources.locate(error.input_offset);
            let (filename, line, column) = sources.describe(error.input_offset);
            eprintln!("error: {}\n  --> {filename}:{line}:{column}", error.message);
            eprint!("{}", sources.include_trail(file));
            exit(1);
        });
    let bytes_to_write = match object_definition.to_bytes() {
        Ok(bytes_to_write) => bytes_to_write,
        Err(error) => panic!("Error encoding file: {error}"),
    };

    write(args.output_file, bytes_to_write)?;
    Ok(())
}
