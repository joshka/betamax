//! Decorating frames on a background thread while the tape still runs.
//!
//! Decorating a frame (margin, window, captions, key labels, pointer) costs several milliseconds,
//! so decorating every frame after the last command made long recordings wait seconds at the end.
//! With CPUs to spare, a worker decorates and compresses each frame as it is captured instead.
//! A short queue absorbs bursts. When it fills, capture compresses the frame for later decoration
//! instead of waiting for the low-priority worker while the recorded program writes to the PTY.
//!
//! Decoration depends only on a frame's pixels and presentation state, never on its hold or its
//! place in the loop, so frames decorated early are the same as frames decorated at the end.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, SyncSender};
use std::sync::Arc;
use std::thread::{self, JoinHandle};

use libghostty_vt::color::Rgb as RgbColor;
use miette::miette;

use super::caption::CaptionRenderer;
use super::mouse_pointer::PointerFrame;
use super::presentation::{Presentation, WindowContent};
use crate::media::{Frame, FrameMemory, FramePacker, PackedFrame};
use crate::Result;

/// Variable that chooses when frames are decorated: `during` or `after` the tape runs.
pub(super) const ENCODE_VARIABLE: &str = "BETAMAX_ENCODE";

/// Fewest CPUs that decorate during the run by default. With fewer, a worker would compete with
/// the recorded program and the capture loop.
const MIN_PARALLEL_CPUS: usize = 4;
/// CPUs left for the recorded program and capture loops when sizing the worker count.
const RESERVED_CPUS: usize = 2;

/// Four waiting frames cost about 15 MiB at 1200 × 800 RGBA, independent of tape length.
/// The worker also holds the frame it is decorating.
const QUEUE_CAPACITY: usize = 4;

/// Workers running in this process, so parallel runs share the spare CPUs.
static ACTIVE_WORKERS: AtomicUsize = AtomicUsize::new(0);

/// When frames are decorated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum DecorateMode {
    /// On a worker while the tape runs, when CPUs allow.
    During,
    /// After the last command, on the runner thread.
    After,
}

impl DecorateMode {
    /// Read [`ENCODE_VARIABLE`]; unset decides from the CPU count.
    ///
    /// # Errors
    ///
    /// Returns an error naming the variable when its value is not `during` or `after`.
    pub(super) fn from_env() -> Result<Self> {
        match std::env::var(ENCODE_VARIABLE) {
            Err(_) => Ok(Self::from_cpus(cpus())),
            Ok(value) => match value.trim().to_ascii_lowercase().as_str() {
                "during" => Ok(Self::During),
                "after" => Ok(Self::After),
                _ => Err(
                    miette!("{ENCODE_VARIABLE} must be `during` or `after`, not {value:?}").into(),
                ),
            },
        }
    }

    fn from_cpus(cpus: usize) -> Self {
        if cpus >= MIN_PARALLEL_CPUS {
            Self::During
        } else {
            Self::After
        }
    }
}

fn cpus() -> usize {
    thread::available_parallelism().map_or(1, |cpus| cpus.get())
}

/// One captured frame and the presentation state to decorate it with.
#[derive(Debug)]
pub(super) struct Job {
    pub(super) frame: Arc<Frame>,
    pub(super) caption: Option<String>,
    pub(super) keyboard_overlay_labels: Vec<String>,
    pub(super) window_title: Option<String>,
    pub(super) background: Option<RgbColor>,
    pub(super) pointer: Option<PointerFrame>,
}

/// A background thread that decorates and compresses frames in the order it receives them.
pub(super) struct Decorator {
    sender: Option<SyncSender<Job>>,
    /// Set once the tape has finished, so the worker catches up at normal priority.
    finishing: Arc<AtomicBool>,
    worker: Option<JoinHandle<Result<Vec<PackedFrame>>>>,
    /// Frames sent so far, which is each frame's index in the result.
    sent: usize,
}

impl std::fmt::Debug for Decorator {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Decorator")
            .field("sent", &self.sent)
            .finish_non_exhaustive()
    }
}

impl Decorator {
    /// Start a worker when `mode` and the CPUs other runs leave allow one.
    ///
    /// Returns `None` to decorate after the run instead. With `During` forced, a worker always
    /// starts; with the default, workers are capped at the CPUs beyond [`RESERVED_CPUS`].
    pub(super) fn start(
        mode: DecorateMode,
        forced: bool,
        presentation: &Presentation,
        memory: &FrameMemory,
    ) -> Option<Self> {
        if mode == DecorateMode::After {
            return None;
        }
        let limit = if forced {
            usize::MAX
        } else {
            cpus().saturating_sub(RESERVED_CPUS).max(1)
        };
        if ACTIVE_WORKERS.fetch_add(1, Ordering::AcqRel) >= limit {
            ACTIVE_WORKERS.fetch_sub(1, Ordering::AcqRel);
            return None;
        }
        let presentation = presentation.clone();
        let memory = memory.clone();
        let (sender, receiver) = mpsc::sync_channel::<Job>(QUEUE_CAPACITY);
        let finishing = Arc::new(AtomicBool::new(false));
        let worker_finishing = Arc::clone(&finishing);
        let worker = thread::Builder::new()
            .name("betamax-decorate".into())
            .spawn(move || {
                let _slot = WorkerSlot;
                set_priority(Priority::Background);
                let mut boosted = false;
                let mut renderer = CaptionRenderer::new();
                let mut packer = FramePacker::new(memory);
                let mut frames = Vec::new();
                for job in receiver {
                    if !boosted && worker_finishing.load(Ordering::Acquire) {
                        set_priority(Priority::Normal);
                        boosted = true;
                    }
                    let decorated = presentation.decorate_frame_with_overlay_renderer(
                        &job.frame,
                        job.caption.as_deref(),
                        &job.keyboard_overlay_labels,
                        &mut renderer,
                        WindowContent {
                            title: job.window_title.as_deref(),
                            background: job.background,
                        },
                        job.pointer.as_ref(),
                    )?;
                    frames.push(packer.pack(decorated));
                }
                Ok(frames)
            });
        let worker = match worker {
            Ok(worker) => worker,
            Err(error) => {
                ACTIVE_WORKERS.fetch_sub(1, Ordering::AcqRel);
                tracing::debug!(%error, "could not start the decorating thread; decorating after the run");
                return None;
            }
        };
        Some(Self {
            sender: Some(sender),
            finishing,
            worker: Some(worker),
            sent: 0,
        })
    }

    /// Return the worker result index, or `None` to pack this frame on the capture thread.
    ///
    /// A disconnected worker reports its error or panic through [`Self::finish`].
    pub(super) fn try_send(&mut self, job: Job) -> Option<usize> {
        self.sender.as_ref()?.try_send(job).ok()?;
        let index = self.sent;
        self.sent += 1;
        Some(index)
    }

    /// Wait for every queued frame and return them decorated, in the order they were sent.
    ///
    /// # Errors
    ///
    /// Returns the first decoration error, or an error if the worker panicked.
    pub(super) fn finish(mut self) -> Result<Vec<PackedFrame>> {
        self.finishing.store(true, Ordering::Release);
        self.sender = None;
        let worker = self.worker.take().expect("decorator finished once");
        let frames = worker
            .join()
            .map_err(|_| miette!("the frame decorating thread panicked"))??;
        if frames.len() != self.sent {
            return Err(miette!("the frame decorating thread lost frames").into());
        }
        Ok(frames)
    }
}

impl Drop for Decorator {
    /// A run that ends early, such as a failed tape, stops the worker before returning.
    fn drop(&mut self) {
        self.sender = None;
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

/// Releases a worker's place in [`ACTIVE_WORKERS`] however the worker ends.
struct WorkerSlot;

impl Drop for WorkerSlot {
    fn drop(&mut self) {
        ACTIVE_WORKERS.fetch_sub(1, Ordering::AcqRel);
    }
}

/// Scheduling class for the decorating thread.
#[derive(Clone, Copy)]
enum Priority {
    /// While the tape runs: after the recorded program and the capture loop.
    Background,
    /// Once the tape has finished and the outputs wait on the remaining frames.
    Normal,
}

/// Set the calling thread's scheduling class.
fn set_priority(priority: Priority) {
    #[cfg(target_vendor = "apple")]
    {
        let class = match priority {
            Priority::Background => nix::libc::qos_class_t::QOS_CLASS_UTILITY,
            Priority::Normal => nix::libc::qos_class_t::QOS_CLASS_USER_INITIATED,
        };
        // SAFETY: sets the calling thread's own QoS class; no pointers or shared state.
        let status = unsafe { nix::libc::pthread_set_qos_class_self_np(class, 0) };
        if status != 0 {
            tracing::debug!(status, "could not change the decorating thread's priority");
        }
    }
    #[cfg(target_os = "linux")]
    {
        let niceness = match priority {
            Priority::Background => 10,
            // An unprivileged thread cannot lower its niceness again, so it stays at 10.
            Priority::Normal => return,
        };
        // SAFETY: `gettid` has no preconditions, and `setpriority` on the calling thread's own id
        // only changes its niceness.
        let status = unsafe {
            let tid = nix::libc::gettid();
            nix::libc::setpriority(nix::libc::PRIO_PROCESS, tid as nix::libc::id_t, niceness)
        };
        if status != 0 {
            tracing::debug!(status, "could not change the decorating thread's priority");
        }
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Threading::{
            GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL,
            THREAD_PRIORITY_NORMAL,
        };

        let level = match priority {
            Priority::Background => THREAD_PRIORITY_BELOW_NORMAL,
            Priority::Normal => THREAD_PRIORITY_NORMAL,
        };
        // SAFETY: the handle names the calling thread, is always valid, and needs no closing.
        let succeeded = unsafe { SetThreadPriority(GetCurrentThread(), level) } != 0;
        if !succeeded {
            tracing::debug!("could not change the decorating thread's priority");
        }
    }
    #[cfg(not(any(target_vendor = "apple", target_os = "linux", windows)))]
    let _ = priority;
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::media::PixelFormat;
    use crate::runner::capture::{append_visible_frame, CaptureState, KeptFrame};
    use crate::runner::Settings;
    use crate::tape::Tape;

    #[test]
    fn small_machines_decorate_after_the_run() {
        assert_eq!(DecorateMode::from_cpus(1), DecorateMode::After);
        assert_eq!(DecorateMode::from_cpus(3), DecorateMode::After);
        assert_eq!(DecorateMode::from_cpus(4), DecorateMode::During);
        assert_eq!(DecorateMode::from_cpus(12), DecorateMode::During);
    }

    #[test]
    fn stalled_worker_defers_overflow_and_resumes_in_order() {
        let settings =
            Settings::from_tape(&Tape::parse("Set Width 320\nSet Height 240").unwrap()).unwrap();
        let presentation = &settings.presentation;
        let memory = FrameMemory::default();
        let mut decorator =
            Decorator::start(DecorateMode::During, true, presentation, &memory).unwrap();
        // Hold the first job until the second has overflowed, regardless of scheduling.
        let (sender, receiver) = mpsc::sync_channel(1);
        let worker = decorator.sender.replace(sender).unwrap();
        let mut capture = CaptureState {
            decorator: Some(decorator),
            packer: FramePacker::new(memory.clone()),
            ..Default::default()
        };
        let width = presentation.terminal_canvas_width();
        let height = presentation.terminal_canvas_height();
        let frame = |red| Frame {
            width,
            height,
            stride: width as usize * 4,
            format: PixelFormat::Rgba8,
            pixels: [red, 0, 0, 255].repeat((width * height) as usize),
        };
        let delay = Duration::from_millis(20);
        append_visible_frame(&mut capture, frame(10), delay);
        append_visible_frame(&mut capture, frame(20), delay);
        append_visible_frame(&mut capture, frame(20), delay);
        worker.send(receiver.try_recv().unwrap()).unwrap();
        append_visible_frame(&mut capture, frame(30), delay);
        append_visible_frame(&mut capture, frame(30), delay);
        worker.send(receiver.try_recv().unwrap()).unwrap();
        drop(worker);
        assert_eq!(capture.frames.len(), 3);
        assert!(matches!(capture.frames[0].0.frame, KeptFrame::Sent(0)));
        assert!(matches!(capture.frames[1].0.frame, KeptFrame::Raw(_)));
        assert!(matches!(capture.frames[2].0.frame, KeptFrame::Sent(1)));

        // A loop offset puts the second worker result ahead of the first.
        capture.frames.rotate_right(1);
        let ready = capture.decorator.take().unwrap().finish().unwrap();
        let output = presentation
            .decorate_captured_frames(capture.frames, ready, &memory)
            .unwrap()
            .to_vec();
        assert_eq!(output.len(), 3);
        for ((actual, hold), (red, ticks)) in output.iter().zip([(30, 2), (10, 1), (20, 2)]) {
            let expected = presentation
                .decorate_frame_with_overlays(&frame(red), None, &[])
                .unwrap();
            assert_eq!(*hold, delay * ticks);
            assert!(actual.pixels == expected.pixels);
        }
    }

    #[test]
    fn disconnected_worker_reports_its_error_at_finish() {
        let (sender, receiver) = mpsc::sync_channel(1);
        drop(receiver);
        let decorator = Decorator {
            sender: Some(sender),
            finishing: Arc::new(AtomicBool::new(false)),
            worker: Some(thread::spawn(|| Err(miette!("decoration failed").into()))),
            sent: 0,
        };
        let mut capture = CaptureState {
            decorator: Some(decorator),
            ..Default::default()
        };
        let frame = Frame {
            width: 1,
            height: 1,
            stride: 4,
            format: PixelFormat::Rgba8,
            pixels: vec![0; 4],
        };
        append_visible_frame(&mut capture, frame, Duration::from_millis(20));
        assert!(matches!(capture.frames[0].0.frame, KeptFrame::Raw(_)));
        assert_eq!(
            capture
                .decorator
                .take()
                .unwrap()
                .finish()
                .unwrap_err()
                .to_string(),
            "decoration failed"
        );
    }
}
