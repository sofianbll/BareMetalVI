//! Counts descriptor reads without using the history to make mirroring decisions.
//! Unreadable records are not observations. Reads abandoned before mirroring (epoch change,
//! batch deferral or batch check) remain in `read` only, not in `skipped` or `mirrored`.

use super::table_clean::Dependencies;
use std::collections::HashMap;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Class {
    SameFrame,
    SameEarlier,
    Bytes,
    Deps,
    New,
}

#[derive(Clone, Copy)]
pub(super) enum Path {
    Skipped,
    Buffer,
    Other,
    General,
}

struct Seen {
    bytes: [u8; 12],
    deps: Dependencies,
    frame: u64,
}

pub(super) struct Reuse {
    history: HashMap<(u64, usize), Seen>,
    cap: usize,
    counts: [[u64; Class::New as usize + 1]; 4],
    read: u64,
    pub(super) tables: u64,
    over_cap: u64,
    frame: u64,
    last_frame: u64,
    last: Instant,
}

impl Reuse {
    pub(super) fn configured() -> Option<Self> {
        static CAP: OnceLock<Option<usize>> = OnceLock::new();
        CAP.get_or_init(|| {
            let on = std::env::var("BAREMETAL_TRACE_DESCRIPTOR_REUSE").as_deref() == Ok("1");
            let raw = std::env::var("BAREMETAL_TRACE_DESCRIPTOR_REUSE_MAX");
            let cap = raw
                .as_deref()
                .ok()
                .and_then(|v| v.trim().parse::<usize>().ok())
                .unwrap_or(131_072)
                .clamp(1, 1_048_576);
            if on {
                tracing::info!("BAREMETAL_TRACE_DESCRIPTOR_REUSE=1");
            }
            if on || !matches!(raw, Err(std::env::VarError::NotPresent)) {
                tracing::info!("BAREMETAL_TRACE_DESCRIPTOR_REUSE_MAX={cap}");
            }
            on.then_some(cap)
        })
        .map(Self::new)
    }

    fn new(cap: usize) -> Self {
        Self {
            history: HashMap::new(),
            cap,
            counts: Default::default(),
            read: 0,
            tables: 0,
            over_cap: 0,
            frame: 0,
            last_frame: 0,
            last: Instant::now(),
        }
    }

    pub(super) fn forget(&mut self, nonce: u64) {
        self.history.retain(|&(heap, _), _| heap != nonce);
    }

    pub(super) fn observe(
        &mut self,
        key: (u64, usize),
        bytes: [u8; 12],
        deps: Dependencies,
    ) -> Option<Class> {
        self.read += 1;
        let sample = Seen {
            bytes,
            deps,
            frame: self.frame,
        };
        let full = self.history.len() >= self.cap;
        use std::collections::hash_map::Entry;
        Some(match self.history.entry(key) {
            Entry::Occupied(mut entry) => {
                let prev = entry.insert(sample);
                if prev.bytes != bytes {
                    Class::Bytes
                } else if prev.deps != deps {
                    Class::Deps
                } else if prev.frame == self.frame {
                    Class::SameFrame
                } else {
                    Class::SameEarlier
                }
            }
            Entry::Vacant(entry) if !full => {
                entry.insert(sample);
                Class::New
            }
            Entry::Vacant(_) => {
                self.over_cap += 1;
                return None;
            }
        })
    }

    pub(super) fn finish(&mut self, class: Option<Class>, path: Path) {
        if let Some(class) = class {
            self.counts[path as usize][class as usize] += 1;
        }
    }

    pub(super) fn classify(
        &mut self,
        key: (u64, usize),
        bytes: [u8; 12],
        deps: Dependencies,
        skipped: bool,
        candidates: &mut Vec<Option<Class>>,
    ) {
        let class = self.observe(key, bytes, deps);
        if skipped {
            self.finish(class, Path::Skipped);
        } else {
            candidates.push(class);
        }
    }

    pub(super) fn present(&mut self) {
        // One boundary per PresentX, not per submission or frame-origin tick.
        self.frame += 1;
        let elapsed = self.last.elapsed();
        if elapsed < Duration::from_secs(1) {
            return;
        }
        self.last = Instant::now();
        let frames = self.frame - std::mem::replace(&mut self.last_frame, self.frame);
        let read = std::mem::take(&mut self.read);
        let tables = std::mem::take(&mut self.tables);
        let over_cap = std::mem::take(&mut self.over_cap);
        let entries = self.history.len();
        let [sk, qb, qo, g] = std::mem::take(&mut self.counts);
        let [same_frame, same_earlier, mb, md, mn] = std::array::from_fn(|i| qb[i] + qo[i] + g[i]);
        let ms = same_frame + same_earlier;
        tracing::info!(
            "descriptor reuse in the last {:.1} s: frames {frames}, read {read}, skipped same {} bytes {} deps {} new {}, mirrored same {ms} bytes {mb} deps {md} new {mn}, quick_buffer same {} changed {} new {}, quick_other same {} changed {} new {}, general same {} changed {} new {}, over_cap {over_cap}, entries {entries}, mirrored same_frame {same_frame} same_earlier {same_earlier}, tables {tables}",
            elapsed.as_secs_f64(),
            sk[0] + sk[1],
            sk[2],
            sk[3],
            sk[4],
            qb[0] + qb[1],
            qb[2] + qb[3],
            qb[4],
            qo[0] + qo[1],
            qo[2] + qo[3],
            qo[4],
            g[0] + g[1],
            g[2] + g[3],
            g[4],
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn descriptor_reuse_classifies_consecutive_reads_and_caps_unseen_slots() {
        let mut trace = Reuse::new(2);
        let deps = Dependencies {
            memory: 1,
            resources: 2,
            spans: 3,
        };
        let a = [0; 12];
        let b = [1; 12];
        assert_eq!(trace.observe((1, 0), a, deps), Some(Class::New));
        assert_eq!(trace.observe((1, 0), a, deps), Some(Class::SameFrame));
        assert_eq!(trace.observe((1, 0), b, deps), Some(Class::Bytes));
        trace.present();
        let remap = Dependencies { memory: 2, ..deps };
        assert_eq!(trace.observe((1, 0), b, remap), Some(Class::Deps));
        assert_eq!(trace.observe((2, 0), b, remap), Some(Class::New)); // new nonce, same slot/bytes
        assert_eq!(trace.observe((1, 1), b, remap), None);
        trace.present();
        assert_eq!(trace.observe((1, 0), b, remap), Some(Class::SameEarlier));
        assert_eq!(trace.observe((1, 0), b, remap), Some(Class::SameFrame));
        assert_eq!(trace.over_cap, 1);
        trace.forget(1);
        assert_eq!(trace.observe((2, 1), b, remap), Some(Class::New));
    }
}
