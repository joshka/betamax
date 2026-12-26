//! Adapter for the published Ghostty-derived sprite rasterizer.
//!
//! `qwertty-term-sprite` owns character coverage and geometry: box drawing (including rounded,
//! double, dashed and diagonal strokes), blocks/shades/quadrants, Braille, and selected geometric,
//! Powerline, branch and legacy-computing symbols. Its dispatch table is authoritative; we do not
//! duplicate ranges or rounding rules here. Ordinary text and multi-codepoint graphemes retain
//! cosmic-text shaping. Sprite strokes come from the codepoint, not bold/italic font styles.
//! It also draws underlines, overline and strikethrough, at line positions this module chooses.
//! Cursors remain in Betamax's existing rendering path.

use std::collections::HashMap;

use cosmic_text::Color;
pub(super) use qwertty_term_sprite::Sprite as Decoration;
use qwertty_term_sprite::{Glyph, Metrics};

use super::target::PixelTarget;

/// Session-local, color-independent sprite cache. Metrics never change during a capture session,
/// so the codepoint alone identifies a bitmap; foreground changes reuse the same alpha coverage.
/// Only supported codepoints enter the cache, bounding it to the dependency's finite repertoire.
/// Decorations use the dependency's pseudo-codepoints, which lie above every Unicode character.
pub(super) struct SpriteRenderer {
    metrics: Metrics,
    glyphs: HashMap<u32, Glyph>,
}

impl SpriteRenderer {
    pub(super) fn new(cell_width: u32, cell_height: u32, font_size: f32) -> Self {
        // Decoration lines follow the font size. They stay inside the cell even when a caller
        // requests a very small line height.
        let thickness = (font_size / 14.0).round().max(1.0) as u32;
        let thickness = thickness.min(cell_height);
        let lowest = cell_height.saturating_sub(thickness);
        Self {
            // These are the exact integer dimensions used for backgrounds, rows and columns,
            // including configured letter/line spacing. We have no measured font metrics, so box
            // drawing uses the crate's documented thickness heuristic (height / 12, minimum one
            // pixel). Fraction rounding, curve antialiasing and junction alignment belong to the
            // crate.
            metrics: Metrics {
                underline_position: (cell_height * 9 / 10).min(lowest),
                underline_thickness: thickness,
                strikethrough_position: (cell_height / 2).min(lowest),
                strikethrough_thickness: thickness,
                overline_position: 0,
                overline_thickness: thickness,
                ..Metrics::simple(cell_width, cell_height)
            },
            glyphs: HashMap::new(),
        }
    }

    /// Draw one cell's part of a line. Curly and double underlines may reach into the next row.
    pub(super) fn draw_decoration(
        &mut self,
        target: &mut PixelTarget,
        decoration: Decoration,
        origin: (u32, u32),
        color: Color,
    ) {
        // The crate subtracts both lines' thickness from the height, which underflows in a cell
        // too short to hold them.
        let too_short = self.metrics.cell_height < 2 * self.metrics.underline_thickness;
        let decoration = match decoration {
            Decoration::UnderlineDouble if too_short => Decoration::Underline,
            other => other,
        };
        self.draw_codepoint(target, decoration.codepoint(), origin, color);
    }

    /// Return true when this grapheme was handled, including intentionally blank sprites.
    /// Unsupported characters and combining sequences return false without painting anything.
    pub(super) fn draw(
        &mut self,
        target: &mut PixelTarget,
        text: &str,
        origin: (u32, u32),
        color: Color,
    ) -> bool {
        let mut characters = text.chars();
        let Some(character) = characters.next() else {
            return false;
        };
        if characters.next().is_some() || !qwertty_term_sprite::has_codepoint(character as u32) {
            return false;
        }
        self.draw_codepoint(target, character as u32, origin, color);
        true
    }

    /// Draw a codepoint that the crate supports.
    fn draw_codepoint(
        &mut self,
        target: &mut PixelTarget,
        codepoint: u32,
        origin: (u32, u32),
        color: Color,
    ) {
        let glyph = self.glyphs.entry(codepoint).or_insert_with(|| {
            qwertty_term_sprite::render(codepoint, &self.metrics)
                .expect("supported sprite codepoint")
        });

        // Verified against 0.5.0's Canvas::into_glyph, rather than Glyph's ambiguous baseline docs:
        // region_height = cell_height + 2*padding_y - clip_top - clip_bottom
        // offset_y = region_height + clip_bottom - padding_y
        // Therefore cell_height - offset_y = clip_top - padding_y (bitmap top relative to cell).
        // No text baseline adjustment is needed. Negative origins are valid for overhang, and
        // trimming is already reflected in the offsets; do not center or stretch the bitmap.
        let x = origin.0 as i32 + glyph.offset_x;
        let y = origin.1 as i32 + self.metrics.cell_height as i32 - glyph.offset_y;
        target.blend_alpha((x, y), (glyph.width, glyph.height), &glyph.alpha, color);
    }
}

#[cfg(test)]
mod tests {
    use libghostty_vt::color::Rgb as RgbColor;

    use super::*;

    const WHITE: Color = Color::rgb(255, 255, 255);
    const BLACK: RgbColor = RgbColor { r: 0, g: 0, b: 0 };

    #[test]
    fn blocks_use_cell_bottom_offsets_not_text_baseline() {
        for (width, height) in [(12, 24), (13, 25), (12, 25), (13, 24)] {
            for character in ["█", "▀", "▄"] {
                let mut renderer = SpriteRenderer::new(width, height, 20.0);
                // A deliberately implausible baseline makes an accidental baseline adjustment fail.
                renderer.metrics.cell_baseline = 1;
                let mut target = PixelTarget::new(width + 8, height + 8).unwrap();
                target.clear(BLACK);
                assert!(renderer.draw(&mut target, character, (4, 4), WHITE));
                let frame = target.into_frame();
                let half = height.div_ceil(2);
                for y in 0..frame.height {
                    for x in 0..frame.width {
                        let inside_x = (4..4 + width).contains(&x);
                        let inside_y = match character {
                            "▀" => (4..4 + half).contains(&y),
                            "▄" => (4 + height - half..4 + height).contains(&y),
                            _ => (4..4 + height).contains(&y),
                        };
                        let expected = if inside_x && inside_y { 255 } else { 0 };
                        assert_eq!(
                            frame.pixels[((y * frame.width + x) * 4) as usize],
                            expected,
                            "{character} at ({x}, {y}) in {width}×{height}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn cached_coverage_is_recolored_and_blank_sprites_are_handled() {
        let mut renderer = SpriteRenderer::new(12, 24, 20.0);
        let mut target = PixelTarget::new(24, 24).unwrap();
        target.clear(BLACK);
        assert!(renderer.draw(&mut target, "▒", (0, 0), WHITE));
        assert!(renderer.draw(&mut target, "▒", (12, 0), Color::rgb(0, 255, 0)));
        assert_eq!(renderer.glyphs.len(), 1);
        let frame = target.into_frame();
        assert_eq!(&frame.pixels[0..4], &[128, 128, 128, 255]);
        assert_eq!(&frame.pixels[48..52], &[0, 128, 0, 255]);
        let mut target = PixelTarget::new(12, 24).unwrap();
        target.clear(BLACK);
        assert!(renderer.draw(&mut target, "⠀", (0, 0), WHITE));
        for text in ["A", "界", "─\u{301}", "\u{e0c0}", ""] {
            assert!(!renderer.draw(&mut target, text, (0, 0), WHITE));
        }
        assert!(target
            .into_frame()
            .pixels
            .as_chunks::<4>()
            .0
            .iter()
            .all(|p| *p == [0, 0, 0, 255]));
    }
}
