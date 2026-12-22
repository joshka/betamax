//! `betamax new` command.
//!
//! This command writes a starter tape from a bundled template. It exists for VHS CLI familiarity;
//! it does not inspect the target directory or infer project-specific settings.

use std::fs::write;
use std::path::PathBuf;

use clap::Parser;
use interpolator::iformat;
use miette::{miette, IntoDiagnostic, Result};

#[derive(Debug, Parser)]
pub struct New {
    /// The name of the tape file to create
    name: PathBuf,
}

impl New {
    /// Render the bundled template and write it to the requested path.
    ///
    /// # Errors
    ///
    /// Returns an error if the target path has no file stem, template interpolation fails, or the
    /// output file cannot be written.
    pub fn run(&self) -> Result<()> {
        write(&self.name, self.contents()?).into_diagnostic()?;
        Ok(())
    }

    /// Fill in the template, where literal braces are written as `{{` and `}}`.
    fn contents(&self) -> Result<String> {
        let template = include_str!("new.tape");
        let name = self
            .name
            .file_stem()
            .ok_or(miette!("No file name"))?
            .to_string_lossy();
        iformat!(template, name).into_diagnostic()
    }
}

#[cfg(test)]
mod tests {
    use betamax_core::Tape;

    use super::*;

    #[test]
    fn template_renders_a_valid_tape() {
        let new = New {
            name: PathBuf::from("demos/hello.tape"),
        };
        let contents = new.contents().unwrap();

        assert!(contents.contains("Output hello.gif"));
        assert!(contents.contains(r##"'{"fg":"#7ecf91","bold":true}'"##));
        Tape::parse(&contents).unwrap();
    }
}
