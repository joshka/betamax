//! Tightly packed RGBA target used by the software terminal renderer.

use cosmic_text::Color;
use libghostty_vt::color::Rgb as RgbColor;
use libghostty_vt::terminal::CursorStyle as CursorVisualStyle;

use crate::media::{Frame, PixelFormat};
use crate::{DiagnosticCode, Error, Result};

/// Number of bytes in one packed RGBA pixel.
const BYTES_PER_PIXEL: usize = 4;
/// Fully opaque alpha value.
const OPAQUE_ALPHA: u8 = 0xff;
/// Denominator for 8-bit alpha blending.
const ALPHA_DENOMINATOR: u16 = 255;
/// Approximate width of a terminal bar cursor as a fraction of one cell.
const BAR_CURSOR_WIDTH_FRACTION: u32 = 8;
/// Minimum bar cursor width in pixels.
const MIN_BAR_CURSOR_WIDTH: u32 = 1;
/// Underline cursor thickness in pixels.
const UNDERLINE_CURSOR_HEIGHT: u32 = 3;

/// Tightly packed RGBA render target for software rasterization.
///
/// The target is intentionally small and purpose-built: it supports opaque fills, glyph alpha
/// blending, and cursor drawing. Higher-level frame decoration uses a separate target in
/// `runner::canvas` so terminal rendering does not need to know about VHS-style chrome.
#[derive(Clone)]
pub(super) struct PixelTarget {
    /// Target width in pixels.
    width: u32,
    /// Target height in pixels.
    height: u32,
    /// Tightly packed RGBA8 pixels.
    pixels: Vec<u8>,
    /// When set, the pixel rows that drawing may change; the others keep their pixels.
    writable_rows: Option<Vec<bool>>,
    /// When set, the `(x0, y0, x1, y1)` rectangle that drawing may change.
    clip: Option<(u32, u32, u32, u32)>,
}

impl PixelTarget {
    /// Allocate an empty target, checking for size overflow.
    pub(super) fn new(width: u32, height: u32) -> Result<Self> {
        let len = usize::try_from(width)
            .ok()
            .and_then(|width| {
                usize::try_from(height)
                    .ok()
                    .and_then(|height| width.checked_mul(height))
            })
            .and_then(|pixels| pixels.checked_mul(BYTES_PER_PIXEL))
            .ok_or_else(|| Error::new(DiagnosticCode::OutputTooLarge, "frame is too large"))?;
        Ok(Self {
            width,
            height,
            pixels: vec![0; len],
            writable_rows: None,
            clip: None,
        })
    }

    /// Limit drawing to the pixel rows marked `true`, or lift the limit with `None`.
    pub(super) fn set_writable_rows(&mut self, rows: Option<Vec<bool>>) {
        self.writable_rows = rows;
    }

    /// Limit drawing to a rectangle inside the target, or lift the limit with `None`.
    pub(super) fn set_clip(&mut self, rect: Option<(u32, u32, u32, u32)>) {
        self.clip = rect;
    }

    /// Fill the entire target, or its writable rows, with an opaque color.
    pub(super) fn clear(&mut self, color: RgbColor) {
        self.fill_rect(0, 0, self.width, self.height, color);
    }

    /// Fill a rectangle after clipping it to the target bounds.
    pub(super) fn fill_rect(&mut self, x: u32, y: u32, width: u32, height: u32, color: RgbColor) {
        let Some((x0, y0, x1, y1)) = self.clipped_rect(x as i32, y as i32, width, height) else {
            return;
        };
        for yy in y0..y1 {
            if !self.is_writable(yy) {
                continue;
            }
            let (start, end) = (self.pixel_offset(x0, yy), self.pixel_offset(x1, yy));
            for pixel in self.pixels[start..end].as_chunks_mut::<BYTES_PER_PIXEL>().0 {
                *pixel = [color.r, color.g, color.b, OPAQUE_ALPHA];
            }
        }
    }

    /// Composite a tightly packed coverage mask, clipping only to the image, not its source cell.
    /// Signed origins preserve sprite overhang to the left or above the cell, including at edges.
    pub(super) fn blend_alpha(
        &mut self,
        origin: (i32, i32),
        size: (u32, u32),
        alpha: &[u8],
        color: Color,
    ) {
        let [r, g, b, opacity] = color.as_rgba();
        let (x, y) = origin;
        let (width, height) = size;
        let Some((x0, y0, x1, y1)) = self.clipped_rect(x, y, width, height) else {
            return;
        };
        for yy in y0..y1 {
            if !self.is_writable(yy) {
                continue;
            }
            for xx in x0..x1 {
                let offset = (yy as i32 - y) as usize * width as usize + (xx as i32 - x) as usize;
                let coverage = (u16::from(alpha[offset]) * u16::from(opacity) / 255) as u8;
                if coverage != 0 {
                    self.blend_pixel(xx, yy, r, g, b, coverage);
                }
            }
        }
    }

    /// Composite a tightly packed straight-alpha RGBA image, scaling its alpha by `opacity`.
    pub(super) fn blend_rgba_image(
        &mut self,
        origin: (i32, i32),
        size: (u32, u32),
        rgba: &[u8],
        opacity: u8,
    ) {
        let (x, y) = origin;
        let (width, height) = size;
        let Some((x0, y0, x1, y1)) = self.clipped_rect(x, y, width, height) else {
            return;
        };
        for yy in y0..y1 {
            if !self.is_writable(yy) {
                continue;
            }
            for xx in x0..x1 {
                let offset =
                    4 * ((yy as i32 - y) as usize * width as usize + (xx as i32 - x) as usize);
                let [r, g, b, a] = [
                    rgba[offset],
                    rgba[offset + 1],
                    rgba[offset + 2],
                    rgba[offset + 3],
                ];
                let coverage = (u16::from(a) * u16::from(opacity) / 255) as u8;
                if coverage != 0 {
                    self.blend_pixel(xx, yy, r, g, b, coverage);
                }
            }
        }
    }

    /// Target width in pixels.
    pub(super) fn width(&self) -> u32 {
        self.width
    }

    /// Target height in pixels.
    pub(super) fn height(&self) -> u32 {
        self.height
    }

    /// Alpha-blend one straight-alpha RGBA pixel; the caller guarantees it is in bounds.
    pub(super) fn blend_rgba(&mut self, x: u32, y: u32, [r, g, b, a]: [u8; 4]) {
        match a {
            0 => {}
            OPAQUE_ALPHA => self.set_pixel(x, y, r, g, b, OPAQUE_ALPHA),
            _ => self.blend_pixel(x, y, r, g, b, a),
        }
    }

    /// Draw a cursor over `columns` cells using libghostty-vt's visual style.
    ///
    /// Unknown cursor styles fall back to a filled block because that is the most visible failure
    /// mode for generated documentation and tests.
    pub(super) fn draw_cursor(
        &mut self,
        (x, y): (u32, u32),
        (cell_width, height): (u32, u32),
        columns: u32,
        color: RgbColor,
        style: CursorVisualStyle,
    ) {
        let width = cell_width * columns;
        match style {
            CursorVisualStyle::Bar => self.fill_rect(
                x,
                y,
                cell_width.max(MIN_BAR_CURSOR_WIDTH) / BAR_CURSOR_WIDTH_FRACTION + 1,
                height,
                color,
            ),
            CursorVisualStyle::Underline => self.fill_rect(
                x,
                y + height.saturating_sub(UNDERLINE_CURSOR_HEIGHT),
                width,
                UNDERLINE_CURSOR_HEIGHT,
                color,
            ),
            CursorVisualStyle::BlockHollow => {
                self.fill_rect(x, y, width, 1, color);
                self.fill_rect(x, y + height.saturating_sub(1), width, 1, color);
                self.fill_rect(x, y, 1, height, color);
                self.fill_rect(x + width.saturating_sub(1), y, 1, height, color);
            }
            _ => self.fill_rect(x, y, width, height, color),
        }
    }

    /// Convert the target into the shared media frame type.
    pub(super) fn into_frame(self) -> Frame {
        Frame {
            width: self.width,
            height: self.height,
            stride: self.width as usize * BYTES_PER_PIXEL,
            format: PixelFormat::Rgba8,
            pixels: self.pixels,
        }
    }

    /// Whether drawing may change this pixel row.
    fn is_writable(&self, y: u32) -> bool {
        self.writable_rows
            .as_ref()
            .is_none_or(|rows| rows.get(y as usize).copied().unwrap_or(true))
    }

    /// Return a clipped rectangle as `(x0, y0, x1, y1)`.
    fn clipped_rect(
        &self,
        x: i32,
        y: i32,
        width: u32,
        height: u32,
    ) -> Option<(u32, u32, u32, u32)> {
        let x0 = x.max(0) as u32;
        let y0 = y.max(0) as u32;
        let x1 = x.saturating_add(width as i32).clamp(0, self.width as i32) as u32;
        let y1 = y.saturating_add(height as i32).clamp(0, self.height as i32) as u32;
        let (x0, y0, x1, y1) = match self.clip {
            Some((left, top, right, bottom)) => {
                (x0.max(left), y0.max(top), x1.min(right), y1.min(bottom))
            }
            None => (x0, y0, x1, y1),
        };
        (x0 < x1 && y0 < y1).then_some((x0, y0, x1, y1))
    }

    /// Write one pixel without blending.
    fn set_pixel(&mut self, x: u32, y: u32, r: u8, g: u8, b: u8, a: u8) {
        let offset = self.pixel_offset(x, y);
        self.pixels[offset..offset + BYTES_PER_PIXEL].copy_from_slice(&[r, g, b, a]);
    }

    /// Alpha-blend one pixel over the existing target color.
    fn blend_pixel(&mut self, x: u32, y: u32, r: u8, g: u8, b: u8, a: u8) {
        let offset = self.pixel_offset(x, y);
        let alpha = u16::from(a);
        let inv_alpha = ALPHA_DENOMINATOR - alpha;
        self.pixels[offset] = ((u16::from(r) * alpha + u16::from(self.pixels[offset]) * inv_alpha)
            / ALPHA_DENOMINATOR) as u8;
        self.pixels[offset + 1] = ((u16::from(g) * alpha
            + u16::from(self.pixels[offset + 1]) * inv_alpha)
            / ALPHA_DENOMINATOR) as u8;
        self.pixels[offset + 2] = ((u16::from(b) * alpha
            + u16::from(self.pixels[offset + 2]) * inv_alpha)
            / ALPHA_DENOMINATOR) as u8;
        self.pixels[offset + 3] = OPAQUE_ALPHA;
    }

    /// Return the byte offset for a pixel.
    fn pixel_offset(&self, x: u32, y: u32) -> usize {
        ((y as usize * self.width as usize) + x as usize) * BYTES_PER_PIXEL
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alpha_mask_clips_signed_origins_without_shifting_source_pixels() {
        let mut target = PixelTarget::new(2, 2).unwrap();
        target.clear(RgbColor {
            r: 20,
            g: 40,
            b: 60,
        });
        // Only the lower-right 2×2 of this 3×3 mask intersects the image.
        target.blend_alpha(
            (-1, -1),
            (3, 3),
            &[9, 9, 9, 9, 0, 255, 9, 128, 64],
            Color::rgb(220, 140, 60),
        );
        assert_eq!(
            target.into_frame().pixels,
            [20, 40, 60, 255, 220, 140, 60, 255, 120, 90, 60, 255, 70, 65, 60, 255,]
        );
    }
}
