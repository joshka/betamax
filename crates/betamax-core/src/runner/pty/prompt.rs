//! `Wait+Prompt`: waiting for the shell to return to an empty prompt.

use std::time::Duration;

use super::{PollOutcome, PtySession};
use crate::runner::capture::CaptureState;
use crate::runner::settings::Settings;
use crate::runner::{ShellPrompt, TerminalSession};
use crate::tape::{Key, KeyCode};
use crate::{DiagnosticCode, Error, Result};

impl PtySession {
    /// Require a prompt newer than the ones already received, because the tape is about to submit
    /// a line.
    ///
    /// Until the shell echoes what was typed, the cursor is still at the old prompt, which would
    /// look empty. Other input must not count: fish answers `Ctrl+C` by clearing the line without
    /// drawing a new prompt.
    pub(in crate::runner) fn expect_new_prompt(&mut self, terminal: &impl TerminalSession) {
        self.prompts_before_submit = terminal.shell_prompt().count;
    }

    /// Wait until the shell is at an empty prompt while continuing to capture frames.
    ///
    /// This relies on the shell's own markers and never falls back to matching text.
    pub(in crate::runner) fn wait_for_prompt(
        &mut self,
        terminal: &mut impl TerminalSession,
        timeout: Duration,
        settings: &Settings,
        capture: &mut CaptureState,
    ) -> Result<()> {
        let before = self.prompts_before_submit;
        let outcome = self.poll_frames(terminal, timeout, settings, capture, |terminal| {
            let prompt = terminal.shell_prompt();
            Ok(prompt.empty && prompt.count > before)
        })?;
        match outcome {
            PollOutcome::Matched => Ok(()),
            PollOutcome::Closed(status) => Err(Error::new(
                DiagnosticCode::ShellExited,
                format!("shell {status} before returning to a prompt"),
            )),
            PollOutcome::TimedOut => Err(Error::new(
                DiagnosticCode::WaitTimeout,
                format!(
                    "timed out waiting for the shell prompt: {}",
                    timeout_reason(terminal.shell_prompt())
                ),
            )),
        }
    }
}

/// Why a wait for `prompt` ran out of time.
fn timeout_reason(prompt: ShellPrompt) -> &'static str {
    if prompt.count == 0 {
        "the shell has not reported a prompt; Betamax adds prompt markers to bash, zsh, and fish, \
         so use `Wait+Line` or `Wait+Screen` for other programs"
    } else if prompt.full_screen {
        "a full-screen program is running"
    } else {
        "the shell has not returned to an empty prompt"
    }
}

/// Whether typing or pasting `text` submits a line.
pub(in crate::runner) fn text_submits(text: &str) -> bool {
    text.contains(['\r', '\n'])
}

/// Whether `key` submits a line or, like `Ctrl+D`, can leave a nested shell.
pub(in crate::runner) fn key_submits(key: &Key) -> bool {
    let Key::Press { key, modifiers } = key;
    match key {
        KeyCode::Enter => true,
        KeyCode::Char(key) => modifiers.ctrl && matches!(key.to_ascii_lowercase(), 'd' | 'j' | 'm'),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tape::KeyModifiers;

    #[test]
    fn enter_and_ctrl_d_submit_but_ctrl_c_does_not() {
        let press = |key, ctrl| Key::Press {
            key,
            modifiers: KeyModifiers {
                ctrl,
                ..KeyModifiers::default()
            },
        };
        assert!(key_submits(&press(KeyCode::Enter, false)));
        assert!(key_submits(&press(KeyCode::Char('D'), true)));
        assert!(!key_submits(&press(KeyCode::Char('d'), false)));
        assert!(!key_submits(&press(KeyCode::Char('c'), true)));
        assert!(text_submits("ls\n"));
        assert!(!text_submits("ls"));
    }

    #[test]
    fn timeout_reasons_name_the_most_useful_cause() {
        let prompt = |count, full_screen| ShellPrompt {
            count,
            empty: false,
            full_screen,
        };
        assert!(timeout_reason(prompt(0, true)).contains("has not reported a prompt"));
        assert!(timeout_reason(prompt(1, true)).contains("full-screen"));
        assert!(timeout_reason(prompt(1, false)).contains("empty prompt"));
    }
}
