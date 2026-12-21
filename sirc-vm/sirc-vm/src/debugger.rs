use std::{
    collections::BTreeMap,
    sync::mpsc::{RecvTimeoutError, TryRecvError},
    time::{Duration, Instant},
};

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

/// How often a paused VM looks after the host (a window, say) while it waits for the debugger. A
/// window that is not looked after for a few tenths of a second is reported as not responding.
const HOST_SERVICE_INTERVAL: Duration = Duration::from_millis(16);

/// Lets the debugger look at the VM if it is at a breakpoint or a step, and waits while it is stopped.
///
/// Returns true if the host asked for the simulation to end while it was waiting (a window was
/// closed), when the caller should stop.
#[must_use]
pub fn yield_to_debugger(bus_peripheral: &mut BusPeripheral, debug_state: &mut DebugState) -> bool {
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
                return false;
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
    // No clocks run while paused, so the devices are not polled: the host is looked after on a
    // schedule of its own, and not only when the debugger is quiet. The deadline does not move when a
    // message arrives, so a debugger that sends often cannot starve the window.
    let mut next_service = Instant::now() + HOST_SERVICE_INTERVAL;
    while !debug_state.disconnected && debug_state.paused {
        let wait = next_service.saturating_duration_since(Instant::now());
        match debug_state.channels.rx.recv_timeout(wait) {
            Ok(data) => handle_debug_message(data, debug_state),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => {
                debug_state.disconnected = true;
                return false;
            }
        }
        if Instant::now() >= next_service {
            if bus_peripheral.service_host() {
                return true;
            }
            next_service = Instant::now() + HOST_SERVICE_INTERVAL;
        }
    }
    false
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
            assert!(!yield_to_debugger(&mut bus, &mut debug_state));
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
        assert!(!yield_to_debugger(&mut bus, &mut debug_state));
        assert_eq!(*catch_ups.borrow(), vec![Cycle(12)]);
        assert!(matches!(
            debugger_thread.join().unwrap(),
            VmMessage::Paused(VmPauseReason::Step, _)
        ));
    }

    /// A device with a host connection: counts how often it is looked after, and asks to quit once it
    /// has been looked after `quit_after` times (never, if `None`).
    struct Window {
        serviced: Rc<RefCell<u32>>,
        quit_after: Option<u32>,
    }

    impl Device for Window {
        fn poll(&mut self, _: BusAssertions, _: bool) -> BusAssertions {
            BusAssertions::default()
        }
        fn service_host(&mut self) -> bool {
            *self.serviced.borrow_mut() += 1;
            self.quit_after
                .is_some_and(|after| *self.serviced.borrow() >= after)
        }
        fn as_any(&mut self) -> &mut dyn Any {
            self
        }
    }

    impl MemoryMapped for Window {
        fn read_address(&self, _: u32) -> u16 {
            0
        }
        fn write_address(&mut self, _: u32, _: u16) {}
    }

    impl MemoryMappedDevice for Window {}

    #[test]
    fn a_paused_vm_looks_after_the_host_and_stops_when_the_host_asks() {
        let serviced = Rc::new(RefCell::new(0));
        let other = Rc::new(RefCell::new(0));
        let mut bus = new_bus_peripheral(Box::new(new_cpu_peripheral()));
        bus.map_segment(
            "WINDOW",
            0x00F0_0000,
            0xF,
            true,
            Box::new(Window {
                serviced: Rc::clone(&serviced),
                quit_after: Some(3),
            }),
        );
        // Another device with a host connection: every one is looked after, not only the first
        // to ask to stop.
        bus.map_segment(
            "OTHER",
            0x00F1_0000,
            0xF,
            true,
            Box::new(Window {
                serviced: Rc::clone(&other),
                quit_after: None,
            }),
        );

        let channels = create_server_channels();
        let mut debug_state = DebugState {
            channels: channels.vm,
            breakpoints: HashSet::new(),
            disconnected: false,
            paused: false,
            should_pause_for_init: false,
            is_stepping: true,
        };
        // The debugger stays connected and says nothing, as a person reading a register does.
        let _debugger = channels.debugger;

        assert!(
            yield_to_debugger(&mut bus, &mut debug_state),
            "the VM should stop when the host asks"
        );
        assert_eq!(*serviced.borrow(), 3, "looked after until it asked");
        assert_eq!(*other.borrow(), 3, "the other device is looked after too");
    }

    #[test]
    fn a_chatty_debugger_cannot_starve_the_host() {
        let serviced = Rc::new(RefCell::new(0));
        let mut bus = new_bus_peripheral(Box::new(new_cpu_peripheral()));
        bus.map_segment(
            "WINDOW",
            0x00F0_0000,
            0xF,
            true,
            Box::new(Window {
                serviced: Rc::clone(&serviced),
                quit_after: None,
            }),
        );
        let channels = create_server_channels();
        let mut debug_state = DebugState {
            channels: channels.vm,
            breakpoints: HashSet::new(),
            disconnected: false,
            paused: false,
            should_pause_for_init: false,
            is_stepping: true,
        };
        // A message every 4 ms, which is more often than the host is looked after, for 100 ms.
        let debugger = channels.debugger;
        let debugger_thread = std::thread::spawn(move || {
            let _paused = debugger.rx.recv().unwrap();
            for _ in 0..25 {
                std::thread::sleep(std::time::Duration::from_millis(4));
                debugger
                    .tx
                    .send(DebuggerMessage::UpdateBreakpoints(HashSet::new()))
                    .unwrap();
            }
            debugger
                .tx
                .send(DebuggerMessage::ResumeVm(ResumeCondition::None))
                .unwrap();
        });
        assert!(!yield_to_debugger(&mut bus, &mut debug_state));
        debugger_thread.join().unwrap();
        assert!(
            *serviced.borrow() >= 2,
            "100 ms of debugger traffic looked after the host {} times",
            serviced.borrow()
        );
    }

    #[test]
    fn a_paused_vm_that_the_host_does_not_ask_to_stop_waits_for_the_debugger() {
        let serviced = Rc::new(RefCell::new(0));
        let mut bus = new_bus_peripheral(Box::new(new_cpu_peripheral()));
        bus.map_segment(
            "WINDOW",
            0x00F0_0000,
            0xF,
            true,
            Box::new(Window {
                serviced: Rc::clone(&serviced),
                quit_after: None,
            }),
        );
        let channels = create_server_channels();
        let mut debug_state = DebugState {
            channels: channels.vm,
            breakpoints: HashSet::new(),
            disconnected: false,
            paused: false,
            should_pause_for_init: false,
            is_stepping: true,
        };
        // Resume after the VM has been looked after a few times: the debugger answers late.
        let debugger = channels.debugger;
        let debugger_thread = std::thread::spawn(move || {
            let _paused = debugger.rx.recv().unwrap();
            std::thread::sleep(std::time::Duration::from_millis(100));
            debugger
                .tx
                .send(DebuggerMessage::ResumeVm(ResumeCondition::None))
                .unwrap();
        });
        assert!(!yield_to_debugger(&mut bus, &mut debug_state));
        debugger_thread.join().unwrap();
        assert!(
            *serviced.borrow() >= 2,
            "a pause of 100 ms looked after the host only {} times",
            serviced.borrow()
        );
    }
}
