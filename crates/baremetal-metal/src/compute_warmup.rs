//! Split compute prewarm. Workers own the compiler and never enter the title lock. The
//! backend takes a ready result on demand, using its ordinary compiler for everything else.

use super::archive::Sendable;
use super::metal::{Compiler, ComputeState, Job, compile_background, compile_key};
use crate::backend::RootLayout;
use std::cell::RefCell;
use std::collections::{HashMap, hash_map::Entry};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, OnceLock, mpsc};
use std::time::{Duration, Instant};

type ResultRx = mpsc::Receiver<Sendable<Result<ComputeState, String>>>;

struct Ticket {
    queued: Arc<AtomicBool>,
    ready: ResultRx,
    requested: bool,
}

pub(crate) enum Poll {
    Ready(ComputeState),
    InFlight,
    Demand,
}

pub(crate) struct Split {
    tickets: RefCell<HashMap<[u8; 32], Ticket>>,
    stats: Arc<Stats>,
}

struct Stats {
    priority: usize,
    left: AtomicUsize,
    made: AtomicUsize,
    failed: AtomicUsize,
    late: AtomicUsize,
    // At the barrier, before starting the background queue.
    phase: OnceLock<(Duration, Instant)>,
    end: OnceLock<Duration>,
}

impl Stats {
    fn new(priority: usize, total: usize) -> Self {
        Self {
            priority,
            left: AtomicUsize::new(total),
            made: AtomicUsize::new(0),
            failed: AtomicUsize::new(0),
            late: AtomicUsize::new(0),
            phase: OnceLock::new(),
            end: OnceLock::new(),
        }
    }

    fn log(&self, phase: &str) {
        let Some((blocking, background)) = self.phase.get() else {
            return;
        };
        tracing::info!(
            phase,
            blocking_ms = blocking.as_millis(),
            background_ms = self
                .end
                .get()
                .copied()
                .unwrap_or_else(|| background.elapsed())
                .as_millis(),
            priority = self.priority,
            remaining = self.left.load(Relaxed),
            late_created = self.late.load(Relaxed),
            "compute prewarm split"
        );
    }

    fn background_done(&self) {
        if self.left.load(Relaxed) == 0
            && let Some((_, start)) = self.phase.get()
            && self.end.set(start.elapsed()).is_ok()
        {
            self.log("complete");
        }
    }
}

/// Work to start after the caller has released the title lock.
pub struct ComputeWarmup {
    stats: Arc<Stats>,
    jobs: Vec<Job>,
    priority_done: mpsc::Receiver<()>,
}

impl Split {
    pub(crate) fn new(
        compiler: Compiler,
        shaders: Vec<(Vec<u8>, Option<RootLayout>)>,
        priority_limit: usize,
    ) -> (Self, ComputeWarmup) {
        let mut tickets = HashMap::new();
        let mut inputs = Vec::new();
        for (dxil, layout) in shaders {
            if let Entry::Vacant(slot) = tickets.entry(compile_key(&dxil, layout.as_ref())) {
                let queued = Arc::new(AtomicBool::new(true));
                let (tx, ready) = mpsc::channel();
                slot.insert(Ticket {
                    queued: queued.clone(),
                    ready,
                    requested: false,
                });
                inputs.push((queued, tx, dxil, layout));
            }
        }
        let priority = priority_limit.min(inputs.len());
        let stats = Arc::new(Stats::new(priority, inputs.len()));
        let (priority_tx, priority_done) = mpsc::channel();
        let jobs = inputs
            .into_iter()
            .enumerate()
            .map(|(i, (queued, tx, dxil, layout))| {
                let compiler = compiler.clone();
                let stats = stats.clone();
                let notify = (i < priority).then(|| priority_tx.clone());
                Box::new(move || {
                    // A draw can take a queued job out of prewarm and follow the ordinary path.
                    if queued.swap(false, Relaxed) {
                        let result = compiler.compute(&dxil, layout.as_ref());
                        let count = if result.is_ok() {
                            &stats.made
                        } else {
                            &stats.failed
                        };
                        count.fetch_add(1, Relaxed);
                        let _ = tx.send(Sendable(result));
                    }
                    if stats.left.fetch_sub(1, Relaxed) == 1 {
                        stats.background_done();
                    }
                    if let Some(notify) = notify {
                        let _ = notify.send(());
                    }
                }) as Job
            })
            .collect();
        (
            Self {
                tickets: RefCell::new(tickets),
                stats: stats.clone(),
            },
            ComputeWarmup {
                stats,
                jobs,
                priority_done,
            },
        )
    }

    pub(crate) fn poll(&self, key: [u8; 32]) -> Poll {
        let mut tickets = self.tickets.borrow_mut();
        let Entry::Occupied(mut entry) = tickets.entry(key) else {
            return Poll::Demand;
        };
        let ticket = entry.get_mut();
        match ticket.ready.try_recv() {
            Ok(Sendable(Ok(state))) => {
                if ticket.requested {
                    self.note_late();
                }
                entry.remove();
                Poll::Ready(state)
            }
            Err(mpsc::TryRecvError::Empty) if !ticket.queued.swap(false, Relaxed) => {
                ticket.requested = true;
                Poll::InFlight
            }
            // A cancelled or failed prewarm is not a permanent refusal.
            _ => {
                entry.remove();
                Poll::Demand
            }
        }
    }

    pub(crate) fn note_late(&self) {
        self.stats.late.fetch_add(1, Relaxed);
        self.stats.log("demand");
    }

    #[cfg(test)]
    pub(crate) fn late(&self) -> usize {
        self.stats.late.load(Relaxed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_prewarm_yields_at_the_deadline_and_starts_the_background() {
        let (release, stalled) = mpsc::channel();
        let (complete, priority_done) = mpsc::channel();
        let (background, background_done) = mpsc::channel();
        let timeout = Duration::from_secs(3);
        let warmup = ComputeWarmup {
            stats: Arc::new(Stats::new(1, 2)),
            jobs: vec![
                Box::new(move || {
                    if stalled.recv_timeout(timeout).is_ok() {
                        let _ = complete.send(());
                    }
                }),
                Box::new(move || background.send(()).unwrap()),
            ],
            priority_done,
        };
        let done = AtomicUsize::new(0);
        warmup.run(Duration::from_millis(5), &done);
        assert_eq!(done.load(Relaxed), 0);
        background_done.recv_timeout(timeout).unwrap();
        assert!(
            release.send(()).is_ok(),
            "the deadline cannot await the stalled compile"
        );
    }
}

impl ComputeWarmup {
    /// Returns at the deadline even if a priority compile is still running. All other
    /// work is queued before the title starts, behind any future on-demand request.
    pub fn run(mut self, budget: Duration, progress: &AtomicUsize) -> (usize, usize) {
        let start = Instant::now();
        compile_background(self.jobs.drain(..self.stats.priority), true);
        for n in 1..=self.stats.priority {
            if self
                .priority_done
                .recv_timeout(budget.saturating_sub(start.elapsed()))
                .is_err()
            {
                break;
            }
            progress.store(n, Relaxed);
        }
        let ready = (
            self.stats.made.load(Relaxed),
            self.stats.failed.load(Relaxed),
        );
        let _ = self.stats.phase.set((start.elapsed(), Instant::now()));
        self.stats.log("released");
        self.stats.background_done();
        compile_background(self.jobs, false);
        ready
    }
}
