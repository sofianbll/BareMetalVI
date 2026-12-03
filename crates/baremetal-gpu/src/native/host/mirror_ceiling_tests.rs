use super::super::memory::{PoolInfo, PoolObserver};
use super::{mirror_tests::Recording, *};
use crate::descriptor::{View, record};

#[test]
fn trained_role_can_move_within_a_live_heap_but_is_neutral_after_overwrite_or_release() {
    let host = NativeHost::new(Recording::default());
    let heap = host.heap(HeapKind::Resource, 0x1000, 4).unwrap();
    let binding = Binding { name: "test compute".into(), ..Binding::default() };
    let mut list = NativeList::default();
    list.set_heaps(Some(&heap), None);
    list.set_compute_pipeline(&Rc::new(super::super::list::ComputePso {
        pso: (), threads: [1; 3], binding: Some(binding.clone()),
    }));
    list.set_compute_root_table(0, &heap, 1);
    list.dispatch(1, 1, 1).unwrap();
    let cmd = &list.cmds[0];
    assert!(host.ceiling_shader(cmd, true).is_err());
    let span = (heap.start, Rc::as_ptr(&heap).cast(), 0, 4);
    host.ceiling_roles.remember(&binding, 0, span, host.batch_dependencies(), 12);
    let Some(Cmd::Dispatch { root, .. }) = host.ceiling_shader(cmd, true).unwrap() else {
        panic!("no substituted table");
    };
    assert!(matches!(&root[0], Some(Root::Table(bound, 0)) if Rc::ptr_eq(bound, &heap)));
    host.ceiling_roles.touched(heap.start, 0);
    assert!(host.ceiling_shader(cmd, true).is_err());
    host.ceiling_roles.remember(&binding, 0, span, host.batch_dependencies(), 12);
    host.drop_heap(heap.start);
    assert!(host.ceiling_shader(cmd, true).is_err());
}

#[test]
fn mirror_ceiling_reuses_only_a_seen_span_of_the_same_live_heap() {
    let mut host = NativeHost::new(Recording::default());
    host.cache_mirrors = true;
    let mut slots = [0u32; 24];
    let start = slots.as_mut_ptr() as u64;
    let pool = PoolInfo {
        id: 1,
        base: 0x3000_0000,
        len: 65536,
        memory_entry: None,
    };
    let va = 0x7000_0000;
    host.memory.mapped(va, pool.len, &pool, 0);
    let heap = host.heap(HeapKind::Resource, start, 2).unwrap();
    let roots = [Some(Root::Table(heap.clone(), 0))];
    let mirror = |frame| host.remirror_tables_with_ceiling(&roots, None, None, frame);
    let write = |offset| {
        record(start, View::Constant(va as u64 + offset, 256));
    };

    write(0);
    mirror(None);
    write(256);
    mirror(None);
    assert_eq!(heap.heap.borrow()[&0], (pool.base + 256, 256));

    write(512);
    mirror(Some(7));
    assert_eq!(heap.heap.borrow()[&0], (pool.base + 512, 256));
    write(768);
    mirror(Some(7));
    assert_eq!(heap.heap.borrow()[&0], (pool.base + 768, 256));
    write(896);
    let trace = super::super::descriptor_trace::capture(|| mirror(Some(8)));
    assert!(trace.heaps.is_empty(), "the warmed table does not scan");
    assert_eq!(heap.heap.borrow()[&0], (pool.base + 768, 256));

    // Explicit descriptor writes keep updating the very same backend heap.
    host.mirror(start).unwrap();
    mirror(Some(8));
    assert_eq!(heap.heap.borrow()[&0], (pool.base + 896, 256));

    // A replacement may reuse the title address with a larger heap.
    host.drop_heap(start);
    let replacement = host.heap(HeapKind::Resource, start, 3).unwrap();
    let roots = [Some(Root::Table(replacement.clone(), 0))];
    write(1024);
    host.remirror_tables_with_ceiling(&roots, None, None, Some(8));
    assert_eq!(replacement.heap.borrow()[&0], (pool.base + 1024, 256));
}

#[test]
fn mirror_ceiling_rechecks_the_buffer_on_remap_and_unmap() {
    let mut host = NativeHost::new(Recording::default());
    host.cache_mirrors = true;
    // Prove the table's own fallback, not the independent follow_title_pages path.
    host.follow_pool_views = false;
    let mut slots = [0u32; 8];
    let start = slots.as_mut_ptr() as u64;
    let heap = host.heap(HeapKind::Resource, start, 1).unwrap();
    let roots = [Some(Root::Table(heap.clone(), 0))];
    let va = 0x7000_0000;
    let pool = PoolInfo {
        id: 1,
        base: 0x3000_0000,
        len: 65536,
        memory_entry: None,
    };
    host.memory.mapped(va, pool.len, &pool, 0);
    record(start, View::Constant(va as u64, 256));
    host.remirror_tables_with_ceiling(&roots, None, None, Some(7));
    assert_eq!(heap.heap.borrow()[&0], (pool.base, 256));

    let replacement = PoolInfo {
        id: 2,
        base: 0x4000_0000,
        ..pool
    };
    host.memory.mapped(va, replacement.len, &replacement, 0);
    host.remirror_tables_with_ceiling(&roots, None, None, Some(8));
    assert_eq!(heap.heap.borrow()[&0], (replacement.base, 256));

    host.memory.unmapped(va, replacement.len);
    host.remirror_tables_with_ceiling(&roots, None, None, Some(9));
    assert_eq!(heap.heap.borrow()[&0].1, 0, "unmapped buffer becomes null");
}

#[test]
fn mirror_ceiling_collects_writes_for_the_reused_gpu_view() {
    let mut host = NativeHost::new(Recording::default());
    host.cache_mirrors = true;
    host.collect_written(true);
    let old_texture = Rc::new(11);
    let new_texture = Rc::new(22);
    let old = Rc::as_ptr(&old_texture) as usize;
    let new = Rc::as_ptr(&new_texture) as usize;
    host.register_texture(old, &old_texture);
    host.register_texture(new, &new_texture);
    let mut slots = [0u32; 8];
    let start = slots.as_mut_ptr() as u64;
    let heap = host.heap(HeapKind::Resource, start, 1).unwrap();
    let roots = [Some(Root::Table(heap.clone(), 0))];
    let write = |key| {
        record(
            start,
            View::Unordered(key, 0, Some([28, 4, 0, 0, 0, 0, 0, 0, 0, 0])),
        )
    };
    write(old);
    host.remirror_tables_with_ceiling(&roots, None, None, Some(7));
    assert_eq!(heap.shown(0), Some(old));

    write(new);
    host.remirror_tables_with_ceiling(&roots, None, None, Some(8));
    host.note_written_with_ceiling(&roots, None, true);
    assert_eq!(host.take_written(), vec![old]);
    host.note_written_with_ceiling(&roots, None, false);
    assert_eq!(host.take_written(), vec![new]);
    crate::descriptor::forget(old);
    crate::descriptor::forget(new);
}
