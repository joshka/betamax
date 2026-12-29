//! Startup configuration and execution timing for the runner.
//!
//! Apply tape settings in source order, then derive the PTY grid from presentation geometry.
//! Feature modules own decoration and overlay behavior; this module owns startup dispatch and
//! diagnostics for unknown settings and incorrect value kinds.

use std::ffi::OsString;
use std::path::Path;
use std::time::Duration;

use regex::Regex;

use super::failure::location;
use super::insets::Insets;
use super::keyboard_overlay::{parse_keyboard_overlay_location, parse_keyboard_overlay_mode};
use super::mouse_pointer::PointerSettings;
use super::presentation::Presentation;
use super::preset::Preset;
use crate::environment::InheritedEnvironment;
use crate::ghostty::TerminalTheme;
use crate::media::{GifColors, WebpCompression};
use crate::shell::{split_command, DEFAULT_SHELL};
use crate::tape::{Command, Tape, Value, WaitPattern};
use crate::wait::regex_source;
use crate::{DiagnosticCode, Error, Result};

/// Default capture cadence in frames per second.
const DEFAULT_FRAMERATE: u16 = 50;
/// Default delay between characters typed by `Type`.
const DEFAULT_TYPING_DELAY: Duration = Duration::from_millis(50);
/// Default playback multiplier.
const DEFAULT_PLAYBACK_SPEED: f64 = 1.0;
/// Smallest accepted playback multiplier.
///
/// This prevents `Set PlaybackSpeed 0` from creating infinite frame delays while still allowing
/// very slow playback for debugging.
const MIN_PLAYBACK_SPEED: f64 = 0.01;
/// Divisor that turns a `LoopOffset` percentage into a fraction of the frame count.
const PERCENT_DIVISOR: f64 = 100.0;
/// Default timeout for wait commands.
const DEFAULT_WAIT_TIMEOUT: Duration = Duration::from_secs(15);
/// Default wait pattern matching Betamax's VHS-style prompt.
const DEFAULT_WAIT_PATTERN: &str = ">$";
/// Minimum effective frame rate used in timing calculations.
const MIN_EFFECTIVE_FRAMERATE: u16 = 1;
/// Cursor blink uses a two-phase on/off cycle.
const CURSOR_BLINK_PHASES: usize = 2;

/// Startup execution settings and the presentation configuration for one tape run.
///
/// Values are produced by [`Settings::from_tape_in`]. Callers should not construct this type
/// manually because `columns` and `rows` are derived from several pixel/text settings after all
/// tape commands have been applied.
#[derive(Debug, Clone)]
pub(super) struct Settings {
    /// Shell command and optional explicit arguments from `Set Shell`.
    pub(super) shell: Vec<OsString>,
    /// Output geometry, terminal appearance, and decoration configuration.
    pub(super) presentation: Presentation,
    /// Terminal grid columns derived from canvas width, padding, and text metrics.
    pub(super) columns: u16,
    /// Terminal grid rows derived from canvas height, padding, and text metrics.
    pub(super) rows: u16,
    /// Capture cadence in frames per second.
    pub(super) framerate: u16,
    /// Playback multiplier applied to output frame delays, not to PTY execution timing.
    pub(super) playback_speed: f64,
    /// Animated-output rotation offset.
    ///
    /// Bare numbers and `%` values are a percentage of the frame count, matching VHS. Durations
    /// are a Betamax extension measured at the capture framerate.
    pub(super) loop_offset: LoopOffset,
    /// Default per-character delay for `Type`.
    pub(super) typing_delay: Duration,
    /// Whether captured frames should blink the cursor according to the output framerate.
    pub(super) cursor_blink: bool,
    /// Animated WebP compression from `Set WebpQuality`; lossless unless a quality is set.
    pub(super) webp_compression: WebpCompression,
    /// Whether GIFs dither colors that do not fit their palette, from `Set GifDither`.
    pub(super) gif_dither: bool,
    /// Default wait pattern used when a wait command does not provide one.
    pub(super) wait_pattern: WaitPattern,
    /// Default timeout for wait commands.
    pub(super) wait_timeout: Duration,
    /// How the shell's environment differs from the one Betamax runs in.
    pub(super) inherited_environment: InheritedEnvironment,
    /// Tape-provided environment overrides applied after Betamax defaults.
    pub(super) env: Vec<(String, String)>,
    /// Pixel or cell sizing chosen by the tape for each axis.
    sizing: Sizing,
}

/// How the tape sized each axis.
///
/// Presets set pixel defaults without claiming an axis, so `Set Rows` can follow any preset. An
/// explicit `Set Width` or `Set Height` conflicts with cells on the same axis, matching VHS.
#[derive(Debug, Clone, Copy, Default)]
struct Sizing {
    width: AxisSizing,
    height: AxisSizing,
}

/// Sizing source for one output axis.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum AxisSizing {
    /// Fit cells into the preset or default pixel size.
    #[default]
    Default,
    /// Fit cells into an explicit `Set Width` or `Set Height`.
    Pixels,
    /// Grow the output to hold exactly this many cells.
    Cells(u16),
}

impl AxisSizing {
    /// Record a pixel setting, rejecting a cell setting on the same axis.
    fn set_pixels(&mut self, pixels: &str, cells: &str) -> Result<()> {
        if matches!(self, Self::Cells(_)) {
            return Err(both_sizes_error(pixels, cells));
        }
        *self = Self::Pixels;
        Ok(())
    }

    /// Record a cell setting, rejecting a pixel setting on the same axis.
    fn set_cells(&mut self, value: f64, pixels: &str, cells: &str) -> Result<()> {
        if *self == Self::Pixels {
            return Err(both_sizes_error(pixels, cells));
        }
        if value.fract() != 0.0 || !(1.0..=f64::from(u16::MAX)).contains(&value) {
            return Err(Error::new(
                DiagnosticCode::InvalidSetting,
                format!(
                    "Set {cells} expects a whole number of cells in 1..={}, got {value}",
                    u16::MAX
                ),
            ));
        }
        *self = Self::Cells(value as u16);
        Ok(())
    }

    fn cells(self) -> Option<u16> {
        match self {
            Self::Cells(cells) => Some(cells),
            _ => None,
        }
    }
}

/// Explain a pixel and cell setting that size the same axis.
fn both_sizes_error(pixels: &str, cells: &str) -> crate::Error {
    Error::new(
        DiagnosticCode::ConflictingSettings,
        format!("cannot set both {pixels} and {cells}; {cells} sizes the output to fit the grid"),
    )
}

impl Settings {
    /// [`Settings::from_tape_in`] without a tape directory.
    #[cfg(test)]
    pub(super) fn from_tape(tape: &Tape) -> Result<Self> {
        Self::from_tape_in(tape, None)
    }

    /// Build execution settings by applying startup commands in tape order.
    ///
    /// The Default preset selects Framed; explicit settings override the selected preset.
    /// After all settings are applied, derive the terminal grid from resolved pixel/text geometry.
    ///
    /// Apply `Set` and `Env`, and reserve caption space when the tape uses captions.
    /// Output paths, waits, key presses, and
    /// runtime commands are intentionally ignored because they are handled by output classification
    /// and command execution. This keeps startup settings deterministic and avoids side effects
    /// while validating tape configuration.
    ///
    /// Relative asset paths such as a `MarginFill` image resolve against the working directory,
    /// then `tape_dir`.
    pub(super) fn from_tape_in(tape: &Tape, tape_dir: Option<&Path>) -> Result<Self> {
        let mut settings = Self::resolve(tape)?;
        settings.presentation.prepare_backdrop(tape_dir)?;
        Ok(settings)
    }

    /// Resolve and check every setting without opening the `MarginFill` image.
    ///
    /// Errors about one setting start with its tape location.
    pub(super) fn resolve(tape: &Tape) -> Result<Self> {
        let theme = TerminalTheme::default();
        let mut settings = Self {
            shell: vec![OsString::from(DEFAULT_SHELL)],
            columns: 0,
            rows: 0,
            framerate: DEFAULT_FRAMERATE,
            playback_speed: DEFAULT_PLAYBACK_SPEED,
            loop_offset: LoopOffset::Percent(0.0),
            typing_delay: DEFAULT_TYPING_DELAY,
            presentation: Presentation::new(theme)?,
            cursor_blink: true,
            webp_compression: WebpCompression::Lossless,
            gif_dither: false,
            wait_pattern: WaitPattern::Regex(DEFAULT_WAIT_PATTERN.to_string()),
            wait_timeout: DEFAULT_WAIT_TIMEOUT,
            inherited_environment: InheritedEnvironment::default(),
            env: Vec::new(),
            sizing: Sizing::default(),
        };

        let preset = Preset::from_tape(tape)?;
        preset.apply(&mut settings.presentation)?;

        for (index, command) in tape.indexed_startup_commands() {
            match command {
                Command::Env { key, value } => settings.env.push((key.clone(), value.clone())),
                Command::Set { key, .. } if key == "Preset" => {}
                Command::Set { key, .. } if !known_setting(key) => {
                    return Err(Error::unknown_name(
                        DiagnosticCode::UnknownSetting,
                        &location(tape, index),
                        "setting",
                        key,
                    ));
                }
                Command::Set { key, value } => settings
                    .apply_set(key, value)
                    .map_err(|error| error.at(&location(tape, index)))?,
                _ => {}
            }
        }
        for (index, command) in tape.commands.iter().enumerate().skip(tape.header_len()) {
            match command {
                // These are applied as the run reaches them; validate them now so a bad value
                // fails before the shell starts.
                Command::Set { key, value } if key == "TypingSpeed" => {
                    typing_delay(value).map_err(|error| error.at(&location(tape, index)))?;
                }
                Command::Set { key, value } if PointerSettings::handles(key) => {
                    PointerSettings::default()
                        .set(key, value)
                        .map_err(|error| error.at(&location(tape, index)))?;
                }
                Command::Caption(text) if !text.trim().is_empty() => {
                    settings.presentation.caption_overlay = true;
                }
                _ => {}
            }
        }

        preset.resolve_surfaces(&mut settings.presentation);
        settings.apply_terminal_grid();
        settings.presentation.check_terminal_room()?;
        settings.make_decoration_room()?;
        Ok(settings)
    }

    /// Apply one known `Set` command to the runtime settings.
    ///
    /// Type-mismatched settings are errors, as unknown names are in the caller. That makes typoed
    /// tapes fail before PTY startup instead of silently rendering with defaults.
    ///
    /// Numeric conversions currently follow VHS's permissive behavior by truncating `f64` tape
    /// values into integer pixel and frame settings. Validation is deliberately stricter for known
    /// setting names: `Set Width "1200"` is rejected rather than interpreted as a string.
    fn apply_set(&mut self, key: &str, value: &Value) -> Result<()> {
        match (key, value) {
            ("Shell", Value::String(shell)) => {
                let parts = split_command(shell, cfg!(windows)).map_err(|error| {
                    Error::new(
                        DiagnosticCode::InvalidSetting,
                        format!("invalid Shell setting `{shell}`: {error}"),
                    )
                })?;
                self.shell = parts.into_iter().map(OsString::from).collect();
            }
            ("Environment", Value::String(environment)) => {
                self.inherited_environment = InheritedEnvironment::parse(environment)?;
            }
            ("Width", Value::Number(width)) => {
                self.sizing.width.set_pixels("Width", "Columns")?;
                self.presentation.width = *width as u32;
            }
            ("Height", Value::Number(height)) => {
                self.sizing.height.set_pixels("Height", "Rows")?;
                self.presentation.height = *height as u32;
            }
            ("Columns", Value::Number(columns)) => {
                self.sizing.width.set_cells(*columns, "Width", "Columns")?;
            }
            ("Rows", Value::Number(rows)) => {
                self.sizing.height.set_cells(*rows, "Height", "Rows")?;
            }
            ("FontSize", Value::Number(font_size)) => {
                self.presentation.text.font_size = *font_size as f32
            }
            ("FontFamily", Value::String(font_family)) => {
                self.presentation.text.font_family = Some(font_family.clone());
            }
            ("LetterSpacing", Value::Number(letter_spacing)) => {
                self.presentation.text.letter_spacing = *letter_spacing as f32;
            }
            ("Ligatures", Value::Bool(ligatures)) => {
                self.presentation.text.ligatures = *ligatures;
            }
            ("LineHeight", Value::Number(line_height)) => {
                self.presentation.text.line_height = *line_height as f32
            }
            ("Padding", Value::Number(padding)) => self.presentation.text.padding = *padding as u32,
            ("Framerate", Value::Number(framerate)) => self.framerate = *framerate as u16,
            ("TypingSpeed", Value::Duration(_) | Value::Number(_)) => {
                self.typing_delay = typing_delay(value)?
            }
            ("PlaybackSpeed", Value::Number(playback_speed)) => {
                self.playback_speed = (*playback_speed).max(MIN_PLAYBACK_SPEED);
            }
            ("LoopOffset", Value::Number(percent)) => {
                self.loop_offset = LoopOffset::Percent(*percent);
            }
            ("LoopOffset", Value::Duration(duration)) => {
                self.loop_offset = LoopOffset::Duration(*duration);
            }
            ("Margin", Value::Number(margin)) => {
                self.presentation.style.margin = Insets::uniform(*margin as u32);
            }
            ("Margin", Value::String(margin)) => {
                self.presentation.style.margin = Insets::parse(margin)?;
            }
            ("MarginFill", Value::String(margin_fill)) => {
                self.presentation.style.margin_fill = Some(margin_fill.clone());
            }
            ("WindowBar", Value::String(window_bar)) => {
                self.presentation.style.window_bar = window_bar.clone()
            }
            ("WindowBarColor", Value::String(color)) => {
                self.presentation.style.window_bar_color_override = Some(color.clone());
            }
            ("WindowBarSize", Value::Number(window_bar_size)) => {
                self.presentation.style.window_bar_size = *window_bar_size as u32;
            }
            ("WindowTitleFromTerminal", Value::Bool(enabled)) => {
                self.presentation.style.window_title.follow_terminal = *enabled;
            }
            ("WindowTitle", Value::String(title)) => {
                self.presentation.style.window_title.text = title.clone();
            }
            ("WindowTitleColor", Value::String(color)) => {
                self.presentation.style.window_title.color = color.clone();
            }
            ("BorderRadius", Value::Number(border_radius)) => {
                self.presentation.style.border_radius = *border_radius as u32;
            }
            ("WindowBorder", Value::Number(width)) => {
                self.presentation.style.border.set_width(*width)?;
            }
            ("WindowBorderColor", Value::String(color)) => {
                self.presentation.style.border.set_color(color)?;
            }
            ("WindowBorderOpacity", Value::Number(opacity)) => {
                self.presentation.style.border.set_opacity(*opacity)?;
            }
            ("CursorBlink", Value::Bool(cursor_blink)) => self.cursor_blink = *cursor_blink,
            ("WebpQuality", Value::String(mode)) if mode.eq_ignore_ascii_case("lossless") => {
                self.webp_compression = WebpCompression::Lossless;
            }
            ("WebpQuality", Value::Number(quality)) => {
                if !(0.0..=100.0).contains(quality) {
                    return Err(Error::new(
                        DiagnosticCode::InvalidSetting,
                        format!("Set WebpQuality expects 0 to 100, got {quality}"),
                    ));
                }
                self.webp_compression = WebpCompression::Lossy {
                    quality: quality.round() as u8,
                };
            }
            ("GifDither", Value::String(mode)) if mode.eq_ignore_ascii_case("on") => {
                self.gif_dither = true;
            }
            ("GifDither", Value::String(mode)) if mode.eq_ignore_ascii_case("off") => {
                self.gif_dither = false;
            }
            ("GifDither", Value::String(mode)) => {
                return Err(Error::new(
                    DiagnosticCode::InvalidSetting,
                    format!("Set GifDither expects On or Off, got `{mode}`"),
                ));
            }
            ("Shadow", Value::Bool(shadow)) => self.presentation.style.shadow.enabled = *shadow,
            ("ShadowBlur", Value::Number(blur)) => {
                self.presentation.style.shadow.set_blur(*blur)?
            }
            ("ShadowOffset", Value::Number(offset)) => {
                self.presentation.style.shadow.set_offset(*offset)?
            }
            ("ShadowOpacity", Value::Number(opacity)) => {
                self.presentation.style.shadow.set_opacity(*opacity)?
            }
            ("KeyboardOverlay", Value::String(mode)) => {
                self.presentation.keyboard_overlay.mode = parse_keyboard_overlay_mode(mode)?;
            }
            ("KeyboardOverlayLocation", Value::String(location)) => {
                self.presentation.keyboard_overlay.location =
                    parse_keyboard_overlay_location(location)?;
            }
            (key, value) if PointerSettings::handles(key) => {
                self.presentation.pointer.set(key, value)?;
            }
            ("WaitTimeout", Value::Duration(wait_timeout)) => self.wait_timeout = *wait_timeout,
            ("WaitTimeout", Value::Number(seconds)) => {
                self.wait_timeout = seconds_duration(*seconds)?
            }
            ("WaitPattern", Value::String(wait_pattern)) => {
                let wait_pattern = regex_source(wait_pattern);
                Regex::new(&wait_pattern).map_err(|error| {
                    Error::new(
                        DiagnosticCode::InvalidRegex,
                        format!("invalid WaitPattern `{wait_pattern}`: {error}"),
                    )
                })?;
                self.wait_pattern = WaitPattern::Regex(wait_pattern);
            }
            ("Theme", Value::String(theme)) => {
                let theme = TerminalTheme::from_name(theme)?;
                self.presentation.style.window_bar_color = theme.background_hex();
                self.presentation.theme = theme;
            }
            (known, value) => {
                return Err(Error::new(
                    DiagnosticCode::InvalidSetting,
                    format!(
                        "Set {known} expects {}, got {}",
                        setting_expected_type(known),
                        value_kind(value)
                    ),
                ));
            }
        }
        Ok(())
    }

    /// Derive terminal rows and columns from pixel dimensions.
    ///
    /// `Width` and `Height` describe the final output frame, matching VHS. Margin and window bar
    /// decoration are subtracted first, then text padding is subtracted from the terminal canvas.
    /// Each dimension is clamped to at least one cell so pathological settings still create a valid
    /// PTY.
    ///
    /// `Columns` and `Rows` first grow the output on their axis so the grid fits exactly, then
    /// round up to an even pixel count for video encoders, like VHS. The spare pixel is smaller
    /// than a cell, so the fitted grid is unchanged.
    fn apply_terminal_grid(&mut self) {
        let padding = self.presentation.text.padding.saturating_mul(2);
        if let Some(columns) = self.sizing.width.cells() {
            let canvas = u32::from(columns)
                .saturating_mul(self.presentation.text.cell_width())
                .saturating_add(padding);
            self.presentation.width =
                round_up_to_even(self.presentation.frame_width_for_canvas(canvas));
        }
        if let Some(rows) = self.sizing.height.cells() {
            let canvas = u32::from(rows)
                .saturating_mul(self.presentation.text.cell_height())
                .saturating_add(padding);
            self.presentation.height =
                round_up_to_even(self.presentation.frame_height_for_canvas(canvas));
        }
        let inner_width = self
            .presentation
            .terminal_canvas_width()
            .saturating_sub(self.presentation.text.padding.saturating_mul(2));
        let inner_height = self
            .presentation
            .terminal_canvas_height()
            .saturating_sub(self.presentation.text.padding.saturating_mul(2));
        self.columns = fit_cells(inner_width, self.presentation.text.cell_width());
        self.rows = fit_cells(inner_height, self.presentation.text.cell_height());
    }

    /// Raise `Padding` to the least that keeps the border and rounded corners off the cells.
    ///
    /// They normally sit in the margin, so this changes nothing unless the margin is too narrow.
    /// The grid is derived again: pixel sizes keep the output size, cell sizes grow it.
    ///
    /// # Errors
    ///
    /// Returns an error if decoration that needs room would leave less than one cell.
    fn make_decoration_room(&mut self) -> Result<()> {
        let Err(no_room) = self.presentation.check_decoration_room() else {
            return Ok(());
        };
        // Padding past the border and the corners' reach always clears them, and padding past half
        // the output leaves no cells, so the least that fits is within both.
        let style = &self.presentation.style;
        let clear = (style.border.width).saturating_add(style.border_radius.saturating_mul(2));
        let half = self.presentation.width.min(self.presentation.height) / 2;
        let mut low = self.presentation.text.padding.saturating_add(1);
        let mut high = clear.min(half).max(low);
        while low < high {
            let middle = low + (high - low) / 2;
            self.set_padding(middle);
            if self.presentation.check_decoration_room().is_ok() {
                high = middle;
            } else {
                low = middle + 1;
            }
        }
        self.set_padding(low);
        self.presentation.check_decoration_room()?;
        let text = &self.presentation.text;
        let inside = |canvas: u32| canvas.saturating_sub(low.saturating_mul(2));
        if inside(self.presentation.terminal_canvas_width()) < text.cell_width()
            || inside(self.presentation.terminal_canvas_height()) < text.cell_height()
        {
            return Err(no_room);
        }
        Ok(())
    }

    fn set_padding(&mut self, padding: u32) {
        self.presentation.text.padding = padding;
        self.apply_terminal_grid();
    }

    /// How GIF outputs show colors that do not fit their palette.
    pub(super) fn gif_colors(&self) -> GifColors {
        if self.gif_dither {
            GifColors::Dithered {
                flat: self.presentation.flat_colors(),
            }
        } else {
            GifColors::Nearest
        }
    }

    /// Delay stored on each output frame after playback-speed adjustment.
    ///
    /// This duration is used by GIF/video/PNG sequence frame lists. It is not used to sleep while
    /// executing commands; command execution timing is controlled by `capture_interval`,
    /// `typing_delay`, explicit sleeps, and wait timeouts.
    pub(super) fn frame_delay(&self) -> Duration {
        self.playback_delay(self.capture_interval())
    }

    /// Convert elapsed capture time to an output hold without changing PTY execution timing.
    pub(super) fn playback_delay(&self, elapsed: Duration) -> Duration {
        elapsed.div_f64(self.playback_speed)
    }

    /// Real capture cadence used while draining the PTY.
    ///
    /// This deliberately ignores playback speed so faster/slower output changes animation timing
    /// without changing command execution or how many terminal states are sampled.
    pub(super) fn capture_interval(&self) -> Duration {
        Duration::from_secs_f64(1.0 / f64::from(self.framerate.max(MIN_EFFECTIVE_FRAMERATE)))
    }

    /// Effective video/GIF framerate after playback-speed adjustment.
    ///
    /// The value may be fractional because ffmpeg accepts fractional input rates and because GIF
    /// delay conversion happens later in [`crate::media::write_gif`].
    pub(super) fn output_framerate(&self) -> f64 {
        f64::from(self.framerate.max(MIN_EFFECTIVE_FRAMERATE)) * self.playback_speed
    }

    /// Determine whether the cursor should be visible in a captured frame.
    ///
    /// Betamax simulates blinking at a half-second period based on the configured framerate. If
    /// cursor blinking is disabled, every frame renders the cursor when libghostty-vt reports it as
    /// visible.
    pub(super) fn cursor_visible(&self, frame_index: usize) -> bool {
        if !self.cursor_blink {
            return true;
        }
        let half_period =
            (usize::from(self.framerate.max(MIN_EFFECTIVE_FRAMERATE)) / CURSOR_BLINK_PHASES).max(1);
        (frame_index / half_period).is_multiple_of(CURSOR_BLINK_PHASES)
    }

    /// Rotate animated output frames to change the loop boundary.
    ///
    /// This is applied after the final frame has been appended. Static outputs ignore loop offset.
    /// Percentages round up to whole frames and wrap past 100%, and zero or negative offsets
    /// leave the frames alone, as in VHS. Durations convert to frames at the capture framerate.
    pub(super) fn apply_loop_offset<T>(&self, frames: &mut [(T, Duration)]) {
        let len = frames.len();
        if len < 2 {
            return;
        }
        let offset = match self.loop_offset {
            LoopOffset::Percent(percent) => (percent / PERCENT_DIVISOR * len as f64).ceil(),
            LoopOffset::Duration(duration) => (duration.as_secs_f64()
                * f64::from(self.framerate.max(MIN_EFFECTIVE_FRAMERATE)))
            .round(),
        };
        if offset <= 0.0 || !offset.is_finite() {
            return;
        }
        let offset = (offset as usize) % len;
        frames.rotate_left(offset % len);
    }
}

/// Where an animated output's loop starts, from `Set LoopOffset`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum LoopOffset {
    /// A percentage of the frame count, such as `20` or `20%`.
    Percent(f64),
    /// A time into the recording, such as `2s`.
    Duration(Duration),
}

/// Fit as many terminal cells as possible in a pixel dimension.
///
/// The result is always at least one cell. Extremely large dimensions saturate to `u16::MAX`,
/// matching the PTY sizing type used by `portable-pty`.
fn fit_cells(pixels: u32, cell_pixels: u32) -> u16 {
    let cells = (pixels / cell_pixels.max(1)).max(1);
    u16::try_from(cells).unwrap_or(u16::MAX)
}

/// Round a pixel dimension up to an even count, which MP4 and WebM encoders require.
fn round_up_to_even(pixels: u32) -> u32 {
    pixels.saturating_add(pixels % 2)
}

/// Every `Set` name that `apply_set` accepts. `Preset` is resolved separately.
const KNOWN_SETTINGS: &[&str] = &[
    "Shell",
    "Environment",
    "Width",
    "Height",
    "Columns",
    "Rows",
    "FontSize",
    "FontFamily",
    "LetterSpacing",
    "Ligatures",
    "LineHeight",
    "Padding",
    "Framerate",
    "TypingSpeed",
    "PlaybackSpeed",
    "LoopOffset",
    "Margin",
    "MarginFill",
    "WindowBar",
    "WindowBarColor",
    "WindowBarSize",
    "WindowBorder",
    "WindowBorderColor",
    "WindowBorderOpacity",
    "WindowTitleFromTerminal",
    "WindowTitle",
    "WindowTitleColor",
    "BorderRadius",
    "Shadow",
    "ShadowBlur",
    "ShadowOffset",
    "ShadowOpacity",
    "CursorBlink",
    "WebpQuality",
    "GifDither",
    "KeyboardOverlay",
    "KeyboardOverlayLocation",
    "MousePointer",
    "MousePointerColor",
    "WaitTimeout",
    "WaitPattern",
    "Theme",
];

/// Return whether a key is a recognized `Set` setting.
///
/// Checked before `apply_set` so an unknown name, which may come from a newer version, is reported
/// differently from a known setting with the wrong value kind.
fn known_setting(key: &str) -> bool {
    KNOWN_SETTINGS.contains(&key)
}

/// Return the expected tape value kind for a supported `Set` key.
fn setting_expected_type(key: &str) -> &'static str {
    match key {
        "Shell" | "FontFamily" | "MarginFill" | "WindowBar" | "WindowBarColor" | "WaitPattern"
        | "Theme" | "WindowBorderColor" | "WindowTitle" | "WindowTitleColor" => "string",
        "Width"
        | "Height"
        | "Columns"
        | "Rows"
        | "FontSize"
        | "LetterSpacing"
        | "LineHeight"
        | "Padding"
        | "Framerate"
        | "PlaybackSpeed"
        | "WindowBarSize"
        | "WindowBorder"
        | "WindowBorderOpacity"
        | "BorderRadius"
        | "ShadowBlur"
        | "ShadowOffset"
        | "ShadowOpacity" => "number",
        "TypingSpeed" => "duration or number of seconds",
        "CursorBlink" | "Ligatures" | "Shadow" | "WindowTitleFromTerminal" => "bool",
        "Environment" => "Default or Inherit",
        "KeyboardOverlay" => "Off, Keys, Input, or All",
        "KeyboardOverlayLocation" => "CaptionRow, TopLeft, TopRight, BottomLeft, or BottomRight",
        "LoopOffset" => "percentage or duration",
        "Margin" => "number or string of 1 to 4 pixel values",
        "GifDither" => "On or Off",
        "WebpQuality" => "number from 0 to 100, or Lossless",
        "WaitTimeout" => "duration or number of seconds",
        _ => "known value",
    }
}

/// Convert a bare-number duration setting to seconds, matching VHS.
/// Resolve a `Set TypingSpeed` value, in the header or at runtime.
pub(super) fn typing_delay(value: &Value) -> Result<Duration> {
    match value {
        Value::Duration(duration) => Ok(*duration),
        Value::Number(seconds) => seconds_duration(*seconds),
        other => Err(Error::new(
            DiagnosticCode::InvalidSetting,
            format!(
                "Set TypingSpeed expects {}, got {}",
                setting_expected_type("TypingSpeed"),
                value_kind(other)
            ),
        )),
    }
}

fn seconds_duration(seconds: f64) -> Result<Duration> {
    Duration::try_from_secs_f64(seconds).map_err(|_| {
        Error::new(
            DiagnosticCode::InvalidSetting,
            format!("duration must be zero or positive: `{seconds}`"),
        )
    })
}

/// Name the parsed tape value kind for diagnostics.
fn value_kind(value: &Value) -> &'static str {
    match value {
        Value::String(_) => "string",
        Value::Number(_) => "number",
        Value::Duration(_) => "duration",
        Value::Bool(_) => "bool",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runner::keyboard_overlay::{KeyboardOverlayLocation, KeyboardOverlayMode};
    #[test]
    fn uses_vhs_typography_defaults() {
        let tape = Tape::parse("Set Preset Default-0.1\n").unwrap();
        let settings = Settings::from_tape(&tape).unwrap();

        assert_eq!(settings.presentation.width, 1200);
        assert_eq!(settings.presentation.height, 600);
        assert_eq!(settings.framerate, 50);
        assert_eq!(settings.typing_delay, Duration::from_millis(50));
        assert_eq!(settings.presentation.text.font_size, 22.0);
        assert_eq!(
            settings.presentation.text.font_family.as_deref(),
            Some("JetBrains Mono")
        );
        assert_eq!(settings.presentation.text.letter_spacing, 1.0);
        assert_eq!(settings.presentation.text.line_height, 1.0);
        assert_eq!(settings.presentation.text.padding, 60);
        assert_eq!(settings.presentation.theme.name, "Aardvark Blue");
        assert_eq!(settings.presentation.style.margin, Insets::uniform(0));
        assert_eq!(settings.presentation.style.margin_fill, None);
        assert_eq!(settings.presentation.style.window_bar, "");
        assert_eq!(settings.presentation.style.window_bar_size, 30);
        assert_eq!(settings.presentation.style.window_bar_color, "#102040");
        assert_eq!(settings.presentation.style.border_radius, 0);
        assert_eq!(
            settings.presentation.keyboard_overlay.mode,
            KeyboardOverlayMode::Off
        );
        assert_eq!(
            settings.presentation.keyboard_overlay.location,
            KeyboardOverlayLocation::CaptionRow
        );
    }

    #[test]
    fn default_shell_ignores_host_shell() {
        let tape = Tape::parse("Type \"ls\"\n").unwrap();
        let settings = Settings::from_tape(&tape).unwrap();

        let shell = if cfg!(windows) { "cmd" } else { "bash" };
        assert_eq!(settings.shell, [OsString::from(shell)]);
    }

    #[test]
    fn accepts_aardvark_blue_theme() {
        let tape = Tape::parse(
            r#"Set Preset Default-0.1
Set Theme "Aardvark Blue""#,
        )
        .unwrap();
        let settings = Settings::from_tape(&tape).unwrap();

        assert_eq!(settings.presentation.theme.name, "Aardvark Blue");
    }

    fn grid(source: &str) -> Settings {
        Settings::from_tape(&Tape::parse(source).unwrap()).unwrap()
    }

    fn grid_error(source: &str) -> String {
        Settings::from_tape(&Tape::parse(source).unwrap())
            .unwrap_err()
            .to_string()
    }

    #[test]
    fn startup_commands_after_runtime_commands_follow_vhs() {
        let settings = grid(
            "Set Width 800\nSet TypingSpeed 10ms\nType hi\nSet Width 1600\nSet TypingSpeed 90ms\nSet Shell \"zsh -f\"\nEnv FOO bar",
        );

        assert_eq!(settings.presentation.width, 800, "late Width is ignored");
        assert_eq!(
            settings.typing_delay,
            Duration::from_millis(10),
            "late TypingSpeed applies at runtime, not at startup"
        );
        assert_eq!(
            settings.shell,
            [OsString::from("zsh"), OsString::from("-f")],
            "late Shell applies to the whole tape"
        );
        assert_eq!(settings.env, [("FOO".to_string(), "bar".to_string())]);
    }

    #[test]
    fn rejects_invalid_runtime_typing_speed_before_startup() {
        assert!(grid_error("Type hi\nSet TypingSpeed fast")
            .contains("Set TypingSpeed expects duration or number of seconds"));
    }

    #[test]
    fn webp_quality_opts_into_lossy_and_lossless_opts_back_out() {
        for (source, expected) in [
            ("", WebpCompression::Lossless),
            ("Set WebpQuality 85", WebpCompression::Lossy { quality: 85 }),
            ("Set WebpQuality 0", WebpCompression::Lossy { quality: 0 }),
            (
                "Set WebpQuality 85\nSet WebpQuality Lossless",
                WebpCompression::Lossless,
            ),
            ("Set WebpQuality \"lossless\"", WebpCompression::Lossless),
        ] {
            let settings = Settings::from_tape(&Tape::parse(source).unwrap()).unwrap();
            assert_eq!(settings.webp_compression, expected, "{source}");
        }
        assert!(grid_error("Set WebpQuality 101").contains("0 to 100"));
        assert!(grid_error("Set WebpQuality Lossy").contains("number from 0 to 100, or Lossless"));
    }

    #[test]
    fn gif_dither_is_off_unless_turned_on() {
        for (source, expected) in [
            ("", false),
            ("Set GifDither On", true),
            ("Set GifDither on", true),
            ("Set GifDither On\nSet GifDither Off", false),
        ] {
            assert_eq!(grid(source).gif_dither, expected, "{source}");
        }
        assert_eq!(grid("").gif_colors(), GifColors::Nearest);
        let error = grid_error("Set GifDither maybe");
        assert!(error.contains("expects On or Off, got `maybe`"), "{error}");
        assert!(grid_error("Set GifDither 1").contains("expects On or Off"));
    }

    #[test]
    fn dithered_gifs_keep_theme_and_window_colors_exact() {
        let GifColors::Dithered { flat } =
            grid("Set GifDither On\nSet Theme \"Aardvark Blue\"\nSet WindowBar Colorful\nSet WindowBarColor \"#123456\"").gif_colors()
        else {
            panic!("dithering is on");
        };
        for color in [
            [0x10, 0x20, 0x40], // background
            [0xdd, 0xdd, 0xdd], // foreground
            [0xf0, 0x5b, 0x50], // bright red
            [0x12, 0x34, 0x56], // window bar
            [0xff, 0x5f, 0x57], // close button
        ] {
            assert!(flat.contains(&color), "{color:x?}");
        }
    }

    #[test]
    fn bare_typing_speed_and_wait_timeout_are_seconds() {
        for (source, typing_delay) in [
            ("Set TypingSpeed 0.1", Duration::from_millis(100)),
            ("Set TypingSpeed 0", Duration::ZERO),
            ("Set TypingSpeed 100ms", Duration::from_millis(100)),
        ] {
            let settings = Settings::from_tape(&Tape::parse(source).unwrap()).unwrap();
            assert_eq!(settings.typing_delay, typing_delay, "{source:?}");
        }
        let settings = Settings::from_tape(&Tape::parse("Set WaitTimeout 2.5").unwrap()).unwrap();
        assert_eq!(settings.wait_timeout, Duration::from_millis(2500));
    }

    #[test]
    fn rejects_negative_bare_duration_settings() {
        for source in ["Set TypingSpeed -0.1", "Set WaitTimeout -1"] {
            assert!(
                grid_error(source).contains("must be zero or positive"),
                "{source:?}"
            );
        }
        assert!(grid_error("Set TypingSpeed fast")
            .contains("Set TypingSpeed expects duration or number of seconds"));
    }

    #[test]
    fn ligatures_are_opt_in() {
        for (source, expected) in [
            ("", false),
            ("Set Ligatures true", true),
            ("Set Ligatures true\nSet Ligatures false", false),
        ] {
            assert_eq!(grid(source).presentation.text.ligatures, expected);
        }
        assert!(grid_error("Set Ligatures on").contains("Set Ligatures expects bool"));
    }

    #[test]
    fn columns_and_rows_size_the_grid_exactly() {
        for source in [
            "",
            "Set Preset Bare",
            "Set Preset Inset",
            "Set Preset Default-0.1",
            "Set FontSize 31\nSet LineHeight 1.3\nSet LetterSpacing 1.5",
            "Set Padding 17\nSet Margin 9",
            "Set WindowBar Rings\nSet WindowBarSize 41",
            "Set KeyboardOverlay Keys",
        ] {
            let settings = grid(&format!(
                "{source}\nSet Columns 83\nSet Rows 21\nCaption hi"
            ));
            assert_eq!((settings.columns, settings.rows), (83, 21), "{source:?}");
            assert_eq!(settings.presentation.width % 2, 0, "{source:?}");
            assert_eq!(settings.presentation.height % 2, 0, "{source:?}");
        }
    }

    #[test]
    fn narrow_margins_pad_the_terminal_to_fit_the_decoration() {
        let settings = |source: &str| Settings::from_tape(&Tape::parse(source).unwrap()).unwrap();
        let padding = |source: &str| settings(source).presentation.text.padding;
        // Room is made for what the tape leaves on, even over an explicit `Padding 0`.
        assert_eq!(padding("Set Margin 0\nSet BorderRadius 0"), 1);
        assert_eq!(
            padding("Set Margin 0\nSet BorderRadius 0\nSet Padding 0"),
            1
        );
        assert_eq!(
            padding("Set Margin 0\nSet BorderRadius 0\nSet WindowBorder 0"),
            0
        );
        let rounded = padding("Set Margin 0");
        assert!((2..=6).contains(&rounded), "{rounded}");
        // Padding and margins that already fit stay as they are.
        assert_eq!(padding("Set Margin 0\nSet Padding 20"), 20);
        assert_eq!(padding("Set Margin 8"), 0);
        // Style is kept, and each way of sizing keeps its promise.
        let pixels = settings("Set Margin 0\nSet Width 900\nSet Height 500");
        assert_eq!(
            (pixels.presentation.width, pixels.presentation.height),
            (900, 500)
        );
        assert_eq!(pixels.presentation.style.border_radius, 11);
        assert_eq!(pixels.presentation.style.border.width, 1);
        let cells = settings("Set Margin 0\nSet Columns 80\nSet Rows 24");
        assert_eq!((cells.columns, cells.rows), (80, 24));
    }

    #[test]
    fn a_border_wider_than_the_output_is_still_an_error() {
        let tape = Tape::parse("Set Margin 0\nSet WindowBorder 5000").unwrap();
        let error = Settings::resolve(&tape).unwrap_err();
        assert_eq!(error.code(), Some(DiagnosticCode::NoRoomForTerminal));
    }

    #[test]
    fn columns_add_padding_and_margin_to_the_output_width() {
        let settings = grid("Set Preset Bare\nSet Padding 10\nSet Columns 80");
        let cell_width = settings.presentation.text.cell_width();

        let width = 80 * cell_width + 2 * 10;
        assert_eq!(settings.presentation.width, width + width % 2);
        assert_eq!(settings.presentation.height, 720);
    }

    #[test]
    fn columns_and_rows_add_each_margin_side_once() {
        let uniform =
            grid("Set Preset Bare\nSet MarginFill \"#000000\"\nSet Columns 80\nSet Rows 20");
        let sides = grid(
            "Set Preset Bare\nSet MarginFill \"#000000\"\nSet Margin \"10 20 30 40\"\nSet Columns 80\nSet Rows 20",
        );

        assert_eq!((sides.columns, sides.rows), (80, 20));
        assert_eq!(
            sides.presentation.width,
            uniform.presentation.width + 20 + 40
        );
        assert_eq!(
            sides.presentation.height,
            uniform.presentation.height + 10 + 30
        );
    }

    #[test]
    fn margin_takes_a_number_or_css_shorthand() {
        let number = grid("Set Margin 12");
        let shorthand = grid("Set Margin \"20 30 40\"");

        assert_eq!(number.presentation.style.margin, Insets::uniform(12));
        assert_eq!(
            shorthand.presentation.style.margin,
            Insets {
                top: 20,
                right: 30,
                bottom: 40,
                left: 30
            }
        );
        assert!(grid_error("Set Margin \"1 2 3 4 5\"")
            .contains("Set Margin expects 1 to 4 space-separated pixel values"));
        assert!(grid_error("Set Margin true").contains("Set Margin expects number or string"));
    }

    #[test]
    fn one_cell_axis_leaves_the_other_axis_in_pixels() {
        let only_rows = grid("Set Width 900\nSet Rows 12");
        let pixels = grid("Set Width 900");
        assert_eq!(only_rows.rows, 12);
        assert_eq!(only_rows.columns, pixels.columns);
        assert_eq!(only_rows.presentation.width, 900);

        let only_columns = grid("Set Height 500\nSet Columns 40");
        assert_eq!(only_columns.columns, 40);
        assert_eq!(only_columns.presentation.height, 500);
    }

    #[test]
    fn pixel_and_cell_sizes_on_one_axis_conflict_in_either_order() {
        for (source, message) in [
            (
                "Set Width 900\nSet Columns 80",
                "cannot set both Width and Columns",
            ),
            (
                "Set Columns 80\nSet Width 900",
                "cannot set both Width and Columns",
            ),
            (
                "Set Height 500\nSet Rows 20",
                "cannot set both Height and Rows",
            ),
            (
                "Set Rows 20\nSet Height 500",
                "cannot set both Height and Rows",
            ),
        ] {
            assert!(grid_error(source).contains(message), "{source:?}");
        }
    }

    #[test]
    fn rejects_cell_counts_that_are_not_positive_whole_numbers() {
        for source in [
            "Set Columns 0",
            "Set Rows -1",
            "Set Rows 2.5",
            "Set Columns 65536",
        ] {
            assert!(
                grid_error(source).contains("whole number of cells"),
                "{source:?}"
            );
        }
        assert!(grid_error("Set Rows wide").contains("Set Rows expects number"));
    }

    #[test]
    fn unknown_settings_are_errors() {
        let tape = Tape::parse("Set Preset Default-0.1\nSet Wdith 900").unwrap();
        let error = Settings::from_tape(&tape).unwrap_err();

        assert_eq!(
            error.to_string(),
            format!(
                "line 2: betamax {} has no setting `Wdith`",
                env!("CARGO_PKG_VERSION")
            )
        );
        let help = miette::Diagnostic::help(&error).unwrap().to_string();
        assert!(help.contains("upgrade"), "{help}");
    }

    #[test]
    fn type_mismatched_settings_are_errors() {
        let tape = Tape::parse(
            r#"Set Preset Default-0.1
Set Width "wide""#,
        )
        .unwrap();
        let error = Settings::from_tape(&tape).unwrap_err().to_string();

        assert!(error.contains("Set Width expects number, got string"));
    }

    #[test]
    fn playback_speed_changes_output_delay_not_capture_cadence() {
        for speed in [0.5, 1.0, 2.0] {
            let tape = Tape::parse(&format!(
                "Set Preset Default-0.1\nSet Framerate 50\nSet PlaybackSpeed {speed}"
            ))
            .unwrap();
            let settings = Settings::from_tape(&tape).unwrap();

            assert_eq!(settings.capture_interval(), Duration::from_millis(20));
            assert_eq!(
                settings.frame_delay(),
                Duration::from_secs_f64(0.02 / speed)
            );
            assert_eq!(settings.output_framerate(), 50.0 * speed);
            assert_eq!(
                settings.playback_delay(Duration::from_millis(137)),
                Duration::from_secs_f64(0.137 / speed)
            );
        }
    }

    /// Parse a tape that sets only `LoopOffset` and return the resulting settings.
    fn loop_offset_settings(value: &str) -> Settings {
        let tape = Tape::parse(&format!("Set LoopOffset {value}\n")).unwrap();
        Settings::from_tape(&tape).unwrap()
    }

    /// Rotate ten numbered frames with the given `LoopOffset` and return the new frame order.
    fn rotated_frames(value: &str) -> Vec<u32> {
        let settings = loop_offset_settings(value);
        let mut frames: Vec<_> = (0..10).map(|frame| (frame, Duration::ZERO)).collect();
        settings.apply_loop_offset(&mut frames);
        frames.into_iter().map(|(frame, _)| frame).collect()
    }

    #[test]
    fn loop_offset_reads_bare_numbers_as_percentages_like_vhs() {
        assert_eq!(
            loop_offset_settings("20").loop_offset,
            LoopOffset::Percent(20.0)
        );
        assert_eq!(
            loop_offset_settings("20%").loop_offset,
            LoopOffset::Percent(20.0)
        );
        assert_eq!(
            loop_offset_settings("0.5").loop_offset,
            LoopOffset::Percent(0.5)
        );
        assert_eq!(
            loop_offset_settings("2s").loop_offset,
            LoopOffset::Duration(Duration::from_secs(2))
        );
        assert_eq!(
            loop_offset_settings("500ms").loop_offset,
            LoopOffset::Duration(Duration::from_millis(500))
        );
    }

    #[test]
    fn loop_offset_rotates_frames_like_vhs() {
        assert_eq!(rotated_frames("20"), [2, 3, 4, 5, 6, 7, 8, 9, 0, 1]);
        assert_eq!(rotated_frames("20%"), [2, 3, 4, 5, 6, 7, 8, 9, 0, 1]);
        // VHS rounds partial frames up, so 0.5% of ten frames is one frame.
        assert_eq!(rotated_frames("0.5"), [1, 2, 3, 4, 5, 6, 7, 8, 9, 0]);
        assert_eq!(rotated_frames("150"), [5, 6, 7, 8, 9, 0, 1, 2, 3, 4]);
        assert_eq!(rotated_frames("100"), [0, 1, 2, 3, 4, 5, 6, 7, 8, 9]);
        assert_eq!(rotated_frames("0"), [0, 1, 2, 3, 4, 5, 6, 7, 8, 9]);
        assert_eq!(rotated_frames("-20"), [0, 1, 2, 3, 4, 5, 6, 7, 8, 9]);
    }

    #[test]
    fn loop_offset_durations_use_the_capture_framerate() {
        let tape = Tape::parse("Set Framerate 10\nSet LoopOffset 300ms\n").unwrap();
        let settings = Settings::from_tape(&tape).unwrap();
        let mut frames: Vec<_> = (0..10).map(|frame| (frame, Duration::ZERO)).collect();
        settings.apply_loop_offset(&mut frames);
        let order: Vec<_> = frames.into_iter().map(|(frame, _)| frame).collect();
        assert_eq!(order, [3, 4, 5, 6, 7, 8, 9, 0, 1, 2]);
    }

    #[test]
    fn loop_offset_rejects_strings() {
        let tape = Tape::parse("Set LoopOffset soon\n").unwrap();
        let error = Settings::from_tape(&tape).unwrap_err().to_string();
        assert!(error.contains("percentage or duration"), "{error}");
    }

    #[test]
    fn new_tape_template_lists_every_setting() {
        let template = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../betamax/src/commands/new.tape"
        ))
        .unwrap();

        for setting in KNOWN_SETTINGS.iter().chain(&["Preset"]) {
            assert!(
                template.contains(&format!("#   Set {setting} ")),
                "`Set {setting}` is missing from new.tape"
            );
        }
    }
}
