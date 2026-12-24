//! How much color a GIF loses when a recording has more colors than its palette.

use std::collections::HashMap;

use crate::media::BYTES_PER_PIXEL;
use crate::oklab;

/// Oklab distance at which a color looks different from its palette entry. About 0.02 is the
/// smallest difference people notice.
const VISIBLE_DISTANCE: f64 = 0.02;
/// Smallest share of a frame that is worth reporting.
///
/// In the recordings this was tuned on, tapes with visible bands in a gradient lose 19% to 60% of
/// their worst frame. Others lose under 2%, apart from one full-screen color picker at 9%.
const REPORTED_SHARE: f64 = 0.1;

/// Finds the frame with the most pixels whose color is visibly off.
///
/// Frames are judged one at a time because a short gradient scene disappears in the average of a
/// long recording.
#[derive(Debug, Default)]
pub(super) struct ColorLoss {
    /// Whether each source color seen so far looks different from its entry.
    visible: HashMap<[u8; 3], bool>,
    /// Largest share of one frame's pixels that is visibly off, from 0 to 1.
    worst: f64,
}

impl ColorLoss {
    /// Compare a frame with the entries of `palette`, a flat RGB table, chosen for its pixels.
    pub(super) fn add_frame(&mut self, rgba: &[u8], indices: &[u8], palette: &[u8]) {
        let entries = palette.as_chunks::<3>().0;
        let mut off = 0_usize;
        // Reuse the previous pixel's result across runs of one color.
        let mut last: Option<([u8; 3], bool)> = None;
        for (pixel, &index) in rgba.as_chunks::<BYTES_PER_PIXEL>().0.iter().zip(indices) {
            if pixel[3] < u8::MAX {
                continue;
            }
            let color = [pixel[0], pixel[1], pixel[2]];
            let visible = match last {
                Some((last_color, visible)) if last_color == color => visible,
                _ => *self
                    .visible
                    .entry(color)
                    .or_insert_with(|| looks_different(color, entries[usize::from(index)])),
            };
            last = Some((color, visible));
            off += usize::from(visible);
        }
        self.worst = self.worst.max(off as f64 / indices.len().max(1) as f64);
    }

    /// Percent of the worst frame that is visibly off, or `None` when too little to report.
    pub(super) fn reported_percent(&self) -> Option<u8> {
        (self.worst >= REPORTED_SHARE).then(|| (self.worst * 100.0).round() as u8)
    }
}

fn looks_different(color: [u8; 3], entry: [u8; 3]) -> bool {
    if color == entry {
        return false;
    }
    let (color, entry) = (oklab::from_rgb(color), oklab::from_rgb(entry));
    let squared: f64 = color.iter().zip(entry).map(|(a, b)| (a - b).powi(2)).sum();
    squared > VISIBLE_DISTANCE.powi(2)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PALETTE: [u8; 6] = [0, 0, 0, 200, 80, 80];

    /// Ten pixels, the first `off` of them far from the black entry they get.
    fn frame(off: usize) -> Vec<u8> {
        (0..10)
            .flat_map(|x| {
                if x < off {
                    [0, 0, 255, 255]
                } else {
                    [0, 0, 0, 255]
                }
            })
            .collect()
    }

    #[test]
    fn reports_the_worst_frame_not_the_average() {
        let mut loss = ColorLoss::default();
        for off in [0, 4, 0, 0, 0, 0, 0, 0] {
            loss.add_frame(&frame(off), &[0; 10], &PALETTE);
        }
        assert_eq!(loss.reported_percent(), Some(40));
    }

    #[test]
    fn ignores_small_shares_slight_differences_and_clear_pixels() {
        let mut loss = ColorLoss::default();
        let mut few = [0, 0, 0, 255].repeat(20);
        few[..4].copy_from_slice(&[0, 0, 255, 255]);
        loss.add_frame(&few, &[0; 20], &PALETTE);
        loss.add_frame(&[201, 81, 80, 255].repeat(10), &[1; 10], &PALETTE);
        loss.add_frame(&[0; 40], &[1; 10], &PALETTE);
        assert_eq!(loss.reported_percent(), None);
    }
}
