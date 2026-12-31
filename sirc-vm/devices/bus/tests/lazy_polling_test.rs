//! A device is polled only when it is addressed, when it has an event due, or when the reset pin
//! needs to reach it. One that asks for the next cycle every time is polled every cycle.

use std::{any::Any, cell::RefCell, rc::Rc};

use peripheral_bus::{
    device::{BusAccessType, BusAssertions, BusOperation, Cycle, Device},
    memory_mapped_device::{MemoryMapped, MemoryMappedDevice},
    new_bus_peripheral, BusPeripheral,
};

const DEVICE_ADDRESS: u32 = 0x1000;
const ELSEWHERE: u32 = 0x2000;

/// Plays back one `BusAssertions` per poll, then goes quiet.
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

/// What the test sets up and observes about the probe device.
#[derive(Default)]
struct Probe {
    polls: u32,
    catch_ups: Vec<Cycle>,
    /// For each poll, the latest cycle the device had been told to catch up to when it ran.
    caught_up_at_poll: Vec<Option<Cycle>>,
    next_event_cycle: Option<Cycle>,
    held: BusAssertions,
    default_schedule: bool,
}

struct ProbeDevice(Rc<RefCell<Probe>>);

impl Device for ProbeDevice {
    fn poll(&mut self, _: BusAssertions, _: bool) -> BusAssertions {
        let mut probe = self.0.borrow_mut();
        probe.polls += 1;
        let caught_up = probe.catch_ups.last().copied();
        probe.caught_up_at_poll.push(caught_up);
        // A device that holds a level returns it from `poll` as well, as the serial channels do, so
        // the pin looks the same whether the cycle was polled or skipped.
        probe.held
    }
    fn catch_up_to(&mut self, now: Cycle) {
        self.0.borrow_mut().catch_ups.push(now);
    }
    fn next_event_cycle(&self, now: Cycle) -> Option<Cycle> {
        let probe = self.0.borrow();
        if probe.default_schedule {
            Some(now + 1)
        } else {
            probe.next_event_cycle
        }
    }
    fn held_interrupts(&self) -> u8 {
        self.0.borrow().held.interrupt_assertion
    }
    fn as_any(&mut self) -> &mut dyn Any {
        self
    }
}

impl MemoryMapped for ProbeDevice {
    fn read_address(&self, _: u32) -> u16 {
        0
    }
    fn write_address(&mut self, _: u32, _: u16) {}
}

impl MemoryMappedDevice for ProbeDevice {}

fn idle_on(address: u32) -> BusAssertions {
    BusAssertions {
        address,
        ..BusAssertions::default()
    }
}

fn read_from(address: u32) -> BusAssertions {
    BusAssertions {
        address,
        bus_access_strobe: true,
        op: BusOperation::Read,
        bus_access_type: BusAccessType::DataRead,
        ..BusAssertions::default()
    }
}

fn setup(script: Vec<BusAssertions>, probe: &Rc<RefCell<Probe>>) -> BusPeripheral {
    let mut bus = new_bus_peripheral(Box::new(ScriptedMaster { script, next: 0 }));
    bus.map_segment(
        "PROBE",
        DEVICE_ADDRESS,
        0xF,
        true,
        Box::new(ProbeDevice(Rc::clone(probe))),
    );
    bus
}

fn run(bus: &mut BusPeripheral, cycles: u32) -> Vec<BusAssertions> {
    (0..cycles)
        .map(|_| bus.poll_all(BusAssertions::default()))
        .collect()
}

#[test]
fn a_quiet_unselected_device_is_polled_once_to_report_its_schedule_and_then_skipped() {
    let probe = Rc::new(RefCell::new(Probe::default()));
    let mut bus = setup(vec![idle_on(ELSEWHERE); 10], &probe);
    let _ = run(&mut bus, 10);
    assert_eq!(probe.borrow().polls, 1);
}

#[test]
fn a_selected_device_is_caught_up_to_the_cycle_and_then_polled() {
    let probe = Rc::new(RefCell::new(Probe::default()));
    let mut script = vec![idle_on(ELSEWHERE); 6];
    script.push(read_from(DEVICE_ADDRESS));
    let mut bus = setup(script, &probe);
    let _ = run(&mut bus, 7);
    let probe = probe.borrow();
    // Polled on cycle 0 (first poll), then caught up through the quiet cycles and polled on 6.
    assert_eq!(probe.catch_ups, vec![Cycle(6)]);
    assert_eq!(probe.polls, 2);
}

#[test]
fn a_device_is_polled_on_the_cycle_its_event_is_due_and_not_before() {
    let probe = Rc::new(RefCell::new(Probe {
        next_event_cycle: Some(Cycle(4)),
        ..Probe::default()
    }));
    let mut bus = setup(vec![idle_on(ELSEWHERE); 8], &probe);
    let _ = run(&mut bus, 4);
    // Cycle 0 only; the event is due on cycle 4.
    assert_eq!(probe.borrow().polls, 1);
    probe.borrow_mut().next_event_cycle = None;
    let _ = run(&mut bus, 1);
    assert_eq!(probe.borrow().polls, 2);
    assert_eq!(probe.borrow().catch_ups, vec![Cycle(4)]);
    let _ = run(&mut bus, 3);
    assert_eq!(probe.borrow().polls, 2);
}

#[test]
fn held_interrupts_look_the_same_whether_the_cycle_was_polled_or_skipped() {
    let held = BusAssertions {
        interrupt_assertion: 0x2,
        ..BusAssertions::default()
    };
    let trace = |force_eager: bool| {
        let probe = Rc::new(RefCell::new(Probe {
            held,
            ..Probe::default()
        }));
        let mut bus = setup(vec![idle_on(ELSEWHERE); 6], &probe);
        bus.set_force_eager(force_eager);
        let interrupts: Vec<u8> = run(&mut bus, 6)
            .iter()
            .map(|response| response.interrupt_assertion)
            .collect();
        let polls = probe.borrow().polls;
        (interrupts, polls)
    };
    let (eager, eager_polls) = trace(true);
    let (lazy, lazy_polls) = trace(false);
    // Every clock, including the first, which is a polled one.
    assert_eq!(eager, vec![0x2; 6]);
    assert_eq!(lazy, eager);
    assert_eq!(eager_polls, 6);
    assert_eq!(lazy_polls, 1);
}

#[test]
fn the_reset_pin_reaches_a_device_that_is_not_due() {
    let probe = Rc::new(RefCell::new(Probe::default()));
    let mut script = vec![idle_on(ELSEWHERE); 3];
    script.push(BusAssertions {
        reset_devices_on_bus: true,
        ..BusAssertions::default()
    });
    let mut bus = setup(script, &probe);
    let _ = run(&mut bus, 3);
    assert_eq!(probe.borrow().polls, 1);
    let _ = run(&mut bus, 1);
    assert_eq!(probe.borrow().polls, 2);
}

#[test]
fn forcing_eager_polls_every_cycle_whatever_the_device_says() {
    let probe = Rc::new(RefCell::new(Probe::default()));
    let mut bus = setup(vec![idle_on(ELSEWHERE); 10], &probe);
    bus.set_force_eager(true);
    let _ = run(&mut bus, 10);
    assert_eq!(probe.borrow().polls, 10);
}

#[test]
fn forcing_eager_after_skipped_cycles_catches_the_device_up_first() {
    let probe = Rc::new(RefCell::new(Probe::default()));
    let mut bus = setup(vec![idle_on(ELSEWHERE); 10], &probe);
    let _ = run(&mut bus, 6);
    assert!(probe.borrow().catch_ups.is_empty());

    bus.set_force_eager(true);
    let _ = run(&mut bus, 4);
    let probe = probe.borrow();
    // Caught up once, to the first forced cycle and before it is polled on it; nothing is skipped
    // after that.
    assert_eq!(probe.catch_ups, vec![Cycle(6)]);
    assert_eq!(probe.polls, 5);
    assert_eq!(probe.caught_up_at_poll[1], Some(Cycle(6)));
}

#[test]
fn a_device_with_the_default_schedule_is_polled_every_cycle() {
    let probe = Rc::new(RefCell::new(Probe {
        default_schedule: true,
        ..Probe::default()
    }));
    let mut bus = setup(vec![idle_on(ELSEWHERE); 10], &probe);
    let _ = run(&mut bus, 10);
    assert_eq!(probe.borrow().polls, 10);
    // It was polled on every cycle, so there were no gaps to catch up on.
    assert!(probe.borrow().catch_ups.is_empty());
}

#[test]
fn host_accesses_catch_the_device_up_to_the_present_once() {
    let probe = Rc::new(RefCell::new(Probe::default()));
    let mut bus = setup(vec![idle_on(ELSEWHERE); 20], &probe);
    run(&mut bus, 10);
    assert!(probe.borrow().catch_ups.is_empty());

    // Cycle 10 is next. A host read sees the device as of then.
    let _ = bus.read_address(DEVICE_ADDRESS);
    assert_eq!(probe.borrow().catch_ups, vec![Cycle(10)]);

    // Nothing has passed since, so there is nothing more to catch up on.
    let _ = bus.read_address(DEVICE_ADDRESS);
    bus.write_address(DEVICE_ADDRESS, 1);
    let _ = bus.dump_segment("PROBE");
    bus.catch_up_all();
    assert_eq!(probe.borrow().catch_ups, vec![Cycle(10)]);

    // The next poll does not repeat it, and later gaps start from the present.
    run(&mut bus, 5);
    assert_eq!(probe.borrow().catch_ups, vec![Cycle(10)]);
    bus.catch_up_all();
    assert_eq!(probe.borrow().catch_ups, vec![Cycle(10), Cycle(15)]);
}

#[test]
fn catching_up_all_reaches_devices_that_nothing_else_touches() {
    let probe = Rc::new(RefCell::new(Probe::default()));
    let mut bus = setup(vec![idle_on(ELSEWHERE); 20], &probe);
    run(&mut bus, 7);
    bus.catch_up_all();
    assert_eq!(probe.borrow().catch_ups, vec![Cycle(7)]);
}

#[test]
fn a_device_polled_every_cycle_has_nothing_to_catch_up_on_for_the_host() {
    let probe = Rc::new(RefCell::new(Probe {
        default_schedule: true,
        ..Probe::default()
    }));
    let mut bus = setup(vec![idle_on(ELSEWHERE); 20], &probe);
    run(&mut bus, 7);
    let _ = bus.read_address(DEVICE_ADDRESS);
    bus.catch_up_all();
    assert!(probe.borrow().catch_ups.is_empty());
}

#[test]
fn a_bulk_load_that_is_the_first_host_access_after_a_gap_catches_the_device_up() {
    let probe = Rc::new(RefCell::new(Probe::default()));
    let mut bus = setup(vec![idle_on(ELSEWHERE); 20], &probe);
    run(&mut bus, 10);
    assert!(probe.borrow().catch_ups.is_empty());

    bus.load_binary_data_into_segment("PROBE", &[0, 1, 0, 2]);
    assert_eq!(probe.borrow().catch_ups, vec![Cycle(10)]);
}

#[test]
fn a_dump_that_is_the_first_host_access_after_a_gap_catches_the_device_up() {
    let probe = Rc::new(RefCell::new(Probe::default()));
    let mut bus = setup(vec![idle_on(ELSEWHERE); 20], &probe);
    run(&mut bus, 10);
    assert!(probe.borrow().catch_ups.is_empty());

    let _ = bus.dump_segment("PROBE");
    assert_eq!(probe.borrow().catch_ups, vec![Cycle(10)]);
}

#[test]
fn a_host_write_wakes_a_device_that_the_bus_was_leaving_alone() {
    let probe = Rc::new(RefCell::new(Probe::default()));
    let mut bus = setup(vec![idle_on(ELSEWHERE); 20], &probe);
    let _ = run(&mut bus, 10);
    assert_eq!(probe.borrow().polls, 1);

    // The write can give the device something to hold, which the next clock must show.
    bus.write_address(DEVICE_ADDRESS, 1);
    probe.borrow_mut().held.interrupt_assertion = 0x2;
    let after: Vec<u8> = run(&mut bus, 3)
        .iter()
        .map(|response| response.interrupt_assertion)
        .collect();
    assert_eq!(after, vec![0x2; 3]);
    assert_eq!(probe.borrow().polls, 2);
}

#[test]
fn a_device_is_not_polled_when_it_is_only_addressed() {
    // The CPU leaves the address on the bus through phases that make no access. Only a cycle with
    // the access strobe up selects the device.
    let probe = Rc::new(RefCell::new(Probe::default()));
    let mut bus = setup(
        vec![
            idle_on(DEVICE_ADDRESS),
            idle_on(DEVICE_ADDRESS),
            read_from(DEVICE_ADDRESS),
            idle_on(DEVICE_ADDRESS),
        ],
        &probe,
    );
    // The device is polled once when it is mapped, to report its first event.
    run(&mut bus, 1);
    let polls_after_mapping = probe.borrow().polls;
    run(&mut bus, 1);
    assert_eq!(probe.borrow().polls, polls_after_mapping);
    run(&mut bus, 1);
    assert_eq!(probe.borrow().polls, polls_after_mapping + 1);
    run(&mut bus, 1);
    assert_eq!(probe.borrow().polls, polls_after_mapping + 1);
}
