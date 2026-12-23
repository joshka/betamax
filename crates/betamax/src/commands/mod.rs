//! CLI subcommands and dispatch.
//!
//! Each subcommand module owns argument fields and command-specific presentation concerns. This
//! module owns the top-level command enum so `main.rs` can stay focused on process setup and
//! top-level argument parsing.

use clap::Parser;
use miette::Result;

mod completion;
mod errors;
mod list_themes;
mod man;
mod new;
mod run;
mod validate;
mod warnings;

use completion::Completion;
use list_themes::ListThemes;
use man::Man;
use new::New;
use run::Run;
use validate::Validate;

#[derive(Debug, Parser)]
pub enum Command {
    /// Create a new tape file with example tape file contents and documentation
    New(New),

    /// Run a tape file
    Run(Run),

    /// List available themes
    Themes(ListThemes),

    /// Validate a glob file path and parses all the files to ensure they are valid without running
    /// them
    Validate(Validate),

    /// Print a shell completion script
    #[command(visible_alias = "completions")]
    Completion(Completion),

    /// Print the man page, or write one for every command
    Man(Man),
}

impl Command {
    /// Dispatch a parsed subcommand.
    ///
    /// # Errors
    ///
    /// Returns an error if the selected command fails.
    pub fn run(&self) -> Result<()> {
        match self {
            Command::New(command) => command.run()?,
            Command::Run(command) => command.run()?,
            Command::Themes(command) => command.run()?,
            Command::Validate(command) => command.run()?,
            Command::Completion(command) => command.run()?,
            Command::Man(command) => command.run()?,
        }
        Ok(())
    }
}
