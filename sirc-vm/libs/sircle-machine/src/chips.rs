//! Making the console's own chips and plugging the host into them.

use device_sircada::new_video_device;
use device_sircas::{new_audio_device, CLKI_PER_FRAME};
use device_sircular::{controller::new_standard_pad, new_sircular_device, serial::Endpoint};
use frontend_base::{pad::SharedPad, AudioSink, Frontend};
use peripheral_bus::clock::Region;

use crate::Sircle;

/// SIRCAS, and where its sound goes. A program sees the chip whether or not anyone is listening.
#[derive(Default)]
pub enum Audio {
    /// No sound chip is mapped.
    #[default]
    Absent,
    Unheard,
    Into(Box<dyn AudioSink>),
}

/// Which chips the console has, and what the host connects to them.
#[derive(Default)]
pub struct Chips {
    pub region: Region,
    /// The switches of each controller port, which the host sets. An unset one is an empty port.
    pub pads: [SharedPad; 2],
    /// The far end of serial channels A and B.
    pub serial: [Option<Box<dyn Endpoint>>; 2],
    /// Where SIRCADA's pictures go. With none there is no video chip.
    pub video: Option<Box<dyn Frontend>>,
    pub audio: Audio,
}

/// The samples a second SIRCAS makes: its clock divided by the cycles of a sample period, rounded.
#[must_use]
pub const fn sample_rate_hz(region: Region) -> u32 {
    (region.clki_hz() + CLKI_PER_FRAME / 2) / CLKI_PER_FRAME
}

impl Sircle {
    /// A console with these chips in it and nothing else: put in the images, and anything the
    /// simulator adds, before [`Sircle::map_onto`].
    #[must_use]
    pub fn with_chips(chips: Chips) -> Self {
        let mut sircular = new_sircular_device(chips.region.clki_hz());
        for (port, pad) in chips.pads.into_iter().enumerate() {
            sircular.connect(port, Box::new(new_standard_pad(pad)));
        }
        for (channel, end) in chips.serial.into_iter().enumerate() {
            if let Some(end) = end {
                sircular.connect_serial(channel, end);
            }
        }
        let mut machine = Self {
            sircular: Some(Box::new(sircular)),
            ..Self::default()
        };
        if let Some(host) = chips.video {
            machine.video = Some(Box::new(new_video_device(chips.region, host)));
        }
        machine.audio = match chips.audio {
            Audio::Absent => None,
            Audio::Unheard => Some(Box::new(new_audio_device(device_sircas::Policy::default()))),
            Audio::Into(sink) => Some(Box::new(
                new_audio_device(device_sircas::Policy::default()).with_output(sink),
            )),
        };
        machine
    }
}
