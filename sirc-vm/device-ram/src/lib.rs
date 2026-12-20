use std::{
    any::Any,
    cell::RefCell,
    fs::{File, OpenOptions},
    path::PathBuf,
};

use log::{trace, warn};
use memmap::{MmapMut, MmapOptions};
use peripheral_bus::memory_mapped_device::MemoryMapped;
use peripheral_bus::{
    device::BusAssertions, device::Cycle, device::Device, memory_mapped_device::MemoryMappedDevice,
};

pub enum SegmentMemCell {
    // At the moment, all raw segments get the maximum allowable of memory allocated
    // for a single segment (16 bit address). This is wasteful but not a huge issue
    // at the moment running on a machine with GBs of memory
    RawMemory(Box<[u8; (0xFFFF * 2) + 2]>),
    FileMapped(Box<File>, Box<MmapMut>),
}

pub struct RamDevice {
    // TODO: Does this still need to be RefCell?
    // category=Refactoring
    pub mem_cell: RefCell<SegmentMemCell>,
    /// How many clock cycles a bus access takes (1 = respond immediately, 2+ = wait states).
    access_latency_clocks: u32,
    /// A ROM answers a write like a read, after the same wait, but keeps what it holds.
    read_only: bool,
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
    assert!(
        access_latency_clocks >= 1,
        "access_latency_clocks must be at least 1"
    );
    RamDevice {
        mem_cell: RefCell::new(SegmentMemCell::RawMemory(Box::new([0; (0xFFFF * 2) + 2]))),
        access_latency_clocks,
        read_only: false,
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
    RamDevice {
        read_only: true,
        ..new_ram_device_with_latency(access_latency_clocks)
    }
}

/**
 * # Panics
 *
 * Will throw if the file can't be opened for whatever reason.
 * See the open method of `OpenOptions` for possible errors
 */
#[must_use]
pub fn new_ram_device_file_mapped(file_path: PathBuf) -> RamDevice {
    // TODO: Remove `unwrap` statements
    // category=Refactoring
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .open(file_path)
        .unwrap();
    let mmap = unsafe { MmapOptions::new().map_mut(&file).unwrap() };

    RamDevice {
        mem_cell: RefCell::new(SegmentMemCell::FileMapped(Box::new(file), Box::new(mmap))),
        access_latency_clocks: 1,
        read_only: false,
        active_request: None,
        clocks_remaining: 0,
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
                if self.read_only && matches!(saved.op, peripheral_bus::device::BusOperation::Write)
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
    fn lazy_polling(&self) -> bool {
        true
    }

    // RAM has no state that changes with time while idle, so there is nothing to catch up. The
    // default `catch_up_to` is right.

    /// Only a request that is waiting out its latency needs the next clock. An idle RAM does
    /// nothing until it is selected, and then it is polled anyway.
    fn next_event_cycle(&self, now: Cycle) -> Option<Cycle> {
        self.active_request.map(|_| now + 1)
    }

    // An idle RAM asserts nothing, which is what the default `held_outputs` returns.

    fn as_any(&mut self) -> &mut dyn Any {
        self
    }
}

impl MemoryMapped for RamDevice {
    fn read_address(&self, address: u32) -> u16 {
        let address_pointer = address as usize * 2;

        // Range check?
        let cell = self.mem_cell.borrow();

        let raw_memory: &[u8] = match *cell {
            SegmentMemCell::RawMemory(ref mem) => &mem[..],
            SegmentMemCell::FileMapped(_, ref mmap) => &mmap[..],
        };

        let byte_pair: [u8; 2] = raw_memory[address_pointer..=address_pointer + 1]
            .try_into()
            .unwrap();
        u16::from_be_bytes(byte_pair)
    }
    fn write_address(&mut self, address: u32, value: u16) {
        let address_pointer = address as usize * 2;
        let byte_pair: [u8; 2] = u16::to_be_bytes(value);

        let mut cell = self.mem_cell.borrow_mut();

        let raw_memory: &mut [u8] = match *cell {
            SegmentMemCell::RawMemory(ref mut mem) => &mut mem[..],
            SegmentMemCell::FileMapped(_, ref mut mmap) => &mut mmap[..],
        };
        raw_memory[address_pointer] = byte_pair[0];
        raw_memory[address_pointer + 1] = byte_pair[1];
    }
}

impl MemoryMappedDevice for RamDevice {
    fn read_raw_bytes(&self, limit: u32) -> Vec<u8> {
        let cell = self.mem_cell.borrow();

        let raw_memory: &[u8] = match *cell {
            SegmentMemCell::RawMemory(ref mem) => &mem[..],
            SegmentMemCell::FileMapped(_, ref mmap) => &mmap[..],
        };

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
        let raw_memory: &mut [u8] = match *cell {
            SegmentMemCell::RawMemory(ref mut mem) => &mut mem[..],
            SegmentMemCell::FileMapped(_, ref mut mmap) => &mut mmap[..],
        };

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
    fn a_ram_stores_a_write() {
        let mut ram = new_ram_device_with_latency(2);
        let _ = polls_to_answer(&mut ram, write_request(4, 0xBEEF));
        assert_eq!(ram.read_address(4), 0xBEEF);
    }
}
