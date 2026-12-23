//! Frames as writers read them: by index, any number of times.

use std::borrow::Cow;
use std::time::Duration;

use super::Frame;
use crate::Result;

/// A finished sequence of frames and their holds, read by index.
///
/// Writers read frames through this trait rather than a slice, so frames can be kept in a compact
/// form and expanded one at a time while a writer encodes them. A writer may read a frame more
/// than once, as GIF does to build its palette first.
pub(crate) trait FrameSource {
    /// Number of frames.
    fn len(&self) -> usize;

    /// How long frame `index` shows.
    fn delay(&self, index: usize) -> Duration;

    /// The pixels of frame `index`.
    ///
    /// # Errors
    ///
    /// Returns an error when the frame cannot be produced, such as a compact frame that fails to
    /// expand.
    fn frame(&self, index: usize) -> Result<Cow<'_, Frame>>;

    /// Whether there are no frames.
    fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Total time of all frames.
    fn duration(&self) -> Duration {
        (0..self.len()).map(|index| self.delay(index)).sum()
    }
}

impl FrameSource for [(Frame, Duration)] {
    fn len(&self) -> usize {
        <[_]>::len(self)
    }

    fn delay(&self, index: usize) -> Duration {
        self[index].1
    }

    fn frame(&self, index: usize) -> Result<Cow<'_, Frame>> {
        Ok(Cow::Borrowed(&self[index].0))
    }
}
