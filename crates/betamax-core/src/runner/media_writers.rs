//! Writing a run's animated outputs at the same time.
//!
//! Every writer reads the same finished frames and writes its own file, so the order they run in
//! does not change any output. Outputs that report the same [`MediaProgressKind`] share a group and
//! run one after another, so a progress display sees at most one writer per kind at a time.
//!
//! [`MediaProgressKind`]: crate::MediaProgressKind

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::thread;

use crate::media::{MediaProgress, MediaProgressReporter};
use crate::Result;

/// CPUs left for other work when sizing the extra writer threads.
const RESERVED_CPUS: usize = 2;

/// Extra writer threads running in this process, so parallel runs share the spare CPUs.
static ACTIVE_WRITERS: AtomicUsize = AtomicUsize::new(0);

/// A progress reporter that several writer threads share.
pub(super) struct SharedProgress<'a, R: ?Sized>(&'a Mutex<&'a mut R>);

impl<R: MediaProgressReporter + ?Sized> MediaProgressReporter for SharedProgress<'_, R> {
    fn report(&mut self, progress: MediaProgress) {
        // A writer that panicked while reporting leaves the reporter usable for the others.
        let mut reporter = self
            .0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        reporter.report(progress);
    }

    fn message(&mut self, line: &str) {
        let mut reporter = self
            .0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        reporter.message(line);
    }
}

/// Run each group of jobs in order, with groups on as many threads as spare CPUs allow.
///
/// The calling thread always runs groups too, so with no CPUs to spare this is the same as writing
/// every output in turn. Every group runs even when another fails; the error returned is the one
/// from the earliest failing job in `groups` order, so it does not depend on thread timing.
///
/// # Errors
///
/// Returns the first job error in `groups` order.
pub(super) fn run_groups<J, R>(
    groups: Vec<Vec<J>>,
    reporter: &mut R,
    write: impl Fn(&J, &mut SharedProgress<'_, R>) -> Result<()> + Sync,
) -> Result<()>
where
    J: Sync,
    R: MediaProgressReporter + ?Sized,
{
    let groups: Vec<Vec<J>> = groups
        .into_iter()
        .filter(|group| !group.is_empty())
        .collect();
    if groups.is_empty() {
        return Ok(());
    }
    let reporter = Mutex::new(reporter);
    let next = AtomicUsize::new(0);
    let results: Vec<Mutex<Option<Result<()>>>> = groups.iter().map(|_| Mutex::new(None)).collect();
    let work = || {
        let mut progress = SharedProgress(&reporter);
        loop {
            let index = next.fetch_add(1, Ordering::AcqRel);
            let Some(group) = groups.get(index) else {
                break;
            };
            let result = (|| {
                for job in group {
                    write(job, &mut progress)?;
                }
                Ok(())
            })();
            *results[index]
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(result);
        }
    };
    let extra = reserve_writers(groups.len() - 1);
    thread::scope(|scope| {
        for _ in 0..extra {
            scope.spawn(|| {
                let _slot = WriterSlot;
                work();
            });
        }
        work();
    });
    for result in results {
        let result = result
            .into_inner()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        result.unwrap_or(Ok(()))?;
    }
    Ok(())
}

/// Reserve up to `wanted` extra writer threads from the CPUs other runs leave free.
fn reserve_writers(wanted: usize) -> usize {
    let limit = thread::available_parallelism()
        .map_or(1, |cpus| cpus.get())
        .saturating_sub(RESERVED_CPUS);
    let mut reserved = 0;
    while reserved < wanted {
        if ACTIVE_WRITERS.fetch_add(1, Ordering::AcqRel) >= limit {
            ACTIVE_WRITERS.fetch_sub(1, Ordering::AcqRel);
            break;
        }
        reserved += 1;
    }
    reserved
}

/// Releases a writer thread's place in [`ACTIVE_WRITERS`] however it ends.
struct WriterSlot;

impl Drop for WriterSlot {
    fn drop(&mut self) {
        ACTIVE_WRITERS.fetch_sub(1, Ordering::AcqRel);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicBool;

    use miette::miette;

    use super::*;
    use crate::media::NoMediaProgress;

    #[test]
    fn every_job_runs_once_and_groups_keep_their_order() {
        let log = Mutex::new(Vec::new());
        let groups = vec![vec![0, 1, 2], vec![], vec![10, 11], vec![20]];
        run_groups(groups, &mut NoMediaProgress, |job, _| {
            log.lock().unwrap().push(*job);
            Ok(())
        })
        .unwrap();
        let mut log = log.into_inner().unwrap();
        let position = |job| log.iter().position(|&seen| seen == job).unwrap();
        assert!(position(0) < position(1) && position(1) < position(2));
        assert!(position(10) < position(11));
        log.sort_unstable();
        assert_eq!(log, [0, 1, 2, 10, 11, 20]);
    }

    #[test]
    fn the_earliest_group_error_wins_and_later_groups_still_run() {
        let ran_last = AtomicBool::new(false);
        let groups = vec![vec![0], vec![1], vec![2]];
        let error = run_groups(groups, &mut NoMediaProgress, |job, _| match job {
            0 => Ok(()),
            1 => Err(miette!("group one").into()),
            _ => {
                ran_last.store(true, Ordering::Release);
                Err(miette!("group two").into())
            }
        })
        .unwrap_err();
        assert!(error.to_string().contains("group one"), "{error}");
        assert!(ran_last.load(Ordering::Acquire));
    }
}
