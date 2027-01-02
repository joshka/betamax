//! Ghostty-backed terminal capture sessions.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Instant;

use libghostty_vt::color::PaletteIndex;
use libghostty_vt::effect::{
    ClipboardRead, ClipboardWrite, ConformanceLevel, DeviceAttributeFeature, DeviceAttributes,
    DeviceType, OnClipboardRead, OnClipboardWrite, OnColorScheme, OnDeviceAttributes, OnPtyWrite,
    OnRenderHold, OnSemanticPrompt, OnSize, OnTitleChanged, OnUnknownSequence,
    PrimaryDeviceAttributes, Replied, SecondaryDeviceAttributes, SemanticPrompt,
    TertiaryDeviceAttributes, UnknownSequence,
};
use libghostty_vt::mode::Mode;
use libghostty_vt::report::{ColorScheme, SizeReportSize};
use libghostty_vt::terminal::ScrollViewport;
use libghostty_vt::Terminal;

use super::clipboard::Clipboard;
use super::color::relative_luminance;
use super::graphics;
use super::inline_image::{Extent, InlineImages};
use super::mouse::MouseInput;
use super::prompt::PromptMarks;
use super::render_hold::RenderHold;
use super::renderer::RasterRenderer;
use super::state::TerminalState;
use super::theme::{TerminalTheme, TextSettings};
use super::title::TitleCapture;
use super::unsupported::{self, UnsupportedLog, UnsupportedSequences};
use crate::key::{key_bytes, key_release_bytes, text_bytes};
use crate::media::Frame;
use crate::runner::{FrameCapture, ShellPrompt, TerminalSession};
use crate::tape::{Key, KeyModifiers, MouseEvent};
use crate::trace::ByteSample;
use crate::Result;

/// Maximum scrollback rows retained by direct Ghostty sessions.
///
/// Betamax state output can include scrollback for testing. Ten thousand rows is intentionally
/// large enough for command demos and snapshot tests while still bounding memory use for runaway
/// terminal output.
const MAX_SCROLLBACK_ROWS: usize = 10_000;

/// Describes a Ghostty-backed capture session.
///
/// The dimensions describe the raw terminal canvas before the runner adds optional margins,
/// rounded corners, or synthetic window bars. Constructors for the nested types do not reject zero
/// values; [`GhosttySession`] clamps the terminal grid to at least one row and column before
/// initializing libghostty-vt. Canvas dimensions are validated by the renderer when frames are
/// captured.
#[derive(Debug, Clone)]
pub struct CaptureRequest {
    /// Output canvas size in pixels, excluding runner decoration.
    ///
    /// Margin, rounded corners, and synthetic window bars are applied after terminal rendering by
    /// the runner. Direct capture users should include only the terminal drawing area here.
    pub canvas: PixelSize,
    /// Terminal grid size in cells.
    ///
    /// Zero rows or columns are accepted at construction time and clamped to one when a
    /// [`GhosttySession`] is opened.
    pub grid: TerminalGrid,
    /// Text metrics and padding used by the software rasterizer.
    pub text: TextSettings,
    /// Target terminal theme whose colors libghostty-vt starts with; programs can change them.
    pub theme: TerminalTheme,
}

/// Pixel dimensions for a terminal canvas.
///
/// These dimensions describe only the terminal render area. Runner-level margin, rounded corners,
/// and synthetic window bars are applied later as frame decoration. The constructor is infallible
/// and does not validate that the dimensions can be allocated; allocation and overflow checks are
/// performed when rendering.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PixelSize {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
}

impl PixelSize {
    /// Constructs pixel dimensions.
    pub const fn new(width: u32, height: u32) -> Self {
        Self { width, height }
    }
}

/// Terminal grid dimensions in cells.
///
/// The runner derives this from [`PixelSize`] and [`TextSettings`]. Direct users can provide their
/// own grid when driving [`GhosttySession`] without a tape. The constructor is infallible; opening
/// a [`GhosttySession`] clamps zero rows or columns to one because libghostty-vt expects a
/// non-empty terminal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TerminalGrid {
    /// Number of terminal columns.
    pub columns: u16,
    /// Number of terminal rows.
    pub rows: u16,
}

impl TerminalGrid {
    /// Constructs terminal grid dimensions.
    pub const fn new(columns: u16, rows: u16) -> Self {
        Self { columns, rows }
    }
}

/// Built-in capture backend used by [`Runner`](crate::Runner).
///
/// This type opens [`GhosttySession`] values backed by `libghostty-vt` plus Betamax's current
/// software rasterizer.
#[derive(Debug, Default)]
pub struct GhosttyFrameCapture;

impl GhosttyFrameCapture {
    /// Open a new libghostty-vt terminal session for capture.
    ///
    /// # Errors
    ///
    /// Returns an error if libghostty-vt fails to allocate or initialize the terminal model.
    pub fn open(&mut self, request: CaptureRequest) -> Result<GhosttySession> {
        <Self as FrameCapture>::open(self, request)
    }
}

impl FrameCapture for GhosttyFrameCapture {
    type Session = GhosttySession;

    fn open(&mut self, request: CaptureRequest) -> Result<Self::Session> {
        GhosttySession::new(request)
    }
}

/// Live terminal session backed by `libghostty-vt`.
///
/// A session accepts raw VT bytes from a PTY, exposes visible screen text for wait matching, can
/// capture raster frames, and can produce structured terminal state. It is lower level than
/// [`Runner`](crate::Runner); most users should prefer the runner unless they need direct control
/// over feeding terminal bytes.
pub struct GhosttySession {
    /// libghostty-vt terminal model receiving PTY bytes.
    terminal: Terminal<'static>,
    pending_pty_reply: Rc<Cell<Vec<u8>>>,
    /// Software renderer and reusable render iterators.
    renderer: Rc<RefCell<RasterRenderer>>,
    title_capture: Rc<TitleCapture>,
    prompt_marks: Rc<PromptMarks>,
    /// Frame left on screen by the current synchronized update.
    render_hold: Rc<RenderHold>,
    /// Clock for kitty image animations, which libghostty-vt plays only when ticked.
    animation_clock: Instant,
    /// When the next kitty animation frame is due on `animation_clock`, in milliseconds, or
    /// `None` when nothing was playing at the last tick.
    next_animation_frame: Option<u64>,
    clipboard: Rc<Clipboard>,
    unsupported: Rc<UnsupportedLog>,
    mouse: MouseInput,
    cell_size: (u32, u32),
    /// Grid and canvas at the start, which later canvases are measured from.
    initial: (TerminalGrid, PixelSize),
    /// Sixel and iTerm2 image translation in front of the terminal.
    inline_images: InlineImages,
}

impl std::fmt::Debug for GhosttySession {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("GhosttySession")
            .field("terminal", &"libghostty-vt terminal")
            .field("renderer", &"software raster renderer")
            .finish_non_exhaustive()
    }
}

impl GhosttySession {
    /// Create and size the libghostty-vt terminal.
    ///
    /// The terminal is resized with both cell and pixel dimensions so libghostty-vt can report
    /// render-state geometry consistently.
    fn new(request: CaptureRequest) -> Result<Self> {
        let cell_width = request.text.cell_width();
        let cell_height = request.text.cell_height();
        let span = tracing::debug_span!(
            "ghostty_session_open",
            grid.columns = request.grid.columns,
            grid.rows = request.grid.rows,
            canvas.width = request.canvas.width,
            canvas.height = request.canvas.height,
            cell.width = cell_width,
            cell.height = cell_height,
        );
        let _enter = span.enter();

        tracing::debug!("creating libghostty-vt terminal");
        // Process-global hooks must be installed before the first libghostty-vt call.
        graphics::install_png_decoder();
        let mut terminal = Terminal::new(request.grid.columns.max(1), request.grid.rows.max(1))
            .map_err(vt_error("failed to create libghostty-vt terminal"))?;
        terminal
            .set_scrollback_max_lines(Some(MAX_SCROLLBACK_ROWS))
            .map_err(vt_error("failed to set libghostty-vt scrollback limit"))?;
        tracing::trace!("created libghostty-vt terminal");
        tracing::debug!("sizing libghostty-vt terminal");
        terminal
            .resize(
                request.grid.columns.max(1),
                request.grid.rows.max(1),
                cell_width,
                cell_height,
            )
            .map_err(vt_error("failed to size libghostty-vt terminal"))?;
        tracing::trace!("sized libghostty-vt terminal");

        let pending_pty_reply = Rc::new(Cell::new(Vec::new()));
        terminal
            .set_kitty_image_storage_limit(Some(graphics::STORAGE_LIMIT_BYTES))
            .map_err(vt_error("failed to enable kitty graphics"))?;
        install_theme_colors(&mut terminal, &request.theme)?;
        let color_scheme = color_scheme(&request.theme);
        let grid = TerminalGrid::new(request.grid.columns.max(1), request.grid.rows.max(1));
        let initial = (grid, request.canvas);
        let renderer = Rc::new(RefCell::new(RasterRenderer::new(
            request,
            cell_width,
            cell_height,
        )));
        let title_capture = Rc::<TitleCapture>::default();
        let prompt_marks = Rc::<PromptMarks>::default();
        let render_hold = Rc::<RenderHold>::default();
        let clipboard = Rc::<Clipboard>::default();
        let unsupported = Rc::<UnsupportedLog>::default();
        tracing::debug!("installing libghostty-vt callbacks");
        terminal
            .register_effects(SessionEffects {
                pending_pty_reply: Rc::clone(&pending_pty_reply),
                cell_size: (cell_width, cell_height),
                color_scheme,
                renderer: Rc::clone(&renderer),
                title_capture: Rc::clone(&title_capture),
                prompt_marks: Rc::clone(&prompt_marks),
                render_hold: Rc::clone(&render_hold),
                clipboard: Rc::clone(&clipboard),
                unsupported: Rc::clone(&unsupported),
            })
            .and_then(|effects| {
                effects
                    .with_on_pty_write()?
                    .with_on_size()?
                    .with_on_device_attributes()?
                    .with_on_color_scheme()?
                    .with_on_render_hold()?
                    .with_on_title_changed()?
                    .with_on_semantic_prompt()?
                    .with_on_clipboard_read()?
                    .with_on_clipboard_write()?
                    .with_on_unknown_sequence()?;
                Ok(())
            })
            .map_err(vt_error("failed to install libghostty-vt callbacks"))?;
        terminal
            .set_unknown_max_bytes(unsupported::MAX_BYTES)
            .map_err(vt_error("failed to enable unsupported sequence reports"))?;
        tracing::trace!("installed libghostty-vt callbacks");

        Ok(Self {
            terminal,
            initial,
            pending_pty_reply,
            mouse: MouseInput::new(grid, cell_width, cell_height)?,
            renderer,
            title_capture,
            prompt_marks,
            render_hold,
            animation_clock: Instant::now(),
            next_animation_frame: None,
            clipboard,
            unsupported,
            cell_size: (cell_width, cell_height),
            inline_images: InlineImages::new(Extent {
                width: cell_width,
                height: cell_height,
            }),
        })
    }
}

impl TerminalSession for GhosttySession {
    /// Feed raw PTY bytes into libghostty-vt.
    fn write_vt(&mut self, bytes: &[u8]) {
        log_pty_write_start(bytes);
        self.inline_images.write(&mut self.terminal, bytes);
        self.prompt_marks.follow_redraw(&self.terminal);
        log_pty_write_finish(bytes);
    }

    fn shell_prompt(&self) -> ShellPrompt {
        self.prompt_marks.status(&self.terminal)
    }

    fn supports_title_capture(&self) -> bool {
        true
    }

    fn enable_title_capture(&mut self) -> Result<()> {
        self.title_capture.enable();
        Ok(())
    }

    fn set_title_capture_cursor(&mut self, cursor: Option<bool>) {
        self.title_capture.set_cursor(cursor);
    }

    fn take_title_changes(&mut self) -> Result<Vec<crate::runner::TitleChange>> {
        self.title_capture.take()
    }

    fn capture_frame_with_cursor(&mut self, cursor_visible: bool) -> Result<Frame> {
        tracing::trace!(cursor_visible, "capturing frame from libghostty-vt state");
        self.render_hold.set_cursor(cursor_visible);
        // A kept frame is used only while the update is still open. Ending a timed-out update
        // with `set_mode` does not invoke the hold callback, so its frame is dropped here.
        let held = self.render_hold.take();
        let frame = match held {
            Some(frame) if self.synchronized_update_active() => {
                tracing::trace!("capturing the frame left by a synchronized update");
                frame?
            }
            _ => {
                self.tick_animations();
                self.render_screen(cursor_visible)?
            }
        };
        tracing::trace!(
            width = frame.width,
            height = frame.height,
            "captured frame from libghostty-vt state",
        );
        Ok(frame)
    }

    fn frame_background(&self) -> Option<libghostty_vt::color::Rgb> {
        self.renderer.borrow().background()
    }

    fn viewport_lines(&mut self) -> Result<Vec<String>> {
        self.renderer.borrow_mut().viewport_lines(&self.terminal)
    }

    fn viewport_cells(&mut self) -> Result<Vec<Vec<super::state::TerminalCell>>> {
        self.renderer.borrow_mut().viewport_cells(&self.terminal)
    }

    fn resize(&mut self, grid: TerminalGrid) -> Result<()> {
        if grid.columns == 0 || grid.rows == 0 {
            return Err(
                miette::miette!("terminal resize requires positive columns and rows").into(),
            );
        }
        let (cell_width, cell_height) = self.cell_size;
        self.prompt_marks
            .follow_resize(&mut self.terminal, |terminal| {
                terminal
                    .resize(grid.columns, grid.rows, cell_width, cell_height)
                    .map(drop)
            })
            .map_err(vt_error("failed to resize libghostty-vt terminal"))?;
        self.mouse.resize(grid)?;
        self.renderer.borrow_mut().set_canvas(self.canvas_for(grid));
        Ok(())
    }

    fn key_input(&mut self, key: &Key) -> Result<Vec<u8>> {
        self.prompt_marks.typed();
        key_bytes(key, Some(&self.terminal))
    }

    fn key_release_input(&mut self, key: &Key) -> Result<Vec<u8>> {
        key_release_bytes(key, &self.terminal)
    }

    fn text_input(&mut self, ch: char) -> Result<Vec<u8>> {
        self.prompt_marks.typed();
        text_bytes(ch, &self.terminal)
    }

    fn mouse_input(&mut self, event: MouseEvent, modifiers: KeyModifiers) -> Result<Vec<u8>> {
        self.mouse.encode(&self.terminal, event, modifiers)
    }

    fn scroll_viewport(&mut self, rows: isize) -> Result<()> {
        self.terminal
            .scroll_viewport(ScrollViewport::Delta(rows))
            .map_err(vt_error("failed to scroll libghostty-vt viewport"))?;
        Ok(())
    }

    fn scroll_viewport_to_bottom(&mut self) {
        if let Err(error) = self.terminal.scroll_viewport(ScrollViewport::Bottom) {
            tracing::debug!(%error, "failed to scroll libghostty-vt viewport to bottom");
        }
    }

    fn screen_text(&mut self) -> Result<String> {
        tracing::trace!("reading screen text from libghostty-vt state");
        let text = self.renderer.borrow_mut().screen_text(&self.terminal)?;
        tracing::trace!(
            bytes = text.len(),
            "read screen text from libghostty-vt state"
        );
        Ok(text)
    }

    fn terminal_state(&mut self) -> Result<TerminalState> {
        tracing::trace!("reading terminal state from libghostty-vt");
        let state = self
            .renderer
            .borrow_mut()
            .terminal_state(&mut self.terminal)?;
        tracing::trace!(
            columns = state.size[0],
            rows = state.size[1],
            total_rows = state.total_rows,
            scrollback_rows = state.scrollback_rows,
            "read terminal state from libghostty-vt",
        );
        Ok(state)
    }

    fn mouse_reporting_active(&self) -> bool {
        self.terminal.is_mouse_tracking().unwrap_or(true)
    }

    fn synchronized_update_active(&self) -> bool {
        self.terminal.mode(Mode::SYNC_OUTPUT).unwrap_or(false)
    }

    fn animating(&self) -> bool {
        self.next_animation_frame.is_some()
    }

    fn held_frame_ready(&self) -> bool {
        self.render_hold.frame_ready()
    }

    fn end_synchronized_update(&mut self) {
        if let Err(error) = self.terminal.set_mode(Mode::SYNC_OUTPUT, false) {
            tracing::debug!(%error, "failed to end libghostty-vt synchronized update");
        }
    }

    fn set_clipboard_text(&mut self, text: &str) {
        self.clipboard.set(text);
    }

    fn clipboard_text(&self) -> Option<String> {
        Some(self.clipboard.text())
    }

    fn unsupported_sequences(&self) -> UnsupportedSequences {
        self.unsupported.snapshot()
    }

    fn take_pending_pty_reply(&mut self) -> Vec<u8> {
        let reply = self.pending_pty_reply.take();
        if !reply.is_empty() {
            tracing::trace!(
                bytes = reply.len(),
                sample = %ByteSample(&reply),
                "taking pending libghostty-vt pty reply",
            );
        }
        reply
    }
}

impl GhosttySession {
    /// Canvas for a resized grid: smaller by the cells removed, and never larger than at the start.
    ///
    /// Measuring from the starting canvas keeps its padding and any spare pixels beside the grid,
    /// so returning to the starting grid returns to exactly the starting canvas.
    fn canvas_for(&self, grid: TerminalGrid) -> PixelSize {
        let (initial, canvas) = self.initial;
        let shrink = |pixels: u32, from: u16, to: u16, cell: u32| {
            pixels
                .saturating_sub(u32::from(from.saturating_sub(to)).saturating_mul(cell))
                .max(1)
        };
        PixelSize::new(
            shrink(
                canvas.width,
                initial.columns,
                grid.columns,
                self.cell_size.0,
            ),
            shrink(canvas.height, initial.rows, grid.rows, self.cell_size.1),
        )
    }

    /// Feed raw PTY bytes into libghostty-vt.
    pub fn write_vt(&mut self, bytes: &[u8]) {
        <Self as TerminalSession>::write_vt(self, bytes);
    }

    /// Render the live screen without advancing animations.
    pub(super) fn render_screen(&self, cursor_visible: bool) -> Result<Frame> {
        self.renderer
            .borrow_mut()
            .render(&self.terminal, cursor_visible)
    }

    /// Advance playing kitty animations to the frame due now.
    fn tick_animations(&mut self) {
        let now_ms = u64::try_from(self.animation_clock.elapsed().as_millis()).unwrap_or(u64::MAX);
        self.tick_animations_at(now_ms);
    }

    /// Advance playing kitty animations to the frame due at `now_ms` on the animation clock.
    ///
    /// libghostty-vt has no timer, so animations move only when ticked. Each tick moves at most
    /// one frame and times the next from the tick, so ticking only at captures would slow an
    /// animation down. Ticking at the time each frame was due keeps the animation's own timing
    /// and skips frames that came and went between captures. A frame that changes gets a new
    /// image generation, which the compositor's cache keys on.
    pub(super) fn tick_animations_at(&mut self, now_ms: u64) {
        /// Bounds catch-up after a long pause, such as hidden setup, to a few hundred frames.
        const MAX_TICKS: usize = 256;
        let mut next = self.next_animation_frame;
        let tick = self.terminal.kitty_graphics().and_then(|mut graphics| {
            for _ in 0..MAX_TICKS {
                match next {
                    Some(due) if due < now_ms => next = graphics.tick_animation(due)?,
                    _ => break,
                }
            }
            graphics.tick_animation(now_ms)
        });
        self.next_animation_frame = match tick {
            Ok(next) => next,
            Err(error) => {
                tracing::debug!(%error, "failed to tick kitty animations");
                None
            }
        };
    }

    /// Capture a frame with the cursor visible when libghostty-vt says it is visible.
    ///
    /// # Errors
    ///
    /// Returns an error if libghostty-vt cannot produce render state or if the raster target would
    /// exceed addressable memory for the requested dimensions.
    pub fn capture_frame(&mut self) -> Result<Frame> {
        self.capture_frame_with_cursor(true)
    }

    /// Capture a frame with caller-controlled cursor blink visibility.
    ///
    /// The terminal can still hide the cursor; this flag only suppresses drawing for blink timing.
    ///
    /// # Errors
    ///
    /// Returns an error if libghostty-vt cannot produce render state or if the raster target would
    /// exceed addressable memory for the requested dimensions.
    pub fn capture_frame_with_cursor(&mut self, cursor_visible: bool) -> Result<Frame> {
        <Self as TerminalSession>::capture_frame_with_cursor(self, cursor_visible)
    }

    /// Return visible screen text with spaces for empty cells and newlines between rows.
    ///
    /// # Errors
    ///
    /// Returns an error if libghostty-vt cannot produce render state or cell data.
    pub fn screen_text(&mut self) -> Result<String> {
        <Self as TerminalSession>::screen_text(self)
    }

    /// Return a compact JSON-serializable snapshot of terminal state.
    ///
    /// This includes plain text for easy assertions and span/style data for richer snapshot tests.
    ///
    /// # Errors
    ///
    /// Returns an error if libghostty-vt cannot report viewport, scrollback, style, cursor, title,
    /// or working-directory state.
    pub fn terminal_state(&mut self) -> Result<TerminalState> {
        <Self as TerminalSession>::terminal_state(self)
    }
}

/// Primary device attributes: Ghostty's own reply plus sixel graphics.
///
/// libghostty-vt answers `CSI c` with `?62;22c` by default. Betamax renders sixel images (see
/// [`super::inline_image`]), so it adds attribute 4; programs such as ratatui-image use it to
/// decide that sixel output will be visible.
const PRIMARY_DEVICE_ATTRIBUTES: PrimaryDeviceAttributes = PrimaryDeviceAttributes::new(
    ConformanceLevel::VT220,
    &[
        DeviceAttributeFeature::SIXEL,
        DeviceAttributeFeature::ANSI_COLOR,
    ],
);

/// Everything a session does when libghostty-vt reports or asks for something.
///
/// Kitty graphics queries (`a=q`) are answered by libghostty-vt once image storage is enabled.
/// This adds the XTWINOPS size reports (`CSI 14 t`, `CSI 16 t`, `CSI 18 t`), which need the cell
/// pixel size only Betamax knows, the device attributes above, the theme's colour scheme, and the
/// recording's clipboard.
struct SessionEffects {
    pending_pty_reply: Rc<Cell<Vec<u8>>>,
    cell_size: (u32, u32),
    color_scheme: ColorScheme,
    renderer: Rc<RefCell<RasterRenderer>>,
    title_capture: Rc<TitleCapture>,
    prompt_marks: Rc<PromptMarks>,
    render_hold: Rc<RenderHold>,
    clipboard: Rc<Clipboard>,
    unsupported: Rc<UnsupportedLog>,
}

impl OnPtyWrite for SessionEffects {
    fn on_pty_write<'t>(&mut self, _terminal: &'t Terminal<'_>, bytes: &'t [u8]) {
        tracing::trace!(
            bytes = bytes.len(),
            sample = %ByteSample(bytes),
            "received libghostty-vt pty reply",
        );
        let mut buf = self.pending_pty_reply.take();
        buf.extend_from_slice(bytes);
        self.pending_pty_reply.set(buf);
    }
}

impl OnSize for SessionEffects {
    fn on_size(&mut self, terminal: &Terminal<'_>) -> Option<SizeReportSize> {
        Some(SizeReportSize {
            rows: terminal.rows().ok()?,
            columns: terminal.cols().ok()?,
            cell_width: self.cell_size.0,
            cell_height: self.cell_size.1,
        })
    }
}

impl OnDeviceAttributes for SessionEffects {
    fn on_device_attributes(&mut self, _terminal: &Terminal<'_>) -> Option<DeviceAttributes> {
        Some(DeviceAttributes {
            primary: PRIMARY_DEVICE_ATTRIBUTES,
            secondary: SecondaryDeviceAttributes {
                device_type: DeviceType::VT220,
                firmware_version: 0,
                rom_cartridge: 0,
            },
            tertiary: TertiaryDeviceAttributes { unit_id: 0 },
        })
    }
}

impl OnColorScheme for SessionEffects {
    fn on_color_scheme(&mut self, _terminal: &Terminal<'_>) -> Option<ColorScheme> {
        Some(self.color_scheme)
    }
}

impl OnRenderHold for SessionEffects {
    fn on_render_hold(&mut self, terminal: &Terminal<'_>, held: bool) {
        self.render_hold.changed(terminal, &self.renderer, held);
    }
}

impl OnClipboardRead for SessionEffects {
    fn on_clipboard_read<'t>(
        &mut self,
        _terminal: &'t Terminal<'_>,
        read: ClipboardRead<'t>,
    ) -> Replied {
        self.clipboard.answer_read(read)
    }
}

impl OnClipboardWrite for SessionEffects {
    fn on_clipboard_write<'t>(
        &mut self,
        _terminal: &'t Terminal<'_>,
        write: ClipboardWrite<'t>,
    ) -> Replied {
        self.clipboard.accept_write(write)
    }
}

impl OnSemanticPrompt for SessionEffects {
    fn on_semantic_prompt<'t>(&mut self, terminal: &'t Terminal<'_>, event: SemanticPrompt<'t>) {
        if let Ok(kind) = event.kind() {
            self.prompt_marks.marked(terminal, kind);
        }
    }
}

impl OnTitleChanged for SessionEffects {
    fn on_title_changed(&mut self, terminal: &Terminal<'_>) {
        self.title_capture.changed(terminal, &self.renderer);
    }
}

impl OnUnknownSequence for SessionEffects {
    fn on_unknown_sequence<'t>(
        &mut self,
        _terminal: &'t Terminal<'_>,
        sequence: UnknownSequence<'t>,
    ) {
        self.unsupported.record(sequence);
    }
}

/// Give libghostty-vt the theme's colours so frames use them and it answers OSC 4, 10, 11, and 12
/// queries.
///
/// These are defaults: a program can override each one, and resetting it restores the theme's.
///
/// Programs such as jOtter query the foreground and background to match their output to the
/// terminal; without defaults set, libghostty-vt has nothing to report and stays silent.
fn install_theme_colors(terminal: &mut Terminal<'_>, theme: &TerminalTheme) -> Result<()> {
    let mut palette = terminal
        .default_color_palette()
        .map_err(vt_error("failed to read libghostty-vt palette"))?;
    for (index, color) in (0u8..).zip(theme.palette) {
        palette.set(PaletteIndex(index), color);
    }
    terminal
        .set_default_fg_color(Some(theme.foreground))
        .and_then(|terminal| terminal.set_default_bg_color(Some(theme.background)))
        .and_then(|terminal| terminal.set_default_cursor_color(Some(theme.cursor)))
        .and_then(|terminal| terminal.set_default_color_palette(Some(palette)))
        .map_err(vt_error("failed to set libghostty-vt theme colors"))?;
    Ok(())
}

/// The light or dark scheme a theme reports: dark when its background is darker than its text.
///
/// Ghostty answers from the system appearance. A recording answers from its tape's theme, so the
/// reply is the same on every machine.
fn color_scheme(theme: &TerminalTheme) -> ColorScheme {
    if relative_luminance(theme.background) < relative_luminance(theme.foreground) {
        ColorScheme::Dark
    } else {
        ColorScheme::Light
    }
}

fn vt_error(context: &'static str) -> impl Fn(libghostty_vt::Error) -> miette::Report {
    move |error| miette::miette!("{context}: {error}")
}

fn log_pty_write_start(bytes: &[u8]) {
    if bytes.len() == 1 {
        tracing::trace!(
            bytes = bytes.len(),
            sample = %ByteSample(bytes),
            "writing PTY bytes to libghostty-vt",
        );
    } else {
        tracing::trace!(
            bytes = bytes.len(),
            sample = %ByteSample(bytes),
            "writing PTY byte sample to libghostty-vt",
        );
        tracing::debug!(bytes = bytes.len(), "writing PTY bytes to libghostty-vt",);
    }
}

fn log_pty_write_finish(bytes: &[u8]) {
    if bytes.len() == 1 {
        tracing::trace!("wrote PTY bytes to libghostty-vt");
    } else {
        tracing::trace!(bytes = bytes.len(), "wrote PTY bytes to libghostty-vt");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn small_request() -> CaptureRequest {
        CaptureRequest {
            canvas: PixelSize::new(640, 360),
            grid: TerminalGrid::new(80, 24),
            text: TextSettings::default(),
            theme: TerminalTheme::default(),
        }
    }

    /// An empty prompt below 30 lines of output, after the window grows from 8 rows to 12.
    fn resized_at_a_prompt() -> GhosttySession {
        let mut session = GhosttySession::new(CaptureRequest {
            grid: TerminalGrid::new(60, 8),
            ..small_request()
        })
        .unwrap();
        session.write_vt("line\r\n".repeat(30).as_bytes());
        session.write_vt(b"> \x1b]133;B\x07\x1b]133;D\x07");
        session.resize(TerminalGrid::new(90, 12)).unwrap();
        session
    }

    /// How the Windows console host redraws that prompt: on the row it had before the resize.
    const CONSOLE_HOST_REDRAW: &[u8] = b"\x1b[8;1H> \x1b[K\x1b[J\x1b[8;3H";

    #[test]
    fn an_empty_prompt_stays_empty_when_a_resize_redraws_it_on_another_row() {
        let mut session = resized_at_a_prompt();
        session.write_vt(CONSOLE_HOST_REDRAW);
        assert_eq!(
            session.shell_prompt(),
            ShellPrompt {
                count: 1,
                empty: true,
                full_screen: false,
            }
        );
    }

    #[test]
    fn a_prompt_typed_at_after_a_resize_is_not_empty() {
        let mut session = resized_at_a_prompt();
        session.write_vt(CONSOLE_HOST_REDRAW);
        let echo = session.text_input('x').unwrap();
        session.write_vt(&echo);
        assert_eq!(
            session.shell_prompt(),
            ShellPrompt {
                count: 1,
                empty: false,
                full_screen: false,
            }
        );
    }

    #[test]
    fn title_callback_returns_borrow_errors_at_the_runner_boundary() {
        let request = CaptureRequest {
            canvas: PixelSize::new(160, 80),
            grid: TerminalGrid::new(12, 3),
            text: TextSettings::default(),
            theme: TerminalTheme::default(),
        };
        let mut session = GhosttyFrameCapture.open(request).unwrap();
        session.enable_title_capture().unwrap();
        session.set_title_capture_cursor(Some(false));
        let renderer = Rc::clone(&session.renderer);
        let _borrow = renderer.borrow_mut();
        session.write_vt(b"\x1b]2;new title\x07");
        let error = session.take_title_changes().unwrap_err();
        assert!(error.to_string().contains("already borrowed"));
    }

    fn reply_to(query: &[u8]) -> String {
        reply_with_theme(query, TerminalTheme::default())
    }

    fn reply_with_theme(query: &[u8], theme: TerminalTheme) -> String {
        let request = CaptureRequest {
            theme,
            ..small_request()
        };
        let mut session = GhosttySession::new(request).expect("open session");
        session.write_vt(query);
        String::from_utf8(session.take_pending_pty_reply()).expect("utf-8 reply")
    }

    #[test]
    fn color_queries_report_theme_colors() {
        // Aardvark Blue: fg #dddddd, bg #102040, cursor #007acc, palette 1 #aa342e, 2 #4b8c0f.
        assert_eq!(
            reply_to(b"\x1b]10;?\x1b\\"),
            "\x1b]10;rgb:dddd/dddd/dddd\x1b\\"
        );
        assert_eq!(reply_to(b"\x1b]11;?\x07"), "\x1b]11;rgb:1010/2020/4040\x07");
        assert_eq!(reply_to(b"\x1b]12;?\x07"), "\x1b]12;rgb:0000/7a7a/cccc\x07");
        assert_eq!(
            reply_to(b"\x1b]4;1;?;2;?\x07"),
            "\x1b]4;1;rgb:aaaa/3434/2e2e\x07\x1b]4;2;rgb:4b4b/8c8c/0f0f\x07"
        );
    }

    #[test]
    fn color_scheme_query_reports_whether_the_theme_is_light_or_dark() {
        let light = TerminalTheme::from_name("GitHub Light Default").expect("light theme");
        assert_eq!(reply_to(b"\x1b[?996n"), "\x1b[?997;1n");
        assert_eq!(reply_with_theme(b"\x1b[?996n", light), "\x1b[?997;2n");
    }

    #[test]
    fn cpr_query_produces_forwardable_reply() {
        // We assert shape (CSI...R), not exact bytes — libghostty owns the format.
        let mut session = GhosttySession::new(small_request()).expect("open session");
        session.write_vt(b"\x1b[6n");
        let reply = session.take_pending_pty_reply();
        assert!(
            reply.starts_with(b"\x1b["),
            "reply must begin with CSI, got {reply:?}"
        );
        assert!(
            reply.ends_with(b"R"),
            "CPR reply must end with R, got {reply:?}"
        );
    }

    /// Rows 1 to 10 at the top of a 24-row screen, with no scrollback yet.
    fn session_with_ten_rows() -> GhosttySession {
        let mut session = GhosttySession::new(small_request()).expect("open session");
        for row in 1..=10 {
            session.write_vt(format!("row {row}\r\n").as_bytes());
        }
        session
    }

    #[test]
    fn reading_state_keeps_following_new_output() {
        let mut session = session_with_ten_rows();
        session.terminal_state().unwrap();
        session.resize(TerminalGrid::new(80, 5)).unwrap();
        let text = session.screen_text().unwrap();
        assert!(text.contains("row 10"), "after shrinking: {text}");

        let mut session = session_with_ten_rows();
        session.terminal_state().unwrap();
        for row in 11..=40 {
            session.write_vt(format!("row {row}\r\n").as_bytes());
        }
        let text = session.screen_text().unwrap();
        assert!(text.contains("row 40"), "after output: {text}");
    }

    #[test]
    fn reading_state_keeps_a_scrolled_viewport() {
        let mut session = session_with_ten_rows();
        session.resize(TerminalGrid::new(80, 5)).unwrap();
        session.scroll_viewport(-3).unwrap();
        let before = session.screen_text().unwrap();
        session.terminal_state().unwrap();
        session.write_vt(b"new\r\n");
        assert_eq!(session.screen_text().unwrap(), before);
    }
}
