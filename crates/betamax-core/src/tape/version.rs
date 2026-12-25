//! The optional `Betamax <version>` line, which names the oldest Betamax that can run a tape.
//!
//! The line is checked while parsing, before later lines are read, so a tape written for a newer
//! Betamax reports its version instead of the first command this one does not know. Nothing at run
//! time depends on it, so it leaves no trace in the parsed [`Tape`](super::Tape).

use miette::MietteDiagnostic;

use super::tokens;
use crate::{DiagnosticCode, Error, Result};

/// Name of the command.
pub(super) const COMMAND: &str = "Betamax";

/// The version that tapes are checked against.
const RUNNING: &str = env!("CARGO_PKG_VERSION");

/// Check the first command line of a tape file, returning whether it is a version line.
///
/// # Errors
///
/// Returns an error when the version is missing or malformed, is newer than this Betamax, or has
/// another command after it.
pub(super) fn check_first_line(line_number: usize, line: &str) -> Result<bool> {
    check(line_number, line, RUNNING)
}

/// Report a version line that is not the first command, or that shares its line.
pub(super) fn misplaced(line_number: usize) -> Error {
    Error::new(
        DiagnosticCode::InvalidSyntax,
        format!(
            "line {line_number}: `Betamax <version>` must be the tape's first command, on its own \
             line"
        ),
    )
}

/// [`check_first_line`] against the `running` version.
fn check(line_number: usize, line: &str, running: &str) -> Result<bool> {
    // The parser reports a line that cannot be split.
    let Ok(tokens) = tokens::split_line(line) else {
        return Ok(false);
    };
    let Some((command, arguments)) = tokens.split_first() else {
        return Ok(false);
    };
    if command.quoted || &**command != COMMAND {
        return Ok(false);
    }
    let Some((needed, rest)) = arguments.split_first() else {
        return Err(Error::new(
            DiagnosticCode::InvalidSyntax,
            format!("line {line_number}: missing Betamax version"),
        ));
    };
    let version = parse_version(needed).ok_or_else(|| {
        Error::new(
            DiagnosticCode::InvalidArgument,
            format!(
                "line {line_number}: Betamax expects a version such as `0.6` or `0.6.1`, got \
                 `{}`",
                needed.text
            ),
        )
    })?;
    // A pre-release such as `0.6.0-rc.1` already has the features of 0.6.0.
    let release = running.split(['-', '+']).next().unwrap_or(running);
    if parse_version(release).is_some_and(|release| version > release) {
        return Err(too_old(line_number, needed, running));
    }
    if !rest.is_empty() {
        return Err(misplaced(line_number));
    }
    Ok(true)
}

/// Parse `major.minor` or `major.minor.patch`, where a missing patch is 0.
fn parse_version(text: &str) -> Option<[u64; 3]> {
    let mut version = [0; 3];
    let mut count = 0;
    for part in text.split('.') {
        // `u64` also parses a leading `+`.
        if !part.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        *version.get_mut(count)? = part.parse().ok()?;
        count += 1;
    }
    (count >= 2).then_some(version)
}

fn too_old(line_number: usize, needed: &str, running: &str) -> Error {
    let message = format!(
        "line {line_number}: this tape needs betamax {needed} or later, but this is betamax \
         {running}"
    );
    // The URL has its own line so terminals do not wrap it.
    let help = "upgrade Betamax:\nhttps://www.joshka.net/betamax/quick-start/#install";
    Error::from(miette::Report::new(
        MietteDiagnostic::new(message).with_help(help),
    ))
    .with_code(DiagnosticCode::BetamaxTooOld)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Tape;

    fn code(source: &str) -> Option<DiagnosticCode> {
        Tape::parse(source).unwrap_err().code()
    }

    #[test]
    fn accepts_the_running_version_and_older() {
        for (needed, running) in [
            ("0.6", "0.6.0"),
            ("0.6", "0.6.3"),
            ("0.6.3", "0.6.3"),
            ("0.6", "1.0.0"),
            ("0.9", "0.10.0"),
            ("0.6", "0.6.0-rc.1"),
        ] {
            let line = format!("Betamax {needed} # comment");
            assert!(check(1, &line, running).unwrap(), "{needed} on {running}");
        }
    }

    #[test]
    fn rejects_newer_versions() {
        for (needed, running) in [
            ("0.7", "0.6.9"),
            ("0.6.1", "0.6.0"),
            ("0.10", "0.9.0"),
            ("1.0", "0.6.0"),
        ] {
            let error = check(1, &format!("Betamax {needed}"), running).unwrap_err();
            assert_eq!(error.code(), Some(DiagnosticCode::BetamaxTooOld));
            assert_eq!(
                error.to_string(),
                format!(
                    "line 1: this tape needs betamax {needed} or later, but this is betamax \
                     {running}"
                )
            );
        }
    }

    #[test]
    fn reports_a_newer_version_before_syntax_it_does_not_know() {
        for source in ["Betamax 999.0\nBogus", "Betamax 999.0 Bogus"] {
            assert_eq!(code(source), Some(DiagnosticCode::BetamaxTooOld));
        }
    }

    #[test]
    fn rejects_malformed_and_misplaced_lines() {
        for version in [
            "1", "v0.6", ">=0.6", "0.6.1.2", "0.", "0.+6", "0.6-rc.1", "''",
        ] {
            let source = format!("Betamax {version}");
            assert_eq!(
                code(&source),
                Some(DiagnosticCode::InvalidArgument),
                "{source}"
            );
        }
        for source in [
            "Betamax",
            "Betamax 0.1 Enter",
            "Enter Betamax 0.1",
            "Enter\nBetamax 0.1",
            "Betamax 0.1\nBetamax 0.1",
            "Betamax@1s 0.1",
        ] {
            assert_eq!(
                code(source),
                Some(DiagnosticCode::InvalidSyntax),
                "{source}"
            );
        }
    }

    #[test]
    fn leaves_no_command_and_keeps_line_numbers() {
        let tape = Tape::parse("# demo\n\nBetamax 0.1\nOutput a.gif\nEnter").unwrap();
        assert_eq!(
            tape.commands,
            Tape::parse("Output a.gif\nEnter").unwrap().commands
        );
        assert_eq!(tape.location(0), Some("line 4"));
        assert_eq!(tape.header_len(), 1);
    }

    #[test]
    fn stays_text_as_an_argument() {
        use crate::tape::{Command, WaitPattern};

        let tape = Tape::parse("Type hello Betamax\nWait Betamax").unwrap();
        assert!(matches!(&tape.commands[0], Command::Type { text, .. } if text == "hello Betamax"));
        assert!(matches!(
            &tape.commands[1],
            Command::Wait { pattern: Some(WaitPattern::Contains(text)), .. } if text == "Betamax"
        ));
    }
}
