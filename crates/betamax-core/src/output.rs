//! Output classification.
//!
//! The tape parser records output paths without interpreting them. This module is the narrow place
//! where paths become output kinds and where commands that need terminal capture are detected.

use std::path::{Path, PathBuf};

use crate::tape::{Command, Tape};
use crate::{DiagnosticCode, Error, Result};

#[derive(Debug, Default)]
pub(crate) struct Outputs {
    /// Extensionless primary outputs, written as numbered PNG frame directories.
    pub(crate) frame_dirs: Vec<PathBuf>,
    /// Animated GIF primary outputs.
    pub(crate) gifs: Vec<PathBuf>,
    /// MP4 primary outputs written through ffmpeg.
    pub(crate) mp4s: Vec<PathBuf>,
    /// Static PNG primary outputs of the final frame.
    pub(crate) pngs: Vec<PathBuf>,
    /// JSON terminal-state primary outputs.
    pub(crate) states: Vec<PathBuf>,
    /// VHS-compatible plain-text outputs (`.txt` and `.ascii`): one viewport snapshot per visible
    /// command.
    pub(crate) texts: Vec<PathBuf>,
    /// WebM primary outputs written through ffmpeg.
    pub(crate) webms: Vec<PathBuf>,
    /// Animated lossless WebP primary outputs.
    pub(crate) webps: Vec<PathBuf>,
    /// Whether a command, rather than a primary output, requires capture.
    ///
    /// Inline `Screenshot`, inline `State`, and `Wait` need terminal state even if the tape does
    /// not request a captured primary output.
    pub(crate) needs_capture: bool,
}

impl Outputs {
    /// Return whether the runner must instantiate libghostty-vt capture.
    pub(crate) fn requires_capture(&self) -> bool {
        self.needs_capture
            || !self.gifs.is_empty()
            || !self.frame_dirs.is_empty()
            || !self.mp4s.is_empty()
            || !self.pngs.is_empty()
            || !self.states.is_empty()
            || !self.texts.is_empty()
            || !self.webms.is_empty()
            || !self.webps.is_empty()
    }

    /// Return whether any output is an animation, which needs every captured frame.
    pub(crate) fn writes_animated_media(&self) -> bool {
        !self.gifs.is_empty()
            || !self.frame_dirs.is_empty()
            || !self.mp4s.is_empty()
            || !self.webms.is_empty()
            || !self.webps.is_empty()
    }

    /// Return primary output paths in the order the runner writes output groups.
    ///
    /// This is deterministic but not necessarily source order; callers should treat it as metadata
    /// about written primary outputs, not as a reconstruction of the tape.
    pub(crate) fn paths(&self) -> Vec<PathBuf> {
        self.gifs
            .iter()
            .chain(&self.mp4s)
            .chain(&self.pngs)
            .chain(&self.states)
            .chain(&self.texts)
            .chain(&self.webms)
            .chain(&self.webps)
            .chain(&self.frame_dirs)
            .cloned()
            .collect()
    }
}

/// Classify all outputs and capture-dependent commands in a tape.
///
/// Unsupported extensions fail before a PTY is spawned. Extensionless `Output` paths mean "write a
/// PNG sequence directory", mirroring VHS behavior.
pub(crate) fn classify_outputs(tape: &Tape) -> Result<Outputs> {
    let mut outputs = Outputs::default();

    for command in &tape.commands {
        match command {
            Command::Output(path) => match extension(path).as_deref() {
                Some("gif") => outputs.gifs.push(path.clone()),
                Some("png") => outputs.pngs.push(path.clone()),
                Some("json") => outputs.states.push(path.clone()),
                Some("txt" | "ascii") => outputs.texts.push(path.clone()),
                Some("webp") => outputs.webps.push(path.clone()),
                Some("webm") => outputs.webms.push(path.clone()),
                Some("mp4") => outputs.mp4s.push(path.clone()),
                Some(ext) => {
                    return Err(Error::new(
                        DiagnosticCode::UnsupportedOutput,
                        format!("unsupported output extension `.{ext}`: {}", path.display()),
                    ));
                }
                None => outputs.frame_dirs.push(path.clone()),
            },
            Command::Screenshot { path, .. } => match extension(path).as_deref() {
                Some("png" | "webp") => outputs.needs_capture = true,
                Some(ext) => {
                    return Err(Error::new(
                        DiagnosticCode::UnsupportedOutput,
                        format!(
                            "Screenshot only supports .png and .webp, got `.{ext}`: {}",
                            path.display()
                        ),
                    ));
                }
                None => {
                    return Err(Error::new(
                        DiagnosticCode::UnsupportedOutput,
                        format!("screenshot path has no extension: {}", path.display()),
                    ));
                }
            },
            Command::State(path) => match extension(path).as_deref() {
                Some("json") => outputs.needs_capture = true,
                Some(ext) => {
                    return Err(Error::new(
                        DiagnosticCode::UnsupportedOutput,
                        format!(
                            "State only supports .json, got `.{ext}`: {}",
                            path.display()
                        ),
                    ));
                }
                None => {
                    return Err(Error::new(
                        DiagnosticCode::UnsupportedOutput,
                        format!("state path has no extension: {}", path.display()),
                    ));
                }
            },
            Command::Wait { .. }
            | Command::Mouse { .. }
            | Command::ScrollViewport { .. }
            | Command::Resize { .. }
            | Command::Assert { .. }
            | Command::AssertExit { .. } => outputs.needs_capture = true,
            _ => {}
        }
    }

    Ok(outputs)
}

/// Return a lowercase extension without the leading dot.
fn extension(path: &Path) -> Option<String> {
    path.extension()
        .and_then(|ext| ext.to_str())
        .map(str::to_ascii_lowercase)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_webp_animation_and_static_screenshots_case_insensitively() {
        let tape = Tape::parse("Output demo.WeBP Screenshot checkpoint.WEBP").unwrap();
        let outputs = classify_outputs(&tape).unwrap();
        assert_eq!(outputs.webps, vec![PathBuf::from("demo.WeBP")]);
        assert_eq!(outputs.paths(), vec![PathBuf::from("demo.WeBP")]);
        assert!(outputs.needs_capture);
        assert!(outputs.requires_capture());
        let screenshot = Tape::parse("Screenshot checkpoint.webp").unwrap();
        assert!(classify_outputs(&screenshot).unwrap().requires_capture());
        for source in [
            "Screenshot checkpoint.gif",
            "Screenshot checkpoint",
            "Output demo.webp2",
        ] {
            assert!(classify_outputs(&Tape::parse(source).unwrap()).is_err());
        }
    }

    #[test]
    fn classifies_webm_output() {
        let tape = Tape::parse("Output demo.webm").unwrap();
        let outputs = classify_outputs(&tape).unwrap();

        assert_eq!(outputs.webms, vec![PathBuf::from("demo.webm")]);
        assert!(outputs.requires_capture());
    }

    #[test]
    fn classifies_json_state_output() {
        let tape = Tape::parse("Output terminal.json State checkpoint.json").unwrap();
        let outputs = classify_outputs(&tape).unwrap();

        assert_eq!(outputs.states, vec![PathBuf::from("terminal.json")]);
        assert!(outputs.requires_capture());
    }

    #[test]
    fn classifies_text_outputs() {
        let tape = Tape::parse("Output demo.txt Output golden.ASCII").unwrap();
        let outputs = classify_outputs(&tape).unwrap();

        assert_eq!(
            outputs.texts,
            vec![PathBuf::from("demo.txt"), PathBuf::from("golden.ASCII")]
        );
        assert!(outputs.requires_capture());
    }

    #[test]
    fn classifies_extensionless_output_as_png_sequence() {
        let tape = Tape::parse("Output frames").unwrap();
        let outputs = classify_outputs(&tape).unwrap();

        assert_eq!(outputs.frame_dirs, vec![PathBuf::from("frames")]);
        assert!(outputs.requires_capture());
    }
}
