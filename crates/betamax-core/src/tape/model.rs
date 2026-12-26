use std::path::{Path, PathBuf};
use std::time::Duration;

use super::TapeWarning;
use crate::Result;

/// Parsed tape source.
///
/// A tape is an ordered command stream. It preserves configuration, environment, output, and
/// runtime commands in one vector because ordering matters for validation and execution. Use
/// [`Tape::parse`](super::Tape::parse) for source text and [`Tape::add_output`] when a caller
/// wants to append an additional primary output path outside the tape file.
#[derive(Debug, Clone, PartialEq)]
pub struct Tape {
    /// Parsed commands in execution order.
    ///
    /// Configuration commands such as [`Command::Set`], [`Command::Env`], [`Command::Require`],
    /// and [`Command::Output`] are kept in this same stream because they are ordered in the input
    /// language. See [`Tape::header_len`] for how their position changes what they do.
    pub commands: Vec<Command>,
    /// Where each parsed command came from, in the same order as [`Tape::commands`]: `line 4`, or
    /// for a sourced tape, `setup.tape line 2, sourced at demo.tape line 1`.
    ///
    /// Commands added after parsing, such as by [`Tape::add_output`], have no entry. Use
    /// [`Tape::location`] to look up a command's location.
    pub locations: Vec<String>,
}

impl Tape {
    /// Parse a VHS-style tape source string into commands.
    ///
    /// Words follow shell-like quoting and backslash escaping, except that an unquoted `/regex/`
    /// after a wait command or `Set WaitPattern` is kept exactly as written, as in VHS. Blank lines
    /// and lines whose trimmed form starts with `#` are ignored. A single physical line may
    /// contain multiple commands, for example `Type "echo hi" Enter Sleep 1s`.
    ///
    /// This parser validates syntax, known command names, duration literals, and regex literals. It
    /// deliberately does not validate executable availability, output extension support, theme
    /// names, or whether a parsed command has an implementation in the runner.
    ///
    /// # Errors
    ///
    /// Returns an error when tokenization fails, a command is unknown, a required argument is
    /// missing, a duration or regex is invalid, or the tape uses `Source`, which needs
    /// [`Tape::parse_file`] or [`Tape::parse_with_sources`] to resolve paths. Warnings are
    /// discarded; use [`Tape::parse_with_sources`] to receive them.
    pub fn parse(source: &str) -> Result<Self> {
        super::parser::parse_tape(source, None)
    }

    /// Read and parse the tape at `path`, inlining `Source` commands.
    ///
    /// See [`Tape::parse_with_sources`] for how `Source` is expanded and which warnings `warn`
    /// receives.
    ///
    /// # Errors
    ///
    /// Returns an error when the file cannot be read or [`Tape::parse_with_sources`] fails.
    pub fn parse_file(path: &Path, warn: &mut dyn FnMut(TapeWarning)) -> Result<Self> {
        let source = std::fs::read_to_string(path).map_err(|err| {
            crate::Error::new(
                crate::DiagnosticCode::TapeUnreadable,
                format!("failed to read {}: {err}", path.display()),
            )
        })?;
        Self::parse_with_sources(&source, Some(path), warn)
    }

    /// Parse tape source read from `tape_path` (or stdin when `None`), inlining `Source` commands.
    ///
    /// Each `Source other.tape` is replaced by the commands of that tape, which may itself use
    /// `Source`. A relative path resolves against the directory of the tape that contains the
    /// `Source` line, then the current directory. `Output` commands in sourced tapes are dropped
    /// with a warning so they cannot replace the parent's outputs. [`Tape::header_len`] applies to
    /// the expanded stream, so a sourced tape's `Set`, `Env`, and `Require` act as header commands
    /// only when `Source` comes before the first runtime command.
    ///
    /// `warn` receives non-fatal warnings in command order: a dropped sourced `Output`, startup
    /// commands after runtime commands (see [`Tape::header_len`]), and `Type` with several
    /// strings. Warnings never change parse success.
    ///
    /// # Errors
    ///
    /// Returns the [`Tape::parse`] errors, plus errors for a `Source` path that is missing, empty,
    /// not a `.tape` file, part of a cycle, or nested more than 16 tapes deep. Errors inside a
    /// sourced tape name that tape and its line, followed by where it was sourced.
    pub fn parse_with_sources(
        source: &str,
        tape_path: Option<&Path>,
        warn: &mut dyn FnMut(TapeWarning),
    ) -> Result<Self> {
        super::parser::parse_tape(
            source,
            Some(super::parser::SourceContext::new(tape_path, warn)),
        )
    }

    /// Number of leading header commands.
    ///
    /// The header is the leading run of `Output`, `Set`, `Env`, and `Require` commands; the first
    /// other command starts the runtime section. This is the one place the rule lives. Following
    /// VHS, startup commands after the header are accepted but behave differently:
    ///
    /// - `Set TypingSpeed`, `Set MousePointer`, and `Set MousePointerColor` take effect from their
    ///   position.
    /// - `Set Shell`, `Env`, and `Require` apply to the whole tape, as if written in the header.
    /// - Any other `Set` is ignored.
    /// - `Output` applies to the whole tape wherever it appears.
    ///
    /// [`Tape::parse_with_sources`] warns about each of these except `Output` and the settings
    /// that take effect from their position.
    pub fn header_len(&self) -> usize {
        self.commands
            .iter()
            .position(|command| {
                !matches!(
                    command,
                    Command::Output(_)
                        | Command::Set { .. }
                        | Command::Env { .. }
                        | Command::Require(_)
                )
            })
            .unwrap_or(self.commands.len())
    }

    /// Iterate over the commands that configure the run before the shell starts.
    ///
    /// This is every header command plus the startup commands that apply to the whole tape from
    /// later positions. See [`Tape::header_len`].
    pub fn startup_commands(&self) -> impl Iterator<Item = &Command> {
        self.indexed_startup_commands().map(|(_, command)| command)
    }

    /// [`Tape::startup_commands`] with each command's index, for looking up its location.
    pub(crate) fn indexed_startup_commands(&self) -> impl Iterator<Item = (usize, &Command)> {
        let header_len = self.header_len();
        self.commands
            .iter()
            .enumerate()
            .filter(move |(index, command)| {
                *index < header_len
                    || match command {
                        Command::Set { key, .. } => key == "Shell",
                        Command::Env { .. } | Command::Require(_) | Command::Output(_) => true,
                        _ => false,
                    }
            })
    }

    /// Iterate over top-level `Output` paths in source order.
    ///
    /// Inline `Screenshot` and `State` paths are not returned here because they are command outputs
    /// rather than the primary tape outputs used by CLI defaults.
    pub fn outputs(&self) -> impl Iterator<Item = &PathBuf> {
        self.commands.iter().filter_map(|command| match command {
            Command::Output(path) => Some(path),
            _ => None,
        })
    }

    /// Where the command at `index` came from, or `None` for a command added after parsing.
    ///
    /// ```
    /// use betamax_core::Tape;
    ///
    /// # fn main() -> betamax_core::Result<()> {
    /// let tape = Tape::parse("Type \"ls\"\n\nEnter Sleep 1s")?;
    /// assert_eq!(tape.location(0), Some("line 1"));
    /// assert_eq!(tape.location(2), Some("line 3"));
    /// assert_eq!(tape.location(3), None);
    /// # Ok(())
    /// # }
    /// ```
    pub fn location(&self, index: usize) -> Option<&str> {
        self.locations.get(index).map(String::as_str)
    }

    /// Append a primary output path.
    ///
    /// The CLI uses this when a user supplies an output path outside the tape file. Appending keeps
    /// the operation simple and preserves the same behavior as writing an `Output` command at the
    /// end of the configuration block. The appended command has no [`Tape::location`].
    pub fn add_output(&mut self, path: PathBuf) {
        self.commands.push(Command::Output(path));
    }
}

/// Parsed tape command.
///
/// The enum is intentionally close to the textual tape language. [`Command::Source`] only
/// appears in tapes built by hand: [`Tape::parse_file`] inlines sourced tapes, [`Tape::parse`]
/// rejects `Source`, and the runner returns an error if it meets one. Use [`Tape::parse`] to
/// construct commands from source text and [`crate::Runner`] to execute them.
#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    /// Primary output requested by the tape or CLI.
    ///
    /// The runner classifies this by extension: `.gif`, `.webp`, `.png`, `.json`, `.webm`, `.mp4`,
    /// or an extensionless directory for a PNG frame sequence.
    Output(PathBuf),
    /// Require an executable to be present on `PATH` before running the tape.
    Require(String),
    /// Set a runner option such as dimensions, typography, theme, or timing.
    ///
    /// The runner rejects unknown settings and values with mismatched types before starting the
    /// shell.
    Set {
        /// Setting name exactly as written after `Set`.
        key: String,
        /// Parsed setting value. The parser infers primitive types before falling back to string.
        value: Value,
    },
    /// Pause execution for a fixed duration.
    Sleep(Duration),
    /// Type Unicode text into the PTY one scalar value at a time.
    Type {
        /// Text to write to the PTY.
        text: String,
        /// Optional per-character delay from `Type@duration`; runner defaults apply when absent.
        delay: Option<Duration>,
    },
    /// Wait until terminal text matches a pattern, or the shell returns to a prompt.
    ///
    /// Waits require capture because matching is performed against libghostty-vt terminal state,
    /// not raw PTY bytes.
    Wait {
        /// Text scope to inspect while waiting.
        target: WaitTarget,
        /// Optional command-specific pattern. When absent, the runner's default wait pattern is
        /// used, currently a VHS-style prompt regex. [`WaitTarget::Prompt`] ignores it.
        pattern: Option<WaitPattern>,
        /// Optional timeout from `Wait@duration`; runner defaults apply when absent.
        timeout: Option<Duration>,
    },
    /// Send a named key press, optionally with modifiers and repeat count.
    Key {
        /// Key identity and modifiers.
        key: Key,
        /// Optional delay after each press.
        delay: Option<Duration>,
        /// Repeat count parsed from the token after the key name; defaults to one.
        count: u16,
    },
    /// Move the terminal viewport through scrollback without sending input to the program.
    ///
    /// This is VHS's `ScrollUp`/`ScrollDown`. Use [`MouseEvent::Scroll`] to send wheel input to
    /// the program instead. Input commands return the viewport to the bottom first.
    ScrollViewport {
        /// Direction to move the viewport.
        direction: ViewportDirection,
        /// Optional delay after each row; the capture interval applies when absent.
        delay: Option<Duration>,
        /// Number of rows to move; defaults to one.
        count: u16,
    },
    /// Send a mouse action at the current zero-based terminal cell position.
    Mouse {
        /// Motion, button transition, or wheel ticks.
        event: MouseEvent,
        /// Modifiers active for this action only.
        modifiers: KeyModifiers,
        /// Optional delay after the action; the capture interval applies when absent, except
        /// after a glide, which already takes its `duration`.
        delay: Option<Duration>,
        /// For a move, glide from the current pointer to the target over this time instead of
        /// jumping, reporting one position per capture frame (`MouseMove 9 4 duration: 500ms`).
        duration: Option<Duration>,
    },
    /// Resize the live PTY, terminal grid, and drawn window, keeping the output image's size.
    Resize {
        /// Positive terminal column count.
        columns: u16,
        /// Positive terminal row count.
        rows: u16,
        /// Step from the current size to this one over this time instead of jumping, one size per
        /// capture frame (`Resize 50 16 duration: 500ms`).
        duration: Option<Duration>,
    },
    /// Check the visible terminal; passes on the first frame where the condition holds.
    Assert {
        /// Condition to check.
        assertion: Assertion,
        /// Optional limit from `@duration`, after which the assertion fails; the runner's wait
        /// timeout applies when absent. Zero checks once, without waiting for more output.
        ///
        /// `AssertAbsent@duration` instead sets [`Assertion::Absent`]'s observation period, which
        /// takes precedence over this limit.
        timeout: Option<Duration>,
    },
    /// Wait for the program the tape started to exit, then require its exit status.
    ///
    /// This is the `Set Shell` program, or the default shell. It is not the last command typed
    /// into a shell that is still running, whose status the terminal never sees.
    AssertExit {
        /// Exit status the program must return.
        status: u8,
        /// Optional limit from `@duration`; the runner's wait timeout applies when absent.
        timeout: Option<Duration>,
    },
    /// Stop recording frames while continuing to execute and update terminal state.
    Hide,
    /// Resume recording and immediately capture the current terminal frame.
    Show,
    /// Set an environment variable for the spawned PTY process.
    Env {
        /// Environment variable name.
        key: String,
        /// Environment variable value.
        value: String,
    },
    /// Store text in the tape-local clipboard.
    Copy(String),
    /// Write the tape-local clipboard into the PTY.
    Paste,
    /// Set presentation text rendered on later media frames.
    ///
    /// Captions are not PTY input and do not participate in waits. An empty string clears the
    /// active caption.
    Caption(String),
    /// Change the displayed window title in tape order, without changing terminal state.
    WindowTitle(String),
    /// VHS `Source`; [`Tape::parse_file`] replaces it with the sourced tape's commands.
    Source(PathBuf),
    /// Capture an immediate PNG or WebP screenshot without changing the primary outputs.
    Screenshot {
        /// Image path.
        path: PathBuf,
        /// Whether to draw the mouse pointer, as `Screenshot+Mouse` does.
        mouse: bool,
    },
    /// Write an immediate JSON state snapshot without changing the primary outputs.
    State(PathBuf),
}

/// Parsed primitive value for a `Set` command.
///
/// Values are inferred by the parser before the runner knows which setting is being applied. That
/// means a syntactically valid [`Value`] can still be rejected later if it is not the kind expected
/// by the target setting. See the repository tape reference for setting names, accepted value
/// kinds, and defaults.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    /// A string value, usually from a quoted tape token or a value that did not parse as a
    /// primitive.
    String(String),
    /// A numeric value, including percentage values normalized to `0.0..=1.0`.
    Number(f64),
    /// A duration literal such as `500ms`, `1s`, or `2 minutes`.
    Duration(Duration),
    /// A boolean literal accepted by Rust's `bool` parser.
    Bool(bool),
}

/// Parsed key command.
///
/// A command names a key to press and release. The runner sends the release only to programs that
/// ask for it. Holding a key, scan codes, and platform keyboard layouts are outside the tape
/// language.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Key {
    /// A key press, followed by its release.
    Press {
        /// Logical key code.
        key: KeyCode,
        /// Keyboard modifiers to encode with the key.
        modifiers: KeyModifiers,
    },
}

/// Logical key code accepted by the tape parser.
///
/// These are mapped to terminal escape sequences by Betamax's key encoder. Printable text should
/// usually use [`Command::Type`] instead; [`KeyCode::Char`] is for one-character key commands such
/// as `Ctrl+C`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyCode {
    /// Backspace key.
    Backspace,
    /// Delete key.
    Delete,
    /// Down arrow key.
    Down,
    /// End key.
    End,
    /// Enter/return key.
    Enter,
    /// Escape key.
    Escape,
    /// Function key number. The parser accepts F1 through F25.
    Function(u8),
    /// Home key.
    Home,
    /// Insert key.
    Insert,
    /// Left arrow key.
    Left,
    /// Page Down key.
    PageDown,
    /// Page Up key.
    PageUp,
    /// Right arrow key.
    Right,
    /// Space key.
    Space,
    /// Tab key.
    Tab,
    /// Up arrow key.
    Up,
    /// A single Unicode scalar from a one-character key token.
    Char(char),
}

/// Modifier keys attached to a key press.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct KeyModifiers {
    /// Whether the `Alt` modifier was present.
    pub alt: bool,
    /// Whether the `Ctrl` modifier was present.
    pub ctrl: bool,
    /// Whether the `Shift` modifier was present.
    pub shift: bool,
}

/// What a wait command inspects.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WaitTarget {
    /// Match only the cursor's current viewport line.
    Line,
    /// Match all visible screen text.
    Screen,
    /// Wait for the shell to be at an empty prompt. Uses no pattern.
    Prompt,
}

/// Pattern used by a wait command.
///
/// Patterns are matched by the runner against either the current cursor line or the visible screen,
/// depending on [`WaitTarget`]. Regex strings are stored without surrounding slash delimiters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WaitPattern {
    /// Plain substring match.
    Contains(String),
    /// Regular expression match without surrounding slash delimiters.
    Regex(String),
}

/// Mouse action in terminal cells, independent of media decorations.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseEvent {
    /// Move to a zero-based column and row; held buttons turn motion into dragging.
    Move {
        /// Column, with zero at the left edge.
        column: u16,
        /// Row, with zero at the top edge.
        row: u16,
    },
    /// Press a button at the current position.
    Down(MouseButton),
    /// Release a previously pressed button at the current position.
    Up(MouseButton),
    /// Send discrete wheel ticks at the current position.
    Scroll {
        /// Wheel direction.
        direction: ScrollDirection,
        /// Positive number of ticks.
        count: u16,
    },
}

/// Physical mouse button supported by tape commands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseButton {
    /// Left button.
    Left,
    /// Middle button.
    Middle,
    /// Right button.
    Right,
}

/// Direction of discrete wheel input, rather than viewport movement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScrollDirection {
    /// Wheel up.
    Up,
    /// Wheel down.
    Down,
    /// Wheel left.
    Left,
    /// Wheel right.
    Right,
}

/// Direction of viewport movement through scrollback.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewportDirection {
    /// Toward older scrollback rows.
    Up,
    /// Toward the active screen.
    Down,
}

/// A checkpoint condition, met on the first frame where it holds within the assertion's limit. A
/// timed absence must instead hold on every frame in its period.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Assertion {
    /// Require a visible screen substring at the checkpoint.
    Text(String),
    /// Require a substring to be absent, optionally throughout a bounded observation interval.
    Absent {
        /// Literal substring that must not appear.
        text: String,
        /// Optional observation period after the checkpoint frame.
        duration: Option<Duration>,
    },
    /// Match an exact horizontal range of terminal cell graphemes.
    Cells {
        /// Zero-based starting column.
        column: u16,
        /// Zero-based row.
        row: u16,
        /// One expected grapheme (or space) per physical terminal cell.
        text: Vec<String>,
    },
    /// Check foreground/background and attributes across a horizontal cell range.
    Style {
        /// Zero-based starting column.
        column: u16,
        /// Zero-based row.
        row: u16,
        /// Positive number of cells.
        width: u16,
        /// Optional colors constrain only specified colors; attributes match exactly.
        expected: crate::ghostty::StateStyle,
    },
    /// Compare all captured state fields with an explicitly supplied JSON baseline.
    State(PathBuf),
}
