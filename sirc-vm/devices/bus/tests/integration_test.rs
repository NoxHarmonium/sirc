#![warn(clippy::all, clippy::pedantic, clippy::nursery)]
#![allow(
    // I don't like this rule
    clippy::module_name_repetitions,
    // Not sure what this is, will have to revisit
    clippy::must_use_candidate,
    // Will tackle this at the next clean up
    clippy::too_many_lines,
    // Might be good practice but too much work for now
    clippy::missing_errors_doc,
    // Not stable yet - try again later
    clippy::missing_const_for_fn
)]
#![deny(warnings)]

extern crate quickcheck;
#[macro_use(quickcheck)]
extern crate quickcheck_macros;

use std::{fs::OpenOptions, io::Write, path::Path};

use peripheral_bus::{
    conversion::{bytes_to_words, words_to_bytes},
    device::new_stub_device,
    device::{BusAssertions, Cycle, Device},
    memory_mapped_device::{
        new_stub_memory_mapped_device, new_stub_memory_mapped_device_with_words, MemoryMapped,
        MemoryMappedDevice,
    },
    new_bus_peripheral, region_of, BusPeripheral,
};
use quickcheck::TestResult;
use tempfile::tempdir;

#[test]
fn regular_segment_test() {
    let segment_size: u32 = 0xF;

    let stub_master_device = new_stub_device();
    let stub_memory_mapped_device = new_stub_memory_mapped_device();
    let mut mem = new_bus_peripheral(Box::new(stub_master_device));
    mem.map_segment(
        "some_segment",
        0xCAFE_BEEF,
        segment_size,
        true,
        Box::new(stub_memory_mapped_device),
    );

    let out_of_bounds_address = 0xCAFE_FFFF;
    let in_bounds_address = 0xCAFE_BEF2;
    let boundary_address_low = 0xCAFE_BEEF;
    let boundary_address_high = 0xCAFE_BEEF + segment_size - 1;
    let boundary_address_one_over = 0xCAFE_BEEF + segment_size;

    let tests = vec![
        // Writing to address not mapped to segment will cause value to go into black hole
        // Reading from an out of bounds address should always be zero
        (out_of_bounds_address, 0xAFAF, 0x0),
        (in_bounds_address, 0xAFAF, 0xAFAF),
        (boundary_address_low, 0xFAFA, 0xFAFA),
        (boundary_address_high, 0xF00D, 0xF00D),
        (boundary_address_one_over, 0xAFAF, 0x0),
    ];

    for (address, value_to_write, expected_value_to_read) in tests {
        // Should read 0x0 if not written to
        assert_eq!(0x0, mem.read_address(address));
        mem.write_address(address, value_to_write);
        assert_eq!(expected_value_to_read, mem.read_address(address));
    }
}

#[test]
#[should_panic(expected = "Segment some_segment is read-only and cannot be written to")]
fn readonly_segment_test() {
    let segment_size: u32 = 0xF;

    let stub_master_device = new_stub_device();
    let stub_memory_mapped_device = new_stub_memory_mapped_device();
    let mut mem = new_bus_peripheral(Box::new(stub_master_device));
    mem.map_segment(
        "some_segment",
        0xCAFE_BEEF,
        segment_size,
        false,
        Box::new(stub_memory_mapped_device),
    );

    let in_bounds_address = 0xCAFE_BEF2;
    // Should read 0x0 if not written to
    assert_eq!(0x0, mem.read_address(in_bounds_address));
    mem.write_address(in_bounds_address, 0xFACE);
    assert_eq!(0x0, mem.read_address(in_bounds_address));
}

// TODO: Uncomment test and move to `RamDevice` where it belongs
// category=Testing
// #[test]
// fn memory_mapped_segment_test() {
//     let segment_size: u32 = 0xF;
//     let base_address = 0xCAFE_BEEF;

//     let dir = tempdir().unwrap();
//     let file_to_memory_map = dir.path().join("mmap.bin");

//     setup_memory_mapped_file(&file_to_memory_map, segment_size);

//     let out_of_bounds_address = 0xCAFE_FFFF;
//     let in_bounds_address = 0xCAFE_BEF2;
//     let boundary_address_low = base_address;
//     let boundary_address_high = base_address + segment_size - 1;
//     let boundary_address_one_over = base_address + segment_size;

//     let tests = vec![
//         // Writing to address not mapped to segment will cause value to go into black hole
//         // Reading from an out of bounds address should always be zero
//         (out_of_bounds_address, 0xAFAF, 0x0),
//         (in_bounds_address, 0xAFAF, 0xAFAF),
//         (boundary_address_low, 0xFAFA, 0xFAFA),
//         (boundary_address_high, 0xF00D, 0xF00D),
//         (boundary_address_one_over, 0xAFAF, 0x0),
//     ];

//     write_data_to_file_segment(base_address, segment_size, &file_to_memory_map, &tests);

//     let mut mem_mapped_file = File::open(file_to_memory_map).unwrap();

//     for (address, _, expected_value_to_read) in &tests {
//         // We don't want the out of bounds tests here
//         if *expected_value_to_read == 0x0 {
//             continue;
//         }
//         assert_file_has_expected_value(
//             &mut mem_mapped_file,
//             *address,
//             base_address,
//             *expected_value_to_read,
//         );
//     }
// }

#[allow(clippy::cast_possible_truncation, clippy::needless_pass_by_value)]
#[quickcheck()]
fn dump_segment_to_file_test(test_buffer: Vec<u16>) -> TestResult {
    let base_address: u32 = 0xCAFE_BEEF;

    let stub_master_device = new_stub_device();
    let stub_memory_mapped_device = new_stub_memory_mapped_device();
    let mut mem = new_bus_peripheral(Box::new(stub_master_device));
    mem.map_segment(
        "some_segment",
        base_address,
        test_buffer.len() as u32,
        true,
        Box::new(stub_memory_mapped_device),
    );

    for i in 0..test_buffer.len() {
        mem.write_address(base_address + i as u32, *test_buffer.get(i).unwrap());
    }

    let dump = mem.dump_segment("some_segment");

    let actual: Vec<u16> = bytes_to_words(&dump);
    TestResult::from_bool(test_buffer == actual)
}

#[allow(clippy::cast_possible_truncation, clippy::needless_pass_by_value)]
#[quickcheck()]
fn load_binary_data_into_segment_test(test_buffer: Vec<u16>) -> TestResult {
    let dir = tempdir().unwrap();
    let file_to_load = dir.path().join("load.bin");

    setup_file_to_load_into_segment(&file_to_load, &test_buffer);

    let stub_master_device = new_stub_device();
    let stub_memory_mapped_device = new_stub_memory_mapped_device();
    let mut mem = new_bus_peripheral(Box::new(stub_master_device));
    mem.map_segment(
        "some_label",
        0x0,
        test_buffer.len().try_into().unwrap(),
        true,
        Box::new(stub_memory_mapped_device),
    );
    mem.load_binary_data_into_segment_from_file("some_label", &file_to_load);

    let all_equal = (0..test_buffer.len()).all(|index| {
        let expected = *test_buffer.get(index).unwrap();
        let actual = mem.read_address(index as u32);
        let is_equal = expected == actual;
        if !is_equal {
            println!("test_buffer.len(): {}, index: {}", test_buffer.len(), index);
            println!("0x{expected:X} == 0x{actual:X}");
        }
        is_equal
    });

    TestResult::from_bool(all_equal)
}

// fn write_data_to_file_segment(
//     base_address: u32,
//     segment_size: u32,
//     file_to_memory_map: &Path,
//     tests: &Vec<(u32, u16, u16)>,
// ) {
//     let mut stub_memory_mapped_device: Box<StubMemoryMappedDevice> =
//         new_stub_memory_mapped_device();
//     let mut mem = new_bus_peripheral();
//     mem.map_segment_to_file(
//         "some_segment",
//         base_address,
//         segment_size,
//         true,
//         file_to_memory_map,
//         stub_memory_mapped_device,
//     );

//     for (address, value_to_write, expected_value_to_read) in tests {
//         // Should read 0x0 if not written to
//         assert_eq!(0x0, mem.read_address(*address));
//         mem.write_address(*address, *value_to_write);
//         assert_eq!(*expected_value_to_read, mem.read_address(*address));
//     }

//     // Make sure that the file is not mounted by the BusPeripheral anymore
//     drop(mem);
// }

// fn assert_file_has_expected_value(
//     mem_mapped_file: &mut File,
//     address: u32,
//     base_address: u32,
//     expected_value_to_read: u16,
// ) {
//     mem_mapped_file
//         .seek(std::io::SeekFrom::Start(
//             ((address - base_address) * 2).into(),
//         ))
//         .unwrap();
//     let mut bytes = [0; 2];
//     mem_mapped_file.read_exact(&mut bytes).unwrap();
//     assert_eq!(expected_value_to_read, u16::from_be_bytes(bytes));
// }

// #[allow(clippy::cast_lossless)]
// fn setup_memory_mapped_file(file_to_memory_map: &Path, segment_size: u32) {
//     let new_file = File::create(file_to_memory_map).unwrap();
//     // Multiply by two because memory is accessed as words
//     new_file.set_len((segment_size * 2) as u64).unwrap();
// }

#[allow(clippy::cast_lossless)]
fn setup_file_to_load_into_segment(file_to_memory_map: &Path, segment_data: &[u16]) {
    let mut file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(true)
        .open(file_to_memory_map)
        .unwrap();
    file.write_all(&words_to_bytes(segment_data)).unwrap();
}

struct RequestMaster(peripheral_bus::device::BusAssertions);
impl peripheral_bus::device::Device for RequestMaster {
    fn poll(
        &mut self,
        _: peripheral_bus::device::BusAssertions,
        _: bool,
    ) -> peripheral_bus::device::BusAssertions {
        self.0
    }
    fn as_any(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

struct WriteObserver(std::rc::Rc<std::cell::Cell<usize>>);
impl peripheral_bus::device::Device for WriteObserver {
    fn poll(
        &mut self,
        request: peripheral_bus::device::BusAssertions,
        selected: bool,
    ) -> peripheral_bus::device::BusAssertions {
        if request.bus_access_strobe
            && matches!(request.op, peripheral_bus::device::BusOperation::Write)
        {
            self.0.set(self.0.get() + 1);
        }
        self.perform_bus_io(request, selected)
    }
    fn as_any(&mut self) -> &mut dyn std::any::Any {
        self
    }
}
impl peripheral_bus::memory_mapped_device::MemoryMapped for WriteObserver {
    fn read_address(&self, _: u32) -> u16 {
        0xcafe
    }
    fn write_address(&mut self, _: u32, _: u16) {
        self.0.set(self.0.get() + 1);
    }
}
impl peripheral_bus::memory_mapped_device::MemoryMappedDevice for WriteObserver {}

#[test]
fn readonly_bus_writes_signal_bper_without_reaching_the_device() {
    use peripheral_bus::device::{BusAccessType, BusAssertions, BusOperation};
    for protected_mode_active in [false, true] {
        for access_type in [BusAccessType::DataWrite, BusAccessType::DmaWriteBurst] {
            let writes = std::rc::Rc::new(std::cell::Cell::new(0));
            let request = BusAssertions {
                address: 0x10000,
                data: 0xdead,
                op: BusOperation::Write,
                bus_access_strobe: true,
                bus_access_type: access_type,
                protected_mode_active,
                ..Default::default()
            };
            let mut bus = new_bus_peripheral(Box::new(RequestMaster(request)));
            bus.map_segment(
                "ROM",
                0x10000,
                0x100,
                false,
                Box::new(WriteObserver(writes.clone())),
            );
            let response = bus.poll_all(BusAssertions::default());
            assert!(response.bus_protection_error);
            assert!(!response.bus_error);
            assert!(!response.bus_acknowledge);
            assert_eq!(writes.get(), 0);
            assert_eq!(bus.read_address(0x10000), 0xcafe);
        }
    }
    // Loader bypass remains explicit, and reads/fetches work normally.
    for bus_access_type in [BusAccessType::DataRead, BusAccessType::InstructionFetch] {
        let mut bus = new_bus_peripheral(Box::new(RequestMaster(BusAssertions {
            address: 0x10000,
            bus_access_strobe: true,
            bus_access_type,
            ..Default::default()
        })));
        bus.map_segment(
            "ROM",
            0x10000,
            0x100,
            false,
            Box::new(new_stub_memory_mapped_device()),
        );
        bus.load_binary_data_into_segment("ROM", &[0x12, 0x34]);
        let response = bus.poll_all(BusAssertions::default());
        assert_eq!(response.data, 0x1234);
        assert!(response.bus_acknowledge);
        assert!(!response.bus_protection_error);
    }
}

#[test]
fn host_memory_helpers_ignore_tags_for_both_lookup_and_offset() {
    let mut bus = new_bus_peripheral(Box::new(new_stub_device()));
    // Segment selection already aliases tags; offset calculation must agree.
    bus.map_segment(
        "TAGGED",
        0xab12_0000,
        0xffff,
        true,
        Box::new(new_stub_memory_mapped_device()),
    );
    bus.write_address(0xcd12_3456, 0xcafe);
    assert_eq!(bus.read_address(0x0012_3456), 0xcafe);
    assert_eq!(bus.read_address(0xef12_3456), 0xcafe);
    bus.write_address(0x0012_3456, 0xbeef);
    assert_eq!(bus.read_address(0xab12_3456), 0xbeef);
}

#[test]
fn bus_counts_one_cycle_per_poll() {
    let mut bus = new_bus_peripheral(Box::new(new_stub_device()));
    assert_eq!(bus.cycle(), Cycle(0));
    for expected in 1..=5 {
        let _ = bus.poll_all(BusAssertions::default());
        assert_eq!(bus.cycle(), Cycle(expected));
    }
}

#[test]
fn devices_are_polled_every_cycle_unless_they_opt_out() {
    // The defaults are what keep every existing device on the eager path.
    let device = new_stub_device();
    let now = Cycle(40);
    assert_eq!(device.next_event_cycle(now), Some(Cycle(41)));
    assert!(!device.held_outputs().bus_error);
    assert_eq!(Cycle(41) - now, 1);
}

// The address decoder: A23 to A21 select a device, and its segment repeats 32 times -----------

/// A master that reads one address and records what came back.
struct Reader {
    address: u32,
    seen: Option<u16>,
    started: bool,
}

impl Device for Reader {
    fn poll(&mut self, previous: BusAssertions, _: bool) -> BusAssertions {
        if previous.bus_acknowledge {
            self.seen = Some(previous.data);
        }
        let strobe = !self.started;
        self.started = true;
        BusAssertions {
            address: self.address,
            op: peripheral_bus::device::BusOperation::Read,
            bus_access_strobe: strobe,
            ..BusAssertions::default()
        }
    }
    fn as_any(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

/// What a bus cycle that reads `address` gets back, as the guest sees it, from a bus that
/// `setup` has mapped and loaded.
fn guest_read(address: u32, setup: impl Fn(&mut BusPeripheral)) -> Option<u16> {
    let mut mem = new_bus_peripheral(Box::new(Reader {
        address,
        seen: None,
        started: false,
    }));
    setup(&mut mem);
    let mut bus = BusAssertions::default();
    for _ in 0..4 {
        bus = mem.poll_all(bus);
    }
    mem.bus_master
        .as_any()
        .downcast_mut::<Reader>()
        .unwrap()
        .seen
}

#[test]
fn a_region_answers_in_all_32_of_its_segments() {
    let mut mem = new_bus_peripheral(Box::new(new_stub_device()));
    mem.map_region(
        "region_5",
        5,
        true,
        Box::new(new_stub_memory_mapped_device()),
    );

    // Region 5 is segments 0xA0 to 0xBF. A write in one is seen in every other.
    mem.write_address(0x00A0_1234, 0xBEEF);
    for segment in 0xA0..=0xBF_u32 {
        assert_eq!(
            mem.read_address((segment << 16) | 0x1234),
            0xBEEF,
            "segment {segment:#04x}"
        );
    }
    // The words either side of the region are not the device.
    assert_eq!(mem.read_address(0x009F_1234), 0);
    assert_eq!(mem.read_address(0x00C0_1234), 0);
}

#[test]
fn a_device_smaller_than_a_segment_repeats_the_same_for_the_host_and_the_guest() {
    let map = |mem: &mut BusPeripheral| {
        mem.map_region(
            "small",
            5,
            true,
            Box::new(new_stub_memory_mapped_device_with_words(0x1000)),
        );
        mem.write_address(0x00A0_0010, 0xBEEF);
    };
    // The device repeats every 0x1000 words, through the segment and through the region.
    for address in [
        0x00A0_0010,
        0x00A0_1010,
        0x00A0_F010,
        0x00A1_0010,
        0x00BF_F010,
    ] {
        let mut host = new_bus_peripheral(Box::new(new_stub_device()));
        map(&mut host);
        assert_eq!(host.read_address(address), 0xBEEF, "host {address:#08x}");
        assert_eq!(
            guest_read(address, map),
            Some(0xBEEF),
            "guest {address:#08x}"
        );
    }
    // The words between the copies are other words of the device.
    for address in [0x00A0_0011, 0x00A0_0FFF, 0x00A0_1011] {
        let mut host = new_bus_peripheral(Box::new(new_stub_device()));
        map(&mut host);
        assert_eq!(host.read_address(address), 0, "host {address:#08x}");
        assert_eq!(guest_read(address, map), Some(0), "guest {address:#08x}");
    }
}

#[test]
#[should_panic(expected = "power of two")]
fn a_device_in_a_region_has_a_power_of_two_words() {
    // A stub of 0x3000 words cannot be made, so use a device whose mask has a gap.
    struct Gappy(peripheral_bus::memory_mapped_device::StubMemoryMappedDevice);
    impl Device for Gappy {
        fn poll(&mut self, a: BusAssertions, s: bool) -> BusAssertions {
            self.0.poll(a, s)
        }
        fn as_any(&mut self) -> &mut dyn std::any::Any {
            self
        }
    }
    impl MemoryMapped for Gappy {
        fn read_address(&self, address: u32) -> u16 {
            self.0.read_address(address)
        }
        fn write_address(&mut self, address: u32, value: u16) {
            self.0.write_address(address, value);
        }
    }
    impl MemoryMappedDevice for Gappy {
        fn address_mask(&self) -> u32 {
            0x2FFF
        }
    }
    let mut mem = new_bus_peripheral(Box::new(new_stub_device()));
    mem.map_region(
        "odd",
        2,
        true,
        Box::new(Gappy(new_stub_memory_mapped_device())),
    );
}

#[test]
fn each_region_selects_its_own_device() {
    let mut mem = new_bus_peripheral(Box::new(new_stub_device()));
    for region in 0..8 {
        mem.map_region(
            &format!("region_{region}"),
            region,
            true,
            Box::new(new_stub_memory_mapped_device()),
        );
    }
    for region in 0..8_u16 {
        mem.write_address(u32::from(region) << 21, 0x1000 + region);
    }
    for region in 0..8_u16 {
        let first = u32::from(region) << 21;
        assert_eq!(mem.read_address(first), 0x1000 + region);
        // The last word of the region is the same device.
        assert_eq!(mem.read_address(first | 0x1F_0000), 0x1000 + region);
    }
    assert_eq!(region_of(0x00E0_0000), 7);
}

#[test]
#[should_panic(expected = "Region 2 already has a device")]
fn a_region_cannot_have_two_devices() {
    let mut mem = new_bus_peripheral(Box::new(new_stub_device()));
    mem.map_region("a", 2, true, Box::new(new_stub_memory_mapped_device()));
    mem.map_region("b", 2, true, Box::new(new_stub_memory_mapped_device()));
}

#[test]
#[should_panic(expected = "overlaps a segment that is already mapped")]
fn a_region_cannot_cover_a_mapped_segment() {
    let mut mem = new_bus_peripheral(Box::new(new_stub_device()));
    mem.map_segment(
        "s",
        0x0045_0000,
        0xFFFF,
        true,
        Box::new(new_stub_memory_mapped_device()),
    );
    mem.map_region("r", 2, true, Box::new(new_stub_memory_mapped_device()));
}

#[test]
#[should_panic(expected = "overlaps a region that is already mapped")]
fn a_segment_cannot_be_placed_in_a_mapped_region() {
    let mut mem = new_bus_peripheral(Box::new(new_stub_device()));
    mem.map_region("r", 2, true, Box::new(new_stub_memory_mapped_device()));
    mem.map_segment(
        "s",
        0x0045_0000,
        0xFFFF,
        true,
        Box::new(new_stub_memory_mapped_device()),
    );
}

#[test]
fn a_segment_beside_a_region_still_works() {
    let mut mem = new_bus_peripheral(Box::new(new_stub_device()));
    mem.map_region("r", 2, true, Box::new(new_stub_memory_mapped_device()));
    mem.map_segment(
        "s",
        0x00F0_0000,
        0xFFFF,
        true,
        Box::new(new_stub_memory_mapped_device()),
    );
    mem.write_address(0x00F0_0001, 7);
    assert_eq!(mem.read_address(0x00F0_0001), 7);
    assert_eq!(mem.read_address(0x0040_0001), 0);
}

#[test]
fn a_bus_cycle_in_any_segment_of_a_region_selects_the_device() {
    for address in [0x00A0_0042, 0x00AF_0042, 0x00BF_0042] {
        let mut mem = new_bus_peripheral(Box::new(Reader {
            address,
            seen: None,
            started: false,
        }));
        mem.map_region("r", 5, true, Box::new(new_stub_memory_mapped_device()));
        mem.write_address(0x00A0_0042, 0x4242);
        let mut bus = BusAssertions::default();
        for _ in 0..4 {
            bus = mem.poll_all(bus);
        }
        let master = mem.bus_master.as_any().downcast_mut::<Reader>().unwrap();
        assert_eq!(master.seen, Some(0x4242), "address {address:#010x}");
    }
}

#[test]
fn a_segment_may_end_exactly_where_a_region_starts() {
    // Region 2 starts at 0x0040_0000, and a segment that ends there does not overlap it.
    let mut mem = new_bus_peripheral(Box::new(new_stub_device()));
    mem.map_segment(
        "before",
        0x003F_0000,
        0x1_0000,
        true,
        Box::new(new_stub_memory_mapped_device()),
    );
    mem.map_region("r", 2, true, Box::new(new_stub_memory_mapped_device()));
    mem.write_address(0x003F_FFFF, 1);
    mem.write_address(0x0040_0000, 2);
    assert_eq!(mem.read_address(0x003F_FFFF), 1);
    assert_eq!(mem.read_address(0x0040_0000), 2);

    // The other order, and a segment that starts where the region ends.
    let mut mem = new_bus_peripheral(Box::new(new_stub_device()));
    mem.map_region("r", 2, true, Box::new(new_stub_memory_mapped_device()));
    mem.map_segment(
        "before",
        0x003F_0000,
        0x1_0000,
        true,
        Box::new(new_stub_memory_mapped_device()),
    );
    mem.map_segment(
        "after",
        0x0060_0000,
        0xFFFF,
        true,
        Box::new(new_stub_memory_mapped_device()),
    );
}

#[test]
fn a_region_dumps_and_loads_all_65536_words() {
    let mut mem = new_bus_peripheral(Box::new(new_stub_device()));
    mem.map_region("r", 2, true, Box::new(new_stub_memory_mapped_device()));
    // The last word, written through another segment of the region.
    mem.write_address(0x005F_FFFF, 0xABCD);
    let dump = mem.dump_segment("r");
    assert_eq!(dump.len(), 0x1_0000 * 2);
    assert_eq!(&dump[dump.len() - 2..], &[0xAB, 0xCD]);

    // A binary of exactly that size loads, and the last word is the last two bytes.
    let mut binary = vec![0_u8; 0x1_0000 * 2];
    let end = binary.len();
    binary[end - 2..].copy_from_slice(&[0x12, 0x34]);
    mem.load_binary_data_into_segment("r", &binary);
    assert_eq!(mem.read_address(0x0040_FFFF), 0x1234);
}

#[test]
#[should_panic(expected = "Loaded binary data is 131074 bytes long")]
fn a_region_does_not_load_more_than_its_segment() {
    let mut mem = new_bus_peripheral(Box::new(new_stub_device()));
    mem.map_region("r", 2, true, Box::new(new_stub_memory_mapped_device()));
    mem.load_binary_data_into_segment("r", &vec![0_u8; 0x1_0000 * 2 + 2]);
}

// Unmapped regions (system manual, "What Happens at an Unmapped Address") ----------------------

/// A bus with the six populated regions (0 to 5) and a master that holds one request.
fn bus_with_populated_regions(request: BusAssertions) -> peripheral_bus::BusPeripheral {
    let mut bus = new_bus_peripheral(Box::new(RequestMaster(request)));
    for region in 0..=5 {
        bus.map_region(
            "populated",
            region,
            true,
            Box::new(new_stub_memory_mapped_device()),
        );
    }
    bus
}

fn strobed(address: u32, op: peripheral_bus::device::BusOperation) -> BusAssertions {
    BusAssertions {
        address,
        op,
        bus_access_strobe: true,
        ..BusAssertions::default()
    }
}

#[test]
fn a_cycle_to_region_6_or_7_raises_a_bus_error_in_the_same_poll() {
    use peripheral_bus::device::BusOperation;
    // The first, a middle and the last word of each unmapped region, and one in every one of the
    // 32 segments the region would span if a device were there.
    let mut addresses = vec![
        0x00C0_0000,
        0x00D0_1234,
        0x00DF_FFFF,
        0x00E0_0000,
        0x00FF_FFFF,
    ];
    for segment in 0..32_u32 {
        addresses.push(0x00C0_0000 + (segment << 16) + 0x0042);
        addresses.push(0x00E0_0000 + (segment << 16) + 0x0042);
    }
    for address in addresses {
        assert!(matches!(region_of(address), 6 | 7));
        for op in [BusOperation::Read, BusOperation::Write] {
            let mut bus = bus_with_populated_regions(strobed(address, op));
            let response = bus.poll_all(BusAssertions::default());
            assert!(response.bus_error, "{address:#010x} {op:?}");
            assert!(!response.bus_acknowledge, "{address:#010x} {op:?}");
            assert!(!response.bus_protection_error, "{address:#010x} {op:?}");
        }
    }
}

#[test]
fn the_bus_error_is_held_for_every_cycle_the_strobe_is_held() {
    use peripheral_bus::device::BusOperation;
    // A master that waits for an acknowledge keeps its request up: each cycle is an error.
    let mut bus = bus_with_populated_regions(strobed(0x00C0_0000, BusOperation::Read));
    for _ in 0..4 {
        assert!(bus.poll_all(BusAssertions::default()).bus_error);
    }
}

#[test]
fn populated_regions_never_raise_a_bus_error() {
    use peripheral_bus::device::BusOperation;
    for region in 0..=5_u32 {
        for offset in [0, 0x1234, 0x1F_FFFF] {
            for op in [BusOperation::Read, BusOperation::Write] {
                let address = (region << 21) + offset;
                let mut bus = bus_with_populated_regions(strobed(address, op));
                let response = bus.poll_all(BusAssertions::default());
                assert!(!response.bus_error, "{address:#010x} {op:?}");
                assert!(response.bus_acknowledge, "{address:#010x} {op:?}");
            }
        }
    }
}

#[test]
fn an_address_in_region_6_or_7_without_the_strobe_is_not_a_cycle() {
    // The CPU leaves the address on the bus through phases that make no access.
    for address in [0x00C0_0000, 0x00E0_1234] {
        let mut bus = bus_with_populated_regions(BusAssertions {
            address,
            ..BusAssertions::default()
        });
        assert!(!bus.poll_all(BusAssertions::default()).bus_error);
    }
}

#[test]
fn a_bus_with_nothing_mapped_in_a_region_raises_the_error_for_that_region_too() {
    use peripheral_bus::device::BusOperation;
    // The error is for any strobe nobody answers, not a special case of regions 6 and 7.
    let mut bus = new_bus_peripheral(Box::new(RequestMaster(strobed(
        0x0040_0000,
        BusOperation::Read,
    ))));
    bus.map_region("r0", 0, true, Box::new(new_stub_memory_mapped_device()));
    assert!(bus.poll_all(BusAssertions::default()).bus_error);
}

/// A device with one wait state: it holds the cycle (selected, no BACK) for one poll, then
/// acknowledges.
struct OneWaitState {
    waiting: bool,
}

impl Device for OneWaitState {
    fn poll(&mut self, request: BusAssertions, selected: bool) -> BusAssertions {
        if self.waiting {
            self.waiting = false;
            return BusAssertions {
                data: 0x1234,
                bus_acknowledge: true,
                device_was_activated: true,
                ..BusAssertions::default()
            };
        }
        if selected && request.bus_access_strobe {
            self.waiting = true;
            return BusAssertions {
                device_was_activated: true,
                ..BusAssertions::default()
            };
        }
        BusAssertions::default()
    }
    fn as_any(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

#[test]
fn a_mapped_region_that_inserts_a_wait_state_does_not_raise_a_bus_error() {
    use peripheral_bus::device::BusOperation;
    for region in 0..=5_u32 {
        let address = region << 21;
        let mut bus = new_bus_peripheral(Box::new(RequestMaster(strobed(
            address,
            BusOperation::Read,
        ))));
        bus.map_region(
            "slow",
            region as usize,
            true,
            Box::new(OneWaitState { waiting: false }),
        );
        // The cycle is held: no BACK yet, but the region owns it, so no BERR.
        let waiting = bus.poll_all(BusAssertions::default());
        assert!(!waiting.bus_error, "region {region}: BERR while waiting");
        assert!(!waiting.bus_acknowledge, "region {region}");
        // BACK arrives on the next poll, with the data.
        let answered = bus.poll_all(BusAssertions::default());
        assert!(!answered.bus_error, "region {region}");
        assert!(answered.bus_acknowledge, "region {region}");
        assert_eq!(answered.data, 0x1234);
    }
}

impl peripheral_bus::memory_mapped_device::MemoryMapped for OneWaitState {
    fn read_address(&self, _: u32) -> u16 {
        0x1234
    }
    fn write_address(&mut self, _: u32, _: u16) {}
}
impl MemoryMappedDevice for OneWaitState {}
