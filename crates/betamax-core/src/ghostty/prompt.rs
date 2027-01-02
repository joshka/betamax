//! Where the shell last said its prompt ends, from OSC 133 markers.
//!
//! Shells mark the end of a prompt (`B`) and the start of a command's output (`C`). The engine
//! also offers `is_cursor_at_prompt`, but that stays true while the cursor is anywhere on an old
//! prompt's row, including just after `Enter`. Remembering the exact cell where input starts tells
//! an empty prompt from one with a command typed after it.

use std::cell::Cell;

use libghostty_vt::effect::SemanticPromptKind;
use libghostty_vt::screen::Screen;
use libghostty_vt::Terminal;

use crate::runner::ShellPrompt;

/// Callback state shared with a session.
#[derive(Debug, Default)]
pub(super) struct PromptMarks {
    /// Input-start markers received so far.
    count: Cell<u64>,
    /// Cell where input starts, until a command's output or another prompt begins.
    input_start: Cell<Option<(u16, u16)>>,
    /// Whether an empty prompt was resized, and nothing has been typed or marked since.
    resized: Cell<bool>,
}

impl PromptMarks {
    /// Handle a marker, called with the cursor where the marker was received.
    pub(super) fn marked(&self, terminal: &Terminal<'_>, kind: SemanticPromptKind) {
        match kind {
            SemanticPromptKind::InputStart => {
                self.resized.set(false);
                self.count.set(self.count.get() + 1);
                self.input_start.set(cursor(terminal));
            }
            SemanticPromptKind::PromptStart | SemanticPromptKind::OutputStart => {
                self.resized.set(false);
                self.input_start.set(None);
            }
            // Betamax's own marker sends this right after input start; see `crate::shell`.
            _ => {}
        }
    }

    /// Run `resize`, which can move the prompt to another row, and follow an empty prompt there.
    pub(super) fn follow_resize<T>(
        &self,
        terminal: &mut Terminal<'static>,
        resize: impl FnOnce(&mut Terminal<'static>) -> T,
    ) -> T {
        let empty = self.status(terminal).empty;
        let result = resize(terminal);
        if empty {
            self.input_start.set(cursor(terminal));
            self.resized.set(true);
        }
        result
    }

    /// Follow an empty prompt that output has just redrawn after a resize.
    ///
    /// The Windows console host keeps its own copy of the screen. When the window gets taller, it
    /// leaves the prompt on its old row, while this terminal moves it down to show scrollback. The
    /// host then redraws the screen its way, without repeating the prompt's marker.
    pub(super) fn follow_redraw(&self, terminal: &Terminal<'_>) {
        if self.resized.get() {
            self.input_start.set(cursor(terminal));
        }
    }

    /// Stop following redraws, because the tape is typing and its echo also moves the cursor.
    pub(super) fn typed(&self) {
        self.resized.set(false);
    }

    /// Describe the prompt as it is now.
    pub(super) fn status(&self, terminal: &Terminal<'_>) -> ShellPrompt {
        let full_screen = matches!(terminal.active_screen(), Ok(Screen::Alternate));
        let start = self.input_start.get();
        ShellPrompt {
            count: self.count.get(),
            empty: !full_screen && start.is_some() && start == cursor(terminal),
            full_screen,
        }
    }
}

fn cursor(terminal: &Terminal<'_>) -> Option<(u16, u16)> {
    terminal.cursor_x().ok().zip(terminal.cursor_y().ok())
}
