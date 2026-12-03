//! A proof of one pool mapping for an indirect run, not a read of its GPU arguments.

use super::memory::PoolTable;

/// A snapshot of the run's addresses. The caller must separately retain the matching pool
/// backing through GPU completion; this proof does not pin memory.
pub(super) struct Run<'a> {
    pub(super) pool_id: usize,
    pub(super) first_ptr: *const u8,
    pub(super) generation: u64,
    pools: &'a PoolTable,
    stride: usize,
    count: u32,
}

impl Run<'_> {
    pub(super) fn record(&self, pools: &PoolTable, index: u32) -> Option<*const u8> {
        if index >= self.count
            || !std::ptr::eq(self.pools, pools)
            || !pools.generation_matches(self.generation)
        {
            return None;
        }
        // The entire last record fits, so every smaller record offset fits too.
        Some(self.first_ptr.wrapping_add(index as usize * self.stride))
    }
}

pub(super) fn prove_run(
    pools: &PoolTable,
    first: u64,
    stride: u32,
    count: u32,
    size: u64,
) -> Option<Run<'_>> {
    let last = u64::from(count.checked_sub(1)?) * u64::from(stride);
    let span = last.checked_add(size.max(1))?;
    let len = usize::try_from(span).ok()?;
    pools.with_linear_mapping(first, span, |pool, first_ptr, _| {
        let addr = first_ptr as usize;
        let offset = addr.checked_sub(pool.base)?;
        addr.checked_add(len)?;
        if pool.base == 0 || offset.checked_add(len)? > pool.len {
            return None;
        }
        Some(Run {
            pool_id: pool.id,
            first_ptr,
            // Read the table generation under the walk's lock, not the range's mapping version.
            generation: pools.generation(),
            pools,
            stride: stride as usize,
            count,
        })
    })?
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::memory::{PoolInfo, PoolObserver, PoolTable};

    const TITLE: usize = 0x1_0000;

    fn pool() -> PoolInfo {
        PoolInfo {
            id: 7,
            base: 0x8000,
            len: 0x1000,
            memory_entry: None,
        }
    }

    #[test]
    fn records_in_adjacent_mappings_resolve_to_the_same_pool() {
        let pools = PoolTable::default();
        let pool = pool();
        pools.mapped(TITLE, 0x100, &pool, 0x200);
        pools.mapped(TITLE + 0x100, 0x100, &pool, 0x300);

        let run = prove_run(&pools, 0x1_00f0, 0x20, 3, 20).unwrap();
        assert_eq!(run.pool_id, 7);
        assert_eq!(run.first_ptr as usize, 0x82f0);
        assert_eq!(run.generation, pools.generation());
        for (index, (title, ptr)) in [(0x1_00f0, 0x82f0), (0x1_0110, 0x8310), (0x1_0130, 0x8330)]
            .into_iter()
            .enumerate()
        {
            let (resolved_pool, resolved_ptr) = pools.resolve(title, 20).unwrap();
            assert_eq!(resolved_pool.id, run.pool_id);
            assert_eq!(resolved_ptr as usize, ptr);
            assert_eq!(run.record(&pools, index as u32), Some(resolved_ptr));
        }
        assert!(run.record(&pools, 3).is_none());
    }

    #[test]
    fn rejects_a_hole_even_between_individually_mapped_records() {
        let pools = PoolTable::default();
        let pool = pool();
        pools.mapped(TITLE, 0x100, &pool, 0x200);
        pools.mapped(TITLE + 0x200, 0x100, &pool, 0x400);

        assert!(pools.resolve(0x1_00f0, 16).is_some());
        assert!(pools.resolve(0x1_0210, 16).is_some());
        assert!(prove_run(&pools, 0x1_00f0, 0x120, 2, 16).is_none());
    }

    #[test]
    fn rejects_non_linear_offsets_and_multiple_pools() {
        let pools = PoolTable::default();
        let first = pool();
        let other = PoolInfo {
            id: 8,
            base: 0xa000,
            ..pool()
        };
        pools.mapped(TITLE, 0x100, &first, 0x200);
        pools.mapped(TITLE + 0x100, 0x100, &first, 0x500);
        assert!(prove_run(&pools, 0x1_00f0, 16, 2, 16).is_none());

        pools.mapped(TITLE + 0x100, 0x100, &other, 0x300);
        assert!(prove_run(&pools, 0x1_00f0, 16, 2, 16).is_none());
    }

    #[test]
    fn remapping_the_same_bytes_invalidates_the_proof() {
        let pools = PoolTable::default();
        let pool = pool();
        pools.pool_created(&pool);
        pools.mapped(TITLE, 0x100, &pool, 0x200);
        pools.mapped(TITLE + 0x100, 0x100, &pool, 0x300);
        let old = prove_run(&pools, 0x1_00f0, 0x20, 2, 16).unwrap();
        let second = old.record(&pools, 1).unwrap();

        pools.mapped(TITLE + 0x100, 0x100, &pool, 0x300);
        assert!(old.record(&pools, 1).is_none());
        let new = prove_run(&pools, 0x1_00f0, 0x20, 2, 16).unwrap();
        assert_ne!(old.generation, new.generation);
        assert_eq!(new.first_ptr, old.first_ptr);
        assert_eq!(new.record(&pools, 1), Some(second));

        pools.pool_released(&pool);
        assert!(new.record(&pools, 1).is_none());
    }

    #[test]
    fn rejects_a_different_table_at_the_same_generation() {
        let pools = PoolTable::default();
        let other = PoolTable::default();
        pools.mapped(TITLE, 0x100, &pool(), 0);
        other.mapped(TITLE, 0x100, &pool(), 0x100);
        let run = prove_run(&pools, TITLE as u64, 16, 2, 16).unwrap();

        assert_eq!(run.generation, other.generation());
        assert!(run.record(&other, 1).is_none());
    }

    #[test]
    fn requires_the_last_record_but_not_its_trailing_padding() {
        let pools = PoolTable::default();
        pools.mapped(TITLE, 0x4c, &pool(), 0);
        let run = prove_run(&pools, TITLE as u64, 0x20, 3, 12).unwrap();
        assert_eq!(run.record(&pools, 2).unwrap() as usize, 0x8040);

        pools.unmapped(TITLE + 0x4b, 1);
        assert!(pools.resolve((TITLE + 0x40) as u64, 1).is_some());
        assert!(prove_run(&pools, TITLE as u64, 0x20, 3, 12).is_none());
    }

    #[test]
    fn rejects_an_empty_run_and_arithmetic_overflow() {
        let pools = PoolTable::default();
        pools.mapped(TITLE, 0x100, &pool(), 0);
        assert!(prove_run(&pools, TITLE as u64, 16, 0, 16).is_none());
        assert!(prove_run(&pools, TITLE as u64, 0x20, 3, u64::MAX - 0x3f).is_none());

        pools.mapped(usize::MAX - 0x100, 0x100, &pool(), 0);
        assert!(prove_run(&pools, (usize::MAX - 0x10) as u64, 16, 2, 16).is_none());
    }

    #[test]
    fn rejects_ranges_outside_the_pools_own_mapping() {
        let pools = PoolTable::default();
        let pool = pool();
        pools.mapped(TITLE, 0x100, &pool, pool.len - 0x10);
        assert!(prove_run(&pools, TITLE as u64, 16, 2, 16).is_none());

        let pools = PoolTable::default();
        let pool = PoolInfo {
            base: usize::MAX - 0x20,
            ..pool
        };
        pools.mapped(TITLE, 0x100, &pool, 0x40);
        assert!(prove_run(&pools, TITLE as u64, 16, 2, 16).is_none());
    }
}
