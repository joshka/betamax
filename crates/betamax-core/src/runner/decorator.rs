//! Decorating frames on a background thread while the tape still runs.
//!
//! Decorating a frame (margin, window, captions, key labels, pointer) costs several milliseconds,
//! so decorating every frame after the last command made long recordings wait seconds at the end.
//! With CPUs to spare, a worker decorates and compresses each frame as it is captured instead.
//! The capture loop only hands frames over: the queue has no limit, so a slow worker never slows
//! recording. It runs at low priority, so the recorded program and the capture loop come first.
//!
//! Decoration depends only on a frame's pixels and presentation state, never on its hold or its
//! place in the loop, so frames decorated early are the same as frames decorated at the end.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Sender};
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
    sender: Option<Sender<Job>>,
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
        let (sender, receiver) = mpsc::channel::<Job>();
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

    /// Queue a frame, returning its index in [`Self::finish`]'s result.
    ///
    /// Never blocks. If the worker has stopped on an error, the frame is dropped and the error is
    /// reported by [`Self::finish`].
    pub(super) fn send(&mut self, job: Job) -> usize {
        if let Some(sender) = &self.sender {
            // A send fails only when the worker has stopped, whose error `finish` returns.
            let _ = sender.send(job);
        }
        self.sent += 1;
        self.sent - 1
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
    #[cfg(not(any(target_vendor = "apple", target_os = "linux")))]
    let _ = priority;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_machines_decorate_after_the_run() {
        assert_eq!(DecorateMode::from_cpus(1), DecorateMode::After);
        assert_eq!(DecorateMode::from_cpus(3), DecorateMode::After);
        assert_eq!(DecorateMode::from_cpus(4), DecorateMode::During);
        assert_eq!(DecorateMode::from_cpus(12), DecorateMode::During);
    }
}
