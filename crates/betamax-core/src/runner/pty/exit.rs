//! `AssertExit`: waiting for the tape's program to exit and checking its status.

use std::time::{Duration, Instant};

use super::{PtySession, ShellStatus};
use crate::runner::capture::CaptureState;
use crate::runner::settings::Settings;
use crate::runner::TerminalSession;
use crate::shell::DEFAULT_SHELL;
use crate::{DiagnosticCode, Error, Result};

/// Longest to wait for the terminal to close after the program exits.
///
/// Its last output may still be on the way. A background process can hold the terminal open
/// indefinitely, so this cannot wait for the close alone.
const FINAL_OUTPUT_LIMIT: Duration = Duration::from_millis(200);

impl PtySession {
    /// Wait for the tape's program to exit within `timeout`, or `WaitTimeout` when the assertion
    /// sets none, and require `expected` as its status, capturing frames meanwhile.
    ///
    /// This watches the process rather than the terminal closing: a background process can keep
    /// the terminal open after the program exits, and a program can close it and keep running.
    pub(in crate::runner) fn assert_exit(
        &mut self,
        terminal: &mut impl TerminalSession,
        expected: u8,
        timeout: Option<Duration>,
        settings: &Settings,
        capture: &mut CaptureState,
    ) -> Result<()> {
        self.reset_pacing();
        let limit = timeout.unwrap_or(settings.wait_timeout);
        let started = Instant::now();
        let status = loop {
            let status = self.shell_status();
            let remaining = limit.saturating_sub(started.elapsed());
            if status != ShellStatus::Running || remaining.is_zero() {
                break status;
            }
            let slice = remaining.min(settings.capture_interval());
            self.drain_until(terminal, Instant::now() + slice, settings, capture)?;
        };
        if status == ShellStatus::Running {
            self.apply_queued(terminal)?;
        } else {
            self.read_final_output(terminal, settings)?;
        }
        self.drain_until(terminal, Instant::now(), settings, capture)?;

        let source = match timeout {
            Some(_) => "@duration",
            None => "WaitTimeout",
        };
        check_status(&status, expected, &program_name(settings), || {
            if limit.is_zero() {
                format!("(checked once; {source} is 0s)")
            } else {
                format!("after {limit:?} ({source})")
            }
        })
    }

    /// Apply the output an exited program left behind.
    fn read_final_output(
        &mut self,
        terminal: &mut impl TerminalSession,
        settings: &Settings,
    ) -> Result<()> {
        let started = Instant::now();
        while !self.output_closed && started.elapsed() < FINAL_OUTPUT_LIMIT {
            let interval = settings.capture_interval();
            self.read_burst_into(terminal, interval, interval)?;
        }
        Ok(())
    }
}

fn check_status(
    status: &ShellStatus,
    expected: u8,
    program: &str,
    limit: impl FnOnce() -> String,
) -> Result<()> {
    let actual = match status {
        ShellStatus::Exited(code) if *code == u32::from(expected) => return Ok(()),
        ShellStatus::Exited(code) => format!("exited with status {code}"),
        ShellStatus::Signaled(signal) => format!("was killed by a signal ({signal})"),
        ShellStatus::NotStarted | ShellStatus::Running => {
            // Every common shell's name ends this way, and only a shell has commands typed into it.
            let hint = if program.ends_with("sh") {
                "; AssertExit checks the program the tape started. To check a command typed into \
                 it, end the line with `; exit`"
            } else {
                ""
            };
            return Err(Error::new(
                DiagnosticCode::ProgramStillRunning,
                format!(
                    "expected exit status {expected}, but {program} is still running {}{hint}",
                    limit()
                ),
            ));
        }
    };
    Err(Error::new(
        DiagnosticCode::WrongExitStatus,
        format!("expected exit status {expected}, but {program} {actual}"),
    ))
}

fn program_name(settings: &Settings) -> String {
    settings.shell.first().map_or_else(
        || DEFAULT_SHELL.to_string(),
        |program| program.to_string_lossy().into_owned(),
    )
}
