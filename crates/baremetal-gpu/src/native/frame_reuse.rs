//! Diagnostic fingerprints, never replay keys. Compare adjacent successful title presents.
//! Passes are backend plans; draw/dispatch counts are the admitted title stream before
//! per-command refusals. Descriptor words sample the heap at the end of each piece, not texels,
//! GPU-indirect counts, or an exact history of heaps rewritten within that piece.
use super::host::{DescriptorBackend, NativeHost};
use super::list::{Binding, Cmd, NativeHeap, NativeList, Root, StageHeapElem};
use baremetal_backend::resources::{BlitOp, DrawCall, GraphicsBackend, Pass, PassSubmission};
use baremetal_core::switches::TRACE_FRAME_REUSE;
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

const LIMIT: usize = 32_768;
const DESCRIPTORS_PER_COMMAND: usize = 128;
const PASS: usize = 0;
const DRAW: usize = 1;
const DISPATCH: usize = 2;

fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| TRACE_FRAME_REUSE.on())
}

fn key(value: impl Hash) -> u64 {
    let mut hash = DefaultHasher::new();
    value.hash(&mut hash);
    hash.finish()
}

fn id<T>(value: &T) -> usize {
    std::ptr::from_ref(value) as usize
}

#[derive(Clone, Copy, Default)]
struct Inputs {
    constants: u64,
    tables: u64,
    textures: u64,
    views: u64,
    state: u64,
    incomplete: bool,
}

fn inputs<B: DescriptorBackend>(
    host: &NativeHost<B>,
    root: &[Option<Root<B>>],
    heap: Option<&NativeHeap<B>>,
    sampler: Option<&NativeHeap<B>>,
    binding: Option<&Binding>,
) -> Inputs {
    let mut constants = DefaultHasher::new();
    let mut tables = DefaultHasher::new();
    let mut textures = DefaultHasher::new();
    let mut views = DefaultHasher::new();
    let mut incomplete = sampler.is_some();
    for (slot, parameter) in root.iter().enumerate() {
        match parameter {
            Some(Root::Constants(words)) => (slot, words).hash(&mut constants),
            Some(Root::View(address)) => {
                (slot, address).hash(&mut views);
                incomplete = true; // An address does not identify the live bytes behind it.
            }
            Some(Root::Table(table, start)) => (slot, id(&**table), start).hash(&mut tables),
            None => {}
        }
    }
    (heap.map(id), sampler.map(id)).hash(&mut tables);
    if let Some(binding) = binding {
        incomplete |= binding.memory
            || binding.root_views
            || binding.view_addresses
            || binding.split_mesh
            || !binding.texture_indices.is_empty()
            || binding
                .ps
                .as_ref()
                .is_some_and(|ps| !ps.texture_indices.is_empty());
        let accesses = std::iter::once(&binding.heap_access).chain(binding.ps_heap_access.as_ref());
        let mut budget = DESCRIPTORS_PER_COMMAND;
        for (stage, access) in accesses.enumerate() {
            incomplete |= access.unbounded;
            for entry in &access.bounded {
                if budget == 0 {
                    incomplete = true;
                    break;
                }
                budget -= 1;
                let source = match *entry {
                    StageHeapElem::Fixed { index, .. } => heap.map(|heap| (heap, index as usize)),
                    StageHeapElem::Table { slot, offset, .. } => match root.get(slot as usize) {
                        Some(Some(Root::Table(heap, start))) => start
                            .checked_add(offset as usize)
                            .map(|index| (&**heap, index)),
                        _ => None,
                    },
                    StageHeapElem::Pairs { .. } => None,
                };
                let Some((source, index)) = source.filter(|(source, index)| *index < source.count)
                else {
                    incomplete = true;
                    continue;
                };
                let words = host.backend.argument_words(&source.heap, index);
                incomplete |= words.is_none();
                (stage, id(source), index, words).hash(&mut tables);
                let texture = source
                    .shown(index)
                    .map(|name| (name, host.version_of(name)));
                (stage, texture).hash(&mut textures);
            }
        }
    } else {
        incomplete |= heap.is_some() || root.iter().any(|r| matches!(r, Some(Root::Table(..))));
    }
    Inputs {
        constants: constants.finish(),
        tables: tables.finish(),
        textures: textures.finish(),
        views: views.finish(),
        incomplete,
        ..Inputs::default()
    }
}

fn draw_call(call: DrawCall) -> u64 {
    match call {
        DrawCall::Arrays {
            vertex_count,
            instance_count,
            first_vertex,
            first_instance,
        } => key((
            0,
            vertex_count,
            instance_count,
            first_vertex,
            first_instance,
        )),
        DrawCall::Indexed {
            index_count,
            instance_count,
            first_index,
            base_vertex,
            first_instance,
            wide,
        } => key((
            1,
            index_count,
            instance_count,
            first_index,
            base_vertex,
            first_instance,
            wide,
        )),
        DrawCall::Mesh { groups } => key((2, groups)),
        DrawCall::Rects => key(3),
        DrawCall::InstancedRect => key(4),
    }
}

#[derive(Clone, Copy, Default)]
struct Sample {
    skeleton: Option<u64>,
    inputs: Inputs,
    starts: bool,
    records: u32,
}

fn pass_key<B: GraphicsBackend>(pass: &Pass<'_, B>) -> u64 {
    match pass {
        Pass::Render(pass) => {
            let mut hash = DefaultHasher::new();
            (0, pass.barrier_before, pass.color.len()).hash(&mut hash);
            for color in &pass.color {
                (id(color.texture), color.clear.is_some()).hash(&mut hash);
            }
            pass.depth
                .as_ref()
                .map(|d| (id(d.texture), d.clear.is_some(), d.clear_stencil.is_some()))
                .hash(&mut hash);
            hash.finish()
        }
        Pass::Compute(cmds) => {
            let mut hash = DefaultHasher::new();
            (1, cmds.len()).hash(&mut hash);
            for cmd in *cmds {
                (id(cmd.pipeline), cmd.barrier_before).hash(&mut hash);
            }
            hash.finish()
        }
        Pass::Blit(blits) => {
            let mut hash = DefaultHasher::new();
            (2, blits.len()).hash(&mut hash);
            for blit in blits {
                match blit {
                    BlitOp::Copy { src, dst, len } => {
                        (0, id(src.0), src.1, id(dst.0), dst.1, len).hash(&mut hash)
                    }
                    BlitOp::Fill { dst, len, .. } => (1, id(dst.0), dst.1, len).hash(&mut hash),
                    BlitOp::CopyTexture {
                        src,
                        src_mip,
                        src_slice,
                        src_origin,
                        size,
                        dst,
                        dst_mip,
                        dst_slice,
                        dst_origin,
                    } => (
                        2,
                        id(*src),
                        src_mip,
                        src_slice,
                        src_origin,
                        size,
                        id(*dst),
                        dst_mip,
                        dst_slice,
                        dst_origin,
                    )
                        .hash(&mut hash),
                    BlitOp::CopyBufferToTexture {
                        src,
                        dst,
                        dst_mip,
                        dst_slice,
                        dst_origin,
                        size,
                        ..
                    } => (
                        3,
                        id(src.0),
                        src.1,
                        id(*dst),
                        dst_mip,
                        dst_slice,
                        dst_origin,
                        size,
                    )
                        .hash(&mut hash),
                    BlitOp::CopyTextureToBuffer {
                        src,
                        src_mip,
                        src_slice,
                        src_origin,
                        dst,
                        size,
                        ..
                    } => (
                        4,
                        id(*src),
                        src_mip,
                        src_slice,
                        src_origin,
                        id(dst.0),
                        dst.1,
                        size,
                    )
                        .hash(&mut hash),
                    BlitOp::CopyDepthPlane {
                        texture,
                        color,
                        mip,
                        stencil,
                        to_texture,
                        size,
                        ..
                    } => (5, id(*texture), id(*color), mip, stencil, to_texture, size)
                        .hash(&mut hash),
                }
            }
            hash.finish()
        }
        Pass::ClearColorRects { target, rects, .. } => key((3, id(*target), rects.len())),
        Pass::Ambient(pass) => key((
            4,
            pass.stage.label(),
            id(&*pass.image),
            pass.depth.as_deref().map(id),
        )),
        Pass::Upscale(pass) => key((
            5,
            id(&*pass.color),
            id(&*pass.depth),
            id(&*pass.motion),
            id(&*pass.output),
        )),
    }
}

#[derive(Default)]
struct PiecePasses {
    keys: Vec<u64>,
    observed: bool,
    overflow: bool,
    elapsed: Duration,
}

thread_local! {
    static ACTIVE: RefCell<Option<PiecePasses>> = const { RefCell::new(None) };
}

pub(super) fn observe_passes<B: GraphicsBackend>(work: &PassSubmission<'_, B>) {
    if !enabled() {
        return;
    }
    ACTIVE.with_borrow_mut(|active| {
        let Some(active) = active else { return };
        let start = Instant::now();
        active.observed = true;
        active.overflow |= work.passes.len() > LIMIT.saturating_sub(active.keys.len());
        if !active.overflow {
            active.keys.extend(work.passes.iter().map(pass_key));
        }
        active.elapsed += start.elapsed();
    });
}

pub(super) fn missed_piece() {
    if enabled() {
        TRACE
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .current
            .skipped = true;
    }
}

pub(super) struct Piece;

impl Piece {
    pub(super) fn begin() -> Option<Self> {
        enabled().then(|| {
            ACTIVE.set(Some(PiecePasses::default()));
            Self
        })
    }

    pub(super) fn finish<B: DescriptorBackend>(
        self,
        queue: usize,
        host: &NativeHost<B>,
        lists: &[&NativeList<B>],
        submitted: bool,
    ) {
        let Some(passes) = ACTIVE.take() else { return };
        let mut trace = TRACE.lock().unwrap_or_else(|e| e.into_inner());
        let frame = &mut trace.current;
        if !submitted || passes.overflow {
            frame.skipped = true;
        }
        if frame.skipped {
            return;
        }
        let start = Instant::now();
        frame.without_pass_plan += usize::from(!passes.observed);
        for (position, skeleton) in passes.keys.into_iter().enumerate() {
            frame.push(
                queue,
                PASS,
                Sample {
                    skeleton: Some(skeleton),
                    starts: position == 0,
                    records: 1,
                    ..Sample::default()
                },
            );
        }
        for list in lists {
            let mut last = None;
            for cmd in &list.cmds {
                if frame.skipped {
                    return;
                }
                let (kind, sample) = match cmd {
                    Cmd::Draw {
                        pso,
                        binding,
                        topology,
                        root,
                        heaps,
                        targets,
                        vertex,
                        index,
                        state,
                        call,
                        indirect,
                        count,
                        records,
                        ..
                    } => {
                        let skeleton = (indirect.is_none() && count.is_none()).then(|| {
                            key((id(&**pso), *topology as u8, vertex, index, draw_call(*call)))
                        });
                        let inputs = skeleton.map_or_else(Inputs::default, |_| {
                            let mut inputs = inputs(
                                host,
                                root,
                                heaps.0.as_deref(),
                                heaps.1.as_deref(),
                                binding.as_deref(),
                            );
                            let mut attachments = DefaultHasher::new();
                            targets.color.len().hash(&mut attachments);
                            for texture in &targets.color {
                                id(&**texture).hash(&mut attachments);
                            }
                            targets.depth.as_deref().map(id).hash(&mut attachments);
                            inputs.textures = key((inputs.textures, attachments.finish()));
                            inputs.state = key((
                                state.viewport.map(|v| {
                                    [v.x, v.y, v.width, v.height, v.min_depth, v.max_depth]
                                        .map(f32::to_bits)
                                }),
                                state.scissor,
                                state.stencil_ref,
                                state.quad_sample_mask,
                                state.blend_factor.map(f32::to_bits),
                            ));
                            inputs
                        });
                        (
                            DRAW,
                            Sample {
                                skeleton,
                                inputs,
                                starts: last != Some(DRAW),
                                records: records.1,
                            },
                        )
                    }
                    Cmd::Dispatch {
                        pso,
                        root,
                        heaps,
                        groups,
                        threads,
                        indirect,
                        count,
                        records,
                    } => {
                        let skeleton = (indirect.is_none() && count.is_none())
                            .then(|| key((id(&**pso), groups, threads, pso.threads)));
                        let inputs = skeleton.map_or_else(Inputs::default, |_| {
                            inputs(
                                host,
                                root,
                                heaps.0.as_deref(),
                                heaps.1.as_deref(),
                                pso.binding.as_ref(),
                            )
                        });
                        (
                            DISPATCH,
                            Sample {
                                skeleton,
                                inputs,
                                starts: last != Some(DISPATCH),
                                records: records.1,
                            },
                        )
                    }
                    _ => {
                        last = None;
                        continue;
                    }
                };
                frame.push(queue, kind, sample);
                last = Some(kind);
            }
        }
        frame.capture_time += passes.elapsed + start.elapsed();
    }
}

#[derive(Default)]
struct Frame {
    queues: BTreeMap<usize, [Vec<Sample>; 3]>,
    samples: usize,
    skipped: bool,
    without_pass_plan: usize,
    capture_time: Duration,
}

impl Frame {
    fn push(&mut self, queue: usize, kind: usize, sample: Sample) {
        if self.samples == LIMIT {
            self.skipped = true;
            return;
        }
        self.samples += 1;
        self.queues.entry(queue).or_default()[kind].push(sample);
    }
}

#[derive(Default)]
struct Counts {
    records: u64,
    previous_records: u64,
    indirect: u64,
    previous_indirect: u64,
    indirect_upper: u64,
    same_rank: usize,
    multiplicity_upper: usize,
    constants_changed: usize,
    tables_changed: usize,
    textures_changed: usize,
    views_or_state_changed: usize,
    inline_only_observed: usize,
    inputs_incomplete: usize,
    runs_1_7_8_31_32_plus: [usize; 3],
    max_run: usize,
}

impl Counts {
    fn end_run(&mut self, n: usize) {
        if n == 0 {
            return;
        }
        let bucket = usize::from(n >= 8) + usize::from(n >= 32);
        self.runs_1_7_8_31_32_plus[bucket] += 1;
        self.max_run = self.max_run.max(n);
    }

    fn compare(&mut self, now: &[Sample], old: &[Sample]) {
        let mut available = HashMap::<u64, usize>::new();
        let mut old_indirect = 0;
        for sample in old {
            self.previous_records += u64::from(sample.records);
            if let Some(key) = sample.skeleton {
                *available.entry(key).or_default() += 1;
            } else {
                old_indirect += u64::from(sample.records);
            }
        }
        let mut new_indirect = 0;
        let mut run = 0;
        for (i, sample) in now.iter().enumerate() {
            self.records += u64::from(sample.records);
            let Some(skeleton) = sample.skeleton else {
                new_indirect += u64::from(sample.records);
                self.end_run(std::mem::take(&mut run));
                continue;
            };
            if let Some(count) = available.get_mut(&skeleton).filter(|count| **count > 0) {
                *count -= 1;
                self.multiplicity_upper += 1;
            }
            let Some(before) = old.get(i).filter(|old| old.skeleton == Some(skeleton)) else {
                self.end_run(std::mem::take(&mut run));
                continue;
            };
            if sample.starts || before.starts {
                self.end_run(std::mem::take(&mut run));
            }
            self.same_rank += 1;
            run += 1;
            let (a, b) = (sample.inputs, before.inputs);
            let constants = a.constants != b.constants;
            let tables = a.tables != b.tables;
            let textures = a.textures != b.textures;
            let views_or_state = a.views != b.views || a.state != b.state;
            let incomplete = a.incomplete || b.incomplete;
            self.constants_changed += usize::from(constants);
            self.tables_changed += usize::from(tables);
            self.textures_changed += usize::from(textures);
            self.views_or_state_changed += usize::from(views_or_state);
            self.inputs_incomplete += usize::from(incomplete);
            self.inline_only_observed +=
                usize::from(constants && !tables && !textures && !views_or_state && !incomplete);
        }
        self.end_run(run);
        self.previous_indirect += old_indirect;
        self.indirect += new_indirect;
        self.indirect_upper += old_indirect.min(new_indirect);
    }
}

struct Trace {
    present: u64,
    current: Frame,
    previous: Option<Frame>,
}

static TRACE: std::sync::LazyLock<Mutex<Trace>> = std::sync::LazyLock::new(|| {
    Mutex::new(Trace {
        present: 0,
        current: Frame::default(),
        previous: None,
    })
});

pub(super) fn presented() {
    if !enabled() {
        return;
    }
    let mut trace = TRACE.lock().unwrap_or_else(|e| e.into_inner());
    trace.present += 1;
    let current = std::mem::take(&mut trace.current);
    let previous = trace.previous.take();
    if current.skipped {
        tracing::info!(present = trace.present, "frame reuse sample skipped");
        return;
    }
    let Some(previous) = previous else {
        trace.previous = Some(current);
        return;
    };
    let start = Instant::now();
    let mut result = [Counts::default(), Counts::default(), Counts::default()];
    for (queue, earlier) in &previous.queues {
        for (kind, old) in earlier.iter().enumerate() {
            let now = current
                .queues
                .get(queue)
                .map_or(&[][..], |q| q[kind].as_slice());
            result[kind].compare(now, old);
        }
    }
    for (queue, added) in &current.queues {
        if !previous.queues.contains_key(queue) {
            for (kind, now) in added.iter().enumerate() {
                result[kind].compare(now, &[]);
            }
        }
    }
    let diagnostic_us = (current.capture_time + start.elapsed()).as_secs_f64() * 1.0e6;
    for (kind, counts) in ["passes", "draws", "dispatches"].into_iter().zip(&result) {
        tracing::info!(
            present = trace.present, kind, counts.records, counts.previous_records, counts.indirect,
            counts.previous_indirect, counts.indirect_upper, counts.same_rank,
            counts.multiplicity_upper, counts.constants_changed, counts.tables_changed,
            counts.textures_changed, counts.views_or_state_changed, counts.inline_only_observed,
            counts.inputs_incomplete, ?counts.runs_1_7_8_31_32_plus, counts.max_run,
            diagnostic_us, previous_without_pass_plan = previous.without_pass_plan,
            without_pass_plan = current.without_pass_plan, "frame reuse"
        );
    }
    trace.previous = Some(current);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_contiguous_runs_and_does_not_count_unknown_records_as_equal() {
        let sample = |value, starts| Sample {
            skeleton: Some(value),
            starts,
            records: 1,
            ..Sample::default()
        };
        let opaque = Sample {
            records: 9,
            ..Sample::default()
        };
        let mut changed = sample(3, false);
        changed.inputs.constants = 7;
        let previous = [
            sample(1, true),
            sample(2, false),
            opaque,
            sample(3, false),
            sample(4, true),
        ];
        let now = [
            sample(1, true),
            sample(2, false),
            opaque,
            changed,
            sample(4, true),
        ];
        let mut counts = Counts::default();
        counts.compare(&now, &previous);
        assert_eq!(
            (counts.records, counts.indirect, counts.same_rank),
            (13, 9, 4)
        );
        assert_eq!((counts.previous_records, counts.indirect_upper), (13, 9));
        assert_eq!(
            (counts.max_run, counts.runs_1_7_8_31_32_plus),
            (2, [3, 0, 0])
        );
        assert_eq!(
            (counts.inline_only_observed, counts.constants_changed),
            (1, 1)
        );
    }

    #[test]
    fn insertion_changes_the_order_count_but_not_the_multiset_upper_bound() {
        let sample = |value| Sample {
            skeleton: Some(value),
            records: 1,
            ..Sample::default()
        };
        let earlier = [sample(1), sample(1), sample(2)];
        let now = [sample(9), sample(1), sample(1), sample(1), sample(2)];
        let mut counts = Counts::default();
        counts.compare(&now, &earlier);
        assert_eq!((counts.same_rank, counts.multiplicity_upper), (1, 3));
    }
}
