//! Compositing of terminal inline images into rendered frames.
//!
//! libghostty-vt parses kitty graphics commands and owns image storage, placement state, scrolling,
//! and deletion. Its render state resolves where each placement lands, including relative
//! placements and the image slices unicode placeholder cells show (see [`placeholder`]). This
//! module reads that list at capture time and draws it onto the software render target.
//!
//! Sixel and iTerm2 images reach this module as kitty virtual placements; see
//! `inline_image`.

pub(super) mod placeholder;

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::OnceLock;

use image::imageops::{self, FilterType};
use image::RgbaImage;
use libghostty_vt::alloc::{Allocator, Bytes};
use libghostty_vt::kitty::graphics::{Image, ImageFormat};
use libghostty_vt::render::{ImageIterator, ImageLayer, ImageProtocol, Snapshot};
use libghostty_vt::sys::{DecodePng, DecodedImage, PNG_DECODER};
use libghostty_vt::Terminal;

use super::target::PixelTarget;
use crate::Result;

/// Kitty image storage limit per screen.
///
/// Ghostty's own default is 320 MB. Recordings are short-lived, so the same budget is generous
/// without letting a runaway program exhaust memory.
pub(super) const STORAGE_LIMIT_BYTES: u64 = 320 * 1024 * 1024;

/// Install the PNG decoder libghostty-vt uses for kitty `f=100` transmissions.
///
/// The decoder is process-global, and libghostty-vt accepts it only before its first call of any
/// kind. The first session open installs it before creating its terminal; later opens reuse that
/// outcome. If something else reached libghostty-vt first, PNG images are rejected and this logs
/// why rather than failing the recording.
pub(super) fn install_png_decoder() {
    static INSTALLED: OnceLock<()> = OnceLock::new();
    INSTALLED.get_or_init(|| {
        if let Err(error) = PNG_DECODER.install(&ImagePngDecoder) {
            tracing::warn!(%error, "kitty PNG images are unsupported: decoder install failed");
        }
    });
}

/// Decodes PNG payloads with the `image` crate into RGBA8.
struct ImagePngDecoder;

impl DecodePng for ImagePngDecoder {
    fn decode_png<'alloc>(
        &self,
        alloc: &'alloc Allocator<'_>,
        data: &[u8],
    ) -> Option<DecodedImage<'alloc>> {
        let decoded = image::load_from_memory_with_format(data, image::ImageFormat::Png)
            .inspect_err(|error| tracing::debug!(%error, "kitty PNG decode failed"))
            .ok()?
            .to_rgba8();
        let mut bytes = Bytes::new_zeroed_in(alloc, decoded.as_raw().len()).ok()?;
        bytes.copy_from_slice(decoded.as_raw());
        Some(DecodedImage {
            width: decoded.width(),
            height: decoded.height(),
            data: bytes,
        })
    }
}

/// Where the terminal grid sits on the render target, in pixels.
#[derive(Debug, Clone, Copy)]
pub(super) struct GridGeometry {
    /// Left and top padding before the first cell.
    pub(super) padding: u32,
    /// Cell width.
    pub(super) cell_width: u32,
    /// Cell height.
    pub(super) cell_height: u32,
    /// Visible grid columns.
    pub(super) columns: u32,
    /// Visible grid rows.
    pub(super) rows: u32,
}

impl GridGeometry {
    /// Pixel rectangle covered by the grid, used to clip images that extend past the viewport.
    fn clip(&self) -> ClipRect {
        let left = self.padding as i64;
        let top = self.padding as i64;
        ClipRect {
            left,
            top,
            right: left + i64::from(self.columns) * i64::from(self.cell_width),
            bottom: top + i64::from(self.rows) * i64::from(self.cell_height),
        }
    }
}

/// Inclusive-exclusive clip rectangle in target pixels.
#[derive(Debug, Clone, Copy)]
struct ClipRect {
    left: i64,
    top: i64,
    right: i64,
    bottom: i64,
}

/// Placements resolved to target pixels and split by the layer they draw on.
#[derive(Default)]
pub(super) struct PlacementLayers {
    /// Placements under the text: drawn after cell backgrounds, before glyphs.
    below_text: Vec<Placement>,
    /// Placements over the text.
    above_text: Vec<Placement>,
    /// Scaled images ready to blend, keyed like the cache.
    images: HashMap<ScaleKey, Rc<RgbaImage>>,
}

/// One placement resolved to target pixels.
struct Placement {
    x: i64,
    y: i64,
    z: i32,
    key: ScaleKey,
}

/// Identifies one scaled rendering of an image source rectangle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct ScaleKey {
    image_id: u32,
    generation: u64,
    source: (u32, u32, u32, u32),
    width: u32,
    height: u32,
}

/// Scales kitty images for compositing and caches the results across frames.
///
/// Images are immutable for a given generation, so a scaled copy stays valid until the program
/// retransmits the image or the placement size changes. Entries unused in a frame are dropped.
pub(super) struct ImageCompositor {
    /// Reused across frames; refilled from each render state snapshot.
    iterator: ImageIterator<'static>,
    cache: HashMap<ScaleKey, Rc<RgbaImage>>,
}

impl ImageCompositor {
    pub(super) fn new() -> Result<Self> {
        Ok(Self {
            iterator: ImageIterator::new()
                .map_err(vt_error("failed to create libghostty-vt image iterator"))?,
            cache: HashMap::new(),
        })
    }

    /// Whether the program has sent any kitty image this session.
    ///
    /// Images are not cells, so row dirty flags do not cover them; frames redraw in full once
    /// any image exists.
    pub(super) fn in_use(terminal: &Terminal<'_>) -> Result<bool> {
        let storage = terminal
            .kitty_graphics()
            .map_err(vt_error("failed to read kitty graphics storage"))?;
        Ok(storage
            .generation()
            .map_err(vt_error("failed to read kitty graphics generation"))?
            != 0)
    }

    /// Resolve the placements the render state captured against the grid.
    ///
    /// libghostty-vt lists every placement with something to draw: fixed placements at their
    /// cell, relative placements through their parent chain, and each row of unicode placeholder
    /// cells as its own slice of a virtual placement. Pixel data comes from the terminal's kitty
    /// storage, which the snapshot was taken from.
    pub(super) fn prepare(
        &mut self,
        terminal: &Terminal<'_>,
        snapshot: &Snapshot<'static, '_>,
        geometry: GridGeometry,
    ) -> Result<PlacementLayers> {
        let mut layers = PlacementLayers::default();
        let storage = terminal
            .kitty_graphics()
            .map_err(vt_error("failed to read kitty graphics storage"))?;

        let mut placements = self
            .iterator
            .update(snapshot)
            .map_err(vt_error("failed to iterate libghostty-vt images"))?;
        while let Some(placement) = placements.next() {
            if !matches!(placement.protocol(), Ok(ImageProtocol::Kitty)) {
                continue;
            }
            let image_id = placement
                .image_id()
                .map_err(vt_error("failed to read placement image id"))?;
            let Some(image) = storage.image(image_id) else {
                continue;
            };
            let width = placement
                .pixel_width()
                .map_err(vt_error("failed to read placement width"))?;
            let height = placement
                .pixel_height()
                .map_err(vt_error("failed to read placement height"))?;
            if width == 0 || height == 0 {
                continue;
            }
            let key = ScaleKey {
                image_id,
                generation: placement
                    .image_generation()
                    .map_err(vt_error("failed to read kitty image generation"))?,
                source: (
                    placement
                        .source_x()
                        .map_err(vt_error("failed to read placement source"))?,
                    placement
                        .source_y()
                        .map_err(vt_error("failed to read placement source"))?,
                    placement
                        .source_width()
                        .map_err(vt_error("failed to read placement source"))?,
                    placement
                        .source_height()
                        .map_err(vt_error("failed to read placement source"))?,
                ),
                width,
                height,
            };
            Self::ensure_scaled(&mut self.cache, &mut layers, key, &image)?;
            let column = placement
                .viewport_col()
                .map_err(vt_error("failed to read placement column"))?;
            let row = placement
                .viewport_row()
                .map_err(vt_error("failed to read placement row"))?;
            let offset_x = placement
                .cell_offset_x()
                .map_err(vt_error("failed to read placement offset"))?;
            let offset_y = placement
                .cell_offset_y()
                .map_err(vt_error("failed to read placement offset"))?;
            let resolved = Placement {
                x: i64::from(geometry.padding)
                    + i64::from(column) * i64::from(geometry.cell_width)
                    + i64::from(offset_x),
                y: i64::from(geometry.padding)
                    + i64::from(row) * i64::from(geometry.cell_height)
                    + i64::from(offset_y),
                z: placement
                    .z()
                    .map_err(vt_error("failed to read placement z-index"))?,
                key,
            };
            // Betamax paints cell backgrounds and images onto one target, so images below the
            // backgrounds draw with those below the text, as they did before libghostty-vt
            // reported layers.
            match placement
                .layer()
                .map_err(vt_error("failed to read placement layer"))?
            {
                ImageLayer::BelowBackground | ImageLayer::BelowText => {
                    layers.below_text.push(resolved);
                }
                ImageLayer::AboveText => layers.above_text.push(resolved),
            }
        }
        // The list is unordered; draw lower z-indices first within each layer.
        layers.below_text.sort_by_key(|placement| placement.z);
        layers.above_text.sort_by_key(|placement| placement.z);

        // Keep only what this frame uses; scrolled-away images release their scaled copies.
        self.cache.retain(|key, _| layers.images.contains_key(key));
        Ok(layers)
    }

    /// Insert the scaled image for `key` into this frame's set, reusing the cache when possible.
    fn ensure_scaled(
        cache: &mut HashMap<ScaleKey, Rc<RgbaImage>>,
        layers: &mut PlacementLayers,
        key: ScaleKey,
        image: &Image<'_>,
    ) -> Result<()> {
        if layers.images.contains_key(&key) {
            return Ok(());
        }
        let scaled = match cache.get(&key) {
            Some(scaled) => Rc::clone(scaled),
            None => {
                let Some(rgba) = image_rgba(image)? else {
                    return Ok(());
                };
                let (x, y, width, height) = key.source;
                let source = imageops::crop_imm(&rgba, x, y, width, height).to_image();
                let scaled = if (source.width(), source.height()) == (key.width, key.height) {
                    source
                } else {
                    imageops::resize(&source, key.width, key.height, FilterType::Triangle)
                };
                let scaled = Rc::new(scaled);
                cache.insert(key, Rc::clone(&scaled));
                scaled
            }
        };
        layers.images.insert(key, scaled);
        Ok(())
    }
}

impl PlacementLayers {
    /// Draw placements that sit between cell backgrounds and text.
    pub(super) fn draw_below_text(&self, target: &mut PixelTarget, geometry: GridGeometry) {
        self.draw(&self.below_text, target, geometry);
    }

    /// Draw placements over the text.
    pub(super) fn draw_above_text(&self, target: &mut PixelTarget, geometry: GridGeometry) {
        self.draw(&self.above_text, target, geometry);
    }

    fn draw(&self, placements: &[Placement], target: &mut PixelTarget, geometry: GridGeometry) {
        let clip = geometry.clip();
        for placement in placements {
            if let Some(image) = self.images.get(&placement.key) {
                blend_image(target, image, placement.x, placement.y, clip);
            }
        }
    }
}

/// Convert stored kitty image data to RGBA8.
///
/// libghostty-vt decodes PNG and inflates zlib payloads when an image is stored, so stored data is
/// normally raw pixels. Anything else is logged and skipped rather than failing the capture.
fn image_rgba(image: &Image<'_>) -> Result<Option<RgbaImage>> {
    let width = image
        .width()
        .map_err(vt_error("failed to read kitty image width"))?;
    let height = image
        .height()
        .map_err(vt_error("failed to read kitty image height"))?;
    let format = image
        .format()
        .map_err(vt_error("failed to read kitty image format"))?;
    let data = image
        .data()
        .map_err(vt_error("failed to read kitty image data"))?;
    let Some(data) = data else {
        return Ok(None);
    };
    let pixels = width as usize * height as usize;
    let rgba: Option<Vec<u8>> = match format {
        ImageFormat::Rgba => (data.len() >= pixels * 4).then(|| data[..pixels * 4].to_vec()),
        ImageFormat::Rgb => (data.len() >= pixels * 3).then(|| {
            data[..pixels * 3]
                .as_chunks::<3>()
                .0
                .iter()
                .flat_map(|&[r, g, b]| [r, g, b, 0xff])
                .collect()
        }),
        ImageFormat::GrayAlpha => (data.len() >= pixels * 2).then(|| {
            data[..pixels * 2]
                .as_chunks::<2>()
                .0
                .iter()
                .flat_map(|&[gray, alpha]| [gray, gray, gray, alpha])
                .collect()
        }),
        ImageFormat::Gray => (data.len() >= pixels).then(|| {
            data[..pixels]
                .iter()
                .flat_map(|&gray| [gray, gray, gray, 0xff])
                .collect()
        }),
        ImageFormat::Png => {
            return Ok(
                image::load_from_memory_with_format(data, image::ImageFormat::Png)
                    .inspect_err(|error| tracing::debug!(%error, "stored kitty PNG decode failed"))
                    .ok()
                    .map(|decoded| decoded.to_rgba8()),
            );
        }
        _ => None,
    };
    let Some(rgba) = rgba else {
        tracing::debug!(
            ?format,
            width,
            height,
            bytes = data.len(),
            "skipping kitty image"
        );
        return Ok(None);
    };
    Ok(RgbaImage::from_raw(width, height, rgba))
}

/// Alpha-blend `image` with its top-left corner at `(x, y)`, limited to `clip`.
fn blend_image(target: &mut PixelTarget, image: &RgbaImage, x: i64, y: i64, clip: ClipRect) {
    let left = x.max(clip.left).max(0);
    let top = y.max(clip.top).max(0);
    let right = (x + i64::from(image.width()))
        .min(clip.right)
        .min(i64::from(target.width()));
    let bottom = (y + i64::from(image.height()))
        .min(clip.bottom)
        .min(i64::from(target.height()));
    for target_y in top..bottom {
        for target_x in left..right {
            let pixel = image.get_pixel((target_x - x) as u32, (target_y - y) as u32);
            target.blend_rgba(target_x as u32, target_y as u32, pixel.0);
        }
    }
}

fn vt_error(context: &'static str) -> impl Fn(libghostty_vt::Error) -> miette::Report {
    move |error| miette::miette!("{context}: {error}")
}

#[cfg(test)]
mod tests;
