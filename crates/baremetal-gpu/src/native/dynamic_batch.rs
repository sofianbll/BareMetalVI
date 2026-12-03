use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::mpsc::{SyncSender, sync_channel};
use std::sync::{Arc, OnceLock};

type Job = Box<dyn FnOnce() + Send>;

fn helper() -> Option<&'static SyncSender<Job>> {
    static HELPER: OnceLock<Option<SyncSender<Job>>> = OnceLock::new();
    HELPER
        .get_or_init(|| {
            // One waiting job at most; callers never wait for a dispatch slot.
            let (send, jobs) = sync_channel::<Job>(1);
            std::thread::Builder::new()
                .name("descriptor-classify".into())
                .spawn(move || {
                    for job in jobs {
                        // Unwinding drops the reply sender and leaves the worker available.
                        let _ = catch_unwind(AssertUnwindSafe(job));
                    }
                })
                .ok()?;
            Some(send)
        })
        .as_ref()
}

/// Classify two contiguous ranges on the caller and a kept helper, then return them in order.
/// The classifier must do finite, pure work on owned snapshots: the helper can finish after a
/// caller panic. The caller keeps its reference input for `None` and owns all publication.
pub(super) fn classify_ordered<T: Send + 'static, R: Send + 'static>(
    mut input: Vec<T>,
    classify: impl Fn(T) -> R + Send + Sync + 'static,
) -> Option<Vec<R>> {
    if input.len() < 2 {
        return catch_unwind(AssertUnwindSafe(|| {
            input.into_iter().map(classify).collect()
        }))
        .ok();
    }

    let jobs = helper()?;
    let suffix = input.split_off(input.len() / 2);
    let classify = Arc::new(classify);
    let (done, reply) = sync_channel(1);
    let classify_suffix = Arc::clone(&classify);
    jobs.try_send(Box::new(move || {
        let output = suffix
            .into_iter()
            .map(|item| classify_suffix(item))
            .collect::<Vec<_>>();
        let _ = done.try_send(output);
    }))
    .ok()?;

    let mut ordered: Vec<_> = catch_unwind(AssertUnwindSafe(|| {
        input.into_iter().map(|item| classify(item)).collect()
    }))
    .ok()?;
    ordered.extend(reply.recv().ok()?);
    Some(ordered)
}

#[cfg(test)]
#[path = "dynamic_batch_tests.rs"]
mod tests;
