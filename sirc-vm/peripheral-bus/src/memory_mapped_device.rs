use std::any::Any;

use log::trace;

use crate::{
    conversion::{bytes_to_words, words_to_bytes},
    device::{BusAssertions, BusOperation, Device},
};

// The first word is generally used as a "chip select" and the second word is the address used by the device
pub const ADDRESS_MASK: u32 = 0x0000_FFFF;

pub trait MemoryMapped {
    fn read_address(&self, address: u32) -> u16;
    fn write_address(&mut self, address: u32, value: u16);
}

#[allow(clippy::cast_possible_truncation)]
pub trait MemoryMappedDevice: MemoryMapped + Device {
    /// The address lines the device is wired to: the word it sees is `address & address_mask()`.
    /// A device with more than 64K words overrides this, so it is not repeated every segment.
    fn address_mask(&self) -> u32 {
        ADDRESS_MASK
    }
    /// How many words `write_raw_bytes` can take, if that is fewer than the words the device
    /// answers to: a chip whose memory is only part of its segment. The bus refuses a bigger load
    /// instead of letting the device cut it short.
    fn raw_capacity_words(&self) -> Option<u32> {
        None
    }
    /// Shortcut to get data out of the device fast for testing/debugging
    /// Does not represent anything in hardware
    fn read_raw_bytes(&self, limit: u32) -> Vec<u8> {
        // This default implementation will probably be very slow for devices that store a lot of data
        // You'll probably want to write a specialisation for them. It will be fine for devices that just have a
        // few registers.
        let words: Vec<u16> = (0..limit)
            .map(|address| self.read_address(address))
            .collect();
        words_to_bytes(&words)
    }
    /// Shortcut to get data into the device fast for testing/debugging
    /// Does not represent anything in hardware
    fn write_raw_bytes(&mut self, binary_data: &[u8]) {
        // This default implementation will probably be very slow for devices that store a lot of data
        // You'll probably want to write a specialisation for them. It will be fine for devices that just have a
        // few registers.
        let words = bytes_to_words(binary_data);
        for (address, word) in words.iter().enumerate() {
            self.write_address(address as u32, *word);
        }
    }

    fn perform_bus_io(&mut self, bus_assertions: BusAssertions, selected: bool) -> BusAssertions {
        if selected && bus_assertions.bus_access_strobe {
            let address = bus_assertions.address & self.address_mask();
            match bus_assertions.op {
                BusOperation::Read => BusAssertions {
                    data: self.read_address(address),
                    bus_acknowledge: true,
                    device_was_activated: true,
                    ..BusAssertions::default()
                },
                BusOperation::Write => {
                    self.write_address(address, bus_assertions.data);
                    BusAssertions {
                        bus_acknowledge: true,
                        device_was_activated: true,
                        ..BusAssertions::default()
                    }
                }
            }
        } else {
            BusAssertions::default()
        }
    }
}

pub struct StubMemoryMappedDevice {
    data: Vec<u16>,
}

impl Device for StubMemoryMappedDevice {
    fn poll(&mut self, bus_assertions: BusAssertions, selected: bool) -> BusAssertions {
        self.perform_bus_io(bus_assertions, selected)
    }
    fn as_any(&mut self) -> &mut dyn Any {
        self
    }
}

impl MemoryMapped for StubMemoryMappedDevice {
    fn read_address(&self, address: u32) -> u16 {
        self.data[address as usize]
    }

    fn write_address(&mut self, address: u32, value: u16) {
        self.data[address as usize] = value;
    }
}

impl MemoryMappedDevice for StubMemoryMappedDevice {
    fn address_mask(&self) -> u32 {
        // The stub has a power of two words.
        u32::try_from(self.data.len() - 1).unwrap_or(u32::MAX)
    }

    fn read_raw_bytes(&self, limit: u32) -> Vec<u8> {
        let words = &self.data[..limit as usize];
        words_to_bytes(words)
    }

    fn write_raw_bytes(&mut self, binary_data: &[u8]) {
        trace!("write_raw_bytes: len: {}", binary_data.len());
        let words = bytes_to_words(binary_data);
        self.data[..words.len()].copy_from_slice(words.as_slice());
    }
}

#[must_use]
pub fn new_stub_memory_mapped_device() -> StubMemoryMappedDevice {
    StubMemoryMappedDevice {
        data: vec![0; u16::MAX as usize + 1],
    }
}

/// A stub of `words` words (a power of two), which sees only the address lines below them.
///
/// # Panics
/// Will panic if `words` is not a power of two.
#[must_use]
pub fn new_stub_memory_mapped_device_with_words(words: usize) -> StubMemoryMappedDevice {
    assert!(words.is_power_of_two(), "a stub has a power of two words");
    StubMemoryMappedDevice {
        data: vec![0; words],
    }
}
