//! A diagnostic, not a proof that the title left the records unchanged.
use super::table_clean::{Dependencies, Table};
#[cfg(target_os = "macos")]
use baremetal_core::switches::debug_plafond::{self, Mode};
use std::{cell::RefCell, collections::HashMap};

const CAPACITY: usize = 8192;

pub(super) fn frame() -> Option<u64> {
    #[cfg(target_os = "macos")]
    if debug_plafond::active().contains(Mode::Miroir) {
        // Submission already owns TITLE; the surface counter would take it again.
        return Some(debug_plafond::presented_since_arming());
    }
    None
}

/// Keeps identities and epochs only: no records, backend objects or mapping leases.
#[derive(Default)]
pub(super) struct FrozenTables(RefCell<(Option<Dependencies>, HashMap<Table, u64>)>);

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
