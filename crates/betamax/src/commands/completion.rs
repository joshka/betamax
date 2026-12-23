//! `betamax completion` command.
//!
//! Scripts are generated from the CLI definition, so they always match the binary that prints them.

use std::io::Write;

use clap::{CommandFactory, Parser};
use clap_complete::Shell;
use miette::{IntoDiagnostic, Result};

use crate::Cli;

#[derive(Debug, Parser)]
#[command(after_help = format!("Docs: {}", crate::CLI_DOCS))]
pub struct Completion {
    /// Shell to generate the script for
    shell: Shell,
}

impl Completion {
    /// Print the completion script to stdout.
    ///
    /// # Errors
    ///
    /// Returns an error if stdout cannot be written.
    pub fn run(&self) -> Result<()> {
        std::io::stdout()
            .write_all(&script(self.shell))
            .into_diagnostic()
    }
}

/// Generate in memory, because `clap_complete` panics when its writer fails.
fn script(shell: Shell) -> Vec<u8> {
    let mut script = Vec::new();
    clap_complete::generate(shell, &mut Cli::command(), "betamax", &mut script);
    script
}

#[cfg(test)]
mod tests {
    use clap::ValueEnum;

    use super::*;

    #[test]
    fn every_shell_completes_subcommands_and_flags() {
        for shell in Shell::value_variants() {
            let script = String::from_utf8(script(*shell)).unwrap();
            for name in ["validate", "failure-dir"] {
                assert!(script.contains(name), "{shell} script lacks {name}");
            }
        }
    }
}
