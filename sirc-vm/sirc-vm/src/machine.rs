//! SIRCLE as a configuration of the generic bus (system manual, "The Bus and the Address Map").
//!
//! The bus knows regions, a boot overlay and devices. This is the one place that says which device
//! is in which region: working memory in region 0, the system ROM in region 1, the cartridge in
//! region 2, the chips from region 3 to SIRCULAR in region 5, and, for the simulator only, extra
//! devices in region 7.

use device_ram::{
    new_ram_device_with_latency, new_rom_device_with_latency, new_rom_device_with_words,
};
use log::warn;
use peripheral_bus::{
    memory_mapped_device::MemoryMappedDevice,
    timing::{CARTRIDGE_CYCLES, SYSTEM_ROM_CYCLES, WORKING_MEMORY_CYCLES},
    BusPeripheral, REGION_WORDS,
};

pub const WORKING_MEMORY_REGION: u32 = 0;
pub const SYSTEM_ROM_REGION: u32 = 1;
pub const CARTRIDGE_REGION: u32 = 2;
/// Where SIRCADA will be. Until it exists, the old video device is mapped at the start of it.
pub const VIDEO_REGION: u32 = 3;
/// SIRCAS, the sound chip: one 64K-word segment at the start of its region (SIRCAS manual, Memory
/// Map and Bus Access).
pub const AUDIO_REGION: u32 = 4;
/// SIRCULAR's own registers, which repeat every 256 words (SIRCULAR manual, Registers).
pub const SIRCULAR_REGION: u32 = 5;
/// Region 7 is a bus error on a real console. The simulator puts its own devices there.
pub const SIMULATOR_REGION: u32 = 7;

pub const WORKING_MEMORY: &str = "WORKING_MEMORY";
pub const SYSTEM_ROM: &str = "SYSTEM_ROM";
pub const CARTRIDGE: &str = "CARTRIDGE";
pub const VIDEO: &str = "VIDEO";
pub const AUDIO: &str = "AUDIO";
pub const SIRCULAR: &str = "SIRCULAR";
pub const TERMINAL: &str = "TERMINAL";
pub const DEBUG: &str = "DEBUG";

/// The first word of region 7 is where the terminal is, and the debug device is a segment on.
/// A cartridge fills its region: 2M words, 4 MiB.
pub const CARTRIDGE_WORDS: u32 = REGION_WORDS;
/// The system ROM is one 64K-word segment.
const SEGMENT_BYTES: usize = 0x2_0000;
pub const SIMULATOR_BASE: u32 = SIMULATOR_REGION << 21;
pub const TERMINAL_ADDRESS: u32 = SIMULATOR_BASE;
pub const DEBUG_ADDRESS: u32 = SIMULATOR_BASE + 0x1_0000;
/// Words each of the two simulator devices answers to (their registers).
const TERMINAL_WORDS: u32 = 0xF;
const DEBUG_WORDS: u32 = 0xF;
/// One past the last word of the 24-bit address space.
const ADDRESS_SPACE_END: u32 = 0x0100_0000;
/// Where the old video device is, until SIRCADA replaces it.
pub const VIDEO_ADDRESS: u32 = VIDEO_REGION << 21;
/// The video device's segment is all 64K words of its offset, the last word of video memory included.
pub const VIDEO_WORDS: u32 = 0x1_0000;
/// Where SIRCAS is, at segment `0x0080`.
pub const AUDIO_ADDRESS: u32 = AUDIO_REGION << 21;
/// The first register of SIRCULAR.
pub const SIRCULAR_ADDRESS: u32 = SIRCULAR_REGION << 21;
/// SIRCAS answers to all 16 bits of the offset: its registers, then the window to its memory.
pub const AUDIO_WORDS: u32 = 0x1_0000;

/// Extra plain RAM for programs that need more than the 128 KB of working memory, which a real
/// console does not have. It can only go in region 7.
pub struct ExtraRam {
    pub label: String,
    pub address: u32,
    /// The last word offset, as for `map_segment`.
    pub size: u32,
    pub writable: bool,
}

#[derive(Default)]
pub struct Sircle {
    /// The contents of the system ROM. With none, region 1 is not mapped.
    pub rom: Option<Vec<u8>>,
    /// The contents of the cartridge. With none, region 2 is not mapped (no cartridge is present).
    pub cartridge: Option<Vec<u8>>,
    pub video: Option<Box<dyn MemoryMappedDevice>>,
    pub audio: Option<Box<dyn MemoryMappedDevice>>,
    pub sircular: Option<Box<dyn MemoryMappedDevice>>,
    pub terminal: Option<Box<dyn MemoryMappedDevice>>,
    pub debug: Option<Box<dyn MemoryMappedDevice>>,
    pub extra_ram: Vec<ExtraRam>,
}

impl Sircle {
    /// Checks that a file of `bytes` bytes can go into, or come from, the RAM segment `label`:
    /// working memory or one of the extra RAM segments. (The ROM and the cartridge come from
    /// `--rom` and `--cartridge`.)
    ///
    /// # Errors
    /// Returns a message if there is no such RAM segment, or the file is larger than it.
    pub fn check_ram_file(&self, label: &str, bytes: usize) -> Result<(), String> {
        let segments = std::iter::once((WORKING_MEMORY, 0x1_0000))
            .chain(
                self.extra_ram
                    .iter()
                    .map(|ram| (ram.label.as_str(), ram.size)),
            )
            .collect::<Vec<_>>();
        let Some((_, words)) = segments.iter().find(|(name, _)| *name == label) else {
            let names: Vec<_> = segments.iter().map(|(name, _)| *name).collect();
            return Err(format!(
                "there is no RAM segment called {label} (there is {})",
                names.join(", ")
            ));
        };
        if bytes > *words as usize * 2 {
            return Err(format!(
                "the file is {bytes} bytes but RAM segment {label} is {words} words ({} bytes)",
                *words as usize * 2
            ));
        }
        Ok(())
    }

    /// Maps the machine onto `bus`.
    ///
    /// Returns an error if nothing would answer the reset vector (no ROM and no cartridge, so the
    /// first words of the address space would be a bus error), if an image is larger than its
    /// segment, or if extra RAM is outside region 7.
    pub fn map_onto(self, bus: &mut BusPeripheral) -> Result<(), String> {
        if self.rom.is_none() && self.cartridge.is_none() {
            return Err("nothing answers the reset vector: give --cartridge or --rom".into());
        }
        // Every range here is half open: `size` words from `address`, as `map_segment` checks.
        let mut ranges: Vec<(&str, u32, u32)> = Vec::new();
        if self.video.is_some() {
            ranges.push((VIDEO, VIDEO_ADDRESS, VIDEO_WORDS));
        }
        if self.audio.is_some() {
            ranges.push((AUDIO, AUDIO_ADDRESS, AUDIO_WORDS));
        }
        if self.terminal.is_some() {
            ranges.push((TERMINAL, TERMINAL_ADDRESS, TERMINAL_WORDS));
        }
        if self.debug.is_some() {
            ranges.push((DEBUG, DEBUG_ADDRESS, DEBUG_WORDS));
        }
        let reserved = [
            WORKING_MEMORY,
            SYSTEM_ROM,
            CARTRIDGE,
            VIDEO,
            AUDIO,
            SIRCULAR,
            TERMINAL,
            DEBUG,
        ];
        for (index, ram) in self.extra_ram.iter().enumerate() {
            if reserved.contains(&ram.label.as_str()) {
                return Err(format!(
                    "extra segment {} has the name of a built-in device; choose another label",
                    ram.label
                ));
            }
            if self.extra_ram[..index]
                .iter()
                .any(|other| other.label == ram.label)
            {
                return Err(format!("there are two extra segments called {}", ram.label));
            }
            if ram.address < SIMULATOR_BASE
                || ram
                    .address
                    .checked_add(ram.size)
                    .is_none_or(|end| end > ADDRESS_SPACE_END)
            {
                return Err(format!(
                    "extra segment {} is not in region 7 (0x{:06X} to 0x{:06X})",
                    ram.label,
                    SIMULATOR_BASE,
                    ADDRESS_SPACE_END - 1
                ));
            }
            ranges.push((&ram.label, ram.address, ram.size));
        }
        for (index, (label, address, size)) in ranges.iter().enumerate() {
            for (other_label, other_address, other_size) in &ranges[index + 1..] {
                if address < &(other_address + other_size) && other_address < &(address + size) {
                    return Err(format!(
                        "{label} and {other_label} overlap in region 7: both would answer the same \
                         access"
                    ));
                }
            }
        }
        // The system ROM is one 64K-word segment, repeated through its region. A cartridge is wired
        // to all the address lines, so it can fill its whole region.
        for (label, image, limit_bytes) in [
            (SYSTEM_ROM, &self.rom, SEGMENT_BYTES),
            (CARTRIDGE, &self.cartridge, CARTRIDGE_WORDS as usize * 2),
        ] {
            if image
                .as_ref()
                .is_some_and(|image| image.len() > limit_bytes)
            {
                return Err(format!(
                    "the {label} image is {} bytes, larger than the {limit_bytes} bytes it can hold",
                    image.as_ref().map_or(0, Vec::len)
                ));
            }
        }

        bus.map_region(
            WORKING_MEMORY,
            WORKING_MEMORY_REGION as usize,
            true,
            Box::new(new_ram_device_with_latency(WORKING_MEMORY_CYCLES)),
        );
        if self.rom.is_none() {
            // Flexible on purpose: a cartridge-only machine is allowed. The write that clears the
            // boot overlay still clears it (the decoder does that), but it goes to the ROM region,
            // which nothing answers, so the program that makes it takes a bus error.
            warn!(
                "no system ROM is mapped: the write that clears the boot overlay will clear it, \
                 but nothing answers it, so it is a bus error"
            );
        }
        // The ROM and the cartridge are mapped writable: a write to them is not a protection
        // error, the device just ignores it (and a write to the ROM clears the boot overlay).
        if let Some(rom) = &self.rom {
            bus.map_region(
                SYSTEM_ROM,
                SYSTEM_ROM_REGION as usize,
                true,
                Box::new(new_rom_device_with_latency(SYSTEM_ROM_CYCLES)),
            );
            bus.load_binary_data_into_segment(SYSTEM_ROM, rom);
        }
        if let Some(cartridge) = &self.cartridge {
            bus.map_region(
                CARTRIDGE,
                CARTRIDGE_REGION as usize,
                true,
                Box::new(new_rom_device_with_words(CARTRIDGE_CYCLES, CARTRIDGE_WORDS)),
            );
            bus.load_binary_data_into_segment(CARTRIDGE, cartridge);
        }
        // While the overlay is set the cartridge answers in region 0, or the ROM if there is none.
        bus.set_boot_overlay(
            WORKING_MEMORY_REGION as usize,
            &[CARTRIDGE_REGION as usize, SYSTEM_ROM_REGION as usize],
            SYSTEM_ROM_REGION as usize,
        );

        if let Some(video) = self.video {
            bus.map_segment(VIDEO, VIDEO_ADDRESS, VIDEO_WORDS, true, video);
        }
        if let Some(audio) = self.audio {
            bus.map_segment(AUDIO, AUDIO_ADDRESS, AUDIO_WORDS, true, audio);
        }
        if let Some(sircular) = self.sircular {
            bus.map_region(SIRCULAR, SIRCULAR_REGION as usize, true, sircular);
        }
        if let Some(terminal) = self.terminal {
            bus.map_segment(TERMINAL, TERMINAL_ADDRESS, TERMINAL_WORDS, true, terminal);
        }
        if let Some(debug) = self.debug {
            bus.map_segment(DEBUG, DEBUG_ADDRESS, DEBUG_WORDS, true, debug);
        }
        for ram in self.extra_ram {
            bus.map_segment(
                &ram.label,
                ram.address,
                ram.size,
                ram.writable,
                Box::new(new_ram_device_with_latency(WORKING_MEMORY_CYCLES)),
            );
        }
        Ok(())
    }
}
