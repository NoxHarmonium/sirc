use std::fs::{read, write};
use std::io;
use std::path::PathBuf;

use crate::path::add_extension;
use crate::ProgramDebugInfo;

/// The start of every debug map.
const DEBUG_MAP_MAGIC: &[u8] = b"SIRCDBG";
/// Increase this when the layout of [`ProgramDebugInfo`] changes.
const DEBUG_MAP_VERSION: u8 = 1;

pub fn write_debug_map(debug_info_map: &ProgramDebugInfo, path: PathBuf) -> Result<(), io::Error> {
    let mut debug_map_path = path;
    add_extension(&mut debug_map_path, "dbg");
    let bytes_to_write = match postcard::to_allocvec(&debug_info_map) {
        Ok(bytes_to_write) => bytes_to_write,
        Err(error) => panic!("Error encoding debug file: {error}"),
    };
    let header = [DEBUG_MAP_MAGIC, &[DEBUG_MAP_VERSION]].concat();
    write(debug_map_path, [header, bytes_to_write].concat())?;
    Ok(())
}

pub fn read_debug_map(path: PathBuf) -> Result<ProgramDebugInfo, io::Error> {
    let mut debug_map_path = path;
    add_extension(&mut debug_map_path, "dbg");
    let bytes = read(debug_map_path)?;
    let debug_map = bytes
        .strip_prefix(DEBUG_MAP_MAGIC)
        .and_then(|rest| rest.strip_prefix(&[DEBUG_MAP_VERSION]))
        .and_then(|body| postcard::from_bytes(body).ok())
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "not a debug map of this version; link the program again",
            )
        })?;
    Ok(debug_map)
}
