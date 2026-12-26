//! Tape execution orchestration.
//!
//! The runner is the boundary between the parsed tape language and the side-effecting world:
//! spawning a PTY, feeding bytes into libghostty-vt, deciding when to capture frames, and writing
//! requested artifacts. Lower-level concerns such as key byte encoding, shell normalization, output
//! classification, and wait matching live in small modules so this file can focus on sequencing.
//!
//! # Examples
//!
//! ```no_run
//! use betamax_core::runner::Runner;
//! use betamax_core::Tape;
//!
//! # fn main() -> betamax_core::Result<()> {
//! let tape = Tape::parse(
//!     r#"
//! Output /tmp/betamax-state.json
//! Set Shell "bash"
//! Type "printf 'ready\n'"
//! Enter
//! Wait+Screen "ready"
//! "#,
//! )?;
//! let artifacts = Runner::new().run_artifacts(&tape)?;
//!
//! assert_eq!(artifacts.output_paths.len(), 1);
//! assert!(artifacts
//!     .final_state
//!     .unwrap()
//!     .viewport_text
//!     .contains("ready"));
//! # Ok(())
//! # }
//! ```

use std::path::PathBuf;
use std::sync::OnceLock;
use std::thread;
use std::time::{Duration, Instant};

use miette::miette;

use crate::{DiagnosticCode, Error, Result};

mod artifacts;
mod border;
mod canvas;
mod caption;
mod capture;
mod decorator;
mod failure;
mod insets;
mod keyboard_overlay;
mod margin;
mod media_writers;
mod mouse_pointer;
mod oklch;
mod presentation;
mod preset;
mod pty;
mod requirements;
mod settings;
mod shadow;
mod text_output;
mod unwritten;
mod window;
mod window_layer;
mod window_shape;
mod window_title;

#[doc(inline)]
pub use artifacts::RunArtifacts;
use caption::active_caption;
use capture::{
    append_final_gif_frame, append_visible_frame, capture_frame, CaptureState, KeptFrame,
};
use failure::{failure_root, location, Failure, FailureBundle, WaitReport};
use mouse_pointer::PointerSettings;
#[doc(inline)]
use presentation::WindowContent;
use pty::{key_submits, text_submits, PtySession, ShellStatus};
use requirements::validate_required_programs;
use settings::Settings;
use text_output::TextOutput;
use unwritten::DeclaredOutputs;

use self::capture::{assign_title, collect_title_changes, protect_title_holds};
use self::decorator::{DecorateMode, Decorator};
use crate::ghostty::{CaptureRequest, GhosttyFrameCapture, PixelSize, TerminalGrid};
use crate::key::{key_bytes, typed_key};
use crate::media::{
    describe_size, write_gif_from, write_json, write_png, write_png_sequence_from,
    write_video_with_progress, write_webp, write_webp_animation_from, Frame, FrameLimits,
    FrameMemory, FramePacker, MediaProgressReporter, NoMediaProgress, PackedFrames, VideoFormat,
};
use crate::output::{classify_outputs, Outputs};
use crate::tape::{
    Assertion, Command, Key, KeyCode, KeyModifiers, MouseEvent, Tape, TapeWarning, TapeWarningKind,
    Value, ViewportDirection, WaitPattern, WaitTarget,
};

/// One title notification and the raw terminal image at that exact VT boundary.
#[derive(Debug, Clone)]
pub struct TitleChange {
    /// New raw title, including an empty string for an explicit clear.
    pub title: String,
    /// Event-boundary pixels, absent when title observation is hidden.
    pub frame: Option<Frame>,
}

/// The shell's prompt, as reported by OSC 133 markers.
///
/// The default describes a terminal that has received no markers.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ShellPrompt {
    /// How many times a shell has finished drawing a prompt.
    pub count: u64,
    /// Whether the cursor is where the latest prompt's input starts, so nothing is typed after it.
    ///
    /// False while a command runs or a full-screen program is showing.
    pub empty: bool,
    /// Whether a program is using the alternate screen.
    pub full_screen: bool,
}

/// Terminal session used by the runner's capture path.
///
/// This trait is the narrow testability seam around terminal rendering and state capture. The
/// runner still owns PTY spawning, command timing, filesystem writes, and media encoding, but tests
/// and future integrations can replace the capture backend without depending on libghostty-vt.
pub trait TerminalSession {
    /// Feed raw PTY bytes into the terminal model.
    fn write_vt(&mut self, bytes: &[u8]);

    /// Capture one raw terminal frame with caller-controlled cursor visibility.
    ///
    /// # Errors
    ///
    /// Returns an error when the terminal backend cannot render a frame.
    fn capture_frame_with_cursor(&mut self, cursor_visible: bool) -> Result<Frame>;

    /// Return the background around the cells of the last captured frame.
    ///
    /// The runner fills the few pixels between the frame and the window's edge with it, so a
    /// background that a program sets reaches the edge. The default, `None`, uses the theme's.
    fn frame_background(&self) -> Option<libghostty_vt::color::Rgb> {
        None
    }

    /// Return what the shell has reported about its prompt, for `Wait+Prompt` and shell startup.
    ///
    /// The default reports no prompts, so on backends without this method `Wait+Prompt` times
    /// out and startup always takes its full 250 ms limit.
    fn shell_prompt(&self) -> ShellPrompt {
        ShellPrompt::default()
    }

    /// Whether this backend can follow app titles when enabled by a presentation default.
    /// Backends implementing title events should return `true`.
    fn supports_title_capture(&self) -> bool {
        false
    }

    /// Enable lossless OSC title observation for this capture session.
    ///
    /// # Errors
    ///
    /// Returns an unsupported-capability error unless the backend implements title events.
    fn enable_title_capture(&mut self) -> Result<()> {
        Err(Error::new(
            DiagnosticCode::CaptureUnsupported,
            "terminal backend does not support title events",
        ))
    }

    /// Set whether title callbacks should capture pixels, with the current cursor policy.
    /// `None` observes titles without rendering hidden event frames.
    fn set_title_capture_cursor(&mut self, _cursor_visible: Option<bool>) {}

    /// Take ordered title notifications since the previous call.
    ///
    /// # Errors
    ///
    /// Returns deferred callback rendering or title-reading failures.
    fn take_title_changes(&mut self) -> Result<Vec<TitleChange>> {
        Ok(Vec::new())
    }

    /// Return visible terminal text for wait matching.
    ///
    /// # Errors
    ///
    /// Returns an error when the terminal backend cannot expose visible text.
    fn screen_text(&mut self) -> Result<String>;

    /// Return visible rows as plain text, one string per row with trailing whitespace trimmed.
    ///
    /// Wide glyphs appear once, without a filler for their continuation cell. The default derives
    /// rows from [`TerminalSession::screen_text`], which cannot tell continuation cells from
    /// spaces; backends that can should override it.
    ///
    /// # Errors
    ///
    /// Returns an error when the terminal backend cannot expose visible text.
    fn viewport_lines(&mut self) -> Result<Vec<String>> {
        Ok(self
            .screen_text()?
            .lines()
            .map(|line| line.trim_end().to_string())
            .collect())
    }

    /// Return structured terminal state for JSON output and snapshot assertions.
    ///
    /// # Errors
    ///
    /// Returns an error when the terminal backend cannot expose structured state.
    fn terminal_state(&mut self) -> Result<crate::ghostty::TerminalState>;

    /// Return the untrimmed visible cell grid for coordinate assertions.
    ///
    /// # Errors
    ///
    /// Returns an error when a backend does not expose cells. Existing backends can use text and
    /// state assertions without implementing this optional method.
    fn viewport_cells(&mut self) -> Result<Vec<Vec<crate::ghostty::TerminalCell>>> {
        Err(Error::new(
            DiagnosticCode::CaptureUnsupported,
            "terminal backend does not expose viewport cells",
        ))
    }

    /// Resize the live terminal grid.
    ///
    /// Later frames may be smaller than the opening [`CaptureRequest::canvas`], never larger. The
    /// runner draws the window around the frame it gets, so a backend that keeps its frame size
    /// keeps its window size.
    ///
    /// # Errors
    ///
    /// Returns an error for zero dimensions or if the backend cannot resize. The default reports
    /// unsupported resize so existing custom backends can opt in without source changes.
    fn resize(&mut self, _grid: TerminalGrid) -> Result<()> {
        Err(Error::new(
            DiagnosticCode::CaptureUnsupported,
            "terminal backend does not support runtime resize",
        ))
    }

    /// Encode a key press using the keyboard modes the application has on now.
    ///
    /// The runner calls this for each press of a key command; `Type` text goes through
    /// [`TerminalSession::text_input`]. The default encodes for a terminal with every mode off, so
    /// custom backends that track modes such as application cursor keys or the kitty keyboard
    /// protocol should override it.
    ///
    /// # Errors
    ///
    /// Returns an error when the key cannot be encoded.
    fn key_input(&mut self, key: &Key) -> Result<Vec<u8>> {
        key_bytes(key, None)
    }

    /// Encode the release of a key, for programs that asked to be told about releases.
    ///
    /// The runner calls this after a key command or a `Type` character that a key types. An empty
    /// result, which the default always returns, means the program does not want this release.
    ///
    /// # Errors
    ///
    /// Returns an error when the key cannot be encoded.
    fn key_release_input(&mut self, _key: &Key) -> Result<Vec<u8>> {
        Ok(Vec::new())
    }

    /// Encode one character of `Type` text using the keyboard modes the application has on now.
    ///
    /// The default returns the character as UTF-8, which suits every terminal mode except the
    /// kitty keyboard protocol's request to report all keys as escape codes.
    ///
    /// # Errors
    ///
    /// Returns an error when the character cannot be encoded.
    fn text_input(&mut self, ch: char) -> Result<Vec<u8>> {
        Ok(ch.to_string().into_bytes())
    }

    /// Encode mouse input using the application's current tracking mode and protocol.
    ///
    /// An empty result means reporting is disabled or this event is filtered by the active mode.
    /// Custom backends may leave the default implementation, which reports unsupported input.
    ///
    /// # Errors
    ///
    /// Returns an error for unsupported input, out-of-bounds cells, invalid button transitions,
    /// or encoding failures.
    fn mouse_input(&mut self, _event: MouseEvent, _modifiers: KeyModifiers) -> Result<Vec<u8>> {
        Err(Error::new(
            DiagnosticCode::CaptureUnsupported,
            "terminal backend does not support mouse input",
        ))
    }

    /// Whether the program has any mouse reporting mode on.
    ///
    /// The runner warns when a press or wheel command sends nothing while this is `false`. Default
    /// is `true`, which never warns, for backends that do not track the mode.
    fn mouse_reporting_active(&self) -> bool {
        true
    }

    /// Move the viewport through scrollback by `rows`, negative toward older output.
    ///
    /// The viewport stays put as new output arrives. Custom backends may leave the default,
    /// which reports unsupported viewport scrolling.
    ///
    /// # Errors
    ///
    /// Returns an error when the backend cannot scroll its viewport.
    fn scroll_viewport(&mut self, _rows: isize) -> Result<()> {
        Err(Error::new(
            DiagnosticCode::CaptureUnsupported,
            "terminal backend does not support viewport scrolling",
        ))
    }

    /// Return the viewport to the active screen before keyboard input, as terminals do.
    ///
    /// The default does nothing, which suits backends without viewport scrolling.
    fn scroll_viewport_to_bottom(&mut self) {}

    /// Take reply bytes the emulator wants written back to the PTY master,
    /// e.g. the response to a cursor position query (`ESC[6n`). Default is
    /// empty for backends that don't model device queries.
    fn take_pending_pty_reply(&mut self) -> Vec<u8> {
        Vec::new()
    }

    /// Set the text that programs read from the terminal's clipboard, as `Copy` does.
    ///
    /// The default does nothing, for backends that do not answer clipboard queries.
    fn set_clipboard_text(&mut self, _text: &str) {}

    /// The terminal's clipboard text, which a program may have replaced since `Copy`.
    ///
    /// `Paste` types it. The default, `None`, makes `Paste` type the last `Copy` text.
    fn clipboard_text(&self) -> Option<String> {
        None
    }

    /// Whether the bytes written so far stop inside an image transmission.
    ///
    /// The runner no longer calls this. Default is `false`.
    #[deprecated(
        note = "the runner captures frames mid-transmission, as a terminal shows them; implement \
                `synchronized_update_active` instead"
    )]
    fn image_transmission_in_progress(&self) -> bool {
        false
    }

    /// Whether the program is inside a synchronized update (DEC private mode 2026).
    ///
    /// A terminal keeps showing its last frame until the update ends, so the runner repeats
    /// that frame rather than capture the half-written screen, for at most one second. Default
    /// is `false` for backends that do not track the mode.
    fn synchronized_update_active(&self) -> bool {
        false
    }

    /// Whether an inline image animation is playing, so the screen changes without new output.
    ///
    /// The runner renders due captures while this is true instead of extending the last frame.
    /// Default is `false` for backends without animated images.
    fn animating(&self) -> bool {
        false
    }

    /// Whether the current synchronized update began since the last capture, leaving a frame to
    /// record.
    ///
    /// Backends that render the frame at the byte where each update begins return `true` until
    /// [`capture_frame_with_cursor`](Self::capture_frame_with_cursor) returns it, so an update
    /// that ends and is followed by the next within one PTY read is still recorded. Default is
    /// `false`: the runner repeats its last frame for the whole update.
    fn held_frame_ready(&self) -> bool {
        false
    }

    /// End a synchronized update the program never finished, as a terminal does after its
    /// timeout. Default does nothing.
    fn end_synchronized_update(&mut self) {}

    /// Return the escape sequences received so far that the backend does not support.
    ///
    /// The runner lists them in failure reports only, because programs often send optional
    /// sequences that terminals ignore. Default is empty for backends that do not track them.
    fn unsupported_sequences(&self) -> crate::ghostty::UnsupportedSequences {
        crate::ghostty::UnsupportedSequences::default()
    }
}

/// Opens terminal sessions for captured tape runs.
pub trait FrameCapture {
    /// Live terminal session returned by this backend.
    type Session: TerminalSession;

    /// Open a capture session for a derived terminal request.
    ///
    /// # Errors
    ///
    /// Returns an error when the capture backend cannot initialize the requested terminal.
    fn open(&mut self, request: CaptureRequest) -> Result<Self::Session>;
}

/// Longest wait for the shell to become ready for typing before tape commands begin.
///
/// Shells with a line editor are ready as soon as they leave canonical mode, usually within tens
/// of milliseconds. A program that never leaves it, such as `dash` or a custom `Set Shell`
/// program reading whole lines, starts the tape after this long.
const SHELL_STARTUP_LIMIT: Duration = Duration::from_millis(250);

const ANSI_RESET: &str = "\x1b[0m";
const ANSI_BOLD: &str = "\x1b[1m";
const ANSI_DIM: &str = "\x1b[2m";
const ANSI_CYAN: &str = "\x1b[36m";
const ANSI_GREEN: &str = "\x1b[32m";
const ANSI_YELLOW: &str = "\x1b[33m";

/// Runs parsed tapes.
///
/// The default `Runner` uses [`GhosttyFrameCapture`] for in-process terminal state and raster
/// frames. The capture type is generic internally so tests and future library users can swap in a
/// compatible implementation without changing tape parsing.
///
/// Recorded frames are kept compressed within a memory budget shared by every run in the process,
/// then moved to a temporary file. `BETAMAX_FRAME_MEMORY` and `BETAMAX_FRAME_DISK` set the limits;
/// see [Recording memory](https://www.joshka.net/betamax/reference/tape-reference/#recording-memory).
/// The first move to disk is reported to [`Runner::with_warnings`].
pub struct Runner<C = GhosttyFrameCapture> {
    /// Whether to print a status line to stdout for each tape command.
    progress: bool,
    /// Capture implementation used when any command or output needs rendered terminal state.
    capture: C,
    /// Optional sink for deterministic media-writing progress.
    media_progress: Box<dyn MediaProgressReporter>,
    /// Receives warnings found while the tape runs.
    warn: Box<dyn FnMut(TapeWarning) + Send>,
    /// Directory of the tape file, used as a fallback base for relative asset paths.
    tape_dir: Option<PathBuf>,
    /// Root for failure bundles, overriding `BETAMAX_FAILURE_DIR`.
    failure_dir: Option<PathBuf>,
}

impl<C> std::fmt::Debug for Runner<C> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Runner")
            .field("progress", &self.progress)
            .field("capture", &std::any::type_name::<C>())
            .field(
                "media_progress",
                &std::any::type_name::<Box<dyn MediaProgressReporter>>(),
            )
            .field("tape_dir", &self.tape_dir)
            .field("failure_dir", &self.failure_dir)
            .finish()
    }
}

impl Runner<GhosttyFrameCapture> {
    /// Construct a runner backed by the built-in libghostty-vt raster capture implementation.
    ///
    /// The runner prints nothing; call [`Runner::with_progress`] to log each tape command.
    pub fn new() -> Self {
        Self::with_capture(GhosttyFrameCapture)
    }

    /// Check a tape's settings without starting a shell or writing anything.
    ///
    /// This finds the setting errors a run would stop at, including a theme that is not installed.
    /// It does not open a `MarginFill` image, so a missing one is reported only by the run.
    ///
    /// ```
    /// use betamax_core::{DiagnosticCode, Runner, Tape};
    ///
    /// # fn main() -> betamax_core::Result<()> {
    /// let tape = Tape::parse("Output demo.gif\nSet Width wide")?;
    /// let error = Runner::check_settings(&tape).unwrap_err();
    /// assert_eq!(error.code(), Some(DiagnosticCode::InvalidSetting));
    /// assert_eq!(
    ///     error.to_string(),
    ///     "line 2: Set Width expects number, got string"
    /// );
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// Returns an error for the first setting that is unknown, has a value it does not accept, or
    /// conflicts with another, or when the settings leave no room for the terminal. An error about
    /// one setting starts with its [`Tape::location`].
    pub fn check_settings(tape: &Tape) -> Result<()> {
        Settings::resolve(tape).map(|_| ())
    }
}

impl Default for Runner<GhosttyFrameCapture> {
    fn default() -> Self {
        Self::new()
    }
}

impl<C> Runner<C> {
    /// Construct a runner with a caller-provided capture backend.
    ///
    /// This is primarily useful for tests and future embedders that want to replace terminal
    /// rendering/state capture while still exercising Betamax's tape execution loop.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use betamax_core::ghostty::{
    ///     CaptureRequest, StateCursor, StateSpan, StateStyle, TerminalState,
    /// };
    /// use betamax_core::media::{Frame, PixelFormat};
    /// use betamax_core::{FrameCapture, Result, Runner, Tape, TerminalSession};
    ///
    /// #[derive(Debug)]
    /// struct FakeCapture;
    ///
    /// impl FrameCapture for FakeCapture {
    ///     type Session = FakeSession;
    ///
    ///     fn open(&mut self, request: CaptureRequest) -> Result<Self::Session> {
    ///         assert!(request.canvas.width > 0);
    ///         Ok(FakeSession::default())
    ///     }
    /// }
    ///
    /// #[derive(Debug, Default)]
    /// struct FakeSession {
    ///     text: String,
    /// }
    ///
    /// impl TerminalSession for FakeSession {
    ///     fn write_vt(&mut self, bytes: &[u8]) {
    ///         self.text.push_str(&String::from_utf8_lossy(bytes));
    ///     }
    ///
    ///     fn capture_frame_with_cursor(&mut self, _cursor_visible: bool) -> Result<Frame> {
    ///         Ok(Frame {
    ///             width: 1,
    ///             height: 1,
    ///             stride: 4,
    ///             format: PixelFormat::Rgba8,
    ///             pixels: vec![0, 0, 0, 255],
    ///         })
    ///     }
    ///
    ///     fn screen_text(&mut self) -> Result<String> {
    ///         Ok(self.text.clone())
    ///     }
    ///
    ///     fn terminal_state(&mut self) -> Result<TerminalState> {
    ///         Ok(TerminalState {
    ///             size: [1, 1],
    ///             total_rows: 1,
    ///             scrollback_rows: 0,
    ///             title: String::new(),
    ///             working_directory: String::new(),
    ///             cursor: StateCursor {
    ///                 x: 0,
    ///                 y: 0,
    ///                 visible: false,
    ///             },
    ///             default_style: StateStyle::default(),
    ///             styles: Vec::new(),
    ///             viewport_text: self.text.clone(),
    ///             scrollback_text: String::new(),
    ///             viewport: vec![vec![StateSpan::Text(self.text.clone())]],
    ///             scrollback: Vec::new(),
    ///         })
    ///     }
    /// }
    ///
    /// # fn main() -> betamax_core::Result<()> {
    /// let tape = Tape::parse(r#"Output /tmp/state.json Type "ok" Wait+Screen "ok""#)?;
    /// let mut runner = Runner::with_capture(FakeCapture);
    /// let _artifacts = runner.run_artifacts(&tape)?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn with_capture(capture: C) -> Self {
        Self {
            progress: false,
            capture,
            media_progress: Box::new(NoMediaProgress),
            warn: Box::new(|_| {}),
            tape_dir: None,
            failure_dir: None,
        }
    }

    /// Print a status line to stdout for each tape command.
    ///
    /// Runners are silent by default so library callers and tests produce no output. The `betamax`
    /// CLI enables this unless `--quiet` is passed.
    pub fn with_progress(mut self) -> Self {
        self.progress = true;
        self
    }

    /// Attach a reporter for media-writing progress.
    ///
    /// Runners report no media progress by default. CLI callers can use this hook to render
    /// progress bars without making terminal UI a core dependency.
    pub fn with_media_progress(mut self, progress: impl MediaProgressReporter + 'static) -> Self {
        self.media_progress = Box::new(progress);
        self
    }

    /// Receive warnings found while a tape runs.
    ///
    /// `warn` gets [`TapeWarningKind::MouseReportingOff`] when `MouseDown` or `MouseScroll` sends
    /// nothing because the program has not enabled mouse reporting. A run reports the first two
    /// ignored commands, the second with `repeat` set, and omits the rest. It gets
    /// [`TapeWarningKind::FramesSpilled`] when recorded frames move to disk and
    /// [`TapeWarningKind::GifColorsLost`] when a GIF's colors are visibly off. Warnings never fail
    /// the run. Runners discard them by default. Parse warnings go to [`Tape::parse_with_sources`]
    /// instead.
    #[must_use]
    pub fn with_warnings(mut self, warn: impl FnMut(TapeWarning) + Send + 'static) -> Self {
        self.warn = Box::new(warn);
        self
    }

    /// Set the directory of the tape file being run.
    ///
    /// Relative asset paths in the tape, such as a `MarginFill` image, resolve against the working
    /// directory first, as VHS does, and then against this directory, so a tape and its assets can
    /// render from anywhere.
    #[must_use]
    pub fn with_tape_dir(mut self, tape_dir: impl Into<PathBuf>) -> Self {
        self.tape_dir = Some(tape_dir.into());
        self
    }

    /// Set the directory that receives failure bundles.
    ///
    /// When a tape command fails, the runner writes a new subdirectory here holding a screenshot
    /// and state JSON of the terminal at the failure plus `report.txt` and `report.json` naming the
    /// failed command, its tape line, how long it ran, and what it was waiting for. Without this,
    /// bundles go under `BETAMAX_FAILURE_DIR`, or `target/betamax-failures` when that is unset.
    #[must_use]
    pub fn with_failure_dir(mut self, failure_dir: impl Into<PathBuf>) -> Self {
        self.failure_dir = Some(failure_dir.into());
        self
    }
}

impl<C> Runner<C>
where
    C: FrameCapture,
{
    /// Execute a tape and discard returned artifacts.
    ///
    /// This is the CLI-oriented entry point. Library callers that need the final terminal state or
    /// the resolved output paths should use [`Runner::run_artifacts`].
    ///
    /// # Errors
    ///
    /// Returns an error when tape settings are invalid, required programs are missing, PTY or shell
    /// startup fails, terminal capture fails, requested media/state outputs cannot be written, or a
    /// parsed-but-unimplemented command is executed.
    pub fn run(&mut self, tape: &Tape) -> Result<()> {
        self.run_artifacts(tape).map(|_| ())
    }

    /// Execute a tape and return metadata about the run.
    ///
    /// If the tape has no capture-dependent commands or outputs, this can run without libghostty-vt
    /// frame capture and returns `final_state: None`. Any GIF/PNG/video/state output, screenshot,
    /// state command, or wait command requires capture and returns the final terminal state.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use betamax_core::{Runner, Tape};
    ///
    /// # fn main() -> betamax_core::Result<()> {
    /// let tape = Tape::parse(
    ///     r#"
    /// Output /tmp/betamax-state.json
    /// Type "printf 'ready\n'"
    /// Enter
    /// Wait+Screen "ready"
    /// "#,
    /// )?;
    /// let artifacts = Runner::new().run_artifacts(&tape)?;
    ///
    /// assert!(artifacts.final_state.is_some());
    /// assert_eq!(artifacts.output_paths.len(), 1);
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// Returns an error when tape settings are invalid, required programs are missing, PTY or shell
    /// startup fails, terminal capture fails, requested media/state outputs cannot be written, a
    /// wait times out, or a parsed-but-unimplemented command is executed.
    ///
    /// A failed run leaves files from earlier runs in place. The error lists the `Output`,
    /// `Screenshot`, and `State` paths this run did not write: old files first, then missing ones.
    pub fn run_artifacts(&mut self, tape: &Tape) -> Result<RunArtifacts> {
        warn_if_unoptimized();
        let outputs = classify_outputs(tape)?;
        let declared = DeclaredOutputs::before_run(tape);
        self.run_declared(tape, outputs, &declared)
            .map_err(|error| error.or_code(DiagnosticCode::InternalError))
            .map_err(|error| error.or_note(|| declared.unwritten().describe().trim_end().into()))
    }

    /// Check requirements, then run the tape with or without capture.
    fn run_declared(
        &mut self,
        tape: &Tape,
        outputs: Outputs,
        declared: &DeclaredOutputs,
    ) -> Result<RunArtifacts> {
        if let Err((index, error)) = validate_required_programs(tape) {
            let failure = Failure {
                tape,
                index,
                error: &error,
                elapsed: None,
                run_elapsed: None,
                wait: None,
                shell: ShellStatus::NotStarted,
                unwritten: declared.unwritten(),
                removed_environment: &[],
            };
            return Err(self.save_failure(&failure, |_| {}));
        }

        if outputs.requires_capture() {
            return self.run_with_capture(tape, outputs, declared);
        }

        self.run_without_capture(tape)
    }

    /// Run a tape through the full PTY -> libghostty-vt -> raster pipeline.
    ///
    /// This path is selected whenever a requested artifact or command needs the terminal renderer.
    /// It captures frames only while [`Command::Show`] is active, but it always continues to feed
    /// PTY bytes into the terminal so hidden cleanup commands can affect final state without
    /// appearing in GIF/video output.
    fn run_with_capture(
        &mut self,
        tape: &Tape,
        outputs: Outputs,
        declared: &DeclaredOutputs,
    ) -> Result<RunArtifacts> {
        let mut settings = Settings::from_tape_in(tape, self.tape_dir.as_deref())?;
        let frame_memory = FrameMemory::new(FrameLimits::from_env()?);
        let decorate_mode = DecorateMode::from_env()?;
        if settings.presentation.margin_has_alpha() {
            if let Some(path) = outputs.mp4s.first() {
                return Err(Error::new(DiagnosticCode::Mp4Transparency, format!(
                    "MP4 cannot carry MarginFill transparency: {}; use PNG, WebP, WebM, or GIF output",
                    path.display()
                )));
            }
        }
        tracing::debug!(
            columns = settings.columns,
            rows = settings.rows,
            output.width = settings.presentation.width,
            output.height = settings.presentation.height,
            canvas.width = settings.presentation.terminal_canvas_width(),
            canvas.height = settings.presentation.terminal_canvas_height(),
            commands = tape.commands.len(),
            "starting captured tape run",
        );
        self.progress(
            ANSI_DIM,
            format_args!(
                "terminal {}x{} cells, output {}x{} px",
                settings.columns,
                settings.rows,
                settings.presentation.width,
                settings.presentation.height
            ),
        );
        tracing::debug!("opening Ghostty frame capture");
        let mut terminal = self.capture.open(CaptureRequest {
            canvas: PixelSize::new(
                settings.presentation.terminal_canvas_width(),
                settings.presentation.terminal_canvas_height(),
            ),
            grid: TerminalGrid::new(settings.columns, settings.rows),
            text: settings.presentation.text.clone(),
            theme: settings.presentation.theme.clone(),
        })?;
        tracing::trace!("opened Ghostty frame capture");
        let explicit_title_follow = tape.startup_commands().any(|command| {
            matches!(command, Command::Set { key, .. } if key == "WindowTitleFromTerminal")
        });
        if !terminal.supports_title_capture() && !explicit_title_follow {
            settings.presentation.style.window_title.follow_terminal = false;
        }
        if settings.presentation.style.window_title.follow_terminal {
            terminal.enable_title_capture()?;
            // Shell startup is observed but is not part of recorded playback.
            terminal.set_title_capture_cursor(None);
        }
        tracing::debug!("spawning PTY session");
        let mut session = PtySession::spawn(&settings)?;
        self.progress_environment(&session);
        let run_started = Instant::now();
        tracing::trace!("spawned PTY session");
        let writes_animated_media = outputs.writes_animated_media();
        let forced = std::env::var_os(decorator::ENCODE_VARIABLE).is_some();
        let decorator = writes_animated_media
            .then(|| Decorator::start(decorate_mode, forced, &settings.presentation, &frame_memory))
            .flatten();
        let mut capture = CaptureState {
            keep_frames: writes_animated_media,
            packer: FramePacker::new(frame_memory.clone()),
            decorator,
            ..CaptureState::default()
        };
        capture.pointer.configure(settings.presentation.pointer);
        let mut text_output = TextOutput::new(outputs.texts.clone());
        let mut clipboard = String::new();
        tracing::debug!("draining PTY shell startup output");
        session.drain_startup(&mut terminal, SHELL_STARTUP_LIMIT)?;
        collect_title_changes(&mut terminal, &settings, &mut capture)?;
        tracing::trace!("drained PTY shell startup output");

        let command_count = tape.commands.len();
        let header_len = tape.header_len();
        for (index, command) in tape.commands.iter().enumerate() {
            self.progress_command(index + 1, command_count, command);
            if let Command::Set { key, value } = command {
                if index >= header_len && key == "TypingSpeed" {
                    settings.typing_delay = settings::typing_delay(value)?;
                }
                if index >= header_len && PointerSettings::handles(key) {
                    settings.presentation.pointer.set(key, value)?;
                    capture.pointer.configure(settings.presentation.pointer);
                }
            }
            let span = tracing::debug_span!(
                "tape_command",
                index = index + 1,
                count = command_count,
                kind = command_kind(command),
            );
            let _enter = span.enter();
            let command_started = Instant::now();
            let ignored_before = session.mouse_ignored;
            let result = self.run_capture_command(
                command,
                &settings,
                &mut session,
                &mut terminal,
                &mut capture,
                &mut clipboard,
            );
            if session.mouse_ignored > ignored_before && ignored_before < 2 {
                (self.warn)(TapeWarning {
                    location: location(tape, index),
                    kind: TapeWarningKind::MouseReportingOff {
                        command: describe_command(command),
                        repeat: ignored_before > 0,
                    },
                });
            }
            self.warn_frames_spilled(&frame_memory, tape, index);
            if let Err(error) = result
                .and_then(|()| frame_memory.check())
                .and_then(|()| text_output.after_command(command, capture.visible, &mut terminal))
            {
                let error = error.or_code(DiagnosticCode::InternalError);
                let failure = Failure {
                    tape,
                    index,
                    error: &error,
                    elapsed: Some(command_started.elapsed()),
                    run_elapsed: Some(run_started.elapsed()),
                    wait: WaitReport::for_command(command, &settings),
                    shell: session.shell_status(),
                    unwritten: declared.unwritten(),
                    removed_environment: session.removed_environment(),
                };
                return Err(self.save_failure(&failure, |bundle| {
                    bundle.add_terminal(&mut terminal, &settings, &capture);
                }));
            }
        }

        tracing::debug!("draining final PTY output");
        session.read_for_frame(&mut terminal, settings.capture_interval())?;
        collect_title_changes(&mut terminal, &settings, &mut capture)?;
        tracing::trace!("drained final PTY output");
        let final_raw_frame = capture_frame(&mut terminal, &settings, &mut capture)?;
        // A PNG shows the final terminal even if the animation ended hidden. Only mixed
        // output needs two owners of the final pixels.
        let png_source = if writes_animated_media {
            let still = (!outputs.pngs.is_empty()).then(|| final_raw_frame.clone());
            append_final_gif_frame(&mut capture, final_raw_frame, settings.frame_delay());
            protect_title_holds(&mut capture, &settings);
            settings.apply_loop_offset(&mut capture.frames);
            still
        } else {
            (!outputs.pngs.is_empty()).then_some(final_raw_frame)
        };
        let png_frame = png_source
            .map(|raw| {
                settings.presentation.decorate_frame_with_content(
                    &raw,
                    capture.caption.as_deref(),
                    &capture.keyboard_overlay.labels(),
                    WindowContent {
                        title: capture.window_title.as_deref(),
                        background: capture.background,
                    },
                    None,
                )
            })
            .transpose()?;
        let media_frames = if writes_animated_media {
            let frames = match capture.decorator.take() {
                Some(decorator) => {
                    let mut decorated: Vec<_> = decorator.finish()?.into_iter().map(Some).collect();
                    let frames = capture
                        .frames
                        .drain(..)
                        .map(|(captured, delay)| match captured.frame {
                            KeptFrame::Sent(index) => decorated[index]
                                .take()
                                .map(|frame| (frame, delay))
                                .ok_or_else(|| miette!("a decorated frame was used twice").into()),
                            KeptFrame::Raw(_) | KeptFrame::Latest(_) => {
                                Err(miette!("a frame missed the decorating thread").into())
                            }
                        })
                        .collect::<Result<Vec<_>>>()?;
                    PackedFrames::from_frames(frames, frame_memory.clone())
                }
                None => settings
                    .presentation
                    .decorate_captured_frames(capture.frames.drain(..), &frame_memory)?,
            };
            self.warn_frames_spilled(&frame_memory, tape, command_count.saturating_sub(1));
            frame_memory.check()?;
            frames
        } else {
            PackedFrames::default()
        };

        // The comparison frame is no longer needed while the encoders run.
        drop(capture);
        let output_paths = outputs.paths();
        tracing::debug!("reading final terminal state");
        let final_state = terminal.terminal_state()?;
        tracing::trace!("read final terminal state");

        if let Some(frame) = png_frame {
            for path in outputs.pngs {
                self.progress(
                    ANSI_YELLOW,
                    format_args!("generating png {}", path.display()),
                );
                write_png(&path, &frame).map_err(write_failed)?;
                self.progress(ANSI_GREEN, format_args!("wrote {}", path.display()));
            }
        }
        for path in text_output.write().map_err(write_failed)? {
            self.progress(ANSI_GREEN, format_args!("wrote {}", path.display()));
        }
        for path in outputs.states {
            self.progress(
                ANSI_YELLOW,
                format_args!("writing state {}", path.display()),
            );
            write_json(&path, &final_state).map_err(write_failed)?;
            self.progress(ANSI_GREEN, format_args!("wrote {}", path.display()));
        }
        let media_frames = &media_frames;
        let gif_frames = settings.presentation.gif_frames(media_frames);
        // One group per progress kind; MP4 and WebM both report video frames.
        let groups = vec![
            outputs.gifs.into_iter().map(MediaOutput::Gif).collect(),
            outputs.webps.into_iter().map(MediaOutput::Webp).collect(),
            outputs
                .frame_dirs
                .into_iter()
                .map(MediaOutput::Frames)
                .collect(),
            outputs
                .mp4s
                .into_iter()
                .map(MediaOutput::Mp4)
                .chain(outputs.webms.into_iter().map(MediaOutput::Webm))
                .collect(),
        ];
        let show_progress = self.progress;
        let say = |progress: &mut dyn MediaProgressReporter,
                   style: &str,
                   args: std::fmt::Arguments<'_>| {
            if show_progress {
                progress.message(&format!("{style}{args}{ANSI_RESET}"));
            }
        };
        let framerate = settings.output_framerate();
        let webp_compression = settings.webp_compression;
        let gif_colors = settings.gif_colors();
        // Every GIF has the same frames, so only the first one's loss is reported.
        let lost_colors = OnceLock::new();
        media_writers::run_groups(groups, self.media_progress.as_mut(), |output, progress| {
            match output {
                MediaOutput::Gif(path) => {
                    say(
                        progress,
                        ANSI_YELLOW,
                        format_args!("combining frames into gif {}", path.display()),
                    );
                    let lost = write_gif_from(path, &gif_frames, gif_colors.clone(), progress)
                        .map_err(write_failed)?;
                    if let Some(percent) = lost {
                        lost_colors.get_or_init(|| (path.clone(), percent));
                    }
                }
                MediaOutput::Webp(path) => {
                    say(
                        progress,
                        ANSI_YELLOW,
                        format_args!("encoding webp {}", path.display()),
                    );
                    write_webp_animation_from(path, media_frames, webp_compression, progress)
                        .map_err(write_failed)?;
                }
                MediaOutput::Frames(path) => {
                    say(
                        progress,
                        ANSI_YELLOW,
                        format_args!("writing frame sequence {}", path.display()),
                    );
                    write_png_sequence_from(path, media_frames, progress).map_err(write_failed)?;
                }
                MediaOutput::Mp4(path) => {
                    say(
                        progress,
                        ANSI_YELLOW,
                        format_args!("encoding mp4 {}", path.display()),
                    );
                    write_video_with_progress(
                        path,
                        media_frames,
                        framerate,
                        VideoFormat::Mp4,
                        progress,
                    )
                    .map_err(write_failed)?;
                }
                MediaOutput::Webm(path) => {
                    say(
                        progress,
                        ANSI_YELLOW,
                        format_args!("encoding webm {}", path.display()),
                    );
                    write_video_with_progress(
                        path,
                        media_frames,
                        framerate,
                        VideoFormat::Webm,
                        progress,
                    )
                    .map_err(write_failed)?;
                }
            }
            say(
                progress,
                ANSI_GREEN,
                format_args!("wrote {}", output.path().display()),
            );
            Ok(())
        })?;
        if let Some((path, percent)) = lost_colors.into_inner() {
            self.warn_gif_colors_lost(tape, path, percent);
        }

        Ok(RunArtifacts {
            final_state: Some(final_state),
            output_paths,
        })
    }

    /// Execute one command while frame capture is available.
    ///
    /// This method is intentionally command-focused rather than media-focused. It mutates the PTY,
    /// terminal, frame buffer, and tape-local clipboard as needed; final artifact writing happens
    /// only after the tape has finished so all outputs are derived from the same terminal state.
    fn run_capture_command(
        &self,
        command: &Command,
        settings: &Settings,
        session: &mut PtySession,
        terminal: &mut C::Session,
        capture: &mut CaptureState,
        clipboard: &mut String,
    ) -> Result<()> {
        tracing::trace!(
            kind = command_kind(command),
            "running captured tape command"
        );
        collect_title_changes(terminal, settings, capture)?;
        terminal.set_title_capture_cursor(
            (capture.visible && settings.presentation.style.window_bar_height() > 0)
                .then(|| settings.cursor_visible(capture.frame_count())),
        );
        if capture.visible {
            if let Some(label) = settings.presentation.keyboard_overlay.label(command) {
                capture.keyboard_overlay.queue(label);
            }
        }
        match command {
            Command::Sleep(duration) => {
                session.drain_for(terminal, *duration, settings, capture)?;
            }
            Command::Type { text, delay } => {
                let delay = delay.unwrap_or(settings.typing_delay);
                terminal.scroll_viewport_to_bottom();
                // Pace keystrokes against absolute deadlines so per-key overhead (rendering)
                // does not accumulate and slow typing below `TypingSpeed`.
                let mut deadline = Instant::now();
                let mut chars = text.chars().peekable();
                while let Some(ch) = chars.next() {
                    session.apply_queued(terminal)?;
                    let bytes = terminal.text_input(ch)?;
                    if text_submits(ch.encode_utf8(&mut [0; 4])) {
                        session.expect_new_prompt(terminal);
                    }
                    session.send_input(terminal, &bytes, settings, capture)?;
                    let pressed = Instant::now();
                    deadline += delay;
                    if chars.peek().is_none() {
                        // When pacing has fallen behind, the last deadline has already passed.
                        // Give the final key its full delay to echo so the next command (and text
                        // output snapshots) see the whole typed line.
                        deadline = deadline.max(Instant::now() + delay);
                    }
                    if let Some(key) = typed_key(ch) {
                        if session.reports_release(terminal, &key)? {
                            let mut release = pressed + settings.capture_interval();
                            if chars.peek().is_some() {
                                // Keep the typing speed. The last key gets the whole frame, so
                                // the program can react to it, perhaps by quitting.
                                release = release.min(deadline);
                            }
                            session.drain_until(terminal, release, settings, capture)?;
                            session.release_key(terminal, &key)?;
                        }
                    }
                    session.drain_until(terminal, deadline, settings, capture)?;
                }
                session.drain_for(terminal, Duration::ZERO, settings, capture)?;
            }
            Command::Key { key, delay, count } => {
                terminal.scroll_viewport_to_bottom();
                for _ in 0..*count {
                    // Output that has arrived may switch the modes that decide this key's bytes.
                    session.apply_queued(terminal)?;
                    let bytes = terminal.key_input(key)?;
                    if key_submits(key) {
                        session.expect_new_prompt(terminal);
                    }
                    session.send_input(terminal, &bytes, settings, capture)?;
                    let mut delay = delay.unwrap_or(settings.capture_interval());
                    if session.reports_release(terminal, key)? {
                        // Hold for a whole frame even if `delay` is shorter, so the program can
                        // react to the press, perhaps by quitting, before the release.
                        let hold = settings.capture_interval();
                        session.drain_for(terminal, hold, settings, capture)?;
                        session.release_key(terminal, key)?;
                        delay = delay.saturating_sub(hold);
                    }
                    session.drain_for(terminal, delay, settings, capture)?;
                }
            }
            Command::Assert { assertion, timeout } => match assertion {
                // A timed absence must hold on every frame in its period, starting now.
                Assertion::Absent {
                    text,
                    duration: Some(duration),
                } => {
                    session.read_for_frame(terminal, settings.capture_interval())?;
                    crate::assertion::check(terminal, assertion)?;
                    session.observe_absence(terminal, text, *duration)?;
                }
                _ => session.assert_within(terminal, assertion, *timeout, settings, capture)?,
            },
            Command::AssertExit { status, timeout } => {
                session.assert_exit(terminal, *status, *timeout, settings, capture)?
            }
            Command::Resize {
                columns,
                rows,
                duration,
            } => {
                if *columns == 0 || *rows == 0 {
                    return Err(Error::new(
                        DiagnosticCode::InvalidArgument,
                        "Resize requires positive columns and rows".to_string(),
                    ));
                }
                session.apply_queued(terminal)?;
                let interval = settings.capture_interval();
                let target = (*columns, *rows);
                let path = match duration {
                    Some(duration) => glide_path(session.grid, target, *duration, interval),
                    None => vec![(target, interval)],
                };
                let last = path.len() - 1;
                for (index, (grid, hold)) in path.into_iter().enumerate() {
                    if grid != session.grid || index == last {
                        terminal.resize(TerminalGrid::new(grid.0, grid.1))?;
                        // The terminal clamps its pointer into the new grid; glides start there.
                        session.pointer = (
                            session.pointer.0.min(grid.0 - 1),
                            session.pointer.1.min(grid.1 - 1),
                        );
                        capture.pointer.clamp_to(grid.0, grid.1);
                        session.resize(grid.0, grid.1, settings)?;
                    }
                    session.drain_for(terminal, hold, settings, capture)?;
                }
            }
            Command::ScrollViewport {
                direction,
                delay,
                count,
            } => {
                session.apply_queued(terminal)?;
                let rows = match direction {
                    ViewportDirection::Up => -1,
                    ViewportDirection::Down => 1,
                };
                for _ in 0..*count {
                    terminal.scroll_viewport(rows)?;
                    session.drain_for(
                        terminal,
                        delay.unwrap_or(settings.capture_interval()),
                        settings,
                        capture,
                    )?;
                }
            }
            Command::Mouse {
                event,
                modifiers,
                delay,
                duration,
            } => {
                session.apply_queued(terminal)?;
                if let (MouseEvent::Move { column, row }, Some(duration)) = (event, duration) {
                    let from = session.pointer;
                    let path = glide_path(
                        from,
                        (*column, *row),
                        *duration,
                        settings.capture_interval(),
                    );
                    let steps = path.len() as f32;
                    for (index, (cell, hold)) in path.into_iter().enumerate() {
                        if session.pointer != cell || cell == (*column, *row) {
                            let step = MouseEvent::Move {
                                column: cell.0,
                                row: cell.1,
                            };
                            let bytes = terminal.mouse_input(step, *modifiers)?;
                            session.send_input(terminal, &bytes, settings, capture)?;
                            session.pointer = cell;
                        }
                        // The program gets whole cells, but viewers see the pointer glide.
                        let progress = (index + 1) as f32 / steps;
                        let between = |from: u16, to: u16| {
                            f32::from(from) + (f32::from(to) - f32::from(from)) * progress
                        };
                        let at = (between(from.0, *column), between(from.1, *row));
                        capture.pointer.move_to(at, capture.visible);
                        session.drain_for(terminal, hold, settings, capture)?;
                    }
                    if let Some(delay) = delay {
                        session.drain_for(terminal, *delay, settings, capture)?;
                    }
                } else {
                    if let MouseEvent::Move { column, row } = event {
                        session.pointer = (*column, *row);
                    }
                    let bytes = terminal.mouse_input(*event, *modifiers)?;
                    if !terminal.mouse_reporting_active()
                        && bytes.is_empty()
                        && matches!(event, MouseEvent::Down(_) | MouseEvent::Scroll { .. })
                    {
                        // Moves still place the pointer, and a click that quits the program turns
                        // reporting off before its `MouseUp`, so neither counts as ignored.
                        session.mouse_ignored += 1;
                    }
                    capture.pointer.follow(*event, *modifiers, capture.visible);
                    session.send_input(terminal, &bytes, settings, capture)?;
                    session.drain_for(
                        terminal,
                        delay.unwrap_or(settings.capture_interval()),
                        settings,
                        capture,
                    )?;
                }
            }
            Command::Wait {
                target: WaitTarget::Prompt,
                timeout,
                ..
            } => {
                let timeout = timeout.unwrap_or(settings.wait_timeout);
                session.wait_for_prompt(terminal, timeout, settings, capture)?;
            }
            Command::Wait {
                target,
                pattern,
                timeout,
            } => {
                let timeout = timeout.unwrap_or(settings.wait_timeout);
                session.wait_for(
                    terminal,
                    *target,
                    pattern.as_ref().unwrap_or(&settings.wait_pattern),
                    timeout,
                    settings,
                    capture,
                )?;
            }
            Command::Copy(text) => {
                // Output that already arrived comes first, so the last copy wins.
                session.apply_queued(terminal)?;
                terminal.set_clipboard_text(text);
                clipboard.clone_from(text);
            }
            Command::Paste => {
                session.apply_queued(terminal)?;
                if let Some(text) = terminal.clipboard_text() {
                    *clipboard = text;
                }
                terminal.scroll_viewport_to_bottom();
                if text_submits(clipboard) {
                    session.expect_new_prompt(terminal);
                }
                session.send_input(terminal, clipboard.as_bytes(), settings, capture)?;
                session.drain_for(terminal, settings.capture_interval(), settings, capture)?;
            }
            Command::WindowTitle(title) => {
                session.apply_queued(terminal)?;
                collect_title_changes(terminal, settings, capture)?;
                let frame = if capture.visible {
                    Some(capture_frame(terminal, settings, capture)?)
                } else {
                    None
                };
                assign_title(capture, settings, title.clone(), frame);
            }
            Command::Caption(text) => {
                // Caption changes are presentation state only. They intentionally do not drain,
                // wait, or capture because the PTY has not changed; the next visual frame applies
                // the active caption during decoration.
                capture.caption = active_caption(text);
            }
            Command::Screenshot { path, mouse } => {
                session.read_for_frame(terminal, settings.capture_interval())?;
                collect_title_changes(terminal, settings, capture)?;
                let pointer = mouse.then(|| capture.pointer.screenshot());
                let raw = capture_frame(terminal, settings, capture)?;
                let frame = settings.presentation.decorate_frame_with_content(
                    &raw,
                    capture.caption.as_deref(),
                    &capture.keyboard_overlay.labels(),
                    WindowContent {
                        title: capture.window_title.as_deref(),
                        background: capture.background,
                    },
                    pointer.as_ref(),
                )?;
                if path
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("webp"))
                {
                    write_webp(path, &frame).map_err(write_failed)?;
                } else {
                    write_png(path, &frame).map_err(write_failed)?;
                }
            }
            Command::State(path) => {
                session.read_for_frame(terminal, settings.capture_interval())?;
                write_json(path, &terminal.terminal_state()?).map_err(write_failed)?;
            }
            Command::Hide => {
                capture.visible = false;
                capture.pointer.hide();
                capture.recorded_until = None;
            }
            Command::Show => {
                if settings.presentation.style.window_title.follow_terminal {
                    session.apply_queued(terminal)?;
                    collect_title_changes(terminal, settings, capture)?;
                }
                capture.visible = true;
                let frame = capture_frame(terminal, settings, capture)?;
                append_visible_frame(capture, frame, settings.frame_delay());
                capture.recorded_until = Some(Instant::now());
                // Time before Show is not recorded, so paced commands after it start from now.
                session.reset_pacing();
            }
            Command::Env { .. }
            | Command::Output(_)
            | Command::Require(_)
            | Command::Set { .. } => {}
            Command::Source(path) => {
                return Err(Error::new(
                    DiagnosticCode::SourceNeedsFile,
                    format!(
                        "`Source {}` was not expanded; load the tape with `Tape::parse_file`",
                        path.display()
                    ),
                ));
            }
        }

        collect_title_changes(terminal, settings, capture)?;
        terminal.set_title_capture_cursor(
            (capture.visible && settings.presentation.style.window_bar_height() > 0)
                .then(|| settings.cursor_visible(capture.frame_count())),
        );
        Ok(())
    }

    /// Run a tape that does not require terminal state or rendered frames.
    ///
    /// This path exists for command validation and future non-capture workflows. It still spawns
    /// the configured shell and sends input, but commands that inherently need terminal state
    /// fail with a targeted error if output classification did not already route the tape to
    /// capture.
    fn run_without_capture(&mut self, tape: &Tape) -> Result<RunArtifacts> {
        let settings = Settings::from_tape_in(tape, self.tape_dir.as_deref())?;
        tracing::debug!(
            commands = tape.commands.len(),
            "starting non-captured tape run",
        );
        let mut session = PtySession::spawn(&settings)?;
        self.progress_environment(&session);
        let mut clipboard = String::new();
        session.drain_startup_output(SHELL_STARTUP_LIMIT);
        let command_count = tape.commands.len();
        for (index, command) in tape.commands.iter().enumerate() {
            self.progress_command(index + 1, command_count, command);
            let span = tracing::debug_span!(
                "tape_command",
                index = index + 1,
                count = command_count,
                kind = command_kind(command),
            );
            let _enter = span.enter();
            match command {
                Command::Sleep(duration) => thread::sleep(*duration),
                Command::Type { text, delay } => {
                    session.type_text(text, *delay, settings.wait_timeout)?
                }
                Command::Key { key, delay, count } => {
                    for _ in 0..*count {
                        let bytes = key_bytes(key, None)?;
                        session.write_all(&bytes, settings.wait_timeout)?;
                        if let Some(delay) = delay {
                            thread::sleep(*delay);
                        }
                    }
                }
                Command::Copy(text) => clipboard = text.clone(),
                Command::Paste => session.write_all(clipboard.as_bytes(), settings.wait_timeout)?,
                Command::Caption(_) | Command::WindowTitle(_) => {}
                Command::Env { .. }
                | Command::Hide
                | Command::Output(_)
                | Command::Require(_)
                | Command::Set { .. }
                | Command::Show => {}
                Command::Assert { .. } | Command::AssertExit { .. } => {
                    return Err(miette!("assertions require terminal capture").into())
                }
                Command::Resize { .. } => {
                    return Err(miette!("runtime resize requires terminal capture").into())
                }
                Command::Mouse { .. } => {
                    return Err(miette!("mouse input requires terminal capture").into())
                }
                Command::ScrollViewport { .. } => {
                    return Err(miette!("viewport scrolling requires terminal capture").into())
                }
                Command::Wait { .. } => {
                    return Err(miette!(
                        "Wait is parsed but not executed until libghostty-vt screen-state matching is wired"
                    ).into());
                }
                Command::Source(path) => {
                    return Err(Error::new(
                        DiagnosticCode::SourceNeedsFile,
                        format!(
                            "`Source {}` was not expanded; load the tape with `Tape::parse_file`",
                            path.display()
                        ),
                    ));
                }
                Command::Screenshot { path, .. } => {
                    return Err(miette!(
                        "Screenshot requires Ghostty frame capture, which is not implemented yet: {}",
                        path.display()
                    ).into());
                }
                Command::State(path) => {
                    return Err(miette!(
                        "State requires Ghostty terminal state, which is not available without capture: {}",
                        path.display()
                    ).into());
                }
            }
        }

        self.progress(
            ANSI_GREEN,
            format_args!("tape executed without capture outputs"),
        );

        Ok(RunArtifacts {
            final_state: None,
            output_paths: Vec::new(),
        })
    }

    /// Write a failure bundle and return the error to report.
    ///
    /// `add_evidence` adds terminal files when a terminal exists. The error keeps the command's
    /// own message and adds its location, the outputs not written, and the bundle path. A bundle
    /// that cannot be created is noted in the message rather than replacing the tape's own error.
    fn save_failure(
        &self,
        failure: &Failure<'_>,
        add_evidence: impl FnOnce(&mut FailureBundle),
    ) -> crate::Error {
        let root = failure_root(self.failure_dir.as_deref());
        let bundle = match FailureBundle::create(&root, failure.index) {
            Ok(mut bundle) => {
                add_evidence(&mut bundle);
                bundle.finish(failure)
            }
            Err(error) => format!("not written ({error})"),
        };
        failure
            .error
            .with_message(failure.message())
            .or_note(|| format!("{}failure bundle: {bundle}", failure.unwritten.describe()))
    }

    /// Report the first time a run's frames go to disk.
    fn warn_frames_spilled(&mut self, memory: &FrameMemory, tape: &Tape, index: usize) {
        if let Some(spill) = memory.take_first_spill() {
            (self.warn)(TapeWarning {
                location: location(tape, index),
                kind: TapeWarningKind::FramesSpilled {
                    budget: describe_size(spill.budget),
                    directory: spill.directory,
                },
            });
        }
    }

    /// Report a GIF whose colors are visibly off, at the `Output` that asked for it.
    fn warn_gif_colors_lost(&mut self, tape: &Tape, path: PathBuf, percent: u8) {
        let index = tape
            .commands
            .iter()
            .position(|command| matches!(command, Command::Output(output) if *output == path))
            .unwrap_or_default();
        (self.warn)(TapeWarning {
            location: location(tape, index),
            kind: TapeWarningKind::GifColorsLost { path, percent },
        });
    }

    fn progress_command(&self, index: usize, count: usize, command: &Command) {
        let (style, label) = match command {
            Command::Output(_)
            | Command::Require(_)
            | Command::Set { .. }
            | Command::Env { .. } => (ANSI_DIM, "setup"),
            Command::Sleep(_) | Command::Wait { .. } => (ANSI_YELLOW, "wait"),
            Command::Screenshot { .. } | Command::State(_) => (ANSI_YELLOW, "capture"),
            Command::Hide | Command::Show | Command::Caption(_) | Command::WindowTitle(_) => {
                (ANSI_DIM, "display")
            }
            _ => (ANSI_CYAN, "run"),
        };
        self.progress(
            style,
            format_args!(
                "{ANSI_BOLD}{label}{ANSI_RESET}{style} {index}/{count}: {}",
                describe_command(command)
            ),
        );
    }

    /// Say which inherited variables the shell did not get, so a changed program is explainable.
    fn progress_environment(&self, session: &PtySession) {
        let removed = session.removed_environment();
        if !removed.is_empty() {
            self.progress(
                ANSI_DIM,
                format_args!(
                    "environment: removed {} (`Set Environment Inherit` keeps them)",
                    removed.join(", ")
                ),
            );
        }
    }

    fn progress(&self, style: &str, args: std::fmt::Arguments<'_>) {
        if self.progress {
            println!("{style}{args}{ANSI_RESET}");
        }
    }
}

/// One animated output to write once the tape has finished.
enum MediaOutput {
    Gif(PathBuf),
    Webp(PathBuf),
    Frames(PathBuf),
    Mp4(PathBuf),
    Webm(PathBuf),
}

impl MediaOutput {
    fn path(&self) -> &std::path::Path {
        match self {
            Self::Gif(path)
            | Self::Webp(path)
            | Self::Frames(path)
            | Self::Mp4(path)
            | Self::Webm(path) => path,
        }
    }
}

fn describe_command(command: &Command) -> String {
    match command {
        Command::Output(path) => format!("Output {}", path.display()),
        Command::Require(program) => format!("Require {program}"),
        Command::Set { key, value } => format!("Set {key} {}", describe_value(value)),
        Command::Sleep(duration) => format!("Sleep {}", describe_duration(*duration)),
        Command::Type { text, delay } => match delay {
            Some(delay) => format!(
                "Type@{} \"{}\"",
                describe_duration(*delay),
                describe_text(text)
            ),
            None => format!("Type \"{}\"", describe_text(text)),
        },
        Command::Wait {
            target,
            pattern,
            timeout,
        } => {
            let name = match target {
                WaitTarget::Line => "Line",
                WaitTarget::Screen => "Screen",
                WaitTarget::Prompt => "Prompt",
            };
            let limit = timeout
                .map(|timeout| format!("@{}", describe_duration(timeout)))
                .unwrap_or_default();
            let pattern = match pattern {
                Some(pattern) => format!(" {}", describe_wait_pattern(pattern)),
                None if *target == WaitTarget::Prompt => String::new(),
                None => " default prompt".to_string(),
            };
            format!("Wait+{name}{limit}{pattern}")
        }
        Command::Key { key, delay, count } => {
            let key = describe_key(key);
            let suffix = delay
                .map(|delay| format!("@{}", describe_duration(delay)))
                .unwrap_or_default();
            if *count == 1 {
                format!("{key}{suffix}")
            } else {
                format!("{key}{suffix} {count}")
            }
        }
        Command::Assert { assertion, timeout } => describe_assertion(assertion, *timeout),
        Command::AssertExit { status, timeout } => {
            let limit = timeout
                .map(|timeout| format!("@{}", describe_duration(timeout)))
                .unwrap_or_default();
            format!("AssertExit{limit} {status}")
        }
        Command::Resize {
            columns,
            rows,
            duration,
        } => {
            let duration = duration
                .map(|duration| format!(" duration: {}", describe_duration(duration)))
                .unwrap_or_default();
            format!("Resize {columns} {rows}{duration}")
        }
        Command::ScrollViewport {
            direction,
            delay,
            count,
        } => {
            let name = match direction {
                ViewportDirection::Up => "ScrollUp",
                ViewportDirection::Down => "ScrollDown",
            };
            let suffix = delay
                .map(|delay| format!("@{}", describe_duration(delay)))
                .unwrap_or_default();
            format!("{name}{suffix} {count}")
        }
        Command::Mouse {
            event,
            modifiers,
            delay,
            duration,
        } => describe_mouse(event, *modifiers, *delay, *duration),
        Command::Hide => "Hide".to_string(),
        Command::Show => "Show".to_string(),
        Command::Env { key, .. } => format!("Env {key} <value>"),
        Command::Copy(text) => format!("Copy \"{}\"", describe_text(text)),
        Command::Paste => "Paste".to_string(),
        Command::WindowTitle(text) => format!("WindowTitle \"{}\"", describe_text(text)),
        Command::Caption(text) => format!("Caption \"{}\"", describe_text(text)),
        Command::Source(path) => format!("Source {}", path.display()),
        Command::Screenshot { path, mouse } => {
            let suffix = if *mouse { "+Mouse" } else { "" };
            format!("Screenshot{suffix} {}", path.display())
        }
        Command::State(path) => format!("State {}", path.display()),
    }
}

fn describe_assertion(assertion: &Assertion, timeout: Option<Duration>) -> String {
    let limit = timeout
        .map(|timeout| format!("@{}", describe_duration(timeout)))
        .unwrap_or_default();
    match assertion {
        Assertion::Text(text) => format!("AssertText{limit} \"{}\"", describe_text(text)),
        Assertion::Absent { text, duration } => {
            let suffix = duration
                .map(|duration| format!("@{}", describe_duration(duration)))
                .unwrap_or_default();
            format!("AssertAbsent{suffix} \"{}\"", describe_text(text))
        }
        Assertion::Cells { column, row, text } => {
            let text = serde_json::to_string(text).unwrap_or_default();
            format!("AssertCells{limit} {column} {row} '{text}'")
        }
        Assertion::Style {
            column,
            row,
            width,
            expected,
        } => format!(
            "AssertStyle{limit} {column} {row} {width} '{}'",
            serde_json::to_string(expected).unwrap_or_default()
        ),
        Assertion::State(path) => format!("AssertState{limit} {}", path.display()),
    }
}

fn command_kind(command: &Command) -> &'static str {
    match command {
        Command::Output(_) => "Output",
        Command::Require(_) => "Require",
        Command::Set { .. } => "Set",
        Command::Sleep(_) => "Sleep",
        Command::Type { .. } => "Type",
        Command::Wait { .. } => "Wait",
        Command::Key { .. } => "Key",
        Command::ScrollViewport { .. } => "ScrollViewport",
        Command::Mouse { .. } => "Mouse",
        Command::Resize { .. } => "Resize",
        Command::Assert { .. } => "Assert",
        Command::AssertExit { .. } => "AssertExit",
        Command::Hide => "Hide",
        Command::Show => "Show",
        Command::Env { .. } => "Env",
        Command::Copy(_) => "Copy",
        Command::Paste => "Paste",
        Command::Caption(_) => "Caption",
        Command::WindowTitle(_) => "WindowTitle",
        Command::Screenshot { .. } => "Screenshot",
        Command::State(_) => "State",
        Command::Source(_) => "Source",
    }
}

fn describe_mouse(
    event: &MouseEvent,
    modifiers: KeyModifiers,
    delay: Option<Duration>,
    duration: Option<Duration>,
) -> String {
    let mut text = String::new();
    for (held, name) in [
        (modifiers.ctrl, "Ctrl+"),
        (modifiers.alt, "Alt+"),
        (modifiers.shift, "Shift+"),
    ] {
        if held {
            text.push_str(name);
        }
    }
    let (name, arguments) = match event {
        MouseEvent::Move { column, row } => ("MouseMove", format!("{column} {row}")),
        MouseEvent::Down(button) => ("MouseDown", format!("{button:?}")),
        MouseEvent::Up(button) => ("MouseUp", format!("{button:?}")),
        MouseEvent::Scroll { direction, count } => {
            ("MouseScroll", format!("{direction:?} {count}"))
        }
    };
    text.push_str(name);
    if let Some(delay) = delay {
        text.push_str(&format!("@{}", describe_duration(delay)));
    }
    text.push_str(&format!(" {arguments}"));
    if let Some(duration) = duration {
        text.push_str(&format!(" duration: {}", describe_duration(duration)));
    }
    text
}

fn describe_value(value: &Value) -> String {
    match value {
        Value::String(value) => format!("\"{}\"", describe_text(value)),
        Value::Number(value) => value.to_string(),
        Value::Duration(value) => describe_duration(*value),
        Value::Bool(value) => value.to_string(),
    }
}

fn describe_wait_pattern(pattern: &WaitPattern) -> String {
    match pattern {
        WaitPattern::Contains(text) => format!("\"{}\"", describe_text(text)),
        WaitPattern::Regex(regex) => format!("/{}/", describe_regex(regex)),
    }
}

fn describe_key(key: &Key) -> String {
    let Key::Press { key, modifiers } = key;
    let mut parts = Vec::new();
    if modifiers.ctrl {
        parts.push("Ctrl".to_string());
    }
    if modifiers.alt {
        parts.push("Alt".to_string());
    }
    if modifiers.shift {
        parts.push("Shift".to_string());
    }
    parts.push(match key {
        KeyCode::Backspace => "Backspace".to_string(),
        KeyCode::Delete => "Delete".to_string(),
        KeyCode::Down => "Down".to_string(),
        KeyCode::End => "End".to_string(),
        KeyCode::Enter => "Enter".to_string(),
        KeyCode::Escape => "Escape".to_string(),
        KeyCode::Function(number) => format!("F{number}"),
        KeyCode::Home => "Home".to_string(),
        KeyCode::Insert => "Insert".to_string(),
        KeyCode::Left => "Left".to_string(),
        KeyCode::PageDown => "PageDown".to_string(),
        KeyCode::PageUp => "PageUp".to_string(),
        KeyCode::Right => "Right".to_string(),
        KeyCode::Space => "Space".to_string(),
        KeyCode::Tab => "Tab".to_string(),
        KeyCode::Up => "Up".to_string(),
        KeyCode::Char(ch) => ch.to_string(),
    });
    parts.join("+")
}

fn describe_duration(duration: Duration) -> String {
    let milliseconds = duration.as_millis();
    if milliseconds.is_multiple_of(1000) {
        format!("{}s", milliseconds / 1000)
    } else {
        format!("{milliseconds}ms")
    }
}

/// Describe text as a double-quoted tape string.
fn describe_text(text: &str) -> String {
    describe_chars(text, true)
}

/// Describe a regex as written between slashes, where backslashes and quotes are literal.
fn describe_regex(regex: &str) -> String {
    describe_chars(regex, false)
}

fn describe_chars(text: &str, quoted: bool) -> String {
    const MAX_CHARS: usize = 72;
    let mut output = String::new();
    let mut chars = text.chars();
    for ch in chars.by_ref().take(MAX_CHARS) {
        match ch {
            '\n' => output.push_str("\\n"),
            '\r' => output.push_str("\\r"),
            '\t' => output.push_str("\\t"),
            '"' if quoted => output.push_str("\\\""),
            '\\' if quoted => output.push_str("\\\\"),
            ch => output.push(ch),
        }
    }
    if chars.next().is_some() {
        output.push('…');
    }
    output
}

/// The cells a glide reports and how long each holds, one step per capture frame.
///
/// `Resize` uses the same path, with a grid size in place of a cell.
///
/// A mouse reports its position at a fixed rate, so a glide takes one step per capture interval
/// whatever its distance: each step is the cell on the straight line at that point in time, and
/// the last lands exactly on the target. The holds add up to exactly `duration`.
fn glide_path(
    from: (u16, u16),
    to: (u16, u16),
    duration: Duration,
    interval: Duration,
) -> Vec<((u16, u16), Duration)> {
    let interval = interval.as_nanos().max(1);
    let steps = duration.as_nanos().div_ceil(interval).max(1);
    let at = |start: u16, end: u16, step: u128| {
        let (start, end) = (f64::from(start), f64::from(end));
        (start + (end - start) * step as f64 / steps as f64).round() as u16
    };
    let elapsed = |step: u128| duration.mul_f64(step as f64 / steps as f64);
    (1..=steps)
        .map(|step| {
            let cell = (at(from.0, to.0, step), at(from.1, to.1, step));
            (cell, elapsed(step) - elapsed(step - 1))
        })
        .collect()
}

/// Warns once per process when betamax-core was compiled at `opt-level = 0`.
///
/// Unoptimized rendering is many times slower, which can make recordings stutter and waits time
/// out. This usually happens when betamax-core is a dev-dependency built in the dev profile.
fn warn_if_unoptimized() {
    static WARNED: std::sync::Once = std::sync::Once::new();
    if env!("BETAMAX_CORE_OPT_LEVEL") == "0" {
        WARNED.call_once(|| {
            tracing::warn!(
                "betamax-core was built without optimizations, so rendering is much slower; \
                 add `[profile.dev.package.\"*\"] opt-level = 3` to Cargo.toml or build with --release"
            );
        });
    }
}

/// Label a failure to write an output, unless the writer already gave a more specific code.
fn write_failed(error: Error) -> Error {
    error.or_code(DiagnosticCode::OutputWriteFailed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::media::Frame;
    use crate::runner::capture::{frames_equal, CapturedFrame};

    #[test]
    fn glide_takes_one_step_per_frame_and_ends_on_its_target() {
        let frame = Duration::from_millis(20);
        let path = glide_path((10, 5), (60, 5), Duration::from_millis(100), frame);
        let cells: Vec<_> = path.iter().map(|(cell, _)| *cell).collect();
        assert_eq!(cells, [(20, 5), (30, 5), (40, 5), (50, 5), (60, 5)]);
        assert!(path.iter().all(|(_, hold)| *hold == frame));

        // Short moves repeat cells rather than slowing down; the runner skips repeats.
        let path = glide_path((0, 0), (2, 1), Duration::from_millis(100), frame);
        assert_eq!(path.last().unwrap().0, (2, 1));
        assert_eq!(path.len(), 5);

        // Holds add up to the duration even when it is not a whole number of frames.
        let path = glide_path((0, 0), (9, 9), Duration::from_millis(55), frame);
        assert_eq!(path.len(), 3);
        let total: Duration = path.iter().map(|(_, hold)| *hold).sum();
        assert_eq!(total, Duration::from_millis(55));
        assert_eq!(path.last().unwrap().0, (9, 9));
    }

    #[test]
    fn assertions_are_described_in_tape_syntax() {
        let tape = Tape::parse(
            r#"AssertText "ready" AssertAbsent@100ms "error" AssertCells 0 1 '["界", " "]' AssertStyle 0 1 2 '{"bold":true}' AssertState baseline.json AssertText@3s "ready" AssertCells@0s 0 0 '["a"]' AssertStyle@50ms 0 1 2 '{"bold":true}' AssertState@1500ms baseline.json AssertExit 0 AssertExit@5s 3"#,
        )
        .unwrap();
        let described: Vec<_> = tape.commands.iter().map(describe_command).collect();
        assert_eq!(
            described,
            [
                r#"AssertText "ready""#,
                r#"AssertAbsent@100ms "error""#,
                r#"AssertCells 0 1 '["界"," "]'"#,
                r#"AssertStyle 0 1 2 '{"bold":true}'"#,
                "AssertState baseline.json",
                r#"AssertText@3s "ready""#,
                r#"AssertCells@0s 0 0 '["a"]'"#,
                r#"AssertStyle@50ms 0 1 2 '{"bold":true}'"#,
                "AssertState@1500ms baseline.json",
                "AssertExit 0",
                "AssertExit@5s 3",
            ]
        );
    }

    #[test]
    fn mouse_commands_are_described_in_tape_syntax() {
        let commands = [
            "MouseMove 4 2",
            "Ctrl+Alt+Shift+MouseDown Left",
            "MouseUp@40ms Middle",
            "MouseScroll Down 3",
            "MouseMove@1s 60 8 duration: 500ms",
            "Resize 50 16",
            "Resize 50 16 duration: 500ms",
        ];
        let tape = Tape::parse(&commands.join("\n")).unwrap();
        let described: Vec<_> = tape.commands.iter().map(describe_command).collect();
        assert_eq!(described, commands);
    }

    #[test]
    fn wait_regexes_are_described_as_written() {
        let tape = Tape::parse(r#"Wait+Screen /v1\.23 "ok"/ Wait "a\\b""#).unwrap();
        let described: Vec<_> = tape.commands.iter().map(describe_command).collect();
        assert_eq!(
            described,
            [r#"Wait+Screen /v1\.23 "ok"/"#, r#"Wait+Line "a\\b""#]
        );
    }

    #[test]
    fn transparent_margin_rejects_mp4_before_spawning_the_shell() {
        let tape = Tape::parse(
            "Output target/betamax-transparent.mp4\nSet MarginFill transparent\nSleep 1ms",
        )
        .unwrap();
        let error = Runner::new().run_artifacts(&tape).unwrap_err().to_string();
        assert!(
            error.contains("MP4 cannot carry MarginFill transparency"),
            "{error}"
        );
    }

    #[test]
    fn keyboard_overlay_changes_pixels_without_resizing_output() {
        let tape = Tape::parse(
            r#"
            Set Preset Default-0.1
            Set Width 180
            Set Height 120
            Set Padding 0
            Set KeyboardOverlay Input
            Type "abc"
            "#,
        )
        .unwrap();
        let settings = Settings::from_tape(&tape).unwrap();
        let frame = sized_test_frame(
            settings.presentation.terminal_canvas_width(),
            settings.presentation.terminal_canvas_height(),
            [255, 0, 0, 255],
        );

        let labels = vec!["\"abc\"".to_string()];
        let decorated = settings
            .presentation
            .decorate_frame_with_overlays(&frame, None, &labels)
            .unwrap();
        let rgba = decorated.rgba().unwrap();
        let bottom_left = rgba_pixel(&rgba, decorated.width, 1, decorated.height - 1);

        assert_eq!(decorated.width, 180);
        assert_eq!(decorated.height, 120);
        assert_ne!(bottom_left, [255, 0, 0, 255]);
    }

    #[test]
    fn decorating_during_the_run_matches_decorating_after_it() {
        let tape = Tape::parse(
            r#"
            Set Preset Default-0.1
            Set Width 180
            Set Height 120
            Set KeyboardOverlay Input
            Set WindowBar Colorful
            Type "abc"
            "#,
        )
        .unwrap();
        let settings = Settings::from_tape(&tape).unwrap();
        let width = settings.presentation.terminal_canvas_width();
        let height = settings.presentation.terminal_canvas_height();
        let frames = [
            (
                sized_test_frame(width, height, [255, 0, 0, 255]),
                Some("one"),
                vec!["a"],
            ),
            (
                sized_test_frame(width, height, [0, 255, 0, 255]),
                None,
                vec!["a", "Enter"],
            ),
            (
                sized_test_frame(width, height, [0, 0, 255, 255]),
                Some("two"),
                vec![],
            ),
        ];
        let memory = crate::media::FrameMemory::default();
        let mut decorator =
            Decorator::start(DecorateMode::During, true, &settings.presentation, &memory)
                .expect("a forced worker starts");
        let mut captured = Vec::new();
        for (frame, caption, labels) in &frames {
            let labels: Vec<String> = labels.iter().map(ToString::to_string).collect();
            let caption = caption.map(String::from);
            decorator.send(decorator::Job {
                frame: std::sync::Arc::new(frame.clone()),
                caption: caption.clone(),
                keyboard_overlay_labels: labels.clone(),
                window_title: Some("title".into()),
                background: None,
                pointer: None,
            });
            captured.push((
                CapturedFrame {
                    frame: KeptFrame::Raw(crate::media::PackedFrame::pack(frame)),
                    title_transition: false,
                    window_title: Some("title".into()),
                    background: None,
                    caption,
                    keyboard_overlay_labels: labels,
                    pointer: None,
                },
                Duration::from_millis(40),
            ));
        }
        let during = decorator.finish().unwrap();
        let after = settings
            .presentation
            .decorate_captured_frames(captured, &memory)
            .unwrap()
            .to_vec();
        assert_eq!(during.len(), after.len());
        for (during, (after, _)) in during.iter().zip(&after) {
            let during = during.unpack().unwrap();
            assert_eq!(during.width, after.width);
            assert_eq!(during.height, after.height);
            assert!(frames_equal(&during, after));
        }
    }

    #[test]
    fn batch_decoration_draws_keyboard_overlay_like_a_single_frame() {
        let tape = Tape::parse(
            r#"
            Set Preset Default-0.1
            Set Width 180
            Set Height 120
            Set Padding 0
            Set KeyboardOverlay Input
            Type "abc"
            "#,
        )
        .unwrap();
        let settings = Settings::from_tape(&tape).unwrap();
        let frame = sized_test_frame(
            settings.presentation.terminal_canvas_width(),
            settings.presentation.terminal_canvas_height(),
            [255, 0, 0, 255],
        );
        let captured = |labels: &[&str]| {
            (
                CapturedFrame {
                    frame: KeptFrame::Raw(crate::media::PackedFrame::pack(&frame)),
                    title_transition: false,
                    window_title: None,
                    background: None,
                    caption: None,
                    keyboard_overlay_labels: labels.iter().map(ToString::to_string).collect(),
                    pointer: None,
                },
                Duration::from_millis(40),
            )
        };

        // The batch shares one text renderer, so later frames reuse its font and glyph caches.
        let batch = settings
            .presentation
            .decorate_captured_frames(
                [captured(&["a"]), captured(&["a", "Enter"]), captured(&[])],
                &crate::media::FrameMemory::default(),
            )
            .unwrap()
            .to_vec();

        for ((decorated, _), labels) in batch.iter().zip([vec!["a"], vec!["a", "Enter"], vec![]]) {
            let labels: Vec<String> = labels.into_iter().map(String::from).collect();
            let single = settings
                .presentation
                .decorate_frame_with_overlays(&frame, None, &labels)
                .unwrap();
            assert!(frames_equal(decorated, &single), "labels {labels:?}");
        }
        assert!(!frames_equal(&batch[0].0, &batch[1].0));
        assert!(!frames_equal(&batch[0].0, &batch[2].0));
    }

    #[test]
    fn frame_style_reduces_terminal_canvas_like_vhs() {
        let tape = Tape::parse(
            r#"
            Set Preset Default-0.1
            Set Width 900
            Set Height 480
            Set Margin 12
            Set WindowBar Colorful
            Set WindowBarSize 34
            "#,
        )
        .unwrap();
        let settings = Settings::from_tape(&tape).unwrap();

        assert_eq!(settings.presentation.width, 900);
        assert_eq!(settings.presentation.height, 480);
        assert_eq!(settings.presentation.terminal_canvas_width(), 876);
        assert_eq!(settings.presentation.terminal_canvas_height(), 422);
    }

    #[test]
    fn empty_margin_fill_disables_margin_like_vhs() {
        let tape = Tape::parse(
            r#"
            Set Preset Default-0.1
            Set Width 900
            Set Height 480
            Set Margin 12
            Set MarginFill ""
            "#,
        )
        .unwrap();
        let settings = Settings::from_tape(&tape).unwrap();

        assert_eq!(settings.presentation.terminal_canvas_width(), 900);
        assert_eq!(settings.presentation.terminal_canvas_height(), 480);
    }

    #[test]
    fn decoration_keeps_requested_output_dimensions() {
        let tape = Tape::parse(
            r#"
            Set Preset Default-0.1
            Set Width 10
            Set Height 8
            Set Padding 0
            Set Margin 1
            Set WindowBar Colorful
            Set WindowBarSize 2
            "#,
        )
        .unwrap();
        let settings = Settings::from_tape(&tape).unwrap();
        let frame = sized_test_frame(
            settings.presentation.terminal_canvas_width(),
            settings.presentation.terminal_canvas_height(),
            [255, 0, 0, 255],
        );

        let decorated = settings
            .presentation
            .decorate_frame_with_overlays(&frame, None, &[])
            .unwrap();

        assert_eq!(decorated.width, 10);
        assert_eq!(decorated.height, 8);
    }

    #[test]
    fn caption_decoration_preserves_dimensions_and_changes_pixels() {
        let tape = Tape::parse(
            r#"
            Set Preset Default-0.1
            Set Width 180
            Set Height 120
            Set Padding 0
            Caption "Review checkpoint"
            "#,
        )
        .unwrap();
        let settings = Settings::from_tape(&tape).unwrap();
        let frame = sized_test_frame(
            settings.presentation.terminal_canvas_width(),
            settings.presentation.terminal_canvas_height(),
            [255, 0, 0, 255],
        );

        let plain = settings
            .presentation
            .decorate_frame_with_overlays(&frame, None, &[])
            .unwrap();
        let captioned = settings
            .presentation
            .decorate_frame_with_overlays(&frame, Some("Review checkpoint"), &[])
            .unwrap();

        assert_eq!(captioned.width, plain.width);
        assert_eq!(captioned.height, plain.height);
        assert_ne!(captioned.pixels, plain.pixels);
    }

    #[test]
    fn caption_text_keeps_padding_inset_without_margin() {
        let tape = Tape::parse(
            r#"
            Set Preset Default-0.1
            Set Width 320
            Set Height 120
            Set Padding 20
            Caption "BASELINE"
            "#,
        )
        .unwrap();
        let settings = Settings::from_tape(&tape).unwrap();
        let frame = sized_test_frame(
            settings.presentation.terminal_canvas_width(),
            settings.presentation.terminal_canvas_height(),
            [0, 0, 0, 255],
        );

        let captioned = settings
            .presentation
            .decorate_frame_with_overlays(&frame, Some("BASELINE"), &[])
            .unwrap();

        let row_top = settings.presentation.terminal_canvas_height();
        let fill = &captioned.pixels[row_top as usize * captioned.width as usize * 4..][..4];
        let ink_columns = (0..captioned.width)
            .filter(|&x| {
                (row_top..captioned.height).any(|y| {
                    let offset = (y as usize * captioned.width as usize + x as usize) * 4;
                    &captioned.pixels[offset..offset + 4] != fill
                })
            })
            .collect::<Vec<_>>();

        assert!(
            ink_columns.first().is_some_and(|&x| x >= 20),
            "caption ink starts at {:?}, inside the 20 px padding",
            ink_columns.first()
        );
    }

    #[test]
    fn presentation_overlays_reserve_space_below_terminal_canvas() {
        let tape = Tape::parse(
            r#"
            Set Preset Default-0.1
            Set Width 220
            Set Height 180
            Set Padding 0
            Set KeyboardOverlay Input
            Caption "Step 1"
            Type "abc"
            "#,
        )
        .unwrap();
        let settings = Settings::from_tape(&tape).unwrap();

        assert_eq!(settings.presentation.terminal_canvas_width(), 220);
        assert!(settings.presentation.terminal_canvas_height() < 180);

        let frame = sized_test_frame(
            settings.presentation.terminal_canvas_width(),
            settings.presentation.terminal_canvas_height(),
            [255, 0, 0, 255],
        );
        let labels = vec!["\"abc\"".to_string()];
        let decorated = settings
            .presentation
            .decorate_frame_with_overlays(&frame, Some("Step 1"), &labels)
            .unwrap();
        let rgba = decorated.rgba().unwrap();

        let terminal_bottom_y = settings
            .presentation
            .terminal_canvas_height()
            .saturating_sub(1);
        let first_overlay_y = settings.presentation.terminal_canvas_height();
        let terminal_pixel = rgba_pixel(&rgba, decorated.width, 1, terminal_bottom_y);
        let overlay_pixel = rgba_pixel(&rgba, decorated.width, 1, first_overlay_y);

        assert_eq!(terminal_pixel, [255, 0, 0, 255]);
        assert_ne!(overlay_pixel, [255, 0, 0, 255]);
        assert_ne!(
            rgba_pixel(&rgba, decorated.width, 110, decorated.height - 1),
            [255, 0, 0, 255]
        );
    }

    #[test]
    fn trailing_hide_keeps_cleanup_frame_out_of_gif() {
        let visible_frame = test_frame([255, 0, 0, 255]);
        let cleanup_frame = test_frame([0, 255, 0, 255]);
        let mut capture = CaptureState {
            visible: false,
            ..CaptureState::default()
        };
        capture.frames.push((
            CapturedFrame {
                frame: KeptFrame::Raw(crate::media::PackedFrame::pack(&visible_frame)),
                caption: None,
                keyboard_overlay_labels: Vec::new(),
                pointer: None,
                window_title: None,
                background: None,
                title_transition: false,
            },
            Duration::from_millis(20),
        ));

        append_final_gif_frame(&mut capture, cleanup_frame, Duration::from_millis(20));

        assert_eq!(capture.frames.len(), 1);
        assert!(frames_equal(
            &capture.frames[0].0.frame.unpack().unwrap(),
            &visible_frame
        ));
    }

    #[test]
    fn repeated_visible_frames_extend_delay() {
        let frame = test_frame([255, 0, 0, 255]);
        let mut capture = CaptureState::default();

        append_visible_frame(&mut capture, frame.clone(), Duration::from_millis(20));
        append_visible_frame(&mut capture, frame.clone(), Duration::from_millis(20));
        append_final_gif_frame(&mut capture, frame.clone(), Duration::from_millis(20));

        assert_eq!(capture.frames.len(), 1);
        assert_eq!(capture.frames[0].1, Duration::from_millis(60));
        assert!(frames_equal(
            &capture.frames[0].0.frame.unpack().unwrap(),
            &frame
        ));
    }

    #[test]
    fn keyboard_overlay_lingers_then_expires() {
        let frame = test_frame([255, 0, 0, 255]);
        let mut capture = CaptureState::default();

        capture.keyboard_overlay.queue("Enter".to_string());
        append_visible_frame(&mut capture, frame.clone(), Duration::from_millis(500));
        append_visible_frame(&mut capture, frame.clone(), Duration::from_millis(500));
        append_visible_frame(&mut capture, frame.clone(), Duration::from_millis(600));
        append_visible_frame(&mut capture, frame, Duration::from_millis(20));

        assert_eq!(capture.frames.len(), 4);
        assert_eq!(capture.frames[0].0.keyboard_overlay_labels, vec!["Enter"]);
        assert_eq!(capture.frames[1].0.keyboard_overlay_labels, vec!["Enter"]);
        assert_eq!(capture.frames[2].0.keyboard_overlay_labels, vec!["Enter"]);
        assert!(capture.frames[3].0.keyboard_overlay_labels.is_empty());
    }

    fn test_frame(pixel: [u8; 4]) -> Frame {
        sized_test_frame(1, 1, pixel)
    }

    fn sized_test_frame(width: u32, height: u32, pixel: [u8; 4]) -> Frame {
        let pixel_count = width as usize * height as usize;
        Frame {
            width,
            height,
            stride: width as usize * 4,
            format: crate::media::PixelFormat::Rgba8,
            pixels: pixel.repeat(pixel_count),
        }
    }

    fn rgba_pixel(rgba: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
        let offset = ((y as usize * width as usize) + x as usize) * 4;
        [
            rgba[offset],
            rgba[offset + 1],
            rgba[offset + 2],
            rgba[offset + 3],
        ]
    }
}
