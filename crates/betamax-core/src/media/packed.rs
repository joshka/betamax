//! Frames kept compressed in memory until a writer reads them.
//!
//! A recording keeps every distinct frame until its outputs are written, and raw frames are large
//! (3.84 MB at 1200x800), so a 30-second animation used to hold about 5 GB. Terminal frames
//! compress well and change little from one to the next, so each frame is split into strips of
//! rows: a strip equal to the previous frame's shares its compressed bytes, and the rest are
//! compressed with LZ4, chosen for speed because frames are packed while recording. Each frame
//! still expands on its own, so writers can read frames in any order and more than once.

use std::borrow::Cow;
use std::sync::Arc;
use std::time::Duration;

use miette::miette;

use super::frame_memory::{FrameMemory, Strip};
use super::{Frame, FrameSource, PixelFormat};
use crate::Result;

/// Rows of pixels compressed together.
///
/// Smaller strips share more unchanged rows; larger ones compress better. Not tuned.
const STRIP_ROWS: usize = 32;

/// A frame compressed in strips of [`STRIP_ROWS`] rows.
#[derive(Debug, Clone)]
pub(crate) struct PackedFrame {
    width: u32,
    height: u32,
    stride: usize,
    format: PixelFormat,
    /// Length of the pixel buffer, which may run past the last row.
    len: usize,
    /// LZ4 blocks, one per strip, shared with other frames when the strip is unchanged.
    strips: Vec<Arc<Strip>>,
}

impl PackedFrame {
    /// Compress `frame` on its own, sharing nothing.
    #[cfg(test)]
    pub(crate) fn pack(frame: &Frame) -> Self {
        Self::pack_against(frame, None, &FrameMemory::default())
    }

    /// Compress `frame` into `memory`, sharing strips that equal `previous`'s.
    fn pack_against(
        frame: &Frame,
        previous: Option<(&Frame, &Self)>,
        memory: &FrameMemory,
    ) -> Self {
        let strip_len = (frame.stride * STRIP_ROWS).max(1);
        let previous = previous.filter(|(previous, _)| {
            previous.stride == frame.stride && previous.pixels.len() == frame.pixels.len()
        });
        let strips = frame
            .pixels
            .chunks(strip_len)
            .enumerate()
            .map(|(index, strip)| {
                if let Some((previous_frame, previous_packed)) = previous {
                    let start = index * strip_len;
                    if previous_frame.pixels[start..start + strip.len()] == *strip {
                        return Arc::clone(&previous_packed.strips[index]);
                    }
                }
                memory.store(lz4_flex::compress(strip))
            })
            .collect();
        Self {
            width: frame.width,
            height: frame.height,
            stride: frame.stride,
            format: frame.format,
            len: frame.pixels.len(),
            strips,
        }
    }

    /// Expand the frame to its original pixels.
    ///
    /// # Errors
    ///
    /// Returns an error if a strip does not expand to its original length, which means memory was
    /// corrupted.
    pub(crate) fn unpack(&self) -> Result<Frame> {
        let strip_len = (self.stride * STRIP_ROWS).max(1);
        let mut pixels = vec![0; self.len];
        for (output, strip) in pixels.chunks_mut(strip_len).zip(&self.strips) {
            let written = strip.with_bytes(|bytes| {
                lz4_flex::decompress_into(bytes, output)
                    .map_err(|error| miette!("failed to expand a stored frame: {error}").into())
            })?;
            if written != output.len() {
                return Err(miette!("a stored frame expanded to the wrong size").into());
            }
        }
        Ok(Frame {
            width: self.width,
            height: self.height,
            stride: self.stride,
            format: self.format,
            pixels,
        })
    }

    /// Compressed bytes this frame holds, counting shared strips as its own.
    #[cfg(test)]
    fn compressed_len(&self) -> usize {
        self.strips.iter().map(|strip| strip.len()).sum()
    }
}

/// Compresses a sequence of frames, sharing unchanged strips with the frame before.
#[derive(Debug, Default)]
pub(crate) struct FramePacker {
    /// The last frame packed, raw and packed, for comparing the next one.
    last: Option<(Frame, PackedFrame)>,
    /// Where compressed strips are kept.
    memory: FrameMemory,
}

impl FramePacker {
    /// A packer that keeps its strips in `memory`.
    pub(crate) fn new(memory: FrameMemory) -> Self {
        Self { last: None, memory }
    }

    /// Compress the next frame of the sequence.
    pub(crate) fn pack(&mut self, frame: Frame) -> PackedFrame {
        let packed = PackedFrame::pack_against(
            &frame,
            self.last.as_ref().map(|(frame, packed)| (frame, packed)),
            &self.memory,
        );
        self.last = Some((frame, packed.clone()));
        packed
    }

    /// The last frame packed, uncompressed.
    pub(crate) fn last_frame(&self) -> Option<&Frame> {
        self.last.as_ref().map(|(frame, _)| frame)
    }
}

/// Compressed frames and their holds, which writers read through [`FrameSource`].
#[derive(Debug, Default)]
pub(crate) struct PackedFrames {
    frames: Vec<(PackedFrame, Duration)>,
    packer: FramePacker,
}

impl PackedFrames {
    /// An empty sequence whose strips are kept in `memory`.
    pub(crate) fn new(memory: FrameMemory) -> Self {
        Self {
            frames: Vec::new(),
            packer: FramePacker::new(memory),
        }
    }

    /// Frames already compressed, in order, whose strips are kept in `memory`.
    pub(crate) fn from_frames(frames: Vec<(PackedFrame, Duration)>, memory: FrameMemory) -> Self {
        Self {
            frames,
            packer: FramePacker::new(memory),
        }
    }

    /// Compress and add the next frame.
    pub(crate) fn push(&mut self, frame: Frame, delay: Duration) {
        let packed = self.packer.pack(frame);
        self.frames.push((packed, delay));
    }
}

#[cfg(test)]
impl PackedFrames {
    /// Every frame expanded, for tests that inspect pixels.
    pub(crate) fn to_vec(&self) -> Vec<(Frame, Duration)> {
        (0..self.len())
            .map(|index| (self.frame(index).unwrap().into_owned(), self.delay(index)))
            .collect()
    }
}

impl FrameSource for PackedFrames {
    fn len(&self) -> usize {
        self.frames.len()
    }

    fn delay(&self, index: usize) -> Duration {
        self.frames[index].1
    }

    fn frame(&self, index: usize) -> Result<Cow<'_, Frame>> {
        self.frames[index].0.unpack().map(Cow::Owned)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(width: u32, height: u32, stride: usize, seed: u8) -> Frame {
        let pixels = (0..stride * height as usize + 3)
            .map(|index| (index as u8).wrapping_mul(seed) ^ (index / 997) as u8)
            .collect();
        Frame {
            width,
            height,
            stride,
            format: PixelFormat::Bgra8,
            pixels,
        }
    }

    fn assert_same(left: &Frame, right: &Frame) {
        assert_eq!(
            (left.width, left.height, left.stride, left.format),
            (right.width, right.height, right.stride, right.format)
        );
        assert!(left.pixels == right.pixels, "pixels differ");
    }

    #[test]
    fn frames_expand_to_their_exact_bytes() {
        // Padded rows, a height that is not a whole number of strips, and trailing bytes.
        for (width, height, stride) in [(1, 1, 4), (7, 33, 40), (40, 65, 160), (3, 1000, 12)] {
            let original = frame(width, height, stride, 31);
            assert_same(&PackedFrame::pack(&original).unpack().unwrap(), &original);
        }
    }

    #[test]
    fn unchanged_strips_are_shared_with_the_previous_frame() {
        let first = frame(64, 128, 256, 7);
        let mut second = first.clone();
        // Change one byte in the third strip.
        second.pixels[2 * 256 * STRIP_ROWS + 5] ^= 0xff;
        let mut packer = FramePacker::default();
        let first_packed = packer.pack(first.clone());
        let second_packed = packer.pack(second.clone());

        for (index, (a, b)) in first_packed
            .strips
            .iter()
            .zip(&second_packed.strips)
            .enumerate()
        {
            assert_eq!(Arc::ptr_eq(a, b), index != 2, "strip {index}");
        }
        assert_same(&first_packed.unpack().unwrap(), &first);
        assert_same(&second_packed.unpack().unwrap(), &second);
    }

    #[test]
    fn frames_of_a_new_size_share_nothing() {
        let mut packer = FramePacker::default();
        packer.pack(frame(64, 64, 256, 3));
        let resized = frame(32, 64, 128, 3);
        let packed = packer.pack(resized.clone());
        assert_same(&packed.unpack().unwrap(), &resized);
    }

    #[test]
    fn repetitive_frames_compress_far_below_their_size() {
        let flat = Frame {
            width: 1200,
            height: 800,
            stride: 4800,
            format: PixelFormat::Rgba8,
            pixels: [20, 20, 30, 255].repeat(1200 * 800),
        };
        let packed = PackedFrame::pack(&flat);
        assert!(packed.compressed_len() * 100 < flat.pixels.len());
        assert_same(&packed.unpack().unwrap(), &flat);
    }

    #[test]
    fn spilled_frames_expand_to_their_exact_bytes() {
        use super::super::frame_memory::FrameLimits;
        let memory = FrameMemory::new(FrameLimits {
            memory: 0,
            disk: u64::MAX,
        });
        let mut packed = PackedFrames::new(memory.clone());
        let frames: Vec<_> = (1..5).map(|seed| frame(40, 70, 160, seed)).collect();
        for frame in &frames {
            packed.push(frame.clone(), Duration::from_millis(20));
        }
        memory.check().unwrap();
        assert!(memory.take_first_spill().is_some());
        for (index, frame) in frames.iter().enumerate() {
            assert_same(&packed.frame(index).unwrap(), frame);
        }
    }

    #[test]
    fn a_packed_source_writes_the_same_bytes_as_the_frames() {
        let frames: Vec<_> = (0..6)
            .map(|step| {
                let mut frame = frame(40, 20, 160, 5);
                frame.format = PixelFormat::Rgba8;
                frame.pixels.truncate(160 * 20);
                for pixel in frame.pixels.chunks_mut(4) {
                    pixel[3] = 255;
                }
                frame.pixels[step * 40] = 255;
                (frame, Duration::from_millis(20 + 10 * step as u64))
            })
            .collect();
        let mut packed = PackedFrames::default();
        for (frame, delay) in &frames {
            packed.push(frame.clone(), *delay);
        }
        for (index, (frame, delay)) in frames.iter().enumerate() {
            assert_same(&packed.frame(index).unwrap(), frame);
            assert_eq!(packed.delay(index), *delay);
        }
    }
}
