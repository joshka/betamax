//! `betamax run` command.
//!
//! The CLI command is intentionally thin: it reads tape source, appends an optional CLI-provided
//! output path, configures the runner, and delegates execution to the library API.

use std::path::{Path, PathBuf};

use betamax_core::media::{MediaProgress, MediaProgressKind, MediaProgressReporter};
use betamax_core::runner::Runner;
use betamax_core::tape::Tape;
use betamax_core::DiagnosticCode;
use clap::ValueHint;
use clap_stdin::FileOrStdin;
use indicatif::{MultiProgress, ProgressBar, ProgressStyle};
use miette::Result;

use super::errors::coded;
use super::warnings::print_tape_warning;

const ANSI_RESET: &str = "\x1b[0m";
const ANSI_BLUE: &str = "\x1b[34m";

#[derive(Debug, clap::Parser)]
#[command(after_help = format!(
    "Environment:\n  BETAMAX_FRAME_MEMORY  Memory for recorded frames before older ones go to disk\n                        [default: 1GB or a tenth of physical memory]\n  BETAMAX_FRAME_DISK    Disk a run may use for recorded frames [default: 4GB]\n  BETAMAX_ENCODE        Decorate frames `during` or `after` the tape\n                        [default: during with 4 or more CPUs]\n\nDocs: {}",
    crate::CLI_DOCS
))]
pub struct Run {
    /// File to read input from, or `-` for stdin
    #[arg(value_hint = ValueHint::FilePath)]
    input: FileOrStdin,

    /// Not supported: Betamax does not upload recordings. Accepted for VHS compatibility
    #[arg(long, short)]
    publish: bool,

    /// Add an output: GIF, animated WebP, PNG, MP4, WebM, JSON, or a frame directory
    #[arg(long, short, value_name = "FILE", value_hint = ValueHint::FilePath)]
    output: Option<PathBuf>,

    /// Do not print progress messages
    #[arg(long, short)]
    quiet: bool,

    /// Write failure bundles under DIR [env: BETAMAX_FAILURE_DIR; default:
    /// target/betamax-failures]
    #[arg(long, value_name = "DIR", value_hint = ValueHint::DirPath)]
    failure_dir: Option<PathBuf>,
}

impl Run {
    /// Execute the command.
    ///
    /// A CLI `--output` path is appended as an `Output` command instead of overriding tape outputs,
    /// so a tape can still write multiple artifacts.
    ///
    /// # Errors
    ///
    /// Returns an error if the input cannot be read, the tape cannot be parsed, runner execution
    /// fails, or a requested output cannot be written.
    pub fn run(&self) -> Result<()> {
        // `--publish` mirrors VHS's flag, but Betamax does not publish recordings.
        if self.publish {
            return Err(coded(DiagnosticCode::PublishUnsupported, "--publish is not supported: Betamax does not upload recordings to a sharing service"));
        }
        if !self.quiet {
            println!(
                "{ANSI_BLUE}betamax {}: running {}{ANSI_RESET}",
                env!("CARGO_PKG_VERSION"),
                self.input.filename()
            );
        }
        let source = self.input.clone().contents().map_err(|error| {
            coded(
                DiagnosticCode::TapeUnreadable,
                format!("failed to read {}: {error}", self.input.filename()),
            )
        })?;
        let tape_path = self
            .input
            .is_file()
            .then(|| Path::new(self.input.filename()));
        let mut tape = Tape::parse_with_sources(&source, tape_path, &mut |warning| {
            if !self.quiet {
                print_tape_warning(self.input.filename(), &warning);
            }
        })?;
        if let Some(output) = &self.output {
            tape.add_output(output.clone());
        }

        let mut runner = Runner::new();
        if self.input.is_file() {
            let tape_dir = Path::new(self.input.filename())
                .parent()
                .unwrap_or(Path::new(""));
            runner = runner.with_tape_dir(tape_dir);
        }
        if let Some(failure_dir) = &self.failure_dir {
            runner = runner.with_failure_dir(failure_dir);
        }
        if !self.quiet {
            let input = self.input.filename().to_owned();
            runner = runner
                .with_warnings(move |warning| print_tape_warning(&input, &warning))
                .with_progress()
                .with_media_progress(CliMediaProgress::default());
        }
        runner.run(&tape)?;
        Ok(())
    }
}

/// One progress bar per output kind, since outputs are written at the same time.
#[derive(Debug, Default)]
struct CliMediaProgress {
    bars: MultiProgress,
    active: Vec<(MediaProgressKind, ProgressBar)>,
}

impl MediaProgressReporter for CliMediaProgress {
    fn report(&mut self, progress: MediaProgress) {
        let index = match self
            .active
            .iter()
            .position(|(kind, _)| *kind == progress.kind)
        {
            Some(index) => index,
            None => {
                let bar = self.bars.add(ProgressBar::new(progress.total as u64));
                bar.set_style(progress_style());
                bar.set_message(progress_label(progress.kind));
                self.active.push((progress.kind, bar));
                self.active.len() - 1
            }
        };
        let bar = &self.active[index].1;
        bar.set_length(progress.total as u64);
        bar.set_position(progress.position as u64);
        if progress.position == progress.total {
            bar.finish_and_clear();
            self.active.remove(index);
        }
    }

    /// Print above the bars, on stdout like the other status lines.
    fn message(&mut self, line: &str) {
        self.bars.suspend(|| println!("{line}"));
    }
}

impl Drop for CliMediaProgress {
    fn drop(&mut self) {
        for (_, bar) in self.active.drain(..) {
            bar.finish_and_clear();
        }
    }
}

fn progress_style() -> ProgressStyle {
    let style = ProgressStyle::with_template(
        "{spinner:.blue} {msg} {pos}/{len} [{bar:32.cyan/blue}] {eta}",
    );
    match style {
        Ok(style) => style.progress_chars("=> "),
        Err(_) => ProgressStyle::default_bar().progress_chars("=> "),
    }
}

fn progress_label(kind: MediaProgressKind) -> &'static str {
    match kind {
        MediaProgressKind::Webp => "encoding webp",
        MediaProgressKind::Gif => "encoding gif",
        MediaProgressKind::GifPalette => "building gif palette",
        MediaProgressKind::PngSequence => "writing frames",
        MediaProgressKind::VideoFrames => "preparing video frames",
        _ => "writing media",
    }
}
