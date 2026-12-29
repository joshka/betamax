//! Where compressed frames live: in memory up to a budget, then in a temporary file.
//!
//! Compressed frames are small for ordinary recordings, but output that compresses badly (video
//! playing in the terminal, noise, large changing images) still grows with the recording. Every
//! run in a process shares one memory budget, because tests often run several tapes at once.
//! Once compressed frames pass it, the run that pushed them over moves its oldest strips to a
//! temporary file, which is deleted from the directory as soon as it is created, so it is gone
//! when the run ends however it ends. Past a per-run disk cap the run fails rather than fill the
//! disk.

use std::collections::VecDeque;
use std::fs::{self, File, OpenOptions};
#[cfg(windows)]
use std::io;
#[cfg(unix)]
use std::os::unix::fs::FileExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak};

use miette::miette;

use crate::{DiagnosticCode, Error, Result};

/// Variable that sets the memory budget for compressed frames, shared by every run in a process.
pub(crate) const MEMORY_VARIABLE: &str = "BETAMAX_FRAME_MEMORY";
/// Variable that sets how much of a run's compressed frames may go to a temporary file.
pub(crate) const DISK_VARIABLE: &str = "BETAMAX_FRAME_DISK";

/// Largest default memory budget: 1 GiB.
const DEFAULT_MEMORY_LIMIT: u64 = 1 << 30;
/// Share of physical memory the default budget may use, in percent.
const DEFAULT_MEMORY_PERCENT: u64 = 10;
/// Default disk cap per run: 4 GiB.
const DEFAULT_DISK_LIMIT: u64 = 4 << 30;

/// Compressed frame bytes held in memory by every run in this process.
static IN_MEMORY: AtomicUsize = AtomicUsize::new(0);
/// Keeps temporary file names unique within the process.
static SPILL_COUNTER: AtomicU64 = AtomicU64::new(0);

/// The memory budget and disk cap a run's frames are kept within.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FrameLimits {
    /// Compressed bytes all runs may hold in memory before the one adding frames spills.
    pub(crate) memory: u64,
    /// Compressed bytes one run may write to its temporary file.
    pub(crate) disk: u64,
}

impl FrameLimits {
    /// Read the limits from [`MEMORY_VARIABLE`] and [`DISK_VARIABLE`], with defaults for those
    /// not set: the smaller of 1 GiB and a tenth of physical memory, and 4 GiB.
    ///
    /// # Errors
    ///
    /// Returns an error naming the variable when a value is not a size such as `512MB`.
    pub(crate) fn from_env() -> Result<Self> {
        let read = |name: &str, default: u64| -> Result<u64> {
            match std::env::var(name) {
                Ok(value) => parse_size(&value).ok_or_else(|| {
                    miette!("{name} must be a size such as 512MB or 2GB, not {value:?}").into()
                }),
                Err(_) => Ok(default),
            }
        };
        let default_memory = physical_memory().map_or(DEFAULT_MEMORY_LIMIT, |bytes| {
            (bytes / 100 * DEFAULT_MEMORY_PERCENT).min(DEFAULT_MEMORY_LIMIT)
        });
        Ok(Self {
            memory: read(MEMORY_VARIABLE, default_memory)?,
            disk: read(DISK_VARIABLE, DEFAULT_DISK_LIMIT)?,
        })
    }
}

impl Default for FrameLimits {
    /// Limits that never spill, for frames outside a run.
    fn default() -> Self {
        Self {
            memory: u64::MAX,
            disk: 0,
        }
    }
}

/// Parse a size: a whole or decimal number with an optional unit, B, KB, MB or GB, in powers of
/// 1024. Case and a space before the unit are ignored.
fn parse_size(value: &str) -> Option<u64> {
    let value = value.trim().to_ascii_uppercase();
    let split = value
        .find(|c: char| !c.is_ascii_digit() && c != '.')
        .unwrap_or(value.len());
    let (number, unit) = value.split_at(split);
    let scale: u64 = match unit.trim().trim_end_matches("IB").trim_end_matches('B') {
        "" => 1,
        "K" => 1 << 10,
        "M" => 1 << 20,
        "G" => 1 << 30,
        _ => return None,
    };
    let number: f64 = number.parse().ok()?;
    (number.is_finite() && number >= 0.0).then_some((number * scale as f64) as u64)
}

/// Physical memory in bytes, when the system reports it.
#[cfg(windows)]
fn physical_memory() -> Option<u64> {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

    let mut status = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    // SAFETY: `status` is a valid, writable structure whose length field is set as required.
    let succeeded = unsafe { GlobalMemoryStatusEx(&mut status) } != 0;
    succeeded.then_some(status.ullTotalPhys)
}

/// Physical memory in bytes, when the system reports it.
#[cfg(unix)]
fn physical_memory() -> Option<u64> {
    // SAFETY: `sysconf` only reads system configuration and has no preconditions.
    let (pages, page_size) = unsafe {
        (
            nix::libc::sysconf(nix::libc::_SC_PHYS_PAGES),
            nix::libc::sysconf(nix::libc::_SC_PAGESIZE),
        )
    };
    let pages = u64::try_from(pages).ok().filter(|&pages| pages > 0)?;
    let page_size = u64::try_from(page_size).ok().filter(|&size| size > 0)?;
    pages.checked_mul(page_size)
}

/// Positioned reads and writes with the names Unix's `FileExt` uses.
///
/// Windows moves the file's cursor too, which is harmless because every access gives its offset.
#[cfg(windows)]
trait FileExt {
    fn read_exact_at(&self, buffer: &mut [u8], offset: u64) -> io::Result<()>;
    fn write_all_at(&self, buffer: &[u8], offset: u64) -> io::Result<()>;
}

#[cfg(windows)]
impl FileExt for File {
    fn read_exact_at(&self, mut buffer: &mut [u8], mut offset: u64) -> io::Result<()> {
        while !buffer.is_empty() {
            match std::os::windows::fs::FileExt::seek_read(self, buffer, offset) {
                Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
                Ok(len) => {
                    buffer = &mut buffer[len..];
                    offset += len as u64;
                }
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }

    fn write_all_at(&self, mut buffer: &[u8], mut offset: u64) -> io::Result<()> {
        while !buffer.is_empty() {
            match std::os::windows::fs::FileExt::seek_write(self, buffer, offset) {
                Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
                Ok(len) => {
                    buffer = &buffer[len..];
                    offset += len as u64;
                }
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }
}

/// One compressed strip, in memory or in the run's temporary file.
#[derive(Debug)]
pub(crate) struct Strip {
    location: Mutex<Location>,
    /// The run's file, for reading the strip back once it has spilled.
    memory: Arc<Shared>,
}

#[derive(Debug)]
enum Location {
    Memory(Box<[u8]>),
    Disk { offset: u64, len: usize },
}

impl Strip {
    /// Read the compressed bytes and pass them to `read`.
    pub(crate) fn with_bytes<T>(&self, read: impl FnOnce(&[u8]) -> Result<T>) -> Result<T> {
        let location = self.location.lock().expect("strip lock poisoned");
        match &*location {
            Location::Memory(bytes) => read(bytes),
            Location::Disk { offset, len } => {
                let file = self
                    .memory
                    .file
                    .get()
                    .expect("a spilled strip has a temporary file");
                let mut bytes = vec![0; *len];
                file.read_exact_at(&mut bytes, *offset)
                    .map_err(|error| miette!("failed to read a frame back from disk: {error}"))?;
                drop(location);
                read(&bytes)
            }
        }
    }

    /// Compressed length, wherever the strip is.
    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        match &*self.location.lock().unwrap() {
            Location::Memory(bytes) => bytes.len(),
            Location::Disk { len, .. } => *len,
        }
    }

    #[cfg(test)]
    fn on_disk(&self) -> bool {
        matches!(*self.location.lock().unwrap(), Location::Disk { .. })
    }
}

impl Drop for Strip {
    fn drop(&mut self) {
        if let Ok(Location::Memory(bytes)) = self.location.get_mut().map(|location| &*location) {
            IN_MEMORY.fetch_sub(bytes.len(), Ordering::Relaxed);
        }
    }
}

/// A run's frame storage: its limits, its oldest strips first, and its temporary file.
///
/// Clones share the same storage, so the captured and decorated frames of one run spill together.
#[derive(Debug, Clone, Default)]
pub(crate) struct FrameMemory {
    shared: Arc<Shared>,
}

#[derive(Debug, Default)]
struct Shared {
    limits: FrameLimits,
    state: Mutex<SpillState>,
    file: OnceLock<File>,
}

#[derive(Debug, Default)]
struct SpillState {
    /// Strips still in memory, oldest first; dropped ones are skipped.
    queue: VecDeque<Weak<Strip>>,
    /// Bytes written to the temporary file.
    written: u64,
    /// Set by the first spill, until [`FrameMemory::take_first_spill`] reports it.
    first_spill: Option<Spill>,
    /// Whether the run has spilled at all, so the first spill is reported once.
    spilled: bool,
    /// Why spilling failed, kept until [`FrameMemory::check`] reports it.
    failure: Option<String>,
}

/// What the first spill of a run reports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Spill {
    /// The memory budget that was passed.
    pub(crate) budget: u64,
    /// Directory of the temporary file.
    pub(crate) directory: PathBuf,
}

impl FrameMemory {
    /// Storage within `limits`.
    pub(crate) fn new(limits: FrameLimits) -> Self {
        Self {
            shared: Arc::new(Shared {
                limits,
                ..Shared::default()
            }),
        }
    }

    /// Keep newly compressed `bytes` as a strip, moving older strips to disk if this passes the
    /// memory budget.
    ///
    /// A failure to spill does not fail here, so frames can be added anywhere; the run reports it
    /// at its next [`Self::check`].
    pub(crate) fn store(&self, bytes: Vec<u8>) -> Arc<Strip> {
        IN_MEMORY.fetch_add(bytes.len(), Ordering::Relaxed);
        let strip = Arc::new(Strip {
            location: Mutex::new(Location::Memory(bytes.into_boxed_slice())),
            memory: Arc::clone(&self.shared),
        });
        let mut state = self
            .shared
            .state
            .lock()
            .expect("frame memory lock poisoned");
        state.queue.push_back(Arc::downgrade(&strip));
        if state.failure.is_none() {
            if let Err(error) = self.spill_over_budget(&mut state) {
                state.failure = Some(error);
            }
        }
        strip
    }

    /// Move this run's oldest strips to disk until every run's strips fit the budget again, or
    /// this run has none left in memory.
    fn spill_over_budget(&self, state: &mut SpillState) -> std::result::Result<(), String> {
        let limits = self.shared.limits;
        while IN_MEMORY.load(Ordering::Relaxed) as u64 > limits.memory {
            let Some(strip) = state.queue.pop_front() else {
                return Ok(());
            };
            let Some(strip) = strip.upgrade() else {
                continue;
            };
            let mut location = strip.location.lock().expect("strip lock poisoned");
            let Location::Memory(bytes) = &*location else {
                continue;
            };
            let len = bytes.len();
            if state.written + len as u64 > limits.disk {
                return Err(format!(
                    "recorded frames need more than {} on disk after filling {} of memory; set {DISK_VARIABLE} or {MEMORY_VARIABLE} higher, or record less",
                    describe_size(limits.disk),
                    describe_size(limits.memory),
                ));
            }
            let file = self.file()?;
            file.write_all_at(bytes, state.written)
                .map_err(|error| format!("failed to write recorded frames to disk: {error}"))?;
            *location = Location::Disk {
                offset: state.written,
                len,
            };
            IN_MEMORY.fetch_sub(len, Ordering::Relaxed);
            state.written += len as u64;
            if !state.spilled {
                state.spilled = true;
                state.first_spill = Some(Spill {
                    budget: limits.memory,
                    directory: std::env::temp_dir(),
                });
            }
        }
        Ok(())
    }

    /// The run's temporary file, created on first use and already removed from its directory.
    fn file(&self) -> std::result::Result<&File, String> {
        if let Some(file) = self.shared.file.get() {
            return Ok(file);
        }
        let path = std::env::temp_dir().join(format!(
            "betamax-frames-{}-{}",
            std::process::id(),
            SPILL_COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(&path)
            .map_err(|error| {
                format!(
                    "failed to create {} for recorded frames: {error}",
                    path.display()
                )
            })?;
        // The open handle keeps the file; removing its name now means nothing is left behind.
        fs::remove_file(&path)
            .map_err(|error| format!("failed to remove {}: {error}", path.display()))?;
        Ok(self.shared.file.get_or_init(|| file))
    }

    /// Fail if moving frames to disk has failed.
    ///
    /// # Errors
    ///
    /// Returns the reason frames could not be kept, such as reaching the disk cap.
    pub(crate) fn check(&self) -> Result<()> {
        let state = self
            .shared
            .state
            .lock()
            .expect("frame memory lock poisoned");
        match &state.failure {
            Some(failure) => Err(Error::new(
                DiagnosticCode::FrameStorageFailed,
                failure.clone(),
            )),
            None => Ok(()),
        }
    }

    /// The first spill of this run, once, so the runner can say frames went to disk.
    pub(crate) fn take_first_spill(&self) -> Option<Spill> {
        self.shared
            .state
            .lock()
            .expect("frame memory lock poisoned")
            .first_spill
            .take()
    }
}

/// A size in the largest unit that keeps it at least 1, such as `1.5 GB`.
pub(crate) fn describe_size(bytes: u64) -> String {
    const UNITS: [(&str, u64); 3] = [("GB", 1 << 30), ("MB", 1 << 20), ("KB", 1 << 10)];
    for (unit, scale) in UNITS {
        if bytes >= scale {
            let value = bytes as f64 / scale as f64;
            return if value.fract() < 0.05 {
                format!("{value:.0} {unit}")
            } else {
                format!("{value:.1} {unit}")
            };
        }
    }
    format!("{bytes} B")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_parse_in_powers_of_1024() {
        assert_eq!(parse_size("512"), Some(512));
        assert_eq!(parse_size("512B"), Some(512));
        assert_eq!(parse_size("4kb"), Some(4096));
        assert_eq!(parse_size("2 MB"), Some(2 << 20));
        assert_eq!(parse_size("1.5GB"), Some(3 << 29));
        assert_eq!(parse_size("1GiB"), Some(1 << 30));
        assert_eq!(parse_size("lots"), None);
        assert_eq!(parse_size("2TB"), None);
        assert_eq!(parse_size("-1GB"), None);
    }

    #[test]
    fn sizes_describe_in_the_largest_unit() {
        assert_eq!(describe_size(1 << 30), "1 GB");
        assert_eq!(describe_size(3 << 29), "1.5 GB");
        assert_eq!(describe_size(700 << 20), "700 MB");
        assert_eq!(describe_size(12), "12 B");
    }

    #[test]
    fn physical_memory_is_reported() {
        assert!(physical_memory().is_some_and(|bytes| bytes > 1 << 20));
    }

    /// Strips over a zero budget go to disk oldest first, read back exactly, and stop at the cap.
    #[test]
    fn strips_over_the_budget_spill_and_read_back() {
        let memory = FrameMemory::new(FrameLimits {
            memory: 0,
            disk: 100,
        });
        let strips: Vec<_> = (0..4u8).map(|n| memory.store(vec![n; 30])).collect();
        assert!(strips.iter().take(3).all(|strip| strip.on_disk()));
        // The fourth would pass the 100-byte cap, so it stays in memory and the run fails.
        assert!(!strips[3].on_disk());
        let error = memory.check().unwrap_err().to_string();
        assert!(error.contains(DISK_VARIABLE), "{error}");
        for (n, strip) in strips.iter().enumerate() {
            strip
                .with_bytes(|bytes| {
                    assert_eq!(bytes, vec![n as u8; 30]);
                    Ok(())
                })
                .unwrap();
        }
        let spill = memory.take_first_spill().unwrap();
        assert_eq!(spill.budget, 0);
        assert_eq!(memory.take_first_spill(), None);
    }

    #[test]
    fn strips_within_the_budget_stay_in_memory() {
        let memory = FrameMemory::default();
        let strip = memory.store(vec![1; 30]);
        assert!(!strip.on_disk());
        memory.check().unwrap();
        assert_eq!(memory.take_first_spill(), None);
    }
}
