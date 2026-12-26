//! How many CLKI cycles a bus access takes at each part of the system (system manual, "How Long
//! Each Device Takes").
//!
//! A cycle takes one CLKI cycle if the device asserts BACK and drives a read's data in the cycle
//! it is selected. A device that cannot adds wait states, one cycle at a time. A device that
//! answers in `n` cycles has `n - 1` wait states.

use crate::region_of;

/// SIRCADA registers, palette and sprite table: no wait states.
pub const SIRCADA_REGISTER_CYCLES: u32 = 1;
/// SIRCADA video memory: one wait state.
pub const SIRCADA_VIDEO_MEMORY_CYCLES: u32 = 2;
/// SIRCAS registers: no wait states.
pub const SIRCAS_REGISTER_CYCLES: u32 = 1;
/// Working memory: one wait state.
pub const WORKING_MEMORY_CYCLES: u32 = 2;
/// System ROM: two wait states.
pub const SYSTEM_ROM_CYCLES: u32 = 3;
/// Cartridge: two wait states.
pub const CARTRIDGE_CYCLES: u32 = 3;
/// SIRCULAR's registers (serial I/O): one wait state.
pub const SIRCULAR_CYCLES: u32 = 2;

/// Every instruction makes two bus accesses to be fetched, one for each word.
const FETCH_ACCESSES: u32 = 2;
/// Phases of an ordinary instruction before wait states are added.
const INSTRUCTION_CYCLES: u32 = 6;

/// The cycles one access takes in a region whose devices all answer at the same speed.
///
/// Regions 3 and 4 hold the video and audio chips, whose speed depends on the address, and
/// regions 6 and 7 have no device (the access ends in a bus error), so they have no figure.
///
/// Region 0 is the figure for working memory, which is what it selects once the boot overlay is
/// cleared. While the overlay is set, the cartridge answers region 0 instead and takes
/// [`CARTRIDGE_CYCLES`], as does the system ROM if it is what the overlay selects.
#[must_use]
pub const fn region_access_cycles(region: usize) -> Option<u32> {
    match region {
        0 => Some(WORKING_MEMORY_CYCLES),
        1 => Some(SYSTEM_ROM_CYCLES),
        2 => Some(CARTRIDGE_CYCLES),
        5 => Some(SIRCULAR_CYCLES),
        _ => None,
    }
}

/// The cycles of an ordinary instruction (one that makes no access of its own) fetched from
/// memory whose accesses take `access_cycles`: 6 plus two for each wait state.
#[must_use]
pub const fn ordinary_instruction_cycles(access_cycles: u32) -> u32 {
    INSTRUCTION_CYCLES + FETCH_ACCESSES * (access_cycles - 1)
}

/// The cycles of an ordinary instruction fetched from the given address.
///
/// This is for the map after the boot overlay has been cleared. During the overlay, region 0 is answered by the cartridge or
/// the ROM, so an instruction fetched from it takes [`ordinary_instruction_cycles`] of that
/// device's figure (10), not the 8 given here.
#[must_use]
pub const fn ordinary_instruction_cycles_at(address: u32) -> Option<u32> {
    match region_access_cycles(region_of(address)) {
        Some(cycles) => Some(ordinary_instruction_cycles(cycles)),
        None => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // The system manual, Table "Instructions That Fit in the Picture, With Wait States".
    #[test]
    fn an_ordinary_instruction_takes_8_cycles_from_working_memory_and_10_from_rom_or_cartridge() {
        assert_eq!(ordinary_instruction_cycles(WORKING_MEMORY_CYCLES), 8);
        assert_eq!(ordinary_instruction_cycles(SYSTEM_ROM_CYCLES), 10);
        assert_eq!(ordinary_instruction_cycles(CARTRIDGE_CYCLES), 10);
        assert_eq!(ordinary_instruction_cycles(1), 6);
    }

    #[test]
    fn region_0_is_slower_while_the_boot_overlay_selects_the_cartridge() {
        assert_eq!(ordinary_instruction_cycles_at(0), Some(8));
        assert_eq!(ordinary_instruction_cycles(CARTRIDGE_CYCLES), 10);
    }

    #[test]
    fn regions_have_the_figure_of_the_wait_state_table() {
        assert_eq!(region_access_cycles(0), Some(2));
        assert_eq!(region_access_cycles(1), Some(3));
        assert_eq!(region_access_cycles(2), Some(3));
        assert_eq!(region_access_cycles(3), None);
        assert_eq!(region_access_cycles(4), None);
        assert_eq!(region_access_cycles(5), Some(2));
        assert_eq!(region_access_cycles(6), None);
        assert_eq!(region_access_cycles(7), None);
        assert_eq!(ordinary_instruction_cycles_at(0x0000_1234), Some(8));
        assert_eq!(ordinary_instruction_cycles_at(0x0040_0000), Some(10));
        assert_eq!(ordinary_instruction_cycles_at(0x00C0_0000), None);
    }

    #[test]
    fn the_budget_table_follows_from_the_cycle_counts() {
        use crate::clock::{Region, CYCLES_PER_LINE};
        // The manual rounds each figure to the nearest instruction.
        let fit = |cycles: u32, per: u32| (cycles + per / 2) / per;
        for (region, working, rom, vblank_working, vblank_rom) in [
            (Region::Ntsc, 22_336, 17_868, 3_240, 2_592),
            (Region::Pal, 26_598, 21_278, 7_502, 6_002),
        ] {
            assert_eq!(fit(region.cycles_per_frame(), 8), working);
            assert_eq!(fit(region.cycles_per_frame(), 10), rom);
            assert_eq!(fit(region.vertical_blanking_cycles(), 8), vblank_working);
            assert_eq!(fit(region.vertical_blanking_cycles(), 10), vblank_rom);
        }
        assert_eq!(Region::Ntsc.vertical_blanking_cycles(), 25_916);
        assert_eq!(Region::Pal.vertical_blanking_cycles(), 60_016);
        assert!((f64::from(CYCLES_PER_LINE) / 8.0 - 85.3).abs() < 0.05);
        assert!((f64::from(CYCLES_PER_LINE) / 10.0 - 68.2).abs() < 0.05);
    }
}
