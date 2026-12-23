//! Crate-owned error and result types.
//!
//! Betamax uses `miette` internally for diagnostic construction because tape parsing, process
//! execution, and media writing benefit from contextual messages. Public APIs expose this small
//! wrapper instead of `miette::Report` directly so the crate can evolve its diagnostic backend
//! without making every caller depend on that concrete error type.

use std::error::Error as StdError;
use std::fmt::{self, Display, Formatter};

use miette::{Diagnostic, MietteDiagnostic};

use crate::DiagnosticCode;

/// Error returned by `betamax-core`.
///
/// The current implementation stores a `miette::Report` so callers still receive the detailed
/// diagnostics produced throughout the parser, runner, renderer, and media writers. Treat the
/// textual representation as user-facing diagnostic text, not as a stable machine-readable format.
/// Use [`Error::code`] to tell failures apart.
#[derive(Debug)]
pub struct Error {
    /// Rich diagnostic report produced by the subsystem that failed.
    report: miette::Report,
    /// Kind of failure, documented on the website.
    code: Option<DiagnosticCode>,
    /// Lines shown after the diagnostic, about the run rather than the cause.
    note: Option<String>,
}

impl Error {
    /// Stable code for this kind of failure.
    ///
    /// Every error from [`Tape`](crate::Tape) and [`Runner`](crate::Runner) has one. It is `None`
    /// for an error built from a caller's own report, and for some errors from the lower-level
    /// functions in [`media`](crate::media) and [`ghostty`](crate::ghostty).
    ///
    /// ```
    /// use betamax_core::{DiagnosticCode, Runner, Tape};
    ///
    /// # fn main() -> betamax_core::Result<()> {
    /// let tape = Tape::parse("Set Shell '/nonexistent/shell'\nEnter")?;
    /// let error = Runner::new().run(&tape).unwrap_err();
    /// assert_eq!(error.code(), Some(DiagnosticCode::ShellNotFound));
    /// # Ok(())
    /// # }
    /// ```
    pub fn code(&self) -> Option<DiagnosticCode> {
        self.code
    }

    /// Create an error with a documented code.
    pub(crate) fn new(code: DiagnosticCode, message: impl Into<String>) -> Self {
        Self::from(miette::Report::new(MietteDiagnostic::new(message))).with_code(code)
    }

    /// Set the code, keeping the message and its causes.
    pub(crate) fn with_code(mut self, code: DiagnosticCode) -> Self {
        self.code = Some(code);
        self
    }

    /// Report a tape name this version does not know, such as `command` `MouseTeleport`.
    ///
    /// A tape written for a newer Betamax looks the same as a typo, so the message names the
    /// version and the help mentions upgrading. Use this only for unrecognized names; a known
    /// command or setting with a bad argument is not a version problem.
    pub(crate) fn unknown_name(
        code: DiagnosticCode,
        location: &str,
        kind: &str,
        name: &str,
    ) -> Self {
        let message = format!(
            "{location}: betamax {} has no {kind} `{name}`",
            env!("CARGO_PKG_VERSION")
        );
        // The URL has its own line so terminals do not wrap it.
        let help = "check the spelling, or upgrade Betamax if the docs list it:\n\
                    https://www.joshka.net/betamax/reference/tape-reference/";
        Self::from(miette::Report::new(
            MietteDiagnostic::new(message).with_help(help),
        ))
        .with_code(code)
    }

    /// Set the code unless the error already has one.
    pub(crate) fn or_code(mut self, code: DiagnosticCode) -> Self {
        self.code = self.code.or(Some(code));
        self
    }

    /// Replace the message, keeping the code and the help.
    pub(crate) fn with_message(&self, message: String) -> Self {
        let mut diagnostic = MietteDiagnostic::new(message);
        diagnostic.help = self.help().map(|help| help.to_string());
        Self {
            code: self.code,
            ..miette::Report::new(diagnostic).into()
        }
    }

    /// Start the message with a tape location such as `line 3`, keeping the code and the help.
    ///
    /// Causes join the message, because replacing it would drop them.
    pub(crate) fn at(&self, location: &str) -> Self {
        let mut message = format!("{location}: {self}");
        let mut source = std::error::Error::source(self);
        while let Some(cause) = source {
            message.push_str(&format!(": {cause}"));
            source = cause.source();
        }
        self.with_message(message)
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
        // An `Error` that became a report, such as through `?`, keeps its code on the way back.
        let code = report
            .code()
            .and_then(|code| DiagnosticCode::from_name(&code.to_string()));
        Self {
            report,
            code,
            note: None,
        }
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
    fn code<'a>(&'a self) -> Option<Box<dyn Display + 'a>> {
        self.code.map(|code| Box::new(code) as Box<dyn Display>)
    }

    fn url<'a>(&'a self) -> Option<Box<dyn Display + 'a>> {
        self.code
            .map(|code| Box::new(code.docs_url()) as Box<dyn Display>)
    }

    fn help<'a>(&'a self) -> Option<Box<dyn Display + 'a>> {
        self.report.help()
    }
}

/// Result type returned by `betamax-core`.
pub type Result<T, E = Error> = std::result::Result<T, E>;

#[cfg(test)]
mod tests {
    use miette::WrapErr;

    use super::*;

    #[test]
    fn code_survives_new_messages_and_conversion_to_a_report() {
        let code = DiagnosticCode::WaitTimeout;
        let error = Error::new(code, "timed out").with_message("line 2: timed out".into());
        assert_eq!(error.code(), Some(code));

        let wrapped = Err::<(), _>(error).wrap_err("demo.tape").unwrap_err();
        assert_eq!(wrapped.url().unwrap().to_string(), code.docs_url());
        assert_eq!(Error::from(wrapped).code(), Some(code));

        let fallback = DiagnosticCode::InternalError;
        assert_eq!(
            Error::new(code, "timed out").or_code(fallback).code(),
            Some(code)
        );
        let uncoded = Error::from(miette::miette!("failed"));
        assert_eq!(uncoded.or_code(fallback).code(), Some(fallback));

        let other = miette::miette!(code = "someone::elses", "failed");
        assert_eq!(Error::from(other).code(), None);
    }
}
