//! A diagnostic, not a proof that the title left the records unchanged.
use super::table_clean::{Dependencies, Table};
use baremetal_core::switches::debug_plafond::{self, Mode};
use std::{cell::RefCell, collections::HashSet};

const CAPACITY: usize = 8192;

pub(super) fn active() -> bool {
    matches!(debug_plafond::active(), Some(Mode::Miroir))
}

/// Keeps identities and epochs only: no records, backend objects or mapping leases.
#[derive(Default)]
pub(super) struct FrozenTables(RefCell<(Option<Dependencies>, HashSet<Table>)>);

impl FrozenTables {
    pub(super) fn contains(&self, table: Table, dependencies: Dependencies) -> bool {
        let state = self.0.borrow();
        state.0 == Some(dependencies) && state.1.contains(&table)
    }

    pub(super) fn remember(&self, table: Table, dependencies: Dependencies) {
        let mut state = self.0.borrow_mut();
        // shortcut: start over if the live table set outgrows the cap; use bounded eviction
        // instead if the diagnostic spends its time warming up again.
        if state.0.replace(dependencies) != Some(dependencies)
            || (state.1.len() == CAPACITY && !state.1.contains(&table))
        {
            state.1.clear();
        }
        state.1.insert(table);
    }

    pub(super) fn forget_heap(&self, start: u64) {
        self.0.borrow_mut().1.retain(|&(heap, ..)| heap != start);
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
            tables.remember((0, identity, i, i + 1), dependencies);
        }
        assert!(tables.contains(first, dependencies));
        assert!(!tables.contains((0, identity, 0, 2), dependencies));
        assert!(!tables.contains((0, std::ptr::null(), 0, 1), dependencies));
        let extra = (0, identity, CAPACITY, CAPACITY + 1);
        tables.remember(extra, dependencies);
        assert!(!tables.contains(first, dependencies));
        assert!(tables.contains(extra, dependencies));
        let changed = Dependencies {
            resources: 4,
            ..dependencies
        };
        assert!(!tables.contains(extra, changed));
        tables.remember(first, changed);
        assert!(!tables.contains(extra, dependencies));
        assert!(tables.contains(first, changed));
    }
}
