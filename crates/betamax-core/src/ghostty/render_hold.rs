//! The frame a synchronized update (DEC private mode 2026) leaves on screen.
//!
//! A terminal keeps showing its last complete frame while a program holds an update, then draws
//! the finished one. libghostty-vt reports the byte where each hold begins, so the frame is
//! rendered there: it is exactly what the program finished before starting the next update. The
//! runner checks the mode only between PTY reads, so without this it would repeat whatever frame
//! it last recorded, which may be older or half-drawn, and an update that ends and is followed by
//! the start of the next within one read would never be recorded at all.

use std::cell::{Cell, RefCell};

use libghostty_vt::Terminal;
use miette::miette;

use super::renderer::RasterRenderer;
use crate::media::Frame;
use crate::Result;

/// Callback state shared with a session. No renderer borrow is held across `vt_write`.
#[derive(Debug)]
pub(super) struct RenderHold {
    /// Cursor visibility of the last capture, used for frames rendered inside the callback.
    cursor: Cell<bool>,
    /// Frame rendered where the current hold began, until a capture records it.
    frame: RefCell<Option<Result<Frame>>>,
}

impl Default for RenderHold {
    fn default() -> Self {
        Self {
            cursor: Cell::new(true),
            frame: RefCell::new(None),
        }
    }
}

impl RenderHold {
    /// Handle the start or end of a hold.
    pub(super) fn changed(
        &self,
        terminal: &Terminal<'_>,
        renderer: &RefCell<RasterRenderer>,
        held: bool,
    ) {
        // A hold that ends before any capture leaves nothing to show; the next capture renders the
        // live screen. Failures cannot unwind through the callback, so they surface at the next
        // capture.
        let frame = held.then(|| self.render(terminal, renderer));
        *self.frame.borrow_mut() = frame;
    }

    /// Remember the cursor visibility a capture used, for frames rendered between captures.
    pub(super) fn set_cursor(&self, cursor_visible: bool) {
        self.cursor.set(cursor_visible);
    }

    /// Whether a hold began since the last capture and its frame is waiting to be recorded.
    pub(super) fn frame_ready(&self) -> bool {
        self.frame.borrow().is_some()
    }

    /// Take the frame rendered where the current hold began.
    pub(super) fn take(&self) -> Option<Result<Frame>> {
        self.frame.take()
    }

    fn render(&self, terminal: &Terminal<'_>, renderer: &RefCell<RasterRenderer>) -> Result<Frame> {
        renderer
            .try_borrow_mut()
            .map_err(|error| miette!("render hold renderer is already borrowed: {error}"))?
            .render(terminal, self.cursor.get())
    }
}
