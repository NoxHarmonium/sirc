use std::cell::RefCell;

use device_debug::new_debug_device;
use device_ram::new_ram_device_standard;
use peripheral_bus::{
    device::{BusAccessType, BusAssertions},
    new_bus_peripheral,
};
use peripheral_cpu::{
    coprocessors::processing_unit::{
        definitions::{ConditionFlags, ImmediateInstructionData, Instruction, InstructionData},
        encoding::encode_instruction,
    },
    new_cpu_peripheral,
    registers::{AddressRegisterName, RegisterName},
};
use sirc_vm::{next_trace_path, run_vm_traced, TraceDetail, Vm};

#[test]
fn protected_mode_store_reaches_debug_exit_through_the_bus() {
    let instruction = InstructionData::Immediate(ImmediateInstructionData {
        op_code: Instruction::StoreRegisterToIndirectImmediate,
        register: RegisterName::R1.to_register_index(),
        value: 7,
        condition_flag: ConditionFlags::Always,
        additional_flags: AddressRegisterName::Address.to_register_index(),
    });
    let mut cpu = new_cpu_peripheral();
    cpu.registers.sr = 0x0100; // Protected-mode MMIO is allowed by this device mapping.
    cpu.registers.ah = 0xB;
    cpu.registers.al = 0;
    cpu.registers.r1 = 1;
    let mut bus = new_bus_peripheral(Box::new(cpu));
    bus.map_segment(
        "PROGRAM",
        0,
        0xFFFF,
        false,
        Box::new(new_ram_device_standard()),
    );
    bus.load_binary_data_into_segment("PROGRAM", &encode_instruction(&instruction));
    bus.map_segment(
        "DEBUG",
        0x000B_0000,
        0xF,
        true,
        Box::new(new_debug_device()),
    );
    let mut response = BusAssertions::default();
    for _ in 0..24 {
        response = bus.poll_all(response);
        assert!(!response.bus_error);
        assert!(!response.bus_protection_error);
        if response.exit_simulation {
            assert!(response.bus_acknowledge);
            assert_eq!(response.address, 0x000B_0007);
            assert_eq!(response.bus_access_type, BusAccessType::DataWrite);
            return;
        }
    }
    panic!("debug exit store did not terminate within the bounded instruction run");
}

fn vm_that_stores_to_the_debug_exit_register(force_eager: bool) -> Vm {
    let instruction = InstructionData::Immediate(ImmediateInstructionData {
        op_code: Instruction::StoreRegisterToIndirectImmediate,
        register: RegisterName::R1.to_register_index(),
        value: 7,
        condition_flag: ConditionFlags::Always,
        additional_flags: AddressRegisterName::Address.to_register_index(),
    });
    let mut cpu = new_cpu_peripheral();
    cpu.registers.sr = 0x0100;
    cpu.registers.ah = 0xB;
    cpu.registers.al = 0;
    cpu.registers.r1 = 1;
    let mut bus = new_bus_peripheral(Box::new(cpu));
    bus.set_force_eager(force_eager);
    bus.map_segment(
        "PROGRAM",
        0,
        0xFFFF,
        false,
        Box::new(new_ram_device_standard()),
    );
    bus.load_binary_data_into_segment("PROGRAM", &encode_instruction(&instruction));
    bus.map_segment(
        "DEBUG",
        0x000B_0000,
        0xF,
        true,
        Box::new(new_debug_device()),
    );
    Vm {
        bus_peripheral: RefCell::new(bus),
        vsync_frequency: 60f64,
    }
}

fn trace_of(force_eager: bool, detail: TraceDetail, dir: &std::path::Path) -> String {
    let path = dir.join(format!("{force_eager}-{detail:?}.trace"));
    run_vm_traced(
        &vm_that_stores_to_the_debug_exit_register(force_eager),
        None,
        &path,
        detail,
    );
    std::fs::read_to_string(path).unwrap()
}

#[test]
fn a_full_trace_has_one_line_per_clock_and_does_not_depend_on_the_polling_mode() {
    let dir = tempfile::tempdir().unwrap();
    let eager = trace_of(true, TraceDetail::Full, dir.path());
    let lazy = trace_of(false, TraceDetail::Full, dir.path());
    assert_eq!(eager, lazy);

    let lines: Vec<&str> = eager.lines().collect();
    assert!(lines.len() > 1, "the program takes more than one clock");
    // Lines are numbered from 1 and the run stops on the clock that requests the exit.
    assert!(lines[0].starts_with("1 "));
    assert!(lines.last().unwrap().contains("exit_simulation: true"));
    assert!(lines
        .iter()
        .take(lines.len() - 1)
        .all(|line| line.contains("exit_simulation: false")));
}

#[test]
fn a_hash_trace_has_the_same_clocks_and_changes_when_the_bus_changes() {
    let dir = tempfile::tempdir().unwrap();
    let full = trace_of(false, TraceDetail::Full, dir.path());
    let hashed = trace_of(false, TraceDetail::Hash, dir.path());
    assert_eq!(full.lines().count(), hashed.lines().count());
    for (index, line) in hashed.lines().enumerate() {
        let (cycle, hash) = line.split_once(' ').unwrap();
        assert_eq!(cycle, (index + 1).to_string());
        assert_eq!(hash.len(), 16);
    }
    // Different bus states hash differently, so a trace is not just a constant.
    let distinct: std::collections::HashSet<&str> = hashed
        .lines()
        .map(|l| l.split_once(' ').unwrap().1)
        .collect();
    assert!(distinct.len() > 3);
}

#[test]
fn each_vm_start_gets_its_own_numbered_trace_file() {
    let dir = tempfile::tempdir().unwrap();
    // The directory does not have to exist yet.
    let traces = dir.path().join("traces");
    for expected in ["001.trace", "002.trace", "003.trace"] {
        let path = next_trace_path(&traces);
        assert_eq!(path.file_name().unwrap(), expected);
        std::fs::write(path, "").unwrap();
    }
}
