// Suppress warnings caused by macro code
#![allow(redundant_semicolons, dead_code, unused_parens)]

use modular_bitfield::prelude::*;
use peripheral_bus::clock::Region;
use peripheral_bus::memory_mapped_device::MemoryMapped;
use std::ops::{Index, IndexMut};

/// Register offsets in the device segment (SIRCADA manual, Register Map).
pub mod register {
    pub const CONFIG: u32 = 0x0000;
    pub const TILESIZE: u32 = 0x0001;
    pub const B1MAP: u32 = 0x0002;
    pub const B4MAP: u32 = 0x0005;
    pub const B1TILES: u32 = 0x0006;
    pub const B4TILES: u32 = 0x0009;
    pub const B1SCRX: u32 = 0x000A;
    pub const B4SCRX: u32 = 0x000D;
    pub const B1SCRY: u32 = 0x000E;
    pub const B4SCRY: u32 = 0x0011;
    pub const B1PAL: u32 = 0x0012;
    pub const B4PAL: u32 = 0x0015;
    pub const INTCTL: u32 = 0x0016;
    pub const LINE: u32 = 0x0017;
    pub const STILES: u32 = 0x0018;
    pub const STATUS: u32 = 0x0019;
    pub const VLINE: u32 = 0x001A;
}

// NOTE: The structs are laid out backwards because of the way bitfield works
// The memory layout in the actual system will be the reverse (see the wiki)

/// The PPU supports 15 bit colour (5 bbp)
#[bitfield(bits = 16)]
#[repr(u16)]
#[derive(Debug, Default, Clone, Copy)]
pub struct PpuPixel {
    pub b: B5,
    pub g: B5,
    pub r: B5,
    pub f: B1, // f=flag - reserved
}

#[bitfield(bits = 16)]
#[repr(u16)]
#[derive(Debug, Default, Clone, Copy)]
pub struct TilemapEntry {
    pub tile_index: B10,     // Bits 0-9 (LSB)
    pub palette_select: B3,  // Bits 10-12
    pub priority: B1,        // Bit 13
    pub flip_horizontal: B1, // Bit 14
    pub flip_vertical: B1,   // Bit 15 (MSB)
}

#[bitfield(bits = 16)]
#[repr(u16)]
#[derive(Debug, Default, Clone, Copy)]
pub struct TileLine {
    // TODO: Rename these to pixel because p could mean palette or pixel
    pub p4: B4,
    pub p3: B4,
    pub p2: B4,
    pub p1: B4,
}

pub const PIXEL_BUFFER_SIZE: u16 = 4;
#[derive(Debug, Default)]
pub struct PixelBuffer {
    pub p1: PpuPixel,
    pub p2: PpuPixel,
    pub p3: PpuPixel,
    pub p4: PpuPixel,
}

impl Index<u8> for PixelBuffer {
    type Output = PpuPixel;

    fn index(&self, index: u8) -> &Self::Output {
        match index {
            0 => &self.p1,
            1 => &self.p2,
            2 => &self.p3,
            3 => &self.p4,
            _ => panic!("Fatal: No register mapping for index [{index}]"),
        }
    }
}

impl IndexMut<u8> for PixelBuffer {
    fn index_mut(&mut self, index: u8) -> &mut Self::Output {
        match index {
            0 => &mut self.p1,
            1 => &mut self.p2,
            2 => &mut self.p3,
            3 => &mut self.p4,
            _ => panic!("Fatal: No pixel buffer mapping for index [{index}]"),
        }
    }
}

// 0
// 1
// 2
// 3-5
// 6-F
// Flip Vertical
// Flip Horizontal
// Priority
// Palette Selection
// Tile index

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum Backgrounds {
    Bg1,
    Bg2,
    Bg3,
    Bg4,
}

impl Backgrounds {
    /// The background's place in the register arrays, 0 to 3.
    pub const fn index(self) -> usize {
        match self {
            Self::Bg1 => 0,
            Self::Bg2 => 1,
            Self::Bg3 => 2,
            Self::Bg4 => 3,
        }
    }
}

#[bitfield(bits = 16)]
#[repr(u16)]
#[derive(Debug, Default, Clone, Copy)]
pub struct BaseConfigRegister {
    // Note: Fields declared in reverse order from documentation!
    pub mode: B3,                 // Bits 0-2: 0 Mode 1, 1 Mode 2, 2 Mode 3
    pub screen_brightness: B4,    // Bits 3-6
    pub sprite_shadow_enable: B1, // Bit 7 (SHD)
    pub s3_disable: B1,           // Bit 8
    pub s2_disable: B1,           // Bit 9
    pub s1_disable: B1,           // Bit 10
    pub b4_disable: B1,           // Bit 11
    pub b3_disable: B1,           // Bit 12
    pub b2_disable: B1,           // Bit 13
    pub b1_disable: B1,           // Bit 14
    pub graphics_disable: B1,     // Bit 15 (MSB)
}

#[derive(Specifier, Debug)]
pub enum TileSize {
    EightByEight,
    SixteenBySixteen,
}

#[derive(Specifier, Debug)]
pub enum TilemapSize {
    Single,
    Double,
}

#[derive(Specifier, Debug)]
pub enum PaletteSize {
    Four,
    Eight,
    Sixteen,
    ThirtyTwo,
}

#[bitfield(bits = 16)]
#[repr(u16)]
#[derive(Debug, Default, Clone, Copy)]
pub struct TileSizeRegister {
    // Note: Fields declared in reverse order from documentation!
    pub b4_tilemap_size_y: TilemapSize,
    pub b3_tilemap_size_y: TilemapSize,
    pub b2_tilemap_size_y: TilemapSize,
    pub b1_tilemap_size_y: TilemapSize,
    pub b4_tilemap_size_x: TilemapSize,
    pub b3_tilemap_size_x: TilemapSize,
    pub b2_tilemap_size_x: TilemapSize,
    pub b1_tilemap_size_x: TilemapSize,
    pub reserved_2: B1,
    pub s3_size: TileSize,
    pub s2_size: TileSize,
    pub s1_size: TileSize,
    pub b4_size: TileSize,
    pub b3_size: TileSize,
    pub b2_size: TileSize,
    pub b1_size: TileSize,
}

#[bitfield(bits = 16)]
#[repr(u16)]
#[derive(Debug, Default, Clone, Copy)]
pub struct ScrollRegister {
    // Note: Fields declared in reverse order from documentation!
    pub scroll_amount: B10,
    pub reserved: B6,
}

#[bitfield(bits = 16)]
#[repr(u16)]
#[derive(Debug, Default, Clone, Copy)]
pub struct PaletteRegister {
    // Note: Fields declared in reverse order from documentation!
    pub palette_size: PaletteSize,
    pub two_bit_tiles: B1, // T2
    pub reserved: B5,
    pub palette_offset: u8,
}

#[derive(Specifier, Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputMode {
    Ntsc,
    Pal,
}

impl From<Region> for OutputMode {
    fn from(region: Region) -> Self {
        match region {
            Region::Ntsc => Self::Ntsc,
            Region::Pal => Self::Pal,
        }
    }
}

/// The version of the device, read in `STATUS`.
pub const PPU_VERSION: u8 = 1;

#[bitfield(bits = 16)]
#[repr(u16)]
#[derive(Debug, Default, Clone, Copy)]
pub struct StatusRegister {
    // Note: Fields declared in reverse order from documentation!
    pub ppu_version: B4,
    pub output_mode: OutputMode,
    pub sprite_overflow: B1,
    pub line_interrupt_pending: B1,
    pub vertical_blanking: B1,
    pub reserved: B8,
}

#[bitfield(bits = 16)]
#[repr(u16)]
#[derive(Debug, Default, Clone, Copy)]
pub struct InterruptControlRegister {
    // Note: Fields declared in reverse order from documentation!
    pub vertical_sync_enable: B1,
    pub line_interrupt_enable: B1,
    pub reserved: B14,
}

/// `CONFIG` at reset: `GD` set (the picture is blank), `BRT` 15 and `MODE` 0.
const CONFIG_AT_RESET: u16 = 0x8078;

/// The registers. Offsets are in `register`; the four backgrounds are in groups of four, so a register
/// for background n is at the group's base plus n - 1.
#[derive(Debug)]
pub struct PpuRegisters {
    pub base_config: BaseConfigRegister,
    pub tile_size: TileSizeRegister,
    pub tilemap_addr: [u16; 4], // Base address to read each tilemap from
    pub tile_addr: [u16; 4],    // Base address to read each background's tile data from
    pub scroll_x: [ScrollRegister; 4],
    pub scroll_y: [ScrollRegister; 4],
    pub palette_config: [PaletteRegister; 4],
    pub interrupt_control: InterruptControlRegister,
    /// The line at which the line-compare interrupt fires (bits 8-0).
    pub line_compare: u16,
    pub s_tile_addr: u16,
    pub status: StatusRegister,
    /// The line the beam is on, read in `VLINE`. Kept by the device as time passes.
    pub vertical_line: u16,
}

impl PpuRegisters {
    /// The registers as they are at reset: zero, except `CONFIG` and the `STATUS` bits that the
    /// device fixes (its version, and the output mode).
    #[must_use]
    pub fn new(region: Region) -> Self {
        Self {
            base_config: CONFIG_AT_RESET.into(),
            tile_size: TileSizeRegister::default(),
            tilemap_addr: [0; 4],
            tile_addr: [0; 4],
            scroll_x: [ScrollRegister::default(); 4],
            scroll_y: [ScrollRegister::default(); 4],
            palette_config: [PaletteRegister::default(); 4],
            interrupt_control: InterruptControlRegister::default(),
            line_compare: 0,
            s_tile_addr: 0,
            status: StatusRegister::new()
                .with_ppu_version(PPU_VERSION)
                .with_output_mode(region.into()),
            vertical_line: 0,
        }
    }
}

impl Default for PpuRegisters {
    fn default() -> Self {
        Self::new(Region::Ntsc)
    }
}

impl MemoryMapped for PpuRegisters {
    fn read_address(&self, address: u32) -> u16 {
        use register::{
            B1MAP, B1PAL, B1SCRX, B1SCRY, B1TILES, B4MAP, B4PAL, B4SCRX, B4SCRY, B4TILES, CONFIG,
            INTCTL, LINE, STATUS, STILES, TILESIZE, VLINE,
        };
        // The modular_bitfield crate only provides bytes for raw output, hopefully the compiler can
        // optimise it so it doesn't matter
        match address {
            CONFIG => self.base_config.into(),
            TILESIZE => self.tile_size.into(),
            B1MAP..=B4MAP => self.tilemap_addr[(address - B1MAP) as usize],
            B1TILES..=B4TILES => self.tile_addr[(address - B1TILES) as usize],
            B1SCRX..=B4SCRX => self.scroll_x[(address - B1SCRX) as usize].into(),
            B1SCRY..=B4SCRY => self.scroll_y[(address - B1SCRY) as usize].into(),
            B1PAL..=B4PAL => self.palette_config[(address - B1PAL) as usize].into(),
            INTCTL => self.interrupt_control.into(),
            LINE => self.line_compare,
            STILES => self.s_tile_addr,
            STATUS => self.status.into(),
            VLINE => self.vertical_line,
            _ => 0x0, // Open bus
        }
    }

    fn write_address(&mut self, address: u32, value: u16) {
        use register::{
            B1MAP, B1PAL, B1SCRX, B1SCRY, B1TILES, B4MAP, B4PAL, B4SCRX, B4SCRY, B4TILES, CONFIG,
            INTCTL, LINE, STILES, TILESIZE,
        };
        match address {
            CONFIG => self.base_config = value.into(),
            TILESIZE => self.tile_size = value.into(),
            B1MAP..=B4MAP => self.tilemap_addr[(address - B1MAP) as usize] = value,
            B1TILES..=B4TILES => self.tile_addr[(address - B1TILES) as usize] = value,
            B1SCRX..=B4SCRX => self.scroll_x[(address - B1SCRX) as usize] = value.into(),
            B1SCRY..=B4SCRY => self.scroll_y[(address - B1SCRY) as usize] = value.into(),
            B1PAL..=B4PAL => self.palette_config[(address - B1PAL) as usize] = value.into(),
            INTCTL => {
                self.interrupt_control = value.into();
                // Clearing LIE lets go of a pending line-compare interrupt
                if self.interrupt_control.line_interrupt_enable() == 0 {
                    self.status.set_line_interrupt_pending(0);
                }
            }
            // Any write to LINE acknowledges a pending line-compare interrupt
            LINE => {
                self.line_compare = value;
                self.status.set_line_interrupt_pending(0);
            }
            STILES => self.s_tile_addr = value,
            // STATUS and VLINE are read-only, and the rest is open bus
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use register::{B1SCRY, B4MAP, B4PAL, CONFIG, STATUS, STILES, VLINE};

    /// The last register that can be written.
    const LAST_WRITABLE: u32 = STILES;

    #[test]
    fn every_writable_register_keeps_all_sixteen_bits() {
        let mut registers = PpuRegisters::default();
        for address in CONFIG..=LAST_WRITABLE {
            let sentinel = u16::try_from(0xFF - address).unwrap() | 0xA500;
            registers.write_address(address, sentinel);
            assert_eq!(registers.read_address(address), sentinel, "{address:#06X}");
        }
    }

    #[test]
    fn status_and_the_line_are_read_only_and_everything_after_them_is_open_bus() {
        let mut registers = PpuRegisters::default();
        let status = registers.read_address(STATUS);
        for address in STATUS..=0x00FF {
            registers.write_address(address, 0xFFFF);
        }
        assert_eq!(registers.read_address(STATUS), status);
        assert_eq!(registers.read_address(VLINE), 0);
        for address in VLINE + 1..=0x00FF {
            assert_eq!(registers.read_address(address), 0, "{address:#06X}");
        }
    }

    #[test]
    fn registers_are_in_groups_of_four_one_for_each_background() {
        let mut registers = PpuRegisters::default();
        // Background 4 has a register in every group, next to the other three
        registers.write_address(B4MAP, 0x1234);
        registers.write_address(B1SCRY + 2, 0x0155);
        registers.write_address(B4PAL, 0xAB07);
        assert_eq!(registers.tilemap_addr, [0, 0, 0, 0x1234]);
        assert_eq!(registers.scroll_y[2].scroll_amount(), 0x155);
        assert_eq!(registers.palette_config[3].palette_offset(), 0xAB);
        assert_eq!(registers.palette_config[3].two_bit_tiles(), 1);
        assert_eq!(registers.palette_config[3].palette_size() as u8, 3);
    }

    #[test]
    fn at_reset_the_picture_is_blank_and_status_says_what_the_device_is() {
        let ntsc = PpuRegisters::new(Region::Ntsc);
        let pal = PpuRegisters::new(Region::Pal);
        assert_eq!(ntsc.read_address(CONFIG), 0x8078);
        assert_eq!(ntsc.read_address(STATUS), 0x0001);
        assert_eq!(pal.read_address(STATUS), 0x0011);
        // Every other register is zero
        for registers in [&ntsc, &pal] {
            for address in 0x0001..=LAST_WRITABLE {
                assert_eq!(registers.read_address(address), 0, "{address:#06X}");
            }
            assert_eq!(registers.read_address(VLINE), 0);
        }
    }

    /// Where each field sits (SIRCADA manual, Registers). A field is set alone and the whole register
    /// read back, so a field in the wrong place or of the wrong width shows.
    #[test]
    fn the_fields_are_where_the_manual_puts_them() {
        let config = |r: BaseConfigRegister| u16::from(r);
        assert_eq!(
            config(BaseConfigRegister::new().with_graphics_disable(1)),
            0x8000
        );
        assert_eq!(config(BaseConfigRegister::new().with_b1_disable(1)), 0x4000);
        assert_eq!(config(BaseConfigRegister::new().with_b2_disable(1)), 0x2000);
        assert_eq!(config(BaseConfigRegister::new().with_b3_disable(1)), 0x1000);
        assert_eq!(config(BaseConfigRegister::new().with_b4_disable(1)), 0x0800);
        assert_eq!(config(BaseConfigRegister::new().with_s1_disable(1)), 0x0400);
        assert_eq!(config(BaseConfigRegister::new().with_s2_disable(1)), 0x0200);
        assert_eq!(config(BaseConfigRegister::new().with_s3_disable(1)), 0x0100);
        assert_eq!(
            config(BaseConfigRegister::new().with_sprite_shadow_enable(1)),
            0x0080
        );
        assert_eq!(
            config(BaseConfigRegister::new().with_screen_brightness(15)),
            0x0078
        );
        assert_eq!(config(BaseConfigRegister::new().with_mode(7)), 0x0007);

        let tile = |r: TileSizeRegister| u16::from(r);
        let big = TileSize::SixteenBySixteen;
        assert_eq!(tile(TileSizeRegister::new().with_b1_size(big)), 0x8000);
        assert_eq!(
            tile(TileSizeRegister::new().with_b4_size(TileSize::SixteenBySixteen)),
            0x1000
        );
        assert_eq!(
            tile(TileSizeRegister::new().with_s1_size(TileSize::SixteenBySixteen)),
            0x0800
        );
        assert_eq!(
            tile(TileSizeRegister::new().with_s3_size(TileSize::SixteenBySixteen)),
            0x0200
        );
        assert_eq!(
            tile(TileSizeRegister::new().with_b1_tilemap_size_x(TilemapSize::Double)),
            0x0080
        );
        assert_eq!(
            tile(TileSizeRegister::new().with_b4_tilemap_size_x(TilemapSize::Double)),
            0x0010
        );
        assert_eq!(
            tile(TileSizeRegister::new().with_b1_tilemap_size_y(TilemapSize::Double)),
            0x0008
        );
        assert_eq!(
            tile(TileSizeRegister::new().with_b4_tilemap_size_y(TilemapSize::Double)),
            0x0001
        );

        let palette = |r: PaletteRegister| u16::from(r);
        assert_eq!(
            palette(PaletteRegister::new().with_palette_offset(0xFF)),
            0xFF00
        );
        assert_eq!(
            palette(PaletteRegister::new().with_two_bit_tiles(1)),
            0x0004
        );
        assert_eq!(
            palette(PaletteRegister::new().with_palette_size(PaletteSize::ThirtyTwo)),
            0x0003
        );

        let status = |r: StatusRegister| u16::from(r);
        assert_eq!(status(StatusRegister::new().with_ppu_version(15)), 0x000F);
        assert_eq!(
            status(StatusRegister::new().with_output_mode(OutputMode::Pal)),
            0x0010
        );
        assert_eq!(
            status(StatusRegister::new().with_sprite_overflow(1)),
            0x0020
        );
        assert_eq!(
            status(StatusRegister::new().with_line_interrupt_pending(1)),
            0x0040
        );
        assert_eq!(
            status(StatusRegister::new().with_vertical_blanking(1)),
            0x0080
        );

        let intctl = |r: InterruptControlRegister| u16::from(r);
        assert_eq!(
            intctl(InterruptControlRegister::new().with_vertical_sync_enable(1)),
            0x0001
        );
        assert_eq!(
            intctl(InterruptControlRegister::new().with_line_interrupt_enable(1)),
            0x0002
        );
    }
}
