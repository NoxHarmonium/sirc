//! A held SYNC is one instruction boundary, even across frames. A fresh SYNC at the
//! very same PC is another visit to the breakpoint.

use std::{any::Any, cell::RefCell, collections::HashSet, thread};

use device_cpu::{
    coprocessors::processing_unit::{
        definitions::{ConditionFlags, ImmediateInstructionData, Instruction, InstructionData},
        encoding::encode_instruction,
    },
    new_cpu_peripheral,
    registers::AddressRegisterName,
};
use device_ram::new_ram_device_with_latency;
use peripheral_bus::{
    device::{BusAssertions, Device},
    memory_mapped_device::{MemoryMapped, MemoryMappedDevice},
    new_bus_peripheral,
    timing::{ordinary_instruction_cycles, CARTRIDGE_CYCLES, WORKING_MEMORY_CYCLES},
};
use sirc_vm::{
    debug_adapter::{
        server::create_server_channels,
        types::{BreakpointRef, DebuggerMessage, ResumeCondition, VmMessage, VmPauseReason},
    },
    run_vm_debug, Vm,
};

/// Stop the self-loop after a fixed number of clocks, even if the debugger never pauses.
struct StopAfter(u32);

impl Device for StopAfter {
    fn poll(&mut self, _: BusAssertions, _: bool) -> BusAssertions {
        self.0 -= 1;
        BusAssertions {
            exit_simulation: self.0 == 0,
            // Exercise the frame boundary in the middle of a fetch as well.
            frame_complete: true,
            ..BusAssertions::default()
        }
    }

    fn as_any(&mut self) -> &mut dyn Any {
        self
    }
}

impl MemoryMapped for StopAfter {
    fn read_address(&self, _: u32) -> u16 {
        0
    }

    fn write_address(&mut self, _: u32, _: u16) {}
}

impl MemoryMappedDevice for StopAfter {}

fn stops_in_four_visits(access_cycles: u32) -> Vec<&'static str> {
    // Branch to the current PC. Filtering repeated addresses would miss the next visit.
    let pc = AddressRegisterName::ProgramCounter.to_register_index();
    let branch = InstructionData::Immediate(ImmediateInstructionData {
        op_code: Instruction::LoadEffectiveAddressFromIndirectImmediate,
        register: pc,
        value: 0,
        additional_flags: pc,
        condition_flag: ConditionFlags::Always,
    });
    let mut bus = new_bus_peripheral(Box::new(new_cpu_peripheral()));
    bus.map_region(
        "CODE",
        0,
        true,
        Box::new(new_ram_device_with_latency(access_cycles)),
    );
    bus.load_binary_data_into_segment("CODE", &encode_instruction(&branch));
    let clocks = 4 * ordinary_instruction_cycles(access_cycles);
    bus.map_segment("STOP", 0x00F0_0000, 0xF, true, Box::new(StopAfter(clocks)));
    let vm = Vm {
        bus_peripheral: RefCell::new(bus),
    };

    let channels = create_server_channels();
    let debugger = channels.debugger;
    let adapter = thread::spawn(move || {
        let mut stops = Vec::new();
        for VmMessage::Paused(reason, state) in debugger.rx {
            assert_eq!(state.pc, 0);
            let resume = match reason {
                VmPauseReason::Init => {
                    stops.push("init");
                    ResumeCondition::UntilNextStep
                }
                VmPauseReason::Step => {
                    stops.push("step");
                    let breakpoint = BreakpointRef {
                        breakpoint_id: 1,
                        pc: 0,
                    };
                    debugger
                        .tx
                        .send(DebuggerMessage::UpdateBreakpoints(HashSet::from([
                            breakpoint,
                        ])))
                        .expect("set breakpoint");
                    ResumeCondition::None
                }
                VmPauseReason::Breakpoint(_) => {
                    stops.push("breakpoint");
                    ResumeCondition::None
                }
            };
            debugger
                .tx
                .send(DebuggerMessage::ResumeVm(resume))
                .expect("resume VM");
        }
        stops
    });
    run_vm_debug(&vm, None, channels.vm);
    adapter.join().expect("debugger thread")
}

#[test]
fn stepping_and_continuing_stop_once_per_visit_even_with_fetch_waits() {
    for cycles in [1, WORKING_MEMORY_CYCLES, CARTRIDGE_CYCLES] {
        assert_eq!(
            stops_in_four_visits(cycles),
            ["init", "step", "breakpoint", "breakpoint"],
            "{cycles} clocks per access"
        );
    }
}
