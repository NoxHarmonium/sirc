//! Writing to the host on a thread of its own, so that a reader that is slow or has stopped does
//! not stop the simulation, and what it has not taken yet goes out when it does.

use std::io::{self, ErrorKind, Write};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::thread;
use std::time::Duration;

use log::warn;

/// The most that waits to be written for a reader that is not reading. What comes after is lost.
pub(super) const UNWRITTEN_LIMIT: usize = 0x1_0000;

/// How long a writer waits before it tries again when the host has no room.
const RETRY: Duration = Duration::from_millis(1);

/// What an end has been given to send and has not yet written to the host.
#[derive(Debug, Clone, Default)]
pub struct Unwritten(Arc<(Mutex<usize>, Condvar)>);

impl Unwritten {
    /// Waits until everything has been written, for at most `limit`, and returns whether it was.
    /// The writers are threads, which the end of the process stops part way.
    #[must_use]
    pub fn wait(&self, limit: Duration) -> bool {
        let (count, changed) = &*self.0;
        let (count, _) = changed
            .wait_timeout_while(
                count.lock().unwrap_or_else(PoisonError::into_inner),
                limit,
                |count| *count > 0,
            )
            .unwrap_or_else(PoisonError::into_inner);
        let written = *count == 0;
        drop(count);
        written
    }

    fn update(&self, change: impl FnOnce(usize) -> usize) {
        let (count, changed) = &*self.0;
        let mut count = count.lock().unwrap_or_else(PoisonError::into_inner);
        *count = change(*count);
        changed.notify_all();
        drop(count);
    }
}

/// Hands bytes to the thread that writes them. Dropping it lets the thread write what the host
/// takes at once, and then end.
#[derive(Debug)]
pub(super) struct Writer {
    send: Sender<u8>,
    queued: Arc<AtomicUsize>,
    failed: Arc<AtomicBool>,
    /// Set when this is dropped: no one is left to wait for room.
    abandoned: Arc<AtomicBool>,
    unwritten: Unwritten,
}

impl Writer {
    /// Writes to `out`, which may block or say that it would, counting what waits in `unwritten`.
    pub fn new(out: impl Write + Send + 'static, unwritten: Unwritten) -> Self {
        let (send, receive) = mpsc::channel();
        let writer = Self {
            send,
            queued: Arc::default(),
            failed: Arc::default(),
            abandoned: Arc::default(),
            unwritten,
        };
        let (queued, failed, abandoned, unwritten) = (
            Arc::clone(&writer.queued),
            Arc::clone(&writer.failed),
            Arc::clone(&writer.abandoned),
            writer.unwritten.clone(),
        );
        thread::spawn(move || run(out, &receive, &queued, &failed, &abandoned, &unwritten));
        writer
    }

    /// Queues `byte` without waiting.
    pub fn write(&self, byte: u8) {
        if self.failed() || self.queued.load(Ordering::SeqCst) >= UNWRITTEN_LIMIT {
            return;
        }
        self.queued.fetch_add(1, Ordering::SeqCst);
        self.unwritten.update(|count| count + 1);
        if self.send.send(byte).is_err() {
            self.unwritten.update(|count| count - 1);
        }
    }

    /// Whether writing has failed for good, after which everything is discarded.
    pub fn failed(&self) -> bool {
        self.failed.load(Ordering::SeqCst)
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        self.abandoned.store(true, Ordering::SeqCst);
    }
}

fn run(
    mut out: impl Write,
    receive: &Receiver<u8>,
    queued: &AtomicUsize,
    failed: &AtomicBool,
    abandoned: &AtomicBool,
    unwritten: &Unwritten,
) {
    while let Ok(first) = receive.recv() {
        let mut chunk = vec![first];
        chunk.extend(receive.try_iter());
        if !failed.load(Ordering::SeqCst) {
            if let Err(error) = write_chunk(&mut out, &chunk, abandoned) {
                warn!("Could not write the serial output: {error}");
                failed.store(true, Ordering::SeqCst);
            }
        }
        queued.fetch_sub(chunk.len(), Ordering::SeqCst);
        unwritten.update(|count| count - chunk.len());
    }
}

/// Whether to try again after `error`, having waited if the host had no room.
fn retry(error: &io::Error, abandoned: &AtomicBool) -> bool {
    match error.kind() {
        ErrorKind::WouldBlock if !abandoned.load(Ordering::SeqCst) => {
            thread::sleep(RETRY);
            true
        }
        ErrorKind::Interrupted => true,
        _ => false,
    }
}

fn write_chunk(out: &mut impl Write, mut chunk: &[u8], abandoned: &AtomicBool) -> io::Result<()> {
    while !chunk.is_empty() {
        match out.write(chunk) {
            Ok(0) => return Err(ErrorKind::WriteZero.into()),
            Ok(written) => chunk = &chunk[written..],
            Err(error) if retry(&error, abandoned) => {}
            Err(error) => return Err(error),
        }
    }
    loop {
        match out.flush() {
            Err(error) if retry(&error, abandoned) => {}
            result => return result,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Takes nothing until it is told to, as a full pipe does.
    struct Stopped(Receiver<()>, Sender<Vec<u8>>);

    impl Write for Stopped {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            let _ = self.0.recv();
            let _ = self.1.send(bytes.to_vec());
            Ok(bytes.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    /// Never has room, as a socket whose other end is not reading.
    struct Full;

    impl Write for Full {
        fn write(&mut self, _bytes: &[u8]) -> io::Result<usize> {
            Err(ErrorKind::WouldBlock.into())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn a_dropped_writer_gives_up_on_a_full_host() {
        let unwritten = Unwritten::default();
        let writer = Writer::new(Full, unwritten.clone());
        writer.write(1);
        writer.write(2);
        assert!(!unwritten.wait(Duration::from_millis(10)));
        drop(writer);
        assert!(unwritten.wait(Duration::from_secs(5)));
    }

    #[test]
    fn a_reader_that_has_stopped_does_not_stop_the_sender() {
        let (release, released) = mpsc::channel();
        let (taken, out) = mpsc::channel();
        let unwritten = Unwritten::default();
        let writer = Writer::new(Stopped(released, taken), unwritten.clone());
        for byte in [1, 2, 3] {
            writer.write(byte);
        }
        assert!(!unwritten.wait(Duration::from_millis(10)));
        drop(release);
        assert!(unwritten.wait(Duration::from_secs(5)));
        assert_eq!(out.try_iter().flatten().collect::<Vec<u8>>(), [1, 2, 3]);
    }
}
