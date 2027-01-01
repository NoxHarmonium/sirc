//! What a build used of the machine.

use std::fmt::Write;

use crate::palette::MAX_PALETTES;
use crate::tiles::MAX_TILES;
use crate::Assets;

/// A report for the person budgeting the backgrounds.
#[must_use]
pub fn report(assets: &Assets) -> String {
    let mut out = String::new();
    let mut total = 0;
    for tileset in &assets.tilesets {
        let _ = writeln!(out, "Tileset {}\n", tileset.name);
        for map in &tileset.maps {
            let _ = writeln!(
                out,
                "  {:<16} {:>3}x{:<3}  {}x{} map",
                map.name, map.pixel_width, map.pixel_height, map.width, map.height
            );
        }
        let maps: usize = tileset.maps.iter().map(|m| m.entries.len()).sum();
        let words = tileset.tiles.len() + tileset.palettes.len() + maps;
        total += words;
        let _ = writeln!(
            out,
            "\n  Tiles         {:>5} / {MAX_TILES}",
            tileset.tiles.len() / 16
        );
        let _ = writeln!(
            out,
            "  Palettes      {:>5} / {MAX_PALETTES}",
            tileset.palettes.len() / 16
        );
        let _ = writeln!(out, "  Tile data     {:>5} words", tileset.tiles.len());
        let _ = writeln!(out, "  Palette data  {:>5} words", tileset.palettes.len());
        let _ = writeln!(out, "  Tilemaps      {maps:>5} words");
        let _ = writeln!(out, "  Total         {words:>5} words\n");
    }
    if assets.tilesets.len() > 1 {
        let _ = writeln!(out, "All tilesets    {total:>5} words\n");
    }
    out
}
