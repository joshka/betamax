//! Software renderer for libghostty-vt render state.

use std::collections::HashMap;

use cosmic_text::{
    Attrs, Buffer, CacheKey, Color, Family, FontSystem, Metrics, Shaping, Style as TextStyle,
    SwashCache, SwashContent, Weight,
};
use libghostty_vt::color::Rgb as RgbColor;
use libghostty_vt::render::{CellIteration, CellIterator, Colors, Dirty, RowIterator, Snapshot};
use libghostty_vt::screen::CellWide;
use libghostty_vt::style::{Style, StyleColor, Underline};
use libghostty_vt::terminal::{CursorStyle, ScrollViewport};
use libghostty_vt::{RenderState, Terminal};
use miette::miette;

use super::engine::{CaptureRequest, PixelSize};
use super::fonts;
use super::graphics::placeholder::PLACEHOLDER;
use super::graphics::{GridGeometry, ImageCompositor};
use super::sprites::{Decoration, SpriteRenderer};
use super::state::{
    compact_row, default_style, full_state_style, pending_rows_text, state_style, trim_empty_rows,
    PendingStateSpan, StateCellSnapshot, StateCursor, StyleTable, TerminalCell, TerminalState,
};
use super::target::PixelTarget;
use super::theme::TextSettings;
use crate::media::Frame;
use crate::Result;

mod ligatures;

use ligatures::LigatureCache;

/// Minimum font size divisor used for letter-spacing normalization.
const MIN_FONT_SIZE_FOR_SPACING: f32 = 1.0;
/// Ghostty's default faint-opacity (0.5), rounded up to an 8-bit foreground alpha.
const FAINT_ALPHA: u8 = 128;

/// Software renderer for libghostty-vt terminal state.
///
/// This is the current substitute for a future libghostty off-screen renderer. It reuses
/// libghostty-vt render iterators and text rasterization caches across frames so repeated GIF/video
/// captures do not rebuild the whole rendering stack for every PTY drain interval.
pub(super) struct RasterRenderer {
    /// Capture request retained for canvas, text, and theme settings.
    request: CaptureRequest,
    /// Cached cell width derived from text settings.
    cell_width: u32,
    /// Cached cell height derived from text settings.
    cell_height: u32,
    /// Reusable libghostty-vt render state.
    render_state: RenderState<'static>,
    /// Reusable row iterator.
    rows: RowIterator<'static>,
    /// Reusable cell iterator.
    cells: CellIterator<'static>,
    /// Font/sprite rasterizers and glyph caches.
    cell_renderer: CellRenderer,
    /// Scaled inline-image cache.
    images: ImageCompositor,
    /// The last frame before its cursor was drawn, and the colors it was drawn with.
    ///
    /// libghostty-vt marks the rows that changed since the last render, and most frames of a
    /// recording change only a few. Starting from this frame and repainting only those rows
    /// keeps a frame well under a millisecond however large the canvas is.
    previous: Option<(Colors, PixelTarget)>,
    /// The cursor cell that the last frame kept out of ligatures.
    unjoined: Option<(u16, u16)>,
}

impl RasterRenderer {
    /// Create a renderer with reusable libghostty-vt and font resources.
    pub(super) fn new(request: CaptureRequest, cell_width: u32, cell_height: u32) -> Self {
        tracing::trace!("creating reusable libghostty-vt render helpers");
        let cell_renderer = CellRenderer::new(request.text.clone(), cell_width, cell_height);
        Self {
            request,
            cell_width,
            cell_height,
            render_state: RenderState::new().expect("libghostty-vt render state"),
            rows: RowIterator::new().expect("libghostty-vt row iterator"),
            cells: CellIterator::new().expect("libghostty-vt cell iterator"),
            cell_renderer,
            images: ImageCompositor::new().expect("libghostty-vt image iterator"),
            previous: None,
            unjoined: None,
        }
    }

    /// Draw later frames at this size.
    pub(super) fn set_canvas(&mut self, canvas: PixelSize) {
        if self.request.canvas != canvas {
            self.request.canvas = canvas;
            self.previous = None;
        }
    }

    /// The terminal's default background in the last rendered frame, which fills its padding.
    pub(super) fn background(&self) -> Option<RgbColor> {
        self.previous.as_ref().map(|(colors, _)| colors.background)
    }

    /// Render the visible terminal viewport to an RGBA frame.
    ///
    /// libghostty-vt provides rows, cells, styles, resolved colors, and cursor metadata. This
    /// method paints all cell backgrounds, draws supported sprites or cosmic-text glyphs, and
    /// overlays the cursor when requested, redrawing the text under a block cursor.
    ///
    /// The result is the raw terminal canvas only. Runner-level decoration such as margins,
    /// rounded corners, and synthetic window bars is applied after this method returns.
    pub(super) fn render(
        &mut self,
        terminal: &Terminal<'_>,
        cursor_visible: bool,
    ) -> Result<Frame> {
        let span = tracing::trace_span!(
            "ghostty_render_frame",
            cursor_visible,
            canvas.width = self.request.canvas.width,
            canvas.height = self.request.canvas.height,
            cell.width = self.cell_width,
            cell.height = self.cell_height,
        );
        let _enter = span.enter();
        tracing::trace!("updating libghostty-vt render state");
        let snapshot = self
            .render_state
            .update(terminal)
            .map_err(vt_error("failed to update libghostty-vt render state"))?;
        tracing::trace!("updated libghostty-vt render state");
        tracing::trace!("reading libghostty-vt colors");
        let colors = snapshot
            .colors()
            .map_err(vt_error("failed to read libghostty-vt colors"))?;
        tracing::trace!("read libghostty-vt colors");
        // Reuse the last frame unless something beyond rows changed: the palette or default
        // colors, the grid or viewport (a full dirty state), or images.
        let reusable = snapshot
            .dirty()
            .map_err(vt_error("failed to read libghostty-vt dirty state"))?
            != Dirty::Full
            && !ImageCompositor::in_use(terminal)?;
        let previous = self
            .previous
            .take()
            .filter(|(drawn_with, _)| reusable && *drawn_with == colors);
        // Like Ghostty, keep the cell under the cursor out of ligatures. This ignores whether the
        // cursor is drawn in this frame, so blinking does not break and rejoin one.
        let unjoined = if self.request.text.ligatures
            && snapshot
                .cursor_visible()
                .map_err(vt_error("failed to read libghostty-vt cursor visibility"))?
        {
            snapshot
                .cursor_viewport()
                .map_err(vt_error("failed to read libghostty-vt cursor position"))?
                .map(|cursor| (cursor.x, cursor.y))
        } else {
            None
        };
        // Glyphs taller than their row can reach past the next one.
        let reach = (self.request.text.font_size / self.cell_height as f32)
            .ceil()
            .max(1.0) as usize;
        let (mut target, repaint) = match previous {
            Some((_, mut target)) => {
                let mut dirty = dirty_rows(&mut self.rows, &snapshot)?;
                if unjoined != self.unjoined {
                    for (_, row) in [unjoined, self.unjoined].into_iter().flatten() {
                        if let Some(dirty) = dirty.get_mut(usize::from(row)) {
                            *dirty = true;
                        }
                    }
                }
                let cleared = grow(&dirty, reach);
                let writable = pixel_rows(&cleared, &self.request, self.cell_height);
                target.set_writable_rows(Some(writable));
                target.clear(colors.background);
                // Rows next to the cleared ones hang ink into them, so draw those rows too. The
                // target keeps everything outside the cleared rows as it was.
                (target, Some(grow(&cleared, reach)))
            }
            None => {
                let mut target =
                    PixelTarget::new(self.request.canvas.width, self.request.canvas.height)?;
                target.clear(colors.background);
                (target, None)
            }
        };

        {
            tracing::trace!("iterating libghostty-vt render rows");
            let mut row_iter = self
                .rows
                .update(&snapshot)
                .map_err(vt_error("failed to iterate libghostty-vt rows"))?;
            let mut y = 0u16;
            let mut frame_text = Vec::new();
            let mut decorations = Vec::new();
            while let Some(row) = row_iter.next() {
                row.set_dirty(false)
                    .map_err(vt_error("failed to clear libghostty-vt row dirty state"))?;
                if repaint
                    .as_ref()
                    .is_some_and(|rows| !rows.get(usize::from(y)).copied().unwrap_or(true))
                {
                    y = y.saturating_add(1);
                    continue;
                }
                let mut cell_iter = self
                    .cells
                    .update(row)
                    .map_err(vt_error("failed to iterate libghostty-vt cells"))?;
                let mut x = 0u16;
                while let Some(cell) = cell_iter.next() {
                    let style = cell
                        .style()
                        .map_err(vt_error("failed to read libghostty-vt cell style"))?;
                    let (foreground, background) = cell_colors(cell, style, &colors)?;
                    let graphemes = cell
                        .graphemes()
                        .map_err(vt_error("failed to read libghostty-vt graphemes"))?;

                    let x_px = self.request.text.padding + u32::from(x) * self.cell_width;
                    let y_px = self.request.text.padding + u32::from(y) * self.cell_height;
                    target.fill_rect(x_px, y_px, self.cell_width, self.cell_height, background);
                    if !style.invisible
                        && (style.underline != Underline::None
                            || style.overline
                            || style.strikethrough)
                    {
                        let underline = match style.underline_color {
                            StyleColor::None => foreground,
                            StyleColor::Palette(index) => colors.palette[usize::from(index.0)],
                            StyleColor::Rgb(color) => color,
                        };
                        decorations.push(((x_px, y_px), foreground, underline, style));
                    }
                    // Kitty unicode placeholders are image cells, never glyphs; libghostty-vt
                    // lists the image slices they show.
                    let is_placeholder = graphemes.first() == Some(&PLACEHOLDER);
                    if !is_placeholder && !style.invisible && !graphemes.is_empty() {
                        let text: String = graphemes.into_iter().collect();
                        frame_text.push(TextCell {
                            text,
                            origin: (x_px, y_px),
                            color: foreground,
                            style,
                        });
                    }

                    x = x.saturating_add(1);
                }
                y = y.saturating_add(1);
            }
            let geometry = GridGeometry {
                padding: self.request.text.padding,
                cell_width: self.cell_width,
                cell_height: self.cell_height,
                columns: u32::from(
                    terminal
                        .cols()
                        .map_err(vt_error("failed to read terminal columns"))?,
                ),
                rows: u32::from(y),
            };
            let images = self.images.prepare(terminal, &snapshot, geometry)?;
            images.draw_below_text(&mut target, geometry);
            // Decorate every styled cell, including spaces and wide-glyph continuations. Like
            // Ghostty, draw underlines and overlines below the text, so a colored underline does
            // not cross descenders, and strikethrough above it.
            for (origin, foreground, underline, style) in &decorations {
                self.cell_renderer.draw_lines_below_text(
                    &mut target,
                    *origin,
                    *foreground,
                    *underline,
                    *style,
                );
            }
            // Wide text and sprite diagonals can extend into neighboring cells, including
            // other rows. Paint all backgrounds first so none can erase that overhang.
            let joined = if self.request.text.ligatures {
                let cursor = unjoined.map(|(x, y)| {
                    (
                        self.request.text.padding + u32::from(x) * self.cell_width,
                        self.request.text.padding + u32::from(y) * self.cell_height,
                    )
                });
                self.cell_renderer.join_cells(&frame_text, cursor)
            } else {
                HashMap::new()
            };
            for (index, cell) in frame_text.iter().enumerate() {
                if let Some(joined) = joined.get(&index) {
                    self.cell_renderer.draw_joined(&mut target, joined, cell);
                    continue;
                }
                // A wide character's spacer cell holds no text, so it never counts as occupied.
                let next_occupied = frame_text.get(index + 1).is_some_and(|next| {
                    next.origin == (cell.origin.0 + self.cell_width, cell.origin.1)
                        && !next.text.trim().is_empty()
                });
                self.cell_renderer.draw_cell(
                    &mut target,
                    &cell.text,
                    cell.origin,
                    cell.color,
                    cell.style,
                    next_occupied,
                );
            }
            for (origin, foreground, _, style) in decorations {
                self.cell_renderer
                    .draw_strikethrough(&mut target, origin, foreground, style);
            }
            images.draw_above_text(&mut target, geometry);
            tracing::trace!(rows = y, "iterated libghostty-vt render rows");
        }
        snapshot
            .set_dirty(Dirty::Clean)
            .map_err(vt_error("failed to clear libghostty-vt dirty state"))?;
        target.set_writable_rows(None);
        self.previous = Some((colors.clone(), target.clone()));
        self.unjoined = unjoined;

        if cursor_visible
            && snapshot
                .cursor_visible()
                .map_err(vt_error("failed to read libghostty-vt cursor visibility"))?
        {
            tracing::trace!("reading libghostty-vt cursor");
            if let Some(cursor) = snapshot
                .cursor_viewport()
                .map_err(vt_error("failed to read libghostty-vt cursor position"))?
            {
                let color = snapshot
                    .cursor_color()
                    .map_err(vt_error("failed to read libghostty-vt cursor color"))?
                    .unwrap_or(self.request.theme.cursor);
                let style = snapshot
                    .cursor_visual_style()
                    .map_err(vt_error("failed to read libghostty-vt cursor style"))?;
                // On either half of a wide character, the cursor covers both, as in Ghostty.
                let column = cursor.x - u16::from(cursor.at_wide_tail && cursor.x > 0);
                let cell =
                    cursor_cell(&mut self.rows, &mut self.cells, &snapshot, column, cursor.y)?;
                let columns = if cell.as_ref().is_some_and(|cell| cell.wide) {
                    2
                } else {
                    1
                };
                let origin = (
                    self.request.text.padding + u32::from(column) * self.cell_width,
                    self.request.text.padding + u32::from(cursor.y) * self.cell_height,
                );
                target.draw_cursor(
                    origin,
                    (self.cell_width, self.cell_height),
                    columns,
                    color,
                    style,
                );
                // Bar, underline, and hollow cursors leave the text visible.
                let hides_text = !matches!(
                    style,
                    CursorStyle::Bar | CursorStyle::Underline | CursorStyle::BlockHollow
                );
                if let Some(cell) = cell.filter(|_| hides_text) {
                    let color = self.request.theme.cursor_text.unwrap_or(colors.background);
                    self.cell_renderer.draw_under_cursor(
                        &mut target,
                        &cell,
                        origin,
                        columns,
                        color,
                    );
                }
            }
            tracing::trace!("read libghostty-vt cursor");
        }

        Ok(target.into_frame())
    }

    /// Extract visible screen text from the render state.
    ///
    /// Empty cells become spaces so substring matching sees the same column layout as the renderer.
    pub(super) fn screen_text(&mut self, terminal: &Terminal<'_>) -> Result<String> {
        let span = tracing::trace_span!("ghostty_screen_text");
        let _enter = span.enter();
        tracing::trace!("updating libghostty-vt render state for screen text");
        let snapshot = self
            .render_state
            .update(terminal)
            .map_err(vt_error("failed to update libghostty-vt render state"))?;
        tracing::trace!("updated libghostty-vt render state for screen text");
        let mut text = String::new();
        tracing::trace!("iterating libghostty-vt rows for screen text");
        let mut row_iter = self
            .rows
            .update(&snapshot)
            .map_err(vt_error("failed to iterate libghostty-vt rows"))?;

        while let Some(row) = row_iter.next() {
            let mut cell_iter = self
                .cells
                .update(row)
                .map_err(vt_error("failed to iterate libghostty-vt cells"))?;
            while let Some(cell) = cell_iter.next() {
                let graphemes = cell
                    .graphemes()
                    .map_err(vt_error("failed to read libghostty-vt graphemes"))?;
                if graphemes.is_empty() {
                    text.push(' ');
                } else {
                    text.extend(graphemes);
                }
            }
            text.push('\n');
        }

        tracing::trace!(
            bytes = text.len(),
            "built screen text from libghostty-vt rows"
        );
        Ok(text)
    }

    /// Return visible rows as plain text with trailing whitespace trimmed.
    ///
    /// Unlike [`Self::screen_text`], wide-glyph spacer cells are skipped so each glyph appears
    /// once, matching what xterm.js `translateToString` reports for VHS text outputs.
    pub(super) fn viewport_lines(&mut self, terminal: &Terminal<'_>) -> Result<Vec<String>> {
        let snapshot = self
            .render_state
            .update(terminal)
            .map_err(vt_error("failed to update libghostty-vt render state"))?;
        let mut lines = Vec::new();
        let mut row_iter = self
            .rows
            .update(&snapshot)
            .map_err(vt_error("failed to iterate libghostty-vt rows"))?;
        while let Some(row) = row_iter.next() {
            let mut line = String::new();
            let mut cell_iter = self
                .cells
                .update(row)
                .map_err(vt_error("failed to iterate libghostty-vt cells"))?;
            while let Some(cell) = cell_iter.next() {
                let wide = cell
                    .raw_cell()
                    .and_then(|raw| raw.wide())
                    .map_err(vt_error("failed to read libghostty-vt cell width"))?;
                if matches!(wide, CellWide::SpacerTail | CellWide::SpacerHead) {
                    continue;
                }
                let graphemes = cell
                    .graphemes()
                    .map_err(vt_error("failed to read libghostty-vt graphemes"))?;
                if graphemes.is_empty() {
                    line.push(' ');
                } else {
                    line.extend(graphemes);
                }
            }
            line.truncate(line.trim_end().len());
            lines.push(line);
        }
        Ok(lines)
    }

    /// Build a compact terminal state snapshot suitable for JSON output and snapshot tests.
    ///
    /// libghostty-vt exposes scrollback through viewport scrolling. This method walks from the top
    /// of scrollback to the bottom, then restores the caller's viewport position before returning,
    /// so a viewport scrolled back with `ScrollUp` reports the rows it shows.
    ///
    /// The method reads the terminal in two forms: plain text for ergonomic string assertions and
    /// compact styled rows for snapshot tests. The styled form keeps the default style expanded and
    /// interns non-default styles into a side table, which keeps JSON shorter than per-cell style
    /// objects without losing style boundaries.
    pub(super) fn terminal_state(&mut self, terminal: &mut Terminal<'_>) -> Result<TerminalState> {
        let span = tracing::trace_span!("ghostty_terminal_state");
        let _enter = span.enter();
        tracing::trace!("reading libghostty-vt terminal metadata");
        let columns = terminal
            .cols()
            .map_err(vt_error("failed to read terminal columns"))?;
        let rows = terminal
            .rows()
            .map_err(vt_error("failed to read terminal rows"))?;
        let total_rows = terminal
            .total_rows()
            .map_err(vt_error("failed to read terminal row count"))?;
        let scrollback_rows = terminal
            .scrollback_rows()
            .map_err(vt_error("failed to read terminal scrollback rows"))?;
        let title = terminal
            .title()
            .map_err(vt_error("failed to read terminal title"))
            .map(|title| String::from_utf8_lossy(title).into_owned())?;
        let working_directory = terminal
            .pwd()
            .map_err(vt_error("failed to read terminal working directory"))
            .map(|pwd| String::from_utf8_lossy(pwd).into_owned())?;
        let cursor = StateCursor {
            x: terminal
                .cursor_x()
                .map_err(vt_error("failed to read cursor column"))?,
            y: terminal
                .cursor_y()
                .map_err(vt_error("failed to read cursor row"))?,
            visible: terminal
                .is_cursor_visible()
                .map_err(vt_error("failed to read cursor visibility"))?,
        };
        tracing::trace!(
            columns,
            rows,
            total_rows,
            scrollback_rows,
            "read libghostty-vt terminal metadata",
        );

        let scrollbar = terminal
            .scrollbar()
            .map_err(vt_error("failed to read terminal viewport position"))?;
        // `Row` pins the viewport, even at the last row, so it would stop following new output.
        let restore = if scrollbar.offset + scrollbar.len >= scrollbar.total {
            ScrollViewport::Bottom
        } else {
            ScrollViewport::Row(usize::try_from(scrollbar.offset).unwrap_or(usize::MAX))
        };
        let mut all_rows = Vec::new();
        tracing::trace!("scrolling libghostty-vt viewport to collect state rows");
        terminal
            .scroll_viewport(ScrollViewport::Top)
            .map_err(vt_error("failed to scroll terminal viewport to top"))?;
        let top_rows = self.state_rows(terminal)?;
        all_rows.extend(top_rows);
        for _ in 1..=scrollback_rows {
            terminal
                .scroll_viewport(ScrollViewport::Delta(1))
                .map_err(vt_error("failed to scroll terminal viewport"))?;
            let rows = self.state_rows(terminal)?;
            if let Some(row) = rows.last() {
                all_rows.push(row.clone());
            }
        }
        terminal
            .scroll_viewport(restore)
            .map_err(vt_error("failed to restore terminal viewport"))?;
        tracing::trace!("restored libghostty-vt viewport after state row collection");

        let viewport = trim_empty_rows(self.state_rows(terminal)?);
        let viewport_text = pending_rows_text(&viewport);
        let scrollback = all_rows
            .len()
            .checked_sub(usize::from(rows))
            .map(|viewport_start| trim_empty_rows(all_rows[..viewport_start].to_vec()))
            .unwrap_or_default();
        let scrollback_text = pending_rows_text(&scrollback);
        tracing::trace!("updating libghostty-vt render state for state colors");
        let snapshot = self
            .render_state
            .update(terminal)
            .map_err(vt_error("failed to update libghostty-vt render state"))?;
        tracing::trace!("updated libghostty-vt render state for state colors");
        let colors = snapshot
            .colors()
            .map_err(vt_error("failed to read libghostty-vt colors"))?;
        let default = default_style(colors.foreground, colors.background);
        let mut styles = StyleTable::new(default.clone());
        let viewport = styles.intern_pending_rows(viewport);
        let scrollback = styles.intern_pending_rows(scrollback);

        Ok(TerminalState {
            size: [columns, rows],
            total_rows,
            scrollback_rows,
            title,
            working_directory,
            cursor,
            default_style: state_style(&default),
            styles: styles.styles,
            viewport_text,
            scrollback_text,
            viewport,
            scrollback,
        })
    }

    /// Return untrimmed visible cells for coordinate assertions and failure diagnostics.
    pub(super) fn viewport_cells(
        &mut self,
        terminal: &Terminal<'_>,
    ) -> Result<Vec<Vec<TerminalCell>>> {
        Ok(self
            .state_cells(terminal)?
            .into_iter()
            .map(|row| {
                row.into_iter()
                    .map(|cell| TerminalCell {
                        text: cell.text,
                        style: state_style(&cell.style),
                    })
                    .collect()
            })
            .collect())
    }

    /// Convert the currently visible viewport into pending styled rows.
    ///
    /// Rows are "pending" because styles are still full values. A later interning step compares
    /// them against the default style and emits compact JSON spans.
    fn state_rows(&mut self, terminal: &Terminal<'_>) -> Result<Vec<Vec<PendingStateSpan>>> {
        Ok(self
            .state_cells(terminal)?
            .into_iter()
            .map(compact_row)
            .collect())
    }

    fn state_cells(&mut self, terminal: &Terminal<'_>) -> Result<Vec<Vec<StateCellSnapshot>>> {
        tracing::trace!("updating libghostty-vt render state for state rows");
        let snapshot = self
            .render_state
            .update(terminal)
            .map_err(vt_error("failed to update libghostty-vt render state"))?;
        tracing::trace!("updated libghostty-vt render state for state rows");
        let colors = snapshot
            .colors()
            .map_err(vt_error("failed to read libghostty-vt colors"))?;
        let mut rows = Vec::new();
        let mut row_iter = self
            .rows
            .update(&snapshot)
            .map_err(vt_error("failed to iterate libghostty-vt rows"))?;

        while let Some(row) = row_iter.next() {
            let mut cells = Vec::new();
            let mut cell_iter = self
                .cells
                .update(row)
                .map_err(vt_error("failed to iterate libghostty-vt cells"))?;
            while let Some(cell) = cell_iter.next() {
                let style = cell
                    .style()
                    .map_err(vt_error("failed to read libghostty-vt cell style"))?;
                let (foreground, background) = cell_colors(cell, style, &colors)?;
                let graphemes = cell
                    .graphemes()
                    .map_err(vt_error("failed to read libghostty-vt graphemes"))?;
                let cell_text = if graphemes.is_empty() {
                    " ".to_string()
                } else {
                    graphemes.into_iter().collect()
                };
                cells.push(StateCellSnapshot {
                    text: cell_text,
                    style: full_state_style(style, foreground, background),
                });
            }
            rows.push(cells);
        }

        tracing::trace!(
            rows = rows.len(),
            "built state rows from libghostty-vt rows"
        );
        Ok(rows)
    }
}

/// Return a cell's foreground and background after inverse video.
///
/// libghostty-vt starts from the theme's colors (see `install_theme_colors` in the engine) and
/// applies the ones a program sets, so its colors are drawn as they are. A cell with no color of
/// its own takes the current default, which a program can change with OSC 10 and OSC 11.
fn cell_colors(
    cell: &CellIteration<'_, '_>,
    style: Style,
    colors: &Colors,
) -> Result<(RgbColor, RgbColor)> {
    let foreground = cell
        .fg_color()
        .map_err(vt_error("failed to read libghostty-vt foreground"))?
        .unwrap_or(colors.foreground);
    let background = cell
        .bg_color()
        .map_err(vt_error("failed to read libghostty-vt background"))?
        .unwrap_or(colors.background);
    Ok(if style.inverse {
        (background, foreground)
    } else {
        (foreground, background)
    })
}

/// The text of one cell and how to draw it.
struct TextCell {
    text: String,
    /// The cell's top-left pixel.
    origin: (u32, u32),
    color: RgbColor,
    style: Style,
}

/// Cell foreground rasterizer used by [`RasterRenderer`].
///
/// This type owns the font and sprite caches so terminal iteration can borrow render-state
/// fields while text drawing mutates only this disjoint field. Keeping this as a real renderer
/// concept avoids passing every font, metric, and cache value through each cell draw call.
/// One shaped glyph, relative to the top-left of its cell.
#[derive(Clone, Copy)]
struct PlacedGlyph {
    cache_key: CacheKey,
    x: i32,
    y: i32,
}

/// VS16, which asks for the preceding character's color emoji form.
const EMOJI_PRESENTATION_SELECTOR: char = '\u{fe0f}';

/// Slot in [`CellRenderer::shaped`] for a weight and slant.
fn face_index(style: Style) -> usize {
    usize::from(style.bold) | usize::from(style.italic) << 1
}

/// The font family, weight, and slant to shape text with.
fn text_attrs(family: Option<&str>, style: Style) -> Attrs<'_> {
    Attrs::new()
        .family(family.map_or(Family::Monospace, Family::Name))
        .weight(if style.bold {
            Weight::BOLD
        } else {
            Weight::NORMAL
        })
        .style(if style.italic {
            TextStyle::Italic
        } else {
            TextStyle::Normal
        })
}

/// A foreground color with the opacity that SGR 2 (faint) gives it.
fn text_color(color: RgbColor, style: Style) -> Color {
    let alpha = if style.faint { FAINT_ALPHA } else { 255 };
    Color::rgba(color.r, color.g, color.b, alpha)
}

struct CellRenderer {
    /// Text metrics and font choice used for every terminal cell in this session.
    settings: TextSettings,
    /// Cached terminal cell width in pixels.
    cell_width: u32,
    /// Cached terminal cell height in pixels.
    cell_height: u32,
    /// The requested `FontFamily` when a loaded face provides it; `None` shapes with the generic
    /// monospace family.
    ///
    /// Resolved once per session because the lookup scans every loaded face. Resolving it per
    /// cell made that scan most of the cost of a frame.
    family: Option<String>,
    /// Installed color emoji family, used for graphemes that ask for emoji presentation.
    emoji_family: Option<&'static str>,
    /// Font database and shaping context.
    font_system: FontSystem,
    /// Glyph images, keyed by font glyph and size, never by color.
    swash_cache: SwashCache,
    /// Where each glyph of a shaped grapheme sits in its cell, indexed by [`face_index`], with
    /// emoji fitted to one cell in the last four slots.
    ///
    /// Shaping (font fallback, HarfRust) is by far the slowest step of drawing a cell, and its
    /// result depends only on the grapheme and its weight and slant, never on color or position.
    /// Shaping each grapheme once makes a cell a lookup plus a blend of cached glyph images.
    /// Like `swash_cache`, it grows with the distinct text a session shows, not with frames.
    shaped: HashMap<String, [Option<Vec<PlacedGlyph>>; 8]>,
    /// Procedural glyphs cached at this session's fixed cell metrics.
    sprites: SpriteRenderer,
    /// Runs of cells shaped together, used only when ligatures are on.
    ligatures: LigatureCache,
}

impl CellRenderer {
    /// Create a foreground renderer for one capture session.
    fn new(settings: TextSettings, cell_width: u32, cell_height: u32) -> Self {
        let mut font_system = fonts::font_system();
        fonts::warn_if_unresolved(&mut font_system, settings.font_family.as_deref());
        let family = match fonts::resolve_family(&font_system, settings.font_family.as_deref()) {
            Family::Name(name) => Some(name.to_owned()),
            _ => None,
        };
        let font_size = settings.font_size;
        Self {
            family,
            emoji_family: fonts::emoji_family(&font_system),
            settings,
            cell_width,
            cell_height,
            font_system,
            swash_cache: SwashCache::new(),
            shaped: HashMap::new(),
            sprites: SpriteRenderer::new(cell_width, cell_height, font_size),
            ligatures: LigatureCache::default(),
        }
    }

    /// Draw the underline (SGR 4) in its own color and the overline (SGR 53) in the text's.
    fn draw_lines_below_text(
        &mut self,
        target: &mut PixelTarget,
        origin: (u32, u32),
        foreground: RgbColor,
        underline: RgbColor,
        style: Style,
    ) {
        let decoration = match style.underline {
            Underline::Single => Some(Decoration::Underline),
            Underline::Double => Some(Decoration::UnderlineDouble),
            Underline::Curly => Some(Decoration::UnderlineCurly),
            Underline::Dotted => Some(Decoration::UnderlineDotted),
            Underline::Dashed => Some(Decoration::UnderlineDashed),
            // `None`, and any style a later engine adds.
            _ => None,
        };
        if let Some(decoration) = decoration {
            let color = text_color(underline, style);
            self.sprites
                .draw_decoration(target, decoration, origin, color);
        }
        if style.overline {
            let color = text_color(foreground, style);
            self.sprites
                .draw_decoration(target, Decoration::Overline, origin, color);
        }
    }

    /// Draw SGR 9.
    fn draw_strikethrough(
        &mut self,
        target: &mut PixelTarget,
        origin: (u32, u32),
        foreground: RgbColor,
        style: Style,
    ) {
        if style.strikethrough {
            let color = text_color(foreground, style);
            self.sprites
                .draw_decoration(target, Decoration::Strikethrough, origin, color);
        }
    }

    /// Redraw a block cursor's text and lines in one color, on top of the cursor.
    ///
    /// Nothing is drawn outside the `columns` cells the cursor covers.
    fn draw_under_cursor(
        &mut self,
        target: &mut PixelTarget,
        cell: &CursorCell,
        (x, y): (u32, u32),
        columns: u32,
        color: RgbColor,
    ) {
        if cell.style.invisible {
            return;
        }
        // Like Ghostty, ignore faint here: half-strength text is hard to read on the cursor.
        let style = Style {
            faint: false,
            ..cell.style
        };
        let cell_width = self.cell_width;
        let cells = (0..columns).map(|column| (x + column * cell_width, y));
        target.set_clip(Some((
            x,
            y,
            x + columns * self.cell_width,
            y + self.cell_height,
        )));
        for origin in cells.clone() {
            self.draw_lines_below_text(target, origin, color, color, style);
        }
        self.draw_cell(target, &cell.text, (x, y), color, style, cell.next_occupied);
        for origin in cells {
            self.draw_strikethrough(target, origin, color, style);
        }
        target.set_clip(None);
    }

    /// Draw a sprite when supported, otherwise shape the complete grapheme with cosmic-text.
    ///
    /// The buffer width is deliberately wider than one cell to avoid clipping glyphs with
    /// overhangs. The terminal model still advances by one cell because libghostty-vt already
    /// decided cell occupancy. Sprite placement instead uses its trimmed bitmap offsets; both
    /// paths may overhang into neighboring cells.
    fn draw_cell(
        &mut self,
        target: &mut PixelTarget,
        text: &str,
        origin: (u32, u32),
        color: RgbColor,
        style: Style,
        next_occupied: bool,
    ) {
        if self
            .sprites
            .draw(target, text, origin, text_color(color, style))
        {
            return;
        }
        // Without grapheme clustering (mode 2027) a VS16 emoji gets one cell but is two wide.
        let fit = next_occupied && text.contains(EMOJI_PRESENTATION_SELECTOR);
        let face = face_index(style) + if fit { 4 } else { 0 };
        if self
            .shaped
            .get(text)
            .is_none_or(|faces| faces[face].is_none())
        {
            let glyphs = self.shape(text, style, fit);
            self.shaped.entry(text.to_owned()).or_default()[face] = Some(glyphs);
        }
        for glyph in self.shaped[text][face].as_deref().unwrap_or_default() {
            let fonts = (&mut self.font_system, &mut self.swash_cache);
            draw_glyph(target, fonts, *glyph, origin, text_color(color, style));
        }
    }

    /// Lay out one grapheme with cosmic-text and record where each of its glyphs sits.
    ///
    /// The buffer is wider than one cell so glyphs with overhangs are not clipped. The terminal
    /// still advances one cell, because libghostty-vt already decided cell occupancy.
    ///
    /// `fit` shrinks text wider than one cell so it does not overlap the next cell.
    fn shape(&mut self, text: &str, style: Style, fit: bool) -> Vec<PlacedGlyph> {
        let text_settings = &self.settings;
        let metrics = Metrics::new(text_settings.font_size, self.cell_height as f32);
        // Text fonts often carry a monochrome glyph for the base character (JetBrains Mono has
        // U+2764 HEART), which font fallback would never look past.
        let emoji_family = self
            .emoji_family
            .filter(|_| text.contains(EMOJI_PRESENTATION_SELECTOR));
        let family = emoji_family.or(self.family.as_deref());
        let mut buffer = Buffer::new(&mut self.font_system, metrics);
        let mut buffer = buffer.borrow_with(&mut self.font_system);
        let attrs = text_attrs(family, style).letter_spacing(
            text_settings.letter_spacing / text_settings.font_size.max(MIN_FONT_SIZE_FOR_SPACING),
        );
        buffer.set_size(
            Some(self.cell_width as f32 * 2.0),
            Some(self.cell_height as f32),
        );
        buffer.set_text(text, &attrs, Shaping::Advanced, None);
        if fit {
            let width = buffer
                .layout_runs()
                .map(|run| run.line_w)
                .fold(0.0, f32::max);
            let cell_width = self.cell_width as f32;
            if width > cell_width {
                buffer.set_metrics(Metrics::new(
                    text_settings.font_size * cell_width / width,
                    self.cell_height as f32,
                ));
            }
        }
        buffer
            .layout_runs()
            .flat_map(|run| {
                run.glyphs.iter().map(move |glyph| {
                    let physical = glyph.physical((0., run.line_y), 1.0);
                    PlacedGlyph {
                        cache_key: physical.cache_key,
                        x: physical.x,
                        y: physical.y,
                    }
                })
            })
            .collect()
    }
}

/// Draw one glyph of the cell at `(x, y)`.
fn draw_glyph(
    target: &mut PixelTarget,
    (font_system, swash_cache): (&mut FontSystem, &mut SwashCache),
    glyph: PlacedGlyph,
    (x, y): (u32, u32),
    color: Color,
) {
    let Some(image) = swash_cache.get_image(font_system, glyph.cache_key) else {
        return;
    };
    let origin = (
        x as i32 + glyph.x + image.placement.left,
        y as i32 + glyph.y - image.placement.top,
    );
    let size = (image.placement.width, image.placement.height);
    match image.content {
        SwashContent::Mask => target.blend_alpha(origin, size, &image.data, color),
        // Color glyphs (emoji) keep their own colors; faint text still fades them.
        SwashContent::Color => target.blend_rgba_image(origin, size, &image.data, color.a()),
        SwashContent::SubpixelMask => {}
    }
}

/// The content of the cell under the cursor.
struct CursorCell {
    text: String,
    style: Style,
    /// Whether this is a wide character, which also fills the next cell.
    wide: bool,
    /// Whether the next cell holds text, as [`CellRenderer::draw_cell`] expects.
    next_occupied: bool,
}

/// Read the cell under the cursor, or `None` when it is outside the grid.
///
/// This walks to the row again because a frame that repaints only changed rows may have skipped it.
fn cursor_cell(
    rows: &mut RowIterator<'static>,
    cells: &mut CellIterator<'static>,
    snapshot: &Snapshot<'static, '_>,
    x: u16,
    y: u16,
) -> Result<Option<CursorCell>> {
    let mut row_iter = rows
        .update(snapshot)
        .map_err(vt_error("failed to iterate libghostty-vt rows"))?;
    for _ in 0..y {
        if row_iter.next().is_none() {
            return Ok(None);
        }
    }
    let Some(row) = row_iter.next() else {
        return Ok(None);
    };
    let mut cell_iter = cells
        .update(row)
        .map_err(vt_error("failed to iterate libghostty-vt cells"))?;
    for _ in 0..x {
        if cell_iter.next().is_none() {
            return Ok(None);
        }
    }
    let Some(cell) = cell_iter.next() else {
        return Ok(None);
    };
    let style = cell
        .style()
        .map_err(vt_error("failed to read libghostty-vt cell style"))?;
    let mut graphemes = cell
        .graphemes()
        .map_err(vt_error("failed to read libghostty-vt graphemes"))?;
    // Unicode placeholders are image cells, never glyphs.
    if graphemes.first() == Some(&PLACEHOLDER) {
        graphemes.clear();
    }
    let wide = cell
        .raw_cell()
        .and_then(|raw| raw.wide())
        .map_err(vt_error("failed to read libghostty-vt cell width"))?
        == CellWide::Wide;
    let next_occupied = match cell_iter.next() {
        Some(next) => next
            .graphemes()
            .map_err(vt_error("failed to read libghostty-vt graphemes"))?
            .iter()
            .any(|character| !character.is_whitespace()),
        None => false,
    };
    Ok(Some(CursorCell {
        text: graphemes.into_iter().collect(),
        style,
        wide,
        next_occupied,
    }))
}

/// Which rows libghostty-vt marks as changed since the last frame.
fn dirty_rows(
    rows: &mut RowIterator<'static>,
    snapshot: &Snapshot<'static, '_>,
) -> Result<Vec<bool>> {
    let mut dirty = Vec::new();
    let mut row_iter = rows
        .update(snapshot)
        .map_err(vt_error("failed to iterate libghostty-vt rows"))?;
    while let Some(row) = row_iter.next() {
        dirty.push(
            row.dirty()
                .map_err(vt_error("failed to read libghostty-vt row dirty state"))?,
        );
    }
    Ok(dirty)
}

/// The marked rows plus `reach` rows on each side of them.
fn grow(rows: &[bool], reach: usize) -> Vec<bool> {
    (0..rows.len())
        .map(|row| {
            rows[row.saturating_sub(reach)..(row + reach + 1).min(rows.len())].contains(&true)
        })
        .collect()
}

/// Which pixel rows belong to the marked grid rows.
///
/// The first and last grid rows include the padding above and below the grid, where their glyphs
/// can overhang.
fn pixel_rows(rows: &[bool], request: &CaptureRequest, cell_height: u32) -> Vec<bool> {
    let last = rows.len().saturating_sub(1);
    (0..request.canvas.height)
        .map(|y| {
            let row = y.saturating_sub(request.text.padding) / cell_height;
            rows.get((row as usize).min(last)).copied().unwrap_or(false)
        })
        .collect()
}

fn vt_error(context: &'static str) -> impl Fn(libghostty_vt::Error) -> miette::Report {
    move |error| miette!("{context}: {error}")
}
