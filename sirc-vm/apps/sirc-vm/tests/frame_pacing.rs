//! The VM presents a frame, and paces itself to the display, when a video device says it has
//! finished one (`frame_complete`). An interrupt line is the program's, so holding one must not be
//! taken for a frame: a program that holds IRQ4 would be slowed to the display's rate otherwise.

use device_debug::{new_debug_device, HELD_INTERRUPT_LINES_REGISTER};
use peripheral_bus::{
    device::{new_stub_device, BusAssertions, InterruptLine},
    new_bus_peripheral,
};

const DEBUG_BASE: u32 = 0x000B_0000;

#[test]
fn a_held_interrupt_line_is_not_a_frame() {
    for line in InterruptLine::MASKABLE {
        let mut bus = new_bus_peripheral(Box::new(new_stub_device()));
        bus.map_segment("DEBUG", DEBUG_BASE, 0xF, true, Box::new(new_debug_device()));
        bus.write_address(
            DEBUG_BASE | HELD_INTERRUPT_LINES_REGISTER,
            1 << (line.level() - 1),
        );
        let mut held_cycles = 0;
        let mut response = BusAssertions::default();
        for _ in 0..200 {
            response = bus.poll_all(response);
            if response.interrupt_assertion & line.pin() != 0 {
                held_cycles += 1;
            }
            assert!(!response.frame_complete, "{line:?} was taken for a frame");
        }
        assert!(held_cycles > 150, "{line:?} was not held ({held_cycles})");
    }
}
