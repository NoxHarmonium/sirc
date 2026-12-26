//! SIRCAS's output on the real `BusPeripheral`: the samples a sink is given must be the same,
//! sample for sample, whether the bus polls the chip on every cycle or only when it must, and they
//! must arrive in time even when the program never touches the chip.

use std::any::Any;
use std::cell::RefCell;
use std::rc::Rc;

use device_sircas::{new_audio_device, AudioDevice, Policy, CLKI_PER_FRAME};
use frontend_base::{AudioSink, StereoSample};
use peripheral_bus::device::{BusAssertions, Cycle, Device};
use peripheral_bus::{new_bus_peripheral, BusPeripheral};
use sirc_umf::core::reg;

const BASE: u32 = 0x0080_0000;
const PERIOD: u32 = CLKI_PER_FRAME;
/// Where the sample bytes are, in the chip's memory.
const SAMPLE_AT: u16 = 0x0400;

/// A bus master that never asks for anything: the program is not using the chip.
struct Idle;

impl Device for Idle {
    fn poll(&mut self, _bus: BusAssertions, _selected: bool) -> BusAssertions {
        BusAssertions::default()
    }
    fn as_any(&mut self) -> &mut dyn Any {
        self
    }
}

#[derive(Clone, Default)]
struct Recorder {
    samples: Rc<RefCell<Vec<StereoSample>>>,
}

impl AudioSink for Recorder {
    fn push_audio(&mut self, samples: &[StereoSample]) {
        self.samples.borrow_mut().extend_from_slice(samples);
    }
}

/// A chip with an effect playing a square wave, set up through the model before it goes on the bus.
fn playing(sink: Option<&Recorder>) -> AudioDevice {
    let mut device = new_audio_device(Policy::default());
    let bytes: Vec<i8> = (0..64).map(|i| if i < 32 { 100 } else { -100 }).collect();
    for (index, pair) in bytes.chunks(2).enumerate() {
        let word = u16::from_be_bytes([pair[0] as u8, pair[1] as u8]);
        device
            .core
            .set_ram_word(usize::from(SAMPLE_AT / 2) + index, word);
    }
    let core = &mut device.core;
    core.reg_write(reg::CONFIG, 0x8000);
    core.reg_write(reg::MASTER_VOL, 255);
    core.reg_write(reg::sfx(0, reg::SFX_SAMPLE_START), SAMPLE_AT);
    core.reg_write(reg::sfx(0, reg::SFX_SAMPLE_LENGTH), 64);
    core.reg_write(reg::sfx(0, reg::SFX_STEP_HI), 1);
    core.reg_write(reg::sfx(0, reg::SFX_STEP_LO), 0);
    core.reg_write(reg::sfx(0, reg::SFX_VOLUME_PAN), 0xFF80);
    core.reg_write(reg::sfx(0, reg::SFX_COMMAND), reg::SFX_PLAY);
    match sink {
        Some(sink) => device.with_output(Box::new(sink.clone())),
        None => device,
    }
}

fn bus_with(device: AudioDevice, eager: bool) -> BusPeripheral {
    let mut bus = new_bus_peripheral(Box::new(Idle));
    bus.set_force_eager(eager);
    bus.map_segment("AUDIO", BASE, 0x1_0000, true, Box::new(device));
    bus
}

fn run(bus: &mut BusPeripheral, cycles: u32) {
    let mut assertions = BusAssertions::default();
    for _ in 0..cycles {
        assertions = bus.poll_all(assertions);
    }
}

#[test]
fn a_chip_nobody_touches_still_makes_a_sample_every_period_on_a_lazy_bus() {
    let recorder = Recorder::default();
    let mut bus = bus_with(playing(Some(&recorder)), false);
    run(&mut bus, PERIOD * 40);
    let samples = recorder.samples.borrow();
    // One for each period boundary passed, less the first (nothing is made before the first
    // period has been mixed) and at most the one the run stopped in the middle of.
    assert!(
        (38..=40).contains(&samples.len()),
        "{} samples in 40 periods",
        samples.len()
    );
    assert!(
        samples.iter().any(|s| s.left != 0 && s.right != 0),
        "the effect is heard"
    );
}

#[test]
fn the_samples_are_the_same_on_a_lazy_bus_as_on_one_that_polls_every_cycle() {
    let (eager_sink, lazy_sink) = (Recorder::default(), Recorder::default());
    let mut eager = bus_with(playing(Some(&eager_sink)), true);
    let mut lazy = bus_with(playing(Some(&lazy_sink)), false);
    run(&mut eager, PERIOD * 60 + 123);
    run(&mut lazy, PERIOD * 60 + 123);
    let (eager, lazy) = (eager_sink.samples.borrow(), lazy_sink.samples.borrow());
    assert!(eager.len() >= 59);
    assert_eq!(*eager, *lazy);
    // And they are what the model makes on its own.
    let mut model = playing(None);
    model.core.set_streaming(true);
    for _ in 0..PERIOD * 60 + 123 {
        model.core.clock();
    }
    let alone: Vec<StereoSample> = model
        .core
        .drain_output()
        .map(|(left, right)| StereoSample { left, right })
        .collect();
    assert_eq!(*eager, alone);
}

#[test]
fn catching_the_chip_up_hands_over_the_samples_made_on_the_way() {
    let recorder = Recorder::default();
    let mut device = playing(Some(&recorder));
    device.catch_up_to(Cycle(u64::from(PERIOD) * 5 + 1));
    // The boundaries at cycles 336 to 1680: one sample each, and none for the first period.
    assert_eq!(recorder.samples.borrow().len(), 5);
}

#[test]
fn a_bus_that_stops_on_a_sample_boundary_has_that_sample_either_way() {
    // The sample is made when cycle `n * PERIOD` runs, so a run of that many cycles and one more
    // differ by one sample, and a lazy bus must agree with an eager one at every stop.
    for periods in [1_u32, 2, 7, 30] {
        for extra in [0_u32, 1, 2, 5] {
            let cycles = PERIOD * periods + extra;
            let (eager_sink, lazy_sink) = (Recorder::default(), Recorder::default());
            let mut eager = bus_with(playing(Some(&eager_sink)), true);
            let mut lazy = bus_with(playing(Some(&lazy_sink)), false);
            run(&mut eager, cycles);
            run(&mut lazy, cycles);
            assert_eq!(
                *eager_sink.samples.borrow(),
                *lazy_sink.samples.borrow(),
                "stopped {extra} cycles after the boundary of period {periods}"
            );
        }
    }
}
