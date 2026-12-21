use device_debug::{new_debug_device, HELD_INTERRUPT_LINES_REGISTER};
use peripheral_bus::{
    device::{BusAccessType, BusAssertions, BusOperation, Device, InterruptLine},
    memory_mapped_device::MemoryMapped,
};

fn write(address: u32, value: u16) -> BusAssertions {
    BusAssertions {
        address: 0x00E1_0000 | address,
        data: value,
        op: BusOperation::Write,
        bus_access_strobe: true,
        bus_access_type: BusAccessType::DataWrite,
        ..BusAssertions::default()
    }
}

fn idle() -> BusAssertions {
    BusAssertions::default()
}

#[test]
fn a_held_line_stays_asserted_until_the_program_clears_it() {
    let mut device = new_debug_device();
    assert_eq!(device.poll(idle(), false).interrupt_assertion, 0);

    // IRQ2 and IRQ4.
    let response = device.poll(write(HELD_INTERRUPT_LINES_REGISTER, 0b1010), true);
    assert!(response.bus_acknowledge);
    let both = InterruptLine::Irq2.pin() | InterruptLine::Irq4.pin();
    assert_eq!(response.interrupt_assertion, both);
    for _ in 0..10 {
        assert_eq!(device.poll(idle(), false).interrupt_assertion, both);
    }
    // What a lazy bus holds up between polls is the same.
    assert_eq!(device.held_outputs().interrupt_assertion, both);
    assert_eq!(device.read_address(HELD_INTERRUPT_LINES_REGISTER), 0b1010);

    // A handler clears its cause and the other line stays.
    let _ = device.poll(write(HELD_INTERRUPT_LINES_REGISTER, 0b0010), true);
    assert_eq!(
        device.poll(idle(), false).interrupt_assertion,
        InterruptLine::Irq2.pin()
    );
    let _ = device.poll(write(HELD_INTERRUPT_LINES_REGISTER, 0), true);
    assert_eq!(device.poll(idle(), false).interrupt_assertion, 0);
    assert_eq!(device.held_outputs().interrupt_assertion, 0);
}

#[test]
fn only_the_four_maskable_lines_can_be_held() {
    let mut device = new_debug_device();
    // Bit 4 is not the NMI: that is a pulse, and it has its own register.
    let _ = device.poll(write(HELD_INTERRUPT_LINES_REGISTER, 0xFFF0), true);
    assert_eq!(device.poll(idle(), false).interrupt_assertion, 0);
    let _ = device.poll(write(HELD_INTERRUPT_LINES_REGISTER, 0xFFFF), true);
    assert_eq!(device.poll(idle(), false).interrupt_assertion, 0b0_1111);
}

#[test]
fn a_pulse_is_added_to_the_lines_that_are_held() {
    let mut device = new_debug_device();
    let _ = device.poll(write(HELD_INTERRUPT_LINES_REGISTER, 0b0001), true);
    // The write is itself the poll that raises the pulse, for one cycle, and the held line is up
    // throughout.
    let pulse = device.poll(write(5, 1), true).interrupt_assertion;
    assert_eq!(pulse, InterruptLine::Nmi.pin() | InterruptLine::Irq1.pin());
    assert_eq!(
        device.poll(idle(), false).interrupt_assertion,
        InterruptLine::Irq1.pin()
    );
}

#[test]
fn a_reset_releases_every_line() {
    let mut device = new_debug_device();
    let _ = device.poll(write(HELD_INTERRUPT_LINES_REGISTER, 0b1111), true);
    let reset = BusAssertions {
        reset_devices_on_bus: true,
        ..idle()
    };
    assert_eq!(device.poll(reset, false).interrupt_assertion, 0);
    assert_eq!(device.poll(idle(), false).interrupt_assertion, 0);
    assert_eq!(device.held_outputs().interrupt_assertion, 0);
}
