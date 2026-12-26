use std::time::Instant;

use log::info;

/// Runs frames until the closure says to stop.
///
/// The closure runs the machine up to the end of a frame and returns whether the simulation is over.
/// This loop does not keep time: a frontend that shows frames to a clock (`frontend_base::pacing`) holds
/// each one back until it is due, and with none (headless, or no video) the simulation runs as fast as
/// it can.
pub fn start_loop(mut closure: impl FnMut() -> (bool, u32)) {
    let mut frames: u64 = 0;
    let start_instant = Instant::now();
    loop {
        let (abort, _) = closure();
        frames += 1;

        if abort {
            let elapsed = start_instant.elapsed().as_secs_f64();
            info!("Exiting main loop after {frames} frames in {elapsed}s");
            break;
        }
    }
}
