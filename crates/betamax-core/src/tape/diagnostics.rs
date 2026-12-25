//! Advisory diagnostics for tapes.
//!
//! Parse warnings flag VHS tape patterns that Betamax accepts for compatibility but that do not do
//! what their position suggests. Run warnings flag commands that had no effect. Neither changes
//! whether the tape succeeds.

use std::fmt;
use std::path::PathBuf;

use crate::DiagnosticCode;

/// A non-fatal warning about tape authoring.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TapeWarning {
    /// Where the command came from: `line 4`, or for a sourced tape,
    /// `setup.tape line 2, sourced at demo.tape line 1`.
    pub location: String,
    /// Warning category and structured warning data.
    pub kind: TapeWarningKind,
}

/// Category and structured data for a tape warning.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum TapeWarningKind {
    /// A `Set` that cannot change partway through a tape follows a runtime command.
    LateSetting {
        /// Setting name.
        key: String,
        /// What Betamax does with the setting.
        effect: LateSettingEffect,
    },
    /// An `Env` follows a runtime command; it still applies from shell start.
    LateEnv {
        /// Environment variable name.
        key: String,
    },
    /// A `Require` follows a runtime command; it is still checked before the shell starts.
    LateRequire {
        /// Required program.
        program: String,
    },
    /// An `Output` in a sourced tape is dropped so it cannot replace the parent's outputs.
    SourcedOutputIgnored {
        /// Output path from the sourced tape.
        path: PathBuf,
    },
    /// A `Type` command has several strings, which are joined with one space.
    TypeJoinedStrings {
        /// Number of strings on the command.
        strings: usize,
        /// The joined text that is typed.
        text: String,
    },
    /// A button press or wheel command sent nothing because mouse reporting was off.
    ///
    /// Only a run can find this, so it goes to [`Runner::with_warnings`], not the parser.
    ///
    /// [`Runner::with_warnings`]: crate::Runner::with_warnings
    MouseReportingOff {
        /// The command as written in tape syntax, such as `MouseDown Left`.
        command: String,
        /// Whether an earlier command was already reported; later ones are omitted.
        repeat: bool,
    },
    /// Recorded frames passed their memory budget, so older ones are kept in a temporary file.
    ///
    /// Only a run can find this, so it goes to [`Runner::with_warnings`], not the parser.
    ///
    /// [`Runner::with_warnings`]: crate::Runner::with_warnings
    FramesSpilled {
        /// The memory budget, such as `1 GB`.
        budget: String,
        /// Directory of the temporary file.
        directory: PathBuf,
    },
    /// A GIF has visibly wrong colors because the recording has more than a GIF can hold.
    ///
    /// Only a run can find this, so it goes to [`Runner::with_warnings`], not the parser.
    ///
    /// [`Runner::with_warnings`]: crate::Runner::with_warnings
    GifColorsLost {
        /// The GIF that was written.
        path: PathBuf,
        /// Percent of the worst frame's pixels whose color is visibly off.
        percent: u8,
    },
    /// A wait pattern has flags after its closing slash, so the slashes and flags are part of it.
    TrailingRegexFlags {
        /// The pattern as written, such as `/ready/i`.
        pattern: String,
        /// The pattern with inline flags, such as `/(?i)ready/`.
        suggestion: String,
    },
}

impl TapeWarningKind {
    /// Stable code for this kind of warning, documented on the website.
    pub fn code(&self) -> DiagnosticCode {
        match self {
            Self::LateSetting { .. } => DiagnosticCode::LateSetting,
            Self::LateEnv { .. } => DiagnosticCode::LateEnv,
            Self::LateRequire { .. } => DiagnosticCode::LateRequire,
            Self::SourcedOutputIgnored { .. } => DiagnosticCode::SourcedOutputIgnored,
            Self::TypeJoinedStrings { .. } => DiagnosticCode::TypeJoinedStrings,
            Self::MouseReportingOff { .. } => DiagnosticCode::MouseReportingOff,
            Self::FramesSpilled { .. } => DiagnosticCode::FramesSpilled,
            Self::GifColorsLost { .. } => DiagnosticCode::GifColorsLost,
            Self::TrailingRegexFlags { .. } => DiagnosticCode::TrailingRegexFlags,
        }
    }
}

/// What Betamax does with a `Set` that follows runtime commands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LateSettingEffect {
    /// The setting is ignored, as in VHS.
    Ignored,
    /// The setting applies to the whole tape, as `Set Shell` does in VHS.
    WholeTape,
}

/// How to fix a regex with trailing flags, shared by the warning and the parse error.
pub(super) fn regex_flags_advice(pattern: &str, suggestion: &str) -> String {
    format!("regex flags go inside the pattern: write `{suggestion}` instead of `{pattern}`")
}

impl fmt::Display for TapeWarning {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: ", self.location)?;
        match &self.kind {
            TapeWarningKind::LateSetting {
                key,
                effect: LateSettingEffect::Ignored,
            } => write!(
                f,
                "`Set {key}` after runtime commands is ignored; move it above the first runtime command"
            ),
            TapeWarningKind::LateSetting {
                key,
                effect: LateSettingEffect::WholeTape,
            } => write!(
                f,
                "`Set {key}` after runtime commands applies to the whole tape; move it above the first runtime command"
            ),
            TapeWarningKind::LateEnv { key } => write!(
                f,
                "`Env {key}` after runtime commands applies from shell start; move it above the first runtime command"
            ),
            TapeWarningKind::LateRequire { program } => write!(
                f,
                "`Require {program}` after runtime commands is checked before the shell starts; move it above the first runtime command"
            ),
            TapeWarningKind::SourcedOutputIgnored { path } => write!(
                f,
                "ignoring `Output {}` from sourced tape",
                path.display()
            ),
            TapeWarningKind::TypeJoinedStrings { strings, text } => write!(
                f,
                "`Type` with {strings} strings types them joined by spaces; write one string: `Type {text:?}`"
            ),
            TapeWarningKind::MouseReportingOff {
                command,
                repeat: false,
            } => write!(
                f,
                "`{command}` ignored: mouse reporting is off; if the program is still starting, add `Wait+Screen` first"
            ),
            TapeWarningKind::MouseReportingOff {
                command,
                repeat: true,
            } => write!(f, "`{command}` also ignored; omitting further repeats"),
            TapeWarningKind::FramesSpilled { budget, directory } => write!(
                f,
                "recorded frames passed {budget} of memory; keeping older frames in a temporary file in {} (BETAMAX_FRAME_MEMORY sets the limit)",
                directory.display()
            ),
            TapeWarningKind::GifColorsLost { path, percent } => write!(
                f,
                "{} needs more than GIF's 256 colors: up to {percent}% of a frame is visibly off; add `Set GifDither On` to smooth it, or use WebP to keep every color",
                path.display()
            ),
            TapeWarningKind::TrailingRegexFlags {
                pattern,
                suggestion,
            } => write!(
                f,
                "{}, or quote it to match it as written",
                regex_flags_advice(pattern, suggestion)
            ),
        }
    }
}
