//! From fetched data to a colour: the layers are composited into palette entries, which are looked up,
//! shaded, scaled by the brightness and packed into the frame's pixels.

use crate::sprite::{LineBuffer, SpritePixel};
use crate::types::{PaletteRegister, PaletteSize, PpuPixel, PpuRegisters, TileLine, TilemapEntry};
use crate::FetchRegisters;

pub fn pack_rgb(r: u8, g: u8, b: u8) -> u32 {
    (u32::from(r) << 16) | (u32::from(g) << 8) | u32::from(b)
}

#[must_use]
pub fn unpack_rgb(packed: u32) -> (u8, u8, u8) {
    let r = ((packed >> 16) & 0xFF) as u8;
    let g = ((packed >> 8) & 0xFF) as u8;
    let b = (packed & 0xFF) as u8;
    (r, g, b)
}

pub fn ppu_colour_to_rgb(ppu_colour: PpuPixel) -> u32 {
    // PPU pixels have 5 bit colour channels, so we need to scale them to 8 bit so they don't
    // look dark
    pack_rgb(
        ppu_colour.r() << 3,
        ppu_colour.g() << 3,
        ppu_colour.b() << 3,
    )
}

/// The palette entry of a background pixel of value `value`, if it is not transparent. The sum wraps to
/// the start of the palette (SIRCADA manual, Palette Select).
pub fn palette_entry(offset: u8, value: u8) -> Option<u8> {
    (value > 0).then(|| offset.wrapping_add(value))
}

pub fn resolve_palette_addr(palette_select: u8, palette_register: PaletteRegister) -> u8 {
    let shift: u32 = match palette_register.palette_size() {
        PaletteSize::Four => 2,
        PaletteSize::Eight => 3,
        PaletteSize::Sixteen => 4,
        PaletteSize::ThirtyTwo => 5,
    };
    // Use shift to keep hardware simple - we shouldn't need to handle overflow when shifting
    // Max value is palette_select = 7 and palette_register.palette_size() = ThirtyTwo) which result
    // in 0b0000_0111 shifted left by 5 => 0b1110_0000 = 224 which is still in bounds.
    // We can overflow when adding the offset; in that case, the result will wrap, which is the
    // simplest way to do it in hardware.
    // assert_eq!(palette_select, 0, "palette_select: {} shift: {} palette_offset:{} result: {}", palette_select, shift, palette_register.palette_offset(), palette_select.unbounded_shl(shift).wrapping_add(palette_register.palette_offset()));
    palette_select
        .unbounded_shl(shift)
        .wrapping_add(palette_register.palette_offset())
}

/// The nibble of a word of tile data that is pixel `index` (0 is the leftmost) of its four.
pub fn pixel_of(word: TileLine, index: u32) -> u8 {
    match index {
        0 => word.pixel_1(),
        1 => word.pixel_2(),
        2 => word.pixel_3(),
        _ => word.pixel_4(),
    }
}

/// Combines the layers into four finished pixels for the group of four screen pixels that start at
/// column `x`, as a palette entry and how it is shaded. Each background shows pixels
/// `fine` to `fine + 3` of its two-group window, `fine` being its scroll modulo four.
///
/// The layers are taken front to back as S1, B1, S2, B2, S3, B3, B4, except that a pixel of a tile with
/// its priority bit set is in front of all those that have not, sprite layer 1 included (SIRCADA manual,
/// Mode 1: Priority and Compositing). A pixel of value 0 is transparent, and a disabled background is
/// all transparent. Background 4 is drawn in Mode 1 only. A shadow in a sprite layer darkens whatever is
/// behind that layer.
pub fn mux_group(
    fetch_registers: &FetchRegisters,
    ppu_registers: &PpuRegisters,
    sprites: &LineBuffer,
    x: u32,
) -> [Shaded; 4] {
    // Background 4 is drawn in Mode 1 only. Mode 2 draws the two isometric backgrounds, and background 3
    // as its status layer, which does not scroll.
    let isometric = fetch_registers.mode == 1;
    // Mode 3 has orthogonal backgrounds 1 and 2 over an isometric background 3
    let mode_3 = fetch_registers.mode == 2;
    let drawn = [
        !fetch_registers.disabled[0],
        !fetch_registers.disabled[1],
        !fetch_registers.disabled[2],
        !fetch_registers.disabled[3] && fetch_registers.mode == 0,
    ];
    let mut pixels = [(0, 0); 4];
    for (i, pixel) in (0u32..).zip(pixels.iter_mut()) {
        // Row 0 holds the pixels of tiles with priority, row 1 the others
        let mut entries: [[Option<Shaded>; 4]; 2] = [[None; 4]; 2];
        for (background, drawn) in drawn.iter().enumerate() {
            let window = &fetch_registers.backgrounds[background];
            let fine = u32::from(fetch_registers.scroll[background].0 % 4) + i;
            let half = (fine / 4) as usize;
            let entry = window.entries[half];
            if *drawn && isometric && background == 2 {
                let pixel = fetch_registers.status.pixels[i as usize];
                entries[usize::from(!pixel.priority)][2] =
                    palette_entry(pixel.palette_offset, pixel.value).map(|entry| (entry, 0));
            } else if *drawn && isometric {
                // The priority bit is ignored by the isometric backgrounds: every pixel is in row 1
                let pixel = fetch_registers.iso[background].groups[half][(fine % 4) as usize];
                entries[1][background] = palette_entry(pixel.palette_offset, pixel.value)
                    .map(|entry| (entry, pixel.shade));
            } else if *drawn && mode_3 && background == 2 {
                let pixel = fetch_registers.iso[0].groups[half][(fine % 4) as usize];
                entries[1][background] = palette_entry(pixel.palette_offset, pixel.value)
                    .map(|entry| (entry, pixel.shade));
            } else if *drawn {
                let offset = resolve_palette_addr(
                    entry.palette_select(),
                    ppu_registers.palette_config[background],
                );
                entries[usize::from(entry.priority() == 0)][background] =
                    palette_entry(offset, pixel_of(window.words[half], fine % 4))
                        .map(|entry| (entry, 0));
            }
        }
        *pixel = composite(&entries, sprites.get((x + i) as usize));
    }
    pixels
}

/// The first opaque layer at one pixel, front to back (see [`mux_group`]). A shadow in a sprite layer
/// darkens what is behind that layer: a tile that is darkened already is not darkened further, and a
/// lightened one is made normal.
pub fn composite(entries: &[[Option<Shaded>; 4]; 2], sprite: Option<SpritePixel>) -> Shaded {
    if let Some(shaded) = entries[0].iter().flatten().next() {
        return *shaded;
    }
    let mut shadow = 0;
    for (layer, background) in entries[1].iter().take(3).enumerate() {
        if let Some(sprite) = sprite.filter(|sprite| usize::from(sprite.layer) == layer) {
            if sprite.shadow {
                shadow = -1;
            } else {
                return (sprite.entry, 0);
            }
        }
        if let Some((entry, shade)) = background {
            return (*entry, (shade + shadow).clamp(-1, 1));
        }
    }
    let (entry, shade) = entries[1][3].unwrap_or((0, 0));
    (entry, (shade + shadow).clamp(-1, 1))
}

/// A palette entry and how it is shaded: -1 darkened, 0 as it is, 1 lightened.
pub type Shaded = (u8, i8);

/// What the flip bits of a tilemap entry mean to an isometric background, which cannot flip tiles: V
/// darkens the tile and H lightens it, and both together are normal (SIRCADA manual, Mode 2: Shading).
pub fn entry_shade(entry: TilemapEntry) -> i8 {
    match (entry.flip_vertical(), entry.flip_horizontal()) {
        (1, 0) => -1,
        (0, 1) => 1,
        _ => 0,
    }
}

/// A colour as shaded: darkening halves each channel, and lightening moves each halfway to 31 (the
/// distance is halved, rounding down).
pub fn shade_colour(colour: PpuPixel, shade: i8) -> PpuPixel {
    let lighten = |channel: u8| channel + ((31 - channel) >> 1);
    match shade {
        -1 => colour
            .with_r(colour.r() >> 1)
            .with_g(colour.g() >> 1)
            .with_b(colour.b() >> 1),
        1 => colour
            .with_r(lighten(colour.r()))
            .with_g(lighten(colour.g()))
            .with_b(lighten(colour.b())),
        _ => colour,
    }
}

/// Scales each channel by `(brightness + 1) / 16`, rounding down, so 15 leaves the colour as it is. It
/// is the last step, after the palette and the shading (SIRCADA manual, Base Configuration Register:
/// Brightness; the order and the rounding are proposed there, in sirc-manuals).
pub fn scale_brightness(colour: PpuPixel, brightness: u8) -> PpuPixel {
    let scale = |channel: u8| {
        u8::try_from(u16::from(channel) * (u16::from(brightness) + 1) / 16).unwrap_or(u8::MAX)
    };
    colour
        .with_r(scale(colour.r()))
        .with_g(scale(colour.g()))
        .with_b(scale(colour.b()))
}
