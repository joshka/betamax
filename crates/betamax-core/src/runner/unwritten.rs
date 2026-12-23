//! Outputs a failed run did not write.
//!
//! A failed run leaves earlier files in place, so an old GIF can pass for the new result. This
//! module remembers what each declared path looked like before the run and, on failure, separates
//! the files that have not changed since then from the ones that do not exist.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde::Serialize;

use crate::media::png_sequence_frame;
use crate::tape::{Command, Tape};

/// The `Output`, `Screenshot`, and `State` paths of a tape as they were before it ran.
pub(super) struct DeclaredOutputs(Vec<(PathBuf, Option<Fingerprint>)>);

impl DeclaredOutputs {
    /// Record every declared path once, in tape order.
    pub(super) fn before_run(tape: &Tape) -> Self {
        let mut outputs: Vec<(PathBuf, Option<Fingerprint>)> = Vec::new();
        for command in &tape.commands {
            let (Command::Output(path) | Command::Screenshot { path, .. } | Command::State(path)) =
                command
            else {
                continue;
            };
            if !outputs.iter().any(|(seen, _)| seen == path) {
                outputs.push((path.clone(), Fingerprint::read(path)));
            }
        }
        Self(outputs)
    }

    /// Compare the declared paths with the disk now. Files changed since the run began are left
    /// out, so a checkpoint captured before the failure is not reported.
    pub(super) fn unwritten(&self) -> UnwrittenOutputs {
        let mut unwritten = UnwrittenOutputs::default();
        for (path, before) in &self.0 {
            match Fingerprint::read(path) {
                None => unwritten.missing.push(path.display().to_string()),
                now if now == *before => unwritten.stale.push(path.display().to_string()),
                Some(_) => {}
            }
        }
        unwritten
    }
}

/// Declared outputs a failed run did not write, as listed in `report.json`.
#[derive(Debug, Clone, Default, Serialize)]
pub(super) struct UnwrittenOutputs {
    /// Files that were there before the run and have not changed.
    stale: Vec<String>,
    /// Paths with no file.
    missing: Vec<String>,
}

impl UnwrittenOutputs {
    /// One line for each kind that has any paths, each ending in a newline.
    pub(super) fn describe(&self) -> String {
        let mut text = String::new();
        for (label, paths) in [
            (
                "these files were not updated and show an earlier run",
                &self.stale,
            ),
            ("these files were not created", &self.missing),
        ] {
            if !paths.is_empty() {
                writeln!(text, "{label}: {}", paths.join(", ")).unwrap();
            }
        }
        text
    }
}

/// Size and modification time, enough to tell whether a file was rewritten.
#[derive(Debug, PartialEq, Eq)]
struct Fingerprint {
    len: u64,
    modified: Option<SystemTime>,
}

impl Fingerprint {
    /// Read the file at `path`, or the first frame of a frame directory.
    ///
    /// Overwriting a file does not change its directory's modification time, so a directory says
    /// nothing about its frames. Every frame sequence rewrites the first frame.
    fn read(path: &Path) -> Option<Self> {
        let metadata = if path.extension().is_none() {
            std::fs::metadata(path.join(png_sequence_frame(0)))
        } else {
            std::fs::metadata(path)
        }
        .ok()?;
        Some(Self {
            len: metadata.len(),
            modified: metadata.modified().ok(),
        })
    }
}
