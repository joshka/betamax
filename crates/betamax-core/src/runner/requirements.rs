//! Preflight checks for tape-level requirements.

use crate::program::find_on_path;
use crate::tape::{Command, Tape};
use crate::{DiagnosticCode, Error};

/// Validate all `Require` commands, wherever they appear, before any PTY side effects occur.
///
/// # Errors
///
/// Returns the index of the first `Require` whose program is missing, with its error.
pub(super) fn validate_required_programs(tape: &Tape) -> Result<(), (usize, crate::Error)> {
    for (index, command) in tape.commands.iter().enumerate() {
        if let Command::Require(program) = command {
            if find_on_path(program).is_none() {
                let error = Error::new(
                    DiagnosticCode::ProgramNotFound,
                    format!("required program was not found on PATH: {program}"),
                );
                return Err((index, error));
            }
        }
    }
    Ok(())
}
