//! Palette and ordered dithering for GIFs with more colors than a palette holds.
//!
//! Mapping each color to its nearest entry turns a gradient into flat bands. [`DitherPalette`]
//! instead mixes several entries in a fixed 2x2 pattern whose average is close to the source color.
//! An index depends only on the source color and the pixel's position, never on its neighbors, so a
//! pixel that does not change between frames keeps its index. Error diffusion looks smoother but
//! changes pixels far from the ones that moved, which flickers and defeats frame differencing.

use std::collections::{HashMap, HashSet};

use super::{nearest, GIF_PALETTE_SIZE, GIF_TRANSPARENT_INDEX};
use crate::media::BYTES_PER_PIXEL;

/// Most colors given exact entries for being common, leaving the rest to fit the other colors.
const MAX_COMMON_COLORS: usize = 128;
/// Share of all pixels, as one part in this many, that earns a color an exact entry.
const COMMON_COLOR_DIVISOR: usize = 500;
/// Low bits dropped from each channel when grouping colors to fit, which bounds the fitting time.
const FIT_BIN_SHIFT: u32 = 2;
/// k-means passes that refine the fitted entries.
const FIT_ROUNDS: usize = 4;
/// Picks made when gathering entries to mix, which bounds the search for the best mix.
const CANDIDATE_PICKS: usize = 16;
/// Share of the accumulated error corrected by each pick. Below 1, patterns are less noisy.
const ERROR_STRENGTH: f32 = 0.75;
/// Weight of a mix's contrast against the error of its average. Higher is less grainy but bands
/// more.
const CONTRAST_PENALTY: f32 = 0.1;
/// Order in which the four pixels of each 2x2 cell take entries, from darkest to lightest.
const CELL_ORDER: [[usize; 2]; 2] = [[0, 2], [3, 1]];

type Rgb = [u8; 3];

/// Palette entries for the four positions of a 2x2 cell, from darkest to lightest.
type Pattern = [u8; 4];

/// One palette shared by every frame of a dithered GIF.
pub(super) struct DitherPalette {
    /// Flat RGB palette, with the transparent slot last when reserved.
    rgb: Vec<u8>,
    /// Number of opaque entries in `rgb`.
    opaque_colors: usize,
    /// Pattern for each opaque source color seen so far.
    patterns: HashMap<Rgb, Pattern>,
}

impl DitherPalette {
    /// Build a palette from the pixel counts of every frame.
    ///
    /// `flat` lists colors that must not be dithered, such as window buttons and theme colors. The
    /// ones present in `counts` get exact entries first, then the most common colors do, and the
    /// remaining entries are fitted to the remaining colors. `transparent` reserves
    /// [`GIF_TRANSPARENT_INDEX`].
    pub(super) fn new(counts: &HashMap<Rgb, usize>, flat: &[Rgb], transparent: bool) -> Self {
        let size = GIF_PALETTE_SIZE - usize::from(transparent);
        let mut colors: Vec<_> = counts
            .iter()
            .map(|(color, count)| (*color, *count))
            .collect();
        // Most frequent first; ties by color so output is deterministic.
        colors.sort_unstable_by(|(a, a_count), (b, b_count)| b_count.cmp(a_count).then(a.cmp(b)));

        let mut entries = Vec::with_capacity(size);
        let mut exact = HashSet::new();
        for &color in flat {
            if entries.len() < size && counts.contains_key(&color) && exact.insert(color) {
                entries.push(color);
            }
        }
        let total: usize = counts.values().sum();
        for &(color, _) in colors
            .iter()
            .take(MAX_COMMON_COLORS)
            .take_while(|(_, count)| count.saturating_mul(COMMON_COLOR_DIVISOR) >= total)
        {
            if entries.len() < size && exact.insert(color) {
                entries.push(color);
            }
        }
        colors.retain(|(color, _)| !exact.contains(color));
        entries.extend(fit(&colors, size - entries.len()));

        let opaque_colors = entries.len();
        let mut rgb = entries.into_flattened();
        rgb.resize(GIF_PALETTE_SIZE * 3, 0);
        Self {
            rgb,
            opaque_colors,
            patterns: HashMap::new(),
        }
    }

    /// Flat RGB palette for the GIF's global color table.
    pub(super) fn rgb(&self) -> &[u8] {
        &self.rgb
    }

    /// Map one frame's pixels, in rows of `width`, to palette indices.
    pub(super) fn indices(&mut self, rgba: &[u8], width: usize) -> Vec<u8> {
        // Reuse the previous pixel's pattern across runs of one color.
        let mut last: Option<(Rgb, Pattern)> = None;
        let mut indices = Vec::with_capacity(rgba.len() / BYTES_PER_PIXEL);
        for (y, row) in rgba.chunks_exact(width * BYTES_PER_PIXEL).enumerate() {
            let order = CELL_ORDER[y % 2];
            for (x, pixel) in row.as_chunks::<BYTES_PER_PIXEL>().0.iter().enumerate() {
                if pixel[3] < u8::MAX {
                    indices.push(GIF_TRANSPARENT_INDEX);
                    continue;
                }
                let color = [pixel[0], pixel[1], pixel[2]];
                let pattern = match last {
                    Some((last_color, pattern)) if last_color == color => pattern,
                    _ => self.pattern(color),
                };
                last = Some((color, pattern));
                indices.push(pattern[order[x % 2]]);
            }
        }
        indices
    }

    /// Entries whose average approaches `color`, or one repeated entry when it is exact.
    fn pattern(&mut self, color: Rgb) -> Pattern {
        if let Some(pattern) = self.patterns.get(&color) {
            return *pattern;
        }
        let palette = &self.rgb[..self.opaque_colors * 3];
        let entries = palette.as_chunks::<3>().0;
        let closest = nearest(palette, color);
        let pattern = if entries[usize::from(closest)] == color {
            [closest; 4]
        } else {
            let mut pattern = best_mix(entries, &candidates(palette, color), color);
            // Similar source colors then place their light and dark entries alike.
            pattern.sort_unstable_by_key(|&index| (brightness(entries[usize::from(index)]), index));
            pattern
        };
        self.patterns.insert(color, pattern);
        pattern
    }
}

/// Entries worth mixing to approximate `color`, without repeats.
///
/// As in Thomas Knoll's pattern dithering, each pick corrects the error left by earlier picks, so
/// the entries surround `color` instead of clustering on one side of it.
fn candidates(palette: &[u8], color: Rgb) -> Vec<u8> {
    let entries = palette.as_chunks::<3>().0;
    let mut error = [0.0_f32; 3];
    let mut picks: Vec<u8> = (0..CANDIDATE_PICKS)
        .map(|_| {
            let target = std::array::from_fn(|channel| {
                // A float to integer cast saturates to 0..=255.
                (f32::from(color[channel]) + error[channel] * ERROR_STRENGTH) as u8
            });
            let pick = nearest(palette, target);
            for (channel, error) in error.iter_mut().enumerate() {
                *error +=
                    f32::from(color[channel]) - f32::from(entries[usize::from(pick)][channel]);
            }
            pick
        })
        .collect();
    picks.sort_unstable();
    picks.dedup();
    picks
}

/// The four `candidates`, repeats allowed, that mix closest to `color` with little contrast.
fn best_mix(entries: &[Rgb], candidates: &[u8], color: Rgb) -> Pattern {
    // Offsets from `color`, so a perfect mix sums to zero.
    let offsets: Vec<[f32; 3]> = candidates
        .iter()
        .map(|&index| {
            let entry = entries[usize::from(index)];
            std::array::from_fn(|channel| f32::from(entry[channel]) - f32::from(color[channel]))
        })
        .collect();
    let squared = |offset: [f32; 3]| offset.iter().map(|x| x * x).sum::<f32>();
    let contrast: Vec<f32> = offsets.iter().map(|&offset| squared(offset)).collect();

    let count = candidates.len();
    let mut best = (f32::INFINITY, [0; 4]);
    for a in 0..count {
        for b in a..count {
            for c in b..count {
                for d in c..count {
                    let mix = [a, b, c, d];
                    let mean = std::array::from_fn(|channel| {
                        mix.iter().map(|&i| offsets[i][channel]).sum::<f32>() / 4.0
                    });
                    let mean_contrast = mix.iter().map(|&i| contrast[i]).sum::<f32>() / 4.0;
                    let score = squared(mean) + CONTRAST_PENALTY * mean_contrast;
                    if score < best.0 {
                        best = (score, mix);
                    }
                }
            }
        }
    }
    best.1.map(|position| candidates[position])
}

/// Relative brightness of a color, using Rec. 601 weights.
fn brightness([red, green, blue]: Rgb) -> u32 {
    299 * u32::from(red) + 587 * u32::from(green) + 114 * u32::from(blue)
}

/// Choose at most `size` entries that approximate `colors`, weighted by their pixel counts.
///
/// Repeatedly splits the group with the largest variance, then refines the group averages with
/// k-means. The result depends only on the order of `colors`.
fn fit(colors: &[(Rgb, usize)], size: usize) -> Vec<Rgb> {
    if colors.len() <= size {
        return colors.iter().map(|(color, _)| *color).collect();
    }
    if size == 0 {
        return Vec::new();
    }
    let mut bins: HashMap<Rgb, Mean> = HashMap::new();
    for &(color, count) in colors {
        bins.entry(color.map(|channel| channel >> FIT_BIN_SHIFT))
            .or_default()
            .add(color, count as f64);
    }
    let mut samples: Vec<_> = bins
        .into_values()
        .map(|mean| (mean.color(), mean.weight))
        .collect();
    samples.sort_unstable_by_key(|(color, _)| *color);

    let mut groups = vec![Group::new(samples.clone())];
    while groups.len() < size {
        let (widest, group) = groups
            .iter()
            .enumerate()
            .max_by(|(_, a), (_, b)| a.variance.total_cmp(&b.variance))
            .expect("there is always a group");
        if group.variance <= 0.0 {
            break;
        }
        let (low, high) = groups.swap_remove(widest).split();
        groups.extend([low, high]);
    }

    let mut entries: Vec<Rgb> = groups.iter().map(|group| group.mean.color()).collect();
    for _ in 0..FIT_ROUNDS {
        let mut means = vec![Mean::default(); entries.len()];
        for &(color, weight) in &samples {
            means[usize::from(nearest(entries.as_flattened(), color))].add(color, weight);
        }
        for (entry, mean) in entries.iter_mut().zip(&means) {
            if mean.weight > 0.0 {
                *entry = mean.color();
            }
        }
    }
    entries
}

/// Running weighted average of colors.
#[derive(Debug, Clone, Copy, Default)]
struct Mean {
    sum: [f64; 3],
    weight: f64,
}

impl Mean {
    fn add(&mut self, color: Rgb, weight: f64) {
        for (sum, channel) in self.sum.iter_mut().zip(color) {
            *sum += weight * f64::from(channel);
        }
        self.weight += weight;
    }

    fn channel(&self, channel: usize) -> f64 {
        self.sum[channel] / self.weight
    }

    fn color(&self) -> Rgb {
        std::array::from_fn(|channel| self.channel(channel).round() as u8)
    }
}

/// Colors that share one palette entry until they are split.
struct Group {
    samples: Vec<(Rgb, f64)>,
    mean: Mean,
    /// Channel that varies most.
    channel: usize,
    /// Weighted squared deviation along `channel`; zero when every color is the same.
    variance: f64,
}

impl Group {
    fn new(samples: Vec<(Rgb, f64)>) -> Self {
        let mut mean = Mean::default();
        for &(color, weight) in &samples {
            mean.add(color, weight);
        }
        let variance = |channel: usize| -> f64 {
            let first = samples[0].0[channel];
            if samples.iter().all(|(color, _)| color[channel] == first) {
                return 0.0;
            }
            let center = mean.channel(channel);
            samples
                .iter()
                .map(|(color, weight)| weight * (f64::from(color[channel]) - center).powi(2))
                .sum()
        };
        let (channel, variance) = (0..3)
            .map(|channel| (channel, variance(channel)))
            .max_by(|(_, a), (_, b)| a.total_cmp(b))
            .expect("colors have three channels");
        Self {
            samples,
            mean,
            channel,
            variance,
        }
    }

    /// Split at the average of the channel that varies most. Needs a positive variance.
    fn split(self) -> (Self, Self) {
        let center = self.mean.channel(self.channel);
        let (low, high) = self
            .samples
            .into_iter()
            .partition(|(color, _)| f64::from(color[self.channel]) <= center);
        (Self::new(low), Self::new(high))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A smooth 64x64 gradient of 4096 colors.
    fn gradient() -> Vec<u8> {
        (0..64_u8)
            .flat_map(|y| (0..64_u8).flat_map(move |x| [x * 4, y * 4, 128, u8::MAX]))
            .collect()
    }

    fn counts(rgba: &[u8]) -> HashMap<Rgb, usize> {
        let mut counts = HashMap::new();
        super::super::GifPalette::count_colors(&mut counts, rgba);
        counts
    }

    fn entry(palette: &DitherPalette, index: u8) -> Rgb {
        palette.rgb().as_chunks::<3>().0[usize::from(index)]
    }

    #[test]
    fn flat_and_common_colors_stay_exact() {
        let button = [0xff, 0x5f, 0x57];
        let background = [10, 10, 10];
        let mut rgba = gradient();
        rgba.extend([0xff, 0x5f, 0x57, 255].repeat(4));
        rgba.extend([10, 10, 10, 255].repeat(60));
        let counts = counts(&rgba);
        let missing = [1, 2, 3];
        let mut palette = DitherPalette::new(&counts, &[missing, button], true);

        assert_eq!(entry(&palette, 0), button, "absent colors take no entry");
        for color in [button, background] {
            let pattern = palette.pattern(color);
            assert!(pattern.iter().all(|&index| entry(&palette, index) == color));
        }
    }

    #[test]
    fn dithered_cells_average_closer_to_the_source_than_the_nearest_entry() {
        let counts = counts(&gradient());
        let mut palette = DitherPalette::new(&counts, &[], true);
        let (mut nearest_error, mut dithered_error) = (0.0, 0.0);
        let mut worst_channel: f64 = 0.0;
        for &color in counts.keys() {
            let closest = entry(
                &palette,
                nearest(&palette.rgb[..palette.opaque_colors * 3], color),
            );
            let cell = palette.pattern(color).map(|index| entry(&palette, index));
            for channel in 0..3 {
                let source = f64::from(color[channel]);
                let mean = cell.iter().map(|c| f64::from(c[channel])).sum::<f64>() / 4.0;
                nearest_error += (f64::from(closest[channel]) - source).powi(2);
                dithered_error += (mean - source).powi(2);
                worst_channel = worst_channel.max((mean - source).abs());
            }
        }
        assert!(
            dithered_error < nearest_error / 2.0,
            "{dithered_error} against {nearest_error}"
        );
        // A good average can still hide single colors that come out in the wrong hue.
        assert!(worst_channel < 16.0, "{worst_channel}");
    }

    #[test]
    fn unchanged_pixels_keep_their_index_when_others_change() {
        let before = gradient();
        let mut after = before.clone();
        after[..64 * BYTES_PER_PIXEL].fill(u8::MAX);
        let mut all = counts(&before);
        super::super::GifPalette::count_colors(&mut all, &after);
        let mut palette = DitherPalette::new(&all, &[], true);

        assert_eq!(
            palette.indices(&before, 64)[64..],
            palette.indices(&after, 64)[64..]
        );
    }

    #[test]
    fn palettes_are_deterministic_and_leave_the_transparent_index_free() {
        let mut rgba = gradient();
        rgba[..BYTES_PER_PIXEL].fill(0);
        let counts = counts(&rgba);
        let mut first = DitherPalette::new(&counts, &[], true);
        // A rebuilt map iterates in a different order.
        let mut second = DitherPalette::new(&counts.into_iter().collect(), &[], true);

        assert_eq!(first.rgb(), second.rgb());
        let indices = first.indices(&rgba, 64);
        assert_eq!(indices, second.indices(&rgba, 64));
        assert_eq!(indices[0], GIF_TRANSPARENT_INDEX);
        assert!(!indices[1..].contains(&GIF_TRANSPARENT_INDEX));
    }
}
