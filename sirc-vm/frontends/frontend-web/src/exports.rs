//! What the page calls. The module takes no imports: the page writes the images into buffers made
//! here, and reads the picture and the sound out of the module's memory.

use std::cell::RefCell;

use frontend_base::pad::PadButtons;
use peripheral_bus::clock::Region;
use sircle_machine::sample_rate_hz;

use crate::Console;

#[derive(Default)]
struct State {
    rom: Vec<u8>,
    cartridge: Vec<u8>,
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
        match Console::new(fitted(&state.rom), fitted(&state.cartridge)) {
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
