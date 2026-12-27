//! Compose window chrome, captions, and keyboard labels in final-output coordinates.
//!
//! This is the single owner of geometry shared by PTY sizing and image decoration. Each feature
//! owns its own metrics and drawing; this module resolves their shared bounds and drawing order.

use std::borrow::Cow;
use std::cell::RefCell;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use libghostty_vt::color::Rgb as RgbColor;

use super::canvas::{Canvas, PixelRect};
use super::caption::{
    caption_font_size, caption_overlay_height, CaptionLayout, CaptionRenderer, CAPTION_LINE_HEIGHT,
    CAPTION_VERTICAL_PADDING,
};
use super::keyboard_overlay::{
    draw_keyboard_overlay, keyboard_overlay_panel_width, HorizontalAnchor, KeyboardOverlayAnchor,
    KeyboardOverlayLocation, KeyboardOverlayMode, KeyboardOverlaySettings, VerticalAnchor,
    KEYBOARD_OVERLAY_CORNER_INSET, KEYBOARD_OVERLAY_LINE_HEIGHT, KEYBOARD_OVERLAY_TEXT_OFFSET_Y,
};
use super::margin::margin_backdrop;
use super::mouse_pointer::{draw_pointer, PointerFrame, PointerSettings};
use super::window::WindowStyle;
use super::window_layer::WindowLayer;
use crate::ghostty::{PixelSize, TerminalTheme, TextSettings};
use crate::media::{Frame, FrameMemory, FrameSource, PackedFrame, PackedFrames};
use crate::{DiagnosticCode, Error, Result};

/// Default final output width in pixels.
const DEFAULT_WIDTH: u32 = 1200;

/// Default final output height in pixels.
const DEFAULT_HEIGHT: u32 = 600;

/// Minimum horizontal presentation-row inset without a margin, relative to caption font size.
const PRESENTATION_OVERLAY_MIN_INSET_SCALE: f32 = 0.5;

/// Gap between the window and the GIF presentation-row plate drawn over non-opaque margins.
const PRESENTATION_ROW_PLATE_GAP: u32 = 6;

/// Gap between caption text and right-aligned keyboard chips.
const PRESENTATION_OVERLAY_GAP: u32 = 16;

/// Frames as a GIF writer reads them: over the presentation-row plate when there is one.
pub(super) struct GifFrames<'a, S: ?Sized> {
    frames: &'a S,
    plate: Option<&'a (Canvas, PixelRect)>,
}

impl<S: FrameSource + ?Sized> FrameSource for GifFrames<'_, S> {
    fn len(&self) -> usize {
        self.frames.len()
    }

    fn delay(&self, index: usize) -> Duration {
        self.frames.delay(index)
    }

    fn frame(&self, index: usize) -> Result<Cow<'_, Frame>> {
        let frame = self.frames.frame(index)?;
        let Some((plate, rect)) = self.plate else {
            return Ok(frame);
        };
        let mut canvas = Canvas::from_frame(&frame)?;
        canvas.underlay(plate, *rect);
        Ok(Cow::Owned(canvas.into_frame()))
    }
}

/// Output configuration and cached backdrop for one tape run.
#[derive(Debug, Clone)]
pub(super) struct Presentation {
    /// Final output width after margin/window decoration.
    pub(super) width: u32,
    /// Final output height after margin/window decoration.
    pub(super) height: u32,
    /// Font, cell, and terminal padding settings.
    pub(super) text: TextSettings,
    /// Loaded terminal color theme.
    pub(super) theme: TerminalTheme,
    /// Outer frame decoration settings.
    pub(super) style: WindowStyle,
    /// Cached margin canvas, prepared after all startup settings have been applied. Opaque unless
    /// the margin fill is transparent.
    margin_fill: Canvas,
    /// Whether the margin fill left any backdrop pixel translucent, so outputs need alpha.
    margin_has_alpha: bool,
    /// The window at its starting size, prepared with the margin after startup settings.
    window: Option<Arc<WindowLayer>>,
    /// The window at the last other size drawn, after `Resize`.
    resized_window: RefCell<Option<Arc<WindowLayer>>>,
    /// Theme-colored backing for the presentation row in GIF output over a non-opaque margin.
    gif_row_plate: Option<(Canvas, PixelRect)>,
    /// Whether the tape uses presentation captions.
    pub(super) caption_overlay: bool,
    /// Optional input-sequence overlay for review media.
    pub(super) keyboard_overlay: KeyboardOverlaySettings,
    /// Mouse pointer style, which the tape may change as it runs.
    pub(super) pointer: PointerSettings,
}

/// What the program shows in the window, as of the frame being decorated.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct WindowContent<'a> {
    /// Title to draw in the bar, or the tape's own when absent.
    pub(super) title: Option<&'a str>,
    /// Background around the terminal cells, or the theme's when absent.
    pub(super) background: Option<RgbColor>,
}

impl Presentation {
    /// Construct the 0.1 presentation baseline before presets and explicit tape settings are
    /// applied.
    pub(super) fn new(theme: TerminalTheme) -> Result<Self> {
        Ok(Self {
            width: DEFAULT_WIDTH,
            height: DEFAULT_HEIGHT,
            text: TextSettings::default(),
            style: WindowStyle::new(&theme),
            margin_fill: Canvas::new(0, 0, theme.background)?,
            margin_has_alpha: false,
            window: None,
            resized_window: RefCell::new(None),
            gif_row_plate: None,
            caption_overlay: false,
            keyboard_overlay: KeyboardOverlaySettings::default(),
            pointer: PointerSettings::default(),
            theme,
        })
    }

    /// Fail when the margin and window bar leave no pixels for the terminal.
    pub(super) fn check_terminal_room(&self) -> Result<()> {
        if self.terminal_canvas_width() == 0 || self.terminal_canvas_height() == 0 {
            return Err(Error::new(
                DiagnosticCode::NoRoomForTerminal,
                "Width and Height leave no terminal canvas; increase the dimensions or use \
                 Set Preset Bare",
            ));
        }
        Ok(())
    }

    /// Fail when the border and rounded corners would cover terminal cells.
    pub(super) fn check_decoration_room(&self) -> Result<()> {
        WindowLayer::outline_for(&self.style, &self.text, self.terminal_size()).map(|_| ())
    }

    /// Prepare the backdrop once after all startup settings have been applied.
    ///
    /// `tape_dir` is a fallback base for relative `MarginFill` image paths.
    pub(super) fn prepare_backdrop(&mut self, tape_dir: Option<&Path>) -> Result<()> {
        self.margin_fill = margin_backdrop(
            self.width,
            self.height,
            self.style.margin_fill.as_deref(),
            self.theme.background,
            tape_dir,
        )?;
        self.margin_has_alpha = self.margin_fill.has_alpha();
        let layer = self.prepare_window(self.terminal_size())?;
        self.gif_row_plate = self.prepare_gif_row_plate(layer.outline.rect)?;
        self.window = Some(Arc::new(layer));
        Ok(())
    }

    /// Terminal canvas size before any `Resize`.
    fn terminal_size(&self) -> PixelSize {
        PixelSize::new(self.terminal_canvas_width(), self.terminal_canvas_height())
    }

    fn prepare_window(&self, terminal: PixelSize) -> Result<WindowLayer> {
        WindowLayer::prepare(
            &self.style,
            &self.theme,
            &self.text,
            &self.margin_fill,
            terminal,
        )
    }

    /// The window for a terminal frame's size, prepared again only when `Resize` changed it.
    fn window_for(&self, frame: &Frame) -> Result<Arc<WindowLayer>> {
        let terminal = PixelSize::new(frame.width, frame.height);
        let initial = self.window.as_ref().expect("prepared window");
        if initial.terminal == terminal {
            return Ok(Arc::clone(initial));
        }
        let mut resized = self.resized_window.borrow_mut();
        if let Some(layer) = resized.as_ref().filter(|layer| layer.terminal == terminal) {
            return Ok(Arc::clone(layer));
        }
        let layer = Arc::new(self.prepare_window(terminal)?);
        *resized = Some(Arc::clone(&layer));
        Ok(layer)
    }

    /// Prepare a theme-colored plate behind the presentation row for GIF output.
    ///
    /// Captions and keyboard chips are anti-aliased against whatever sits behind them. Over a
    /// clear or translucent margin that is the viewer's page, which alpha formats such as WebP and
    /// PNG keep, but GIF's single-bit transparency drops the soft text edges and leaves captions
    /// broken up on light and dark pages alike. GIF frames are composited over this plate when
    /// they are written, so shared frames stay untouched for the other outputs. The plate covers
    /// the whole reserved row, so it stays put as captions change and chips appear.
    fn prepare_gif_row_plate(&self, shell: PixelRect) -> Result<Option<(Canvas, PixelRect)>> {
        let row_height = self.presentation_overlay_height().min(self.height);
        if row_height == 0 || !self.margin_has_alpha {
            return Ok(None);
        }
        // Match the window's horizontal extent and its inset from the image edge, so the plate
        // reads as a caption strip aligned with the window. The window outline can extend into
        // the row, and narrow margins leave little room, so the gap above the plate never
        // exceeds the window's own inset and the plate may extend into the bottom margin to
        // keep the chips inside it.
        let gap = PRESENTATION_ROW_PLATE_GAP.min(shell.y);
        let top_y = self
            .height
            .saturating_sub(self.style.effective_margin().bottom)
            .saturating_sub(row_height)
            .max(shell.y.saturating_add(shell.height))
            .saturating_add(gap);
        // Leave the same gap below the plate as the outline leaves inside the bottom margin.
        let outline_growth = self.style.effective_margin().top.saturating_sub(shell.y);
        let bottom_y = self.height.saturating_sub(
            self.style
                .effective_margin()
                .bottom
                .saturating_sub(outline_growth),
        );
        let rect = PixelRect {
            x: shell.x,
            y: top_y,
            width: shell.width,
            height: bottom_y.saturating_sub(top_y),
        };
        let mut plate = Canvas::transparent(self.width, self.height)?;
        plate.fill_rounded_rect_alpha(
            rect,
            self.theme.background,
            u8::MAX,
            self.style.border_radius,
        );
        Ok(Some((plate, rect)))
    }

    /// Return frames prepared for GIF encoding, keeping every frame's hold time.
    ///
    /// Over a non-opaque margin each frame is composited over the presentation-row plate from
    /// [`Self::prepare_gif_row_plate`] as the writer reads it; otherwise frames pass through.
    pub(super) fn gif_frames<'a, S: FrameSource + ?Sized>(
        &'a self,
        frames: &'a S,
    ) -> GifFrames<'a, S> {
        GifFrames {
            frames,
            plate: self.gif_row_plate.as_ref(),
        }
    }

    /// Solid colors from the window and the theme, which dithering would speckle.
    ///
    /// Window colors come first because they cover too few pixels for an encoder to find by count.
    pub(super) fn flat_colors(&self) -> Vec<[u8; 3]> {
        let theme = &self.theme;
        let mut colors = self.style.flat_colors(theme);
        colors.extend([theme.background, theme.foreground, theme.cursor]);
        colors.extend(theme.palette);
        colors
            .into_iter()
            .map(|color| [color.r, color.g, color.b])
            .collect()
    }

    /// Width of the terminal canvas before margin and window-bar decoration.
    pub(super) fn margin_has_alpha(&self) -> bool {
        self.margin_has_alpha
    }

    pub(super) fn terminal_canvas_width(&self) -> u32 {
        self.width
            .saturating_sub(self.style.effective_margin().horizontal())
    }

    /// Height of the terminal canvas before margin and window-bar decoration.
    pub(super) fn terminal_canvas_height(&self) -> u32 {
        self.height
            .saturating_sub(self.style.effective_margin().vertical())
            .saturating_sub(self.style.window_bar_height())
            .saturating_sub(self.presentation_overlay_height())
    }

    /// Output width whose terminal canvas is exactly `canvas_width` pixels wide.
    ///
    /// This inverts [`Self::terminal_canvas_width`] for `Set Columns`.
    pub(super) fn frame_width_for_canvas(&self, canvas_width: u32) -> u32 {
        canvas_width.saturating_add(self.style.effective_margin().horizontal())
    }

    /// Output height whose terminal canvas is exactly `canvas_height` pixels tall.
    ///
    /// This inverts [`Self::terminal_canvas_height`] for `Set Rows`.
    pub(super) fn frame_height_for_canvas(&self, canvas_height: u32) -> u32 {
        canvas_height
            .saturating_add(self.style.effective_margin().vertical())
            .saturating_add(self.style.window_bar_height())
            .saturating_add(self.presentation_overlay_height())
    }

    /// Height reserved below the terminal canvas for presentation-only overlays.
    fn presentation_overlay_height(&self) -> u32 {
        let keyboard_overlay_height = if self.keyboard_overlay_in_caption_row() {
            self.keyboard_overlay.keyboard_overlay_height()
        } else {
            0
        };
        caption_overlay_height(self.caption_overlay, &self.text).max(keyboard_overlay_height)
    }

    /// Whether keyboard chips can appear in the presentation row beside captions.
    fn keyboard_overlay_in_caption_row(&self) -> bool {
        self.keyboard_overlay.mode != KeyboardOverlayMode::Off
            && self.keyboard_overlay.location == KeyboardOverlayLocation::CaptionRow
    }

    /// Left edge for presentation content, aligned with the terminal frame.
    fn presentation_overlay_left_x(&self) -> u32 {
        self.style.effective_margin().left.min(self.width)
    }

    /// Right edge for presentation content, aligned with the terminal frame.
    fn presentation_overlay_right_x(&self) -> u32 {
        self.width
            .saturating_sub(self.style.effective_margin().right)
    }

    /// Decorate a single raw terminal frame with caption text and keyboard labels.
    #[cfg(test)]
    pub(super) fn decorate_frame_with_overlays(
        &self,
        frame: &Frame,
        caption: Option<&str>,
        keyboard_overlay_labels: &[String],
    ) -> Result<Frame> {
        self.decorate_frame_with_content(
            frame,
            caption,
            keyboard_overlay_labels,
            WindowContent::default(),
            None,
        )
    }

    /// Decorate a checkpoint with its current title and background.
    ///
    /// Only `Screenshot+Mouse` passes a `pointer`; other still images leave it out so image
    /// comparisons do not depend on the mouse.
    pub(super) fn decorate_frame_with_content(
        &self,
        frame: &Frame,
        caption: Option<&str>,
        keyboard_overlay_labels: &[String],
        content: WindowContent<'_>,
        pointer: Option<&PointerFrame>,
    ) -> Result<Frame> {
        let mut caption_renderer = CaptionRenderer::new();
        self.decorate_frame_with_overlay_renderer(
            frame,
            caption,
            keyboard_overlay_labels,
            &mut caption_renderer,
            content,
            pointer,
        )
    }

    /// Decorate captured frames with one reusable text renderer, keeping the results compressed.
    ///
    /// Animated outputs may render hundreds of frames with the same caption or key labels and
    /// font. Keeping one renderer here preserves the shaping and glyph caches for the batch without
    /// making cache lifetime part of `Presentation`.
    pub(super) fn decorate_captured_frames(
        &self,
        frames: impl IntoIterator<Item = (super::capture::CapturedFrame, Duration)>,
        worker_frames: Vec<PackedFrame>,
        memory: &FrameMemory,
    ) -> Result<PackedFrames> {
        // Loop offsets can reorder both kinds of frame after capture.
        let mut worker_frames: Vec<_> = worker_frames.into_iter().map(Some).collect();
        let mut caption_renderer = CaptionRenderer::new();
        let mut decorated = PackedFrames::new(memory.clone());
        for (captured, delay) in frames {
            if let super::capture::KeptFrame::Sent(index) = captured.frame {
                let frame = worker_frames
                    .get_mut(index)
                    .and_then(Option::take)
                    .ok_or_else(|| miette::miette!("missing or reused decorated frame"))?;
                decorated.push_packed(frame, delay);
                continue;
            }
            decorated.push(
                self.decorate_frame_with_overlay_renderer(
                    &captured.frame.unpack()?,
                    captured.caption.as_deref(),
                    &captured.keyboard_overlay_labels,
                    &mut caption_renderer,
                    WindowContent {
                        title: captured.window_title.as_deref(),
                        background: captured.background,
                    },
                    captured.pointer.as_ref(),
                )?,
                delay,
            );
        }
        Ok(decorated)
    }

    /// Decorate a frame using a caller-owned caption renderer cache.
    ///
    /// Decoration happens in final output coordinates: margin, window bar, rounded mask, then the
    /// presentation row for captions and keyboard labels, then the mouse pointer. Keeping
    /// presentation drawing here guarantees the same overlay path for final PNGs, screenshots,
    /// GIFs, and videos.
    pub(super) fn decorate_frame_with_overlay_renderer(
        &self,
        frame: &Frame,
        caption: Option<&str>,
        keyboard_overlay_labels: &[String],
        caption_renderer: &mut CaptionRenderer,
        content: WindowContent<'_>,
        pointer: Option<&PointerFrame>,
    ) -> Result<Frame> {
        let margin = self.style.effective_margin();
        let bar_height = self.style.window_bar_height();
        let window = self.window_for(frame)?;
        let mut output = window.canvas.clone();
        if let Some(background) = content
            .background
            .filter(|background| *background != self.theme.background)
        {
            window.fill_body(&mut output, background);
        }
        output.blit(frame, margin.left, margin.top + bar_height)?;
        self.style
            .draw(&mut output, &window, &self.theme, &self.text, content.title)?;
        let active_caption = caption.filter(|caption| !caption.trim().is_empty());
        let keyboard_avoid_width = if self.keyboard_overlay.visible(keyboard_overlay_labels)
            && self.keyboard_overlay.location == KeyboardOverlayLocation::CaptionRow
        {
            keyboard_overlay_panel_width(keyboard_overlay_labels, output.width)
                .saturating_add(PRESENTATION_OVERLAY_GAP)
        } else {
            0
        };
        if let Some(caption) = active_caption {
            self.draw_caption(&mut output, caption, caption_renderer, keyboard_avoid_width);
        }
        if self.keyboard_overlay.visible(keyboard_overlay_labels) {
            draw_keyboard_overlay(
                &mut output,
                keyboard_overlay_labels,
                &self.text,
                self.keyboard_overlay_anchor(window.terminal),
                caption_renderer,
            );
        }
        if let Some(pointer) = pointer {
            let origin = (
                margin.left + self.text.padding,
                margin.top + bar_height + self.text.padding,
            );
            draw_pointer(&mut output, pointer, origin, &self.text, caption_renderer);
        }
        Ok(output.into_frame())
    }

    /// Draw a caption into the final decorated frame.
    ///
    /// Captions are clipped to their available row width and truncated with `...` when active
    /// keyboard labels need space on the right.
    fn draw_caption(
        &self,
        output: &mut Canvas,
        caption: &str,
        caption_renderer: &mut CaptionRenderer,
        avoid_right_width: u32,
    ) {
        let Some(layout) = self.caption_layout(avoid_right_width) else {
            return;
        };
        caption_renderer.draw(output, caption, layout, &self.text, self.theme.foreground);
    }

    /// Compute caption geometry in final output-frame coordinates.
    ///
    /// The caption sits in the shared bottom presentation row below the terminal canvas. Keyboard
    /// labels are right-aligned in the same row; the caption width is reduced so the two surfaces
    /// do not overlap.
    fn caption_layout(&self, avoid_right_width: u32) -> Option<CaptionLayout> {
        if !self.caption_overlay {
            return None;
        }
        let left_x = self.caption_overlay_left_x();
        let right_x = self.presentation_overlay_right_x();
        let width = right_x
            .saturating_sub(left_x)
            .saturating_sub(avoid_right_width);
        if width == 0 || self.height == 0 {
            return None;
        }

        let font_size = caption_font_size(&self.text);
        let line_height = (font_size * CAPTION_LINE_HEIGHT).ceil();
        let vertical_padding = (font_size * CAPTION_VERTICAL_PADDING).ceil() as u32;
        let height = self.presentation_overlay_height().min(self.height);
        let caption_height = caption_overlay_height(self.caption_overlay, &self.text).min(height);

        let y = self
            .height
            .saturating_sub(self.style.effective_margin().bottom)
            .saturating_sub(height);
        let centered_text_y = y
            .saturating_add(height.saturating_sub(caption_height) / 2)
            .saturating_add(vertical_padding);
        // Align with the keyboard chip row whenever the row can hold chips, so the caption does
        // not shift vertically as labels appear and expire.
        let text_y = if self.keyboard_overlay_in_caption_row() {
            let keyboard_anchor = self.keyboard_overlay_anchor(self.terminal_size());
            let keyboard_row_height = KEYBOARD_OVERLAY_LINE_HEIGHT.ceil() as u32;
            let keyboard_text_y = keyboard_anchor
                .bottom_y
                .saturating_sub(keyboard_row_height)
                .saturating_add(KEYBOARD_OVERLAY_TEXT_OFFSET_Y);
            keyboard_text_y.min(
                keyboard_anchor
                    .bottom_y
                    .saturating_sub(caption_height.saturating_sub(vertical_padding * 2)),
            )
        } else {
            centered_text_y
        };
        Some(CaptionLayout {
            text_x: left_x,
            text_y,
            text_width: width,
            text_height: caption_height.saturating_sub(vertical_padding.saturating_mul(2)),
            font_size,
            line_height,
        })
    }

    /// Anchor for keyboard overlay chips in final output-frame coordinates.
    ///
    /// Corner locations follow the window, whose terminal is `terminal` pixels. The presentation
    /// row stays at the bottom of the image, so captions and chips do not move on `Resize`.
    fn keyboard_overlay_anchor(&self, terminal: PixelSize) -> KeyboardOverlayAnchor {
        let margin = self.style.effective_margin();
        let terminal_left_x = margin.left.min(self.width);
        let terminal_right_x = terminal_left_x
            .saturating_add(terminal.width)
            .min(self.width.saturating_sub(margin.right));
        let terminal_top_y = margin
            .top
            .saturating_add(self.style.window_bar_height())
            .min(self.height);
        let terminal_bottom_y = terminal_top_y
            .saturating_add(terminal.height)
            .min(self.height.saturating_sub(margin.bottom));

        match self.keyboard_overlay.location {
            KeyboardOverlayLocation::CaptionRow => KeyboardOverlayAnchor {
                horizontal: HorizontalAnchor::Right,
                vertical: VerticalAnchor::Bottom,
                left_x: self.presentation_overlay_left_x(),
                top_y: self
                    .height
                    .saturating_sub(margin.bottom)
                    .saturating_sub(self.presentation_overlay_height().min(self.height)),
                right_x: self
                    .presentation_overlay_right_x()
                    .saturating_sub(self.presentation_overlay_inset_x()),
                bottom_y: self.height.saturating_sub(margin.bottom),
                inset_x: 0,
                inset_y: 0,
            },
            KeyboardOverlayLocation::TopLeft => KeyboardOverlayAnchor {
                horizontal: HorizontalAnchor::Left,
                vertical: VerticalAnchor::Top,
                left_x: terminal_left_x,
                top_y: terminal_top_y,
                right_x: terminal_right_x,
                bottom_y: terminal_bottom_y,
                inset_x: KEYBOARD_OVERLAY_CORNER_INSET,
                inset_y: KEYBOARD_OVERLAY_CORNER_INSET,
            },
            KeyboardOverlayLocation::TopRight => KeyboardOverlayAnchor {
                horizontal: HorizontalAnchor::Right,
                vertical: VerticalAnchor::Top,
                left_x: terminal_left_x,
                top_y: terminal_top_y,
                right_x: terminal_right_x,
                bottom_y: terminal_bottom_y,
                inset_x: KEYBOARD_OVERLAY_CORNER_INSET,
                inset_y: KEYBOARD_OVERLAY_CORNER_INSET,
            },
            KeyboardOverlayLocation::BottomLeft => KeyboardOverlayAnchor {
                horizontal: HorizontalAnchor::Left,
                vertical: VerticalAnchor::Bottom,
                left_x: terminal_left_x,
                top_y: terminal_top_y,
                right_x: terminal_right_x,
                bottom_y: terminal_bottom_y,
                inset_x: KEYBOARD_OVERLAY_CORNER_INSET,
                inset_y: KEYBOARD_OVERLAY_CORNER_INSET,
            },
            KeyboardOverlayLocation::BottomRight => KeyboardOverlayAnchor {
                horizontal: HorizontalAnchor::Right,
                vertical: VerticalAnchor::Bottom,
                left_x: terminal_left_x,
                top_y: terminal_top_y,
                right_x: terminal_right_x,
                bottom_y: terminal_bottom_y,
                inset_x: KEYBOARD_OVERLAY_CORNER_INSET,
                inset_y: KEYBOARD_OVERLAY_CORNER_INSET,
            },
        }
    }

    /// Left edge for caption text after the presentation-row inset.
    fn caption_overlay_left_x(&self) -> u32 {
        self.presentation_overlay_left_x()
            .saturating_add(self.presentation_overlay_inset_x())
            .min(self.presentation_overlay_right_x())
    }

    /// Horizontal inset applied to both ends of the presentation row.
    ///
    /// With a margin, the presentation row sits below a visible frame, so content aligns with the
    /// frame edge plus an optical inset of half the `BorderRadius`. Without a margin, the row spans
    /// the full image width, so content uses the terminal `Padding` and lines up with terminal
    /// column 0, keeping at least half the caption font size so text never touches the image edge.
    fn presentation_overlay_inset_x(&self) -> u32 {
        let optical_inset = self.style.border_radius / 2;
        if self.style.effective_margin().any() {
            return optical_inset;
        }
        let min_inset =
            (caption_font_size(&self.text) * PRESENTATION_OVERLAY_MIN_INSET_SCALE).ceil() as u32;
        self.text.padding.max(optical_inset).max(min_inset)
    }
}

#[cfg(test)]
mod tests;
