//! A song from ERENCE on the real bus: what the chip plays when the song's image is loaded and its
//! registers written must be the audio ERENCE plays as its preview, sample for sample, and the same
//! on a lazy bus as on one that polls every cycle.
//!
//! The example `examples/erence` makes the same comparison for a program on the CPU, where the CPU
//! starts the chip at some clock and the two differ in phase. Here the chip is set up before the
//! first clock, so they must be identical.

use std::any::Any;
use std::cell::RefCell;
use std::rc::Rc;

use device_audio::{new_audio_device, Policy, CLKI_PER_FRAME};
use frontend::{AudioSink, StereoSample};
use peripheral_bus::device::{BusAssertions, Device};
use peripheral_bus::new_bus_peripheral;
use sirc_umf::compile::{compile, render, RenderOpts};
use sirc_umf::song::{Song, CHANNELS};

const BASE: u32 = 0x0080_0000;
/// The song the example plays: it does not loop, so its render ends with the tail.
const DEMO: &str = include_str!("../../../examples/erence/demo.erence");
/// Periods to compare: about a second and a half, which has every channel playing.
const PERIODS: u32 = 48_000;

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
struct Recorder(Rc<RefCell<Vec<StereoSample>>>);

impl AudioSink for Recorder {
    fn push_audio(&mut self, samples: &[StereoSample]) {
        self.0.borrow_mut().extend_from_slice(samples);
    }
}

fn demo() -> Song {
    Song::from_text(DEMO, None).expect("the demo song reads").0
}

/// The song loaded into a chip on the bus, played for `PERIODS` periods.
fn on_the_bus(eager: bool) -> Vec<StereoSample> {
    let image = compile(&demo(), [false; CHANNELS]).expect("the demo song compiles");
    let mut device = new_audio_device(Policy::default());
    image.load_into(&mut device.core);
    let recorder = Recorder::default();
    let device = device.with_output(Box::new(recorder.clone()));
    let mut bus = new_bus_peripheral(Box::new(Idle));
    bus.set_force_eager(eager);
    bus.map_segment("AUDIO", BASE, 0x1_0000, true, Box::new(device));
    let mut assertions = BusAssertions::default();
    for _ in 0..u64::from(PERIODS) * u64::from(CLKI_PER_FRAME) {
        assertions = bus.poll_all(assertions);
    }
    let samples = recorder.0.borrow().clone();
    samples
}

#[test]
fn the_chip_on_the_bus_plays_what_the_editor_previews() {
    let heard = on_the_bus(false);
    let preview = render(&demo(), &RenderOpts::default(), false).expect("the demo song renders");
    assert!(
        heard.len() + 2 >= usize::try_from(PERIODS).unwrap(),
        "{}",
        heard.len()
    );
    assert!(
        heard.iter().any(|s| s.left.unsigned_abs() > 1000),
        "the song is audible"
    );
    // Both give a frame for every period boundary, from the first
    for (n, (got, want)) in heard.iter().zip(&preview.frames).enumerate() {
        assert_eq!((got.left, got.right), *want, "sample {n}");
    }
}

#[test]
fn a_song_sounds_the_same_on_a_lazy_bus_as_on_one_that_polls_every_cycle() {
    assert_eq!(on_the_bus(false), on_the_bus(true));
}
