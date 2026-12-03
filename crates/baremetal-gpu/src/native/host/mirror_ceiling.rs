//! A diagnostic, not a proof that the title left the records unchanged.
use super::super::list::Records;
use super::table_clean::{Dependencies, Table};
use super::{Binding, Cmd, DescriptorBackend, HeapKind, NativeHost, Root};
#[cfg(target_os = "macos")]
use baremetal_core::switches::debug_plafond::{self, Mode};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

const CAPACITY: usize = 8192;
const SLOTS_PER_CHANGE: usize = 64;

pub(super) fn requested() -> bool {
    #[cfg(target_os = "macos")]
    return debug_plafond::requested().is_some_and(|modes| modes.contains(Mode::Miroir));
    #[cfg(not(target_os = "macos"))]
    return false;
}

pub(super) fn frame() -> Option<u64> {
    #[cfg(target_os = "macos")]
    if debug_plafond::active().contains(Mode::Miroir) {
        // Submission already owns TITLE; the surface counter would take it again.
        return Some(debug_plafond::presented_since_arming());
    }
    None
}

#[derive(Clone, Copy)]
struct WarmSpan {
    table: Table,
    dependencies: Dependencies,
    last_write: u64,
    micros: u64,
}

/// Last successfully scanned table for each shader and root slot. No guest pointers are read
/// from this cache; the current command must still own the same live backend heap.
#[derive(Default)]
pub(super) struct Roles {
    spans: RefCell<HashMap<(Rc<str>, usize), WarmSpan>>,
    writes: RefCell<HashMap<(u64, usize), u64>>,
    version: Cell<u64>,
}

impl Roles {
    pub(super) fn remember(
        &self, binding: &Binding, slot: usize, table: Table, dependencies: Dependencies, micros: u64,
    ) {
        if table.2 >= table.3 || binding.name.is_empty() {
            return;
        }
        let key = (binding.name.clone(), slot);
        let mut roles = self.spans.borrow_mut();
        if roles.len() < CAPACITY || roles.contains_key(&key) {
            roles.insert(key, WarmSpan { table, dependencies, last_write: self.version.get(), micros });
        }
    }

    pub(super) fn forget_heap(&self, start: u64) {
        self.spans.borrow_mut().retain(|_, span| span.table.0 != start);
        self.writes.borrow_mut().retain(|&(heap, _), _| heap != start);
    }

    pub(super) fn touched(&self, heap: u64, index: usize) {
        let version = self.version.get() + 1;
        self.version.set(version);
        self.writes.borrow_mut().insert((heap, index / SLOTS_PER_CHANGE), version);
    }

    fn unchanged(&self, span: WarmSpan) -> bool {
        let (heap, _, start, end) = span.table;
        let writes = self.writes.borrow();
        (start / SLOTS_PER_CHANGE..=(end - 1) / SLOTS_PER_CHANGE)
            .all(|block| writes.get(&(heap, block)).is_none_or(|&write| write <= span.last_write))
    }
}

impl<B: DescriptorBackend> NativeHost<B> {
    /// `Err` is the neutral route: the host omits the shader and keeps ordered effects. The
    /// backend has no universal null descriptor for arbitrary texture, sampler and UAV layouts.
    pub(super) fn ceiling_shader(&self, cmd: &Cmd<B>, measured: bool) -> Result<Option<Cmd<B>>, ()> {
        let (root, binding, heaps) = match cmd {
            Cmd::Dispatch { root, pso, heaps, .. } => (root, pso.binding.as_ref(), heaps),
            Cmd::Draw { root, binding, heaps, .. } => (root, binding.as_deref(), heaps),
            _ => return Ok(None),
        };
        let mut neutral = [&heaps.0, &heaps.1].into_iter().flatten()
            .any(|h| h.records.get() == Records::Released);
        let roles = self.ceiling_roles.spans.borrow();
        let mut root_override = None;
        let mut reused = 0;
        for (slot, parameter) in root.iter().enumerate() {
            let Some(Root::Table(heap, start)) = parameter else { continue };
            let current = Self::table_span(heap, slot, *start, binding);
            if current.is_empty() {
                neutral = true;
                continue;
            }
            #[cfg(target_os = "macos")]
            use baremetal_metal::frame_time::{count, Metric};
            #[cfg(target_os = "macos")]
            if measured { count(Metric::CeilingMirrorScansSkipped, 1); }
            let Some(&warm) = binding.and_then(|b| roles.get(&(b.name.clone(), slot))) else {
                #[cfg(target_os = "macos")]
                if measured { count(Metric::CeilingMirrorNoRole, 1); }
                neutral = true;
                continue;
            };
            #[cfg(target_os = "macos")]
            if measured { count(Metric::CeilingMirrorEstimatedUs, warm.micros); }
            let (address, identity, first, end) = warm.table;
            let same_heap = address == heap.start && identity == Rc::as_ptr(heap).cast();
            #[cfg(target_os = "macos")]
            if measured && (!same_heap || first != *start || end != current.end) {
                count(Metric::CeilingMirrorMoved, 1);
            }
            if warm.dependencies != self.batch_dependencies() {
                #[cfg(target_os = "macos")]
                if measured { count(Metric::CeilingMirrorEpoch, 1); }
                neutral = true;
                continue;
            }
            let bound_heap = match heap.kind {
                HeapKind::Resource => heaps.0.as_ref(),
                HeapKind::Sampler => heaps.1.as_ref(),
                _ => None,
            };
            let changed = !self.ceiling_roles.unchanged(warm);
            #[cfg(target_os = "macos")]
            if measured && changed {
                count(Metric::CeilingMirrorOverwritten, 1);
            }
            if !same_heap || heap.records.get() == Records::Released || end - first < current.len()
                || !bound_heap.is_some_and(|bound| Rc::ptr_eq(bound, heap)) || changed
            {
                neutral = true;
                continue;
            }
            reused += 1;
            if first != *start {
                root_override.get_or_insert_with(|| root.clone())[slot] =
                    Some(Root::Table(heap.clone(), first));
            }
        }
        if neutral {
            #[cfg(target_os = "macos")]
            if measured {
                baremetal_metal::frame_time::count(
                    baremetal_metal::frame_time::Metric::CeilingMirrorNeutral, 1,
                );
            }
            return Err(());
        }
        #[cfg(target_os = "macos")]
        if measured {
            baremetal_metal::frame_time::count(
                baremetal_metal::frame_time::Metric::CeilingMirrorTablesReused, reused,
            );
        }
        Ok(root_override.map(|root| cmd.clone_with_payload(Some(root), None)))
    }
}

/// Historical predicate kept for the fixtures of the original experiment.
#[cfg(test)]
#[derive(Default)]
pub(super) struct FrozenTables(RefCell<(Option<Dependencies>, HashMap<Table, u64>)>);

#[cfg(test)]
impl FrozenTables {
    pub(super) fn reusable(&self, table: Table, dependencies: Dependencies, frame: u64) -> bool {
        let state = self.0.borrow();
        state.0 == Some(dependencies) && state.1.get(&table).is_some_and(|&seen| seen < frame)
    }

    pub(super) fn remember(&self, table: Table, dependencies: Dependencies, frame: u64) {
        let mut state = self.0.borrow_mut();
        // shortcut: start over if the live table set outgrows the cap; use bounded eviction
        // instead if the diagnostic spends its time warming up again.
        if state.0.replace(dependencies) != Some(dependencies)
            || (state.1.len() == CAPACITY && !state.1.contains_key(&table))
        {
            state.1.clear();
        }
        state.1.entry(table).or_insert(frame);
    }

    pub(super) fn forget_heap(&self, start: u64) {
        self.0.borrow_mut().1.retain(|&(heap, ..), _| heap != start);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mirror_ceiling_has_bounded_distinct_spans_and_restarts_at_an_epoch_change() {
        let tables = FrozenTables::default();
        let dependencies = Dependencies {
            memory: 1,
            resources: 2,
            spans: 3,
        };
        let identity = std::ptr::dangling::<()>();
        let first = (0, identity, 0, 1);
        for i in 0..CAPACITY {
            tables.remember((0, identity, i, i + 1), dependencies, 7);
        }
        assert!(!tables.reusable(first, dependencies, 7));
        assert!(tables.reusable(first, dependencies, 8));
        assert!(!tables.reusable((0, identity, 0, 2), dependencies, 8));
        assert!(!tables.reusable((0, std::ptr::null(), 0, 1), dependencies, 8));
        let extra = (0, identity, CAPACITY, CAPACITY + 1);
        tables.remember(extra, dependencies, 8);
        assert!(!tables.reusable(first, dependencies, 9));
        assert!(tables.reusable(extra, dependencies, 9));
        let changed = Dependencies {
            resources: 4,
            ..dependencies
        };
        assert!(!tables.reusable(extra, changed, 9));
        tables.remember(first, changed, 9);
        assert!(!tables.reusable(extra, dependencies, 10));
        assert!(tables.reusable(first, changed, 10));
    }
}
