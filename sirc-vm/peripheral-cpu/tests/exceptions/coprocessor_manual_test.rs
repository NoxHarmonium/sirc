//! The coprocessor-call chapter of the architecture reference, checked for every coprocessor ID
//! and operation nibble against the rules the manual states (E1.13).
//!
//! The rules (chapter 16, "Common Semantics" and "Coprocessor Compatibility"):
//!
//! - In protected mode, operation nibbles `0x8` to `0xF` are supervisor-only and raise a
//!   privilege-violation fault, for any ID, before anything is dispatched. `COPR` decides on the
//!   value in its register.
//! - Coprocessor 0 is the processing unit, already running, so any command to it is a no-op.
//! - Exception unit operation `0x0` is a no-op, `0x2` to `0x8` are reserved and raise an
//!   invalid-opcode fault, and an ID with no unit behind it raises the same fault.
//! - A call whose condition is false does nothing: no CSR write, no privilege or opcode check.
//! - A call changes no register, no flag and no memory (only the program counter advances).
//!
//! The expected outcome of each of the 16 x 16 commands is worked out from those rules alone.

use peripheral_bus::conversion::bytes_to_words;
use peripheral_cpu::{
    coprocessors::{
        exception_unit::definitions::Faults,
        processing_unit::{
            definitions::{
                ConditionFlags, ImmediateInstructionData, Instruction, InstructionData,
                RegisterInstructionData, ShiftOperand, ShiftType,
            },
            encoding::encode_instruction,
        },
    },
    new_cpu_peripheral,
    registers::{set_sr_bit, RegisterName, StatusRegisterFields},
    CpuPeripheral,
};

use super::common::tick;

const START_PC: u16 = 0x0200;

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
enum Outcome {
    /// Nothing happens (a no-op, or the condition was false).
    NoEffect,
    /// The command is dispatched and does its own work (not swept here).
    Dispatched,
    Fault(Faults),
}

/// The outcome the manual gives a command with a true condition.
fn expected(id: u16, operation: u16, protected: bool) -> Outcome {
    if protected && operation >= 0x8 {
        return Outcome::Fault(Faults::PrivilegeViolation);
    }
    match (id, operation) {
        // The processing unit is already running, and exception unit operation 0 is a no-op.
        (0, _) | (1, 0) => Outcome::NoEffect,
        // EXCP, with a vector that is legal in either mode.
        (1, 1) => Outcome::Dispatched,
        // Reserved exception unit operations, and (in a default CPU, which has no DMA or maths
        // unit) every other ID.
        (1, 2..=8) | (2..=15, _) => Outcome::Fault(Faults::InvalidOpCode),
        _ => unreachable!("the sweep does not issue ({id}, {operation:#x})"),
    }
}

fn call(command: u16, register_call: bool, condition: ConditionFlags) -> InstructionData {
    if register_call {
        InstructionData::Register(RegisterInstructionData {
            op_code: Instruction::CoprocessorCallRegister,
            r1: 0,
            r2: 0,
            r3: RegisterName::R1.to_register_index(),
            shift_operand: ShiftOperand::Immediate,
            shift_type: ShiftType::None,
            shift_count: 0,
            condition_flag: condition,
            additional_flags: 0,
        })
    } else {
        InstructionData::Immediate(ImmediateInstructionData {
            op_code: Instruction::CoprocessorCallImmediate,
            register: 0,
            value: command,
            condition_flag: condition,
            additional_flags: 0,
        })
    }
}

/// What a call did, as seen from outside.
struct Observed {
    fault: Option<Faults>,
    csr_at_end: u16,
    cpu: CpuPeripheral,
    before: peripheral_cpu::registers::Registers,
}

fn issue(
    command: u16,
    register_call: bool,
    condition: ConditionFlags,
    protected: bool,
    polls: usize,
) -> Observed {
    let mut cpu = new_cpu_peripheral();
    cpu.registers.pl = START_PC;
    cpu.registers.r1 = command;
    cpu.registers.r4 = 0x4444;
    cpu.registers.sr |= 0x000F;
    if protected {
        set_sr_bit(StatusRegisterFields::ProtectedMode, &mut cpu.registers);
    }
    let before = cpu.registers;
    let instruction = call(command, register_call, condition);
    let words = bytes_to_words(&encode_instruction(&instruction));
    let mut fault = None;
    // The six phases of the call, then (for a command with a dispatch slot) its six cycles.
    let all = [0, words[0], words[1], 0, 0, 0, 0, 0, 0, 0, 0, 0];
    for data in all.into_iter().take(polls) {
        tick(&mut cpu, data);
        if fault.is_none() {
            fault = cpu.eu_registers.pending_fault.map(|pending| pending.fault);
        }
        if fault.is_some() {
            break;
        }
    }
    Observed {
        fault,
        csr_at_end: cpu.registers.coprocessor_select_register,
        cpu,
        before,
    }
}

fn command_for(id: u16, operation: u16) -> u16 {
    // A payload that is legal for every operation that takes one: EXCP vector 0x80 is not
    // reserved in either mode.
    let payload = if (id, operation) == (1, 1) {
        0x80
    } else {
        0x00
    };
    (id << 12) | (operation << 8) | payload
}

#[test]
fn every_command_has_the_outcome_the_manual_gives_in_both_modes_and_both_forms() {
    for protected in [false, true] {
        for register_call in [false, true] {
            for id in 0..16_u16 {
                for operation in 0..16_u16 {
                    // In supervisor mode, the exception unit's operations 9 to 15 do their own work
                    // (WAIT, RETE, RSET, ETFR, ETTR, and the internal ones) and have their own tests.
                    if !protected && id == 1 && operation >= 9 {
                        continue;
                    }
                    // Same in protected mode, where they are cut off at the privilege check anyway.
                    let command = command_for(id, operation);
                    let observed = issue(
                        command,
                        register_call,
                        ConditionFlags::Always,
                        protected,
                        // EXCP enters its handler straight after the six phases of the call.
                        if (id, operation) == (1, 1) { 6 } else { 12 },
                    );
                    let context = format!(
                        "command {command:#06x} protected={protected} register_call={register_call}"
                    );
                    match expected(id, operation, protected) {
                        Outcome::Fault(fault) => {
                            assert_eq!(observed.fault, Some(fault), "{context}");
                        }
                        Outcome::NoEffect => {
                            assert_eq!(observed.fault, None, "{context}");
                            assert_eq!(observed.csr_at_end, 0, "{context}: CSR is clear");
                        }
                        Outcome::Dispatched => {
                            // EXCP #0x80 enters the handler: it fetches the vector for 0x80 and
                            // jumps to it, in supervisor mode.
                            assert_eq!(observed.fault, None, "{context}");
                            let mut cpu = observed.cpu;
                            super::common::complete_entry(&mut cpu, 0x80, 0x0001_0000);
                            assert_eq!(
                                cpu.eu_registers.current_exception_level, 1,
                                "{context}: in the software exception level"
                            );
                            assert_eq!(
                                cpu.eu_registers.link_registers[0].return_address,
                                u32::from(START_PC) + 2,
                                "{context}: returns to the next instruction"
                            );
                            assert_eq!(cpu.registers.pl, 0, "{context}: at the vector's target");
                            assert_eq!(cpu.registers.ph, 1, "{context}: at the vector's target");
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn a_false_condition_skips_the_call_with_no_privilege_or_opcode_check() {
    for protected in [false, true] {
        for register_call in [false, true] {
            for id in 0..16_u16 {
                for operation in 0..16_u16 {
                    // Never is false whatever the flags are.
                    let command = command_for(id, operation);
                    let observed =
                        issue(command, register_call, ConditionFlags::Never, protected, 6);
                    let context = format!(
                        "command {command:#06x} protected={protected} register_call={register_call}"
                    );
                    assert_eq!(observed.fault, None, "{context}");
                    assert_eq!(observed.csr_at_end, 0, "{context}");
                    assert_eq!(observed.cpu.registers.pl, START_PC + 2, "{context}");
                }
            }
        }
    }
}

#[test]
fn a_no_op_call_changes_no_register_and_no_flag() {
    for register_call in [false, true] {
        // Coprocessor 0 and exception unit operation 0 are no-ops.
        for command in [0x0000_u16, 0x0042, 0x0700, 0x1000, 0x1042] {
            let polls = if command >> 12 == 0 { 6 } else { 12 };
            let observed = issue(command, register_call, ConditionFlags::Always, false, polls);
            assert_eq!(observed.fault, None, "{command:#06x}");
            let mut expected = observed.before;
            expected.pl = START_PC + 2;
            assert_eq!(observed.cpu.registers, expected, "{command:#06x}");
        }
    }
}

#[test]
fn copr_of_sr_in_protected_mode_reads_the_low_byte_and_so_calls_coprocessor_zero() {
    // With the protected-mode bit and the level 3 interrupt enable set, SR is 0x090F. Read whole,
    // that is a coprocessor 0 command with operation 9, which is supervisor-only and would
    // fault. With the high byte redacted it is 0x000F, a harmless command to coprocessor 0.
    let mut cpu = new_cpu_peripheral();
    cpu.registers.pl = START_PC;
    cpu.registers.sr |= 0x000F;
    set_sr_bit(StatusRegisterFields::ProtectedMode, &mut cpu.registers);
    set_sr_bit(
        StatusRegisterFields::HardwareInterruptEnable3,
        &mut cpu.registers,
    );
    assert_eq!(cpu.registers.sr, 0x090F);
    let copr_sr = InstructionData::Register(RegisterInstructionData {
        op_code: Instruction::CoprocessorCallRegister,
        r1: 0,
        r2: 0,
        r3: RegisterName::Sr.to_register_index(),
        shift_operand: ShiftOperand::Immediate,
        shift_type: ShiftType::None,
        shift_count: 0,
        condition_flag: ConditionFlags::Always,
        additional_flags: 0,
    });
    let words = bytes_to_words(&encode_instruction(&copr_sr));
    for data in [0, words[0], words[1], 0, 0, 0, 0, 0, 0, 0, 0, 0] {
        tick(&mut cpu, data);
        assert!(cpu.eu_registers.pending_fault.is_none());
    }
    assert_eq!(cpu.registers.coprocessor_select_register, 0);
}

#[test]
fn the_hidden_fields_of_a_call_are_ignored() {
    // COPI's register field and COPR's R1, R2, shift and AF fields are reserved: a coprocessor
    // must not read them, so a call with them set behaves as one with them clear.
    let command = 0x1000_u16; // a no-op
    let mut cpu = new_cpu_peripheral();
    cpu.registers.pl = START_PC;
    cpu.registers.r1 = command;
    for instruction in [
        InstructionData::Immediate(ImmediateInstructionData {
            op_code: Instruction::CoprocessorCallImmediate,
            register: 0b1111,
            value: command,
            condition_flag: ConditionFlags::Always,
            additional_flags: 0b11,
        }),
        InstructionData::Register(RegisterInstructionData {
            op_code: Instruction::CoprocessorCallRegister,
            r1: 0b1010,
            r2: 0b0101,
            r3: RegisterName::R1.to_register_index(),
            shift_operand: ShiftOperand::Register,
            shift_type: ShiftType::RotateLeft,
            shift_count: 0b0111,
            condition_flag: ConditionFlags::Always,
            additional_flags: 0b11,
        }),
    ] {
        let before = cpu.registers;
        let words = bytes_to_words(&encode_instruction(&instruction));
        for data in [0, words[0], words[1], 0, 0, 0, 0, 0, 0, 0, 0, 0] {
            tick(&mut cpu, data);
            assert!(cpu.eu_registers.pending_fault.is_none(), "{instruction:?}");
        }
        let mut expected = before;
        expected.pl = before.pl + 2;
        assert_eq!(cpu.registers, expected, "{instruction:?}");
    }
}

// ETFR and ETTR ---------------------------------------------------------------------------

/// Runs a 12-cycle exception unit command in supervisor mode, with the exception unit's link
/// registers filled with values that tell them apart.
fn transfer(command: u16, setup: impl Fn(&mut CpuPeripheral)) -> CpuPeripheral {
    let mut cpu = new_cpu_peripheral();
    cpu.registers.pl = START_PC;
    for (index, link) in (0_u16..).zip(cpu.eu_registers.link_registers.iter_mut()) {
        link.return_address = 0x00A0_0000 + u32::from(index) * 0x0101;
        link.return_status_register = 0x0F00 + index;
    }
    setup(&mut cpu);
    let words = bytes_to_words(&encode_instruction(&call(
        command,
        false,
        ConditionFlags::Always,
    )));
    for data in [0, words[0], words[1], 0, 0, 0, 0, 0, 0, 0, 0, 0] {
        tick(&mut cpu, data);
        assert!(cpu.eu_registers.pending_fault.is_none(), "{command:#06x}");
    }
    cpu
}

#[test]
fn etfr_copies_the_selected_part_of_the_selected_link_register() {
    // Bits 5-4 of the operand select what moves: 00 nothing, 01 the saved address (to A), 10 the
    // saved status (to R7), 11 both. Bits 3-0 are the link register, 0 to 7.
    for index in 0..8_u16 {
        for selection in 0..4_u16 {
            let command = 0x1C00 | (selection << 4) | index;
            let cpu = transfer(command, |cpu| {
                cpu.registers.ah = 0x1111;
                cpu.registers.al = 0x2222;
                cpu.registers.r7 = 0x7777;
            });
            let link_address = 0x00A0_0000 + u32::from(index) * 0x0101;
            let link_status = 0x0F00 + index;
            let (want_high, want_low) = if selection & 0b01 != 0 {
                (0x00A0, index * 0x0101)
            } else {
                (0x1111, 0x2222)
            };
            let expected_r7 = if selection & 0b10 != 0 {
                link_status
            } else {
                0x7777
            };
            assert_eq!(
                (cpu.registers.ah, cpu.registers.al, cpu.registers.r7),
                (want_high, want_low, expected_r7),
                "ETFR {command:#06x}"
            );
            // Reading a link register does not change it.
            assert_eq!(
                cpu.eu_registers.link_registers[usize::from(index)].return_address,
                link_address
            );
        }
    }
}

#[test]
fn ettr_writes_the_selected_part_of_the_selected_link_register() {
    for index in 0..8_u16 {
        for selection in 0..4_u16 {
            let command = 0x1D00 | (selection << 4) | index;
            let cpu = transfer(command, |cpu| {
                cpu.registers.ah = 0x00C3;
                cpu.registers.al = 0x4455;
                cpu.registers.r7 = 0x0777;
            });
            for other in 0..8_u16 {
                let link = &cpu.eu_registers.link_registers[usize::from(other)];
                let original_address = 0x00A0_0000 + u32::from(other) * 0x0101;
                let original_status = 0x0F00 + other;
                let (address, status) = if other == index {
                    (
                        if selection & 0b01 != 0 {
                            0x00C3_4455
                        } else {
                            original_address
                        },
                        if selection & 0b10 != 0 {
                            0x0777
                        } else {
                            original_status
                        },
                    )
                } else {
                    (original_address, original_status)
                };
                assert_eq!(
                    (link.return_address, link.return_status_register),
                    (address, status),
                    "ETTR {command:#06x}, link register {other}"
                );
            }
        }
    }
}
