use std::{any::Any, cell::RefCell, ops::Range};

use log::{trace, warn};
use peripheral_bus::memory_mapped_device::MemoryMapped;
use peripheral_bus::{
    device::BusAssertions, device::Cycle, device::Device, memory_mapped_device::MemoryMappedDevice,
};

/// The words in a standard segment, A0 to A15.
pub const SEGMENT_WORDS: u32 = 0x1_0000;

pub enum SegmentMemCell {
    /// The whole memory, two bytes a word. It is allocated at its full size, whatever is loaded.
    RawMemory(Box<[u8]>),
}

pub struct RamDevice {
    // TODO: Does this still need to be RefCell?
    // category=Refactoring
    pub mem_cell: RefCell<SegmentMemCell>,
    /// How many clock cycles a bus access takes (1 = respond immediately, 2+ = wait states).
    access_latency_clocks: u32,
    /// A ROM answers a write like a read, after the same wait, but keeps what it holds.
    read_only: bool,
    /// The words of a read-only device that do take a write: the save RAM of a cartridge. Empty
    /// for most devices.
    write_window: Range<u32>,
    /// Saved bus assertions from when the current operation started. `Some` means an operation
    /// is in progress and the countdown runs every poll regardless of external bus state.
    active_request: Option<BusAssertions>,
    clocks_remaining: u32,
}

#[must_use]
pub fn new_ram_device_standard() -> RamDevice {
    new_ram_device_with_latency(1)
}

#[must_use]
pub fn new_ram_device_with_latency(access_latency_clocks: u32) -> RamDevice {
    new_ram_device_with_words(access_latency_clocks, SEGMENT_WORDS)
}

/// A RAM of `words` 16-bit words, which a device mapped over a larger window than a segment
/// needs, such as a cartridge that fills a region.
///
/// # Panics
/// Will panic if the latency is 0 or `words` is not a power of two.
#[must_use]
pub fn new_ram_device_with_words(access_latency_clocks: u32, words: u32) -> RamDevice {
    assert!(
        words.is_power_of_two(),
        "a memory has a power of two words, not {words}"
    );
    assert!(
        access_latency_clocks >= 1,
        "access_latency_clocks must be at least 1"
    );
    RamDevice {
        mem_cell: RefCell::new(SegmentMemCell::RawMemory(
            vec![0; words as usize * 2].into_boxed_slice(),
        )),
        access_latency_clocks,
        read_only: false,
        write_window: 0..0,
        active_request: None,
        clocks_remaining: 0,
    }
}

/// A read-only memory, for the system ROM and a cartridge. It answers every cycle like a RAM
/// with the same latency, but a write is acknowledged and ignored, as the system manual has the
/// ROM do (a write to its region is what clears the boot overlay). Load it with the host loader.
///
/// # Panics
/// Will panic if the latency is 0.
#[must_use]
pub fn new_rom_device_with_latency(access_latency_clocks: u32) -> RamDevice {
    new_rom_device_with_words(access_latency_clocks, SEGMENT_WORDS)
}

/// A read-only memory of `words` words (see `new_rom_device_with_latency`).
///
/// # Panics
/// Will panic if the latency is 0 or `words` is not a power of two.
#[must_use]
pub fn new_rom_device_with_words(access_latency_clocks: u32, words: u32) -> RamDevice {
    RamDevice {
        read_only: true,
        ..new_ram_device_with_words(access_latency_clocks, words)
    }
}

/// A read-only memory with a window of RAM in it, as a cartridge with a save RAM beside its ROM
/// is. A write to a word in `save` is kept; any other is ignored as a ROM ignores it. Both have
/// the same wait states.
///
/// # Panics
/// Will panic if the latency is 0, `words` is not a power of two, or `save` does not end within
/// the memory.
#[must_use]
pub fn new_rom_device_with_save_ram(
    access_latency_clocks: u32,
    words: u32,
    save: Range<u32>,
) -> RamDevice {
    assert!(
        save.end <= words,
        "the save RAM {save:?} is outside {words} words"
    );
    RamDevice {
        write_window: save,
        ..new_rom_device_with_words(access_latency_clocks, words)
    }
}

impl Device for RamDevice {
    fn poll(&mut self, bus_assertions: BusAssertions, selected: bool) -> BusAssertions {
        // RSTO resets the chips on the bus. A reset device abandons the transaction it was working
        // on, so the request is dropped without being answered. The stored words survive: the
        // reset line does not clear RAM.
        if bus_assertions.reset_devices_on_bus {
            self.active_request = None;
            self.clocks_remaining = 0;
            return BusAssertions::default();
        }

        if selected && bus_assertions.bus_access_strobe && self.active_request.is_none() {
            trace!("Starting new request: assertions: {:?}", bus_assertions);
            self.active_request = Some(bus_assertions);
            self.clocks_remaining = self.access_latency_clocks - 1;
        }

        if let Some(saved) = self.active_request {
            if bus_assertions.bus_acknowledge {
                warn!(
                    "Another device is asserting BACK. \
                    Are there two conflicting devices on the bus? \
                    Previous request will be discarded. \
                    Active Request: {:?} \
                    Current Bus Assertions: {:?}",
                    self.active_request, bus_assertions
                );
                self.active_request = None;
            } else if self.clocks_remaining == 0 {
                trace!("clocks_remaining == 0, finishing request...");

                self.active_request = None;
                if self.read_only
                    && matches!(saved.op, peripheral_bus::device::BusOperation::Write)
                    && !self
                        .write_window
                        .contains(&(saved.address & self.address_mask()))
                {
                    return BusAssertions {
                        bus_acknowledge: true,
                        device_was_activated: true,
                        ..BusAssertions::default()
                    };
                }
                return self.perform_bus_io(saved, true);
            } else {
                self.clocks_remaining -= 1;
            }
            BusAssertions {
                device_was_activated: true,
                ..BusAssertions::default()
            }
        } else {
            BusAssertions::default()
        }
    }

    // RAM has no state that changes with time while idle, so there is nothing to catch up. The
    // default `catch_up_to` is right.

    /// Only a request that is waiting out its latency needs the next clock. An idle RAM does
    /// nothing until it is selected, and then it is polled anyway.
    fn next_event_cycle(&self, now: Cycle) -> Option<Cycle> {
        self.active_request.map(|_| now + 1)
    }

    // An idle RAM asserts nothing, and holds no interrupt line, as the default `held_interrupts` says.

    fn as_any(&mut self) -> &mut dyn Any {
        self
    }
}

impl MemoryMapped for RamDevice {
    fn read_address(&self, address: u32) -> u16 {
        let address_pointer = address as usize * 2;

        // Range check?
        let cell = self.mem_cell.borrow();

        let SegmentMemCell::RawMemory(ref mem) = *cell;
        let raw_memory: &[u8] = &mem[..];

        let byte_pair: [u8; 2] = raw_memory[address_pointer..=address_pointer + 1]
            .try_into()
            .unwrap();
        u16::from_be_bytes(byte_pair)
    }
    fn write_address(&mut self, address: u32, value: u16) {
        let address_pointer = address as usize * 2;
        let byte_pair: [u8; 2] = u16::to_be_bytes(value);

        let mut cell = self.mem_cell.borrow_mut();

        let SegmentMemCell::RawMemory(ref mut mem) = *cell;
        let raw_memory: &mut [u8] = &mut mem[..];
        raw_memory[address_pointer] = byte_pair[0];
        raw_memory[address_pointer + 1] = byte_pair[1];
    }
}

impl MemoryMappedDevice for RamDevice {
    fn address_mask(&self) -> u32 {
        let cell = self.mem_cell.borrow();
        let SegmentMemCell::RawMemory(ref mem) = *cell;
        // The memory has a power of two words, so the mask is the address lines it is wired to.
        u32::try_from(mem.len() / 2 - 1).unwrap_or(u32::MAX)
    }
    fn read_raw_bytes(&self, limit: u32) -> Vec<u8> {
        let cell = self.mem_cell.borrow();

        let SegmentMemCell::RawMemory(ref mem) = *cell;
        let raw_memory: &[u8] = &mem[..];

        // TODO: Is this efficient in rust? Does it get optimised?
        // category=Performance
        raw_memory
            .iter()
            .take(limit as usize * 2)
            .copied()
            .collect()
    }
    fn write_raw_bytes(&mut self, binary_data: &[u8]) {
        let mut cell = self.mem_cell.borrow_mut();
        let SegmentMemCell::RawMemory(ref mut mem) = *cell;
        let raw_memory: &mut [u8] = &mut mem[..];

        raw_memory[0..binary_data.len()].copy_from_slice(binary_data);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use peripheral_bus::device::BusOperation;

    fn read_request(address: u32) -> BusAssertions {
        BusAssertions {
            address,
            op: BusOperation::Read,
            bus_access_strobe: true,
            ..BusAssertions::default()
        }
    }

    #[test]
    fn reset_on_the_bus_abandons_the_request_in_progress_but_keeps_the_contents() {
        let mut ram = new_ram_device_with_latency(3);
        ram.write_address(0x10, 0xBEEF);

        // The request is accepted and is still waiting on its latency.
        let started = ram.poll(read_request(0x10), true);
        assert!(started.device_was_activated);
        assert!(ram.active_request.is_some());

        let during_reset = ram.poll(
            BusAssertions {
                reset_devices_on_bus: true,
                ..BusAssertions::default()
            },
            false,
        );
        assert!(!during_reset.device_was_activated);
        assert!(!during_reset.bus_acknowledge);
        assert!(ram.active_request.is_none());

        // The abandoned request never completes, even if the strobe is still high afterwards.
        for _ in 0..4 {
            assert!(!ram.poll(BusAssertions::default(), false).bus_acknowledge);
        }
        assert_eq!(ram.read_address(0x10), 0xBEEF);
    }

    fn write_request(address: u32, data: u16) -> BusAssertions {
        BusAssertions {
            address,
            data,
            op: BusOperation::Write,
            bus_access_strobe: true,
            ..BusAssertions::default()
        }
    }

    /// Runs a request to its answer and returns the polls it took.
    fn polls_to_answer(device: &mut RamDevice, request: BusAssertions) -> (usize, BusAssertions) {
        let mut response = device.poll(request, true);
        let mut polls = 1;
        while !response.bus_acknowledge {
            response = device.poll(request, true);
            polls += 1;
            assert!(polls < 20, "no answer");
        }
        (polls, response)
    }

    #[test]
    fn a_rom_reads_like_a_ram_with_the_same_wait_states() {
        for latency in [1, 2, 3] {
            let mut rom = new_rom_device_with_latency(latency);
            rom.write_raw_bytes(&[0x12, 0x34]);
            let (polls, response) = polls_to_answer(&mut rom, read_request(0));
            assert_eq!(polls, latency as usize);
            assert_eq!(response.data, 0x1234);
        }
    }

    #[test]
    fn a_rom_acknowledges_a_write_after_the_same_wait_and_keeps_what_it_holds() {
        let mut rom = new_rom_device_with_latency(3);
        rom.write_raw_bytes(&[0x12, 0x34]);
        let (polls, response) = polls_to_answer(&mut rom, write_request(0, 0xFFFF));
        assert_eq!(polls, 3);
        assert!(response.device_was_activated);
        assert_eq!(rom.read_address(0), 0x1234);
    }

    #[test]
    fn a_save_ram_takes_writes_to_its_words_only_after_the_same_wait() {
        let mut cartridge = new_rom_device_with_save_ram(3, 16, 4..8);
        for address in [3, 4, 7, 8] {
            let (polls, _) = polls_to_answer(&mut cartridge, write_request(address, 0xBEEF));
            assert_eq!(polls, 3);
        }
        let kept: Vec<u16> = [3, 4, 7, 8]
            .map(|address| cartridge.read_address(address))
            .to_vec();
        assert_eq!(kept, [0, 0xBEEF, 0xBEEF, 0]);
    }

    #[test]
    fn a_ram_stores_a_write() {
        let mut ram = new_ram_device_with_latency(2);
        let _ = polls_to_answer(&mut ram, write_request(4, 0xBEEF));
        assert_eq!(ram.read_address(4), 0xBEEF);
    }
}
