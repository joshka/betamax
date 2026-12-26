//! The recording's text clipboard, shared by the tape and the program.
//!
//! `Copy` sets it, programs read and replace it with OSC 52 or kitty's OSC 5522, and `Paste` types
//! it. The operating system's clipboard is never used, so a recording depends only on the tape
//! and the program.

use std::cell::RefCell;

use libghostty_vt::effect::{
    ClipboardMime, ClipboardRead, ClipboardReplyContent, ClipboardWrite, ClipboardWriteError,
    Replied,
};

/// Clipboard text shared between a session and its terminal callbacks.
///
/// The clipboard, primary, and selection targets all use the same text.
#[derive(Debug, Default)]
pub(super) struct Clipboard {
    text: RefCell<String>,
}

impl Clipboard {
    pub(super) fn text(&self) -> String {
        self.text.borrow().clone()
    }

    pub(super) fn set(&self, text: &str) {
        text.clone_into(&mut self.text.borrow_mut());
    }

    /// Answer a program's read. An empty clipboard still gets a reply, because programs such as
    /// Neovim block until one arrives.
    pub(super) fn answer_read(&self, read: ClipboardRead<'_>) -> Replied {
        let text = self.text.borrow();
        if text.is_empty() {
            return read.reply(Ok(&[])).finish();
        }
        let contents: Vec<_> = read
            .mimes()
            .filter(|mime| is_text(mime))
            .map(|mime| ClipboardReplyContent::new(mime, text.as_bytes()))
            .collect();
        read.reply(Ok(&contents))
            .with_available_mimes(&[ClipboardMime::new(b"text/plain")])
            .finish()
    }

    /// Replace the text with what a program copied. A write without contents clears it; one
    /// without usable text, such as an image, is refused and changes nothing.
    pub(super) fn accept_write(&self, write: ClipboardWrite<'_>) -> Replied {
        let mut contents = write.contents();
        let result = if contents.len() == 0 {
            self.set("");
            Ok(())
        } else if let Some(content) = contents.find(|content| is_text(content.mime)) {
            std::str::from_utf8(content.data)
                .map(|text| self.set(text))
                .map_err(|_| ClipboardWriteError::InvalidData)
        } else {
            Err(ClipboardWriteError::Unsupported)
        };
        write.reply(result).finish()
    }
}

/// Whether a type names plain text, using the names the terminal engine accepts.
fn is_text(mime: &[u8]) -> bool {
    matches!(
        mime,
        b"text/plain" | b"text/plain;charset=utf-8" | b"UTF8_STRING" | b"TEXT" | b"STRING"
    )
}

#[cfg(test)]
mod tests {
    use crate::ghostty::{
        CaptureRequest, GhosttyFrameCapture, GhosttySession, PixelSize, TerminalGrid,
        TerminalTheme, TextSettings,
    };
    use crate::TerminalSession;

    fn session() -> GhosttySession {
        GhosttyFrameCapture
            .open(CaptureRequest {
                canvas: PixelSize::new(160, 80),
                grid: TerminalGrid::new(12, 3),
                text: TextSettings::default(),
                theme: TerminalTheme::default(),
            })
            .unwrap()
    }

    fn reply(session: &mut GhosttySession, query: &str) -> String {
        session.write_vt(query.as_bytes());
        String::from_utf8(session.take_pending_pty_reply()).unwrap()
    }

    #[test]
    fn reads_before_any_copy_get_empty_text() {
        let mut session = session();
        assert_eq!(reply(&mut session, "\x1b]52;c;?\x1b\\"), "\x1b]52;c;\x1b\\");
    }

    #[test]
    fn every_selection_reads_the_tapes_text() {
        let mut session = session();
        session.set_clipboard_text("tape");
        for target in ["c", "p", "s"] {
            assert_eq!(
                reply(&mut session, &format!("\x1b]52;{target};?\x07")),
                format!("\x1b]52;{target};dGFwZQ==\x07")
            );
        }
    }

    #[test]
    fn program_writes_replace_and_clear_the_text() {
        let mut session = session();
        session.set_clipboard_text("tape");
        session.write_vt(b"\x1b]52;c;YXBw\x07");
        assert_eq!(session.clipboard_text().as_deref(), Some("app"));
        assert_eq!(reply(&mut session, "\x1b]52;c;?\x07"), "\x1b]52;c;YXBw\x07");
        session.write_vt(b"\x1b]52;c;\x07");
        assert_eq!(session.clipboard_text().as_deref(), Some(""));
    }

    #[test]
    fn text_that_is_not_utf8_changes_nothing() {
        let mut session = session();
        session.set_clipboard_text("tape");
        session.write_vt(b"\x1b]52;c;/w==\x07");
        assert_eq!(session.clipboard_text().as_deref(), Some("tape"));
    }

    #[test]
    fn kitty_protocol_reads_and_writes_text_but_refuses_images() {
        let mut session = session();
        session.set_clipboard_text("tape");
        // The payloads are the types `text/plain` and `image/png`, and the text `tape`.
        let read = reply(&mut session, "\x1b]5522;type=read;dGV4dC9wbGFpbg==\x1b\\");
        assert!(read.contains("dGFwZQ=="), "{read:?}");

        let write = |session: &mut GhosttySession, mime: &str| {
            reply(
                session,
                &format!(
                    "\x1b]5522;type=write\x1b\\\x1b]5522;type=wdata:mime={mime};YXBw\x1b\\\x1b]\
                     5522;type=wdata\x1b\\"
                ),
            )
        };
        let refused = write(&mut session, "aW1hZ2UvcG5n");
        assert!(refused.contains("status=ENOSYS"), "{refused:?}");
        assert_eq!(session.clipboard_text().as_deref(), Some("tape"));

        let written = write(&mut session, "dGV4dC9wbGFpbg==");
        assert!(written.contains("status=DONE"), "{written:?}");
        assert_eq!(session.clipboard_text().as_deref(), Some("app"));
    }
}
