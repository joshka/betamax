//! Stable names that connect a printed diagnostic to its documentation.

use std::fmt;

/// Documentation page with one heading per code.
const DOCS_PAGE: &str = "https://www.joshka.net/betamax/reference/diagnostics/";

/// Declare the codes once, so [`DiagnosticCode::ALL`] and the printed names cannot miss one.
macro_rules! diagnostic_codes {
    ($($(#[$meta:meta])* $variant:ident => $name:literal,)+) => {
        /// Stable name for a kind of Betamax warning, such as `late-setting`.
        ///
        /// Match on a code instead of message text, which can change in any release. Several
        /// messages can share a code when they have the same cause and fix. Later releases can add
        /// codes.
        ///
        /// ```
        /// use betamax_core::{DiagnosticCode, Tape};
        ///
        /// # fn main() -> betamax_core::Result<()> {
        /// let mut codes = Vec::new();
        /// let source = "Type 'hi'\nSet FontSize 20";
        /// Tape::parse_with_sources(source, None, &mut |warning| codes.push(warning.kind.code()))?;
        ///
        /// assert_eq!(codes, [DiagnosticCode::LateSetting]);
        /// assert_eq!(codes[0].as_str(), "late-setting");
        /// # Ok(())
        /// # }
        /// ```
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        #[non_exhaustive]
        pub enum DiagnosticCode {
            $($(#[$meta])* $variant,)+
        }

        impl DiagnosticCode {
            /// Every code this version can report.
            pub const ALL: &'static [Self] = &[$(Self::$variant,)+];

            /// The code as printed, such as `late-setting`.
            pub const fn as_str(self) -> &'static str {
                match self {
                    $(Self::$variant => $name,)+
                }
            }
        }
    };
}

diagnostic_codes! {
    /// A `Set` that cannot change partway through a tape follows a runtime command.
    LateSetting => "late-setting",
    /// An `Env` follows a runtime command.
    LateEnv => "late-env",
    /// A `Require` follows a runtime command.
    LateRequire => "late-require",
    /// An `Output` in a sourced tape was dropped.
    SourcedOutputIgnored => "sourced-output-ignored",
    /// A `Type` command has several strings.
    TypeJoinedStrings => "type-joined-strings",
    /// A mouse command sent nothing because the program had not enabled mouse reporting.
    MouseReportingOff => "mouse-reporting-off",
    /// Recorded frames passed their memory budget and moved to a temporary file.
    FramesSpilled => "frames-spilled",
    /// A wait pattern has flags after its closing slash.
    TrailingRegexFlags => "trailing-regex-flags",
}

impl DiagnosticCode {
    /// Web page that explains the code and how to fix its cause.
    pub fn docs_url(self) -> String {
        format!("{DOCS_PAGE}#{self}")
    }
}

impl fmt::Display for DiagnosticCode {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}
