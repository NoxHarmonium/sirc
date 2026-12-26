//! The memory and control-flow chapters of the architecture reference, checked statement by
//! statement against expectations written from the manual text (E1.12).
//!
//! Chapter 14 (memory access): the effective address, the four forms of `LOAD` and `STOR`, the
//! auto-update of the low word only, the unshifted offset register, the shift on the stored value,
//! flag preservation and the `LOAD` into `SR` and `PL` cases. Chapter 15 (control flow): `LDEA`
//! and `LDEL`, the branch meta-instructions (the displacement is from the instruction's own
//! address and wraps within the segment), the link value, and `RETS`.
//!
//! The expected values here are worked out from the manual's formulas and share no code with the
//! simulator, so a rule that stops being true fails here and not only in a test written to agree
//! with the code. (The older `store_test` computes its expected stored word with the simulator's
//! own shifter.)

#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss
)]

use peripheral_bus::BusPeripheral;
use peripheral_cpu::{
    coprocessors::processing_unit::definitions::{
        ConditionFlags, ImmediateInstructionData, Instruction, InstructionData,
        RegisterInstructionData, ShiftOperand, ShiftType,
    },
    registers::{AddressRegisterIndexing, RegisterIndexing, Registers},
};

use crate::instructions::common::{self, TestCpuState};

const PROGRAM: u32 = 0xFACE_0000;
/// The segment the data accesses go to (the test machine's scratch memory is segment 0xFA).
const DATA_SEGMENT: u16 = 0x00FA;
const DATA_BASE: u32 = 0x00FA_0000;
const ALL_FLAGS: u16 = 0x000F;

// Address-register pairs, as the AF field and the register field name them.
const L: u8 = 0;
const A: u8 = 1;
const S: u8 = 2;
const P: u8 = 3;

// General registers the tests use.
const R_DEST: u8 = 1;
const R_OFFSET: u8 = 2;
const R_COUNT: u8 = 3;

// Harness ---------------------------------------------------------------------------------

/// What a test sets before the instruction runs.
#[derive(Clone, Copy)]
struct Setup {
    /// The low word of each address pair (the high words are in `high`).
    low: [u16; 3],
    /// The high word of each pair. The same segment for all three unless a test is about
    /// which segment an address calculation carries over.
    high: [u16; 3],
    offset: u16,
    count: u16,
    source: u16,
}

impl Default for Setup {
    fn default() -> Self {
        Self {
            low: [0x0100, 0x0200, 0x0300],
            high: [DATA_SEGMENT; 3],
            offset: 0,
            count: 0,
            source: 0x1234,
        }
    }
}

fn immediate(
    op: Instruction,
    register: u8,
    value: u16,
    cond: ConditionFlags,
    af: u8,
) -> InstructionData {
    InstructionData::Immediate(ImmediateInstructionData {
        op_code: op,
        register,
        value,
        condition_flag: cond,
        additional_flags: af,
    })
}

#[allow(clippy::too_many_arguments)]
fn register_form(
    op: Instruction,
    r1: u8,
    r2: u8,
    r3: u8,
    shift: (ShiftOperand, ShiftType, u8),
    cond: ConditionFlags,
    af: u8,
) -> InstructionData {
    InstructionData::Register(RegisterInstructionData {
        op_code: op,
        r1,
        r2,
        r3,
        shift_operand: shift.0,
        shift_type: shift.1,
        shift_count: shift.2,
        condition_flag: cond,
        additional_flags: af,
    })
}

/// Three different segments, so that a calculation that keeps the wrong pair's segment is noticed.
const DISTINCT_SEGMENTS: [u16; 3] = [0x0011, 0x0022, 0x0033];

const NO_SHIFT: (ShiftOperand, ShiftType, u8) = (ShiftOperand::Immediate, ShiftType::None, 0);

/// Runs one instruction. Memory words 0x0000 to 0xFFFF of the data segment hold their own
/// address xor 0xA5A5, so a read of the wrong word is noticed.
fn run(instruction: &InstructionData, setup: Setup) -> (TestCpuState, TestCpuState) {
    common::run_instruction(
        instruction,
        move |registers: &mut Registers, bus: &mut BusPeripheral| {
            for ((pair, low), high) in [L, A, S].into_iter().zip(setup.low).zip(setup.high) {
                registers
                    .set_address_register_at_index(pair, (u32::from(high) << 16) | u32::from(low));
            }
            registers.set_at_index(R_OFFSET, setup.offset);
            registers.set_at_index(R_COUNT, setup.count);
            registers.set_at_index(4, setup.source);
            registers.set_at_index(R_DEST, 0xDEAD);
            registers.sr = ALL_FLAGS;
            for word in 0..=0xFFFF_u32 {
                if is_seeded(word as u16) {
                    bus.write_address(DATA_BASE + word, seed(word as u16));
                }
            }
        },
        PROGRAM,
    )
}

fn memory_word(state: &TestCpuState, offset: u16) -> u16 {
    let at = usize::from(offset) * 2;
    u16::from_be_bytes([state.memory_dump[at], state.memory_dump[at + 1]])
}

/// What the harness puts in an address the harness filled.
fn seed(offset: u16) -> u16 {
    offset ^ 0xA5A5
}

/// The words near the address registers' low words, and either end of the segment.
fn is_seeded(offset: u16) -> bool {
    [0x0000_u16, 0x0100, 0x0200, 0x0300]
        .iter()
        .any(|base| offset.wrapping_sub(base.wrapping_sub(0x10)) < 0x20)
        || offset >= 0xFFF0
}

/// What a load of `offset` returns: the seed, or the zero of memory nobody wrote.
fn expected_read(offset: u16) -> u16 {
    if is_seeded(offset) {
        seed(offset)
    } else {
        0
    }
}

fn pair_low(registers: &Registers, pair: u8) -> u16 {
    registers.get_address_register_at_index(pair) as u16
}

fn pair_high(registers: &Registers, pair: u8) -> u16 {
    (registers.get_address_register_at_index(pair) >> 16) as u16
}

/// The program counter after an instruction at `PROGRAM` that did not jump.
const NEXT_PC: u16 = 2;

// LOAD -------------------------------------------------------------------------------------

// Addresses chosen so each lands on a word the harness seeded: the address registers' low words
// are 0x0100, 0x0200 and 0x0300, so a displacement of up to 7 lands on a seeded word.
const DISPLACEMENTS: [i16; 5] = [0, 1, 4, 7, -1];

#[test]
fn load_reads_the_word_at_the_address_register_plus_the_displacement() {
    for pair in [L, A, S] {
        for disp in DISPLACEMENTS {
            // Immediate form.
            let load = immediate(
                Instruction::LoadRegisterFromIndirectImmediate,
                R_DEST,
                disp as u16,
                ConditionFlags::Always,
                pair,
            );
            let setup = Setup::default();
            let (_, after) = run(&load, setup);
            let ea = setup.low[usize::from(pair)].wrapping_add(disp as u16);
            // The harness only seeded some words; a read elsewhere gives the stub's zero.
            let expected = expected_read(ea);
            assert_eq!(
                after.registers.get_at_index(R_DEST),
                expected,
                "imm {pair} {disp}"
            );
            // The address register is untouched by a non-update form.
            assert_eq!(
                pair_low(&after.registers, pair),
                setup.low[usize::from(pair)]
            );
            assert_eq!(after.registers.pl, NEXT_PC);
        }
    }
}

#[test]
fn load_register_offset_adds_the_unshifted_offset_register() {
    for pair in [L, A, S] {
        for offset in [0_u16, 1, 5, 0xFFFF] {
            let load = register_form(
                Instruction::LoadRegisterFromIndirectRegister,
                R_DEST,
                0,
                R_OFFSET,
                NO_SHIFT,
                ConditionFlags::Always,
                pair,
            );
            let setup = Setup {
                offset,
                ..Setup::default()
            };
            let (_, after) = run(&load, setup);
            let ea = setup.low[usize::from(pair)].wrapping_add(offset);
            let expected = expected_read(ea);
            assert_eq!(
                after.registers.get_at_index(R_DEST),
                expected,
                "{pair} +{offset:#x}"
            );
            // The offset register is read, not changed.
            assert_eq!(after.registers.get_at_index(R_OFFSET), offset);
        }
    }
}

#[test]
fn load_post_increment_uses_the_old_address_then_adds_one_to_the_low_word_only() {
    for pair in [L, A, S] {
        for (low, disp) in [(0x0100_u16, 0_u16), (0x0100, 3), (0x0000, 0), (0x00FF, 0)] {
            let mut setup = Setup::default();
            setup.low[usize::from(pair)] = low;
            for (op, register_form_used) in [
                (
                    Instruction::LoadRegisterFromIndirectImmediatePostIncrement,
                    false,
                ),
                (
                    Instruction::LoadRegisterFromIndirectRegisterPostIncrement,
                    true,
                ),
            ] {
                let load = if register_form_used {
                    setup.offset = disp;
                    register_form(
                        op,
                        R_DEST,
                        0,
                        R_OFFSET,
                        NO_SHIFT,
                        ConditionFlags::Always,
                        pair,
                    )
                } else {
                    immediate(op, R_DEST, disp, ConditionFlags::Always, pair)
                };
                let (_, after) = run(&load, setup);
                let ea = low.wrapping_add(disp);
                let expected = expected_read(ea);
                assert_eq!(
                    after.registers.get_at_index(R_DEST),
                    expected,
                    "{pair} {low:#x}"
                );
                assert_eq!(pair_low(&after.registers, pair), low.wrapping_add(1));
                // Only the low word is updated: the segment stays.
                assert_eq!(pair_high(&after.registers, pair), DATA_SEGMENT);
            }
        }
    }
}

#[test]
fn memory_instructions_preserve_the_flags_and_other_registers() {
    let setup = Setup::default();
    let forms = [
        immediate(
            Instruction::LoadRegisterFromIndirectImmediate,
            R_DEST,
            0,
            ConditionFlags::Always,
            A,
        ),
        immediate(
            Instruction::LoadRegisterFromIndirectImmediatePostIncrement,
            R_DEST,
            0,
            ConditionFlags::Always,
            A,
        ),
        immediate(
            Instruction::StoreRegisterToIndirectImmediate,
            4,
            0,
            ConditionFlags::Always,
            A,
        ),
        immediate(
            Instruction::StoreRegisterToIndirectImmediatePreDecrement,
            4,
            0,
            ConditionFlags::Always,
            A,
        ),
    ];
    for form in forms {
        let (before, after) = run(&form, setup);
        assert_eq!(after.registers.sr, before.registers.sr, "{form:?}");
        assert_eq!(after.registers.sr & ALL_FLAGS, ALL_FLAGS);
        for register in [R_OFFSET, R_COUNT, 4, 5, 6, 7] {
            assert_eq!(
                after.registers.get_at_index(register),
                before.registers.get_at_index(register),
                "{form:?} r{register}"
            );
        }
    }
}

#[test]
fn a_load_into_sr_replaces_the_flags_with_the_loaded_value() {
    // SR is register index 7. The harness seeded word 0x0100 + 4 with 0x0104 ^ 0xA5A5 = 0xA4A1.
    let load = immediate(
        Instruction::LoadRegisterFromIndirectImmediate,
        7,
        4,
        ConditionFlags::Always,
        A,
    );
    let mut setup = Setup::default();
    setup.low[usize::from(A)] = 0x0100;
    let (_, after) = run(&load, setup);
    // Supervisor mode: every bit but SR.E is written, and the flags are those of the value.
    assert_eq!(after.registers.sr & 0x000F, seed(0x0104) & 0x000F);
    assert_eq!(after.registers.sr & 0x00F0, seed(0x0104) & 0x00F0);
}

#[test]
fn a_load_into_pl_is_a_jump_within_the_segment() {
    // The loaded value replaces the advanced program counter; the segment is unchanged.
    let load = immediate(
        Instruction::LoadRegisterFromIndirectImmediate,
        15,
        2,
        ConditionFlags::Always,
        A,
    );
    let mut setup = Setup::default();
    setup.low[usize::from(A)] = 0x0100;
    let (_, after) = run(&load, setup);
    assert_eq!(after.registers.pl, seed(0x0102));
    assert_eq!(after.registers.ph, 0xFACE);
}

// STOR -------------------------------------------------------------------------------------

#[test]
fn stor_writes_the_register_at_the_address_register_plus_the_displacement() {
    for pair in [L, A, S] {
        for disp in DISPLACEMENTS {
            let setup = Setup::default();
            let store = immediate(
                Instruction::StoreRegisterToIndirectImmediate,
                4,
                disp as u16,
                ConditionFlags::Always,
                pair,
            );
            let (_, after) = run(&store, setup);
            let ea = setup.low[usize::from(pair)].wrapping_add(disp as u16);
            assert_eq!(memory_word(&after, ea), setup.source, "{pair} {disp}");
            assert_eq!(
                pair_low(&after.registers, pair),
                setup.low[usize::from(pair)]
            );
            assert_eq!(after.registers.get_at_index(4), setup.source);
        }
    }
}

#[test]
fn stor_pre_decrement_stores_below_the_old_address_and_writes_the_low_word_back() {
    for pair in [L, A, S] {
        for low in [0x0100_u16, 0x0001, 0x0000] {
            // Immediate displacement: the address is (low - 1) + disp.
            let mut setup = Setup::default();
            setup.low[usize::from(pair)] = low;
            for disp in [0_u16, 1, 2] {
                let store = immediate(
                    Instruction::StoreRegisterToIndirectImmediatePreDecrement,
                    4,
                    disp,
                    ConditionFlags::Always,
                    pair,
                );
                let (_, after) = run(&store, setup);
                let ea = low.wrapping_sub(1).wrapping_add(disp);
                assert_eq!(
                    memory_word(&after, ea),
                    setup.source,
                    "{pair} {low:#x} +{disp}"
                );
                assert_eq!(pair_low(&after.registers, pair), low.wrapping_sub(1));
                assert_eq!(pair_high(&after.registers, pair), DATA_SEGMENT);
            }
            // Register offset.
            setup.offset = 3;
            let store = register_form(
                Instruction::StoreRegisterToIndirectRegisterPreDecrement,
                0,
                4,
                R_OFFSET,
                NO_SHIFT,
                ConditionFlags::Always,
                pair,
            );
            let (_, after) = run(&store, setup);
            let ea = low.wrapping_sub(1).wrapping_add(3);
            assert_eq!(memory_word(&after, ea), setup.source);
            assert_eq!(pair_low(&after.registers, pair), low.wrapping_sub(1));
        }
    }
}

/// The value the manual's shift rules give for a 16-bit operand and a count.
fn shifted(value: u16, shift: ShiftType, count: u16) -> u16 {
    let wide = u32::from(value);
    let signed = i32::from(value as i16);
    match shift {
        ShiftType::None => value,
        // ASL stores the same word as LSL.
        ShiftType::LogicalLeftShift | ShiftType::ArithmeticLeftShift => {
            if count >= 16 {
                0
            } else {
                (wide << count) as u16
            }
        }
        ShiftType::LogicalRightShift => {
            if count >= 16 {
                0
            } else {
                (wide >> count) as u16
            }
        }
        ShiftType::ArithmeticRightShift => (signed >> count.min(15)) as u16,
        ShiftType::RotateLeft => value.rotate_left(u32::from(count % 16)),
        ShiftType::RotateRight => value.rotate_right(u32::from(count % 16)),
        ShiftType::Reserved => unreachable!("not a documented shift"),
    }
}

const SHIFTS: [ShiftType; 7] = [
    ShiftType::None,
    ShiftType::LogicalLeftShift,
    ShiftType::LogicalRightShift,
    ShiftType::ArithmeticLeftShift,
    ShiftType::ArithmeticRightShift,
    ShiftType::RotateLeft,
    ShiftType::RotateRight,
];

#[test]
fn a_store_shifts_the_value_stored_and_not_the_register_or_the_flags() {
    for (op, pre_decrement) in [
        (Instruction::StoreRegisterToIndirectRegister, false),
        (
            Instruction::StoreRegisterToIndirectRegisterPreDecrement,
            true,
        ),
    ] {
        for shift in SHIFTS {
            for source in [0x1234_u16, 0x8001] {
                for count in [0_u16, 1, 2, 7, 8, 15] {
                    let setup = Setup {
                        source,
                        offset: 2,
                        ..Setup::default()
                    };
                    let store = register_form(
                        op,
                        0,
                        4,
                        R_OFFSET,
                        (ShiftOperand::Immediate, shift, count as u8),
                        ConditionFlags::Always,
                        A,
                    );
                    let (before, after) = run(&store, setup);
                    let low = setup.low[usize::from(A)];
                    let ea = if pre_decrement {
                        low.wrapping_sub(1)
                    } else {
                        low
                    }
                    .wrapping_add(2);
                    assert_eq!(
                        memory_word(&after, ea),
                        shifted(source, shift, count),
                        "{shift:?} {source:#06x} by {count}"
                    );
                    assert_eq!(after.registers.get_at_index(4), source, "source unchanged");
                    assert_eq!(after.registers.sr, before.registers.sr, "flags unchanged");
                }
            }
        }
    }
}

#[test]
fn a_store_takes_a_register_shift_count_in_full() {
    // 16 and over shifts every bit out of a logical or arithmetic shift, 0x0100 included, and a
    // rotate is taken modulo 16. (A count truncated to 8 bits would leave 0x0100 as no shift.)
    for shift in SHIFTS {
        for count in [0_u16, 1, 15, 16, 17, 31, 32, 255, 0x0100, 0x0101, 0xFFFF] {
            let setup = Setup {
                source: 0x8421,
                offset: 2,
                count,
                ..Setup::default()
            };
            let store = register_form(
                Instruction::StoreRegisterToIndirectRegister,
                0,
                4,
                R_OFFSET,
                (ShiftOperand::Register, shift, R_COUNT),
                ConditionFlags::Always,
                A,
            );
            let (_, after) = run(&store, setup);
            let ea = setup.low[usize::from(A)] + 2;
            assert_eq!(
                memory_word(&after, ea),
                shifted(0x8421, shift, count),
                "{shift:?} by register count {count:#06x}"
            );
        }
    }
}

// Conditions -------------------------------------------------------------------------------

#[test]
fn a_false_condition_does_nothing_but_advance_the_program_counter() {
    let setup = Setup {
        offset: 1,
        ..Setup::default()
    };
    let false_condition = ConditionFlags::Never;
    let forms = [
        immediate(
            Instruction::LoadRegisterFromIndirectImmediate,
            R_DEST,
            1,
            false_condition,
            A,
        ),
        immediate(
            Instruction::LoadRegisterFromIndirectImmediatePostIncrement,
            R_DEST,
            1,
            false_condition,
            A,
        ),
        register_form(
            Instruction::LoadRegisterFromIndirectRegisterPostIncrement,
            R_DEST,
            0,
            R_OFFSET,
            NO_SHIFT,
            false_condition,
            A,
        ),
        immediate(
            Instruction::StoreRegisterToIndirectImmediate,
            4,
            1,
            false_condition,
            A,
        ),
        immediate(
            Instruction::StoreRegisterToIndirectImmediatePreDecrement,
            4,
            1,
            false_condition,
            A,
        ),
        register_form(
            Instruction::StoreRegisterToIndirectRegisterPreDecrement,
            0,
            4,
            R_OFFSET,
            NO_SHIFT,
            false_condition,
            A,
        ),
        immediate(
            Instruction::LoadEffectiveAddressFromIndirectImmediate,
            S,
            4,
            false_condition,
            A,
        ),
        immediate(
            Instruction::LoadEffectiveAddressFromIndirectImmediatePreDecrement,
            S,
            4,
            false_condition,
            A,
        ),
        immediate(
            Instruction::LoadEffectiveAddressAndLinkFromIndirectImmediate,
            S,
            4,
            false_condition,
            A,
        ),
        immediate(
            Instruction::LoadEffectiveAddressAndLinkFromIndirectImmediatePostIncrement,
            S,
            4,
            false_condition,
            A,
        ),
    ];
    for form in forms {
        let (before, after) = run(&form, setup);
        let mut expected = before.registers;
        expected.pl = NEXT_PC;
        assert_eq!(after.registers, expected, "{form:?} changed a register");
        assert_eq!(
            after.memory_dump, before.memory_dump,
            "{form:?} changed memory"
        );
    }
}

// LDEA and LDEL ----------------------------------------------------------------------------

#[test]
fn ldea_writes_the_source_segment_and_the_low_word_plus_the_displacement_to_the_destination() {
    for src in [L, A, S] {
        for dest in [L, A, S] {
            if src == dest {
                continue;
            }
            for disp in [0_u16, 4, 0xFFFC, 0x7FFF, 0x8000] {
                let setup = Setup {
                    high: DISTINCT_SEGMENTS,
                    ..Setup::default()
                };
                let ldea = immediate(
                    Instruction::LoadEffectiveAddressFromIndirectImmediate,
                    dest,
                    disp,
                    ConditionFlags::Always,
                    src,
                );
                let (before, after) = run(&ldea, setup);
                assert_eq!(
                    pair_high(&after.registers, dest),
                    pair_high(&before.registers, src)
                );
                assert_eq!(
                    pair_low(&after.registers, dest),
                    setup.low[usize::from(src)].wrapping_add(disp)
                );
                assert_eq!(pair_low(&after.registers, src), setup.low[usize::from(src)]);
                assert_eq!(after.registers.sr, before.registers.sr);
                assert_eq!(after.memory_dump, before.memory_dump, "no data access");
            }
        }
    }
}

#[test]
fn ldea_register_offset_uses_the_unshifted_register() {
    let setup = Setup {
        offset: 0x0030,
        high: DISTINCT_SEGMENTS,
        ..Setup::default()
    };
    let ldea = register_form(
        Instruction::LoadEffectiveAddressFromIndirectRegister,
        S,
        0,
        R_OFFSET,
        NO_SHIFT,
        ConditionFlags::Always,
        A,
    );
    let (_, after) = run(&ldea, setup);
    assert_eq!(pair_low(&after.registers, S), 0x0200 + 0x0030);
    assert_eq!(
        pair_high(&after.registers, S),
        DISTINCT_SEGMENTS[usize::from(A)]
    );
}

#[test]
fn ldea_pre_decrement_decrements_the_source_before_adding_the_displacement() {
    for disp in [0_u16, 4, 0xFFFF] {
        let setup = Setup {
            high: DISTINCT_SEGMENTS,
            ..Setup::default()
        };
        let ldea = immediate(
            Instruction::LoadEffectiveAddressFromIndirectImmediatePreDecrement,
            S,
            disp,
            ConditionFlags::Always,
            A,
        );
        let (_, after) = run(&ldea, setup);
        let decremented = 0x0200_u16 - 1;
        assert_eq!(
            pair_low(&after.registers, A),
            decremented,
            "source written back"
        );
        assert_eq!(
            pair_low(&after.registers, S),
            decremented.wrapping_add(disp)
        );
        assert_eq!(
            pair_high(&after.registers, S),
            DISTINCT_SEGMENTS[usize::from(A)]
        );
    }
    // Register form, from a source low word of 0 (the decrement wraps).
    let mut setup = Setup {
        offset: 5,
        high: DISTINCT_SEGMENTS,
        ..Setup::default()
    };
    setup.low[usize::from(A)] = 0;
    let ldea = register_form(
        Instruction::LoadEffectiveAddressFromIndirectRegisterPreDecrement,
        S,
        0,
        R_OFFSET,
        NO_SHIFT,
        ConditionFlags::Always,
        A,
    );
    let (_, after) = run(&ldea, setup);
    assert_eq!(pair_low(&after.registers, A), 0xFFFF);
    assert_eq!(pair_low(&after.registers, S), 4);
    assert_eq!(
        pair_high(&after.registers, S),
        DISTINCT_SEGMENTS[usize::from(A)]
    );
}

#[test]
fn ldel_saves_the_next_instruction_address_in_l_and_computes_from_the_source() {
    for dest in [A, S] {
        let src = if dest == A { S } else { A };
        let setup = Setup {
            high: DISTINCT_SEGMENTS,
            ..Setup::default()
        };
        let ldel = immediate(
            Instruction::LoadEffectiveAddressAndLinkFromIndirectImmediate,
            dest,
            6,
            ConditionFlags::Always,
            src,
        );
        let (_, after) = run(&ldel, setup);
        assert_eq!(
            pair_high(&after.registers, L),
            0xFACE,
            "link segment is the program's"
        );
        assert_eq!(
            pair_low(&after.registers, L),
            NEXT_PC,
            "link is the next instruction"
        );
        assert_eq!(
            pair_low(&after.registers, dest),
            setup.low[usize::from(src)] + 6
        );
        assert_eq!(
            pair_high(&after.registers, dest),
            DISTINCT_SEGMENTS[usize::from(src)]
        );
    }
}

#[test]
fn ldel_post_increment_computes_from_the_original_source_then_increments_it() {
    for (op, register_form_used) in [
        (
            Instruction::LoadEffectiveAddressAndLinkFromIndirectImmediatePostIncrement,
            false,
        ),
        (
            Instruction::LoadEffectiveAddressAndLinkFromIndirectRegisterPostIncrement,
            true,
        ),
    ] {
        let setup = Setup {
            offset: 6,
            high: DISTINCT_SEGMENTS,
            ..Setup::default()
        };
        let ldel = if register_form_used {
            register_form(op, S, 0, R_OFFSET, NO_SHIFT, ConditionFlags::Always, A)
        } else {
            immediate(op, S, 6, ConditionFlags::Always, A)
        };
        let (_, after) = run(&ldel, setup);
        assert_eq!(
            pair_low(&after.registers, S),
            0x0200 + 6,
            "from the original A"
        );
        assert_eq!(pair_low(&after.registers, A), 0x0201, "A incremented");
        assert_eq!(
            pair_high(&after.registers, S),
            DISTINCT_SEGMENTS[usize::from(A)]
        );
        assert_eq!(pair_low(&after.registers, L), NEXT_PC);
    }
}

// The branch meta-instructions -------------------------------------------------------------

/// `BRAN #disp` is `LDEA p, (#disp, p)`.
fn bran(disp: u16, cond: ConditionFlags) -> InstructionData {
    immediate(
        Instruction::LoadEffectiveAddressFromIndirectImmediate,
        P,
        disp,
        cond,
        P,
    )
}

#[test]
fn a_branch_is_relative_to_its_own_address_and_wraps_within_the_segment() {
    // Run at 0xFACE_0000: BRAN #0 is a branch to itself, #2 falls through.
    for (disp, expected_pl) in [
        (0_u16, 0x0000_u16),
        (2, 0x0002),
        (0x0010, 0x0010),
        (0x7FFF, 0x7FFF),
        (0x8000, 0x8000),
        (0xFFFE, 0xFFFE), // -2: wraps below the segment start to its end
    ] {
        let (_, after) = run(&bran(disp, ConditionFlags::Always), Setup::default());
        assert_eq!(after.registers.pl, expected_pl, "BRAN #{disp:#06x}");
        assert_eq!(
            after.registers.ph, 0xFACE,
            "a branch never changes the segment"
        );
        assert_eq!(after.registers.sr, ALL_FLAGS, "flags preserved");
    }
}

#[test]
fn a_branch_from_the_middle_of_a_segment_reaches_both_ends_of_the_displacement_range() {
    let start = 0x4000_u32;
    for (disp, expected) in [
        (0x7FFF_u16, 0x4000_u16.wrapping_add(0x7FFF)),
        (0x8000, 0x4000_u16.wrapping_add(0x8000)),
        (0xFFF0, 0x3FF0),
    ] {
        let (_, after) = common::run_instruction(
            &bran(disp, ConditionFlags::Always),
            |_: &mut Registers, _: &mut BusPeripheral| {},
            0xFACE_0000 + start,
        );
        assert_eq!(
            after.registers.pl, expected,
            "BRAN #{disp:#06x} from {start:#06x}"
        );
    }
}

#[test]
fn a_false_branch_falls_through_to_the_next_instruction() {
    let (_, after) = run(&bran(0x0100, ConditionFlags::Never), Setup::default());
    assert_eq!(after.registers.pl, NEXT_PC);
}

#[test]
fn brsr_saves_the_address_after_itself_and_rets_returns_to_it() {
    // BRSR #8 is LDEL p, (#8, p).
    let brsr = immediate(
        Instruction::LoadEffectiveAddressAndLinkFromIndirectImmediate,
        P,
        8,
        ConditionFlags::Always,
        P,
    );
    let (_, after) = run(&brsr, Setup::default());
    assert_eq!(after.registers.pl, 8);
    assert_eq!(pair_low(&after.registers, L), NEXT_PC);
    assert_eq!(pair_high(&after.registers, L), 0xFACE);

    // RETS is LDEA p, (#0, l).
    let rets = immediate(
        Instruction::LoadEffectiveAddressFromIndirectImmediate,
        P,
        0,
        ConditionFlags::Always,
        L,
    );
    let setup = Setup::default();
    let (_, after) = run(&rets, setup);
    assert_eq!(after.registers.pl, setup.low[usize::from(L)]);
    assert_eq!(
        after.registers.ph, DATA_SEGMENT,
        "the link register supplies the segment"
    );
}

#[test]
fn a_false_brsr_neither_branches_nor_links() {
    let brsr = immediate(
        Instruction::LoadEffectiveAddressAndLinkFromIndirectImmediate,
        P,
        8,
        ConditionFlags::Never,
        P,
    );
    let (before, after) = run(&brsr, Setup::default());
    assert_eq!(after.registers.pl, NEXT_PC);
    assert_eq!(after.registers.ll, before.registers.ll);
    assert_eq!(after.registers.lh, before.registers.lh);
}

// Chapter 7: the bit positions of the three formats ------------------------------------------

use peripheral_cpu::coprocessors::processing_unit::{
    definitions::ShortImmediateInstructionData,
    encoding::{decode_instruction, encode_instruction},
};

/// The word a format has when each field is placed at the bits the manual gives it.
fn word(instruction: &InstructionData) -> u32 {
    u32::from_be_bytes(encode_instruction(instruction))
}

#[test]
fn the_opcodes_are_those_the_manual_gives_the_memory_and_control_flow_instructions() {
    for (op, code) in [
        (Instruction::StoreRegisterToIndirectImmediate, 0x10_u8),
        (Instruction::StoreRegisterToIndirectRegister, 0x11),
        (
            Instruction::StoreRegisterToIndirectImmediatePreDecrement,
            0x12,
        ),
        (
            Instruction::StoreRegisterToIndirectRegisterPreDecrement,
            0x13,
        ),
        (Instruction::LoadRegisterFromIndirectImmediate, 0x14),
        (Instruction::LoadRegisterFromIndirectRegister, 0x15),
        (
            Instruction::LoadRegisterFromIndirectImmediatePostIncrement,
            0x16,
        ),
        (
            Instruction::LoadRegisterFromIndirectRegisterPostIncrement,
            0x17,
        ),
        (Instruction::LoadEffectiveAddressFromIndirectImmediate, 0x18),
        (Instruction::LoadEffectiveAddressFromIndirectRegister, 0x19),
        (
            Instruction::LoadEffectiveAddressFromIndirectImmediatePreDecrement,
            0x1A,
        ),
        (
            Instruction::LoadEffectiveAddressFromIndirectRegisterPreDecrement,
            0x1B,
        ),
        (
            Instruction::LoadEffectiveAddressAndLinkFromIndirectImmediate,
            0x1C,
        ),
        (
            Instruction::LoadEffectiveAddressAndLinkFromIndirectRegister,
            0x1D,
        ),
        (
            Instruction::LoadEffectiveAddressAndLinkFromIndirectImmediatePostIncrement,
            0x1E,
        ),
        (
            Instruction::LoadEffectiveAddressAndLinkFromIndirectRegisterPostIncrement,
            0x1F,
        ),
    ] {
        assert_eq!(op as u8, code, "{op:?}");
    }
}

#[test]
fn the_immediate_format_puts_each_field_at_the_bits_the_manual_gives() {
    // Opcode 31-26, register 25-22, immediate 21-6, AF 5-4, condition 3-0.
    let instruction = immediate(
        Instruction::LoadRegisterFromIndirectImmediate,
        0b1010,
        0xBEEF,
        ConditionFlags::GreaterOrEqual,
        0b10,
    );
    let expected = (0x14_u32 << 26) | (0b1010 << 22) | (0xBEEF << 6) | (0b10 << 4) | 0xB;
    assert_eq!(word(&instruction), expected);
    assert_eq!(
        decode_instruction(encode_instruction(&instruction)),
        instruction
    );
}

#[test]
fn the_short_immediate_format_puts_each_field_at_the_bits_the_manual_gives() {
    // Opcode 31-26, register 25-22, immediate 21-14, SO 13, ST 12-10, SA 9-6, AF 5-4, cond 3-0.
    let instruction = InstructionData::ShortImmediate(ShortImmediateInstructionData {
        op_code: Instruction::AddShortImmediate,
        register: 0b0101,
        value: 0xA7,
        shift_operand: ShiftOperand::Register,
        shift_type: ShiftType::RotateLeft,
        shift_count: 0b1001,
        condition_flag: ConditionFlags::NegativeSet,
        additional_flags: 0b01,
    });
    let opcode = Instruction::AddShortImmediate as u32;
    let expected = (opcode << 26)
        | (0b0101 << 22)
        | (0xA7 << 14)
        | (1 << 13)
        | (0b101 << 10)
        | (0b1001 << 6)
        | (0b01 << 4)
        | 0x5;
    assert_eq!(word(&instruction), expected);
    assert_eq!(
        decode_instruction(encode_instruction(&instruction)),
        instruction
    );
}

#[test]
fn the_register_format_puts_each_field_at_the_bits_the_manual_gives() {
    // Opcode 31-26, R1 25-22, R2 21-18, R3 17-14, SO 13, ST 12-10, SA 9-6, AF 5-4, cond 3-0.
    let instruction = register_form(
        Instruction::StoreRegisterToIndirectRegister,
        0,
        0b0110,
        0b1001,
        (
            ShiftOperand::Immediate,
            ShiftType::ArithmeticRightShift,
            0b0111,
        ),
        ConditionFlags::NotEqual,
        0b11,
    );
    let expected = (0x11_u32 << 26)
        | (0b0110 << 18)
        | (0b1001 << 14)
        | (0b100 << 10)
        | (0b0111 << 6)
        | (0b11 << 4)
        | 0x2;
    assert_eq!(word(&instruction), expected);
    assert_eq!(
        decode_instruction(encode_instruction(&instruction)),
        instruction
    );
}

#[test]
fn ldea_and_ldel_name_their_destination_pair_in_bits_23_to_22() {
    for pair in 0..4_u32 {
        let instruction = immediate(
            Instruction::LoadEffectiveAddressFromIndirectImmediate,
            pair as u8,
            0,
            ConditionFlags::Always,
            L,
        );
        // Bits 25-24 are written as zero.
        assert_eq!(word(&instruction) >> 22 & 0xF, pair);
    }
}
