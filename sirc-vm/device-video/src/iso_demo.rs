//! The example scene of the manual's Mode 2 chapter (A Worked Example), drawn the way an artist would,
//! in screen space: ground on background 2 (grass, two crossing roads, a lake with a sandy shore) and
//! buildings on background 1 (a tower of two cells by two and a house of one cell). The tests slice
//! these into tiles with the manual's algorithm and check that the device draws them again.
#![allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)]

use crate::iso::texel_at;

/// The colours of the ground, palette entries 0 to 8 (palette offset 0), as red, green, blue of 0 to 31.
pub const GROUND_PALETTE: [(u8, u8, u8); 9] = [
    (12, 20, 28), // 0 sky, the backdrop
    (8, 20, 6),   // 1 grass
    (10, 23, 8),  // 2 grass, light
    (11, 11, 12), // 3 road
    (26, 26, 8),  // 4 road marking
    (6, 12, 26),  // 5 water
    (10, 17, 29), // 6 water, light
    (26, 22, 13), // 7 sand
    (5, 14, 4),   // 8 cell outline
];

/// The colours of the buildings, palette entries 0x10 to 0x13 (palette offset 0x10).
pub const BUILDING_PALETTE: [(u8, u8, u8); 4] = [
    (0, 0, 0),
    (29, 27, 22), // 1 roof
    (23, 12, 9),  // 2 left wall
    (15, 7, 6),   // 3 right wall
];

/// Which kind of ground is in cell `(cu, cv)`. The cell row can be negative: the map wraps.
fn ground_kind(cu: i32, cv: i32) -> u8 {
    let (lake_u, lake_v) = ((5..=8).contains(&cu), (-2..=1).contains(&cv));
    let (shore_u, shore_v) = ((4..=9).contains(&cu), (-3..=2).contains(&cv));
    match (cu == 12, cv == 2) {
        (true, true) => 3,
        (true, false) => 2,
        (false, true) => 1,
        _ if lake_u && lake_v => 4,
        _ if shore_u && shore_v => 5,
        _ => 0,
    }
}

/// An artist's ground tile, drawn in texture space. Value 0 is never used, so the ground covers the
/// screen.
fn ground_texel(kind: u8, tu: i32, tv: i32) -> u8 {
    if tu == 0 || tv == 0 {
        // The outline, so that the diamonds show
        return 8;
    }
    let grass = if ((tu >> 2) + (tv >> 2)) & 1 == 0 {
        1
    } else {
        2
    };
    match kind {
        1 if (6..10).contains(&tv) => {
            if (7..9).contains(&tv) && (tu >> 2) & 1 == 0 {
                4
            } else {
                3
            }
        }
        2 if (6..10).contains(&tu) => {
            if (7..9).contains(&tu) && (tv >> 2) & 1 == 0 {
                4
            } else {
                3
            }
        }
        3 if (6..10).contains(&tu) || (6..10).contains(&tv) => 3,
        4 => {
            if ((tu + tv) >> 3) & 1 == 0 {
                5
            } else {
                6
            }
        }
        5 => 7,
        _ => grass,
    }
}

/// The ground at screen position `(x, y)`, with the layer not scrolled.
pub fn ground_art(x: i32, y: i32) -> u8 {
    let (u, v) = texel_at(x, y);
    ground_texel(ground_kind(u >> 4, v >> 4), u & 15, v & 15)
}

/// A prism standing on a diamond footprint, drawn in screen space with walls that overhang many cells.
/// Returns 0 (transparent) outside the prism.
fn prism_art(x: i32, y: i32, centre: (f64, f64), half: (f64, f64), height: f64) -> u8 {
    let dx = f64::from(x) + 0.5 - centre.0;
    let dy = f64::from(y) + 0.5 - centre.1;
    // The prism is the diamond swept upwards by `height`: a pixel is inside if some t in [0, height]
    // puts it within the diamond moved up by t
    let reach = half.1 * (1.0 - dx.abs() / half.0);
    if reach < 0.0 {
        return 0;
    }
    let lo = (-dy - reach).max(0.0);
    let hi = (-dy + reach).min(height);
    if lo > hi {
        return 0;
    }
    if (dy + height).abs() <= reach {
        1
    } else if dx < 0.0 {
        2
    } else {
        3
    }
}

/// The buildings at screen position `(x, y)`: the tower, and the house in front of it.
pub fn building_art(x: i32, y: i32) -> u8 {
    let tower = prism_art(x, y, (128.0, 176.0), (32.0, 16.0), 26.0);
    if tower > 0 {
        return tower;
    }
    prism_art(x, y, (60.0, 150.0), (16.0, 8.0), 14.0)
}

/// The colours of the status bar (background 1 of the Mode 3 scene), palette entries 0x20 to 0x22.
pub const BAR_PALETTE: [(u8, u8, u8); 3] = [(0, 0, 0), (4, 6, 14), (20, 24, 31)];

/// The colours of the dialog (background 2 of the Mode 3 scene), palette entries 0x30 to 0x33.
pub const DIALOG_PALETTE: [(u8, u8, u8); 4] = [(0, 0, 0), (6, 8, 16), (0, 0, 0), (31, 31, 28)];

/// The status bar across the top of the Mode 3 scene, in screen space: two rows of 8 by 8 tiles, dark
/// with a light line under it. Value 0 (transparent) elsewhere.
pub fn bar_art(_x: i32, y: i32) -> u8 {
    match y {
        0..=13 => 1,
        14..=15 => 2,
        _ => 0,
    }
}

/// The corners of the dialog of the Mode 3 scene, in tiles: columns 8 to 23, rows 14 to 21.
pub const DIALOG: (i32, i32, i32, i32) = (64, 112, 128, 64);

/// The dialog of the Mode 3 scene, in screen space: a panel with a light border two pixels wide.
pub fn dialog_art(x: i32, y: i32) -> u8 {
    let (left, top, width, height) = DIALOG;
    let (px, py) = (x - left, y - top);
    if !(0..width).contains(&px) || !(0..height).contains(&py) {
        0
    } else if px < 2 || px >= width - 2 || py < 2 || py >= height - 2 {
        3
    } else {
        1
    }
}
