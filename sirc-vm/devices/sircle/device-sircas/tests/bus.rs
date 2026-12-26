//! SIRCAS on the real `BusPeripheral`, driven by a scripted bus master.
//!
//! The lazy bus must give the same answers, on the same cycles, as polling the device on every
//! cycle, so most of these run the same script both ways and compare what the master sees.

use std::any::Any;
use std::cell::RefCell;
use std::rc::Rc;

use device_sircas::{new_audio_device, AudioDevice, Policy, RAM_WINDOW};
use peripheral_bus::device::{BusAssertions, BusOperation, Cycle, Device, LEVEL_THREE_INTERRUPT};
use peripheral_bus::memory_mapped_device::MemoryMapped;
use peripheral_bus::{new_bus_peripheral, BusPeripheral};
use sirc_umf::core::reg;

const BASE: u32 = 0x0080_0000;
/// `END 0`: a sequence that ends at once, which sets its `SEQ_DONE` bit.
const END_0: u16 = 6 << 13;

/// One access by the master: where, whether it writes, what, and how many cycles it waits first.
#[derive(Clone, Copy)]
struct Access {
    offset: u16,
    write: bool,
    data: u16,
    gap: u64,
}

fn read(offset: u16, gap: u64) -> Access {
    Access {
        offset,
        write: false,
        data: 0,
        gap,
    }
}
fn write(offset: u16, data: u16, gap: u64) -> Access {
    Access {
        offset,
        write: true,
        data,
        gap,
    }
}

/// What the master saw on the bus in one cycle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Seen {
    data: u16,
    acknowledged: bool,
    interrupts: u8,
}

#[derive(Default)]
struct Log {
    /// Every cycle's bus, in order.
    cycles: Vec<Seen>,
    /// For each access: the data it got and the cycles from its strobe to its acknowledge.
    answers: Vec<(u16, u64)>,
}

struct Master {
    script: Vec<Access>,
    next: usize,
    waiting_since: Option<u64>,
    wait: u64,
    now: u64,
    log: Rc<RefCell<Log>>,
}

impl Device for Master {
    fn poll(&mut self, bus: BusAssertions, _selected: bool) -> BusAssertions {
        self.now += 1;
        self.log.borrow_mut().cycles.push(Seen {
            data: bus.data,
            acknowledged: bus.bus_acknowledge,
            interrupts: bus.interrupt_assertion,
        });
        if let Some(since) = self.waiting_since {
            if bus.bus_acknowledge {
                let cycles = self.now - since;
                self.log.borrow_mut().answers.push((bus.data, cycles));
                self.waiting_since = None;
                self.next += 1;
                self.wait = self.script.get(self.next).map_or(0, |access| access.gap);
            }
        } else if self.wait > 0 {
            self.wait -= 1;
        }
        let Some(access) = self.script.get(self.next) else {
            return BusAssertions::default();
        };
        if self.wait > 0 {
            return BusAssertions::default();
        }
        self.waiting_since.get_or_insert(self.now);
        BusAssertions {
            address: BASE + u32::from(access.offset),
            data: access.data,
            op: if access.write {
                BusOperation::Write
            } else {
                BusOperation::Read
            },
            bus_access_strobe: true,
            ..BusAssertions::default()
        }
    }
    fn as_any(&mut self) -> &mut dyn Any {
        self
    }
}

fn bus_with(
    script: Vec<Access>,
    device: AudioDevice,
    eager: bool,
) -> (BusPeripheral, Rc<RefCell<Log>>) {
    let log = Rc::new(RefCell::new(Log::default()));
    let wait = script.first().map_or(0, |access| access.gap);
    let master = Master {
        script,
        next: 0,
        waiting_since: None,
        wait,
        now: 0,
        log: Rc::clone(&log),
    };
    let mut bus = new_bus_peripheral(Box::new(master));
    bus.set_force_eager(eager);
    bus.map_segment("AUDIO", BASE, 0x1_0000, true, Box::new(device));
    (bus, log)
}

fn run(bus: &mut BusPeripheral, cycles: u32) {
    let mut assertions = BusAssertions::default();
    for _ in 0..cycles {
        assertions = bus.poll_all(assertions);
    }
}

#[test]
fn a_register_answers_in_its_own_cycle_and_the_window_waits_for_a_slot_of_the_cpu() {
    let script = vec![
        write(reg::MASTER_VOL, 0x0042, 0),
        read(reg::MASTER_VOL, 3),
        write(RAM_WINDOW + 0x0123, 0xBEEF, 3),
        read(RAM_WINDOW + 0x0123, 3),
        read(0x0100, 3),
        read(reg::STATUS, 3),
    ];
    let count = script.len();
    let (mut bus, log) = bus_with(script, new_audio_device(Policy::default()), false);
    run(&mut bus, 400);
    let log = log.borrow();
    assert_eq!(log.answers.len(), count);
    let [volume_write, volume_read, window_write, window_read, reserved, status] = log.answers[..]
    else {
        unreachable!()
    };
    assert_eq!(
        volume_write.1, 1,
        "a register write is acknowledged at once"
    );
    assert_eq!(
        volume_read,
        (0x0042, 1),
        "and a register read gives back what was stored"
    );
    assert_eq!(
        window_read.0, 0xBEEF,
        "the window reads back what it was given"
    );
    assert!(
        (2..=5).contains(&window_write.1) && (2..=5).contains(&window_read.1),
        "a window access takes two to five cycles, not {} and {}",
        window_write.1,
        window_read.1
    );
    assert_eq!(
        reserved,
        (0, 1),
        "a reserved offset reads zero without waiting"
    );
    assert_eq!(status.0, 1, "STATUS reads revision 1 with no flags");
}

#[test]
fn a_write_to_a_reserved_offset_is_ignored() {
    let script = vec![
        write(0x0100, 0xFFFF, 0),
        read(0x0100, 3),
        write(0x7FFF, 0x1234, 3),
        read(0x7FFF, 3),
    ];
    let (mut bus, log) = bus_with(script, new_audio_device(Policy::default()), false);
    run(&mut bus, 100);
    let answers = log.borrow().answers.clone();
    assert_eq!(
        (answers[1].0, answers[3].0),
        (0, 0),
        "nothing was stored there"
    );
}

/// Writes a sequence of `END 0` into the window and starts it on voice 0, with the completion
/// interrupt on.
fn start_a_sequence() -> Vec<Access> {
    vec![
        write(RAM_WINDOW + 0x100, END_0, 0),
        write(reg::ch(0, reg::CH_SEQ_PC), 0x8100, 2),
        write(reg::ch(0, reg::CH_CONTROL), reg::CONTROL_SEQ_EN, 2),
        write(reg::SEQ_INT_EN, 1, 2),
        write(reg::SEQ_PERIOD, 2, 2),
    ]
}

#[test]
fn irq3_is_held_on_the_bus_from_the_end_of_a_sequence_until_the_program_clears_it() {
    let mut script = start_a_sequence();
    // The master does nothing for a while, so the device is not addressed when the sequence ends.
    script.push(read(reg::SEQ_DONE, 3000));
    script.push(write(reg::SEQ_DONE, 1, 2));
    script.push(read(reg::SEQ_DONE, 2000));
    let (mut bus, log) = bus_with(script, new_audio_device(Policy::default()), false);
    run(&mut bus, 6000);
    let log = log.borrow();
    let held = |cycle: &Seen| cycle.interrupts & LEVEL_THREE_INTERRUPT != 0;
    let first = log.cycles.iter().position(held).expect("IRQ3 was raised");
    let last = log.cycles.iter().rposition(held).unwrap();
    assert!(
        first < 3000,
        "raised while the master was not addressing the device (cycle {first})"
    );
    assert!(
        log.cycles[first..=last].iter().all(held),
        "a level stays up until it is cleared"
    );
    assert!(
        last < log.cycles.len() - 1,
        "and drops once SEQ_DONE is cleared"
    );
    assert_eq!(log.answers[5].0, 1, "SEQ_DONE shows voice 0 done");
    assert_eq!(log.answers[7].0, 0, "and shows it clear after the write");
}

/// A deterministic script of mixed accesses with long and short gaps, after a sequence has been
/// started, so that IRQ3 arrives during gaps in some of them.
fn random_script(seed: u32) -> Vec<Access> {
    let mut state = seed | 1;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        state
    };
    let mut script = start_a_sequence();
    let registers = [
        reg::STATUS,
        reg::SEQ_DONE,
        reg::MASTER_VOL,
        reg::FILTER_CUTOFF,
        reg::VOICE_MUTE,
        reg::ch(1, reg::CH_VOLUME_PAN),
        0x0100,
    ];
    for _ in 0..60 {
        let gap = match next() % 4 {
            0 => 0,
            1 => u64::from(next() % 8),
            2 => u64::from(next() % 120),
            _ => u64::from(next() % 1500),
        };
        let data = (next() >> 8) as u16;
        let access = match next() % 6 {
            0 => read(registers[(next() % 7) as usize], gap),
            1 => write(registers[(next() % 7) as usize], data & 0x00FF, gap),
            2 => write(reg::SEQ_DONE, 0x3F, gap),
            3 => read(RAM_WINDOW + (next() % 0x400) as u16, gap),
            4 => write(RAM_WINDOW + (next() % 0x400) as u16, data, gap),
            _ => write(reg::SEQ_PERIOD, (next() % 4) as u16, gap),
        };
        script.push(access);
    }
    script
}

#[test]
fn polling_lazily_gives_the_same_bus_as_polling_every_cycle() {
    for seed in 1..=24 {
        let script = random_script(seed * 7919);
        let cycles = 45_000;
        let (mut eager, eager_log) =
            bus_with(script.clone(), new_audio_device(Policy::default()), true);
        let (mut lazy, lazy_log) = bus_with(script, new_audio_device(Policy::default()), false);
        run(&mut eager, cycles);
        run(&mut lazy, cycles);
        let (eager_log, lazy_log) = (eager_log.borrow(), lazy_log.borrow());
        let first_difference = eager_log
            .cycles
            .iter()
            .zip(&lazy_log.cycles)
            .position(|(eager, lazy)| eager != lazy);
        assert_eq!(
            first_difference, None,
            "seed {seed}: the buses differ at this cycle"
        );
        assert_eq!(eager_log.answers, lazy_log.answers, "seed {seed}");
        assert!(eager_log.answers.len() > 20, "seed {seed}: the script ran");
    }
}

#[test]
fn the_script_does_raise_irq3_in_a_gap_in_some_of_the_random_runs() {
    // Guards the test above against passing because nothing interesting happened.
    let raised = (1..=24).filter(|seed| {
        let (mut bus, log) = bus_with(
            random_script(seed * 7919),
            new_audio_device(Policy::default()),
            false,
        );
        run(&mut bus, 45_000);
        let held = log
            .borrow()
            .cycles
            .iter()
            .any(|cycle| cycle.interrupts & LEVEL_THREE_INTERRUPT != 0);
        held
    });
    assert!(raised.count() >= 12);
}

#[test]
fn an_idle_chip_asks_for_no_clock_and_a_busy_one_asks_for_every_cycle() {
    let mut device = new_audio_device(Policy::default());
    assert_eq!(
        device.next_event_cycle(Cycle(100)),
        None,
        "idle: wait to be addressed"
    );
    assert_eq!(device.held_outputs().interrupt_assertion, 0);

    // A running sequencer that cannot interrupt has nothing to tell the bus: it is caught up when
    // the program next looks.
    device.write_address(u32::from(reg::SEQ_PERIOD), 4);
    assert_eq!(device.next_event_cycle(Cycle(100)), None);

    // With the interrupt enabled it needs the clock: when its sequences end depends on the memory
    // slots.
    device.write_address(u32::from(reg::SEQ_INT_EN), 0x3F);
    assert_eq!(device.next_event_cycle(Cycle(100)), Some(Cycle(101)));
    device.write_address(u32::from(reg::SEQ_PERIOD), 0);
    assert_eq!(device.next_event_cycle(Cycle(100)), None);

    // A window access waits for its slot, and the device is clocked until it has answered.
    let window = BusAssertions {
        address: BASE + u32::from(RAM_WINDOW),
        bus_access_strobe: true,
        op: BusOperation::Read,
        ..BusAssertions::default()
    };
    let first = device.poll(window, true);
    assert!(first.device_was_activated && !first.bus_acknowledge);
    assert_eq!(device.next_event_cycle(Cycle(1)), Some(Cycle(2)));
}

#[test]
fn a_reset_clears_the_registers_and_drops_an_access_but_keeps_the_memory() {
    let mut device = new_audio_device(Policy::default());
    device.write_address(u32::from(reg::MASTER_VOL), 0x0042);
    device.write_address(u32::from(RAM_WINDOW) + 5, 0xCAFE);
    let window = BusAssertions {
        address: BASE + u32::from(RAM_WINDOW) + 9,
        bus_access_strobe: true,
        op: BusOperation::Read,
        ..BusAssertions::default()
    };
    let _ = device.poll(window, true);

    let reset = BusAssertions {
        reset_devices_on_bus: true,
        ..BusAssertions::default()
    };
    let answer = device.poll(reset, false);
    assert!(!answer.bus_acknowledge && !answer.device_was_activated);

    assert_eq!(
        device.read_address(u32::from(reg::MASTER_VOL)),
        0x00FF,
        "master volume is back at its reset value"
    );
    assert_eq!(
        device.read_address(u32::from(RAM_WINDOW) + 5),
        0xCAFE,
        "the audio memory is not cleared"
    );
    assert_eq!(
        device.next_event_cycle(Cycle(10)),
        None,
        "the dropped access is not waited for"
    );
}

#[test]
fn a_write_to_seq_period_on_a_sample_boundary_does_not_raise_irq3_in_the_same_response() {
    let mut device = new_audio_device(Policy::default());
    device.write_address(0x8100, END_0);
    device.write_address(u32::from(reg::ch(0, reg::CH_SEQ_PC)), 0x8100);
    device.write_address(u32::from(reg::ch(0, reg::CH_CONTROL)), reg::CONTROL_SEQ_EN);
    device.write_address(u32::from(reg::SEQ_INT_EN), 1);
    while !device.core.clk().is_multiple_of(336) {
        let _ = device.poll(BusAssertions::default(), false);
    }
    let write = BusAssertions {
        address: BASE + u32::from(reg::SEQ_PERIOD),
        data: 1,
        op: BusOperation::Write,
        bus_access_strobe: true,
        ..BusAssertions::default()
    };
    let response = device.poll(write, true);
    assert!(response.bus_acknowledge);
    assert_eq!(response.interrupt_assertion & LEVEL_THREE_INTERRUPT, 0);
    for _ in 0..335 {
        let response = device.poll(BusAssertions::default(), false);
        assert_eq!(response.interrupt_assertion & LEVEL_THREE_INTERRUPT, 0);
    }
}

#[test]
fn a_bulk_load_that_is_one_word_too_big_for_the_audio_memory_is_refused_and_one_that_fits_is_kept()
{
    use peripheral_bus::memory_mapped_device::MemoryMappedDevice as _;
    let words = device_sircas::RAM_WORDS;
    let load = |bytes: usize| {
        let (mut bus, _) = bus_with(vec![], new_audio_device(Policy::default()), false);
        let image: Vec<u8> = (0..bytes).map(|byte| (byte % 251) as u8 + 1).collect();
        bus.load_binary_data_into_segment("AUDIO", &image);
        (bus, image)
    };

    let (mut bus, image) = load(words * 2);
    let dumped = bus.dump_segment("AUDIO");
    assert_eq!(
        &dumped[..words * 2],
        &image[..],
        "the last word of the memory is kept"
    );

    let refused = std::panic::catch_unwind(|| load(words * 2 + 2));
    assert!(
        refused.is_err(),
        "one word more than the memory holds is not cut short"
    );
    // The device agrees with the bus about what a bulk load can take
    assert_eq!(
        new_audio_device(Policy::default()).raw_capacity_words(),
        Some(words as u32)
    );
}

/// One access made as the CPU makes it: the strobe is held until the device acknowledges.
fn access(device: &mut AudioDevice, offset: u16, write: bool, data: u16) -> u16 {
    let request = BusAssertions {
        address: BASE + u32::from(offset),
        data,
        op: if write {
            BusOperation::Write
        } else {
            BusOperation::Read
        },
        bus_access_strobe: true,
        ..BusAssertions::default()
    };
    for _ in 0..16 {
        let response = device.poll(request, true);
        if response.bus_acknowledge {
            let _ = device.poll(BusAssertions::default(), false);
            return response.data;
        }
    }
    panic!("no acknowledge for offset {offset:#06x}");
}

#[test]
fn a_voice_is_programmed_and_played_with_nothing_but_bus_accesses() {
    let mut device = new_audio_device(Policy {
        capture: true,
        ..Policy::default()
    });
    let window = |word: u16| RAM_WINDOW + word;
    // Instrument 0 at the default INSTR_BASE (0x8000): a looping 4-byte sample at byte 0x0200,
    // with its pitch table at byte 0x0100
    for (word, value) in [0x0200, 4, 0, 0x0100, 0x0000, 0xFF01, 0x8000, 0]
        .into_iter()
        .enumerate()
    {
        access(&mut device, window(word as u16), true, value);
    }
    for note in 0..12_u16 {
        access(&mut device, window(0x80 + note * 2), true, 1); // 1.0 in 16.16, high word first
        access(&mut device, window(0x81 + note * 2), true, 0);
    }
    access(&mut device, window(0x100), true, 0x1020); // the bytes 0x10, 0x20
    access(&mut device, window(0x101), true, 0x3040);

    access(&mut device, reg::CONFIG, true, 0x8000);
    access(&mut device, reg::MASTER_VOL, true, 255);
    access(&mut device, reg::ch(0, reg::CH_VOLUME_PAN), true, 0xFF00);
    access(&mut device, reg::ch(0, reg::CH_INSTR), true, 0);
    access(&mut device, reg::ch(0, reg::CH_COMMAND), true, 0x8000);
    for _ in 0..10 * 336 {
        let _ = device.poll(BusAssertions::default(), false);
    }

    let heard: Vec<i16> = device
        .core
        .captured
        .iter()
        .map(|frame| frame.0)
        .filter(|l| *l != 0)
        .take(8)
        .collect();
    let level = |byte: i64| (((((byte << 8) * ((4095 * 255) >> 8)) >> 12) * 255) >> 8) as i16;
    let one_cycle = [0x10, 0x20, 0x30, 0x40].map(level);
    assert_eq!(heard, [one_cycle, one_cycle].concat(), "the sample loops");
    assert_eq!(access(&mut device, reg::ch(0, reg::CH_INSTR), false, 0), 0);
}

#[test]
fn the_cpu_reads_effect_active_as_0_in_the_first_clock_of_the_period_the_last_sample_is_sent() {
    let mut device = new_audio_device(Policy {
        capture: true,
        ..Policy::default()
    });
    let sfx = |offset: u16| reg::sfx(0, offset);
    // Five bytes of sample at byte 0x0600, played at 1.0 with the output on
    for (word, value) in [0x1111_u16, 0x2222, 0x3333].into_iter().enumerate() {
        access(&mut device, RAM_WINDOW + 0x300 + word as u16, true, value);
    }
    access(&mut device, reg::CONFIG, true, 0x8000);
    access(&mut device, sfx(reg::SFX_SAMPLE_START), true, 0x0600);
    access(&mut device, sfx(reg::SFX_SAMPLE_LENGTH), true, 5);
    access(&mut device, sfx(reg::SFX_STEP_HI), true, 1);
    access(&mut device, sfx(reg::SFX_VOLUME_PAN), true, 0xFF00);
    // Idle until part way through a period, then write PLAY
    while device.core.clk() % 336 != 100 {
        let _ = device.poll(BusAssertions::default(), false);
    }
    let written = device.core.clk();
    let period = written / 336;
    access(&mut device, sfx(reg::SFX_COMMAND), true, reg::SFX_PLAY);
    // Back to back reads of the status, one in every cycle, as the CPU can make
    let mut seen = Vec::new();
    while device.core.clk() < 30 * 336 {
        let cycle = device.core.clk();
        let request = BusAssertions {
            address: BASE + u32::from(sfx(reg::SFX_STATUS)),
            op: BusOperation::Read,
            bus_access_strobe: true,
            ..BusAssertions::default()
        };
        let response = device.poll(request, true);
        assert!(response.bus_acknowledge);
        seen.push((cycle, response.data));
    }
    let last_period = period + 3 + 4;
    let first_zero = seen
        .iter()
        .find(|s| s.0 > written + 1 && s.1 == 0)
        .unwrap()
        .0;
    assert_eq!(first_zero, last_period * 336);
    let around: Vec<u16> = seen
        .iter()
        .filter(|s| (last_period * 336 - 1..=last_period * 336 + 1).contains(&s.0))
        .map(|s| s.1)
        .collect();
    assert_eq!(around, [reg::SFX_ACTIVE, 0, 0]);
}
