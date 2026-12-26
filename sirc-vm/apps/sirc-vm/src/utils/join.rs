use std::{
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

/// Waits for `handle`'s thread to finish, for at most `timeout`. Returns whether it did.
///
/// A thread that has not finished is left to run: it ends with the process. Used for the debug adapter
/// at shutdown, which sends its last event and then waits for the client to disconnect, which a
/// client that stays connected never does.
#[must_use]
pub fn join_within(handle: JoinHandle<()>, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    while !handle.is_finished() {
        if Instant::now() >= deadline {
            return false;
        }
        thread::sleep(Duration::from_millis(5));
    }
    // It has finished, so this does not wait. A panic in it is not passed on: the VM is over.
    let _ = handle.join();
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;

    #[test]
    fn a_thread_that_finishes_is_joined() {
        let handle = thread::spawn(|| thread::sleep(Duration::from_millis(20)));
        assert!(join_within(handle, Duration::from_secs(5)));
    }

    #[test]
    fn a_thread_that_never_finishes_is_given_up_on_at_the_timeout() {
        let (hold, wait) = channel::<()>();
        let handle = thread::spawn(move || {
            let _ = wait.recv();
        });
        let start = Instant::now();
        assert!(!join_within(handle, Duration::from_millis(100)));
        assert!(start.elapsed() < Duration::from_secs(2));
        drop(hold); // lets the thread end
    }
}
