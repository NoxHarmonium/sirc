//! The standard pad read through SIRCULAR's registers, the way the manual says to read it.

const CLKI_HZ: u32 = 10_738_635;

use std::cell::Cell;
use std::rc::Rc;

use device_sircular::controller::{frame, new_standard_pad};
use device_sircular::{new_sircular_device, reg, SircularDevice};
use frontend_base::pad::{PadButtons, SharedPad};
use peripheral_bus::memory_mapped_device::MemoryMapped;

fn pad(buttons: Option<PadButtons>) -> SharedPad {
    Rc::new(Cell::new(buttons))
}

fn plugged(device: &mut SircularDevice, port: usize, buttons: PadButtons) -> SharedPad {
    let shared = pad(Some(buttons));
    device.connect(port, Box::new(new_standard_pad(shared.clone())));
    shared
}

fn out(device: &mut SircularDevice, value: u16) {
    device.write_address(reg::PORT_OUT, value);
}

/// The system manual's read: latch low then high, read, then 15 clock pulses and reads. Returns
/// the frames of the two ports, the first bit read in bit 15.
fn read_pads(device: &mut SircularDevice) -> [u16; 2] {
    out(device, 0x0A);
    out(device, 0x00);
    let mut frames = [0_u16; 2];
    for bit in 0..16 {
        if bit > 0 {
            out(device, 0x05);
            out(device, 0x00);
        }
        let lines = device.read_address(reg::PORT_IN);
        for (port, frame) in frames.iter_mut().enumerate() {
            *frame = (*frame << 1) | ((lines >> port) & 1);
        }
    }
    frames
}

#[test]
fn the_frame_is_identity_then_switches_and_a_pressed_one_reads_zero() {
    assert_eq!(frame(PadButtons::default()), 0x1FFF);
    for (button, bit) in [
        (PadButtons::UP, 11),
        (PadButtons::DOWN, 10),
        (PadButtons::LEFT, 9),
        (PadButtons::RIGHT, 8),
        (PadButtons::A, 7),
        (PadButtons::B, 6),
        (PadButtons::C, 5),
        (PadButtons::D, 4),
        (PadButtons::SELECT, 3),
        (PadButtons::START, 2),
        (PadButtons::Y, 1),
        (PadButtons::X, 0),
    ] {
        assert_eq!(frame(button), 0x1FFF & !(1 << bit), "bit {bit}");
    }
}

#[test]
fn a_direction_pad_cannot_press_opposite_directions() {
    let all = PadButtons(PadButtons::SWITCHES);
    assert_eq!(frame(all), 0x1F00, "only the other switches read pressed");
}

#[test]
fn each_port_sends_its_own_frame() {
    let mut device = new_sircular_device(CLKI_HZ);
    let _one = plugged(&mut device, 0, PadButtons::UP.with(PadButtons::A));
    let _two = plugged(&mut device, 1, PadButtons::START);
    assert_eq!(read_pads(&mut device), [0x177F, 0x1FFB]);
}

#[test]
fn a_port_with_no_controller_reads_all_ones() {
    let mut device = new_sircular_device(CLKI_HZ);
    assert_eq!(read_pads(&mut device), [0xFFFF, 0xFFFF]);
    // A pad that is unplugged reads the same as no pad.
    let shared = plugged(&mut device, 0, PadButtons::A);
    shared.set(None);
    assert_eq!(read_pads(&mut device), [0xFFFF, 0xFFFF]);
}

#[test]
fn the_bits_after_the_frame_read_one() {
    let mut device = new_sircular_device(CLKI_HZ);
    let _one = plugged(&mut device, 0, PadButtons(PadButtons::SWITCHES));
    let _ = read_pads(&mut device);
    for _ in 0..4 {
        out(&mut device, 0x05);
        out(&mut device, 0x00);
        assert_eq!(device.read_address(reg::PORT_IN) & 1, 1);
    }
}

#[test]
fn the_switches_are_taken_when_latch_rises() {
    let mut device = new_sircular_device(CLKI_HZ);
    let shared = plugged(&mut device, 0, PadButtons::default());
    let _ = read_pads(&mut device);
    out(&mut device, 0x02);
    shared.set(Some(PadButtons::UP));
    out(&mut device, 0x00);
    shared.set(Some(PadButtons::default()));
    // The first five bits: the identity, then Up, which was held at the rise of latch.
    let mut bits = 0;
    for bit in 0..5 {
        if bit > 0 {
            out(&mut device, 0x01);
            out(&mut device, 0x00);
        }
        bits = (bits << 1) | (device.read_address(reg::PORT_IN) & 1);
    }
    assert_eq!(bits, 0b00010);
}

#[test]
fn clock_pulses_while_latch_is_low_do_not_shift() {
    let mut device = new_sircular_device(CLKI_HZ);
    let _one = plugged(&mut device, 0, PadButtons::default());
    out(&mut device, 0x02);
    for _ in 0..3 {
        out(&mut device, 0x03);
        out(&mut device, 0x02);
    }
    out(&mut device, 0x00);
    // Still the first identity bit, and the fourth shift brings the 1 of identity 0x1.
    for shift in 0..4 {
        let expected = u16::from(shift == 3);
        assert_eq!(
            device.read_address(reg::PORT_IN) & 1,
            expected,
            "shift {shift}"
        );
        out(&mut device, 0x01);
        out(&mut device, 0x00);
    }
}
