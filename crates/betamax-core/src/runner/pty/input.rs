//! Input to the program on the PTY, written so a program that stops reading cannot hang the tape.
//!
//! The kernel buffers only about a kilobyte of unread PTY input on macOS and a few on Linux, then
//! blocks the writer. A thread does the writing and acknowledges each piece the kernel accepts, so
//! the runner decides how long to wait.

use std::io::{self, Write};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::Duration;

/// Most bytes written before acknowledging, so a slow reader still shows progress.
const WRITE_CHUNK: usize = 256;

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
        // A write still blocked when the session ends is left behind here. Closing the writer can
        // block too, because portable-pty sends an end-of-file character as it closes.
        thread::spawn(move || {
            for job in jobs {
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
        }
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
