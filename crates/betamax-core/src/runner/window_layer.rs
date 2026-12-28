//! Prepared window pixels for one window size.
//!
//! `Resize` changes the window size partway through a tape while the output image keeps its size.
//! Everything drawn once per window size lives here: the shadowed margin, the shell fill, the bar,
//! and the outline. Presentation decides which size a frame needs and draws the rest over it.

use libghostty_vt::color::Rgb as RgbColor;

use super::canvas::{Canvas, PixelRect};
use super::window::WindowStyle;
use super::window_shape::WindowOutline;
use crate::ghostty::{PixelSize, TerminalTheme, TextSettings};
use crate::Result;

/// Window decoration ready to draw behind and over terminal frames of one size.
#[derive(Debug, Clone)]
pub(super) struct WindowLayer {
    /// Terminal frame size this layer surrounds.
    pub(super) terminal: PixelSize,
    /// Margin fill with the window's shadow, which shows through outside the rounded corners.
    pub(super) backdrop: Canvas,
    /// Backdrop with the shell fill, including decoration outside the terminal rectangle.
    pub(super) canvas: Canvas,
    /// Window area below the bar, which surrounds the terminal by a few pixels when rounded
    /// corners or a border need the room.
    body: PixelRect,
    /// Bar fill and buttons.
    pub(super) bar_overlay: Canvas,
    /// Continuous window and inset-border coverage.
    pub(super) outline: WindowOutline,
}

impl WindowLayer {
    /// Draw the window around a terminal of this size, at the top left inside the margin.
    ///
    /// `margin_fill` is the output-sized margin without a shadow.
    ///
    /// # Errors
    ///
    /// Returns an error if the corners or border would cover terminal cells.
    pub(super) fn prepare(
        style: &WindowStyle,
        theme: &TerminalTheme,
        text: &TextSettings,
        margin_fill: &Canvas,
        terminal: PixelSize,
    ) -> Result<Self> {
        let margin = style.effective_margin();
        let bar_height = style.window_bar_height();
        let outline = Self::outline_for(style, text, terminal)?;
        let shell = outline.rect;
        let mut backdrop = margin_fill.clone();
        style.prepare_backdrop(&mut backdrop, shell);
        let mut canvas = backdrop.clone();
        canvas.fill_rect(
            shell.x,
            shell.y,
            shell.width,
            shell.height,
            theme.background,
        );
        let body_y = if bar_height > 0 {
            margin.top + bar_height
        } else {
            shell.y
        };
        if bar_height > 0 {
            canvas.fill_rect(
                shell.x,
                shell.y,
                shell.width,
                body_y - shell.y,
                style.bar_color(theme.background),
            );
        }
        let bar_overlay = style.prepare_bar(
            terminal.width.saturating_add(margin.horizontal()),
            margin_fill.height,
            theme.background,
        )?;
        Ok(Self {
            terminal,
            backdrop,
            canvas,
            body: PixelRect {
                y: body_y,
                height: shell.y + shell.height - body_y,
                ..shell
            },
            bar_overlay,
            outline,
        })
    }

    /// Fit the window outline around a terminal of this size without drawing anything.
    ///
    /// # Errors
    ///
    /// Returns an error if the corners or border would cover terminal cells.
    pub(super) fn outline_for(
        style: &WindowStyle,
        text: &TextSettings,
        terminal: PixelSize,
    ) -> Result<WindowOutline> {
        let margin = style.effective_margin();
        let bar_height = style.window_bar_height();
        let bounds = PixelRect {
            x: margin.left,
            y: margin.top,
            width: terminal.width,
            height: terminal.height.saturating_add(bar_height),
        };
        let padding = text.padding;
        let content = PixelRect {
            x: bounds.x.saturating_add(padding),
            y: bounds.y.saturating_add(bar_height).saturating_add(padding),
            width: terminal.width.saturating_sub(padding.saturating_mul(2)),
            height: terminal.height.saturating_sub(padding.saturating_mul(2)),
        };
        let border_width = if style.border.visible() {
            style.border.width
        } else {
            0
        };
        WindowOutline::containing(
            bounds,
            content,
            style.border_radius,
            border_width,
            margin.min_side(),
        )
    }

    /// Fill the window below the bar with a background the program set, before drawing the frame.
    pub(super) fn fill_body(&self, output: &mut Canvas, background: RgbColor) {
        let body = self.body;
        output.fill_rect(body.x, body.y, body.width, body.height, background);
    }
}
