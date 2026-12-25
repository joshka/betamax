//! Stable names that connect a printed diagnostic to its documentation.

use std::fmt;

/// Documentation page with one heading per code.
const DOCS_PAGE: &str = "https://www.joshka.net/betamax/reference/diagnostics/";

/// Declare the codes once, so [`DiagnosticCode::ALL`] and the printed names cannot miss one.
macro_rules! diagnostic_codes {
    ($($(#[$meta:meta])* $variant:ident => $name:literal,)+) => {
        /// Stable name for a kind of Betamax warning or error, such as `late-setting`.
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
    /// A GIF has visibly wrong colors because the recording has more than a GIF can hold.
    GifColorsLost => "gif-colors-lost",
    /// A wait pattern has flags after its closing slash.
    TrailingRegexFlags => "trailing-regex-flags",
    /// A program named by `Require` is not on `PATH`.
    ProgramNotFound => "program-not-found",
    /// The tape's shell does not exist.
    ShellNotFound => "shell-not-found",
    /// The operating system could not open a terminal or start the shell in it.
    TerminalStartFailed => "terminal-start-failed",
    /// A `Wait` did not match in time.
    WaitTimeout => "wait-timeout",
    /// The shell exited before a `Wait` matched or before the tape finished sending input.
    ShellExited => "shell-exited",
    /// The program stopped reading its input.
    InputStalled => "input-stalled",
    /// A mouse command or cell assertion names a cell outside the terminal.
    OutsideGrid => "outside-grid",
    /// A mouse button was pressed while held, or released while not held.
    MouseButtonState => "mouse-button-state",
    /// `AssertText` did not find its text on the screen.
    TextNotFound => "text-not-found",
    /// `AssertAbsent` found its text on the screen.
    TextNotAbsent => "text-not-absent",
    /// Cells do not have the text or style that an assertion expects.
    CellsMismatch => "cells-mismatch",
    /// The terminal differs from the baseline of an `AssertState`.
    BaselineMismatch => "baseline-mismatch",
    /// The baseline of an `AssertState` is missing or is not valid state JSON.
    BaselineUnreadable => "baseline-unreadable",
    /// `AssertExit` found a different exit status, or the program was killed by a signal.
    WrongExitStatus => "wrong-exit-status",
    /// `AssertExit` ran out of time before the program exited.
    ProgramStillRunning => "program-still-running",
    /// The tape's `Betamax <version>` line names a newer version than this one.
    BetamaxTooOld => "betamax-too-old",
    /// A line starts with something that is not a tape command.
    UnknownCommand => "unknown-command",
    /// A line has unbalanced quotes or is missing an argument.
    InvalidSyntax => "invalid-syntax",
    /// A command has an argument it does not accept.
    InvalidArgument => "invalid-argument",
    /// A wait pattern is not a valid regular expression.
    InvalidRegex => "invalid-regex",
    /// A tape named by `Source` does not exist or cannot be read.
    SourceNotFound => "source-not-found",
    /// A tape named by `Source` is empty or does not have a `.tape` extension.
    SourceInvalid => "source-invalid",
    /// Tapes load each other in a loop, or are nested too deeply.
    SourceCycle => "source-cycle",
    /// A tape that uses `Source` was not read from a file.
    SourceNeedsFile => "source-needs-file",
    /// A `Set` names a setting that does not exist.
    UnknownSetting => "unknown-setting",
    /// A `Set` has a value that the setting does not accept.
    InvalidSetting => "invalid-setting",
    /// Two settings cannot be used together.
    ConflictingSettings => "conflicting-settings",
    /// `Set Theme` names a theme that does not exist.
    ThemeNotFound => "theme-not-found",
    /// A theme cannot be read, or has a value that is not valid.
    InvalidTheme => "invalid-theme",
    /// Padding, margins, and the window leave no room for the terminal.
    NoRoomForTerminal => "no-room-for-terminal",
    /// The image of a `MarginFill` is missing or cannot be read.
    MarginImageUnreadable => "margin-image-unreadable",
    /// A transparent margin was used with an MP4 output.
    Mp4Transparency => "mp4-transparency",
    /// An `Output`, `Screenshot`, or `State` path has an extension Betamax cannot write.
    UnsupportedOutput => "unsupported-output",
    /// A video output needs `ffmpeg`, which is not on `PATH`.
    FfmpegNotFound => "ffmpeg-not-found",
    /// `ffmpeg` could not encode a video.
    FfmpegFailed => "ffmpeg-failed",
    /// A recording is too large or too long for its output format.
    OutputTooLarge => "output-too-large",
    /// An output file could not be written.
    OutputWriteFailed => "output-write-failed",
    /// Recorded frames could not be kept in a temporary file.
    FrameStorageFailed => "frame-storage-failed",
    /// A tape file cannot be read.
    TapeUnreadable => "tape-unreadable",
    /// `betamax new` would replace an existing tape.
    TapeExists => "tape-exists",
    /// `betamax new` was given a path without a file name.
    InvalidTapeName => "invalid-tape-name",
    /// `betamax validate` found no tapes to check.
    NoTapesMatched => "no-tapes-matched",
    /// `betamax validate --strict` found warnings.
    StrictWarnings => "strict-warnings",
    /// `betamax run --publish` is not supported.
    PublishUnsupported => "publish-unsupported",
    /// A custom terminal backend does not support what a tape command needs.
    CaptureUnsupported => "capture-unsupported",
    /// Betamax failed in a way that the tape did not cause.
    InternalError => "internal-error",
}

impl DiagnosticCode {
    /// Find a code by its printed name.
    pub(crate) fn from_name(name: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|code| code.as_str() == name)
    }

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
