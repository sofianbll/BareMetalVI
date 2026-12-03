use super::list::{Cmd, Root};
use super::render_prep::{ConstantDraw, prepare_constants};
use super::submit_domains::{CommitNeeds, CommitPolicy, WaterWrites, classify_commit};
use baremetal_backend::backend::RootArgs;
use baremetal_backend::resources::{BlitOp, GraphicsBackend, ParallelRenderProof, Pass, PassSubmission};
use baremetal_core::switches::render_parallel::{Mode, config};
use baremetal_metal::frame_time::{self, Metric};

pub(super) struct InlineCheck {
    lists: [Vec<(ConstantDraw, usize)>; 2],
}

impl InlineCheck {
    pub(super) fn enabled(list_count: usize) -> Option<Self> {
        (list_count >= 2 && config().prep == Mode::Check).then(|| Self { lists: Default::default() })
    }

    pub(super) fn record<B: GraphicsBackend>(&mut self, list: usize, cmd: &Cmd<B>, index: usize) {
        let root = match cmd {
            Cmd::Draw { root, binding: None, .. } => root,
            Cmd::Dispatch { root, pso, .. } if pso.binding.is_none() => root,
            _ => return,
        };
        if root.is_empty() {
            return;
        }
        let parameters = root.iter().map(|arg| match arg {
            Some(Root::Constants(words)) => Some(words.clone()),
            _ => None,
        }).collect::<Option<Vec<_>>>();
        if let Some(parameters) = parameters {
            self.lists[list % 2].push((ConstantDraw { initial: RootArgs::default(), parameters }, index));
        }
    }

    pub(super) fn compare<'a>(self, serial: impl Fn(usize) -> &'a RootArgs) {
        if self.lists.iter().any(Vec::is_empty) {
            return;
        }
        let [(first, first_indices), (second, second_indices)] =
            self.lists.map(|list| list.into_iter().unzip::<_, _, Vec<_>, Vec<_>>());
        let Some(results) = prepare_constants([first, second]) else {
            frame_time::count(Metric::ParallelPrepRefused, 1);
            return;
        };
        for (candidates, indices) in results.into_iter().zip([first_indices, second_indices]) {
            if candidates.len() != indices.len() {
                frame_time::count(Metric::ParallelPrepDiff, 1);
                continue;
            }
            for (candidate, index) in candidates.into_iter().zip(indices) {
                frame_time::count(Metric::ParallelPrepChecked, 1);
                if candidate.0.as_slice() != serial(index).0.as_slice() {
                    frame_time::count(Metric::ParallelPrepDiff, 1);
                }
            }
        }
    }
}

pub(super) fn parallel_proof<B: GraphicsBackend>(
    passes: &[Pass<'_, B>], barriers: &[bool],
) -> Option<ParallelRenderProof> {
    if config().children == Mode::Off {
        return None;
    }
    match (passes, barriers) {
        ([Pass::Render(pass)], [_, internal @ ..])
            if pass.draws.len() == barriers.len() && internal.iter().all(|barrier| !barrier) =>
        {
            Some(ParallelRenderProof)
        }
        _ => None,
    }
}

pub(super) struct WaterObservation {
    needs: CommitNeeds,
    backend_us: u64,
}

impl WaterObservation {
    pub(super) fn new(water: bool, water_private: bool, other_signal: bool) -> Option<Self> {
        (water && config().domains == Mode::Check).then_some(Self {
            needs: CommitNeeds { water_private, other_signal, wait: false, fill: false, work_mark: false },
            backend_us: 0,
        })
    }

    pub(super) fn finish(self, selected: Option<bool>) {
        frame_time::count(Metric::WaterPieces, 1);
        let writes = match selected {
            Some(false) => WaterWrites::NoneProven,
            Some(true) => {
                frame_time::count(Metric::WaterPiecesHit, 1);
                WaterWrites::Possible
            }
            None => {
                frame_time::count(Metric::WaterPiecesUnknown, 1);
                WaterWrites::Possible
            }
        };
        if classify_commit(self.needs, writes) == CommitPolicy::WaterOnlyNoCopy {
            frame_time::count(Metric::WaterOnlyNoCopy, 1);
            frame_time::count(Metric::WaterOnlyBackendUs, self.backend_us);
        }
    }
}

pub(super) fn observe_backend<B: GraphicsBackend, T>(
    observation: Option<&mut WaterObservation>, work: &PassSubmission<'_, B>, needs_work_mark: bool,
    submit: impl FnOnce() -> T,
) -> T {
    super::frame_reuse::observe_passes(work);
    let Some(observation) = observation else { return submit() };
    observation.needs.wait = !work.waits.is_empty();
    observation.needs.fill = work.passes.iter().any(|pass| {
        matches!(pass, Pass::Blit(blits) if blits.iter().any(|blit| matches!(blit, BlitOp::Fill { .. })))
    });
    observation.needs.work_mark = needs_work_mark;
    let start = frame_time::start();
    let result = submit();
    if let Some(start) = start {
        observation.backend_us = u64::try_from(start.elapsed().as_micros()).unwrap_or(u64::MAX);
    }
    result
}
