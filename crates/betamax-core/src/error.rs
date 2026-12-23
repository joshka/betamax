//! Crate-owned error and result types.
//!
//! Betamax uses `miette` internally for diagnostic construction because tape parsing, process
//! execution, and media writing benefit from contextual messages. Public APIs expose this small
//! wrapper instead of `miette::Report` directly so the crate can evolve its diagnostic backend
//! without making every caller depend on that concrete error type.

use std::error::Error as StdError;
use std::fmt::{self, Display, Formatter};

use miette::{Diagnostic, MietteDiagnostic};

/// Error returned by `betamax-core`.
///
/// The current implementation stores a `miette::Report` so callers still receive the detailed
/// diagnostics produced throughout the parser, runner, renderer, and media writers. Treat the
/// textual representation as user-facing diagnostic text, not as a stable machine-readable format.
#[derive(Debug)]
pub struct Error {
    /// Rich diagnostic report produced by the subsystem that failed.
    report: miette::Report,
    /// Lines shown after the diagnostic, about the run rather than the cause.
    note: Option<String>,
}

impl Error {
    /// Report a tape name this version does not know, such as `command` `MouseTeleport`.
    ///
    /// A tape written for a newer Betamax looks the same as a typo, so the message names the
    /// version and the help mentions upgrading. Use this only for unrecognized names; a known
    /// command or setting with a bad argument is not a version problem.
    pub(crate) fn unknown_name(location: &str, kind: &str, name: &str) -> Self {
        let message = format!(
            "{location}: betamax {} has no {kind} `{name}`",
            env!("CARGO_PKG_VERSION")
        );
        // The URL has its own line so terminals do not wrap it.
        let help = "check the spelling, or upgrade Betamax if the docs list it:\n\
                    https://www.joshka.net/betamax/reference/tape-reference/";
        miette::Report::new(MietteDiagnostic::new(message).with_help(help)).into()
    }

    /// Replace the message, keeping the help.
    pub(crate) fn with_message(&self, message: String) -> Self {
        let mut diagnostic = MietteDiagnostic::new(message);
        diagnostic.help = self.help().map(|help| help.to_string());
        miette::Report::new(diagnostic).into()
    }

    /// Add a note unless the error already has one.
    pub(crate) fn or_note(mut self, note: impl FnOnce() -> String) -> Self {
        self.note = self
            .note
            .or_else(|| Some(note()).filter(|note| !note.is_empty()));
        self
    }
}

impl From<miette::Report> for Error {
    fn from(report: miette::Report) -> Self {
        Self { report, note: None }
    }
}

impl Display for Error {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        Display::fmt(&self.report, formatter)?;
        match &self.note {
            Some(note) => write!(formatter, "\n{note}"),
            None => Ok(()),
        }
    }
}

impl StdError for Error {
    fn source(&self) -> Option<&(dyn StdError + 'static)> {
        self.report.source()
    }
}

impl Diagnostic for Error {
    fn help<'a>(&'a self) -> Option<Box<dyn Display + 'a>> {
        self.report.help()
    }
}

/// Result type returned by `betamax-core`.
pub type Result<T, E = Error> = std::result::Result<T, E>;
