//! Ligatures: shaping neighboring cells together, from `Set Ligatures true`.
//!
//! A run is a stretch of cells that a font may join. Only cells whose glyphs the font changes are
//! drawn from here; every other cell is drawn alone, as it is with ligatures off.

use std::collections::HashMap;
use std::rc::Rc;

use cosmic_text::{Buffer, CacheKey, Command, Metrics, Placement, Shaping};
use libghostty_vt::style::Style;

use super::{draw_glyph, face_index, text_attrs, text_color, CellRenderer, PlacedGlyph, TextCell};
use crate::ghostty::target::PixelTarget;

/// Runs kept before the cache starts over, so text that keeps changing cannot grow it forever.
const MAX_CACHED_RUNS: usize = 4096;
/// How close to its cell's edge, as a fraction of the cell, ink must come to join the next cell.
const EDGE: f32 = 0.02;

/// The glyphs of each cell in a run, or `None` where the cell looks the same as it does alone.
///
/// A joined shape is usually one glyph in one of its cells, with the other cells left empty.
type Run = Vec<Option<Vec<JoinedGlyph>>>;

/// A glyph the font uses only next to certain other characters.
#[derive(Clone, Copy)]
struct JoinedGlyph {
    placed: PlacedGlyph,
    /// Horizontal scale that fits a shape reaching into other cells to those cells.
    ///
    /// Cells are not exactly as wide as the font's characters, so a shape drawn at its own width
    /// would end short of, or past, the cells it covers.
    stretch: Option<f32>,
}

/// Where a glyph sits and its coverage.
type GlyphImage = (Placement, Vec<u8>);

/// One cell of a cached run.
pub(super) struct JoinedCell {
    run: Rc<Run>,
    offset: usize,
}

/// Shaped runs and stretched glyph images for one capture session.
#[derive(Default)]
pub(super) struct LigatureCache {
    /// Runs by text, then by [`face_index`].
    runs: HashMap<String, [Option<Rc<Run>>; 4]>,
    /// Glyph images by glyph and horizontal scale.
    images: HashMap<(CacheKey, u32), Option<GlyphImage>>,
}

impl CellRenderer {
    /// Find the cells that ligatures change, keyed by their index in `cells`.
    ///
    /// The cell at `cursor` is never joined, so the characters being edited stay readable.
    pub(super) fn join_cells(
        &mut self,
        cells: &[TextCell],
        cursor: Option<(u32, u32)>,
    ) -> HashMap<usize, JoinedCell> {
        let mut joined = HashMap::new();
        let mut start = 0;
        while start < cells.len() {
            let mut end = start + 1;
            while end < cells.len() && joins(&cells[end - 1], &cells[end], self.cell_width, cursor)
            {
                end += 1;
            }
            if end - start > 1 {
                let run = self.run(&cells[start..end]);
                for offset in (0..run.len()).filter(|offset| run[*offset].is_some()) {
                    let run = Rc::clone(&run);
                    joined.insert(start + offset, JoinedCell { run, offset });
                }
            }
            start = end;
        }
        joined
    }

    /// Draw the glyphs a run gives one of its cells.
    pub(super) fn draw_joined(
        &mut self,
        target: &mut PixelTarget,
        joined: &JoinedCell,
        cell: &TextCell,
    ) {
        let (x, y) = cell.origin;
        let color = text_color(cell.color, cell.style);
        for glyph in joined.run[joined.offset].iter().flatten() {
            let Some(stretch) = glyph.stretch else {
                let fonts = (&mut self.font_system, &mut self.swash_cache);
                draw_glyph(target, fonts, glyph.placed, cell.origin, color);
                continue;
            };
            let PlacedGlyph {
                cache_key,
                x: glyph_x,
                y: glyph_y,
            } = glyph.placed;
            let image = self
                .ligatures
                .images
                .entry((cache_key, stretch.to_bits()))
                .or_insert_with(|| {
                    self.swash_cache
                        .get_outline_commands(&mut self.font_system, cache_key)
                        .map(|outline| stretched_image(outline, cache_key, stretch))
                });
            if let Some((placement, coverage)) = image {
                target.blend_alpha(
                    (
                        x as i32 + glyph_x + placement.left,
                        y as i32 + glyph_y - placement.top,
                    ),
                    (placement.width, placement.height),
                    coverage,
                    color,
                );
            }
        }
    }

    /// Shape neighboring cells together, or reuse the result from an earlier frame.
    fn run(&mut self, cells: &[TextCell]) -> Rc<Run> {
        let text: String = cells.iter().map(|cell| cell.text.as_str()).collect();
        let style = cells[0].style;
        let face = face_index(style);
        if let Some(Some(run)) = self.ligatures.runs.get(&text).map(|faces| &faces[face]) {
            return Rc::clone(run);
        }
        let run = Rc::new(self.shape_run(&text, style));
        if self.ligatures.runs.len() >= MAX_CACHED_RUNS {
            self.ligatures.runs.clear();
        }
        self.ligatures.runs.entry(text).or_default()[face] = Some(Rc::clone(&run));
        run
    }

    /// Shape a run and give each glyph to the cell its character came from.
    ///
    /// [`joins`] accepts only ASCII, so byte offsets in `text` are cell offsets in the run.
    fn shape_run(&mut self, text: &str, style: Style) -> Run {
        let metrics = Metrics::new(self.settings.font_size, self.cell_height as f32);
        let mut buffer = Buffer::new(&mut self.font_system, metrics);
        buffer.set_size(None, Some(self.cell_height as f32));
        buffer.set_text(
            text,
            &text_attrs(self.family.as_deref(), style),
            Shaping::Advanced,
            None,
        );
        buffer.shape_until_scroll(&mut self.font_system, false);
        let mut cells = vec![Vec::new(); text.len()];
        for line in buffer.layout_runs() {
            for glyph in line.glyphs {
                let physical = glyph.physical((-glyph.x, line.line_y), 1.0);
                let placed = PlacedGlyph {
                    cache_key: physical.cache_key,
                    x: physical.x,
                    y: physical.y,
                };
                let columns = (glyph.end - glyph.start) as f32;
                let stretch = self
                    .reaches_edge(placed.cache_key, glyph.w / columns)
                    .then_some(self.cell_width as f32 * columns / glyph.w);
                cells[glyph.start].push(JoinedGlyph { placed, stretch });
            }
        }
        cells
            .into_iter()
            .enumerate()
            .map(|(index, glyphs)| {
                let alone = self.shape(&text[index..=index], style, false);
                let ids = |key: CacheKey| (key.font_id, key.glyph_id);
                let changed = !glyphs
                    .iter()
                    .map(|glyph| ids(glyph.placed.cache_key))
                    .eq(alone.iter().map(|glyph| ids(glyph.cache_key)));
                changed.then_some(glyphs)
            })
            .collect()
    }

    /// Whether a glyph's ink reaches the edges of its cell, so it is drawn to meet other cells.
    ///
    /// Other contextual glyphs, such as a raised `*`, stand alone and keep their shape.
    fn reaches_edge(&mut self, cache_key: CacheKey, advance: f32) -> bool {
        self.swash_cache
            .get_outline_commands(&mut self.font_system, cache_key)
            .unwrap_or_default()
            .iter()
            .filter_map(|command| match command {
                Command::MoveTo(to)
                | Command::LineTo(to)
                | Command::QuadTo(_, to)
                | Command::CurveTo(_, _, to) => Some(to.x),
                Command::Close => None,
            })
            .any(|x| x < advance * EDGE || x > advance * (1.0 - EDGE))
    }
}

/// Rasterize a glyph at a different width, with the rasterizer that draws the other glyphs.
fn stretched_image(outline: &[Command], cache_key: CacheKey, stretch: f32) -> GlyphImage {
    let offset = zeno::Vector::new(cache_key.x_bin.as_float(), cache_key.y_bin.as_float());
    let (coverage, placement) = zeno::Mask::new(outline)
        .origin(zeno::Origin::BottomLeft)
        .transform(Some(zeno::Transform::scale(stretch, 1.0)))
        .offset(offset)
        .render_offset(offset)
        // zeno places a bottom-left mask as if it had no height unless its size is already known.
        .inspect(|_, _, _| {})
        .render();
    (placement, coverage)
}

/// Whether `right` continues the run that `left` is in.
///
/// Only ASCII joins. Coding ligatures are made of it, and it leaves out text whose shape or order
/// a fixed grid cannot follow, such as Arabic.
fn joins(left: &TextCell, right: &TextCell, cell_width: u32, cursor: Option<(u32, u32)>) -> bool {
    let joinable = |cell: &TextCell| {
        cell.text.len() == 1
            && cell.text.as_bytes()[0].is_ascii_graphic()
            && cursor != Some(cell.origin)
    };
    // Ligatures from proportional text look wrong in a grid. Ghostty leaves out the same ones.
    let prose = matches!(
        (left.text.as_str(), right.text.as_str()),
        ("f", "i" | "l") | ("s", "t")
    );
    // One shape has one color and one face. Backgrounds and lines are drawn per cell.
    joinable(left)
        && joinable(right)
        && !prose
        && right.origin == (left.origin.0 + cell_width, left.origin.1)
        && left.color == right.color
        && left.style.faint == right.style.faint
        && face_index(left.style) == face_index(right.style)
}
