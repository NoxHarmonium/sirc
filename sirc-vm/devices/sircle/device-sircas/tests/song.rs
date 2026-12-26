//! A song from ERENCE on the real bus: what the chip plays when the song's image is loaded and its
//! registers written must be the audio ERENCE plays as its preview, sample for sample, and the same
//! on a lazy bus as on one that polls every cycle.
//!
//! The chip is loaded and started over the bus, as a program does it. The writes that start it are
//! made within one sample period, the one before a multiple of 64, so that the sequencer ticks and
//! envelope updates fall as they do in the preview, a whole number of periods later, and the two
//! must be identical. The example `examples/erence` makes the same comparison for a program on the
//! CPU, which starts the chip at any clock, so there the two differ in phase.

use std::any::Any;
use std::cell::RefCell;
use std::rc::Rc;

use device_sircas::{new_audio_device, Policy, CLKI_PER_FRAME, RAM_WINDOW};
use frontend_base::{AudioSink, StereoSample};
use peripheral_bus::device::{BusAssertions, BusOperation, Device};
use peripheral_bus::new_bus_peripheral;
use sirc_umf::compile::{compile, render, RenderOpts};
use sirc_umf::song::{Song, CHANNELS};

const BASE: u32 = 0x0080_0000;
/// The song the example plays: it does not loop, so its render ends with the tail.
const DEMO: &str = include_str!("../../../../../examples/erence/demo.erence");
/// Periods to run: about a second and a half, which has every channel playing.
const PERIODS: u32 = 48_000;
/// The period at which the chip on the bus is where the preview is at its first.
const START: u32 = 64;

/// Writes the song to the chip: the memory as soon as it can, and then the registers, all of them
/// in the period before `START`.
struct Loader {
    /// Offset in the segment and value, the memory's first.
    writes: Vec<(u16, u16)>,
    memory_words: usize,
    next: usize,
    cycle: u64,
    waiting: bool,
    done: Rc<RefCell<usize>>,
}

impl Device for Loader {
    fn poll(&mut self, bus: BusAssertions, _selected: bool) -> BusAssertions {
        self.cycle += 1;
        if self.waiting && bus.bus_acknowledge {
            self.waiting = false;
            self.next += 1;
            *self.done.borrow_mut() = self.next;
        }
        let Some(&(offset, data)) = self.writes.get(self.next) else {
            return BusAssertions::default();
        };
        // Past the boundary of the period before `START`, by a margin.
        let registers_from = u64::from(START - 1) * u64::from(CLKI_PER_FRAME) + 8;
        if self.next >= self.memory_words && self.cycle < registers_from {
            return BusAssertions::default();
        }
        self.waiting = true;
        BusAssertions {
            address: BASE + u32::from(offset),
            data,
            op: BusOperation::Write,
            bus_access_strobe: true,
            ..BusAssertions::default()
        }
    }
    fn as_any(&mut self) -> &mut dyn Any {
        self
    }
}

#[derive(Clone, Default)]
struct Recorder(Rc<RefCell<Vec<StereoSample>>>);

impl AudioSink for Recorder {
    fn push_audio(&mut self, samples: &[StereoSample]) {
        self.0.borrow_mut().extend_from_slice(samples);
    }
}

fn demo() -> Song {
    Song::from_text(DEMO, None).expect("the demo song reads").0
}

/// The song written into a chip on the bus and played for `PERIODS` periods.
fn on_the_bus(eager: bool) -> Vec<StereoSample> {
    let image = compile(&demo(), [false; CHANNELS]).expect("the demo song compiles");
    let memory = (RAM_WINDOW..).zip(image.words.iter().copied());
    let writes: Vec<(u16, u16)> = memory.chain(image.regs.iter().copied()).collect();
    let count = writes.len();
    let done = Rc::new(RefCell::new(0));
    let loader = Loader {
        writes,
        memory_words: image.words.len(),
        next: 0,
        cycle: 0,
        waiting: false,
        done: Rc::clone(&done),
    };
    let recorder = Recorder::default();
    let device = new_audio_device(Policy::default()).with_output(Box::new(recorder.clone()));
    let mut bus = new_bus_peripheral(Box::new(loader));
    bus.set_force_eager(eager);
    bus.map_segment("AUDIO", BASE, 0x1_0000, true, Box::new(device));
    let mut assertions = BusAssertions::default();
    for cycle in 0..u64::from(PERIODS) * u64::from(CLKI_PER_FRAME) {
        assertions = bus.poll_all(assertions);
        if cycle == u64::from(START) * u64::from(CLKI_PER_FRAME) {
            assert_eq!(*done.borrow(), count, "the chip was loaded in time");
        }
    }
    let samples = recorder.0.borrow().clone();
    samples
}

#[test]
fn the_chip_on_the_bus_plays_what_the_editor_previews() {
    let heard = on_the_bus(false);
    let preview = render(&demo(), &RenderOpts::default(), false).expect("the demo song renders");
    let start = START as usize;
    // Both must have the whole stretch: `zip` would pass over whatever either lacks.
    let compared = PERIODS as usize - start - 2;
    assert!(heard.len() >= start + compared, "{}", heard.len());
    assert!(preview.frames.len() >= compared, "{}", preview.frames.len());
    assert!(
        heard.iter().any(|s| s.left.unsigned_abs() > 1000),
        "the song is audible"
    );
    assert!(
        heard[..start].iter().all(|s| s.left == 0 && s.right == 0),
        "silent until it is started"
    );
    for n in 0..compared {
        let got = heard[start + n];
        assert_eq!((got.left, got.right), preview.frames[n], "sample {n}");
    }
}

#[test]
fn a_song_sounds_the_same_on_a_lazy_bus_as_on_one_that_polls_every_cycle() {
    assert_eq!(on_the_bus(false), on_the_bus(true));
}
