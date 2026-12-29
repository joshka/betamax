//! What ConPTY, the Windows pseudoconsole, does differently from a Unix PTY.

use std::sync::mpsc::RecvTimeoutError;
use std::time::{Duration, Instant};

use windows_sys::Win32::System::Console::SetConsoleCtrlHandler;

use super::{PtySession, ShellStatus, STARTUP_POLL};

/// How long the terminal must be quiet after the shell exits before it counts as closed.
///
/// The console host writes the program's last output from another process, so some can still be on
/// the way.
const QUIET_AFTER_EXIT: Duration = Duration::from_millis(200);

/// Asks for the cursor position. The console host sends this first, and starts no program until it
/// has an answer.
const CURSOR_POSITION_REQUEST: &[u8] = b"\x1b[6n";
const CURSOR_AT_ORIGIN: &[u8] = b"\x1b[1;1R";

/// Asks for the window to be restored if minimized. Microsoft's packaged console host sends this
/// before anything else.
const RESTORE_WINDOW: &[u8] = b"\x1b[1t";

/// Asks for keys as Windows key events. Both console hosts send this once the cursor position is
/// known.
const KEY_EVENT_REQUEST: &[u8] = b"\x1b[?9001h";

/// A release of Shift, as a Windows key event. It types nothing.
const SHIFT_RELEASE: &[u8] = b"\x1b[16;42;0;0;0;1_";

/// Start of the marker that Betamax adds to prompts.
const PROMPT_MARK: &[u8] = b"\x1b]133;B";

/// Most output to search for [`KEY_EVENT_REQUEST`]. The host sends it within its first few bytes.
const OPENING_LIMIT: usize = 256;

/// The console host's first output, kept until it shows which host this is.
///
/// Later output comes from programs, which must not be mistaken for the host.
pub(super) struct ConsoleHostOpening(Option<Vec<u8>>);

impl ConsoleHostOpening {
    pub(super) fn new() -> Self {
        Self(Some(Vec::new()))
    }

    /// Whether `bytes` complete the request for key events from the host built into Windows.
    fn asks_for_key_events(&mut self, bytes: &[u8]) -> bool {
        let Some(opening) = &mut self.0 else {
            return false;
        };
        opening.extend(bytes.iter().take(OPENING_LIMIT - opening.len()));
        let packaged = opening.starts_with(RESTORE_WINDOW);
        let asked = !packaged && contains(opening, KEY_EVENT_REQUEST);
        if packaged || asked || opening.len() == OPENING_LIMIT {
            self.0 = None;
        }
        asked
    }
}

/// Let `Ctrl+C` interrupt the programs that this process starts.
///
/// A process can be started with `Ctrl+C` ignored, as some shells and CI runners do for background
/// work. Every program it starts inherits that, so a tape's `Ctrl+C` would do nothing.
pub(super) fn let_ctrl_c_interrupt_children() {
    // SAFETY: a null handler with `FALSE` only clears this process's "ignore Ctrl+C" flag.
    unsafe {
        SetConsoleCtrlHandler(None, 0);
    }
}

impl PtySession {
    /// Treat the terminal as closed once the shell has exited and its output has stopped.
    ///
    /// A Unix PTY closes when the last program on it exits. ConPTY stays open for as long as
    /// Betamax holds it, so a wait would otherwise run out its timeout.
    pub(super) fn close_after_exit(&mut self) {
        if self.output_closed || self.shell_status() == ShellStatus::Running {
            return;
        }
        let quiet_since = *self.exited_at.get_or_insert_with(Instant::now);
        self.output_closed = quiet_since.elapsed() >= QUIET_AFTER_EXIT;
    }

    /// Keep the console host built into Windows from holding the last keys typed.
    ///
    /// When keys arrive while a program such as `cmd` starts reading a line, that host can leave
    /// the last of them, often `Enter`, unread until another key event. A person's keyboard sends
    /// one on each key release, but typed text has none, so the tape would wait forever.
    ///
    /// Microsoft's packaged host does not do this, and needs no extra key events.
    pub(super) fn release_held_input(&mut self, bytes: &[u8]) {
        if self.console_host_opening.asks_for_key_events(bytes) {
            self.input.nudge_when_quiet(SHIFT_RELEASE);
        }
    }

    /// Remove the console host's opening request to restore the window.
    ///
    /// Betamax has no window, and the terminal would warn about a sequence no program sent.
    pub(super) fn without_window_request<'a>(&self, bytes: &'a [u8]) -> &'a [u8] {
        if self.console_host_answered {
            return bytes;
        }
        bytes.strip_prefix(RESTORE_WINDOW).unwrap_or(bytes)
    }

    /// Answer the console host's first question if `reply`, from the terminal, does not.
    ///
    /// Custom terminal backends need not answer queries, but no shell starts without this one.
    pub(super) fn answer_console_host(&mut self, bytes: &[u8], reply: &mut Vec<u8>) {
        if self.console_host_answered || !contains(bytes, CURSOR_POSITION_REQUEST) {
            return;
        }
        self.console_host_answered = true;
        if reply.is_empty() {
            reply.extend(CURSOR_AT_ORIGIN);
        }
    }

    /// Answer the console host's first question if nothing has yet, so that it can close.
    ///
    /// On Windows Server 2022, closing the terminal otherwise waits for the answer forever.
    pub(super) fn release_console_host(&mut self) {
        if !self.console_host_answered {
            let _ = self.input.queue(CURSOR_AT_ORIGIN);
        }
    }

    /// Discard shell startup output until the shell is ready for typing, for at most `limit`.
    ///
    /// No terminal model is available to answer the console host or to find the prompt, so this
    /// looks for both in the bytes.
    pub(in crate::runner) fn drain_startup_output(&mut self, limit: Duration) {
        let deadline = Instant::now() + self.startup_limit(limit);
        let mut output = Vec::new();
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return;
            }
            match self.reader.recv_timeout(remaining.min(STARTUP_POLL)) {
                Ok(bytes) => {
                    self.release_held_input(&bytes);
                    output.extend(bytes);
                }
                Err(RecvTimeoutError::Timeout) => {
                    self.close_after_exit();
                    if self.output_closed {
                        return;
                    }
                    continue;
                }
                Err(RecvTimeoutError::Disconnected) => return,
            }
            let mut reply = Vec::new();
            self.answer_console_host(&output, &mut reply);
            if !reply.is_empty() {
                if let Err(error) = self.input.queue(&reply) {
                    tracing::debug!(%error, "failed to answer the console host");
                }
            }
            if self.reports_prompt && contains(&output, PROMPT_MARK) {
                return;
            }
        }
    }
}

fn contains(bytes: &[u8], sequence: &[u8]) -> bool {
    bytes
        .windows(sequence.len())
        .any(|window| window == sequence)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Which of `reads` completes the built-in host's request for key events.
    fn asked_at(reads: &[&[u8]]) -> Option<usize> {
        let mut opening = ConsoleHostOpening::new();
        reads
            .iter()
            .position(|bytes| opening.asks_for_key_events(bytes))
    }

    #[test]
    fn only_the_built_in_hosts_opening_asks_for_key_events() {
        let split: [&[u8]; 3] = [b"\x1b[6n", b"\x1b[?90", b"01h\x1b[?1004h"];
        assert_eq!(asked_at(&split), Some(2));
        assert_eq!(asked_at(&[b"\x1b[1t\x1b[6n", b"\x1b[?9001h"]), None);
        let program_output = [b'x'; OPENING_LIMIT];
        assert_eq!(asked_at(&[&program_output, KEY_EVENT_REQUEST]), None);
    }
}
