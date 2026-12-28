//! Frame collection helpers for captured runs.

use std::sync::Arc;
use std::time::{Duration, Instant};

use libghostty_vt::color::Rgb as RgbColor;
use miette::miette;

use super::decorator::{Decorator, Job};
use super::keyboard_overlay::KeyboardOverlayState;
use super::mouse_pointer::{PointerFrame, PointerState};
use super::settings::Settings;
use crate::media::{Frame, FramePacker, PackedFrame};
use crate::runner::TerminalSession;
use crate::Result;

/// Mutable frame-collection state for one captured run.
///
/// Visibility is a recording concern, not a terminal-state concern. Hidden commands still mutate
/// the PTY and libghostty-vt session; they only prevent frames from being appended to animated
/// outputs.
#[derive(Debug)]
pub(super) struct CaptureState {
    /// Whether frames should currently be appended to animated outputs.
    ///
    /// Hidden periods still update terminal state; they only suppress frame collection.
    pub(super) visible: bool,
    /// Resolved tape/app title; None uses the initial configured title.
    pub(super) window_title: Option<String>,
    /// The terminal's default background in the last frame rendered, or `None` for the theme's.
    pub(super) background: Option<RgbColor>,
    /// Captured frames and their output delays.
    ///
    /// The frame pixels represent the raw terminal render before final margin/window decoration.
    /// Decoration is applied once at the end so all outputs share the same styling path.
    pub(super) frames: Vec<(CapturedFrame, Duration)>,
    /// Compresses frames as they are kept, and holds the last one raw for comparing the next.
    pub(super) packer: FramePacker,
    /// Decorates frames while the tape runs; overflow goes to [`Self::packer`].
    pub(super) decorator: Option<Decorator>,
    /// The latest frame if sent to the worker, otherwise the packer holds it.
    pub(super) last_sent: Option<Arc<Frame>>,
    /// Whether every frame is kept for animated outputs.
    ///
    /// Without an animated output only the last frame is kept, for merging repeats, so a long
    /// recording for a PNG or text output holds one frame instead of all of them.
    pub(super) keep_frames: bool,
    /// Frames dropped because `keep_frames` is off, counted so [`Self::frame_count`] is unchanged.
    pub(super) dropped_frames: usize,
    /// Caption rendered onto later media frames.
    ///
    /// This is presentation metadata only. It does not affect PTY execution, terminal state, or
    /// semantic wait matching.
    pub(super) caption: Option<String>,
    /// Keyboard overlay labels that are currently visible.
    pub(super) keyboard_overlay: KeyboardOverlayState,
    /// Mouse pointer and click markers, as driven by the tape so far.
    pub(super) pointer: PointerState,
    /// Wall-clock instant that the recorded timeline has reached, while visible.
    ///
    /// This persists across commands so time spent between drains (input writes, rendering,
    /// assertions) still lands in a frame hold. Resetting it per command made recorded holds
    /// shorter than real time, which compressed typing to well under its `TypingSpeed`.
    pub(super) recorded_until: Option<Instant>,
}

impl CaptureState {
    /// Distinct frames captured so far, whether or not they are kept.
    ///
    /// Cursor blink follows this count, so it must not depend on which outputs were requested.
    pub(super) fn frame_count(&self) -> usize {
        self.dropped_frames + self.frames.len()
    }

    /// The pixels of the last frame kept, for comparing the next.
    fn last_pixels(&self) -> Option<&Frame> {
        match &self.frames.last()?.0.frame {
            KeptFrame::Latest(frame) => Some(frame),
            KeptFrame::Sent(_) => self.last_sent.as_deref(),
            KeptFrame::Raw(_) => self.packer.last_frame(),
        }
    }

    /// Keep comparison pixels alone, pack an animation frame, or send it for decoration.
    fn keep(&mut self, frame: Frame, captured: &CapturedFrame) -> KeptFrame {
        if !self.keep_frames {
            return KeptFrame::Latest(frame);
        }
        let Some(decorator) = &mut self.decorator else {
            return KeptFrame::Raw(self.packer.pack(frame));
        };
        let frame = Arc::new(frame);
        let index = decorator.try_send(Job {
            frame: Arc::clone(&frame),
            caption: captured.caption.clone(),
            keyboard_overlay_labels: captured.keyboard_overlay_labels.clone(),
            window_title: captured.window_title.clone(),
            background: captured.background,
            pointer: captured.pointer.clone(),
        });
        if let Some(index) = index {
            self.last_sent = Some(frame);
            KeptFrame::Sent(index)
        } else {
            self.last_sent = None;
            // try_send dropped the rejected job's reference.
            KeptFrame::Raw(self.packer.pack(Arc::unwrap_or_clone(frame)))
        }
    }
}

impl Default for CaptureState {
    fn default() -> Self {
        Self {
            visible: true,
            window_title: None,
            background: None,
            frames: Vec::new(),
            packer: FramePacker::default(),
            decorator: None,
            last_sent: None,
            keep_frames: true,
            dropped_frames: 0,
            caption: None,
            keyboard_overlay: KeyboardOverlayState::default(),
            pointer: PointerState::default(),
            recorded_until: None,
        }
    }
}

/// Raw captured terminal frame plus presentation metadata for final media decoration.
#[derive(Debug, Clone)]
pub(super) struct CapturedFrame {
    /// Terminal frame before final margin, window, and presentation-row decoration.
    pub(super) frame: KeptFrame,
    /// Preserve this title transition through output timing quantization.
    pub(super) title_transition: bool,
    /// Displayed title at the same instant as these terminal pixels.
    pub(super) window_title: Option<String>,
    /// Caption active when this frame was captured.
    pub(super) caption: Option<String>,
    /// Keyboard overlay labels visible when this frame was captured.
    pub(super) keyboard_overlay_labels: Vec<String>,
    /// The terminal's default background in this frame.
    pub(super) background: Option<RgbColor>,
    /// Mouse pointer visible when this frame was captured.
    pub(super) pointer: Option<PointerFrame>,
}

/// Where a captured frame's pixels are kept.
#[derive(Debug, Clone)]
pub(super) enum KeptFrame {
    /// Used only for comparing the next frame when no animation will be written.
    Latest(Frame),
    /// Undecorated and compressed, for decorating after the run.
    Raw(PackedFrame),
    /// Sent to the decorator; its index in the decorator's result.
    Sent(usize),
}

impl KeptFrame {
    /// The undecorated pixels.
    ///
    /// # Errors
    ///
    /// Returns an error if the frame fails to expand, or went to the decorator.
    pub(super) fn unpack(&self) -> Result<Frame> {
        match self {
            Self::Latest(frame) => Ok(frame.clone()),
            Self::Raw(packed) => packed.unpack(),
            Self::Sent(_) => Err(miette!("frame was decorated while recording").into()),
        }
    }
}

/// Capture one raw terminal frame with runner-controlled cursor blinking.
///
/// Cursor blink is owned by runner settings rather than the renderer so GIF/video output can keep a
/// stable half-second cadence even if a future renderer exposes a different cursor policy.
///
/// The frame's background is kept in `capture` for the window around it.
pub(super) fn capture_frame(
    terminal: &mut impl TerminalSession,
    settings: &Settings,
    capture: &mut CaptureState,
) -> Result<Frame> {
    let frame_index = capture.frame_count();
    let cursor_visible = settings.cursor_visible(frame_index);
    tracing::trace!(frame_index, cursor_visible, "capturing runner frame",);
    let frame = terminal.capture_frame_with_cursor(cursor_visible)?;
    capture.background = terminal.frame_background();
    Ok(frame)
}

/// Append one visible frame or extend the previous frame when pixels and metadata have not changed.
///
/// This preserves wall-clock dwell time for static terminal states. Without delay coalescing, a
/// `Sleep 2s` after the final output only contributes as many nominal frame delays as the renderer
/// can sample during those two seconds, which can make GIFs play much faster than the tape timing.
///
/// Presentation metadata is included in the coalescing key even though it is not terminal pixels
/// yet. A repeated terminal frame with a new caption or keyboard overlay is a visible media change
/// after final decoration. Active keyboard overlays intentionally avoid coalescing so their linger
/// timers can age across recorded frame time.
pub(super) fn append_visible_frame(capture: &mut CaptureState, frame: Frame, delay: Duration) {
    let caption = capture.caption.clone();
    let keyboard_overlay_labels = capture.keyboard_overlay.labels();
    let pointer = capture.pointer.frame();
    let unchanged = match (capture.frames.last(), capture.last_pixels()) {
        (Some((last_frame, _)), Some(last_pixels)) => {
            frames_equal(last_pixels, &frame)
                && last_frame.window_title == capture.window_title
                && last_frame.background == capture.background
                && last_frame.caption == caption
                && last_frame.keyboard_overlay_labels == keyboard_overlay_labels
                && last_frame.pointer == pointer
                && keyboard_overlay_labels.is_empty()
        }
        _ => false,
    };
    if unchanged {
        if let Some((_, last_delay)) = capture.frames.last_mut() {
            *last_delay += delay;
        }
        capture.keyboard_overlay.advance(delay);
        capture.pointer.advance(delay);
        return;
    }
    if !capture.keep_frames && !capture.frames.is_empty() {
        capture.frames.clear();
        capture.dropped_frames += 1;
    }
    let mut captured = CapturedFrame {
        frame: KeptFrame::Sent(0),
        title_transition: false,
        window_title: capture.window_title.clone(),
        background: capture.background,
        caption,
        keyboard_overlay_labels,
        pointer,
    };
    captured.frame = capture.keep(frame, &captured);
    capture.frames.push((captured, delay));
    capture.keyboard_overlay.advance(delay);
    capture.pointer.advance(delay);
}

/// Extend the last frame's hold without rendering when its presentation metadata still applies.
///
/// Callers use this only when no PTY output arrived since that frame was captured, so its pixels
/// are known to be current. Returns `false` when a new frame must be rendered instead: there is no
/// previous frame, or its title, caption, pointer, or keyboard overlay differs from the current
/// state. This matches the coalescing in [`append_visible_frame`], minus the cost of a render.
pub(super) fn extend_unchanged_frame(capture: &mut CaptureState, delay: Duration) -> bool {
    let labels = capture.keyboard_overlay.labels();
    let Some((last_frame, last_delay)) = capture.frames.last_mut() else {
        return false;
    };
    if last_frame.window_title != capture.window_title
        || last_frame.caption != capture.caption
        || last_frame.pointer != capture.pointer.frame()
        || !labels.is_empty()
        || !last_frame.keyboard_overlay_labels.is_empty()
    {
        return false;
    }
    *last_delay += delay;
    capture.keyboard_overlay.advance(delay);
    capture.pointer.advance(delay);
    true
}

/// Consume notifications before changing caption/visibility or taking a checkpoint.
pub(super) fn collect_title_changes(
    terminal: &mut impl TerminalSession,
    settings: &Settings,
    capture: &mut CaptureState,
) -> Result<()> {
    if !settings.presentation.style.window_title.follow_terminal {
        return Ok(());
    }
    let changes = terminal.take_title_changes()?;
    if changes.iter().any(|change| change.frame.is_some()) {
        capture.background = terminal.frame_background();
    }
    for change in changes {
        assign_title(capture, settings, change.title, change.frame);
    }
    Ok(())
}

/// Last writer wins without mutating the raw terminal title used by state JSON.
pub(super) fn assign_title(
    capture: &mut CaptureState,
    settings: &Settings,
    title: String,
    frame: Option<Frame>,
) {
    let current = capture
        .window_title
        .as_deref()
        .unwrap_or(&settings.presentation.style.window_title.text);
    if current == title {
        return;
    }
    capture.window_title = Some(title);
    if capture.visible && settings.presentation.style.window_bar_height() > 0 {
        if let Some(frame) = frame {
            append_visible_frame(capture, frame, Duration::ZERO);
            if let Some((captured, _)) = capture.frames.last_mut() {
                captured.title_transition = true;
            }
        }
    }
}

/// Ensure title transitions survive GIF and CFR video quantization without double-counting
/// naturally recorded dwell time. This runs once, before loop rotation and all encoders.
///
/// The 20 ms floor is the shortest GIF hold browsers honor; GIF merges shorter frames away.
pub(super) fn protect_title_holds(capture: &mut CaptureState, settings: &Settings) {
    let seconds = (1.0 / settings.output_framerate().max(1.0)).max(0.02);
    let hold = Duration::from_nanos((seconds * 1_000_000_000.0).ceil() as u64);
    for (frame, delay) in &mut capture.frames {
        if frame.title_transition {
            *delay = (*delay).max(hold);
        }
    }
}

/// Append the final still frame for animated outputs when it differs from the last visible frame.
///
/// If the tape ended hidden, this intentionally avoids exposing cleanup-shell output. If no frames
/// were captured at all, the final frame is still added so animated outputs are non-empty.
pub(super) fn append_final_gif_frame(capture: &mut CaptureState, frame: Frame, delay: Duration) {
    if capture.visible {
        append_visible_frame(capture, frame, delay);
    } else if capture.frames.is_empty() {
        let mut captured = CapturedFrame {
            frame: KeptFrame::Sent(0),
            title_transition: false,
            window_title: capture.window_title.clone(),
            background: capture.background,
            caption: capture.caption.clone(),
            keyboard_overlay_labels: capture.keyboard_overlay.labels(),
            pointer: capture.pointer.frame(),
        };
        captured.frame = capture.keep(frame, &captured);
        capture.frames.push((captured, delay));
    }
}

/// Compare frames byte-for-byte.
///
/// This compares the stored byte representation rather than normalized RGBA output.
///
/// Captured frames from a single renderer path share the same byte order before decoration, and all
/// frames share packed RGBA after decoration.
pub(super) fn frames_equal(left: &Frame, right: &Frame) -> bool {
    left.width == right.width
        && left.height == right.height
        && left.stride == right.stride
        && left.format == right.format
        && left.pixels == right.pixels
}

#[cfg(test)]
mod tests;
