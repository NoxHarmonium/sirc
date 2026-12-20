//! Lazy polling must be indistinguishable from polling every device on every cycle.
//!
//! The bus is run twice with the same random script from the bus master: once with every device
//! forced onto the eager path, and once lazily. A timer device that implements both a per-clock
//! `poll` and a closed-form `catch_up_to` sits on the bus. The merged bus state is compared on every
//! cycle, so a skipped cycle that mattered, a wrong catch up, a late event or a held pin that is not
//! held shows up as the first cycle that differs. See `sirc-vm/design/lazy-synchronisation.md`.

use std::{any::Any, cell::RefCell, rc::Rc};

use peripheral_bus::{
    device::{BusAccessType, BusAssertions, BusOperation, Cycle, Device},
    memory_mapped_device::{MemoryMapped, MemoryMappedDevice},
    new_bus_peripheral, BusPeripheral,
};
use quickcheck_macros::quickcheck;

// The low 16 bits of the address select the register, as for every device on the bus.
const TIMER_ADDRESS: u32 = 0x0010_0000;
const ELSEWHERE: u32 = 0x0020_0000;

const COUNTER_REGISTER: u32 = 0;
const COMPARE_REGISTER: u32 = 1;
const ACKNOWLEDGE_REGISTER: u32 = 2;

/// A free-running 16 bit counter that raises a pulse on interrupt level 1 when it reaches the
/// compare value, and holds level 2 asserted from then until the program acknowledges it.
///
/// The per-clock behaviour is the definition. `catch_up_to` and `next_event_cycle` are the closed
/// forms that the equivalence test checks against it.
struct Timer {
    counter: u16,
    /// Zero disables the comparison.
    compare: u16,
    latched: bool,
    /// The cycle the device has run up to (exclusive), tracked only so `catch_up_to` knows how far
    /// to advance. It is what the bus would hand to a real device.
    cycle: Cycle,
    polls: Rc<RefCell<u32>>,
}

impl Timer {
    fn new(polls: Rc<RefCell<u32>>) -> Self {
        Self {
            counter: 0,
            compare: 0,
            latched: false,
            cycle: Cycle(0),
            polls,
        }
    }
}

impl Device for Timer {
    fn poll(&mut self, bus_assertions: BusAssertions, selected: bool) -> BusAssertions {
        *self.polls.borrow_mut() += 1;
        self.cycle = self.cycle + 1;

        if bus_assertions.reset_devices_on_bus {
            self.counter = 0;
            self.compare = 0;
            self.latched = false;
            return BusAssertions::default();
        }

        let io = self.perform_bus_io(bus_assertions, selected);

        self.counter = self.counter.wrapping_add(1);
        let matched = self.compare != 0 && self.counter == self.compare;
        if matched {
            self.latched = true;
        }
        BusAssertions {
            interrupt_assertion: u8::from(matched) | if self.latched { 0x2 } else { 0 },
            ..io
        }
    }

    fn lazy_polling(&self) -> bool {
        true
    }

    fn catch_up_to(&mut self, now: Cycle) {
        // The bus only skips cycles on which nothing at all would have happened, so no match can
        // be inside the gap and the counter simply runs on.
        let gap = now - self.cycle;
        self.counter = self.counter.wrapping_add((gap % 0x1_0000) as u16);
        self.cycle = now;
    }

    fn next_event_cycle(&self, now: Cycle) -> Option<Cycle> {
        if self.compare == 0 {
            return None;
        }
        // The counter is read after the poll at `now`. A poll `k` cycles later leaves it at
        // `counter + k`, so the match is `compare - counter` polls away, or a full lap if it has
        // just passed.
        let distance = self.compare.wrapping_sub(self.counter);
        let k = if distance == 0 {
            0x1_0000
        } else {
            u64::from(distance)
        };
        Some(now + k)
    }

    fn held_outputs(&self) -> BusAssertions {
        BusAssertions {
            interrupt_assertion: if self.latched { 0x2 } else { 0 },
            ..BusAssertions::default()
        }
    }

    fn as_any(&mut self) -> &mut dyn Any {
        self
    }
}

impl MemoryMapped for Timer {
    fn read_address(&self, address: u32) -> u16 {
        match address {
            COUNTER_REGISTER => self.counter,
            COMPARE_REGISTER => self.compare,
            _ => u16::from(self.latched),
        }
    }

    fn write_address(&mut self, address: u32, value: u16) {
        match address {
            COUNTER_REGISTER => self.counter = value,
            COMPARE_REGISTER => self.compare = value,
            ACKNOWLEDGE_REGISTER => self.latched = false,
            _ => {}
        }
    }
}

impl MemoryMappedDevice for Timer {}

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

fn access(register: u32, op: BusOperation, data: u16) -> BusAssertions {
    BusAssertions {
        address: TIMER_ADDRESS + register,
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

/// One cycle of bus master behaviour, chosen from a random byte pair. Values are kept small so
/// that the counter reaches the compare value often enough for events to matter.
fn script_cycle((kind, value): (u8, u16)) -> BusAssertions {
    let value = value % 60;
    match kind % 8 {
        0..=2 => BusAssertions {
            address: ELSEWHERE,
            ..BusAssertions::default()
        },
        3 => access(COUNTER_REGISTER, BusOperation::Read, 0),
        4 => access(COUNTER_REGISTER, BusOperation::Write, value),
        5 => access(COMPARE_REGISTER, BusOperation::Write, value),
        6 => access(ACKNOWLEDGE_REGISTER, BusOperation::Write, 0),
        // Addressed, but the CPU is in a phase that makes no access.
        7 if value % 2 == 0 => BusAssertions {
            address: TIMER_ADDRESS + COUNTER_REGISTER,
            ..BusAssertions::default()
        },
        _ => BusAssertions {
            address: ELSEWHERE,
            reset_devices_on_bus: value % 7 == 0,
            ..BusAssertions::default()
        },
    }
}

/// Runs the script and returns what the bus looked like on every cycle, plus how many times the
/// timer was polled.
fn run(script: &[BusAssertions], force_eager: bool) -> (Vec<String>, u32) {
    let polls = Rc::new(RefCell::new(0));
    let mut bus: BusPeripheral = new_bus_peripheral(Box::new(ScriptedMaster {
        script: script.to_vec(),
        next: 0,
    }));
    bus.map_segment(
        "TIMER",
        TIMER_ADDRESS,
        0xF,
        true,
        Box::new(Timer::new(Rc::clone(&polls))),
    );
    bus.set_force_eager(force_eager);
    let trace = script
        .iter()
        .map(|_| format!("{:?}", bus.poll_all(BusAssertions::default())))
        .collect();
    let count = *polls.borrow();
    (trace, count)
}

fn first_difference(eager: &[String], lazy: &[String]) -> Option<usize> {
    eager.iter().zip(lazy).position(|(a, b)| a != b)
}

#[quickcheck]
fn lazy_polling_matches_polling_every_cycle(ops: Vec<(u8, u16)>) -> bool {
    let script: Vec<BusAssertions> = ops.into_iter().map(script_cycle).collect();
    let (eager, _) = run(&script, true);
    let (lazy, _) = run(&script, false);
    first_difference(&eager, &lazy).is_none()
}

#[test]
fn a_counter_that_wraps_raises_its_event_a_full_lap_later() {
    // Set the counter just below the top, then a compare value that is only reached after the
    // counter wraps. Pad with idle cycles so the lazy bus has long gaps to catch up on.
    let mut script = vec![access(COUNTER_REGISTER, BusOperation::Write, 0xFFF0)];
    script.push(access(COMPARE_REGISTER, BusOperation::Write, 5));
    script.extend(std::iter::repeat_n(
        BusAssertions {
            address: ELSEWHERE,
            ..BusAssertions::default()
        },
        100,
    ));
    script.push(access(COUNTER_REGISTER, BusOperation::Read, 0));
    let (eager, _) = run(&script, true);
    let (lazy, _) = run(&script, false);
    assert_eq!(first_difference(&eager, &lazy), None);
    // The pulse really happened, so the test is checking something.
    assert!(eager
        .iter()
        .any(|cycle| cycle.contains("interrupt_assertion: 3")));
}

#[test]
fn a_timer_that_has_matched_is_scheduled_for_its_next_match_a_lap_later() {
    // A match must not be the last event the timer ever asks for: with the compare value left in
    // place it fires again every 0x1_0000 clocks. Idle for two full laps and a bit, so that the lazy
    // bus has to remember to come back after a match as well as before one.
    let mut script = vec![access(COMPARE_REGISTER, BusOperation::Write, 5)];
    script.extend(std::iter::repeat_n(
        BusAssertions {
            address: ELSEWHERE,
            ..BusAssertions::default()
        },
        140_000,
    ));
    let (eager, _) = run(&script, true);
    let (lazy, _) = run(&script, false);
    assert_eq!(first_difference(&eager, &lazy), None);

    let pulses: Vec<usize> = eager
        .iter()
        .enumerate()
        .filter(|(_, cycle)| cycle.contains("interrupt_assertion: 3"))
        .map(|(index, _)| index)
        .collect();
    assert_eq!(pulses.len(), 3, "pulses at {pulses:?}");
    assert_eq!(pulses[1] - pulses[0], 0x1_0000);
    assert_eq!(pulses[2] - pulses[1], 0x1_0000);
}

#[test]
fn the_lazy_bus_polls_the_timer_far_less_often() {
    // Without this the equivalence test could pass because nothing was ever skipped.
    let mut script = vec![access(COMPARE_REGISTER, BusOperation::Write, 50)];
    script.extend(std::iter::repeat_n(
        BusAssertions {
            address: ELSEWHERE,
            ..BusAssertions::default()
        },
        200,
    ));
    let (eager, eager_polls) = run(&script, true);
    let (lazy, lazy_polls) = run(&script, false);
    assert_eq!(first_difference(&eager, &lazy), None);
    assert_eq!(eager_polls, 201);
    assert!(
        lazy_polls < 10,
        "lazy bus polled the timer {lazy_polls} times"
    );
}

/// A bus with the timer on it that the test can reach into between polls, as a debugger would.
fn timer_bus(force_eager: bool) -> BusPeripheral {
    let mut bus = new_bus_peripheral(Box::new(ScriptedMaster {
        script: vec![
            BusAssertions {
                address: ELSEWHERE,
                ..BusAssertions::default()
            };
            200
        ],
        next: 0,
    }));
    bus.map_segment(
        "TIMER",
        TIMER_ADDRESS,
        0xF,
        true,
        Box::new(Timer::new(Rc::new(RefCell::new(0)))),
    );
    bus.set_force_eager(force_eager);
    bus
}

fn poll_n(bus: &mut BusPeripheral, cycles: usize) -> Vec<String> {
    (0..cycles)
        .map(|_| format!("{:?}", bus.poll_all(BusAssertions::default())))
        .collect()
}

#[test]
fn a_host_read_sees_the_counter_as_of_now_not_as_of_the_last_poll() {
    let read_after_idling = |force_eager: bool| {
        let mut bus = timer_bus(force_eager);
        bus.write_address(TIMER_ADDRESS + COUNTER_REGISTER, 7);
        poll_n(&mut bus, 40);
        bus.read_address(TIMER_ADDRESS + COUNTER_REGISTER)
    };
    assert_eq!(read_after_idling(false), read_after_idling(true));
    assert_eq!(read_after_idling(false), 47);
}

#[test]
fn a_host_write_lands_on_the_counter_as_of_now_and_the_run_goes_on_from_there() {
    // Writing the counter or compare value from outside must not be combined with the time that
    // passed before it. The lazy bus is behind the eager one until the write catches it up.
    let run_with_host_writes = |force_eager: bool| {
        let mut bus = timer_bus(force_eager);
        let mut trace = poll_n(&mut bus, 30);
        bus.write_address(TIMER_ADDRESS + COUNTER_REGISTER, 3);
        bus.write_address(TIMER_ADDRESS + COMPARE_REGISTER, 10);
        trace.extend(poll_n(&mut bus, 30));
        trace
    };
    let eager = run_with_host_writes(true);
    let lazy = run_with_host_writes(false);
    assert_eq!(first_difference(&eager, &lazy), None);
    // The counter was set to 3, so it reaches 10 seven polls after the write.
    assert!(eager[30..]
        .iter()
        .position(|cycle| cycle.contains("interrupt_assertion: 3"))
        .is_some());
}

#[test]
fn catching_up_all_devices_brings_them_to_the_present_and_changes_nothing_else() {
    let run = |catch_up: bool| {
        let mut bus = timer_bus(false);
        bus.write_address(TIMER_ADDRESS + COMPARE_REGISTER, 50);
        let mut trace = poll_n(&mut bus, 20);
        if catch_up {
            bus.catch_up_all();
            // A second one has nothing to do.
            bus.catch_up_all();
        }
        trace.extend(poll_n(&mut bus, 60));
        trace
    };
    assert_eq!(first_difference(&run(false), &run(true)), None);
}
