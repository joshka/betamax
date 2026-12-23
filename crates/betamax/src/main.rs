//! Betamax command-line entry point.
//!
//! The binary intentionally delegates core behavior to the library crate. CLI modules should handle
//! argument parsing, source loading, and presentation; parsing, execution, rendering, and media
//! writing belong in library modules where they can be tested directly.

use std::ffi::OsString;
use std::path::Path;

use clap::builder::styling::AnsiColor;
use clap::builder::{StyledStr, Styles};
use clap::error::{ContextKind, ContextValue, ErrorKind};
use clap::Parser;
use libghostty_vt::log::{Level, Logger, TracingLogger};
use miette::Result;
use tracing::level_filters::LevelFilter;
use tracing_subscriber::EnvFilter;

mod commands;

use commands::Command;

fn main() -> Result<()> {
    let env_filter = EnvFilter::builder()
        .with_default_directive(LevelFilter::INFO.into())
        .from_env_lossy();
    // libghostty-vt logs routine internals, such as page resizing, at INFO.
    let env_filter = if std::env::var_os(EnvFilter::DEFAULT_ENV).is_none() {
        EnvFilter::new("info,libghostty_vt=warn")
    } else {
        env_filter
    };
    tracing_subscriber::fmt()
        .with_env_filter(env_filter)
        .with_timer(tracing_subscriber::fmt::time::uptime())
        .with_writer(std::io::stderr)
        .init();
    if let Err(error) = libghostty_vt::set_logger(Some(Box::new(TerminalLogger))) {
        tracing::debug!(%error, "failed to install libghostty-vt logger");
    }
    Cli::run()
}

/// Forwards terminal library logs to `tracing`, lowering a routine warning to info.
///
/// Programs often set modes that a terminal lacks, and terminals ignore them. The bash that ships
/// with macOS sets mode 1034 every time it starts. Other warnings, such as a malformed sequence,
/// can explain a wrong recording and stay visible.
struct TerminalLogger;

impl Logger for TerminalLogger {
    fn log(&self, level: Level, scope: &str, message: &str) {
        let level = if level == Level::Warning && message.starts_with("unimplemented mode:") {
            Level::Info
        } else {
            level
        };
        TracingLogger.log(level, scope, message);
    }
}

/// Where the docs list every subcommand and flag.
const CLI_DOCS: &str = "https://www.joshka.net/betamax/reference/tape-reference/#cli-commands";

const HELP_STYLES: Styles = Styles::styled()
    .header(AnsiColor::Blue.on_default().bold())
    .usage(AnsiColor::Blue.on_default().bold())
    .literal(AnsiColor::White.on_default())
    .placeholder(AnsiColor::Green.on_default());

#[derive(Debug, Parser)]
#[command(version, author, about, styles = HELP_STYLES, after_help = format!("Docs: {CLI_DOCS}"))]
/// A terminal application for recording and running shell commands.
///
/// `betamax <FILE>.tape` is shorthand for `betamax run <FILE>.tape`.
pub struct Cli {
    /// Selected subcommand.
    #[command(subcommand)]
    command: Command,
}

impl Cli {
    /// Parse process arguments and run the selected command.
    ///
    /// # Errors
    ///
    /// Returns an error if argument dispatch reaches a subcommand that fails during parsing,
    /// validation, rendering, or output writing.
    pub fn run() -> Result<()> {
        let cli = Cli::try_parse_from(with_run_shorthand(std::env::args_os()))
            .unwrap_or_else(|error| with_version_tip(error).exit());
        cli.command.run()
    }
}

/// Name this version when the command line uses a flag or subcommand it does not have.
///
/// The name may come from the docs of a newer Betamax rather than a typo.
fn with_version_tip(mut error: clap::Error) -> clap::Error {
    let kind = match error.kind() {
        // An extra positional argument is reported the same way, but is not a version problem.
        ErrorKind::UnknownArgument
            if matches!(
                error.get(ContextKind::InvalidArg),
                Some(ContextValue::String(argument)) if argument.starts_with('-')
            ) =>
        {
            "flag"
        }
        ErrorKind::InvalidSubcommand => "command",
        _ => return error,
    };
    let mut tips = match error.get(ContextKind::Suggested) {
        Some(ContextValue::StyledStrs(tips)) => tips.clone(),
        _ => Vec::new(),
    };
    tips.push(StyledStr::from(format!(
        "this is betamax {}; upgrade if the docs list this {kind}:\n       {CLI_DOCS}",
        env!("CARGO_PKG_VERSION")
    )));
    error.insert(ContextKind::Suggested, ContextValue::StyledStrs(tips));
    error
}

/// Expand `betamax <file>.tape ...` to `betamax run <file>.tape ...`.
///
/// Only a first argument with a `.tape` extension is expanded, so a mistyped subcommand still gets
/// clap's "unrecognized subcommand" error, and a file named like a subcommand is never run.
fn with_run_shorthand(args: impl IntoIterator<Item = OsString>) -> Vec<OsString> {
    let mut args: Vec<OsString> = args.into_iter().collect();
    if let Some(first) = args.get(1) {
        let is_tape = Path::new(first)
            .extension()
            .is_some_and(|ext| ext == "tape");
        if is_tape && !first.to_string_lossy().starts_with('-') {
            args.insert(1, OsString::from("run"));
        }
    }
    args
}

#[cfg(test)]
mod tests {
    use super::*;

    fn expand(args: &[&str]) -> Vec<String> {
        with_run_shorthand(args.iter().map(OsString::from))
            .into_iter()
            .map(|arg| arg.into_string().unwrap())
            .collect()
    }

    #[test]
    fn tape_path_runs_the_tape() {
        assert_eq!(
            expand(&["betamax", "demo.tape", "-o", "out.gif"]),
            ["betamax", "run", "demo.tape", "-o", "out.gif"]
        );
        let cli = Cli::try_parse_from(expand(&["betamax", "demo.tape"])).unwrap();
        assert!(matches!(cli.command, Command::Run(_)));
    }

    #[test]
    fn existing_file_without_tape_extension_is_left_alone() {
        let file = std::env::current_exe().unwrap();
        let file = file.to_str().unwrap();
        assert_eq!(expand(&["betamax", file]), ["betamax", file]);
    }

    #[test]
    fn subcommands_flags_and_typos_are_left_alone() {
        for args in [
            &["betamax", "run", "demo.tape"][..],
            &["betamax", "validate", "*.tape"],
            &["betamax", "--help"],
            &["betamax", "rnu"],
            &["betamax"],
        ] {
            assert_eq!(expand(args), args);
        }
        assert!(Cli::try_parse_from(expand(&["betamax", "rnu"])).is_err());
    }
}
