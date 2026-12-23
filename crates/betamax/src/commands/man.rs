//! `betamax man` command.
//!
//! Pages are generated from the CLI definition, one per command, as `man` expects.

use std::io::Write;
use std::path::{Path, PathBuf};

use betamax_core::DiagnosticCode;
use clap::{CommandFactory, Parser, ValueHint};
use miette::{IntoDiagnostic, Result};

use super::errors::coded;
use crate::Cli;

#[derive(Debug, Parser)]
#[command(after_help = format!("Docs: {}", crate::CLI_DOCS))]
pub struct Man {
    /// Write a page for every command into DIR, creating it if needed, instead of printing
    /// betamax(1)
    #[arg(long, short, value_name = "DIR", value_hint = ValueHint::DirPath)]
    output_dir: Option<PathBuf>,
}

impl Man {
    /// Print `betamax(1)`, or write every page to `--output-dir`.
    ///
    /// # Errors
    ///
    /// Returns an error if stdout or the output directory cannot be written.
    pub fn run(&self) -> Result<()> {
        match &self.output_dir {
            Some(dir) => write_pages(dir).map_err(|error| {
                coded(
                    DiagnosticCode::OutputWriteFailed,
                    format!("failed to write man pages to {}: {error}", dir.display()),
                )
            }),
            None => std::io::stdout()
                .write_all(&main_page().into_diagnostic()?)
                .into_diagnostic(),
        }
    }
}

/// Render `betamax(1)` as roff.
fn main_page() -> std::io::Result<Vec<u8>> {
    let mut page = Vec::new();
    clap_mangen::Man::new(Cli::command()).render(&mut page)?;
    Ok(page)
}

/// Write `betamax.1` and a `betamax-<command>.1` for each subcommand.
fn write_pages(dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    // `help` only repeats the other pages.
    clap_mangen::generate_to(Cli::command().disable_help_subcommand(true), dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_a_page_for_every_command() {
        let root = std::env::temp_dir().join(format!("betamax-man-{}", std::process::id()));
        let dir = root.join("share/man1");
        write_pages(&dir).unwrap();
        let has_page = |name: &str| dir.join(format!("{name}.1")).is_file();
        let missing: Vec<_> = Cli::command()
            .get_subcommands()
            .map(|command| format!("betamax-{}", command.get_name()))
            .chain(["betamax".to_string()])
            .filter(|name| !has_page(name))
            .collect();
        std::fs::remove_dir_all(&root).unwrap();
        assert!(missing.is_empty(), "missing pages: {missing:?}");
    }
}
