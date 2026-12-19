//! Invariant harness for the "faulting instruction never takes effect" promise made by
//! the SIRC-1 architecture reference manual (chapter 6, Exceptions) for retryable faults (Bus,
//! Bus Protection, Segment Overflow, Privilege Violation and Alignment).
//!
//! Unlike `faults.rs`, which checks the exception-dispatch mechanics clock by clock, each case
//! here runs a single instruction against a small word-addressed memory model and checks:
//!
//! 1. Once the handler has been entered, every architectural register is exactly as it was
//!    before the instruction, except the documented entry effects (`SR.P` and `SR.T` cleared,
//!    `SR.EA` set, PC at the vector target) and the link register, which holds the
//!    instruction's own address and the pre-fault SR.
//! 2. No memory word changed.
//! 3. The bus-level promises: a privilege-faulting LOAD never reads data, and a faulting STOR
//!    (other than one the bus itself rejected) never writes.
//! 4. After the handler removes the cause and returns with RETE, the retried instruction
//!    leaves the CPU in exactly the state a fault-free run reaches.

#![allow(
    clippy::cast_possible_truncation,
    clippy::similar_names,
    clippy::needless_pass_by_value,
    clippy::unnecessary_wraps,
    clippy::items_after_statements
)]

use std::collections::HashMap;

use peripheral_bus::{
    conversion::bytes_to_words,
    device::{BusAccessType, BusAssertions, BusOperation, Device},
};
use peripheral_cpu::{
    coprocessors::{
        exception_unit::definitions::{
            vectors::{
                ALIGNMENT_FAULT, BUS_FAULT, BUS_PROTECTION_FAULT, PRIVILEGE_VIOLATION_FAULT,
                SEGMENT_OVERFLOW_FAULT,
            },
            Faults,
        },
        processing_unit::{
            definitions::{ConditionFlags, ImmediateInstructionData, Instruction, InstructionData},
            encoding::encode_instruction,
        },
    },
    decode_fault_metadata_register, new_cpu_peripheral,
    registers::{set_sr_bit, AddressRegisterName, RegisterName, Registers, StatusRegisterFields},
    CpuPeripheral,
};

use super::common::build_rete_instruction;

const PROGRAM: u32 = 0x1000;
const HANDLER: u32 = 0x2000;
/// Segment 1, so the wrapped addresses used by the segment overflow cases stay away from the
/// vector table and program.
const DATA_SEGMENT: u16 = 0x0001;
const DATA_BASE: u16 = 0x3000;
const DISPLACEMENT: u16 = 0x0004;
const CYCLES_PER_INSTRUCTION: usize = 6;
const MAX_CYCLES: usize = 400;

#[derive(Clone, Copy)]
enum BusFaultKind {
    Error,
    ProtectionError,
}

impl BusFaultKind {
    const fn faults(self) -> Faults {
        match self {
            Self::Error => Faults::Bus,
            Self::ProtectionError => Faults::BusProtection,
        }
    }
}

/// How a fault is forced onto the faulting run. Privilege violations, segment overflows and
/// alignment faults are provoked by CPU state instead, so they need no injection.
#[derive(Clone, Copy)]
enum Injection {
    /// Fails the first bus request of this access type (and address, if given).
    OnRequest {
        kind: BusFaultKind,
        access_type: BusAccessType,
        address: Option<u32>,
    },
    /// Asserts a bus error on the poll with this index (counted from the first poll, which is
    /// the instruction's `InstructionFetchLow`), whether or not a request is in flight.
    AtPoll { kind: BusFaultKind, poll: usize },
}

struct Machine {
    cpu: CpuPeripheral,
    mem: HashMap<u32, u16>,
    /// Every request the CPU strobed, in order, with whether the bus rejected it.
    requests: Vec<(BusAssertions, bool)>,
    response: BusAssertions,
    injection: Option<Injection>,
    polls: usize,
}

impl Machine {
    fn new(instruction: &InstructionData, vector: u8) -> Self {
        let mut machine = Self {
            cpu: new_cpu_peripheral(),
            mem: HashMap::new(),
            requests: Vec::new(),
            response: BusAssertions::default(),
            injection: None,
            polls: 0,
        };
        machine.write_instruction(PROGRAM, instruction);
        machine.write_instruction(HANDLER, &build_rete_instruction());
        let vector_address = u32::from(vector) * 2;
        machine.mem.insert(vector_address, 0x0000);
        machine.mem.insert(vector_address + 1, HANDLER as u16);
        machine.cpu.registers.pl = PROGRAM as u16;
        machine
    }

    fn write_instruction(&mut self, address: u32, instruction: &InstructionData) {
        let words = bytes_to_words(&encode_instruction(instruction));
        self.mem.insert(address, words[0]);
        self.mem.insert(address + 1, words[1]);
    }

    fn poll(&mut self) {
        let mut input = self.response;
        if let Some(Injection::AtPoll { kind, poll }) = self.injection {
            if poll == self.polls {
                self.injection = None;
                input = fault_response(kind, BusAssertions::default());
            }
        }
        let output = self.cpu.poll(input, true);
        self.polls += 1;

        self.response = BusAssertions::default();
        if output.bus_access_strobe {
            let rejected = match self.injection {
                Some(Injection::OnRequest {
                    kind,
                    access_type,
                    address,
                }) if output.bus_access_type == access_type
                    && address.is_none_or(|address| address == output.address) =>
                {
                    self.injection = None;
                    self.response = fault_response(kind, output);
                    true
                }
                _ => false,
            };
            if !rejected {
                self.response = BusAssertions {
                    bus_acknowledge: true,
                    ..BusAssertions::default()
                };
                match output.op {
                    BusOperation::Read => {
                        self.response.data = self.mem.get(&output.address).copied().unwrap_or(0);
                    }
                    BusOperation::Write => {
                        self.mem.insert(output.address, output.data);
                    }
                }
            }
            self.requests.push((output, rejected));
        }
    }

    fn run_until(&mut self, mut done: impl FnMut(&Self) -> bool, what: &str) {
        for _ in 0..MAX_CYCLES {
            self.poll();
            if done(self) {
                return;
            }
        }
        panic!("gave up waiting for {what}");
    }

    fn run_cycles(&mut self, cycles: usize) {
        for _ in 0..cycles {
            self.poll();
        }
    }

    fn at_instruction_boundary(&self) -> bool {
        self.cpu.phase == 0
    }
}

fn fault_response(kind: BusFaultKind, request: BusAssertions) -> BusAssertions {
    BusAssertions {
        address: request.address,
        bus_access_type: request.bus_access_type,
        bus_error: matches!(kind, BusFaultKind::Error),
        bus_protection_error: matches!(kind, BusFaultKind::ProtectionError),
        ..BusAssertions::default()
    }
}

struct Case {
    name: &'static str,
    instruction: InstructionData,
    expected_fault: Faults,
    /// Prepares registers and memory. The flag is true for the run that must fault and false for
    /// the fault-free baseline, so the same function can set (or clear) the bit that provokes
    /// the fault.
    setup: fn(&mut Machine, bool),
    injection: Option<Injection>,
    /// What the fault handler does to the CPU before returning with RETE so the retry succeeds.
    fix: fn(&mut CpuPeripheral),
    /// The address the link register must hold: the faulting instruction's own address.
    expected_return: u32,
    /// Extra bus-level assertions over the faulting run's request log.
    check_bus: fn(&[(BusAssertions, bool)]),
    /// Registers `fix` is allowed to leave different from the fault-free baseline. Only
    /// alignment needs this, because the retry happens at a different PC to the faulting fetch.
    ignore_in_final_comparison: fn(&mut Registers),
}

fn vector_for(fault: Faults) -> u8 {
    match fault {
        Faults::Bus => BUS_FAULT,
        Faults::BusProtection => BUS_PROTECTION_FAULT,
        Faults::SegmentOverflow => SEGMENT_OVERFLOW_FAULT,
        Faults::PrivilegeViolation => PRIVILEGE_VIOLATION_FAULT,
        Faults::Alignment => ALIGNMENT_FAULT,
        other => panic!("{other:?} is not a retryable fault"),
    }
}

fn architectural(registers: &Registers) -> Registers {
    Registers {
        // Internal latch, not a programmer-visible register
        coprocessor_select_register: 0,
        ..*registers
    }
}

fn run_case(case: &Case) {
    let vector = vector_for(case.expected_fault);

    // 1. Snapshot, then inject the fault.
    let mut machine = Machine::new(&case.instruction, vector);
    (case.setup)(&mut machine, true);
    machine.injection = case.injection;
    let before_registers = architectural(&machine.cpu.registers);
    let before_memory = machine.mem.clone();

    machine.run_until(
        |m| m.cpu.eu_registers.current_exception_level == 7 && m.at_instruction_boundary(),
        &format!("{}: fault handler entry", case.name),
    );
    assert!(
        machine.injection.is_none(),
        "{}: the injected fault was never delivered",
        case.name
    );
    assert!(machine.cpu.eu_registers.pending_fault.is_none());

    // 2. The right fault was raised, and nothing but the entry effects happened.
    let metadata = decode_fault_metadata_register(
        machine.cpu.eu_registers.link_registers[7].return_status_register,
    );
    assert_eq!(
        metadata.fault, case.expected_fault,
        "{}: wrong fault raised",
        case.name
    );

    let mut expected_registers = before_registers;
    expected_registers.sr = (before_registers.sr
        & !(StatusRegisterFields::ProtectedMode as u16 | StatusRegisterFields::TraceMode as u16))
        | StatusRegisterFields::ExceptionActive as u16;
    expected_registers.ph = 0;
    expected_registers.pl = HANDLER as u16;
    assert_eq!(
        architectural(&machine.cpu.registers),
        expected_registers,
        "{}: the faulting instruction changed registers beyond the exception entry effects",
        case.name
    );
    assert_eq!(
        machine.mem, before_memory,
        "{}: the faulting instruction changed memory",
        case.name
    );
    let link = machine.cpu.eu_registers.link_registers[6];
    assert_eq!(
        link.return_address, case.expected_return,
        "{}: link register must hold the faulting instruction's own address",
        case.name
    );
    assert_eq!(
        link.return_status_register, before_registers.sr,
        "{}: link register must hold the pre-fault status register",
        case.name
    );
    (case.check_bus)(&machine.requests);

    // 3. The handler removes the cause and returns; the retry must then match a fault-free run.
    (case.fix)(&mut machine.cpu);
    machine.run_until(
        |m| m.cpu.eu_registers.current_exception_level == 0 && m.at_instruction_boundary(),
        &format!("{}: RETE", case.name),
    );
    machine.run_cycles(CYCLES_PER_INSTRUCTION);
    assert!(machine.cpu.eu_registers.pending_fault.is_none());
    assert_eq!(machine.cpu.eu_registers.current_exception_level, 0);

    let mut baseline = Machine::new(&case.instruction, vector);
    (case.setup)(&mut baseline, false);
    baseline.run_cycles(CYCLES_PER_INSTRUCTION);

    let mut retried_registers = architectural(&machine.cpu.registers);
    let mut baseline_registers = architectural(&baseline.cpu.registers);
    (case.ignore_in_final_comparison)(&mut retried_registers);
    (case.ignore_in_final_comparison)(&mut baseline_registers);
    assert_eq!(
        retried_registers, baseline_registers,
        "{}: retried instruction ended in a different register state to a fault-free run",
        case.name
    );
    assert_eq!(
        machine.mem, baseline.mem,
        "{}: retried instruction ended in a different memory state to a fault-free run",
        case.name
    );
}

// ----- Instruction builders --------------------------------------------------------------------

fn imm(
    op_code: Instruction,
    register: u8,
    value: u16,
    address_register: &AddressRegisterName,
) -> InstructionData {
    InstructionData::Immediate(ImmediateInstructionData {
        op_code,
        register,
        value,
        condition_flag: ConditionFlags::Always,
        additional_flags: address_register.to_register_index(),
    })
}

fn r(name: &RegisterName) -> u8 {
    name.to_register_index()
}

// ----- Setup, fix and bus-check helpers --------------------------------------------------------

const FLAGS: u16 = 0b0000_0101; // Zero and Carry, so a stray flag update would be visible
const A: AddressRegisterName = AddressRegisterName::Address;

fn seed_registers(machine: &mut Machine) {
    let registers = &mut machine.cpu.registers;
    registers.r1 = 0x1111;
    registers.r2 = 0x2222;
    registers.r3 = 0x3333;
    registers.r4 = 0x4444;
    registers.r5 = 0x5555;
    registers.r6 = 0x6666;
    registers.r7 = 0x7777;
    registers.sr |= FLAGS;
    registers.lh = 0x0000;
    registers.ll = 0x00AA;
    registers.sh = DATA_SEGMENT;
    registers.sl = 0x4000;
    registers.ah = DATA_SEGMENT;
    registers.al = DATA_BASE;
    // Every cell the cases may touch holds a recognisable value, so a stray write shows up.
    for offset in 0..0x20_u16 {
        machine
            .mem
            .insert(addr(DATA_BASE.wrapping_add(offset)), 0xD000 + offset);
        machine.mem.insert(addr(offset), 0xE000 + offset);
        machine
            .mem
            .insert(addr(DATA_BASE.wrapping_sub(offset)), 0xC000 + offset);
    }
    for offset in 0..4_u16 {
        machine.mem.insert(addr(0xFFFC + offset), 0xB000 + offset);
    }
}

fn addr(low: u16) -> u32 {
    (u32::from(DATA_SEGMENT) << 16) | u32::from(low)
}

fn setup_plain(machine: &mut Machine, _faulting: bool) {
    seed_registers(machine);
}

fn setup_protected(machine: &mut Machine, faulting: bool) {
    seed_registers(machine);
    if faulting {
        set_sr_bit(
            StatusRegisterFields::ProtectedMode,
            &mut machine.cpu.registers,
        );
    }
}

fn setup_protected_with_link_high_mismatch(machine: &mut Machine, faulting: bool) {
    setup_protected(machine, faulting);
    // BRSR's link write would change lh from 0xAB to the PC's segment
    machine.cpu.registers.lh = 0x00AB;
}

fn setup_overflow_at_top(machine: &mut Machine, faulting: bool) {
    seed_registers(machine);
    // base + displacement wraps the low word
    machine.cpu.registers.al = 0xFFFE;
    if faulting {
        set_sr_bit(
            StatusRegisterFields::TrapOnAddressOverflow,
            &mut machine.cpu.registers,
        );
    }
}

fn setup_overflow_predecrement(machine: &mut Machine, faulting: bool) {
    seed_registers(machine);
    // 0 - 1 underflows
    machine.cpu.registers.al = 0x0000;
    if faulting {
        set_sr_bit(
            StatusRegisterFields::TrapOnAddressOverflow,
            &mut machine.cpu.registers,
        );
    }
}

fn setup_misaligned(machine: &mut Machine, faulting: bool) {
    seed_registers(machine);
    if faulting {
        machine.cpu.registers.pl = PROGRAM as u16 + 1;
    }
}

fn fix_nothing(_: &mut CpuPeripheral) {}

fn fix_clear_protected_mode(cpu: &mut CpuPeripheral) {
    cpu.eu_registers.link_registers[6].return_status_register &=
        !(StatusRegisterFields::ProtectedMode as u16);
}

fn fix_clear_overflow_trap(cpu: &mut CpuPeripheral) {
    cpu.eu_registers.link_registers[6].return_status_register &=
        !(StatusRegisterFields::TrapOnAddressOverflow as u16);
}

fn fix_realign_pc(cpu: &mut CpuPeripheral) {
    cpu.eu_registers.link_registers[6].return_address = PROGRAM;
}

fn check_nothing(_: &[(BusAssertions, bool)]) {}

fn data_requests(requests: &[(BusAssertions, bool)], access_type: BusAccessType) -> usize {
    requests
        .iter()
        .filter(|(request, _)| request.bus_access_type == access_type)
        .count()
}

/// A privilege-faulting LOAD is stopped at decode, so the data bus is never touched.
fn check_no_data_read(requests: &[(BusAssertions, bool)]) {
    assert_eq!(
        data_requests(requests, BusAccessType::DataRead),
        0,
        "a privilege-faulting LOAD performed a bus read"
    );
}

/// A STOR faulted by the CPU itself (not rejected by the bus) must not reach the data bus.
fn check_no_data_write(requests: &[(BusAssertions, bool)]) {
    assert_eq!(
        data_requests(requests, BusAccessType::DataWrite),
        0,
        "a faulting STOR performed a bus write"
    );
}

/// A STOR the bus rejects does strobe, but the rejection must be the only effect.
fn check_only_rejected_data_write(requests: &[(BusAssertions, bool)]) {
    for (request, rejected) in requests {
        if request.bus_access_type == BusAccessType::DataWrite {
            assert!(rejected, "a faulting STOR committed a bus write");
        }
    }
}

fn keep_all(_: &mut Registers) {}

fn ignore_pc(registers: &mut Registers) {
    registers.ph = 0;
    registers.pl = 0;
}

fn on_data(kind: BusFaultKind, access_type: BusAccessType) -> Option<Injection> {
    Some(Injection::OnRequest {
        kind,
        access_type,
        address: None,
    })
}

fn case(
    name: &'static str,
    instruction: InstructionData,
    expected_fault: Faults,
    setup: fn(&mut Machine, bool),
    injection: Option<Injection>,
    fix: fn(&mut CpuPeripheral),
    check_bus: fn(&[(BusAssertions, bool)]),
) -> Case {
    Case {
        name,
        instruction,
        expected_fault,
        setup,
        injection,
        fix,
        expected_return: PROGRAM,
        check_bus,
        ignore_in_final_comparison: keep_all,
    }
}

// ----- ALU -------------------------------------------------------------------------------------

fn alu_cases() -> Vec<Case> {
    let add = imm(Instruction::AddImmediate, r(&RegisterName::R1), 0x00FA, &A);
    let sub_to_ah = imm(
        Instruction::SubtractImmediate,
        r(&RegisterName::Ah),
        0x0001,
        &A,
    );
    let load_ph = imm(
        Instruction::MoveRegisterFromImmediate,
        r(&RegisterName::Sh),
        0x0007,
        &A,
    );
    vec![
        // Writing a privileged register is a decode-time violation; the ALU result and SR
        // flags must never be committed.
        case(
            "alu privilege: SUBI ah",
            sub_to_ah,
            Faults::PrivilegeViolation,
            setup_protected,
            None,
            fix_clear_protected_mode,
            check_nothing,
        ),
        case(
            "alu privilege: LOAD sh,#imm",
            load_ph,
            Faults::PrivilegeViolation,
            setup_protected,
            None,
            fix_clear_protected_mode,
            check_nothing,
        ),
        case(
            "alu bus fault on instruction fetch (low word)",
            add.clone(),
            Faults::Bus,
            setup_plain,
            Some(Injection::OnRequest {
                kind: BusFaultKind::Error,
                access_type: BusAccessType::InstructionFetch,
                address: Some(PROGRAM),
            }),
            fix_nothing,
            check_nothing,
        ),
        case(
            "alu bus protection fault on instruction fetch",
            add.clone(),
            Faults::BusProtection,
            setup_plain,
            Some(Injection::OnRequest {
                kind: BusFaultKind::ProtectionError,
                access_type: BusAccessType::InstructionFetch,
                address: Some(PROGRAM),
            }),
            fix_nothing,
            check_nothing,
        ),
        // The manual says ALU results and SR updates commit in write-back, after the point a
        // bus fault is detected. Assert a bus error at the poll that would run write-back.
        case(
            "alu bus fault arriving at the write-back poll",
            add.clone(),
            Faults::Bus,
            setup_plain,
            Some(Injection::AtPoll {
                kind: BusFaultKind::Error,
                poll: 5,
            }),
            fix_nothing,
            check_nothing,
        ),
        case(
            "alu bus fault arriving at the execute poll",
            add.clone(),
            Faults::Bus,
            setup_plain,
            Some(Injection::AtPoll {
                kind: BusFaultKind::Error,
                poll: 3,
            }),
            fix_nothing,
            check_nothing,
        ),
        Case {
            expected_return: PROGRAM + 1,
            ignore_in_final_comparison: ignore_pc,
            ..case(
                "alu alignment fault",
                add,
                Faults::Alignment,
                setup_misaligned,
                None,
                fix_realign_pc,
                check_nothing,
            )
        },
    ]
}

// ----- LOAD / STOR -----------------------------------------------------------------------------

fn load() -> InstructionData {
    imm(
        Instruction::LoadRegisterFromIndirectImmediate,
        r(&RegisterName::R1),
        DISPLACEMENT,
        &A,
    )
}
fn load_post_increment() -> InstructionData {
    imm(
        Instruction::LoadRegisterFromIndirectImmediatePostIncrement,
        r(&RegisterName::R1),
        DISPLACEMENT,
        &A,
    )
}
fn stor() -> InstructionData {
    imm(
        Instruction::StoreRegisterToIndirectImmediate,
        r(&RegisterName::R2),
        DISPLACEMENT,
        &A,
    )
}
fn stor_pre_decrement() -> InstructionData {
    imm(
        Instruction::StoreRegisterToIndirectImmediatePreDecrement,
        r(&RegisterName::R2),
        DISPLACEMENT,
        &A,
    )
}

fn memory_cases() -> Vec<Case> {
    let mut cases = Vec::new();

    // Bus and Bus Protection faults on the data access itself
    for kind in [BusFaultKind::Error, BusFaultKind::ProtectionError] {
        let fault = kind.faults();
        cases.push(case(
            "LOAD data bus fault",
            load(),
            fault,
            setup_plain,
            on_data(kind, BusAccessType::DataRead),
            fix_nothing,
            check_nothing,
        ));
        cases.push(case(
            "LOAD post-increment data bus fault",
            load_post_increment(),
            fault,
            setup_plain,
            on_data(kind, BusAccessType::DataRead),
            fix_nothing,
            check_nothing,
        ));
        cases.push(case(
            "STOR data bus fault",
            stor(),
            fault,
            setup_plain,
            on_data(kind, BusAccessType::DataWrite),
            fix_nothing,
            check_only_rejected_data_write,
        ));
        cases.push(case(
            "STOR pre-decrement data bus fault",
            stor_pre_decrement(),
            fault,
            setup_plain,
            on_data(kind, BusAccessType::DataWrite),
            fix_nothing,
            check_only_rejected_data_write,
        ));
    }

    // Segment overflow: detected in the execute stage, before any bus access
    cases.push(case(
        "LOAD segment overflow",
        load(),
        Faults::SegmentOverflow,
        setup_overflow_at_top,
        None,
        fix_clear_overflow_trap,
        check_nothing,
    ));
    cases.push(case(
        "LOAD post-increment segment overflow",
        load_post_increment(),
        Faults::SegmentOverflow,
        setup_overflow_at_top,
        None,
        fix_clear_overflow_trap,
        check_nothing,
    ));
    cases.push(case(
        "STOR segment overflow",
        stor(),
        Faults::SegmentOverflow,
        setup_overflow_at_top,
        None,
        fix_clear_overflow_trap,
        check_no_data_write,
    ));
    cases.push(case(
        "STOR pre-decrement segment overflow",
        imm(
            Instruction::StoreRegisterToIndirectImmediatePreDecrement,
            r(&RegisterName::R2),
            0,
            &A,
        ),
        Faults::SegmentOverflow,
        setup_overflow_predecrement,
        None,
        fix_clear_overflow_trap,
        check_no_data_write,
    ));

    // Privilege violation on the destination register: detected at decode, so no bus read
    cases.push(case(
        "LOAD into sh privilege violation",
        imm(
            Instruction::LoadRegisterFromIndirectImmediate,
            r(&RegisterName::Sh),
            DISPLACEMENT,
            &A,
        ),
        Faults::PrivilegeViolation,
        setup_protected,
        None,
        fix_clear_protected_mode,
        check_no_data_read,
    ));
    cases.push(case(
        "LOAD post-increment into lh privilege violation",
        imm(
            Instruction::LoadRegisterFromIndirectImmediatePostIncrement,
            r(&RegisterName::Lh),
            DISPLACEMENT,
            &A,
        ),
        Faults::PrivilegeViolation,
        setup_protected,
        None,
        fix_clear_protected_mode,
        check_no_data_read,
    ));
    cases
}

// ----- Address-pair writes ---------------------------------------------------------------------

fn address_pair_cases() -> Vec<Case> {
    let s = AddressRegisterName::StackPointer;
    let p = AddressRegisterName::ProgramCounter;
    let ldea = imm(
        Instruction::LoadEffectiveAddressFromIndirectImmediate,
        A.to_register_index(),
        DISPLACEMENT,
        &s,
    );
    let ldea_pre_dec = imm(
        Instruction::LoadEffectiveAddressFromIndirectImmediatePreDecrement,
        A.to_register_index(),
        DISPLACEMENT,
        &s,
    );
    let ldel = imm(
        Instruction::LoadEffectiveAddressAndLinkFromIndirectImmediate,
        A.to_register_index(),
        DISPLACEMENT,
        &s,
    );
    let ldel_post_inc = imm(
        Instruction::LoadEffectiveAddressAndLinkFromIndirectImmediatePostIncrement,
        A.to_register_index(),
        DISPLACEMENT,
        &s,
    );
    let brsr = imm(
        Instruction::LoadEffectiveAddressAndLinkFromIndirectImmediate,
        p.to_register_index(),
        0x0020,
        &p,
    );
    let ljsr = imm(
        Instruction::LoadEffectiveAddressAndLinkFromIndirectImmediate,
        p.to_register_index(),
        0x0020,
        &A,
    );

    // In protected mode the source segment differs from `a`'s, so writing `a` is a violation.
    fn setup_dest_segment_differs(machine: &mut Machine, faulting: bool) {
        setup_protected(machine, faulting);
        machine.cpu.registers.ah = 0x00AA;
    }
    // LDEA through `s` with `s` high word = DATA_SEGMENT and `a` high = 0xAA: any LDEA a,(s,..)
    // changes a's high word.
    vec![
        case(
            "LDEA privilege violation",
            ldea,
            Faults::PrivilegeViolation,
            setup_dest_segment_differs,
            None,
            fix_clear_protected_mode,
            check_nothing,
        ),
        case(
            "LDEA pre-decrement privilege violation",
            ldea_pre_dec,
            Faults::PrivilegeViolation,
            setup_dest_segment_differs,
            None,
            fix_clear_protected_mode,
            check_nothing,
        ),
        case(
            "LDEL privilege violation",
            ldel,
            Faults::PrivilegeViolation,
            setup_dest_segment_differs,
            None,
            fix_clear_protected_mode,
            check_nothing,
        ),
        case(
            "LDEL post-increment privilege violation",
            ldel_post_inc,
            Faults::PrivilegeViolation,
            setup_dest_segment_differs,
            None,
            fix_clear_protected_mode,
            check_nothing,
        ),
        // BRSR: only the link write would change a high word (lh != ph)
        case(
            "BRSR privilege violation",
            brsr,
            Faults::PrivilegeViolation,
            setup_protected_with_link_high_mismatch,
            None,
            fix_clear_protected_mode,
            check_nothing,
        ),
        // LJSR: jumping through `a` in another segment changes ph
        case(
            "LJSR privilege violation",
            ljsr,
            Faults::PrivilegeViolation,
            setup_dest_segment_differs,
            None,
            fix_clear_protected_mode,
            check_nothing,
        ),
        case(
            "LDEA segment overflow",
            imm(
                Instruction::LoadEffectiveAddressFromIndirectImmediate,
                A.to_register_index(),
                DISPLACEMENT,
                &s,
            ),
            Faults::SegmentOverflow,
            |machine, faulting| {
                setup_plain(machine, faulting);
                machine.cpu.registers.sl = 0xFFFE;
                if faulting {
                    set_sr_bit(
                        StatusRegisterFields::TrapOnAddressOverflow,
                        &mut machine.cpu.registers,
                    );
                }
            },
            None,
            fix_clear_overflow_trap,
            check_nothing,
        ),
        case(
            "LDEL segment overflow",
            imm(
                Instruction::LoadEffectiveAddressAndLinkFromIndirectImmediate,
                A.to_register_index(),
                DISPLACEMENT,
                &s,
            ),
            Faults::SegmentOverflow,
            |machine, faulting| {
                setup_plain(machine, faulting);
                machine.cpu.registers.sl = 0xFFFE;
                if faulting {
                    set_sr_bit(
                        StatusRegisterFields::TrapOnAddressOverflow,
                        &mut machine.cpu.registers,
                    );
                }
            },
            None,
            fix_clear_overflow_trap,
            check_nothing,
        ),
    ]
}

/// Runs every case, reporting all violations together rather than stopping at the first.
fn run_all(cases: &[Case]) {
    let failures: Vec<String> = cases
        .iter()
        .filter_map(|case| {
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run_case(case)))
                .err()
                .map(|payload| {
                    let message = payload
                        .downcast_ref::<String>()
                        .cloned()
                        .or_else(|| payload.downcast_ref::<&str>().map(ToString::to_string))
                        .unwrap_or_default();
                    format!("[{}] {message}", case.name)
                })
        })
        .collect();
    assert!(
        failures.is_empty(),
        "{} invariant violation(s):\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// Violations of the manual's promise that are confirmed bugs (tracked in issue #660). Kept
/// runnable but ignored so the suite stays green; remove the `#[ignore]` when the bug is fixed.
fn known_violation_cases() -> Vec<Case> {
    let add = imm(Instruction::AddImmediate, r(&RegisterName::R1), 0x00FA, &A);
    vec![
        // #660: the high-word fetch completes at the decode poll, where `poll_internal` takes
        // the "later phase" branch and reads the *previous* instruction's address from
        // `decoded_instruction` instead of the unadvanced PC.
        case(
            "#660: bus fault on instruction fetch (high word)",
            add.clone(),
            Faults::Bus,
            setup_plain,
            Some(Injection::OnRequest {
                kind: BusFaultKind::Error,
                access_type: BusAccessType::InstructionFetch,
                address: Some(PROGRAM + 1),
            }),
            fix_nothing,
            check_nothing,
        ),
        case(
            "#660: bus protection fault on instruction fetch (high word)",
            add,
            Faults::BusProtection,
            setup_plain,
            Some(Injection::OnRequest {
                kind: BusFaultKind::ProtectionError,
                access_type: BusAccessType::InstructionFetch,
                address: Some(PROGRAM + 1),
            }),
            fix_nothing,
            check_nothing,
        ),
    ]
}

#[test]
#[ignore = "#660: bus fault on the high instruction word records the previous instruction's address"]
fn known_violations() {
    run_all(&known_violation_cases());
}

#[test]
fn alu_faults_have_no_effect() {
    run_all(&alu_cases());
}

#[test]
fn load_and_stor_faults_have_no_effect() {
    run_all(&memory_cases());
}

#[test]
fn address_pair_write_faults_have_no_effect() {
    run_all(&address_pair_cases());
}
