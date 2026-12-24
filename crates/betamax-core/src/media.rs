//! Media file writers and frame conversion.
//!
//! The renderer produces raw frames. This module owns the format-specific side effects for PNG,
//! GIF, WebP, JSON, and video outputs. Video is intentionally implemented through `ffmpeg` for now
//! so the Rust code only has to provide a deterministic PNG frame sequence and clear error
//! reporting.
//!
//! A file replaces an earlier one only when it is complete, so a failed write keeps the old file.
//!
//! Most users should let [`crate::Runner`] write media outputs from a tape. Use this module when
//! embedding Betamax's renderer directly or when tests need to inspect/write raw frames.

use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use miette::{miette, IntoDiagnostic};
use serde::Serialize;

use crate::{DiagnosticCode, Error, Result};

mod frame_memory;
mod gif;
mod output_file;
mod packed;
mod source;
mod webp;

pub(crate) use frame_memory::{describe_size, FrameLimits, FrameMemory};
pub(crate) use output_file::OutputFile;
pub(crate) use packed::{FramePacker, PackedFrame, PackedFrames};
pub(crate) use source::FrameSource;
pub(crate) use webp::write_webp_animation_from;
pub use webp::{
    write_webp, write_webp_animation, write_webp_animation_with_options,
    write_webp_animation_with_progress, WebpCompression,
};

pub use self::gif::{write_gif, write_gif_with_progress};
pub(crate) use self::gif::{write_gif_from, GifColors};

/// Number of bytes in one RGBA or BGRA pixel.
const BYTES_PER_PIXEL: usize = 4;
/// Width used for numbered PNG sequence frame names.
const FRAME_INDEX_WIDTH: usize = 5;
/// Minimum frame rate passed to ffmpeg.
const MIN_VIDEO_FRAMERATE: f64 = 1.0;
/// Frame-rate precision used in generated ffmpeg arguments.
const VIDEO_FRAMERATE_PRECISION: usize = 3;
/// VP9 constant-rate-factor used for WebM output.
///
/// Lower values are larger/higher quality. `30` is ffmpeg's common quality-oriented VP9 example
/// value and keeps WebM output useful without making example assets unnecessarily large.
const WEBM_CRF: &str = "30";
/// Disambiguate concurrent encodes when the system clock returns the same timestamp.
static VIDEO_TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Media writer stage that can report deterministic frame progress.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum MediaProgressKind {
    /// Animated GIF frame encoding.
    Gif,
    /// Reading every frame to build an animated GIF's shared palette, before [`Self::Gif`].
    GifPalette,
    /// Lossless WebP animation frame encoding.
    Webp,
    /// Numbered PNG frame sequence writing.
    PngSequence,
    /// Temporary PNG frame writing before handing video encoding to `ffmpeg`.
    VideoFrames,
}

/// Determinate progress for media writers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MediaProgress {
    /// Writer stage being reported.
    pub kind: MediaProgressKind,
    /// Completed units.
    pub position: usize,
    /// Total units expected for this stage.
    pub total: usize,
}

/// Receives media progress updates.
pub trait MediaProgressReporter: Send {
    /// Report the latest completed frame count for a media-writing stage.
    fn report(&mut self, progress: MediaProgress);

    /// Print a status line, such as `wrote demo.gif`, while media is being written.
    ///
    /// Outputs are written at the same time, so these lines arrive while progress is being shown.
    /// A reporter that draws to the terminal should print them without breaking up its display.
    /// The default prints the line to stdout.
    fn message(&mut self, line: &str) {
        println!("{line}");
    }
}

impl<T> MediaProgressReporter for Box<T>
where
    T: MediaProgressReporter + ?Sized,
{
    fn report(&mut self, progress: MediaProgress) {
        self.as_mut().report(progress);
    }

    fn message(&mut self, line: &str) {
        self.as_mut().message(line);
    }
}

#[derive(Debug, Default)]
pub(crate) struct NoMediaProgress;

impl MediaProgressReporter for NoMediaProgress {
    fn report(&mut self, _progress: MediaProgress) {}
}

/// Pixel byte order for a [`Frame`].
///
/// Betamax normalizes both supported formats to tightly packed RGBA when writing image formats.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PixelFormat {
    /// Red, green, blue, alpha byte order.
    Rgba8,
    /// Blue, green, red, alpha byte order, commonly returned by GPU or platform frame buffers.
    Bgra8,
}

/// Raw raster frame.
///
/// Frames are always 8-bit RGBA-like buffers with a declared byte order and row stride. They are
/// intentionally simple so renderers and media writers can exchange pixels without depending on a
/// GUI or image-processing abstraction.
///
/// The type itself does not enforce buffer invariants. Methods that read pixels validate that
/// `stride >= width * 4`, that `stride * height` does not overflow, and that [`Frame::pixels`]
/// contains enough bytes before accessing row data.
#[derive(Debug, Clone)]
pub struct Frame {
    /// Frame width in pixels.
    pub width: u32,
    /// Frame height in pixels.
    pub height: u32,
    /// Bytes between the start of adjacent rows.
    ///
    /// This may be wider than `width * 4` when a source renderer returns padded rows. It must not
    /// be smaller than `width * 4` for pixel-reading methods such as [`Frame::rgba`].
    pub stride: usize,
    /// Pixel byte order for the buffer.
    pub format: PixelFormat,
    /// Raw pixel bytes.
    ///
    /// The buffer must contain at least `stride * height` bytes. Extra trailing bytes are ignored.
    pub pixels: Vec<u8>,
}

impl Frame {
    /// Return a tightly packed RGBA copy of the frame.
    ///
    /// Writers use this as the common handoff format. The method validates that the buffer is large
    /// enough for the declared geometry and stride before reading each row.
    ///
    /// # Examples
    ///
    /// ```
    /// use betamax_core::media::{Frame, PixelFormat};
    ///
    /// # fn main() -> betamax_core::Result<()> {
    /// let frame = Frame {
    ///     width: 1,
    ///     height: 1,
    ///     stride: 4,
    ///     format: PixelFormat::Bgra8,
    ///     pixels: vec![1, 2, 3, 4],
    /// };
    ///
    /// assert_eq!(frame.rgba()?, vec![3, 2, 1, 4]);
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// Returns an error when the declared frame geometry overflows, when the row stride is too
    /// small, or when `pixels` does not contain enough bytes for `stride * height`.
    pub fn rgba(&self) -> Result<Vec<u8>> {
        let width = usize::try_from(self.width).into_diagnostic()?;
        let height = usize::try_from(self.height).into_diagnostic()?;
        let row_len = width
            .checked_mul(BYTES_PER_PIXEL)
            .ok_or_else(|| Error::new(DiagnosticCode::OutputTooLarge, "frame row is too wide"))?;
        let expected_len = self
            .stride
            .checked_mul(height)
            .ok_or_else(|| Error::new(DiagnosticCode::OutputTooLarge, "frame is too large"))?;
        if self.pixels.len() < expected_len {
            return Err(miette!(
                "frame buffer is too small: expected at least {expected_len} bytes, got {}",
                self.pixels.len()
            )
            .into());
        }

        let mut rgba = Vec::with_capacity(row_len * height);
        for row in self.pixels.chunks(self.stride).take(height) {
            let row = &row[..row_len];
            match self.format {
                PixelFormat::Rgba8 => rgba.extend_from_slice(row),
                PixelFormat::Bgra8 => {
                    for pixel in row.as_chunks::<4>().0 {
                        rgba.extend_from_slice(&[pixel[2], pixel[1], pixel[0], pixel[3]]);
                    }
                }
            }
        }
        Ok(rgba)
    }
}

/// Write a single PNG image.
///
/// The frame is validated and normalized through [`Frame::rgba`] before encoding. Parent
/// directories are created automatically. An existing file is replaced once encoding succeeds.
///
/// # Errors
///
/// Returns an error if the parent directory cannot be created, the file cannot be opened, the
/// frame cannot be converted to RGBA, or PNG encoding fails.
pub fn write_png(path: &Path, frame: &Frame) -> Result<()> {
    let rgba = frame.rgba()?;
    let mut output = OutputFile::create(path)?;
    let mut encoder = png::Encoder::new(&mut output, frame.width, frame.height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().into_diagnostic()?;
    writer.write_image_data(&rgba).into_diagnostic()?;
    writer.finish().into_diagnostic()?;
    output.commit()
}

/// Write a directory of numbered PNG frames.
///
/// The directory is created if needed and frames are named `00000.png`, `00001.png`, and so on.
///
/// Once every frame is written, frames that continue the numbering are removed, so a shorter
/// sequence does not end with frames from a longer earlier one. Other files are left alone.
///
/// # Errors
///
/// Returns an error if no frames are provided, the output directory cannot be created, any frame
/// cannot be written as PNG, or a leftover frame cannot be removed.
pub fn write_png_sequence(path: &Path, frames: &[(Frame, Duration)]) -> Result<()> {
    write_png_sequence_with_progress(path, frames, &mut NoMediaProgress)
}

/// Write a directory of numbered PNG frames, reporting progress after each frame.
///
/// See [`write_png_sequence`] for output behavior and error cases.
pub fn write_png_sequence_with_progress(
    path: &Path,
    frames: &[(Frame, Duration)],
    progress: &mut impl MediaProgressReporter,
) -> Result<()> {
    write_png_sequence_from(path, frames, progress)
}

/// Write a directory of numbered PNG frames from any [`FrameSource`].
pub(crate) fn write_png_sequence_from(
    path: &Path,
    frames: &(impl FrameSource + ?Sized),
    progress: &mut impl MediaProgressReporter,
) -> Result<()> {
    if frames.is_empty() {
        return Err(miette!("cannot write PNG sequence with no frames").into());
    }
    fs::create_dir_all(path)
        .into_diagnostic()
        .map_err(|error| error.wrap_err(format!("failed to create {}", path.display())))?;
    let total = frames.len();
    for index in 0..total {
        write_png(
            &path.join(png_sequence_frame(index)),
            &*frames.frame(index)?,
        )?;
        progress.report(MediaProgress {
            kind: MediaProgressKind::PngSequence,
            position: index + 1,
            total,
        });
    }
    remove_leftover_frames(path, total)
}

/// Remove the frames numbered from `first` up to the first gap.
///
/// They go last to first: an interrupted removal then leaves no gap to hide the rest next time.
fn remove_leftover_frames(directory: &Path, first: usize) -> Result<()> {
    let leftover: Vec<_> = (first..)
        .map(|index| directory.join(png_sequence_frame(index)))
        .take_while(|frame| frame.is_file())
        .collect();
    for frame in leftover.iter().rev() {
        fs::remove_file(frame)
            .into_diagnostic()
            .map_err(|error| error.wrap_err(format!("failed to remove {}", frame.display())))?;
    }
    Ok(())
}

/// File name of one frame in a PNG sequence directory.
pub(crate) fn png_sequence_frame(index: usize) -> String {
    format!("{index:0width$}.png", width = FRAME_INDEX_WIDTH)
}

/// Serialize a value as pretty JSON.
///
/// Pretty output is intentional because JSON state files are meant to be inspected and committed in
/// snapshot tests. Callers that need compact JSON can serialize [`crate::ghostty::TerminalState`]
/// directly.
///
/// # Examples
///
/// ```no_run
/// use serde::Serialize;
///
/// #[derive(Serialize)]
/// struct Snapshot {
///     text: &'static str,
/// }
///
/// # fn main() -> betamax_core::Result<()> {
/// betamax_core::media::write_json(
///     std::path::Path::new("/tmp/betamax-state.json"),
///     &Snapshot { text: "ready" },
/// )?;
/// # Ok(())
/// # }
/// ```
///
/// # Errors
///
/// Returns an error if the parent directory cannot be created, the file cannot be opened, or JSON
/// serialization fails.
pub fn write_json<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    let mut output = OutputFile::create(path)?;
    serde_json::to_writer_pretty(&mut output, value).into_diagnostic()?;
    output.commit()
}

/// Write an MP4 video through `ffmpeg`.
///
/// Video support is process-backed for now. The Rust side writes deterministic temporary PNG frames
/// and delegates encoding details to the user's installed `ffmpeg`. Captured durations, including
/// the last frame's hold, determine playback timing. Transitions and total duration are rounded to
/// the nearest output frame interval (at least one frame overall); very short states may be
/// dropped. `framerate` selects that output cadence, not the duration of each captured image.
///
/// # Errors
///
/// Returns an error if the frame list is empty, the rate is non-finite, `ffmpeg` is not on `PATH`,
/// temporary PNG or timeline creation fails, ffmpeg exits unsuccessfully, or cleanup of the
/// temporary frame directory fails after encoding.
pub fn write_mp4(path: &Path, frames: &[(Frame, Duration)], framerate: f64) -> Result<()> {
    write_video(path, frames, framerate, VideoFormat::Mp4)
}

/// Write an MP4 video through `ffmpeg`, reporting progress while writing temporary frames.
///
/// See [`write_mp4`] for output behavior and error cases.
pub fn write_mp4_with_progress(
    path: &Path,
    frames: &[(Frame, Duration)],
    framerate: f64,
    progress: &mut impl MediaProgressReporter,
) -> Result<()> {
    write_video_with_progress(path, frames, framerate, VideoFormat::Mp4, progress)
}

/// Write a WebM video through `ffmpeg`.
///
/// See [`write_mp4`] for the process-backed encoding tradeoff. WebM uses VP9-specific ffmpeg
/// arguments selected by the private video-format helper.
///
/// # Errors
///
/// Returns an error if the frame list is empty, the rate is non-finite, `ffmpeg` is not on `PATH`,
/// temporary PNG or timeline creation fails, ffmpeg exits unsuccessfully, or cleanup of the
/// temporary frame directory fails after encoding.
pub fn write_webm(path: &Path, frames: &[(Frame, Duration)], framerate: f64) -> Result<()> {
    write_video(path, frames, framerate, VideoFormat::Webm)
}

/// Write a WebM video through `ffmpeg`, reporting progress while writing temporary frames.
///
/// See [`write_webm`] for output behavior and error cases.
pub fn write_webm_with_progress(
    path: &Path,
    frames: &[(Frame, Duration)],
    framerate: f64,
    progress: &mut impl MediaProgressReporter,
) -> Result<()> {
    write_video_with_progress(path, frames, framerate, VideoFormat::Webm, progress)
}

/// Video container and codec preset selected from the requested output extension.
#[derive(Debug, Clone, Copy)]
pub(crate) enum VideoFormat {
    /// H.264-compatible MP4 output using ffmpeg's default video encoder.
    Mp4,
    /// VP9 WebM output with a quality-oriented constant-rate-factor preset.
    Webm,
}

impl VideoFormat {
    /// File extension used in error messages and temporary directory names.
    fn extension(self) -> &'static str {
        match self {
            Self::Mp4 => "mp4",
            Self::Webm => "webm",
        }
    }

    /// Format-specific ffmpeg arguments.
    ///
    /// Input frame sequence arguments are shared by both formats and are assembled by
    /// [`write_video_inner`]. VP9 keeps an alpha plane only when a frame needs one; H.264 has
    /// none, so MP4 flattens any transparency.
    fn args(self, alpha: bool) -> &'static [&'static str] {
        match self {
            Self::Mp4 => &["-pix_fmt", "yuv420p", "-movflags", "+faststart"],
            Self::Webm if alpha => &[
                "-c:v",
                "libvpx-vp9",
                "-pix_fmt",
                "yuva420p",
                "-b:v",
                "0",
                "-crf",
                WEBM_CRF,
            ],
            Self::Webm => &[
                "-c:v",
                "libvpx-vp9",
                "-pix_fmt",
                "yuv420p",
                "-b:v",
                "0",
                "-crf",
                WEBM_CRF,
            ],
        }
    }
}

/// Write a video by materializing temporary PNG frames and invoking ffmpeg.
///
/// This is intentionally not streamed to stdin yet. The temporary sequence is slower and uses more
/// disk, but it is simple to debug and works with both MP4 and WebM encoders.
///
/// Cleanup is attempted after encoding. If encoding succeeds but temporary directory removal fails,
/// the cleanup error is returned because leftover frame directories can become large during
/// repeated example generation.
fn write_video(
    path: &Path,
    frames: &[(Frame, Duration)],
    framerate: f64,
    format: VideoFormat,
) -> Result<()> {
    write_video_with_progress(path, frames, framerate, format, &mut NoMediaProgress)
}

pub(crate) fn write_video_with_progress(
    path: &Path,
    frames: &(impl FrameSource + ?Sized),
    framerate: f64,
    format: VideoFormat,
    progress: &mut impl MediaProgressReporter,
) -> Result<()> {
    if frames.is_empty() {
        return Err(miette!(
            "cannot write {} with no frames",
            format.extension().to_uppercase()
        )
        .into());
    }
    if !framerate.is_finite() {
        return Err(Error::new(
            DiagnosticCode::InvalidSetting,
            "video framerate must be finite".to_string(),
        ));
    }
    let ffmpeg = which("ffmpeg").ok_or_else(|| {
        Error::new(
            DiagnosticCode::FfmpegNotFound,
            format!(
                "{} output requires ffmpeg on PATH",
                format.extension().to_uppercase()
            ),
        )
    })?;
    let output = OutputFile::create(path)?;
    let temp_dir = std::env::temp_dir().join(format!(
        "betamax-{}-{}-{}-{}",
        format.extension(),
        std::process::id(),
        VIDEO_TEMP_COUNTER.fetch_add(1, Ordering::Relaxed),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    fs::create_dir_all(&temp_dir).into_diagnostic()?;
    let result = write_video_inner(
        &output, frames, framerate, format, &ffmpeg, &temp_dir, progress,
    );
    let cleanup = fs::remove_dir_all(&temp_dir).into_diagnostic();
    result?;
    cleanup?;
    output.commit()
}

/// Ensure the parent directory for a file output exists.
///
/// Relative paths in the current directory have no parent to create and are accepted as-is.
pub(crate) fn ensure_parent_dir(path: &Path) -> Result<()> {
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        fs::create_dir_all(parent)
            .into_diagnostic()
            .map_err(|error| error.wrap_err(format!("failed to create {}", parent.display())))?;
    }
    Ok(())
}

/// Perform the ffmpeg invocation for video output.
///
/// `framerate` is clamped to at least 1 FPS because ffmpeg rejects zero or negative rates and the
/// runner already handles playback speed before this point.
fn write_video_inner(
    output_file: &OutputFile,
    frames: &(impl FrameSource + ?Sized),
    framerate: f64,
    format: VideoFormat,
    ffmpeg: &Path,
    temp_dir: &Path,
    progress: &mut impl MediaProgressReporter,
) -> Result<()> {
    let total = frames.len();
    let mut alpha = false;
    for index in 0..total {
        let frame = frames.frame(index)?;
        let rgba = frame.rgba()?;
        alpha = alpha
            || rgba
                .as_chunks::<BYTES_PER_PIXEL>()
                .0
                .iter()
                .any(|p| p[3] < u8::MAX);
        write_png(
            &temp_dir.join(format!(
                "frame-{index:0width$}.png",
                width = FRAME_INDEX_WIDTH
            )),
            &frame,
        )?;
        progress.report(MediaProgress {
            kind: MediaProgressKind::VideoFrames,
            position: index + 1,
            total,
        });
    }
    let timeline = temp_dir.join("frames.ffconcat");
    write_video_timeline(&timeline, frames)?;
    let framerate = format!(
        "{:.precision$}",
        framerate.max(MIN_VIDEO_FRAMERATE),
        precision = VIDEO_FRAMERATE_PRECISION
    );
    let mut command = Command::new(ffmpeg);
    command
        .args(["-y", "-f", "concat", "-safe", "0", "-i"])
        .arg(&timeline)
        .arg("-vf")
        .arg(format!("fps={framerate}:round=near:eof_action=pass"));
    // Let the EOF timestamp round upward so even subframe clips produce a frame, then cap
    // the result at the nearest whole output interval to exclude the timeline sentinel.
    let rate: f64 = framerate.parse().into_diagnostic()?;
    let duration = frames.duration();
    let output_frames = (duration.as_secs_f64() * rate).round().max(1.0);
    command
        .arg("-frames:v")
        .arg(format!("{output_frames:.0}"))
        .args(format.args(alpha))
        .arg(output_file.staging_path());
    let output = command
        .output()
        .into_diagnostic()
        .map_err(|error| error.wrap_err("failed to run ffmpeg for video output"))?;
    if !output.status.success() {
        let mut message = Vec::new();
        message.write_all(&output.stderr).into_diagnostic()?;
        message.write_all(&output.stdout).into_diagnostic()?;
        return Err(Error::new(
            DiagnosticCode::FfmpegFailed,
            format!(
                "ffmpeg failed while writing {}: {}",
                output_file.path().display(),
                String::from_utf8_lossy(&message).trim()
            ),
        ));
    }
    Ok(())
}

/// Describe image dwell times without expanding coalesced frames on disk.
///
/// PNG's default 25 Hz demuxer clock would round timestamps before output resampling. Use a
/// microsecond clock and round cumulative boundaries so sub-microsecond errors do not accumulate.
/// The repeated last image establishes its end timestamp; the output frame limit excludes it.
fn write_video_timeline(path: &Path, frames: &(impl FrameSource + ?Sized)) -> Result<()> {
    let mut file = BufWriter::new(File::create(path).into_diagnostic()?);
    writeln!(file, "ffconcat version 1.0").into_diagnostic()?;
    let mut elapsed = Duration::ZERO;
    let mut previous_micros = 0;
    for index in 0..frames.len() {
        elapsed += frames.delay(index);
        let micros = (elapsed.as_nanos() + 500) / 1000;
        let hold = micros - previous_micros;
        writeln!(
            file,
            "file frame-{index:05}.png\noption framerate 1000000\nduration {}.{:06}",
            hold / 1_000_000,
            hold % 1_000_000,
        )
        .into_diagnostic()?;
        previous_micros = micros;
    }
    writeln!(
        file,
        "file frame-{:05}.png\noption framerate 1000000",
        frames.len() - 1,
    )
    .into_diagnostic()?;
    file.flush().into_diagnostic()?;
    Ok(())
}

/// Search `PATH` for a program.
///
/// This helper intentionally mirrors the loose preflight checks elsewhere in the crate: it only
/// checks for a file at the joined path and leaves platform-specific executability failures to the
/// eventual process spawn.
fn which(program: &str) -> Option<PathBuf> {
    let paths = std::env::var_os("PATH")?;
    std::env::split_paths(&paths)
        .map(|path| path.join(program))
        .find(|path| path.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shorter_sequence_removes_only_frames_that_continue_it() -> Result<()> {
        let frame = |width| Frame {
            width,
            height: 1,
            stride: 4,
            format: PixelFormat::Rgba8,
            pixels: vec![0; 4],
        };
        let hold = Duration::from_millis(100);
        let dir = std::env::temp_dir().join(format!("betamax-leftover-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        write_png_sequence(&dir, &vec![(frame(1), hold); 5])?;
        for other in ["notes.txt", "5.png", "00009.png"] {
            fs::write(dir.join(other), "not from this sequence").unwrap();
        }
        let names = || {
            let mut names: Vec<_> = fs::read_dir(&dir)
                .unwrap()
                .map(|entry| entry.unwrap().file_name().into_string().unwrap())
                .collect();
            names.sort();
            names
        };

        // PNG has no zero-width images, so this sequence fails at its second frame.
        let before = names();
        assert!(write_png_sequence(&dir, &[(frame(1), hold), (frame(0), hold)]).is_err());
        assert_eq!(names(), before);

        write_png_sequence(&dir, &vec![(frame(1), hold); 2])?;
        assert_eq!(
            names(),
            ["00000.png", "00001.png", "00009.png", "5.png", "notes.txt"]
        );
        fs::remove_dir_all(&dir).unwrap();
        Ok(())
    }

    #[test]
    fn converts_bgra_to_rgba() -> Result<()> {
        let frame = Frame {
            width: 1,
            height: 1,
            stride: 4,
            format: PixelFormat::Bgra8,
            pixels: vec![1, 2, 3, 4],
        };
        assert_eq!(frame.rgba()?, vec![3, 2, 1, 4]);
        Ok(())
    }

    #[test]
    fn webm_keeps_an_alpha_plane_only_when_frames_need_one() {
        assert!(VideoFormat::Webm.args(true).contains(&"yuva420p"));
        assert!(VideoFormat::Webm.args(false).contains(&"yuv420p"));
        assert!(VideoFormat::Mp4.args(true).contains(&"yuv420p"));
    }

    #[test]
    fn missing_program_lookup_returns_none() {
        assert!(which("betamax-definitely-not-installed").is_none());
    }

    #[test]
    fn png_sequence_writer_reports_frame_progress() -> Result<()> {
        let path = temp_path("betamax-progress-frames");
        let frames = test_frames();
        let mut progress = RecordingProgress::default();

        write_png_sequence_with_progress(&path, &frames, &mut progress)?;

        assert_eq!(
            progress.events,
            vec![
                MediaProgress {
                    kind: MediaProgressKind::PngSequence,
                    position: 1,
                    total: 2,
                },
                MediaProgress {
                    kind: MediaProgressKind::PngSequence,
                    position: 2,
                    total: 2,
                },
            ]
        );
        let _ = fs::remove_dir_all(path);
        Ok(())
    }

    pub(super) fn test_frames() -> Vec<(Frame, Duration)> {
        vec![
            (
                Frame {
                    width: 1,
                    height: 1,
                    stride: 4,
                    format: PixelFormat::Rgba8,
                    pixels: vec![255, 0, 0, 255],
                },
                Duration::from_millis(20),
            ),
            (
                Frame {
                    width: 1,
                    height: 1,
                    stride: 4,
                    format: PixelFormat::Rgba8,
                    pixels: vec![0, 0, 255, 255],
                },
                Duration::from_millis(20),
            ),
        ]
    }

    pub(super) fn temp_path(name: &str) -> PathBuf {
        let suffix = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |duration| duration.as_nanos());
        std::env::temp_dir().join(format!("{}-{suffix}-{name}", std::process::id(),))
    }

    #[derive(Debug, Default)]
    pub(super) struct RecordingProgress {
        pub(super) events: Vec<MediaProgress>,
    }

    impl MediaProgressReporter for RecordingProgress {
        fn report(&mut self, progress: MediaProgress) {
            self.events.push(progress);
        }
    }
}
