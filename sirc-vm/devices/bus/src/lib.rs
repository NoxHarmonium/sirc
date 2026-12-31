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

/// The number of regions the address decoder selects between. The decoder takes A23, A22 and A21
/// (system manual, The Bus and the Address Map).
pub const REGION_COUNT: usize = 8;
/// The address bit that the region number starts at (A21).
const REGION_SHIFT: u32 = 21;
/// The words in a whole region, A0 to A20.
pub const REGION_WORDS: u32 = 1 << REGION_SHIFT;

/// The address of the first word of a region.
#[must_use]
#[allow(clippy::cast_possible_truncation)]
const fn region_base(region: usize) -> u32 {
    // A region is 0 to 7, so this cannot truncate.
    (region as u32) << REGION_SHIFT
}

/// The region (0 to 7) that a 24-bit address selects.
#[must_use]
pub const fn region_of(address: u32) -> usize {
    ((address & ADDRESS_MASK) >> REGION_SHIFT) as usize
}

pub mod clock;
pub mod conversion;
pub mod device;
pub mod helpers;
pub mod memory_mapped_device;
pub mod reset_unit;
pub mod timing;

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
    /// For a device mapped with `map_region`, the region that selects it. Its `address` is then
    /// that of the first word of the region, its `size` is the words the device has (a power of
    /// two), and the device repeats through the region every `size` words.
    region: Option<usize>,
    device: Box<dyn MemoryMappedDevice>,
    /// The device has been run for every cycle before this one.
    caught_up_to: Cycle,
    /// The next cycle on which the device must be polled even if it is not selected. `None` means
    /// not until it is accessed.
    next_event_cycle: Option<Cycle>,
    /// The interrupt lines the device holds until its next event, as of the last time it ran.
    held_interrupts: u8,
}

impl Segment {
    /// Runs the device forward to the start of cycle `now`, if it is behind. For a host access,
    /// which sees the device between two polls and must see it as the hardware would be at that time.
    fn catch_up(&mut self, now: Cycle) {
        if self.caught_up_to < now {
            self.device.catch_up_to(now);
            self.caught_up_to = now;
        }
    }

    /// Makes the device be polled on the cycle `now`, the next one, whatever it last said about
    /// its schedule. For when something other than the bus has changed its state.
    fn wake_at(&mut self, now: Cycle) {
        self.next_event_cycle = Some(now);
    }

    /// How many words a binary may be loaded into the segment. A segment mapped with `map_segment`
    /// has always taken `size + 1` (its `size` is the last offset), a region takes the words of its
    /// device.
    fn load_capacity_words(&self) -> u32 {
        if self.region.is_some() {
            self.size
        } else {
            self.size + 1
        }
    }

    /// The word offset in the device that `address` selects.
    fn offset_of(&self, address: u32) -> u32 {
        if self.region.is_some() {
            address & (self.size - 1)
        } else {
            address - (self.address & ADDRESS_MASK)
        }
    }

    fn address_is_in_segment_range(&self, address: u32) -> bool {
        if let Some(region) = self.region {
            return region_of(address) == region;
        }
        let masked_segment_address = self.address & ADDRESS_MASK;
        let masked_input_address = address & ADDRESS_MASK;
        masked_input_address >= masked_segment_address
            && masked_input_address < masked_segment_address + self.size
    }
}

/// A boot overlay: while it is set, one region is answered by a different device than its own.
///
/// It is what lets a machine start from a ROM and then run from RAM at the same addresses. The
/// region `replaces` is answered by the device in the first of `sources` that has one, as well as
/// by the device's own region, and the device of `replaces` does not answer. The overlay is set
/// when the machine is reset and is cleared by a write to the region `cleared_by_write_to`.
#[derive(Clone, Debug)]
struct BootOverlay {
    replaces: usize,
    sources: Vec<usize>,
    cleared_by_write_to: usize,
    active: bool,
}

/// What the overlay does on one cycle, resolved once so that the devices can be selected without
/// borrowing the bus.
#[derive(Clone, Copy)]
struct ActiveOverlay {
    replaces: usize,
    /// The region whose device answers in place of `replaces`, if any is mapped.
    source: Option<usize>,
}

impl ActiveOverlay {
    /// Whether a device mapped to `region` is selected by `address`.
    fn selects(overlay: Option<Self>, region: usize, address: u32) -> bool {
        let selected = region_of(address);
        match overlay {
            Some(overlay) if selected == overlay.replaces => overlay.source == Some(region),
            _ => selected == region,
        }
    }
}

pub struct BusPeripheral {
    pub bus_master: Box<dyn Device>,
    segments: Vec<Segment>,
    /// The index in `segments` of the device each region selects. The decoder is a table lookup, so
    /// a host access does not search for the device.
    regions: [Option<usize>; REGION_COUNT],
    boot_overlay: Option<BootOverlay>,
    reset_unit: ResetUnit,
    /// The cycle that the next call to `poll_all` runs.
    cycle: Cycle,
    /// Poll every device on every cycle, ignoring `next_event_cycle`. This is the reference
    /// behaviour that the lazy path must reproduce (see the equivalence test).
    force_eager: bool,
    /// Until this cycle no device is due, so a clock with no access strobe and no reset can leave
    /// the devices alone and drive `quiet_interrupts` for all of them. `Cycle(0)` means not known,
    /// which anything that can change a device's schedule must go back to.
    quiet_until: Cycle,
    /// The interrupt lines all the devices hold, while `quiet_until` is in the future.
    quiet_interrupts: u8,
}

#[must_use]
pub fn new_bus_peripheral(bus_master: Box<dyn Device>) -> BusPeripheral {
    BusPeripheral {
        bus_master,
        segments: vec![],
        regions: [None; REGION_COUNT],
        boot_overlay: None,
        reset_unit: ResetUnit::new(),
        cycle: Cycle(0),
        force_eager: false,
        quiet_until: Cycle(0),
        quiet_interrupts: 0,
    }
}

impl BusPeripheral {
    /// Poll every device on every cycle, whatever it says about its next event. Used to check that
    /// the lazy path gives the same result.
    pub const fn set_force_eager(&mut self, force_eager: bool) {
        self.force_eager = force_eager;
    }

    /// The cycle that the next call to `poll_all` will run: the number of CLKI cycles that have
    /// been run so far.
    #[must_use]
    pub const fn cycle(&self) -> Cycle {
        self.cycle
    }

    #[must_use]
    pub fn get_segment_for_label(&mut self, label: &str) -> Option<&mut Segment> {
        self.quiet_until = Cycle(0);
        self.segments.iter_mut().find(|s| s.label == label)
    }

    /// Sets up a boot overlay and sets it (see [`BootOverlay`]). The region `replaces` is answered
    /// by the device of the first region in `sources` that has one until a write to the region
    /// `cleared_by_write_to` clears the overlay. Resetting the devices on the bus sets it again.
    ///
    /// # Panics
    /// Will panic if a region is not 0 to 7, `sources` is empty or holds `replaces`,
    /// `cleared_by_write_to` is `replaces` (the clearing write would reach two devices), or an
    /// overlay has already been set up.
    pub fn set_boot_overlay(
        &mut self,
        replaces: usize,
        sources: &[usize],
        cleared_by_write_to: usize,
    ) {
        assert!(
            self.boot_overlay.is_none(),
            "There is already a boot overlay"
        );
        assert!(!sources.is_empty(), "A boot overlay needs a source");
        for region in sources.iter().chain([&replaces, &cleared_by_write_to]) {
            assert!(*region < REGION_COUNT, "There is no region {region}");
        }
        assert!(
            cleared_by_write_to != replaces,
            "The write that clears a boot overlay cannot be to the region it replaces: it would \
             reach two devices"
        );
        assert!(
            !sources.contains(&replaces),
            "A boot overlay cannot be answered by the region it replaces"
        );
        self.boot_overlay = Some(BootOverlay {
            replaces,
            sources: sources.to_vec(),
            cleared_by_write_to,
            active: true,
        });
    }

    /// Whether the boot overlay is set. False if there is no overlay.
    #[must_use]
    pub fn boot_overlay_active(&self) -> bool {
        self.boot_overlay
            .as_ref()
            .is_some_and(|overlay| overlay.active)
    }

    /// What the overlay does now, or `None` if there is none or it is clear.
    fn active_overlay(&self) -> Option<ActiveOverlay> {
        let overlay = self
            .boot_overlay
            .as_ref()
            .filter(|overlay| overlay.active)?;
        Some(ActiveOverlay {
            replaces: overlay.replaces,
            source: overlay
                .sources
                .iter()
                .copied()
                .find(|region| self.regions[*region].is_some()),
        })
    }

    #[must_use]
    pub fn get_segment_for_address(&mut self, address: u32) -> Option<&mut Segment> {
        self.quiet_until = Cycle(0);
        let region = match self.active_overlay() {
            Some(overlay) if region_of(address) == overlay.replaces => overlay.source,
            _ => Some(region_of(address)),
        };
        if let Some(index) = region.and_then(|region| self.regions[region]) {
            return self.segments.get_mut(index);
        }
        region?;
        self.segments
            .iter_mut()
            .find(|s| s.address_is_in_segment_range(address))
    }

    /// Maps a device to a whole region of the address map, as the decoder of the hardware does:
    /// A23 to A21 select the device, and the device sees the address lines it is wired to, which
    /// it says with `address_mask`. A standard device has A0 to A15, so its 64K-word segment
    /// repeats through the region's 32 segments because nothing decodes A16 to A20. A device
    /// wired to all of them, such as a cartridge, fills the region and does not repeat.
    ///
    /// The device's mask is the one place that says what repeats, for the guest and the host.
    ///
    /// # Panics
    /// Will panic if `region` is not 0 to 7, the region already has a device, a segment mapped
    /// with `map_segment` overlaps the region, or the device's mask is not the lowest bits (a
    /// power of two number of words, up to a whole region).
    pub fn map_region(
        &mut self,
        label: &str,
        region: usize,
        writable: bool,
        device: Box<dyn MemoryMappedDevice>,
    ) {
        let words = u64::from(device.address_mask()) + 1;
        assert!(
            words.is_power_of_two() && words <= u64::from(REGION_WORDS),
            "A device in a region has a power of two words, up to {REGION_WORDS}, not {words}"
        );
        #[allow(clippy::cast_possible_truncation)] // Checked to be at most a region just above.
        let words = words as u32;
        assert!(region < REGION_COUNT, "There is no region {region}");
        assert!(
            self.regions[region].is_none(),
            "Region {region} already has a device"
        );
        let first = region_base(region);
        let end = region_base(region + 1);
        assert!(
            !self.segments.iter().any(|s| {
                let start = s.address & ADDRESS_MASK;
                start < end && start + s.size > first
            }),
            "Region {region} overlaps a segment that is already mapped"
        );
        self.regions[region] = Some(self.segments.len());
        self.push_segment(label, first, words, writable, Some(region), device);
    }

    pub fn map_segment(
        &mut self,
        label: &str,
        address: u32,
        size: u32,
        writable: bool,
        device: Box<dyn MemoryMappedDevice>,
    ) {
        let start = address & ADDRESS_MASK;
        assert!(
            !self
                .regions
                .iter()
                .enumerate()
                .any(|(region, device)| device.is_some()
                    && start < region_base(region + 1)
                    && start + size > region_base(region)),
            "Segment {label} overlaps a region that is already mapped"
        );
        self.push_segment(label, address, size, writable, None, device);
    }

    fn push_segment(
        &mut self,
        label: &str,
        address: u32,
        size: u32,
        writable: bool,
        region: Option<usize>,
        mut device: Box<dyn MemoryMappedDevice>,
    ) {
        self.quiet_until = Cycle(0);
        device.mapped_at(self.cycle);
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
            region,
            device,
            caught_up_to: self.cycle,
            // Poll on the next cycle so the device can report its first event.
            next_event_cycle: Some(self.cycle),
            held_interrupts: 0,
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
                let words = segment.load_capacity_words();
                let words = segment
                    .device
                    .raw_capacity_words()
                    .map_or(words, |raw| raw.min(words));
                (words, &mut segment.device)
            },
        );

        assert!(
            binary_data.len() <= (segment_size * 2) as usize,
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
                let relative_address = segment.offset_of(address);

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

            let relative_address = segment.offset_of(address);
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

    /// Lets every device keep its connection to the host alive while the simulation is held at a
    /// breakpoint and no clocks run. Returns true if any of them reports that the host has asked for
    /// the simulation to end. Every device is serviced, whatever the others say.
    #[must_use]
    pub fn service_host(&mut self) -> bool {
        self.quiet_until = Cycle(0);
        let mut exit_requested = false;
        for segment in &mut self.segments {
            if segment.device.service_host() {
                exit_requested = true;
                // A lazy device must run on the next cycle to say so on the bus.
                segment.next_event_cycle = Some(self.cycle);
            }
        }
        exit_requested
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
        // Most clocks make no access and have nothing due. The devices cannot see those, and what
        // they hold does not change, so there is no need to visit them one by one.
        if now < self.quiet_until
            && !master_assertions.bus_access_strobe
            && !master_assertions.reset_devices_on_bus
            && !self.force_eager
        {
            return BusAssertions {
                interrupt_assertion: master_assertions.interrupt_assertion | self.quiet_interrupts,
                ..master_assertions
            };
        }
        // A reset sets the overlay before the cycle's devices are selected, so the reset vector is
        // fetched through it. A write to the clearing region clears it once the cycle is over.
        if master_assertions.reset_devices_on_bus {
            if let Some(overlay) = &mut self.boot_overlay {
                overlay.active = true;
            }
        }
        let overlay = self.active_overlay();
        let clears_overlay = self.boot_overlay.as_ref().is_some_and(|overlay| {
            overlay.active
                && master_assertions.bus_access_strobe
                && matches!(master_assertions.op, BusOperation::Write)
                && region_of(master_assertions.address) == overlay.cleared_by_write_to
        });
        let force_eager = self.force_eager;
        let mut out = master_assertions;
        let mut polled = false;
        for segment in &mut self.segments {
            let selected = segment.region.map_or_else(
                // A device mapped with `map_segment` inside the replaced region is replaced too.
                || {
                    segment.address_is_in_segment_range(master_assertions.address)
                        && overlay.is_none_or(|overlay| {
                            region_of(master_assertions.address) != overlay.replaces
                        })
                },
                |region| ActiveOverlay::selects(overlay, region, master_assertions.address),
            );
            // A device runs when it is addressed with the access strobe up (the chip select of real
            // hardware includes the strobe, and the CPU leaves the address on the bus through phases
            // that make no access), when it has an event due, or when the reset pin needs to reach
            // it. Otherwise it contributes what it was holding asserted.
            let due = segment.next_event_cycle.is_some_and(|event| event <= now);
            if !(force_eager
                || due
                || (selected && master_assertions.bus_access_strobe)
                || master_assertions.reset_devices_on_bus)
            {
                out.interrupt_assertion |= segment.held_interrupts;
                continue;
            }
            polled = true;
            segment.catch_up(now);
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
            segment.caught_up_to = now + 1;
            segment.next_event_cycle = segment.device.next_event_cycle(now);
            segment.held_interrupts = segment.device.held_interrupts();
            out = out | response;
        }
        self.remember_quiet(polled);
        if clears_overlay {
            if let Some(overlay) = &mut self.boot_overlay {
                overlay.active = false;
            }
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

    /// Works out how long the devices can be left alone. Only after a clock that polled none of
    /// them: after one that did, another is likely to follow, and the answer would be thrown away.
    fn remember_quiet(&mut self, polled: bool) {
        if polled {
            self.quiet_until = Cycle(0);
            return;
        }
        self.quiet_until = self
            .segments
            .iter()
            .filter_map(|segment| segment.next_event_cycle)
            .min()
            .unwrap_or(Cycle(u64::MAX));
        self.quiet_interrupts = self
            .segments
            .iter()
            .fold(0, |held, segment| held | segment.held_interrupts);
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
