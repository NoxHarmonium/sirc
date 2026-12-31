//! What the page calls. The module takes no imports: the page writes the images into buffers made
//! here, and reads the picture and the sound out of the module's memory.

use std::cell::RefCell;

use frontend_base::pad::PadButtons;
use peripheral_bus::clock::Region;
use sircle_machine::sample_rate_hz;
use sircnet::service::Stamp;

use crate::sircnet_line::SircnetLine;
use crate::{Console, SaveRam};

#[derive(Default)]
struct State {
    rom: Vec<u8>,
    cartridge: Vec<u8>,
    /// What the save memory holds: filled by the page before the start, and by [`sirc_save`].
    save: Vec<u8>,
    save_address: u32,
    /// What has been posted to SIRCNET, filled by the page before it is plugged in.
    posted: Vec<u8>,
    download: Vec<u8>,
    console: Option<Console>,
    error: String,
}

thread_local!(static STATE: RefCell<State> = RefCell::default());

fn with<T>(work: impl FnOnce(&mut State) -> T) -> T {
    STATE.with(|state| work(&mut state.borrow_mut()))
}

fn console<T: Default>(work: impl FnOnce(&Console) -> T) -> T {
    with(|state| state.console.as_ref().map_or_else(T::default, work))
}

fn buffer(image: &mut Vec<u8>, length: usize) -> *mut u8 {
    image.clear();
    image.resize(length, 0);
    image.as_mut_ptr()
}

/// Room for a ROM image of `length` bytes, for the page to fill.
#[no_mangle]
pub extern "C" fn sirc_rom_buffer(length: usize) -> *mut u8 {
    with(|state| buffer(&mut state.rom, length))
}

/// Room for a cartridge image of `length` bytes.
#[no_mangle]
pub extern "C" fn sirc_cartridge_buffer(length: usize) -> *mut u8 {
    with(|state| buffer(&mut state.cartridge, length))
}

/// Room for the contents of a save memory of `length` bytes at bus address `address`.
#[no_mangle]
pub extern "C" fn sirc_save_buffer(address: u32, length: usize) -> *mut u8 {
    with(|state| {
        state.save_address = address;
        buffer(&mut state.save, length)
    })
}

/// Copies what the save memory holds now into the buffer of [`sirc_save_buffer`], and returns
/// where that is.
#[no_mangle]
pub extern "C" fn sirc_save() -> *const u8 {
    with(|state| {
        if let Some(console) = state.console.as_mut() {
            let contents = console.save_ram();
            state.save.copy_from_slice(&contents);
        }
        state.save.as_ptr()
    })
}

/// Room for `length` bytes of what was posted to SIRCNET before.
#[no_mangle]
pub extern "C" fn sirc_posted_buffer(length: usize) -> *mut u8 {
    with(|state| buffer(&mut state.posted, length))
}

/// Room for the program SIRCNET offers as a download.
#[no_mangle]
pub extern "C" fn sirc_download_buffer(length: usize) -> *mut u8 {
    with(|state| buffer(&mut state.download, length))
}

/// Plugs SIRCNET into the running console, with what is in the two buffers. On failure returns
/// `false`, and the reason is at [`sirc_error`].
#[no_mangle]
pub extern "C" fn sirc_plug_in_sircnet() -> bool {
    with(|state| {
        let download = (!state.download.is_empty()).then(|| state.download.clone());
        let posted = String::from_utf8(state.posted.clone()).map_err(|error| error.to_string());
        let line = posted.and_then(|posted| {
            SircnetLine::new(posted, download).map_err(|error| error.to_string())
        });
        match (line, state.console.as_mut()) {
            (Ok(line), Some(console)) => {
                console.plug_in_sircnet(line);
                true
            }
            (Err(error), _) => {
                state.error = error;
                false
            }
            (Ok(_), None) => false,
        }
    })
}

/// Sets the date and time SIRCNET tells the console.
#[no_mangle]
pub extern "C" fn sirc_clock(month: u8, day: u8, hour: u8, minute: u8) {
    with(|state| {
        if let Some(sircnet) = state.console.as_mut().and_then(Console::sircnet) {
            sircnet.set_clock(Stamp {
                month,
                day,
                hour,
                minute,
            });
        }
    });
}

/// Copies everything posted to SIRCNET into the buffer of [`sirc_posted_buffer`], and returns where
/// that is. Its length is at [`sirc_posted_length`].
#[no_mangle]
pub extern "C" fn sirc_posted() -> *const u8 {
    with(|state| {
        if let Some(sircnet) = state.console.as_mut().and_then(Console::sircnet) {
            state.posted = sircnet.added().as_bytes().to_vec();
        }
        state.posted.as_ptr()
    })
}

#[no_mangle]
pub extern "C" fn sirc_posted_length() -> usize {
    with(|state| state.posted.len())
}

/// Switches on with the images in the buffers; an empty one is not fitted. On failure returns
/// `false`, and the reason is at [`sirc_error`].
#[no_mangle]
pub extern "C" fn sirc_start() -> bool {
    // A panic ends the module, so keep its message where the page can still read it.
    std::panic::set_hook(Box::new(|panic| {
        STATE.with(|state| {
            if let Ok(mut state) = state.try_borrow_mut() {
                state.error = panic.to_string();
            }
        });
    }));
    with(|state| {
        let fitted = |image: &[u8]| (!image.is_empty()).then(|| image.to_vec());
        let save = (!state.save.is_empty()).then(|| SaveRam {
            address: state.save_address,
            contents: state.save.clone(),
        });
        match Console::new(fitted(&state.rom), fitted(&state.cartridge), save) {
            Ok(console) => {
                state.console = Some(console);
                true
            }
            Err(error) => {
                state.error = error;
                false
            }
        }
    })
}

/// Runs one frame. `pad1` and `pad2` are the switches held, or negative for an empty port. Returns
/// `false` if there is no console or the program has stopped it.
#[no_mangle]
pub extern "C" fn sirc_run_frame(pad1: i32, pad2: i32) -> bool {
    let pad = |held: i32| u16::try_from(held).ok().map(PadButtons);
    // The console is taken out while it runs, so that the panic hook can still write.
    let Some(mut console) = with(|state| state.console.take()) else {
        return false;
    };
    let running = console.run_frame([pad(pad1), pad(pad2)]);
    with(|state| state.console = Some(console));
    running
}

#[no_mangle]
pub extern "C" fn sirc_width() -> usize {
    console(|c| c.size().0)
}

#[no_mangle]
pub extern "C" fn sirc_height() -> usize {
    console(|c| c.size().1)
}

#[no_mangle]
pub extern "C" fn sirc_picture() -> usize {
    console(|c| c.picture().0 as usize)
}

#[no_mangle]
pub extern "C" fn sirc_sound() -> usize {
    console(|c| c.sound().0 as usize)
}

/// How many values are at [`sirc_sound`].
#[no_mangle]
pub extern "C" fn sirc_sound_length() -> usize {
    console(|c| c.sound().1)
}

/// The rate of the sound, which the page may ask for before [`sirc_start`]: the console is an NTSC
/// one.
#[no_mangle]
pub const extern "C" fn sirc_sample_rate() -> u32 {
    sample_rate_hz(Region::Ntsc)
}

#[no_mangle]
pub extern "C" fn sirc_frame_rate() -> f64 {
    console(Console::frame_rate_hz)
}

#[no_mangle]
pub extern "C" fn sirc_error() -> *const u8 {
    with(|state| state.error.as_ptr())
}

#[no_mangle]
pub extern "C" fn sirc_error_length() -> usize {
    with(|state| state.error.len())
}
