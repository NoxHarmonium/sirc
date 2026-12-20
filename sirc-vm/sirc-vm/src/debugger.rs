use std::{collections::BTreeMap, sync::mpsc::TryRecvError};

use super::debug_adapter::types::{
    DebuggerMessage, ResumeCondition, VmMessage, VmPauseReason, VmState,
};
use super::{utils::cpu_from_bus::cpu_from_bus, DebugState};
use peripheral_bus::BusPeripheral;
use peripheral_cpu::registers::{FullAddressRegisterAccess, ADDRESS_MASK};
use peripheral_cpu::CpuPeripheral;

pub fn handle_debug_message(message: DebuggerMessage, debug_state: &mut DebugState) {
    match message {
        DebuggerMessage::UpdateBreakpoints(breakpoints) => {
            debug_state.breakpoints = breakpoints;
        }
        DebuggerMessage::PauseVm => {
            debug_state.is_stepping = true;
        }
        DebuggerMessage::ResumeVm(condition) => {
            debug_state.paused = false;
            match condition {
                ResumeCondition::UntilNextStep => {
                    debug_state.is_stepping = true;
                }
                ResumeCondition::None => {}
            }
        }
        DebuggerMessage::Disconnect => debug_state.disconnected = true,
    }
}

fn capture_vm_state(cpu: &CpuPeripheral, pc: u32) -> VmState {
    VmState {
        pc,
        // TODO: Expose more CPU state to debugger
        // category=Debugging
        // There is a heap more state than just registers that we could expose to help debug
        variables: BTreeMap::from([
            ("sr".to_string(), format!("0x{:X}", cpu.registers.sr)),
            ("r1".to_string(), format!("0x{:X}", cpu.registers.r1)),
            ("r2".to_string(), format!("0x{:X}", cpu.registers.r2)),
            ("r3".to_string(), format!("0x{:X}", cpu.registers.r3)),
            ("r4".to_string(), format!("0x{:X}", cpu.registers.r4)),
            ("r5".to_string(), format!("0x{:X}", cpu.registers.r5)),
            ("r6".to_string(), format!("0x{:X}", cpu.registers.r6)),
            ("r7".to_string(), format!("0x{:X}", cpu.registers.r7)),
            ("lh".to_string(), format!("0x{:X}", cpu.registers.lh)),
            ("ll".to_string(), format!("0x{:X}", cpu.registers.ll)),
            ("ah".to_string(), format!("0x{:X}", cpu.registers.ah)),
            ("al".to_string(), format!("0x{:X}", cpu.registers.al)),
            ("sh".to_string(), format!("0x{:X}", cpu.registers.sh)),
            ("sl".to_string(), format!("0x{:X}", cpu.registers.sl)),
            ("ph".to_string(), format!("0x{:X}", cpu.registers.ph)),
            ("pl".to_string(), format!("0x{:X}", cpu.registers.pl)),
        ]),
    }
}

/// Stops the VM and tells the debugger why. The devices are caught up to the present first, so
/// whatever the debugger goes on to inspect is as the hardware would be at this cycle. That is done
/// here, when a pause is announced, and not on every instruction boundary the debugger is attached
/// for: most of those do not stop.
fn pause(
    bus_peripheral: &mut BusPeripheral,
    debug_state: &mut DebugState,
    pc: u32,
    reason: VmPauseReason,
) {
    bus_peripheral.catch_up_all();
    let state = capture_vm_state(cpu_from_bus(bus_peripheral), pc);
    debug_state
        .channels
        .tx
        .send(VmMessage::Paused(reason, state))
        .unwrap();
    debug_state.paused = true;
}

pub fn yield_to_debugger(bus_peripheral: &mut BusPeripheral, debug_state: &mut DebugState) {
    // Source mappings and breakpoints use physical word addresses. Raw PH
    // remains visible below so inspecting registers still shows pointer tags.
    let pc = cpu_from_bus(bus_peripheral).registers.get_full_pc_address() & ADDRESS_MASK;

    // Check for pending messages (e.g. update breakpoints)
    loop {
        match debug_state.channels.rx.try_recv() {
            Ok(data) => {
                handle_debug_message(data, debug_state);
            }
            Err(TryRecvError::Empty) => {
                // No more messages
                break;
            }
            Err(TryRecvError::Disconnected) => {
                debug_state.disconnected = true;
                return;
            }
        }
    }

    // Check if any conditions are met
    let breakpoint = debug_state.breakpoints.iter().find(|b| b.pc == pc).cloned();
    if let Some(breakpoint) = breakpoint {
        pause(
            bus_peripheral,
            debug_state,
            pc,
            VmPauseReason::Breakpoint(breakpoint),
        );
    } else if debug_state.should_pause_for_init {
        debug_state.should_pause_for_init = false;
        pause(bus_peripheral, debug_state, pc, VmPauseReason::Init);
    } else if debug_state.is_stepping {
        debug_state.is_stepping = false;
        pause(bus_peripheral, debug_state, pc, VmPauseReason::Step);
    }

    // Block waiting for debug adapter to resume
    while !debug_state.disconnected && debug_state.paused {
        if let Ok(data) = debug_state.channels.rx.recv() {
            handle_debug_message(data, debug_state);
        } else {
            debug_state.disconnected = true;
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::debug_adapter::server::create_server_channels;
    use peripheral_bus::{
        device::{BusAssertions, Cycle, Device},
        memory_mapped_device::{MemoryMapped, MemoryMappedDevice},
        new_bus_peripheral,
    };
    use peripheral_cpu::new_cpu_peripheral;
    use std::{any::Any, cell::RefCell, collections::HashSet, rc::Rc};

    /// A lazy device that notes every time it is told to catch up.
    struct Probe(Rc<RefCell<Vec<Cycle>>>);

    impl Device for Probe {
        fn lazy_polling(&self) -> bool {
            true
        }
        fn poll(&mut self, _: BusAssertions, _: bool) -> BusAssertions {
            BusAssertions::default()
        }
        fn catch_up_to(&mut self, now: Cycle) {
            self.0.borrow_mut().push(now);
        }
        fn next_event_cycle(&self, _: Cycle) -> Option<Cycle> {
            None
        }
        fn as_any(&mut self) -> &mut dyn Any {
            self
        }
    }

    impl MemoryMapped for Probe {
        fn read_address(&self, _: u32) -> u16 {
            0
        }
        fn write_address(&mut self, _: u32, _: u16) {}
    }

    impl MemoryMappedDevice for Probe {}

    #[test]
    fn devices_are_caught_up_when_the_vm_stops_and_not_at_every_instruction_boundary() {
        let catch_ups = Rc::new(RefCell::new(Vec::new()));
        let mut bus = new_bus_peripheral(Box::new(new_cpu_peripheral()));
        bus.map_segment(
            "PROBE",
            0x00F0_0000,
            0xF,
            true,
            Box::new(Probe(Rc::clone(&catch_ups))),
        );

        let channels = create_server_channels();
        let mut debug_state = DebugState {
            channels: channels.vm,
            breakpoints: HashSet::new(),
            disconnected: false,
            paused: false,
            should_pause_for_init: false,
            is_stepping: false,
        };

        // Instruction boundaries that do not stop. Time passes between them.
        for _ in 0..3 {
            for _ in 0..4 {
                let _ = bus.poll_all(BusAssertions::default());
            }
            yield_to_debugger(&mut bus, &mut debug_state);
        }
        assert!(catch_ups.borrow().is_empty());

        // A step stops the VM. A stand-in for the debugger waits for the pause, then resumes.
        let debugger = channels.debugger;
        let debugger_thread = std::thread::spawn(move || {
            let message = debugger.rx.recv().unwrap();
            debugger
                .tx
                .send(DebuggerMessage::ResumeVm(ResumeCondition::None))
                .unwrap();
            message
        });
        debug_state.is_stepping = true;
        yield_to_debugger(&mut bus, &mut debug_state);
        assert_eq!(*catch_ups.borrow(), vec![Cycle(12)]);
        assert!(matches!(
            debugger_thread.join().unwrap(),
            VmMessage::Paused(VmPauseReason::Step, _)
        ));
    }
}
