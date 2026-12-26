//! Escape sequences a program sent that the terminal does not support, for failure reports.
//!
//! Only the kind of each sequence is kept, never its contents. Contents can hold anything a program
//! chooses to send, such as a path, a token, or bytes that would act on the reader's own terminal.

use std::cell::RefCell;
use std::fmt;

use libghostty_vt::effect::UnknownSequence;
use serde::Serialize;

/// Bytes of each sequence libghostty-vt keeps for the callback.
///
/// Enough for an OSC number and the `;` after it. Real OSC numbers have at most five digits.
pub(super) const MAX_BYTES: usize = 8;

/// Different kinds kept per session, so a program sending garbage cannot fill a report.
const MAX_KINDS: usize = 16;

/// Unsupported escape sequences a terminal session received, in the order each kind first appeared.
///
/// The Ghostty session reports OSC and APC sequences. libghostty-vt does not report other kinds,
/// such as unsupported modes, or malformed contents of a sequence it supports.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct UnsupportedSequences {
    /// Each kind of sequence and how often it was sent.
    pub kinds: Vec<UnsupportedSequence>,
    /// Sequences not listed because the session already had too many different kinds.
    pub omitted: usize,
}

/// One kind of unsupported escape sequence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct UnsupportedSequence {
    /// What identifies the sequence, without its contents: `OSC 7400`, `OSC without a number`,
    /// `APC starting with X`, or `APC`. Printable ASCII.
    pub sequence: String,
    /// How many times it was sent.
    pub count: usize,
}

impl fmt::Display for UnsupportedSequence {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.sequence)?;
        if self.count > 1 {
            write!(formatter, " ({} times)", self.count)?;
        }
        Ok(())
    }
}

impl UnsupportedSequences {
    fn add(&mut self, sequence: String) {
        if let Some(seen) = self.kinds.iter_mut().find(|kind| kind.sequence == sequence) {
            seen.count += 1;
        } else if self.kinds.len() < MAX_KINDS {
            self.kinds.push(UnsupportedSequence { sequence, count: 1 });
        } else {
            self.omitted += 1;
        }
    }
}

/// Unsupported sequences shared between a session and its libghostty-vt callback.
#[derive(Debug, Default)]
pub(super) struct UnsupportedLog(RefCell<UnsupportedSequences>);

impl UnsupportedLog {
    /// Count a sequence libghostty-vt reported.
    pub(super) fn record(&self, sequence: UnknownSequence<'_>) {
        let name = match sequence {
            UnknownSequence::Osc {
                content, truncated, ..
            } => osc_name(content, truncated),
            UnknownSequence::Apc { content, .. } => apc_name(content),
            // A kind added by a later engine version.
            _ => return,
        };
        self.0.borrow_mut().add(name);
    }

    pub(super) fn snapshot(&self) -> UnsupportedSequences {
        self.0.borrow().clone()
    }
}

/// Name an OSC by its number, if it has one. Digits that run on into something else are contents.
fn osc_name(content: &[u8], truncated: bool) -> String {
    let digits = content
        .iter()
        .take_while(|byte| byte.is_ascii_digit())
        .count();
    let ends = match content.get(digits) {
        Some(byte) => *byte == b';',
        None => !truncated,
    };
    if digits > 0 && ends {
        format!("OSC {}", String::from_utf8_lossy(&content[..digits]))
    } else {
        "OSC without a number".to_string()
    }
}

/// Name an APC by its first character, which is all that tells most APC protocols apart.
fn apc_name(content: &[u8]) -> String {
    match content.first() {
        Some(byte) if byte.is_ascii_graphic() => {
            format!("APC starting with {}", char::from(*byte))
        }
        _ => "APC".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ghostty::{
        CaptureRequest, GhosttyFrameCapture, GhosttySession, PixelSize, TerminalGrid,
        TerminalTheme, TextSettings,
    };
    use crate::runner::TerminalSession;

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

    fn sent(bytes: &[u8]) -> Vec<String> {
        let mut session = session();
        session.write_vt(bytes);
        let unsupported = session.unsupported_sequences();
        assert_eq!(unsupported.omitted, 0);
        unsupported.kinds.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn lists_each_kind_once_in_first_seen_order() {
        assert_eq!(
            sent(b"\x1b]7400;a\x07\x1b_Xsecret\x1b\\\x1b]7400;b\x1b\\\x1b]7401\x07"),
            ["OSC 7400 (2 times)", "APC starting with X", "OSC 7401"]
        );
    }

    #[test]
    fn supported_sequences_are_not_listed() {
        // Title, hyperlink, iTerm2 variable, kitty graphics query, colors, and cursor movement.
        assert!(sent(
            b"\x1b]2;title\x07\x1b]8;;https://example.com\x07\x1b]1337;SetUserVar=a=Yg==\x07\
              \x1b_Ga=q,i=1,s=1,v=1,f=24;AAAA\x1b\\\x1b[31m\x1b[2;2H"
        )
        .is_empty());
    }

    #[test]
    fn contents_never_reach_the_name() {
        for (bytes, name) in [
            (&b"\x1b]secret\x07"[..], "OSC without a number"),
            (b"\x1b]4111111111111111\x07", "OSC without a number"),
            (b"\x1b]133 secret\x07", "OSC without a number"),
            (b"\x1b]\xff;secret\x07", "OSC without a number"),
            (b"\x1b_ secret\x1b\\", "APC"),
            (b"\x1b_secret\x1b\\", "APC starting with s"),
        ] {
            assert_eq!(sent(bytes), [name], "{bytes:?}");
        }
    }

    #[test]
    fn split_writes_count_once() {
        let mut session = session();
        for byte in b"\x1b]7400;status=busy\x07" {
            session.write_vt(&[*byte]);
        }
        let kinds = session.unsupported_sequences().kinds;
        assert_eq!(kinds.len(), 1);
        assert_eq!(kinds[0].to_string(), "OSC 7400");
    }

    #[test]
    fn different_kinds_are_limited() {
        let mut session = session();
        for number in 0..MAX_KINDS + 3 {
            session.write_vt(format!("\x1b]{};x\x07", 7600 + number).as_bytes());
        }
        // A kind already listed still counts.
        session.write_vt(b"\x1b]7600;x\x07");
        let unsupported = session.unsupported_sequences();
        assert_eq!(unsupported.kinds.len(), MAX_KINDS);
        assert_eq!(unsupported.kinds[0].count, 2);
        assert_eq!(unsupported.omitted, 3);
    }
}
