//! Input to the program on the PTY, written so a program that stops reading cannot hang the tape.
//!
//! The kernel buffers only about a kilobyte of unread PTY input on macOS and a few on Linux, then
//! blocks the writer. A thread does the writing and acknowledges each piece the kernel accepts, so
//! the runner decides how long to wait.

use std::io::{self, Write};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, OnceLock};
use std::thread;
use std::time::Duration;

/// Most bytes written before acknowledging, so a slow reader still shows progress.
const WRITE_CHUNK: usize = 256;

/// How long input must have stopped before the nudge from [`InputWriter::nudge_when_quiet`].
///
/// The nudge has to arrive after the console host has dealt with the input before it, or it could
/// be held too. This is several times what the host needs, and too short to notice in a recording.
const NUDGE_AFTER: Duration = Duration::from_millis(30);

/// Bytes the kernel accepted, or refused with an error.
struct Ack {
    bytes: usize,
    result: io::Result<()>,
}

/// Queue of bytes for the PTY, written in order by a background thread.
pub(super) struct InputWriter {
    queue: Sender<Vec<u8>>,
    acks: Receiver<Ack>,
    /// Bytes queued but not yet acknowledged.
    unacknowledged: usize,
    /// Bytes to write each time input stops, once set.
    #[cfg_attr(not(any(windows, test)), expect(dead_code))]
    nudge: Arc<OnceLock<&'static [u8]>>,
}

/// Input whose acceptance the runner is waiting for.
pub(super) struct PendingInput {
    /// Unacknowledged bytes queued ahead of this input, such as replies to terminal queries.
    ahead: usize,
    /// Bytes of this input not yet accepted.
    pub(super) remaining: usize,
}

/// What happened while waiting for the program to take input.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum InputProgress {
    /// Every byte was accepted.
    Done,
    /// Some bytes were accepted.
    Advanced,
    /// Nothing was accepted within the wait.
    Stalled,
}

impl InputWriter {
    pub(super) fn new(mut writer: Box<dyn Write + Send>) -> Self {
        let (queue, jobs) = mpsc::channel::<Vec<u8>>();
        let (ack_tx, acks) = mpsc::channel();
        let nudge = Arc::new(OnceLock::new());
        let quiet_nudge = Arc::clone(&nudge);
        // A write still blocked when the session ends is left behind here. Closing the writer can
        // block too, because portable-pty sends an end-of-file character as it closes.
        thread::spawn(move || {
            let mut written = false;
            while let Some(job) =
                next_job(&jobs, &mut writer, quiet_nudge.get().filter(|_| written))
            {
                written = true;
                for chunk in job.chunks(WRITE_CHUNK) {
                    let ack = Ack {
                        bytes: chunk.len(),
                        result: writer.write_all(chunk),
                    };
                    if ack_tx.send(ack).is_err() {
                        return;
                    }
                }
            }
        });
        Self {
            queue,
            acks,
            unacknowledged: 0,
            nudge,
        }
    }

    /// From now on, write `bytes` once each time input stops.
    #[cfg(any(windows, test))]
    pub(super) fn nudge_when_quiet(&self, bytes: &'static [u8]) {
        let _ = self.nudge.set(bytes);
    }

    /// Queue bytes behind any already waiting, without waiting for the program to read them.
    ///
    /// # Errors
    ///
    /// Returns an error if the writing thread has stopped.
    pub(super) fn queue(&mut self, bytes: &[u8]) -> io::Result<PendingInput> {
        while let Ok(ack) = self.acks.try_recv() {
            // Only replies are left unawaited. A reply the program can no longer receive is not a
            // tape failure; the next read or input reports a closed terminal.
            self.unacknowledged -= ack.bytes;
        }
        let pending = PendingInput {
            ahead: self.unacknowledged,
            remaining: bytes.len(),
        };
        self.queue
            .send(bytes.to_vec())
            .map_err(|_| io::ErrorKind::BrokenPipe)?;
        self.unacknowledged += bytes.len();
        Ok(pending)
    }

    /// Wait up to `limit` for the kernel to accept more of `pending`.
    ///
    /// # Errors
    ///
    /// Returns the error from writing `pending`, such as `EIO` after the shell exits.
    pub(super) fn wait(
        &mut self,
        pending: &mut PendingInput,
        limit: Duration,
    ) -> io::Result<InputProgress> {
        if pending.remaining == 0 {
            return Ok(InputProgress::Done);
        }
        let ack = match self.acks.recv_timeout(limit) {
            Ok(ack) => ack,
            Err(RecvTimeoutError::Timeout) => return Ok(InputProgress::Stalled),
            Err(RecvTimeoutError::Disconnected) => return Err(io::ErrorKind::BrokenPipe.into()),
        };
        self.unacknowledged -= ack.bytes;
        if pending.ahead > 0 {
            pending.ahead -= ack.bytes;
            return Ok(InputProgress::Advanced);
        }
        ack.result?;
        pending.remaining -= ack.bytes;
        Ok(if pending.remaining == 0 {
            InputProgress::Done
        } else {
            InputProgress::Advanced
        })
    }
}

/// Take the next job, first writing `nudge`, if given, when none comes soon.
///
/// Returns `None` once the session has ended.
fn next_job(
    jobs: &Receiver<Vec<u8>>,
    writer: &mut impl Write,
    nudge: Option<&&'static [u8]>,
) -> Option<Vec<u8>> {
    if let Some(nudge) = nudge {
        match jobs.recv_timeout(NUDGE_AFTER) {
            Ok(job) => return Some(job),
            Err(RecvTimeoutError::Disconnected) => return None,
            // Nobody typed the nudge, so a closed terminal is for the next real input to report.
            Err(RecvTimeoutError::Timeout) => drop(writer.write_all(nudge)),
        }
    }
    jobs.recv().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Sends each write to the test.
    struct Writes(Sender<Vec<u8>>);

    impl Write for Writes {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0.send(bytes.to_vec()).unwrap();
            Ok(bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn a_nudge_follows_input_once_and_is_not_acknowledged() {
        let limit = Duration::from_secs(10);
        let (sender, writes) = mpsc::channel();
        let mut input = InputWriter::new(Box::new(Writes(sender)));
        input.nudge_when_quiet(b"nudge");
        assert!(writes.recv_timeout(NUDGE_AFTER * 5).is_err());
        for text in [b"one", b"two"] {
            let mut pending = input.queue(text).unwrap();
            assert_eq!(
                input.wait(&mut pending, limit).unwrap(),
                InputProgress::Done
            );
            assert_eq!(writes.recv_timeout(limit).unwrap(), text);
            assert_eq!(writes.recv_timeout(limit).unwrap(), b"nudge");
            assert!(writes.recv_timeout(NUDGE_AFTER * 5).is_err());
        }
        assert_eq!(input.unacknowledged, 0);
    }
}
