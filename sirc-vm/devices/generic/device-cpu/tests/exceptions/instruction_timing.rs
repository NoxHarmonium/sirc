//! One test per row of the instruction timing table (architecture reference, appendix B,
//! table "Instruction Timing"), with and without bus wait states (E1.4).
//!
//! The cycle count of an instruction is the number of clocks from the first request of its own
//! instruction fetch to the first request of the next instruction fetch. DMA and the maths unit
//! have their own cycle-exact tests (`dma/` and `maths.rs`); this file covers every other row
//! and the wait-state formulas in the appendix ("Memory Access").

use peripheral_bus::{
    conversion::bytes_to_words,
    device::{BusAccessType, BusAssertions, BusOperation, Device},
    reset_unit::ResetUnit,
};
use peripheral_cpu::{
    coprocessors::{
        exception_unit::{
            definitions::ExceptionUnitOpCodes, execution::construct_exception_unit_command,
        },
        processing_unit::{
            definitions::{
                ConditionFlags, ImmediateInstructionData, Instruction, InstructionData,
                RegisterInstructionData, ShiftOperand, ShiftType, ShortImmediateInstructionData,
            },
            encoding::encode_instruction,
        },
    },
    new_cpu_peripheral,
    registers::{set_hardware_interrupt_enable, AddressRegisterName, RegisterName},
    CpuPeripheral,
};
use std::collections::BTreeMap;

const START: u16 = 0x0200;
const HANDLER: u16 = 0x3000;
const DATA: u16 = 0x1000;
/// The vector the software-exception tests use. Vectors below 0x60 are privileged to call.
const EXCP_VECTOR: u8 = 0x80;

/// A CPU on a bus that acknowledges every request after `waits` extra clocks.
struct Timed {
    cpu: CpuPeripheral,
    memory: BTreeMap<u32, u16>,
    waits: usize,
    waited: usize,
    pending: Option<BusAssertions>,
    cycles: usize,
    interrupt: u8,
    /// The interrupt lines are driven from this clock on.
    interrupt_from: usize,
    reset_unit: ResetUnit,
}

/// What the CPU asked for at one clock.
struct Clock {
    out: BusAssertions,
    index: usize,
    /// The request is newly presented, not one that is being held while it waits.
    fresh: bool,
}

impl Timed {
    fn new(instruction: &InstructionData, waits: usize) -> Self {
        let mut cpu = new_cpu_peripheral();
        cpu.registers.ph = 0;
        cpu.registers.pl = START;
        cpu.registers.ah = 0;
        cpu.registers.al = DATA;
        let words = bytes_to_words(&encode_instruction(instruction));
        let mut memory = BTreeMap::from([
            (u32::from(START), words[0]),
            (u32::from(START) + 1, words[1]),
        ]);
        // Every vector leads to the handler, so each one can be told from the next instruction.
        for vector in 0..=0xffu32 {
            memory.insert(vector * 2, 0);
            memory.insert(vector * 2 + 1, HANDLER);
        }
        Self {
            cpu,
            memory,
            waits,
            waited: 0,
            pending: None,
            cycles: 0,
            interrupt: 0,
            interrupt_from: 0,
            reset_unit: ResetUnit::new(),
        }
    }

    fn clock(&mut self) -> Clock {
        let mut input = BusAssertions {
            interrupt_assertion: if self.cycles >= self.interrupt_from {
                self.interrupt
            } else {
                0
            },
            ..BusAssertions::default()
        };
        let mut fresh = true;
        if let Some(request) = self.pending {
            if self.waited < self.waits {
                self.waited += 1;
                fresh = false;
            } else {
                self.waited = 0;
                input.bus_acknowledge = true;
                if matches!(request.op, BusOperation::Write) {
                    self.memory.insert(request.address, request.data);
                } else {
                    input.data = self.memory.get(&request.address).copied().unwrap_or(0);
                }
            }
        }
        // The reset unit of the bus: it holds RSTO and keeps the CPU out of the way.
        let out = if self.reset_unit.should_reset(input, &mut self.cpu) {
            self.waited = 0;
            BusAssertions {
                reset_devices_on_bus: true,
                ..BusAssertions::default()
            }
        } else {
            let response = self.cpu.poll(input, true);
            if self.cpu.take_reset_request() {
                self.reset_unit.request_reset(&mut self.cpu);
                BusAssertions {
                    reset_devices_on_bus: true,
                    ..BusAssertions::default()
                }
            } else {
                response
            }
        };
        self.pending = out.bus_access_strobe.then_some(out);
        let index = self.cycles;
        self.cycles += 1;
        Clock { out, index, fresh }
    }

    /// The clock at which the next instruction (or handler) fetch is first requested.
    fn cycles_to_next_fetch(&mut self) -> usize {
        // The first clock requests the fetch of the instruction under test itself.
        let first = self.clock();
        assert!(first.out.instruction_sync && first.out.address == u32::from(START));
        for _ in 0..4000 {
            let clock = self.clock();
            if clock.fresh
                && clock.out.bus_access_strobe
                && clock.out.instruction_sync
                && clock.out.bus_access_type == BusAccessType::InstructionFetch
            {
                return clock.index;
            }
            assert!(
                self.cpu.eu_registers.pending_fault.is_none(),
                "unexpected fault at clock {}",
                clock.index
            );
        }
        panic!("the next instruction was never fetched");
    }
}

fn immediate(
    op_code: Instruction,
    register: u8,
    value: u16,
    condition_flag: ConditionFlags,
    additional_flags: u8,
) -> InstructionData {
    InstructionData::Immediate(ImmediateInstructionData {
        op_code,
        register,
        value,
        condition_flag,
        additional_flags,
    })
}

fn register_form(op_code: Instruction, condition_flag: ConditionFlags) -> InstructionData {
    InstructionData::Register(RegisterInstructionData {
        op_code,
        r1: RegisterName::R1.to_register_index(),
        r2: RegisterName::R2.to_register_index(),
        r3: RegisterName::R3.to_register_index(),
        shift_operand: ShiftOperand::Immediate,
        shift_type: ShiftType::None,
        shift_count: 0,
        condition_flag,
        additional_flags: 0,
    })
}

fn call(command: u16, register_call: bool, condition_flag: ConditionFlags) -> InstructionData {
    if register_call {
        InstructionData::Register(RegisterInstructionData {
            op_code: Instruction::CoprocessorCallRegister,
            r1: 0,
            r2: 0,
            r3: RegisterName::R7.to_register_index(),
            shift_operand: ShiftOperand::Immediate,
            shift_type: ShiftType::None,
            shift_count: 0,
            condition_flag,
            additional_flags: 0,
        })
    } else {
        immediate(
            Instruction::CoprocessorCallImmediate,
            0,
            command,
            condition_flag,
            0,
        )
    }
}

fn eu(op_code: &ExceptionUnitOpCodes, payload: u8) -> u16 {
    construct_exception_unit_command(op_code, payload)
}

fn alu_register() -> InstructionData {
    register_form(Instruction::AddRegister, ConditionFlags::Always)
}
fn alu_immediate() -> InstructionData {
    immediate(
        Instruction::AddImmediate,
        RegisterName::R1.to_register_index(),
        1,
        ConditionFlags::Always,
        0,
    )
}
fn load() -> InstructionData {
    immediate(
        Instruction::LoadRegisterFromIndirectImmediate,
        RegisterName::R1.to_register_index(),
        0,
        ConditionFlags::Always,
        AddressRegisterName::Address.to_register_index(),
    )
}
fn store() -> InstructionData {
    immediate(
        Instruction::StoreRegisterToIndirectImmediate,
        RegisterName::R1.to_register_index(),
        0,
        ConditionFlags::Always,
        AddressRegisterName::Address.to_register_index(),
    )
}
/// `BRAN` is a load-effective-address into the program counter.
fn branch(condition_flag: ConditionFlags) -> InstructionData {
    immediate(
        Instruction::LoadEffectiveAddressFromIndirectImmediate,
        AddressRegisterName::ProgramCounter.to_register_index(),
        0x20,
        condition_flag,
        AddressRegisterName::ProgramCounter.to_register_index(),
    )
}
fn noop() -> InstructionData {
    immediate(Instruction::AddImmediate, 0, 0, ConditionFlags::Always, 0)
}

/// Run `instruction` with `waits` wait states on every access and give its cycle count.
fn cycles(instruction: &InstructionData, waits: usize) -> usize {
    Timed::new(instruction, waits).cycles_to_next_fetch()
}

/// Every row that is 6 cycles with no wait states costs 2w with w wait states on the two
/// instruction fetches, plus w for each data access.
fn assert_row(instruction: &InstructionData, base: usize, accesses: usize, name: &str) {
    for waits in 0..=3 {
        assert_eq!(
            cycles(instruction, waits),
            base + accesses * waits,
            "{name} with {waits} wait states"
        );
    }
}

#[test]
fn alu_instructions_take_six_cycles_and_two_fetch_waits() {
    assert_row(&alu_register(), 6, 2, "ALU (register)");
    assert_row(&alu_immediate(), 6, 2, "ALU (immediate)");
    assert_row(
        &InstructionData::ShortImmediate(ShortImmediateInstructionData {
            op_code: Instruction::AddShortImmediate,
            register: RegisterName::R1.to_register_index(),
            value: 1,
            shift_operand: ShiftOperand::Immediate,
            shift_type: ShiftType::None,
            shift_count: 0,
            condition_flag: ConditionFlags::Always,
            additional_flags: 0,
        }),
        6,
        2,
        "ALU (short immediate)",
    );
}

#[test]
fn a_load_takes_six_cycles_and_adds_three_waits_for_its_three_accesses() {
    assert_row(&load(), 6, 3, "load");
}

#[test]
fn a_store_takes_six_cycles_and_adds_three_waits_for_its_three_accesses() {
    assert_row(&store(), 6, 3, "store");
}

#[test]
fn a_branch_takes_six_cycles_whether_or_not_it_is_taken() {
    let mut taken = Timed::new(&branch(ConditionFlags::Always), 0);
    let cycles_taken = taken.cycles_to_next_fetch();
    assert_eq!(cycles_taken, 6);
    // Taken: the next fetch is from the branch target, not the next instruction.
    assert_eq!(taken.cpu.registers.pl, 0x0220);

    let mut not_taken = Timed::new(&branch(ConditionFlags::Never), 0);
    assert_eq!(not_taken.cycles_to_next_fetch(), 6);
    assert_eq!(not_taken.cpu.registers.pl, 0x0202);

    assert_row(&branch(ConditionFlags::Always), 6, 2, "branch (taken)");
    assert_row(&branch(ConditionFlags::Never), 6, 2, "branch (not taken)");
}

#[test]
fn conditional_instructions_take_six_cycles_executed_or_not() {
    for (condition, executes) in [
        (ConditionFlags::Always, true),
        (ConditionFlags::Never, false),
    ] {
        let mut m = Timed::new(
            &immediate(
                Instruction::AddImmediate,
                RegisterName::R1.to_register_index(),
                5,
                condition,
                0,
            ),
            0,
        );
        assert_eq!(m.cycles_to_next_fetch(), 6);
        assert_eq!(m.cpu.registers.r1, if executes { 5 } else { 0 });
    }
    // A skipped load or store still takes its full six cycles, and skips its data access.
    for instruction in [load(), store()] {
        let skipped = match instruction {
            InstructionData::Immediate(data) => {
                InstructionData::Immediate(ImmediateInstructionData {
                    condition_flag: ConditionFlags::Never,
                    ..data
                })
            }
            _ => unreachable!(),
        };
        assert_row(&skipped, 6, 2, "skipped load or store");
    }
}

#[test]
fn noop_takes_six_cycles() {
    assert_row(&noop(), 6, 2, "NOOP");
}

#[test]
fn coprocessor_calls_take_twelve_cycles_with_a_dispatch_slot_and_six_without() {
    // ETFR r7, #0 is a call to the exception unit that changes nothing else.
    let command = eu(&ExceptionUnitOpCodes::TransferFromRegister, 0x20);
    for register_call in [false, true] {
        let build = || {
            let mut m = Timed::new(&call(command, register_call, ConditionFlags::Always), 0);
            m.cpu.registers.r7 = command;
            m
        };
        assert_eq!(build().cycles_to_next_fetch(), 12, "COPI/COPR dispatch");
        // The wait-state formula: the dispatch slot makes no bus access of its own.
        for waits in 1..=3 {
            let mut m = Timed::new(&call(command, register_call, ConditionFlags::Always), waits);
            m.cpu.registers.r7 = command;
            assert_eq!(m.cycles_to_next_fetch(), 12 + 2 * waits);
        }
        // A false condition skips the dispatch slot; coprocessor 0 has none.
        for (instruction, name) in [
            (
                call(command, register_call, ConditionFlags::Never),
                "condition false",
            ),
            (
                call(0x0123, register_call, ConditionFlags::Always),
                "coprocessor 0",
            ),
        ] {
            for waits in 0..=3 {
                let mut m = Timed::new(&instruction, waits);
                m.cpu.registers.r7 = 0x0123;
                assert_eq!(m.cycles_to_next_fetch(), 6 + 2 * waits, "{name}");
            }
        }
    }
}

#[test]
fn exception_unit_meta_instructions_take_twelve_cycles() {
    let supervisor_commands = [
        (
            "ETFR",
            eu(&ExceptionUnitOpCodes::TransferFromRegister, 0x30),
        ),
        ("ETTR", eu(&ExceptionUnitOpCodes::TransferToRegister, 0x30)),
    ];
    for (name, command) in supervisor_commands {
        for waits in 0..=3 {
            let mut m = Timed::new(&call(command, false, ConditionFlags::Always), waits);
            assert_eq!(m.cycles_to_next_fetch(), 12 + 2 * waits, "{name}");
        }
    }
    // RETE restores the state saved by the exception that is being left.
    for waits in 0..=3 {
        let mut m = Timed::new(
            &call(
                eu(&ExceptionUnitOpCodes::ReturnFromException, 0),
                false,
                ConditionFlags::Always,
            ),
            waits,
        );
        m.cpu.eu_registers.link_registers[0].return_address = u32::from(HANDLER);
        assert_eq!(m.cycles_to_next_fetch(), 12 + 2 * waits, "RETE");
    }
}

#[test]
fn an_accepted_excp_takes_twelve_cycles_and_adds_four_waits() {
    let excp = call(
        eu(&ExceptionUnitOpCodes::SoftwareException, EXCP_VECTOR),
        false,
        ConditionFlags::Always,
    );
    for waits in 0..=3 {
        let mut m = Timed::new(&excp, waits);
        assert_eq!(m.cycles_to_next_fetch(), 12 + 4 * waits, "EXCP");
        // The next fetch is the handler's first instruction.
        assert_eq!(m.cpu.registers.pl, HANDLER);
    }
    // A false condition takes the normal six cycles.
    let skipped = call(
        eu(&ExceptionUnitOpCodes::SoftwareException, EXCP_VECTOR),
        false,
        ConditionFlags::Never,
    );
    assert_row(&skipped, 6, 2, "EXCP, condition false");
}

#[test]
fn rset_takes_eighteen_cycles_and_adds_four_waits() {
    let rset = call(
        eu(&ExceptionUnitOpCodes::Reset, 0),
        false,
        ConditionFlags::Always,
    );
    for waits in 0..=3 {
        let mut m = Timed::new(&rset, waits);
        assert_eq!(m.cycles_to_next_fetch(), 18 + 4 * waits, "RSET");
    }
}

#[test]
fn wait_with_an_interrupt_already_pending_takes_twelve_plus_six_cycles() {
    let wait = call(
        eu(&ExceptionUnitOpCodes::WaitForException, 0),
        false,
        ConditionFlags::Always,
    );
    // Two instruction fetches (the WAIT) and two vector fetches each take w extra clocks.
    for waits in 0..=3 {
        let mut m = Timed::new(&wait, waits);
        set_hardware_interrupt_enable(&mut m.cpu.registers, 0b1111);
        m.interrupt = 0b0001;
        // Pending before the WAIT's own dispatch slot begins, but not before the WAIT is fetched.
        m.interrupt_from = 3;
        assert_eq!(
            m.cycles_to_next_fetch(),
            18 + 4 * waits,
            "WAIT with {waits} wait states"
        );
        assert_eq!(m.cpu.registers.pl, HANDLER);
    }
}

#[test]
fn wait_idles_until_an_interrupt_arrives_and_then_dispatches_it() {
    let wait = call(
        eu(&ExceptionUnitOpCodes::WaitForException, 0),
        false,
        ConditionFlags::Always,
    );
    'waits: for waits in 0..=3 {
        let mut m = Timed::new(&wait, waits);
        set_hardware_interrupt_enable(&mut m.cpu.registers, 0b1111);
        let mut fetches = 0;
        for _ in 0..120 {
            let clock = m.clock();
            if clock.fresh && clock.out.bus_access_type == BusAccessType::InstructionFetch {
                fetches += 1;
            }
        }
        // Only the two fetches of the WAIT itself: nothing else is fetched while it idles.
        assert_eq!(fetches, 2);
        m.interrupt = 0b0001;
        let raised = m.cycles;
        for _ in 0..40 {
            let clock = m.clock();
            if clock.fresh
                && clock.out.bus_access_type == BusAccessType::InstructionFetch
                && clock.out.address == u32::from(HANDLER)
            {
                // The interrupt is taken at the next slot boundary, then its dispatch takes 6 cycles.
                assert!(
                    (6..=12 + 4 * waits).contains(&(clock.index - raised)),
                    "handler fetched {} clocks after the interrupt with {waits} wait states",
                    clock.index - raised
                );
                continue 'waits;
            }
        }
        panic!("the interrupt was never dispatched");
    }
}
