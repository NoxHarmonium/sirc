#![warn(clippy::all, clippy::pedantic, clippy::nursery)]
#![allow(
    // I don't like this rule
    clippy::module_name_repetitions,
    // Will tackle this at the next clean up
    clippy::too_many_lines,
    // Might be good practice but too much work for now
    clippy::missing_errors_doc,
    // Not stable yet - try again later
    clippy::missing_const_for_fn,
    // I have a lot of temporary panics for debugging that will probably be cleaned up
    clippy::missing_panics_doc
)]
#![deny(warnings)]

// Addressing is technically only 24 bit
// Only use the 24 bits to match segments
const ADDRESS_MASK: u32 = 0x00FF_FFFF;

pub mod clock;
pub mod conversion;
pub mod device;
pub mod helpers;
pub mod memory_mapped_device;
pub mod reset_unit;

use std::fs::read;
use std::path::Path;

use device::{BusAssertions, BusOperation, Cycle, Device};
use log::{debug, warn};
use memory_mapped_device::MemoryMappedDevice;
use reset_unit::ResetUnit;

pub struct Segment {
    pub label: String,
    pub address: u32,
    pub size: u32,
    pub writable: bool,
    device: Box<dyn MemoryMappedDevice>,
    /// The device has been run for every cycle before this one.
    caught_up_to: Cycle,
    /// Whether the device opted in to lazy polling when it was mapped.
    lazy: bool,
    /// The next cycle on which the device must be polled even if it is not selected. `None` means
    /// not until it is accessed.
    next_event_cycle: Option<Cycle>,
    /// What the device holds asserted until its next event, as of the last time it ran.
    held_outputs: BusAssertions,
}

impl Segment {
    /// Runs a lazy device forward to the start of cycle `now`, if it is behind. For a host access,
    /// which sees the device between two polls and must see it as the hardware would be at that time.
    fn catch_up(&mut self, now: Cycle) {
        if self.lazy && self.caught_up_to < now {
            self.device.catch_up_to(now);
            self.caught_up_to = now;
        }
    }

    /// Makes a lazy device be polled on the cycle `now`, the next one, whatever it last said about
    /// its schedule. For when something other than the bus has changed its state.
    fn wake_at(&mut self, now: Cycle) {
        if self.lazy {
            self.next_event_cycle = Some(now);
        }
    }

    fn address_is_in_segment_range(&self, address: u32) -> bool {
        let masked_segment_address = self.address & ADDRESS_MASK;
        let masked_input_address = address & ADDRESS_MASK;
        masked_input_address >= masked_segment_address
            && masked_input_address < masked_segment_address + self.size
    }
}

pub struct BusPeripheral {
    pub bus_master: Box<dyn Device>,
    segments: Vec<Segment>,
    reset_unit: ResetUnit,
    /// The cycle that the next call to `poll_all` runs.
    cycle: Cycle,
    /// Poll every device on every cycle, ignoring `next_event_cycle`. This is the reference
    /// behaviour that the lazy path must reproduce (see the equivalence test).
    force_eager: bool,
}

#[must_use]
pub fn new_bus_peripheral(bus_master: Box<dyn Device>) -> BusPeripheral {
    BusPeripheral {
        bus_master,
        segments: vec![],
        reset_unit: ResetUnit::new(),
        cycle: Cycle(0),
        force_eager: false,
    }
}

impl BusPeripheral {
    /// Poll every device on every cycle, whatever it says about its next event. Used to check that
    /// the lazy path gives the same result.
    pub const fn set_force_eager(&mut self, force_eager: bool) {
        self.force_eager = force_eager;
    }

    /// The cycle that the next call to `poll_all` will run: the number of master clocks that have
    /// been run so far.
    #[must_use]
    pub const fn cycle(&self) -> Cycle {
        self.cycle
    }

    #[must_use]
    pub fn get_segment_for_label(&mut self, label: &str) -> Option<&mut Segment> {
        self.segments.iter_mut().find(|s| s.label == label)
    }

    #[must_use]
    pub fn get_segment_for_address(&mut self, address: u32) -> Option<&mut Segment> {
        // TODO: Use a faster lookup for segments
        // category=Performance
        // I guess a `BTreeMap` would be ideal, but maybe overkill depending on number of segments
        self.segments
            .iter_mut()
            .find(|s| s.address_is_in_segment_range(address))
    }

    pub fn map_segment(
        &mut self,
        label: &str,
        address: u32,
        size: u32,
        writable: bool,
        device: Box<dyn MemoryMappedDevice>,
    ) {
        let lazy = device.lazy_polling();
        debug!(
            "Map segment {} from 0x{:08x} to 0x{:08x}",
            label,
            address,
            address + size
        );

        self.segments.push(Segment {
            label: String::from(label),
            address,
            size,
            writable,
            device,
            caught_up_to: self.cycle,
            lazy,
            // Poll on the next cycle so the device can report its first event.
            next_event_cycle: Some(self.cycle),
            held_outputs: BusAssertions::default(),
        });
    }

    /// Loads data from a path into a segment
    ///
    /// # Panics
    /// Will panic if there was an error loading the binary data
    pub fn load_binary_data_into_segment_from_file(&mut self, label: &str, path: &Path) {
        let maybe_binary_data = read(path);
        match maybe_binary_data {
            Ok(binary_data) => {
                self.load_binary_data_into_segment(label, &binary_data);
            }
            Err(error) => {
                panic!(
                    "Could not load binary data from {} ({})",
                    path.display(),
                    error
                );
            }
        }
    }

    /// Loads raw binary data into a segment
    ///
    /// # Panics
    /// Will panic if the specified segment is not found, or if the binary data will not fit in the segment
    pub fn load_binary_data_into_segment(&mut self, label: &str, binary_data: &[u8]) {
        let now = self.cycle;
        let maybe_segment = self.get_segment_for_label(label);

        let (segment_size, device) = maybe_segment.map_or_else(
            || panic!("Could not find segment with name: {label}"),
            |segment| {
                // The load can change what the device does next, behind its cached schedule.
                segment.catch_up(now);
                segment.wake_at(now);
                (segment.size, &mut segment.device)
            },
        );

        assert!(
            binary_data.len() <= ((segment_size + 1) * 2) as usize,
            "Loaded binary data is {} bytes long but segment has size of {} words",
            binary_data.len(),
            segment_size
        );

        device.write_raw_bytes(binary_data);
    }

    /// Dumps a segment to raw binary data
    ///
    /// # Panics
    /// Will panic if the specified segment is not found
    #[must_use]
    pub fn dump_segment(&mut self, label: &str) -> Vec<u8> {
        let now = self.cycle;
        let maybe_segment = self.get_segment_for_label(label);

        let (segment_size, device) = maybe_segment.map_or_else(
            || panic!("Could not find segment with name: {label}"),
            |segment| {
                segment.catch_up(now);
                (segment.size, &segment.device)
            },
        );

        device.read_raw_bytes(segment_size)
    }

    /// Reads a single 16 bit value out of a memory address
    ///
    /// # Panics
    /// Will panic if the segment is in use (unlikely) or if the internal address calculation goes out of bounds.
    #[must_use]
    pub fn read_address(&mut self, address: u32) -> u16 {
        // Host accesses alias tags exactly like the CPU's physical address pins.
        let address = address & ADDRESS_MASK;
        let now = self.cycle;
        self.get_segment_for_address(address).map_or_else(
            || {
                warn!(
                "Warning: No segment mapped to address 0x{address:08x}. Value read will always be 0x0000"
            );
                // If a segment isn't mapped, the address just maps to nothing
                0x0000
            },
            |segment| {
                let relative_address = address - (segment.address & ADDRESS_MASK);

                segment.catch_up(now);
                segment.device.read_address(relative_address)
            },
        )
    }

    /// Writes a single 16 bit value into  a memory address
    ///
    /// ```
    /// use peripheral_bus::new_bus_peripheral;
    /// use peripheral_bus::device::new_stub_device;
    /// use peripheral_bus::memory_mapped_device::new_stub_memory_mapped_device;
    ///
    /// let stub_master = new_stub_device();
    /// let mut mem = new_bus_peripheral(Box::new(stub_master));
    /// mem.map_segment("doctest", 0x00F0_0000, 0xFFFF, true, Box::new(new_stub_memory_mapped_device()));
    /// let address = 0x00F0_CAFE;
    /// let value = 0xFEAB;
    /// mem.write_address(address, value);
    /// assert_eq!(mem.read_address(address), value);
    /// ```
    ///
    /// # Panics
    /// Will panic if the segment is in use (unlikely), the segment is readonly or if the internal address calculation goes out of bounds.
    pub fn write_address(&mut self, address: u32, value: u16) {
        let address = address & ADDRESS_MASK;
        let now = self.cycle;
        self.get_segment_for_address(address).map_or_else(|| {
             // If a segment isn't mapped, the value just goes into a black hole
             warn!(
                "Warning: No segment mapped to address 0x{address:08x}. Value will be ignored (not written)"
            );
        } , |segment| {
            assert!(
                segment.writable,
                "Segment {} is read-only and cannot be written to",
                segment.label
            );

            let relative_address = address - (segment.address & ADDRESS_MASK);
            segment.catch_up(now);
            segment.device.write_address(relative_address , value);
            // A device that was idle may have been given something to do. It cannot say so until
            // it is polled, so poll it on the next cycle and let it report its schedule then.
            segment.wake_at(now);
        });
    }

    /// Brings every lazy device up to date with the current cycle, so that what a person looking at
    /// the machine from outside sees is what the hardware would show now, not as of each device's
    /// last event. The host paths on this type do this for the one device they touch; this is for a
    /// debugger that is about to look at several. It does nothing to a device that is not lazy.
    pub fn catch_up_all(&mut self) {
        let now = self.cycle;
        for segment in &mut self.segments {
            segment.catch_up(now);
        }
    }

    ///
    /// Runs each device, and then combines all their bus assertions into a single one.
    ///
    #[must_use]
    pub fn poll_all(&mut self, assertions: BusAssertions) -> BusAssertions {
        let now = self.cycle;
        self.cycle = now + 1;
        let master_assertions = if self
            .reset_unit
            .should_reset(assertions, &mut *self.bus_master)
        {
            BusAssertions {
                reset_devices_on_bus: true,
                ..BusAssertions::default()
            }
        } else {
            let response = self.bus_master.poll(assertions, true);
            if self.bus_master.take_reset_request() {
                self.reset_unit.request_reset(&mut *self.bus_master);
                BusAssertions {
                    reset_devices_on_bus: true,
                    ..BusAssertions::default()
                }
            } else {
                response
            }
        };
        let force_eager = self.force_eager;
        let mut out = master_assertions;
        for segment in &mut self.segments {
            let selected = segment.address_is_in_segment_range(master_assertions.address);
            // A lazy device runs when it is addressed with the access strobe up (the chip select of
            // real hardware includes the strobe, and the CPU leaves the address on the bus through
            // phases that make no access), when it has an event due, or when the reset pin needs to
            // reach it. Otherwise it contributes what it was holding asserted. Any
            // other device is polled on every cycle with no scheduling.
            if segment.lazy && !force_eager {
                let due = segment.next_event_cycle.is_some_and(|event| event <= now);
                if !((selected && master_assertions.bus_access_strobe)
                    || due
                    || master_assertions.reset_devices_on_bus)
                {
                    out = out | segment.held_outputs;
                    continue;
                }
                if segment.caught_up_to < now {
                    segment.device.catch_up_to(now);
                }
            }
            let response = if selected
                && master_assertions.bus_access_strobe
                && matches!(master_assertions.op, BusOperation::Write)
                && !segment.writable
            {
                // A mapped, disallowed write signals BPER in both privilege modes.
                // Keep clocking the device for unrelated signals, but with no request
                // or chip select, so even side-effectful MMIO cannot observe the write.
                let idle = BusAssertions {
                    bus_access_strobe: false,
                    ..master_assertions
                };
                segment.device.poll(idle, false)
                    | BusAssertions {
                        bus_protection_error: true,
                        device_was_activated: true,
                        ..BusAssertions::default()
                    }
            } else {
                segment.device.poll(master_assertions, selected)
            };
            if segment.lazy {
                segment.caught_up_to = now + 1;
                segment.next_event_cycle = segment.device.next_event_cycle(now);
                segment.held_outputs = segment.device.held_outputs();
            }
            out = out | response;
        }
        if out.bus_access_strobe && !out.device_was_activated {
            warn!("No device was mapped for address [0x{:X}]", out.address);
            return BusAssertions {
                bus_error: true,
                ..out
            };
        }
        out
    }

    /// Runs the CPU for six cycles. Only to keep tests functioning at the moment. Will be removed
    ///
    /// # Panics
    /// Will panic if a coprocessor instruction is executed with a COP ID of neither 0 or 1
    // #[cfg(test)]
    pub fn run_full_cycle(&mut self, max_cycles: u32) -> BusAssertions {
        let mut bus_assertions = BusAssertions::default();
        let mut cycle_count = 0;
        loop {
            bus_assertions = self.poll_all(bus_assertions);
            cycle_count += 1;
            if cycle_count >= max_cycles {
                return bus_assertions;
            }
        }
    }
}
