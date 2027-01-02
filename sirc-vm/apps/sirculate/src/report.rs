//! What a build used of the machine.

use std::fmt::Write;

use device_sircada::iso::TILE_WORDS;

use crate::isometric::{MAP_SIZES, MAX_ISOMETRIC_TILES, VIDEO_MEMORY_WORDS};
use crate::palette::MAX_PALETTES;
use crate::sprites::MAX_SPRITE_TILES;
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
    for sheet in &assets.sprites {
        let _ = writeln!(
            out,
            "Sprites {} ({size}x{size})\n",
            sheet.name,
            size = sheet.size.pixels()
        );
        for strip in &sheet.strips {
            let frames = if strip.frames == 1 {
                "frame "
            } else {
                "frames"
            };
            let _ = write!(
                out,
                "  {:<16} {:>3} {frames}  tile {:>3}  palette {}",
                strip.name, strip.frames, strip.first_tile, strip.palette
            );
            if strip.trimmed > 0 {
                let _ = write!(out, "  ({} blank trimmed)", strip.trimmed);
            }
            out.push('\n');
        }
        let words = sheet.tiles.len() + sheet.palettes.len();
        total += words;
        let _ = writeln!(
            out,
            "\n  Tiles         {:>5} / {MAX_SPRITE_TILES}",
            sheet.tile_count()
        );
        let _ = writeln!(
            out,
            "  Palettes      {:>5} / {MAX_PALETTES}",
            sheet.palettes.len() / 16
        );
        let _ = writeln!(out, "  Total         {words:>5} words\n");
    }
    for block in &assets.isometric {
        let _ = writeln!(out, "Isometric {}\n", block.name);
        for strip in &block.strips {
            let _ = write!(
                out,
                "  {:<16} {:>3} diamonds  tile {:>4}",
                strip.name,
                strip.entries.len(),
                strip.first_tile
            );
            if strip.trimmed > 0 {
                let _ = write!(out, "  ({} blank trimmed)", strip.trimmed);
            }
            out.push('\n');
        }
        for stamp in &block.stamps {
            let _ = writeln!(
                out,
                "  {:<16} {:>3} cells     {:>4} new tiles",
                stamp.name,
                stamp.pieces.len(),
                stamp.new_tiles
            );
            for (width, height) in MAP_SIZES {
                if stamp.overwrites_itself(width, height) {
                    let _ = writeln!(
                        out,
                        "  Warning: {} overwrites itself on a {width}x{height} map.",
                        stamp.name
                    );
                }
            }
        }
        let entries: usize = block.strips.iter().map(|s| s.entries.len()).sum();
        let pieces: usize = block.stamps.iter().map(|s| s.pieces.len()).sum();
        let words = block.tiles.len() + block.palettes.len() + entries + 3 * pieces;
        total += words;
        let _ = writeln!(
            out,
            "\n  Tiles         {:>5} / {MAX_ISOMETRIC_TILES}",
            block.tiles.len() / usize::from(TILE_WORDS)
        );
        let _ = writeln!(
            out,
            "  Palettes      {:>5} / {MAX_PALETTES}",
            block.palettes.len() / 16
        );
        let _ = writeln!(
            out,
            "  Tile data     {:>5} / {VIDEO_MEMORY_WORDS} words of video memory",
            block.tiles.len()
        );
        let _ = writeln!(out, "  Total         {words:>5} words\n");
        if block.tiles.len() > VIDEO_MEMORY_WORDS {
            let _ = writeln!(
                out,
                "  Warning: these tiles cannot all be in video memory at once.\n"
            );
        }
    }
    if assets.tilesets.len() + assets.sprites.len() + assets.isometric.len() > 1 {
        let _ = writeln!(out, "Everything      {total:>5} words\n");
    }
    out
}
