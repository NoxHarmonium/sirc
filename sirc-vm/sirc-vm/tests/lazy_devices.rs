//! The real devices that have been made lazy must be indistinguishable from polling them every
//! clock. The bus is run twice with the same random script, once with every device forced onto the
//! eager path, and the merged bus state is compared on every cycle. This is the same check as
//! `peripheral-bus/tests/lazy_equivalence_test.rs`, with the shipped devices in place of a model.

use std::any::Any;

use device_debug::new_debug_device;
use device_ram::{new_ram_device_standard, new_ram_device_with_latency};
use peripheral_bus::{
    device::{BusAccessType, BusAssertions, BusOperation, Device},
    new_bus_peripheral, BusPeripheral,
};
use quickcheck_macros::quickcheck;

// The low 16 bits of the address are the offset inside the device, as for every device.
const FAST_RAM: u32 = 0x0010_0000;
const SLOW_RAM: u32 = 0x0020_0000;
const DEBUG: u32 = 0x0030_0000;
const ELSEWHERE: u32 = 0x0040_0000;

/// Plays back one `BusAssertions` per poll.
struct ScriptedMaster {
    script: Vec<BusAssertions>,
    next: usize,
}

impl Device for ScriptedMaster {
    fn poll(&mut self, _: BusAssertions, _: bool) -> BusAssertions {
        let response = self.script.get(self.next).copied().unwrap_or_default();
        self.next += 1;
        response
    }
    fn as_any(&mut self) -> &mut dyn Any {
        self
    }
}

fn access(address: u32, op: BusOperation, data: u16) -> BusAssertions {
    BusAssertions {
        address,
        data,
        op,
        bus_access_strobe: true,
        bus_access_type: match op {
            BusOperation::Read => BusAccessType::DataRead,
            BusOperation::Write => BusAccessType::DataWrite,
        },
        ..BusAssertions::default()
    }
}

/// One cycle of bus master behaviour, chosen from a random byte pair.
fn script_cycle((kind, value): (u8, u16)) -> BusAssertions {
    let offset = u32::from(value % 8);
    match kind % 12 {
        0..=2 => BusAssertions {
            address: ELSEWHERE,
            ..BusAssertions::default()
        },
        3 => access(FAST_RAM + offset, BusOperation::Read, 0),
        4 => access(FAST_RAM + offset, BusOperation::Write, value),
        5 => access(SLOW_RAM + offset, BusOperation::Read, 0),
        6 => access(SLOW_RAM + offset, BusOperation::Write, value),
        // Registers 0 to 6 raise a bus error, a protection error or an interrupt when set to 1.
        // Register 7 asks for the simulation to exit, which the bus only reports.
        7 | 8 => access(DEBUG + offset, BusOperation::Write, 1),
        9 => access(DEBUG + offset, BusOperation::Read, 0),
        10 => BusAssertions {
            address: ELSEWHERE,
            reset_devices_on_bus: value % 5 == 0,
            ..BusAssertions::default()
        },
        // A master that does not wait for an acknowledge, so requests overlap.
        _ => access(SLOW_RAM + offset, BusOperation::Read, 0),
    }
}

/// Runs the script on a bus, and returns the bus as well as what it looked like on every cycle.
fn run_on_bus(script: &[BusAssertions], force_eager: bool) -> (BusPeripheral, Vec<String>) {
    let mut bus: BusPeripheral = new_bus_peripheral(Box::new(ScriptedMaster {
        script: script.to_vec(),
        next: 0,
    }));
    bus.map_segment(
        "FAST_RAM",
        FAST_RAM,
        0xFFFF,
        true,
        Box::new(new_ram_device_standard()),
    );
    bus.map_segment(
        "SLOW_RAM",
        SLOW_RAM,
        0xFFFF,
        true,
        Box::new(new_ram_device_with_latency(4)),
    );
    bus.map_segment("DEBUG", DEBUG, 0xF, true, Box::new(new_debug_device()));
    bus.set_force_eager(force_eager);
    let trace = script
        .iter()
        .map(|_| format!("{:?}", bus.poll_all(BusAssertions::default())))
        .collect();
    (bus, trace)
}

fn run(script: &[BusAssertions], force_eager: bool) -> Vec<String> {
    run_on_bus(script, force_eager).1
}

#[quickcheck]
fn ram_and_the_debug_device_poll_the_same_lazily(ops: Vec<(u8, u16)>) -> bool {
    let script: Vec<BusAssertions> = ops.into_iter().map(script_cycle).collect();
    run(&script, true) == run(&script, false)
}

#[test]
fn a_ram_with_wait_states_finishes_its_request_when_nothing_else_is_selected() {
    // One read of the slow RAM, then silence elsewhere: the answer arrives while the RAM is not
    // selected, so only its own event brings the lazy bus back to it.
    let mut script = vec![access(SLOW_RAM + 1, BusOperation::Read, 0)];
    script.extend(std::iter::repeat_n(
        BusAssertions {
            address: ELSEWHERE,
            ..BusAssertions::default()
        },
        10,
    ));
    let lazy = run(&script, false);
    assert_eq!(lazy, run(&script, true));
    assert!(lazy
        .iter()
        .any(|cycle| cycle.contains("bus_acknowledge: true")));
}

fn idle(cycles: usize) -> impl Iterator<Item = BusAssertions> {
    std::iter::repeat_n(
        BusAssertions {
            address: ELSEWHERE,
            ..BusAssertions::default()
        },
        cycles,
    )
}

#[test]
fn a_delayed_write_finishes_while_the_ram_is_not_selected_and_is_stored() {
    let mut script = vec![access(SLOW_RAM + 3, BusOperation::Write, 0xBEEF)];
    script.extend(idle(10));
    let (mut eager_bus, eager) = run_on_bus(&script, true);
    let (mut lazy_bus, lazy) = run_on_bus(&script, false);
    assert_eq!(lazy, eager);
    assert!(lazy
        .iter()
        .any(|cycle| cycle.contains("bus_acknowledge: true")));
    assert_eq!(eager_bus.read_address(SLOW_RAM + 3), 0xBEEF);
    assert_eq!(lazy_bus.read_address(SLOW_RAM + 3), 0xBEEF);
}

#[test]
fn a_host_write_to_an_idle_debug_device_is_acted_on_next_clock() {
    // The debug device has nothing to do, so the lazy bus stops polling it. The host then asks it
    // to exit; the request must come out on the next clock even though the guest is elsewhere.
    let run_with_host_write = |force_eager: bool| {
        let mut bus = new_bus_peripheral(Box::new(ScriptedMaster {
            script: idle(10).collect(),
            next: 0,
        }));
        bus.map_segment("DEBUG", DEBUG, 0xF, true, Box::new(new_debug_device()));
        bus.set_force_eager(force_eager);
        (0..10)
            .map(|clock| {
                if clock == 5 {
                    bus.write_address(DEBUG + 7, 1);
                }
                format!("{:?}", bus.poll_all(BusAssertions::default()))
            })
            .collect::<Vec<_>>()
    };
    let eager = run_with_host_write(true);
    let lazy = run_with_host_write(false);
    assert_eq!(lazy, eager);
    assert!(eager[5].contains("exit_simulation: true"));
}
