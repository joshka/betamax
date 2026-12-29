//! `betamax new` command.
//!
//! This command writes a starter tape from a bundled template. It exists for VHS CLI familiarity;
//! it does not infer project-specific settings. Unlike VHS, it refuses to replace an existing file
//! unless `--force` is set.

use std::fs::OpenOptions;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

use betamax_core::DiagnosticCode;
use clap::{Parser, ValueHint};
use interpolator::iformat;
use miette::{IntoDiagnostic, Result};

use super::errors::coded;

#[derive(Debug, Parser)]
#[command(after_help = format!("Docs: {}", crate::CLI_DOCS))]
pub struct New {
    /// The tape file to create; `.tape` is added when missing
    #[arg(value_hint = ValueHint::FilePath)]
    name: PathBuf,

    /// Overwrite the tape file if it already exists
    #[arg(long)]
    force: bool,
}

impl New {
    /// Render the bundled template, write it to the requested path, and print that path.
    ///
    /// # Errors
    ///
    /// Returns an error if the target path has no file name, template interpolation fails, the
    /// output file cannot be written, or it already exists and `--force` is not set.
    pub fn run(&self) -> Result<()> {
        let path = tape_path(&self.name)?;
        let contents = contents(&path)?;

        let mut options = OpenOptions::new();
        options.write(true);
        if self.force {
            options.create(true).truncate(true);
        } else {
            // Checking and creating in one step never truncates a file that appears in between.
            options.create_new(true);
        }
        let mut file = match options.open(&path) {
            Err(error) if !self.force && error.kind() == ErrorKind::AlreadyExists => {
                return Err(coded(
                    DiagnosticCode::TapeExists,
                    format!(
                        "{} already exists; use --force to overwrite it",
                        path.display()
                    ),
                ));
            }
            result => result.map_err(|error| {
                coded(
                    DiagnosticCode::OutputWriteFailed,
                    format!("failed to create {}: {error}", path.display()),
                )
            })?,
        };
        file.write_all(contents.as_bytes()).map_err(|error| {
            coded(
                DiagnosticCode::OutputWriteFailed,
                format!("failed to write {}: {error}", path.display()),
            )
        })?;
        println!("wrote {}", path.display());
        Ok(())
    }
}

/// Add `.tape` to a name that does not end in it.
///
/// Any other extension is kept as part of the name, as in VHS, so `v1.2` becomes `v1.2.tape`.
fn tape_path(name: &Path) -> Result<PathBuf> {
    let mut file_name = name
        .file_name()
        .ok_or_else(|| {
            coded(
                DiagnosticCode::InvalidTapeName,
                format!("{} has no file name", name.display()),
            )
        })?
        .to_owned();
    if name.extension().is_none_or(|extension| extension != "tape") {
        file_name.push(".tape");
    }
    Ok(name.with_file_name(file_name))
}

/// Fill in the template, where literal braces are written as `{{` and `}}`.
fn contents(path: &Path) -> Result<String> {
    let template = include_str!("new.tape");
    let name = path
        .file_stem()
        .ok_or_else(|| {
            coded(
                DiagnosticCode::InvalidTapeName,
                format!("{} has no file name", path.display()),
            )
        })?
        .to_string_lossy();
    // Unquoted, a space would end the path and a quote mark would start a string.
    let output = shell_words::quote(&format!("{name}.gif")).into_owned();
    let version = concat!(
        env!("CARGO_PKG_VERSION_MAJOR"),
        ".",
        env!("CARGO_PKG_VERSION_MINOR")
    );
    // In cmd, `echo` is built in rather than a program, and prints any quotes.
    let (program, shell, greeting) = if cfg!(windows) {
        ("cmd", "cmd", "Welcome to Betamax!")
    } else {
        ("echo", "bash", "'Welcome to Betamax!'")
    };
    iformat!(template, output, version, program, shell, greeting).into_diagnostic()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adds_the_tape_extension_when_missing() {
        for (name, expected) in [
            ("demo", "demo.tape"),
            ("demo.tape", "demo.tape"),
            ("demos/demo", "demos/demo.tape"),
            ("demo.txt", "demo.txt.tape"),
            ("v1.2", "v1.2.tape"),
        ] {
            assert_eq!(tape_path(Path::new(name)).unwrap(), Path::new(expected));
        }
        assert!(tape_path(Path::new("..")).is_err());
    }
}
