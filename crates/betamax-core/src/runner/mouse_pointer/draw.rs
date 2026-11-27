//! Arrow, click-marker, and chevron drawing in final-output pixels.
//!
//! Shapes are signed distance functions, so they stay smooth at any size and between pixels.

use std::time::Duration;

use libghostty_vt::color::Rgb as RgbColor;

use super::{CellPoint, PointerFrame, PointerStyle, Scroll, CLICK_FADE, SCROLL_FADE};
use crate::ghostty::TextSettings;
use crate::runner::canvas::{rgb, Canvas};
use crate::runner::caption::CaptionRenderer;
use crate::runner::keyboard_overlay::{chip_size, draw_chip};
use crate::tape::ScrollDirection;

type Point = (f32, f32);

/// Fill of the arrow, and the dark edge that separates markers from light themes.
const DARK: RgbColor = rgb(0x11, 0x11, 0x11);
const WHITE: RgbColor = rgb(0xff, 0xff, 0xff);

/// Arrow outline with its tip at the origin, in units of 1/18 of its height.
const ARROW: [Point; 7] = [
    (0.0, 0.0),
    (0.0, 16.0),
    (3.7, 12.6),
    (6.2, 18.2),
    (8.7, 17.1),
    (6.3, 11.7),
    (11.3, 11.7),
];
const ARROW_UNITS: f32 = 18.0;

// Sizes below are multiples of the cell height.
const ARROW_HEIGHT: f32 = 1.2;
const RING_RADIUS: f32 = 0.55;
const RING_GROWTH: f32 = 0.75;
const RING_WIDTH: f32 = 0.12;
const DISC_RADIUS: f32 = 0.85;

/// Draw the pointer and its marks over a decorated frame.
///
/// `origin` is the top-left pixel of cell `(0, 0)`. The arrow's tip is at the cell's center, where
/// pixel-based mouse reports also land. Marks may extend past the terminal and are clipped only by
/// the image.
pub(in crate::runner) fn draw_pointer(
    canvas: &mut Canvas,
    pointer: &PointerFrame,
    origin: (u32, u32),
    text: &TextSettings,
    renderer: &mut CaptionRenderer,
) {
    let cell = text.cell_height() as f32;
    let pixel = |at: CellPoint| {
        (
            origin.0 as f32 + (at.0 + 0.5) * text.cell_width() as f32,
            origin.1 as f32 + (at.1 + 0.5) * cell,
        )
    };
    let tip = pixel(pointer.at);
    let marker = Marker {
        style: pointer.settings.style,
        color: pointer.settings.color,
        cell,
    };
    for fade in &pointer.fades {
        marker.draw(canvas, pixel(fade.at), progress(fade.age, CLICK_FADE));
    }
    if pointer.pressed {
        marker.draw(canvas, tip, 0.0);
    }
    if let Some(scroll) = pointer.scroll {
        draw_chevrons(canvas, tip, cell, scroll, marker.color);
    }
    draw_arrow(canvas, tip, cell * ARROW_HEIGHT / ARROW_UNITS);
    if let Some(label) = &pointer.label {
        draw_label(canvas, tip, cell, label, text, renderer);
    }
}

fn progress(age: Duration, length: Duration) -> f32 {
    (age.as_secs_f32() / length.as_secs_f32()).min(1.0)
}

/// The mark for a pressed or just-released button.
struct Marker {
    style: PointerStyle,
    color: RgbColor,
    cell: f32,
}

impl Marker {
    /// Draw the mark `faded` of the way from pressed (0) to gone (1).
    fn draw(&self, canvas: &mut Canvas, at: Point, faded: f32) {
        let strength = 1.0 - faded;
        match self.style {
            PointerStyle::Off => {}
            PointerStyle::Disc => {
                disc(
                    canvas,
                    at,
                    self.cell * DISC_RADIUS,
                    self.color,
                    0.55 * strength,
                );
            }
            PointerStyle::Ring => {
                // Ease out, so the ring reads as a quick pulse.
                let radius = self.cell * (RING_RADIUS + RING_GROWTH * (1.0 - strength * strength));
                let width = (self.cell * RING_WIDTH).max(2.0);
                disc(canvas, at, radius, self.color, 0.45 * strength);
                ring(canvas, at, radius, width + 2.5, DARK, 0.7 * strength);
                ring(canvas, at, radius, width, self.color, strength);
            }
        }
    }
}

fn disc(canvas: &mut Canvas, at: Point, radius: f32, color: RgbColor, alpha: f32) {
    fill(canvas, at, radius, color, alpha, |p| {
        (p.0 - at.0).hypot(p.1 - at.1) - radius
    });
}

fn ring(canvas: &mut Canvas, at: Point, radius: f32, width: f32, color: RgbColor, alpha: f32) {
    fill(canvas, at, radius + width, color, alpha, |p| {
        ((p.0 - at.0).hypot(p.1 - at.1) - radius).abs() - width / 2.0
    });
}

/// Draw the arrow: a soft shadow, a white edge, and a dark fill that shows on any theme.
fn draw_arrow(canvas: &mut Canvas, tip: Point, scale: f32) {
    let outline = ARROW.map(|(x, y)| (tip.0 + x * scale, tip.1 + y * scale));
    let edge = (1.3 * scale).max(1.25);
    let reach = ARROW_UNITS * scale * 1.1 + edge + 5.0;
    for (spread, alpha) in [(3.0, 0.10), (2.0, 0.14), (1.0, 0.18)] {
        fill(canvas, tip, reach, DARK, alpha, |p| {
            polygon_distance(&outline, (p.0, p.1 - 1.0)) - edge - spread
        });
    }
    fill(canvas, tip, reach, WHITE, 1.0, |p| {
        polygon_distance(&outline, p) - edge
    });
    fill(canvas, tip, reach, DARK, 1.0, |p| {
        polygon_distance(&outline, p)
    });
}

/// Draw two chevrons beside the arrow, drifting the way the wheel turned as they fade.
fn draw_chevrons(canvas: &mut Canvas, tip: Point, cell: f32, scroll: Scroll, color: RgbColor) {
    let ((dx, dy), start) = match scroll.direction {
        ScrollDirection::Up => ((0.0, -1.0), (0.35, -0.45)),
        ScrollDirection::Down => ((0.0, 1.0), (0.35, 1.85)),
        ScrollDirection::Left => ((-1.0, 0.0), (-0.45, 0.6)),
        ScrollDirection::Right => ((1.0, 0.0), (1.4, 0.6)),
    };
    let faded = progress(scroll.age, SCROLL_FADE);
    let alpha = 1.0 - faded * faded;
    let arm = cell * 0.32;
    let width = (cell * 0.05).max(1.0);
    for step in [0.0, 0.5] {
        let along = step + 0.25 * faded;
        let point = (
            tip.0 + (start.0 + dx * along) * cell,
            tip.1 + (start.1 + dy * along) * cell,
        );
        let back = (point.0 - dx * arm, point.1 - dy * arm);
        let ends = [
            (back.0 + dy * arm, back.1 + dx * arm),
            (back.0 - dy * arm, back.1 - dx * arm),
        ];
        let distance =
            |p| segment_distance(ends[0], point, p).min(segment_distance(ends[1], point, p));
        fill(canvas, point, cell, DARK, 0.8 * alpha, |p| {
            distance(p) - width - 1.25
        });
        fill(canvas, point, cell, color, alpha, |p| distance(p) - width);
    }
}

/// Draw a label above and right of the arrow, clear of a menu that opens below it.
///
/// Without room above, it goes beside the arrow instead.
fn draw_label(
    canvas: &mut Canvas,
    tip: Point,
    cell: f32,
    label: &str,
    text: &TextSettings,
    renderer: &mut CaptionRenderer,
) {
    let (width, height) = chip_size(label, canvas.width);
    let room_right = canvas.width.saturating_sub(width) as f32;
    let above = tip.1 - cell * 0.7 - height as f32;
    let (x, y) = if above >= 1.0 {
        ((tip.0 + cell * 0.6).min(room_right), above)
    } else if tip.0 + cell * 1.1 <= room_right {
        (tip.0 + cell * 1.1, tip.1)
    } else {
        (tip.0 - cell * 0.8 - width as f32, tip.1)
    };
    let position = (x.max(0.0) as u32, y.max(0.0) as u32);
    draw_chip(canvas, label, position, width, Some(DARK), text, renderer);
}

/// Blend a shape given its signed distance, negative inside, with a one-pixel soft edge.
///
/// Only pixels within `reach` of `center` are visited.
fn fill(
    canvas: &mut Canvas,
    center: Point,
    reach: f32,
    color: RgbColor,
    alpha: f32,
    distance: impl Fn(Point) -> f32,
) {
    let span = |middle: f32, limit: u32| {
        let low = (middle - reach - 1.0).floor().max(0.0) as u32;
        let high = (middle + reach + 1.0).ceil().max(0.0) as u32;
        low..high.min(limit)
    };
    for y in span(center.1, canvas.height) {
        for x in span(center.0, canvas.width) {
            let coverage = (0.5 - distance((x as f32 + 0.5, y as f32 + 0.5))).clamp(0.0, 1.0);
            let alpha = (coverage * alpha * 255.0).round() as u8;
            canvas.blend_pixel(x, y, color.r, color.g, color.b, alpha);
        }
    }
}

fn segment_distance(a: Point, b: Point, p: Point) -> f32 {
    let (ex, ey) = (b.0 - a.0, b.1 - a.1);
    let (wx, wy) = (p.0 - a.0, p.1 - a.1);
    let along = ((wx * ex + wy * ey) / (ex * ex + ey * ey)).clamp(0.0, 1.0);
    (wx - ex * along).hypot(wy - ey * along)
}

/// Signed distance to a closed polygon, by the even-odd rule.
fn polygon_distance(points: &[Point], p: Point) -> f32 {
    let mut distance = f32::MAX;
    let mut inside = false;
    for (index, &a) in points.iter().enumerate() {
        let b = points[(index + 1) % points.len()];
        distance = distance.min(segment_distance(a, b, p));
        if (a.1 > p.1) != (b.1 > p.1) && p.0 < (b.0 - a.0) * (p.1 - a.1) / (b.1 - a.1) + a.0 {
            inside = !inside;
        }
    }
    if inside {
        -distance
    } else {
        distance
    }
}
