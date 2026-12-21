use assert_hex::assert_eq_hex;
use peripheral_bus::device::{BusAssertions, Device};
use peripheral_cpu::{
    coprocessors::exception_unit::{
        definitions::ExceptionUnitOpCodes, execution::construct_exception_unit_command,
    },
    new_cpu_peripheral,
    registers::{set_hardware_interrupt_enable, set_sr_bit, sr_bit_is_set, StatusRegisterFields},
};

use crate::exceptions::common::{
    expect_exception_handler, expect_main_program_cycle, expectation, run_expectations,
    run_return_from_exception,
};

#[test]
fn boundary_uses_the_csr_command_when_no_eu_event_is_eligible() {
    let mut cpu = new_cpu_peripheral();
    let command = construct_exception_unit_command(&ExceptionUnitOpCodes::WaitForException, 0);
    cpu.registers.coprocessor_select_register = command;

    cpu.poll(BusAssertions::default(), true);

    assert_eq!(cpu.active_command, command);
    assert_eq!(cpu.registers.coprocessor_select_register, command);
}

#[test]
fn boundary_keeps_a_csr_command_ahead_of_a_pending_interrupt() {
    let mut cpu = new_cpu_peripheral();
    let command = construct_exception_unit_command(&ExceptionUnitOpCodes::WaitForException, 0);
    cpu.registers.coprocessor_select_register = command;
    set_hardware_interrupt_enable(&mut cpu.registers, 0b0001);
    cpu.raise_hardware_interrupt(0b0001);

    cpu.poll(BusAssertions::default(), true);

    assert_eq!(cpu.active_command, command);
    assert_eq!(cpu.eu_registers.pending_hardware_exceptions, 0b0001);
    assert_eq!(cpu.registers.coprocessor_select_register, command);
}

#[test]
fn test_hardware_exception_clears_protected_mode() {
    let mut cpu_peripheral = new_cpu_peripheral();
    let mut clocks = 0;

    // Enable all hardware interrupts
    set_hardware_interrupt_enable(&mut cpu_peripheral.registers, 0b11111);

    // Set protected mode to test if the interrupt flips into privileged mode.
    set_sr_bit(
        StatusRegisterFields::ProtectedMode,
        &mut cpu_peripheral.registers,
    );

    run_expectations(
        &mut cpu_peripheral,
        &expect_exception_handler(0xF, 0x20, (0xABCD, 0xAB00)),
        &mut clocks,
    );

    assert!(!sr_bit_is_set(
        StatusRegisterFields::ProtectedMode,
        &cpu_peripheral.registers
    ));

    run_expectations(
        &mut cpu_peripheral,
        &run_return_from_exception(0x0, (0xABCD, 0xAB00)),
        &mut clocks,
    );

    assert!(sr_bit_is_set(
        StatusRegisterFields::ProtectedMode,
        &cpu_peripheral.registers
    ));
}

#[test]
fn test_hardware_exception_triggers_in_order() {
    let mut cpu_peripheral = new_cpu_peripheral();
    let mut clocks = 0;

    // Enable all hardware interrupts
    set_hardware_interrupt_enable(&mut cpu_peripheral.registers, 0b11111);

    run_expectations(
        &mut cpu_peripheral,
        &expect_main_program_cycle(0x0000_0000),
        &mut clocks,
    );
    assert_eq_hex!(0xFA, cpu_peripheral.registers.r1);

    run_expectations(
        &mut cpu_peripheral,
        &expect_exception_handler(0xF, 0x20, (0xABCD, 0xAB00)),
        &mut clocks,
    );
    run_expectations(
        &mut cpu_peripheral,
        &run_return_from_exception(0x0, (0xABCD, 0xAB00)),
        &mut clocks,
    );
    run_expectations(
        &mut cpu_peripheral,
        &expect_exception_handler(0x0, 0x30, (0xDCBA, 0xCD00)),
        &mut clocks,
    );
    run_expectations(
        &mut cpu_peripheral,
        &run_return_from_exception(0x0, (0xDCBA, 0xCD00)),
        &mut clocks,
    );
    run_expectations(
        &mut cpu_peripheral,
        &expect_exception_handler(0x0, 0x40, (0xFAFA, 0xEF00)),
        &mut clocks,
    );
    run_expectations(
        &mut cpu_peripheral,
        &run_return_from_exception(0x0, (0xFAFA, 0xEF00)),
        &mut clocks,
    );
    run_expectations(
        &mut cpu_peripheral,
        &expect_exception_handler(0x0, 0x50, (0xAFAF, 0xAF00)),
        &mut clocks,
    );
    run_expectations(
        &mut cpu_peripheral,
        &run_return_from_exception(0x0, (0xAFAF, 0xAF00)),
        &mut clocks,
    );
    assert_eq_hex!(0x0, cpu_peripheral.eu_registers.pending_hardware_exceptions);
}

#[test]
fn test_hardware_exception_trigger_repeats() {
    let mut cpu_peripheral = new_cpu_peripheral();
    let mut clocks = 0;

    // Enable all hardware interrupts
    set_hardware_interrupt_enable(&mut cpu_peripheral.registers, 0b11111);

    run_expectations(
        &mut cpu_peripheral,
        &expect_main_program_cycle(0x0000_0000),
        &mut clocks,
    );
    assert_eq_hex!(0xFA, cpu_peripheral.registers.r1);

    run_expectations(
        &mut cpu_peripheral,
        &expect_exception_handler(0xF, 0x20, (0xABCD, 0xAB00)),
        &mut clocks,
    );
    run_expectations(
        &mut cpu_peripheral,
        &run_return_from_exception(0xF, (0xABCD, 0xAB00)),
        &mut clocks,
    );
    run_expectations(
        &mut cpu_peripheral,
        &expect_exception_handler(0xF, 0x20, (0xABCD, 0xAB00)),
        &mut clocks,
    );
    run_expectations(
        &mut cpu_peripheral,
        &run_return_from_exception(0xF, (0xABCD, 0xAB00)),
        &mut clocks,
    );
    run_expectations(
        &mut cpu_peripheral,
        &expect_exception_handler(0xF, 0x20, (0xABCD, 0xAB00)),
        &mut clocks,
    );
    run_expectations(
        &mut cpu_peripheral,
        &run_return_from_exception(0xF, (0xABCD, 0xAB00)),
        &mut clocks,
    );
}

#[test]
fn test_hardware_exception_higher_priority_interrupts_handler() {
    let mut cpu_peripheral = new_cpu_peripheral();
    let mut clocks = 0;

    // Enable all hardware interrupts
    set_hardware_interrupt_enable(&mut cpu_peripheral.registers, 0b11111);

    run_expectations(
        &mut cpu_peripheral,
        &expect_main_program_cycle(0x0000_0000),
        &mut clocks,
    );
    assert_eq_hex!(0xFA, cpu_peripheral.registers.r1);

    run_expectations(
        &mut cpu_peripheral,
        &expect_exception_handler(0x3, 0x40, (0xABCD, 0xAB00)),
        &mut clocks,
    );

    run_expectations(
        &mut cpu_peripheral,
        &expect_main_program_cycle(0x00CD_AB02),
        &mut clocks,
    );
    assert_eq_hex!(0x2EE, cpu_peripheral.registers.r1);

    run_expectations(
        &mut cpu_peripheral,
        &expect_exception_handler(0x7, 0x30, (0xFFFA, 0xCEEA)),
        &mut clocks,
    );

    run_expectations(
        &mut cpu_peripheral,
        &expect_main_program_cycle(0x00FA_CEEC),
        &mut clocks,
    );
    assert_eq_hex!(0x4E2, cpu_peripheral.registers.r1);

    run_expectations(
        &mut cpu_peripheral,
        &expect_exception_handler(0x1F, 0x10, (0xDCBA, 0x00AC)),
        &mut clocks,
    );

    run_expectations(
        &mut cpu_peripheral,
        &expect_main_program_cycle(0x00BA_00AE),
        &mut clocks,
    );
    assert_eq_hex!(0x6D6, cpu_peripheral.registers.r1);
}

// TODO: Unit test hardware exception priorities
// category=Testing
// It is currently tested by the faults example project but there isn't unit test coverage

// Level 5 (NMI) bit within the `raise_hardware_interrupt` bitmask.
const LEVEL_FIVE_INTERRUPT_PIN_BIT: u8 = 0b1_0000;

#[test]
fn test_level_five_interrupt_is_edge_triggered() {
    let mut cpu_peripheral = new_cpu_peripheral();

    // First assertion from a released pin: should latch.
    cpu_peripheral.raise_hardware_interrupt(LEVEL_FIVE_INTERRUPT_PIN_BIT);
    assert_eq_hex!(
        LEVEL_FIVE_INTERRUPT_PIN_BIT,
        cpu_peripheral.eu_registers.pending_hardware_exceptions
    );

    // Simulate the exception being dispatched (when the CU accepts an event).
    cpu_peripheral.eu_registers.pending_hardware_exceptions = 0;

    // Pin held high across further poll cycles, with no release in between: must NOT re-latch.
    cpu_peripheral.raise_hardware_interrupt(LEVEL_FIVE_INTERRUPT_PIN_BIT);
    cpu_peripheral.raise_hardware_interrupt(LEVEL_FIVE_INTERRUPT_PIN_BIT);
    assert_eq_hex!(0, cpu_peripheral.eu_registers.pending_hardware_exceptions);

    // Pin released for one poll cycle, then reasserted: should latch again.
    cpu_peripheral.raise_hardware_interrupt(0x0);
    cpu_peripheral.raise_hardware_interrupt(LEVEL_FIVE_INTERRUPT_PIN_BIT);
    assert_eq_hex!(
        LEVEL_FIVE_INTERRUPT_PIN_BIT,
        cpu_peripheral.eu_registers.pending_hardware_exceptions
    );
}

#[test]
fn test_level_one_to_four_interrupts_remain_level_sensitive() {
    let mut cpu_peripheral = new_cpu_peripheral();
    set_hardware_interrupt_enable(&mut cpu_peripheral.registers, 0xF);

    cpu_peripheral.raise_hardware_interrupt(0xF);
    assert_eq_hex!(0xF, cpu_peripheral.eu_registers.pending_hardware_exceptions);

    // Simulate dispatch, but -- unlike Level 5 -- the pin is never released afterward.
    cpu_peripheral.eu_registers.pending_hardware_exceptions = 0;

    // Levels 1-4 are level-sensitive: holding the pin high must re-latch, with no release
    // required (the opposite of Level 5's edge-triggered behavior above).
    cpu_peripheral.raise_hardware_interrupt(0xF);
    assert_eq_hex!(0xF, cpu_peripheral.eu_registers.pending_hardware_exceptions);
}

#[test]
fn level_sensitive_interrupts_only_latch_below_their_handler_level() {
    for current_level in 0..=7 {
        let mut cpu = new_cpu_peripheral();
        set_hardware_interrupt_enable(&mut cpu.registers, 0b1111);
        cpu.eu_registers.current_exception_level = current_level;
        cpu.raise_hardware_interrupt(0b1111);
        for pin in 0..4 {
            assert_eq!(
                cpu.eu_registers.pending_hardware_exceptions & (1 << pin) != 0,
                current_level < pin + 2
            );
        }
        // Changing priority must not erase an older pending request.
        cpu.eu_registers.pending_hardware_exceptions = 0b1111;
        cpu.raise_hardware_interrupt(0);
        assert_eq!(cpu.eu_registers.pending_hardware_exceptions, 0b1111);
    }
}

#[test]
fn held_irq_does_not_queue_itself_inside_its_handler() {
    let mut cpu = new_cpu_peripheral();
    let mut clocks = 0;
    set_hardware_interrupt_enable(&mut cpu.registers, 1);
    let handler = (0, 0x100);
    run_expectations(
        &mut cpu,
        &expect_exception_handler(1, 0x50, handler),
        &mut clocks,
    );
    for address in [0x102, 0x104, 0x106] {
        cpu.raise_hardware_interrupt(1);
        run_expectations(&mut cpu, &expect_main_program_cycle(address), &mut clocks);
    }
    cpu.raise_hardware_interrupt(0);
    assert_eq!(cpu.eu_registers.pending_hardware_exceptions, 0);
    run_expectations(
        &mut cpu,
        &run_return_from_exception(0, (0, 0x106)),
        &mut clocks,
    );
    run_expectations(&mut cpu, &expect_main_program_cycle(0), &mut clocks);
    // A held line becomes eligible again upon return to the main program.
    cpu.raise_hardware_interrupt(1);
    assert_eq!(cpu.eu_registers.pending_hardware_exceptions, 1);
}

/// A level-sensitive line that is still asserted while the CPU enters its handler is the one
/// request, not a second. The CPU takes the request at the start of a slot and has the handler's
/// level only a few cycles later, and the line must not be latched again in between: the handler
/// would then run a second time after it had cleared the cause.
#[test]
fn a_line_held_through_the_entry_is_not_latched_again() {
    for line in 1..=4_u8 {
        let pin = 1 << (line - 1);
        let mut cpu = new_cpu_peripheral();
        let mut clocks = 0;
        set_hardware_interrupt_enable(&mut cpu.registers, 0b1111);
        let handler = (0, 0x100);
        let vector = u32::from(0x60 - line * 0x10);
        // The line is asserted on every cycle of the entry and the first instruction of the handler.
        let held = BusAssertions {
            interrupt_assertion: pin,
            ..BusAssertions::default()
        };
        let entry = expect_exception_handler(pin, vector, handler)
            .into_iter()
            .map(|cycle| {
                let mut cycle = cycle.unwrap_or_else(|| expectation(None, None, None, None));
                cycle.bus_assertions = Some(BusAssertions {
                    interrupt_assertion: pin,
                    ..cycle.bus_assertions.unwrap_or(held)
                });
                Some(cycle)
            })
            .collect();
        run_expectations(&mut cpu, &entry, &mut clocks);

        assert_eq!(
            cpu.eu_registers.current_exception_level,
            line + 1,
            "level {line}: in its handler"
        );
        assert_eq!(
            cpu.eu_registers.pending_hardware_exceptions, 0,
            "level {line}: the held line was queued again during the entry"
        );
    }
}
