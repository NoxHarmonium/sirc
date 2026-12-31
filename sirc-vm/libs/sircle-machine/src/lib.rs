//! SIRCLE as a configuration of the generic bus (system manual, "The Bus and the Address Map").
//!
//! The bus knows regions, a boot overlay and devices. This is the one place that says which device
//! is in which region: working memory in region 0, the system ROM in region 1, the cartridge in
//! region 2, the chips from region 3 to SIRCULAR in region 5, and, for the simulator only, extra
//! devices in region 7.

#![warn(clippy::all, clippy::pedantic, clippy::nursery)]
#![allow(
    clippy::missing_errors_doc,
    clippy::too_many_lines,
    // Not stable yet - try again later
    clippy::missing_const_for_fn,
    clippy::missing_panics_doc
)]
#![deny(warnings)]

mod chips;

pub use chips::{sample_rate_hz, Audio, Chips};

use device_ram::{
    new_ram_device_with_latency, new_ram_device_with_words, new_rom_device_with_latency, new_rom_device_with_save_ram,
    new_rom_device_with_words,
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
/// SIRCADA, the video chip, at the start of its region.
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
pub const DEBUG: &str = "DEBUG";

/// A cartridge fills its region: 2M words, 4 MiB.
pub const CARTRIDGE_WORDS: u32 = REGION_WORDS;
/// The first word of the cartridge.
pub const CARTRIDGE_ADDRESS: u32 = CARTRIDGE_REGION << 21;
/// The lowest address a save RAM can have. The system ROM's start-up CRC covers the 65,536 words
/// below it, so data there that changes would fail the check.
pub const SAVE_RAM_LOWEST_ADDRESS: u32 = CARTRIDGE_ADDRESS + 0x1_0000;

/// The words of RAM on a development cartridge: 1 MiB, eight 128K by 8 static RAMs. It repeats
/// through the rest of the cartridge's region.
pub const DEV_CARTRIDGE_WORDS: u32 = 0x8_0000;

/// A development cartridge: battery-backed RAM where a game cartridge has its ROM, so that a
/// program can be sent to the console and patched in place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DevCartridge {
    /// The write protect switch. Set, writes are ignored as a ROM ignores them.
    pub write_protected: bool,
}

/// What a mapped machine's development cartridge holds now.
///
/// # Panics
/// Will panic if there is no cartridge.
#[must_use]
pub fn read_dev_cartridge(bus: &mut BusPeripheral) -> Vec<u8> {
    bus.dump_segment(CARTRIDGE)
}

/// A battery-backed RAM on the cartridge, beside its ROM (system manual, "The Cartridge").
pub struct SaveRam {
    /// The bus address of its first word, at least `SAVE_RAM_LOWEST_ADDRESS`.
    pub address: u32,
    /// What it holds, two bytes a word, big endian. Its length is the size of the RAM.
    pub contents: Vec<u8>,
}

/// Checks that a save RAM of `words` words at `address` fits in the cartridge's region, above the
/// words the system ROM checks.
///
/// # Errors
/// Returns a message saying what is wrong with the place.
pub fn check_save_ram_place(address: u32, words: u32) -> Result<(), String> {
    let end = CARTRIDGE_ADDRESS + CARTRIDGE_WORDS;
    if words == 0
        || address < SAVE_RAM_LOWEST_ADDRESS
        || address.checked_add(words).is_none_or(|last| last > end)
    {
        return Err(format!(
            "a save RAM of 0x{words:X} words at 0x{address:06X} is not within 0x{SAVE_RAM_LOWEST_ADDRESS:06X} \
             to 0x{:06X}",
            end - 1
        ));
    }
    Ok(())
}

/// What a mapped machine's save RAM of `words` words at `address` holds now.
///
/// # Panics
/// Will panic if there is no cartridge, or the place is not one `check_save_ram_place` accepts.
#[must_use]
pub fn read_save_ram(bus: &mut BusPeripheral, address: u32, words: u32) -> Vec<u8> {
    let first = (address - CARTRIDGE_ADDRESS) as usize * 2;
    bus.dump_segment(CARTRIDGE)[first..first + words as usize * 2].to_vec()
}

/// The system ROM is one 64K-word segment.
const SEGMENT_BYTES: usize = 0x2_0000;
pub const SIMULATOR_BASE: u32 = SIMULATOR_REGION << 21;
/// The debug device is the second segment of region 7.
pub const DEBUG_ADDRESS: u32 = SIMULATOR_BASE + 0x1_0000;
/// Words the debug device answers to (its registers).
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
    /// Makes the cartridge a development cartridge, holding `cartridge` in its RAM.
    pub dev_cartridge: Option<DevCartridge>,
    /// The cartridge's save RAM. With none, every write to the cartridge is ignored.
    pub save_ram: Option<SaveRam>,
    pub video: Option<Box<dyn MemoryMappedDevice>>,
    pub audio: Option<Box<dyn MemoryMappedDevice>>,
    pub sircular: Option<Box<dyn MemoryMappedDevice>>,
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

        if self.dev_cartridge.is_some() {
            if self.save_ram.is_some() {
                return Err("a development cartridge is all RAM and has no save RAM".into());
            }
            let Some(cartridge) = &self.cartridge else {
                return Err("a development cartridge needs contents".into());
            };
            if cartridge.len() > DEV_CARTRIDGE_WORDS as usize * 2 {
                return Err(format!(
                    "the image is {} bytes but a development cartridge holds {}",
                    cartridge.len(),
                    DEV_CARTRIDGE_WORDS * 2
                ));
            }
        }
        // What is loaded into the cartridge and, with a save RAM, which words take writes.
        let save_words = match &self.save_ram {
            None => None,
            Some(save) => {
                let Some(cartridge) = &self.cartridge else {
                    return Err("a save RAM is part of a cartridge: give --cartridge".into());
                };
                if save.contents.len() % 2 != 0 {
                    return Err("a save RAM holds whole words".into());
                }
                let words = u32::try_from(save.contents.len() / 2).unwrap_or(u32::MAX);
                check_save_ram_place(save.address, words)?;
                let first = save.address - CARTRIDGE_ADDRESS;
                if cartridge.len() > first as usize * 2 {
                    return Err(format!(
                        "the CARTRIDGE image is {} bytes and reaches into the save RAM at 0x{:06X}",
                        cartridge.len(),
                        save.address
                    ));
                }
                Some(first..first + words)
            }
        };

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
        if let Some(mut image) = self.cartridge {
            let device = match (save_words, self.save_ram) {
                (Some(words), Some(save)) => {
                    image.resize(words.start as usize * 2, 0);
                    image.extend_from_slice(&save.contents);
                    new_rom_device_with_save_ram(CARTRIDGE_CYCLES, CARTRIDGE_WORDS, words)
                }
                _ => match self.dev_cartridge {
                    None => new_rom_device_with_words(CARTRIDGE_CYCLES, CARTRIDGE_WORDS),
                    Some(DevCartridge {
                        write_protected: true,
                    }) => new_rom_device_with_words(CARTRIDGE_CYCLES, DEV_CARTRIDGE_WORDS),
                    Some(_) => new_ram_device_with_words(CARTRIDGE_CYCLES, DEV_CARTRIDGE_WORDS),
                },
            };
            bus.map_region(CARTRIDGE, CARTRIDGE_REGION as usize, true, Box::new(device));
            bus.load_binary_data_into_segment(CARTRIDGE, &image);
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
