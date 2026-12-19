//! A device may keep BERR or BPER asserted for several cycles after the access it faulted. The
//! hardware manual allows at most one fault per instruction ("the first one detected cancels
//! it"), so the extra cycles must not raise a second fault.

use super::common::tick;
use peripheral_bus::device::{BusAccessType, BusAssertions, Device};
use peripheral_cpu::{
    coprocessors::exception_unit::definitions::{
        vectors::{BUS_FAULT, BUS_PROTECTION_FAULT},
        ExceptionPriorities,
    },
    new_cpu_peripheral,
};

fn held_error_raises_one_fault(bus_error: bool, bus_protection_error: bool, vector: u8) {
    let mut cpu = new_cpu_peripheral();

    // Phase 0: the CPU issues the instruction fetch.
    let fetch = tick(&mut cpu, 0);
    assert_eq!(fetch.bus_access_type, BusAccessType::InstructionFetch);

    // Phases 1 to 5: the device never stops asserting the error.
    for _ in 1..6 {
        cpu.poll(
            BusAssertions {
                bus_error,
                bus_protection_error,
                ..BusAssertions::default()
            },
            true,
        );
    }
    assert_eq!(cpu.phase, 0);

    // The fault is dispatched once, from its own vector, not escalated to a double fault.
    let entry = tick(&mut cpu, 0);
    assert_eq!(entry.bus_access_type, BusAccessType::ExceptionVectorFetch);
    assert_eq!(entry.address, u32::from(vector) * 2);
    for _ in 1..6 {
        tick(&mut cpu, 0);
    }
    assert_eq!(
        cpu.eu_registers.current_exception_level,
        ExceptionPriorities::Fault as u8
    );
}

#[test]
fn held_bus_error_raises_a_single_bus_fault() {
    held_error_raises_one_fault(true, false, BUS_FAULT);
}

#[test]
fn held_bus_protection_error_raises_a_single_bus_protection_fault() {
    held_error_raises_one_fault(false, true, BUS_PROTECTION_FAULT);
}
