use super::{Decoded, Nothing, Quick, Res, decode, typed_buffer};
use crate::descriptor::{RecordError, View};
use std::collections::HashMap;

/// Classify a view without resolving a mapping or mutating a Metal object.
pub(super) fn classify<T>(
    view: Result<&View, RecordError>,
    resources: &HashMap<usize, Res<T>>,
) -> Quick {
    let view = match view {
        Ok(view) => view,
        Err(e) => {
            return Quick::Nothing {
                kind: Nothing::of(e),
                words: Some(([0; 8], 0)),
            };
        }
    };
    match decode(view, resources) {
        // The general path can still need address words read from the title object.
        None => Quick::Nothing {
            kind: Nothing::undecoded(view, resources),
            words: None,
        },
        Some(Decoded::Buffer { addr, size })
            if addr != 0 && typed_buffer(view, resources).is_none() =>
        {
            let words = super::super::descriptors::buffer_words(view, resources)
                .map_or([0; 8], |w| [w[0], w[1], w[2], w[3], 0, 0, 0, 0]);
            let stride = super::super::descriptors::stride_word(view, resources);
            let key = match view {
                View::Shader(resource, _) | View::Unordered(resource, 0, _) => Some(*resource),
                _ => None,
            };
            Quick::Buffer {
                addr,
                size,
                key,
                constant: matches!(view, View::Constant(..)),
                words: Some((words, stride)),
            }
        }
        Some(_) => Quick::General,
    }
}

#[cfg(target_os = "macos")]
pub(super) fn check_recipe(
    mode: Mode,
    views: &crate::descriptor::ViewRecords,
    record: [u8; 12],
    reference: impl FnOnce() -> Quick,
) -> Option<Quick> {
    if mode == Mode::Off {
        return None;
    }
    select_recipe(mode, views.plain_buffer(record), reference)
}

#[cfg(target_os = "macos")]
fn select_recipe(
    mode: Mode,
    buffer: Option<PlainBuffer>,
    reference: impl FnOnce() -> Quick,
) -> Option<Quick> {
    if mode == Mode::Off {
        return None;
    }
    let Some(buffer) = buffer else {
        frame_time::count(Metric::ParallelDynamicMiss, 1);
        return None;
    };
    let candidate = Quick::Buffer {
        addr: buffer.addr,
        size: buffer.size,
        key: None,
        constant: buffer.constant,
        words: Some(buffer.words),
    };
    let quick = if mode == Mode::Check {
        let expected = reference();
        frame_time::count(Metric::ParallelDynamicChecked, 1);
        if candidate != expected {
            frame_time::count(Metric::ParallelDynamicDiff, 1);
        }
        expected
    } else {
        frame_time::count(Metric::ParallelDynamicApplied, 1);
        candidate
    };
    Some(quick)
}

#[cfg(target_os = "macos")]
use super::super::dynamic_tables::PlainBuffer;
#[cfg(target_os = "macos")]
use baremetal_core::switches::render_parallel::{Mode, config};
#[cfg(target_os = "macos")]
use baremetal_metal::frame_time::{self, Metric};
#[cfg(target_os = "macos")]
use std::sync::Arc;

#[cfg(target_os = "macos")]
struct FrozenEntry {
    index: usize,
    record: [u8; 12],
    view: Result<View, RecordError>,
    recipe: Option<PlainBuffer>,
}

#[cfg(target_os = "macos")]
pub(super) struct Batch {
    mode: Mode,
    recipe_mode: Mode,
    min_dirty: usize,
    entries: Vec<FrozenEntry>,
}

#[cfg(target_os = "macos")]
impl Batch {
    pub(super) fn enabled(slots: usize) -> Option<Self> {
        let settings = config();
        // Bound the held snapshot even if a shader declares a whole heap.
        (settings.dynamic_batch != Mode::Off
            && (settings.dynamic_batch_min..=4096).contains(&slots)
            && !super::super::descriptors::tracing_formats())
        .then(|| Self {
            mode: settings.dynamic_batch,
            recipe_mode: settings.dynamic_tables,
            min_dirty: settings.dynamic_batch_min,
            entries: Vec::new(),
        })
    }

    pub(super) fn push(
        &mut self,
        index: usize,
        record: [u8; 12],
        views: &crate::descriptor::ViewRecords,
    ) {
        self.entries.push(FrozenEntry {
            index,
            record,
            view: views.get(record).cloned(),
            recipe: if self.recipe_mode != Mode::Off {
                views.plain_buffer(record)
            } else {
                None
            },
        });
    }

    pub(super) fn finish<T>(
        self,
        resources: &HashMap<usize, Res<T>>,
        quick: &mut Vec<(usize, [u8; 12], Quick)>,
    ) {
        let entries = Arc::new(self.entries);
        let prepared = if entries.len() >= self.min_dirty {
            let projection = project_resources(&entries, resources);
            let frozen = Arc::clone(&entries);
            super::super::dynamic_batch::classify_ordered(
                (0..entries.len()).collect(),
                move |index| {
                    classify(
                        frozen[index].view.as_ref().map_err(|error| *error),
                        &projection,
                    )
                },
            )
        } else {
            None
        };
        let mut prepared = prepared
            .filter(|items| items.len() == entries.len())
            .map(Vec::into_iter);
        for entry in entries.iter() {
            let reference = || classify(entry.view.as_ref().map_err(|error| *error), resources);
            let result = match prepared.as_mut().and_then(Iterator::next) {
                Some(candidate) if self.mode == Mode::On => {
                    if self.recipe_mode == Mode::Check {
                        let _ = select_recipe(Mode::Check, entry.recipe, reference);
                    }
                    frame_time::count(Metric::ParallelBatchApplied, 1);
                    candidate
                }
                Some(candidate) => {
                    let expected = reference();
                    if self.recipe_mode == Mode::Check {
                        let _ = select_recipe(Mode::Check, entry.recipe, || expected);
                    }
                    frame_time::count(Metric::ParallelBatchChecked, 1);
                    if candidate != expected {
                        frame_time::count(Metric::ParallelBatchDiff, 1);
                    }
                    expected
                }
                None => select_recipe(self.recipe_mode, entry.recipe, reference)
                    .unwrap_or_else(reference),
            };
            quick.push((entry.index, entry.record, result));
        }
    }
}

#[cfg(target_os = "macos")]
pub(super) struct IndirectCandidate<'a, Buf> {
    mode: Mode,
    run: super::super::indirect_run::Run<'a>,
    first: &'a std::rc::Rc<Buf>,
}

#[cfg(target_os = "macos")]
pub(super) fn hold_indirect_retirement(
    held: &std::cell::Cell<bool>,
) -> Option<RetirementGuard<'_>> {
    (config().indirect_run == Mode::On).then(|| RetirementGuard::new(held))
}

#[cfg(target_os = "macos")]
pub(super) struct RetirementGuard<'a>(&'a std::cell::Cell<bool>, bool);

#[cfg(target_os = "macos")]
impl<'a> RetirementGuard<'a> {
    pub(super) fn new(held: &'a std::cell::Cell<bool>) -> Self {
        Self(held, held.replace(true))
    }
}

#[cfg(target_os = "macos")]
impl Drop for RetirementGuard<'_> {
    fn drop(&mut self) {
        self.0.set(self.1);
    }
}

#[cfg(target_os = "macos")]
pub(super) fn indirect_candidate<'a, B: super::DescriptorBackend>(
    host: &'a super::NativeHost<B>,
    prep: &'a super::Prep<B>,
    first: u64,
    stride: u32,
    count: u32,
    size: u64,
) -> Option<IndirectCandidate<'a, B::Buffer>> {
    let mode = config().indirect_run;
    // Proving the range costs a lookup of its own. Only the diagnostic compares a two-record run.
    if mode == Mode::Off || count < 2 || (mode == Mode::On && count < 3) {
        return None;
    }
    let (buffer, first_ptr) = prep.indirect.as_ref()?;
    let run = super::super::indirect_run::prove_run(&host.memory, first, stride, count, size)?;
    if run.first_ptr != *first_ptr
        || !host
            .buffers
            .borrow()
            .get(&run.pool_id)
            .is_some_and(|registered| std::rc::Rc::ptr_eq(registered, buffer))
    {
        return None;
    }
    // Keep mappings until a post-submit mark can cover this work, even if a later record sees
    // a release in this same submission. The owner performs no retirement while the guard lives.
    if mode == Mode::On
        && (host.followed.get() != run.generation
            || host.release_generation.get() != run.generation
            || host.memory.generation() != run.generation
            || !host.hold_indirect_retirement.get()
            || host.backend.work_mark().is_none()
            || host.heaps.borrow().is_empty()
            || host
                .held_pools
                .borrow()
                .iter()
                .any(|held| held.ids.contains(&run.pool_id)))
    {
        return None;
    }
    Some(IndirectCandidate {
        mode,
        run,
        first: buffer,
    })
}

#[cfg(target_os = "macos")]
impl<Buf> IndirectCandidate<'_, Buf> {
    pub(super) fn resolve<B: super::DescriptorBackend<Buffer = Buf>>(
        &self,
        host: &super::NativeHost<B>,
        index: u32,
        title_addr: u64,
        size: u64,
    ) -> Result<super::ResolvedBuffer<Buf>, String> {
        if self.mode == Mode::On {
            host.forget_released();
            if let Some(ptr) = self.run.record(&host.memory, index) {
                super::super::freed::check(title_addr, size, "resolve");
                frame_time::count(Metric::ParallelIndirectApplied, 1);
                return Ok((std::rc::Rc::clone(self.first), ptr));
            }
        } else {
            let reference = host.resolve_or_alias(title_addr, size);
            if let Some(candidate) = self.run.record(&host.memory, index) {
                frame_time::count(Metric::ParallelIndirectChecked, 1);
                if !reference.as_ref().is_ok_and(|(buffer, ptr)| {
                    *ptr == candidate && std::rc::Rc::ptr_eq(buffer, self.first)
                }) {
                    frame_time::count(Metric::ParallelIndirectDiff, 1);
                }
            }
            return reference;
        }
        frame_time::count(Metric::ParallelIndirectStale, 1);
        host.resolve_or_alias(title_addr, size)
    }
}

#[cfg(target_os = "macos")]
fn project_resources<T>(
    entries: &[FrozenEntry],
    resources: &HashMap<usize, Res<T>>,
) -> HashMap<usize, Res<()>> {
    let mut projection = HashMap::new();
    for entry in entries {
        let Ok(View::Shader(key, _) | View::Unordered(key, ..)) = &entry.view else {
            continue;
        };
        if let Some(resource) = resources.get(key) {
            projection.entry(*key).or_insert_with(|| match resource {
                Res::Buffer(address, size) => Res::Buffer(*address, *size),
                Res::Texture(_) => Res::Texture(()),
            });
        }
    }
    projection
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    #[test]
    fn a_frozen_view_keeps_its_buffer_address_and_never_uses_another_resource() {
        let row = FrozenEntry {
            index: 5,
            record: [0; 12],
            view: Ok(View::Shader(7, None)),
            recipe: None,
        };
        let resources: HashMap<_, Res<()>> = HashMap::from([
            (7, Res::Buffer(0x20_0000, 256)),
            (8, Res::Buffer(0x40_0000, 512)),
        ]);
        let projection = project_resources(std::slice::from_ref(&row), &resources);
        assert_eq!(projection.len(), 1);
        assert!(matches!(
            classify(row.view.as_ref().map_err(|error| *error), &projection),
            Quick::Buffer {
                addr: 0x20_0000,
                size: 256,
                key: Some(7),
                ..
            }
        ));
    }
}
