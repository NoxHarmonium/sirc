//! The ALU and shift chapters of the architecture reference, checked statement by statement
//! against a small reference model written from the manual text (E1.11).
//!
//! Chapter 9 (shift operations): the shift types, the count rules (immediate 0 to 15, register
//! counts of any size), carry and overflow, the shifter's flags, and the status update source
//! (`AF`). Chapter 13 (ALU instructions): the flag formulas for each family and the same status
//! update source rules in the three instruction formats.
//!
//! The model uses none of the simulator's code, so a change that breaks a rule in the manual
//! fails here and not only in an example-based test written to agree with the code.

// The model is written to read like the manual: its formulas keep the manual's shape (not
// minimised) and its casts are between 16-bit values that are meant to wrap or truncate.
#![allow(
    clippy::struct_excessive_bools,
    clippy::nonminimal_bool,
    clippy::cast_possible_wrap,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss
)]

use peripheral_bus::BusPeripheral;
use peripheral_cpu::{
    coprocessors::processing_unit::{
        definitions::{
            ConditionFlags, ImmediateInstructionData, Instruction, InstructionData,
            RegisterInstructionData, ShiftOperand, ShiftType, ShortImmediateInstructionData,
            StatusRegisterUpdateSource,
        },
        stages::{
            alu::{perform_alu_operation, perform_shift, AluOp},
            shared::IntermediateRegisters,
        },
    },
    registers::{
        set_sr_bit, sr_bit_is_set, sr_bit_is_set_value, RegisterIndexing, Registers,
        StatusRegisterFields,
    },
};

use super::common;

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
struct Flags {
    n: bool,
    z: bool,
    c: bool,
    v: bool,
}

impl Flags {
    fn from_sr(sr: u16) -> Self {
        Self {
            n: sr_bit_is_set_value(StatusRegisterFields::Negative, sr),
            z: sr_bit_is_set_value(StatusRegisterFields::Zero, sr),
            c: sr_bit_is_set_value(StatusRegisterFields::Carry, sr),
            v: sr_bit_is_set_value(StatusRegisterFields::Overflow, sr),
        }
    }

    fn from_registers(registers: &Registers) -> Self {
        Self::from_sr(registers.sr)
    }

    fn set_in(self, registers: &mut Registers) {
        for (set, field) in [
            (self.n, StatusRegisterFields::Negative),
            (self.z, StatusRegisterFields::Zero),
            (self.c, StatusRegisterFields::Carry),
            (self.v, StatusRegisterFields::Overflow),
        ] {
            if set {
                set_sr_bit(field, registers);
            }
        }
    }

    fn of_result(result: u16, c: bool, v: bool) -> Self {
        Self {
            n: result & 0x8000 != 0,
            z: result == 0,
            c,
            v,
        }
    }
}

const OPERANDS: [u16; 14] = [
    0x0000, 0x0001, 0x0002, 0x00ff, 0x0100, 0x1234, 0x4000, 0x5555, 0x7fff, 0x8000, 0x8001, 0xaaaa,
    0xff00, 0xffff,
];

/// Counts that matter: zero, every immediate count, the edge of the word, and well beyond it.
fn counts() -> Vec<u16> {
    let mut counts: Vec<u16> = (0..=40).collect();
    counts.extend([255, 256, 0x7fff, 0x8000, 0xffff]);
    counts
}

fn bit(value: u16, index: u16) -> bool {
    (value >> index) & 1 == 1
}

/// Chapter 9, "Shift Type Details", "Shift Count" and "Status Flag Effects", as a function.
fn model_shift(value: u16, shift_type: ShiftType, count: u16) -> (u16, Flags) {
    // A count of 16 or more shifts every bit out, and is the same as exactly 16.
    let n = count.min(16);
    let signed = value as i16;
    let (result, carry, overflow) = match shift_type {
        // NUL ignores its count.
        ShiftType::None | ShiftType::Reserved => (value, false, false),
        ShiftType::LogicalLeftShift => (
            if n == 16 { 0 } else { value << n },
            n != 0 && bit(value, 16 - n),
            false,
        ),
        ShiftType::LogicalRightShift => (
            if n == 16 { 0 } else { value >> n },
            n != 0 && bit(value, n - 1),
            false,
        ),
        ShiftType::ArithmeticLeftShift => {
            let overflow = match n {
                0 => false,
                // Set unless original bits 15 down to 15 - n are all equal.
                1..=15 => {
                    let top = signed >> (15 - n);
                    top != 0 && top != -1
                }
                _ => value != 0,
            };
            (
                if n == 16 { 0 } else { value << n },
                n != 0 && bit(value, 16 - n),
                overflow,
            )
        }
        ShiftType::ArithmeticRightShift => (
            // Every vacated bit is the sign: 0xFFFF or 0x0000 once the count reaches 16.
            (i32::from(signed) >> n) as u16,
            n != 0 && bit(value, n - 1),
            false,
        ),
        // Rotates use the count modulo 16 and never touch the incoming carry.
        ShiftType::RotateLeft => {
            let m = count % 16;
            (
                value.rotate_left(u32::from(m)),
                m != 0 && bit(value, 16 - m),
                false,
            )
        }
        ShiftType::RotateRight => {
            let m = count % 16;
            (
                value.rotate_right(u32::from(m)),
                m != 0 && bit(value, m - 1),
                false,
            )
        }
    };
    (result, Flags::of_result(result, carry, overflow))
}

const SHIFT_TYPES: [ShiftType; 6] = [
    ShiftType::LogicalLeftShift,
    ShiftType::LogicalRightShift,
    ShiftType::ArithmeticLeftShift,
    ShiftType::ArithmeticRightShift,
    ShiftType::RotateLeft,
    ShiftType::RotateRight,
];

#[test]
fn the_shifter_matches_the_manual_for_every_type_and_count() {
    for shift_type in SHIFT_TYPES {
        for value in OPERANDS {
            for count in counts() {
                let (result, sr) = perform_shift(value, shift_type, count);
                let (expected, flags) = model_shift(value, shift_type, count);
                assert_eq!(
                    (result, Flags::from_sr(sr)),
                    (expected, flags),
                    "{shift_type:?} {value:#06x} by {count}"
                );
            }
        }
    }
}

#[test]
fn nul_ignores_its_count_and_clears_carry() {
    for value in OPERANDS {
        for count in counts() {
            let (result, sr) = perform_shift(value, ShiftType::None, count);
            assert_eq!(result, value);
            assert_eq!(Flags::from_sr(sr), Flags::of_result(value, false, false));
        }
    }
}

#[test]
fn only_asl_can_set_overflow_and_a_zero_count_clears_it() {
    for shift_type in SHIFT_TYPES {
        for value in OPERANDS {
            let (_, zero_count) = perform_shift(value, shift_type, 0);
            assert!(!Flags::from_sr(zero_count).v && !Flags::from_sr(zero_count).c);
            for count in 1..=40 {
                let (_, sr) = perform_shift(value, shift_type, count);
                if shift_type != ShiftType::ArithmeticLeftShift {
                    assert!(!Flags::from_sr(sr).v, "{shift_type:?} must not set V");
                }
            }
        }
    }
}

/// Chapter 13, "Flag Computation Formulas".
fn model_alu(op: &AluOp, a: u16, b: u16, carry_in: bool) -> (u16, Flags) {
    let (s1, s2) = (a & 0x8000 != 0, b & 0x8000 != 0);
    let carry = u32::from(carry_in);
    match op {
        AluOp::Add | AluOp::AddWithCarry => {
            let wide = u32::from(a)
                + u32::from(b)
                + if matches!(op, AluOp::AddWithCarry) {
                    carry
                } else {
                    0
                };
            let result = wide as u16;
            let r = result & 0x8000 != 0;
            let overflow = (s1 && s2 && !r) || (!s1 && !s2 && r);
            (result, Flags::of_result(result, wide > 0xffff, overflow))
        }
        AluOp::Subtract | AluOp::SubtractWithCarry => {
            let borrow = if matches!(op, AluOp::SubtractWithCarry) {
                carry
            } else {
                0
            };
            let result = u32::from(a).wrapping_sub(u32::from(b)).wrapping_sub(borrow) as u16;
            let r = result & 0x8000 != 0;
            let c = (!s1 && s2) || (s2 && r) || (r && !s1);
            let overflow = (s1 && !s2 && !r) || (!s1 && s2 && r);
            (result, Flags::of_result(result, c, overflow))
        }
        AluOp::And => (a & b, Flags::of_result(a & b, false, false)),
        AluOp::Or => (a | b, Flags::of_result(a | b, false, false)),
        AluOp::Xor => (a ^ b, Flags::of_result(a ^ b, false, false)),
        // MOV writes the second operand and updates N and Z only.
        AluOp::Load => (b, Flags::of_result(b, false, false)),
    }
}

#[test]
fn alu_flags_follow_the_formulas_in_the_manual() {
    for op in [
        AluOp::Add,
        AluOp::AddWithCarry,
        AluOp::Subtract,
        AluOp::SubtractWithCarry,
        AluOp::And,
        AluOp::Or,
        AluOp::Xor,
        AluOp::Load,
    ] {
        for a in OPERANDS {
            for b in OPERANDS {
                for carry_in in [false, true] {
                    let mut sr = 0;
                    if carry_in {
                        sr |= StatusRegisterFields::Carry as u16;
                    }
                    let mut intermediate = IntermediateRegisters::default();
                    perform_alu_operation(&op, false, a, b, sr, &mut intermediate);
                    let (result, flags) = model_alu(&op, a, b, carry_in);
                    assert_eq!(
                        (
                            intermediate.alu_output,
                            Flags::from_sr(intermediate.alu_status_register)
                        ),
                        (result, flags),
                        "{op:?} {a:#06x}, {b:#06x}, carry in {carry_in}"
                    );
                }
            }
        }
    }
}

#[test]
fn compare_and_test_instructions_compute_flags_but_discard_the_result() {
    for (op, family) in [
        (AluOp::Add, Instruction::CompareNegativeRegister),
        (AluOp::Subtract, Instruction::CompareRegister),
        (
            AluOp::AddWithCarry,
            Instruction::CompareNegativeRegisterWithCarry,
        ),
        (
            AluOp::SubtractWithCarry,
            Instruction::CompareRegisterWithCarry,
        ),
        (AluOp::And, Instruction::TestAndRegister),
        (AluOp::Or, Instruction::TestOrRegister),
        (AluOp::Xor, Instruction::TestXorRegister),
    ] {
        // The carry-in only matters to the with-carry forms, so run every family both ways.
        for carry_in in [false, true] {
            let (a, b) = (0x8001_u16, 0x7fff_u16);
            let initial = Flags {
                c: carry_in,
                ..Flags::from_sr(0)
            };
            let (_, previous_flags, current) = run_register(
                family,
                ShiftType::None,
                ShiftOperand::Immediate,
                0,
                StatusRegisterUpdateSource::Alu,
                ConditionFlags::Always,
                a,
                b,
                initial,
            );
            assert_eq!(previous_flags, initial);
            // The destination register keeps its value; the flags are those of the family's ALU op.
            assert_eq!(
                current.registers.get_at_index(DEST),
                0xdead,
                "{family:?} wrote its result"
            );
            assert_eq!(current.registers.get_at_index(SOURCE_1), a);
            let (_, expected) = model_alu(&op, a, b, carry_in);
            assert_eq!(
                Flags::from_registers(&current.registers),
                expected,
                "{family:?} with carry in {carry_in}"
            );
        }
    }
}

// End to end: the status update source (AF) in all three formats ---------------------------

const DEST: u8 = 1;
const SOURCE_1: u8 = 2;
const SOURCE_2: u8 = 3;
const COUNT: u8 = 4;

#[allow(clippy::too_many_arguments)]
fn run_register(
    op_code: Instruction,
    shift_type: ShiftType,
    shift_operand: ShiftOperand,
    shift_count: u8,
    update_source: StatusRegisterUpdateSource,
    condition_flag: ConditionFlags,
    first: u16,
    second: u16,
    initial: Flags,
) -> (u16, Flags, common::TestCpuState) {
    let instruction = InstructionData::Register(RegisterInstructionData {
        op_code,
        r1: DEST,
        r2: SOURCE_1,
        r3: SOURCE_2,
        shift_operand,
        shift_type,
        shift_count,
        condition_flag,
        additional_flags: update_source as u8,
    });
    run(&instruction, first, second, initial)
}

fn run(
    instruction: &InstructionData,
    first: u16,
    second: u16,
    initial: Flags,
) -> (u16, Flags, common::TestCpuState) {
    let (previous, current) = common::run_instruction(
        instruction,
        |registers: &mut Registers, _: &mut BusPeripheral| {
            // The destination starts at 0xdead, so a result that was written can be told from one
            // that was not (and from the first source).
            registers.set_at_index(DEST, 0xdead);
            registers.set_at_index(SOURCE_1, first);
            registers.set_at_index(SOURCE_2, second);
            registers.set_at_index(COUNT, 0);
            initial.set_in(registers);
        },
        0xFACE_0000,
    );
    (
        previous.registers.get_at_index(DEST),
        Flags::from_registers(&previous.registers),
        current,
    )
}

#[test]
fn register_format_add_takes_flags_from_the_selected_source() {
    let initial_states = [
        Flags::from_sr(0),
        Flags {
            n: true,
            z: true,
            c: true,
            v: true,
        },
        Flags {
            n: true,
            z: false,
            c: true,
            v: false,
        },
        Flags {
            n: false,
            z: true,
            c: false,
            v: true,
        },
    ];
    for initial in initial_states {
        for shift_type in SHIFT_TYPES {
            for (first, second, count) in
                [(0x8001, 0x7fff, 1), (0x00ff, 1, 4), (0xc0de, 0xffff, 15)]
            {
                let (shifted, shifter_flags) = model_shift(first, shift_type, count);
                let (sum, alu_flags) = model_alu(&AluOp::Add, shifted, second, false);
                for (source, expected_flags) in [
                    (StatusRegisterUpdateSource::None, initial),
                    (StatusRegisterUpdateSource::Alu, alu_flags),
                    (StatusRegisterUpdateSource::Shift, shifter_flags),
                ] {
                    let (_, _, current) = run_register(
                        Instruction::AddRegister,
                        shift_type,
                        ShiftOperand::Immediate,
                        u8::try_from(count).unwrap(),
                        source,
                        ConditionFlags::Always,
                        first,
                        second,
                        initial,
                    );
                    let context = format!("{shift_type:?} {first:#06x} by {count}, {source:?}");
                    // The first source is shifted before the ALU operation whatever the source
                    // of the flags, and the result is always written.
                    assert_eq!(current.registers.get_at_index(DEST), sum, "{context}");
                    assert_eq!(
                        Flags::from_registers(&current.registers),
                        expected_flags,
                        "{context}"
                    );
                }
            }
        }
    }
}

#[test]
fn the_reserved_update_source_completes_and_writes_its_result() {
    // AF 11: N, Z, C and V are undefined, so only the result and the other register are checked.
    let (_, _, current) = run_register(
        Instruction::AddRegister,
        ShiftType::LogicalLeftShift,
        ShiftOperand::Immediate,
        1,
        StatusRegisterUpdateSource::Reserved,
        ConditionFlags::Always,
        0x0003,
        0x0010,
        Flags::from_sr(0),
    );
    assert_eq!(current.registers.get_at_index(DEST), 0x0016);
    assert_eq!(current.registers.get_at_index(SOURCE_1), 0x0003);
}

#[test]
fn a_false_condition_changes_no_flag_and_no_register_whatever_the_update_source() {
    let initial = Flags {
        n: true,
        z: false,
        c: true,
        v: false,
    };
    for source in [
        StatusRegisterUpdateSource::None,
        StatusRegisterUpdateSource::Alu,
        StatusRegisterUpdateSource::Shift,
        StatusRegisterUpdateSource::Reserved,
    ] {
        let (before, _, current) = run_register(
            Instruction::AddRegister,
            ShiftType::LogicalLeftShift,
            ShiftOperand::Immediate,
            3,
            source,
            ConditionFlags::Never,
            0x00f0,
            0x0001,
            initial,
        );
        assert_eq!(current.registers.get_at_index(DEST), before, "{source:?}");
        assert_eq!(
            Flags::from_registers(&current.registers),
            initial,
            "{source:?}"
        );
    }
}

#[test]
fn a_register_supplied_shift_count_uses_the_whole_register() {
    for shift_type in SHIFT_TYPES {
        for first in [0x8001_u16, 0x7fff, 0x00f0] {
            for count in [0_u16, 1, 15, 16, 17, 31, 32, 255, 0x0100, 0xffff] {
                let instruction = InstructionData::Register(RegisterInstructionData {
                    op_code: Instruction::AddRegister,
                    r1: DEST,
                    r2: SOURCE_1,
                    r3: SOURCE_2,
                    shift_operand: ShiftOperand::Register,
                    shift_type,
                    // The index of the register that holds the count.
                    shift_count: COUNT,
                    condition_flag: ConditionFlags::Always,
                    additional_flags: StatusRegisterUpdateSource::Shift as u8,
                });
                let (previous, current) = common::run_instruction(
                    &instruction,
                    |registers: &mut Registers, _: &mut BusPeripheral| {
                        registers.set_at_index(SOURCE_1, first);
                        registers.set_at_index(SOURCE_2, 0);
                        registers.set_at_index(COUNT, count);
                    },
                    0xFACE_0000,
                );
                let (expected, flags) = model_shift(first, shift_type, count);
                let context = format!("{shift_type:?} {first:#06x} by register count {count}");
                assert_eq!(current.registers.get_at_index(DEST), expected, "{context}");
                assert_eq!(
                    Flags::from_registers(&current.registers),
                    flags,
                    "{context}"
                );
                // The count register is only read.
                assert_eq!(current.registers.get_at_index(COUNT), count, "{context}");
                assert_eq!(previous.registers.get_at_index(COUNT), count);
            }
        }
    }
}

#[test]
fn short_immediate_format_shifts_the_named_register_then_applies_the_immediate() {
    for shift_type in SHIFT_TYPES {
        for count in [0_u16, 1, 7, 15] {
            for source in [
                StatusRegisterUpdateSource::None,
                StatusRegisterUpdateSource::Alu,
                StatusRegisterUpdateSource::Shift,
            ] {
                let initial = Flags {
                    n: false,
                    z: true,
                    c: true,
                    v: false,
                };
                let value = 0x9a35_u16;
                let instruction = InstructionData::ShortImmediate(ShortImmediateInstructionData {
                    op_code: Instruction::AddShortImmediate,
                    register: SOURCE_1,
                    value: 0x11,
                    shift_operand: ShiftOperand::Immediate,
                    shift_type,
                    shift_count: u8::try_from(count).unwrap(),
                    condition_flag: ConditionFlags::Always,
                    additional_flags: source as u8,
                });
                let (_, _, current) = run(&instruction, value, 0, initial);
                let (shifted, shifter_flags) = model_shift(value, shift_type, count);
                let (sum, alu_flags) = model_alu(&AluOp::Add, shifted, 0x11, false);
                let expected_flags = match source {
                    StatusRegisterUpdateSource::None => initial,
                    StatusRegisterUpdateSource::Alu => alu_flags,
                    _ => shifter_flags,
                };
                let context = format!("{shift_type:?} by {count}, {source:?}");
                // The named register is both the shifted first source and the destination.
                assert_eq!(current.registers.get_at_index(SOURCE_1), sum, "{context}");
                assert_eq!(
                    Flags::from_registers(&current.registers),
                    expected_flags,
                    "{context}"
                );
            }
        }
    }
}

#[test]
fn the_immediate_format_has_no_shifter_so_the_shift_source_clears_every_flag() {
    let initial = Flags {
        n: true,
        z: true,
        c: true,
        v: true,
    };
    for (source, expected) in [
        (StatusRegisterUpdateSource::None, initial),
        (
            StatusRegisterUpdateSource::Alu,
            model_alu(&AluOp::Add, 0x7fff, 1, false).1,
        ),
        (
            StatusRegisterUpdateSource::Shift,
            Flags {
                n: false,
                z: false,
                c: false,
                v: false,
            },
        ),
    ] {
        let instruction = InstructionData::Immediate(ImmediateInstructionData {
            op_code: Instruction::AddImmediate,
            register: SOURCE_1,
            value: 1,
            condition_flag: ConditionFlags::Always,
            additional_flags: source as u8,
        });
        let (_, _, current) = run(&instruction, 0x7fff, 0, initial);
        assert_eq!(current.registers.get_at_index(SOURCE_1), 0x8000);
        assert_eq!(
            Flags::from_registers(&current.registers),
            expected,
            "{source:?}"
        );
        assert_eq!(
            sr_bit_is_set(StatusRegisterFields::Negative, &current.registers),
            expected.n
        );
    }
}
